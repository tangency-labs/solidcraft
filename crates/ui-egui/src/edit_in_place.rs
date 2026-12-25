//! Edit in place: double-clicking a linked component opens the design it comes from, with the
//! rest of the assembly drawn faded around it where the component sits, so its own timeline,
//! browser and commands are at hand. Finish Edit saves the part and goes back to the assembly,
//! which reads the link again.
//!
//! The part is an ordinary tab: saving, autosave, recovery, closing and quitting treat it as any
//! other design. The assembly around it is a picture of the assembly's tab, taken when the edit
//! starts and again after Update Links.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::config::RowKey;
use solidcraft_engine::doc::{Document, Mat, apply_point, mat_inverse, mat_mul};
use solidcraft_engine::geom::{Aabb3, MeshGeom};
use solidcraft_engine::io::design_lock::FileStamp;

use crate::SolveApp;
use crate::gpu::{GpuScene, INSTANCE_SIZE, InstanceLook, InstancedMesh, SharedTris};
use solidcraft_theme::Tokens;

/// One unique assembly mesh drawn faded at every placement around a part edited in place.
#[derive(Clone)]
pub struct ContextMesh {
    /// Stable [`InstancedMesh::key`] so the GPU retains uploaded vertex/index buffers across part edits.
    pub key: u64,
    /// Shared vertices and triangle indices in the mesh's own frame, built once per unique mesh.
    pub tris: Arc<SharedTris>,
    /// Each body's transform into the part's frame (3 × 4 row-major, as [`InstancedMesh::place`] takes).
    pub placements: Vec<[[f32; 4]; 3]>,
}

/// The configuration row to restore when leaving an edit in place that switched rows on entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreConfiguration {
    pub id: u64,
    pub identity: Option<u64>,
    pub name: String,
}

/// Configuration state for editing a linked design that selects a specific configuration row.
#[derive(Clone)]
pub struct LinkConfiguration {
    /// The link's target configuration row id and creation identity.
    pub row_id: u64,
    pub row_identity: Option<u64>,
    /// The target row's name once resolved in the source design (fallback for the banner).
    pub row_name: Option<String>,
}

/// Pending restoration of a source design's original saved configuration row and disk state
/// when Edit in Place temporarily switched away from it.
#[derive(Clone)]
pub struct SavedRowRestore {
    /// The source tab's original matching row before Edit in Place switched away from it.
    pub target: RestoreConfiguration,
    /// The source document before our automatic row switch on a clean tab.
    pub original_doc: Arc<Document>,
    /// The source visibility before our automatic row switch on a clean tab.
    pub original_visibility: solidcraft_engine::Visibility,
    /// The source document right after our automatic row switch + `mark_saved()`.
    pub entered_doc: Arc<Document>,
    /// The source file's disk stamp when this restoration state entered or last returned.
    pub entered_disk: Option<FileStamp>,
    /// A save during Edit in Place wrote a different configuration row to disk.
    pub disk_needs_save: bool,
}

/// The assembly around a part being edited in place.
#[derive(Clone)]
pub struct PartContext {
    /// The assembly's file and name.
    pub assembly: String,
    pub assembly_name: String,
    /// The open assembly session that started the edit.
    pub(crate) assembly_uid: u64,
    /// The part's file.
    pub part: String,
    /// The stored link path when this edit started, for matching without file access.
    pub(crate) link_path: String,
    /// The path as opened by the part tab. It may spell the same file differently.
    pub(crate) part_tab_path: Option<String>,
    /// The linked component edited, and the placement the assembly is drawn around.
    pub component: u64,
    pub placement: Vec<u64>,
    /// Selected configuration row when the link pins one (None for Saved state).
    pub configuration: Option<LinkConfiguration>,
    /// Pending restoration back to the source file's original saved row.
    pub restore: Option<SavedRowRestore>,
    /// How many of the assembly's bodies are drawn around the part.
    pub bodies: usize,
    /// Their unique meshes and placements in the part's frame, worked out once and drawn GPU-instanced.
    pub meshes: Arc<Vec<ContextMesh>>,
    /// Their extent in the part's frame, so fitting the view frames the assembly too.
    pub bounds: Aabb3,
    /// The part's tab was opened for this edit, so Finish Edit closes it again.
    pub opened: bool,
}

#[derive(Clone)]
struct RestoredForSave {
    part: String,
    doc: Arc<Document>,
    undo_len: usize,
}

/// Update Links run on the assembly while its part is edited in place.
struct Refresh {
    /// The assembly's file, and its document when the run started: a result for an assembly
    /// changed since is dropped (showing it changes nothing).
    assembly: String,
    base: Arc<solidcraft_engine::doc::Document>,
    /// The updated session, the linked files' disk stamps captured right before reading, and the
    /// command's reply.
    done: Receiver<Result<(Session, Vec<(u64, crate::linked_source::Stamp)>, Value), String>>,
}

/// The edit in place of the tab shown, and one waiting for its part to open.
#[derive(Default)]
pub struct EditInPlace {
    pub active: Option<PartContext>,
    pub(crate) pending: Option<PartContext>,
    /// Finish Edit is waiting for the save of the part at this file.
    finish_after_save: Option<String>,
    /// Finish Edit activated the original saved row before triggering a save for this file.
    restored_for_save: Option<RestoredForSave>,
    /// The pending `finish_after_save` write for this file completed successfully.
    finish_save_succeeded: bool,
    /// Error from the latest failed [`attach`], consumed by `file_load` callers.
    last_attach_error: Option<String>,
    /// The part's own agent asked to finish the edit of the part at this file during its turn.
    finish_after_turn: Option<String>,
    /// The assembly's own agent asked to edit this component of the assembly at this file, at
    /// this placement, during its turn.
    enter_after_turn: Option<(String, u64, Option<Vec<u64>>)>,
    refresh: Option<Refresh>,
    /// `component.edit_in_place` is run by the window ([`open`]), not as a command: its open may ask.
    ask: bool,
    /// Rolling back to the assembly after [`attach`] failed: do not start an automatic link refresh over the error.
    rolling_back: bool,
}

impl EditInPlace {
    /// Update Links is running on an assembly whose part is edited in place.
    pub fn refreshing(&self) -> bool {
        self.refresh.is_some()
    }

    pub(crate) fn refreshing_assembly_path(&self) -> Option<&str> {
        self.refresh.as_ref().map(|r| r.assembly.as_str())
    }
    /// Whether a pending `edit_in_place` open is waiting for `path` to open.
    pub(crate) fn pending_matches(&self, path: &str) -> bool {
        self.pending.as_ref().is_some_and(|c| crate::documents::same_path(&c.part, path))
    }

    pub(crate) fn rolling_back(&self) -> bool {
        self.rolling_back
    }

    pub(crate) fn pending_configuration_for(&self, path: &str) -> bool {
        self.pending.as_ref().is_some_and(|c| c.configuration.is_some() && crate::documents::same_path(&c.part, path))
    }

    pub(crate) fn take_attach_error(&mut self) -> Option<String> {
        self.last_attach_error.take()
    }
}

/// Whether the active design is currently waiting on a browser host save triggered by Finish Edit.
pub(crate) fn saving_finish_host(app: &SolveApp) -> bool {
    let Some(part) = app.edit_in_place.finish_after_save.as_deref() else {
        return false;
    };
    app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, part)) && crate::save_job::host_path_pending(app, part)
}

/// Record that `path` was saved with `saved_doc`: updates Finish Edit's pending save state and
/// whether disk currently matches the source file's original saved configuration row.
pub(crate) fn on_file_saved(app: &mut SolveApp, path: &str, saved_doc: &Document) {
    if app.edit_in_place.finish_after_save.as_deref().is_some_and(|part| crate::documents::same_path(part, path)) {
        app.edit_in_place.finish_save_succeeded = true;
    }
    if let Some(ctx) = crate::documents::edit_at_mut(app, path)
        && let Some(restore) = ctx.restore.as_mut()
    {
        let on_original = restore_target(saved_doc, &restore.target).is_some_and(|(id, _)| on_matching_row(saved_doc, id));
        restore.disk_needs_save = !on_original;
    }
}

