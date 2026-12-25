//! Which Dedicated assistant may write which design (#25499).
//!
//! A Dedicated assistant always holds the design of its own tab. A design it only links is free
//! until one Dedicated assistant writes it: the first to do so reserves it ([`DedicatedWrites`]),
//! and the others are refused, by name, until the reservation ends ([`settle`]). An assembly that
//! links a reserved design is not reserved by that: another Dedicated assistant may own it.
//!
//! Reading, measuring, rendering and turning the view never reserve anything and are never refused
//! here. Main stays out of every design a Dedicated assistant owns or links (`check_main_write_lock`).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::Value;

use super::{
    BackgroundLockInfo, DedicatedSubtree, LockContext, LockTabs, OpenTabRef, Revision, UndoMark, build_background_lock_info,
    check_background_slot_lock, collect_doc_keys, collect_path_strings, dedicated_chat_for_owner, dedicated_chat_for_owner_mut,
    dedicated_owner_tab_for_turn, doc_key_value, gate, path_identity_key, resolve_link_path, session_design_links,
};
use crate::{ControlRequest, SolveApp};

type TurnToken = Arc<AtomicBool>;

/// What a request writes: an open tab, a file, or every design under a folder.
#[derive(Clone, Debug)]
pub(super) struct WriteTarget {
    /// The open tab, `0` when the file is not open.
    tab: u64,
    /// The file's identity, `None` for a design never saved.
    key: Option<PathBuf>,
    /// `key` is a folder, and anything under it may be written.
    folder: bool,
    /// How a refusal names it.
    label: String,
}

impl WriteTarget {
    /// The design of an open tab: its file was read, so its server is one already in use.
    fn new(tab: u64, path: Option<&str>, label: &str) -> Self {
        Self { tab, key: path.map(|p| write_key(p, Some(p))), folder: false, label: label.to_owned() }
    }

    pub(super) fn open_tab(tab: &OpenTabRef) -> Self {
        Self::new(tab.tab, tab.path.as_deref(), &tab.name)
    }

    /// What an agent names by its path, told by its text where the disk may not be asked yet.
    fn named(ctx: &LockContext, tab: u64, path: &str, folder: bool) -> Self {
        Self { tab, key: Some(write_key(path, ctx.vouching_design(path))), folder, label: path.to_owned() }
    }

    /// The design file at `path`, with the tab it is open in.
    fn file(ctx: &LockContext, path: &str) -> Self {
        let open = ctx.open_tabs().iter().find(|t| t.path.as_deref().is_some_and(|p| crate::documents::same_path(p, path)));
        Self::named(ctx, open.map_or(0, |t| t.tab), path, false)
    }

    fn folder(ctx: &LockContext, path: &str) -> Self {
        Self::named(ctx, 0, path, true)
    }

    /// Whether this one may write tab `tab` or the file `key`.
    fn covers(&self, tab: u64, key: Option<&PathBuf>) -> bool {
        (self.tab != 0 && self.tab == tab)
            || matches!((&self.key, key), (Some(own), Some(key)) if own == key || (self.folder && key.starts_with(own)))
    }

    fn overlaps(&self, other: &Self) -> bool {
        self.covers(other.tab, other.key.as_ref()) || other.covers(self.tab, self.key.as_ref())
    }

    fn is_own_design_of(&self, sub: &DedicatedSubtree) -> bool {
        self.covers(sub.owner_tab, sub.owner_key.clone().map(one_case).as_ref())
    }
}

/// `key` as a disk that ignores case takes it: a file two assistants are about to create is one
/// file however each spells it.
fn one_case(key: PathBuf) -> PathBuf {
    if cfg!(any(windows, target_os = "macos")) { PathBuf::from(key.to_string_lossy().to_lowercase()) } else { key }
}

