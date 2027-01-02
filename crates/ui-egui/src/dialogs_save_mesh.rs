//! The Save as mesh dialog (`file.save_mesh`): which bodies and the mesh format, then a file dialog.
//! Send to Slicer (`file.send_to_slicer`) shares the dialog with a slicer to send the bodies to: it
//! pre-selects the slicer used last time and its default format (such as STL for ChiTuBox or 3MF
//! for PrusaSlicer). The list also has a plain text row for EasyPrint (`file.open_in_easyprint`,
//! which works in a browser too and sends 3MF).
//!
//! Send to Slicer also has a Print face input (#8429): it shows the print face of each body being
//! sent, takes a flat face picked in the viewport as its body's print face (in place of the one it
//! had), and clears a body's when its face is taken out. Each change runs `body.print_face` at
//! once, so it undoes like any other.
//!
//! Send to App (`file.send_to_app`, RFC 0018) shares it too: its list is the apps the user added
//! (kept in `Preferences::app_targets`), each with its own formats, among them `sc`, a copy of the
//! design file. "Add app…" asks for a program, a name, an argument template and the formats.
//!
//! For a design with cosmetic threads, each of them also asks how the file shows those (#24613): as
//! the design does, or modeled in the file only, with a clearance for printed parts.
//!
//! Every place that saves a mesh opens this dialog: File › Export STL / Export 3MF, the Mesh tab, and the
//! Save As Mesh item of the body menus. The slicer list (Send to Slicer only) holds the programs the user added (kept
//! between runs, newest first), then the slicers found on this machine, then "Custom…", which asks
//! for a program and adds it at the top; "Custom…" itself is never the selection. Pressing Delete
//! over a program the user added removes it.

use crate::dialogs::tool_body::ToolBody;
use crate::selection::SelectionExt as _;
#[cfg(test)]
use crate::tool_form::fitted;
use crate::tool_form::{Accessory, CatalogItem, Field, register_image};
use std::collections::{BTreeMap, HashMap};

#[cfg(test)]
use egui::Color32;
use serde_json::{Value, json};
use solidcraft_engine::apps;
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::io;
use solidcraft_engine::slicers::{self, Slicer};
use solidcraft_ui_intent::form::Quantity;

use crate::SolveApp;
use crate::dialogs::Kind;
#[cfg(test)]
use crate::selection::BODIES;
use crate::selection::{PLANAR_FACES, SelInput};
use solidcraft_engine::Sel;

/// The formats, as shown and as `file.save_mesh` names them.
/// (label, `format` parameter, file extension).
const FORMATS: [(&str, &str, &str); 4] =
    [("STL", "stl", "stl"), ("3MF", "3mf", "3mf"), ("3MF with face tags", "3mf-tagged", "3mf"), ("OBJ", "obj", "obj")];
/// The formats Send to Slicer offers, as shown and as `file.send_to_slicer` names them: those of
/// Save As Mesh and STEP. Each slicer is offered the ones it takes ([`offered_formats`]) (#16089).
const SEND_FORMATS: [(&str, &str); 4] = [("STL", "stl"), ("3MF", "3mf"), ("3MF with face tags", "3mf-tagged"), ("STEP", "step")];
/// The list key of the EasyPrint row (no slicer has it: ids are words, programs are paths).
const EASYPRINT: &str = "easyprint";
/// How closely the mesh follows curved faces (#4747): the label and `file.save_mesh`'s `quality`.
/// Custom ([`CUSTOM_QUALITY`]) is not one of the command's: it sends a tolerance as `chord` (#11654).
const QUALITIES: [(&str, &str); 4] =
    [("Standard", "standard"), ("Fine", "fine"), ("Finest", "finest"), ("ui.save_mesh.quality_custom", CUSTOM_QUALITY)];
/// Custom as the preference keeps it. An older version, which doesn't know it, opens with Standard.
const CUSTOM_QUALITY: &str = "custom";
/// The tolerance Custom starts from, in mm: Standard's for a part 250 mm across.
pub(crate) const START_TOLERANCE: f64 = 0.05;
/// How each flat face is meshed: the label's message id and `file.save_mesh`'s `flat_faces`.
/// Shaped is the command's default; compact meshes a flat face from its boundary alone, so a
/// solid converted from a mesh saves with the triangles it came from, not ten times as many.
const FLAT_FACES: [(&str, &str); 2] = [("ui.save_mesh.flat_faces_shaped", "shaped"), ("ui.save_mesh.flat_faces_compact", "compact")];
/// Output coordinate length units for unitless mesh exports (`STL` and `OBJ`).
/// Index 0 (`mm`) is the command's default and is omitted when unchanged.
const MESH_UNITS: [(&str, &str); 5] = [
    ("ui.save_mesh.units_mm", "mm"),
    ("ui.save_mesh.units_cm", "cm"),
    ("ui.save_mesh.units_m", "m"),
    ("ui.save_mesh.units_in", "in"),
    ("ui.save_mesh.units_ft", "ft"),
];
/// Face grouping choices for `STL` and `OBJ`. Index 0 (`body`) is the command's default; index 2
/// (`named`) is offered only when the design has at least one face-only named selection.
const MESH_GROUPINGS: [(&str, &str); 3] =
    [("ui.save_mesh.grouping_body", "body"), ("ui.save_mesh.grouping_face", "face"), ("ui.save_mesh.grouping_named", "named")];
/// Custom's choice for curved faces: the label's message id and `file.save_mesh`'s `curved_faces`.
const CURVED_FACES: [(&str, &str); 2] = [("ui.save_mesh.flat_faces_shaped", "shaped"), ("ui.save_mesh.flat_faces_compact", "chord")];
/// Edge of a slicer's icon in the list.
/// Most programs the user can keep in the list.
const MAX_CUSTOM: usize = 24;

/// The dialog's values.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveMesh {
    pub(crate) format: usize,
    /// Send to Slicer: bodies, slicer and format are asked (no quality row).
    open: bool,
    /// Index into [`QUALITIES`] (Save As Mesh; Send to Slicer has no quality row).
    pub(crate) quality: usize,
    /// Save As Mesh: the parts laid out beside each other in the file (`side_by_side`, #36380). A slicer
    /// arranges what it is sent, so Send to Slicer has no such row.
    side_by_side: bool,
    /// Index into [`FLAT_FACES`] (Save As Mesh; Send to Slicer has no such row).
    pub(crate) flat_faces: usize,
    /// Index into [`MESH_UNITS`] (Save As Mesh on `STL` / `OBJ`; starts at 0 = `mm`).
    pub(crate) units: usize,
    /// Index into [`MESH_GROUPINGS`] (Save As Mesh on `STL` / `OBJ`; starts at 0 = `body`).
    pub(crate) solids: usize,
    /// What the Custom quality asks for (Save As Mesh).
    pub(crate) custom: CustomQuality,
    /// The chosen slicer: an installed one's id, or the path of one the user added.
    pub(crate) slicer: String,
    /// Send to Slicer: the format to send, as `file.send_to_slicer` names it. Empty until a slicer
    /// is chosen; 3MF is then sent.
    send_format: String,
    /// The slicer list has not been read for this opening yet.
    stale: bool,
    /// Send to Slicer: the bodies and the print faces the Print face input last showed, to tell
    /// a pick or a clear in it from a change of the bodies.
    shown: Option<(Vec<String>, Vec<Sel>)>,
    /// Send to Slicer: keep the file in `copy_folder` instead of the slicer folder (#18311).
    copy: bool,
    copy_folder: String,
    /// With `copy`: one file replaced each time, not a new version each time.
    copy_overwrite: bool,
    /// Send to Slicer, a 3MF: each body an object of its own (`objects: "body"`, #35939).
    separate: bool,
    /// Send to App: what the dialog holds beyond Send to Slicer.
    app: AppMode,
    /// How the file shows the design's cosmetic threads.
    threads: ThreadsRow,
}

/// The Threads rows (#24613), shown only for a design that has cosmetic threads.
#[derive(Clone, Debug, PartialEq)]
struct ThreadsRow {
    /// The design's cosmetic threads and tapped holes, counted on each frame.
    cosmetic: usize,
    /// Model them in the file; the design keeps them cosmetic.
    modeled: bool,
    /// The clearance as typed.
    clearance: String,
    /// `clearance` in mm, or why it is not a length.
    mm: Result<f64, String>,
}

impl Default for ThreadsRow {
    fn default() -> Self {
        ThreadsRow { cosmetic: 0, modeled: false, clearance: String::new(), mm: Ok(0.0) }
    }
}

impl ThreadsRow {
    /// Count the design's cosmetic threads and read the clearance typed in its units.
    fn read(&mut self, app: &SolveApp) {
        self.cosmetic = solidcraft_engine::cosmetic_thread_count(&app.session);
        self.mm = crate::length_input::no_definition(&self.clearance, tr!("ui.thread_clearance")).and_then(|()| {
            crate::length_input::eval_or_zero(&app.session.doc, &self.clearance, solidcraft_engine::doc::expr::Kind::Length)
                .map_err(|e| e.to_string())
        });
    }

    /// The commands' keys, added only when there is a thread to model: otherwise the file is asked
    /// for as before.
    fn add_to(&self, p: &mut Value) -> Result<(), String> {
        if self.cosmetic == 0 || !self.modeled {
            return Ok(());
        }
        let mm = self.mm.clone().ok().filter(|mm| *mm >= 0.0).ok_or_else(|| match &self.mm {
            Err(why) => why.clone(),
            Ok(_) => tr!("dialog.clearance_invalid").into(),
        })?;
        p["model_threads"] = json!("all");
        if mm > 0.0 {
            p["thread_clearance"] = json!(mm);
        }
        Ok(())
    }
}

/// The rows the Custom quality adds. They keep their values while another quality is chosen.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CustomQuality {
    /// How far the mesh may lie from a curved face, as typed.
    pub(crate) tolerance: String,
    /// Index into [`CURVED_FACES`].
    pub(crate) curved_faces: usize,
}

impl CustomQuality {
    /// The choices of last time, the tolerance in the design's unit.
    fn remembered(app: &SolveApp) -> Self {
        let p = &app.preferences;
        // A settings file can hold any number.
        let mm = io::MeshQuality::from_chord(p.save_mesh_tolerance).map_or(START_TOLERANCE, |_| p.save_mesh_tolerance);
        Self {
            tolerance: crate::length_input::model(&app.session.doc, mm),
            curved_faces: CURVED_FACES.iter().position(|f| f.1 == p.save_mesh_curved_faces).unwrap_or(0),
        }
    }

    /// The tolerance in mm, or why it can't be used: said before a file name is asked for.
    fn chord(&self, doc: &Document) -> Result<f64, String> {
        crate::length_input::no_definition(&self.tolerance, tr!("ui.save_mesh.tolerance"))?;
        let mm = crate::length_input::eval(doc, self.tolerance.trim(), ValueKind::Length)
            .map_err(|e| format!("{}: {e}", tr!("ui.save_mesh.tolerance")))?;
        if io::MeshQuality::from_chord(mm).is_none() {
            let (min, max) = (crate::length_input::model(doc, io::MIN_CHORD), crate::length_input::model(doc, io::MAX_CHORD));
            // A limit shown in another unit is rounded and can read back a hair outside it.
            for (limit, shown) in [(io::MIN_CHORD, &min), (io::MAX_CHORD, &max)] {
                if crate::length_input::eval(doc, shown, ValueKind::Length).is_ok_and(|read| read == mm) {
                    return Ok(limit);
                }
            }
            return Err(tr!("ui.save_mesh.tolerance_range", min = &min, max = &max));
        }
        Ok(mm)
    }
}

/// The formats an app can take, as shown and as `file.send_to_app` names them.
static APP_FORMATS: [(&str, &str); 5] =
    [("3MF", "3mf"), ("3MF with face tags", "3mf-tagged"), ("STEP", "step"), ("STL", "stl"), ("SolidCraft design (.sc)", "sc")];
/// How long the window looks for a started app's early exit.
const EXIT_WINDOW: std::time::Duration = std::time::Duration::from_secs(5);

/// Send to App's own state in the dialog. Its chosen app is `SaveMesh::slicer` (an app's id).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppMode {
    /// Send to App, not Send to Slicer.
    on: bool,
    /// The format chosen, one the chosen app takes, as `file.send_to_app` names it.
    format: String,
    /// The Add app… form while it is open.
    adding: Option<AddApp>,
}

/// The Add app… form.
#[derive(Clone, Debug, PartialEq)]
struct AddApp {
    program: String,
    name: String,
    /// One argument per line.
    args: String,
    /// Index into [`APP_FORMATS`] of the default format.
    default: usize,
    /// Which of [`APP_FORMATS`] it takes; the default always is taken.
    takes: [bool; 5],
}

impl Default for AddApp {
    fn default() -> Self {
        AddApp { program: String::new(), name: String::new(), args: "{file}".into(), default: 0, takes: [true, false, false, false, false] }
    }
}

/// A program just started by Send to App, whose exit is read for a few seconds without waiting.
pub struct AppExit {
    pid: u32,
    name: String,
    path: String,
    /// The answer of the send: an exit with an error replaces the status line that named the file's threads.
    sent: Value,
    /// The status line of the send itself, which a later failure may replace ([`over_unread`]).
    said: Option<String>,
    /// When the file was written ([`written_at`]), to know it from a newer one at the same path.
    written: Option<std::time::SystemTime>,
    /// When to stop looking.
    until: web_time::Instant,
}

impl SaveMesh {
    /// Send to Slicer (or Open with EasyPrint), not Save As Mesh.
    pub(crate) fn sends(&self) -> bool {
        self.open
    }

    /// The chosen format, as `file.save_mesh` names it (`stl`, `3mf`, `3mf-tagged`).
    #[cfg(test)]
    pub(crate) fn format_name(&self) -> &'static str {
        FORMATS.get(self.format).map_or("stl", |f| f.1)
    }
}

/// One line of the slicer list.
struct Entry {
    key: String,
    slicer: Slicer,
    /// What the list shows: the slicer's name, or one that tells it from another of the same name
    /// (`PrusaSlicer 2.9.7`). The slicer keeps its own name, which says what kind of slicer it is.
    label: String,
    /// Added by the user (can be deleted).
    user: bool,
}

/// The slicers known to the dialog, and their icons.
#[derive(Default)]
pub struct SlicerMenu {
    detected: Vec<Slicer>,
    custom: Vec<(String, Slicer)>,
    icons: HashMap<String, Option<egui::TextureHandle>>,
    /// The label an entry is listed under when its name would not tell it apart, by key ([`slicers::tell_apart`]).
    names: HashMap<String, String>,
    /// A program chosen in the Custom… file dialog, waiting for the open dialog to take it.
    picked: Option<String>,
    /// A folder chosen for the kept file, waiting for the dialog to take it.
    picked_folder: Option<String>,
}

impl SlicerMenu {
    /// Look at the machine and at the saved programs again.
    pub fn refresh(&mut self, custom_paths: &[String]) {
        self.detected = slicers::detect();
        self.set_custom(custom_paths);
    }

    fn set_custom(&mut self, paths: &[String]) {
        // A program that has been uninstalled drops out of the list (it stays in the settings).
        self.custom = paths.iter().filter_map(|p| slicers::custom(p).map(|s| (p.clone(), s))).collect();
        self.names.clear();
        // Beside another install of the same slicer, an entry with the plain slicer name (every one
        // the user added, and a found one detection gave no label) gets its version or its folder
        // (`PrusaSlicer 2.9.7`). A label detection gave (`(Flatpak)`, `(system)`, a version) stays.
        // Any two that would still read the same are told apart last.
        let base = |s: &Slicer| match s.target().name {
            "" => s.name.clone(),
            known => known.to_string(),
        };
        let entries = self.entries();
        let mut list: Vec<Slicer> = entries
            .iter()
            .map(|e| {
                let others = entries.iter().any(|o| o.key != e.key && base(&o.slicer) == base(&e.slicer));
                let plain = e.user || e.slicer.name == base(&e.slicer);
                let name = if plain && others { slicers::added_name(&e.slicer, &base(&e.slicer)) } else { e.slicer.name.clone() };
                Slicer { name, ..e.slicer.clone() }
            })
            .collect();
        slicers::tell_apart(&mut list);
        self.names = entries.into_iter().zip(list).filter(|(e, s)| e.slicer.name != s.name).map(|(e, s)| (e.key, s.name)).collect();
    }

    /// Take the user's programs to be `paths` after `removed` was deleted from them, and say which
    /// entry to choose in its place: the same program where it is also found, else the first.
    fn remove_custom(&mut self, paths: &[String], removed: &str) -> Option<String> {
        let command = self.custom.iter().find(|(p, _)| p == removed).map(|(_, s)| s.command.clone());
        let twin = self.detected.iter().find(|s| Some(&s.command) == command.as_ref()).map(|s| s.id.clone());
        self.set_custom(paths);
        twin.and_then(|id| self.key_for(&id)).or_else(|| self.entries().first().map(|e| e.key.clone()))
    }

    /// The list key for a remembered one: itself; or, for one remembered under another install
    /// of the same slicer (`prusa` before it had several, `prusa#x` after an uninstall), the one
    /// install of that slicer when there is exactly one; else none.
    fn key_for(&self, key: &str) -> Option<String> {
        let entries = self.entries();
        if let Some(e) = entries.iter().find(|e| e.key == key) {
            return Some(e.key.clone());
        }
        // A found one that is listed as the user's own, because they added the same program.
        if let Some(found) = self.detected.iter().find(|s| s.id == key)
            && let Some((path, _)) = self.custom.iter().find(|(_, c)| c.command == found.command)
        {
            return Some(path.clone());
        }
        // `prusa#x` remembered while there were two installs, and one left: the plain `prusa`. Only
        // when it is exactly one: with several, nothing says which was meant, and another is not
        // picked in its place (the choice then starts from the first, as when nothing was remembered).
        // Every found install counts, the one listed as the user's own included.
        // A slicer remembered by its desktop entry's id from before SolidCraft knew it
        // (`desktop-snapmakerorca`) is that slicer now, on the same terms.
        let base = key.split('#').next().unwrap_or(key);
        let known_as = |s: &slicers::Slicer| {
            let t = s.target();
            s.base_id() == base || (!t.id.is_empty() && slicers::desktop_id(t.name) == key)
        };
        let mut same = self.detected.iter().filter(|s| known_as(s));
        match (same.next(), same.next()) {
            (Some(only), None) => {
                let twin = self.custom.iter().find(|(_, c)| c.command == only.command);
                Some(twin.map_or_else(|| only.id.clone(), |(path, _)| path.clone()))
            }
            _ => None,
        }
    }

    fn entries(&self) -> Vec<Entry> {
        let entry = |key: &String, slicer: &Slicer, user: bool| Entry {
            label: self.names.get(key).cloned().unwrap_or_else(|| slicer.name.clone()),
            key: key.clone(),
            slicer: slicer.clone(),
            user,
        };
        let user = self.custom.iter().map(|(path, s)| entry(path, s, true));
        // A program the user added that is also found is listed once, as theirs (it can be deleted).
        let added = |s: &Slicer| self.custom.iter().any(|(_, c)| c.command == s.command);
        let found = self.detected.iter().filter(|s| !added(s)).map(|s| entry(&s.id, s, false));
        user.chain(found).collect()
    }
}

/// Whether `id` opens this dialog: Save Mesh, or one of the commands that send the bodies to a
/// program.
pub(crate) fn opens(id: &str) -> bool {
    sends(id).is_some()
}

/// Whether `id` sends the bodies to a program (Send to Slicer, Open in EasyPrint, Send to App) or
/// only saves them (Save Mesh); `None` for a command that does not open this dialog.
fn sends(id: &str) -> Option<bool> {
    match id {
        "file.save_mesh" => Some(false),
        "file.send_to_slicer" | "file.open_in_easyprint" | "file.send_to_app" => Some(true),
        _ => None,
    }
}

/// The dialog for `file.save_mesh` or `file.send_to_slicer`, with the choices of last time.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    let open = sends(id)?;
    let apps_on = id == "file.send_to_app";
    let p = &app.preferences;
    let format = FORMATS.iter().position(|f| f.1 == p.save_mesh_format).unwrap_or(0);
    let slicer = match id {
        // The organization's slicer stays, from Open in EasyPrint too.
        _ if open && app.policy.locks("send_slicer") => p.send_slicer.clone(),
        "file.open_in_easyprint" => EASYPRINT.into(),
        "file.send_to_app" => p.send_app.clone(),
        _ if open => p.send_slicer.clone(),
        _ => String::new(),
    };
    let quality = QUALITIES.iter().position(|q| q.1 == p.save_mesh_quality).unwrap_or(0);
    let flat_faces = FLAT_FACES.iter().position(|f| f.1 == p.save_mesh_flat_faces).unwrap_or(0);
    // The folder this design's file was last kept in, if it was (#18311).
    // Only a saved design remembers one: unsaved designs are not told apart by anything but a counter.
    let copy_folder = app.session.path.as_ref().and_then(|path| p.slicer_copy_folders.get(path)).cloned().unwrap_or_default();
    let copy = open && (id == "file.send_to_slicer" || apps_on) && !copy_folder.is_empty();
    let mut threads = ThreadsRow { modeled: p.save_mesh_threads, clearance: p.save_mesh_thread_clearance.clone(), ..ThreadsRow::default() };
    threads.read(app);
    let kind = Kind::SaveMesh(SaveMesh {
        format,
        quality,
        side_by_side: p.save_mesh_side_by_side,
        flat_faces,
        units: 0,
        solids: 0,
        custom: CustomQuality::remembered(app),
        open,
        slicer,
        send_format: String::new(),
        stale: true,
        shown: None,
        copy,
        copy_folder,
        copy_overwrite: p.slicer_copy_overwrite,
        separate: p.slicer_separate_objects,
        app: AppMode { on: apps_on, ..AppMode::default() },
        threads,
    });
    let mut inputs = vec![SelInput::new("Bodies", crate::selection::BODY_OR_FEATURE, true)];
    // The design's only body is the one to export (#13098); with more, nothing says which.
    let only = body_picks(app, false);
    if app.preferences.export_selects_only_body
        && only.len() == 1
        && let Some(input) = inputs.first_mut()
    {
        input.items = only;
    }
    if open {
        inputs.push(SelInput::new("Print face", PLANAR_FACES, true));
    }
    Some((kind, inputs))
}

/// Send to Slicer needs a way to start a program (a browser has none) or a way to reach EasyPrint.
pub fn available(app: &SolveApp) -> bool {
    app.services.pick_program.is_some() || crate::easyprint_ui::available(app)
}

/// Send to App needs a way to start a program (a browser has none) and to choose one to add.
pub fn apps_available(app: &SolveApp) -> bool {
    app.services.pick_program.is_some()
}

/// A slicer that was started alone and is being waited for, off the UI thread, until it can take
/// the file (`Target::ready` in `slicers`). One at a time: a second send while it lasts does nothing.
pub struct SlicerWait {
    done: std::sync::mpsc::Receiver<bool>,
    /// The slicer that was started, found once.
    slicer: slicers::Slicer,
    /// What `file.send_to_slicer` answered when it wrote the file: the file that is sent, not
    /// exported again, however the design has changed since.
    result: Value,
}