/// A linked component the window edits in place when it is double-clicked: in a saved design
/// (its links are found from its file) with `double_click_components` on.
pub(crate) fn edits_on_double_click(app: &SolveApp, component: u64) -> bool {
    app.preferences.double_click_components
        && app.session.path.is_some()
        && app.session.doc.links.get(&component).is_some_and(|link| link.is_design())
}

/// A component double-clicked in the browser: a linked one is edited in place (Preferences:
/// `double_click_components`), any other, or any in a design not saved yet, is made the active
/// component (`component.activate` with `params`). Activate itself always does the latter.
pub(crate) fn double_click_component(app: &mut SolveApp, params: Value) {
    let component = params["component"].as_u64().unwrap_or(0);
    if edits_on_double_click(app, component) {
        let path = params["path"].as_array().map(|p| p.iter().filter_map(Value::as_u64).collect::<Vec<_>>());
        open(app, component, path);
    } else {
        let _ = app.run("component.activate", params);
    }
}

/// A face of the body `body` double-clicked in the view: the component the body belongs to, at
/// that body's placement, is edited in place when it is linked and activated otherwise. A body of
/// the design itself or of the active component is left alone, as are features. Whether it acted.
pub(crate) fn double_click_face(app: &mut SolveApp, body: &str) -> bool {
    if !app.preferences.double_click_components {
        return false;
    }
    let Some(component) = crate::open_meshing::session_world(&app.session).body(body).map(|b| b.component).filter(|c| *c != 0) else { return false };
    let placement = app
        .session
        .doc
        .placements()
        .into_iter()
        .filter(|(c, _, _)| *c == component)
        .map(|(_, path, _)| path)
        .find(|path| app.session.occurrence_bodies(path, true).is_ok_and(|bodies| bodies.iter().any(|b| b == body)));
    if edits_on_double_click(app, component) {
        open(app, component, placement);
        return true;
    }
    let active = app.session.active_component == component
        && (placement.is_none() || app.session.active_occurrence_path.is_none() || app.session.active_occurrence_path == placement);
    if active {
        return false;
    }
    let occurrence = placement.as_ref().and_then(|p| p.last().copied());
    app.run("component.activate", json!({"component": component, "occurrence": occurrence, "path": placement})).is_ok()
}

/// Something runs that a change of the design shown would spoil: a file being read, written or
/// picked, the assembly's refresh, or an undo, a queued command or a delete check, which would
/// land in the other design.
fn busy(app: &SolveApp) -> bool {
    app.file_picker_busy()
        || app.file_load.busy()
        || app.saving.is_some()
        || crate::save_job::host_pending(app, app.session.uid)
        || app.session.path.as_deref().is_some_and(|p| crate::save_job::host_path_pending(app, p))
        || app.edit_in_place.finish_after_save.as_deref().is_some_and(|p| crate::save_job::host_path_pending(app, p))
        || app.edit_in_place.refreshing()
        || app.deferred.is_some()
        || !app.deferred_queue.is_empty()
        || app.delete_check.is_some()
}

/// Why [`busy`]: the assembly's refresh, or something else that has to finish first.
fn busy_reason(app: &SolveApp) -> String {
    match &app.edit_in_place.refresh {
        Some(r) => tr!("ui.edit_in_place_refreshing", name = &file_name(&r.assembly)),
        None => tr!("ui.edit_in_place_wait").to_string(),
    }
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_stem().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

/// A dialog, tool, sketch or feature edit, or the parameters or design properties panel (with
/// text typed and not applied yet) is open in the design shown: leaving its tab would drop it.
fn working(app: &SolveApp) -> bool {
    app.dialog.is_some()
        || app.applying.is_some()
        || app.editing_state.is_some()
        || app.pending_feature_edit.is_some()
        || app.tool.is_some()
        || app.session.active_sketch.is_some()
        || app.params.is_some()
        || app.design_properties.is_some()
}

/// Column-major affine matrix `m` as the 3 × 4 row-major placement [`InstancedMesh::place`] takes.
fn mat_rows(m: &Mat) -> [[f32; 4]; 3] {
    [0, 1, 2].map(|r| [m[0][r] as f32, m[1][r] as f32, m[2][r] as f32, m[3][r] as f32])
}

/// Expand `bounds` by the 8 corners of `local` transformed by `m`.
fn add_transformed_bounds(bounds: &mut Aabb3, local: &Aabb3, m: &Mat) {
    if local.is_empty() {
        return;
    }
    for i in 0..8 {
        let corner = Vec3::new(
            if i & 1 == 0 { local.min.x } else { local.max.x },
            if i & 2 == 0 { local.min.y } else { local.max.y },
            if i & 4 == 0 { local.min.z } else { local.max.z },
        );
        bounds.add(apply_point(m, corner));
    }
}

/// The bodies of `session` around its linked component `component`, in that component's frame
/// at `placement`: how many, their grouped instanced meshes and their extent. `None` when the
/// placement is gone.
fn snapshot(session: &Session, component: u64, placement: &[u64]) -> Option<(usize, Vec<ContextMesh>, Aabb3)> {
    let frame = session.occurrence_placement(placement).ok().and_then(|p| mat_inverse(&p.world))?;
    let world = crate::open_meshing::session_world(session);
    let (mut bodies, mut meshes, mut bounds) = (0, Vec::<ContextMesh>::new(), Aabb3::default());
    let mut by_mesh: HashMap<usize, (Arc<solidcraft_engine::geom::Mesh>, Aabb3, Option<usize>)> = HashMap::new();
    // The part's own bodies are not around it: a linked assembly's are also those of the
    // components its link keeps for the assembly's own.
    let kept = session.doc.links.get(&component).and_then(|link| link.tree.as_ref());
    let own = |c: u64| c == component || kept.is_some_and(|tree| tree.components.values().any(|k| *k == c));
    for b in world.bodies.iter().filter(|b| !own(b.component) && session.body_visible(&b.name)) {
        let (mesh, placed) = b.mesh_in_place();
        let m = mat_mul(&frame, &placed);
        bodies += 1;
        let ptr = Arc::as_ptr(&mesh) as usize;
        let (local, slot) = match by_mesh.get(&ptr) {
            Some((held, local, slot)) if Arc::ptr_eq(held, &mesh) => (*local, *slot),
            _ => {
                let tris = crate::viewport::build_shared_tris(&mesh, Some(b));
                let local = if tris.indices.is_empty() { Aabb3::EMPTY } else { mesh.bounds() };
                let slot = (!tris.indices.is_empty()).then(|| {
                    let key = Arc::as_ptr(&tris) as usize as u64;
                    let idx = meshes.len();
                    meshes.push(ContextMesh { key, tris, placements: Vec::new() });
                    idx
                });
                by_mesh.insert(ptr, (mesh, local, slot));
                (local, slot)
            }
        };
        add_transformed_bounds(&mut bounds, &local, &m);
        if let Some(slot) = slot
            && let Some(group) = meshes.get_mut(slot)
        {
            group.placements.push(mat_rows(&m));
        }
    }
    Some((bodies, meshes, bounds))
}

/// Edit the linked component `component` in place at its placement `path` (default: its first),
/// as the window does it (a double-click, Edit in Place in its menu): `component.edit_in_place`,
/// with the questions an open can ask (a network location, a design open elsewhere) asked.
pub(crate) fn open(app: &mut SolveApp, component: u64, path: Option<Vec<u64>>) {
    let mut params = json!({ "component": component });
    if let Some(path) = path {
        params["path"] = json!(path);
    }
    app.edit_in_place.ask = true;
    let _ = app.run("component.edit_in_place", params);
    app.edit_in_place.ask = false;
}

/// `component.edit_in_place` ran: `result` names the component and its placement, and the window
/// opens the edit. Run as a command, it asks nothing: what would need a question fails instead.
pub(crate) fn command_ran(app: &mut SolveApp, result: &Value) -> Result<bool, String> {
    let component = result["component"].as_u64().unwrap_or(0);
    let path = result["path"].as_array().map(|p| p.iter().filter_map(Value::as_u64).collect::<Vec<_>>());
    let ask = app.edit_in_place.ask;
    // Leaving the tab would stop the design's agent in the middle of its turn unless the assistant
    // shares one session across design tabs (Part of #23624). Asked by a per-tab agent (a command,
    // which it sends during its turn), the part opens once the turn ends.
    if app.agent_chat.state() == crate::agent_chat::State::Busy
        && (ask || !app.preferences.agent_shared_session || !app.agent_chat.following_document)
    {
        if ask {
            return Err(tr!("ui.edit_in_place_agent_busy").to_string());
        }
        if app.edit_in_place.enter_after_turn.is_some() {
            return Err(tr!("ui.edit_in_place_already_queued").to_string());
        }
        // Everything that would make it fail at the turn's end fails it now.
        let (context, _) = prepare(app, component, path.clone(), false)?;
        app.edit_in_place.enter_after_turn = Some((context.assembly, component, path));
        app.set_status(tr!("ui.edit_in_place_opens_after_turn").to_string(), false);
        return Ok(true);
    }
    enter(app, component, path, ask).map(|()| false)
}

/// What holds up entering an edit from the design shown.
fn check_enter(app: &SolveApp) -> Result<(), String> {
    if busy(app) {
        return Err(busy_reason(app));
    }
    if working(app) {
        return Err(tr!("ui.edit_in_place_busy").to_string());
    }
    if app.session.path.is_none() {
        return Err(tr!("ui.edit_in_place_save_first").to_string());
    }
    Ok(())
}

/// Open the design the linked component `component` comes from, with the assembly around it as
/// its placement `path` (default: its first) puts it (`ask`: with the open's questions).
fn enter(app: &mut SolveApp, component: u64, path: Option<Vec<u64>>, ask: bool) -> Result<(), String> {
    let (context, link) = prepare(app, component, path, ask)?;
    let part = context.part.clone();
    app.edit_in_place.last_attach_error = None;
    app.edit_in_place.pending = Some(context);
    if !ask && app.agent_chat.following_document && app.preferences.agent_shared_session {
        let mut request = crate::file_load::Request::new(&part, crate::file_load::Kind::Open);
        request.chat_turn = app.agent_chat.active_turn();
        request.app_only = app.docs.app_only_caller;
        if let Err(e) = crate::file_load::begin_request(app, request) {
            app.edit_in_place.pending = None;
            return Err(e);
        }
    } else {
        crate::network_prompt::open_linked(app, &link);
    }
    Ok(())
}

fn host_save_busy(app: &SolveApp, session: &Session, path: &str) -> bool {
    crate::save_job::host_pending(app, session.uid) || crate::save_job::host_path_pending(app, path)
}

fn on_matching_row(doc: &Document, row_id: u64) -> bool {
    doc.configs.active_row().is_some_and(|r| r.id == row_id) && doc.configuration_matches()
}

fn validate_target_row<'a>(
    doc: &'a Document,
    part: &str,
    row_id: u64,
    row_identity: Option<u64>,
    lang: solidcraft_ui_text::Locale,
) -> Result<&'a solidcraft_engine::doc::config::ConfigRow, String> {
    let Some(row) = doc.configs.row(RowKey::Id(row_id)) else {
        return Err(tr!(lang, "ui.edit_in_place_configuration_missing", name = &file_name(part)));
    };
    if doc.configs.row_identity(row_id) != row_identity {
        return Err(tr!(lang, "ui.edit_in_place_configuration_replaced", name = &file_name(part)));
    }
    Ok(row)
}