/// [`path_identity_key`], the same before and after a file is first written: a file not there yet
/// is told by its folder's identity.
fn write_key(path: &str, context: Option<&str>) -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    if solidcraft_engine::io::vfs::design_path_refusal(path, context).is_none() && solidcraft_engine::io::vfs::canonicalize(path).is_err() {
        let file = std::path::Path::new(path);
        if let (Some(folder), Some(name)) = (file.parent().and_then(std::path::Path::to_str).filter(|f| !f.is_empty()), file.file_name()) {
            return one_case(path_identity_key(folder, context).join(name));
        }
    }
    one_case(path_identity_key(path, context))
}

/// A design one Dedicated assistant writes, which it does not own.
struct DedicatedWrite {
    owner_tab: u64,
    owner_name: String,
    /// The turn that wrote it last.
    turn: TurnToken,
    target: WriteTarget,
}

/// The designs Dedicated assistants reserved by writing them. Shared by handle, so a request
/// admitted while the tabs are borrowed one by one reserves in the same place.
#[derive(Clone, Default)]
pub(crate) struct DedicatedWrites(Arc<Mutex<Vec<DedicatedWrite>>>);

impl DedicatedWrites {
    fn held(&self) -> MutexGuard<'_, Vec<DedicatedWrite>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn any(&self) -> bool {
        !self.held().is_empty()
    }

    #[cfg(test)]
    pub(super) fn owners(&self) -> Vec<u64> {
        self.held().iter().map(|w| w.owner_tab).collect()
    }
}

fn reserved_refusal(label: &str, owner_name: &str) -> String {
    format!(
        "{} \"{label}\" is being written by the dedicated assistant on tab \"{owner_name}\", which keeps it until its turn has ended with no unsaved \
         change left in it, or until that assistant is closed; reading, measuring and rendering it stay available",
        solidcraft_control::NOT_RUN
    )
}

fn owned_refusal(label: &str, owner_name: &str) -> String {
    format!(
        "{} \"{label}\" is write-locked by the dedicated assistant on tab \"{owner_name}\", which owns that design; close that assistant before \
         modifying it from another one; reading, measuring and rendering it stay available",
        solidcraft_control::NOT_RUN
    )
}

impl LockContext {
    /// The open tab `key` names, found as `documents::resolve_request_tab` does: by document id,
    /// tab id, path, then a title only one tab has.
    pub(super) fn tab_named(&self, key: &str) -> Option<&OpenTabRef> {
        let tabs = self.open_tabs();
        tabs.iter()
            .find(|t| t.document_id == key)
            .or_else(|| key.parse::<u64>().ok().filter(|id| *id != 0).and_then(|id| tabs.iter().find(|t| t.tab == id)))
            .or_else(|| tabs.iter().find(|t| t.path.as_deref().is_some_and(|p| p == key || crate::documents::same_path(p, key))))
            .or_else(|| {
                let mut titled = tabs.iter().filter(|t| t.name == key);
                titled.next().filter(|_| titled.next().is_none())
            })
    }

    /// The open tab `req` names with its `document`, when it is not the one it would run on anyway.
    pub(super) fn other_tab_of(&self, req: &ControlRequest) -> Option<&OpenTabRef> {
        let key = req.params.get("document").and_then(doc_key_value)?;
        self.tab_named(&key).filter(|t| t.tab != self.own_tab)
    }

    /// Why this context's Dedicated assistant may not write `target` now: another one reserved it
    /// or owns it. A reservation of its own goes first, so that a design it was writing when that
    /// design's tab was given an assistant can still be finished and saved. For Main (no assistant of
    /// its own here) only the reservations count.
    pub(super) fn write_refusal(&self, turn: Option<&TurnToken>, target: &WriteTarget) -> Option<String> {
        let owner = self.dedicated_owner_tab;
        let mine = |w: &DedicatedWrite| owner == Some(w.owner_tab) || turn.is_some_and(|t| Arc::ptr_eq(t, &w.turn));
        {
            let held = self.writes.held();
            if let Some(other) = held.iter().find(|w| !mine(w) && w.target.overlaps(target)) {
                return Some(reserved_refusal(&target.label, &other.owner_name));
            }
            if !target.folder && held.iter().any(|w| mine(w) && !w.target.folder && w.target.overlaps(target)) {
                return None;
            }
        }
        let owner = owner?;
        self.subtrees().iter().find(|s| s.owner_tab != owner && target.is_own_design_of(s)).map(|s| owned_refusal(&target.label, &s.owner_name))
    }