/// Look at `ready` on another thread until it says so or `limit` runs out; the answer arrives on the
/// channel.
fn spawn_wait(
    ready: impl FnMut(std::time::Duration) -> bool + Send + 'static,
    limit: std::time::Duration,
    poll: std::time::Duration,
) -> std::sync::mpsc::Receiver<bool> {
    let (tx, rx) = std::sync::mpsc::channel();
    // No thread to wait on: the sender is dropped, and the closed channel reads as no answer.
    let _ = crate::worker::spawn("slicer start wait", move || {
        let _ = tx.send(slicers::wait_until(ready, limit, poll));
    });
    rx
}

/// Run `file.send_to_slicer` and report what happened. A slicer that has to be started first is
/// started and waited for in the background.
fn send_to_slicer(app: &mut SolveApp, params: Value) {
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    if let Some(wait) = &app.slicer_wait {
        // Whatever was picked this time (another slicer, other bodies): nothing else is sent.
        let line = tr!("ui.slicer_still_starting", slicer = &wait.slicer.name);
        app.set_status(line, false);
        return;
    }
    let mut params = params;
    params["single_instance"] = json!(app.preferences.slicer_single_instance);
    params["wait"] = json!("return");
    // The Send to Slicer file name preference names the file; empty, the command names it as before.
    if let Some(name) = crate::export_name::sent(app, params["bodies"][0].as_str()) {
        params["name"] = json!(name);
    }
    let Ok(result) = app.run("file.send_to_slicer", params.clone()) else { return };
    // Waiting for the rebuild: the status line says so, and the file is sent when it runs.
    if crate::file_load::waits_for_rebuild(&result) {
        return;
    }
    after_send(app, params, &result);
}

/// What follows `file.send_to_slicer` once it has run, at once or after the rebuild it waited for.
pub(crate) fn after_send(app: &mut SolveApp, params: Value, result: &Value) {
    if result.get("starting").is_none() {
        return report(app, result);
    }
    begin_wait(app, params, result);
}

/// The command started the slicer on its own (`result.starting`): wait for it in the background.
fn begin_wait(app: &mut SolveApp, params: Value, result: &Value) {
    let name = result.get("starting").and_then(Value::as_str).unwrap_or_default().to_string();
    let path = result.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
    let spec = params["slicer"].as_str().unwrap_or_default().to_string();
    let Some(slicer) = slicers::resolve(&spec) else {
        // Started, but it can't be found again to be sent the file: say so rather than go quiet.
        return not_opened(app, &tr!("ui.slicer_lost", slicer = &name, path = &path), result);
    };
    // Same reading as `slicers::wait_for_ready`: when `busctl` is missing or fails, send; when it is
    // only slow, keep waiting.
    let probe = slicer.clone();
    let done =
        spawn_wait(move |left| probe.is_ready_within(left.min(slicers::PROBE_LIMIT)) != Some(false), slicers::READY_LIMIT, slicers::READY_POLL);
    app.slicer_wait = Some(SlicerWait { done, slicer, result: result.clone() });
    app.set_status(tr!("ui.slicer_starting", slicer = &name), false);
}

/// Per frame: when the slicer being waited for is ready, send the file; when the wait ran out, say so.
pub fn tick_wait(app: &mut SolveApp, ctx: &egui::Context) {
    use std::sync::mpsc::TryRecvError;
    let Some(wait) = app.slicer_wait.as_ref() else { return };
    let ready = match wait.done.try_recv() {
        Err(TryRecvError::Empty) => return ctx.request_repaint_after(std::time::Duration::from_millis(200)),
        Ok(ready) => ready,
        Err(TryRecvError::Disconnected) => false,
    };
    let Some(wait) = app.slicer_wait.take() else { return };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let path = wait.result.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
    if ready && path.is_empty() {
        // Nothing was written to send (the answer had no path): say so, rather than open "".
        over_unread(app, None, |app| app.set_status(tr!("ui.slicer_no_file", slicer = &wait.slicer.name), true));
    } else if ready {
        // The file is already written: open that one, rather than export the design again.
        let mut result = wait.result;
        if let Some(obj) = result.as_object_mut() {
            obj.remove("starting");
            // After a start the file has to reach the instance that is now running, so the flag goes
            // on whatever the preference says (the preference is for a slicer that was already up).
            match wait.slicer.open(&path, true) {
                Ok(()) => obj.insert("slicer".into(), json!(wait.slicer.name)),
                Err(e) => obj.insert("slicer_error".into(), json!(e)),
            };
        }
        over_unread(app, None, |app| report(app, &result));
    } else {
        let said = tr!("ui.slicer_no_response", slicer = &wait.slicer.name, path = &path);
        over_unread(app, None, |app| not_opened(app, &said, &wait.result));
    }
}

/// Open the dialog with `format` (`stl`, `3mf` or `3mf-tagged`) chosen, whatever was used last:
/// File › Export STL… and Export 3MF…. The user can still change it in the dialog. With File ›
/// Export › Visible bodies only ticked, Bodies starts with the bodies the view shows (#26619).
pub fn start_with_format(app: &mut SolveApp, format: &str) {
    app.start("file.save_mesh");
    if app.preferences.export_visible_only {
        let visible = body_picks(app, true);
        if let Some(dialog) = app.dialog.as_mut().filter(|d| matches!(d.kind, Kind::SaveMesh(_)))
            && let Some(input) = dialog.inputs.first_mut()
        {
            input.items = visible;
        }
    }
    // A format the organization set stays: Export STL… opens the dialog with it.
    if !app.policy.locks("save_mesh_format")
        && let Some(index) = FORMATS.iter().position(|f| f.1 == format)
        && let Some(Kind::SaveMesh(k)) = app.dialog.as_mut().map(|d| &mut d.kind)
    {
        k.format = index;
    }
}

/// A popup with the slicer list is open (Delete belongs to it, not to the design's selection).
pub fn popup_open(ctx: &egui::Context) -> bool {
    let frame = ctx.cumulative_frame_nr();
    let at = ctx.data(|d| d.get_temp::<u64>(egui::Id::unique("sc_slicer_popup")));
    at.is_some_and(|n| n + 1 >= frame)
}

/// The icon of an entry as a texture (`None`: no icon could be read).
fn icon(menu: &mut SlicerMenu, ctx: &egui::Context, e: &Entry) -> Option<egui::TextureId> {
    let tex = menu.icons.entry(e.key.clone()).or_insert_with(|| {
        let bytes = e.slicer.icon.as_ref()?.load()?;
        let img = decode(&bytes)?;
        Some(ctx.load_texture(format!("slicer-icon-{}", e.key), img, egui::TextureOptions::LINEAR))
    });
    tex.as_ref().map(egui::TextureHandle::id)
}

/// An icon file (PNG or ICO) as a small square image.
fn decode(bytes: &[u8]) -> Option<egui::ColorImage> {
    const SIDE: u32 = 48;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    let img = image::load_from_memory(bytes).ok()?;
    let small = image::imageops::resize(&img.to_rgba8(), SIDE, SIDE, image::imageops::FilterType::Lanczos3);
    Some(egui::ColorImage::from_rgba_unmultiplied([SIDE as usize, SIDE as usize], small.as_raw()))
}

/// Every body of the design, in model order; with `visible`, only the bodies the viewport shows.
pub(crate) fn body_picks(app: &SolveApp, visible: bool) -> Vec<Sel> {
    let st = crate::open_meshing::session_world(&app.session);
    let shown = |name: &str| !visible || app.session.body_visible(name);
    st.bodies.iter().filter(|b| shown(&b.name)).map(|b| Sel::Body { name: b.name.clone() }).collect()
}

/// Keep the Print face input and the design in step: it holds the print face of each body being
/// sent. A face picked into it becomes the print face of its body, in place of the one it had; a
/// face taken out of it clears its body's. When the bodies change, it shows their print faces.
fn sync_print_face(app: &mut SolveApp, k: &mut SaveMesh, inputs: &mut [SelInput]) {
    let bodies = crate::dialogs::resolve_sel_body_names(
        &app.session.doc,
        &crate::open_meshing::session_world(&app.session),
        crate::selection::items(inputs, 0),
    );
    let Some(input) = inputs.get_mut(1) else { return };
    match k.shown.take() {
        Some((shown_bodies, shown)) if shown_bodies == bodies && shown != input.items => {
            let picked = input.items.clone();
            // New faces first: a body picked anew keeps its new face, and is not then cleared
            // because its old one has left the input.
            let mut done: Vec<String> = Vec::new();
            for face in picked.iter().filter(|f| !shown.contains(f)) {
                let Sel::Face { body, .. } = face else { continue };
                if !bodies.contains(body) {
                    app.set_status(tr!("ui.print_face_body_not_sent"), true);
                } else if !done.contains(body) {
                    crate::print_face_ui::set(app, body, Some(face));
                    done.push(body.clone());
                }
            }
            for face in shown.iter().filter(|f| !picked.contains(f)) {
                let Sel::Face { body, .. } = face else { continue };
                if !done.contains(body) {
                    crate::print_face_ui::set(app, body, None);
                    done.push(body.clone());
                }
            }
        }
        Some(shown) if shown.0 == bodies => {
            k.shown = Some(shown);
            return;
        }
        _ => {}
    }
    let current: Vec<Sel> = bodies.iter().filter_map(|b| crate::print_face_ui::current(app, b)).collect();
    input.items = current.clone();
    k.shown = Some((bodies, current));
}

/// The formats a slicer takes, in [`SEND_FORMATS`] order: what its row of the target table lists.
fn offered_formats(target: Option<&slicers::Target>) -> Vec<(&'static str, &'static str)> {
    SEND_FORMATS.into_iter().filter(|(_, f)| target.is_some_and(|t| t.accepts(f))).collect()
}

/// The format a slicer starts from: the one it was last sent, else its own default, else the first
/// it takes; each only when the slicer takes it.
fn first_format(remembered: Option<&str>, default: &str, offered: &[(&str, &str)]) -> String {
    [remembered, Some(default)]
        .into_iter()
        .flatten()
        .find(|f| offered.iter().any(|o| o.1 == *f))
        .or_else(|| offered.first().map(|o| o.1))
        .unwrap_or("3mf")
        .to_string()
}

/// Preselect the format for the active slicer: the one it was last sent (`remembered`, by the
/// slicer's list key), else its default (#16089). EasyPrint is always sent 3MF.
fn preselect_format(k: &mut SaveMesh, entries: &[Entry], remembered: &BTreeMap<String, String>) {
    if k.slicer == EASYPRINT {
        k.send_format = "3mf".into();
        return;
    }
    let target = entries.iter().find(|e| e.key == k.slicer).map(|e| e.slicer.target());
    // Else the one remembered under its desktop entry's id from before SolidCraft knew it.
    let last = remembered
        .get(&k.slicer)
        .or_else(|| target.filter(|t| !t.id.is_empty()).and_then(|t| remembered.get(&slicers::desktop_id(t.name))))
        .map(String::as_str);
    k.send_format = first_format(last, target.map_or("3mf", |t| t.default_format), &offered_formats(target));
}

/// Send to Slicer's Format row: the formats the chosen slicer takes. A slicer that takes one
/// format only has no row.
fn send_format_row(app: &SolveApp, host: &mut impl ToolBody, k: &mut SaveMesh) {
    let target = app.slicer_menu.entries().into_iter().find(|e| e.key == k.slicer).map(|e| e.slicer.target());
    let offered = offered_formats(target);
    if offered.len() < 2 {
        return;
    }
    let labels: Vec<&str> = offered.iter().map(|f| f.0).collect();
    let mut i = offered.iter().position(|f| f.1 == k.send_format).unwrap_or(0);
    let policy = policy_send_format(format_policy(app), &k.slicer, &app.slicer_menu.entries());
    host.show([Field::accessory(
        "format_policy",
        Accessory::Managed { locked: policy.is_some(), children: vec![Field::choice("sm_format", "Format", &mut i, &labels)] },
    )]);
    if let Some(f) = policy.or_else(|| offered.get(i).map(|f| f.1)) {
        k.send_format = f.to_string();
    }
}

/// The format an organization's MeshExportFormat policy sets, when it is set.
fn format_policy(app: &SolveApp) -> Option<&str> {
    app.policy.locks("save_mesh_format").then_some(app.preferences.save_mesh_format.as_str())
}

/// The format a design is sent to `slicer` in under the MeshExportFormat policy: the policy's,
/// when the slicer takes it. A slicer that does not take it (a resin slicer and 3MF, EasyPrint and
/// STL) keeps its own, as with no policy.
fn policy_send_format(policy: Option<&str>, slicer: &str, entries: &[Entry]) -> Option<&'static str> {
    let policy = policy?;
    if slicer == EASYPRINT {
        return None;
    }
    let target = entries.iter().find(|e| e.key == slicer).map(|e| e.slicer.target());
    offered_formats(target).into_iter().map(|f| f.1).find(|f| *f == policy)
}

/// Preselect the active slicer's format ([`preselect_format`]), the policy's when it sets one the
/// slicer takes.
fn preselect(app: &SolveApp, k: &mut SaveMesh) {
    let entries = app.slicer_menu.entries();
    preselect_format(k, &entries, &app.preferences.send_formats);
    if let Some(f) = policy_send_format(format_policy(app), &k.slicer, &entries) {
        k.send_format = f.to_string();
    }
}

/// Refresh installed slicers on opening and consume a custom-program selection once.
fn prepare_menu(app: &mut SolveApp, k: &mut SaveMesh) {
    if k.stale {
        // Look at the machine once per opening, then settle on a slicer that exists.
        k.stale = false;
        app.slicer_menu.picked = None;
        // A folder chosen for another opening is not this one's.
        app.slicer_menu.picked_folder = None;
        app.slicer_menu.refresh(&app.preferences.custom_slicers);
        let entries = app.slicer_menu.entries();
        let easyprint = crate::easyprint_ui::available(app);
        k.slicer = if app.policy.locks("send_slicer") {
            // The organization's slicer, the install of it when there is one, never another in its place.
            let base = app.preferences.send_slicer.clone();
            app.slicer_menu
                .key_for(&base)
                .or_else(|| entries.iter().find(|e| !e.user && e.slicer.base_id() == base).map(|e| e.key.clone()))
                .unwrap_or(base)
        } else if easyprint && k.slicer == EASYPRINT {
            EASYPRINT.into()
        } else {
            app.slicer_menu
                .key_for(&k.slicer)
                .or_else(|| entries.first().map(|e| e.key.clone()))
                .or_else(|| easyprint.then(|| EASYPRINT.to_string()))
                .unwrap_or_default()
        };
        preselect(app, k);
    }

    if let Some(path) = app.slicer_menu.picked.take() {
        match add_custom(app, &path) {
            Ok(()) => {
                k.slicer = path;
                preselect(app, k);
            }
            Err(e) => app.set_status(e, true),
        }
    }
}

/// Register installed slicer icons for desktop catalogue rows.
pub(crate) fn prepare_images(ctx: &egui::Context, app: &mut SolveApp, k: &mut SaveMesh) {
    // Add app uses the same picker. Leave its answer for the app form.
    if !k.open || k.app.on {
        return;
    }
    prepare_menu(app, k);
    for entry in app.slicer_menu.entries() {
        if let Some(texture) = icon(&mut app.slicer_menu, ctx, &entry) {
            register_image(ctx, &format!("slicer:{}", entry.key), texture);
        }
    }
}

/// The rows after the Bodies input; true when Enter was pressed in a field.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut SaveMesh, inputs: &mut [SelInput]) -> bool {
    if k.open {
        sync_print_face(app, k, inputs);
    }
    // One row each: the two side by side do not fit the dialog's width.
    let (mut all, mut visible) = (false, false);
    host.show([
        Field::action("all_bodies", "ui.save_mesh.select_all_bodies", true, &mut all),
        Field::action("visible_bodies", "ui.save_mesh.select_visible_bodies", true, &mut visible),
    ]);
    if (all || visible)
        && let Some(input) = inputs.first_mut()
    {
        input.items = body_picks(app, visible);
    }
    if !k.open {
        // An organization's MeshExportFormat and MeshExportQuality policies set these.
        // Greyed out and noted; a pick in a locked row changes nothing.
        let (format_locked, quality_locked) = (app.policy.locks("save_mesh_format"), app.policy.locks("save_mesh_quality"));
        let (mut format, mut quality) = (k.format, k.quality);
        let flat_labels = FLAT_FACES.map(|f| f.0);
        host.show([
            Field::accessory(
                "format_policy",
                Accessory::Managed {
                    locked: format_locked,
                    children: vec![Field::choice("sm_format", "Format", &mut format, &FORMATS.map(|f| f.0))],
                },
            ),
            Field::accessory(
                "quality_policy",
                Accessory::Managed {
                    locked: quality_locked,
                    children: vec![Field::choice("sm_quality", "Quality", &mut quality, &QUALITIES.map(|q| q.0))],
                },
            ),
        ]);
        if !format_locked {
            k.format = format;
        }
        if !quality_locked {
            k.quality = quality;
        }
        // Under the quality they belong to.
        let enter = custom_rows(host, k);
        host.show([
            Field::choice("sm_flat_faces", "ui.save_mesh.flat_faces", &mut k.flat_faces, &flat_labels).with_help(tr!("ui.save_mesh.flat_faces_tip"))
        ]);
        if matches!(FORMATS.get(k.format).map(|f| f.1), Some("stl" | "obj")) {
            let unit_labels = MESH_UNITS.map(|u| u.0);
            let all_groupings = MESH_GROUPINGS.map(|g| g.0);
            let has_named = app.session.named_face_selections().next().is_some();
            if !has_named && k.solids >= 2 {
                k.solids = 0;
            }
            let grouping_labels = if has_named { &all_groupings[..] } else { &all_groupings[..2] };
            host.show([
                Field::choice("sm_units", "ui.save_mesh.units", &mut k.units, &unit_labels),
                Field::choice("sm_grouping", "ui.save_mesh.grouping", &mut k.solids, grouping_labels).with_help(tr!("ui.save_mesh.grouping_tip")),
            ]);
        }
        // An OBJ is not printed, so the command does not take it there.
        if !matches!(FORMATS.get(k.format).map(|f| f.1), Some("obj")) {
            host.show([
                Field::toggle("side_by_side", tr!("ui.save_mesh_side_by_side"), &mut k.side_by_side).with_help(tr!("ui.save_mesh_side_by_side_help"))
            ]);
        }
        return enter | thread_rows(app, host, k);
    }
    if k.app.on {
        return app_rows(app, host, k);
    }
    prepare_menu(app, k);
    let locked = app.policy.locks("send_slicer");
    slicer_combo(app, host, k, locked);
    if k.slicer != EASYPRINT {
        send_format_row(app, host, k);
        // A placed component's bodies go as one object, where they are to each other (#27495);
        // this sends each as its own, for a slicer to arrange apart (#35939). Only a 3MF has objects.
        if k.send_format.is_empty() || k.send_format.starts_with("3mf") {
            host.show([Field::toggle("separate", tr!("ui.send_separate_objects"), &mut k.separate).with_help(tr!("ui.send_separate_objects_help"))]);
        }
    }
    let enter = thread_rows(app, host, k);
    // A browser has no folder dialog, and EasyPrint keeps no file.
    if k.slicer != EASYPRINT && app.services.pick_folder.is_some() {
        copy_rows(app, host, k);
    }
    enter
}

/// How the file shows the design's cosmetic threads (#24613): as the design does, or modeled in the
/// file only, each moved away from its material by a clearance. A design without any has no such
/// rows. True when Enter was pressed in the clearance.
fn thread_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut SaveMesh) -> bool {
    let row = &mut k.threads;
    row.read(app);
    if row.cosmetic == 0 {
        return false;
    }
    let mut shown = usize::from(row.modeled);
    let choices = [tr!("ui.save_mesh.threads_design"), tr!("ui.save_mesh.threads_modeled")];
    host.show([Field::choice("sm_threads", "ui.save_mesh.threads", &mut shown, &choices)]);
    row.modeled = shown == 1;
    if !row.modeled {
        return false;
    }
    let enter = host.show([Field::expr("sm_thread_clearance", "ui.thread_clearance", &mut row.clearance, "")]);
    let note = tr!("ui.save_mesh.threads_note", count = &row.cosmetic.to_string());
    host.show([Field::hint("sm_threads_note", &note)]);
    row.read(app);
    enter
}

/// The tolerance and the curved faces choice, while the quality is Custom; true when Enter was
/// pressed in the tolerance.
fn custom_rows(host: &mut impl ToolBody, k: &mut SaveMesh) -> bool {
    if !custom_quality(k) {
        return false;
    }
    let labels = CURVED_FACES.map(|f| f.0);
    host.show([
        Field::positive("sm_tolerance", tr!("ui.save_mesh.tolerance"), &mut k.custom.tolerance, "")
            .with_quantity(Quantity::Length)
            .with_help(tr!("ui.save_mesh.tolerance_tip")),
        Field::choice("sm_curved_faces", "ui.save_mesh.curved_faces", &mut k.custom.curved_faces, &labels)
            .with_help(tr!("ui.save_mesh.curved_faces_tip")),
    ])
}

/// Save As Mesh with the Custom quality chosen.
fn custom_quality(k: &SaveMesh) -> bool {
    !k.open && QUALITIES.get(k.quality).is_some_and(|q| q.1 == CUSTOM_QUALITY)
}

/// Keep the file in a folder of the user's (#18311): the choice, the folder, and whether each send
/// replaces the file or adds a version.
fn copy_rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut SaveMesh) {
    host.show([Field::toggle("copy", tr!("ui.send_copy_keep"), &mut k.copy)]);
    if !k.copy {
        return;
    }
    if let Some(folder) = app.slicer_menu.picked_folder.take() {
        k.copy_folder = folder;
    }
    let mut choose = false;
    host.show([
        Field::value("folder", tr!("ui.send_copy_folder"), &k.copy_folder).with_help(&k.copy_folder),
        Field::action("choose_folder", tr!("ui.send_copy_choose"), !app.file_picker_busy(), &mut choose),
        Field::toggle("replace", tr!("ui.send_copy_replace"), &mut k.copy_overwrite),
    ]);
    if choose {
        app.pick_folder(&k.copy_folder, |app, path| app.slicer_menu.picked_folder = path);
    }
}