fn restore_target(doc: &Document, restore: &RestoreConfiguration) -> Option<(u64, String)> {
    let row = doc.configs.row(RowKey::Id(restore.id))?;
    (doc.configs.row_identity(restore.id) == restore.identity).then(|| (restore.id, row.name.clone()))
}

fn activate_row_silently(session: &mut Session, row_id: u64) -> Result<(), String> {
    let undo = std::mem::take(&mut session.undo);
    let redo = std::mem::take(&mut session.redo);
    let result = session.execute("config.activate", &json!({"row": row_id}));
    session.undo = undo;
    session.redo = redo;
    result.map_err(|e| e.to_string())?;
    session.mark_saved();
    Ok(())
}

fn saved_during_edit(session: &Session, restore: &SavedRowRestore) -> bool {
    restore.disk_needs_save
        || session.disk != restore.entered_disk
        || (!Arc::ptr_eq(&session.doc, &restore.entered_doc) && *session.doc != *restore.entered_doc)
}

fn matches_original_disk_state(session: &Session, restore: &SavedRowRestore) -> bool {
    !restore.disk_needs_save
        && session.disk == restore.entered_disk
        && (Arc::ptr_eq(&session.doc, &restore.original_doc) || *session.doc == *restore.original_doc)
        && session.visibility == restore.original_visibility
        && !session.moved_uncaptured()
        && session.forms_prototype.is_none()
}