    /// Reserve `targets` for this context's Dedicated assistant, whose `turn` writes them. Its own
    /// design needs no reservation.
    pub(super) fn reserve(&self, turn: &TurnToken, targets: Vec<WriteTarget>) {
        let Some(sub) = self.dedicated_owner_tab.and_then(|owner| self.subtree_for_owner(owner)) else { return };
        let mut held = self.writes.held();
        for target in targets {
            if !target.folder && target.is_own_design_of(sub) {
                continue;
            }
            let known = held.iter_mut().find(|w| w.owner_tab == sub.owner_tab && w.target.folder == target.folder && w.target.overlaps(&target));
            if let Some(known) = known.filter(|w| !w.target.folder || w.target.key == target.key) {
                known.turn = Arc::clone(turn);
                if known.target.tab == 0 {
                    known.target.tab = target.tab;
                }
            } else {
                held.push(DedicatedWrite { owner_tab: sub.owner_tab, owner_name: sub.owner_name.clone(), turn: Arc::clone(turn), target });
            }
        }
    }
}

/// Commands that only turn or place the camera of a tab.
pub(super) fn moves_the_camera(id: &str) -> bool {
    matches!(
        id,
        "view.apply"
            | "view.fit"
            | "view.home"
            | "view.front"
            | "view.back"
            | "view.left"
            | "view.right"
            | "view.top"
            | "view.bottom"
            | "view.isometric"
    )
}

/// The commands of a request, one at a time: the request itself, or the steps of a batch. `None`
/// for a method that runs no named command.
fn steps(req: &ControlRequest) -> Option<Vec<&Value>> {
    match req.method.as_str() {
        "engine.execute" | "command" => Some(vec![&req.params]),
        "engine.batch" => Some(req.params.get("commands").and_then(Value::as_array).into_iter().flatten().take(10_000).collect()),
        _ => None,
    }
}

fn step_command(step: &Value) -> Option<(&str, &Value)> {
    let command = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str)?;
    Some((command, step.get("params").unwrap_or(&Value::Null)))
}

/// The parameters of the command `id` that name files it writes. A copy only reads its `path`.
pub(super) fn written_path_keys(id: &str) -> impl Iterator<Item = &'static str> {
    let copies = id == "file.copy";
    ["path", "paths", "file", "files", "target_path", "output_path", "destination"].into_iter().filter(move |key| !copies || *key == "destination")
}

/// Whether `command` only reads the design or moves its camera.
fn only_looks(command: &str, params: &Value) -> bool {
    gate::resolve(command).is_some_and(moves_the_camera) || crate::control_job::only_reads(command, params)
}

/// Whether `req` leaves every design as it is: it reads, or shows a tab from another side.
pub(super) fn request_only_looks(req: &ControlRequest) -> bool {
    if matches!(req.method.as_str(), "ui.view" | "engine.describe") || crate::control_job::is_read_only_call(&req.method, &req.params) {
        return true;
    }
    steps(req).is_some_and(|steps| !steps.is_empty() && steps.into_iter().all(|s| step_command(s).is_some_and(|(c, p)| only_looks(c, p))))
}