fn slicer_combo(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut SaveMesh, locked: bool) {
    const CUSTOM: &str = "action:choose_custom_slicer";
    let entries = app.slicer_menu.entries();
    let mut items = Vec::new();
    for entry in &entries {
        let image_key = format!("slicer:{}", entry.key);
        // The whole name and where the program is: a name in the list can be cut short.
        let name_and_path = format!("{}\n{}", entry.label, entry.slicer.program());
        let tip = if entry.user { tr!("ui.slicer_delete_tip", program = &name_and_path) } else { name_and_path };
        items.push(CatalogItem {
            key: entry.key.clone(),
            label: entry.label.clone(),
            tip,
            removable: entry.user,
            target: format!("dialog:Slicer:{}", entry.label),
            color: None,
            image: Some(image_key),
        });
    }
    if crate::easyprint_ui::available(app) {
        items.push(CatalogItem {
            key: EASYPRINT.into(),
            label: tr!("ui.easyprint_row").into(),
            tip: String::new(),
            removable: false,
            target: "dialog:Slicer:EasyPrint".into(),
            color: None,
            image: None,
        });
    }
    if app.services.pick_program.is_some() {
        items.push(CatalogItem {
            key: CUSTOM.into(),
            label: solidcraft_ui_text::tr_label("Custom…").into(),
            tip: tr!("ui.custom_program_tip").into(),
            removable: false,
            target: "dialog:Slicer:Custom".into(),
            color: None,
            image: None,
        });
    }
    let (mut chosen, mut delete, mut open) = (None, None, false);
    let picker = Field::accessory(
        "sm_slicer",
        Accessory::Catalog {
            label: "Slicer",
            current: &k.slicer,
            placeholder: solidcraft_ui_text::tr_label("No slicer found"),
            items,
            selected: &mut chosen,
            removed: &mut delete,
            open: &mut open,
        },
    )
    .enabled(!app.file_picker_busy());
    host.show([Field::accessory("slicer_policy", Accessory::Managed { locked, children: vec![picker] })]);
    if open {
        host.popup_visible("sc_slicer_popup");
    }
    let pick_custom = chosen.as_deref() == Some(CUSTOM);
    let chosen = chosen.filter(|key| key != CUSTOM);
    if let Some(key) = chosen
        && k.slicer != key
    {
        k.slicer = key;
        preselect(app, k);
    }
    if let Some(key) = delete {
        app.preferences.custom_slicers.retain(|p| *p != key);
        let next = app.slicer_menu.remove_custom(&app.preferences.custom_slicers, &key);
        if k.slicer == key {
            k.slicer = next.unwrap_or_default();
            preselect(app, k);
        }
    }
    if pick_custom {
        // Closing the file dialog without a program leaves the choice as it was.
        app.pick_program("Choose your slicer", |app, path| app.slicer_menu.picked = path);
    }
}

/// Put a program the user picked at the top of the list (and keep it).
fn add_custom(app: &mut SolveApp, path: &str) -> Result<(), String> {
    if slicers::custom(path).is_none() {
        return Err(tr!("ui.not_a_program", path = path));
    }
    let list = &mut app.preferences.custom_slicers;
    list.retain(|p| p != path);
    list.insert(0, path.to_string());
    list.truncate(MAX_CUSTOM);
    app.slicer_menu.set_custom(&app.preferences.custom_slicers);
    Ok(())
}

/// What the Save (or Send) button asks `file.save_mesh` or `file.send_to_slicer` to do; Save is
/// without the file name.
pub fn commands(k: &SaveMesh, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let names = crate::selection::items(inputs, 0).body_names();
    commands_for_names(&Document::default(), k, names)
}

/// [`commands`] resolving any upstream feature picks in `inputs[0]` against the active design.
pub fn commands_in(app: &SolveApp, k: &SaveMesh, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let names = crate::dialogs::resolve_sel_body_names(
        &app.session.doc,
        &crate::open_meshing::session_world(&app.session),
        crate::selection::items(inputs, 0),
    );
    commands_for_names(&app.session.doc, k, names)
}

fn commands_for_names(doc: &Document, k: &SaveMesh, names: Vec<String>) -> Result<Vec<(String, Value)>, String> {
    let format = FORMATS.get(k.format).map_or("stl", |f| f.1);
    let mut p = json!({ "format": format });
    // Standard and Shaped are the command's own defaults, so they are left out. Sending has no
    // quality row.
    if custom_quality(k) {
        p["chord"] = json!(k.custom.chord(doc)?);
        if let Some((_, curved)) = CURVED_FACES.get(k.custom.curved_faces).filter(|_| k.custom.curved_faces > 0) {
            p["curved_faces"] = json!(curved);
        }
    } else if let Some((_, quality)) = QUALITIES.get(k.quality).filter(|_| k.quality > 0 && !k.open) {
        p["quality"] = json!(quality);
    }
    // Shaped is the command's own default too.
    if let Some((_, flat)) = FLAT_FACES.get(k.flat_faces).filter(|_| k.flat_faces > 0 && !k.open) {
        p["flat_faces"] = json!(flat);
    }
    if !k.open && matches!(format, "stl" | "obj") {
        if let Some((_, unit)) = MESH_UNITS.get(k.units).filter(|_| k.units > 0) {
            p["units"] = json!(unit);
        }
        if let Some((_, solids)) = MESH_GROUPINGS.get(k.solids).filter(|_| k.solids > 0) {
            p["solids"] = json!(solids);
            if *solids == "named" {
                p["named_selections"] = json!(true);
            }
        }
    }
    // A copy of the design file takes the whole design, so it needs no bodies.
    let design_copy = k.app.on && k.app.format == "sc";
    if names.is_empty() && !design_copy {
        return Err(tr!("ui.save_mesh_pick_bodies").into());
    }
    if k.app.on {
        // The Add app… form is open: Send would start the app chosen before it and drop the form.
        if k.app.adding.is_some() {
            return Err(tr!("ui.send_app_adding").into());
        }
        if k.slicer.is_empty() {
            return Err(tr!("ui.send_app_none").into());
        }
        let mut p = json!({ "target": k.slicer });
        if !k.app.format.is_empty() {
            p["format"] = json!(k.app.format);
        }
        if !design_copy {
            p["bodies"] = json!(names);
            k.threads.add_to(&mut p)?;
        }
        if k.copy {
            if k.copy_folder.trim().is_empty() {
                return Err(tr!("ui.send_copy_no_folder").into());
            }
            p["copy_to"] = json!(k.copy_folder);
            if k.copy_overwrite {
                p["copy_overwrite"] = json!(true);
            }
        }
        return Ok(vec![("file.send_to_app".into(), p)]);
    }
    p["bodies"] = json!(names);
    k.threads.add_to(&mut p)?;
    if k.open {
        if k.slicer.is_empty() {
            return Err(tr!("ui.save_mesh_no_slicer_open").into());
        }
        if k.slicer == EASYPRINT {
            p["format"] = json!("3mf");
            return Ok(vec![("file.open_in_easyprint".into(), p)]);
        }
        p["format"] = json!(if k.send_format.is_empty() { "3mf" } else { k.send_format.as_str() });
        p["slicer"] = json!(k.slicer);
        if k.separate && (k.send_format.is_empty() || k.send_format.starts_with("3mf")) {
            p["objects"] = json!("body");
        }
        if k.copy {
            if k.copy_folder.trim().is_empty() {
                return Err(tr!("ui.send_copy_no_folder").into());
            }
            p["copy_to"] = json!(k.copy_folder);
            if k.copy_overwrite {
                p["copy_overwrite"] = json!(true);
            }
        }
        return Ok(vec![("file.send_to_slicer".into(), p)]);
    }
    if k.side_by_side && format != "obj" {
        p["side_by_side"] = json!(true);
    }
    Ok(vec![("file.save_mesh".into(), p)])
}

/// Save and Send need at least one body.
pub fn ready(inputs: &[SelInput]) -> bool {
    let items = crate::selection::items(inputs, 0);
    !items.body_names().is_empty() || !crate::dialogs::sel_feature_ids(items).is_empty()
}

/// [`ready`] for the dialog as it is: a copy of the design file sent to an app needs no body.
pub fn ready_for(k: &SaveMesh, inputs: &[SelInput]) -> bool {
    if k.app.on && k.app.adding.is_some() {
        return false;
    }
    (k.app.on && k.app.format == "sc") || ready(inputs)
}

/// The command the dialog is for: its name is the dialog's title.
pub fn command_id(k: &SaveMesh) -> &'static str {
    if k.app.on {
        "file.send_to_app"
    } else if k.open {
        "file.send_to_slicer"
    } else {
        "file.save_mesh"
    }
}

/// The button's label: Save, or Send when the file goes to a slicer.
pub fn button(k: &SaveMesh) -> &'static str {
    if k.open { "Send" } else { "Save" }
}

/// Remember a Send's choices for the next Send window, each through
/// [`crate::prefs::remember_send_choice`] (the slicer through
/// [`crate::prefs::remember_send_slicer`], which also marks one the person picked as their choice
/// for a policy), so a Send while Preferences is open keeps them through its Cancel (#36109 review).
pub(crate) fn remember_choices(app: &mut SolveApp, k: &SaveMesh) {
    if k.app.on {
        crate::prefs::remember_send_choice(app, |p| p.send_app.clone_from(&k.slicer));
    } else {
        if !app.policy.locks("send_slicer") {
            crate::prefs::remember_send_slicer(app, &k.slicer);
        }
        // A format the organization set is not the user's pick, so it is not remembered as one.
        if k.slicer != EASYPRINT
            && !k.send_format.is_empty()
            && policy_send_format(format_policy(app), &k.slicer, &app.slicer_menu.entries()).is_none()
        {
            crate::prefs::remember_send_choice(app, |p| {
                p.send_formats.insert(k.slicer.clone(), k.send_format.clone());
            });
        }
    }
    if !k.app.on && k.slicer == EASYPRINT {
        return;
    }
    // The folder is remembered for a saved design; turned off, it is forgotten.
    if let Some(key) = app.session.path.clone() {
        crate::prefs::remember_send_choice(app, |p| {
            if k.copy {
                p.slicer_copy_folders.insert(key.clone(), k.copy_folder.clone());
            } else {
                p.slicer_copy_folders.remove(&key);
            }
        });
    }
    if k.copy {
        crate::prefs::remember_send_choice(app, |p| p.slicer_copy_overwrite = k.copy_overwrite);
    }
    if !k.app.on {
        crate::prefs::remember_send_choice(app, |p| p.slicer_separate_objects = k.separate);
    }
}

/// Save: ask for a file name and write the file. Send: write it to the slicer folder and start the
/// slicer with it, with no file dialog.
pub fn run(app: &mut SolveApp, k: &SaveMesh, inputs: &[SelInput]) -> Result<(), String> {
    let (_, params) = commands_in(app, k, inputs)?.into_iter().next().ok_or("nothing to save")?;
    // A design without cosmetic threads showed no choice, so the last one made stays.
    if k.threads.cosmetic > 0 {
        // Kept as a Send's other choices are: Cancel in an open Preferences does not take it back.
        crate::prefs::remember_send_choice(app, |p| {
            p.save_mesh_threads = k.threads.modeled;
            p.save_mesh_thread_clearance.clone_from(&k.threads.clearance);
        });
    }
    if k.open {
        // Before the send is tried: what was picked here is kept for the next Send window also
        // when this send is refused (a slicer still starting) or fails, as it always was. It was
        // picked in this window, so Cancel in Preferences, which undoes the edits made there,
        // keeps it too.
        remember_choices(app, k);
        if !k.app.on && k.slicer == EASYPRINT {
            crate::easyprint_ui::request(app, params);
        } else if k.app.on {
            send_to_app(app, params);
        } else {
            send_to_slicer(app, params);
        }
        return Ok(());
    }
    let (format, ext) = FORMATS.get(k.format).map_or(("stl", "stl"), |f| (f.1, f.2));
    let bodies = crate::dialogs::resolve_sel_body_names(
        &app.session.doc,
        &crate::open_meshing::session_world(&app.session),
        crate::selection::items(inputs, 0),
    );
    let default_name = crate::export_name::default_for_bodies(app, &bodies);
    let name = crate::export_name::offered(app, bodies.first().map(String::as_str), &default_name);
    if !app.policy.locks("save_mesh_format") {
        app.preferences.save_mesh_format = format.into();
    }
    if !app.policy.locks("save_mesh_quality") {
        app.preferences.save_mesh_quality = QUALITIES.get(k.quality).map_or("standard", |q| q.1).into();
        // As the command got it: in mm, whatever the design's unit and the text typed.
        if let Some(mm) = params.get("chord").and_then(Value::as_f64) {
            app.preferences.save_mesh_tolerance = mm;
            app.preferences.save_mesh_curved_faces = CURVED_FACES.get(k.custom.curved_faces).map_or("shaped", |f| f.1).into();
        }
    }
    crate::prefs::remember_send_choice(app, |p| p.save_mesh_side_by_side = k.side_by_side);
    app.preferences.save_mesh_flat_faces = FLAT_FACES.get(k.flat_faces).map_or("shaped", |f| f.1).into();
    // The file dialog answers later; the dialog closes meanwhile, as for every export.
    app.pick_save(&format!("{name}.{ext}"), &[ext], move |app, path| {
        if let Some(path) = path {
            save(app, params, &path);
        }
    });
    Ok(())
}

/// Queue the mesh export after the save picker has returned its destination.
fn save(app: &mut SolveApp, params: Value, path: &str) {
    // Runs from the file picker's answer, outside the frame's language scope.
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let Value::Object(options) = params else { return };
    let mut request = crate::file_load::Request::new(path, crate::file_load::Kind::ExportMesh);
    request.options = options;
    #[cfg(not(target_arch = "wasm32"))]
    let _ = crate::file_load::queue(app, request);
    #[cfg(target_arch = "wasm32")]
    let _ = crate::file_load::begin_request(app, request);
}

/// What a reply says of the threads modeled for the file (#24613), for the end of the status line:
/// how many of the design's, whichever bodies went into the file, then a line for each that went in otherwise than asked for, which must not go unread.
/// Empty when none were asked for. A body left out has its own words (`skipped`), and what the
/// export says of its mesh, face by face, is not for the status line.
pub(crate) fn thread_lines(result: &Value) -> (String, bool) {
    let Some(count) = result.get("modelled_threads").and_then(Value::as_u64) else { return Default::default() };
    let mut lines = format!("\n{}", tr!("ui.save_mesh.threads_written", count = &count.to_string()));
    let mut unread = false;
    for warning in solidcraft_engine::thread_warnings(result) {
        unread = true;
        lines.push('\n');
        lines.push_str(&thread_line(warning));
    }
    (lines, unread)
}

/// A warning of a reply in the user's language when it is about a thread modeled in the file, else as it is.
fn thread_line(warning: &str) -> String {
    use solidcraft_engine::{ThreadNote, ThreadReason};
    let reason = |why: ThreadReason<'_>| match why {
        ThreadReason::Failed(e) => tr!("ui.save_mesh.threads_failed", error = &crate::i18n::tr_diagnostic(e)),
        ThreadReason::Breaks(features) => tr!("ui.save_mesh.threads_break", features = features),
        ThreadReason::Says(why) => crate::i18n::tr_diagnostic(why),
    };
    match solidcraft_engine::thread_note(warning) {
        Some(ThreadNote::OwnSize(thread, why)) => tr!("ui.save_mesh.threads_own_size", thread = thread, reason = &reason(why)),
        Some(ThreadNote::Cosmetic(thread, why)) => tr!("ui.save_mesh.threads_cosmetic", thread = thread, reason = &reason(why)),
        Some(ThreadNote::TappedHoles(holes)) => tr!("ui.save_mesh.threads_tapped", holes = holes),
        None => warning.to_string(),
    }
}

/// The status line for a file whose slicer or app would not start, because of `error`.
fn not_started(app: &mut SolveApp, error: &str, result: &Value) {
    not_opened(app, &crate::i18n::tr_diagnostic(error), result);
}

/// The status line for a file that no program has open, `said` (in the user's language) naming why. The file is there to
/// be opened by hand, so its threads are named, and one that went in otherwise than asked for must not go unread.
fn not_opened(app: &mut SolveApp, said: &str, result: &Value) {
    let (threads, unread) = thread_lines(result);
    let line = format!("{said}{threads}");
    if unread { app.set_localized_status_sticky(line) } else { app.set_localized_status(line, true) }
}

/// The status line after a save or a send.
pub(crate) fn report(app: &mut SolveApp, result: &Value) {
    let path = crate::display_user_path(result.get("path").and_then(Value::as_str).unwrap_or_default());
    let skipped = result.get("skipped").and_then(Value::as_array).map_or(Vec::new(), |a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>());
    // Bodies left out of the file: said plainly, naming each one, in a warning that stays until it is dismissed.
    let skipped_suffix = if skipped.is_empty() { String::new() } else { format!("\n{}", tr!("ui.export_skipped", bodies = &skipped.join(", "))) };
    let (threads, unread) = thread_lines(result);
    let say = |app: &mut SolveApp, line: String| {
        let line = format!("{line}{threads}");
        if skipped.is_empty() && !unread { app.set_localized_status(line, false) } else { app.set_localized_status_sticky(line) }
    };
    // The slicer's own one-window setting is off, so it opens each file in a new window: name the
    // setting (#22558), whichever way the file went.
    let one_window = |line: String, s: &str| match result.get("one_window_setting").and_then(Value::as_str) {
        Some(setting) => format!("{line}. {}", tr!("ui.slicer_one_window_off", slicer = s, setting = setting)),
        None => line,
    };
    match result.get("slicer_error").and_then(Value::as_str) {
        Some(e) => not_started(app, e, result),
        None => match result.get("slicer").and_then(Value::as_str) {
            // A file kept in the user's folder: say where, and skip the hint about the slicer's own folder.
            Some(s) if result.get("copy").and_then(Value::as_bool) == Some(true) => {
                let line = one_window(tr!("ui.sent_to_slicer_saved", slicer = s, path = path), s);
                say(app, line);
            }
            Some(s) => {
                let mut line = match (result.get("numbered").and_then(Value::as_bool), std::path::Path::new(path).file_name()) {
                    (Some(true), Some(file)) => tr!("ui.sent_to_slicer_copy", slicer = s, file = &file.to_string_lossy()),
                    _ => tr!("ui.sent_to_slicer", slicer = s),
                };
                if !skipped_suffix.is_empty() {
                    line.push_str(&skipped_suffix);
                }
                // Said once: sending the same bodies again overwrites the file the slicer has open.
                if result.get("numbered").is_some() && !std::mem::replace(&mut app.preferences.slicer_resend_hint_seen, true) {
                    line = format!("{line}. {}", tr!("ui.slicer_resend_hint"));
                }
                if result.get("stl_fallback").and_then(Value::as_bool) == Some(true) {
                    line = format!("{line}. {}", tr!("ui.slicer_stl_fallback"));
                }
                say(app, one_window(line, s));
            }
            None => {
                let mut line = tr!("ui.saved_to", path = path);
                // A part left out of the rows is said plainly, and stays until it is dismissed: the size
                // would not cover it.
                let warnings = result.get("warnings").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
                let warned = |of: &str| -> Vec<&str> { warnings.iter().filter_map(Value::as_str).filter(|w| w.contains(of)).collect() };
                let left = warned("not laid out");
                // The rows also turn each part onto its print face: one that kept its way up is named too.
                // Also when the rows were refused as a whole, and the reply has no size of them.
                let asked = !left.is_empty() || result.get("side_by_side").is_some();
                let lying = if asked { warned("was exported as it lies") } else { Vec::new() };
                if !left.is_empty() {
                    line = format!("{line}{skipped_suffix}\n{}", [left, lying].concat().join("\n"));
                    app.set_localized_status_sticky(line);
                    return;
                }
                // How much of the printer's bed the parts laid out side by side take.
                if let Some(laid) = result.get("side_by_side") {
                    let size = |key: &str| crate::prefs::show_mm(app, laid.get(key).and_then(Value::as_f64).unwrap_or_default(), 1);
                    line = format!("{line}. {}", tr!("ui.save_mesh_laid_out", width = &size("width"), depth = &size("depth")));
                }
                line.push_str(&skipped_suffix);
                if !lying.is_empty() {
                    app.set_localized_status_sticky(format!("{line}\n{}", lying.join("\n")));
                    return;
                }
                say(app, line);
            }
        },
    }
}

/// The rows of Send to App: the apps the user added, Add app… and Remove, the format, the folder to
/// keep a copy in. Or, while Add app… is open, its form. True when Enter was pressed in a field.
fn app_rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut SaveMesh) -> bool {
    if k.stale {
        k.stale = false;
        app.slicer_menu.picked = None;
        app.slicer_menu.picked_folder = None;
        // Settle on an app that exists.
        if !app.preferences.app_targets.iter().any(|t| t.id == k.slicer) {
            k.slicer = app.preferences.app_targets.first().map(|t| t.id.clone()).unwrap_or_default();
        }
        preselect_app_format(app, k);
    }
    if k.app.adding.is_some() {
        add_app_rows(app, host, k);
        return false;
    }
    let targets = app.preferences.app_targets.clone();
    let label = tr!("ui.send_app_label");
    if targets.is_empty() {
        host.show([Field::value("sm_app", label, ""), Field::hint("send_app_note", tr!("ui.send_app_none"))]);
    } else {
        let names: Vec<&str> = targets.iter().map(|t| t.name.as_str()).collect();
        let mut at = targets.iter().position(|t| t.id == k.slicer).unwrap_or(0);
        host.show([Field::choice("sm_app", label, &mut at, &names)]);
        if let Some(chosen) = targets.get(at).filter(|t| t.id != k.slicer) {
            k.slicer = chosen.id.clone();
            preselect_app_format(app, k);
        }
    }
    let chosen = targets.iter().find(|t| t.id == k.slicer);
    let mut add = false;
    host.show([Field::action("sm_app_add", tr!("ui.send_app_add"), !app.file_picker_busy(), &mut add)]);
    if add {
        k.app.adding = Some(AddApp::default());
    }
    // Remove on a row of its own: beside Add app… it is cut off in a long language.
    if let Some(t) = chosen {
        let mut remove = false;
        let tip = tr!("ui.send_app_remove_tip", app = &t.name);
        host.show([Field::action("sm_app_remove", tr!("ui.send_app_remove"), true, &mut remove).with_help(&tip)]);
        if remove {
            remove_app(app, k, &t.id);
        }
    }
    let Some(t) = chosen.filter(|t| app.preferences.app_targets.iter().any(|a| a.id == t.id)) else { return false };
    if apps::resolved(t).is_none() {
        host.show([Field::hint("send_app_note", &tr!("ui.send_app_missing", program = &t.program))]);
    }
    let offered: Vec<&(&str, &str)> = APP_FORMATS.iter().filter(|f| t.accepts(f.1)).collect();
    let labels: Vec<&str> = offered.iter().map(|f| f.0).collect();
    let mut at = offered.iter().position(|f| f.1 == k.app.format).unwrap_or(0);
    host.show([Field::choice("sm_app_format", "Format", &mut at, &labels)]);
    if let Some(f) = offered.get(at) {
        k.app.format = f.1.to_string();
    }
    let enter = if k.app.format == "sc" { host.show([Field::hint("send_app_note", tr!("ui.send_app_sc_note"))]) } else { thread_rows(app, host, k) };
    // A browser has no folder dialog.
    if app.services.pick_folder.is_some() {
        copy_rows(app, host, k);
    }
    enter
}

/// The chosen app's own default format becomes the choice.
fn preselect_app_format(app: &SolveApp, k: &mut SaveMesh) {
    if let Some(t) = app.preferences.app_targets.iter().find(|t| t.id == k.slicer) {
        k.app.format = t.default_format.clone();
    }
}