/// The edit [`enter`] would start, and the link it opens, or why it can't: everything is checked
/// and nothing changes.
fn prepare(app: &mut SolveApp, component: u64, path: Option<Vec<u64>>, ask: bool) -> Result<(PartContext, Value), String> {
    check_enter(app)?;
    let Some(assembly) = app.session.path.clone() else {
        return Err(tr!("ui.edit_in_place_save_first").to_string());
    };
    let Some(model_link) = app.session.doc.links.get(&component) else {
        return Err(app.tr_label("ui.relink_not_linked").to_string());
    };
    let link_path = model_link.path.clone();
    let configuration =
        model_link.configuration.map(|row_id| LinkConfiguration { row_id, row_identity: model_link.configuration_identity, row_name: None });
    let links = app.session.execute("component.links", &json!({})).map_err(|e| e.to_string())?;
    let Some(link) = links["links"].as_array().into_iter().flatten().find(|l| l["component"].as_u64() == Some(component)).cloned() else {
        return Err(app.tr_label("ui.relink_not_linked").to_string());
    };
    let Some(part) = link["file"].as_str().map(str::to_string) else {
        return Err(app.tr_label("ui.relink_not_linked").to_string());
    };
    if crate::documents::same_path(&assembly, &part) {
        return Err(format!("Cannot edit {} in place inside itself", file_name(&part)));
    }
    // Walk the active Edit in Place ancestor chain to prevent circular editing hierarchies
    // (`A -> B -> A`) and prevent overwriting an existing tab's context from another assembly.
    let mut visited = vec![assembly.clone()];
    let mut cursor = app.edit_in_place.active.as_ref().map(|c| c.assembly.clone());
    while let Some(ancestor) = cursor {
        if crate::documents::same_path(&ancestor, &part) {
            return Err(format!("Cannot edit {} in place while it is already an active Edit in Place ancestor", file_name(&part)));
        }
        if visited.iter().any(|p| crate::documents::same_path(p, &ancestor)) {
            break;
        }
        visited.push(ancestor.clone());
        cursor = crate::documents::slot_for_path(app, &ancestor).and_then(|slot| slot.edit_in_place_assembly().map(str::to_string));
    }
    if let Some(slot) = crate::documents::slot_for_path(app, &part) {
        if let Some(existing_assembly) = slot.edit_in_place_assembly()
            && !crate::documents::same_path(existing_assembly, &assembly)
        {
            return Err(format!("{} is already being edited in place from another assembly", file_name(&part)));
        }
        if slot.is_busy_for_edit_in_place() || app.file_load.holds_tab(slot.tab, Some(&part)) || app.agent_chat.is_busy_on_tab(slot.tab) {
            return Err(format!("Finish the active edit or operation in {} before editing it in place", file_name(&part)));
        }
    }
    if let Some(existing) = crate::documents::session_at(app, &part) {
        let lang = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
        let existing_restore = crate::documents::edit_at(app, &part).and_then(|e| e.restore.as_ref());
        if let Some(cfg) = &configuration {
            validate_target_row(&existing.doc, &part, cfg.row_id, cfg.row_identity, lang)?;
            if !on_matching_row(&existing.doc, cfg.row_id) {
                if existing.is_dirty() || crate::documents::slot_busy_at(app, &part) || host_save_busy(app, existing, &part) {
                    return Err(tr!(lang, "ui.edit_in_place_configuration_dirty_open", name = &file_name(&part)));
                }
                if existing_restore.is_none() && !existing.doc.configuration_matches() {
                    return Err(tr!(lang, "ui.edit_in_place_configuration_unmatched", name = &file_name(&part)));
                }
            }
        } else if let Some(orig) = existing_restore.map(|r| &r.target) {
            let restore_id = match validate_target_row(&existing.doc, &part, orig.id, orig.identity, lang) {
                Ok(row) => row.id,
                Err(reason) => {
                    return Err(tr!(
                        lang,
                        "ui.edit_in_place_configuration_restore_failed",
                        configuration = &orig.name,
                        name = &file_name(&part),
                        error = &reason
                    ));
                }
            };
            if !on_matching_row(&existing.doc, restore_id)
                && (existing.is_dirty() || crate::documents::slot_busy_at(app, &part) || host_save_busy(app, existing, &part))
            {
                return Err(tr!(lang, "ui.edit_in_place_configuration_dirty_open", name = &file_name(&part)));
            }
        }
    }
    if !ask {
        // A network location not allowed yet, a missing file or one open in another SolidCraft
        // would ask or stop the open: as a command, that is its answer.
        if link["found"] != true {
            return Err(format!("{part}: {}", link["reason"].as_str().or(link["host"].as_str()).unwrap_or("not found")));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if app.locks.is_some()
            && crate::documents::session_at(app, &part).is_none()
            && solidcraft_engine::io::design_lock::held_elsewhere(std::path::Path::new(&part), solidcraft_engine::io::design_lock::now_secs())
                .is_some()
        {
            return Err(tr!("ui.edit_in_place_open_elsewhere", name = &file_name(&part)));
        }
    }
    let placement = path.unwrap_or_else(|| app.session.doc.first_path(component));
    let Some((bodies, meshes, bounds)) = snapshot(&app.session, component, &placement) else {
        return Err(app.tr_label("ui.relink_not_linked").to_string());
    };
    let opened = crate::documents::session_at(app, &part).is_none();
    let context = PartContext {
        assembly,
        assembly_name: app.session.doc.name.clone(),
        assembly_uid: app.session.uid,
        part,
        link_path,
        part_tab_path: None,
        component,
        placement,
        configuration,
        restore: None,
        bodies,
        meshes: Arc::new(meshes),
        bounds,
        opened,
    };
    Ok((context, link))
}

fn fail_attach(app: &mut SolveApp, context: &PartContext, old: Option<PartContext>, error: String) {
    let part_tab = app.docs.active;
    let should_close = context.opened && old.is_none();
    app.edit_in_place.active = old;
    app.edit_in_place.rolling_back = true;
    let _ = crate::documents::reuse_path(app, &context.assembly);
    app.edit_in_place.rolling_back = false;
    if should_close {
        crate::documents::close(app, part_tab, true);
    }
    app.edit_in_place.last_attach_error = Some(error.clone());
    app.set_localized_status(error, true);
}

/// The design shown has become the part an edit waits for: the edit starts there. An edit whose
/// part did not open (the open failed or was cancelled) is dropped by [`tick`].
pub(crate) fn attach(app: &mut SolveApp) {
    let shown = app.session.path.as_deref();
    let Some(mut context) = app.edit_in_place.pending.take_if(|c| shown.is_some_and(|p| crate::documents::same_path(p, &c.part))) else {
        return;
    };
    app.edit_in_place.last_attach_error = None;
    // Entered again in a tab an earlier edit opened: that tab is still this edit's to close.
    let old = app.edit_in_place.active.as_ref().filter(|c| crate::documents::same_path(&c.part, &context.part)).cloned();
    if let Some(old) = &old {
        context.opened |= old.opened;
    }
    let old_restore = old.as_ref().and_then(|o| o.restore.clone());
    let lang = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    if let Some(cfg) = context.configuration.as_mut() {
        let row_name = match validate_target_row(&app.session.doc, &context.part, cfg.row_id, cfg.row_identity, lang) {
            Ok(row) => row.name.clone(),
            Err(error) => {
                fail_attach(app, &context, old, error);
                return;
            }
        };
        cfg.row_name = Some(row_name.clone());
        if on_matching_row(&app.session.doc, cfg.row_id) {
            context.restore = old_restore;
        } else {
            if app.session.is_dirty() || working(app) || host_save_busy(app, &app.session, &context.part) {
                let error = tr!(lang, "ui.edit_in_place_configuration_dirty_open", name = &file_name(&context.part));
                fail_attach(app, &context, old, error);
                return;
            }
            if let Some(prev) = old_restore {
                let prev_saved = saved_during_edit(&app.session, &prev);
                let same_as_saved = prev.target.id == cfg.row_id && prev.target.identity == cfg.row_identity;
                if let Err(error) = activate_row_silently(&mut app.session, cfg.row_id) {
                    let error = tr!(
                        lang,
                        "ui.edit_in_place_configuration_activate_failed",
                        name = &file_name(&context.part),
                        configuration = &row_name,
                        error = &error
                    );
                    fail_attach(app, &context, old, error);
                    return;
                }
                context.restore = (!same_as_saved || prev_saved).then(|| SavedRowRestore {
                    target: prev.target,
                    original_doc: prev.original_doc,
                    original_visibility: prev.original_visibility,
                    entered_doc: app.session.doc.clone(),
                    entered_disk: if same_as_saved { app.session.disk } else { prev.entered_disk },
                    disk_needs_save: prev_saved,
                });
            } else {
                let Some(row) = app.session.doc.configs.active_row().filter(|_| app.session.doc.configuration_matches()) else {
                    let error = tr!(lang, "ui.edit_in_place_configuration_unmatched", name = &file_name(&context.part));
                    fail_attach(app, &context, old, error);
                    return;
                };
                let target = RestoreConfiguration { id: row.id, identity: app.session.doc.configs.row_identity(row.id), name: row.name.clone() };
                let original_doc = app.session.doc.clone();
                let original_visibility = app.session.visibility.clone();
                let entered_disk = app.session.disk;
                if let Err(error) = activate_row_silently(&mut app.session, cfg.row_id) {
                    let error = tr!(
                        lang,
                        "ui.edit_in_place_configuration_activate_failed",
                        name = &file_name(&context.part),
                        configuration = &row_name,
                        error = &error
                    );
                    fail_attach(app, &context, old, error);
                    return;
                }
                context.restore = Some(SavedRowRestore {
                    target,
                    original_doc,
                    original_visibility,
                    entered_doc: app.session.doc.clone(),
                    entered_disk,
                    disk_needs_save: false,
                });
            }
            app.open_meshing = None;
        }
    } else if let Some(prev) = old_restore {
        let (restore_id, restore_name) = match validate_target_row(&app.session.doc, &context.part, prev.target.id, prev.target.identity, lang) {
            Ok(row) => (row.id, row.name.clone()),
            Err(reason) => {
                let error = tr!(
                    lang,
                    "ui.edit_in_place_configuration_restore_failed",
                    configuration = &prev.target.name,
                    name = &file_name(&context.part),
                    error = &reason
                );
                fail_attach(app, &context, old, error);
                return;
            }
        };
        if !on_matching_row(&app.session.doc, restore_id) {
            if app.session.is_dirty() || working(app) || host_save_busy(app, &app.session, &context.part) {
                let error = tr!(lang, "ui.edit_in_place_configuration_dirty_open", name = &file_name(&context.part));
                fail_attach(app, &context, old, error);
                return;
            }
            let prev_saved = saved_during_edit(&app.session, &prev);
            if let Err(error) = activate_row_silently(&mut app.session, restore_id) {
                let error = tr!(
                    lang,
                    "ui.edit_in_place_configuration_restore_failed",
                    configuration = &restore_name,
                    name = &file_name(&context.part),
                    error = &error
                );
                fail_attach(app, &context, old, error);
                return;
            }
            app.open_meshing = None;
            context.restore = prev_saved.then(|| SavedRowRestore {
                target: prev.target,
                original_doc: prev.original_doc,
                original_visibility: prev.original_visibility,
                entered_doc: app.session.doc.clone(),
                entered_disk: app.session.disk,
                disk_needs_save: true,
            });
        } else if prev.disk_needs_save && app.session.disk == prev.entered_disk {
            context.restore = Some(prev);
        }
    }
    context.part_tab_path = app.session.path.clone();
    app.edit_in_place.active = Some(context);
    app.fit_view();
}

/// Whether `session` is currently refreshing its links for a part edited in place.
pub(crate) fn is_refreshing_assembly(app: &SolveApp, session: &Session) -> bool {
    let Some(r) = app.edit_in_place.refresh.as_ref() else { return false };
    session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &r.assembly))
}