/// The design files the command `id` writes in `session` (`None`: another tab's design) under names
/// the call does not give: the part files `component.save_part` and `component.split_all` name after
/// the components, and those a STEP file is split into. Where the names can't be told beforehand (a
/// STEP file's products, a step after others of a batch) and files may be replaced, the whole folder.
fn unnamed_files(ctx: &LockContext, session: Option<&solidcraft_engine::Session>, id: &str, params: &Value, single: bool) -> Vec<WriteTarget> {
    let flag = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
    let text = |key: &str| params.get(key).and_then(Value::as_str).filter(|x| !x.trim().is_empty());
    let folder_of = |file: &str| std::path::Path::new(file).parent().map(|f| f.to_string_lossy().into_owned());
    let whole = |folder: Option<String>| folder.iter().map(|f| WriteTarget::folder(ctx, f)).collect();
    if flag("split_to_files") && flag("overwrite") {
        let beside = || text("path").and_then(|file| folder_of(&resolve_link_path(None, file)));
        return whole(text("split_folder").map(|f| resolve_link_path(None, f)).or_else(beside));
    }
    let Some(session) = session.filter(|_| matches!(id, "component.save_part" | "component.split_all")) else { return Vec::new() };
    if id == "component.split_all" && flag("overwrite") && !single {
        return whole(text("folder").map(|f| resolve_link_path(None, f)).or_else(|| session.path.as_deref().and_then(folder_of)));
    }
    let files = solidcraft_engine::cmd::unnamed_part_files(session, id, params);
    files.iter().map(|file| WriteTarget::file(ctx, &file.to_string_lossy())).collect()
}

/// Why `req`, which no Dedicated assistant runs, may not write the files it does not name
/// ([`unnamed_files`]): one of them is a design a Dedicated assistant owns or links. `session` is
/// `ctx`'s own design, when that is the one the request runs on.
pub(super) fn unnamed_files_refusal(ctx: &LockContext, session: Option<&solidcraft_engine::Session>, req: &ControlRequest) -> Option<String> {
    if ctx.subtrees().is_empty() {
        return None;
    }
    let steps = steps(req)?;
    let single = steps.len() == 1;
    let session = session.filter(|_| ctx.other_tab_of(req).is_none());
    steps.into_iter().filter_map(step_command).find_map(|(command, params)| {
        let id = gate::resolve(command).unwrap_or(command);
        unnamed_files(ctx, session, id, params, single).iter().find_map(|target| {
            let locked = |key: &PathBuf| target.covers(0, Some(&one_case(key.clone())));
            let sub = ctx.subtrees().iter().find(|s| s.owner_key.iter().chain(&s.descendant_keys).any(locked))?;
            // Of a folder, the design in it that is locked.
            let context = sub.owner_path.as_deref();
            let design = context.into_iter().chain(sub.descendant_paths.iter().map(String::as_str)).find(|p| locked(&write_key(p, context)));
            Some(super::dedicated_write_lock_target_refusal(design.unwrap_or(&target.label), &sub.owner_name))
        })
    })
}