/// The Add app… form: the program, its name, the arguments (one per line) and the formats.
fn add_app_rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut SaveMesh) {
    let Some(mut form) = k.app.adding.take() else { return };
    if let Some(path) = app.slicer_menu.picked.take() {
        if form.name.trim().is_empty() {
            form.name = slicers::custom(&path).map(|s| s.name).unwrap_or_default();
        }
        form.program = path;
    }
    let mut choose = false;
    host.show([Field::labeled_action("sm_app_program", tr!("ui.send_app_program"), tr!("ui.send_app_choose"), !app.file_picker_busy(), &mut choose)]);
    if choose {
        app.pick_program(tr!("ui.send_app_pick_title"), |app, path| app.slicer_menu.picked = path);
    }
    // The path on a line of its own: the row beside the button is too narrow for it.
    if !form.program.is_empty() {
        host.show([Field::value("send_app_program", "", &form.program)]);
    }
    let mut changed = false;
    host.show([
        Field::text("sm_app_name", tr!("ui.send_app_name"), &mut form.name, ""),
        Field::content(
            "sm_app_args",
            crate::tool_form::Content::Multiline {
                label: tr!("ui.send_app_args"),
                value: &mut form.args,
                rows: 3,
                limit: usize::MAX,
                changed: &mut changed,
            },
        ),
        Field::hint("send_app_note", template!("ui.send_app_args_hint")),
    ]);
    let labels: Vec<&str> = APP_FORMATS.iter().map(|f| f.0).collect();
    // The command this makes, with sample values, before it is added.
    let args: Vec<String> = form.args.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
    let sample = apps::preview(&form.program, &args, APP_FORMATS.get(form.default).map_or("3mf", |f| f.1))
        .unwrap_or_else(|why| tr!("ui.send_app_refused", why = &why));
    host.show([
        Field::value("send_app_sample", "", &format!("{}: {sample}", tr!("ui.send_app_command"))),
        Field::choice("sm_app_default", tr!("ui.send_app_default_format"), &mut form.default, &labels),
    ]);
    let default = form.default;
    for (i, (label, _)) in APP_FORMATS.iter().enumerate() {
        if let Some(takes) = form.takes.get_mut(i) {
            // The default format is always one it takes.
            if i == default {
                *takes = true;
            }
            let id = format!("sm_app_takes_{i}");
            let heading = if i == 0 { tr!("ui.send_app_takes") } else { "" };
            host.show([Field::accessory(&id, Accessory::CheckRow { label: heading, items: vec![(label, takes)] }).enabled(i != default)]);
        }
    }
    let (mut add, mut cancel) = (false, false);
    host.show([
        Field::action("sm_app_ok", tr!("ui.send_app_ok"), true, &mut add),
        Field::action("sm_app_cancel", tr!("ui.send_app_cancel"), true, &mut cancel),
    ]);
    if cancel {
        return;
    }
    if add {
        match add_app(app, k, &form) {
            Ok(()) => return,
            Err(e) => app.set_status(e, true),
        }
    }
    k.app.adding = Some(form);
}

/// Keep the program the user filled in as a new app, first in the list, and choose it.
fn add_app(app: &mut SolveApp, k: &mut SaveMesh, form: &AddApp) -> Result<(), String> {
    if form.program.trim().is_empty() {
        return Err(tr!("ui.send_app_no_program").into());
    }
    if slicers::custom(&form.program).is_none() {
        return Err(tr!("ui.not_a_program", path = &form.program));
    }
    let refused = |why: &str| tr!("ui.send_app_refused", why = why);
    if app.preferences.app_targets.len() >= apps::MAX_TARGETS {
        return Err(refused(&format!("at most {} apps", apps::MAX_TARGETS)));
    }
    // The program as it is on disk now: the path is made absolute once, when the user adds it.
    let program = if cfg!(windows) {
        form.program.clone()
    } else {
        std::fs::canonicalize(&form.program).map_or_else(|_| form.program.clone(), |p| p.to_string_lossy().into_owned())
    };
    let formats: Vec<String> = APP_FORMATS
        .iter()
        .enumerate()
        .filter(|(i, _)| *i == form.default || form.takes.get(*i).copied().unwrap_or(false))
        .map(|(_, f)| f.1.to_string())
        .collect();
    let args: Vec<String> = form.args.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
    let name = form.name.trim().to_string();
    let target = apps::AppTarget {
        id: apps::new_id(&name, &app.preferences.app_targets),
        name,
        program,
        args: if args.is_empty() { vec!["{file}".into()] } else { args },
        formats,
        default_format: APP_FORMATS.get(form.default).map_or("3mf", |f| f.1).to_string(),
    };
    target.check().map_err(|why| refused(&why))?;
    k.slicer = target.id.clone();
    k.app.format = target.default_format.clone();
    // The list is edited in this window alone, so Cancel in an open Preferences keeps the app.
    crate::prefs::remember_send_choice(app, |p| p.app_targets.insert(0, target.clone()));
    Ok(())
}

/// Take the app `id` off the list, in what Cancel in an open Preferences puts back too, and
/// choose the first one left.
fn remove_app(app: &mut SolveApp, k: &mut SaveMesh, id: &str) {
    crate::prefs::remember_send_choice(app, |p| p.app_targets.retain(|a| a.id != id));
    k.slicer = app.preferences.app_targets.first().map(|a| a.id.clone()).unwrap_or_default();
    preselect_app_format(app, k);
}

/// Run `file.send_to_app` and report what happened. The program is not waited for here, so the
/// window keeps drawing: an exit that comes within a few seconds is read by [`tick_app_exit`].
fn send_to_app(app: &mut SolveApp, params: Value) {
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let Ok(result) = app.run("file.send_to_app", params) else { return };
    report_app(app, &result);
    let started = result.get("app_error").is_none().then(|| result.get("pid").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok())).flatten();
    if let Some(pid) = started {
        let name = result.get("app").and_then(Value::as_str).unwrap_or_default().to_string();
        let path = result.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
        app.app_exits.push(AppExit {
            pid,
            name,
            written: written_at(&path),
            path,
            sent: result,
            said: app.status.as_ref().map(|s| s.0.clone()),
            until: web_time::Instant::now() + EXIT_WINDOW,
        });
    }
}

/// The status line after a send to an app.
fn report_app(app: &mut SolveApp, result: &Value) {
    let path = result.get("path").and_then(Value::as_str).unwrap_or_default();
    if let Some(e) = result.get("app_error").and_then(Value::as_str) {
        return not_started(app, e, result);
    }
    let Some(name) = result.get("app").and_then(Value::as_str) else { return };
    // What was started, with its real values.
    let command = result
        .get("command")
        .and_then(Value::as_array)
        .map(|a| apps::command_text(&a.iter().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>()))
        .unwrap_or_default();
    let kept = result.get("copy").and_then(Value::as_bool) == Some(true) || result.get("format").and_then(Value::as_str) == Some("sc");
    let mut line = if kept {
        tr!("ui.sent_to_app_saved", app = name, path = path, command = &command)
    } else {
        tr!("ui.sent_to_app", app = name, command = &command)
    };
    if result.get("stl_fallback").and_then(Value::as_bool) == Some(true) {
        line = format!("{line}. {}", tr!("ui.slicer_stl_fallback"));
    }
    if let Some(count) = result.get("modelled_threads").and_then(Value::as_u64) {
        line = format!("{line}\n{}", tr!("ui.save_mesh.threads_written", count = &count.to_string()));
    }
    // Bodies the exporter left out are named, in a warning that stays until it is dismissed.
    let warnings: Vec<&str> =
        result.get("warnings").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if warnings.is_empty() {
        app.set_status(line, false);
    } else {
        app.set_status_sticky(format!("{line}\n{}", warnings.join("\n")));
    }
}

/// The status line when the app that was started has ended: only an end with an error is said.
fn app_ended(app: &mut SolveApp, started: &AppExit, exit: apps::Exit) {
    if let Some(problem) = exit.problem(&started.name, &started.path) {
        let _language = solidcraft_ui_text::scope(&app.preferences.language);
        // What the send said of its threads is not true of a file written over it since.
        let newer = written_at(&started.path) != started.written;
        let sent = if newer { &Value::Null } else { &started.sent };
        over_unread(app, started.said.as_deref(), |app| not_started(app, &problem, sent));
    }
}