/// The name of the design shown, while it reads its links for a part edited in place (it is
/// not saved until the read is done).
pub(crate) fn refreshing_assembly(app: &SolveApp) -> Option<String> {
    is_refreshing_assembly(app, &app.session).then(|| app.session.doc.name.clone())
}

/// A refresh of the assembly at `assembly` that never finishes, for tests of what waits for it.
/// Only one test asks for it, and that test is `#[cfg(unix)]`, so on Windows nothing calls this
/// and clippy denies the build.
#[cfg(all(test, unix))]
pub(crate) fn fake_refresh(app: &mut SolveApp, assembly: &str) {
    let (tx, done) = std::sync::mpsc::channel();
    std::mem::forget(tx);
    app.edit_in_place.refresh = Some(Refresh { assembly: assembly.to_string(), base: app.session.doc.clone(), done });
}

/// Update Links pressed while a part is edited in place: the assembly's tab reads its links again
/// (off the window thread), and the picture around the part follows.
pub(crate) fn refresh(app: &mut SolveApp) {
    // A refresh already running is the one asked for.
    if app.edit_in_place.refreshing() {
        return;
    }
    if busy(app) {
        app.set_status(busy_reason(app), true);
        return;
    }
    let Some(assembly) = app.edit_in_place.active.as_ref().map(|c| c.assembly.clone()) else { return };
    let Some(session) = crate::documents::session_at(app, &assembly) else {
        let name = app.edit_in_place.active.as_ref().map(|c| c.assembly_name.clone()).unwrap_or_default();
        app.set_localized_status(tr!("ui.edit_in_place_assembly_closed", name = &name), true);
        return;
    };
    // Unlike inspection-only `browser_links::refresh` (`scratch_for_links`), `component.update_links`
    // needs the pre-update `Model` feature states for face rebinding and `take_refresh` merges back via
    // `accept_computed`, so this path keeps `session.scratch()`.
    let mut scratch = session.scratch();
    // Link paths are kept relative to the design's own file.
    scratch.path.clone_from(&session.path);
    let base = session.doc.clone();
    let track_stamps = app.preferences.update_changed_links;
    let (tx, done) = std::sync::mpsc::channel();
    let run = move || {
        // Capture disk stamps off the UI thread right before `component.update_links` reads files.
        let stamps = crate::linked_source::stamps_of(&mut scratch, track_stamps);
        let r = scratch.execute("component.update_links", &json!({})).map(|reply| (scratch, stamps, reply)).map_err(|e| e.to_string());
        let _ = tx.send(r);
    };
    #[cfg(not(target_arch = "wasm32"))]
    if std::thread::Builder::new().name("edit-in-place-links".into()).spawn(run).is_err() {
        app.set_status(tr!("ui.edit_in_place_refresh_stopped").to_string(), true);
        return;
    }
    #[cfg(target_arch = "wasm32")]
    run();
    app.edit_in_place.refresh = Some(Refresh { assembly, base, done });
    let name = app.edit_in_place.active.as_ref().map(|c| c.assembly_name.clone()).unwrap_or_default();
    app.set_localized_status(tr!("ui.edit_in_place_refreshing", name = &name), false);
}

/// Take up a finished refresh: the assembly's tab adopts it when it is still the assembly the
/// run started from, and the picture around the part is taken again.
fn take_refresh(app: &mut SolveApp) {
    let Some(r) = &app.edit_in_place.refresh else { return };
    // An undo, a command or a feature still being computed in the assembly goes first: taken up
    // under it, the refresh would be what it undoes or what it is refused for.
    let shown = app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &r.assembly));
    if shown && (app.deferred.is_some() || !app.deferred_queue.is_empty() || app.applying.is_some()) {
        return;
    }
    let result = match r.done.try_recv() {
        Ok(result) => result,
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(tr!("ui.edit_in_place_refresh_stopped").to_string()),
    };
    let Some(r) = app.edit_in_place.refresh.take() else { return };
    let (mut computed, stamps, reply) = match result {
        Ok(computed) => computed,
        Err(e) => {
            app.set_status(e, true);
            return;
        }
    };
    let Some(session) = crate::documents::session_at_mut(app, &r.assembly) else { return };
    if !Arc::ptr_eq(&session.doc, &r.base) {
        app.set_status(tr!("ui.edit_in_place_refresh_dropped").to_string(), true);
        return;
    }
    // What changed in the assembly meanwhile without changing its document (a pick, an
    // activation, a component dragged but not captured) stays.
    computed.selection.clone_from(&session.selection);
    computed.active_sketch = session.active_sketch;
    computed.active_component = session.active_component;
    computed.active_occurrence_path.clone_from(&session.active_occurrence_path);
    let occurrences = &computed.doc.occurrences;
    computed.pending_moves =
        session.pending_moves.iter().filter(|(id, _)| occurrences.iter().any(|o| o.id == **id)).map(|(id, m)| (*id, *m)).collect();
    if let Err(error) = session.accept_computed(computed) {
        app.set_status(error.to_string(), true);
        return;
    }
    // Every link was read as its file was when the run started: one saved since is read again
    // when the assembly's tab comes back.
    crate::documents::record_stamps_at(app, &r.assembly, &stamps);
    // Every edit of a part of this assembly, in the tab shown or another, is drawn around anew.
    let of_assembly = |c: &&mut PartContext| crate::documents::same_path(&c.assembly, &r.assembly);
    let placements: Vec<(u64, Vec<u64>)> =
        crate::documents::edits_mut(app).into_iter().filter(of_assembly).map(|c| (c.component, c.placement.clone())).collect();
    let snaps: Vec<_> = placements
        .iter()
        .map(|(component, placement)| crate::documents::session_at(app, &r.assembly).and_then(|s| snapshot(s, *component, placement)))
        .collect();
    for (context, snap) in crate::documents::edits_mut(app).into_iter().filter(of_assembly).zip(snaps) {
        if let Some((bodies, meshes, bounds)) = snap {
            (context.bodies, context.meshes, context.bounds) = (bodies, Arc::new(meshes), bounds);
        }
    }
    let language = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    app.set_status(
        language
            .format("ui.command_done", &[("command", language.command("component.update_links", crate::command_label("component.update_links")))]),
        false,
    );
    // As Update Links in the assembly's own tab: what it could not do is said.
    crate::file_load::say_update_problems(app, &reply);
}

