//! Interactive file operations run off the window thread. The old design stays intact until
//! the command and display meshes are ready; failures and cancelled jobs never replace it.
//!
//! While one runs, the window keeps drawing frames, and the operation is a row of the operations
//! panel ([`crate::operations`]) with its progress and Cancel; several wait their turn there. The
//! design stays usable meanwhile, and a result lands after the person's edits:
//! - A file opened (or recovered) lands as it always did when the person is not in the middle of
//!   something; otherwise (a dialog, a tool or another sketch open, their own command computing)
//!   it goes in a new tab behind the one shown, and the status says so.
//! - An insert, an export and Update Links belong to the tab shown when they were asked for: one
//!   finished while another tab is shown, or while the person is in the middle of something, waits
//!   ("Ready") until they are done. One whose design changed meanwhile runs again for the design
//!   as it is, with the file it read still cached, at most [`MAX_TRIES`] times.
//!
//! With Preferences > Layout > "Wait for files to open" on, it is as it always was: a light
//! overlay over the design shows the file's progress with Cancel, the overlay takes the pointer,
//! and shortcuts and commands wait. Either way, control-channel commands that change the design
//! are held until the file is in (an agent's open and its edits go in that order), and a control
//! (MCP) `doc.open` or import is answered when its file finishes loading.
//!
//! Update Links from the toolbar runs the same way (#5329): it reads every linked design again
//! and rebuilds it, which takes a while in an assembly of many parts, so the overlay names the
//! linked design being read and its rebuild's progress. Insert Design reads the saved design it
//! inserts the same way (#11593): a large one rebuilds for a while.

use crate::i18n::LocaleNames as _;
use crate::ui_kit::{Container, Surface};
#[cfg(not(target_arch = "wasm32"))]
use solidcraft_engine::geom::prelude::*;
use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
    mpsc::{Receiver, Sender, TryRecvError},
};

use serde_json::{Value, json};
use solidcraft_engine::{Session, doc::Document, doc::progress::Progress};

use crate::SolveApp;
use crate::control::ControlResponse;
use crate::operations::Outcome;
use crate::ui_kit;

/// What the window says once an export is written ([`say_export`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExportReport {
    /// Where the chosen file went, with what it leaves out.
    File,
    /// The same for a model written as a folder, which the reply names (`.sdf` dropped).
    Folder,
    /// Export URDF with Options: each warning in the output as well ([`crate::dialogs_urdf::report`]).
    Urdf,
}

/// What a file operation does with its file.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Open the design (or a CAD, mesh or drawing file as a new design) in a tab of its own.
    Open,
    /// Insert CAD bodies, meshes or sketch drawing geometry into the active design.
    Insert,
    /// Insert a saved design into the active design as a linked component
    /// (`component.insert_design`): reading a large design takes a while (#11593).
    InsertDesign,
    /// Choose another saved configuration of a linked placement's current source.
    ChangeConfiguration,
    /// Open a design an earlier run autosaved before it closed.
    Recover { id: String, dir: Option<String> },
    /// Export a snapshot of the current design without adopting the worker's session.
    ExportDxf,
    /// Save the selected bodies as meshes on the file worker.
    ExportMesh,
    /// Export a sheet of the open drawing to a file or a control-channel reply.
    ExportSheet,
    /// File › Export and a body's right-click Export… (`file.export`, or `file.export_step`
    /// when writing saved selections as face names). With
    /// `status_error`, a failure is said again on the status line after the command's own
    /// message, as File › Export always said it; the right-click one leaves the command's.
    /// `report` is how the written file is said.
    Export { command: &'static str, status_error: bool, report: ExportReport },
    /// Read the active design's linked designs again (`component.update_links`, with the
    /// request's options: `component` or `components` reads only those links).
    UpdateLinks,
    /// Read a point cloud's file again (`pointcloud.reload`, with the request's `cloud`).
    ReloadCloud,
}

impl Kind {
    /// An export: it runs on a copy of the design, never adopts the worker's session, and once it has
    /// published its file it is finished, whatever a late Cancel says.
    fn exports(&self) -> bool {
        matches!(self, Kind::ExportDxf | Kind::ExportMesh | Kind::ExportSheet | Kind::Export { .. })
    }
}

pub struct Request {
    archive_staging: Option<Arc<solidcraft_engine::io::open_zip::ArchiveStaging>>,

    /// The file, or for a recovery the design's name.
    pub path: String,
    /// Name of a web copy whose path is only a temporary download.
    pub(crate) linked_name: Option<String>,
    pub kind: Kind,
    /// A control-channel caller waiting for the command's reply.
    pub reply: Option<Sender<ControlResponse>>,
    /// The folders that caller's agent may use: the worker reads the file inside them.
    pub scope: Option<solidcraft_engine::io::vfs::PathScope>,
    /// What that caller asked of an open or import besides its path (`up`, `names`, `matrix`,
    /// `name`, ...): the command gets them as given and checks them as it does run directly.
    pub options: serde_json::Map<String, Value>,
    /// Network servers the user allowed for this one request ("Allow once", `network_prompt`).
    pub allow_hosts: Vec<String>,
    /// The person picked [`Request::path`] for this one request: its server is allowed for it too.
    pub(crate) picked: bool,
    /// The saved design this request is for, when it must not run on another: one shown in its
    /// place by the time the request starts drops it.
    pub design: Option<String>,
    /// The chat turn that requested the load. It must still be current when the file lands.
    pub(crate) chat_turn: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Asked for by a model that reaches files only through the app (`ControlRequest::app_only`):
    /// the design it opens reads its links again later within [`Request::scope`]. Any other
    /// caller's folder limits end with the open: an MCP client or an agent program has the
    /// machine already, so its design updates its links as one the user opened does.
    pub(crate) app_only: bool,
    /// Insert the file as a mesh whatever its extension says: a PLY goes to `pointcloud.insert`
    /// unless the person chose Insert Mesh for it (then it needs its faces).
    pub mesh: bool,
    /// Insert it as a printed circuit board: a board's fabrication files as one (a zip, a folder,
    /// or any file in the folder: `file.insert_gerber` with the file as its `set`), or a KiCad
    /// board, which that command inserts and links to its file.
    pub pcb: bool,
    /// The level the caller's own `param_check` named and the warnings it found before the run:
    /// the reply says both (#9184).
    pub(crate) param_check: Option<(solidcraft_engine::schema::ParamCheck, Vec<String>)>,
    /// The localized status line once the file is in, in place of the usual one.
    pub note: Option<String>,
    /// Which operation it is ([`crate::operations::serial`]).
    pub serial: u64,
    /// The tab whose design it works on (an insert, an export, Update Links), set when it is
    /// queued: it starts and lands only while that tab is shown.
    pub tab: Option<u64>,
    /// How many times it ran again because the design changed while it ran.
    pub tries: u8,
    /// An open into a new design tab at this place among the tabs (files dropped on the tab bar,
    /// `doc.open`'s `tab`), never in place of the design shown, blank or not.
    pub new_tab_at: Option<usize>,
    /// The Verify preference added `verify` to the options; unlike a caller's own option it must
    /// not stop an already-open design from being reused. Its check then runs separately.
    pub(crate) auto_verify: bool,
    /// Open the file with an importer plugin (`file.import`) even when SolidCraft reads it too.
    pub plugin_import: bool,
    /// The person started this Open from Home. A plugin importer's refusal then leaves Home
    /// showing, as the dialog says nothing was opened (the command's start closed it).
    pub(crate) from_home: bool,
    /// Consent from an entry dialog for this request only; never populated from command params.
    pub(crate) plugin_folders: Option<Box<solidcraft_engine::plugin::folders::DialogFolders>>,
    /// An export written to be printed: once written it opens in the system's PDF viewer
    /// ([`crate::drawing_workspace::print::written`]).
    pub print: bool,
    /// A single worker operation writing the selected drawing sheets in order.
    sheet_batch: Option<Arc<SheetBatch>>,
    /// An open (`doc.open` with `new_tab`) that gets a tab of its own, even where a blank design
    /// would be replaced.
    pub new_tab: bool,
    /// Interactive Insert Design reads the saved configuration rows before inserting anything.
    pub(crate) choose_configuration: bool,
    /// A change of configuration is only for the assembly shown when the picker was requested.
    pub(crate) configuration_document: Option<Arc<Document>>,
    /// Whether this queued request belongs to a confined caller acting on the active design, so
    /// `start` re-checks the shown design's path against `scope` before running (#26031).
    pub confined_active_design: bool,
    /// Control-channel cancellation ticket so `control.cancel` / disconnect can stop this load.
    pub(crate) ticket: Option<Arc<solidcraft_control::Ticket>>,
}

/// The servers allowed for a request ([`Request::host_sources`]). On Windows this reads the folders
/// on the way to a picked file, so it is for the thread that reads the file.
fn allowed_hosts((mut hosts, picked): (Vec<String>, Option<String>)) -> Vec<String> {
    hosts.extend(picked.and_then(|path| solidcraft_engine::io::vfs::network_host(&path)));
    hosts
}

impl Request {
    /// The folders the design this request opens reads its links again within later, by itself:
    /// those of a model that reaches files only through the app ([`Request::app_only`]), none for
    /// anyone else.
    pub(crate) fn link_scope(&self) -> Option<solidcraft_engine::io::vfs::PathScope> {
        self.scope.clone().filter(|_| self.app_only)
    }

    pub fn new(path: &str, kind: Kind) -> Self {
        Request {
            archive_staging: None,
            path: path.into(),
            linked_name: None,
            kind,
            reply: None,
            scope: solidcraft_engine::io::vfs::current_scope(),
            options: Default::default(),
            allow_hosts: Vec::new(),
            picked: false,
            design: None,
            chat_turn: None,
            app_only: false,
            mesh: false,
            pcb: false,
            param_check: None,
            note: None,
            serial: crate::operations::serial(),
            tab: None,
            tries: 0,
            new_tab_at: None,
            auto_verify: false,
            plugin_import: false,
            from_home: false,
            plugin_folders: None,
            print: false,
            sheet_batch: None,
            new_tab: false,
            choose_configuration: false,
            configuration_document: None,
            confined_active_design: false,
            ticket: None,
        }
    }
    /// What [`allowed_hosts`] needs of this request: the servers it names and the file picked for it.
    fn host_sources(&self) -> (Vec<String>, Option<String>) {
        (self.allow_hosts.clone(), self.picked.then(|| self.path.clone()))
    }
    fn request_cancelled(&self) -> bool {
        self.ticket.as_ref().is_some_and(|t| t.is_cancelled())
    }
    pub(crate) fn sheet_batch(
        folder: &str,
        drawing: u64,
        format: &'static str,
        files: Vec<(u64, String)>,
        stamp: Option<bool>,
        lines: serde_json::Map<String, Value>,
    ) -> Self {
        let mut request = Self::new(folder, Kind::ExportSheet);
        request.sheet_batch = Some(Arc::new(SheetBatch { drawing, format, files, stamp, lines }));
        request
    }
    /// It adds what it reads to the active design.
    fn insert(&self) -> bool {
        matches!(self.kind, Kind::Insert | Kind::InsertDesign)
    }
    /// It reads files the active design already names, and changes that design in place.
    fn reads_again(&self) -> bool {
        matches!(self.kind, Kind::UpdateLinks | Kind::ReloadCloud | Kind::ChangeConfiguration)
    }
    pub(crate) fn configuration_is_current(&self, app: &SolveApp) -> bool {
        self.configuration_document
            .as_ref()
            .is_none_or(|document| self.tab == Some(app.docs.current_tab()) && Arc::ptr_eq(document, &app.session.doc))
    }
    /// An open into a new tab of its own (`doc.open` with `new_tab: true` or `tab`).
    pub(crate) fn opens_own_tab(&self) -> bool {
        self.kind == Kind::Open && (self.new_tab || self.new_tab_at.is_some())
    }
    fn sheet_in_reply(&self) -> bool {
        self.kind == Kind::ExportSheet && self.path.is_empty()
    }
    /// The command's parameters: the path and the caller's import options.
    fn params(&self) -> Value {
        let mut params = self.options.clone();
        params.insert("path".into(), json!(self.path));
        Value::Object(params)
    }
    /// [`Self::params`] for `doc.open`. A design saved without the bodies of its linked designs
    /// reads only the linked files in its own folder or below it as it opens here: the others
    /// wait for the question the app asks before it loads linked files from another folder
    /// (`linked_source::update_changed`). A caller that names `linked_bodies` keeps its choice.
    fn open_params(&self) -> Value {
        let mut params = self.options.clone();
        params.insert("path".into(), json!(self.path));
        if solidcraft_engine::io::is_design_path(&self.path) {
            params.entry("linked_bodies").or_insert_with(|| json!("folder"));
        }
        Value::Object(params)
    }
    fn command(&self) -> (&'static str, Value) {
        match &self.kind {
            Kind::Open if self.plugin_import => ("file.import", self.params()),
            Kind::Open => ("doc.open", self.open_params()),
            Kind::Insert if self.pcb => {
                let mut params = self.options.clone();
                params.insert("set".into(), json!(self.path));
                ("file.insert_gerber", Value::Object(params))
            }
            Kind::Insert if self.mesh || solidcraft_engine::io::is_mesh_path(&self.path) => ("file.insert_mesh", self.params()),
            Kind::Insert if solidcraft_engine::io::is_point_cloud_path(&self.path) => ("pointcloud.insert", self.params()),
            Kind::Insert => (insert_command(&self.path), self.params()),
            Kind::InsertDesign => ("component.insert_design", self.params()),
            Kind::ChangeConfiguration => ("component.relink", self.params()),
            // As an open: a link in another folder that the copy has no bodies of waits for Load.
            Kind::Recover { id, dir } => ("doc.recover", json!({"id": id, "dir": dir, "linked_bodies": "folder"})),
            Kind::ExportDxf => ("file.export_view_dxf", Value::Object(self.options.clone())),
            Kind::ExportMesh => ("file.save_mesh", self.params()),
            // Printing writes the whole drawing's PDF that asks for actual size.
            Kind::ExportSheet if self.print => ("drawing.print", Value::Object(self.options.clone())),
            Kind::ExportSheet => ("drawing.export", Value::Object(self.options.clone())),
            Kind::Export { command, .. } => (command, self.params()),
            Kind::UpdateLinks => ("component.update_links", Value::Object(self.options.clone())),
            Kind::ReloadCloud => ("pointcloud.reload", Value::Object(self.options.clone())),
        }
    }
    fn answer(&self, r: Result<Value, String>) {
        self.answer_response(match r {
            Ok(v) => json!({"ok": true, "result": v}),
            Err(e) => json!({"ok": false, "error": e}),
        });
    }
    fn answer_failure(&self, failure: &LoadFailure) {
        let mut response = json!({"ok": false, "error": failure.text});
        if let Some(partial) = &failure.partial_result {
            response["partial_result"] = partial.clone();
        }
        if let Some(refusal) = &failure.refusal
            && let solidcraft_engine::plugin::HostError::Unsupported { reason } = &refusal.error
        {
            response["plugin_error"] = json!({"kind": "unsupported", "plugin": refusal.plugin, "reason": reason});
        }
        self.answer_response(response);
    }
    fn answer_response(&self, response: Value) {
        if let Some(reply) = &self.reply {
            let mut response =
                if crate::control::chat_turn_cancelled(self.chat_turn.as_deref()) { crate::control::cancelled_chat_response() } else { response };
            if let Some((level, warnings)) = &self.param_check {
                crate::control::add_param_warnings(&mut response, warnings.clone());
                if let Some(o) = response.as_object_mut() {
                    o.insert("param_check".into(), json!(level.name()));
                }
            }
            let _ = reply.send(response);
        }
    }
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct SheetBatch {
    drawing: u64,
    format: &'static str,
    stamp: Option<bool>,
    /// The line choices each sheet's export takes, as one file's would: `lines` and `line_colours`.
    lines: serde_json::Map<String, Value>,
    files: Vec<(u64, String)>,
}

/// Route drawing files to the same commands as the sketch's Insert DXF and Insert SVG.
// Unknown extensions deliberately use Insert Part: the engine resolves enabled importer
// claims there, including ambiguity and the actionable no-importer refusal.
pub(crate) fn insert_command(path: &str) -> &'static str {
    solidcraft_engine::cmd::drawing_import_command(path)
        .unwrap_or_else(|| if solidcraft_engine::io::is_mesh_path(path) { "file.insert_mesh" } else { "file.insert_step" })
}

struct Made {
    session: Session,
    result: Value,
    /// Draw its Home picture once it is open (off the UI thread: a large design takes a while).
    thumbnail: bool,
    /// A read-only first step of interactive Insert Design; no session changes have run yet.
    configurations: Option<solidcraft_engine::doc::config::ConfigTable>,
}
/// Keep a plugin's failure alongside the worker's localised error text until it reaches the
/// window, so an interactive import can show why it failed instead of only the status line.
#[derive(Debug)]
struct LoadFailure {
    text: String,
    refusal: Option<Box<solidcraft_engine::plugin::PluginFailure>>,
    /// Completed sheet-export replies only; a failed batch must not imply a complete export.
    partial_result: Option<Value>,
}

impl From<String> for LoadFailure {
    fn from(text: String) -> Self {
        Self { text, refusal: None, partial_result: None }
    }
}

impl From<&str> for LoadFailure {
    fn from(text: &str) -> Self {
        text.to_string().into()
    }
}

impl From<solidcraft_engine::EngineError> for LoadFailure {
    fn from(error: solidcraft_engine::EngineError) -> Self {
        // Format here, within the worker's language scope, as before.
        let text = error.to_string();
        let refusal = if let solidcraft_engine::EngineError::PluginFailed(failure) = error { Some(failure) } else { None };
        Self { text, refusal, partial_result: None }
    }
}

type Job = Result<Made, LoadFailure>;

/// The worker reads configuration metadata before starting the file operation.
const READING_CONFIGURATIONS: u8 = 3;

struct Running {
    request: Request,
    base: Arc<Document>,
    base_revision: u64,
    before: Vec<String>,
    rx: Receiver<Job>,
    phase: Arc<AtomicU8>,
    progress: Arc<Progress>,
    preview_rx: Option<Receiver<crate::ui_kit::PreviewImage>>,
    preview: Option<crate::ui_kit::PreviewTextures>,
    /// Pictures of the model as far as it is built (the picture, features built).
    partial_rx: Option<Receiver<(crate::ui_kit::PreviewImage, usize)>>,
    /// The picture shown is of the first this many features (`None`: the saved preview).
    built: Option<usize>,
    /// The design as a model cache another build computed has it, shown while the open
    /// rebuilds it ([`show_provisional`]).
    provisional: Provisional,
    /// A STEP file read a piece per frame on this thread (the web app), instead of on a worker.
    staged: Option<Staged>,
    /// Its result, once in, while it waits to land ([`Land::Wait`]).
    ready: Option<Job>,
    /// The sketch open when it started (an insert into it): still open, it doesn't keep it waiting.
    sketch: Option<u64>,
    /// When this finished result entered [`FileLoad::waiting`] (`Land::Wait`), to bound control-channel waits.
    waiting_since: Option<web_time::Instant>,
}

/// A design opened from a file whose model cache another build of SolidCraft computed (an earlier
/// version, or another platform): its saved model is shown, view only, the moment the file is
/// read, and the design this build rebuilds takes its tab when it is ready.
#[derive(Default)]
struct Provisional {
    rx: Option<Receiver<Session>>,
    /// The tab that shows it, once shown.
    tab: Option<u64>,
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.request.kind.exports() {
            self.progress.cancel();
        }
    }
}

/// A STEP import done a piece per frame, for the web app: it has one thread, which must keep
/// drawing (and offer Cancel) while a large file comes in. The file is parsed in one frame,
/// then its solids are converted a few at a time, each frame for about [`STAGED_FRAME_MS`];
/// the import is then cached, and the command that inserts or opens the file finds it read.
/// A design is opened the same way, a few features a frame ([`step_opening`]).
struct Staged {
    tx: Sender<Job>,
    session: Option<Session>,
    command: &'static str,
    params: Value,
    reading: Option<solidcraft_engine::kernel::StepReading>,
    /// A design being opened: its features evaluated so far.
    opening: Option<solidcraft_engine::OpenSteps>,
    /// Where the design as another build's model cache has it goes, to be shown meanwhile.
    stale_tx: Option<Sender<Session>>,
    /// The feature of that design whose imported STEP file was read last (by `reading`), and
    /// the result, held until the feature has been evaluated, which finds the file read.
    read_for: Option<usize>,
    held: Option<Arc<solidcraft_engine::kernel::StepImport>>,
    /// The command's result once it has run; then the bodies' meshes are made, a few a frame,
    /// so the first frame that draws the design doesn't make them all at once.
    ran: Option<Value>,
    /// Bodies meshed so far, and their triangles.
    warmed: usize,
    browser: Option<BrowserProgress>,
    triangles: usize,
    /// The overlay has been drawn once (the first frame does no work, so it shows at once).
    shown: bool,
}

/// Designs up to this many triangles get a thumbnail (a picture of more takes a while).
const STAGED_THUMBNAIL_TRIANGLES: usize = 1_000_000;

/// How long a frame spends on a staged STEP import.
pub(crate) const STAGED_FRAME_MS: f64 = 30.0;

/// Whether the design a board was picked for is no longer the one being worked in. The browser has
/// no queue for an insert that waits, so a board picked in another design is refused there, and
/// the window says so, instead of the board landing somewhere the person did not pick (#26309).
/// The desktop queues the insert and lands it in its own tab, so it asks this nowhere.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code, reason = "the browser's rule, used there and tested here"))]
fn board_tab_gone(asked: Option<u64>, active: u64) -> bool {
    asked.is_some_and(|tab| tab != active)
}

/// Files read in stages: STEP to insert or open (not IGES, FreeCAD or Rhino, which are first
/// restated as STEP, nor STEP XML, whose solids are in other files), by the reader the request
/// names, and designs to open (#10198).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn staged_kind(request: &Request) -> bool {
    let p = &request.path;
    let step = matches!(request.kind, Kind::Insert | Kind::Open)
        && solidcraft_engine::io::is_step_path(p)
        && !solidcraft_engine::io::is_iges_path(p)
        && !solidcraft_engine::io::is_step_xml_path(p)
        && !solidcraft_engine::io::is_native_cad_path(p);
    step || (request.kind == Kind::Open && solidcraft_engine::io::is_design_path(p))
}

/// The request reads its STEP file with cadmpeg (`reader: cadmpeg`), which has no STEP text for
/// SolidCraft's reader to read a piece per frame: staged, its command reads the file in one
/// frame, after the overlay is shown and while Cancel can still stop it, and its bodies are
/// meshed over frames after, as any staged import's are.
fn cadmpeg_reads(request: &Request) -> bool {
    request.options.get("reader").and_then(Value::as_str).and_then(solidcraft_engine::io::StepReader::parse)
        == Some(solidcraft_engine::io::StepReader::Cadmpeg)
}

impl Running {
    fn matches(&self, session: &Session) -> bool {
        Arc::ptr_eq(&session.doc, &self.base) && session.revision == self.base_revision
    }
    fn cancelled(&self) -> bool {
        self.progress.is_cancelled() || crate::control::chat_turn_cancelled(self.request.chat_turn.as_deref())
    }
    /// Features rebuilt and the timeline's length: a design opened in stages counts its own.
    fn features(&self) -> (usize, usize) {
        self.staged.as_ref().and_then(|s| s.opening.as_ref()).map_or_else(|| self.progress.features(), |o| o.progress())
    }
    /// Long work inside a feature for the card. A design opened in stages has some only while
    /// it reads a feature's STEP file: the kernel's last count stays behind once the file is
    /// read, and would hide "Rebuilding feature N of M" until the next import (#10198).
    fn work(&self) -> Option<(&'static str, usize, usize)> {
        match &self.staged {
            Some(s) if s.opening.is_some() && s.reading.is_none() => None,
            _ => self.progress.work(),
        }
    }
}

static SUMMARY_IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static ACTIVE_SUMMARIES: std::sync::Mutex<Vec<(u64, Vec<Value>)>> = std::sync::Mutex::new(Vec::new());

/// Active, waiting, and queued file-load operations across windows for `control.running`.
pub fn running_summary() -> Vec<Value> {
    ACTIVE_SUMMARIES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().flat_map(|(_, rows)| rows.iter().cloned()).collect()
}

fn update_running_summary(file_load: &FileLoad) {
    let rows: Vec<Value> = file_load
        .operations()
        .into_iter()
        .map(|op| {
            let state = if op.waiting {
                "waiting"
            } else if op.queued {
                "queued"
            } else {
                "running"
            };
            let mut row = json!({
                "job": "file_load",
                "serial": op.serial,
                "command": op.command,
                "state": state,
            });
            if !op.name.is_empty() {
                row["subject"] = json!(op.name);
            }
            if let Some((done, total)) = op.steps {
                row["done"] = json!(done);
                row["total"] = json!(total);
            }
            if op.cancelled {
                row["cancelled"] = json!(true);
            }
            row
        })
        .collect();
    let mut all = ACTIVE_SUMMARIES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if rows.is_empty() {
        all.retain(|(id, _)| *id != file_load.summary_id);
    } else if let Some((_, slot)) = all.iter_mut().find(|(id, _)| *id == file_load.summary_id) {
        *slot = rows;
    } else {
        all.push((file_load.summary_id, rows));
    }
}

pub struct FileLoad {
    zip_read: std::collections::VecDeque<Receiver<Result<(Request, Vec<solidcraft_engine::io::open_zip::Entry>), String>>>,
    zip_options: Vec<(String, Request)>,
    zip_pick: Option<(Request, Vec<solidcraft_engine::io::open_zip::Entry>, usize)>,
    summary_id: u64,
    cancelled_preview: Option<u64>,
    import_questions: Option<Receiver<solidcraft_engine::plugin::import_consent::Question>>,
    import_question: Option<solidcraft_engine::plugin::import_consent::Question>,
    /// Home was showing when Open started; read by the next request that begins.
    pub(crate) home_at_start: bool,
    /// Interactive importer failures, each kept until the person acknowledges it.
    refusals: VecDeque<solidcraft_engine::plugin::PluginFailure>,
    pub(crate) queued: VecDeque<Request>,
    running: Option<Running>,
    /// Results that are in and wait to land: their design's tab is not shown, or the person is in
    /// the middle of something. They do not hold the worker, so the next request starts while
    /// they wait, and they land as soon as they can.
    waiting: Vec<Running>,
    /// The result of an insert that runs again for the design as it is now, kept until it is in:
    /// the file it read stays cached ([`solidcraft_engine::kernel::step_import_shared`]), so the
    /// second run doesn't read it again.
    warm: Option<(u64, Box<Session>)>,
    /// Whether the card over the design is showing this frame: the file operation's progress and
    /// Cancel when the operations panel cannot show its row (Home, Wait for files, off, or no room).
    pub(crate) card_shown: bool,
    /// Tests: the next load waits before this feature until cancelled.
    #[cfg(test)]
    pub hold_at: Option<usize>,
    /// Tests: report the worker thread, then wait for the window's explicit release.
    #[cfg(test)]
    pub worker_gate: Option<(Sender<std::thread::ThreadId>, Receiver<()>)>,
    /// Tests: hold the next load's result once it is computed ([`DeliveryGate`]).
    #[cfg(test)]
    delivery_gate: Option<DeliveryGate>,
    /// Tests: override how long a control-channel waiting result waits before timing out.
    #[cfg(test)]
    pub(crate) waiting_timeout: std::time::Duration,
}

/// Tests: a result that is ready and held back, to be handed over late.
#[cfg(test)]
struct DeliveryGate {
    /// Told once the result is there, and whether it is one.
    computed: Sender<bool>,
    /// Waited for before it is handed over.
    release: Receiver<()>,
    /// Told once it was handed over.
    delivered: Sender<()>,
}

impl Default for FileLoad {
    fn default() -> Self {
        Self {
            zip_read: Default::default(),
            zip_options: Vec::new(),
            zip_pick: None,
            summary_id: SUMMARY_IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            import_questions: None,
            import_question: None,
            cancelled_preview: None,
            home_at_start: false,
            refusals: VecDeque::new(),
            queued: VecDeque::new(),
            running: None,
            waiting: Vec::new(),
            warm: None,
            card_shown: false,
            #[cfg(test)]
            hold_at: None,
            #[cfg(test)]
            worker_gate: None,
            #[cfg(test)]
            delivery_gate: None,
            #[cfg(test)]
            waiting_timeout: WAITING_TIMEOUT,
        }
    }
}

impl FileLoad {
    fn waiting_timeout(&self) -> std::time::Duration {
        #[cfg(test)]
        {
            self.waiting_timeout
        }
        #[cfg(not(test))]
        {
            WAITING_TIMEOUT
        }
    }
}

impl Drop for FileLoad {
    fn drop(&mut self) {
        ACTIVE_SUMMARIES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|(id, _)| *id != self.summary_id);
    }
}

struct BrowserProgress {
    done: usize,
    total: usize,
    cached: bool,
    finished: bool,
}

impl BrowserProgress {
    fn label(&self) -> String {
        let done = self.done.to_string();
        let total = self.total.to_string();
        if self.cached {
            tr!("file_load.mesh_cache", done = &done, total = &total)
        } else {
            tr!("file_load.mesh_generate", done = &done, total = &total)
        }
    }
}

fn browser_progress(r: &Running) -> Option<&BrowserProgress> {
    r.staged.as_ref()?.browser.as_ref()
}

impl FileLoad {
    /// The shell claims only the meshing phase of a staged design open. The
    /// scratch session owns every mesh cell until the matching request lands.
    pub fn browser_mesh_work(&mut self) -> Option<(u64, Arc<solidcraft_engine::doc::ModelState>)> {
        let r = self.running.as_mut()?;
        if r.cancelled() || r.request.kind != Kind::Open {
            return None;
        }
        let stage = r.staged.as_mut()?;
        stage.ran.as_ref()?;
        if stage.command != "doc.open" || stage.browser.as_ref().is_some_and(|p| p.finished) {
            return None;
        }
        let world = crate::open_meshing::session_world(stage.session.as_ref()?);
        if world.bodies.len() < 16 {
            return None;
        }
        stage.browser.get_or_insert(BrowserProgress { done: 0, total: world.bodies.len(), cached: false, finished: false });
        Some((r.request.serial, world))
    }

    /// A failed or unavailable worker releases the normal sliced fallback. It
    /// covers unsupported bodies too, skipping any sources already populated.
    pub fn browser_mesh_progress(&mut self, serial: u64, done: usize, cached: bool, finished: bool) {
        if let Some(p) = self.running.as_mut().filter(|r| r.request.serial == serial).and_then(|r| r.staged.as_mut()).and_then(|s| s.browser.as_mut())
        {
            p.done = done.min(p.total);
            p.cached = cached;
            p.finished = finished;
        }
    }

    #[cfg(test)]
    pub(crate) fn current_request(&self) -> Option<&Request> {
        self.running.as_ref().map(|running| &running.request).or_else(|| self.queued.front())
    }

    /// How many more requests can wait.
    pub(crate) fn room(&self) -> usize {
        crate::documents::MAX_OPEN.saturating_sub(self.queued.len())
    }
    /// A file operation is under way: the design waits for it.
    pub fn busy(&self) -> bool {
        !self.zip_read.is_empty() || self.zip_pick.is_some() || self.running.as_ref().is_some_and(|r| !r.cancelled()) || !self.queued.is_empty()
    }
    /// Whether a file operation is busy or has a ready in-place result waiting to land on `tab`,
    /// so new design mutations on that tab wait until it lands.
    pub(crate) fn holds_tab(&self, tab: u64, design_path: Option<&str>) -> bool {
        self.busy()
            || self.waiting.iter().any(|r| {
                !r.cancelled()
                    && (r.request.reads_again() || r.request.insert())
                    && r.request.tab.is_none_or(|t| t == tab)
                    && r.request.design.as_deref().is_none_or(|d| design_path.is_some_and(|p| crate::documents::same_path(p, d)))
            })
    }
    /// Whether an in-place reload (`UpdateLinks` or `ReloadCloud`) is running, queued, or waiting
    /// to land on `tab`, so reading the active design's geometry waits for the updated design
    /// instead of answering with stale geometry.
    pub(crate) fn updating_tab(&self, tab: u64, design_path: Option<&str>) -> bool {
        let targets_tab = |req: &Request| {
            req.reads_again()
                && req.tab.is_none_or(|t| t == tab)
                && req.design.as_deref().is_none_or(|d| design_path.is_some_and(|p| crate::documents::same_path(p, d)))
        };
        self.running.as_ref().is_some_and(|r| !r.cancelled() && targets_tab(&r.request))
            || self.queued.iter().any(|r| !r.request_cancelled() && !crate::control::chat_turn_cancelled(r.chat_turn.as_deref()) && targets_tab(r))
            || self.waiting.iter().any(|r| !r.cancelled() && targets_tab(&r.request))
    }
    /// The running load's progress: (features rebuilt, timeline length).
    pub fn features(&self) -> Option<(usize, usize)> {
        self.running.as_ref().map(Running::features)
    }
    /// An importer's refusal waits to be acknowledged in its window.
    pub(crate) fn has_refusal(&self) -> bool {
        !self.refusals.is_empty()
    }
    /// No active or queued request; cancelled import workers may still be unwinding.
    pub fn idle(&self) -> bool {
        self.running.is_none() && self.waiting.is_empty() && self.queued.is_empty()
    }
    /// Whether an export is still writing its file, or one queued for the tab `shown` is about to:
    /// quitting waits for it, or the file is never written. A cancelled one is not waited for.
    pub(crate) fn exporting(&self, shown: u64) -> bool {
        self.running.as_ref().is_some_and(|r| r.request.kind.exports() && r.ready.is_none() && !r.cancelled())
            || self.queued.iter().any(|q| q.kind.exports() && q.tab.is_none_or(|tab| tab == shown))
    }
    /// Signal cancellation, release the import slot and drop queued requests.
    pub fn cancel(&mut self) {
        self.zip_read.clear();
        self.zip_pick = None;
        self.zip_options.clear();
        self.cancel_running();
        for w in std::mem::take(&mut self.waiting) {
            w.request.answer(Err("file operation cancelled".into()));
        }
        for q in std::mem::take(&mut self.queued) {
            q.answer(Err("file operation cancelled".into()));
        }
        // Nothing is left to run again for.
        self.warm = None;
        update_running_summary(self);
    }
    /// Signal the running request's cancellation and release its slot; queued requests go on.
    fn cancel_import_question(&mut self) {
        use solidcraft_engine::plugin::import_consent::Answer;
        if let Some(question) = self.import_question.take() {
            let _ = question.reply.send(Answer::Cancel);
        }
        if let Some(questions) = self.import_questions.take() {
            for question in questions.try_iter() {
                let _ = question.reply.send(Answer::Cancel);
            }
        }
    }

    pub(crate) fn cancel_running(&mut self) {
        self.cancel_import_question();
        if let Some(r) = &self.running {
            r.progress.cancel();
            if self.warm.as_ref().is_some_and(|(serial, _)| *serial == r.request.serial) {
                self.warm = None;
            }
        }
        // Imports only change a scratch session. Disconnect their result and preview channels
        // so a slow cancellation checkpoint cannot block the next file or apply a late result.
        // Exports publish a file: keep their reply until the worker reports whether it committed.
        if self.running.as_ref().is_some_and(|r| !r.request.kind.exports())
            && let Some(r) = self.running.take()
        {
            if r.provisional.tab.is_some() {
                self.cancelled_preview = r.provisional.tab;
            }
            r.request.answer(Err("file operation cancelled".into()));
        }
    }
    /// Drop the `index`th queued request (from 0), answering it as cancelled.
    /// The requests waiting to start, oldest first.
    #[cfg(test)]
    pub(crate) fn queued_requests(&self) -> &VecDeque<Request> {
        &self.queued
    }

    pub(crate) fn cancel_queued(&mut self, index: usize) {
        if let Some(q) = self.queued.remove(index) {
            self.drop_warm(q.serial);
            q.answer(Err("file operation cancelled".into()));
        }
    }
    /// Forget a retry's cached session once its request is gone (cancelled, or its tab closed).
    fn drop_warm(&mut self, serial: u64) {
        if self.warm.as_ref().is_some_and(|(warm, _)| *warm == serial) {
            self.warm = None;
        }
    }
    /// The operations panel's view of the requests: the running one (if any), then the queued
    /// ones in the order they will run. Each is its command, its file's name, how far it is
    /// (`done` of `total`, when that is known) and whether it was cancelled.
    pub(crate) fn operations(&self) -> Vec<FileOperation> {
        let entry = |request: &Request| FileOperation {
            serial: request.serial,
            command: request.command().0,
            name: match &request.kind {
                Kind::Recover { .. } => request.path.clone(),
                _ => std::path::Path::new(&request.path).file_name().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
            },
            steps: None,
            importer_status: None,
            percent: false,
            text: None,
            queued: true,
            cancelled: false,
            waiting: false,
        };
        let running = self.running.as_ref().map(|r| {
            let importer = if r.cancelled() { None } else { importer_status(&r.progress) };
            FileOperation {
                // A plugin import is as far as the plugin says, and the row counts its time.
                steps: importer.as_ref().and_then(|i| i.fraction).or_else(|| steps(r)),
                percent: importer.as_ref().is_some_and(|i| i.fraction.is_some())
                    || r.request.kind != Kind::UpdateLinks && work(r).is_some_and(|(stage, _, _)| crate::operations::bytes_stage(stage)),
                text: importer.as_ref().map(|i| i.elapsed.clone()).or_else(|| open_text(r)),
                importer_status: importer,
                queued: false,
                cancelled: r.cancelled(),
                waiting: r.ready.as_ref().is_some_and(Result::is_ok),
                ..entry(&r.request)
            }
        });
        let waiting = self.waiting.iter().map(|r| FileOperation {
            steps: steps(r),
            queued: false,
            cancelled: r.cancelled(),
            waiting: true,
            ..entry(&r.request)
        });
        running.into_iter().chain(waiting).chain(self.queued.iter().map(entry)).collect()
    }
}

/// A file operation as the operations panel shows it ([`FileLoad::operations`]).
#[derive(Clone, Debug)]
pub(crate) struct FileOperation {
    pub serial: u64,
    pub command: &'static str,
    pub name: String,
    pub steps: Option<(usize, usize)>,
    pub importer_status: Option<ImporterStatus>,
    /// The steps are bytes (the file being read).
    pub percent: bool,
    /// The count over the bar, when it says more than the steps ([`open_text`]).
    pub text: Option<String>,
    pub queued: bool,
    pub cancelled: bool,
    /// Done, and waiting to land ([`Land::Wait`]).
    pub waiting: bool,
}

/// How far a running request is: the long work inside a feature (a large STEP file read), the
/// linked designs read again, or the features rebuilt; `None` when that is not known yet.
/// The long work inside one feature the running request is in (a large STEP file read), if any.
fn work(r: &Running) -> Option<(&'static str, usize, usize)> {
    let phase = r.phase.load(Ordering::Relaxed);
    r.work().filter(|(_, d, t)| matches!(r.request.kind, Kind::ExportDxf | Kind::ExportMesh | Kind::Export { .. }) || (phase == 0 && d < t))
}

fn steps(r: &Running) -> Option<(usize, usize)> {
    if let Some(p) = browser_progress(r) {
        return Some((p.done, p.total));
    }
    if (r.request.kind == Kind::UpdateLinks || r.request.sheet_batch.is_some())
        && let Some((_, i, n)) = r.progress.item()
    {
        return Some((i, n));
    }
    // As the card reads them: in the web app a design opened a few features a frame counts them
    // itself ([`Running::features`], [`Running::work`]).
    let phase = r.phase.load(Ordering::Relaxed);
    let (done, total) = r.features();
    if phase != 0 {
        return (total > 0).then_some((total, total));
    }
    // An export counts its own work. An open or an import counts its features and the share of
    // the one it is on, so its bar only moves forward ([`crate::operations::overall_steps`]).
    if r.request.kind.exports() {
        return work(r).map(|(_, d, t)| (d, t)).or((total > 0).then_some((done, total)));
    }
    crate::operations::overall_steps((done, total), work(r))
}

/// The count an open or an import shows over its bar: the feature it rebuilds of how many and
/// how far it is through the STEP file it reads ([`crate::operations::overall_text`]). Exports,
/// Update Links and the steps after the rebuild say theirs as before.
fn open_text(r: &Running) -> Option<String> {
    if let Some(p) = browser_progress(r) {
        return Some(p.label());
    }
    if r.cancelled() || r.request.kind.exports() || r.request.kind == Kind::UpdateLinks || r.phase.load(Ordering::Relaxed) != 0 {
        return None;
    }
    crate::operations::overall_text(r.features(), work(r))
}

impl SolveApp {
    /// A file operation holds the design: with Preferences > Layout > "Wait for files to open"
    /// on, the design waits (commands, shortcuts and edits) while one runs or waits its turn.
    /// Off, the design stays usable: an operation's result lands after the person's edits.
    /// A chosen quit ([`SolveApp::quit_under_way`]) holds it either way: the app then closes
    /// without asking about unsaved changes again, so an edit made meanwhile would be lost.
    pub fn file_load_holds(&self) -> bool {
        self.insert_design_options.is_some() || (self.preferences.file_operations_wait && self.file_load.busy()) || self.quit_under_way()
    }
}

pub fn begin(app: &mut SolveApp, path: &str, insert: bool) {
    // Only interactive entry points ask for options. MCP and scripts use begin_request directly.
    if !insert && crate::plugin_menu::offer_import(app, path) {
        return;
    }
    // An STL or OBJ file states no unit: ask which, then import (see `crate::mesh_units`).
    if crate::mesh_units::ask(app, path, insert) {
        return;
    }
    // A STEP, IGES, FreeCAD, Rhino or glTF file: its import options first (`crate::import_options`).
    if crate::import_options::ask(app, path, insert) {
        return;
    }
    let request = if insert { Request::new(path, Kind::Insert) } else { open_request(app, path) };
    let _ = begin_request(app, request);
}

/// The request that opens `path` as a person's own open does: a design with the Verify preference.
pub(crate) fn open_request(app: &SolveApp, path: &str) -> Request {
    let mut request = Request::new(path, Kind::Open);
    if app.preferences.verify_opened_designs && solidcraft_engine::io::is_design_path(path) {
        request.options.insert("verify".into(), json!(true));
        request.auto_verify = true;
    }
    request
}

/// Insert PCB: insert the board the picked `path` is, or belongs to, beside the window. A KiCad
/// board is asked about first, with the rows File → Open shows for it, and then goes in as the
/// board component linked to its file; a board's fabrication files go in as the one set they are.
/// On the `web` only a zip or a board is taken: some browsers (iPhone, iPad) don't filter the
/// picker, and an uploaded fabrication file would be read with whatever else was uploaded before.
pub(crate) fn insert_board(app: &mut SolveApp, path: &str, web: bool) {
    let board = solidcraft_engine::io::is_kicad_path(path);
    // A project file stands for the board beside it, which the browser does not have.
    let project = std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("kicad_pro"));
    if web && (project || (!board && !solidcraft_engine::io::is_zip_path(path))) {
        let refused = if project { "ui.insert_pcb.web_project" } else { "ui.insert_pcb.web_zip" };
        let text = solidcraft_ui_text::tr_by_id(refused).to_string();
        app.set_status(text, true);
        return;
    }
    // The board's own options (its copper, silkscreen, models...), and the dialog starts the
    // insert itself.
    if board && crate::import_options::ask_board_insert(app, path) {
        return;
    }
    let mut request = Request::new(path, Kind::Insert);
    request.pcb = true;
    if let Err(e) = begin_request(app, request) {
        app.set_status(e, true);
    }
}

/// A STEP, IGES, FreeCAD or Rhino file the app opens or inserts gets a `Group #N` history folder
/// while "Fold the History bar into groups" is on, and none while it is off (#8885), unless the
/// caller chose (`folder`).
pub(crate) fn step_folder_option(app: &SolveApp, path: &str, options: &mut serde_json::Map<String, Value>) {
    if solidcraft_engine::io::is_step_path(path) {
        options.entry("folder").or_insert(Value::Bool(app.preferences.history_bar_groups));
    }
}

/// The preference's `reuse_import` default for an import-backed open only: a native design's
/// request keeps empty options, so `reuse_open` can still switch to its open tab.
fn default_reuse_import(app: &SolveApp, request: &mut Request) {
    if request.kind == Kind::Open && !request.plugin_import && solidcraft_engine::io::is_step_path(&request.path) {
        request.options.entry("reuse_import").or_insert(Value::Bool(app.preferences.reuse_imports));
    }
}

/// A file of another kind that the person opens takes the units of new designs, when Preferences say
/// so (#43384). What a program opens stays in millimetres, unless it gives `design_units`.
fn new_design_units(app: &SolveApp, request: &mut Request) {
    let path =
        request.options.get("entry").and_then(Value::as_str).filter(|_| solidcraft_engine::io::is_zip_path(&request.path)).unwrap_or(&request.path);
    let made = solidcraft_engine::cmd::becomes_a_new_design(path);
    let person = request.reply.is_none() && request.chat_turn.is_none();
    let split = request.options.get("split_to_files").and_then(Value::as_bool) == Some(true);
    if request.kind == Kind::Open && person && made && !split && app.preferences.default_units_for_imports {
        let mut asked = request.options.clone();
        asked.insert("path".into(), json!(path));
        if !solidcraft_engine::cmd::runs_plugin_importer(&app.session, "doc.open", &Value::Object(asked)) {
            request.options.entry("design_units").or_insert_with(|| json!(app.preferences.default_units));
        }
    }
}

/// Import options the preferences add for `path` (with `history: solids` a FreeCAD file brings
/// only its solids, as before its history was rebuilt; with `reader: cadmpeg` a STEP, IGES,
/// FreeCAD or Rhino file is read by cadmpeg straight into records).
pub(crate) fn preferred_options(app: &SolveApp, path: &str) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    let freecad = std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("fcstd"));
    if freecad && !app.preferences.freecad_history {
        out.insert("history".into(), json!("solids"));
    }
    let step = solidcraft_engine::io::is_step_file_path(path);
    let cadmpeg_reads = step
        || solidcraft_engine::io::is_step_xml_path(path)
        || solidcraft_engine::io::is_iges_path(path)
        || solidcraft_engine::io::is_native_cad_path(path);
    if cadmpeg_reads && app.preferences.cadmpeg_import {
        out.insert("reader".into(), json!("cadmpeg"));
    } else if step && crate::toolbar::STEP_PMI_BY_DEFAULT {
        // Only SolidCraft's own reader reads it.
        out.insert("pmi".into(), json!(true));
    }
    out
}

/// Give the staged loader the chosen entry's real path and retained resource tree.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn stage_zip_request(request: &mut Request) -> Result<(), String> {
    if request.kind != Kind::Open || request.plugin_import || !solidcraft_engine::io::is_zip_path(&request.path) {
        return Ok(());
    }
    let Some(entry) = request.options.get("entry").and_then(Value::as_str) else { return Ok(()) };
    let bytes = solidcraft_engine::io::open_zip::read_path(&request.path)?;
    let entries = solidcraft_engine::io::open_zip::read(&bytes)?;
    let selected = entries.iter().find(|candidate| candidate.name == entry).ok_or("Zip entry not found")?;
    let (staging, path) = solidcraft_engine::io::open_zip::stage_archive(&bytes, selected)?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        request.scope = request.scope.take().map(|scope| scope.with_staging_folder(staging.path()));
    }
    request.archive_staging = Some(Arc::new(staging));
    request.path = path;
    request.options.remove("entry");
    request.options.insert("archive_source".into(), json!(true));
    Ok(())
}

/// An assembly a person opens comes in with its parts free when Preferences say so (#25335). A
/// program that opens one says itself what it wants, an insert goes into a design whose parts stay
/// as they are, and a circuit board is one thing.
fn unlock_option(app: &SolveApp, request: &mut Request) {
    use solidcraft_engine::io;
    let person = request.reply.is_none() && request.chat_turn.is_none();
    let path = request.options.get("entry").and_then(Value::as_str).filter(|_| io::is_zip_path(&request.path)).unwrap_or(&request.path);
    let assembly = (io::is_step_path(path) || io::is_mesh_path(path)) && !io::is_kicad_path(path);
    if app.preferences.unlock_opened_assemblies && request.kind == Kind::Open && person && assembly {
        request.options.entry("unlocked").or_insert(json!(true));
    }
}

/// Whether `request` opens an assembly unlocked for a person (`unlock_option`), who then drags its
/// parts at once: it starts in Assemble mode.
fn opens_unlocked(request: &Request) -> bool {
    let person = request.reply.is_none() && request.chat_turn.is_none();
    request.kind == Kind::Open && person && request.options.get("unlocked").and_then(Value::as_bool) == Some(true)
}

/// Queue a file operation; on the web (no threads) it runs now.
pub fn begin_request(app: &mut SolveApp, mut request: Request) -> Result<(), String> {
    if let Some(index) = app.file_load.zip_options.iter().position(|(path, _)| path == &request.path) {
        let (_, mut archive) = app.file_load.zip_options.remove(index);
        archive.options.extend(request.options);
        request = archive;
    }
    #[cfg(target_arch = "wasm32")]
    stage_zip_request(&mut request)?;
    if request.kind == Kind::Open
        && request.reply.is_none()
        && !request.plugin_import
        && !request.options.contains_key("entry")
        && solidcraft_engine::io::is_zip_path(&request.path)
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let read = move || {
            let result = solidcraft_engine::io::vfs::scoped(request.scope.clone(), || {
                let bytes = solidcraft_engine::io::open_zip::read_path(&request.path)?;
                solidcraft_engine::io::open_zip::read(&bytes)
            })
            .map(|entries| (request, entries));
            let _ = tx.send(result);
        };
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::Builder::new().name("zip-open".into()).spawn(read).map_err(|e| e.to_string())?;
        #[cfg(target_arch = "wasm32")]
        read();
        app.file_load.zip_read.push_back(rx);
        return Ok(());
    }

    // Starting `doc.open` closed Home before the file was chosen: `home_at_start` remembers it.
    let started_from_home = std::mem::take(&mut app.file_load.home_at_start);
    if request.kind == Kind::Open && request.reply.is_none() {
        request.from_home = app.home.open || started_from_home;
    }
    if request.kind == Kind::Open
        && !request.plugin_import
        && app.preferences.verify_opened_designs
        && solidcraft_engine::io::is_design_path(&request.path)
        && !request.options.contains_key("verify")
    {
        request.options.insert("verify".into(), json!(true));
        request.auto_verify = true;
    }
    if crate::control::chat_turn_cancelled(request.chat_turn.as_deref()) {
        request.answer(Err("the agent chat turn ended".into()));
        return Ok(());
    }
    default_reuse_import(app, &mut request);
    if !app.file_picker_busy()
        && app.file_load.idle()
        && let Some(reused) = reuse_open(app, &request)
    {
        return if request.reply.is_some() { Ok(()) } else { reused };
    }
    if matches!(request.kind, Kind::Open | Kind::Insert) && !request.plugin_import {
        // After `reuse_open`: an already open tab is kept whatever the import preferences say,
        // as the folder option is.
        for (k, v) in preferred_options(app, &request.path) {
            request.options.entry(k).or_insert(v);
        }
        step_folder_option(app, &request.path, &mut request.options);
        new_design_units(app, &mut request);
        unlock_option(app, &mut request);
    }
    #[cfg(target_arch = "wasm32")]
    {
        if request.choose_configuration {
            request.choose_configuration = false;
            let rows = solidcraft_engine::io::vfs::scoped(request.scope.clone(), || {
                solidcraft_engine::io::vfs::allowing_hosts(&allowed_hosts(request.host_sources()), || {
                    crate::insert_design_options::read(&request.path, app.session.path.as_deref())
                })
            });
            match rows {
                Ok(rows) if !rows.rows.is_empty() => {
                    crate::insert_design_options::offer(app, request, rows);
                    return Ok(());
                }
                Ok(_) if request.kind == Kind::ChangeConfiguration => {
                    let error = app.tr("insert_design.no_saved_configurations").to_string();
                    app.set_status(error.clone(), true);
                    return Err(error);
                }
                Ok(_) => {}
                Err(error) => {
                    app.set_status(error.clone(), true);
                    return Err(error);
                }
            }
        }
        if staged_kind(&request) {
            app.file_load.queued.push_back(request);
            start_staged(app);
            return Ok(());
        }
        let r = match &request.kind {
            Kind::Insert if request.pcb => {
                // The board goes into the design whose tab asked for it, as the native queue sees to
                // it: the browser has no queue for one that waits, so it says so instead of putting
                // the board into a design the person did not pick (#26309).
                if board_tab_gone(request.tab, app.docs.active_tab()) {
                    Err(tr!("ui.insert_pcb.design_gone").to_string())
                } else {
                    let (command, params) = request.command();
                    app.run(command, params)
                }
            }
            // A failed import is the request's answer, as a staged one's is.
            Kind::Insert => app.insert_path_with(&request.path, &request.options, request.mesh).map(|()| Value::Null),
            Kind::InsertDesign => {
                let (command, params) = request.command();
                let r = solidcraft_engine::io::vfs::allowing_hosts(&allowed_hosts(request.host_sources()), || app.run(command, params));
                if r.is_ok() {
                    app.fit_view();
                    if request.note.is_none()
                        && let Some(note) = linked_signing_note(&request.path)
                    {
                        app.set_localized_status(note, false);
                    }
                    if let Some(note) = &request.note {
                        app.set_localized_status(note.clone(), false);
                    }
                }
                r
            }
            Kind::Open => {
                let r = if let Some(name) = request.linked_name.take() {
                    app.open_linked_path_with(&request.path, &request.options, name)
                } else {
                    app.open_path_with(&request.path, &request.options)
                };
                #[cfg(target_arch = "wasm32")]
                if r.is_ok() && request.archive_staging.is_some() {
                    app.session.archive_staging = request.archive_staging.clone();
                    app.session.path = None;
                }
                // Opened in place of the blank tab it made, with no switch to it.
                crate::edit_in_place::attach(app);
                if r.is_ok() && opens_unlocked(&request) {
                    let uid = app.session.uid;
                    crate::file_kind_start::opened_unlocked(app, uid);
                }
                r.map(|()| Value::Null)
            }
            Kind::Recover { .. } => {
                let (command, params) = request.command();
                let r = app.run(command, params);
                if r.is_ok() {
                    recovered(app, &request);
                }
                r
            }
            Kind::ExportDxf | Kind::ExportMesh | Kind::ExportSheet => {
                if request.sheet_batch.is_some() {
                    return Err(tr!("drawing_export.batch_requires_folder").into());
                }
                let (command, params) = request.command();
                let r = app.run(command, params);
                if let Ok(reply) = &r {
                    report_export(app, &request, reply);
                }
                r
            }
            // As it always ran here: `run` gives the command's own echo and failure message.
            Kind::Export { .. } => {
                let (command, params) = request.command();
                let r = app.run(command, params);
                let has_pmi = app.session.doc.has_pmi();
                say_export(app, &request, &r, has_pmi);
                r
            }
            Kind::UpdateLinks | Kind::ReloadCloud | Kind::ChangeConfiguration => {
                let (command, params) = request.command();
                let result = solidcraft_engine::io::vfs::allowing_hosts(&allowed_hosts(request.host_sources()), || app.run(command, params));
                if request.kind == Kind::ChangeConfiguration
                    && let Ok(result) = &result
                {
                    crate::linked_source::report_configuration_changed(app, result);
                }
                if request.kind == Kind::UpdateLinks
                    && let Ok(result) = &result
                {
                    say_update_problems(app, result);
                }
                result
            }
        };
        request.answer(r);
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if request.kind == Kind::ChangeConfiguration {
            // Like Insert Design, only read the source file, even if another app has it open.
            return queue(app, request);
        }
        // A design open in another SolidCraft asks first (#5467).
        let Some(request) = crate::open_elsewhere::check_open(app, request) else { return Ok(()) };
        queue(app, request)
    }
}

fn report_export(app: &mut SolveApp, request: &Request, result: &Value) {
    if request.kind == Kind::ExportMesh {
        crate::dialogs_save_mesh::report(app, result);
    } else if !request.path.is_empty() {
        app.set_localized_status(crate::drawing_workspace::export::saved_status(crate::display_user_path(&request.path), result), false);
    }
}

/// File › Export (`status_error`) or a body's right-click Export… to `path`, with `file.export`'s
/// `params`: on a copy of the design on the file worker, as Save As Mesh is ([`Kind::Export`]),
/// so a large STEP file no longer holds the window while it is written. Once written it is said
/// as when it ran here ([`export_landed`]). What `SolveApp::run` refuses or holds stays as it
/// was: with a save under way, a file operation holding the design ("Wait for files to open"), or
/// a tab showing its saved model while it rebuilds, it goes through `run`.
pub(crate) fn export(app: &mut SolveApp, path: &str, params: Value, status_error: bool) {
    export_command(app, path, "file.export", params, status_error, ExportReport::File);
}

/// [`export`] with another export `command`, or said in another way (`report`): the exports with a
/// dialog of their own (STEP, URDF with options, SDF).
pub(crate) fn export_command(app: &mut SolveApp, path: &str, command: &'static str, params: Value, status_error: bool, report: ExportReport) {
    let Value::Object(options) = params else { return };
    let mut request = Request::new(path, Kind::Export { command, status_error, report });
    request.options = options;
    if app.saving.is_some() || crate::edit_in_place::saving_finish_host(app) || app.file_load_holds() || app.session.provisional {
        let (command, params) = request.command();
        let r = app.run(command, params);
        let has_pmi = app.session.doc.has_pmi();
        say_export(app, &request, &r, has_pmi);
        return;
    }
    // The session the copy is taken from, as `run` has it before a command.
    crate::plugins::sync_policy(app);
    crate::dialogs_library::sync(&mut app.session, &app.preferences);
    #[cfg(not(target_arch = "wasm32"))]
    let _ = queue(app, request);
    #[cfg(target_arch = "wasm32")]
    let _ = begin_request(app, request);
}

/// What File › Export and the right-click Export… say once the export has run: where the file
/// went with its warnings ([`crate::toolbar::exported`]), and for File › Export a failure again.
/// `has_pmi`: the exported design has GD&T or dimensions; it need not be the one shown now.
fn say_export(app: &mut SolveApp, request: &Request, r: &Result<Value, String>, has_pmi: bool) {
    let Kind::Export { status_error, report, .. } = request.kind else { return };
    match r {
        // Waiting for the rebuild: the status line keeps saying so, and the export is said when it runs.
        Ok(result) if waits_for_rebuild(result) => {}
        Ok(result) => {
            let visible_only = request.options.get("visible_only").and_then(Value::as_bool).unwrap_or(false);
            match report {
                ExportReport::File => crate::toolbar::exported_design(app, &request.path, result, visible_only, has_pmi),
                ExportReport::Folder => {
                    let folder = result.get("path").and_then(Value::as_str).unwrap_or(&request.path);
                    crate::toolbar::exported_design(app, folder, result, visible_only, has_pmi)
                }
                ExportReport::Urdf => crate::dialogs_urdf::report(app, &request.path, result),
            }
        }
        Err(e) if status_error => app.set_status(e.clone(), true),
        Err(_) => {}
    }
}

/// An export written on the file worker ([`Kind::Export`]), said as `SolveApp::run` said it: what
/// the command wrote in the copy's log (`said`, an exporter plugin's warning), the command's echo
/// or its failure on the status line, the bug report's step and the plugins' event, then
/// [`say_export`]. What `run` does after a command that changes the design (the sketch's camera,
/// the sheet's views) is left out: an export changes nothing, and it lands later.
/// By then another design may be shown: the log lines go to the design that was exported, and to
/// none once its tab is closed. `has_pmi` is that design's too ([`say_export`]).
fn export_landed(app: &mut SolveApp, request: &Request, said: Vec<String>, r: Result<Value, String>, has_pmi: bool) -> Result<Value, String> {
    let (command, params) = request.command();
    // Set aside while the export is said, so that every line it writes can be moved to its design.
    let behind = request.tab.filter(|tab| *tab != app.docs.current_tab()).map(|tab| (tab, std::mem::take(&mut app.session.log)));
    for line in said {
        app.session.echo(line);
    }
    app.finish_command(command, &r);
    crate::plugin_events::command_completed(app, command, r.is_ok());
    crate::issue_report::ticket::step_params(app, command, &params);
    say_export(app, request, &r, has_pmi);
    if let Some((tab, shown)) = behind {
        let lines = std::mem::replace(&mut app.session.log, shown);
        if let Some(slot) = app.docs.slot_for_tab_mut(tab) {
            for line in lines {
                slot.session.echo(line);
            }
        }
    }
    r
}

/// Queue a file operation and start it when nothing runs (the desktop app).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn queue(app: &mut SolveApp, mut request: Request) -> Result<(), String> {
    // One for a given saved design (`design`) is dropped when that design isn't shown; the
    // others wait for their tab.
    if !matches!(request.kind, Kind::Open | Kind::Recover { .. }) && request.tab.is_none() && request.design.is_none() {
        request.tab = Some(app.docs.active_tab());
    }
    if app.file_load.queued.len() >= crate::documents::MAX_OPEN {
        let e = "too many queued files".to_string();
        app.set_status(e.clone(), true);
        request.answer(Err(e.clone()));
        return Err(e);
    }
    app.file_load.queued.push_back(request);
    update_running_summary(&app.file_load);
    start(app);
    Ok(())
}

/// Answer each ordinary open separately, including queued requests for the same file.
/// Validate the caller's scope before looking at existing sessions or resolving paths.
fn reuse_open(app: &mut SolveApp, request: &Request) -> Option<Result<(), String>> {
    if request.kind != Kind::Open || request.plugin_import {
        return None;
    }
    let reused: Result<Option<(String, bool)>, String> = solidcraft_engine::io::vfs::scoped(request.scope.clone(), || {
        solidcraft_engine::io::vfs::check(&request.path).map_err(|e| e.to_string())?;
        // Let the command validate import-specific options, even for an existing tab. The
        // caller's own `verify` is such an option; the Verify preference's automatic one and a
        // boolean `read_only` flag do not block showing a clean design already open in a tab.
        let only_reuse_safe = request.options.iter().all(|(key, value)| {
            value.is_null() || (key == "verify" && request.auto_verify && value.as_bool() == Some(true)) || (key == "read_only" && value.is_boolean())
        });
        if !only_reuse_safe {
            return Ok(None);
        }
        // A drawing file whose design is open already opens on that design's tab.
        let design = if solidcraft_engine::io::is_drawing_path(&request.path) {
            match solidcraft_engine::cmd::drawing_file::design_of(&request.path) {
                Some(design) => design,
                None => return Ok(None),
            }
        } else {
            request.path.clone()
        };
        let request_read_only = request.options.get("read_only").and_then(Value::as_bool) == Some(true);
        if request_read_only && crate::documents::session_at(app, &design).is_some_and(Session::is_dirty) {
            return Ok(None);
        }
        let pending_edit = app.edit_in_place.pending_matches(&design);
        let reused = crate::agent_chat::with_tool_request(app, request.chat_turn.as_ref(), |app| {
            crate::documents::reuse_path_read_only(app, &design, request_read_only)
        })?;
        Ok(reused.then_some((design, pending_edit)))
    });
    match reused {
        Ok(None) => None,
        Ok(Some((design, pending_edit))) => {
            if pending_edit && let Some(err) = app.edit_in_place.take_attach_error() {
                request.answer(Err(err.clone()));
                return Some(Err(err));
            }
            let on_active = crate::documents::tab_for_path(app, &design) == Some(app.docs.current_tab());
            // The session is already open; its saved file still gets the check the preference
            // asked for (on a worker, so a large design does not hold up this request).
            if request.auto_verify && on_active {
                crate::verify_job::start_after_reuse(app);
            }
            let drawing_file = if solidcraft_engine::io::is_drawing_path(&request.path) {
                let opened = if on_active {
                    app.run("drawing.open_file", json!({"path": request.path}))
                } else if let Some(s) = crate::documents::session_at_mut(app, &design) {
                    s.execute("drawing.open_file", &json!({"path": request.path})).map_err(|e| e.to_string())
                } else {
                    app.run("drawing.open_file", json!({"path": request.path}))
                };
                match opened {
                    Ok(joined) => {
                        if on_active && let Some(id) = joined["drawing"].as_str().and_then(solidcraft_engine::doc::ids::decode) {
                            crate::drawing_workspace::show_drawing_file(app, id);
                        }
                        app.home.add_recent(&request.path);
                        Some(joined)
                    }
                    Err(e) => {
                        app.set_status(e.clone(), true);
                        request.answer(Err(e.clone()));
                        return Some(Err(e));
                    }
                }
            } else {
                None
            };
            let s = crate::documents::session_at(app, &design).unwrap_or(&app.session);
            let path = s.path.as_deref().unwrap_or(&request.path);
            let mut reply = match crate::documents::reused_open_reply(s, path) {
                Ok(reply) => reply,
                Err(e) => {
                    request.answer(Err(e.clone()));
                    return Some(Err(e));
                }
            };
            if let Some(joined) = drawing_file {
                reply["drawing_file"] = joined;
            }
            request.answer(Ok(reply));
            Some(Ok(()))
        }
        Err(e) => {
            app.set_status(e.clone(), true);
            request.answer(Err(e.clone()));
            Some(Err(e))
        }
    }
}

/// Run control-channel file operations and sheet exports off the window thread.
/// Other requests come back to be handled now.
pub fn control(app: &mut SolveApp, req: crate::control::ControlRequest) -> Option<crate::control::ControlRequest> {
    if cfg!(target_arch = "wasm32") || !matches!(req.method.as_str(), "engine.execute" | "command") {
        return Some(req);
    }
    // In any spelling the engine takes: another would run on the window thread.
    let Some(id) =
        req.params.get("command").or(req.params.get("id")).and_then(Value::as_str).and_then(solidcraft_engine::find_command).map(|spec| spec.id)
    else {
        return Some(req);
    };
    let kind = match id {
        "doc.open" | "file.import" => Kind::Open,
        "file.insert_step" | "file.insert_mesh" | "pointcloud.insert" => Kind::Insert,
        "file.export_view_dxf" => Kind::ExportDxf,
        "drawing.export" => Kind::ExportSheet,
        "component.update_links" => Kind::UpdateLinks,
        "pointcloud.reload" => Kind::ReloadCloud,
        _ => return Some(req),
    };
    let params = req.params.get("params");
    let path = match params.and_then(|p| p.get("path")).and_then(Value::as_str) {
        Some(path) => path,
        None if kind.exports() || kind == Kind::ReloadCloud || kind == Kind::UpdateLinks => "",
        None => return Some(req),
    };
    // This never reaches `control::handle`, so the request's own `param_check` is taken here. The
    // worker's session goes on to be the design's, which keeps its own level: the check comes first.
    let level = match crate::control::request_param_check(&req.method, &req.params) {
        Ok(level) => level,
        Err(e) => {
            let _ = req.reply.send(json!({"ok": false, "error": e}));
            return None;
        }
    };
    let param_check = match level
        .map(|level| crate::control::contract_check_before_run(id, params.unwrap_or(&Value::Null), level).map(|found| (level, found)))
        .transpose()
    {
        Ok(param_check) => param_check,
        Err(e) => {
            let _ = req.reply.send(json!({"ok": false, "error": e, "param_check": level.map(|level| level.name())}));
            return None;
        }
    };
    let scope = match crate::control::request_scope_for_control(&app.session, &req) {
        Ok(scope) => scope,
        Err(e) => {
            let _ = req.reply.send(json!({"ok": false, "error": e}));
            return None;
        }
    };
    // Everything but the path, as given: taking only `up` and `names` dropped an import's
    // `matrix` and `name`, so it landed at the origin with nothing said (#4676).
    let mut options = params.and_then(Value::as_object).cloned().unwrap_or_default();
    if !(kind.exports() || kind == Kind::ReloadCloud || kind == Kind::UpdateLinks) {
        options.remove("path");
        options.retain(|_, v| !v.is_null());
    }
    // The tab to open in is the window's business, not the command's.
    let new_tab_at = match options.remove("tab").filter(|_| kind == Kind::Open) {
        None => None,
        Some(v) => match open_tab_param(&v) {
            Ok(at) => Some(at),
            Err(e) => {
                let _ = req.reply.send(json!({"ok": false, "error": e}));
                return None;
            }
        },
    };
    // `new_tab` is for where the design lands: the engine, which has no tabs, never sees it.
    // A value that is no boolean stays in the options, for the engine's own check of them.
    let new_tab =
        id == "doc.open" && matches!(options.get("new_tab"), Some(serde_json::Value::Bool(_))) && options.remove("new_tab") == Some(json!(true));
    let opens_own_tab = kind == Kind::Open && (new_tab || new_tab_at.is_some());
    let background_open = kind == Kind::Open && req.chat_turn.is_some() && !app.preferences.agent_follow_opened_tabs;
    let tab = (req.chat_turn.is_some() && !app.preferences.agent_shared_session && !opens_own_tab && !background_open).then(|| app.docs.active_tab());
    let confined_active_design = !opens_own_tab && crate::control::confined(&req);
    let request = Request {
        archive_staging: None,
        path: path.into(),
        linked_name: None,
        kind,
        reply: Some(req.reply.clone()),
        scope,
        options,
        allow_hosts: Vec::new(),
        picked: false,
        design: None,
        chat_turn: req.chat_turn,
        app_only: req.app_only,
        mesh: false,
        pcb: false,
        param_check,
        note: None,
        serial: crate::operations::serial(),
        tab,
        tries: 0,
        new_tab_at,
        auto_verify: false,
        plugin_import: id == "file.import",
        from_home: false,
        plugin_folders: None,
        print: false,
        sheet_batch: None,
        new_tab,
        choose_configuration: false,
        configuration_document: None,
        confined_active_design,
        ticket: Some(Arc::clone(&req.ticket)),
    };
    req.ticket.computing(request.kind.exports());
    let _ = begin_request(app, request);
    update_running_summary(&app.file_load);
    None
}

/// `doc.open`'s `tab`: a place among the design tabs (0 is the first; past the last is the end).
fn open_tab_param(v: &Value) -> Result<usize, String> {
    v.as_u64().map(|at| usize::try_from(at).unwrap_or(usize::MAX)).ok_or_else(|| "doc.open: `tab` must be a whole number, 0 or more".to_string())
}

/// What to say once a linked design is inserted: whether its file carries a signature, without
/// reading every payload to check it. `None` for an unsigned file (nothing to add to the usual
/// "Inserted …" message).
fn linked_signing_note(path: &str) -> Option<String> {
    let summary = solidcraft_engine::io::read_design_provenance_summary_file(path)?;
    let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |name| name.to_string_lossy().into_owned());
    Some(match &summary.signer {
        Some(signer) => tr!("ui.insert_signed", name = &name, key = signer),
        None => tr!("ui.insert_signed_unknown", name = &name),
    })
}

/// An autosave that failed to load goes back in the recovery list, so it can be discarded (or
/// left for later) instead of coming back unasked.
fn reoffer(app: &mut SolveApp, id: &str, dir: Option<&str>) {
    let dir = dir.map(std::path::PathBuf::from).or_else(|| app.autosave.as_ref().map(|a| a.dir.clone()));
    let Some(dir) = dir else { return };
    if app.recoverable.iter().any(|e| e.id == id) {
        return;
    }
    if let Some(e) = solidcraft_engine::recovery::orphans(&dir).into_iter().find(|e| e.id == id) {
        app.recoverable.insert(0, e);
    }
}

/// A recovered design is ours now: autosave it under this app's entry before the old one goes.
fn recovered(app: &mut SolveApp, request: &Request) {
    let Kind::Recover { id, dir } = &request.kind else { return };
    let kept = app.autosave.as_mut().map(|a| a.save(&app.session));
    if let Some(Ok(_)) = kept {
        crate::recovery_ui::delete(app, id, dir.as_deref());
    }
    app.set_localized_status(format!("recovered {}: save it to keep it", request.path), false);
    app.say_newer_file();
    app.say_plugin_data();
}

/// A recovered design that landed in a background tab: save it under that tab's own autosaver
/// first, then discard the recovery entry it came from. [`recovered`] saves the shown design, so
/// it cannot be used here; until this runs a crash would offer the old (stale) entry again.
fn recovered_behind(app: &mut SolveApp, uid: u64, id: &str, dir: Option<&str>) {
    let (autosave, docs) = (&mut app.autosave, &mut app.docs);
    let Some(slot) = docs.background_slot_mut(uid) else { return };
    let kept = autosave.as_mut().map(|a| a.save_background(slot));
    if let Some(Ok(_)) = kept {
        crate::recovery_ui::delete(app, id, dir);
    }
}

fn attach_ticket_stop(request: &Request, progress: &Arc<Progress>) {
    if let Some(ticket) = &request.ticket {
        let stop = Arc::clone(progress);
        ticket.on_stop(move || stop.cancel());
    }
}

fn cancel_ticket_cancelled(app: &mut SolveApp) {
    let cancelled_waiting: Vec<u64> = app.file_load.waiting.iter().filter(|r| r.request.request_cancelled()).map(|r| r.request.serial).collect();
    for serial in cancelled_waiting {
        cancel_waiting(app, serial);
    }
    for idx in (0..app.file_load.queued.len()).rev() {
        if app.file_load.queued[idx].request_cancelled() {
            let key = format!("file:{}", app.file_load.queued[idx].serial);
            app.file_load.cancel_queued(idx);
            crate::operations::ended(app, &key, Outcome::Cancelled);
        }
    }
    if app.file_load.running.as_ref().is_some_and(|r| r.request.request_cancelled()) {
        let running_info = app.file_load.running.as_ref().map(|r| (r.provisional.tab, format!("file:{}", r.request.serial)));
        app.file_load.cancel_running();
        if let Some((tab, key)) = running_info {
            crate::operations::ended(app, &key, Outcome::Cancelled);
            close_provisional(app, tab);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn start(app: &mut SolveApp) {
    if app.file_load.running.is_some() || app.file_picker_busy() {
        return;
    }
    app.file_load.cancel_import_question();
    answer_orphaned(app);
    // The first that can start: one for a design in a tab not shown waits for it.
    let shown = app.docs.active_tab();
    let Some(next) = app.file_load.queued.iter().position(|r| r.opens_own_tab() || r.tab.is_none_or(|tab| tab == shown)) else { return };
    let Some(request) = app.file_load.queued.remove(next) else { return };
    if crate::control::chat_turn_cancelled(request.chat_turn.as_deref()) {
        request.answer(Err("the agent chat turn ended".into()));
        update_running_summary(&app.file_load);
        return;
    }
    if request.request_cancelled() {
        crate::operations::ended(app, &format!("file:{}", request.serial), Outcome::Cancelled);
        request.answer(Err("file operation cancelled".into()));
        update_running_summary(&app.file_load);
        return;
    }
    // Re-check a confined caller's folder scope when starting a queued active-design operation
    // (such as `drawing.export` or `file.insert_*`) in case the active design changed or was
    // saved outside the caller's folders while the request waited (#26031).
    if request.confined_active_design
        && let Some(scope) = request.scope.as_ref()
        && let Some(path) = app.session.path.as_deref()
        && scope.check(path).is_err()
    {
        let e = crate::control::OUTSIDE_ACTIVE_DESIGN_ERR.to_string();
        crate::operations::ended(app, &format!("file:{}", request.serial), Outcome::Failed(e.clone()));
        request.answer(Err(e));
        return;
    }
    if let Some(reused) = reuse_open(app, &request) {
        let outcome = match reused {
            Ok(()) => Outcome::Done,
            Err(e) => Outcome::Failed(e),
        };
        crate::operations::ended(app, &format!("file:{}", request.serial), outcome);
        update_running_summary(&app.file_load);
        return;
    }
    if !request.configuration_is_current(app) {
        let error = app.tr("insert_design.configuration_target_changed").to_string();
        crate::operations::ended(app, &format!("file:{}", request.serial), Outcome::Failed(error.clone()));
        app.set_status(error.clone(), true);
        request.answer(Err(error));
        return;
    }
    if request.design.as_deref().is_some_and(|d| !app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, d))) {
        crate::operations::ended(app, &format!("file:{}", request.serial), Outcome::Failed("the design it was for is no longer shown".into()));
        request.answer(Err("the design it was for is no longer shown".into()));
        return;
    }
    if request.new_tab_at.is_some()
        && let Err(e) = crate::documents::tab_room(app)
    {
        crate::operations::ended(app, &format!("file:{}", request.serial), Outcome::Failed(e.clone()));
        app.set_status(e.clone(), true);
        request.answer(Err(e));
        return;
    }
    if matches!(request.kind, Kind::Open | Kind::Recover { .. })
        && app.docs.count() >= crate::documents::MAX_OPEN
        && (request.opens_own_tab() || !crate::documents::can_replace_blank_on_adopt(app))
    {
        let e = "too many open designs; close a tab before opening another";
        crate::operations::ended(app, &format!("file:{}", request.serial), Outcome::Failed(e.into()));
        app.set_status(e, true);
        if let Kind::Recover { id, dir } = &request.kind {
            reoffer(app, id, dir.as_deref());
        }
        request.answer(Err(e.into()));
        return;
    }
    let insert = request.insert();
    let before = if insert { crate::open_meshing::session_world(&app.session).bodies.iter().map(|b| b.name.clone()).collect() } else { Vec::new() };
    let update = request.reads_again();
    // Drawing exports need the sheet as shown, including deferred views.
    let mut scratch = if matches!(request.kind, Kind::ExportDxf | Kind::ExportSheet) {
        app.session.scratch_as_shown()
    } else if insert || update || matches!(request.kind, Kind::ExportMesh | Kind::Export { .. }) {
        app.session.scratch()
    } else {
        app.session.fresh_for_background_work()
    };
    // Save the positions shown by a motion preview, as the direct export does.
    if matches!(request.kind, Kind::ExportMesh | Kind::Export { .. }) {
        scratch.pending_poses.clone_from(&app.session.pending_poses);
    }
    // A view DXF without planes of its own is cut by the Section Analysis on show (#22913).
    if request.kind == Kind::ExportDxf {
        scratch.set_section_state(app.session.section_state());
    }
    // A design opened or recovered here is run through the host's pre-command check too, and
    // evaluated under the user's validation mode.
    scratch.set_command_check(app.session.command_check());
    scratch.set_validation(app.preferences.validation);
    // A file an importer plugin reads opens with the plugins the user installed and left on.
    scratch.plugin_state = app.session.plugin_state.clone();
    scratch.plugin_state.user.dialog_folders = request.plugin_folders.as_deref().cloned();
    scratch.plugin_state.user.import_prompt = None;
    if interactive_import_prompt(&request) {
        let (tx, rx) = std::sync::mpsc::channel();
        scratch.plugin_state.user.import_prompt = Some(solidcraft_engine::plugin::import_consent::Prompt::new(tx));
        app.file_load.import_questions = Some(rx);
    }

    scratch.disabled_plugins = app.session.disabled_plugins.clone();
    scratch.plugin_limits = app.session.plugin_limits;
    scratch.libraries = std::sync::Arc::clone(&app.session.libraries);
    crate::print_face_ui::sync(&mut scratch, &app.preferences);
    if insert {
        scratch.selection = app.session.selection.clone();
    }
    // An agent's insert or open answers with SMLib's check of the parts ended, as its other
    // requests answer with every feature checked (`control::agent_background_checks`); the
    // window's own shows at the speed of the read.
    if insert || request.kind == Kind::Open {
        let answers = request.reply.is_some() && !crate::control::agent_background_checks();
        scratch.set_answers_import_checks(answers);
        scratch.set_import_check_wait_limit(answers.then_some(IMPORT_CHECK_WAIT_TIMEOUT));
    }
    // Link paths are kept relative to the design's own file: a design JSON writes its links so, and
    // a URDF or MJCF reads its linked designs from there, as `file.export` does on the window.
    if update || matches!(request.kind, Kind::Export { .. }) {
        scratch.path.clone_from(&app.session.path);
    }
    let base = app.session.doc.clone();
    let base_revision = app.session.revision;
    let phase = Arc::new(AtomicU8::new(if request.choose_configuration { READING_CONFIGURATIONS } else { 0 }));
    let worker_phase = phase.clone();
    let progress = Arc::new(Progress::default());
    attach_ticket_stop(&request, &progress);
    #[cfg(test)]
    if let Some(i) = app.file_load.hold_at.take() {
        progress.hold_at(i);
    }
    let worker_progress = progress.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let (preview_tx, preview_rx) = std::sync::mpsc::channel();
    let (command, params) = request.command();
    let scope = request.scope.clone();
    let host_sources = request.host_sources();
    let thumbnail = request.kind == Kind::Open;
    let choose_configuration = request.choose_configuration;
    let export = request.kind.exports();
    let sheet_batch = request.sheet_batch.clone();
    // While a design rebuilds, a picture of what is built so far (a large design takes a while).
    let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let partial_rx = (command == "doc.open" || command == "doc.recover").then(|| {
        progress.want_partial();
        let (partial_tx, partial_rx) = std::sync::mpsc::channel();
        let (watch, finished) = (progress.clone(), finished.clone());
        let _ = solidcraft_engine::kernel::kernel_thread("file-load-picture").spawn(move || {
            let stop = || finished.load(Ordering::Relaxed) || watch.is_cancelled();
            while !stop() {
                std::thread::sleep(std::time::Duration::from_millis(250));
                let Some(partial) = watch.take_partial() else { continue };
                let began = std::time::Instant::now();
                let picture = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| partial_picture(&partial.world, &stop))).ok().flatten();
                if solidcraft_engine::geom::env::var_os("PROFILE_OPEN").is_some() {
                    solidcraft_engine::note!(
                        "SolidCraft partial picture: features={} bodies={} drawn={} ms={:.1}",
                        partial.features,
                        partial.world.bodies.len(),
                        picture.is_some(),
                        began.elapsed().as_secs_f64() * 1000.0
                    );
                }
                if let Some(picture) = picture.filter(|_| !stop()) {
                    let _ = partial_tx.send((picture, partial.features));
                }
            }
        });
        partial_rx
    });
    let worker_finished = finished;
    // A person's own Open shows a design whose model another build computed at once, while it is
    // rebuilt; a program's open is answered with the rebuilt design only.
    let (stale_tx, stale_rx) = std::sync::mpsc::channel();
    let shows_stale = shows_stale(app, &request, command);
    #[cfg(test)]
    let worker_gate = app.file_load.worker_gate.take();
    #[cfg(test)]
    let delivery_gate = app.file_load.delivery_gate.take();
    // A plugin's failure is worded on the worker, in the window's language.
    let language = app.preferences.language.clone();
    let spawned = solidcraft_engine::kernel::kernel_thread("file-load").spawn(move || {
        let _language = solidcraft_ui_text::scope(&language);
        #[cfg(test)]
        if let Some((started, release)) = worker_gate {
            let _ = started.send(std::thread::current().id());
            if release.recv_timeout(std::time::Duration::from_secs(60)).is_err() {
                worker_finished.store(true, Ordering::Relaxed);
                let _ = tx.send(Err("test file worker was not released".into()));
                return;
            }
        }
        let preview_began = std::time::Instant::now();
        if command == "doc.open" {
            let progress = worker_progress.clone();
            scratch.open_preview = Some(Box::new(move |preview| {
                if !progress.is_cancelled() {
                    // Render on the file worker, never the window thread.
                    let picture = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| saved_picture(preview))).ok().flatten();
                    if let Some(picture) = picture.filter(|_| !progress.is_cancelled()) {
                        let _ = preview_tx.send(picture);
                        if solidcraft_engine::geom::env::var_os("PROFILE_OPEN").is_some() {
                            solidcraft_engine::note!("SolidCraft saved preview: ready_ms={:.3}", preview_began.elapsed().as_secs_f64() * 1000.0);
                        }
                    }
                }
            }));
            if shows_stale {
                let progress = worker_progress.clone();
                scratch.open_stale = Some(Box::new(move |session| {
                    if !progress.is_cancelled() {
                        let _ = stale_tx.send(session);
                    }
                }));
            }
        }
        // Servers allowed once hold for this request only, on this worker thread.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            solidcraft_engine::io::vfs::allowing_hosts(&allowed_hosts(host_sources), || {
                if let Some(batch) = sheet_batch {
                    compute_sheet_batch(scratch, &batch, scope, &worker_progress)
                } else {
                    compute(scratch, command, &params, scope, thumbnail, export, choose_configuration, &worker_phase, &worker_progress)
                }
            })
        }))
        .unwrap_or_else(|_| Err("the file operation failed; the current design is unchanged".into()));
        worker_finished.store(true, Ordering::Relaxed);
        #[cfg(test)]
        if let Some(gate) = &delivery_gate {
            let _ = gate.computed.send(result.is_ok());
            let _ = gate.release.recv_timeout(std::time::Duration::from_secs(60));
        }
        let _ = tx.send(result);
        #[cfg(test)]
        if let Some(gate) = delivery_gate {
            let _ = gate.delivered.send(());
        }
    });
    match spawned {
        Ok(_) => {
            app.file_load.running = Some(Running {
                request,
                base,
                base_revision,
                before,
                rx,
                phase,
                progress,
                preview_rx: Some(preview_rx),
                preview: None,
                partial_rx,
                built: None,
                provisional: Provisional { rx: shows_stale.then_some(stale_rx), tab: None },
                staged: None,
                ready: None,
                sketch: app.session.active_sketch,
                waiting_since: None,
            })
        }
        Err(e) => {
            let e = format!("could not start file operation: {e}");
            crate::operations::ended(app, &format!("file:{}", request.serial), Outcome::Failed(e.clone()));
            request.answer(Err(e.clone()));
            app.set_status(e, true);
        }
    }
}

/// Answer the queued requests whose design's tab was closed: each has nowhere to land, and it
/// would wait for a tab number that never matches again and hold the queue.
fn answer_orphaned(app: &mut SolveApp) {
    let mut at = 0;
    while at < app.file_load.queued.len() {
        let orphan = !app.file_load.queued[at].opens_own_tab() && app.file_load.queued[at].tab.is_some_and(|tab| !app.docs.tab_open(tab));
        if orphan {
            if let Some(request) = app.file_load.queued.remove(at) {
                orphaned_request(app, request);
            }
        } else {
            at += 1;
        }
    }
}

/// Start the next queued STEP file as a [`Staged`] import (see [`step_staged`]).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn start_staged(app: &mut SolveApp) {
    if app.file_load.running.is_some() || app.file_picker_busy() {
        return;
    }
    app.file_load.cancel_import_question();
    answer_orphaned(app);
    // The first that can start: one for a design in a tab not shown waits for it.
    let shown = app.docs.active_tab();
    let Some(next) = app.file_load.queued.iter().position(|r| r.opens_own_tab() || r.tab.is_none_or(|tab| tab == shown)) else { return };
    let Some(request) = app.file_load.queued.remove(next) else { return };
    if crate::control::chat_turn_cancelled(request.chat_turn.as_deref()) {
        request.answer(Err("the agent chat turn ended".into()));
        update_running_summary(&app.file_load);
        return;
    }
    if request.request_cancelled() {
        crate::operations::ended(app, &format!("file:{}", request.serial), Outcome::Cancelled);
        request.answer(Err("file operation cancelled".into()));
        update_running_summary(&app.file_load);
        return;
    }
    let insert = request.insert();
    let before = if insert { crate::open_meshing::session_world(&app.session).bodies.iter().map(|b| b.name.clone()).collect() } else { Vec::new() };
    let mut session = if insert { app.session.scratch() } else { Session::default() };
    session.set_command_check(app.session.command_check());
    session.set_validation(app.preferences.validation);
    crate::print_face_ui::sync(&mut session, &app.preferences);
    if insert {
        session.selection = app.session.selection.clone();
    }
    let (command, params) = request.command();
    let (tx, rx) = std::sync::mpsc::channel();
    let (stale_tx, stale_rx) = std::sync::mpsc::channel();
    let shows_stale = shows_stale(app, &request, command);
    let progress = Arc::new(Progress::default());
    attach_ticket_stop(&request, &progress);
    #[cfg(test)]
    if let Some(i) = app.file_load.hold_at.take() {
        progress.hold_at(i);
    }
    app.file_load.running = Some(Running {
        base: app.session.doc.clone(),
        base_revision: app.session.revision,
        before,
        rx,
        phase: Arc::new(AtomicU8::new(0)),
        progress,
        preview_rx: None,
        preview: None,
        partial_rx: None,
        built: None,
        provisional: Provisional { rx: shows_stale.then_some(stale_rx), tab: None },
        staged: Some(Staged {
            tx,
            session: Some(session),
            command,
            params,
            reading: None,
            opening: None,
            stale_tx: shows_stale.then_some(stale_tx),
            read_for: None,
            held: None,
            ran: None,
            warmed: 0,
            browser: None,
            triangles: 0,
            shown: false,
        }),
        ready: None,
        sketch: app.session.active_sketch,
        waiting_since: None,
        request,
    });
}

/// One frame of a staged STEP import: parse the file, or convert solids for a frame's worth of
/// time, or, once every solid is in, run the command (which finds the file read) and hand its
/// result to [`tick`] as a worker would. A file cadmpeg reads runs its command in one frame
/// ([`cadmpeg_reads`]).
fn step_staged(running: &mut Running) {
    let Some(staged) = running.staged.as_mut() else { return };
    let progress = running.progress.clone();
    let scope = running.request.scope.clone();
    let path = running.request.path.clone();
    let archive_staging = running.request.archive_staging.clone();
    let send = |staged: &mut Staged, job: Job| {
        let job = job.map(|mut made| {
            if archive_staging.is_some() {
                made.session.archive_staging = archive_staging.clone();
                made.session.path = None;
            }
            made
        });
        let _ = staged.tx.send(job);
        staged.session = None;
        staged.reading = None;
        staged.opening = None;
        staged.held = None;
    };
    if staged.session.is_none() {
        return;
    }
    if progress.is_cancelled() {
        send(staged, Err("file operation cancelled".into()));
        return;
    }
    if !staged.shown {
        staged.shown = true;
        return;
    }
    let began = web_time::Instant::now();
    let in_budget = || began.elapsed().as_secs_f64() * 1000.0 < STAGED_FRAME_MS;
    if staged.ran.is_some() {
        if staged.browser.as_ref().is_some_and(|p| !p.finished) {
            return;
        }
        let Some(session) = staged.session.as_ref() else { return };
        let world = crate::open_meshing::session_world(session);
        while staged.warmed < world.bodies.len() && in_budget() {
            if let Some(body) = world.bodies.get(staged.warmed) {
                // A rigid placement has the same triangle count as its source. Warm the
                // mesh the renderer shares without allocating transformed vertices per copy.
                staged.triangles = staged.triangles.saturating_add(body.mesh_in_place().0.triangle_count());
            }
            staged.warmed += 1;
        }
        if staged.warmed < world.bodies.len() {
            if let Some(progress) = &mut staged.browser {
                progress.done = progress.done.max(staged.warmed);
                progress.cached = false;
            }
            return;
        }
        let (Some(session), Some(result)) = (staged.session.take(), staged.ran.take()) else { return };
        let thumbnail = staged.command == "doc.open" && staged.triangles <= STAGED_THUMBNAIL_TRIANGLES;
        send(staged, Ok(Made { session, result, thumbnail, configurations: None }));
        return;
    }
    if staged.command == "doc.open" && solidcraft_engine::io::is_design_path(&path) {
        match step_opening(staged, &progress, scope, &in_budget) {
            None => {}
            Some(Ok(result)) => {
                // Next frames: the meshes ("Preparing the view").
                running.phase.store(1, Ordering::Relaxed);
                staged.ran = Some(result);
            }
            Some(Err(e)) => send(staged, Err(e.into())),
        }
        return;
    }
    if cadmpeg_reads(&running.request) {
        let Some(mut session) = staged.session.take() else { return };
        let (command, params) = (staged.command, staged.params.clone());
        let result = solidcraft_engine::io::vfs::scoped(scope, || {
            solidcraft_engine::doc::progress::watch(progress.clone(), || session.execute(command, &params))
        });
        match result {
            _ if progress.is_cancelled() => send(staged, Err("file operation cancelled".into())),
            Ok(result) => {
                // Next frames: the meshes ("Preparing the view").
                running.phase.store(1, Ordering::Relaxed);
                staged.session = Some(session);
                staged.ran = Some(result);
            }
            Err(e) => send(staged, Err(e.to_string().into())),
        }
        return;
    }
    // The body the command selects (`body_index`), read and held as the command will read it. A
    // call the command refuses reads the whole file; the command then says why.
    let body_index = match staged.command {
        "doc.open" | "file.insert_step" => solidcraft_engine::cmd::staged_step_body_index(&staged.params, staged.command).ok().flatten(),
        _ => None,
    };
    let Some(reading) = staged.reading.as_mut() else {
        // Parse and walk the file. The reading keeps the watch: its steps report progress and
        // stop on Cancel.
        let read = solidcraft_engine::io::vfs::scoped(scope, || {
            let bytes = solidcraft_engine::io::limits::read(&path, solidcraft_engine::io::limits::Kind::Step).map_err(|e| format!("{path}: {e}"))?;
            // The same text the import command makes of the bytes, so it finds this reading.
            let bytes = solidcraft_engine::io::step_package::step_file(&bytes).map_err(|e| format!("{path}: {e}"))?;
            let text = solidcraft_engine::io::step_text(&bytes);
            solidcraft_engine::doc::progress::watch(progress.clone(), || solidcraft_engine::kernel::StepReading::new_selection(&text, body_index))
                .map_err(|e| format!("{path}: {e}"))
        });
        match read {
            Ok(reading) => staged.reading = Some(reading),
            Err(e) => send(staged, Err(e.into())),
        }
        return;
    };
    while in_budget() {
        if !reading.step() {
            break;
        }
    }
    let (done, total) = reading.progress();
    if done < total && !progress.is_cancelled() {
        return;
    }
    let Some(reading) = staged.reading.take() else { return };
    // Held until the command has read the file from the cache.
    let import = reading.finish_shared();
    let import = match import {
        _ if progress.is_cancelled() => Err("file operation cancelled".to_string()),
        Ok(import) => Ok(import),
        Err(e) => Err(format!("{path}: {e}")),
    };
    let (Some(mut session), Ok(import)) = (staged.session.take(), import.clone()) else {
        send(staged, Err(import.err().unwrap_or_else(|| "file operation cancelled".into()).into()));
        return;
    };
    let (command, params) = (staged.command, staged.params.clone());
    let result = solidcraft_engine::io::vfs::scoped(running.request.scope.clone(), || {
        solidcraft_engine::doc::progress::watch(progress.clone(), || session.execute(command, &params))
    });
    drop(import);
    match result {
        Ok(result) => {
            // Next frames: the meshes ("Preparing the view").
            running.phase.store(1, Ordering::Relaxed);
            staged.session = Some(session);
            staged.ran = Some(result);
        }
        Err(e) => send(staged, Err(e.to_string().into())),
    }
}

/// A frame of a design opened in stages (#10198): read the file, then evaluate its features
/// for a frame's worth of time, reading the STEP file a feature imports a piece per frame first,
/// as a staged STEP import does. Once every feature is in, the design takes the scratch
/// session's place as `doc.open` would leave it, and its answer is returned; `None` until then.
fn step_opening(
    staged: &mut Staged,
    progress: &Arc<Progress>,
    scope: Option<solidcraft_engine::io::vfs::PathScope>,
    in_budget: &dyn Fn() -> bool,
) -> Option<Result<Value, String>> {
    use solidcraft_engine::doc::progress::watch;
    use solidcraft_engine::io::vfs::scoped;
    let session = staged.session.as_mut()?;
    let Some(opening) = staged.opening.as_mut() else {
        let params = staged.params.clone();
        let validation = session.validation();
        match scoped(scope.clone(), || watch(progress.clone(), || solidcraft_engine::OpenSteps::start(&params, validation))) {
            Ok(Some(mut opening)) => {
                // Shown while it is evaluated here, a few features a frame ([`show_provisional`]).
                if let (Some(provisional), Some(tx)) = (opening.take_provisional(), staged.stale_tx.take()) {
                    let _ = tx.send(provisional);
                }
                staged.opening = Some(opening);
            }
            // Options only `doc.open` takes: it opens the file at once.
            Ok(None) => {
                return Some(scoped(scope, || watch(progress.clone(), || session.execute(staged.command, &params))).map_err(|e| e.to_string()));
            }
            Err(e) => return Some(Err(e.to_string())),
        }
        return None;
    };
    while in_budget() {
        if progress.is_cancelled() {
            return Some(Err("file operation cancelled".into()));
        }
        if let Some(reading) = staged.reading.as_mut() {
            if !reading.step() {
                // A file that cannot be read fails in its feature, which says why.
                staged.held = staged.reading.take().and_then(|r| r.finish_shared().ok());
            }
            continue;
        }
        let next = opening.progress().0;
        if staged.read_for != Some(next)
            && let Some((text, body_index)) = opening.next_import_selection()
        {
            staged.read_for = Some(next);
            staged.reading = watch(progress.clone(), || solidcraft_engine::kernel::StepReading::new_selection(&text, body_index)).ok();
            continue;
        }
        let more = scoped(scope.clone(), || watch(progress.clone(), || opening.step()));
        staged.held = None;
        if !more {
            let opening = staged.opening.take()?;
            return Some(scoped(scope, || watch(progress.clone(), || opening.finish(session))).map_err(|e| e.to_string()));
        }
    }
    None
}

/// A small picture of the bodies built so far (their display meshes, made here and kept for
/// the finished model), or `None` when there is nothing to show yet, too much to draw, or the
/// load ended meanwhile (`stop`).
#[cfg(not(target_arch = "wasm32"))]
fn partial_picture(world: &solidcraft_engine::doc::ModelState, stop: &dyn Fn() -> bool) -> Option<crate::ui_kit::PreviewImage> {
    use solidcraft_viewport::{Rgb, SceneMesh};
    let mut meshes = Vec::new();
    let mut triangles = 0usize;
    for body in &world.bodies {
        if stop() {
            return None;
        }
        let mesh = body.mesh();
        triangles += mesh.triangles.len();
        if triangles > 4_000_000 {
            return None;
        }
        meshes.push(SceneMesh::solid(mesh, Rgb(176, 186, 199)));
    }
    preview_image(meshes, |scene, camera| !stop() && preview_work_fits(scene, camera))
}

#[cfg(not(target_arch = "wasm32"))]
fn saved_picture(preview: solidcraft_engine::io::DesignPreview) -> Option<crate::ui_kit::PreviewImage> {
    use cad_values::Vec3;
    use solidcraft_engine::geom::Mesh;
    use solidcraft_viewport::{Rgb, SceneMesh};
    let mut meshes = Vec::new();
    for cached in preview.meshes {
        let mut mesh = Mesh {
            positions: cached.positions.as_chunks::<3>().0.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect(),
            triangles: cached.triangles.as_chunks::<3>().0.to_vec(),
            ..Default::default()
        };
        mesh.normals.resize(mesh.positions.len(), Vec3::ZERO);
        for triangle in &mesh.triangles {
            let a = *mesh.positions.get(*triangle.first()? as usize)?;
            let b = *mesh.positions.get(*triangle.get(1)? as usize)?;
            let c = *mesh.positions.get(*triangle.get(2)? as usize)?;
            let normal = (b - a).cross(c - a).normalized().unwrap_or(Vec3::Z);
            for index in triangle {
                if let Some(n) = mesh.normals.get_mut(*index as usize) {
                    *n += normal;
                }
            }
        }
        for normal in &mut mesh.normals {
            *normal = normal.normalized().unwrap_or(Vec3::Z);
        }
        let [r, g, b] = cached.color.unwrap_or([0.69, 0.73, 0.78]).map(|c| (c * 255.0).round() as u8);
        meshes.push(SceneMesh::solid(Arc::new(mesh), Rgb(r, g, b)));
    }
    preview_image(meshes, preview_work_fits)
}

/// The loading preview's picture, drawn as every file preview is
/// ([`solidcraft_engine::thumbnail`]).
#[cfg(not(target_arch = "wasm32"))]
fn preview_image(
    meshes: Vec<solidcraft_viewport::SceneMesh>,
    fits: impl FnOnce(&solidcraft_viewport::Scene, &solidcraft_viewport::Camera) -> bool,
) -> Option<crate::ui_kit::PreviewImage> {
    solidcraft_engine::thumbnail::render_meshes(meshes, fits).map(|picture| crate::home::preview_image(&picture))
}

/// Bound drawing work as well as file size: repeated full-screen triangles (a hostile file) must
/// not monopolize the file worker or a software GPU. Counts each triangle's pixel box at twice the
/// picture's size.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn preview_work_fits(scene: &solidcraft_viewport::Scene, camera: &solidcraft_viewport::Camera) -> bool {
    let mut pixels = 0.0;
    let projection = camera.view_proj(640.0 / 400.0, scene.radius.max(1.0));
    for body in &scene.meshes {
        let points: Vec<_> = body
            .mesh
            .positions
            .iter()
            .map(|p| {
                let q = projection.apply(*p);
                (q[3] > 1e-9).then(|| ((q[0] / q[3] + 1.0) * 320.0, (1.0 - q[1] / q[3]) * 200.0, q[2] / q[3]))
            })
            .collect();
        for triangle in &body.mesh.triangles {
            let mut lo = [f64::INFINITY; 2];
            let mut hi = [f64::NEG_INFINITY; 2];
            let mut visible = true;
            for index in triangle {
                if let Some(Some((x, y, _))) = points.get(*index as usize) {
                    lo = [lo[0].min(*x), lo[1].min(*y)];
                    hi = [hi[0].max(*x), hi[1].max(*y)];
                } else {
                    visible = false;
                    break;
                }
            }
            if visible {
                let width = (hi[0].ceil().min(639.0) - lo[0].floor().max(0.0) + 1.0).max(0.0);
                let height = (hi[1].ceil().min(399.0) - lo[1].floor().max(0.0) + 1.0).max(0.0);
                pixels += width * height;
                if !pixels.is_finite() || pixels > 16_000_000.0 {
                    return false;
                }
            }
        }
    }
    true
}

#[cfg(not(target_arch = "wasm32"))]
fn compute(
    mut session: Session,
    command: &str,
    params: &Value,
    scope: Option<solidcraft_engine::io::vfs::PathScope>,
    thumbnail: bool,
    export: bool,
    choose_configuration: bool,
    phase: &AtomicU8,
    progress: &Arc<Progress>,
) -> Job {
    if progress.is_cancelled() {
        return Err("file operation cancelled".into());
    }
    if choose_configuration {
        let path = params.get("path").and_then(Value::as_str).unwrap_or_default();
        let rows = solidcraft_engine::io::vfs::scoped(scope.clone(), || crate::insert_design_options::read(path, session.path.as_deref()))?;
        if progress.is_cancelled() {
            return Err("file operation cancelled".into());
        }
        if !rows.rows.is_empty() {
            return Ok(Made { session, result: Value::Null, thumbnail: false, configurations: Some(rows) });
        }
        if command == "component.relink" {
            return Err(solidcraft_ui_text::tr("insert_design.no_saved_configurations").to_string().into());
        }
        // There is no choice to make. The ordinary insert now owns the progress display.
        phase.store(0, Ordering::Relaxed);
    }
    let result = session.run_copy_command(command, params, |session| compute_file(session, command, params, scope, export, phase, progress))?;
    Ok(Made { session: session.finish_background_work(), result, thumbnail: thumbnail && !export, configurations: None })
}

#[cfg(not(target_arch = "wasm32"))]
fn compute_file(
    session: &mut Session,
    command: &str,
    params: &Value,
    scope: Option<solidcraft_engine::io::vfs::PathScope>,
    export: bool,
    phase: &AtomicU8,
    progress: &Arc<Progress>,
) -> Result<Value, LoadFailure> {
    let profile = solidcraft_engine::geom::env::var_os("PROFILE_OPEN").is_some();
    let began = std::time::Instant::now();
    session.plugin_state.defer_user_settings();
    // The timeline's rebuild reports each feature and stops at the next one after Cancel. An
    // agent's scope is per thread, so it is set again here.
    let result =
        solidcraft_engine::io::vfs::scoped(scope, || solidcraft_engine::doc::progress::watch(progress.clone(), || session.execute(command, params)))
            .map_err(LoadFailure::from)?;
    if export {
        // A successful export has already published its complete file. A Cancel arriving
        // after that commit must not turn a completed save into a misleading cancellation.
        return Ok(result);
    }
    if progress.is_cancelled() {
        return Err("file operation cancelled".into());
    }
    let geometry_ms = began.elapsed().as_secs_f64() * 1000.0;
    let view_began = std::time::Instant::now();
    phase.store(1, Ordering::Relaxed);
    let world = crate::open_meshing::session_world(session);
    let placement_ms = view_began.elapsed().as_secs_f64() * 1000.0;
    // The display meshes are made once the design is in the window, which shows its bodies as
    // they come ([`crate::open_meshing`]): framing, picking and drawing never mesh on the UI.
    // Its outlines frame it in the window until it is meshed: measured here, not there.
    solidcraft_engine::kernel::for_each_on_threads(world.bodies.as_slice(), 16, |b| {
        let _ = b.outline_bounds();
    });
    drop(world);
    let tessellation_ms = 0.0;
    phase.store(2, Ordering::Relaxed);
    let view_ms = view_began.elapsed().as_secs_f64() * 1000.0;
    if profile {
        solidcraft_engine::note!(
            "SolidCraft open phases: geometry_ms={geometry_ms:.3} placement_ms={placement_ms:.3} tessellation_ms={tessellation_ms:.3} display_warmup_ms={view_ms:.3} total_ms={:.3}",
            began.elapsed().as_secs_f64() * 1000.0
        );
    }
    Ok(result)
}

/// Each sheet uses the existing command on one snapshot. Cancel and errors stop the series.
#[cfg(not(target_arch = "wasm32"))]
fn compute_sheet_batch(
    mut session: Session,
    batch: &SheetBatch,
    scope: Option<solidcraft_engine::io::vfs::PathScope>,
    progress: &Arc<Progress>,
) -> Job {
    use solidcraft_engine::{doc::progress, io::vfs};

    let total = batch.files.len().to_string();
    let cancelled = |done: usize| tr!("drawing_export.batch_cancelled", done = &done.to_string(), total = &total);
    let failed = |done: usize, path: &str, reason: &str| {
        tr!("drawing_export.batch_failed", done = &done.to_string(), total = &total, path = path, reason = reason)
    };
    session.plugin_state.defer_user_settings();
    let mut exports = Vec::new();
    let completed = vfs::scoped(scope, || {
        progress::watch(progress.clone(), || -> Result<(), LoadFailure> {
            if progress.is_cancelled() {
                return Err(cancelled(0).into());
            }
            if !session.drawing("drawing.export").is_ok_and(|drawing| {
                drawing.id == batch.drawing && batch.files.iter().all(|(id, _)| drawing.sheets.iter().any(|sheet| sheet.id == *id))
            }) {
                return Err(tr!("drawing_export.batch_changed").into());
            }
            // A conflict we can see up front should leave the whole destination alone. The
            // writer still refuses an existing name at publication, including a late collision.
            for (_, path) in &batch.files {
                if progress.is_cancelled() {
                    return Err(cancelled(0).into());
                }
                if let Err(error) = vfs::check(path) {
                    return Err(failed(0, path, &error.to_string()).into());
                }
                match std::fs::symlink_metadata(path) {
                    Ok(_) => {
                        return Err(failed(0, path, tr!("drawing_export.batch_exists")).into());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(failed(0, path, &error.to_string()).into()),
                }
            }
            for (done, (sheet, path)) in batch.files.iter().enumerate() {
                if progress.is_cancelled() {
                    return Err(cancelled(done).into());
                }
                progress::item(Some((path, done, batch.files.len())));
                let mut params =
                    json!({"format": batch.format, "sheet": solidcraft_engine::doc::ids::encode(*sheet), "path": path, "new_file": true});
                if let Some(stamp) = batch.stamp {
                    params["stamp"] = json!(stamp);
                }
                for (key, value) in &batch.lines {
                    params[key.as_str()] = value.clone();
                }
                match session.execute("drawing.export", &params) {
                    Ok(reply) => exports.push(reply),
                    Err(error) => {
                        let message = if progress.is_cancelled() { cancelled(done) } else { failed(done, path, &error.to_string()) };
                        return Err(message.into());
                    }
                }
            }
            progress::item(None);
            Ok(())
        })
    });
    let outside_sheet: Vec<Value> = exports.iter().filter_map(|reply| reply["outside_sheet"].as_array()).flatten().cloned().collect();
    // Keep each actual command reply, in commit order. Unselected or uncommitted sheets
    // contribute neither a reply nor a finding. A late Cancel after the final commit stays success.
    let result = json!({"exports": exports, "outside_sheet": outside_sheet});
    if let Err(mut failure) = completed {
        failure.partial_result = Some(result);
        return Err(failure);
    }
    Ok(Made { session, result, thumbnail: false, configurations: None })
}

/// A sheet export's line on the card: the PNG's rows drawn so far, once its band loop reports them.
fn sheet_progress_text(work: Option<(&str, usize, usize)>) -> String {
    let label = solidcraft_ui_text::tr_label("drawing_export.progress.rows");
    match work {
        Some(("sheet_png", done, total)) => format!("{label}: {done}/{total}"),
        _ => label.to_string(),
    }
}

pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(tab) = app.file_load.cancelled_preview.take() {
        close_provisional(app, Some(tab));
    }
    if app.file_load.running.as_ref().is_some_and(|r| browser_progress(r).is_some() && r.provisional.tab.is_some_and(|tab| !app.docs.tab_open(tab))) {
        app.file_load.cancel_running();
    }
    // Stop must release the waiting slot even if the worker has not reached its next check.
    let chat_cancelled = app.file_load.running.as_ref().is_some_and(|r| crate::control::chat_turn_cancelled(r.request.chat_turn.as_deref()));
    if chat_cancelled && let Some(running) = &app.file_load.running {
        running.progress.cancel();
    }
    // As with FileLoad::cancel, a publishing export retains its worker until it reports back.
    if chat_cancelled
        && app.file_load.running.as_ref().is_some_and(|r| !r.request.kind.exports())
        && let Some(running) = app.file_load.running.take()
    {
        running.request.answer(Err("the agent chat turn ended".into()));
    }
    cancel_ticket_cancelled(app);
    if let Some(running) = &mut app.file_load.running {
        step_staged(running);
    }
    if let Some(running) = &mut app.file_load.running {
        if !running.cancelled() && running.matches(&app.session) {
            if let Some(image) = running.preview_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
                running.preview = Some(crate::ui_kit::PreviewTextures::load(ctx, "opening-preview", image));
                running.built = None;
            }
            // The model as far as it is built, unless the file's saved picture (all of it) is up.
            if let Some((image, built)) = running.partial_rx.as_ref().and_then(|rx| rx.try_iter().last())
                && (running.preview.is_none() || running.built.is_some())
            {
                running.preview = Some(crate::ui_kit::PreviewTextures::load(ctx, "opening-preview", image));
                running.built = Some(built);
            }
        } else {
            running.preview = None;
        }
    }
    preview_meshes(app);
    show_provisional(app);
    if let Some(r) = app.file_load.running.as_mut()
        && r.ready.is_none()
    {
        r.ready = match r.rx.try_recv() {
            Ok(mut job) => {
                // Establish the loaded baseline on the incoming session, before either
                // tab can release commands queued during its provisional preview.
                if let Ok(made) = &mut job
                    && let Some(name) = r.request.linked_name.take()
                {
                    adopt_linked_design(&mut made.session, name);
                }
                Some(job)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("the file operation stopped; the current design is unchanged".into())),
        };
    }
    // A ready result that cannot land yet (its design's tab is not shown, or the person is busy)
    // leaves `running` for `waiting`: it stops holding the worker, so the next request starts
    // while it waits, and it lands the moment it can.
    if let Some(r) = app.file_load.running.as_ref()
        && r.ready.is_some()
    {
        let land = landing(app, r);
        app.file_load.cancel_import_question();
        match land {
            Land::Wait => {
                if let Some(mut running) = app.file_load.running.take() {
                    running.waiting_since = Some(web_time::Instant::now());
                    app.file_load.waiting.push(running);
                }
            }
            Land::Now => {
                if let Some(running) = app.file_load.running.take() {
                    land_now(app, running);
                }
            }
            Land::Again => {
                if let Some(running) = app.file_load.running.take() {
                    again(app, running);
                }
            }
            Land::Behind => {
                if let Some(running) = app.file_load.running.take() {
                    behind(app, running);
                }
            }
            Land::Gone => {
                if let Some(running) = app.file_load.running.take() {
                    gone(app, running);
                }
            }
        }
    }
    let waiting_timeout = app.file_load.waiting_timeout();
    // Land each waiting result that can go now, oldest first.
    let mut at = 0;
    while at < app.file_load.waiting.len() {
        let land = landing(app, &app.file_load.waiting[at]);
        if land == Land::Wait {
            let timed_out = app.file_load.waiting[at].request.reply.is_some()
                && app.file_load.waiting[at].waiting_since.get_or_insert_with(web_time::Instant::now).elapsed() >= waiting_timeout;
            if timed_out {
                let running = app.file_load.waiting.remove(at);
                let reason = wait_reason(app, &running);
                timed_out_waiting(app, running, reason);
                continue;
            }
            at += 1;
            continue;
        }
        let running = app.file_load.waiting.remove(at);
        match land {
            Land::Now => land_now(app, running),
            Land::Again => again(app, running),
            Land::Behind => behind(app, running),
            Land::Gone => gone(app, running),
            Land::Wait => {}
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    start(app);
    #[cfg(target_arch = "wasm32")]
    start_staged(app);
    update_running_summary(&app.file_load);
    run_after_rebuild(app);
    if app.file_load.busy() || !app.file_load.waiting.is_empty() || !app.rebuild_queue.is_empty() {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
}

/// Most commands that wait for one tab's rebuild: past this, one is refused as before.
const MAX_WAITING_FOR_REBUILD: usize = 1000;

/// Keep the command `id` asked for in the active tab, which shows its saved model while this
/// build rebuilds the design ([`Session::provisional`]): it runs once the rebuilt design is in
/// ([`run_after_rebuild`]), after those asked for before it.
pub(crate) fn wait_for_rebuild(app: &mut SolveApp, id: &str, params: Value) -> Result<Value, String> {
    let tab = app.docs.current_tab();
    if app.rebuild_queue.iter().filter(|(t, _, _)| *t == tab).count() >= MAX_WAITING_FOR_REBUILD {
        return Err(solidcraft_engine::PROVISIONAL_REFUSAL.to_string());
    }
    app.rebuild_queue.push((tab, id.to_string(), params));
    let name = app.session.doc.name.clone();
    app.set_localized_status(tr!("file_load.waits_for_rebuild", name = &name), false);
    Ok(json!({"waiting_for_rebuild": true}))
}

/// Whether `result` is the answer of [`wait_for_rebuild`]: the command has not run yet.
pub(crate) fn waits_for_rebuild(result: &Value) -> bool {
    result.get("waiting_for_rebuild").and_then(Value::as_bool) == Some(true)
}

/// A command that writes a file for the person, and says where it went once it has.
fn writes_a_file(id: &str) -> bool {
    matches!(id, "file.export" | "file.export_step" | "file.package" | "file.send_to_slicer" | "sheet.export_dxf" | "sheet.export_bend_table")
}

/// What the person is told once a command that waited for the rebuild has run and written its
/// file, as when it runs at once: the same line, with the warnings and what was left out.
fn say_after_rebuild(app: &mut SolveApp, id: &str, params: &Value, result: &Value) {
    let path = params.get("path").and_then(Value::as_str).unwrap_or_default();
    match id {
        "file.export_step" => {
            let visible_only = params.get("visible_only").and_then(Value::as_bool).unwrap_or(false);
            crate::toolbar::exported(app, path, result, visible_only);
        }
        "file.export" => match params.get("format").and_then(Value::as_str) {
            Some("urdf") => crate::dialogs_urdf::report(app, path, result),
            Some("sdf") => crate::dialogs_sdf::report(app, path, result),
            _ => {
                let visible_only = params.get("visible_only").and_then(Value::as_bool).unwrap_or(false);
                crate::toolbar::exported(app, path, result, visible_only);
            }
        },
        "file.package" => crate::dialogs_package::report(app, path, result),
        "file.send_to_slicer" => crate::dialogs_save_mesh::after_send(app, params.clone(), result),
        "sheet.export_dxf" | "sheet.export_bend_table" => crate::dialogs_sheet::report_flat(app, path, result),
        _ => {}
    }
}

/// Say in Messages that a file asked for during the rebuild was not written, as its tab closed.
fn say_dropped(app: &mut SolveApp, params: &Value) {
    let language = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let path = params.get("path").and_then(Value::as_str).unwrap_or_default();
    let text = tr!(language, "file_load.export_dropped", path = &crate::display_user_path(path));
    app.set_localized_status(text, true);
}

/// Run the commands waiting for the active tab's rebuild once its rebuilt design is in, in the
/// order they were asked for; one that fails says so as any command does. Those of a tab closed
/// meanwhile are dropped.
pub(crate) fn run_after_rebuild(app: &mut SolveApp) {
    if app.rebuild_queue.is_empty() {
        return;
    }
    let closed: Vec<u64> = app.rebuild_queue.iter().map(|(tab, _, _)| *tab).filter(|tab| !app.docs.tab_open(*tab)).collect();
    let dropped: Vec<Value> =
        app.rebuild_queue.iter().filter(|(tab, id, _)| closed.contains(tab) && writes_a_file(id)).map(|(_, _, params)| params.clone()).collect();
    app.rebuild_queue.retain(|(tab, _, _)| !closed.contains(tab));
    for params in &dropped {
        say_dropped(app, params);
    }
    let tab = app.docs.current_tab();
    // (one of them waits for a weld's bead: the ones after it stay here until it is done)
    // (nor while a save is written, which would refuse them)
    if app.session.provisional || app.file_load_holds() || app.file_picker_busy() || crate::weld_wait::waiting(app) || !rebuild_pending(app) {
        return;
    }
    let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut app.rebuild_queue).into_iter().partition(|(t, _, _)| *t == tab);
    app.rebuild_queue = rest;
    let mut mine = mine.into_iter();
    while !crate::weld_wait::waiting(app)
        && let Some((_, id, params)) = mine.next()
    {
        match app.run(&id, params.clone()) {
            Ok(result) if writes_a_file(&id) && !waits_for_rebuild(&result) => say_after_rebuild(app, &id, &params, &result),
            Ok(_) => {}
            Err(e) => {
                app.set_status(crate::friendly_error(&id, &e), true);
                crate::weld_wait::failed(app);
            }
        }
    }
    app.rebuild_queue.extend(mine);
}

/// Whether commands asked for during the active design's rebuild are still to run ([`run_after_rebuild`]).
pub(crate) fn rebuild_pending(app: &SolveApp) -> bool {
    let tab = app.docs.current_tab();
    app.rebuild_queue.iter().any(|(t, _, _)| *t == tab)
}

/// A design just opened from a link is a clean copy under the link's name: its saved state is
/// the loaded state, so the tab shows no unsaved mark and the autosave (kept only while the
/// design is dirty) records nothing until the first edit (#17519).
pub(crate) fn adopt_linked_design(session: &mut solidcraft_engine::Session, name: String) {
    session.path = None;
    session.doc_mut().name = name;
    session.mark_saved();
}

/// A linked open is answered only when complete. Until then its preview
/// shares the evaluated world's immutable cells and accepts camera changes.
fn preview_meshes(app: &mut SolveApp) {
    let Some(r) = app.file_load.running.as_ref() else { return };
    if app.preferences.file_operations_wait
        || r.request.linked_name.is_none()
        || r.provisional.tab.is_some()
        || r.cancelled()
        || !quiet(app, r)
        || !browser_progress(r).is_some_and(|p| p.done > 0 && !p.finished)
    {
        return;
    }
    let Some(session) = r.staged.as_ref().and_then(|s| s.session.as_ref()) else { return };
    let mut preview = session.scratch_as_shown();
    preview.provisional = true;
    preview.read_only = true;
    adopt_preview(app, preview);
}

pub(crate) fn browser_preview(app: &SolveApp) -> bool {
    app.session.provisional
        && app.file_load.running.as_ref().is_some_and(|r| r.provisional.tab == Some(app.docs.current_tab()) && browser_progress(r).is_some())
}

/// The design as the file's model cache from another build has it, shown the moment the file is
/// read, while the open rebuilds it ([`Session::provisional`]): what is asked of it meanwhile
/// runs once the rebuilt design takes its tab ([`land_now`], [`run_after_rebuild`]). Only when it
/// can land now, as the open would.
fn show_provisional(app: &mut SolveApp) {
    let Some(r) = app.file_load.running.as_mut() else { return };
    let Some(session) = r.provisional.rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
    r.provisional.rx = None;
    let Some(r) = app.file_load.running.as_ref() else { return };
    if r.cancelled() || r.ready.is_some() || app.preferences.file_operations_wait || !quiet(app, r) || !session.provisional {
        return;
    }
    adopt_preview(app, session);
}

fn adopt_preview(app: &mut SolveApp, session: Session) {
    let Some(r) = app.file_load.running.as_ref() else { return };
    let progressive = browser_progress(r).is_some();
    let name = solidcraft_ui_text::Locale::for_language(&app.preferences.language).design_name(&session.doc.name);
    // The rebuilt design takes this one's place and keeps its folders (`replace_provisional`).
    let scope = r.request.link_scope();
    app.open_meshing_next = true;
    app.docs.opening_scope = scope;
    let shown = crate::documents::adopt(app, session);
    app.docs.opening_scope = None;
    if !shown {
        app.open_meshing_next = false;
        return;
    }
    app.home.open = false;
    let tab = app.docs.active_tab();
    if let Some(r) = app.file_load.running.as_mut() {
        r.provisional.tab = Some(tab);
    }
    crate::open_meshing::start(app, None);
    // Shown at its own Home view, as the rebuilt design that keeps this camera would be (#28968).
    crate::documents::show_opened_home(app);
    // The progressive open already has a live progress card.
    if !progressive {
        app.set_localized_status(tr!("file_load.provisional_waits", name = &name), false);
    }
}

/// Close the tab `tab` while it still shows a provisional design: its open did not finish.
fn close_provisional(app: &mut SolveApp, tab: Option<u64>) {
    let Some(tab) = tab else { return };
    let index = if app.docs.current_tab() == tab { app.session.provisional.then_some(app.docs.active) } else { app.docs.provisional_behind(tab) };
    if let Some(index) = index {
        crate::documents::close(app, index, true);
    }
}

/// Whether `request` (running `command`) shows a design whose model cache another build computed
/// while it rebuilds it: a person's own Open. A program's open is answered with the rebuilt design
/// only, and "Wait for files to open" waits for it.
fn shows_stale(app: &SolveApp, request: &Request, command: &str) -> bool {
    command == "doc.open"
        && request.kind == Kind::Open
        && request.reply.is_none()
        && request.chat_turn.is_none()
        && !app.preferences.file_operations_wait
        && !app.edit_in_place.pending_configuration_for(&request.path)
}

/// The tab showing the provisional design `r` opened, while it is still open.
fn provisional_tab(app: &SolveApp, r: &Running) -> Option<u64> {
    r.provisional.tab.filter(|tab| app.docs.tab_open(*tab))
}

/// The app's shared message card, with plugin-controlled content rendered as plain text.
pub(crate) fn show_refusal(app: &mut SolveApp, ctx: &egui::Context) {
    show_import_question(app, ctx);

    let Some(refusal) = app.file_load.refusals.front().cloned() else { return };
    let title = if matches!(refusal.error, solidcraft_engine::plugin::HostError::Unsupported { .. }) {
        tr!(app, "plugin_import.refused_title")
    } else {
        tr!(app, "plugin_import.failed_title")
    };
    let reason = refusal.reason();
    let (closed, action) = crate::ui_kit::Confirm::new(egui::Id::unique("sc_import_refusal"), "status_warning", title)
        .tone(crate::ui_kit::Tone::Warning)
        .actions(tr!(app, "ui.heading_ok"), "", None)
        .show(ctx, true, |ui| {
            crate::ui_kit::text(ui, &refusal.plugin, crate::ui_kit::Text::Report("plugin", false));
            crate::ui_kit::text(ui, &reason, crate::ui_kit::Text::Report("message", false));
        });
    app.viewport.dialog_rect = crate::scenario::rect_of("dialog:window");
    if closed || action != crate::ui_kit::Action::None {
        app.file_load.refusals.pop_front();
    }
}

pub(crate) fn interactive_import_prompt(request: &Request) -> bool {
    request.kind == Kind::Open && request.reply.is_none() && request.scope.is_none() && request.chat_turn.is_none()
}

fn show_import_question(app: &mut SolveApp, ctx: &egui::Context) {
    use solidcraft_engine::plugin::import_consent::Answer;
    if app.file_load.running.is_none() {
        app.file_load.cancel_import_question();
        return;
    }
    if app.file_load.import_question.is_none() {
        app.file_load.import_question = app.file_load.import_questions.as_ref().and_then(|rx| rx.try_recv().ok());
    }
    let Some(question) = &app.file_load.import_question else { return };
    let message = solidcraft_ui_text::Locale::for_language(&app.preferences.language)
        .format("plugin_import.folder_question", &[("plugin", question.plugin.as_str()), ("folder", question.folder.as_str())]);
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_import_folder"), "status_warning", tr!(app, "plugin_import.folder_title"))
        .actions(tr!(app, "plugin_import.folder_once"), tr!(app, "plugin_import.folder_cancel"), Some(tr!(app, "plugin_import.folder_always")))
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &message, ui_kit::Text::Report("message", false));
        });
    app.viewport.dialog_rect = crate::scenario::rect_of("dialog:window");
    let answer = match action {
        ui_kit::Action::Ok => Some(Answer::Once),
        ui_kit::Action::Apply => Some(Answer::Always),
        ui_kit::Action::Cancel => Some(Answer::Cancel),
        _ if closed => Some(Answer::Cancel),
        _ => None,
    };
    if let Some(answer) = answer
        && let Some(question) = app.file_load.import_question.take()
    {
        let _ = question.reply.send(answer);
    }
}

/// What a finished file operation does now.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Land {
    /// Taken up now, as it always was.
    Now,
    /// Kept until the person is done with what they are doing, or its design's tab is shown.
    Wait,
    /// Its design changed while it ran: run again for the design as it is now.
    Again,
    /// A design opened while the person is busy: in a new tab behind the one shown.
    Behind,
    /// Its design's tab was closed (or replaced): nothing is left to land in.
    Gone,
}

/// How many times an insert runs again for a design that keeps changing before it gives up.
const MAX_TRIES: u8 = 3;

/// How long a control-channel file operation waits in `waiting` to land before timing out with
/// the blocking cause. User-initiated operations (`reply.is_none()`) keep waiting indefinitely.
const WAITING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long an interactive/control import in the window waits for SMLib's part check before
/// returning with a background-check warning (#35921).
const IMPORT_CHECK_WAIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

fn agent_background_open(app: &SolveApp, r: &Running) -> bool {
    r.request.kind == Kind::Open
        && r.request.chat_turn.is_some()
        && !app.preferences.agent_follow_opened_tabs
        && !app.edit_in_place.pending_matches(&r.request.path)
}

/// Explain why [`landing`] returned [`Land::Wait`] for `r`.
fn wait_reason(app: &SolveApp, r: &Running) -> String {
    let mut reasons = Vec::new();
    if r.ready.is_none() {
        reasons.push("worker result is not ready yet");
    }
    if app.docs.save_prompt_busy() {
        reasons.push("save/close prompt is open");
    }
    if !agent_background_open(app, r) {
        let checks_tab = provisional_tab(app, r).is_none() && !matches!(r.request.kind, Kind::Open | Kind::Recover { .. });
        if checks_tab && r.request.tab.is_some_and(|tab| tab != app.docs.current_tab()) {
            reasons.push("target design tab is not active");
        }
        if app.dialog.is_some() {
            reasons.push("modal dialog open");
        }
        if app.tool.is_some() {
            reasons.push("active tool");
        }
        if app.session.active_sketch.is_some_and(|sketch| r.sketch != Some(sketch)) {
            reasons.push("sketch open");
        }
        if app.applying.is_some() {
            reasons.push("command applying");
        }
        if app.deferred.is_some() || !app.deferred_queue.is_empty() {
            reasons.push("deferred rebuild running");
        }
        if app.delete_check.is_some() {
            reasons.push("delete check running");
        }
        if app.pending_feature_edit.is_some() {
            reasons.push("feature edit pending");
        }
        if app.saving.is_some() {
            reasons.push("save in progress");
        }
        if app.file_picker.is_some() {
            reasons.push("file picker open");
        }
        if app.control_job.is_some() {
            reasons.push("another control job running");
        }
        if app.chat_jobs.job.is_some() {
            reasons.push("background chat job running");
        }
        if app.agent.busy() {
            reasons.push("agent busy");
        }
        if app.insert_design_options.is_some() {
            reasons.push("insert design options dialog open");
        }
    }
    if reasons.is_empty() { "waiting for the active design to become idle".to_string() } else { reasons.join(", ") }
}

/// The person isn't in the middle of something a design arriving would cut short: no dialog,
/// tool or sketch open, nothing of theirs computing or being saved, no "save changes?" asked.
fn quiet(app: &SolveApp, r: &Running) -> bool {
    app.dialog.is_none()
        && app.tool.is_none()
        && app.session.active_sketch.is_none_or(|sketch| r.sketch == Some(sketch))
        && app.applying.is_none()
        && app.deferred.is_none()
        && app.deferred_queue.is_empty()
        && app.delete_check.is_none()
        && app.pending_feature_edit.is_none()
        && app.saving.is_none()
        && app.file_picker.is_none()
        && app.control_job.is_none()
        && app.chat_jobs.job.is_none()
        && !app.agent.busy()
        && !app.docs.save_prompt_busy()
        && app.insert_design_options.is_none()
}

fn landing(app: &SolveApp, r: &Running) -> Land {
    let Some(job) = r.ready.as_ref() else { return Land::Wait };
    // An in-memory sheet reply is for the snapshot the worker started with. A written file is said
    // at once, whatever was done meanwhile: it is the design as it was asked for.
    if r.cancelled() || job.is_err() || r.request.kind.exports() {
        return Land::Now;
    }
    if agent_background_open(app, r) {
        return if app.docs.save_prompt_busy() { Land::Wait } else { Land::Behind };
    }
    if app.preferences.file_operations_wait {
        if r.request.reads_again() && !r.matches(&app.session) && r.request.tries < MAX_TRIES {
            return Land::Again;
        }
        return Land::Now;
    }
    // The tab list is being edited (a close prompt, a quit, Close Other/All Tabs): landing a
    // design behind would insert a slot and shift the indices those hold. Wait until it is over.
    if app.docs.save_prompt_busy() {
        return Land::Wait;
    }
    let opens_own_tab = r.request.opens_own_tab();
    // Its design's tab was closed (or replaced): there is nothing left to land in.
    if !opens_own_tab && r.request.tab.is_some_and(|tab| !app.docs.tab_open(tab)) {
        return Land::Gone;
    }
    // The rebuilt design takes the tab that shows the saved one, once that tab is shown and the
    // person is not in the middle of something there.
    // Behind the one shown, it takes that tab at once.
    if let Some(tab) = provisional_tab(app, r) {
        return if tab != app.docs.current_tab() || quiet(app, r) { Land::Now } else { Land::Wait };
    }
    match r.request.kind {
        Kind::Open if !opens_own_tab && r.request.chat_turn.is_some() && r.request.tab.is_some_and(|tab| tab != app.docs.current_tab()) => {
            if r.request.reply.is_some() { Land::Behind } else { Land::Wait }
        }
        Kind::Open | Kind::Recover { .. } if quiet(app, r) => Land::Now,
        Kind::Open | Kind::Recover { .. } => Land::Behind,
        _ if r.request.tab.is_some_and(|tab| tab != app.docs.current_tab()) || !quiet(app, r) => Land::Wait,
        _ if !r.request.configuration_is_current(app) => Land::Now,
        _ if job.as_ref().is_ok_and(|made| made.configurations.is_some()) => Land::Now,
        _ if r.matches(&app.session) || r.request.tries >= MAX_TRIES => Land::Now,
        _ => Land::Again,
    }
}

/// Run an insert (or Update Links) again for the design as it is now, first in line; its first
/// result is kept meanwhile, so the file it read is still cached.
fn again(app: &mut SolveApp, mut running: Running) {
    let mut request = std::mem::replace(&mut running.request, Request::new("", Kind::Open));
    request.tries += 1;
    if let Some(Ok(made)) = running.ready.take() {
        app.file_load.warm = Some((request.serial, Box::new(made.session)));
    }
    app.file_load.queued.push_front(request);
}

/// The `note` of a `doc.open` or `file.import` the Assistant sent while Follow tabs opened by the
/// Assistant is off: the design opened behind the one shown, and the turn goes on with it there.
const OPENED_IN_BACKGROUND: &str = "Opened behind the shown design: Follow tabs opened by the Assistant is off, so the window \
     keeps showing the design the person is on. Your next commands act on this design in its background tab, where commands \
     that need it on screen (inserting a file, picking in the viewport, ui.screenshot) are \
     refused. Ask the person to show this tab, or to turn that setting on, before such a command.";

/// Add `background: true` and its `note` to a `doc.open` reply whose design the Assistant's turn
/// goes on with behind the shown one. A reply that is not an object is left as it is.
fn mark_opened_behind(result: &mut Value) {
    if let Some(reply) = result.as_object_mut() {
        reply.insert("background".into(), Value::Bool(true));
        reply.insert("note".into(), Value::String(OPENED_IN_BACKGROUND.into()));
    }
}

/// A design opened while the person is busy goes in a new tab behind the one shown.
fn behind(app: &mut SolveApp, mut running: Running) {
    if running.cancelled() {
        land_now(app, running);
        return;
    }
    let Some(Ok(made)) = running.ready.take() else { return };
    let request = &running.request;
    let key = format!("file:{}", request.serial);
    let uid = made.session.uid;
    // The design keeps the folders its caller may use, as one shown at once does (`land_now`).
    app.docs.opening_scope = request.link_scope();
    let opened = match request.new_tab_at {
        Some(at) => crate::documents::open_tab_behind_at(app, made.session, at),
        None => crate::documents::open_tab_behind(app, made.session),
    };
    app.docs.opening_scope = None;
    let rebind_agent_tab = request.kind == Kind::Open
        && !app.preferences.agent_follow_opened_tabs
        && !app.edit_in_place.pending_matches(&request.path)
        && request.chat_turn.is_some();
    let opened_turn = request.chat_turn.clone();
    let mut result = made.result;
    match opened {
        Ok(()) => {
            crate::operations::ended(app, &key, Outcome::Done);
            if request.kind == Kind::Open {
                app.home.add_recent(&request.path);
                crate::documents::opened_behind(app, uid);
                crate::documents::design_opened(app, &request.path);
                if opens_unlocked(request) {
                    crate::file_kind_start::opened_unlocked(app, uid);
                }
            }
            if rebind_agent_tab
                && let Some(turn) = opened_turn.as_ref()
                && let Some(tab_id) = crate::documents::tab_for_uid(app, uid)
            {
                crate::agent_chat::rebind_turn_to_background_tab_for(app, turn, tab_id);
                // Not shown: the reply says so, so the next refused command is no surprise.
                mark_opened_behind(&mut result);
            }
            // A recovered design takes its entry with it into the background tab: saved there
            // first, so the old entry can go without the design being lost to a crash.
            if let Kind::Recover { id, dir } = &request.kind {
                recovered_behind(app, uid, id, dir.as_deref());
            }
            let name = std::path::Path::new(&request.path).file_name().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            app.set_localized_status(tr!("file_load.opened_behind", name = &name), false);
            app.say_link_open_warning(&result);
            crate::timeline::keep_warnings(app, &result);
            request.answer(Ok(result));
        }
        Err(e) => {
            crate::operations::ended(app, &key, Outcome::Failed(e.clone()));
            app.set_status(e.clone(), true);
            request.answer(Err(e));
        }
    }
    // The launch's reopen marker names this file until its open finishes. A background open
    // finishes here too, or the next launch reports a stuck reopen and skips the saved tabs.
    if request.kind == Kind::Open
        && let Some(dir) = &app.reopen_guard_dir
    {
        solidcraft_engine::recovery::reopen_finished(dir, &request.path);
    }
}

/// Answer a result whose design's tab was closed: nothing is left to land in.
fn gone(app: &mut SolveApp, running: Running) {
    app.file_load.drop_warm(running.request.serial);
    let e = "the design it was for was closed";
    crate::operations::ended(app, &format!("file:{}", running.request.serial), Outcome::Failed(e.into()));
    app.set_status(e, false);
    running.request.answer(Err(e.into()));
}

/// Answer a control-channel waiting result that stayed blocked past [`WAITING_TIMEOUT`].
fn timed_out_waiting(app: &mut SolveApp, running: Running, reason: String) {
    app.file_load.drop_warm(running.request.serial);
    close_provisional(app, running.provisional.tab);
    let command = running.request.command().0;
    let msg = format!("timed out waiting to apply {command}: {reason}");
    crate::operations::ended(app, &format!("file:{}", running.request.serial), Outcome::Failed(msg.clone()));
    app.set_status(msg.clone(), true);
    running.request.answer(Err(msg));
}

/// Answer a queued request whose design's tab was closed: it would wait for a number that never
/// matches again, holding the queue.
fn orphaned_request(app: &mut SolveApp, request: Request) {
    app.file_load.drop_warm(request.serial);
    let e = "the design it was for was closed";
    crate::operations::ended(app, &format!("file:{}", request.serial), Outcome::Failed(e.into()));
    app.set_status(e, false);
    request.answer(Err(e.into()));
}

/// Cancel a result that is in and waits to land (its row's X in the operations panel).
pub(crate) fn cancel_waiting(app: &mut SolveApp, serial: u64) {
    let Some(at) = app.file_load.waiting.iter().position(|r| r.request.serial == serial) else { return };
    let running = app.file_load.waiting.remove(at);
    app.file_load.drop_warm(serial);
    close_provisional(app, running.provisional.tab);
    crate::operations::ended(app, &format!("file:{serial}"), Outcome::Cancelled);
    app.set_status(tr!("file_load.cancelled"), false);
    running.request.answer(Err("file operation cancelled".into()));
}

/// What Update Links could not do, from its reply: each design it could not read, then each
/// warning (one that only repeats why such a design was not read is left out). Several are
/// counted on the status line and each is listed in Messages. All but a single unread design
/// stay until dismissed.
pub(crate) fn say_update_problems(app: &mut SolveApp, result: &Value) {
    let mut lines = Vec::new();
    let mut repeats = Vec::new();
    for failure in result["failed"].as_array().into_iter().flatten() {
        let (name, why) = (failure["name"].as_str().unwrap_or_default(), failure["error"].as_str().unwrap_or_default());
        lines.push(format!("{name}: {}", crate::i18n::tr_diagnostic(why)));
        repeats.push(format!("{name} keeps its bodies: {why}"));
    }
    let unread = lines.len();
    let warnings = result["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str);
    lines.extend(warnings.filter(|w| !repeats.iter().any(|r| r == w)).map(crate::i18n::tr_diagnostic));
    let Some((first, rest)) = lines.split_first() else { return };
    // Oldest first, so the window, newest first, reads in order under the status line's message.
    for line in rest.iter().rev() {
        app.messages.push(line, true, crate::now_ms());
    }
    let text = if rest.is_empty() {
        first.clone()
    } else {
        let language = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
        format!("{first} {}", tr!(language, "delete.and_more", count = &rest.len().to_string()))
    };
    if rest.is_empty() && unread == 1 {
        app.set_localized_status(text, true);
    } else {
        app.set_localized_status_sticky(text);
    }
}

/// Take up a finished file operation now.
fn land_now(app: &mut SolveApp, mut running: Running) {
    // Behind the tab shown, the rebuilt design takes its tab there and says so.
    if let Some(tab) = provisional_tab(app, &running).filter(|tab| *tab != app.docs.current_tab())
        && !running.cancelled()
        && matches!(running.ready, Some(Ok(_)))
        && let Some(Ok(made)) = running.ready.take()
    {
        let name = solidcraft_ui_text::Locale::for_language(&app.preferences.language).design_name(&made.session.doc.name);
        if crate::documents::replace_provisional_behind(app, tab, made.session) {
            app.set_localized_status(tr!("file_load.provisional_done", name = &name), false);
            crate::timeline::keep_warnings(app, &made.result);
            running.request.answer(Ok(made.result));
            crate::operations::ended(app, &format!("file:{}", running.request.serial), Outcome::Done);
        } else {
            close_provisional(app, Some(tab));
            let e = "the rebuilt design could not take its tab";
            running.request.answer(Err(e.into()));
            crate::operations::ended(app, &format!("file:{}", running.request.serial), Outcome::Failed(e.into()));
        }
        return;
    }
    let Some(mut job) = running.ready.take() else { return };
    if app.file_load.warm.as_ref().is_some_and(|(serial, _)| *serial == running.request.serial) {
        app.file_load.warm = None;
    }
    if !running.request.configuration_is_current(app) {
        job = Err(app.tr("insert_design.configuration_target_changed").to_string().into());
    }
    if !running.cancelled()
        && let Ok(made) = &mut job
        && let Some(rows) = made.configurations.take()
    {
        running.request.choose_configuration = false;
        crate::operations::ended(app, &format!("file:{}", running.request.serial), Outcome::Done);
        let request = std::mem::replace(&mut running.request, Request::new("", Kind::Open));
        crate::insert_design_options::offer(app, request, rows);
        return;
    }
    // Opened while the person kept working: it lands, whatever they changed in the design shown.
    let opens = (!app.preferences.file_operations_wait && matches!(running.request.kind, Kind::Open | Kind::Recover { .. }))
        || running.request.opens_own_tab();
    let key = format!("file:{}", running.request.serial);
    let mut outcome = Outcome::Done;
    // The tab that shows the saved model of the design, while the rebuild ran ([`show_provisional`]).
    let provisional = provisional_tab(app, &running).filter(|tab| *tab == app.docs.current_tab() && app.session.provisional);
    {
        let request = &running.request;
        if job.is_ok()
            && !running.cancelled()
            && provisional.is_none()
            && let Some(reused) = reuse_open(app, request)
        {
            if let Err(err) = reused {
                outcome = Outcome::Failed(err);
            }
        } else {
            match job {
                Ok(mut made) if matches!(request.kind, Kind::Export { .. }) => {
                    let said = std::mem::take(&mut made.session.log);
                    let has_pmi = made.session.doc.has_pmi();
                    let r = export_landed(app, request, said, Ok(made.result), has_pmi);
                    request.answer(r);
                }
                Ok(made) if request.kind.exports() && request.print => {
                    crate::drawing_workspace::print::written(app, &request.path, &made.result);
                    request.answer(Ok(made.result));
                }
                Ok(made) if request.kind.exports() && (!request.sheet_in_reply() || !running.cancelled()) => {
                    report_export(app, request, &made.result);
                    request.answer(Ok(made.result));
                }
                Err(failure) if request.sheet_batch.is_some() => {
                    outcome = if running.cancelled() { Outcome::Cancelled } else { Outcome::Failed(failure.text.clone()) };
                    let count =
                        failure.partial_result.as_ref().map_or(0, |reply| crate::drawing_workspace::export::outside_count(&reply["outside_sheet"]));
                    let status = if count == 0 {
                        failure.text.clone()
                    } else {
                        tr!("drawing_export.batch_outside", status = &failure.text, count = &count.to_string())
                    };
                    app.set_status(status, !running.cancelled());
                    request.answer_failure(&failure);
                }
                _ if running.cancelled() => {
                    outcome = Outcome::Cancelled;
                    request.answer(Err("file operation cancelled".into()));
                }
                Ok(made) if request.reads_again() && running.matches(&app.session) => 'reload: {
                    let (id, _) = request.command();
                    let accepted = crate::agent_chat::with_tool_request(app, request.chat_turn.as_ref(), |app| {
                        app.session.accept_computed(made.session).map_err(|e| e.to_string())
                    });
                    if let Err(error) = accepted {
                        app.set_status(error.clone(), true);
                        request.answer(Err(error));
                        break 'reload;
                    }
                    app.big_operation = true;
                    if request.kind == Kind::UpdateLinks {
                        crate::linked_source::read_again(app, &request.options, &made.result);
                        if app.edit_in_place.active.is_some() {
                            crate::edit_in_place::refresh(app);
                        }
                    }
                    let r = Ok(made.result);
                    app.finish_command(id, &r);
                    crate::open_meshing::resume_if_cold(app, true);
                    // The reload is its own undo step: the open card folds only what comes after it.
                    if request.kind == Kind::ReloadCloud
                        && let Some(panel) = app.tree.cloud_panel.as_mut()
                    {
                        panel.start = crate::undo_merge::GestureStart::of(&app.session.undo);
                    }
                    if request.kind == Kind::ChangeConfiguration {
                        if let Ok(result) = &r {
                            crate::linked_source::report_configuration_changed(app, result);
                        }
                    } else {
                        let language = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
                        app.set_status(tr!(language, "ui.command_done", command = language.command(id, crate::command_label(id))), false);
                    }
                    // A design it could not read is said as when that was all it was asked.
                    if request.kind == Kind::UpdateLinks {
                        if let Ok(result) = &r {
                            say_update_problems(app, result);
                        }
                    } else if let Some(f) = r.as_ref().ok().and_then(|v| v["failed"].as_array()).and_then(|f| f.first()) {
                        let (name, why) = (f["name"].as_str().unwrap_or_default(), f["error"].as_str().unwrap_or_default());
                        app.set_localized_status(format!("{name}: {}", crate::i18n::tr_diagnostic(why)), true);
                    }
                    // What the file's reading left out is said too.
                    if let Some(w) =
                        r.as_ref().ok().filter(|_| request.kind == Kind::ReloadCloud).and_then(|v| v["warnings"].as_array()).and_then(|w| w.first())
                    {
                        app.set_status(w.as_str().unwrap_or_default().to_string(), false);
                    }
                    request.answer(r);
                }
                Ok(made) if opens || running.matches(&app.session) => 'open: {
                    // Not meshed yet: framing it while it goes in must not mesh it here.
                    app.open_meshing_next = true;
                    crate::frame_watch::step(app, "before the open");
                    let tabs = app.docs.count();
                    let cut_off = crate::documents::cuts_off_ok(app);
                    let pending_edit = !request.insert() && app.edit_in_place.pending_matches(&request.path);
                    if request.insert() {
                        let before = app.session.doc.clone();
                        let accepted = crate::agent_chat::with_tool_request(app, request.chat_turn.as_ref(), |app| {
                            app.session.accept_computed(made.session).map_err(|e| e.to_string())
                        });
                        if let Err(error) = accepted {
                            app.open_meshing_next = false;
                            app.set_status(error.clone(), true);
                            request.answer(Err(error));
                            break 'open;
                        }
                        // A link a model that reaches files only through the app inserted is read
                        // again later within its folders (`linked_source::remember_links_brought_in`).
                        if let Some(scope) = request.link_scope() {
                            crate::linked_source::remember_links_brought_in(&before.links, &app.session.doc.links, &scope);
                        }
                        app.big_operation = true;
                    } else {
                        // A tab of its own at the place asked for, or the blank design's place.
                        // Opened by a program, not the user: nothing is asked about its links.
                        app.docs.quiet_open = request.reply.is_some() || request.chat_turn.is_some();
                        app.docs.keep_saved_links_on_open = made.result["link_warning"].is_string();
                        // The design keeps the folders its caller may use: what it reads by itself stays within them.
                        app.docs.opening_scope = request.link_scope();
                        let shown = if provisional.is_some() {
                            crate::documents::replace_provisional(app, made.session)
                        } else {
                            crate::agent_chat::with_tool_request(app, request.chat_turn.as_ref(), |app| match request.new_tab_at {
                                Some(at) => crate::documents::open_tab_at(app, made.session, at).map_err(|e| app.set_status(e, true)).is_ok(),
                                None if request.new_tab => crate::documents::adopt_in_new_tab(app, made.session),
                                None if app.preferences.agent_shared_session
                                    && request.chat_turn.is_some()
                                    && !crate::agent_chat::is_turn_on_active_tab(app) =>
                                {
                                    crate::documents::adopt_in_new_tab(app, made.session)
                                }
                                None => crate::documents::adopt(app, made.session),
                            })
                        };
                        app.docs.quiet_open = false;
                        app.docs.keep_saved_links_on_open = false;
                        app.docs.opening_scope = None;
                        // No tab left for it: the status said why, and nothing else of the open happens.
                        if !shown {
                            app.open_meshing_next = false;
                            // A design to recover stays offered, as when its read fails.
                            if let Kind::Recover { id, dir } = &request.kind {
                                reoffer(app, id, dir.as_deref());
                            }
                            request.answer(Err(app.status.as_ref().map_or_else(String::new, |s| s.0.clone())));
                            break 'open;
                        }
                        // Edit in place rejected the newly opened design (missing/replaced or broken
                        // configuration row) and closed its tab back to the assembly: keep that error status.
                        // (one still pending waits for the part's weld beads, and the part stays open: W966)
                        if pending_edit
                            && !app.edit_in_place.pending_matches(&request.path)
                            && !app.edit_in_place.active.as_ref().is_some_and(|c| crate::documents::same_path(&c.part, &request.path))
                        {
                            app.open_meshing_next = false;
                            let err = app
                                .edit_in_place
                                .take_attach_error()
                                .unwrap_or_else(|| app.status.as_ref().map_or_else(String::new, |s| s.0.clone()));
                            outcome = Outcome::Failed(err.clone());
                            request.answer(Err(err));
                            break 'open;
                        }
                        if request.kind == Kind::Open {
                            app.home.add_recent(&request.path);
                        }
                    }
                    app.home.open = false;
                    crate::frame_watch::step(app, "adopt the design");
                    // Shown as its bodies are meshed, framed from their outlines meanwhile; its Home
                    // picture is drawn once they all are.
                    let camera = app.cam;
                    crate::open_meshing::start(app, (request.kind == Kind::Open && made.thumbnail).then(|| request.path.clone()));
                    // In place of the saved model the person may have turned around: their view stays.
                    if provisional.is_some() {
                        app.cam = camera;
                        // Nor framed again once the layout is known: the meshing above asked for it.
                        app.pending_fit = None;
                        crate::open_meshing::keep_camera(app);
                    } else if request.kind == Kind::Open {
                        // A design with a Home view of its own comes up at it (#28968).
                        crate::documents::show_opened_home(app);
                    }
                    crate::frame_watch::step(app, "start meshing and frame");
                    // A caller that said which way is up has been answered: no offer to stand the part up.
                    if (request.kind == Kind::Open || request.insert()) && !request.options.contains_key("up") {
                        crate::stand_up::offer(app, &request.path, &running.before, Some(&made.result));
                    }
                    crate::frame_watch::step(app, "stand-up offer");
                    crate::timeline::keep_warnings(app, &made.result);
                    if let Kind::Recover { .. } = request.kind {
                        recovered(app, request);
                    } else {
                        // Print faces the open left out (#30189) replace only the plain opened
                        // status; any other notice keeps the status line.
                        let left_out = crate::print_face_ui::left_out_names(app, &made.result)
                            .map(|bodies| tr!(app, "file_load.print_faces_left_out", bodies = &bodies));
                        if made.result.get("read_only").and_then(Value::as_bool) == Some(true) {
                            let said = if made.result.get("read_only_on_disk").and_then(Value::as_bool) == Some(true) {
                                tr!("document.opened_read_only_on_disk")
                            } else {
                                tr!("document.opened_read_only")
                            };
                            app.set_status(said.to_string(), false);
                            if let Some(text) = left_out {
                                crate::print_face_ui::say_left_out(app, text, false);
                            }
                        } else if let Some(summary) = crate::timeline::import_warning_status(app, &made.result) {
                            app.set_status(summary, false);
                            crate::timeline::offer_rebuilt(app, &made.result);
                            if let Some(text) = left_out {
                                crate::print_face_ui::say_left_out(app, text, false);
                            }
                        } else {
                            // Built here, outside the window's language scope: in the language
                            // chosen, as the other statuses of this file are.
                            let language = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
                            // An opened design is named as its tab names it, an inserted one as
                            // its component is named.
                            let name = if request.insert() {
                                made.result.get("component_name").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| {
                                    std::path::Path::new(&request.path)
                                        .file_stem()
                                        .map_or_else(|| request.path.clone(), |n| n.to_string_lossy().into_owned())
                                })
                            } else {
                                language.design_name(&app.session.doc.name)
                            };
                            // A blank design is replaced in place; anything else gets a tab of its own.
                            let key = if request.insert() {
                                "file_load.inserted"
                            } else if app.docs.count() > tabs {
                                "file_load.opened_in_tab"
                            } else {
                                "file_load.opened"
                            };
                            // (an OK the new tab cut off was told, `switch`: that stays)
                            if !cut_off || app.docs.count() == tabs {
                                app.set_localized_status(language.format(key, &[("name", &name)]), false);
                            }
                            if let Some(text) = left_out {
                                crate::print_face_ui::say_left_out(app, text, true);
                            }
                        }
                        crate::toolbar::say_pmi_read(app, &made.result, true);
                        if !request.insert() {
                            app.say_newer_file();
                            app.say_plugin_data();
                            app.say_signature(&made.result);
                        } else if request.note.is_none()
                            && let Some(note) = linked_signing_note(&request.path)
                        {
                            app.set_localized_status(note, false);
                        }
                        if let Some(note) = &request.note {
                            app.set_localized_status(note.clone(), false);
                        }
                        // A file an importer plugin opened: what it could not carry over. A program
                        // that asked has it in the reply instead.
                        if request.reply.is_none() {
                            crate::import_report::offer(app, &made.result);
                        }
                    }
                    if request.kind == Kind::Open {
                        crate::documents::design_opened(app, &request.path);
                        if opens_unlocked(request) {
                            let uid = app.session.uid;
                            crate::file_kind_start::opened_unlocked(app, uid);
                        }
                        // A drawing file opens the design it draws on the drawing.
                        if let Some(id) =
                            made.result.pointer("/drawing_file/drawing").and_then(Value::as_str).and_then(solidcraft_engine::doc::ids::decode)
                        {
                            crate::drawing_workspace::show_drawing_file(app, id);
                        }
                    }
                    if !request.insert() {
                        app.say_link_open_warning(&made.result);
                    }
                    request.answer(Ok(made.result));
                }
                Ok(_) => {
                    let e = "the active design changed while loading; the file operation was discarded";
                    outcome = Outcome::Failed(e.into());
                    request.answer(Err(e.into()));
                    app.set_status(e, true);
                }
                Err(failure) => {
                    request.answer_failure(&failure);
                    if request.from_home && failure.refusal.is_some() && running.matches(&app.session) {
                        app.home.open = true;
                    }
                    // Only an interactive Open asks for acknowledgement. Programs get the error, and
                    // the status line still says it while the dialog waits.
                    if request.kind == Kind::Open
                        && request.reply.is_none()
                        && let Some(refusal) = failure.refusal
                    {
                        app.file_load.refusals.push_back(*refusal);
                    }
                    let e = failure.text;
                    // A real cancel took the `running.cancelled()` arm above; this is a failure.
                    outcome = Outcome::Failed(e.clone());
                    if request.reads_again() {
                        // Said as when the command ran here (the status line, the run's messages).
                        app.finish_command(request.command().0, &Err(e));
                    } else if matches!(request.kind, Kind::Export { .. }) {
                        let _ = export_landed(app, request, Vec::new(), Err(e), false);
                    } else if let Kind::Recover { id, dir } = &request.kind {
                        reoffer(app, id, dir.as_deref());
                        let shown = crate::i18n::tr_diagnostic(&e);
                        app.set_localized_status(tr!(app, "recovery.failed", path = &request.path, error = &shown), true);
                    } else if interactive_import_prompt(request) {
                        // Opening a launch file can fail behind the splash. Keep the refusal
                        // visible until dismissed, as well as in the run's messages.
                        app.set_status_sticky(e);
                    } else {
                        app.set_status(e, true);
                    }
                }
            }
        }
        // Cancelled or failed: the design does not open, nor does its saved model stay.
        if !matches!(outcome, Outcome::Done) {
            close_provisional(app, running.provisional.tab);
        }
        // #5064: opened or not, this design is no longer a reopen the session could die on;
        // it comes off the marker the launch wrote before reopening anything.
        if request.kind == Kind::Open
            && let Some(dir) = &app.reopen_guard_dir
        {
            solidcraft_engine::recovery::reopen_finished(dir, &request.path);
        }
    }
    crate::operations::ended(app, &key, outcome);
}

/// The light overlay over everything under the title bar while a file loads. The title bar,
/// its window buttons and the window's resize edges stay live; the design underneath takes no
/// pointer input until the file is in.
/// What a file operation under way is doing (for the frame watch), if one is.
pub(crate) fn phase(app: &SolveApp) -> Option<&'static str> {
    let r = app.file_load.running.as_ref()?;
    Some(match (r.staged.is_some(), r.phase.load(Ordering::Relaxed)) {
        (true, 0) => "reading the file (staged)",
        (_, 0) => "reading the file",
        (_, READING_CONFIGURATIONS) => "reading configurations",
        (_, 1) => "preparing the view",
        _ => "finishing the open",
    })
}

/// The three steps the card lists for an open or an import (`cad`: a STEP or IGES file), the one
/// under way and how far it is. A STEP file is read, its parts checked and repaired one by one
/// (the kernel's `converting`), then the model is built and shown; a design is read, its
/// features rebuilt, then shown. `work` is the kernel's last report, which stays at its end
/// once the step is over; `features` is (built, total).
fn importer_status(progress: &solidcraft_engine::doc::progress::Progress) -> Option<ImporterStatus> {
    progress.importer().map(|(plugin, preparing)| {
        // The stage the plugin last reported with `control.progress(fraction, message)`, held as
        // the progress item (a percent of 100); before it reports one, that it imports.
        let reported = progress.item().filter(|_| !preparing);
        let text = match reported.as_ref().map(|(step, _, _)| step.trim()).filter(|step| !step.is_empty()) {
            Some(step) => solidcraft_ui_text::format("file_load.plugin_step", &[("plugin", &plugin), ("step", step)]),
            None => {
                let key = if preparing { "file_load.plugin_preparing" } else { "file_load.plugin_importing" };
                solidcraft_ui_text::format(key, &[("plugin", &plugin)])
            }
        };
        let seconds = progress.importer_elapsed().unwrap_or_default().as_secs();
        ImporterStatus {
            text,
            fraction: reported.map(|(_, done, total)| (done, total.max(1))),
            elapsed: solidcraft_ui_text::format("file_load.elapsed", &[("time", &clock(seconds))]),
        }
    })
}

/// What a plugin import is doing, for the card and the operations row: the plugin's own stage (or
/// that it imports), how far it says it is as (done, total), and the time it has taken so far.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ImporterStatus {
    pub text: String,
    pub fraction: Option<(usize, usize)>,
    pub elapsed: String,
}

/// `seconds` as a clock reads: `0:07`, `12:34`, `1:02:03`.
fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

fn load_steps(
    cad: bool,
    phase: u8,
    work: Option<(&'static str, usize, usize)>,
    features: (usize, usize),
) -> ([&'static str; 3], usize, Option<String>) {
    let (done, total) = features;
    let labels = if cad {
        ["file_load.step_read", "file_load.step_repair", "file_load.step_build"]
    } else {
        ["file_load.step_read", "file_load.step_rebuild", "file_load.step_show"]
    };
    let count = |key: &str, done: usize, total: usize| {
        Some(solidcraft_ui_text::format(key, &[("done", &(done + 1).min(total).to_string()), ("total", &total.to_string())]))
    };
    let percent = |d: usize, t: usize| Some(tr!("file_load.step_percent", percent = &(d * 100 / t.max(1)).to_string()));
    let (current, detail) = match (phase, work) {
        (1.., _) => (2, None),
        (_, Some(("reading", d, t))) if cad => {
            (0, percent(d, t).map(|p| format!("{} / {} MB · {p}", crate::operations::mb(d), crate::operations::mb(t))))
        }
        (_, Some((_, d, t))) if cad && d < t => (1, count("file_load.step_part", d, t)),
        (_, Some(_)) if cad => (2, None),
        _ if total == 0 => (0, None),
        _ if cad => (1, None),
        // With the STEP file a feature is reading, if any: `Feature 3 of 5 · 1.0 / 4.0 MB`.
        _ => (1, crate::operations::overall_text((done, total), work).or_else(|| count("file_load.step_feature", done, total))),
    };
    (labels, current, detail)
}

pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    show_zip(app, ctx);

    // The operations panel shows the file operation as a row with its progress and Cancel; the
    // card is the fallback where it cannot: Home, "Wait for files to open", the panel turned off,
    // or no room for it in the view. The panel is laid out after this decision, so the last frame's
    // `panel_drew` says whether it had room (true until the first frame: the default panel fits).
    let panel_shows = !app.home.open && app.preferences.operations_panel && app.operations.panel_drew;
    app.file_load.card_shown = app.preferences.file_operations_wait || !panel_shows;
    if browser_preview(app) && !app.preferences.file_operations_wait {
        app.file_load.card_shown = false;
        if let Some(p) = app.file_load.running.as_ref().and_then(browser_progress) {
            let label = p.label();
            let mut stop = false;
            Container::new(ctx, Surface::Toast)
                .area(egui::Id::unique("mesh_progress"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_BOTTOM, [0., -60.])
                .show(ctx, |ui| {
                    let frame = Container::popup_frame(ui.style());
                    Container::show_backing(ui, frame, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.vertical(|ui| {
                                ui.strong(tr!("file_load.mesh_preview"));
                                ui.label(label);
                            });
                            if !panel_shows {
                                stop = ui_kit::button(ui, tr!("ui.cancel"), ui_kit::Button::Normal).clicked();
                            }
                        });
                    });
                });
            if stop {
                app.file_load.cancel_running();
            }
        }
        return;
    }
    if !app.file_load.card_shown {
        return;
    }
    let Some(r) = app.file_load.running.as_ref().or_else(|| app.file_load.waiting.first()) else { return };
    let cancelled = r.cancelled();
    if cancelled && app.file_load.queued.is_empty() {
        return;
    }
    let name = match &r.request.kind {
        Kind::Recover { .. } => r.request.path.clone(),
        // The linked design being read again, once the worker is on one.
        Kind::UpdateLinks => match r.progress.item() {
            Some((name, i, n)) => tr!("file_load.link_item", name = &name, done = &(i + 1).min(n).to_string(), total = &n.to_string()),
            None => app.session.doc.name.clone(),
        },
        Kind::ReloadCloud => app.session.doc.name.clone(),
        _ => std::path::Path::new(&r.request.path).file_name().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
    };
    let phase = r.phase.load(Ordering::Relaxed);
    let reading_configurations = phase == READING_CONFIGURATIONS;
    let (done, total) = r.features();
    // Long work inside one feature (a large STEP file) has progress of its own.
    let export = r.request.kind.exports();
    // What Cancel says once it has stopped the job.
    let stopped = match r.request.kind {
        Kind::ExportDxf => tr!("dxf.cancelled"),
        Kind::ExportSheet => tr!("drawing_export.cancelled"),
        _ => tr!("file_load.cancelled"),
    };
    let work = r.work().filter(|(_, d, t)| export || (phase == 0 && d < t));
    let screen = ctx.content_rect();
    // Leave the title bar to the window. The resize edges are a foreground layer above this.
    let cover = egui::Rect::from_min_max(egui::pos2(screen.left(), screen.top() + crate::toolbar::APP_BAR_HEIGHT), screen.max);
    if cover.width() <= 0.0 || cover.height() <= 0.0 {
        return;
    }
    let centre = app.viewport.rect.filter(|v| cover.contains_rect(*v)).unwrap_or(cover).center();
    // Typing goes nowhere until the design is in.
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    let id = egui::Id::unique("file_loading");
    let card_id = id.with("card");
    // Above the dialogs over the design; menus, tooltips and the resize edges stay above it.
    Container::bring_to_front(ctx, egui::LayerId::new(egui::Order::Middle, id));
    Container::bring_to_front(ctx, egui::LayerId::new(egui::Order::Middle, card_id));
    Container::new(ctx, Surface::InputShield).area(id).order(egui::Order::Middle).fixed_pos(cover.min).interactable(true).show(ctx, |ui| {
        ui.set_min_size(cover.size());
        ui.interact(cover, egui::Id::unique("file_loading_block"), egui::Sense::click_and_drag());
        let shield = Container::new(ctx, Surface::InputShield);
        shield.paint_background(ui.painter(), shield.frame(ctx, egui::Color32::from_black_alpha(70), crate::frame::Side::Left), cover);
    });
    // Anchored at its top: the card grows downwards (the saved preview) and Cancel stays put.
    let top = egui::pos2(centre.x, (centre.y - 120.0).max(cover.top() + 8.0));
    let title = if cancelled && matches!(r.request.kind, Kind::ExportMesh | Kind::Export { .. }) {
        tr!("file_load.stopping")
    } else if cancelled && export {
        solidcraft_ui_text::tr_label("dxf.cancelling")
    } else if cancelled {
        tr!("file_load.waiting")
    } else if reading_configurations {
        tr!("insert_design.configuration_loading")
    } else {
        solidcraft_ui_text::tr_by_id(match r.request.kind {
            Kind::Insert | Kind::InsertDesign => "file_load.inserting",
            Kind::Open => "file_load.opening",
            Kind::Recover { .. } => "file_load.recovering",
            Kind::ExportDxf => "dxf.exporting",
            Kind::ExportMesh => "cmd.file_save_mesh",
            Kind::Export { .. } => "cmd.file_export",
            Kind::ExportSheet => "drawing_export.exporting",
            Kind::UpdateLinks => "file_load.updating_links",
            Kind::ChangeConfiguration => "insert_design.changing_configuration",
            Kind::ReloadCloud => "file_load.reloading_cloud",
        })
    };
    let icon = match r.request.kind {
        Kind::Insert | Kind::InsertDesign => "import",
        Kind::Open => "open",
        Kind::Recover { .. } => "restore",
        Kind::ExportDxf | Kind::ExportMesh | Kind::ExportSheet | Kind::Export { .. } => "export",
        Kind::UpdateLinks | Kind::ChangeConfiguration => "update",
        Kind::ReloadCloud => "import",
    };
    let (closed, action) = ui_kit::Window::new(card_id, icon, title)
        .cards(((cover.width() - 16.0) / solidcraft_theme::Tokens::get().form_card_width).clamp(0.5, 1.3))
        .placed(egui::Align2::CENTER_TOP, top)
        .actions("", tr!("ui.cancel"), None)
        .show(ctx, true, |ui| {
            if !name.is_empty() {
                ui_kit::text(ui, &format!("{name}…"), ui_kit::Text::Report("name", false));
            }
            if let Some(preview) = r.preview.as_ref().filter(|_| !cancelled) {
                let w = ui.available_width();
                let (rect, response) = ui.allocate_exact_size(egui::vec2(w, w * 200.0 / 320.0), egui::Sense::hover());
                ui_kit::file_preview(ui, response.id.with("preview"), rect, Some(preview.art()), response.hovered(), 1.0);
                let note = match r.built {
                    Some(built) => tr!("file_load.built", built = &built.to_string(), total = &total.to_string()),
                    None => tr!("file_load.preview_note").to_string(),
                };
                ui_kit::text(ui, &note, ui_kit::Text::Note("preview"));
            }
            // An open or an import goes through three steps the card lists; the other operations
            // (and a cancelled one) say what they are doing in a line.
            let stepped = !cancelled
                && !reading_configurations
                && matches!(r.request.kind, Kind::Open | Kind::Insert | Kind::InsertDesign | Kind::Recover { .. });
            let importer = (!cancelled).then(|| importer_status(&r.progress)).flatten();
            if let Some(status) = &importer {
                ui_kit::steps(ui, "file_load", &[status.text.as_str()], 0, Some(status.elapsed.as_str()));
            } else if stepped {
                let cad = matches!(r.request.kind, Kind::Open | Kind::Insert)
                    && (solidcraft_engine::io::is_step_path(&r.request.path) || solidcraft_engine::io::is_iges_path(&r.request.path));
                let (labels, current, detail) = load_steps(cad, phase, r.progress.work(), (done, total));
                let labels = labels.map(solidcraft_ui_text::tr_by_id);
                let mesh = browser_progress(r).map(BrowserProgress::label);
                ui_kit::steps(ui, "file_load", &labels, current, mesh.as_deref().or(detail.as_deref()));
            } else if !matches!(r.request.kind, Kind::ExportMesh | Kind::Export { .. }) || cancelled || work.is_some() {
                let status = if cancelled && export {
                    solidcraft_ui_text::tr_label("dxf.cancel_wait").to_string()
                } else if cancelled {
                    tr!("file_load.stopping").to_string()
                } else {
                    match (phase, work) {
                        (_, work) if r.request.kind == Kind::ExportDxf => crate::dialogs_view_dxf::progress_text(work),
                        (_, _) if r.request.sheet_batch.is_some() => {
                            if let Some((_, done, total)) = r.progress.item() {
                                tr!("drawing_export.batch_progress", sheet = &(done + 1).to_string(), total = &total.to_string())
                            } else {
                                tr!("drawing_export.batch_preparing").to_string()
                            }
                        }
                        (_, work) if r.request.kind == Kind::ExportSheet => sheet_progress_text(work),
                        (_, Some(("mesh_export", done, total))) => {
                            tr!("file_load.converting", done = &(done + 1).min(total).to_string(), total = &total.to_string())
                        }
                        (_, Some(("reading", d, t))) => tr!("file_load.reading_percent", percent = &(d * 100 / t.max(1)).to_string()),
                        (_, Some((_, d, t))) => tr!("file_load.converting", done = &(d + 1).to_string(), total = &t.to_string()),
                        (1, _) => tr!("file_load.preparing_view").to_string(),
                        (2, _) => tr!("file_load.preparing_thumbnail").to_string(),
                        _ if total > 0 => tr!("file_load.rebuilding", done = &(done + 1).min(total).to_string(), total = &total.to_string()),
                        _ => tr!("file_load.reading").to_string(),
                    }
                };
                ui_kit::steps(ui, "file_load", &[status.as_str()], 0, None);
            }
            // Always there, so the card keeps its height as the phases change.
            let fraction = if cancelled {
                0.0
            } else if let Some(p) = browser_progress(r) {
                p.done as f32 / p.total.max(1) as f32
            } else if let Some((d, t)) = (!export && r.request.kind != Kind::UpdateLinks && phase == 0)
                .then(|| crate::operations::overall_steps((done, total), work))
                .flatten()
            {
                // An open or an import: the features rebuilt and the share of the one it is on (a
                // STEP file's bytes, then its parts), so the bar only moves forward.
                d as f32 / t.max(1) as f32
            } else if let Some((_, d, t)) = work {
                d as f32 / t.max(1) as f32
            } else if total == 0 {
                0.0
            } else if phase == 0 {
                done as f32 / total as f32
            } else {
                1.0
            };
            // Linked designs read again: how far through them, the one being read in part.
            let fraction = match r.progress.item().filter(|_| r.request.kind == Kind::UpdateLinks && !cancelled) {
                Some((_, i, n)) => (i as f32 + fraction.clamp(0.0, 1.0)) / n.max(1) as f32,
                None => fraction,
            };
            // A plugin import: as far as the plugin says it is.
            let fraction = match importer.as_ref().and_then(|i| i.fraction) {
                Some((done, total)) => done as f32 / total as f32,
                None => fraction,
            };
            ui_kit::progress(ui, "file_load", fraction);
        });
    // Cancel (and Esc) was a handle of its own before the card became a kit Prompt.
    if let Some(at) = crate::scenario::handle_at("dialog:cancel") {
        crate::scenario::publish_handle("file_loading:cancel", at);
    }
    let cancel = closed || action == ui_kit::Action::Cancel;
    if cancel && !cancelled {
        // The worker stops at its next cancellation checkpoint; its scratch design and
        // result channels are isolated from any file operation started afterwards.
        for op in app.file_load.operations() {
            crate::operations::ended(app, &format!("file:{}", op.serial), Outcome::Cancelled);
        }
        app.file_load.cancel();
        app.set_status(stopped, false);
    }
}

/// A zip entry's size for the picker: bytes, KB or MB, one decimal past bytes.
fn zip_entry_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < KB * KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{:.1} MB", bytes as f64 / (KB * KB) as f64)
    }
}

pub(crate) fn cancel_zip_options(app: &mut SolveApp, path: &str) {
    if let Some(index) = app.file_load.zip_options.iter().position(|(entry, _)| entry == path) {
        app.file_load.zip_options.remove(index);
    }
}

fn begin_zip_entry(app: &mut SolveApp, request: Request, entry: &str) -> Result<(), String> {
    if crate::mesh_units::ask(app, entry, false) || crate::import_options::ask(app, entry, false) {
        app.file_load.zip_options.push((entry.into(), request));
        Ok(())
    } else {
        begin_request(app, request)
    }
}

fn show_zip(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(rx) = app.file_load.zip_pick.is_none().then(|| app.file_load.zip_read.pop_front()).flatten() {
        match rx.try_recv() {
            Ok(Ok((mut request, entries))) => {
                if entries.len() == 1 {
                    if let Some(entry) = entries.first() {
                        request.options.insert("entry".into(), json!(entry.name));
                        if let Err(e) = begin_zip_entry(app, request, &entry.name) {
                            app.set_status(e, true);
                        }
                    }
                } else {
                    app.file_load.zip_pick = Some((request, entries, 0));
                }
            }
            Ok(Err(e)) => app.set_status(e, true),
            Err(TryRecvError::Empty) => {
                app.file_load.zip_read.push_front(rx);
                ctx.request_repaint();
            }
            Err(TryRecvError::Disconnected) => app.set_status(tr!(app, "ui.open_zip.stopped"), true),
        }
    }
    let Some((mut request, entries, mut selected)) = app.file_load.zip_pick.take() else {
        return;
    };
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("open_zip"), "import", tr!(app, "ui.open_zip.title"))
        .actions(tr!(app, "ui.open"), tr!(app, "ui.cancel"), None)
        .show(ctx, entries.get(selected).is_some(), |ui| {
            for (index, entry) in entries.iter().enumerate() {
                let label = format!("{} · {} · {}", entry.name, zip_entry_size(entry.size), entry.format.to_uppercase());
                let response = ui_kit::list_picker(ui, &format!("open_zip:{index}"), &label, selected == index);
                crate::scenario::publish_handle(&format!("open_zip:{index}"), response.rect.center());
                if response.clicked() {
                    selected = index;
                }
            }
        });
    match action {
        ui_kit::Action::Ok => {
            if let Some(entry) = entries.get(selected) {
                request.options.insert("entry".into(), json!(entry.name));
                if let Err(e) = begin_zip_entry(app, request, &entry.name) {
                    app.set_status(e, true);
                }
            }
        }
        ui_kit::Action::None if !closed => app.file_load.zip_pick = Some((request, entries, selected)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn open_zip_chosen_bytes_use_staged_loading_and_cancel() {
        let dir = std::env::temp_dir().join(format!("solidcraft-open-zip-staged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = solidcraft_engine::io::write_design_container(&solidcraft_engine::doc::Document::new("Chosen")).unwrap();
        let zip = dir.join("parts.zip");
        std::fs::write(&zip, solidcraft_engine::io::safe_zip::write(&[("chosen.sc", &bytes)]).unwrap()).unwrap();
        let mut request = Request::new(&zip.to_string_lossy(), Kind::Open);
        request.options.insert("entry".into(), json!("chosen.sc"));
        stage_zip_request(&mut request).unwrap();
        assert!(staged_kind(&request));
        assert_eq!(solidcraft_engine::io::vfs::read(&request.path, 256 << 20).unwrap(), bytes);
        assert!(!request.options.contains_key("entry"));
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.file_load.queued.push_back(request);
        start_staged(&mut app);
        assert!(app.file_load.running.as_ref().unwrap().staged.is_some());
        app.file_load.cancel();
        assert!(app.file_load.running.is_none());
        assert!(app.session.doc.links.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_zip_entry_prompts_and_cancellation() {
        for (entry, handle) in [("part.stl", "mesh_units:cancel"), ("part.step", "import_options:cancel")] {
            let mut h = crate::scenario::Harness::new();
            let mut request = Request::new("parts.zip", Kind::Open);
            request.options.insert("entry".into(), json!(entry));
            begin_zip_entry(&mut h.app, request, entry).unwrap();
            h.frames(3);
            assert_eq!(h.app.file_load.zip_options.len(), 1);
            if entry.ends_with(".stl") {
                assert_eq!(h.app.mesh_units.as_ref().unwrap().path, entry);
            } else {
                assert_eq!(h.app.import_options.as_ref().unwrap().path, entry);
            }
            h.step(&json!({"click": {"handle": handle}})).unwrap();
            h.frames(2);
            assert!(h.app.file_load.zip_options.is_empty());
            assert!(h.app.file_load.idle());
        }
    }

    #[test]
    fn open_zip_picker_lists_entries() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let bytes = solidcraft_engine::io::safe_zip::write(&[("one.step", b"STEP"), ("two.stl", b"STL")]).unwrap();
        let entries = solidcraft_engine::io::open_zip::read(&bytes).unwrap();
        app.file_load.zip_pick = Some((Request::new("parts.zip", Kind::Open), entries, 0));
        let ctx = crate::fonts::test_context();
        ctx.run_ui(Default::default(), |ui| show_zip(&mut app, ui.ctx())).drop_without_applying_deltas();
        assert!(crate::scenario::handle_at("open_zip:0").is_some());
        assert!(crate::scenario::handle_at("open_zip:1").is_some());
        assert_eq!(super::zip_entry_size(4), "4 B");
        assert_eq!(super::zip_entry_size(1536), "1.5 KB");
        assert_eq!(super::zip_entry_size(3 * 1024 * 1024), "3.0 MB");
    }
    #[test]
    fn open_zip_cancel_disconnects_all_queued_reads() {
        let mut load = FileLoad::default();
        let (first, rx) = std::sync::mpsc::channel();
        load.zip_read.push_back(rx);
        let (second, rx) = std::sync::mpsc::channel();
        load.zip_read.push_back(rx);
        load.zip_pick = Some((Request::new("parts.zip", Kind::Open), Vec::new(), 0));
        load.cancel();
        assert!(load.zip_read.is_empty());
        assert!(load.zip_pick.is_none());
        assert!(first.send(Err("late first".into())).is_err());
        assert!(second.send(Err("late second".into())).is_err());
    }

    use super::*;

    /// A board picked in a design that is no longer the one being worked in is refused, and a
    /// board picked in the design being worked in goes in: the browser's rule, which the window
    /// reports with `ui.insert_pcb.design_gone` (#26309).
    #[test]
    fn a_board_asked_for_in_another_design_is_refused() {
        assert!(board_tab_gone(Some(2), 3));
        assert!(!board_tab_gone(Some(3), 3), "the design that asked for it takes the board");
        assert!(!board_tab_gone(None, 3), "an insert with no tab is the shown design's");
    }

    /// A plugin answering `invalid_input` for the file is refusing it, as an importer built
    /// against the first plugin API had to: its reason reaches the window like an `unsupported`
    /// refusal's.
    #[test]
    fn an_importer_invalid_input_refusal_keeps_its_reason_for_the_window() {
        let failure = solidcraft_engine::plugin::PluginFailure {
            plugin: "Sample Importer".into(),
            file: Some("placed_cubes.sldasm".into()),
            exporting: false,
            error: solidcraft_engine::plugin::HostError::InvalidInput {
                field: "file".into(),
                reason: "none of the assembly's parts could be found or read".into(),
            },
            requested_limits: None,
            fixed_budget: false,
            messages: Vec::new(),
        };
        let failure = LoadFailure::from(solidcraft_engine::EngineError::PluginFailed(Box::new(failure)));
        let refusal = failure.refusal.expect("the refusal keeps the plugin's message for the window");
        assert!(matches!(
            refusal.error,
            solidcraft_engine::plugin::HostError::InvalidInput { ref field, .. } if field == "file"
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn file_first_import_carries_the_chosen_folder_outside_its_json_options() {
        for file_first in [false, true] {
            let mut h = crate::scenario::Harness::new();
            let library = h.dir.join("library");
            std::fs::create_dir_all(&library).unwrap();
            let entry = serde_json::from_value(json!({"name":"convert","kind":"importer","effect":"open","extensions":["smp"],
            "input_schema":{"type":"object","properties":{
                "library":{"type":"string","format":"directory","x-solidcraft-grant":"read"}
            }}}))
            .unwrap();
            h.app.plugin_menu.listed = vec![crate::plugins::Plugin {
                id: "sample".into(),
                name: "Sample".into(),
                version: "1".into(),
                description: String::new(),
                path: String::new(),
                approval: "reviewed".into(),
                disabled: false,
                groups: Default::default(),
                entries: vec![entry],
                declarations: Default::default(),
                ribbon_groups: Vec::new(),
                panel_entries: Default::default(),
                images: Default::default(),
                swatches: Default::default(),
                shaders: Vec::new(),
                tints: Vec::new(),
                panels: Vec::new(),
                shader_settings: Default::default(),
                pictures: Vec::new(),
                updates: None,
                themes: Vec::new(),
                screen: None,
                screen_shader: None,
                screen_frames: false,
            }];
            h.app.plugin_menu.loaded = true;
            crate::plugin_menu::open_entry(&mut h.app, 0, 0);
            h.app.services.pick_folder = Some(Box::new(|_| Box::pin(std::future::pending())));
            let path = h.dir.join("part.smp").to_string_lossy().into_owned();
            // Supply the host's file-facts result before editing for file-first, afterwards for
            // options-first. Both forms must publish the text editor's handle beside Browse.
            let choose_file = |app: &mut SolveApp| {
                let dialog = app.plugin_menu.dialogs.last_mut().unwrap();
                dialog.source = Some(path.clone());
                dialog.file = Some(solidcraft_engine::plugin::dialog::FileFacts {
                    name: "part.smp".into(),
                    extension: "smp".into(),
                    size: 0,
                    format: "sample.convert".into(),
                    generation: dialog.file_generation,
                });
            };
            if file_first {
                choose_file(&mut h.app);
            }
            h.frames(2);
            let editor = crate::scenario::handle_at("plugin_dialog:field:library").expect("directory editor is drawn in either flow");
            let browse = crate::scenario::handle_at("plugin_dialog:browse:library").expect("Browse has its own handle");
            assert_ne!(editor, browse);
            h.step(&json!({"click":{"handle":"plugin_dialog:field:library"}})).unwrap();
            // Typed in the window: only the person picks the folder a run may read.
            h.frame_with(vec![egui::Event::Text(library.to_string_lossy().into_owned())]);
            h.frames(2);
            let id = h.app.plugin_menu.dialogs.last().unwrap().id;
            choose_file(&mut h.app);
            // Keep file execution queued while inspecting the exact request the form submits.
            h.app.services.pick_open = Some(Box::new(|_| Box::pin(std::future::pending())));
            h.app.pick_open_for(&["smp"], |_, _| {});
            assert!(h.app.file_picker_busy());
            crate::plugin_menu::run_dialog(&mut h.app, id).unwrap();
            let request = h.app.file_load.queued.back().unwrap();
            assert_eq!(request.path, path);
            assert!(request.plugin_import);
            assert_eq!(request.options["options"]["library"], library.to_string_lossy().as_ref());
            assert!(!request.options.contains_key("dialog_folders"));
            let consent = request.plugin_folders.as_ref().unwrap();
            assert_eq!((consent.plugin.as_str(), consent.entry.as_str(), consent.approval.as_str()), ("sample", "convert", "reviewed"));
            assert_eq!(consent.folders.len(), 1);
            assert_eq!(consent.folders[0].folder, std::fs::canonicalize(&library).unwrap());
            assert!(consent.folders[0].read && !consent.folders[0].write);
            assert!(h.app.plugin_menu.dialogs.is_empty());
            h.app.file_load.cancel();
            assert!(h.app.file_load.idle() && h.app.session.plugin_state.user.dialog_folders.is_none());
        }
    }

    /// Cancelling the queued retry forgets the session it read the file into: nothing runs again
    /// for a request that is gone.
    #[test]
    fn cancelling_the_queued_retry_forgets_its_cached_session() {
        let mut load = FileLoad::default();
        let mut request = Request::new("part.step", Kind::Insert);
        request.serial = 7;
        load.queued.push_back(request);
        load.warm = Some((7, Box::new(solidcraft_engine_app::session())));
        load.cancel_queued(0);
        assert!(load.warm.is_none(), "the cached session goes with its cancelled request");
    }

    /// A STEP file goes through its three steps in order as the kernel reports them, and stays
    /// on the last once the parts are done; a design's steps follow its features.
    #[test]
    fn the_card_follows_an_import_through_its_three_steps() {
        crate::i18n::install();
        let step = |phase, work, features| {
            let (_, current, detail) = load_steps(true, phase, work, features);
            (current, detail)
        };
        assert_eq!(step(0, None, (0, 0)), (0, None));
        assert_eq!(step(0, Some(("reading", 40 << 20, 80 << 20)), (0, 0)), (0, Some("40.0 / 80.0 MB · 50%".into())));
        assert_eq!(step(0, Some(("converting", 11, 140)), (0, 1)), (1, Some("Part 12 of 140".into())));
        assert_eq!(step(0, Some(("converting", 140, 140)), (0, 1)), (2, None));
        assert_eq!(step(1, Some(("converting", 140, 140)), (1, 1)), (2, None));
        let (labels, current, detail) = load_steps(false, 0, None, (2, 5));
        assert_eq!((labels[1], current, detail.as_deref()), ("file_load.step_rebuild", 1, Some("Feature 3 of 5")));
        let (_, _, detail) = load_steps(false, 0, Some(("reading", 1 << 20, 4 << 20)), (2, 5));
        assert_eq!(detail.as_deref(), Some("Feature 3 of 5 · 1.0 / 4.0 MB"), "a design's feature with the file it reads");
    }

    fn completed_open(app: &mut SolveApp, request: Request, session: Session) {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(Made { session, result: json!({"loaded": true}), thumbnail: false, configurations: None })).unwrap();
        app.file_load.running = Some(Running {
            request,
            base: app.session.doc.clone(),
            base_revision: app.session.revision,
            before: Vec::new(),
            rx,
            phase: Arc::new(AtomicU8::new(0)),
            progress: Arc::new(Progress::default()),
            preview_rx: None,
            preview: None,
            partial_rx: None,
            built: None,
            provisional: Default::default(),
            staged: None,
            ready: None,
            sketch: None,
            waiting_since: None,
        });
    }

    #[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
    fn settings_import(h: &mut crate::scenario::Harness) -> (Request, Made) {
        let folder = h.dir.join("plugins/sample");
        std::fs::create_dir_all(&folder).unwrap();
        let manifest = json!({"id":"sample","name":"Sample","version":"1","capabilities":["formats@0.2","user-storage@0.1"],
            "runtime":{"module":"importer.wasm","commands":[],"entries":[{"name":"convert","kind":"importer","extensions":["smp"]}],
                "limits":{"fuel":10_000_000,"memory_mib":2,"deadline_ms":5000}}});
        std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
        let code = "i32.const 512 i32.const 5 i32.const 2048 i32.const 2 i32.const 128 call $set";
        let fixture = craft_plugin_wasm::IMPORTER_STORAGE_FIXTURE.replace("__CODE__", code);
        std::fs::write(folder.join("importer.wasm"), wat::parse_str(fixture).unwrap()).unwrap();
        let path = h.dir.join("part.smp");
        let doc = solidcraft_engine::doc::Document::new("Imported settings");
        std::fs::write(&path, solidcraft_engine::io::write_design(&doc).unwrap()).unwrap();
        h.app.session.plugin_state.plugins_dir = Some(h.dir.join("plugins"));
        h.app.session.plugin_state.user.user_settings_dir = Some(h.dir.join("settings"));
        let mut scratch = solidcraft_engine_app::session();
        scratch.plugin_state = h.app.session.plugin_state.clone();
        let request = Request::new(&path.to_string_lossy(), Kind::Open);
        let (command, params) = request.command();
        let made = compute(scratch, command, &params, None, false, false, false, &AtomicU8::new(0), &Arc::new(Progress::default())).unwrap();
        assert!(
            solidcraft_engine::plugin::user_storage::load(&h.dir.join("settings"), "sample").unwrap().is_empty(),
            "a fully computed file worker cannot publish before it lands"
        );
        (request, made)
    }

    #[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
    #[test]
    fn importer_settings_wait_for_final_open_acceptance_and_conflicts_keep_the_live_design() {
        for outcome in ["cancel", "conflict", "accept", "behind"] {
            let mut h = crate::scenario::Harness::new();
            let before = h.app.session.doc.clone();
            let (mut request, made) = settings_import(&mut h);
            let settings = h.dir.join("settings");
            let (answer, reply) = std::sync::mpsc::channel();
            request.reply = Some(answer);
            completed_open(&mut h.app, request, made.session);
            let mut running = h.app.file_load.running.take().unwrap();
            running.ready = Some(running.rx.recv().unwrap());
            if outcome == "cancel" {
                let serial = running.request.serial;
                h.app.file_load.waiting.push(running);
                cancel_waiting(&mut h.app, serial);
                assert_eq!(reply.recv().unwrap()["ok"], false);
                assert!(solidcraft_engine::plugin::user_storage::load(&settings, "sample").unwrap().is_empty());
                assert!(Arc::ptr_eq(&before, &h.app.session.doc));
            } else {
                if outcome == "conflict" {
                    solidcraft_engine::plugin::user_storage::save(
                        &settings,
                        "sample",
                        &std::collections::BTreeMap::from([("external".into(), json!(true))]),
                    )
                    .unwrap();
                }
                if outcome == "behind" {
                    behind(&mut h.app, running);
                } else {
                    land_now(&mut h.app, running);
                }
                let response = reply.recv().unwrap();
                let saved = solidcraft_engine::plugin::user_storage::load(&settings, "sample").unwrap();
                if outcome == "conflict" {
                    assert_eq!(response["ok"], false, "{response}");
                    assert!(response["error"].as_str().unwrap().contains("settings"), "{response}");
                    assert!(Arc::ptr_eq(&before, &h.app.session.doc));
                    assert_eq!(saved, std::collections::BTreeMap::from([("external".into(), json!(true))]));
                } else {
                    assert_eq!(response["ok"], true, "{response}");
                    assert_eq!(saved["hinge"], json!(42));
                    if outcome == "accept" {
                        assert_eq!(h.app.session.doc.name, "Imported settings");
                    } else {
                        assert_eq!(h.app.docs.count(), 2);
                        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
                    }
                }
            }
        }
    }

    /// An Open says which design it brought in, by the name its tab shows, and whether it took
    /// a tab of its own or replaced the blank design.
    #[test]
    fn an_open_names_the_design_and_says_when_it_got_a_new_tab() {
        let ctx = egui::Context::default();
        let mut app = SolveApp::new(Session::default(), Default::default());
        let open = |app: &mut SolveApp, name: &str| {
            let mut part = solidcraft_engine_app::session();
            part.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
            Arc::make_mut(&mut part.doc).name = name.into();
            part.path = Some(format!("{name}.solidcraft"));
            completed_open(app, Request::new(&format!("{name}.solidcraft"), Kind::Open), part);
            tick(app, &ctx);
            app.status.clone().map(|s| (s.0, s.2)).unwrap_or_default()
        };
        assert_eq!(open(&mut app, "plate"), ("Opened plate".into(), false), "the blank design is replaced in its tab");
        assert_eq!(app.docs.count(), 1);
        assert_eq!(open(&mut app, "post"), ("Opened post in a new tab".into(), false));
        assert_eq!(app.docs.count(), 2);
        // In the language chosen, though the status is set outside the window's language scope
        app.preferences.language = "de".into();
        assert_eq!(open(&mut app, "knob"), ("knob in neuem Tab geöffnet".into(), false));
        // No tab left (and no blank design to take): the open says so, and names nothing it did not open
        while app.docs.count() < crate::documents::MAX_OPEN {
            let mut saved = solidcraft_engine_app::session();
            saved.path = Some(format!("tab{}.solidcraft", app.docs.count()));
            crate::documents::open_tab(&mut app, saved).unwrap();
        }
        let mut request = Request::new("full.solidcraft", Kind::Open);
        let (tx, reply) = std::sync::mpsc::channel();
        request.reply = Some(tx);
        completed_open(&mut app, request, solidcraft_engine_app::session());
        tick(&mut app, &ctx);
        let (status, _, error) = app.status.clone().unwrap_or_default();
        assert!(error && status.contains(&crate::documents::MAX_OPEN.to_string()), "{status}");
        assert_eq!(app.docs.count(), crate::documents::MAX_OPEN);
        assert!(reply.try_recv().is_ok_and(|r| r["ok"] == json!(false)), "the caller hears it failed");
    }

    #[test]
    fn a_refused_launch_design_keeps_its_warning_after_the_splash() {
        use std::io::Write;

        let mut h = crate::scenario::Harness::new();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for name in ["blobs/a.mesh", "blobs/b.mesh"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(&[0]).unwrap();
        }
        let mut bytes = zip.finish().unwrap().into_inner();
        let headers: Vec<_> = bytes.windows(4).enumerate().filter_map(|(i, v)| (v == b"PK\x01\x02").then_some(i)).collect();
        assert_eq!(headers.len(), 2);
        for header in headers {
            bytes[header + 24..header + 28].copy_from_slice(&(500_u32 * 1024 * 1024).to_le_bytes());
        }
        let path = h.dir.join("too-big-total.sc");
        std::fs::write(&path, bytes).unwrap();
        // The launch sequence calls this same entry point, without a programmatic reply.
        h.app.open_chosen_file(path.to_str().unwrap());
        h.settle();
        let (text, at, error) = h.app.status.clone().expect("the refused open says why");
        assert!(error);
        assert!(text.contains("design container: expanded package too large"), "{text}");
        assert_eq!(h.app.docs.count(), 1);
        assert_eq!(h.app.session.doc.name, "Untitled");
        let later = h.ctx.input(|i| i.time) + 15.0;
        h.ctx.run_ui(egui::RawInput { time: Some(later), ..Default::default() }, |_| {}).drop_without_applying_deltas();
        h.frames(1);
        assert!(h.app.status_now_ms() >= at + 15_000.0);
        assert_eq!(h.app.status_sticky_at, Some(at), "the warning survives the 15-second startup observation");
        assert!(h.app.messages.iter().any(|message| message.text == text));
    }

    /// Insert PCB inserts the board the picked file belongs to straight away, beside the window:
    /// each file's layer is found from what it says, and one undo removes the board (#12797).
    #[test]
    fn insert_pcb_inserts_the_picked_files_board_in_one_undo_step() {
        const OUTLINE: &str = "%FSLAX46Y46*%
%MOMM*%
%ADD10C,0.1*%
D10*
X0Y0D02*
X30000000Y0D01*
X30000000Y20000000D01*
X0Y20000000D01*
X0Y0D01*
M02*
";
        const DRILLS: &str = "M48
METRIC
T1C3.0
%
T1
X5.0Y5.0
X25.0Y5.0
M30
";
        let dir = std::env::temp_dir().join(format!("solidcraft-insert-pcb-{}", std::process::id())).join("Picked");
        let _ = std::fs::create_dir_all(&dir);
        for (file, text) in [("board.GKO", OUTLINE), ("board.DRL", DRILLS), ("notes.txt", "hello")] {
            std::fs::write(dir.join(file), text).unwrap();
        }
        let picked = dir.join("board.DRL").to_string_lossy().into_owned();
        let mut h = crate::scenario::Harness::new();
        h.app.services.pick_open = Some(Box::new(move |_| Box::pin(std::future::ready(Some(picked.clone())))));
        h.app.start("file.insert_gerber");
        h.frames(3);
        assert!(h.app.dialog.is_none(), "no window to fill in");
        h.settle();
        let c = h.app.session.doc.components.iter().find(|c| c.name == "Picked").unwrap_or_else(|| panic!("no board: {:?}", h.app.status));
        assert_eq!(c.properties.get("pcb.outline").map(String::as_str), Some("board.GKO"));
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
        assert!(!h.app.session.doc.components.iter().any(|c| c.name == "Picked"), "one undo removes the board");
        // On the web a file that isn't the board's zip is refused, whatever else was uploaded.
        let picked = dir.join("board.GKO").to_string_lossy().into_owned();
        let components = h.app.session.doc.components.len();
        insert_board(&mut h.app, &picked, true);
        assert!(h.app.file_load.idle(), "no import starts");
        h.settle();
        assert_eq!(h.app.session.doc.components.len(), components);
        assert!(h.app.status.as_ref().is_some_and(|(s, _, error)| *error && s.contains("zip")), "{:?}", h.app.status);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap_or(&dir));
    }

    /// Insert PCB takes a KiCad board as it takes its fabrication files: the same button, the same
    /// command, and the board goes into the design being worked in, linked to its file, with no
    /// design of its own to hold it (#26309).
    #[test]
    fn insert_pcb_inserts_a_picked_kicad_board_into_the_design() {
        const BOARD: &str = r#"(kicad_pcb (general (thickness 2))
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
  (segment (start 1 2) (end 10 2) (width 0.3) (layer "F.Cu") (net 1)))"#;
        let dir = std::env::temp_dir().join(format!("solidcraft-insert-pcb-board-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let board = dir.join("amp.kicad_pcb");
        std::fs::write(&board, BOARD).unwrap();
        let picked = board.to_string_lossy().into_owned();
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let boxes = h.app.session.doc.components.len();
        h.app.services.pick_open = Some(Box::new(move |_| Box::pin(std::future::ready(Some(picked.clone())))));
        h.app.start("file.insert_gerber");
        h.frames(3);
        // The board's own options are asked first, exactly as File → Open asks them for it.
        let ask = h.app.import_options.clone().unwrap_or_else(|| panic!("the board was inserted without its options"));
        assert_eq!((ask.values.format, ask.insert), ("kicad", true), "Insert PCB inserts it, beside the window");
        assert_eq!(h.app.import_options.as_ref().and_then(|ask| ask.tab), Some(h.app.docs.active_tab()));
        assert!(h.app.file_load.idle(), "nothing is read before the options are chosen");
        h.step(&json!({"click": {"handle": "import_options:ok"}})).unwrap();
        h.settle();
        let c = h.app.session.doc.components.iter().find(|c| c.name == "amp").unwrap_or_else(|| panic!("no board: {:?}", h.app.status));
        let link = h.app.session.doc.links.get(&c.id).unwrap_or_else(|| panic!("the board is not linked to its file: {:?}", h.app.session.doc.links));
        assert!(link.path.ends_with("amp.kicad_pcb"), "{link:?}");
        // In the design that was open, in one undo step of its own.
        assert_eq!(h.app.session.doc.components.len(), boxes + 1);
        assert!(h.app.session.path.is_none(), "the design it went into is the one that was open");
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
        assert_eq!(h.app.session.doc.components.len(), boxes, "one undo takes the board out again");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_ply_is_a_point_cloud_unless_inserted_as_a_mesh() {
        let mut request = Request::new("scan.ply", Kind::Insert);
        assert_eq!(request.command().0, "pointcloud.insert");
        assert_eq!(Request::new("scan.ply", Kind::Open).command().0, "doc.open");
        request.mesh = true;
        assert_eq!(request.command().0, "file.insert_mesh");
        // Insert PCB: the picked file is the board's set, and a picked board is what that command
        // inserts and links to its file.
        let mut request = Request::new("board.zip", Kind::Insert);
        request.pcb = true;
        assert_eq!(request.command(), ("file.insert_gerber", json!({"set": "board.zip"})));
        let mut request = Request::new("amp.kicad_pcb", Kind::Insert);
        request.pcb = true;
        request.options.insert("copper".into(), json!("none"));
        assert_eq!(request.command(), ("file.insert_gerber", json!({"set": "amp.kicad_pcb", "copper": "none"})));
    }

    /// A FreeCAD file comes in as its rebuilt features; with the preference off, as its solids in
    /// one Import feature, as before.
    #[test]
    fn freecad_history_preference_keeps_the_solids_only_import() {
        let path = solidcraft_io::BRACKET_FCSTD_PATH;
        assert!(crate::prefs::Prefs::default().freecad_history, "on by default");
        for (on, types) in [(true, vec!["Sketch", "ExtrudeFeature", "Sketch", "ExtrudeFeature", "FilletFeature"]), (false, vec!["BaseFeature"])] {
            let mut app = SolveApp::new(Session::default(), Default::default());
            app.preferences.freecad_history = on;
            app.insert_path(path);
            let got: Vec<&str> = app.session.doc.features.iter().map(|f| f.kind.type_name()).collect();
            assert_eq!(got, types, "preference {on}");
        }
    }

    /// A FreeCAD or Rhino file's solids come in through cadmpeg's STEP writer and SolidCraft's STEP
    /// reader, the Import feature keeping that STEP text, as before; with "Import with cadmpeg" on,
    /// read from cadmpeg's model straight into records, with no STEP text kept. Both bring the
    /// same block.
    #[test]
    fn cadmpeg_import_preference_reads_freecad_and_rhino_into_records() {
        assert!(!crate::prefs::Prefs::default().cadmpeg_import, "off by default");
        for file in ["block.FCStd", "block.3dm"] {
            let path = format!("{}/../io/src/native_cad/fixtures/{file}", env!("CARGO_MANIFEST_DIR"));
            let mut volumes = Vec::new();
            for on in [false, true] {
                let mut app = SolveApp::new(Session::default(), Default::default());
                app.preferences.freecad_history = false;
                app.preferences.cadmpeg_import = on;
                app.insert_path(&path);
                let import = app.session.doc.features.iter().find_map(|f| match &f.kind {
                    solidcraft_engine::doc::FeatureKind::Import { step, records, .. } => Some((step.is_empty(), records.is_some())),
                    _ => None,
                });
                assert_eq!(import, Some((on, on)), "{file}: preference {on}");
                let bodies = &app.session.model.state().bodies;
                assert_eq!(bodies.len(), 1, "{file}: preference {on}");
                volumes.push(solidcraft_engine::kernel::measure(&bodies[0].body).unwrap().volume);
            }
            assert!((volumes[0] - volumes[1]).abs() < 1e-6 * volumes[0], "{file}: {volumes:?}");
        }
    }

    /// A STEP or IGES file is read by SolidCraft's own reader, which keeps the STEP text (an IGES
    /// file restated as STEP); with "Import with cadmpeg" on, by cadmpeg's STEP or IGES decoder
    /// into records, with no STEP text kept. Both bring the same washer, packed or not, and the same
    /// 10 × 20 × 30 mm box (6000 mm³) written as an IGES manifold solid. The part files of a STEP
    /// XML assembly follow the preference too.
    #[test]
    fn cadmpeg_import_preference_reads_step_and_iges_with_cadmpeg_into_records() {
        use cad_values::Vec3;
        assert!(!crate::prefs::Prefs::default().cadmpeg_import, "off by default");
        let dir = std::env::temp_dir().join(format!("solidcraft-cadmpeg-iges-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let block = solidcraft_engine::kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let body = solidcraft_engine::kernel::ExportBody { name: "Block".into(), body: &block, color: None };
        let iges = dir.join("block.igs");
        std::fs::write(&iges, solidcraft_engine::kernel::iges_export_bodies(&[body], &Default::default()).unwrap()).unwrap();
        let washer = solidcraft_kernel::STEP_WASHER_PATH.to_string();
        let packed = dir.join("washer.stpZ");
        let text = std::fs::read(&washer).unwrap();
        std::fs::write(&packed, solidcraft_engine::io::safe_zip::write(&[("washer.stp", &text)]).unwrap()).unwrap();
        let packed = packed.to_string_lossy().to_string();
        for (path, want) in [(washer, None), (packed, None), (iges.to_string_lossy().to_string(), Some(6000.0))] {
            let file = &path;
            let mut volumes = Vec::new();
            for on in [false, true] {
                let mut app = SolveApp::new(Session::default(), Default::default());
                app.preferences.cadmpeg_import = on;
                let part_files = preferred_options(&app, "assembly.stpx").get("reader").cloned();
                assert_eq!(part_files, on.then(|| serde_json::json!("cadmpeg")), "the part files of a STEP XML file: preference {on}");
                app.insert_path(&path);
                let import = app.session.doc.features.iter().find_map(|f| match &f.kind {
                    solidcraft_engine::doc::FeatureKind::Import { step, records, .. } => Some((step.is_empty(), records.is_some())),
                    _ => None,
                });
                assert_eq!(import, Some((on, on)), "{file}: preference {on}");
                let bodies = &app.session.model.state().bodies;
                assert_eq!(bodies.len(), 1, "{file}: preference {on}");
                volumes.push(solidcraft_engine::kernel::measure(&bodies[0].body).unwrap().volume);
            }
            assert!((volumes[0] - volumes[1]).abs() < 1e-6 * volumes[0], "{file}: {volumes:?}");
            if let Some(want) = want {
                assert!((volumes[0] - want).abs() < 1e-6 * want, "{file}: {volumes:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// File › Export of a STEP or IGES file asks for cadmpeg's writer only while "Export STEP and
    /// IGES with cadmpeg" is on (off by default); other formats never carry a writer. The file
    /// written then names cadmpeg in its header, and SolidCraft's own writer's does not.
    #[test]
    fn cadmpeg_export_preference_chooses_the_step_and_iges_writer() {
        assert!(!crate::prefs::Prefs::default().cadmpeg_export, "off by default");
        let dir = std::env::temp_dir().join(format!("solidcraft-cadmpeg-export-pref-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for on in [false, true] {
            let mut app = SolveApp::new(Session::default(), Default::default());
            app.preferences.cadmpeg_export = on;
            app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
            for name in ["part.step", "part.STP", "part.igs", "part.iges", "part.stl", "part.3mf", "part.usda", "part.3dm"] {
                let path = dir.join(name).to_string_lossy().to_string();
                let mut params = json!({"path": path});
                crate::toolbar::with_export_writer(&app, &path, &mut params);
                let step_or_iges = !matches!(name.rsplit_once('.').map(|(_, e)| e), Some("stl" | "3mf" | "usda" | "3dm"));
                assert_eq!(params.get("writer").and_then(Value::as_str), (on && step_or_iges).then_some("cadmpeg"), "{name} {on}");
                app.run("file.export", params).unwrap_or_else(|e| panic!("{name} {on}: {e}"));
                if step_or_iges {
                    let text = std::fs::read_to_string(&path).unwrap();
                    assert_eq!(text.contains("cadmpeg"), on, "{name} {on}");
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_reuse_import_default_is_added_to_import_opens_only() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        for (path, expected) in
            [("part.step", Some(true)), ("part.stpZ", Some(true)), ("part.IGS", Some(true)), ("design.sc", None), ("old.solidcraft", None)]
        {
            let mut request = Request::new(path, Kind::Open);
            default_reuse_import(&app, &mut request);
            assert_eq!(request.options.get("reuse_import").and_then(Value::as_bool), expected, "{path}");
        }
        app.preferences.reuse_imports = false;
        let mut request = Request::new("part.step", Kind::Open);
        default_reuse_import(&app, &mut request);
        assert_eq!(request.options.get("reuse_import").and_then(Value::as_bool), Some(false), "the old value restores the old behaviour");
    }

    /// "Open STEP and other files in the units of new designs" gives a file the person opens those units
    /// (#43384). It is off at first, and a design or what a program opens never gets them.
    #[test]
    fn opened_files_of_another_kind_take_the_units_of_new_designs_when_asked() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.default_units = "in".into();
        let units = |app: &SolveApp, path: &str, program: bool| {
            let mut request = Request::new(path, Kind::Open);
            let (reply, _answer) = std::sync::mpsc::channel();
            request.reply = program.then_some(reply);
            new_design_units(app, &mut request);
            request.options.get("design_units").and_then(Value::as_str).map(str::to_string)
        };
        assert_eq!(units(&app, "part.step", false), None, "millimetres, as before");
        app.preferences.default_units_for_imports = true;
        for path in ["part.step", "part.STL", "part.dxf", "part.igs"] {
            assert_eq!(units(&app, path, false).as_deref(), Some("in"), "{path}");
            assert_eq!(units(&app, path, true), None, "{path} opened by a program");
        }
        for path in ["part.sc", "part.sc.bak"] {
            assert_eq!(units(&app, path, false), None, "{path}: a design keeps its own");
        }

        let dir = std::env::temp_dir().join(format!("solidcraft-open-new-units-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("part.step").to_string_lossy().to_string();
        let mut made = Session::default();
        made.execute("solid.box", &json!({"length": 25.4, "width": 10, "height": 10})).unwrap();
        made.execute("file.export_step", &json!({"path": path})).unwrap();
        begin_request(&mut app, Request::new(&path, Kind::Open)).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !app.file_load.idle() && std::time::Instant::now() < until {
            tick(&mut app, &egui::Context::default());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!((app.session.doc.units.as_str(), app.session.model.state().bodies.len()), ("in", 1), "{:?}", app.status);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn repeated_queued_opens_reply_once_and_keep_one_session() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let mut session = solidcraft_engine_app::session();
        session.path = Some("queued.solidcraft".into());
        let mut first = Request::new("queued.solidcraft", Kind::Open);
        let (tx, first_reply) = std::sync::mpsc::channel();
        first.reply = Some(tx);
        completed_open(&mut app, first, session);
        let mut replies = vec![first_reply];
        for _ in 0..3 {
            let mut request = Request::new("queued.solidcraft", Kind::Open);
            let (tx, rx) = std::sync::mpsc::channel();
            request.reply = Some(tx);
            replies.push(rx);
            begin_request(&mut app, request).unwrap();
        }
        let ctx = egui::Context::default();
        tick(&mut app, &ctx);
        let loaded = app.session.doc.clone();
        app.session.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4})).unwrap();
        let dirty = app.session.doc.clone();
        assert!(!Arc::ptr_eq(&loaded, &dirty));
        for _ in 0..3 {
            tick(&mut app, &ctx);
        }
        assert!(app.file_load.idle());
        assert_eq!(app.docs.count(), 1);
        assert!(Arc::ptr_eq(&dirty, &app.session.doc));
        assert!(app.session.is_dirty());
        for (i, rx) in replies.into_iter().enumerate() {
            let reply = rx.try_recv().unwrap();
            assert_eq!(reply["ok"], true, "{reply}");
            let result = &reply["result"];
            if i == 0 {
                assert!(result.get("already_open").is_none(), "{reply}");
            } else {
                // The first queued open runs before the edit. The others reuse the edited tab.
                assert_eq!(result["already_open"], true, "{reply}");
                assert_eq!(result["reloaded"], false, "{reply}");
                assert_eq!(result["dirty"], i > 1, "{reply}");
                assert_eq!(result["features"], usize::from(i > 1), "{reply}");
            }
            assert!(rx.try_recv().is_err());
        }
    }

    #[test]
    fn automatic_verify_still_reuses_an_open_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let path = h.dir.join("Plate.solidcraft");
        h.app.run("file.save_as", json!({"path": path.to_string_lossy()})).unwrap();
        h.app.preferences.verify_opened_designs = true;
        let tabs = h.app.docs.count();
        let mut request = Request::new(&path.to_string_lossy(), Kind::Open);
        request.options.insert("verify".into(), json!(true));
        request.auto_verify = true;
        begin_request(&mut h.app, request).unwrap();
        assert_eq!(h.app.docs.count(), tabs, "the open design is reused, not opened again");
        assert!(h.app.verifying.is_some(), "the automatic check runs separately");
    }

    #[test]
    fn a_read_only_open_of_a_chosen_design_lands_read_only() {
        let dir = std::env::temp_dir().join(format!("solidcraft-read-only-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.sc").to_string_lossy().into_owned();
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        part.execute("file.save", &json!({"path": path, "cache": false})).unwrap();
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.open_chosen_file_read_only(&path);
        let asked = app.file_load.running.as_ref().map(|r| &r.request).or(app.file_load.queued.front());
        assert_eq!(asked.and_then(|r| r.options.get("read_only")), Some(&json!(true)));
        let ctx = crate::fonts::test_context();
        for _ in 0..5000 {
            if app.file_load.running.is_none() && app.file_load.queued.is_empty() {
                break;
            }
            tick(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(app.session.path.as_deref(), Some(path.as_str()));
        assert!(app.session.read_only);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A design whose file is read-only on disk (a PDM's checked-in file) opens read-only from a
    /// plain Open and says why; Save then asks for a new file and the read-only file stays byte
    /// for byte (#35308).
    #[test]
    fn a_design_read_only_on_disk_opens_read_only_and_save_asks_for_a_new_file() {
        let dir = std::env::temp_dir().join(format!("solidcraft-read-only-on-disk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("checked-in.sc");
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        part.execute("file.save", &json!({"path": path, "cache": false})).unwrap();
        let before = std::fs::read(&path).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions.clone()).unwrap();

        let mut app = SolveApp::new(Session::default(), Default::default());
        app.open_chosen_file(&path.to_string_lossy());
        let ctx = crate::fonts::test_context();
        for _ in 0..5000 {
            if app.file_load.running.is_none() && app.file_load.queued.is_empty() {
                break;
            }
            tick(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(app.session.read_only, "{:?}", app.status);
        let said = tr!("document.opened_read_only_on_disk").to_string();
        assert!(app.status.as_ref().is_some_and(|(text, _, error)| *text == said && !error), "{:?}", app.status);

        app.run("solid.sphere", json!({"diameter": 4})).unwrap();
        let copy = dir.join("checked-in copy.sc");
        let chosen = copy.to_string_lossy().into_owned();
        app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        crate::toolbar::save(&mut app);
        // The picker's answer, then the save it starts, written on a worker.
        crate::file_picker::tick(&mut app, &ctx);
        crate::save_job::tick(&mut app, true);
        assert!(copy.is_file(), "Save went to a new file: {:?}", app.status);
        assert_eq!(std::fs::read(&path).unwrap(), before, "the read-only file is untouched");

        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&path, permissions).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A design under a name no format claims (the `.bak` a save keeps) is still read as a design,
    /// so `--read-only` must not open it for writing.
    #[test]
    fn a_read_only_open_of_a_design_under_another_name_lands_read_only() {
        let dir = std::env::temp_dir().join(format!("solidcraft-read-only-bak-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let saved = dir.join("plate.sc").to_string_lossy().into_owned();
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        part.execute("file.save", &json!({"path": saved, "cache": false})).unwrap();
        let path = dir.join("plate.sc.bak").to_string_lossy().into_owned();
        std::fs::copy(&saved, &path).unwrap();
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.open_chosen_file_read_only(&path);
        let asked = app.file_load.running.as_ref().map(|r| &r.request).or(app.file_load.queued.front());
        assert_eq!(asked.and_then(|r| r.options.get("read_only")), Some(&json!(true)));
        let ctx = crate::fonts::test_context();
        for _ in 0..5000 {
            if app.file_load.running.is_none() && app.file_load.queued.is_empty() {
                break;
            }
            tick(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(app.session.path.as_deref(), Some(path.as_str()));
        assert_eq!(app.session.doc.features.len(), 1, "read as the design");
        assert!(app.session.read_only);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file no installed importer plugin claims, given at launch or handed over by another
    /// launch, gets the "can't open" message that names importer plugins, with or without
    /// `--read-only`; a path with nothing at it is said to be not found.
    #[test]
    fn a_launch_file_no_importer_claims_says_what_could_open_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-launch-unclaimed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let there = dir.join("part.zzcad").to_string_lossy().into_owned();
        std::fs::write(&there, b"not a design").unwrap();
        let missing = dir.join("gone.zzcad").to_string_lossy().into_owned();
        let ctx = crate::fonts::test_context();
        for (path, read_only, said) in [(&there, false, "importer plugin"), (&there, true, "importer plugin"), (&missing, false, "not found")] {
            let mut app = SolveApp::new(Session::default(), Default::default());
            app.session.plugin_state.plugins_dir = Some(dir.join("no-plugins"));
            if read_only {
                app.open_chosen_file_read_only(path);
            } else {
                app.open_chosen_file(path);
            }
            for _ in 0..5000 {
                if app.file_load.running.is_none() && app.file_load.queued.is_empty() {
                    break;
                }
                tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert!(app.status.as_ref().is_some_and(|s| s.2 && s.0.contains(said)), "{path} read_only={read_only}: {:?}", app.status);
            assert!(app.session.path.is_none());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_read_only_open_does_not_ask_about_a_design_open_elsewhere() {
        use solidcraft_engine::io::design_lock::{self, Lock};
        let dir = std::env::temp_dir().join(format!("solidcraft-read-only-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plate.sc");
        std::fs::write(&file, b"x").unwrap();
        let path = file.to_string_lossy().into_owned();
        // Another computer holds the design, with a fresh lock (a lock left on this computer by a
        // process that has ended no longer counts, #20522).
        let now = design_lock::now_secs();
        design_lock::write(&file, &Lock { host: "WORKSHOP-PC".into(), pid: std::process::id().wrapping_add(1), ..Lock::mine(now) }).unwrap();
        let mut app = SolveApp::new(Session::default(), Default::default());
        crate::open_elsewhere::start(&mut app);
        assert!(crate::open_elsewhere::check_open(&mut app, Request::new(&path, Kind::Open)).is_none(), "a plain open asks");
        let mut read_only = Request::new(&path, Kind::Open);
        read_only.options.insert("read_only".into(), json!(true));
        assert!(crate::open_elsewhere::check_open(&mut app, read_only).is_some(), "a read-only open does not ask");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Measure the lock pass of a frame in which designs open (the same writes as the refresh
    /// every minute): how long the window thread spends in it, and how many lock files are already
    /// there when it returns. Every lock is then checked to be this app's, and closing removes them
    /// all. `cargo test -p solidcraft-ui-egui --lib -- file_load::tests::locks_tick_bench --ignored --nocapture`
    #[test]
    #[ignore]
    fn locks_tick_bench() {
        use solidcraft_engine::io::design_lock;
        const DESIGNS: usize = 16;
        const ROUNDS: usize = 5;
        let ctx = egui::Context::default();
        let (mut tick_ns, mut at_return, mut settled) = (0u128, 0usize, 0usize);
        for round in 0..ROUNDS {
            let dir = std::env::temp_dir().join(format!("solidcraft-locks-bench-{}-{round}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let files: Vec<_> = (0..DESIGNS).map(|i| dir.join(format!("design-{i}.sc"))).collect();
            let mut app = SolveApp::new(Session::default(), Default::default());
            crate::open_elsewhere::start(&mut app);
            app.session.path = Some(files[0].to_string_lossy().into_owned());
            for file in &files[1..] {
                let mut session = Session::default();
                session.path = Some(file.to_string_lossy().into_owned());
                crate::documents::open_tab_behind(&mut app, session).unwrap();
            }
            let start = std::time::Instant::now();
            crate::open_elsewhere::tick(&mut app, &ctx);
            tick_ns += start.elapsed().as_nanos();
            at_return += files.iter().filter(|f| design_lock::read(f).is_some()).count();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while files.iter().any(|f| design_lock::read(f).is_none()) && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            settled += files.iter().filter(|f| design_lock::read(f).is_some_and(|l| l.is_mine())).count();
            crate::open_elsewhere::close(&mut app);
            assert!(files.iter().all(|f| !design_lock::lock_path(f).exists()), "closing removes every lock");
            let _ = std::fs::remove_dir_all(&dir);
        }
        assert_eq!(settled, DESIGNS * ROUNDS, "every open design gets this app's lock");
        println!("LOCKS_TICK designs={DESIGNS} rounds={ROUNDS} settled={settled} written_at_return={at_return} tick_us={}", tick_ns / 1000);
    }

    #[test]
    fn finished_open_reuses_existing_dirty_tab_and_scope_still_applies() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.session.path = Some("existing.solidcraft".into());
        app.session.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4})).unwrap();
        let dirty = app.session.doc.clone();
        let undo = app.session.undo.len();
        let camera = app.cam;
        crate::documents::new_tab(&mut app);
        let mut loaded = solidcraft_engine_app::session();
        loaded.path = Some("existing.solidcraft".into());
        let mut request = Request::new("existing.solidcraft", Kind::Open);
        let (tx, rx) = std::sync::mpsc::channel();
        request.reply = Some(tx);
        completed_open(&mut app, request, loaded);
        tick(&mut app, &egui::Context::default());
        assert_eq!(rx.try_recv().unwrap()["result"]["features"], 1);
        assert_eq!(app.docs.count(), 2);
        assert_eq!(app.docs.active, 0);
        assert!(Arc::ptr_eq(&dirty, &app.session.doc));
        assert_eq!(app.session.undo.len(), undo);
        assert_eq!(app.cam, camera);
        assert!(app.session.is_dirty());

        let mut denied = Request::new("existing.solidcraft", Kind::Open);
        denied.scope = Some(Default::default());
        let (tx, rx) = std::sync::mpsc::channel();
        denied.reply = Some(tx);
        begin_request(&mut app, denied).unwrap();
        assert_eq!(rx.try_recv().unwrap()["ok"], false);
        assert!(rx.try_recv().is_err());
        assert!(app.file_load.idle());
        assert!(Arc::ptr_eq(&dirty, &app.session.doc));
        // ui.file dispatch carries its scope on the calling thread; preserve it in the queue.
        solidcraft_engine::io::vfs::scoped(Some(Default::default()), || {
            begin(&mut app, "existing.solidcraft", false);
        });
        assert!(app.status.as_ref().is_some_and(|s| s.2 && s.0.contains("outside the folders")));
        assert!(reuse_open(&mut app, &Request::new("existing.solidcraft", Kind::Insert)).is_none());
        assert!(reuse_open(&mut app, &Request::new("existing.solidcraft", Kind::Recover { id: "test".into(), dir: None })).is_none());
    }

    #[test]
    fn doc_open_with_read_only_reuses_already_open_tab() {
        let dir = std::env::temp_dir().join(format!("solidcraft-read-only-reuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("existing.sc").to_string_lossy().into_owned();
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 3, "width": 4, "height": 5})).unwrap();
        part.execute("file.save_as", &json!({"path": file})).unwrap();

        let mut app = SolveApp::new(Session::default(), Default::default());
        app.session.path = Some(file.clone());
        crate::documents::new_tab(&mut app);
        assert_eq!((app.docs.count(), app.docs.active), (2, 1));

        let (req, rx) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({"command": "doc.open", "params": {"path": file, "new_tab": false, "read_only": true}}),
        );
        assert!(control(&mut app, req).is_none());
        tick(&mut app, &egui::Context::default());
        let reply = rx.try_recv().unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["read_only"], true, "{reply}");
        assert_eq!(reply["result"]["already_open"], true, "{reply}");
        assert_eq!(reply["result"]["reloaded"], false, "{reply}");
        assert_eq!(reply["result"]["dirty"], false, "{reply}");
        assert_eq!((app.docs.count(), app.docs.active), (2, 0), "must reuse clean open tab without creating a duplicate");
        assert!(app.session.read_only, "reusing a clean open tab with read_only: true sets it read-only");
        assert!(app.run("file.save", json!({})).is_err());

        // When an already-open tab has unsaved edits, `read_only: true` opens a separate read-only tab instead of clobbering it.
        let mut h = crate::scenario::Harness::new();
        let dirty_file = h.dir.join("dirty.sc").to_string_lossy().into_owned();
        h.app.run("solid.box", json!({"length": 3, "width": 4, "height": 5})).unwrap();
        h.app.run("file.save_as", json!({"path": dirty_file})).unwrap();
        h.app.run("solid.sphere", json!({"diameter": 2})).unwrap();
        assert!(h.app.session.is_dirty());
        crate::documents::new_tab(&mut h.app);
        h.app.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
        assert_eq!((h.app.docs.count(), h.app.docs.active), (2, 1));

        let (req_dirty, rx_dirty) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({"command": "doc.open", "params": {"path": dirty_file, "new_tab": false, "read_only": true}}),
        );
        assert!(control(&mut h.app, req_dirty).is_none());
        h.settle();
        let reply_dirty = rx_dirty.try_recv().unwrap();
        assert_eq!(reply_dirty["ok"], true, "{reply_dirty}");
        assert_eq!(reply_dirty["result"]["read_only"], true, "{reply_dirty}");
        assert_eq!(h.app.docs.count(), 3, "dirty open tab must not be reused for read_only open");
        assert!(h.app.session.read_only, "separate tab opened as read-only");
        assert_eq!(h.app.session.doc.features.len(), 1, "separate read-only tab loads saved state");
        crate::documents::switch(&mut h.app, 0);
        assert!(h.app.session.is_dirty() && !h.app.session.read_only, "dirty tab keeps its unsaved edits and writable state");
        assert_eq!(h.app.session.doc.features.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A clean tab whose file became read-only on disk after it opened turns read-only when the
    /// design is opened again, and the reply says the disk is why; asked for read-only, it doesn't
    /// (#35308).
    #[test]
    fn doc_open_of_a_tab_whose_file_became_read_only_reuses_it_read_only() {
        let dir = std::env::temp_dir().join(format!("solidcraft-read-only-on-disk-reuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("checked-in.sc").to_string_lossy().into_owned();
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 3, "width": 4, "height": 5})).unwrap();
        part.execute("file.save_as", &json!({"path": file})).unwrap();
        let mut permissions = std::fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions.clone()).unwrap();

        for (asked, on_disk) in [(json!(null), json!(true)), (json!(true), json!(null))] {
            let mut app = SolveApp::new(Session::default(), Default::default());
            app.session.path = Some(file.clone());
            crate::documents::new_tab(&mut app);
            let (req, rx) = crate::control::ControlRequest::new(
                "engine.execute",
                json!({"command": "doc.open", "params": {"path": file, "new_tab": false, "read_only": asked}}),
            );
            assert!(control(&mut app, req).is_none());
            tick(&mut app, &egui::Context::default());
            let reply = rx.try_recv().unwrap();
            assert_eq!(reply["result"]["already_open"], true, "{reply}");
            assert_eq!(reply["result"]["read_only"], true, "{reply}");
            assert_eq!(reply["result"].get("read_only_on_disk").cloned().unwrap_or(Value::Null), on_disk, "{reply}");
            assert_eq!((app.docs.count(), app.docs.active), (2, 0));
            assert!(app.session.read_only);
        }

        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&file, permissions).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Set or clear the read-only attribute of a design's file, as a PDM does for a checked-in file.
    #[allow(clippy::permissions_set_readonly_false)]
    fn mark_file_read_only(path: &str, read_only: bool) {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_readonly(read_only);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    /// Look at an open design again: open it again, ask the window about its tabs, or focus the
    /// window. Returns the reply of the first two; a focus waits until the check of the files has
    /// answered.
    fn look_again(h: &mut crate::scenario::Harness, how: &str, file: &str) -> Value {
        match how {
            "doc.open" => h.call_queued("engine.execute", json!({"command": "doc.open", "params": {"path": file}})).0,
            "ui.documents" => h.call("ui.documents", json!({})),
            _ => {
                h.frame_with(vec![egui::Event::WindowFocused(true)]);
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
                while h.app.writable_check.is_some() && std::time::Instant::now() < deadline {
                    h.frames(1);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                h.frames(2);
                Value::Null
            }
        }
    }

    /// A design read-only only because its file is read-only on disk is saved to that file once the
    /// file is writable: Save writes to it and does not ask for a new file (#42728).
    #[test]
    fn a_design_read_only_on_disk_is_saved_to_its_own_file_once_that_is_writable() {
        let mut h = crate::scenario::Harness::new();
        let file = h.dir.join("checked-in.sc").to_string_lossy().into_owned();
        h.app.run("solid.box", json!({"length": 3, "width": 4, "height": 5})).unwrap();
        h.app.run("file.save_as", json!({"path": file})).unwrap();
        h.app.run("file.new", json!({})).unwrap();
        mark_file_read_only(&file, true);
        h.app.run("doc.open", json!({"path": file})).unwrap();
        assert!(h.app.session.read_only && h.app.session.read_only_on_disk);
        h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
        mark_file_read_only(&file, false);
        let asked = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = asked.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| {
            flag.set(true);
            Box::pin(std::future::ready(None))
        }));
        crate::toolbar::save(&mut h.app);
        h.settle();
        assert!(!asked.get(), "Save did not ask for a new file");
        assert!(!h.app.session.read_only && !h.app.session.is_dirty(), "{:?}", h.app.status);
        assert_eq!(solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap().features.len(), 2);
    }

    /// An open tab read-only only because its file is read-only on disk follows the file when the
    /// design is opened again, asked about or the window is focused. A tab asked for read-only does
    /// not (#42728).
    #[test]
    fn an_open_tab_follows_its_file_when_opened_again_asked_about_or_focused() {
        // Read before the first window is made, which installs the messages otherwise.
        crate::i18n::install();
        let said = tr!("document.writable_again").to_string();
        for how in ["doc.open", "ui.documents", "focus"] {
            let mut h = crate::scenario::Harness::new();
            let file = h.dir.join("checked-in.sc").to_string_lossy().into_owned();
            h.app.run("solid.box", json!({"length": 3, "width": 4, "height": 5})).unwrap();
            h.app.run("file.save_as", json!({"path": file})).unwrap();
            h.app.run("file.new", json!({})).unwrap();
            mark_file_read_only(&file, true);
            h.app.run("doc.open", json!({"path": file})).unwrap();
            assert!(h.app.session.read_only, "{how}");
            mark_file_read_only(&file, false);
            let reply = look_again(&mut h, how, &file);
            h.settle();
            assert!(!h.app.session.read_only, "{how}: the tab follows its file");
            match how {
                "doc.open" => assert!(reply["result"]["already_open"] == json!(true) && reply["result"]["read_only"] != json!(true), "{reply}"),
                "ui.documents" => assert_eq!(reply["result"]["read_only"], json!(false), "{reply}"),
                _ => {}
            }
            assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains(&said)), "{how}: {:?}", h.app.status);

            let mut h = crate::scenario::Harness::new();
            let file = h.dir.join("checked-in.sc").to_string_lossy().into_owned();
            h.app.run("solid.box", json!({"length": 3, "width": 4, "height": 5})).unwrap();
            h.app.run("file.save_as", json!({"path": file})).unwrap();
            h.app.run("file.new", json!({})).unwrap();
            mark_file_read_only(&file, true);
            h.app.run("doc.open", json!({"path": file, "read_only": true})).unwrap();
            mark_file_read_only(&file, false);
            look_again(&mut h, how, &file);
            h.settle();
            assert!(h.app.session.read_only, "{how}: asked for read-only, it stays so");
            assert!(!h.app.status.as_ref().is_some_and(|s| s.0.contains(&said)), "{how}: {:?}", h.app.status);
        }
    }

    /// A background tab read-only on disk becomes writable on focus too, with the shown tab (#42728).
    #[test]
    fn a_background_tab_becomes_writable_on_focus_too() {
        let mut h = crate::scenario::Harness::new();
        let [a, b] = ["a.sc", "b.sc"].map(|name| h.dir.join(name).to_string_lossy().into_owned());
        for file in [&a, &b] {
            h.app.run("solid.box", json!({"length": 3, "width": 4, "height": 5})).unwrap();
            h.app.run("file.save_as", json!({"path": file})).unwrap();
            h.app.run("file.new", json!({})).unwrap();
            mark_file_read_only(file, true);
        }
        h.app.run("doc.open", json!({"path": a})).unwrap();
        crate::documents::new_tab(&mut h.app);
        h.app.run("doc.open", json!({"path": b})).unwrap();
        assert!(h.app.session.read_only && h.app.docs.background().all(|s| s.read_only));
        for file in [&a, &b] {
            mark_file_read_only(file, false);
        }
        look_again(&mut h, "focus", &b);
        h.settle();
        assert!(!h.app.session.read_only && h.app.docs.background().all(|s| !s.read_only));
    }

    /// A design opened again while its tab is behind the one shown comes to the front writable, and
    /// the status line says so (#42728).
    #[test]
    fn a_tab_behind_the_shown_one_is_writable_when_it_is_opened_again() {
        let mut h = crate::scenario::Harness::new();
        let file = h.dir.join("checked-in.sc").to_string_lossy().into_owned();
        h.app.run("solid.box", json!({"length": 3, "width": 4, "height": 5})).unwrap();
        h.app.run("file.save_as", json!({"path": file})).unwrap();
        h.app.run("file.new", json!({})).unwrap();
        mark_file_read_only(&file, true);
        h.app.run("doc.open", json!({"path": file})).unwrap();
        crate::documents::new_tab(&mut h.app);
        assert!(h.app.docs.background().all(|s| s.read_only));
        mark_file_read_only(&file, false);
        look_again(&mut h, "doc.open", &file);
        assert_eq!(h.app.session.path.as_deref(), Some(file.as_str()));
        assert!(!h.app.session.read_only, "{:?}", h.app.status);
        let said = tr!("document.writable_again");
        assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains(said)), "{:?}", h.app.status);
    }

    #[test]
    fn drawing_insert_and_drop_reuse_the_active_sketch_or_create_xy() {
        let mut h = crate::scenario::Harness::new();
        let dxf = solidcraft_engine::io::write_dxf(&[
            solidcraft_engine::io::Geom2::Line(cad_values::Vec2::ZERO, cad_values::Vec2::new(10.0, 0.0)),
            solidcraft_engine::io::Geom2::Arc { c: cad_values::Vec2::ZERO, a: cad_values::Vec2::new(5.0, 0.0), b: cad_values::Vec2::new(0.0, 5.0) },
        ]);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0 L10 0 L10 10"/></svg>"#;
        for (file, text) in [("outline.DXF", dxf.as_str()), ("outline.SVG", svg)] {
            // A dropped SVG asks for its placement while import options are asked
            // (`a_dropped_svg_is_placed_as_insert_svg_or_file_open_places_it`); here it goes in as
            // drawn, as a DXF does.
            h.app.preferences.ask_import_options = !file.ends_with("SVG");
            h.app.run("file.new", json!({})).unwrap();
            h.app.run("sketch.create", json!({"plane":"YZ"})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            let path = h.dir.join(file).to_string_lossy().into_owned();
            std::fs::write(&path, text).unwrap();
            h.app.insert_path_async(&path);
            let wait = |h: &mut crate::scenario::Harness| {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
                while h.app.file_load.busy() && std::time::Instant::now() < deadline {
                    h.frames(1);
                    std::thread::yield_now();
                }
                assert!(!h.app.file_load.busy());
            };
            wait(&mut h);
            assert_eq!(h.app.session.doc.features.len(), 2, "{:?}", h.app.status);
            let id = h.app.session.active_sketch.unwrap();
            assert_eq!(h.app.session.model.state().sketch(id).unwrap().plane, cad_values::Plane::XY);
            assert_eq!(h.app.session.doc.sketch(id).unwrap().curves.len(), 2);
            h.app.cam.set_view(solidcraft_viewport::StandardView::Top);
            h.app.fit_view();
            h.run(&json!([{ "shot": format!("insert-{file}") }])).unwrap();
            h.app.drop_path(&path);
            wait(&mut h);
            assert_eq!(h.app.session.active_sketch, Some(id));
            assert_eq!(h.app.session.doc.features.len(), 2);
            assert_eq!(h.app.session.doc.sketch(id).unwrap().curves.len(), 4);
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.drop_path(&path);
            wait(&mut h);
            assert_eq!(h.app.session.doc.features.len(), 3);
            let new_id = h.app.session.active_sketch.unwrap();
            assert_ne!(id, new_id);
            assert_eq!(h.app.session.doc.sketch(new_id).unwrap().curves.len(), 2);
            h.app.insert_path(&path);
            assert_eq!(h.app.session.doc.sketch(new_id).unwrap().curves.len(), 4);
        }
    }

    /// A dropped SVG shows the SVG placement window first (#34522): File Open's into an empty
    /// design and over Home, and Insert SVG's into a design it joins, the sketch being edited
    /// included (its drawing tool ended, as the command ends it). The design is unchanged before
    /// OK, and Cancel leaves it unchanged. The host's Open dialog never shows for a drop, and the
    /// next Insert SVG shows it again. An SVG dropped with another file goes in as drawn, as
    /// before: two placements at once would replace each other.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_dropped_svg_is_placed_as_insert_svg_or_file_open_places_it() {
        use crate::dialogs::Kind;
        use crate::dialogs_insert_drawing::{Align, Destination, Place};
        use crate::scenario::Harness;

        #[derive(Debug)]
        struct Dropped(std::path::PathBuf);
        impl egui::DroppedFile for Dropped {
            fn path(&self) -> &std::path::Path {
                &self.0
            }
            fn bytes(&self) -> Result<Vec<u8>, String> {
                std::fs::read(&self.0).map_err(|e| e.to_string())
            }
        }

        let mut h = Harness::new();
        let asked = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = asked.clone();
        h.app.services.pick_open = Some(Box::new(move |_| {
            seen.set(seen.get() + 1);
            Box::pin(std::future::ready(None))
        }));
        assert!(h.app.preferences.ask_import_options, "asked by default");
        // A rectangle (4 lines) and a triangle (3 lines), so each file's curves can be told apart.
        let path = h.dir.join("plate.SvG").to_string_lossy().into_owned();
        let other = h.dir.join("wedge.svg").to_string_lossy().into_owned();
        std::fs::write(
            &path,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10"><rect width="20" height="10"/></svg>"#,
        )
        .unwrap();
        std::fs::write(
            &other,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10"><path d="M0 0 L10 0 L5 8 Z"/></svg>"#,
        )
        .unwrap();
        let placed = |h: &mut Harness, file: &str| -> Place {
            h.step(&json!({"until": {"dialog": "InsertDrawing"}})).unwrap();
            let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the SVG placement window is open") };
            assert_eq!(p.path, file);
            p.clone()
        };
        let curves = |h: &Harness| h.app.session.active_sketch.and_then(|id| h.app.session.doc.sketch(id).ok()).map_or(0, |s| s.curves.len());

        // An empty design, the file dropped on the window: File Open's placement, at the file's
        // own origin.
        h.app.home.open = false;
        let (before, design) = (h.app.session.doc.to_json(), h.app.session.document_id.clone());
        h.drop_files(egui::pos2(600.0, 400.0), vec![std::sync::Arc::new(Dropped(path.clone().into())) as egui::DroppedFileHandle]);
        let p = placed(&mut h, &path);
        assert_eq!((p.destination, p.align), (Destination::Open { from_home: false }, Align::Origin));
        assert_eq!((h.app.session.doc.to_json(), h.app.docs.count()), (before.clone(), 1), "the design is unchanged before OK");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none() && h.app.file_load.idle());
        assert_eq!((h.app.session.doc.to_json(), h.app.session.document_id.clone()), (before, design), "Cancel leaves it unchanged");
        h.app.drop_path(&path);
        placed(&mut h, &path);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert_eq!(h.app.session.doc.name, "plate");
        assert!(h.app.session.path.is_none() && h.app.session.is_dirty(), "a new, unsaved design");
        assert_eq!(h.app.session.world_state().unwrap().sketches[0].sketch.curves.len(), 4);

        // Home over an empty design: Cancel goes back to Home.
        h.app.run("file.new", json!({})).unwrap();
        h.app.home.open = true;
        h.app.drop_path(&path);
        let p = placed(&mut h, &path);
        assert_eq!(p.destination, Destination::Open { from_home: true });
        assert!(!h.app.home.open, "the window shows over the design area");
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none() && h.app.home.open, "Cancel goes back to Home");

        // Home over a design with a body: File Open's placement too, not an insert into the design
        // Home hides; Cancel goes back to Home and leaves the design unchanged.
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        h.settle();
        let before = h.app.session.doc.to_json();
        h.app.home.open = true;
        h.app.drop_path(&path);
        assert_eq!(placed(&mut h, &path).destination, Destination::Open { from_home: true });
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none() && h.app.home.open, "Cancel goes back to Home");
        assert_eq!(h.app.session.doc.to_json(), before, "the design Home hides is unchanged");

        // A design with a body and no sketch: Insert SVG's placement, about the drawing's middle;
        // OK puts the drawing in a new sketch on XY, as Insert SVG does.
        h.app.home.open = false;
        let features = h.app.session.doc.features.len();
        h.app.drop_path(&path);
        let p = placed(&mut h, &path);
        assert_eq!((p.destination, p.align), (Destination::Insert, Align::Middle));
        assert_eq!(h.app.session.doc.to_json(), before, "the design is unchanged before OK");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert_eq!(h.app.session.doc.features.len(), features + 1);
        let id = h.app.session.active_sketch.expect("the drawing's sketch is being edited");
        assert_eq!(h.app.session.model.state().sketch(id).unwrap().plane, cad_values::Plane::XY);
        assert_eq!(curves(&h), 4);

        // The sketch being edited, with a drawing tool on: the tool ends and the drawing goes into
        // that sketch.
        h.app.start("sketch.line");
        assert!(h.app.tool.is_some());
        h.app.drop_path(&other);
        let p = placed(&mut h, &other);
        assert_eq!(p.destination, Destination::Insert);
        assert!(h.app.tool.is_none(), "the drop ends the drawing tool, as Insert SVG does");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert_eq!((h.app.session.active_sketch, curves(&h)), (Some(id), 7));

        // Two files in one drop: each goes in as drawn, into the sketch being edited.
        h.app.drop_paths(&[path.clone(), other.clone()]);
        h.settle();
        assert!(h.app.dialog.is_none() && h.app.insert_read.is_none(), "no placement for a drop of several files");
        assert_eq!((h.app.session.active_sketch, curves(&h)), (Some(id), 14));

        // The host's Open dialog was never shown for a drop; Insert SVG shows it again.
        assert_eq!(asked.get(), 0);
        h.app.start("sketch.insert_svg");
        assert_eq!(asked.get(), 1, "a later Insert SVG asks for its file");
    }

    /// The Canvas tool holds one picture, so a drop of several names the ones it does not place
    /// instead of leaving them out without a word.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_drop_of_several_pictures_names_the_ones_not_placed() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let file = |name: &str| h.dir.join(name).to_string_lossy().into_owned();
        let paths = [file("front.png"), file("side.jpg"), file("top.jpeg")];
        h.app.drop_paths(&paths);
        h.settle();
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("canvas.insert"));
        let (said, error) = h.app.status.as_ref().map(|s| (s.0.clone(), s.2)).expect("a message");
        assert!(error && said.contains("front.png, side.jpg") && said.contains("top.jpeg"), "{said}");

        // One picture says nothing of the kind.
        h.app.status = None;
        h.app.drop_path(&paths[0]);
        h.settle();
        assert!(h.app.status.as_ref().is_none_or(|s| !s.2), "{:?}", h.app.status);
    }

    /// A file dropped while an earlier dropped SVG is read for its placement window, or placed in
    /// it, is refused with a message naming that SVG: going in, it could open a design or start a
    /// sketch and so cancel the placement. Once the SVG is placed or cancelled, a drop goes in
    /// again, here as a placement of its own, as it does once its read is cancelled. A feature
    /// editor still opening keeps the drop's direct import (#34522).
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_drop_is_refused_while_a_dropped_svg_is_placed() {
        use crate::dialogs::Kind;
        use crate::dialogs_insert_drawing::Destination;
        use crate::scenario::Harness;

        let mut h = Harness::new();
        h.app.home.open = false;
        let path = h.dir.join("plate.svg").to_string_lossy().into_owned();
        let other = h.dir.join("wedge.svg").to_string_lossy().into_owned();
        std::fs::write(
            &path,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10"><rect width="20" height="10"/></svg>"#,
        )
        .unwrap();
        std::fs::write(
            &other,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10"><path d="M0 0 L10 0 L5 8 Z"/></svg>"#,
        )
        .unwrap();
        let placed = |h: &mut Harness, file: &str| -> Destination {
            h.step(&json!({"until": {"dialog": "InsertDrawing"}})).unwrap();
            let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the SVG placement window is open") };
            assert_eq!(p.path, file);
            p.destination
        };
        let refused = |h: &mut Harness| {
            h.app.status = None;
            let before = h.app.session.doc.to_json();
            h.app.drop_path(&other);
            let expected = tr!("ui.drop_finish_svg_placement", placing = "plate.svg");
            assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| *text == expected && *error), "{:?}", h.app.status);
            assert!(h.app.file_load.idle(), "the refused file is not read");
            assert_eq!(h.app.session.doc.to_json(), before);
        };
        let curves = |h: &Harness| h.app.session.active_sketch.and_then(|id| h.app.session.doc.sketch(id).ok()).map_or(0, |s| s.curves.len());

        // An empty design: refused while the first file is read; once it is cancelled, the second
        // gets its own window.
        h.app.drop_path(&path);
        assert!(h.app.insert_read.is_some(), "the first file is being read for its placement");
        refused(&mut h);
        assert_eq!(placed(&mut h, &path), Destination::Open { from_home: false });
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        h.app.drop_path(&other);
        assert_eq!(placed(&mut h, &other), Destination::Open { from_home: false });
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert_eq!(h.app.session.doc.name, "wedge");
        assert_eq!(h.app.session.world_state().unwrap().sketches[0].sketch.curves.len(), 3);

        // A design with a body and no sketch: refused while the first window is open; after its OK
        // made a sketch, the second goes into that sketch.
        h.app.run("file.new", json!({})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        h.settle();
        h.app.drop_path(&path);
        assert_eq!(placed(&mut h, &path), Destination::Insert);
        refused(&mut h);
        assert_eq!(h.app.session.active_sketch, None);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        let id = h.app.session.active_sketch;
        assert!(id.is_some());
        h.app.drop_path(&other);
        assert_eq!(placed(&mut h, &other), Destination::Insert);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert_eq!((h.app.session.active_sketch, curves(&h)), (id, 7));

        // With "Keep work when switching designs" on, the window put aside with its design is
        // still the dropped one when that design is shown again.
        h.app.preferences.keep_work_on_tab_switch = true;
        h.app.drop_path(&path);
        placed(&mut h, &path);
        crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none() && crate::dialogs_insert_drawing::dropped_placing(&h.app).is_none(), "the other design has none");
        crate::documents::switch(&mut h.app, 0);
        h.frames(2);
        assert_eq!(placed(&mut h, &path), Destination::Insert, "the window is back with its design");
        refused(&mut h);
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();

        // A placement started from the menu is not a dropped one: no drop is refused for it.
        h.step(&json!({"choose_file": other})).unwrap();
        h.app.start("sketch.insert_svg");
        assert_eq!(placed(&mut h, &other), Destination::Insert);
        assert_eq!(crate::dialogs_insert_drawing::dropped_placing(&h.app), None);
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();

        // A dropped read cancelled from the operations panel refuses nothing while its worker
        // finishes: the next drop replaces it with a placement of its own.
        h.app.run("file.new", json!({})).unwrap();
        h.app.drop_path(&path);
        h.app.insert_read.as_mut().expect("the first file is being read").cancel();
        assert_eq!(crate::dialogs_insert_drawing::dropped_placing(&h.app), None);
        h.app.drop_path(&other);
        assert_eq!(placed(&mut h, &other), Destination::Open { from_home: false });
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();

        // A feature editor still opening: the drop does not start a placement it could replace.
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        h.settle();
        let feature = h.app.session.doc.features[0].id;
        h.app.prepare_feature_edit(feature, 0, None);
        assert!(h.app.pending_feature_edit.is_some());
        h.app.drop_path(&path);
        assert!(h.app.insert_read.is_none() && h.app.dialog.is_none(), "no placement while the editor opens");
        assert!(!h.app.file_load.idle(), "the file goes in directly, as before");
        assert_eq!(crate::dialogs_insert_drawing::dropped_placing(&h.app), None);
    }

    #[test]
    fn point_cloud_insert_keeps_all_options_on_the_worker_request() {
        let mut request = Request::new("scan.PLY", Kind::Insert);
        request.options =
            json!({"units": "m", "max_points": 1000, "color_by": "height", "height_range": [1, 20], "name": "Scan"}).as_object().unwrap().clone();
        let (command, params) = request.command();
        assert_eq!(command, "pointcloud.insert");
        assert_eq!(
            params,
            json!({"path": "scan.PLY", "units": "m", "max_points": 1000, "color_by": "height", "height_range": [1, 20], "name": "Scan"})
        );
    }

    /// A plugin import's row shows the plugin's own last step and percent with the time so far, and
    /// before the plugin reports one, that it is importing.
    #[test]
    fn a_plugin_import_shows_the_plugins_own_step_and_percent() {
        let mut h = crate::scenario::Harness::new();
        let mut running = |progress: Arc<Progress>| {
            let (_tx, rx) = std::sync::mpsc::channel();
            h.app.file_load.running = Some(Running {
                request: Request::new("part.sldprt", Kind::Open),
                base: h.app.session.doc.clone(),
                base_revision: h.app.session.revision,
                before: Vec::new(),
                rx,
                phase: Arc::new(AtomicU8::new(0)),
                progress,
                preview_rx: None,
                preview: None,
                partial_rx: None,
                built: None,
                provisional: Default::default(),
                staged: None,
                ready: None,
                sketch: None,
                waiting_since: None,
            });
            h.app.file_load.operations().remove(0)
        };

        let progress = Arc::new(Progress::default());
        solidcraft_engine::doc::progress::watch(progress.clone(), || {
            solidcraft_engine::doc::progress::importer_stage(Some(("Dutchman", false)));
        });
        let row = running(progress.clone());
        let status = row.importer_status.expect("a running importer has a status");
        assert_eq!(status.text, "Importing with Dutchman…");
        assert_eq!(status.fraction, None);

        solidcraft_engine::doc::progress::watch(progress.clone(), || {
            solidcraft_engine::doc::progress::item(Some(("Rebuilding feature 3 of 12", 25, 100)));
        });
        let row = running(progress);
        let status = row.importer_status.expect("a running importer has a status");
        assert_eq!(status.text, "Dutchman: Rebuilding feature 3 of 12");
        assert_eq!(status.fraction, Some((25, 100)));
        assert!(status.elapsed.ends_with("so far"), "{}", status.elapsed);
        assert_eq!(row.steps, Some((25, 100)));
        assert!(row.percent);
        assert!(row.text.is_some_and(|t| t.ends_with("so far")));
    }

    /// The time a plugin import has taken reads as a clock: minutes and seconds, hours only once there are some.
    #[test]
    fn the_time_so_far_reads_as_a_clock() {
        assert_eq!(clock(7), "0:07");
        assert_eq!(clock(754), "12:34");
        assert_eq!(clock(3723), "1:02:03");
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn sheet_batch_fixture(folder: &std::path::Path, format: &'static str) -> (Session, SheetBatch) {
        let mut session = Session::default();
        session.execute("solid.box", &json!({"length": 40, "width": 20, "height": 3})).unwrap();
        session.execute("drawing.create", &json!({})).unwrap();
        for n in 2..=3 {
            session
                .execute("drawing.sheet.add", &json!({"name": format!("Sheet {n}"), "size": {"standard": "a4"}, "orientation": "landscape"}))
                .unwrap();
        }
        session.execute("drawing.sheet.set", &json!({"sheet": "Sheet 2", "dpi": 50})).unwrap();
        session.execute("drawing.sheet.set", &json!({"sheet": "Sheet 3", "dpi": 75})).unwrap();
        let drawing = session.drawing("test").unwrap();
        let files = drawing
            .sheets
            .iter()
            .enumerate()
            .map(|(i, sheet)| (sheet.id, folder.join(format!("{}.{}", i + 1, format)).to_string_lossy().into_owned()))
            .collect();
        let batch = SheetBatch { drawing: drawing.id, format, files, stamp: None, lines: Default::default() };
        (session, batch)
    }

    /// Independent check command gives the findings for every sheet, including the unselected one.
    #[cfg(not(target_arch = "wasm32"))]
    fn batch_outside_findings(session: &mut Session, batch: &SheetBatch) -> std::collections::BTreeMap<u64, Vec<Value>> {
        for (sheet, _) in &batch.files {
            let view = session
                .execute(
                    "drawing.view.base",
                    &json!({"sheet": solidcraft_engine::doc::ids::encode(*sheet), "scale": "1:2", "position_mm": [100, 100]}),
                )
                .unwrap()["view"]
                .clone();
            session.execute("drawing.view.edit", &json!({"view": view, "set": {"place": {"at": [-500, 150]}}})).unwrap();
        }
        batch
            .files
            .iter()
            .map(|(sheet, _)| {
                let checked = session.execute("drawing.check", &json!({"sheet": solidcraft_engine::doc::ids::encode(*sheet)})).unwrap();
                let findings: Vec<_> =
                    checked["findings"].as_array().unwrap().iter().filter(|finding| finding["kind"] == "outside_sheet").cloned().collect();
                assert!(!findings.is_empty());
                (*sheet, findings)
            })
            .collect()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn assert_batch_replies(reply: &Value, batch: &SheetBatch, expected: &std::collections::BTreeMap<u64, Vec<Value>>) {
        let exports = reply["exports"].as_array().unwrap();
        assert_eq!(exports.len(), batch.files.len());
        let mut all = Vec::new();
        for (export, (sheet, path)) in exports.iter().zip(&batch.files) {
            assert_eq!(export["sheet"], solidcraft_engine::doc::ids::encode(*sheet));
            assert_eq!(export["path"], *path);
            let bytes = std::fs::read(path).unwrap();
            assert_eq!(export["bytes"], bytes.len());
            match batch.format {
                "svg" => assert!(std::str::from_utf8(&bytes).unwrap().trim_end().ends_with("</svg>")),
                "png" => assert!(bytes.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82])),
                _ => panic!("fixture uses SVG or PNG"),
            }
            assert_eq!(export["outside_sheet"], json!(expected[sheet]));
            all.extend(expected[sheet].clone());
        }
        assert_eq!(reply["outside_sheet"], json!(all));
    }

    /// Exercise the real response and status landing without starting another worker.
    #[cfg(not(target_arch = "wasm32"))]
    fn land_batch_for_test(h: &mut crate::scenario::Harness, batch: &SheetBatch, job: Job, progress: Arc<Progress>) -> Value {
        let mut request =
            Request::sheet_batch(&h.dir.to_string_lossy(), batch.drawing, batch.format, batch.files.clone(), batch.stamp, batch.lines.clone());
        let (sender, response) = std::sync::mpsc::channel();
        request.reply = Some(sender);
        let before = h.app.session.doc.clone();
        let running = Running {
            request,
            base: before.clone(),
            base_revision: h.app.session.revision,
            before: Vec::new(),
            rx: std::sync::mpsc::channel().1,
            phase: Arc::new(AtomicU8::new(0)),
            progress,
            preview_rx: None,
            preview: None,
            partial_rx: None,
            built: None,
            provisional: Provisional::default(),
            staged: None,
            ready: Some(job),
            sketch: None,
            waiting_since: None,
        };
        land_now(&mut h.app, running);
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        response.try_recv().unwrap()
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn selected_sheet_pngs_keep_their_own_resolutions_and_preflight_file_conflicts() {
        let mut h = crate::scenario::Harness::new();
        let (mut session, mut batch) = sheet_batch_fixture(&h.dir, "png");
        let findings = batch_outside_findings(&mut session, &batch);
        batch.files.remove(0);
        let kept = h.dir.join("3.png");
        std::fs::write(&kept, b"existing file").unwrap();
        let progress = Arc::new(Progress::default());
        let failure = compute_sheet_batch(session.scratch_as_shown(), &batch, None, &progress).err().unwrap();
        assert!(failure.text.contains("0 of 2") && failure.text.contains("destination already exists"), "{}", failure.text);
        assert_eq!(failure.partial_result, Some(json!({"exports": [], "outside_sheet": []})), "no sheet was committed");
        assert!(!h.dir.join("2.png").exists(), "a known conflict stops the batch before the first file");
        assert_eq!(std::fs::read(&kept).unwrap(), b"existing file");
        std::fs::remove_file(&kept).unwrap();
        let made = compute_sheet_batch(session, &batch, None, &progress).unwrap();
        assert_batch_replies(&made.result, &batch, &findings);
        assert_eq!(crate::drawing_workspace::export::outside_count(&made.result["outside_sheet"]), 2);
        let response = land_batch_for_test(&mut h, &batch, Ok(made), progress);
        assert_eq!(response["ok"], true);
        assert_batch_replies(&response["result"], &batch, &findings);
        let status = &h.app.status.as_ref().unwrap().0;
        assert!(status.ends_with("2 objects lie outside the sheet."), "{status}");
        // A4 landscape at 50 and 75 dpi. The grid rounds up each size to cover the paper.
        for (name, size) in [("2.png", [585, 414]), ("3.png", [877, 621])] {
            let png = std::fs::read(h.dir.join(name)).unwrap();
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
            assert_eq!([16, 20].map(|i| u32::from_be_bytes(png[i..i + 4].try_into().unwrap())), size);
        }
        assert!(!h.dir.join("1.png").exists());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_selected_sheet_batch_keeps_completed_files_when_a_later_export_fails_or_is_cancelled() {
        for cancel in [false, true] {
            let mut h = crate::scenario::Harness::new();
            let (mut session, batch) = sheet_batch_fixture(&h.dir, "svg");
            let findings = batch_outside_findings(&mut session, &batch);
            let progress = Arc::new(Progress::default());
            let stop = progress.clone();
            let second = batch.files[1].1.clone();
            session.set_command_check(Some(Arc::new(move |id, params, _| {
                if id == "drawing.export" && params["path"].as_str() == Some(second.as_str()) {
                    if cancel {
                        stop.cancel();
                    }
                    return Err("synthetic export refusal".into());
                }
                Ok(())
            })));
            let failure = compute_sheet_batch(session, &batch, None, &progress).err().unwrap();
            let expected = if cancel { "Export canceled" } else { "synthetic export refusal" };
            assert!(failure.text.contains("1 of 3") && failure.text.contains(expected), "{}", failure.text);
            assert!(std::fs::read_to_string(h.dir.join("1.svg")).unwrap().contains("<svg"));
            assert!(!h.dir.join("2.svg").exists());
            assert!(!h.dir.join("3.svg").exists());
            let written = SheetBatch {
                drawing: batch.drawing,
                format: batch.format,
                files: batch.files[..1].to_vec(),
                stamp: batch.stamp,
                lines: batch.lines.clone(),
            };
            assert_batch_replies(failure.partial_result.as_ref().unwrap(), &written, &findings);
            let original_error = failure.text.clone();
            let response = land_batch_for_test(&mut h, &batch, Err(failure), progress);
            assert_eq!(response["ok"], false, "a partial batch is not a successful complete export");
            assert_eq!(response["error"], original_error);
            assert!(response.get("result").is_none());
            assert_batch_replies(&response["partial_result"], &written, &findings);
            assert_eq!(h.app.status.as_ref().unwrap().0, format!("{original_error} Objects outside the sheet: 1."));
        }
    }

    #[test]
    fn an_export_keeps_frames_alive_and_never_adopts_a_worker_document() {
        // The view DXF and a sheet written to a file go the same way.
        for kind in [Kind::ExportDxf, Kind::ExportSheet] {
            let mut h = crate::scenario::Harness::new();
            // The card's Cancel (Preferences > Wait for files).
            h.app.preferences.file_operations_wait = true;
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            h.frames(3);
            let base = h.app.session.doc.clone();
            let undo = h.app.session.undo.len();
            let cam = h.app.cam;
            let progress = Arc::new(Progress::default());
            solidcraft_engine::doc::progress::watch(progress.clone(), || {
                solidcraft_engine::kernel::watch::current().unwrap().progress("dxf_occlusion", 64, 128);
            });
            let (tx, rx) = std::sync::mpsc::channel();
            h.app.file_load.running = Some(Running {
                request: Request::new("drawing.dxf", kind.clone()),
                base: base.clone(),
                base_revision: h.app.session.revision,
                before: Vec::new(),
                rx,
                phase: Arc::new(AtomicU8::new(0)),
                progress: progress.clone(),
                preview_rx: None,
                preview: None,
                partial_rx: None,
                built: None,
                provisional: Default::default(),
                staged: None,
                ready: None,
                sketch: None,
                waiting_since: None,
            });
            // No worker result is available: drawing a frame must not wait for one.
            h.frames(4);
            assert!(h.app.file_load.busy());
            let at = crate::scenario::handle_at("file_loading:cancel").unwrap();
            let (request, _reply) = crate::control::ControlRequest::new("ui.click", json!({"x":at.x,"y":at.y}));
            let _ = crate::control::handle(&mut h.app, &h.ctx, &request);
            h.frames(4);
            assert!(progress.is_cancelled());
            // Cancel says which export it stopped.
            let said = if kind == Kind::ExportDxf { "DXF export" } else { "Sheet export" };
            assert!(h.app.status.as_ref().is_some_and(|s| s.0.starts_with(said)), "{:?}", h.app.status);
            tx.send(Err("DXF export cancelled".into())).unwrap();
            h.frames(2);
            assert!(h.app.file_load.idle());
            assert!(Arc::ptr_eq(&base, &h.app.session.doc));
            assert_eq!(h.app.session.undo.len(), undo);
            assert_eq!(h.app.cam, cam);

            // The success path is equally read-only, even if the worker has another session.
            let mut other = solidcraft_engine_app::session();
            other.execute("file.new", &json!({"name":"Worker must not replace the current design"})).unwrap();
            let mut request = Request::new("drawing.dxf", kind.clone());
            let (reply_tx, reply_rx) = std::sync::mpsc::channel();
            request.reply = Some(reply_tx);
            let (tx, rx) = std::sync::mpsc::channel();
            h.app.file_load.running = Some(Running {
                request,
                base: base.clone(),
                base_revision: h.app.session.revision,
                before: Vec::new(),
                rx,
                phase: Arc::new(AtomicU8::new(0)),
                progress: Arc::new(Progress::default()),
                preview_rx: None,
                preview: None,
                partial_rx: None,
                built: None,
                provisional: Default::default(),
                staged: None,
                ready: None,
                sketch: None,
                waiting_since: None,
            });
            tx.send(Ok(Made { session: other, result: json!({"visible":12}), thumbnail: false, configurations: None })).unwrap();
            h.frames(2);
            assert_eq!(reply_rx.try_recv().unwrap()["result"]["visible"], 12);
            assert!(Arc::ptr_eq(&base, &h.app.session.doc));
            assert_eq!(h.app.session.undo.len(), undo);
            assert_eq!(h.app.cam, cam);

            // An export dropped while it runs (the window closing) stops its worker.
            let progress = Arc::new(Progress::default());
            drop(Running {
                request: Request::new("drawing.dxf", kind.clone()),
                base: base.clone(),
                base_revision: h.app.session.revision,
                before: Vec::new(),
                rx: std::sync::mpsc::channel().1,
                phase: Arc::new(AtomicU8::new(0)),
                progress: progress.clone(),
                preview_rx: None,
                preview: None,
                partial_rx: None,
                built: None,
                provisional: Default::default(),
                staged: None,
                ready: None,
                sketch: None,
                waiting_since: None,
            });
            assert!(progress.is_cancelled());
        }
    }

    #[test]
    fn sheet_exports_to_a_file_or_reply_run_off_the_window_thread() {
        for (options, expected_path) in
            [(json!({"sheet": "Sheet 1", "format": "svg"}), ""), (json!({"sheet": "Sheet 1", "format": "dxf", "path": "sheet.dxf"}), "sheet.dxf")]
        {
            let mut app = SolveApp::new(Session::default(), Default::default());
            let (request, _reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": "drawing.export", "params": options}));
            assert!(control(&mut app, request).is_none());
            let running = app.file_load.running.as_ref().expect("sheet export worker");
            assert_eq!(running.request.kind, Kind::ExportSheet);
            assert_eq!(running.request.path, expected_path);
            assert_eq!(running.request.command(), ("drawing.export", options));
        }
    }

    #[test]
    fn cancelling_a_sheet_export_discards_an_inline_result_that_is_ready() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let (request, reply) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({"command": "drawing.export", "params": {"sheet": "Sheet 1", "format": "svg"}}),
        );
        assert!(control(&mut app, request).is_none());
        let running = app.file_load.running.as_mut().unwrap();
        let key = format!("file:{}", running.request.serial);
        let (worker, result) = std::sync::mpsc::channel();
        running.rx = result;
        worker
            .send(Ok(Made { session: solidcraft_engine_app::session(), result: json!({"svg": "<svg/>"}), thumbnail: false, configurations: None }))
            .unwrap();
        crate::operations::control(&mut app, &json!({"cancel": key})).unwrap();
        tick(&mut app, &crate::fonts::test_context());
        assert_eq!(reply.try_recv().unwrap(), json!({"ok": false, "error": "file operation cancelled"}));
        assert!(app.file_load.idle());
    }

    /// A deferred drawing exported by the worker keeps the lines from its last update.
    #[test]
    fn a_held_deferred_sheet_exports_the_same_lines_to_a_file_and_reply() {
        let dir = std::env::temp_dir().join(format!("solidcraft-held-sheet-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sheet.svg").to_string_lossy().into_owned();
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.file_operations_wait = false;
        let run = |app: &mut SolveApp, id: &str, p: Value| app.session.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        run(&mut app, "solid.box", json!({"length": 100, "width": 50, "height": 20}));
        let drawing = run(&mut app, "drawing.create", json!({}))["id"].clone();
        let front = run(&mut app, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:2", "position_mm": [150, 150]}));
        run(&mut app, "drawing.view.projected", json!({"parent": front["view"], "side": "above"}));
        run(&mut app, "drawing.set", json!({"updates": "deferred"}));
        run(&mut app, "drawing.update", json!({}));
        let svg = json!({"sheet": "Sheet 1", "format": "svg"});
        run(&mut app, "drawing.export", svg.clone());
        run(&mut app, "drawing.close", json!({}));
        let block = app.session.doc.features[0].id;
        run(&mut app, "timeline.edit", json!({"feature": block.to_string(), "set": {"height": 40}}));
        run(&mut app, "drawing.open", json!({"drawing": drawing}));
        let at_once = run(&mut app, "drawing.export", svg);
        assert_eq!(at_once["out_of_date"].as_array().map(Vec::len), Some(2), "held: {at_once}");
        for options in [json!({"sheet": "Sheet 1", "format": "svg", "path": path}), json!({"sheet": "Sheet 1", "format": "svg"})] {
            let request = json!({"command": "drawing.export", "params": options});
            let (request, reply) = crate::control::ControlRequest::new("engine.execute", request);
            assert!(control(&mut app, request).is_none());
            if options.get("path").is_none() {
                // A newer revision must not restart an export that already has its snapshot.
                app.session.revision += 1;
            }
            for _ in 0..5000 {
                if app.file_load.running.is_none() {
                    break;
                }
                tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let reply = reply.try_recv().expect("the export finished");
            assert_eq!(reply["ok"], true, "{reply}");
            assert_eq!(reply["result"]["out_of_date"], at_once["out_of_date"]);
            assert!(app.file_load.idle());
            if options.get("path").is_none() {
                assert_eq!(reply["result"]["svg"], at_once["svg"]);
            }
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), at_once["svg"].as_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_result_and_preview_cannot_overwrite_a_newer_design() {
        for (insert, change_document) in [(false, true), (true, true), (false, false)] {
            let mut app = SolveApp::new(Session::default(), Default::default());
            // As it always did with the design waiting for the file: a newer design isn't replaced.
            app.preferences.file_operations_wait = true;
            let base = app.session.doc.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            let (preview_tx, preview_rx) = std::sync::mpsc::channel();
            let picture = egui::ColorImage::new([2, 2], vec![egui::Color32::RED; 4]);
            preview_tx.send(crate::ui_kit::PreviewImage { picture, shadow: None }).unwrap();
            app.file_load.running = Some(Running {
                request: Request::new("old.solidcraft", if insert { Kind::Insert } else { Kind::Open }),
                base,
                base_revision: app.session.revision,
                before: Vec::new(),
                rx,
                phase: Arc::new(AtomicU8::new(0)),
                progress: Arc::new(Progress::default()),
                preview_rx: Some(preview_rx),
                preview: None,
                partial_rx: None,
                built: None,
                provisional: Default::default(),
                staged: None,
                ready: None,
                sketch: None,
                waiting_since: None,
            });
            if change_document {
                app.session.execute("file.new", &serde_json::json!({"name":"Newer design"})).unwrap();
            } else {
                // An edit and undo can return to the original Arc; the generation still changed.
                app.session.revision += 1;
            }
            let newer = app.session.doc.clone();
            tick(&mut app, &crate::fonts::test_context());
            assert!(app.file_load.running.as_ref().unwrap().preview.is_none());
            tx.send(Ok(Made { session: solidcraft_engine_app::session(), result: Value::Null, thumbnail: false, configurations: None })).unwrap();
            tick(&mut app, &crate::fonts::test_context());
            assert!(Arc::ptr_eq(&newer, &app.session.doc));
            assert!(app.status.as_ref().unwrap().0.contains("discarded"));
        }
    }

    /// A design whose file keeps a model cache another build computed shows that model at once,
    /// view only, in a tab of its own; the rebuilt design takes that same tab the moment it is
    /// ready, with the view the person turned it to, also while another tab is shown. Cancelled,
    /// the tab goes with the open.
    #[test]
    fn a_stale_cache_shows_the_saved_model_until_the_rebuilt_design_takes_its_tab() {
        crate::i18n::install();
        let ctx = crate::fonts::test_context();
        for (cancel, behind) in [(false, false), (false, true), (true, false)] {
            let mut app = SolveApp::new(Session::default(), Default::default());
            app.session.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
            let part = || {
                let mut part = solidcraft_engine_app::session();
                part.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
                part.path = Some("part.sc".into());
                part
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let (stale_tx, stale_rx) = std::sync::mpsc::channel();
            let progress = Arc::new(Progress::default());
            app.file_load.running = Some(Running {
                request: Request::new("part.sc", Kind::Open),
                base: app.session.doc.clone(),
                base_revision: app.session.revision,
                before: Vec::new(),
                rx,
                phase: Arc::new(AtomicU8::new(0)),
                progress: progress.clone(),
                preview_rx: None,
                preview: None,
                partial_rx: None,
                built: None,
                provisional: Provisional { rx: Some(stale_rx), tab: None },
                staged: None,
                ready: None,
                sketch: None,
                waiting_since: None,
            });
            let mut saved = part();
            saved.provisional = true;
            saved.read_only = true;
            stale_tx.send(saved).unwrap();
            tick(&mut app, &ctx);
            assert_eq!(app.docs.count(), 2, "the saved model is shown in a tab of its own at once");
            assert!(app.session.provisional && app.session.read_only);
            let status = app.status.clone().unwrap_or_default().0;
            assert!(status.starts_with("Rebuilding") && !status.contains("view only"), "{status}");
            let tab = app.docs.current_tab();
            // An edit asked for meanwhile is not refused: it waits for the rebuild, in order.
            let waits = app.run("solid.box", json!({"corner": [20, 0, 0], "length": 1, "width": 1, "height": 1, "operation": "new_body"})).unwrap();
            assert_eq!(waits["waiting_for_rebuild"], true, "{waits}");
            assert_eq!(app.rebuild_queue.len(), 1);
            app.cam.yaw += 0.5;
            let turned = app.cam;
            if cancel {
                progress.cancel();
            }
            let first = app.docs.active.saturating_sub(1);
            if behind {
                crate::documents::switch(&mut app, first);
                assert!(!app.session.provisional);
            }
            tx.send(Ok(Made { session: part(), result: json!({"path": "part.sc"}), thumbnail: false, configurations: None })).unwrap();
            tick(&mut app, &ctx);
            assert!(app.file_load.idle());
            if cancel {
                assert_eq!(app.docs.count(), 1, "a cancelled open leaves no saved model behind");
                assert!(!app.session.provisional);
                assert!(app.rebuild_queue.is_empty(), "what waited for a tab that closed is dropped");
                assert_eq!(app.session.model.state().bodies.len(), 1);
                continue;
            }
            assert_eq!(app.docs.count(), 2, "the rebuilt design takes the same tab");
            if behind {
                assert!(app.status.clone().unwrap_or_default().0.ends_with("is rebuilt."));
                assert!(crate::documents::select_tab(&mut app, tab), "the tab is still there");
            }
            assert_eq!(app.docs.current_tab(), tab);
            tick(&mut app, &ctx);
            assert!(!app.session.provisional && !app.session.read_only);
            assert!(app.rebuild_queue.is_empty());
            assert_eq!(app.session.model.state().bodies.len(), 2, "the edit that waited ran on the rebuilt design");
            assert_eq!(app.session.path.as_deref(), Some("part.sc"));
            assert_eq!(app.cam, turned, "the view the person turned stays");
            if !behind {
                assert!(app.pending_fit.is_none(), "the next layout must keep the preview camera");
            }
            assert!(app.run("solid.box", json!({"length": 1, "width": 1, "height": 1, "operation": "new_body"})).is_ok());
        }
    }

    /// The two statuses of a rebuild that shows the saved model first name the design. A design
    /// named like an English engine sentence keeps its name in German, in the tab shown and in
    /// the tab behind.
    #[cfg(unix)]
    #[test]
    fn german_provisional_statuses_keep_a_stitch_diagnostic_design_name() {
        crate::i18n::install();
        let ctx = crate::fonts::test_context();
        let _language = solidcraft_ui_text::scope("de");
        let sentence = "Stitch result `A` remains open (boundary edges: 2).";
        let stitch = crate::i18n::tr_diagnostic(sentence);
        assert_ne!(stitch, sentence, "the sample is a known engine sentence");
        for behind in [false, true] {
            let mut app = SolveApp::new(Session::default(), Default::default());
            app.preferences.language = "de".into();
            app.session.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
            let part = || {
                let mut part = solidcraft_engine_app::session();
                part.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
                part.doc_mut().name = sentence.into();
                part.path = Some("part.sc".into());
                part
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let (stale_tx, stale_rx) = std::sync::mpsc::channel();
            app.file_load.running = Some(Running {
                request: Request::new("part.sc", Kind::Open),
                base: app.session.doc.clone(),
                base_revision: app.session.revision,
                before: Vec::new(),
                rx,
                phase: Arc::new(AtomicU8::new(0)),
                progress: Arc::new(Progress::default()),
                preview_rx: None,
                preview: None,
                partial_rx: None,
                built: None,
                provisional: Provisional { rx: Some(stale_rx), tab: None },
                staged: None,
                ready: None,
                sketch: None,
                waiting_since: None,
            });
            let mut saved = part();
            saved.provisional = true;
            saved.read_only = true;
            stale_tx.send(saved).unwrap();
            tick(&mut app, &ctx);
            let status = status_line(&app);
            assert_eq!(status, tr!("file_load.provisional_waits", name = sentence), "{status}");
            assert!(!status.contains(&stitch), "{status}");
            if behind {
                let first = app.docs.active.saturating_sub(1);
                crate::documents::switch(&mut app, first);
                tx.send(Ok(Made { session: part(), result: json!({"path": "part.sc"}), thumbnail: false, configurations: None })).unwrap();
                tick(&mut app, &ctx);
                let status = status_line(&app);
                assert_eq!(status, tr!("file_load.provisional_done", name = sentence), "{status}");
                assert!(!status.contains(&stitch), "{status}");
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn provisional_picture_renders_without_adopting_cached_meshes() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let preview = solidcraft_engine::io::DesignPreview {
            meshes: vec![solidcraft_engine::doc::MeshData {
                name: "Saved triangle".into(),
                positions: vec![0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0].into(),
                triangles: vec![0, 1, 2].into(),
                color: Some([0.8, 0.2, 0.1]),
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
            ..Default::default()
        };
        let picture = saved_picture(preview).unwrap().picture;
        assert_eq!(picture.resolution(), solidcraft_engine::thumbnail::SIZE);
        assert!(picture.pixels().iter().any(|p| u16::from(p.r()) > u16::from(p.g()) * 2));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn repeated_large_preview_triangles_are_a_cache_miss_before_drawing() {
        let preview = solidcraft_engine::io::DesignPreview {
            meshes: vec![solidcraft_engine::doc::MeshData {
                name: "Hostile overdraw".into(),
                positions: vec![0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0].into(),
                triangles: (0..10_000).flat_map(|_| [0, 1, 2]).collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
            ..Default::default()
        };
        assert!(saved_picture(preview).is_none());
    }
    #[test]
    fn failed_import_keeps_the_current_document() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let old = app.session.doc.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Err("bad STEP".into())).unwrap();
        app.file_load.running = Some(Running {
            request: Request::new("bad.step", Kind::Insert),
            base: old.clone(),
            base_revision: app.session.revision,
            before: Vec::new(),
            rx,
            phase: Arc::new(AtomicU8::new(0)),
            progress: Arc::new(Progress::default()),
            preview_rx: None,
            preview: None,
            partial_rx: None,
            built: None,
            provisional: Default::default(),
            staged: None,
            ready: None,
            sketch: None,
            waiting_since: None,
        });
        tick(&mut app, &crate::fonts::test_context());
        assert!(Arc::ptr_eq(&app.session.doc, &old));
        assert!(!app.file_load.busy());
        assert!(app.status.as_ref().unwrap().0.contains("bad STEP"));
    }
    #[test]
    fn cancelling_disconnects_late_results_and_answers_queued_callers() {
        for finished in [false, true] {
            let mut app = SolveApp::new(Session::default(), Default::default());
            let old = app.session.doc.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            let (reply_tx, reply_rx) = std::sync::mpsc::channel();
            let mut request = Request::new("cancelled.step", Kind::Insert);
            request.reply = Some(reply_tx);
            let progress = Arc::new(Progress::default());
            app.file_load.running = Some(Running {
                request,
                base: old.clone(),
                base_revision: app.session.revision,
                before: Vec::new(),
                rx,
                phase: Arc::new(AtomicU8::new(0)),
                progress: progress.clone(),
                preview_rx: None,
                preview: None,
                partial_rx: None,
                built: None,
                provisional: Default::default(),
                staged: None,
                ready: None,
                sketch: None,
                waiting_since: None,
            });
            let (queued_tx, queued_rx) = std::sync::mpsc::channel();
            let mut queued = Request::new("queued.step", Kind::Open);
            queued.reply = Some(queued_tx);
            app.file_load.queued.push_back(queued);
            let mut computed = solidcraft_engine_app::session();
            computed.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
            let made = Ok(Made { session: computed, result: Value::Null, thumbnail: false, configurations: None });
            // Both races: the result was queued before Cancel, or arrives afterwards.
            let late = if finished {
                tx.send(made).unwrap();
                None
            } else {
                Some(made)
            };
            app.file_load.cancel();
            assert!(progress.is_cancelled());
            assert!(app.file_load.idle());
            for reply in [&reply_rx, &queued_rx] {
                assert_eq!(reply.try_recv().unwrap(), json!({"ok":false,"error":"file operation cancelled"}));
                assert!(reply.try_recv().is_err(), "each caller is answered once");
            }
            app.session.execute("solid.box", &json!({"length":20,"width":20,"height":20})).unwrap();
            let newer = app.session.doc.clone();
            if let Some(late) = late {
                assert!(tx.send(late).is_err(), "the old worker cannot reach the next operation");
            }
            tick(&mut app, &crate::fonts::test_context());
            assert!(Arc::ptr_eq(&newer, &app.session.doc));
        }
    }

    #[test]
    fn a_staged_step_body_selection_plans_only_the_selected_body() {
        let dir = std::env::temp_dir().join(format!("solidcraft-staged-step-selection-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("boxes.step").to_string_lossy().into_owned();
        let mut source = solidcraft_engine_app::session();
        for x in [0, 20] {
            source.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        source.execute("file.export", &json!({"path": path})).unwrap();

        let ctx = crate::fonts::test_context();
        for kind in [Kind::Open, Kind::Insert] {
            let mut app = SolveApp::new(Session::default(), Default::default());
            let mut request = Request::new(&path, kind.clone());
            request.options.insert("body_index".into(), json!(1));
            app.file_load.queued.push_back(request);
            start_staged(&mut app);
            tick(&mut app, &ctx); // Show the overlay.
            tick(&mut app, &ctx); // Parse the file without converting geometry.
            let staged = app.file_load.running.as_ref().unwrap().staged.as_ref().unwrap();
            let reading = staged.reading.as_ref().expect("the file was parsed into a staged reading");
            assert_eq!(reading.progress(), (0, 1), "{kind:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #36651: a supplier's STEP file cancelled before it is read, while it is read and when it is done but not shown yet
    /// leaves the design being worked on, its undo steps, its selection and what the view made of it as they were. When a
    /// newer revision of the file is opened meanwhile, the older one never comes in, however late its worker is done.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_cancelled_or_overtaken_step_open_leaves_the_design_and_its_view_as_they_were() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        // The card over the design, with its Cancel: the design waits (Preferences > Wait for files).
        h.app.preferences.file_operations_wait = true;
        h.app.viewport.suspend_refinement = true;
        h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        let revision = |bodies: usize| {
            let path = h.dir.join(format!("gearbox {bodies}.step")).to_string_lossy().into_owned();
            let mut supplier = solidcraft_engine_app::session();
            for i in 0..bodies {
                supplier.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [i * 20, 0, 0]})).unwrap();
            }
            supplier.execute("file.export", &json!({"path": path})).unwrap();
            path
        };
        let (older, newer) = (revision(12), revision(13));
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Own"})).unwrap();
        h.app.run("select.set", json!({"items": [{"type": "body", "name": "Own"}]})).unwrap();
        h.frames(3);
        let (doc, world) = (h.app.session.doc.clone(), h.app.session.world_state().unwrap());
        let (undo, selection) = (h.app.session.undo.len(), h.app.session.selection.clone());
        let made = crate::view_work::inspect(&h.app);
        let as_it_was = |h: &mut crate::scenario::Harness, stage: &str| {
            h.frames(5);
            assert!(h.app.file_load.idle(), "{stage}");
            assert!(Arc::ptr_eq(&h.app.session.doc, &doc) && Arc::ptr_eq(&h.app.session.world_state().unwrap(), &world), "{stage}");
            assert_eq!((h.app.session.undo.len(), &h.app.session.selection, h.app.docs.count()), (undo, &selection, 1), "{stage}");
            assert_eq!(crate::view_work::inspect(&h.app), made, "{stage}");
        };
        let cancel = |h: &mut crate::scenario::Harness| {
            h.frames(3);
            // A click of its own: a scenario's waits for the worker, which is held here.
            let at = crate::scenario::handle_at("file_loading:cancel").expect("the card's Cancel");
            let (click, _reply) = crate::control::ControlRequest::new("ui.click", json!({"x": at.x, "y": at.y}));
            let _ = crate::control::handle(&mut h.app, &h.ctx, &click);
            h.frames(3);
        };
        // As the import options' Open does.
        let open = |h: &mut crate::scenario::Harness, path: &str| {
            let request = open_request(&h.app, path);
            begin_request(&mut h.app, request).unwrap();
        };
        let minute = std::time::Duration::from_secs(60);
        let gate = |h: &mut crate::scenario::Harness| {
            let (started_tx, started) = std::sync::mpsc::channel();
            let (release, release_rx) = std::sync::mpsc::channel();
            h.app.file_load.worker_gate = Some((started_tx, release_rx));
            (started, release)
        };

        let (started, release) = gate(&mut h);
        open(&mut h, &older);
        started.recv_timeout(minute).unwrap();
        cancel(&mut h);
        release.send(()).unwrap();
        as_it_was(&mut h, "before it is read");

        h.app.file_load.hold_at = Some(0);
        open(&mut h, &older);
        let began = std::time::Instant::now();
        while h.app.file_load.features().is_none_or(|(_, total)| total == 0) {
            assert!(began.elapsed() < minute, "the file's import was reached");
            std::thread::yield_now();
        }
        cancel(&mut h);
        as_it_was(&mut h, "at its import");

        open(&mut h, &older);
        while h.app.file_load.running.as_ref().is_some_and(|r| r.progress.work().is_none()) {
            assert!(began.elapsed() < minute, "the file was read");
            std::thread::yield_now();
        }
        h.app.file_load.cancel();
        as_it_was(&mut h, "while it is read");

        open(&mut h, &older);
        {
            let running = h.app.file_load.running.as_mut().unwrap();
            let done = running.rx.recv_timeout(minute).unwrap();
            assert!(done.is_ok());
            let (tx, rx) = std::sync::mpsc::channel();
            assert!(tx.send(done).is_ok());
            running.rx = rx;
        }
        h.app.file_load.cancel();
        as_it_was(&mut h, "read, and not shown yet");

        // The newer revision, opened while the older one is read in full and about to be handed over.
        let (computed_tx, computed) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        let (delivered_tx, delivered) = std::sync::mpsc::channel();
        h.app.file_load.delivery_gate = Some(DeliveryGate { computed: computed_tx, release: release_rx, delivered: delivered_tx });
        open(&mut h, &older);
        assert!(computed.recv_timeout(minute).unwrap(), "the older revision was read");
        cancel(&mut h);
        open(&mut h, &newer);
        let bodies = |h: &crate::scenario::Harness| h.app.session.world_state().unwrap().bodies.len();
        while h.app.file_load.busy() {
            assert!(began.elapsed() < 3 * minute, "the newer revision came in");
            h.frames(1);
            std::thread::yield_now();
        }
        assert_eq!(bodies(&h), 13, "{:?}", h.app.status);
        let opened = h.app.session.doc.clone();
        release.send(()).unwrap();
        delivered.recv_timeout(minute).unwrap();
        h.frames(5);
        assert!(h.app.file_load.idle() && Arc::ptr_eq(&h.app.session.doc, &opened) && bodies(&h) == 13, "the older revision stays out");
    }

    /// #1376: the web app reads a STEP file a piece per frame. The first frame only shows the
    /// overlay, the next parses, and the solids follow, frame by frame, until the insert
    /// lands as a worker's would; Cancel between frames leaves the design as it was.
    #[test]
    fn a_staged_step_import_lands_over_frames_and_cancels_between_them() {
        let dir = std::env::temp_dir().join(format!("solidcraft-staged-step-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("boxes.step").to_string_lossy().into_owned();
        let mut part = solidcraft_engine_app::session();
        for i in 0..6 {
            part.execute("solid.box", &serde_json::json!({"length": 10, "width": 10, "height": 10, "corner": [i * 20, 0, 0]})).unwrap();
        }
        part.execute("file.export", &serde_json::json!({"path": path})).unwrap();
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(Session::default(), Default::default());
        let bodies = |app: &SolveApp| app.session.world_state().unwrap().bodies.len();
        assert!(staged_kind(&Request::new(&path, Kind::Insert)) && staged_kind(&Request::new(&path, Kind::Open)));
        assert!(
            !staged_kind(&Request::new("part.igs", Kind::Insert))
                && !staged_kind(&Request::new("assembly.stpx", Kind::Open))
                && !staged_kind(&Request::new("part.solidcraft", Kind::Insert))
        );
        app.file_load.queued.push_back(Request::new(&path, Kind::Insert));
        start_staged(&mut app);
        tick(&mut app, &ctx);
        assert!(app.file_load.busy() && bodies(&app) == 0, "the first frame only shows the overlay");
        tick(&mut app, &ctx);
        let reading = app.file_load.running.as_ref().and_then(|r| r.staged.as_ref()).is_some_and(|s| s.reading.is_some());
        assert!(reading, "the next frame parses the file");
        let mut frames = 2;
        while app.file_load.running.is_some() && frames < 1000 {
            tick(&mut app, &ctx);
            frames += 1;
        }
        assert_eq!(bodies(&app), 6, "{:?}", app.status);
        assert_eq!(app.status.as_ref().map(|s| s.0.as_str()), Some("Inserted boxes"), "named as its component is");
        // A packed file is unpacked before it is parsed, and lands the same way.
        let packed = dir.join("boxes.stpZ").to_string_lossy().into_owned();
        let text = std::fs::read(&path).unwrap();
        std::fs::write(&packed, solidcraft_engine::io::safe_zip::write(&[("boxes.stp", &text)]).unwrap()).unwrap();
        assert!(staged_kind(&Request::new(&packed, Kind::Insert)));
        app.file_load.queued.push_back(Request::new(&packed, Kind::Insert));
        start_staged(&mut app);
        tick(&mut app, &ctx);
        tick(&mut app, &ctx);
        let reading = app.file_load.running.as_ref().and_then(|r| r.staged.as_ref()).and_then(|s| s.reading.as_ref()).map(|r| r.progress().1);
        assert_eq!(reading, Some(6), "the file inside is read a piece per frame: {:?}", app.status);
        while app.file_load.running.is_some() && frames < 2000 {
            tick(&mut app, &ctx);
            frames += 1;
        }
        assert_eq!(bodies(&app), 12, "{:?}", app.status);
        // Cancelled after the parse: nothing is inserted, and nothing waits.
        let before = app.session.doc.clone();
        app.file_load.queued.push_back(Request::new(&path, Kind::Insert));
        start_staged(&mut app);
        tick(&mut app, &ctx);
        tick(&mut app, &ctx);
        app.file_load.cancel();
        tick(&mut app, &ctx);
        assert!(app.file_load.running.is_none() && !app.file_load.busy());
        assert!(Arc::ptr_eq(&before, &app.session.doc));
        assert_eq!(bodies(&app), 12);
        // A file that isn't STEP fails like the worker's would, and the design stays.
        let junk = dir.join("junk.step").to_string_lossy().into_owned();
        std::fs::write(&junk, "not a step file").unwrap();
        app.file_load.queued.push_back(Request::new(&junk, Kind::Insert));
        start_staged(&mut app);
        for _ in 0..4 {
            tick(&mut app, &ctx);
        }
        assert!(app.file_load.running.is_none());
        assert!(app.status.as_ref().is_some_and(|s| s.2 && s.0.contains("junk.step")), "{:?}", app.status);
        assert!(Arc::ptr_eq(&before, &app.session.doc));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The web app stages a STEP file by the reader its request names: one cadmpeg reads
    /// (`reader: cadmpeg`, what "Import with cadmpeg" adds) is staged too, behind the same overlay
    /// and Cancel, its command run in one frame after the overlay shows, not on the window's
    /// event at once; it comes in as records with no STEP text kept, and SolidCraft's reader
    /// never reads the file first. Cancelled before that frame, nothing comes in; a file that
    /// is not STEP fails with its name in the status, as the other reader's does.
    #[test]
    fn a_step_file_cadmpeg_reads_is_staged_by_its_reader() {
        let dir = std::env::temp_dir().join(format!("solidcraft-staged-cadmpeg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = solidcraft_kernel::STEP_WASHER_PATH;
        let request = |path: &str| {
            let mut r = Request::new(path, Kind::Insert);
            r.options.insert("reader".into(), serde_json::json!("cadmpeg"));
            r
        };
        assert!(staged_kind(&request(path)) && cadmpeg_reads(&request(path)));
        assert!(!cadmpeg_reads(&Request::new(path, Kind::Insert)));
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(Session::default(), Default::default());
        let bodies = |app: &SolveApp| app.session.world_state().unwrap().bodies.len();
        app.file_load.queued.push_back(request(path));
        start_staged(&mut app);
        tick(&mut app, &ctx);
        assert!(app.file_load.busy() && bodies(&app) == 0, "the first frame only shows the overlay");
        let reading = app.file_load.running.as_ref().and_then(|r| r.staged.as_ref()).is_some_and(|s| s.reading.is_some());
        assert!(!reading, "SolidCraft's reader does not read the file");
        let mut frames = 1;
        while app.file_load.running.is_some() && frames < 1000 {
            tick(&mut app, &ctx);
            assert!(app.file_load.running.as_ref().and_then(|r| r.staged.as_ref()).is_none_or(|s| s.reading.is_none()));
            frames += 1;
        }
        assert_eq!(bodies(&app), 1, "{:?}", app.status);
        let import = app.session.doc.features.iter().find_map(|f| match &f.kind {
            solidcraft_engine::doc::FeatureKind::Import { step, records, .. } => Some((step.is_empty(), records.is_some())),
            _ => None,
        });
        assert_eq!(import, Some((true, true)), "read by cadmpeg into records");
        // Cancelled once the overlay shows, before the frame that reads: nothing comes in.
        let before = app.session.doc.clone();
        app.file_load.queued.push_back(request(path));
        start_staged(&mut app);
        tick(&mut app, &ctx);
        app.file_load.cancel();
        tick(&mut app, &ctx);
        assert!(app.file_load.running.is_none() && !app.file_load.busy());
        assert!(Arc::ptr_eq(&before, &app.session.doc));
        // A file that isn't STEP fails, named, and the design stays.
        let junk = dir.join("junk.step").to_string_lossy().into_owned();
        std::fs::write(&junk, "not a step file").unwrap();
        app.file_load.queued.push_back(request(&junk));
        start_staged(&mut app);
        for _ in 0..4 {
            tick(&mut app, &ctx);
        }
        assert!(app.file_load.running.is_none());
        assert!(app.status.as_ref().is_some_and(|s| s.2 && s.0.contains("junk.step")), "{:?}", app.status);
        assert!(Arc::ptr_eq(&before, &app.session.doc));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #10198: the web app opens a design a few features a frame, reading the STEP file a feature
    /// imports in pieces first, behind the same progress card and Cancel as a STEP file; the
    /// design that lands is the one `doc.open` opens.
    #[test]
    fn a_staged_design_open_lands_over_frames_and_cancels_between_them() {
        let dir = std::env::temp_dir().join(format!("solidcraft-staged-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("staged.sc").to_string_lossy().into_owned();
        let step = solidcraft_kernel::STEP_CYLINDER_SEAM_PATH;
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &serde_json::json!({"length": 10, "width": 10, "height": 10})).unwrap();
        part.execute("file.insert_step", &serde_json::json!({"path": step})).unwrap();
        part.execute("component.activate", &serde_json::json!({"component": "root"})).unwrap();
        part.execute("solid.box", &serde_json::json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0]})).unwrap();
        part.execute("file.save", &serde_json::json!({"path": path, "cache": false})).unwrap();
        let mut whole = solidcraft_engine_app::session();
        // Not keeping the model it evaluates (`reuse_import`), so the staged open below evaluates too.
        whole.execute("doc.open", &serde_json::json!({"path": path, "reuse_import": false})).unwrap();
        let names = |s: &Session| s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();

        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(Session::default(), Default::default());
        assert!(staged_kind(&Request::new(&path, Kind::Open)) && !staged_kind(&Request::new(&path, Kind::Insert)));
        let opening =
            |app: &SolveApp| app.file_load.running.as_ref().and_then(|r| r.staged.as_ref()).and_then(|s| s.opening.as_ref()).map(|o| o.progress());
        app.file_load.queued.push_back(Request::new(&path, Kind::Open));
        start_staged(&mut app);
        tick(&mut app, &ctx);
        assert!(app.file_load.busy() && opening(&app).is_none(), "the first frame only shows the overlay");
        tick(&mut app, &ctx);
        let features = whole.doc.features.len();
        assert_eq!(opening(&app), Some((0, features)), "the next frame reads the file, evaluating nothing yet");
        assert_eq!(app.file_load.features(), Some((0, features)), "the card counts the design's features");
        let mut frames = 2;
        while app.file_load.running.is_some() && frames < 1000 {
            tick(&mut app, &ctx);
            frames += 1;
        }
        assert_eq!(app.status.as_ref().map(|s| s.0.as_str()), Some("Opened staged"), "named as its tab is");
        assert_eq!(app.session.path.as_deref(), Some(path.as_str()));
        assert_eq!(app.session.doc, whole.doc);
        assert_eq!(names(&app.session), names(&whole));
        assert_eq!(names(&app.session).len(), 3);

        // Cancelled after the file is read: the design before stays, and nothing waits.
        let before = app.session.doc.clone();
        app.file_load.queued.push_back(Request::new(&path, Kind::Open));
        start_staged(&mut app);
        tick(&mut app, &ctx);
        tick(&mut app, &ctx);
        app.file_load.cancel();
        tick(&mut app, &ctx);
        assert!(app.file_load.running.is_none() && !app.file_load.busy());
        assert!(Arc::ptr_eq(&before, &app.session.doc));
        // A file that isn't a design fails, and the design stays.
        let junk = dir.join("junk.sc").to_string_lossy().into_owned();
        std::fs::write(&junk, "not a design").unwrap();
        app.file_load.queued.push_back(Request::new(&junk, Kind::Open));
        start_staged(&mut app);
        for _ in 0..4 {
            tick(&mut app, &ctx);
        }
        assert!(app.file_load.running.is_none());
        assert!(app.status.as_ref().is_some_and(|s| s.2 && s.0.contains("junk.sc")), "{:?}", app.status);
        assert!(Arc::ptr_eq(&before, &app.session.doc));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #39400: an export asked for while the tab shows its saved model waits for the rebuild; the
    /// status keeps saying so until the file is written, then says it, and a tab closed first
    /// reports that nothing was written.
    #[test]
    fn an_export_during_the_rebuild_is_said_when_written_and_a_dropped_one_is_reported() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"})).unwrap();
        let path = h.dir.join("waits.step").to_string_lossy().into_owned();
        h.app.session.provisional = true;
        export(&mut h.app, &path, json!({"path": path}), true);
        let status = h.app.status.clone().unwrap_or_default().0;
        assert!(!status.starts_with("Exported"), "{status}");
        assert!(status.contains("rebuilding"), "{status}");
        assert!(!std::path::Path::new(&path).exists());
        assert_eq!(h.app.rebuild_queue.len(), 1);
        h.app.session.provisional = false;
        run_after_rebuild(&mut h.app);
        assert!(std::path::Path::new(&path).is_file());
        let (line, error) = h.app.status.clone().map(|s| (s.0, s.2)).unwrap_or_default();
        assert!(line.starts_with("Exported ") && !error, "{line}");

        // The toolbar's STEP export with options goes through `file.export_step`.
        let step = h.dir.join("named.step").to_string_lossy().into_owned();
        h.app.session.provisional = true;
        export_command(&mut h.app, &step, "file.export_step", json!({}), true, ExportReport::File);
        assert!(h.app.status.clone().unwrap_or_default().0.contains("rebuilding"));
        assert!(!std::path::Path::new(&step).exists());
        h.app.session.provisional = false;
        run_after_rebuild(&mut h.app);
        assert!(std::path::Path::new(&step).is_file(), "{:?}", h.app.status);
        let line = h.app.status.clone().unwrap_or_default().0;
        assert!(line.starts_with("Exported ") && line.contains("named.step"), "{line}");

        // The tab closed before the rebuild ended: nothing is written, and Messages says so.
        let lost = h.dir.join("lost.step").to_string_lossy().into_owned();
        h.app.rebuild_queue.push((u64::MAX, "file.export".into(), json!({"path": lost})));
        run_after_rebuild(&mut h.app);
        assert!(h.app.rebuild_queue.is_empty());
        assert!(!std::path::Path::new(&lost).exists());
        assert!(h.app.messages.iter().any(|m| m.error && m.count == 1 && m.text.contains("Not exported") && m.text.contains("lost.step")));
    }

    /// #45421: named views saved, renamed and deleted, and a Home view set, while the tab shows its
    /// saved model are in the rebuilt design, which replaces the one shown. Restoring a view and
    /// turning the camera don't wait.
    #[test]
    fn view_changes_made_during_the_rebuild_are_in_the_rebuilt_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        for name in ["Old", "Gone"] {
            h.app.run("view.save", json!({"name": name, "camera": h.app.cam.captured()})).unwrap();
        }
        let file = h.app.session.doc.to_json();
        h.app.session.provisional = true;
        h.app.cam.distance = 321.0;
        assert_eq!(crate::browser::save_view(&mut h.app, None), None, "it has no name yet");
        h.app.cam.distance = 50.0;
        h.app.run("view.rename", json!({"view": "Old", "name": "New"})).unwrap();
        h.app.run("view.delete", json!({"view": "Gone"})).unwrap();
        crate::view_gizmo::set_home(&mut h.app);
        assert_eq!(h.app.rebuild_queue.len(), 4);
        assert!(h.app.status.clone().unwrap_or_default().0.contains("rebuilding"), "{:?}", h.app.status);
        h.app.run("view.apply", json!({"view": "Gone"})).unwrap();
        h.app.run("view.apply", json!({"view": "front"})).unwrap();
        assert_eq!(h.app.rebuild_queue.len(), 4, "a look at the design doesn't wait");

        let rebuilt = solidcraft_engine::Session::new(solidcraft_engine::doc::Document::from_json(&file).unwrap());
        assert!(crate::documents::replace_provisional(&mut h.app, rebuilt));
        run_after_rebuild(&mut h.app);
        let doc = &h.app.session.doc;
        let views: Vec<_> = doc.named_views.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(views, ["New", "Named View3"], "named as the third of three, before the other is deleted");
        assert!((doc.named_views[1].distance - 321.0).abs() < 1e-9, "the camera as it was when it was saved");
        assert!(doc.home_view.is_some());
    }

    #[test]
    fn a_design_opened_from_a_link_is_clean_until_edited() {
        let mut session = solidcraft_engine::Session::default();
        adopt_linked_design(&mut session, "arm".into());
        assert_eq!(session.doc.name, "arm");
        assert!(!session.is_dirty(), "a linked design is not unsaved work, so nothing is autosaved for it");
        session.doc_mut().name = "arm 2".into();
        assert!(session.is_dirty(), "an edit makes it unsaved");
    }

    fn linked_preview(app: &mut SolveApp, ctx: &egui::Context) -> (u64, Arc<solidcraft_engine::doc::ModelState>) {
        let mut next = solidcraft_engine_app::session();
        for i in 0..16 {
            next.execute("solid.box", &json!({"length":1,"width":1,"height":1,"corner":[i*4,0,0],"operation":"new_body"})).unwrap();
        }
        next.path = Some("/linked/many.sc".into());
        let mut request = Request::new("/linked/many.sc", Kind::Open);
        request.linked_name = Some("many".into());
        app.file_load.queued.push_back(request);
        start_staged(app);
        let stage = app.file_load.running.as_mut().unwrap().staged.as_mut().unwrap();
        stage.session = Some(next);
        stage.ran = Some(json!({}));
        stage.shown = true;
        let (serial, world) = app.file_load.browser_mesh_work().unwrap();
        app.file_load.browser_mesh_progress(serial + 1, 16, true, true);
        assert!(app.file_load.browser_mesh_work().is_some());
        world.bodies[0].mesh_in_place();
        let ready = world.bodies.iter().filter(|b| b.reference_ready()).count();
        assert!(ready > 0 && ready < 16);
        app.file_load.browser_mesh_progress(serial, ready, true, false);
        crate::open_meshing::without_threads(|| tick(app, ctx));
        assert!(browser_preview(app));
        crate::open_meshing::refresh(app, 1.);
        let shown = crate::open_meshing::shown_world(app);
        assert_eq!(shown.bodies.len(), ready);
        assert!(shown.bodies.iter().all(|b| b.reference_ready()));
        (serial, world)
    }

    #[test]
    fn linked_preview_keeps_a_queued_edit_unsaved() {
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine_app::session(), Default::default());
        let (serial, world) = linked_preview(&mut app, &ctx);
        let waits = app.run("solid.box", json!({"length":1,"width":1,"height":1,"corner":[100,0,0],"operation":"new_body"})).unwrap();
        assert_eq!(waits["waiting_for_rebuild"], true);
        for body in &world.bodies {
            body.mesh_in_place();
        }
        app.file_load.browser_mesh_progress(serial, world.bodies.len(), false, true);
        crate::open_meshing::without_threads(|| {
            for _ in 0..4 {
                tick(&mut app, &ctx);
            }
        });
        assert!(!app.session.provisional);
        assert_eq!(app.session.doc.name, "many");
        assert!(app.session.path.is_none());
        assert_eq!(crate::open_meshing::session_world(&app.session).bodies.len(), 17);
        assert!(app.session.is_dirty());
    }

    #[test]
    fn linked_preview_filters_unmeshed_parts_after_a_tab_round_trip() {
        let ctx = crate::fonts::test_context();
        let mut original = solidcraft_engine_app::session();
        original.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
        let mut app = SolveApp::new(original, Default::default());
        let first = app.docs.active_tab();
        let (_, world) = linked_preview(&mut app, &ctx);
        let tab = app.docs.current_tab();
        app.cam.yaw += 0.5;
        let camera = app.cam;
        let ready = world.bodies.iter().filter(|b| b.reference_ready()).count();
        crate::open_meshing::without_threads(|| {
            assert!(crate::documents::select_tab(&mut app, first));
            crate::open_meshing::start(&mut app, None);
            crate::open_meshing::refresh(&mut app, 2.);
            crate::open_meshing::tick(&mut app, &ctx);
            assert!(crate::open_meshing::progress(&app).is_none());
            assert!(crate::documents::select_tab(&mut app, tab));
            assert!(browser_preview(&app));
            for missing in [false, true] {
                if missing {
                    app.open_meshing = None;
                }
                assert!(crate::open_meshing::shown_world(&app).bodies.iter().all(|b| b.reference_ready()));
                crate::open_meshing::tick(&mut app, &ctx);
                crate::open_meshing::refresh(&mut app, 3.);
                let shown = crate::open_meshing::shown_world(&app);
                assert_eq!(shown.bodies.len(), ready);
                assert!(shown.bodies.iter().all(|b| b.reference_ready()));
                assert_eq!(app.cam, camera);
            }
        });
    }

    #[test]
    fn linked_preview_shows_only_ready_parts_and_cancels_without_landing() {
        let ctx = crate::fonts::test_context();
        let mut original = solidcraft_engine_app::session();
        original.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
        let mut app = SolveApp::new(original, Default::default());
        let before = app.session.doc.clone();
        linked_preview(&mut app, &ctx);
        app.file_load.cancel_running();
        tick(&mut app, &ctx);
        assert!(!app.session.provisional);
        assert!(Arc::ptr_eq(&before, &app.session.doc));
        assert!(app.file_load.browser_mesh_work().is_none());
    }

    /// #10198: while a design opens in stages, the card shows an import's progress only while
    /// its STEP file is read, and "Rebuilding feature N of M" again once it is; the kernel's
    /// last count of that file must not stay up until the next import.
    #[test]
    fn a_staged_design_open_shows_an_import_only_while_its_file_is_read() {
        let dir = std::env::temp_dir().join(format!("solidcraft-staged-work-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("staged.sc").to_string_lossy().into_owned();
        let step = solidcraft_kernel::STEP_CYLINDER_SEAM_PATH;
        let mut part = solidcraft_engine_app::session();
        part.execute("file.insert_step", &serde_json::json!({"path": step})).unwrap();
        part.execute("component.activate", &serde_json::json!({"component": "root"})).unwrap();
        part.execute("solid.box", &serde_json::json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0]})).unwrap();
        part.execute("file.save", &serde_json::json!({"path": path, "cache": false})).unwrap();
        // The insert above left this STEP text among the recent imports, and a staged open now
        // takes an import found there without reading the file: forget it, so this open reads.
        solidcraft_kernel::forget_recent_step_imports();

        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.file_load.queued.push_back(Request::new(&path, Kind::Open));
        start_staged(&mut app);
        tick(&mut app, &ctx);
        tick(&mut app, &ctx);
        // One step of the open at a time, as if every step filled a frame.
        let (mut read, mut after_read) = (false, false);
        for _ in 0..10_000 {
            let Some(r) = app.file_load.running.as_mut() else { break };
            let Some(staged) = r.staged.as_mut() else { break };
            if staged.opening.is_none() {
                break;
            }
            let once = std::cell::Cell::new(true);
            if step_opening(staged, &r.progress, None, &|| once.replace(false)).is_some() {
                break;
            }
            let reading = r.staged.as_ref().is_some_and(|s| s.reading.is_some());
            let work = r.work();
            if reading {
                read |= work.is_some();
            } else {
                after_read |= read;
                assert_eq!(work, None, "no import's progress once its file is read");
            }
        }
        assert!(read && after_read, "the import's progress showed while its file was read, then the open went on");
    }

    /// The app asks a STEP-family open or insert for a `Group #N` history folder only while "Fold
    /// the History bar into groups" is on (#8885); a caller's own `folder` stays, and other files
    /// are left alone.
    #[test]
    fn a_step_open_asks_for_a_history_folder_as_the_bar_groups() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let asked = |app: &SolveApp, path: &str, folder: Option<bool>| {
            let mut options = serde_json::Map::new();
            if let Some(folder) = folder {
                options.insert("folder".into(), Value::Bool(folder));
            }
            step_folder_option(app, path, &mut options);
            options.get("folder").cloned()
        };
        assert!(!app.preferences.history_bar_groups, "off by default");
        assert_eq!(asked(&app, "a.step", None), Some(Value::Bool(false)), "no folder while the bar's groups are off");
        app.preferences.history_bar_groups = true;
        assert_eq!(asked(&app, "a.stp", None), Some(Value::Bool(true)), "a folder while they are on");
        assert_eq!(asked(&app, "a.step", Some(false)), Some(Value::Bool(false)), "the caller's choice stays");
        assert_eq!(asked(&app, "a.stl", None), None, "a mesh has no folders");
    }

    /// A file whose name is the English stitch diagnostic. The colon keeps these tests on Unix.
    #[cfg(unix)]
    const STITCH_FILE: &str = "Stitch result `A` remains open (boundary edges: 2).sc";

    #[cfg(unix)]
    fn stitch_path(dir: &std::path::Path) -> String {
        dir.join(STITCH_FILE).to_string_lossy().into_owned()
    }

    fn status_line(app: &SolveApp) -> String {
        app.status.as_ref().map(|status| status.0.clone()).unwrap_or_default()
    }

    /// a finished native export (`land_now`, not the wasm copy) says where it saved, and a
    /// file name that equals an English stitch diagnostic is not rewritten into German.
    #[cfg(unix)]
    #[test]
    fn german_export_status_keeps_a_stitch_diagnostic_file_name() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let _language = solidcraft_ui_text::scope("de");
        let path = stitch_path(&h.dir);
        completed_open(&mut h.app, Request::new(&path, Kind::ExportDxf), solidcraft_engine_app::session());
        let mut running = h.app.file_load.running.take().expect("the export is running");
        running.ready = Some(running.rx.recv().expect("the export finished"));
        land_now(&mut h.app, running);
        let status = status_line(&h.app);
        assert_eq!(status, format!("Gespeichert: {path}"));
        assert!(!status.contains("Das Ergebnis des Vernähens"), "{status}");
    }

    #[test]
    fn plugin_data_load_warning_is_shown_even_when_no_file_was_read() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let _language = solidcraft_ui_text::scope("en");
        for i in 0..2048 {
            app.session.doc_mut().plugin_data.read_file(&format!("tool/broken-{i:04}.bin"), || Err("unreadable fixture".into()));
        }
        app.messages.clear();
        app.say_plugin_data();
        let status = &app.status.as_ref().expect("omitted plugin data must set a warning").0;
        assert_eq!(app.messages.iter().len(), 1, "omissions must not flood the message log");
        assert!(status.contains("2048 plugin files") && status.contains("tool/broken-0000.bin"), "{status}");
        assert!(status.contains("Use Save As") && !status.contains("Saving would lose plugin data"), "{status}");
        let message = app.messages.iter().next().unwrap();
        assert_eq!(&message.text, status);
        assert_eq!(message.count, 1, "the warning is recorded once");
    }

    /// `recovered` names the path it brought back. A blank design has nothing for
    /// `say_newer_file` or `say_plugin_data` to say afterwards, so that line is what remains.
    #[cfg(unix)]
    #[test]
    fn german_recovered_status_keeps_a_stitch_diagnostic_file_name() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let _language = solidcraft_ui_text::scope("de");
        let path = stitch_path(&h.dir);
        let request = Request::new(&path, Kind::Recover { id: "kept".into(), dir: None });
        recovered(&mut h.app, &request);
        let status = status_line(&h.app);
        assert_eq!(status, format!("recovered {path}: save it to keep it"));
        assert!(!status.contains("Das Ergebnis des Vernähens"), "{status}");
    }

    /// a design that lands in a tab behind names that file, not a translated diagnostic.
    #[cfg(unix)]
    #[test]
    fn german_opened_behind_status_keeps_a_stitch_diagnostic_file_name() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let _language = solidcraft_ui_text::scope("de");
        let path = stitch_path(&h.dir);
        completed_open(&mut h.app, Request::new(&path, Kind::Open), solidcraft_engine_app::session());
        let mut running = h.app.file_load.running.take().expect("the open is running");
        running.ready = Some(running.rx.recv().expect("the open finished"));
        behind(&mut h.app, running);
        let status = status_line(&h.app);
        assert_eq!(status, format!("{STITCH_FILE} in einem neuen Tab geöffnet"));
        assert!(!status.contains("Das Ergebnis des Vernähens"), "{status}");
    }

    /// the same sentence, shown as an engine diagnostic and not as a file name, is still
    /// translated.
    #[cfg(unix)]
    #[test]
    fn german_status_translates_a_bare_stitch_diagnostic() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let _language = solidcraft_ui_text::scope("de");
        h.app.set_status("Stitch result `A` remains open (boundary edges: 2).", true);
        assert_eq!(status_line(&h.app), "Das Ergebnis des Vernähens `A` bleibt offen (Randkanten: 2).");
    }

    #[test]
    fn interactive_import_folder_question_draws_a_dialog() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let (_tx, rx) = std::sync::mpsc::channel();
        app.file_load.running = Some(Running {
            request: Request::new("assembly.smp", Kind::Open),
            base: app.session.doc.clone(),
            base_revision: app.session.revision,
            before: Vec::new(),
            rx,
            phase: Arc::new(AtomicU8::new(0)),
            progress: Arc::new(Progress::default()),
            preview_rx: None,
            preview: None,
            partial_rx: None,
            built: None,
            provisional: Default::default(),
            staged: None,
            ready: None,
            sketch: None,
            waiting_since: None,
        });
        let (reply, answer) = std::sync::mpsc::channel();
        app.file_load.import_question =
            Some(solidcraft_engine::plugin::import_consent::Question { plugin: "Sample Importer".into(), folder: "/parts".into(), reply });
        let ctx = crate::fonts::test_context();
        ctx.run_ui(Default::default(), |ui| show_import_question(&mut app, ui.ctx())).drop_without_applying_deltas();
        assert!(app.viewport.dialog_rect.is_some());
        assert!(app.file_load.import_question.is_some(), "drawing must not approve access");
        let request = Request::new("next.step", Kind::Open);
        app.file_load.queued.push_back(request);
        app.file_load.cancel_running();
        assert_eq!(answer.recv().unwrap(), solidcraft_engine::plugin::import_consent::Answer::Cancel);
        assert!(app.file_load.import_question.is_none(), "canceling the open drops its question");
        start_staged(&mut app);
        assert_eq!(app.file_load.running.as_ref().unwrap().request.path, "next.step");
        let (sender, questions) = std::sync::mpsc::channel();
        let (reply, next_answer) = std::sync::mpsc::channel();
        sender.send(solidcraft_engine::plugin::import_consent::Question { plugin: "Next Importer".into(), folder: "/next".into(), reply }).unwrap();
        app.file_load.import_questions = Some(questions);
        ctx.run_ui(Default::default(), |ui| show_import_question(&mut app, ui.ctx())).drop_without_applying_deltas();
        assert_eq!(app.file_load.import_question.as_ref().unwrap().plugin, "Next Importer");
        assert!(next_answer.try_recv().is_err(), "the next question needs its own answer");
        app.file_load.cancel_running();
        assert_eq!(next_answer.recv().unwrap(), solidcraft_engine::plugin::import_consent::Answer::Cancel);
    }

    #[test]
    fn doc_open_new_tab_is_not_pinned_and_never_stalls_in_wait() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let origin_tab = app.docs.active_tab();
        let turn = Arc::new(std::sync::atomic::AtomicBool::new(true));

        let (mut req, _reply) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({"command": "doc.open", "params": {"path": "part.solidcraft", "new_tab": true}}),
        );
        req.chat_turn = Some(turn.clone());
        assert!(control(&mut app, req).is_none());
        let queued = app
            .file_load
            .queued
            .pop_front()
            .or_else(|| app.file_load.running.take().map(|mut r| std::mem::replace(&mut r.request, Request::new("", Kind::Open))))
            .expect("doc.open queued");
        update_running_summary(&app.file_load);
        assert!(queued.opens_own_tab());
        assert_eq!(queued.tab, None, "new_tab opens must not pin the caller's origin tab");

        // Switch to a different tab and make the active tab non-quiet (sketch open).
        crate::documents::open_tab_behind(&mut app, solidcraft_engine_app::session()).unwrap();
        crate::documents::switch(&mut app, 1);
        assert_ne!(app.docs.current_tab(), origin_tab);
        app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        let make_running_base = app.session.doc.clone();
        let make_running_rev = app.session.revision;

        let make_running = |request: Request| Running {
            base: make_running_base.clone(),
            base_revision: make_running_rev,
            before: Vec::new(),
            rx: std::sync::mpsc::channel().1,
            phase: Arc::new(AtomicU8::new(0)),
            progress: Arc::new(Progress::default()),
            preview_rx: None,
            preview: None,
            partial_rx: None,
            built: None,
            provisional: Default::default(),
            staged: None,
            ready: Some(Ok(Made { session: solidcraft_engine_app::session(), result: json!({"ok": true}), thumbnail: false, configurations: None })),
            sketch: None,
            waiting_since: None,
            request,
        };

        // Even with a stale tab or active sketch, opens_own_tab lands Behind (not Wait/Gone).
        let mut own = queued;
        own.tab = Some(origin_tab);
        let r_own = make_running(own);
        assert!(matches!(landing(&app, &r_own), Land::Behind));

        // Once quiet, it lands Now regardless of origin tab.
        app.finish_sketch();
        assert!(matches!(landing(&app, &r_own), Land::Now));

        // Programmatic Kind::Open with reply.is_some() also lands Behind rather than stalling on tab mismatch.
        let (reply_tx, _reply_rx) = std::sync::mpsc::channel();
        let mut pinned_with_reply = Request::new("part.solidcraft", Kind::Open);
        pinned_with_reply.reply = Some(reply_tx);
        pinned_with_reply.chat_turn = Some(turn.clone());
        pinned_with_reply.tab = Some(origin_tab);
        assert!(matches!(landing(&app, &make_running(pinned_with_reply)), Land::Behind));

        let mut pinned_without_reply = Request::new("part.solidcraft", Kind::Open);
        pinned_without_reply.chat_turn = Some(turn);
        pinned_without_reply.tab = Some(origin_tab);
        assert!(matches!(landing(&app, &make_running(pinned_without_reply)), Land::Wait));
    }

    #[test]
    fn update_links_routes_through_file_load_holds_tab_while_waiting_and_retries() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let origin_tab = app.docs.active_tab();

        let (req, _reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"command": "component.update_links", "params": {"component": "arm"}}));
        assert!(control(&mut app, req).is_none());
        let queued = app
            .file_load
            .queued
            .pop_front()
            .or_else(|| app.file_load.running.take().map(|mut r| std::mem::replace(&mut r.request, Request::new("", Kind::Open))))
            .expect("component.update_links queued");
        update_running_summary(&app.file_load);
        assert_eq!(queued.kind, Kind::UpdateLinks);
        assert!(queued.path.is_empty());
        assert_eq!(queued.options.get("component").and_then(Value::as_str), Some("arm"));
        assert_eq!(queued.tab, Some(origin_tab));

        app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        let r = Running {
            request: queued,
            base: app.session.doc.clone(),
            base_revision: app.session.revision,
            before: Vec::new(),
            rx: std::sync::mpsc::channel().1,
            phase: Arc::new(AtomicU8::new(0)),
            progress: Arc::new(Progress::default()),
            preview_rx: None,
            preview: None,
            partial_rx: None,
            built: None,
            provisional: Default::default(),
            staged: None,
            ready: Some(Ok(Made {
                session: solidcraft_engine_app::session(),
                result: json!({"updated": 1}),
                thumbnail: false,
                configurations: None,
            })),
            sketch: None,
            waiting_since: None,
        };
        assert!(matches!(landing(&app, &r), Land::Wait));
        app.file_load.waiting.push(r);
        assert!(app.file_load.holds_tab(origin_tab, None), "waiting UpdateLinks must hold its tab");
        assert!(!app.file_load.holds_tab(origin_tab + 1, None));

        // Closing the sketch mutates app.session.revision; UpdateLinks retries instead of discarding.
        let mut r = app.file_load.waiting.pop().unwrap();
        app.finish_sketch();
        assert!(!r.matches(&app.session));
        assert!(matches!(landing(&app, &r), Land::Again));

        app.preferences.file_operations_wait = true;
        assert!(matches!(landing(&app, &r), Land::Again));
        r.request.tries = MAX_TRIES;
        assert!(matches!(landing(&app, &r), Land::Now));
    }

    /// Land an Update Links that answered `result`, as the window does.
    fn updated_links(app: &mut SolveApp, result: Value) {
        completed_open(app, Request::new("", Kind::UpdateLinks), solidcraft_engine_app::session());
        let mut running = app.file_load.running.take().expect("Update Links is running");
        running.ready = Some(Ok(Made { session: solidcraft_engine_app::session(), result, thumbnail: false, configurations: None }));
        app.messages.clear();
        land_now(app, running);
    }

    /// The messages that are errors, oldest first.
    fn errors_said(app: &SolveApp) -> Vec<String> {
        app.messages.iter().filter(|m| m.error).map(|m| m.text.clone()).collect()
    }

    #[test]
    fn update_links_keeps_its_warning_until_dismissed() {
        let _language = solidcraft_ui_text::scope("en");
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.language = "en".into();
        let older = "host: host.sc holds older bodies of parts/a.sc";
        updated_links(&mut app, json!({"updated": [], "failed": [], "warnings": [older]}));
        assert_eq!(status_line(&app), older);
        assert!(app.status_sticky_at.is_some(), "it must not be missed");
        assert_eq!(errors_said(&app), [older]);
    }

    #[test]
    fn update_links_counts_several_failures_and_lists_each() {
        let _language = solidcraft_ui_text::scope("en");
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.language = "en".into();
        // Each unread design also has a warning that repeats why: two problems, not four.
        updated_links(
            &mut app,
            json!({"failed": [{"name": "a", "error": "no such row"}, {"name": "b", "error": "no such file"}],
                "warnings": ["a keeps its bodies: no such row", "b keeps its bodies: no such file"]}),
        );
        assert_eq!(status_line(&app), "a: no such row … and 1 more");
        assert!(app.status_sticky_at.is_some());
        assert_eq!(errors_said(&app), ["b: no such file", "a: no such row … and 1 more"]);
    }

    #[test]
    fn update_links_says_a_single_failure_as_before() {
        let _language = solidcraft_ui_text::scope("en");
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.language = "en".into();
        updated_links(&mut app, json!({"failed": [{"name": "a", "error": "no such row"}], "warnings": ["a keeps its bodies: no such row"]}));
        assert_eq!(status_line(&app), "a: no such row");
        assert!(app.status_sticky_at.is_none(), "one unread design fades, as it did");
        assert_eq!(errors_said(&app), ["a: no such row"]);
    }

    #[test]
    fn update_links_holds_design_reads_but_not_metadata_queries() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let origin_tab = app.docs.active_tab();

        let (measure_req, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "inspect.measure", "params": {}}));
        let (inspect_req, _) = crate::control::ControlRequest::new("document.inspect", json!({}));
        let (links_req, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "component.links", "params": {}}));
        let (doc_list_req, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "document.list", "params": {}}));
        let (rev_req, _) = crate::control::ControlRequest::new("document.revision", json!({}));

        // Without an active tab reload, read-only design inspections bypass hold.
        assert!(!app.file_load.updating_tab(origin_tab, None));
        assert!(!app.request_must_hold(&measure_req, true, false));
        assert!(!app.request_must_hold(&inspect_req, true, false));
        assert!(!app.request_must_hold(&links_req, true, false));

        // With UpdateLinks pending on the active tab, design-content reads hold until it lands,
        // while metadata/status queries still pass.
        let mut req = Request::new("", Kind::UpdateLinks);
        req.tab = Some(origin_tab);
        app.file_load.queued.push_back(req);
        assert!(app.file_load.updating_tab(origin_tab, None));
        assert!(!app.file_load.updating_tab(origin_tab + 1, None));
        assert!(app.request_must_hold(&measure_req, true, false));
        assert!(app.request_must_hold(&inspect_req, true, false));
        assert!(app.request_must_hold(&links_req, true, false));
        assert!(!app.request_must_hold(&doc_list_req, true, false));
        assert!(!app.request_must_hold(&rev_req, true, false));
        app.file_load.queued.clear();
    }

    #[test]
    fn drawn_pmi_reads_wait_for_a_reload_of_the_same_tab() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let tab = app.docs.active_tab();
        let cmd = "annotation.graphics.read";
        let (execute, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": cmd, "params": {"feature": 7}}));
        let (command, _) = crate::control::ControlRequest::new("command", json!({"id": cmd, "params": {"feature": 7}}));
        for read in [&execute, &command] {
            assert!(crate::control_job::copy_read_for(&app.session, read).is_some());
            for kind in [Kind::UpdateLinks, Kind::ReloadCloud] {
                let mut reload = Request::new("", kind);
                reload.tab = Some(tab);
                app.file_load.queued.push_back(reload);
                // The design read itself must wait, independent of the hold on edits.
                assert!(app.request_must_hold(read, false, false));
                app.file_load.queued[0].tab = Some(tab + 1);
                assert!(!app.request_must_hold(read, app.control_waits(), false));
                app.file_load.queued.clear();
                assert!(!app.request_must_hold(read, app.control_waits(), false));
            }
        }
    }

    #[test]
    fn running_summary_tracks_and_ticket_cancel_stops_file_load() {
        let dir = std::env::temp_dir().join(format!("solidcraft-file-load-ticket-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("part.solidcraft");
        let mut src = solidcraft_engine_app::session();
        src.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        src.execute("file.save_as", &json!({"path": path})).unwrap();

        let mut app = SolveApp::new(Session::default(), Default::default());
        let ctx = crate::fonts::test_context();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        app.file_load.worker_gate = Some((started_tx, release_rx));

        let (req, reply_rx) =
            crate::control::ControlRequest::new("engine.execute", json!({"command": "doc.open", "params": {"path": path, "new_tab": true}}));
        let ticket = Arc::clone(&req.ticket);
        assert!(ticket.take());
        assert!(control(&mut app, req).is_none());
        started_rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        tick(&mut app, &ctx);

        // This window's rows: `running_summary` lists every window's, and the other tests here
        // that open a design run beside this one, in the same process.
        let own = |app: &SolveApp| {
            let all = ACTIVE_SUMMARIES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            all.iter().filter(|(id, _)| *id == app.file_load.summary_id).flat_map(|(_, rows)| rows.clone()).collect::<Vec<Value>>()
        };
        let summary = own(&app);
        assert!(running_summary().iter().any(|row| summary.contains(row)), "this window's rows are in running_summary: {summary:?}");
        assert!(
            summary.iter().any(|row| row["job"] == "file_load" && row["command"] == "doc.open" && row["state"] == "running"),
            "active doc.open must be visible in running_summary: {summary:?}"
        );

        // Cancelling the request ticket must succeed as Stopped (not Running refusal) and stop `file_load`.
        assert_eq!(ticket.cancel(), solidcraft_control::Cancel::Stopped { writes_file: false });
        tick(&mut app, &ctx);

        let reply = reply_rx.try_recv().expect("cancelled file_load answers reply promptly");
        assert_eq!(reply["ok"], false, "{reply}");
        assert!(reply["error"].as_str().is_some_and(|e| e.contains("cancelled")), "{reply}");
        assert!(app.file_load.idle());
        assert!(!own(&app).iter().any(|row| row["command"] == "doc.open"), "cancelled file_load leaves running_summary");

        let _ = release_tx.send(());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