/// What `req` writes when it runs on `ctx`'s own tab, whose design is `session`, or on the tab its
/// `document` names. The tab that happens to be shown is never a target by itself.
pub(super) fn write_targets(ctx: &LockContext, session: &solidcraft_engine::Session, req: &ControlRequest) -> Vec<WriteTarget> {
    let mut out = Vec::new();
    if request_only_looks(req) || req.method == "document.close" || req.method.starts_with("assistant.") || req.method.starts_with("control.") {
        return out;
    }
    let other = ctx.other_tab_of(req);
    let run_on = match other {
        Some(tab) => WriteTarget::open_tab(tab),
        None => WriteTarget::new(ctx.own_tab, session.path.as_deref(), &ctx.own_name),
    };
    let Some(steps) = steps(req) else {
        out.push(run_on);
        return out;
    };
    let owner_path = ctx.dedicated_owner_tab.and_then(|owner| ctx.subtree_for_owner(owner)).and_then(|s| s.owner_path.as_deref());
    let base = other.map_or(session.path.as_deref(), |t| t.path.as_deref()).or(owner_path);
    let single = req.method != "engine.batch";
    let alone = steps.len() == 1;
    let mut writes_the_tab = steps.is_empty();
    for step in steps {
        let Some((command, params)) = step_command(step) else {
            writes_the_tab = true;
            continue;
        };
        if only_looks(command, params) {
            continue;
        }
        let lower = command.trim().to_ascii_lowercase();
        let id = gate::resolve(command).unwrap_or(lower.as_str());
        out.extend(unnamed_files(ctx, other.is_none().then_some(session), id, params, alone));
        if single && matches!(id, "doc.open" | "document.activate" | "document.close") {
            continue;
        }
        if id == "assembly.propagate" {
            // It reads `path` and saves the designs above it, wherever they are under `root`.
            let dry = matches!(params.get("dry_run"), None | Some(Value::Null) | Some(Value::Bool(true)));
            if !dry && let Some(root) = params.get("root").and_then(Value::as_str).filter(|r| !r.trim().is_empty()) {
                out.push(WriteTarget::folder(ctx, &resolve_link_path(base, root)));
            }
            continue;
        }
        // Exports and copies write a file of their own and leave the design as it is.
        if !(id == "file.copy" || id == "file.save_mesh" || id.starts_with("file.export") || id == "frame.export_cope_dxf") {
            writes_the_tab = true;
            let mut keys = Vec::new();
            collect_doc_keys(step, &mut keys);
            collect_doc_keys(params, &mut keys);
            out.extend(keys.iter().filter_map(|key| ctx.tab_named(key)).map(WriteTarget::open_tab));
        }
        if id == "component.edit_in_place" {
            // Any linked design may be the one meant when the call names none by its id.
            let component = params.get("component").and_then(Value::as_u64);
            let own_links;
            let links = match other {
                Some(tab) => &tab.links,
                None => {
                    own_links = session_design_links(session);
                    &own_links
                }
            };
            out.extend(links.iter().filter(|(c, _)| component.is_none_or(|x| *c == x)).map(|(_, file)| WriteTarget::file(ctx, file)));
            continue;
        }
        // These only read the file they name.
        if matches!(id, "component.insert_design" | "component.relink" | "component.update_links" | "file.import" | "doc.open") {
            continue;
        }
        let mut paths = Vec::new();
        for key in written_path_keys(id) {
            if let Some(value) = params.get(key) {
                collect_path_strings(value, &mut paths);
            }
        }
        // A relative path counts from the design for a link, from the program's folder for a file.
        let resolved = paths.iter().flat_map(|path| {
            let (beside, plain) = (resolve_link_path(base, path), resolve_link_path(None, path));
            let plain = Some(plain).filter(|plain| *plain != beside);
            std::iter::once(beside).chain(plain)
        });
        for path in resolved {
            let is_open = || ctx.open_tabs().iter().any(|t| t.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &path)));
            if id.starts_with("file.") || id == "component.extract" || solidcraft_engine::io::is_design_path(&path) || is_open() {
                out.push(WriteTarget::file(ctx, &path));
            }
        }
    }
    if writes_the_tab {
        out.push(run_on);
    }
    out
}

/// The write locks as they were when the tabs were borrowed one by one, to admit a request of a tab
/// behind and to check its result before it lands.
#[derive(Default)]
pub(crate) struct BackgroundLocks {
    pub(super) main: BackgroundLockInfo,
    tabs: Option<Rc<LockTabs>>,
    writes: DedicatedWrites,
    /// The running turn of each Dedicated assistant, with its owner tab.
    turns: Vec<(TurnToken, u64)>,
}

pub(crate) fn background_lock_info(app: &SolveApp) -> BackgroundLocks {
    if !app.preferences.agent_shared_session || super::dedicated_count(app) == 0 {
        return BackgroundLocks::default();
    }
    let tabs = LockTabs::of(app);
    BackgroundLocks {
        main: build_background_lock_info(tabs.subtrees()),
        tabs: Some(tabs),
        writes: app.docs.dedicated_writes.clone(),
        turns: dedicated_owner_tabs(app)
            .into_iter()
            .filter_map(|owner| Some((dedicated_chat_for_owner(app, owner)?.active_turn()?, owner)))
            .collect(),
    }
}