/// Finish Edit from the window (its button, the back button): a part with changes is saved
/// first, with whatever the save asks, and the edit finishes once the save is done.
pub(crate) fn finish(app: &mut SolveApp) {
    if let Err(why) = finish_with(app, true) {
        app.set_status(why, true);
    }
}

/// `component.finish_edit` run as a command: it opens nothing, so a part with changes is
/// refused (save it first), as is anything else that holds Finish Edit up. The refusal is
/// its error, which the caller reports; `true`: it waits for the end of the agent's turn.
pub(crate) fn finish_command(app: &mut SolveApp) -> Result<bool, String> {
    finish_with(app, false)
}

/// Save the part (`save`: and wait for it), go back to the assembly, close the part's tab when
/// the edit opened it and read the assembly's links again. `true`: it waits for the agent.
fn finish_with(app: &mut SolveApp, save: bool) -> Result<bool, String> {
    let Some(part) = app.edit_in_place.active.as_ref().map(|c| c.part.clone()) else {
        return Err(tr!("ui.edit_in_place_none").to_string());
    };
    if busy(app) {
        return Err(busy_reason(app));
    }
    if !can_finish(app) {
        return Err(tr!("ui.edit_in_place_busy").to_string());
    }
    // Saved to another file (Save As, a copy of a read-only design): the assembly still links this one.
    if !app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &part)) {
        return Err(tr!("ui.edit_in_place_saved_elsewhere", name = &file_name(&part)));
    }
    if app.session.is_dirty()
        && app.edit_in_place.active.as_ref().and_then(|c| c.restore.as_ref()).is_some_and(|r| matches_original_disk_state(&app.session, r))
    {
        app.session.mark_saved();
    }
    let dirty = app.session.is_dirty();
    let lang = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let restore_state = app.edit_in_place.active.as_ref().and_then(|c| c.restore.as_ref());
    let restore_row = match restore_state {
        Some(r) => match validate_target_row(&app.session.doc, &part, r.target.id, r.target.identity, lang) {
            Ok(row) => Some((r.target.id, row.name.clone())),
            Err(reason) => {
                return Err(tr!(
                    lang,
                    "ui.edit_in_place_configuration_restore_failed",
                    configuration = &r.target.name,
                    name = &file_name(&part),
                    error = &reason
                ));
            }
        },
        None => None,
    };
    let restore_needed = restore_row.filter(|(id, _)| !on_matching_row(&app.session.doc, *id));
    let needs_restore_save = !dirty
        && restore_state.is_some_and(|r| {
            if restore_needed.is_some() { saved_during_edit(&app.session, r) } else { r.disk_needs_save && app.session.disk == r.entered_disk }
        });
    if dirty {
        if !save {
            return Err(tr!("ui.edit_in_place_not_saved").to_string());
        }
        let activated = if let Some((restore_id, restore_name)) = restore_needed {
            // Finishing never leaves the part on a row the edit broke (#28994): refused, it stays
            // on the link's row.
            app.session.execute("config.activate", &json!({"row": restore_id, "refuse_failures": true})).map_err(|e| {
                tr!(
                    lang,
                    "ui.edit_in_place_configuration_restore_failed",
                    configuration = &restore_name,
                    name = &file_name(&part),
                    error = &e.to_string()
                )
            })?;
            Some(RestoredForSave { part: part.clone(), doc: app.session.doc.clone(), undo_len: app.session.undo.len() })
        } else {
            None
        };
        app.edit_in_place.restored_for_save = activated;
        app.edit_in_place.finish_save_succeeded = false;
        app.edit_in_place.finish_after_save = Some(part);
        crate::toolbar::save(app);
        return Ok(false);
    }
    if needs_restore_save {
        if save {
            let activated = if let Some((restore_id, restore_name)) = restore_needed {
                app.session.execute("config.activate", &json!({"row": restore_id, "refuse_failures": true})).map_err(|e| {
                    tr!(
                        lang,
                        "ui.edit_in_place_configuration_restore_failed",
                        configuration = &restore_name,
                        name = &file_name(&part),
                        error = &e.to_string()
                    )
                })?;
                Some(RestoredForSave { part: part.clone(), doc: app.session.doc.clone(), undo_len: app.session.undo.len() })
            } else {
                None
            };
            app.edit_in_place.restored_for_save = activated;
            app.edit_in_place.finish_save_succeeded = false;
            app.edit_in_place.finish_after_save = Some(part);
            crate::toolbar::save(app);
            return Ok(false);
        }
        if app.agent_chat.state() == crate::agent_chat::State::Busy && (!app.preferences.agent_shared_session || !app.agent_chat.following_document) {
            app.edit_in_place.finish_after_turn = Some(part);
            app.set_status(tr!("ui.edit_in_place_after_turn").to_string(), false);
            return Ok(true);
        }
        if let Some(active) = app.edit_in_place.active.as_ref()
            && crate::documents::session_at(app, &active.assembly).is_none()
        {
            return Err(tr!("ui.edit_in_place_assembly_closed", name = &active.assembly_name));
        }
        if app.services.persist_design.is_some() && app.session.read_only {
            return Err(tr!("document.read_only_save").to_string());
        }
        let activated = if let Some((restore_id, restore_name)) = restore_needed {
            app.session.execute("config.activate", &json!({"row": restore_id, "refuse_failures": true})).map_err(|e| {
                tr!(
                    lang,
                    "ui.edit_in_place_configuration_restore_failed",
                    configuration = &restore_name,
                    name = &file_name(&part),
                    error = &e.to_string()
                )
            })?;
            Some(RestoredForSave { part: part.clone(), doc: app.session.doc.clone(), undo_len: app.session.undo.len() })
        } else {
            None
        };
        if app.services.persist_design.is_some() {
            if let Err(e) = crate::save_job::start_host_default(app, "file.save", crate::toolbar::provenance_params(app)) {
                if let Some(r) = activated
                    && Arc::ptr_eq(&app.session.doc, &r.doc)
                    && app.session.undo.len() == r.undo_len
                {
                    let _ = app.session.execute("edit.undo", &json!({}));
                }
                return Err(e);
            }
            app.edit_in_place.restored_for_save = activated;
            app.edit_in_place.finish_save_succeeded = false;
            app.edit_in_place.finish_after_save = Some(part);
            return Ok(true);
        }
        if let Err(e) = app.session.execute("file.save", &json!({})) {
            if let Some(r) = activated
                && Arc::ptr_eq(&app.session.doc, &r.doc)
                && app.session.undo.len() == r.undo_len
            {
                let _ = app.session.execute("edit.undo", &json!({}));
            }
            return Err(e.to_string());
        }
        if let Some(active) = app.edit_in_place.active.as_mut() {
            active.restore = None;
        }
    }
    // Leaving the tab would stop the part's agent in the middle of its turn unless the assistant
    // shares one session across design tabs (Part of #23624). Asked by a per-tab agent (a command,
    // which it can only send during its turn), the edit finishes once the turn ends.
    if app.agent_chat.state() == crate::agent_chat::State::Busy
        && (save || !app.preferences.agent_shared_session || !app.agent_chat.following_document)
    {
        if save {
            return Err(tr!("ui.edit_in_place_agent_busy").to_string());
        }
        app.edit_in_place.finish_after_turn = Some(part);
        app.set_status(tr!("ui.edit_in_place_after_turn").to_string(), false);
        return Ok(true);
    }
    let Some(context) = app.edit_in_place.active.take() else { return Ok(false) };
    if crate::documents::session_at(app, &context.assembly).is_none() {
        let why = tr!("ui.edit_in_place_assembly_closed", name = &context.assembly_name);
        app.edit_in_place.active = Some(context);
        return Err(why);
    }
    if !context.opened
        && let Some(restore) = &context.restore
        && let Some((restore_id, restore_name)) = restore_target(&app.session.doc, &restore.target)
        && !on_matching_row(&app.session.doc, restore_id)
        && let Err(error) = activate_row_silently(&mut app.session, restore_id)
    {
        app.edit_in_place.active = Some(context);
        return Err(tr!(
            lang,
            "ui.edit_in_place_configuration_restore_failed",
            configuration = &restore_name,
            name = &file_name(&part),
            error = &error
        ));
    }
    let part_tab = app.docs.active;
    if !matches!(crate::documents::reuse_path(app, &context.assembly), Ok(true)) {
        let why = tr!("ui.edit_in_place_assembly_closed", name = &context.assembly_name);
        app.edit_in_place.active = Some(context);
        return Err(why);
    }
    if context.opened {
        crate::documents::close(app, part_tab, false);
    }
    // Coming back to its tab reads what changed, unless it read nothing (`update_changed_links`
    // off, the web build without file times): then the part is read here.
    if (!app.preferences.update_changed_links || cfg!(target_arch = "wasm32")) && app.file_load.idle() {
        let mut request = crate::file_load::Request::new("", crate::file_load::Kind::UpdateLinks);
        request.options.insert("component".into(), json!(context.component));
        request.design = Some(context.assembly);
        let _ = crate::file_load::begin_request(app, request);
    }
    Ok(false)
}