/// When the file at `path` was last written, `None` when there is none.
fn written_at(path: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// `say` a status line that comes a while after the send it is about. A warning still unread by then, such as the one about
/// a newer file's threads, is not lost to it: it stays below the new line. `own` is the line the same send left, which
/// the new one replaces, also where an earlier late line stands above it.
pub(crate) fn over_unread(app: &mut SolveApp, own: Option<&str>, say: impl FnOnce(&mut SolveApp)) {
    let others = |line: &str| match own {
        Some(own) if own == line => None,
        Some(own) => Some(line.strip_suffix(own).and_then(|above| above.strip_suffix('\n')).unwrap_or(line).to_string()),
        None => Some(line.to_string()),
    };
    let unread = app.status.as_ref().filter(|s| app.status_sticky_at == Some(s.1)).and_then(|s| others(&s.0));
    say(app);
    // Both are in the messages already, so only the line shown is put together.
    if let Some(unread) = unread
        && let Some((text, at, error)) = &mut app.status
    {
        *text = format!("{text}\n{unread}");
        *error = true;
        app.status_sticky_at = Some(*at);
    }
}

/// Per frame: look for the exit of each app started in the last few seconds. One that ended with an
/// error is said in the status line; one still running after that is left alone.
pub fn tick_app_exit(app: &mut SolveApp, ctx: &egui::Context) {
    watch_exits(app, ctx, apps::take_exit);
}

/// [`tick_app_exit`], with `exit_of` saying how a process ended.
fn watch_exits(app: &mut SolveApp, ctx: &egui::Context, exit_of: impl Fn(u32) -> Option<apps::Exit>) {
    for started in std::mem::take(&mut app.app_exits) {
        if let Some(exit) = exit_of(started.pid) {
            app_ended(app, &started, exit);
        } else if web_time::Instant::now() < started.until {
            app.app_exits.push(started);
        }
    }
    if !app.app_exits.is_empty() {
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use solidcraft_engine::Sel;

    #[test]
    fn save_as_mesh_can_draw_frames_while_the_export_worker_is_held() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Base"})).unwrap();
        let before = h.app.session.doc.clone();
        let out = h.dir.join("worker.stl");
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started_tx, release_rx));

        let mut params = json!({"quality": "finest", "bodies": ["Base"]});
        save(&mut h.app, params.clone(), &out.to_string_lossy());
        assert!(h.app.file_load.busy(), "the picked file starts a background export");
        let worker = started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
        assert_ne!(worker, std::thread::current().id());
        h.frames(3);
        assert!(h.app.file_load.busy());
        assert!(!out.exists(), "the worker has yet to write the mesh");
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &before));

        release.send(()).unwrap();
        h.settle();
        assert!(h.app.file_load.idle());
        let bytes = std::fs::read(out).unwrap();
        let facets = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
        assert_eq!(bytes.len(), 84 + 50 * facets);
        assert!(facets >= 12);
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &before));

        // Finest can subdivide planar faces. Compare the complete file with the engine's direct export.
        let direct = h.dir.join("direct");
        std::fs::create_dir(&direct).unwrap();
        let direct = direct.join("worker.stl");
        params["path"] = json!(direct);
        h.app.session.execute("file.save_mesh", &params).unwrap();
        assert_eq!(bytes, std::fs::read(direct).unwrap());
    }

    /// #36380: a click on Lay out side by side in the Save As Mesh window reaches the file (two parts that lie over
    /// each other in the design lie apart in it), the status line says how much of the bed they take, and the
    /// choice is on again the next time. The Send to Slicer window has no such row.
    #[test]
    fn lay_out_side_by_side_is_ticked_saved_with_and_remembered() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for (name, height) in [("Base", 10), ("Lid", 3)] {
            h.app.run("solid.box", json!({"length": 40, "width": 30, "height": height, "operation": "new", "body_name": name})).unwrap();
        }
        let row = format!("dialog:{}", tr!("ui.save_mesh_side_by_side"));
        h.app.services.pick_program = Some(Box::new(|_| Box::pin(async { None })));
        h.app.start("file.send_to_slicer");
        h.settle();
        assert!(h.app.dialog.is_some(), "Send to Slicer is open");
        assert!(crate::scenario::handle_at(&row).is_none(), "a slicer arranges what it is sent");
        for (ticked, name) in [(false, "first.stl"), (true, "second.stl")] {
            h.app.dialog = None;
            h.app.start("file.save_mesh");
            h.settle();
            assert!(crate::scenario::handle_at(&row).is_some(), "Save As Mesh has the row");
            if ticked {
                h.step(&json!({"click": {"handle": row}})).unwrap();
                h.settle();
            }
            let Some(dialog) = h.app.dialog.as_ref() else { panic!("no window") };
            let Kind::SaveMesh(k) = &dialog.kind else { panic!("not the mesh dialog") };
            assert_eq!(k.side_by_side, ticked, "off until it is ticked");
            let k = k.clone();
            let mut inputs = dialog.inputs.clone();
            inputs[0].items = body_picks(&h.app, false);
            let (id, params) = commands(&k, &inputs).unwrap().remove(0);
            assert_eq!((id.as_str(), params.get("side_by_side")), ("file.save_mesh", ticked.then_some(&json!(true))));
            let out = h.dir.join(name).to_string_lossy().into_owned();
            let picked = out.clone();
            h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(picked.clone())))));
            run(&mut h.app, &k, &inputs).unwrap();
            h.app.dialog = None;
            h.settle();
            let mesh = solidcraft_engine::io::read_stl(&std::fs::read(&out).unwrap()).unwrap();
            let reach = |axis: usize| mesh.iter().flatten().map(|p| p[axis]).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
            let (x, y) = (reach(0), reach(1));
            // Two parts of 40 x 30 mm and 5 mm between them, one above the other from above.
            let want = if ticked { (40.0, 65.0) } else { (40.0, 30.0) };
            assert_eq!((x.1 - x.0, y.1 - y.0), want, "{name}");
            let size = |mm: f64| crate::prefs::show_mm(&h.app, mm, 1);
            let together = tr!("ui.save_mesh_laid_out", width = &size(40.0), depth = &size(65.0));
            let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
            assert!(said.contains(name) && said.contains(&together) == ticked, "{said}");
        }
        h.app.start("file.save_mesh");
        let Some(Kind::SaveMesh(k)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no window") };
        assert!(k.side_by_side, "remembered for the next file");
    }

    /// (#36380 review) The choice of a file saved while Preferences is open is still there after its Cancel,
    /// which puts back what the window opened with.
    #[test]
    fn cancel_in_preferences_keeps_the_layout_a_save_chose() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4, "body_name": "Base"})).unwrap();
        let Some((Kind::SaveMesh(mut k), mut inputs)) = start(&h.app, "file.save_mesh") else { panic!("Save As Mesh did not open") };
        assert!(!k.side_by_side, "off by default");
        inputs[0].items = body_picks(&h.app, false);
        k.side_by_side = true;
        h.call("ui.prefs", json!({"open": "Layout"}));
        h.frames(2);
        h.app.services.pick_save = Some(Box::new(|_, _| Box::pin(std::future::ready(None))));
        run(&mut h.app, &k, &inputs).unwrap();
        h.call("ui.prefs", json!({"button": "cancel"}));
        assert!(!h.app.prefs_window.shell.open, "Cancel closed Preferences");
        assert!(h.app.preferences.save_mesh_side_by_side, "Cancel keeps the save's choice");
    }

    /// Flat faces: Compact saves each flat face from its outline alone, so a 2 × 3 × 4 box is its 12
    /// triangles; Shaped, the default, meshes the faces into more. A solid converted from a mesh is
    /// all flat faces, and Shaped saved one of 93,924 triangles as 931,224. The choice is kept for
    /// the next Save As Mesh, and sending to a slicer has no such row.
    #[test]
    fn compact_flat_faces_save_a_box_as_twelve_triangles_and_are_remembered() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Base"})).unwrap();
        let Some((Kind::SaveMesh(mut k), inputs)) = start(&h.app, "file.save_mesh") else { panic!("Save As Mesh did not open") };
        assert_eq!(k.flat_faces, 0, "Shaped is the default");
        let facets = |h: &mut crate::scenario::Harness, k: &SaveMesh, name: &str| {
            let (_, mut params) = commands(k, &inputs).unwrap().remove(0);
            let out = h.dir.join(name);
            params["path"] = json!(out);
            h.app.session.execute("file.save_mesh", &params).unwrap();
            let bytes = std::fs::read(out).unwrap();
            (params.get("flat_faces").cloned(), u32::from_le_bytes(bytes[80..84].try_into().unwrap()))
        };
        let (asked, shaped) = facets(&mut h, &k, "shaped.stl");
        assert_eq!(asked, None, "Shaped is the command's own default, so it is left out");
        assert!(shaped > 12, "{shaped} triangles");
        k.flat_faces = 1;
        assert_eq!(facets(&mut h, &k, "compact.stl"), (Some(json!("compact")), 12));
        let (_, sent) = commands(&SaveMesh { open: true, slicer: "prusa".into(), ..k.clone() }, &inputs).unwrap().remove(0);
        assert_eq!(sent.get("flat_faces"), None, "sending has no flat faces row");
        run(&mut h.app, &k, &inputs).unwrap();
        assert_eq!(h.app.preferences.save_mesh_flat_faces, "compact");
        let Some((Kind::SaveMesh(again), _)) = start(&h.app, "file.save_mesh") else { panic!("Save As Mesh did not open") };
        assert_eq!(again.flat_faces, 1);
    }

    /// #11654: the Custom quality sends the tolerance typed, in mm, as `chord`, and Compact curved
    /// faces as `curved_faces`; a finer tolerance saves more triangles and Compact fewer. Both are
    /// kept for the next Save As Mesh, and a design in inches shows the same tolerance in inches.
    #[test]
    fn a_custom_quality_saves_with_the_tolerance_typed_and_is_remembered() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.cylinder", json!({"radius":10,"height":60,"body_name":"Pin"})).unwrap();
        let Some((Kind::SaveMesh(mut k), inputs)) = start(&h.app, "file.save_mesh") else { panic!("Save As Mesh did not open") };
        assert_eq!((k.quality, k.custom.tolerance.as_str(), k.custom.curved_faces), (0, "0.05 mm", 0), "Standard is the default");
        assert_eq!(commands_in(&h.app, &k, &inputs).unwrap().remove(0).1.get("chord"), None, "the tolerance is Custom's alone");
        let facets = |h: &mut crate::scenario::Harness, k: &SaveMesh| {
            let (_, mut params) = commands_in(&h.app, k, &inputs).unwrap().remove(0);
            assert_eq!(params.get("quality"), None, "the command refuses a quality beside a chord");
            let out = h.dir.join("pin.stl");
            params["path"] = json!(out);
            h.app.session.execute("file.save_mesh", &params).unwrap();
            let bytes = std::fs::read(out).unwrap();
            (params["chord"].as_f64().unwrap(), params.get("curved_faces").cloned(), u32::from_le_bytes(bytes[80..84].try_into().unwrap()))
        };
        k.quality = QUALITIES.iter().position(|q| q.1 == CUSTOM_QUALITY).unwrap();
        k.custom.tolerance = "0.5".into();
        let (chord, curved, coarse) = facets(&mut h, &k);
        assert_eq!((chord, curved), (0.5, None), "a bare number is in the design's unit; Shaped is left out");
        k.custom.tolerance = "0.02 + 0.03 mm".into();
        let (_, _, fine) = facets(&mut h, &k);
        k.custom.curved_faces = 1;
        let (chord, curved, compact) = facets(&mut h, &k);
        assert_eq!((chord, curved), (0.05, Some(json!("chord"))));
        assert!(coarse < fine && compact < fine, "{coarse} coarse, {fine} fine, {compact} compact");

        run(&mut h.app, &k, &inputs).unwrap();
        h.frames(3);
        h.settle();
        let again = |h: &crate::scenario::Harness| {
            let Some((Kind::SaveMesh(again), _)) = start(&h.app, "file.save_mesh") else { panic!("Save As Mesh did not open") };
            again
        };
        assert_eq!((again(&h).quality, again(&h).custom), (k.quality, CustomQuality { tolerance: "0.05 mm".into(), curved_faces: 1 }));
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        let inches = again(&h);
        assert!(inches.custom.tolerance.starts_with("0.00196850") && inches.custom.tolerance.ends_with(" in"), "{}", inches.custom.tolerance);
        assert!((inches.custom.chord(&h.app.session.doc).unwrap() - 0.05).abs() < 1e-9);
        // Sending to a slicer has no quality row.
        let (_, sent) = commands(&SaveMesh { open: true, slicer: "prusa".into(), ..k.clone() }, &inputs).unwrap().remove(0);
        assert_eq!((sent.get("chord"), sent.get("curved_faces")), (None, None));
    }

    /// A tolerance the command would refuse is refused before a file name is asked for, and a
    /// settings file that holds one opens with the usual start.
    #[test]
    fn a_custom_tolerance_out_of_range_is_refused_in_the_window() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.preferences.save_mesh_quality = CUSTOM_QUALITY.into();
        h.app.preferences.save_mesh_tolerance = -3.0;
        let Some((Kind::SaveMesh(mut k), inputs)) = start(&h.app, "file.save_mesh") else { panic!("Save As Mesh did not open") };
        assert!(custom_quality(&k));
        assert_eq!(k.custom.tolerance, "0.05 mm");
        for bad in ["0", "-1", "0.0009", "1001", "", "wide", "gap = 2"] {
            k.custom.tolerance = bad.into();
            assert!(run(&mut h.app, &k, &inputs).is_err(), "{bad:?}");
        }
        k.custom.tolerance = "2000".into();
        let e = run(&mut h.app, &k, &inputs).unwrap_err();
        assert!(e.contains("0.001 mm") && e.contains("1000 mm"), "{e}");
        assert_eq!(h.app.preferences.save_mesh_tolerance, -3.0, "nothing refused is remembered");
        // The limits themselves are taken as each unit shows them (1000 mm is 39.3700787402 in,
        // which reads as a hair more).
        for unit in ["mm", "cm", "m", "in", "ft"] {
            h.app.run("document.units", json!({"units": unit})).unwrap();
            for limit in [solidcraft_engine::io::MIN_CHORD, solidcraft_engine::io::MAX_CHORD] {
                h.app.preferences.save_mesh_tolerance = limit;
                let shown = CustomQuality::remembered(&h.app);
                let read = shown.chord(&h.app.session.doc).unwrap();
                assert!((read - limit).abs() <= 1e-4 * limit, "{} read as {read} for {limit} mm", shown.tolerance);
            }
        }
    }

    #[test]
    fn obj_units_and_grouping_keep_defaults_untouched_and_follow_named_selections() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 100, "width": 200, "height": 300, "body_name": "Base"})).unwrap();
        let Some((Kind::SaveMesh(mut k), inputs)) = start(&h.app, "file.save_mesh") else { panic!("Save As Mesh did not open") };
        assert_eq!((k.format_name(), k.units, k.solids), ("stl", 0, 0), "STL, mm and Whole body stay the defaults");
        let (_, default_params) = commands(&k, &inputs).unwrap().remove(0);
        assert_eq!(default_params.get("units"), None);
        assert_eq!(default_params.get("solids"), None);

        // Select OBJ (index 3), metres (index 2) and By named selection (index 2).
        k.format = 3;
        assert_eq!(k.format_name(), "obj");
        k.units = 2;
        k.solids = 2;
        let (_, obj_params) = commands(&k, &inputs).unwrap().remove(0);
        assert_eq!(obj_params["format"], "obj");
        assert_eq!(obj_params["units"], "m");
        assert_eq!(obj_params["solids"], "named");
        assert_eq!(obj_params["named_selections"], true);

        // Switching to 3MF omits `units` and `solids`.
        k.format = 1;
        assert_eq!(k.format_name(), "3mf");
        let (_, tmf_params) = commands(&k, &inputs).unwrap().remove(0);
        assert_eq!(tmf_params.get("units"), None);
        assert_eq!(tmf_params.get("solids"), None);
    }

    #[test]
    fn cancelling_save_as_mesh_keeps_an_existing_file() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        let out = h.dir.join("existing.stl");
        std::fs::write(&out, b"existing file").unwrap();
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started_tx, release_rx));

        save(&mut h.app, json!({"quality": "finest"}), &out.to_string_lossy());
        started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
        h.app.file_load.cancel();
        release.send(()).unwrap();
        h.settle();

        assert!(h.app.file_load.idle());
        assert_eq!(std::fs::read(out).unwrap(), b"existing file");
    }

    /// #31430: Save Mesh and the Send to commands only write the bodies out, so the ribbon stays
    /// on the tab they were started from, while the window is open and after it closes.
    #[test]
    fn the_mesh_dialog_opens_without_moving_the_ribbon_tab() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.run("solid.box", json!({"length": 20, "width": 10, "height": 5})).unwrap();
        app.services.pick_program = Some(Box::new(|_| Box::pin(async { None })));
        for id in ["file.send_to_slicer", "file.save_mesh"] {
            for tab in ["MODEL", "SURFACE", "VIEW"] {
                app.ui.tab = tab.into();
                app.start(id);
                assert!(matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::SaveMesh(_))), "{id} opens its window");
                assert_eq!(app.ui.tab, tab, "{id} leaves the ribbon on {tab}");
                crate::dialogs::cancel(&mut app);
                assert!(app.dialog.is_none());
                assert_eq!(app.ui.tab, tab, "closing {id} leaves the ribbon on {tab}");
            }
        }
    }

    #[test]
    fn without_a_program_dialog_send_to_slicer_is_unavailable_and_starts_nothing() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        assert!(app.services.pick_program.is_none());
        assert!(!available(&app));
        app.preferences.send_slicer = "prusa".into();
        app.start("file.send_to_slicer");
        assert!(app.dialog.is_none(), "no dialog to choose a slicer in");
        assert!(matches!(&app.status, Some((_, _, true))));
        app.services.pick_program = Some(Box::new(|_| Box::pin(async { None })));
        assert!(available(&app));
    }

    /// This test's turn with the programs a command may start. They are one list for the whole test
    /// process, and running Save Mesh or Send to Slicer in an app sets it from that app's own
    /// preferences: without a turn, another test's run could empty it between this one's setting
    /// and its use. Empties the list at the end.
    pub(crate) struct SlicerTurn {
        _held: std::sync::MutexGuard<'static, ()>,
    }

    impl SlicerTurn {
        pub(crate) fn take() -> Self {
            static CHOSEN_PROGRAMS: std::sync::Mutex<()> = std::sync::Mutex::new(());
            Self { _held: CHOSEN_PROGRAMS.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }
        }
    }

    impl Drop for SlicerTurn {
        fn drop(&mut self) {
            solidcraft_engine::slicers::set_chosen_programs(&[]);
        }
    }

    /// An app with a box in it, `fake-slicer` (a script that writes its arguments to `seen`) among the
    /// user's programs, and the parameters Send to Slicer would send.
    #[cfg(unix)]
    fn app_with_fake_slicer(tag: &str) -> (SolveApp, std::path::PathBuf, Value) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("solidcraft-slicer-wait-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (script, seen) = (dir.join("fake-slicer"), dir.join("seen"));
        std::fs::write(&script, format!("#!/bin/sh\necho \"$@\" >> {}\n", seen.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Part"})).unwrap();
        app.preferences.custom_slicers = vec![script.to_string_lossy().into_owned()];
        let params = json!({"slicer": script, "bodies": ["Part"], "wait": "no"});
        (app, seen, params)
    }

    #[cfg(unix)]
    fn sent(seen: &std::path::Path) -> usize {
        for _ in 0..100 {
            if seen.exists() && std::fs::metadata(seen).map(|m| m.len() > 0).unwrap_or(false) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        std::fs::read_to_string(seen).map(|t| t.lines().count()).unwrap_or(0)
    }

    #[cfg(unix)]
    #[test]
    fn the_menu_entries_always_ask_and_a_script_with_a_slicer_does_not() {
        let _turn = SlicerTurn::take();
        let (mut app, seen, mut params) = app_with_fake_slicer("ask");
        app.services.pick_program = Some(Box::new(|_| Box::pin(async { None })));
        app.run("select.set", json!({"items": [{"type": "body", "name": "Part"}]})).unwrap();
        // Last time's slicer is remembered and bodies are selected: still the picker, with it pre-selected.
        let key = params["slicer"].as_str().unwrap().to_string();
        app.preferences.send_slicer = key.clone();
        app.start("file.send_to_slicer");
        let Some(Kind::SaveMesh(k)) = app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no picker opened") };
        assert!(k.open);
        assert_eq!(k.slicer, key, "pre-selected");
        assert!(!seen.exists(), "nothing sent until the user confirms");
        // A script names the slicer: no dialog, the file goes.
        app.dialog = None;
        params["wait"] = json!("no");
        app.run("file.send_to_slicer", params).unwrap();
        assert!(app.dialog.is_none());
        assert_eq!(sent(&seen), 1);
        let _ = std::fs::remove_dir_all(seen.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_for_the_file_is_asked_kept_per_design_and_forgotten_when_turned_off() {
        let _turn = SlicerTurn::take();
        let (mut app, seen, _) = app_with_fake_slicer("folder");
        let keep = seen.parent().unwrap().join("kept");
        // Only a saved design remembers its folder.
        let saved = "/designs/plate.solidcraft";
        app.session.path = Some(saved.into());
        let key = app.preferences.custom_slicers[0].clone();
        app.preferences.send_slicer = key.clone();
        let (Kind::SaveMesh(mut k), mut inputs) = start(&app, "file.send_to_slicer").unwrap() else { panic!("not the mesh dialog") };
        inputs[0].items = body_picks(&app, false);
        assert!(!k.copy && k.copy_folder.is_empty(), "nothing remembered for a design that has none");
        k.slicer = key;
        // Off: the command has no folder; on without one: refused; on with one: named, numbered by default.
        let (_, plain) = commands(&k, &inputs).unwrap().remove(0);
        assert!(plain.get("copy_to").is_none());
        k.copy = true;
        assert!(commands(&k, &inputs).is_err());
        k.copy_folder = keep.to_string_lossy().into_owned();
        let (_, kept) = commands(&k, &inputs).unwrap().remove(0);
        assert_eq!((kept["copy_to"].as_str(), kept.get("copy_overwrite")), (Some(keep.to_str().unwrap()), None));
        k.copy_overwrite = true;
        assert_eq!(commands(&k, &inputs).unwrap().remove(0).1["copy_overwrite"], json!(true));
        // Sending keeps the file in the folder and remembers the folder for this design.
        run(&mut app, &k, &inputs).unwrap();
        assert_eq!(std::fs::read_dir(&keep).unwrap().count(), 1);
        let (Kind::SaveMesh(again), _) = start(&app, "file.send_to_slicer").unwrap() else { panic!("not the mesh dialog") };
        assert_eq!((again.copy, again.copy_folder.as_str(), again.copy_overwrite), (true, keep.to_str().unwrap(), true));
        // Another design does not take it, and an unsaved one neither takes nor leaves one.
        for other in [Some("/elsewhere/other.solidcraft"), None] {
            app.session.path = other.map(Into::into);
            let (Kind::SaveMesh(k), _) = start(&app, "file.send_to_slicer").unwrap() else { panic!("not the mesh dialog") };
            assert!(!k.copy, "{other:?}");
        }
        let before = app.preferences.slicer_copy_folders.clone();
        run(&mut app, &SaveMesh { copy: true, copy_folder: keep.to_string_lossy().into_owned(), ..again.clone() }, &inputs).unwrap();
        assert_eq!(app.preferences.slicer_copy_folders, before, "an unsaved design leaves no folder behind");
        app.session.path = Some(saved.into());
        // Turned off, it is forgotten.
        k.copy = false;
        run(&mut app, &k, &inputs).unwrap();
        let (Kind::SaveMesh(off), _) = start(&app, "file.send_to_slicer").unwrap() else { panic!("not the mesh dialog") };
        assert!(!off.copy && off.copy_folder.is_empty());
        let _ = std::fs::remove_dir_all(seen.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_started_slicer_is_waited_for_and_then_sent_the_file_once() {
        let _turn = SlicerTurn::take();
        let ctx = egui::Context::default();
        let (mut app, seen, params) = app_with_fake_slicer("ready");
        // Ready on the third look; a second click while it waits starts and sends nothing.
        let mut looks = 0;
        let done = spawn_wait(
            move |_| {
                looks += 1;
                looks == 3
            },
            std::time::Duration::from_secs(5),
            std::time::Duration::from_millis(5),
        );
        let slicer = slicers::custom(params["slicer"].as_str().unwrap()).unwrap();
        app.slicer_wait = Some(SlicerWait { done, slicer, result: json!({"path": "/p"}) });
        send_to_slicer(&mut app, params);
        assert!(app.slicer_wait.is_some(), "still the one wait");
        let status = app.status.clone().unwrap();
        assert!(!status.2 && status.0.contains("Still waiting") && status.0.contains("Nothing else was sent"), "{status:?}");
        assert!(status.0.contains(&app.slicer_wait.as_ref().unwrap().slicer.name), "names the slicer being waited for: {status:?}");
        assert!(!seen.exists(), "the second click sent nothing");
        for _ in 0..200 {
            tick_wait(&mut app, &ctx);
            if app.slicer_wait.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.slicer_wait.is_none());
        assert_eq!(sent(&seen), 1, "one send");
        assert!(app.status.as_ref().is_some_and(|(_, _, error)| !*error), "{:?}", app.status);
        let _ = std::fs::remove_dir_all(seen.parent().unwrap());
    }

    #[test]
    fn a_started_slicer_that_can_not_be_found_again_is_reported() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let result = json!({"starting": "Ghost Slicer", "path": "/tmp/part.3mf"});
        begin_wait(&mut app, json!({"slicer": "no such slicer anywhere", "bodies": ["Part"]}), &result);
        assert!(app.slicer_wait.is_none());
        let status = app.status.clone().unwrap();
        assert!(status.2 && status.0.contains("Ghost Slicer") && status.0.contains("/tmp/part.3mf"), "{status:?}");
    }

    #[cfg(unix)]
    #[test]
    fn the_file_that_was_written_is_sent_whatever_happens_to_the_design_meanwhile() {
        let _turn = SlicerTurn::take();
        let ctx = egui::Context::default();
        let (mut app, seen, params) = app_with_fake_slicer("same-file");
        let dir = seen.parent().unwrap().to_path_buf();
        let file = dir.join("part.3mf");
        std::fs::write(&file, b"as exported").unwrap();
        let slicer = slicers::custom(params["slicer"].as_str().unwrap()).unwrap();
        let done = spawn_wait(|_| true, std::time::Duration::from_secs(5), std::time::Duration::from_millis(5));
        let result = json!({"path": file, "numbered": false, "starting": slicer.name});
        app.slicer_wait = Some(SlicerWait { done, slicer, result });
        // The design changes while the slicer starts: a body is added and the first one removed.
        app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Late", "operation": "new"})).unwrap();
        app.run("solid.remove", json!({"bodies": ["Part"]})).unwrap();
        let revision = app.session.revision;
        for _ in 0..200 {
            tick_wait(&mut app, &ctx);
            if app.slicer_wait.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(sent(&seen), 1);
        assert_eq!(std::fs::read_to_string(&seen).unwrap().trim(), file.to_string_lossy(), "the file already written");
        assert_eq!(std::fs::read(&file).unwrap(), b"as exported", "not written again");
        assert_eq!(app.session.revision, revision, "no command ran for the send");
        let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["fake-slicer", "part.3mf", "seen"], "no second file");
        assert!(app.status.as_ref().is_some_and(|(m, _, error)| !*error && m.contains("Sent")), "{:?}", app.status);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_launcher_gets_the_flag_on_a_send_and_after_a_start_even_when_the_preference_is_off() {
        let _turn = SlicerTurn::take();
        use std::os::unix::fs::PermissionsExt;
        let ctx = egui::Context::default();
        let dir = std::env::temp_dir().join(format!("solidcraft-slicer-flag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // The launcher is recognised by its command, and PrusaSlicer by its name.
        let folder = dir.join("slic3r-app-launcher");
        std::fs::create_dir_all(&folder).unwrap();
        let (script, seen) = (folder.join("PrusaSlicer"), dir.join("seen"));
        std::fs::write(&script, format!("#!/bin/sh\necho \"$@\" >> {}\n", seen.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Part"})).unwrap();
        let spec = script.to_string_lossy().into_owned();
        app.preferences.custom_slicers = vec![spec.clone()];
        app.preferences.slicer_single_instance = false;
        // A normal send with the preference off: this launcher still gets the flag, it can't hand a file over without.
        app.run("file.send_to_slicer", json!({"slicer": spec, "bodies": ["Part"], "wait": "no", "single_instance": false})).unwrap();
        assert_eq!(sent(&seen), 1);
        assert!(std::fs::read_to_string(&seen).unwrap().starts_with("--single-instance "), "{:?}", std::fs::read_to_string(&seen));
        // The send that follows a start: the flag, preference or not.
        let slicer = slicers::custom(&spec).unwrap();
        assert!(slicer.waits_for_ready().is_some());
        let done = spawn_wait(|_| true, std::time::Duration::from_secs(5), std::time::Duration::from_millis(5));
        app.slicer_wait = Some(SlicerWait { done, slicer, result: json!({"path": "/tmp/part.3mf"}) });
        for _ in 0..200 {
            tick_wait(&mut app, &ctx);
            if app.slicer_wait.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 0..100 {
            if std::fs::read_to_string(&seen).map(|t| t.lines().count()).unwrap_or(0) >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert_eq!(sent(&seen), 2);
        let second = std::fs::read_to_string(&seen).unwrap().lines().nth(1).unwrap().to_string();
        assert_eq!(second, "--single-instance /tmp/part.3mf");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_ready_slicer_with_no_file_to_send_is_reported_and_nothing_is_started() {
        let _turn = SlicerTurn::take();
        let ctx = egui::Context::default();
        let (mut app, seen, params) = app_with_fake_slicer("nofile");
        let slicer = slicers::custom(params["slicer"].as_str().unwrap()).unwrap();
        let done = spawn_wait(|_| true, std::time::Duration::from_secs(5), std::time::Duration::from_millis(5));
        app.slicer_wait = Some(SlicerWait { done, slicer, result: json!({"starting": "Fake"}) });
        for _ in 0..200 {
            tick_wait(&mut app, &ctx);
            if app.slicer_wait.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.slicer_wait.is_none());
        let status = app.status.clone().unwrap();
        assert!(status.2 && status.0.contains("no file"), "{status:?}");
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!seen.exists(), "the slicer was not started with an empty path");
        let _ = std::fs::remove_dir_all(seen.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_slicer_that_never_comes_up_is_reported_and_nothing_is_sent() {
        let ctx = egui::Context::default();
        let (mut app, seen, params) = app_with_fake_slicer("late");
        let done = spawn_wait(|_| false, std::time::Duration::from_millis(30), std::time::Duration::from_millis(5));
        let slicer = slicers::custom(params["slicer"].as_str().unwrap()).unwrap();
        app.slicer_wait = Some(SlicerWait { done, slicer, result: json!({"path": "/tmp/part.3mf"}) });
        for _ in 0..400 {
            tick_wait(&mut app, &ctx);
            if app.slicer_wait.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.slicer_wait.is_none());
        let status = app.status.clone().unwrap();
        assert!(status.2 && status.0.contains("/tmp/part.3mf"), "{status:?}");
        assert!(!seen.exists());
        let _ = std::fs::remove_dir_all(seen.parent().unwrap());
    }

    #[test]
    fn a_long_slicer_name_is_cut_with_an_ellipsis_to_fit_its_row() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let long = "PrusaSlicer (Flatpak, master, a rather long install label)";
            let galley = fitted(ui, long, 120.0, Color32::WHITE);
            assert!(galley.elided, "does not fit, so it is cut");
            assert!(galley.size().x <= 120.0 + 0.5, "{}", galley.size().x);
            assert_eq!(galley.rows.len(), 1, "one line");
            let short = fitted(ui, "OrcaSlicer", 120.0, Color32::WHITE);
            assert!(!short.elided && short.size().x <= 120.0);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn a_remembered_install_that_is_gone_falls_back_to_the_same_slicer() {
        let prusa = |id: &str| slicers::Slicer {
            id: id.into(),
            name: "PrusaSlicer".into(),
            command: vec!["prusa-slicer".into()],
            icon: None,
            prusa_major: None,
        };
        let orca =
            slicers::Slicer { id: "orca".into(), name: "OrcaSlicer".into(), command: vec!["orca-slicer".into()], icon: None, prusa_major: None };
        let menu = |detected: Vec<slicers::Slicer>| SlicerMenu { detected, ..Default::default() };
        // Two installs when it was remembered, one (now plain) left.
        let lone = menu(vec![orca.clone(), prusa("prusa")]);
        assert_eq!(lone.key_for("prusa#prusaslicer").as_deref(), Some("prusa"));
        assert_eq!(lone.key_for("prusa").as_deref(), Some("prusa"));
        // Remembered plain, now two: which of them was meant is not known, so none is taken; an exact key is itself.
        let two = menu(vec![prusa("prusa#a"), prusa("prusa#b")]);
        assert_eq!(two.key_for("prusa"), None);
        assert_eq!(two.key_for("prusa#b").as_deref(), Some("prusa#b"));
        // An AppImage remembered when it was alone, now two versions side by side: not remembered.
        let side_by_side = menu(vec![prusa("prusa#appimage-1f-prusaslicer29"), prusa("prusa#appimage-1f-prusaslicer210")]);
        assert_eq!(side_by_side.key_for("prusa#appimage-1f"), None);
        // And after an upgrade, the id is the same and is found.
        assert_eq!(menu(vec![prusa("prusa#appimage-1f")]).key_for("prusa#appimage-1f").as_deref(), Some("prusa#appimage-1f"));
        // A different slicer is never picked for it.
        assert_eq!(menu(vec![orca.clone()]).key_for("prusa#x"), None);
        // Remembered by its desktop entry's id before SolidCraft knew it: that slicer now.
        let snapmaker = slicers::Slicer {
            id: "snapmaker".into(),
            name: "Snapmaker Orca".into(),
            command: vec!["snapmaker-orca".into()],
            icon: None,
            prusa_major: None,
        };
        assert_eq!(menu(vec![orca.clone(), snapmaker]).key_for("desktop-snapmakerorca").as_deref(), Some("snapmaker"));
        assert_eq!(menu(vec![orca]).key_for("desktop-snapmakerorca"), None);
    }

    /// A program added by hand beside found installs that detection labelled (Linux and Windows
    /// style): the added one gets its folder, the found ones keep their labels, every slicer keeps
    /// its own name (which says what kind of slicer it is, whatever folder the label shows), and a
    /// remembered install that is gone is not taken for another while two remain.
    #[cfg(unix)]
    #[test]
    fn an_added_program_beside_labelled_installs_gets_its_folder_and_they_keep_theirs() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("solidcraft-slicer-menu-linux-{}", std::process::id()));
        let program = |dir: &str| {
            let path = root.join(dir).join("prusa-slicer");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path.to_str().unwrap().to_string()
        };
        let found = |id: &str, name: &str, command: &[&str]| slicers::Slicer {
            id: id.into(),
            name: name.into(),
            command: command.iter().map(|c| c.to_string()).collect(),
            icon: None,
            prusa_major: None,
        };
        let flatpak = found("prusa#comprusa3dprusaslicer", "PrusaSlicer (Flatpak)", &["flatpak", "run", "com.prusa3d.PrusaSlicer"]);
        let appimage = found("prusa#appimage-1f", "PrusaSlicer (AppImage)", &["/home/me/Apps/PrusaSlicer.AppImage"]);
        let added = program("Gcode tools");
        let mut menu = SlicerMenu { detected: vec![flatpak, appimage.clone()], ..Default::default() };
        menu.set_custom(std::slice::from_ref(&added));
        let entries = menu.entries();
        let listed: Vec<(&str, &str)> = entries.iter().map(|e| (e.key.as_str(), e.label.as_str())).collect();
        assert_eq!(
            listed,
            [
                (added.as_str(), "PrusaSlicer (Gcode tools)"),
                ("prusa#comprusa3dprusaslicer", "PrusaSlicer (Flatpak)"),
                ("prusa#appimage-1f", "PrusaSlicer (AppImage)")
            ]
        );
        // The label is only shown: the added program is still PrusaSlicer, with its formats and flags.
        assert_eq!((entries[0].slicer.name.as_str(), entries[0].slicer.target().id), ("PrusaSlicer", "prusa"));
        // Two found installs, one of them listed as the user's: a remembered third that is gone is neither.
        let twin = program("bin");
        let twin_found = found("prusa#prusaslicer", "PrusaSlicer (system)", &[&twin]);
        let mut menu = SlicerMenu { detected: vec![appimage, twin_found.clone()], ..Default::default() };
        menu.set_custom(std::slice::from_ref(&twin));
        assert_eq!(menu.key_for("prusa#gone"), None);
        // With only the twin left, it is the one, under the user's key.
        let mut menu = SlicerMenu { detected: vec![twin_found], ..Default::default() };
        menu.set_custom(std::slice::from_ref(&twin));
        assert_eq!(menu.key_for("prusa#gone"), Some(twin.clone()));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// #29522 as on a real Mac: PrusaSlicer 3.0 found in /Applications, and 2.9.7 from the Original Prusa
    /// Drivers both found and added by hand. Detection has already named the found ones by version,
    /// so the added one, listed in place of its found twin, must get its version too.
    #[test]
    fn a_slicer_both_found_and_added_shows_its_version_beside_another_found_install() {
        let root = std::env::temp_dir().join(format!("solidcraft-slicer-menu-real-{}", std::process::id()));
        let bundle = |dir: &str, version: &str| {
            let app = root.join(dir).join("PrusaSlicer.app");
            std::fs::create_dir_all(app.join("Contents")).unwrap();
            let plist = format!(
                "<plist><dict><key>CFBundleShortVersionString</key><string>PrusaSlicer PrusaSlicer-{version}</string><key>CFBundleVersion</key><string>PrusaSlicer-{version}</string></dict></plist>"
            );
            std::fs::write(app.join("Contents/Info.plist"), plist).unwrap();
            app.to_str().unwrap().to_string()
        };
        let (drivers, alpha) = (bundle("Original Prusa Drivers", "2.9.7"), bundle("Applications", "3.0.0-alpha11"));
        let found = |id: &str, name: &str, app: &str| slicers::Slicer {
            id: id.into(),
            name: name.into(),
            command: vec!["open".into(), "-a".into(), app.into()],
            icon: None,
            prusa_major: None,
        };
        // As detection names them when it finds both.
        let detected =
            vec![found("prusa#prusaslicer", "PrusaSlicer 2.9.7", &drivers), found("prusa#prusaslicer2", "PrusaSlicer 3.0.0-alpha11", &alpha)];
        let mut menu = SlicerMenu { detected, ..Default::default() };
        menu.set_custom(std::slice::from_ref(&drivers));
        let listed: Vec<(String, String, bool)> = menu.entries().into_iter().map(|e| (e.key, e.label, e.user)).collect();
        assert_eq!(
            listed,
            [
                (drivers.clone(), "PrusaSlicer 2.9.7".to_string(), true),
                ("prusa#prusaslicer2".to_string(), "PrusaSlicer 3.0.0-alpha11".to_string(), false)
            ]
        );
        // The added one alone, with only a plainly named found install of another slicer: names as they are.
        let orca = found("orca", "OrcaSlicer", "/Applications/OrcaSlicer.app");
        let mut menu = SlicerMenu { detected: vec![orca], ..Default::default() };
        menu.set_custom(std::slice::from_ref(&drivers));
        let names: Vec<String> = menu.entries().into_iter().map(|e| e.label).collect();
        assert_eq!(names, ["PrusaSlicer", "OrcaSlicer"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// #29522: a PrusaSlicer added by hand and another found one both read by their versions, a found
    /// one the user also added is listed once, as theirs, and deleting it chooses that install again.
    #[test]
    fn slicers_with_the_same_name_are_told_apart_and_one_added_and_found_is_listed_once() {
        let root = std::env::temp_dir().join(format!("solidcraft-slicer-menu-{}", std::process::id()));
        let bundle = |dir: &str, version: &str| {
            let app = root.join(dir).join("PrusaSlicer.app");
            std::fs::create_dir_all(app.join("Contents")).unwrap();
            let plist =
                format!("<plist><dict><key>CFBundleShortVersionString</key><string>PrusaSlicer PrusaSlicer-{version}</string></dict></plist>");
            std::fs::write(app.join("Contents/Info.plist"), plist).unwrap();
            app.to_str().unwrap().to_string()
        };
        let (added, other) = (bundle("drivers", "2.9.7"), bundle("alpha", "3.0.0-alpha11"));
        let found = |id: &str, app: &str| slicers::Slicer {
            id: id.into(),
            name: "PrusaSlicer".into(),
            command: vec!["open".into(), "-a".into(), app.into()],
            icon: None,
            prusa_major: None,
        };
        let mut menu = SlicerMenu { detected: vec![found("prusa#a", &other), found("prusa#b", &added)], ..Default::default() };
        menu.set_custom(std::slice::from_ref(&added));
        let listed: Vec<(String, String, bool)> = menu.entries().into_iter().map(|e| (e.key, e.label, e.user)).collect();
        // Both read by their versions: the found one had no label from detection to keep.
        assert_eq!(
            listed,
            [(added.clone(), "PrusaSlicer 2.9.7".to_string(), true), ("prusa#a".to_string(), "PrusaSlicer 3.0.0-alpha11".to_string(), false)]
        );
        // The found one, remembered from before it was added, is the user's entry now.
        assert_eq!(menu.key_for("prusa#b"), Some(added.clone()));
        // Deleting the user's entry chooses the same program, listed as found again, not the first row.
        let mut deleted = SlicerMenu { detected: menu.detected.clone(), ..Default::default() };
        deleted.set_custom(std::slice::from_ref(&added));
        assert_eq!(deleted.remove_custom(&[], &added).as_deref(), Some("prusa#b"));
        // A program that is not found: the first row.
        let mut alone = SlicerMenu { detected: vec![found("prusa#a", &other)], ..Default::default() };
        alone.set_custom(std::slice::from_ref(&added));
        assert_eq!(alone.remove_custom(&[], &added).as_deref(), Some("prusa#a"));
        // Deleted again, with the other install gone: the found one is back under its plain name.
        menu.detected.remove(0);
        menu.set_custom(&[]);
        let listed: Vec<(String, String)> = menu.entries().into_iter().map(|e| (e.key, e.label)).collect();
        assert_eq!(listed, [("prusa#b".to_string(), "PrusaSlicer".to_string())]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The Send window's values as `file.send_to_slicer` opens them on a box, the window closed again.
    fn send_window(h: &mut crate::scenario::Harness) -> SaveMesh {
        h.app.home.open = false;
        h.app.services.pick_program = Some(Box::new(|_| Box::pin(async { None })));
        h.app.run("solid.box", serde_json::json!({"length": 40, "width": 30, "height": 10})).unwrap();
        h.app.start("file.send_to_slicer");
        h.frames(3);
        let Some(crate::dialogs::Kind::SaveMesh(k)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no Send window") };
        h.app.dialog = None;
        k
    }

    /// Confirms the Send window `k` for a body the design does not have: [`run`] stores the
    /// choices, as for every send, and the command then refuses, so no program is started.
    fn confirm_send(app: &mut SolveApp, k: &SaveMesh) {
        let _turn = SlicerTurn::take();
        let mut input = SelInput::new("Bodies", BODIES, true);
        input.items = vec![Sel::Body { name: "No such body".into() }];
        run(app, k, std::slice::from_ref(&input)).unwrap();
        assert!(app.status.as_ref().is_some_and(|s| s.2), "nothing was sent: {:?}", app.status);
    }

    /// A Send that completes while Preferences is open stores what it remembers (the slicer, its
    /// format, the design's copy folder, overwrite and separate objects) in what Cancel puts back
    /// too: a save while the dialog is open writes the Send's choices, Cancel keeps them, and an
    /// edit made in Preferences and never applied is still reverted. Before #36109's review Cancel
    /// put back the values the dialog opened with, so the next Send window lost the Send's choices.
    #[test]
    fn cancel_keeps_what_a_send_stored_and_reverts_what_was_never_applied() {
        use serde_json::json;
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        let mut k = send_window(&mut h);
        h.app.session.path = Some("D/part.scd".into());
        h.call("ui.prefs", json!({"open": "Layout"}));
        h.frames(2);
        k.app.on = false;
        k.slicer = "orca".into();
        k.send_format = "3mf".into();
        k.copy = true;
        k.copy_folder = "D/prints".into();
        k.copy_overwrite = true;
        k.separate = true;
        confirm_send(&mut h.app, &k);
        let edit = h.call("ui.prefs", json!({"send_slicer": "prusa"}));
        assert_eq!(h.app.preferences.send_slicer, "prusa", "an edit in Preferences, not applied: {edit}");
        let held = crate::prefs::held_overlay(&h.app).expect("Preferences is open");
        let saved = &held["preferences"];
        assert_eq!(
            [&saved["send_slicer"], &saved["send_formats"]["orca"], &saved["slicer_copy_folders"]["D/part.scd"]],
            [&json!("orca"), &json!("3mf"), &json!("D/prints")],
            "a save while it is open writes the Send's choices, not the unapplied edit"
        );
        assert_eq!([&saved["slicer_copy_overwrite"], &saved["slicer_separate_objects"]], [&json!(true), &json!(true)]);
        h.call("ui.prefs", json!({"button": "cancel"}));
        assert!(!h.app.prefs_window.shell.open && h.app.prefs_window.shell.snapshot().is_none(), "Cancel closed Preferences");
        let p = &h.app.preferences;
        assert_eq!(p.send_slicer, "orca", "Cancel reverts the unapplied edit to the Send's slicer");
        assert_eq!(p.send_formats.get("orca").map(String::as_str), Some("3mf"));
        assert_eq!(p.slicer_copy_folders.get("D/part.scd").map(String::as_str), Some("D/prints"));
        assert!(p.slicer_copy_overwrite && p.slicer_separate_objects, "Cancel keeps overwrite and separate objects");
    }

    /// #36109 review: the list of apps is edited in the Send to App window alone, so an app added or
    /// removed there while Preferences is open stays added or removed through its Cancel, a save
    /// while it is open writes it, and Apply stays off. Before, Cancel put back the list that
    /// Preferences opened with: an added app was lost with everything filled in for it, the app a
    /// Send had remembered was no longer in the list, and a removed app came back.
    #[test]
    fn cancel_in_preferences_keeps_an_app_added_or_removed_in_send_to_app() {
        use serde_json::json;
        crate::i18n::install();
        let ids = |app: &SolveApp| app.preferences.app_targets.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        let apply = |h: &mut crate::scenario::Harness| h.call("ui.prefs", json!({}))["result"]["apply_enabled"].clone();
        let program = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let form = |name: &str| AddApp { program: program.clone(), name: name.into(), ..AddApp::default() };
        let mut h = crate::scenario::Harness::new();
        let mut k = send_window(&mut h);
        k.app = AppMode { on: true, format: "3mf".into(), adding: None };
        add_app(&mut h.app, &mut k, &form("Old")).unwrap();

        h.call("ui.prefs", json!({"open": "Layout"}));
        h.frames(2);
        add_app(&mut h.app, &mut k, &form("New")).unwrap();
        confirm_send(&mut h.app, &k);
        let added = apply(&mut h);
        let held = crate::prefs::held_overlay(&h.app).expect("Preferences is open");
        h.call("ui.prefs", json!({"button": "cancel"}));
        assert!(!h.app.prefs_window.shell.open && h.app.prefs_window.shell.snapshot().is_none(), "Cancel closed Preferences");
        assert_eq!(ids(&h.app), ["new", "old"], "Cancel keeps the app added in Send to App");
        assert_eq!(h.app.preferences.send_app, "new", "and the app remembered is in the list");
        assert_eq!(held["preferences"]["app_targets"][0]["id"], json!("new"), "a save while Preferences is open writes it");
        assert_eq!(added, json!(false), "it is no Preferences edit, so Apply stays off");

        h.call("ui.prefs", json!({"open": "Layout"}));
        h.frames(2);
        remove_app(&mut h.app, &mut k, "new");
        assert_eq!(k.slicer, "old", "the first app left is chosen");
        let removed = apply(&mut h);
        h.call("ui.prefs", json!({"button": "cancel"}));
        assert_eq!(ids(&h.app), ["old"], "Cancel does not bring a removed app back");
        assert_eq!(removed, json!(false));
    }

    /// With a recommended slicer the person never changed, the saved settings leave the slicer out.
    /// A Send to another slicer while Preferences is open is the person's own choice: the save
    /// while the dialog is open, and the one after its Cancel, both keep it. Before #36109's review
    /// the policy save compared the dialog's opening values with the recommendation and dropped the
    /// Send's slicer, so the next start went back to the recommended one.
    #[test]
    fn a_send_while_preferences_is_open_keeps_its_slicer_over_the_recommended_one() {
        use serde_json::json;
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        let mut k = send_window(&mut h);
        h.app.policy = crate::policy::Policy::from_json(r#"{"Recommended":{"Slicer":"prusa"}}"#);
        crate::policy::enforce(&mut h.app);
        assert_eq!(h.app.preferences.send_slicer, "prusa", "the recommendation is in force");
        let saved =
            |app: &SolveApp| serde_json::from_str::<serde_json::Value>(&app.prefs()).unwrap_or_default()["preferences"]["send_slicer"].clone();
        assert_eq!(saved(&h.app), serde_json::Value::Null, "the untouched recommendation is not saved");
        h.call("ui.prefs", json!({"open": "Layout"}));
        h.frames(2);
        k.app.on = false;
        k.slicer = "orca".into();
        confirm_send(&mut h.app, &k);
        assert_eq!(saved(&h.app), json!("orca"), "a save while Preferences is open keeps the Send's slicer");
        h.call("ui.prefs", json!({"button": "cancel"}));
        assert!(!h.app.prefs_window.shell.open && h.app.prefs_window.shell.snapshot().is_none(), "Cancel closed Preferences");
        assert_eq!(h.app.preferences.send_slicer, "orca");
        assert_eq!(saved(&h.app), json!("orca"), "and so does the save after Cancel");
    }

    /// #36109 review: another slicer than the recommended one is the person's choice in the policy's
    /// bookkeeping, live and in what Preferences' Cancel puts back. With a recommended slicer
    /// untouched and Preferences open, a Send to another slicer leaves Apply off. Before, the next
    /// frame marked only the live slicer as chosen, which turned Apply on with nothing to apply.
    /// Sent with Preferences closed it is saved, and so is the recommended one the person goes back
    /// to after it: from then on no recommendation replaces their choice.
    #[test]
    fn a_send_marks_its_slicer_chosen_live_and_in_what_cancel_puts_back() {
        use serde_json::json;
        crate::i18n::install();
        let saved =
            |app: &SolveApp| serde_json::from_str::<serde_json::Value>(&app.prefs()).unwrap_or_default()["preferences"]["send_slicer"].clone();
        let apply = |h: &mut crate::scenario::Harness| h.call("ui.prefs", json!({}))["result"]["apply_enabled"].clone();
        let recommended = |h: &mut crate::scenario::Harness| {
            h.app.policy = crate::policy::Policy::from_json(r#"{"Recommended":{"Slicer":"prusa"}}"#);
            crate::policy::enforce(&mut h.app);
            assert_eq!(h.app.preferences.send_slicer, "prusa", "the recommendation is in force");
        };

        let mut h = crate::scenario::Harness::new();
        let mut k = send_window(&mut h);
        recommended(&mut h);
        h.call("ui.prefs", json!({"open": "Layout"}));
        h.frames(2);
        assert_eq!(apply(&mut h), json!(false), "nothing to apply when Preferences opens");
        k.app.on = false;
        k.slicer = "orca".into();
        confirm_send(&mut h.app, &k);
        crate::policy::enforce(&mut h.app);
        h.frames(1);
        assert_eq!(h.app.preferences.send_slicer, "orca");
        assert_eq!(apply(&mut h), json!(false), "the Send's slicer is no Preferences edit, so Apply stays off");
        h.call("ui.prefs", json!({"button": "cancel"}));
        assert_eq!(h.app.preferences.send_slicer, "orca", "Cancel keeps the Send's slicer");

        let mut h = crate::scenario::Harness::new();
        let mut k = send_window(&mut h);
        recommended(&mut h);
        k.app.on = false;
        for slicer in ["orca", "prusa"] {
            k.slicer = slicer.into();
            confirm_send(&mut h.app, &k);
            crate::policy::enforce(&mut h.app);
            assert_eq!(saved(&h.app), json!(slicer), "a slicer the person picked is saved as their choice");
        }
    }

    /// Someone who never picked a slicer keeps following the organization's recommendation, however
    /// often they send with it: the window opens with it filled in, so a Send with it is no choice.
    /// With Preferences closed, and with it open and then cancelled, a Send to the untouched
    /// recommended slicer stays out of the saved settings and leaves Apply off, and the next start
    /// with another slicer recommended uses that one. Before (#36109 review) the first Send marked
    /// the recommendation as the person's own and pinned it for good.
    #[test]
    fn a_send_with_the_untouched_recommended_slicer_is_no_choice_and_the_next_recommendation_applies() {
        use serde_json::json;
        crate::i18n::install();
        for preferences_open in [false, true] {
            let mut h = crate::scenario::Harness::new();
            let mut k = send_window(&mut h);
            h.app.policy = crate::policy::Policy::from_json(r#"{"Recommended":{"Slicer":"prusa"}}"#);
            crate::policy::enforce(&mut h.app);
            if preferences_open {
                h.call("ui.prefs", json!({"open": "Layout"}));
                h.frames(2);
            }
            k.app.on = false;
            k.slicer = "prusa".into();
            for _ in 0..2 {
                confirm_send(&mut h.app, &k);
                crate::policy::enforce(&mut h.app);
                h.frames(1);
            }
            if preferences_open {
                let apply = h.call("ui.prefs", json!({}))["result"]["apply_enabled"].clone();
                assert_eq!(apply, json!(false), "a Send is no Preferences edit, so Apply stays off");
                h.call("ui.prefs", json!({"button": "cancel"}));
            }
            assert_eq!(h.app.preferences.send_slicer, "prusa", "Preferences open: {preferences_open}");
            let file = h.app.prefs();
            let saved: serde_json::Value = serde_json::from_str(&file).unwrap();
            assert_eq!(
                saved["preferences"].get("send_slicer"),
                None,
                "the recommendation is saved as a choice, Preferences open: {preferences_open}"
            );
            let mut next = crate::scenario::Harness::new();
            next.app.policy = crate::policy::Policy::from_json(r#"{"Recommended":{"Slicer":"orca"}}"#);
            next.app.load_prefs(&file);
            assert_eq!(next.app.preferences.send_slicer, "orca", "the new recommendation applies, Preferences open: {preferences_open}");
        }
    }

    /// #35939: "Each body as its own object" sends `objects: "body"` with a 3MF, and nothing with
    /// a format that has no objects; off, the command is as before.
    #[test]
    fn each_body_as_its_own_object_sends_objects_body_with_a_3mf() {
        let k = SaveMesh {
            format: 1,
            quality: 0,
            open: true,
            slicer: "bambu".into(),
            send_format: "3mf".into(),
            stale: false,
            shown: None,
            side_by_side: false,
            copy: false,
            copy_folder: String::new(),
            copy_overwrite: false,
            separate: true,
            threads: ThreadsRow::default(),
            app: AppMode::default(),
            flat_faces: 0,
            units: 0,
            solids: 0,
            custom: CustomQuality::default(),
        };
        let mut input = SelInput::new("Bodies", BODIES, true);
        input.items = vec![Sel::Body { name: "Housing".into() }, Sel::Body { name: "Lid".into() }];
        let send = |k: &SaveMesh| commands(k, std::slice::from_ref(&input)).unwrap().remove(0).1;
        assert_eq!(send(&k)["objects"], "body");
        assert_eq!(send(&SaveMesh { send_format: String::new(), ..k.clone() })["objects"], "body");
        assert!(send(&SaveMesh { send_format: "stl".into(), ..k.clone() }).get("objects").is_none());
        assert!(send(&SaveMesh { separate: false, ..k.clone() }).get("objects").is_none());
    }

    #[test]
    fn send_to_slicer_asks_for_bodies_and_a_slicer_and_uses_chosen_format() {
        let k = SaveMesh {
            format: 1,
            quality: 0,
            flat_faces: 0,
            units: 0,
            solids: 0,
            custom: CustomQuality::default(),
            open: true,
            slicer: "prusa".into(),
            send_format: "3mf".into(),
            stale: false,
            shown: None,
            side_by_side: false,
            copy: false,
            copy_folder: String::new(),
            copy_overwrite: false,
            separate: false,
            app: AppMode::default(),
            threads: ThreadsRow::default(),
        };
        let mut input = SelInput::new("Bodies", BODIES, true);
        assert!(commands(&k, std::slice::from_ref(&input)).is_err());
        input.items = vec![Sel::Body { name: "Part".into() }];
        let cmds = commands(&k, std::slice::from_ref(&input)).unwrap();
        assert_eq!(cmds, [("file.send_to_slicer".to_string(), json!({"slicer": "prusa", "bodies": ["Part"], "format": "3mf"}))]);

        // When STL is chosen, file.send_to_slicer sends STL; STEP likewise (#16089).
        let k_stl = SaveMesh { send_format: "stl".into(), ..k.clone() };
        let cmds_stl = commands(&k_stl, std::slice::from_ref(&input)).unwrap();
        assert_eq!(cmds_stl, [("file.send_to_slicer".to_string(), json!({"slicer": "prusa", "bodies": ["Part"], "format": "stl"}))]);
        let (_, step) = commands(&SaveMesh { send_format: "step".into(), ..k.clone() }, std::slice::from_ref(&input)).unwrap().remove(0);
        assert_eq!(step["format"], "step");
        // No slicer chosen yet in the window: 3MF, as before the Format row.
        let (_, unset) = commands(&SaveMesh { send_format: String::new(), ..k.clone() }, std::slice::from_ref(&input)).unwrap().remove(0);
        assert_eq!(unset["format"], "3mf");

        // EasyPrint always sends 3mf regardless of the format chosen
        let k_ep = SaveMesh { slicer: EASYPRINT.into(), send_format: "stl".into(), ..k.clone() };
        let cmds_ep = commands(&k_ep, std::slice::from_ref(&input)).unwrap();
        assert_eq!(cmds_ep, [("file.open_in_easyprint".to_string(), json!({"bodies": ["Part"], "format": "3mf"}))]);

        // Save as mesh is a plain export in the chosen format: no slicer in it, whatever was set.
        let save = SaveMesh { format: 2, open: false, slicer: "prusa".into(), ..k.clone() };
        let (id, p) = commands(&save, std::slice::from_ref(&input)).unwrap().remove(0);
        assert_eq!((id.as_str(), p["format"].as_str(), p.get("slicer")), ("file.save_mesh", Some("3mf-tagged"), None));
        assert_eq!(button(&save), "Save");
        assert_eq!(button(&k), "Send");
        assert!(commands(&SaveMesh { slicer: String::new(), ..k }, &[input]).is_err());
    }

    fn entries(ids: &[&str]) -> Vec<Entry> {
        let slicer = |id: &str| slicers::Slicer { id: id.into(), name: id.into(), command: vec![id.into()], icon: None, prusa_major: None };
        ids.iter().map(|id| Entry { key: (*id).into(), slicer: slicer(id), label: (*id).into(), user: false }).collect()
    }

    fn sending(slicer: &str) -> SaveMesh {
        SaveMesh {
            format: 1,
            quality: 0,
            flat_faces: 0,
            units: 0,
            solids: 0,
            custom: CustomQuality::default(),
            open: true,
            slicer: slicer.into(),
            send_format: String::new(),
            stale: false,
            shown: None,
            side_by_side: false,
            copy: false,
            copy_folder: String::new(),
            copy_overwrite: false,
            separate: false,
            app: AppMode::default(),
            threads: ThreadsRow::default(),
        }
    }

    #[test]
    fn preselect_format_defaults_to_stl_for_chitubox_and_3mf_for_prusa() {
        let entries = entries(&["chitubox", "prusa"]);
        let none = BTreeMap::new();
        let mut k = sending("chitubox");
        preselect_format(&mut k, &entries, &none);
        assert_eq!(k.send_format, "stl", "ChiTuBox should default to STL");

        k.slicer = "prusa".into();
        preselect_format(&mut k, &entries, &none);
        assert_eq!(k.send_format, "3mf", "PrusaSlicer should default to 3MF");

        k.slicer = EASYPRINT.into();
        preselect_format(&mut k, &entries, &none);
        assert_eq!(k.send_format, "3mf", "EasyPrint should preselect 3MF");
    }

    /// #16089: a slicer starts from the format it was last sent. A remembered format the slicer
    /// no longer takes is not used, and EasyPrint keeps 3MF.
    #[test]
    fn preselect_format_takes_the_format_each_slicer_was_last_sent() {
        let snapmaker_entries = entries(&["snapmaker"]);
        let entries = entries(&["orca", "bambu", "cura"]);
        let remembered: BTreeMap<String, String> =
            [("orca", "step"), ("cura", "step"), (EASYPRINT, "stl")].map(|(a, b)| (a.to_string(), b.to_string())).into();
        let mut k = sending("orca");
        preselect_format(&mut k, &entries, &remembered);
        assert_eq!(k.send_format, "step");
        k.slicer = "bambu".into();
        preselect_format(&mut k, &entries, &remembered);
        assert_eq!(k.send_format, "3mf", "never sent to: its default");
        k.slicer = "cura".into();
        preselect_format(&mut k, &entries, &remembered);
        assert_eq!(k.send_format, "3mf", "Cura does not take STEP");
        k.slicer = EASYPRINT.into();
        preselect_format(&mut k, &entries, &remembered);
        assert_eq!(k.send_format, "3mf");
        // Sent to while it was a desktop entry SolidCraft did not know: that format still.
        let remembered: BTreeMap<String, String> = [("desktop-snapmakerorca".to_string(), "stl".to_string())].into();
        let mut k = sending("snapmaker");
        preselect_format(&mut k, &snapmaker_entries, &remembered);
        assert_eq!(k.send_format, "stl");
    }

    /// An organization's MeshExportFormat is the format sent to each slicer that takes it, over the
    /// one the slicer was last sent; a slicer that does not take it, and EasyPrint, keep their own.
    #[test]
    fn the_mesh_format_policy_sets_the_format_sent_to_a_slicer_that_takes_it() {
        let entries = entries(&["orca", "chitubox"]);
        assert_eq!(policy_send_format(Some("stl"), "orca", &entries), Some("stl"));
        assert_eq!(policy_send_format(Some("3mf-tagged"), "orca", &entries), Some("3mf-tagged"));
        assert_eq!(policy_send_format(Some("3mf"), "chitubox", &entries), None, "a resin slicer takes STL only");
        assert_eq!(policy_send_format(Some("stl"), "chitubox", &entries), Some("stl"));
        assert_eq!(policy_send_format(Some("stl"), EASYPRINT, &entries), None, "EasyPrint is sent 3MF");
        assert_eq!(policy_send_format(None, "orca", &entries), None, "no policy, no override");
    }

    /// #16089: each slicer is offered the formats it takes: STEP for the slicers that read it,
    /// STL alone for a resin slicer (which then has no Format row).
    #[test]
    fn the_format_row_offers_what_the_slicer_takes() {
        let names = |id: &str| {
            let e = entries(&[id]);
            offered_formats(e.first().map(|e| e.slicer.target())).into_iter().map(|f| f.1).collect::<Vec<_>>()
        };
        for id in ["orca", "bambu", "prusa", "superslicer", "qidi", "snapmaker"] {
            assert_eq!(names(id), ["stl", "3mf", "3mf-tagged", "step"], "{id}");
        }
        assert_eq!(names("cura"), ["stl", "3mf", "3mf-tagged"]);
        assert_eq!(names("chitubox"), ["stl"]);
        assert!(offered_formats(None).is_empty());
    }

    #[test]
    fn a_slicer_starts_from_the_first_format_it_takes() {
        let all = SEND_FORMATS;
        assert_eq!(first_format(Some("step"), "3mf", &all), "step");
        assert_eq!(first_format(None, "3mf", &all), "3mf");
        assert_eq!(first_format(Some("step"), "3mf", &all[..3]), "3mf");
        assert_eq!(first_format(None, "3mf", &[("STL", "stl")]), "stl");
        assert_eq!(first_format(None, "3mf", &[]), "3mf");
    }

    /// #24613: Save As Mesh asks about threads only for a design with cosmetic ones. Modeled in the
    /// file, with a clearance typed in the design's inches, the window writes the file the command
    /// writes for the same choice, says so, and leaves the design as it was; the choice is there the
    /// next time. A clearance that is no length, or below 0, is refused before a file is asked for.
    #[test]
    fn save_as_mesh_models_the_cosmetic_threads_in_the_file_only() {
        use crate::dialogs_thread::tests::choose;
        let mut h = crate::scenario::Harness::new();
        let out = h.dir.join("stud.stl");
        let picked = out.to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(picked.clone())))));
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        h.app.run("solid.cylinder", json!({"radius": "3 mm", "height": "16 mm", "body_name": "Stud"})).unwrap();
        let open = |h: &mut crate::scenario::Harness| {
            h.app.start("file.save_mesh");
            h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Stud".into() }];
            h.frames(3);
        };
        let asked = |h: &crate::scenario::Harness| crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).map(|mut c| c.remove(0).1);
        // A closed list publishes only the point to click, no rectangle.
        let row = |id: &str| crate::scenario::handle_at(&format!("dialog:{id}")).is_some();
        let state = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::SaveMesh(k)) => format!("{:?}, rows {:?}", k.threads, solidcraft_ui_registry::handles("dialog:")),
            other => format!("{other:?}"),
        };
        // No thread: no row, and a choice made in another design asks for nothing here.
        h.app.preferences.save_mesh_threads = true;
        open(&mut h);
        assert!(!row("ui.save_mesh.threads"), "a design without threads is not asked");
        assert_eq!(asked(&h).unwrap().get("model_threads"), None);
        crate::dialogs::cancel(&mut h.app);
        h.app.preferences.save_mesh_threads = false;

        let thread = json!({"face": [3, 0, 8], "designation": "M6", "length": "10 mm", "from": [3, 0, 0], "name": "Thread"});
        h.app.run("solid.thread", thread).unwrap();
        let before = h.app.session.doc.clone();
        open(&mut h);
        assert!(row("ui.save_mesh.threads"), "a design with a cosmetic thread is asked: {}", state(&h));
        assert!(!row("ui.thread_clearance"), "as in the design at first, so no clearance: {}", state(&h));
        assert_eq!(asked(&h).unwrap().get("model_threads"), None);
        choose(&mut h, "ui.save_mesh.threads", "Modeled in the file");
        h.frames(2);
        assert!(row("ui.thread_clearance"), "a thread modeled in the file has a clearance: {}", state(&h));
        let plain = asked(&h).unwrap();
        assert_eq!((&plain["model_threads"], plain.get("thread_clearance")), (&json!("all"), None), "no clearance unless typed");
        let clearance = |h: &mut crate::scenario::Harness, text: &str| {
            crate::dialogs_thread::tests::type_in(h, "ui.thread_clearance", text);
            asked(h).map(|p| p["thread_clearance"].as_f64())
        };
        assert_eq!(clearance(&mut h, "-0.01"), Err("the clearance must be a length of 0 or more".into()));
        assert!(clearance(&mut h, "wide").is_err());
        let typed = clearance(&mut h, "0.005").unwrap().unwrap();
        assert!((typed - 0.127).abs() < 1e-12, "0.005 in is {typed} mm");

        let mut p = asked(&h).unwrap();
        let d = h.app.dialog.take().unwrap();
        let Kind::SaveMesh(k) = &d.kind else { panic!("Save As Mesh is open") };
        run(&mut h.app, k, &d.inputs).unwrap();
        h.frames(3);
        h.settle();
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(status.ends_with("Threads of the design modeled for the file: 1"), "{status}");
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &before), "the design is not touched");
        std::fs::create_dir(h.dir.join("direct")).unwrap();
        let direct = h.dir.join("direct").join("stud.stl");
        p["path"] = json!(direct);
        h.app.session.execute("file.save_mesh", &p).unwrap();
        assert!(std::fs::read(&out).unwrap() == std::fs::read(&direct).unwrap(), "the file the command writes for this choice");

        open(&mut h);
        assert_eq!(asked(&h).unwrap()["thread_clearance"].as_f64(), Some(typed), "the choice is kept for the next file");
    }

    /// The Send windows send the choice too, EasyPrint and an app among them; a copy of the design
    /// file keeps the design as it is, so it is not asked for there.
    #[test]
    fn every_send_window_sends_the_choice_of_threads() {
        let mut input = SelInput::new("Bodies", BODIES, true);
        input.items = vec![Sel::Body { name: "Stud".into() }];
        let threads = ThreadsRow { cosmetic: 2, modeled: true, clearance: "0.2".into(), mm: Ok(0.2) };
        let asks = |k: SaveMesh| {
            let (id, p) = commands(&SaveMesh { threads: threads.clone(), ..k }, std::slice::from_ref(&input)).unwrap().remove(0);
            (id, p.get("model_threads").cloned(), p.get("thread_clearance").cloned())
        };
        let choice = |id: &str| (id.to_string(), Some(json!("all")), Some(json!(0.2)));
        assert_eq!(asks(sending("prusa")), choice("file.send_to_slicer"));
        assert_eq!(asks(sending(EASYPRINT)), choice("file.open_in_easyprint"));
        assert_eq!(asks(app_dialog("fake", "stl")), choice("file.send_to_app"));
        assert_eq!(asks(app_dialog("fake", "sc")), ("file.send_to_app".into(), None, None));
    }

    /// A thread that went into the file otherwise than asked for is named in a warning that stays,
    /// also when the file was kept in the user's folder; a body left out is named once, and the
    /// lines a mesh gets for its narrow faces, which every thread has, are not shown.
    #[test]
    fn the_status_names_the_threads_that_went_in_otherwise() {
        let mut h = crate::scenario::Harness::new();
        let warnings = [
            "Bad: skipped: it has no faces",
            "Stud: face 2: smallest angle 3.16°, short of the 25° asked (stopped by: Narrow, Corner)",
            "Taper is written at its own size, without the clearance: it seals along its taper",
        ];
        for kept in [false, true] {
            let sent = json!({"path": "/kept/out.3mf", "slicer": "OrcaSlicer", "copy": kept, "skipped": ["Bad"], "modelled_threads": 4, "warnings": warnings});
            report(&mut h.app, &sent);
            let (status, _, sticky) = h.app.status.clone().unwrap();
            assert!(status.contains("Threads of the design modeled for the file: 4\nTaper is written at its own size"), "{status}");
            assert!(sticky && !status.contains("skipped: it has no faces") && !status.contains("face 2"), "{status}");
        }
        report(&mut h.app, &json!({"path": "/tmp/out.3mf", "modelled_threads": 4}));
        assert!(h.app.status.as_ref().is_some_and(|s| !s.2 && s.0.ends_with("Threads of the design modeled for the file: 4")), "{:?}", h.app.status);
        // The slicer or the app would not start, but the file is there to be opened by hand.
        type Say = fn(&mut SolveApp, &Value);
        for (key, say) in [("slicer_error", report as Say), ("app_error", report_app as Say)] {
            say(&mut h.app, &json!({"path": "/tmp/out.3mf", key: "it did not start", "modelled_threads": 4, "warnings": warnings}));
            let (status, _, error) = h.app.status.clone().unwrap();
            assert!(error && status.starts_with("it did not start\nThreads of the design"), "{key}: {status}");
            assert!(status.contains("Taper is written at its own size"), "{key}: {status}");
            assert!(h.app.status_sticky_at.is_some(), "{key}: it must not go unread");
            say(&mut h.app, &json!({"path": "/tmp/out.3mf", key: "it did not start", "modelled_threads": 4}));
            assert!(h.app.status_sticky_at.is_none(), "{key}: every thread went in as asked for");
        }
    }

    /// What takes the place of the line that named the threads names them again: a slicer that was started and cannot be
    /// found, one that never got ready, and an app that ended with an error just after its start. The file is saved in all
    /// three, and whoever opens it by hand has to know of a thread without its clearance.
    #[test]
    fn a_program_that_fails_after_its_start_leaves_the_threads_named() {
        let mut h = crate::scenario::Harness::new();
        let sent = |warnings: Value| json!({"starting": "Ghost Slicer", "path": "/tmp/part.3mf", "modelled_threads": 2, "warnings": warnings});
        let own_size = "Taper is written at its own size, without the clearance: it seals along its taper";
        type Fail = fn(&mut crate::scenario::Harness, &Value);
        let lost: Fail = |h, sent| begin_wait(&mut h.app, json!({"slicer": "no such slicer anywhere"}), sent);
        let never_ready: Fail = |h, sent| {
            let (say, done) = std::sync::mpsc::channel();
            say.send(false).unwrap();
            let slicer = slicers::Slicer { id: "ghost".into(), name: "Ghost Slicer".into(), command: vec![], icon: None, prusa_major: None };
            h.app.slicer_wait = Some(SlicerWait { done, slicer, result: sent.clone() });
            tick_wait(&mut h.app, &egui::Context::default());
            assert!(h.app.slicer_wait.is_none());
        };
        let ended: Fail = |h, sent| {
            let (name, path) = ("Ghost Slicer".to_string(), "/tmp/part.3mf".to_string());
            let said = h.app.status.as_ref().map(|s| s.0.clone());
            let started = AppExit { pid: 0, name, path, sent: sent.clone(), said, written: None, until: web_time::Instant::now() };
            app_ended(&mut h.app, &started, apps::Exit { code: Some(3) });
        };
        for (what, fail) in [("lost", lost), ("never ready", never_ready), ("ended with an error", ended)] {
            fail(&mut h, &sent(json!([own_size])));
            let (status, _, error) = h.app.status.clone().unwrap();
            assert!(error && status.contains("Ghost Slicer") && status.contains("/tmp/part.3mf"), "{what}: {status}");
            assert!(status.ends_with(&format!("modeled for the file: 2\n{own_size}")), "{what}: {status}");
            assert!(h.app.status_sticky_at.is_some(), "{what}: it must not go unread");
            // (the next send says that it starts, which takes the line above away)
            h.app.set_status("starting", false);
            fail(&mut h, &sent(json!([])));
            assert!(h.app.status_sticky_at.is_none(), "{what}: every thread went in as asked for");
        }
    }

    /// A failure that comes late does not take the place of the unread warning about a newer file (#38017 review): the first
    /// app ends with an error after a second file was written, with a thread at its own size, for an app that did not
    /// start. Whoever opens the second file by hand still sees it. The first send's own warning is replaced, not doubled,
    /// and the warning goes when it is dismissed. Before, only the first file was named.
    #[test]
    fn a_late_failure_leaves_the_unread_warning_of_a_newer_file() {
        let mut h = crate::scenario::Harness::new();
        let sent = |path: &str, name: &str| {
            let warning = format!("{name} is written at its own size, without the clearance: it seals along its taper");
            json!({"path": path, "modelled_threads": 1, "warnings": [warning]})
        };
        let first = sent("/tmp/first.3mf", "Alpha");
        report_app(&mut h.app, &json!({"app": "Ghost App", "command": ["ghost"], "path": "/tmp/first.3mf", "warnings": first["warnings"]}));
        let said = h.app.status.as_ref().map(|s| s.0.clone());
        let (name, path) = ("Ghost App".to_string(), "/tmp/first.3mf".to_string());
        let started = AppExit { pid: 0, name, path, sent: first, said, written: None, until: web_time::Instant::now() };
        let ends = |h: &mut crate::scenario::Harness| {
            app_ended(&mut h.app, &started, apps::Exit { code: Some(3) });
            h.app.status.clone().unwrap().0
        };
        let alone = ends(&mut h);
        assert_eq!(alone.matches("Alpha").count(), 1, "its own warning once: {alone}");
        not_started(&mut h.app, "No second app", &sent("/tmp/second.3mf", "Beta"));
        let newer = h.app.status.clone().unwrap().0;
        let both = ends(&mut h);
        assert_eq!(both, format!("{alone}\n{newer}"));
        assert!(newer.contains("Beta") && h.app.status_sticky_at == h.app.status.as_ref().map(|s| s.1), "it must not go unread");
        h.app.set_status("Something else", false);
        assert_eq!(ends(&mut h), alone, "nothing was unread");
    }

    /// Two apps started within the same few seconds are both watched (#38017 review): each that ends with an error is
    /// said with its own file's threads, once. Before, the second start took the watch from the first.
    #[test]
    fn every_app_just_started_is_watched_for_its_own_failure() {
        let mut h = crate::scenario::Harness::new();
        for (pid, thread) in [(1, "Alpha"), (2, "Beta"), (3, "Gamma")] {
            let warning = format!("{thread} is written at its own size, without the clearance: it seals along its taper");
            let (name, path) = (format!("App {pid}"), format!("/tmp/{thread}.3mf"));
            let sent = json!({"app": name, "command": ["ghost"], "path": path, "modelled_threads": 1, "warnings": [warning]});
            report_app(&mut h.app, &sent);
            let said = h.app.status.as_ref().map(|s| s.0.clone());
            let until = web_time::Instant::now() + EXIT_WINDOW;
            h.app.app_exits.push(AppExit { pid, name, path, sent, said, written: None, until });
        }
        let ctx = egui::Context::default();
        let failed = |ended: u32| move |pid: u32| (pid == ended).then_some(apps::Exit { code: Some(3) });
        for ended in [1, 3] {
            watch_exits(&mut h.app, &ctx, failed(ended));
        }
        assert_eq!(h.app.app_exits.iter().map(|w| w.pid).collect::<Vec<_>>(), [2], "the one still running is watched on");
        let status = h.app.status.clone().unwrap().0;
        for said in ["App 1 exited", "/tmp/Alpha.3mf", "Alpha is", "App 3 exited", "/tmp/Gamma.3mf", "Gamma is"] {
            assert_eq!(status.matches(said).count(), 1, "{said}: {status}");
        }
        assert!(h.app.status_sticky_at.is_some(), "it must not go unread");
    }

    /// A late failure says nothing of the threads once another file was written over the one it was about (#38017
    /// review): the report is the first file's, and the path now holds the second.
    #[test]
    fn a_late_failure_says_nothing_of_the_threads_of_a_file_written_over() {
        let mut h = crate::scenario::Harness::new();
        let file = h.dir.join("kept.3mf");
        std::fs::write(&file, "first").unwrap();
        let path = file.to_string_lossy().into_owned();
        let warning = "Alpha is written at its own size, without the clearance: it seals along its taper";
        let started = AppExit {
            pid: 0,
            name: "Ghost App".into(),
            sent: json!({"path": path, "modelled_threads": 1, "warnings": [warning]}),
            said: None,
            written: written_at(&path),
            path,
            until: web_time::Instant::now(),
        };
        let ends = |h: &mut crate::scenario::Harness| {
            h.app.set_status("starting", false);
            app_ended(&mut h.app, &started, apps::Exit { code: Some(3) });
            h.app.status.clone().unwrap().0
        };
        assert!(ends(&mut h).contains("Alpha"), "the file is the one sent");
        let later = started.written.unwrap() + std::time::Duration::from_secs(2);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(later).unwrap();
        let status = ends(&mut h);
        assert!(status.contains("Ghost App") && !status.contains("Alpha") && !status.contains("Threads"), "{status}");
    }

    /// Each warning about a thread is said in the user's language, with the names as the user wrote them; what is
    /// about something else stays as it is.
    #[test]
    fn a_thread_warning_is_said_in_the_language_of_the_window() {
        crate::i18n::install();
        let reply = json!({"modelled_threads": 1, "warnings": [
            "Rod: face 2 is narrow",
            "My rod is written at its own size, without the clearance: modeling it failed (no room)",
            "Post stays a cosmetic thread in the file: modeling it made Fillet1, Shell1 fail",
            "a tapped hole takes no clearance, so its thread is written at its own size: Tap1, Tap2",
        ]});
        let warnings: Vec<&str> = solidcraft_engine::thread_warnings(&reply).collect();
        assert_eq!(warnings.len(), 3);
        let _english = solidcraft_ui_text::scope("en");
        assert_eq!(thread_lines(&reply).0.lines().skip(2).collect::<Vec<_>>(), warnings, "English is the engine's own words");
        let _language = solidcraft_ui_text::scope("pl");
        let said = thread_lines(&reply).0;
        for line in [
            "My rod: zapisany w swoim wymiarze, bez luzu: modelowanie nie powiodło się (no room)",
            "Post: w pliku pozostaje gwintem kosmetycznym: po jego wymodelowaniu nie działają: Fillet1, Shell1",
            "Otwór gwintowany nie ma luzu, więc jego gwint zapisano w swoim wymiarze: Tap1, Tap2",
        ] {
            assert!(said.lines().any(|l| l == line), "{line} in {said}");
        }
    }

    #[test]
    fn a_remembered_quality_goes_to_save_but_not_to_send() {
        let mut input = SelInput::new("Bodies", BODIES, true);
        input.items = vec![Sel::Body { name: "Part".into() }];
        let k = SaveMesh {
            format: 0,
            quality: 2,
            flat_faces: 0,
            units: 0,
            solids: 0,
            custom: CustomQuality::default(),
            open: true,
            slicer: "prusa".into(),
            send_format: String::new(),
            stale: false,
            shown: None,
            side_by_side: false,
            copy: false,
            copy_folder: String::new(),
            copy_overwrite: false,
            separate: false,
            app: AppMode::default(),
            threads: ThreadsRow::default(),
        };
        let (_, sent) = commands(&k, std::slice::from_ref(&input)).unwrap().remove(0);
        assert_eq!(sent.get("quality"), None, "sending has no quality row: the default applies");
        let (_, saved) = commands(&SaveMesh { open: false, ..k }, &[input]).unwrap().remove(0);
        assert_eq!(saved["quality"], "finest");
    }

    /// The Export file name preference names the file every export offers: File › Export, Save As
    /// Mesh and a body's right-click Export…. With no template, a whole-design export offers the
    /// design name; the `{body}` template still offers the body name (#18244).
    #[test]
    fn exports_offer_the_name_the_export_file_name_preference_makes() {
        let mut h = crate::scenario::Harness::new();
        let offered = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let (seen, dir) = (offered.clone(), h.dir.clone());
        h.app.services.pick_save = Some(Box::new(move |name, _| {
            seen.borrow_mut().push(name.to_string());
            Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))
        }));
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Base"})).unwrap();
        h.app.session.doc_mut().name = "Bracket".into();
        let mut bodies = SelInput::new("Bodies", BODIES, true);
        bodies.items = vec![Sel::Body { name: "Base".into() }];
        let stl = SaveMesh {
            format: 0,
            quality: 0,
            flat_faces: 0,
            units: 0,
            solids: 0,
            custom: CustomQuality::default(),
            open: false,
            slicer: String::new(),
            send_format: String::new(),
            stale: false,
            shown: None,
            side_by_side: false,
            copy: false,
            copy_folder: String::new(),
            copy_overwrite: false,
            separate: false,
            app: AppMode::default(),
            threads: ThreadsRow::default(),
        };
        let offer = |h: &mut crate::scenario::Harness| {
            // One file picker at a time: the STEP export finishes before the mesh asks.
            crate::toolbar::export(&mut h.app, "step");
            h.frames(3);
            h.settle();
            run(&mut h.app, &stl, std::slice::from_ref(&bodies)).unwrap();
            h.frames(3);
            h.settle();
            // A body's right-click menu: Export….
            let item = crate::context_menu::act("ui.export", "Export…", "export").with(json!({"bodies": ["Base"]}));
            crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
            h.frames(3);
            h.settle();
            offered.borrow_mut().drain(..).collect::<Vec<_>>()
        };
        assert_eq!(offer(&mut h), ["Bracket.step", "Bracket.stl", "Bracket.step"], "a single-body design uses its design name");

        h.app.preferences.export_name = "{body}".into();
        assert_eq!(offer(&mut h), ["Base.step", "Base.stl", "Base.step"], "the old naming stays available");

        h.app.preferences.export_name = "{design}-{body}".into();
        assert_eq!(offer(&mut h), ["Bracket-Base.step", "Bracket-Base.stl", "Bracket-Base.step"]);
        assert!(h.dir.join("Bracket-Base.step").is_file() && h.dir.join("Bracket-Base.stl").is_file(), "the files are written");

        // Design properties are placeholders too, set as File › Design Properties sets them.
        h.app.run("document.metadata.set", json!({"values": {"part_number": "RV-102", "revision": "C"}})).unwrap();
        h.app.preferences.export_name = "{part_number}_rev{revision}".into();
        assert_eq!(offer(&mut h), ["RV-102_revC.step", "RV-102_revC.stl", "RV-102_revC.step"]);
    }

    /// The Send to Slicer file name preference names the file a slicer is sent. Left empty, the
    /// default, no name is asked for and `file.send_to_slicer` names the file as before.
    #[test]
    fn the_slicer_file_name_preference_names_the_file_a_slicer_is_sent() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Base"})).unwrap();
        h.app.session.doc_mut().name = "Bracket".into();
        let name = |h: &crate::scenario::Harness| crate::export_name::sent(&h.app, Some("Base"));
        assert_eq!(h.app.preferences.slicer_file_name, "", "empty by default");
        assert_eq!(name(&h), None, "empty: the command names the file as before");
        // The Export file name preference is for the save dialogs only.
        h.app.preferences.export_name = "{design}".into();
        assert_eq!(name(&h), None);

        h.app.preferences.slicer_file_name = "{design}-{body}".into();
        assert_eq!(name(&h).as_deref(), Some("Bracket-Base"));
        h.app.run("document.metadata.set", json!({"values": {"part_number": "RV-102", "revision": "C"}})).unwrap();
        h.app.preferences.slicer_file_name = "{part_number}_rev{revision}".into();
        assert_eq!(name(&h).as_deref(), Some("RV-102_revC"));
        h.app.preferences.slicer_file_name = "///".into();
        assert_eq!(name(&h), None, "nothing usable is left: the old name");

        // Every name the preference makes is one `file.send_to_slicer` takes as `name`.
        let long_device = format!("CON.{}", "🔧".repeat(59));
        for template in
            [" .{design}. ", "{design}/{body}:?", "CON", "nul.v2", &long_device, "a\tb", &"{design}".repeat(100), &"🔧".repeat(70), "..{body}"]
        {
            h.app.preferences.slicer_file_name = template.into();
            let made = name(&h).unwrap_or_else(|| panic!("{template:?} makes a name"));
            assert_eq!(solidcraft_engine::slicer_files::check_name(&made), Ok(()), "{template:?} gave {made:?}");
        }
    }

    /// Send, as the Send to Slicer window runs it, writes the file under the preference's name
    /// and hands that file to the slicer.
    #[cfg(unix)]
    #[test]
    fn send_writes_the_file_under_the_name_the_preference_makes() {
        let _turn = SlicerTurn::take();
        let (mut app, seen, params) = app_with_fake_slicer("name");
        app.session.doc_mut().name = "Bracket".into();
        app.preferences.slicer_file_name = "{design}-{body}".into();
        send_to_slicer(&mut app, params);
        assert_eq!(sent(&seen), 1);
        let file = std::path::PathBuf::from(std::fs::read_to_string(&seen).unwrap().trim());
        assert_eq!(file.file_name().unwrap(), "Bracket-Part.3mf");
        assert!(std::fs::read(&file).unwrap().starts_with(b"PK"), "the file is written");
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir_all(seen.parent().unwrap());
    }

    /// A picked body of a multi-body design keeps its own name; selecting every body uses
    /// the design's name. The template always overrides both defaults.
    #[test]
    fn mesh_export_names_a_subset_differently_from_the_whole_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Base"})).unwrap();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4,"corner":[10,0,0],"operation":"new_body","body_name":"Lid"})).unwrap();
        h.app.session.doc_mut().name = "Bracket".into();
        let base = vec!["Base".to_string()];
        let both = vec!["Base".to_string(), "Lid".to_string()];
        assert_eq!(crate::export_name::default_for_bodies(&h.app, &base), "Base");
        assert_eq!(crate::export_name::default_for_bodies(&h.app, &both), "Bracket");
        assert_eq!(crate::export_name::default_for_bodies(&h.app, &[]), "Bracket");
        h.app.preferences.export_name = "{body}".into();
        let default_name = crate::export_name::default_for_bodies(&h.app, &both);
        assert_eq!(crate::export_name::offered(&h.app, Some("Base"), &default_name), "Base");
    }

    #[test]
    fn the_print_face_input_takes_one_face_for_each_body_sent() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("One", 0), ("Two", 20)] {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
        }
        h.app.services.pick_program = Some(Box::new(|_| Box::pin(async { None })));
        h.app.start("file.send_to_slicer");
        let all = body_picks(&h.app, false);
        h.app.dialog.as_mut().unwrap().inputs[0].items = all;
        h.settle();
        // A click on the face of `body` at `point` in the Print face input; that face's index.
        let pick = |h: &mut crate::scenario::Harness, body: &str, point: [f64; 3]| {
            let p = cad_values::Vec3::new(point[0], point[1], point[2]);
            let index = solidcraft_engine::doc::appearance::face_index_at(h.app.session.world_state().unwrap().body(body).unwrap(), p).unwrap();
            let d = h.app.dialog.as_mut().unwrap();
            d.active = 1;
            d.pick(&h.app.session, Sel::Face { body: body.into(), index, point: p });
            h.settle();
            index
        };
        let shown = |h: &crate::scenario::Harness| h.app.dialog.as_ref().unwrap().inputs[1].items.len();
        let one_bottom = pick(&mut h, "One", [5.0, 5.0, 0.0]);
        let two_bottom = pick(&mut h, "Two", [25.0, 5.0, 0.0]);
        assert!(crate::print_face_ui::is_print_face(&h.app, "One", one_bottom));
        assert!(crate::print_face_ui::is_print_face(&h.app, "Two", two_bottom), "a second body takes its own face");
        assert_eq!(shown(&h), 2);
        // Another face of One takes the place of its first; Two keeps its own.
        let one_top = pick(&mut h, "One", [5.0, 5.0, 10.0]);
        assert!(crate::print_face_ui::is_print_face(&h.app, "One", one_top));
        assert!(crate::print_face_ui::is_print_face(&h.app, "Two", two_bottom));
        assert_eq!(shown(&h), 2);
        // A click on a body's print face takes it out, and clears only that body's.
        pick(&mut h, "One", [5.0, 5.0, 10.0]);
        assert!(crate::print_face_ui::current(&h.app, "One").is_none());
        assert!(crate::print_face_ui::is_print_face(&h.app, "Two", two_bottom));
        assert_eq!(shown(&h), 1);
        // Each change is a command of its own.
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(crate::print_face_ui::is_print_face(&h.app, "One", one_top));
        // With Two alone sent, the input shows its face; a face of One, not sent, is refused.
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Two".into() }];
        h.settle();
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items.len(), 1);
        pick(&mut h, "One", [5.0, 5.0, 0.0]);
        assert!(crate::print_face_ui::is_print_face(&h.app, "One", one_top), "One is not being sent: its print face stays");
        assert!(matches!(&h.app.status, Some((_, _, true))));
        assert_eq!(shown(&h), 1);
    }

    /// A design with one body opens Export STL, Export 3MF and Send to Slicer with that body in
    /// Bodies, so OK exports it straight away (#13098). With two bodies, or with the preference
    /// off, the list starts empty as before.
    #[test]
    fn the_only_body_starts_selected() {
        let bodies = |h: &mut crate::scenario::Harness, id: &str| {
            h.app.dialog = None;
            // Nothing selected: what is selected is pre-selected anyway.
            let _ = h.app.run("select.clear", json!({}));
            h.app.start(id);
            h.settle();
            h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap_or_default()
        };
        let mut h = crate::scenario::Harness::new();
        h.app.services.pick_program = Some(Box::new(|_| Box::pin(async { None })));
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"operation":"new_body","body_name":"One"})).unwrap();
        let one = vec![Sel::Body { name: "One".into() }];
        assert!(h.app.preferences.export_selects_only_body, "on by default");
        for id in ["file.save_mesh", "file.send_to_slicer"] {
            assert_eq!(bodies(&mut h, id), one, "{id}");
        }
        let (_, p) = commands(
            &SaveMesh {
                format: 0,
                quality: 0,
                flat_faces: 0,
                units: 0,
                solids: 0,
                custom: CustomQuality::default(),
                open: false,
                slicer: String::new(),
                send_format: String::new(),
                stale: true,
                shown: None,
                side_by_side: false,
                copy: false,
                copy_folder: String::new(),
                copy_overwrite: false,
                separate: false,
                app: AppMode::default(),
                threads: ThreadsRow::default(),
            },
            &h.app.dialog.as_ref().unwrap().inputs,
        )
        .map(|mut c| c.remove(0))
        .unwrap();
        assert_eq!(p["bodies"], json!(["One"]));
        h.app.preferences.export_selects_only_body = false;
        assert!(bodies(&mut h, "file.save_mesh").is_empty(), "the preference keeps the old empty list");
        h.app.preferences.export_selects_only_body = true;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[20,0,0],"operation":"new_body","body_name":"Two"})).unwrap();
        assert!(bodies(&mut h, "file.save_mesh").is_empty(), "with two bodies nothing says which one is meant");
    }

    /// #18780: report toast lists skipped bodies when an export skips untessellatable bodies.
    #[test]
    fn report_shows_skipped_bodies_in_toast() {
        let mut h = crate::scenario::Harness::new();
        let result = json!({
            "path": "/tmp/out.3mf",
            "skipped": ["BrokenSliver"]
        });
        report(&mut h.app, &result);
        let status = h.app.status.as_ref().map(|s| s.0.as_str()).unwrap_or_default();
        assert!(status.contains("BrokenSliver"), "{status}");
        assert!(status.contains("could not be meshed"), "{status}");
        // A warning that stays until it is dismissed, not a status that goes after a few seconds.
        let at = h.app.status.as_ref().map(|s| s.1);
        assert!(h.app.status.as_ref().is_some_and(|s| s.2) && h.app.status_sticky_at == at, "{:?}", h.app.status);

        let slicer_result = json!({
            "path": "/tmp/out.3mf",
            "slicer": "PrusaSlicer",
            "skipped": ["BrokenSliver"]
        });
        report(&mut h.app, &slicer_result);
        let slicer_status = h.app.status.as_ref().map(|s| s.0.as_str()).unwrap_or_default();
        assert!(slicer_status.contains("BrokenSliver"), "{slicer_status}");
        assert!(slicer_status.contains("could not be meshed"), "{slicer_status}");

        // Nothing skipped: the plain, passing message.
        report(&mut h.app, &json!({"path": "/tmp/out.3mf"}));
        assert!(h.app.status.as_ref().is_some_and(|s| !s.2) && h.app.status_sticky_at != h.app.status.as_ref().map(|s| s.1));
    }

    /// The size of the rows is said only when they hold every part: a part left out of them is named
    /// instead, in a warning that stays, as the size would not cover it.
    #[test]
    fn a_part_left_out_of_the_rows_is_named_instead_of_their_size() {
        let mut h = crate::scenario::Harness::new();
        let warning = "`Ball` was not laid out beside the others: its size can't be measured";
        let laid = json!({"parts": 2, "width": 45.0, "depth": 30.0});
        let mut result = json!({"path": "/tmp/out.stl", "side_by_side": laid, "warnings": ["`Lid`: a face was meshed short of its angle"]});
        let size = tr!("ui.save_mesh_laid_out", width = &crate::prefs::show_mm(&h.app, 45.0, 1), depth = &crate::prefs::show_mm(&h.app, 30.0, 1));
        report(&mut h.app, &result);
        let (said, sticky) = h.app.status.as_ref().map(|s| (s.0.clone(), s.2)).unwrap_or_default();
        assert!(said.contains(&size) && !sticky, "{said}");
        // All in the rows, one of them not on the print face it was marked with: named, with the size.
        let lying = "`Lid` was exported as it lies: its print face is gone";
        result["warnings"] = json!([lying]);
        report(&mut h.app, &result);
        let (said, sticky) = h.app.status.as_ref().map(|s| (s.0.clone(), s.2)).unwrap_or_default();
        assert!(said.contains(lying) && said.contains(&size) && sticky, "{said}");
        result["side_by_side"]["left"] = json!(1);
        result["warnings"] = json!([warning, lying]);
        report(&mut h.app, &result);
        let (said, sticky) = h.app.status.as_ref().map(|s| (s.0.clone(), s.2)).unwrap_or_default();
        assert!(said.contains(lying) && said.contains(warning) && !said.contains(&size) && sticky, "{said}");
        // No rows at all: the reply has no size of them, and both warnings are still shown.
        let refused = "the parts were not laid out side by side: one of them has no measurable size";
        report(&mut h.app, &json!({"path": "/tmp/out.stl", "warnings": [refused, lying]}));
        let (said, sticky) = h.app.status.as_ref().map(|s| (s.0.clone(), s.2)).unwrap_or_default();
        assert!(said.contains(refused) && said.contains(lying) && sticky, "{said}");
    }

    /// #22558: a send to a slicer whose own one-window setting is off names that setting in the
    /// status line, also when the file was kept in the user's folder, so the next part can go to
    /// the open window; a send without it says only where the file went.
    #[test]
    fn a_send_to_a_new_slicer_window_names_the_slicers_own_setting() {
        let mut h = crate::scenario::Harness::new();
        let sent = json!({"path": "/tmp/out.3mf", "slicer": "OrcaSlicer", "one_window_setting": "Allow only one OrcaSlicer instance"});
        report(&mut h.app, &sent);
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(status.starts_with("Sent to OrcaSlicer. "), "{status}");
        assert!(status.contains("new OrcaSlicer window") && status.contains("\u{201c}Allow only one OrcaSlicer instance\u{201d}"), "{status}");
        let kept = json!({"path": "/kept/out.3mf", "slicer": "OrcaSlicer", "copy": true, "one_window_setting": "Allow only one OrcaSlicer instance"});
        report(&mut h.app, &kept);
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(status.contains("/kept/out.3mf") && status.contains("\u{201c}Allow only one OrcaSlicer instance\u{201d}"), "{status}");
        report(&mut h.app, &json!({"path": "/tmp/out.3mf", "slicer": "OrcaSlicer"}));
        let plain = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert_eq!(plain, "Sent to OrcaSlicer", "nothing more when the slicer took it into the open window");
    }

    /// The toast of a skipped body is still up after the usual time, and goes when it is dismissed.
    #[test]
    fn the_skipped_body_toast_stays_until_dismissed() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        report(&mut h.app, &json!({"path": "/tmp/out.3mf", "skipped": ["BrokenSliver"]}));
        let text = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        let old = crate::now_ms() - 60_000.0;
        h.app.status = h.app.status.take().map(|(t, _, e)| (t, old, e));
        h.app.status_sticky_at = Some(old);
        h.frames(3);
        assert!(h.app.status.as_ref().is_some_and(|s| s.0 == text), "a minute later the warning is still shown");
    }

    fn app_dialog(slicer: &str, format: &str) -> SaveMesh {
        SaveMesh {
            format: 0,
            quality: 0,
            flat_faces: 0,
            units: 0,
            solids: 0,
            custom: CustomQuality::default(),
            open: true,
            slicer: slicer.into(),
            send_format: String::new(),
            stale: false,
            shown: None,
            side_by_side: false,
            copy: false,
            copy_folder: String::new(),
            copy_overwrite: false,
            separate: false,
            app: AppMode { on: true, format: format.into(), adding: None },
            threads: ThreadsRow::default(),
        }
    }

    #[test]
    fn add_app_keeps_the_picked_program_out_of_the_slicer_list() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 5})).unwrap();
        h.app.services.pick_program = Some(Box::new(|_| Box::pin(async { None })));
        h.app.start("file.send_to_app");
        h.settle();

        let Kind::SaveMesh(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("expected Send to App") };
        k.app.adding = Some(AddApp::default());
        // The native picker leaves its answer here for the next desktop frame.
        let program = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        h.app.slicer_menu.picked = Some(program.clone());
        h.settle();

        let Kind::SaveMesh(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected Send to App") };
        assert_eq!(k.app.adding.as_ref().unwrap().program, program);
        assert!(h.app.preferences.custom_slicers.is_empty());
    }

    #[test]
    fn send_to_app_asks_for_an_app_and_a_format_and_a_design_copy_needs_no_bodies() {
        let mut k = app_dialog("viewer", "step");
        let mut input = SelInput::new("Bodies", BODIES, true);
        assert!(commands(&k, std::slice::from_ref(&input)).is_err(), "a mesh or STEP needs bodies");
        input.items = vec![Sel::Body { name: "Part".into() }];
        let sent = commands(&k, std::slice::from_ref(&input)).unwrap();
        assert_eq!(sent, [("file.send_to_app".to_string(), json!({"target": "viewer", "format": "step", "bodies": ["Part"]}))]);
        assert_eq!(command_id(&k), "file.send_to_app");
        k.app.format = "sc".into();
        let none = SelInput::new("Bodies", BODIES, true);
        assert!(ready_for(&k, std::slice::from_ref(&none)) && !ready(std::slice::from_ref(&none)));
        assert_eq!(commands(&k, std::slice::from_ref(&none)).unwrap()[0].1, json!({"target": "viewer", "format": "sc"}));
        k.slicer = String::new();
        assert!(commands(&k, std::slice::from_ref(&input)).is_err(), "an app has to be chosen");
        // While the Add app… form is open, Send is off and sends nothing.
        let mut adding = app_dialog("viewer", "sc");
        adding.app.adding = Some(AddApp::default());
        assert!(!ready_for(&adding, std::slice::from_ref(&none)) && !ready_for(&adding, std::slice::from_ref(&input)));
        assert!(commands(&adding, std::slice::from_ref(&input)).is_err());
        adding.app.adding = None;
        assert!(ready_for(&adding, std::slice::from_ref(&none)));
    }

    #[test]
    fn the_status_of_an_app_send_names_what_the_export_left_out() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        report_app(&mut app, &json!({"path": "/t/x.3mf", "app": "Viewer", "command": ["/v", "/t/x.3mf"], "format": "3mf"}));
        assert!(app.status.as_ref().is_some_and(|s| s.0.contains("Viewer") && !s.0.contains("Pin")));
        report_app(&mut app, &json!({"path": "/t/x.3mf", "app": "Viewer", "format": "3mf", "warnings": ["Pin: could not be meshed, left out"]}));
        assert!(app.status.as_ref().is_some_and(|s| s.0.contains("Viewer") && s.0.contains("Pin: could not be meshed")), "{:?}", app.status);
    }

    #[cfg(unix)]
    fn script(tag: &str) -> (std::path::PathBuf, String) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("solidcraft-add-app-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("viewer");
        std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, program.to_string_lossy().into_owned())
    }

    #[cfg(unix)]
    #[test]
    fn add_app_keeps_a_program_and_refuses_a_shell_and_a_leading_name() {
        let (dir, program) = script("add");
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let mut k = app_dialog("", "");
        let refused = |app: &mut SolveApp, k: &mut SaveMesh, form: AddApp| add_app(app, k, &form).is_err();
        assert!(refused(&mut app, &mut k, AddApp { program: "/bin/sh".into(), name: "Shell".into(), ..AddApp::default() }));
        assert!(refused(&mut app, &mut k, AddApp { name: "No program".into(), ..AddApp::default() }));
        let leading = AddApp { program: program.clone(), name: "Leading".into(), args: "{name}\n{file}".into(), ..AddApp::default() };
        assert!(refused(&mut app, &mut k, leading), "a name at the start of an argument could become an option");
        assert!(app.preferences.app_targets.is_empty());
        let form = AddApp {
            program: program.clone(),
            name: "My Viewer".into(),
            args: "--title={name}\n\n{file}".into(),
            default: 2,
            takes: [true, false, false, false, true],
        };
        add_app(&mut app, &mut k, &form).unwrap();
        let t = &app.preferences.app_targets[0];
        assert_eq!((t.id.as_str(), t.name.as_str(), t.default_format.as_str()), ("myviewer", "My Viewer", "step"));
        assert_eq!(t.args, ["--title={name}", "{file}"].map(String::from));
        assert_eq!(t.formats, ["3mf", "step", "sc"].map(String::from));
        assert_eq!((k.slicer.as_str(), k.app.format.as_str()), ("myviewer", "step"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Running the command from the app starts what the user added in the preferences, and nothing
    /// else; the reply names the command that was started.
    #[cfg(unix)]
    #[test]
    fn the_app_runs_send_to_app_only_for_what_the_user_added() {
        let (dir, program) = script("run");
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Part"})).unwrap();
        let params = json!({"target": "viewer", "bodies": ["Part"], "wait": 3000});
        assert!(app.run("file.send_to_app", params.clone()).is_err(), "nothing was added");
        app.preferences.app_targets =
            vec![solidcraft_engine::apps::AppTarget { id: "viewer".into(), name: "Viewer".into(), program, ..Default::default() }];
        // The list of apps is process-wide and every command sets it: another test may reset it first.
        let sent = (0..200).find_map(|_| app.run("file.send_to_app", params.clone()).ok()).expect("the added app is started");
        assert_eq!((sent["app"].as_str(), sent["exit_code"].as_i64()), (Some("Viewer"), Some(0)), "{sent}");
        assert_eq!(sent["command"].as_array().and_then(|c| c.last()), Some(&sent["path"]));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The status after a save or a send names the file. A file named like an English engine
    /// sentence stays as it is in German, whether it was saved, sent with a copy kept, or sent
    /// as a numbered copy, and with a left-out body that keeps the warning on screen.
    #[cfg(unix)]
    #[test]
    fn german_save_mesh_report_keeps_a_stitch_diagnostic_file_name() {
        crate::i18n::install();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.preferences.language = "de".into();
        let _language = solidcraft_ui_text::scope("de");
        let file = "Stitch result `A` remains open (boundary edges: 2).stl";
        let path = format!("/work/{file}");
        let stitch = crate::i18n::tr_diagnostic("Stitch result `A` remains open (boundary edges: 2).");
        let said = |app: &SolveApp| app.status.as_ref().map(|status| status.0.clone()).unwrap_or_default();
        for (result, expected) in [
            (json!({"path": path}), tr!("ui.saved_to", path = &path)),
            (json!({"path": path, "slicer": "Prusa", "copy": true}), tr!("ui.sent_to_slicer_saved", slicer = "Prusa", path = &path)),
            (
                json!({"path": path, "slicer": "Prusa", "numbered": true}),
                format!("{}. {}", tr!("ui.sent_to_slicer_copy", slicer = "Prusa", file = file), tr!("ui.slicer_resend_hint")),
            ),
        ] {
            app.preferences.slicer_resend_hint_seen = false;
            report(&mut app, &result);
            let status = said(&app);
            assert_eq!(status, expected);
            assert!(status.contains(file), "{status}");
            assert!(!status.contains(&stitch), "{status}");
        }
        report(&mut app, &json!({"path": path, "skipped": ["Body 1"]}));
        let status = said(&app);
        assert!(status.contains(file) && !status.contains(&stitch), "{status}");
    }
}