/// Why `req` may not write what it writes on the tab behind held by `slot`, or `None`, and then a
/// Dedicated assistant's request has reserved it. `from_main`: it comes from the Main assistant.
pub(crate) fn admit_background_request(
    locks: &BackgroundLocks,
    slot: &crate::documents::DocSlot,
    req: &ControlRequest,
    from_main: bool,
) -> Option<String> {
    if request_only_looks(req) {
        return None;
    }
    let tabs = locks.tabs.as_ref()?;
    let turn = req.chat_turn.as_ref();
    let owner = turn.and_then(|t| locks.turns.iter().find(|(running, _)| Arc::ptr_eq(running, t))).map(|(_, owner)| *owner);
    // Late work of a turn no Dedicated assistant runs any more may write no more than Main.
    let as_main = from_main || (turn.is_some() && owner.is_none());
    if as_main && let Some(refusal) = check_background_slot_lock(locks, slot, true) {
        return Some(refusal);
    }
    let ctx = LockContext {
        own_tab: slot.tab,
        own_path: slot.session.path.clone(),
        own_name: slot.session.doc.name.clone(),
        dedicated_owner_tab: owner,
        own_edit_in_place_assembly: None,
        shared_session: true,
        tabs: Rc::clone(tabs),
        writes: locks.writes.clone(),
    };
    if as_main && let Some(refusal) = unnamed_files_refusal(&ctx, Some(&slot.session), req) {
        return Some(refusal);
    }
    let targets = write_targets(&ctx, &slot.session, req);
    if let Some(refusal) = targets.iter().find_map(|target| ctx.write_refusal(turn, target)) {
        return Some(refusal);
    }
    if let Some(turn) = turn {
        ctx.reserve(turn, targets);
    }
    None
}

/// Why the Dedicated assistant of `owner_tab`, in its running turn, may not write the file at
/// `path`, or `None`, and then it has reserved it.
pub(super) fn admit_path_write(ctx: &LockContext, turn: Option<&TurnToken>, path: &str) -> Option<String> {
    let target = WriteTarget::file(ctx, path);
    if let Some(refusal) = ctx.write_refusal(turn, &target) {
        return Some(refusal);
    }
    if let Some(turn) = turn {
        ctx.reserve(turn, vec![target]);
    }
    None
}

/// The open tabs that have a Dedicated assistant.
fn dedicated_owner_tabs(app: &SolveApp) -> Vec<u64> {
    let shown = app.docs.active_dedicated_chat.then(|| app.docs.current_tab());
    shown.into_iter().chain(app.docs.background_slots().filter(|s| s.dedicated_chat).map(|s| s.tab)).collect()
}

/// Whether the open tab `peer_tab` is worked on by another Dedicated assistant than the one `turn`
/// belongs to, as its owner or because it reserved it. Each then writes its own design only, so a
/// sketch or an edit open in one does not hold the other.
pub(crate) fn is_worked_on_by_another_dedicated(app: &SolveApp, turn: Option<&TurnToken>, peer_tab: u64) -> bool {
    if !app.preferences.agent_shared_session || peer_tab == 0 {
        return false;
    }
    let Some(owner) = dedicated_owner_tab_for_turn(app, turn) else { return false };
    if peer_tab == owner {
        return false;
    }
    let owned = if peer_tab == app.docs.current_tab() {
        app.docs.active_dedicated_chat
    } else {
        app.docs.slot_for_tab(peer_tab).is_some_and(|s| s.dedicated_chat)
    };
    owned || {
        let path = app.docs.tab_index(peer_tab).and_then(|index| session_at(app, index)).and_then(|s| s.path.as_deref());
        let peer = WriteTarget::new(peer_tab, path, "");
        app.docs.dedicated_writes.held().iter().any(|w| w.owner_tab != owner && !w.target.folder && w.target.overlaps(&peer))
    }
}