/// Nothing is under way in the part that leaving its tab would cut short or that waits for an
/// answer: a dialog or tool, a feature being computed or edited, a sketch, a prompt or Home.
fn can_finish(app: &SolveApp) -> bool {
    !working(app)
        && !app.docs.save_prompt_busy()
        && app.network_prompt.is_none()
        && app.lock_prompts.is_empty()
        && !app.disk_prompt
        && app.tree.capture_prompt.is_none()
        && !app.home.open
}

/// Each frame: a refresh that finished is taken up; an edit waiting for a part that nothing will
/// open any more is dropped; and Finish Edit goes on once the part's save is done, in the
/// part's own tab (a save that failed, was cancelled or went elsewhere leaves the edit as it was).
pub(crate) fn tick(app: &mut SolveApp) {
    take_refresh(app);
    if app.edit_in_place.pending.is_some() && !app.file_load.busy() && app.network_prompt.is_none() && app.lock_prompts.is_empty() {
        app.edit_in_place.pending = None;
    }
    let waiting = app.saving.is_some()
        || app.file_picker.is_some()
        || app.disk_prompt
        || app.tree.capture_prompt.is_some()
        || app.edit_in_place.finish_after_save.as_deref().is_some_and(|part| crate::save_job::host_path_pending(app, part));
    if !waiting && let Some(part) = app.edit_in_place.finish_after_save.take() {
        let restored = app.edit_in_place.restored_for_save.take();
        let saved = std::mem::take(&mut app.edit_in_place.finish_save_succeeded);
        let shown = app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &part));
        if saved {
            if let Some(ctx) = crate::documents::edit_at_mut(app, &part) {
                ctx.restore = None;
            }
            if shown && !app.session.is_dirty() {
                finish(app);
            }
        } else if shown {
            if let Some(r) = restored
                && crate::documents::same_path(&r.part, &part)
                && Arc::ptr_eq(&app.session.doc, &r.doc)
                && app.session.undo.len() == r.undo_len
            {
                let _ = app.session.execute("edit.undo", &json!({}));
            }
            app.set_status(tr!("ui.edit_in_place_not_saved").to_string(), true);
        } else if let Some(r) = restored
            && crate::documents::same_path(&r.part, &part)
            && let Some(session) = crate::documents::session_at_mut(app, &part)
            && session.is_dirty()
            && Arc::ptr_eq(&session.doc, &r.doc)
            && session.undo.len() == r.undo_len
        {
            let _ = session.execute("edit.undo", &json!({}));
        }
    }
    // The agent's turn ended: the finish it asked for goes on, as the command would have, in the
    // part's own tab (shown elsewhere, or edited differently since, it is dropped). What runs in
    // the design meanwhile (an undo, a file being written) is waited for, not a reason to drop it.
    let after_turn = app.agent_chat.state() != crate::agent_chat::State::Busy && !busy(app);
    if after_turn
        && let Some(part) = app.edit_in_place.finish_after_turn.take()
        && app.edit_in_place.active.as_ref().is_some_and(|c| crate::documents::same_path(&c.part, &part))
        && let Err(why) = finish_with(app, false)
    {
        app.set_status(why, true);
    }
    // Likewise the edit the assembly's agent asked for, from the assembly's tab.
    if after_turn
        && !busy(app)
        && let Some((assembly, component, path)) = app.edit_in_place.enter_after_turn.take()
        && app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &assembly))
        && let Err(why) = enter(app, component, path, false)
    {
        app.set_status(why, true);
    }
}

/// The agent's turn was stopped: what it asked to do once the turn ended is not done.
pub(crate) fn forget_after_turn(app: &mut SolveApp) {
    app.edit_in_place.finish_after_turn = None;
    app.edit_in_place.enter_after_turn = None;
}

/// The mouse's back button (or a keyboard's Back key) pressed while a part is edited in place:
/// Finish Edit, which says why when something open in the part holds it up.
pub(crate) fn back(app: &mut SolveApp) {
    if app.edit_in_place.active.is_some() {
        finish(app);
    }
}

/// What the scene key needs of the edit: the assembly picture shown (0: none).
pub(crate) fn scene_key(app: &SolveApp) -> usize {
    app.edit_in_place.active.as_ref().map_or(0, |c| Arc::as_ptr(&c.meshes) as usize)
}

/// The extent of the assembly around the part, when one is shown.
pub(crate) fn bounds(app: &SolveApp) -> Option<Aabb3> {
    app.edit_in_place.active.as_ref().map(|c| c.bounds).filter(|b| !b.is_empty())
}

/// Draw the assembly around the part, faded and out of reach of picks.
pub(crate) fn draw_context(app: &SolveApp, sc: &mut GpuScene) {
    let Some(context) = &app.edit_in_place.active else { return };
    if context.meshes.is_empty() {
        return;
    }
    let col = sc.color(crate::viewport::c4(Tokens::get().body.gamma_multiply(0.35)));
    sc.instanced.reserve(context.meshes.len());
    for group in context.meshes.iter() {
        if group.placements.is_empty() || group.tris.indices.is_empty() {
            continue;
        }
        let mut inst = InstancedMesh {
            key: group.key,
            tris: group.tris.clone(),
            instances: Vec::with_capacity(group.placements.len() * INSTANCE_SIZE),
            look: InstanceLook::Faded,
            levels: Vec::new(),
            closed: false,
            edges: None,
        };
        for rows in &group.placements {
            inst.place(*rows, col);
        }
        sc.instanced.push(inst);
    }
}

/// The Browser strip text while a part is edited in place.
pub(crate) fn banner_text(app: &SolveApp) -> Option<String> {
    let context = app.edit_in_place.active.as_ref()?;
    let lang = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let refreshing = app.edit_in_place.refresh.as_ref().is_some_and(|r| crate::documents::same_path(&r.assembly, &context.assembly));
    if refreshing {
        return Some(tr!(lang, "ui.edit_in_place_refreshing", name = &context.assembly_name));
    }
    if let Some(cfg) = &context.configuration {
        let row_name = app.session.doc.configs.row(RowKey::Id(cfg.row_id)).map(|r| r.name.as_str()).or(cfg.row_name.as_deref());
        if let Some(configuration) = row_name {
            return Some(tr!(lang, "ui.edit_in_place_banner_configuration", name = &context.assembly_name, configuration = configuration));
        }
    }
    Some(tr!(lang, "ui.edit_in_place_banner", name = &context.assembly_name))
}