/// The Dedicated assistant that already writes the design of `tab`, as the owner of another tab
/// with the same file or by a reservation: the name of its tab.
pub(super) fn writer_of_tab(ctx: &LockContext, tab: u64, path: Option<&str>) -> Option<String> {
    let target = WriteTarget::new(tab, path, "");
    ctx.subtrees()
        .iter()
        .find(|s| s.owner_tab != tab && target.is_own_design_of(s))
        .map(|s| s.owner_name.clone())
        .or_else(|| ctx.writes.held().iter().find(|w| w.owner_tab != tab && w.target.overlaps(&target)).map(|w| w.owner_name.clone()))
}

fn session_at(app: &SolveApp, index: usize) -> Option<&solidcraft_engine::Session> {
    if index == app.docs.active { Some(&app.session) } else { app.docs.slot(index).map(|s| &s.session) }
}

/// Whether a reservation still holds: work of its turn is not over, or its
/// assistant is open and its turn runs or left the design open with something unsaved or unfinished
/// in it.
fn still_held(app: &SolveApp, write: &mut DedicatedWrite) -> bool {
    let index = if write.target.tab != 0 {
        app.docs.tab_index(write.target.tab)
    } else {
        (0..app.docs.count()).find(|&i| {
            let path = session_at(app, i).and_then(|s| s.path.as_deref());
            // On a server nobody had allowed yet, the reservation knows the file by its text alone.
            let on_server = |p: &str| solidcraft_engine::io::vfs::remote(p).is_some() && crate::documents::same_path(p, &write.target.label);
            path.is_some_and(|p| Some(write_key(p, Some(p))) == write.target.key || on_server(p))
        })
    };
    // A file reserved while closed is known by its tab too once it is open.
    if let Some(index) = index.filter(|_| write.target.tab == 0) {
        write.target.tab = app.docs.tab_id_at(index).unwrap_or(0);
    }
    let turn = &write.turn;
    if app.chat_jobs.has_turn_work(turn)
        || app.control_job.as_ref().is_some_and(|job| job.belongs_to_turn(turn))
        || app.docs.background_slots().any(|s| s.jobs.chat_jobs.has_turn_work(turn))
    {
        return true;
    }
    let Some(chat) = dedicated_chat_for_owner(app, write.owner_tab) else { return false };
    if chat.active_turn().is_some_and(|running| Arc::ptr_eq(&running, turn)) {
        return true;
    }
    if write.target.folder {
        return false;
    }
    let Some(index) = index else { return false };
    let edited_in_place =
        if index == app.docs.active { app.edit_in_place.active.is_some() } else { app.docs.slot(index).is_some_and(|s| s.edit_in_place.is_some()) };
    edited_in_place || crate::documents::dirty(app, index) || session_at(app, index).is_some_and(|s| s.active_sketch.is_some())
}

/// Once a frame, before any request is read: end the reservations that no longer hold, and keep the
/// undo boundary of a turn that only reads a linked design at that design's last step, so that what
/// another assistant or the user did there meanwhile is never undone or merged with its own steps.
pub(super) fn settle(app: &mut SolveApp) {
    let writes = app.docs.dedicated_writes.clone();
    writes.held().retain_mut(|write| still_held(app, write));
    let owners = if app.preferences.agent_shared_session { dedicated_owner_tabs(app) } else { Vec::new() };
    for owner in owners {
        let Some(working) = dedicated_chat_for_owner(app, owner).and_then(super::AgentChat::target_tab).filter(|tab| *tab != owner && *tab != 0)
        else {
            continue;
        };
        if writes.held().iter().any(|w| w.owner_tab == owner && w.target.tab == working) {
            continue;
        }
        let Some(session) = app.docs.tab_index(working).and_then(|index| session_at(app, index)) else { continue };
        let (start, undo) = (Revision::of(&session.doc), UndoMark::revision(&session.undo));
        if let Some(turn) = dedicated_chat_for_owner_mut(app, owner).and_then(|chat| chat.turn.as_mut()) {
            turn.start = start;
            turn.start_undo = undo;
        }
    }
}