/// Above the browser's rows while a part is edited in place: which assembly it is in (Finish
/// Editing is on the MODEL tab).
pub(crate) fn browser_strip(app: &SolveApp, ui: &mut egui::Ui) {
    let Some(text) = banner_text(app) else { return };
    let t = Tokens::get();
    ui.horizontal(|ui| {
        ui.add_space(t.space_6);
        crate::ui_kit::text(ui, &text, crate::ui_kit::Text::Hint("edit_in_place"));
    });
    ui.add_space(t.space_3);
}

/// Where a flag of `size` goes for its `anchor`: beside it (above right, else below right, above
/// left, below left), inside `room` and clear of the flags `placed` before it. `None` when each of
/// those places would cover one of them, or `room` is smaller than the flag: the flag is left out,
/// not painted over another or cut off.
fn flag_rect(anchor: egui::Pos2, size: egui::Vec2, room: egui::Rect, placed: &[egui::Rect]) -> Option<egui::Rect> {
    if room.width() < size.x || room.height() < size.y {
        return None;
    }
    let t = Tokens::get();
    let (right, left) = (t.space_10, -t.space_10 - size.x);
    let (above, below) = (-t.space_8 - size.y, t.space_8);
    let mins = egui::Rect::from_min_max(room.min, room.max - size);
    [(right, above), (right, below), (left, above), (left, below)]
        .into_iter()
        .map(|(dx, dy)| egui::Rect::from_min_size(mins.clamp(anchor + egui::vec2(dx, dy)), size))
        .find(|flag| !placed.iter().any(|other| flag.expand(t.space_2).intersects(*other)))
}

/// Where a flag points at a placement whose box is drawn with its centre at `center` and its
/// `corners` on screen: the centre while the view shows it, else the middle of the part of the box
/// the view shows (a large part that crosses the view's edge). `None` when the view shows none of it.
fn flag_anchor(center: Option<egui::Pos2>, corners: impl IntoIterator<Item = egui::Pos2>, clip: egui::Rect) -> Option<egui::Pos2> {
    if let Some(at) = center.filter(|at| clip.contains(*at)) {
        return Some(at);
    }
    let mut drawn = egui::Rect::NOTHING;
    for corner in corners {
        drawn.extend_with(corner);
    }
    let shown = drawn.intersect(clip);
    shown.is_positive().then(|| shown.center())
}

/// Mark a placed part's edit state and acknowledge changes applied by the Assistant. A flag points at
/// a spot where the view shows its part; at the part's middle when other bodies cover all of it.
pub(crate) fn paint_assembly_editing_flags(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj, navigating: bool) {
    let mut in_place = crate::documents::assembly_editing_markers(app).peekable();
    let linked = crate::documents::assembly_editing_linked_markers(app);
    let has_in_place = in_place.peek().is_some();
    if !has_in_place && linked.is_empty() {
        return;
    }
    let t = Tokens::get();
    let lang = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let padding = egui::vec2(t.space_6, t.space_3);
    let clip = proj.rect.intersect(painter.clip_rect());
    let room = clip.shrink(t.space_4);
    let painter = painter.with_clip_rect(clip);
    let world = crate::open_meshing::shown_world(app);
    let bodies: HashMap<_, _> = world.bodies.iter().enumerate().map(|(i, body)| (body.name.as_str(), (i, body))).collect();
    let mut finder = crate::viewport::placement_anchor::Finder::new(app, proj, painter.ctx(), clip, navigating);
    let layout = |text: &str| painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(t.font_small), t.text);
    let now = web_time::Instant::now();
    let agent_color = t.icons.agent;
    let mut agent_galley = None;
    let mut placed: Vec<egui::Rect> = Vec::new();
    let mut paint_flag = |path: &[u64], base_galley: &Arc<egui::Galley>, jobs: &crate::deferred::DocJobs| {
        let agent_editing = jobs.assistant_editing();
        let galley: &Arc<egui::Galley> =
            if agent_editing { agent_galley.get_or_insert_with(|| layout(tr!(lang, "ui.assembly_agent_editing_flag"))) } else { base_galley };
        let icon_width = if agent_editing { t.space_12 + t.space_4 } else { 0.0 };
        let size = galley.size() + 2.0 * padding + egui::vec2(icon_width, 0.0);
        if room.width() < size.x || room.height() < size.y {
            return;
        }
        let Ok(names) = app.session.occurrence_bodies_shared(path, true) else { return };
        let own: Vec<_> = names
            .iter()
            .filter_map(|name| bodies.get(name.as_str()).copied())
            .filter(|(_, body)| app.body_visible(&body.name) && app.display_opacity(&body.name) > 0.0)
            .collect();
        let bounds = own.iter().fold(Aabb3::EMPTY, |bounds, &(i, body)| {
            // A joint drag drawn by moving its bodies shows them where this frame draws them.
            let shown = body.mesh_bounds();
            let shown = crate::viewport::joint_motions::moved_by(app, i).map_or(shown, |delta| shown.image_bounds(|p| apply_point(&delta, p)));
            bounds.union(&shown)
        });
        if bounds.is_empty() {
            return;
        }
        let (lo, hi) = (bounds.min, bounds.max);
        let corners = [lo.x, hi.x].into_iter().flat_map(|x| [lo.y, hi.y].into_iter().flat_map(move |y| [lo.z, hi.z].map(|z| Vec3::new(x, y, z))));
        let corners: Vec<_> = corners.filter_map(|corner| proj.to_screen(corner)).collect();
        let Some(middle) = flag_anchor(proj.to_screen(bounds.center()), corners.iter().copied(), clip) else { return };
        let own: Vec<_> = own.into_iter().map(|(i, _)| i).collect();
        let anchor = finder.spot(path, &own, middle, egui::Rect::from_points(&corners).intersect(clip)).unwrap_or(middle);
        let Some(label) = flag_rect(anchor, size, room, &placed) else { return };
        placed.push(label);
        let min = label.min;
        let color = if agent_editing { agent_color } else { t.accent };
        let stroke = egui::Stroke::new(1.0, color);
        painter.line_segment([anchor, label.clamp(anchor)], stroke);
        painter.circle_filled(anchor, t.space_2, color);
        painter.rect_filled(label, t.radius_sm, t.panel);
        painter.rect_stroke(label, t.radius_sm, stroke, egui::StrokeKind::Inside);
        if agent_editing {
            let icon = egui::Align2::LEFT_CENTER.align_size_within_rect(egui::Vec2::splat(t.space_12), label.shrink2(padding));
            crate::ui_kit::icons::paint_icon(&painter, icon, "assistant", 1.0);
        } else if let Some(applied) = jobs.last_assistant_edit() {
            const PULSE: web_time::Duration = web_time::Duration::from_millis(1400);
            let age = now.saturating_duration_since(applied);
            if age < PULSE {
                let fade = 1.0 - age.as_secs_f32() / PULSE.as_secs_f32();
                let halo = egui::Stroke::new(t.space_2, agent_color.gamma_multiply(fade * fade));
                painter.rect_stroke(label.expand(t.space_2), t.radius_sm, halo, egui::StrokeKind::Outside);
                painter.ctx().request_repaint_after(web_time::Duration::from_millis(16));
            }
        }
        painter.galley(min + padding + egui::vec2(icon_width, 0.0), galley.clone(), t.text);
    };
    if has_in_place {
        let galley = layout(tr!(lang, "ui.edit_in_place_assembly_flag"));
        for (path, jobs) in in_place {
            paint_flag(path, &galley, jobs);
        }
    }
    if !linked.is_empty() {
        let galley = layout(tr!(lang, "document.tab_unsaved_changes"));
        for (path, jobs) in linked {
            paint_flag(&path, &galley, jobs);
        }
    }
}

#[cfg(test)]
#[path = "edit_in_place_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
