//! Conjure mode (`--conjure` / `conjure_mode`): a closed visual + numeric agent loop
//! built natively on SolidCraft's exact B-rep engine, headless renderer, checkpoints, and step
//! deltas.
//!
//! What Conjure mode adds over default MCP:
//! - Every mutating command returns exact kernel measurements (`delta`) AND an isometric model
//!   render PNG in the same tool result (unless `--conjure-text-only` or `screenshot: false`).
//! - Pre-call checkpointing + automatic rollback on invalid solids / newly failing features, with
//!   structured corrective hints and a screenshot of the unchanged design so the agent never builds
//!   on broken geometry.
//! - Silent no-op cut/modify detection (warns when a cut, hole, fillet, chamfer, shell, boolean, or
//!   face edit changed zero bodies).
//! - First-class visual & safety tools: `capture_views` (multi-view orthographic + iso in one call),
//!   `cross_section` (non-destructive hatched cut-open render + intersection diagnostics), named
//!   `checkpoint` / `restore_checkpoint` milestones, and `finalize_part` (single-solid validity
//!   gate, optional canonical pose, STEP export, and independent fresh-session round-trip check).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::io::vfs;

use crate::backend::Backend;
use crate::options::Options;

/// Default width (px) of automatic per-mutation Conjure renders and `capture_views` frames.
pub(crate) const DEFAULT_SHOT_WIDTH: u64 = 640;
/// Default height (px) of automatic per-mutation Conjure renders and `capture_views` frames.
pub(crate) const DEFAULT_SHOT_HEIGHT: u64 = 400;
/// Default width (px) of `cross_section` renders (higher resolution for internal details).
pub(crate) const DEFAULT_SECTION_WIDTH: u64 = 800;
/// Default height (px) of `cross_section` renders.
pub(crate) const DEFAULT_SECTION_HEIGHT: u64 = 600;
/// Default views captured by `capture_views` when `views` is omitted.
const DEFAULT_MULTI_VIEWS: &[&str] = &["top", "front", "right", "iso"];
/// Standard views accepted by `capture_views` and `cross_section`.
const STANDARD_VIEWS: &[&str] = &["iso", "home", "front", "back", "top", "bottom", "left", "right"];
/// Maximum number of views in a single `capture_views` call.
const MAX_MULTI_VIEWS: usize = 9;
/// Relative volume tolerance for STEP round-trip verification in `finalize_part`.
const ROUNDTRIP_VOL_REL_TOL: f64 = 0.005;
/// Absolute volume tolerance (mm³) for tiny solids in `finalize_part`.
const ROUNDTRIP_VOL_ABS_TOL: f64 = 0.1;
/// Absolute bounding-box extent tolerance (mm) for STEP round-trip verification in `finalize_part`.
const ROUNDTRIP_BBOX_TOL_MM: f64 = 0.1;
/// Default maximum STEP file size accepted by `finalize_part` (50 MB, matching CADGenBench's ceiling).
pub(crate) const DEFAULT_MAX_STEP_BYTES: usize = 50_000_000;

/// Per-session named checkpoint registry (`(document_id, name) -> engine checkpoint id`): each
/// design has its own names.
#[derive(Clone, Debug, Default)]
pub struct CheckpointStore {
    inner: Arc<Mutex<BTreeMap<(Option<String>, String), u64>>>,
}

impl CheckpointStore {
    pub fn insert(&self, name: String, doc_id: Option<String>, id: u64) {
        if let Ok(mut map) = self.inner.lock() {
            map.insert((doc_id, name), id);
        }
    }

    /// The checkpoint `name` of design `doc_id`, else one of that name from another design, with
    /// the design it belongs to.
    pub fn get(&self, name: &str, doc_id: Option<&str>) -> Option<(Option<String>, u64)> {
        let map = self.inner.lock().ok()?;
        let own = map.iter().find(|((d, n), _)| n == name && d.as_deref() == doc_id);
        own.or_else(|| map.iter().find(|((_, n), _)| n == name)).map(|((d, _), id)| (d.clone(), *id))
    }

    pub fn list_for_doc(&self, doc_id: Option<&str>) -> Vec<(String, u64)> {
        self.inner
            .lock()
            .ok()
            .map(|map| {
                map.iter()
                    .filter(|((d, _), _)| d.as_deref() == doc_id || d.is_none() || doc_id.is_none())
                    .map(|((_, name), cid)| (name.clone(), *cid))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Drop any named checkpoint on `doc_id` with id >= `id` when a non-`keep` restore consumed them.
    pub fn prune_from(&self, doc_id: Option<&str>, id: u64) {
        if let Ok(mut map) = self.inner.lock() {
            map.retain(|(d, _), cid| d.as_deref() != doc_id || *cid < id);
        }
    }

    /// Remove a specific checkpoint id on `doc_id` if present.
    pub fn remove_id(&self, doc_id: Option<&str>, id: u64) {
        if let Ok(mut map) = self.inner.lock() {
            map.retain(|(d, _), cid| d.as_deref() != doc_id || *cid != id);
        }
    }
}

fn current_document_id(b: &mut dyn Backend) -> Option<String> {
    b.design_state()
        .map(|s| s.document_id)
        .or_else(|| b.call("document.revision", json!({})).ok().and_then(|v| v.get("document_id").and_then(Value::as_str).map(str::to_owned)))
}

/// Whether `screenshot` was explicitly disabled (`screenshot: false`) in tool args.
pub(crate) fn auto_screenshot_wanted(a: &Map<String, Value>, opts: Options) -> Result<bool, String> {
    match a.get("screenshot") {
        None | Some(Value::Null) => Ok(opts.auto_screenshot()),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err("screenshot: must be true or false".into()),
    }
}

/// Whether automatic invalid-solid rollback is enabled for this call (default `true` in Conjure
/// mode, `false` outside Conjure mode).
pub(crate) fn auto_rollback_wanted(a: &Map<String, Value>, opts: Options) -> Result<bool, String> {
    match a.get("auto_rollback") {
        None | Some(Value::Null) => Ok(opts.conjure),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err("auto_rollback: must be true or false".into()),
    }
}

/// Whether `command` mutates solid/parametric geometry and benefits from pre-call checkpointing
/// and auto-rollback if it leaves an invalid solid or failing feature.
pub(crate) fn should_auto_rollback(command: &str) -> bool {
    let Some(norm) = solidcraft_engine::normalize_command_id(command) else {
        return false;
    };
    let id = solidcraft_engine::find_command(norm).map_or(norm, |spec| spec.id);
    if !crate::step_delta::applies_to(id) {
        return false;
    }
    !matches!(
        id,
        "edit.undo"
            | "edit.redo"
            | "edit.checkpoint"
            | "edit.restore_checkpoint"
            | "doc.open"
            | "doc.recover"
            | "file.new"
            | "file.save"
            | "file.save_as"
            | "file.export"
            | "file.revert_saved"
            | "document.activate"
            | "document.close"
    ) && !id.starts_with("view.")
        && !id.starts_with("inspect.")
        && !id.starts_with("select.")
        && !id.starts_with("panel.")
        && !id.starts_with("layout.")
}

/// Whether `command` is a geometry-mutating command whose result should carry a Conjure viewport
/// screenshot when auto-screenshots are on.
pub(crate) fn should_auto_screenshot_command(command: &str) -> bool {
    let Some(norm) = solidcraft_engine::normalize_command_id(command) else {
        return false;
    };
    let id = solidcraft_engine::find_command(norm).map_or(norm, |spec| spec.id);
    if matches!(id, "edit.undo" | "edit.redo" | "doc.open" | "file.import" | "file.insert_step" | "file.insert_mesh") {
        return true;
    }
    if id.starts_with("parameters.") || id.starts_with("view.") || id.starts_with("select.") || id.starts_with("document.") {
        return false;
    }
    if matches!(id, "edit.checkpoint" | "edit.restore_checkpoint" | "file.save" | "file.save_as" | "file.export" | "file.new") {
        return false;
    }
    if id.starts_with("sketch.") && !matches!(id, "sketch.finish") {
        return false;
    }
    crate::step_delta::applies_to(id)
}

/// Pre-call rollback state for an automatic Conjure safety checkpoint: remembers the internal
/// checkpoint id, the document id when it was taken, and (once the command returns) the design
/// revision immediately after the command finished so an intervening external edit in a live app
/// (`--connect`) is never silently discarded by automatic rollback.
pub(crate) struct RollbackPoint {
    pub(crate) checkpoint: u64,
    pub(crate) document_id: Option<String>,
    pub(crate) after_command: Option<crate::DesignState>,
}

impl RollbackPoint {
    /// Record the design's `(document_id, revision)` immediately after the mutating command
    /// returns, before any post-call inspection RPCs run.
    pub(crate) fn mark_after_command(&mut self, b: &mut dyn Backend) {
        self.after_command = b.design_state();
    }
}

/// Take an internal engine checkpoint together with the current document identity for guarded
/// automatic rollback.
pub(crate) fn take_rollback_point(b: &mut dyn Backend) -> Option<RollbackPoint> {
    let checkpoint = take_internal_checkpoint(b)?;
    let document_id = b.design_state().map(|s| s.document_id);
    Some(RollbackPoint { checkpoint, document_id, after_command: None })
}

/// Take an internal engine checkpoint without evicting user milestone slots.
pub(crate) fn take_internal_checkpoint(b: &mut dyn Backend) -> Option<u64> {
    b.take_internal_checkpoint()
}

/// Drop an unused internal checkpoint so Conjure's safety checkpoints never evict user/agent
/// bookmarks from the engine's checkpoint ring.
pub(crate) fn forget_internal_checkpoint(b: &mut dyn Backend, id: u64) {
    let _ = b.call("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": id, "forget": true}}));
}

/// Restore an internal checkpoint only if the active design's revision still matches
/// `expected_revision` (when known). Returns `Err(reason)` when the engine refuses because an
/// external edit moved the revision.
fn restore_internal_checkpoint_checked(b: &mut dyn Backend, id: u64, expected_revision: Option<u64>) -> Result<(), String> {
    let params = match expected_revision {
        Some(rev) => json!({"checkpoint": id, "expected_revision": rev}),
        None => json!({"checkpoint": id}),
    };
    b.call("engine.execute", json!({"command": "edit.restore_checkpoint", "params": params})).map(|_| ())
}

/// Check if `command` is a cut/modify operation that is expected to alter existing body geometry.
fn expects_geometry_change(command: &str, params: &Value) -> bool {
    let Some(norm) = solidcraft_engine::normalize_command_id(command) else {
        return false;
    };
    let id = solidcraft_engine::find_command(norm).map_or(norm, |spec| spec.id);
    if matches!(
        id,
        "solid.hole"
            | "solid.fillet"
            | "solid.chamfer"
            | "solid.shell"
            | "solid.combine"
            | "solid.offset_face"
            | "solid.press_pull"
            | "solid.replace_face"
            | "face.delete"
    ) {
        return true;
    }
    if matches!(id, "solid.extrude" | "solid.revolve" | "solid.sweep" | "solid.loft" | "solid.box" | "solid.cylinder" | "solid.cone" | "solid.sphere")
    {
        return matches!(params.get("operation").and_then(Value::as_str), Some("cut" | "intersect"));
    }
    false
}

/// Detect whether `delta` shows zero body additions, removals, or modifications.
fn delta_is_geometry_noop(delta: &Value) -> bool {
    let bodies = &delta["bodies"];
    let empty_arr = |k: &str| bodies.get(k).and_then(Value::as_array).is_none_or(Vec::is_empty);
    empty_arr("added") && empty_arr("removed") && empty_arr("changed")
}

/// Attach a prominent warning when a cut/hole/fillet/chamfer/shell/boolean/face edit changed zero
/// bodies (classic silent miss), or when a fillet with `tangent_chain: false` stops mid-chain and
/// leaves sharp tangent edges that can cause non-manifold STEP meshes.
pub(crate) fn check_silent_noop(command: &str, params: &Value, reply: &mut Value, delta: &Value) {
    let has_partial_fillet_warning =
        delta["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|w| w.contains("still sharp because tangent_chain: false"));
    if has_partial_fillet_warning && let Some(obj) = reply.as_object_mut() {
        obj.insert(
            "conjure_warning".into(),
            json!(
                "Partial tangent-chain fillet (`tangent_chain: false`) left sharp edges along a smooth loop, which often creates a pinched non-manifold edge when exported to STEP. Prefer `tangent_chain: true` with a smaller `radius`, or restore a pre-fillet checkpoint if STEP validation fails."
            ),
        );
        return;
    }
    if !expects_geometry_change(command, params) || !delta_is_geometry_noop(delta) {
        return;
    }
    if let Some(obj) = reply.as_object_mut() {
        obj.insert(
            "conjure_warning".into(),
            json!(
                "No body geometry changed after this operation — the cut, hole, fillet, or edit likely missed the target body or fell outside its bounds. Check body bbox with `measure` and coordinates/edges with `body_topology` before continuing."
            ),
        );
    }
}

/// Classify a failure and produce a concrete, SolidCraft-specific recovery suggestion.
pub(crate) fn corrective_suggestion(command: &str, text: &str) -> (&'static str, String) {
    let lower = text.to_ascii_lowercase();
    if lower.contains("unknown key") || lower.contains("did you mean") || lower.contains("must be") {
        return (
            "invalid_parameter",
            format!(
                "Check exact parameter names and types for `{command}` via `find_commands` or `skill_reference {{\"skill\":\"solidcraft-conjure\"}}`."
            ),
        );
    }
    if lower.contains("nearest edge") || lower.contains("no edge") {
        return (
            "edge_pick_missed",
            "Edge pick was too far from any edge. Call `body_topology` with an `edges` length filter to read exact edge midpoints `[x, y, z]` and pass plain numbers (not expressions).".into(),
        );
    }
    if lower.contains("no face") || lower.contains("face pick") {
        return (
            "face_pick_missed",
            "Face pick did not hit a face. Call `body_topology` with `face_normal` to read exact `point` coordinates or persistent face `name`s (e.g. `F1:+z`).".into(),
        );
    }
    if lower.contains("fillet") || command.contains("fillet") {
        return (
            "infeasible_fillet",
            "Fillet failed or broke the solid. Try a smaller `radius`, fillet fewer edges at a time, or leave the fillet for last (after cuts and shells where appropriate).".into(),
        );
    }
    if lower.contains("chamfer") || command.contains("chamfer") {
        return (
            "infeasible_chamfer",
            "Chamfer failed or broke the solid. Reduce `distance` below half the shortest adjacent edge length or pick exact edge midpoints from `body_topology`.".into(),
        );
    }
    if lower.contains("only bodies with planes, cylinders") || command.contains("shell") {
        return (
            "infeasible_shell",
            "Shell failed. Reduce `thickness` below half the minimum part thickness, shell BEFORE curved-to-curved fillets, or hollow lofted/swept bodies with a smaller cut body.".into(),
        );
    }
    if lower.contains("planar faces only") || lower.contains("boolean") || command.contains("combine") {
        return (
            "boolean_failed",
            "Boolean operation failed. Extend cutters by ~1 mm past entry/exit faces to avoid coincident faces, or replace a curved-face primitive cut with a sketch profile + `solid.extrude` cut.".into(),
        );
    }
    if lower.contains("no sketch is being edited") {
        return (
            "no_active_sketch",
            "No sketch is active. Call `sketch.create` (or `sketch.edit`) before adding sketch entities, or pass `sketch` explicitly.".into(),
        );
    }
    if lower.contains("conflicts with the sketch") || lower.contains("over-constrain") {
        return (
            "overconstrained_sketch",
            "Sketch is over-constrained. Remove redundant constraints/dimensions and check `sketch.solve` for `dof: 0`.".into(),
        );
    }
    if lower.contains("no closed profile") || lower.contains("profile") {
        return (
            "open_profile",
            "Sketch has no closed profile to extrude/revolve. Verify all endpoints connect (use `sketch.line {points, closed: true}` or `sketch.inspect`) before `sketch.finish`.".into(),
        );
    }
    if lower.contains("no longer encloses") || lower.contains("open") || lower.contains("not closed") {
        return (
            "open_shell",
            "Operation left a body open/non-watertight. Adjust cut depth, overlap, or blend radius so the solid stays closed and manifold.".into(),
        );
    }
    if lower.contains("fails") {
        return (
            "feature_failed",
            "A feature failed to rebuild. Inspect the error details, adjust dimensions/picks, or use `timeline.edit` rather than stacking features on a broken model.".into(),
        );
    }
    (
        "operation_failed",
        format!("Review the error from `{command}`, inspect the restored model measurements and screenshot, and revise parameters before retrying."),
    )
}

/// Compact measurements snapshot of the current design for corrective reprompting.
fn current_measurements_summary(b: &mut dyn Backend) -> Value {
    let Ok(m) = b.call("engine.execute", json!({"command": "inspect.measure", "params": {}})) else {
        return Value::Null;
    };
    let bodies: Vec<Value> = m["bodies"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|body| {
            json!({
                "name": body["name"],
                "closed": body["closed"],
                "volume_mm3": body["volume_mm3"],
                "faces": body["faces"],
                "bbox": body["bbox"],
            })
        })
        .collect();
    json!({
        "body_count": m["body_count"],
        "total_volume_mm3": m["total"]["volume_mm3"],
        "bodies": bodies,
    })
}

/// After a mutating command ran with a pre-call checkpoint in Conjure mode, check `delta["valid"]`.
/// If invalid: roll back the checkpoint (refusing if the design changed externally in a live app
/// since the command ran), emit a structured corrective reprompt error, and return
/// `Some(error_result)`. If valid: forget the checkpoint and return `None`.
pub(crate) fn validate_or_rollback(
    b: &mut dyn Backend,
    command: &str,
    rollback: Option<RollbackPoint>,
    delta: &Value,
    opts: Options,
) -> Option<Value> {
    let valid = delta.get("valid").and_then(Value::as_bool).unwrap_or(false);
    if valid {
        if let Some(rp) = rollback {
            forget_internal_checkpoint(b, rp.checkpoint);
        }
        return None;
    }
    let (rolled_back, rollback_refused) = match rollback {
        None => (false, None),
        Some(rp) => {
            let doc_switched = rp.document_id.as_deref().zip(rp.after_command.as_ref().map(|s| s.document_id.as_str())).is_some_and(|(a, b)| a != b);
            if doc_switched {
                (false, Some("refused to restore checkpoint: active document changed while the command ran".to_string()))
            } else {
                let expected_rev = rp.after_command.as_ref().map(|s| s.revision);
                match restore_internal_checkpoint_checked(b, rp.checkpoint, expected_rev) {
                    Ok(()) => (true, None),
                    Err(reason) => {
                        forget_internal_checkpoint(b, rp.checkpoint);
                        (false, Some(reason))
                    }
                }
            }
        }
    };
    let problems = delta.get("problems").cloned().unwrap_or_else(|| json!([]));
    let joined = problems.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("; ");
    let (failure_type, suggestion) = corrective_suggestion(command, &joined);
    let mut payload = json!({
        "ok": false,
        "command": command,
        "failure_type": failure_type,
        "rolled_back": rolled_back,
        "problems": problems,
        "suggestion": suggestion,
        "current_measurements": current_measurements_summary(b),
    });
    if let Some(reason) = rollback_refused {
        payload["rollback_refused"] = json!(reason);
    }
    let text = opts.json_text(&payload);
    Some(solidcraft_mcp_server::text_result(text, true))
}

/// Enrich a command error with Conjure corrective guidance and current model measurements.
/// Because the command itself failed or was refused without a checkpoint restore running here,
/// `rolled_back` is `false`.
pub(crate) fn error_with_suggestion(b: &mut dyn Backend, command: &str, error: &str, opts: Options) -> Value {
    let (failure_type, suggestion) = corrective_suggestion(command, error);
    let payload = json!({
        "ok": false,
        "command": command,
        "failure_type": failure_type,
        "rolled_back": false,
        "error": error,
        "suggestion": suggestion,
        "current_measurements": current_measurements_summary(b),
    });
    solidcraft_mcp_server::text_result(opts.json_text(&payload), true)
}

/// Optional per-shot label and visibility overrides forwarded to `capture_model_png`.
#[derive(Default)]
struct ViewOverrides<'a> {
    labels: Option<&'a str>,
    shown: Vec<(&'static str, &'a Value)>,
}

/// Render a clean model PNG from `view` (`source: "model"`, never window chrome) without writing
/// any permanent file. Restores nothing by itself — caller handles view restoration if needed.
fn render_view_png(b: &mut dyn Backend, view: &str, width: u64, height: u64, grid: bool, axes: bool) -> Result<(Vec<u8>, Value), String> {
    render_view_png_with(b, view, width, height, grid, axes, &ViewOverrides::default())
}

fn render_view_png_with(
    b: &mut dyn Backend,
    view: &str,
    width: u64,
    height: u64,
    grid: bool,
    axes: bool,
    overrides: &ViewOverrides<'_>,
) -> Result<(Vec<u8>, Value), String> {
    let mut args = Map::new();
    args.insert("source".into(), json!("model"));
    args.insert("view".into(), json!(view));
    args.insert("width".into(), json!(width.clamp(16, 4096)));
    args.insert("height".into(), json!(height.clamp(16, 4096)));
    args.insert("grid".into(), json!(grid));
    args.insert("axes".into(), json!(axes));
    if let Some(labels) = overrides.labels {
        args.insert("labels".into(), json!(labels));
    }
    for (k, v) in &overrides.shown {
        args.insert((*k).into(), (*v).clone());
    }
    crate::tools::capture_model_png(b, &args)
}

/// Append an automatic isometric model screenshot to a tool result's `content` array when Conjure
/// auto-screenshots are active. Keeps `content[0]` as the JSON text block so structured callers
/// and document-id tracking keep working unchanged.
pub(crate) fn attach_auto_screenshot(b: &mut dyn Backend, result: &mut Value, want_shot: bool) {
    if !want_shot {
        return;
    }
    // Skip rendering when the design has no bodies yet (empty canvas gives no geometric signal).
    let has_bodies = b
        .call("engine.execute", json!({"command": "inspect.measure", "params": {}}))
        .ok()
        .and_then(|m| m["body_count"].as_u64())
        .is_some_and(|n| n > 0);
    if !has_bodies {
        return;
    }
    let saved_cam = b.save_camera();
    let rendered = render_view_png(b, "iso", DEFAULT_SHOT_WIDTH, DEFAULT_SHOT_HEIGHT, false, true);
    b.restore_camera(saved_cam);
    if let Ok((png, _info)) = rendered
        && let Some(content) = result.get_mut("content").and_then(Value::as_array_mut)
    {
        content.push(json!({
            "type": "image",
            "data": solidcraft_mcp_server::base64(&png),
            "mimeType": "image/png",
        }));
    }
}

/// `capture_views`: render multiple standard orthographic/isometric views in one tool call and
/// return them labelled alongside each PNG image block.
pub(crate) fn capture_views(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options) -> Value {
    let views: Vec<String> = match a.get("views").filter(|v| !v.is_null()) {
        None => DEFAULT_MULTI_VIEWS.iter().map(|s| (*s).to_string()).collect(),
        Some(Value::Array(arr)) => {
            if arr.is_empty() || arr.len() > MAX_MULTI_VIEWS {
                return solidcraft_mcp_server::text_result(
                    format!("capture_views: `views` must list 1 to {MAX_MULTI_VIEWS} standard view names"),
                    true,
                );
            }
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(name) = item.as_str().map(|s| s.trim().to_ascii_lowercase()) else {
                    return solidcraft_mcp_server::text_result("capture_views: every entry in `views` must be a string", true);
                };
                if !STANDARD_VIEWS.contains(&name.as_str()) {
                    return solidcraft_mcp_server::text_result(
                        format!("capture_views: unknown view `{name}`; valid views: {}", STANDARD_VIEWS.join(", ")),
                        true,
                    );
                }
                out.push(name);
            }
            out
        }
        Some(_) => return solidcraft_mcp_server::text_result("capture_views: `views` must be an array of view names", true),
    };
    let width = a.get("width").and_then(Value::as_u64).unwrap_or(DEFAULT_SHOT_WIDTH).clamp(16, 4096);
    let height = a.get("height").and_then(Value::as_u64).unwrap_or(DEFAULT_SHOT_HEIGHT).clamp(16, 4096);
    let grid = a.get("grid").and_then(Value::as_bool).unwrap_or(false);
    let axes = a.get("axes").and_then(Value::as_bool).unwrap_or(true);
    let labels = match a.get("labels").filter(|v| !v.is_null()) {
        None => None,
        Some(v) if v.as_str() == Some("bodies") => Some("bodies"),
        Some(_) => return solidcraft_mcp_server::text_result("capture_views: `labels` must be \"bodies\"", true),
    };
    let shown: Vec<(&'static str, &Value)> =
        solidcraft_engine::view::PICTURE_SHOWN_KEYS.into_iter().filter_map(|k| a.get(k).filter(|v| !v.is_null()).map(|v| (k, v))).collect();
    let overrides = ViewOverrides { labels, shown };

    let mut captured = Vec::new();
    let mut blocks: Vec<Value> = Vec::new();
    let mut errors = Vec::new();
    let mut renderer: Option<Value> = None;

    let saved_cam = b.save_camera();
    for view in &views {
        match render_view_png_with(b, view, width, height, grid, axes, &overrides) {
            Ok((png, info)) => {
                if renderer.is_none() {
                    renderer = info.get("renderer").cloned();
                }
                let mut entry = json!({"view": view, "width": width, "height": height, "bytes": png.len()});
                for key in ["labelled", "unlabelled", "hidden"] {
                    if let Some(val) = info.get(key) {
                        entry[key] = val.clone();
                    }
                }
                captured.push(entry);
                blocks.push(json!({"type": "text", "text": format!("--- {view} ---")}));
                blocks.push(json!({
                    "type": "image",
                    "data": solidcraft_mcp_server::base64(&png),
                    "mimeType": "image/png",
                }));
            }
            Err(e) => {
                errors.push(json!({"view": view, "error": e}));
            }
        }
    }
    b.restore_camera(saved_cam);

    let mut summary = json!({
        "views": captured,
        "grid": grid,
        "axes": axes,
    });
    if let Some(r) = renderer {
        summary["renderer"] = r;
    }
    if !errors.is_empty() {
        summary["errors"] = Value::Array(errors.clone());
    }
    let mut content = Vec::with_capacity(blocks.len() + 1);
    content.push(json!({"type": "text", "text": opts.json_text(&summary)}));
    content.extend(blocks);
    let mut out = json!({"content": content});
    if captured.is_empty() {
        out["isError"] = json!(true);
    }
    out
}

/// Pick the standard orthographic view sitting on the clipped (`+normal`) side of a section
/// plane so the camera looks straight into the hatched cut face with zero occlusion.
fn view_for_section_normal(n: [f64; 3]) -> &'static str {
    let (ax, ay, az) = (n[0].abs(), n[1].abs(), n[2].abs());
    let len = (ax * ax + ay * ay + az * az).sqrt();
    if len < 1e-9 {
        return "iso";
    }
    if az / len > 0.9 {
        if n[2] >= 0.0 { "top" } else { "bottom" }
    } else if ay / len > 0.9 {
        if n[1] >= 0.0 { "back" } else { "front" }
    } else if ax / len > 0.9 {
        if n[0] >= 0.0 { "right" } else { "left" }
    } else {
        "iso"
    }
}

/// Inspect body bounding boxes relative to a cut plane (origin + unit normal) using `cad_geom`
/// to report which body bounding boxes the section plane straddles vs misses.
fn section_intersections(b: &mut dyn Backend, origin: [f64; 3], normal: [f64; 3]) -> (Vec<Value>, Vec<Value>) {
    let mut hit = Vec::new();
    let mut missed = Vec::new();
    let Ok(m) = b.call("engine.execute", json!({"command": "inspect.measure", "params": {}})) else {
        return (hit, missed);
    };
    for body in m["bodies"].as_array().into_iter().flatten() {
        let Some(name) = body["name"].as_str() else { continue };
        let Some(min) = xyz_arr(&body["bbox"]["min"]) else { continue };
        let Some(max) = xyz_arr(&body["bbox"]["max"]) else { continue };
        let entry = json!({
            "body": name,
            "bbox": body["bbox"],
        });
        if cad_geom::affine::aabb_straddles_plane(min, max, origin, normal, 1e-4) {
            hit.push(entry);
        } else {
            missed.push(entry);
        }
    }
    (hit, missed)
}

/// `cross_section`: non-destructively slice the model on a plane, render the cut-open hatched
/// perpendicular view, report intersected/missed bodies, and restore the prior section state and
/// undo history cleanly via a checkpoint.
pub(crate) fn cross_section(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options) -> Value {
    let Some(plane) = a.get("plane").filter(|v| !v.is_null()).cloned() else {
        return solidcraft_mcp_server::text_result(
            "cross_section: `plane` is required (\"XY\", \"XZ\", \"YZ\", or {\"origin\": [x,y,z], \"normal\": [x,y,z]})",
            true,
        );
    };
    let flip = a.get("flip").and_then(Value::as_bool).unwrap_or(false);
    let hatch = a.get("hatch").and_then(Value::as_bool).unwrap_or(true);
    let width = a.get("width").and_then(Value::as_u64).unwrap_or(DEFAULT_SECTION_WIDTH).clamp(16, 4096);
    let height = a.get("height").and_then(Value::as_u64).unwrap_or(DEFAULT_SECTION_HEIGHT).clamp(16, 4096);
    let grid = a.get("grid").and_then(Value::as_bool).unwrap_or(false);
    let axes = a.get("axes").and_then(Value::as_bool).unwrap_or(true);
    let explicit_view = match a.get("view").and_then(Value::as_str) {
        Some(v) => {
            let v_low = v.trim().to_ascii_lowercase();
            if !STANDARD_VIEWS.contains(&v_low.as_str()) {
                return solidcraft_mcp_server::text_result(
                    format!("cross_section: unknown view `{v}`; valid views: {}", STANDARD_VIEWS.join(", ")),
                    true,
                );
            }
            Some(v_low)
        }
        None => None,
    };

    // For `"XZ"` without an explicit view, flip the engine's +Y default normal to -Y so the
    // front half is clipped away and the default camera looks from `"front"` (+X right, +Z up).
    let is_xz = plane.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case("XZ"));
    let sec_flip = if is_xz && explicit_view.is_none() { !flip } else { flip };

    let mut sec_params = Map::new();
    sec_params.insert("plane".into(), plane.clone());
    sec_params.insert("hatch".into(), json!(hatch));
    sec_params.insert("flip".into(), json!(sec_flip));
    if let Some(at) = a.get("at").filter(|v| !v.is_null()) {
        sec_params.insert("at".into(), at.clone());
    } else if let Some(off) = a.get("offset").filter(|v| !v.is_null()) {
        sec_params.insert("offset".into(), off.clone());
    }
    if let Some(slice) = a.get("slice").filter(|v| !v.is_null()) {
        sec_params.insert("slice".into(), slice.clone());
    }

    // Checkpoint preserves any existing section planes AND keeps the undo stack untouched.
    let Some(cp_id) = take_internal_checkpoint(b) else {
        return solidcraft_mcp_server::text_result(
            "cross_section: could not create a temporary checkpoint to preserve the prior section state",
            true,
        );
    };
    let saved_cam = b.save_camera();
    let sec_reply = b.call("engine.execute", json!({"command": "inspect.section", "params": Value::Object(sec_params)}));
    let sec_val = match sec_reply {
        Ok(v) => v,
        Err(e) => {
            forget_internal_checkpoint(b, cp_id);
            b.restore_camera(saved_cam);
            return solidcraft_mcp_server::text_result(format!("cross_section: {e}"), true);
        }
    };
    let expected_rev = b.design_state().map(|s| s.revision);

    let origin = xyz_arr(&sec_val["section"]["origin"]).unwrap_or([0.0, 0.0, 0.0]);
    let normal = xyz_arr(&sec_val["section"]["normal"]).unwrap_or([0.0, 0.0, 1.0]);
    let view = explicit_view.unwrap_or_else(|| view_for_section_normal(normal).to_string());
    let (intersected, missed) = section_intersections(b, origin, normal);
    let rendered = render_view_png(b, &view, width, height, grid, axes);

    // Always restore prior section state & camera before returning, refusing to revert the
    // document if an external edit moved the revision while rendering.
    let restore_res = restore_internal_checkpoint_checked(b, cp_id, expected_rev);
    b.restore_camera(saved_cam);
    if let Err(reason) = restore_res {
        forget_internal_checkpoint(b, cp_id);
        let _ = b.call("engine.execute", json!({"command": "inspect.section", "params": {"clear": true}}));
        return solidcraft_mcp_server::text_result(
            format!("cross_section: did not restore the pre-section checkpoint ({reason}); active section was cleared instead"),
            true,
        );
    }

    match rendered {
        Ok((png, info)) => {
            let mut summary = json!({
                "plane": plane,
                "origin": origin,
                "normal": normal,
                "view": view,
                "hatch": hatch,
                "flip": flip,
                "width": width,
                "height": height,
                "intersected_bodies": intersected,
                "missed_bodies": missed,
            });
            if let Some(at) = sec_val["section"].get("at") {
                summary["at"] = at.clone();
            }
            if let Some(r) = info.get("renderer") {
                summary["renderer"] = r.clone();
            }
            if intersected.is_empty() {
                summary["warning"] =
                    json!("The section plane did not intersect any body bounding box — adjust `at` or `offset` into the body's bounds.");
            }
            json!({
                "content": [
                    {"type": "text", "text": opts.json_text(&summary)},
                    {"type": "image", "data": solidcraft_mcp_server::base64(&png), "mimeType": "image/png"},
                ]
            })
        }
        Err(e) => solidcraft_mcp_server::text_result(format!("cross_section render failed: {e}"), true),
    }
}

/// `checkpoint`: save a named milestone checkpoint backed by SolidCraft's engine checkpoint stack.
pub(crate) fn checkpoint_tool(b: &mut dyn Backend, a: &Map<String, Value>, store: &CheckpointStore, opts: Options) -> Value {
    let doc_id = current_document_id(b);
    let reply = match b.call("engine.execute", json!({"command": "edit.checkpoint", "params": {}})) {
        Ok(v) => v,
        Err(e) => return solidcraft_mcp_server::text_result(format!("checkpoint: {e}"), true),
    };
    let Some(id) = reply.get("checkpoint").and_then(Value::as_u64) else {
        return solidcraft_mcp_server::text_result("checkpoint: engine did not return a checkpoint id", true);
    };
    let name = match a.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        Some(n) => n.to_string(),
        None => format!("cp-{id}"),
    };
    store.insert(name.clone(), doc_id.clone(), id);
    let bookmarks: Vec<Value> = store.list_for_doc(doc_id.as_deref()).into_iter().map(|(n, cid)| json!({"name": n, "checkpoint": cid})).collect();
    let payload = json!({
        "name": name,
        "checkpoint": id,
        "checkpoints": bookmarks,
    });
    solidcraft_mcp_server::text_result(opts.json_text(&payload), false)
}

/// `restore_checkpoint`: jump back to a named milestone or numeric checkpoint id.
pub(crate) fn restore_checkpoint_tool(b: &mut dyn Backend, a: &Map<String, Value>, store: &CheckpointStore, opts: Options) -> Value {
    let keep = match a.get("keep") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(k)) => *k,
        Some(_) => return solidcraft_mcp_server::text_result("restore_checkpoint: `keep` must be true or false", true),
    };
    let want_shot = match auto_screenshot_wanted(a, opts) {
        Ok(w) => w,
        Err(e) => return solidcraft_mcp_server::text_result(format!("restore_checkpoint: {e}"), true),
    };
    let doc_id = current_document_id(b);
    let (id, label) =
        match (a.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()), a.get("checkpoint").and_then(Value::as_u64)) {
            (Some(_), Some(_)) => {
                return solidcraft_mcp_server::text_result("restore_checkpoint: give either `name` or `checkpoint`, not both", true);
            }
            (Some(name), None) => match store.get(name, doc_id.as_deref()) {
                Some((saved_doc, id)) => {
                    if let (Some(saved), Some(curr)) = (saved_doc.as_deref(), doc_id.as_deref())
                        && saved != curr
                    {
                        return solidcraft_mcp_server::text_result(
                            format!("restore_checkpoint: checkpoint `{name}` belongs to another document (`{saved}`, current is `{curr}`)"),
                            true,
                        );
                    }
                    (id, Some(name.to_string()))
                }
                None => {
                    let avail: Vec<String> = store.list_for_doc(doc_id.as_deref()).into_iter().map(|(n, _)| n).collect();
                    let hint = if avail.is_empty() {
                        "no named checkpoints exist yet".to_string()
                    } else {
                        format!("available checkpoints: {}", avail.join(", "))
                    };
                    return solidcraft_mcp_server::text_result(format!("restore_checkpoint: unknown checkpoint `{name}` ({hint})"), true);
                }
            },
            (None, Some(id)) => (id, None),
            (None, None) => {
                return solidcraft_mcp_server::text_result("restore_checkpoint: specify `name` or `checkpoint`", true);
            }
        };

    let before = opts.effective_step_mode().then(|| crate::step_delta::Snapshot::take(b));
    let reply = match b.call("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": id, "keep": keep}})) {
        Ok(v) => v,
        Err(e) => {
            store.remove_id(doc_id.as_deref(), id);
            return solidcraft_mcp_server::text_result(format!("restore_checkpoint: {e}"), true);
        }
    };
    if !keep {
        store.prune_from(doc_id.as_deref(), id);
    }
    let mut payload = json!({
        "restored": true,
        "checkpoint": id,
        "keep": keep,
    });
    if let Some(name) = label {
        payload["name"] = json!(name);
    }
    if let Some(before) = &before {
        payload["delta"] = crate::step_delta::delta(b, "edit.restore_checkpoint", before, &reply);
    }
    let mut out = solidcraft_mcp_server::text_result(opts.json_text(&payload), false);
    attach_auto_screenshot(b, &mut out, want_shot);
    out
}

/// Compute a 3×4 rigid row-major transform matrix that centers the bounding box at the origin and
/// aligns extents so `Lx >= Ly >= Lz` using a proper rotation (`det = +1`, never a mirror).
/// When `flip_z` is true, applies an additional 180° rotation about the canonical X axis.
pub(crate) fn canonical_pose_matrix(min: [f64; 3], max: [f64; 3], flip_z: bool) -> [[f64; 4]; 3] {
    cad_geom::affine::canonical_pose_matrix(min, max, flip_z)
}

/// Count `ADVANCED_FACE` entities in a STEP text whose bound list contains no `FACE_OUTER_BOUND`.
fn step_faces_missing_outer_bound(step_text: &str) -> usize {
    let mut outer_ids = std::collections::BTreeSet::new();
    for statement in step_text.split(';') {
        let Some((lhs, rhs)) = statement.split_once('=') else { continue };
        let id = lhs.trim();
        let rhs = rhs.trim_start();
        if id.starts_with('#') && rhs.starts_with("FACE_OUTER_BOUND") {
            outer_ids.insert(id.to_owned());
        }
    }
    let mut missing = 0usize;
    for statement in step_text.split(';') {
        let Some((_lhs, rhs)) = statement.split_once('=') else { continue };
        let rhs = rhs.trim_start();
        let Some(rest) = rhs.strip_prefix("ADVANCED_FACE") else { continue };
        let Some(open_bounds) = rest.find('(').and_then(|p0| rest[p0 + 1..].find('(').map(|p1| p0 + 1 + p1)) else {
            continue;
        };
        let Some(close_bounds) = rest[open_bounds + 1..].find(')').map(|p| open_bounds + 1 + p) else {
            continue;
        };
        let bounds_str = &rest[open_bounds + 1..close_bounds];
        let has_outer = bounds_str.split(',').map(str::trim).any(|b| outer_ids.contains(b));
        if !has_outer {
            missing += 1;
        }
    }
    missing
}

/// Inspect an exported STEP file in a completely fresh headless `Session` to verify that it loads
/// cleanly, encloses closed positive-volume solid(s), matches pre-export volume and bbox, stays
/// within `max_bytes`, and gives every `ADVANCED_FACE` a `FACE_OUTER_BOUND`.
fn roundtrip_verify_step(
    path: &str,
    expected_bodies: usize,
    expected_vol: f64,
    expected_bbox: Option<([f64; 3], [f64; 3])>,
    max_bytes: usize,
) -> Result<Value, (String, Option<Value>)> {
    let step_bytes = match vfs::read(path, 256 << 20) {
        Ok(b) => b,
        Err(e) => return Err((format!("STEP round-trip read failed: {e}"), None)),
    };
    let mut fresh = Session::default();
    if let Err(e) = fresh.execute("doc.open", &json!({"path": path})) {
        return Err((format!("STEP round-trip open failed: {e}"), None));
    }
    let measured = match fresh.execute("inspect.measure", &json!({})) {
        Ok(v) => v,
        Err(e) => return Err((format!("STEP round-trip measure failed: {e}"), None)),
    };
    let bodies = measured["bodies"].as_array().cloned().unwrap_or_default();
    let total_vol = measured["total"]["volume_mm3"].as_f64().unwrap_or(0.0);
    let all_closed = !bodies.is_empty() && bodies.iter().all(|b| b["closed"].as_bool() == Some(true));
    let unmeasured = measured["unmeasured_bodies"].as_array().map_or(0, Vec::len);
    let got_bbox = combined_bbox(&bodies);
    let combined_ext = got_bbox.map(|(lo, hi)| [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]);
    let missing_outer = std::str::from_utf8(&step_bytes).map_or(0, step_faces_missing_outer_bound);

    let report = json!({
        "body_count": bodies.len(),
        "all_closed": all_closed,
        "unmeasured": unmeasured,
        "volume_mm3": round3(total_vol),
        "bbox": got_bbox.map(|(lo, hi)| json!({"min": [round3(lo[0]), round3(lo[1]), round3(lo[2])], "max": [round3(hi[0]), round3(hi[1]), round3(hi[2])]})),
        "bbox_extents_mm": combined_ext.map(|e| [round3(e[0]), round3(e[1]), round3(e[2])]),
        "faces": measured["total"]["faces"],
        "bytes": step_bytes.len(),
        "faces_missing_outer_bound": missing_outer,
    });

    let mut problems = Vec::new();
    if step_bytes.len() > max_bytes {
        problems.push(format!(
            "STEP file is {} bytes, exceeding the {max_bytes}-byte limit (avoid fine `mesh.convert` on B-rep solids)",
            step_bytes.len()
        ));
    }
    if missing_outer > 0 {
        problems.push(format!("round-trip STEP has {missing_outer} ADVANCED_FACE(s) without a FACE_OUTER_BOUND"));
    }
    if bodies.len() != expected_bodies {
        problems.push(format!("round-trip STEP has {} bodies, expected {expected_bodies}", bodies.len()));
    }
    if !all_closed {
        problems.push("round-trip STEP contains an open (non-watertight) body".into());
    }
    if unmeasured > 0 {
        problems.push(format!("round-trip STEP has {unmeasured} unmeasurable body/bodies"));
    }
    if total_vol <= 0.0 {
        problems.push("round-trip STEP has non-positive volume".into());
    } else {
        let vol_tol = (expected_vol.abs() * ROUNDTRIP_VOL_REL_TOL).max(ROUNDTRIP_VOL_ABS_TOL);
        if (total_vol - expected_vol).abs() > vol_tol {
            problems.push(format!("round-trip STEP volume {} mm³ disagrees with pre-export {} mm³", round3(total_vol), round3(expected_vol)));
        }
    }
    if let (Some((got_lo, got_hi)), Some((exp_lo, exp_hi))) = (got_bbox, expected_bbox) {
        for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
            let got_ext = got_hi[i] - got_lo[i];
            let exp_ext = exp_hi[i] - exp_lo[i];
            if (got_ext - exp_ext).abs() > ROUNDTRIP_BBOX_TOL_MM {
                problems.push(format!("round-trip STEP {axis} extent {} mm disagrees with pre-export {} mm", round3(got_ext), round3(exp_ext)));
            }
            if (got_lo[i] - exp_lo[i]).abs() > ROUNDTRIP_BBOX_TOL_MM || (got_hi[i] - exp_hi[i]).abs() > ROUNDTRIP_BBOX_TOL_MM {
                problems.push(format!(
                    "round-trip STEP {axis} bounds [{}..{}] mm disagree with pre-export [{}..{}] mm",
                    round3(got_lo[i]),
                    round3(got_hi[i]),
                    round3(exp_lo[i]),
                    round3(exp_hi[i])
                ));
            }
        }
    }
    if problems.is_empty() { Ok(report) } else { Err((problems.join("; "), Some(report))) }
}

/// Parse `enable` (default `true`) and `text_only` (default `false`) for the `conjure_mode` tool.
pub(crate) fn parse_conjure_mode_args(a: &Map<String, Value>) -> Result<(bool, bool), String> {
    let enable = match a.get("enable") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(v)) => *v,
        Some(_) => return Err("conjure_mode: `enable` must be true or false".into()),
    };
    let text_only = match a.get("text_only") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(v)) => *v,
        Some(_) => return Err("conjure_mode: `text_only` must be true or false".into()),
    };
    Ok((enable, enable && text_only))
}

/// Build the reply for `conjure_mode` after the server has swapped its in-memory MCP mode.
pub(crate) fn conjure_mode_tool(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options, instructions: &str) -> Value {
    let (enable, text_only) = match parse_conjure_mode_args(a) {
        Ok(pair) => pair,
        Err(e) => return solidcraft_mcp_server::text_result(e, true),
    };
    let mut effective = opts;
    effective.conjure = enable;
    effective.conjure_text_only = text_only;
    let active_tools: Vec<String> = if effective.conjure && effective.core_tools {
        crate::CONJURE_TOOLS.iter().map(|s| (*s).to_owned()).collect()
    } else if effective.core_tools {
        crate::CORE_TOOLS.iter().map(|s| (*s).to_owned()).collect()
    } else {
        crate::tools::tool_definitions_with(effective).into_iter().filter_map(|t| t["name"].as_str().map(str::to_owned)).collect()
    };
    let payload = json!({
        "ok": true,
        "conjure_mode": enable,
        "text_only": text_only,
        "previous_mcp_removed_from_memory": true,
        "active_tools": active_tools,
        "instructions": instructions,
        "current_measurements": current_measurements_summary(b),
    });
    let mut out = solidcraft_mcp_server::text_result(opts.json_text(&payload), false);
    attach_auto_screenshot(b, &mut out, enable && !text_only);
    out
}

/// `finalize_part`: validate single closed solid + timeline health, optionally pose canonically
/// (without mutating the live model), export STEP, and independently verify the written STEP in a
/// fresh SolidCraft session.
pub(crate) fn finalize_part(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options) -> Value {
    let Some(path) = a.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
        return solidcraft_mcp_server::text_result("finalize_part: `path` is required (e.g. output.step)", true);
    };
    let canonical_pose = a.get("canonical_pose").and_then(Value::as_bool).unwrap_or(false);
    let flip_z = a.get("flip_z").and_then(Value::as_bool).unwrap_or(false);
    let allow_multiple = a.get("allow_multiple").and_then(Value::as_bool).unwrap_or(false);
    let verify_views = a.get("verify_views").and_then(Value::as_bool).unwrap_or(true);
    let max_bytes = a.get("max_bytes").and_then(Value::as_u64).map_or(DEFAULT_MAX_STEP_BYTES, |n| (n as usize).clamp(1_024, 512 << 20));
    let explicit_writer = a.get("writer").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    if let Some(w) = explicit_writer
        && !matches!(w, "solidcraft" | "cadmpeg")
    {
        return solidcraft_mcp_server::text_result(format!("finalize_part: `writer` must be \"solidcraft\" or \"cadmpeg\", not `{w}`"), true);
    }
    let body_filter = a.get("body").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());

    // 1. Check timeline health.
    let mut problems: Vec<String> = Vec::new();
    match b.call("document.inspect", json!({"measure": false, "timeline": "summary", "bodies": false})) {
        Ok(insp) => match insp["timeline"].as_array() {
            Some(tl) => {
                for feat in tl {
                    if let Some(err) = feat["error"].as_str().filter(|s| !s.is_empty()) {
                        let fname = feat["name"].as_str().unwrap_or("a feature");
                        problems.push(format!("timeline feature `{fname}` fails: {err}"));
                    }
                }
            }
            None => problems.push("document.inspect did not return a `timeline` array".into()),
        },
        Err(e) => problems.push(format!("document.inspect failed: {e}")),
    }

    // 2. Measure current bodies.
    let measure = match b.call("engine.execute", json!({"command": "inspect.measure", "params": {}})) {
        Ok(m) => m,
        Err(e) => return solidcraft_mcp_server::text_result(format!("finalize_part: measure failed: {e}"), true),
    };
    let all_bodies = measure["bodies"].as_array().cloned().unwrap_or_default();
    let selected_bodies: Vec<Value> = match body_filter {
        Some(target) => {
            let found: Vec<Value> = all_bodies.iter().filter(|b| b["name"].as_str() == Some(target)).cloned().collect();
            if found.is_empty() {
                let names: Vec<&str> = all_bodies.iter().filter_map(|b| b["name"].as_str()).collect();
                problems.push(format!("body `{target}` not found (available: {})", names.join(", ")));
            }
            found
        }
        None => all_bodies.clone(),
    };

    if selected_bodies.is_empty() {
        problems.push("no solid bodies exist to export".into());
    } else if !allow_multiple && selected_bodies.len() != 1 {
        let names: Vec<&str> = selected_bodies.iter().filter_map(|b| b["name"].as_str()).collect();
        problems.push(format!(
            "expected exactly 1 solid body, found {} ({}); fuse separate bodies with `solid.combine` (`operation: \"join\"`) or pass `body` / `allow_multiple: true`",
            selected_bodies.len(),
            names.join(", ")
        ));
    }

    let mut pre_vol = 0.0;
    for body in &selected_bodies {
        let bname = body["name"].as_str().unwrap_or("Body");
        if body["closed"].as_bool() != Some(true) {
            problems.push(format!("body `{bname}` is open (not watertight)"));
        }
        if let Some(err) = body["error"].as_str() {
            problems.push(format!("body `{bname}` could not be measured: {err}"));
        }
        match body["volume_mm3"].as_f64() {
            Some(v) if v > 0.0 => pre_vol += v,
            _ => problems.push(format!("body `{bname}` has non-positive volume")),
        }
    }

    if !problems.is_empty() {
        let payload = json!({
            "ok": false,
            "path": path,
            "problems": problems,
            "bodies": selected_bodies.iter().map(|b| json!({
                "name": b["name"],
                "closed": b["closed"],
                "volume_mm3": b["volume_mm3"],
                "bbox": b["bbox"],
                "faces": b["faces"],
            })).collect::<Vec<_>>(),
            "suggestion": "Fix every listed problem before finalizing; an invalid or multi-solid export fails CAD validity gates.",
        });
        let mut res = solidcraft_mcp_server::text_result(opts.json_text(&payload), true);
        attach_auto_screenshot(b, &mut res, verify_views && !opts.conjure_text_only);
        return res;
    }

    let export_names: Vec<String> = selected_bodies.iter().filter_map(|b| b["name"].as_str().map(str::to_string)).collect();
    let pre_bbox = combined_bbox(&selected_bodies);

    // 3. Optional canonical pose inside a temporary checkpoint so the live model stays untouched.
    let pose_cp = if canonical_pose {
        let Some(id) = take_internal_checkpoint(b) else {
            return solidcraft_mcp_server::text_result(
                "finalize_part: canonical_pose requires a temporary checkpoint to keep the live model unmoved, but no checkpoint was returned",
                true,
            );
        };
        Some(id)
    } else {
        None
    };
    let mut posed_bbox = pre_bbox;
    let mut pose_expected_rev = None;
    if canonical_pose && let Some((lo, hi)) = pre_bbox {
        let matrix = canonical_pose_matrix(lo, hi, flip_z);
        if let Err(e) = b.call("engine.execute", json!({"command": "solid.move", "params": {"bodies": export_names, "matrix": matrix}})) {
            if let Some(cp) = pose_cp {
                forget_internal_checkpoint(b, cp);
            }
            return solidcraft_mcp_server::text_result(format!("finalize_part: canonical pose failed: {e}"), true);
        }
        pose_expected_rev = b.design_state().map(|s| s.revision);
        if let Ok(m2) = b.call("engine.execute", json!({"command": "inspect.measure", "params": {}})) {
            let posed_bodies: Vec<Value> = m2["bodies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|body| body["name"].as_str().is_some_and(|n| export_names.iter().any(|x| x == n)))
                .cloned()
                .collect();
            if let Some((plo, phi)) = combined_bbox(&posed_bodies) {
                posed_bbox = Some((plo, phi));
            }
        }
    }
    let posed_extents = posed_bbox.map(|(lo, hi)| [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]);
    let posed_bbox_json = posed_bbox.map(|(lo, hi)| json!({"min": lo, "max": hi}));

    // 4. Export STEP + independent fresh-session round-trip check (with automatic cadmpeg fallback
    // if default writer fails round-trip and no explicit writer was forced).
    let writers: Vec<&str> = match explicit_writer {
        Some(w) => vec![w],
        None => vec!["solidcraft", "cadmpeg"],
    };
    let mut used_writer = writers.first().copied().unwrap_or("solidcraft");
    let mut roundtrip_ok: Option<Value> = None;
    let mut last_err = String::new();
    let mut last_reread: Option<Value> = None;

    let back = crate::tools::ReadBack::before_writing(b, path);
    let mut exported = false;
    for &writer in &writers {
        used_writer = writer;
        let mut exp_params = json!({"path": path, "format": "step", "writer": writer});
        if body_filter.is_some() || selected_bodies.len() != all_bodies.len() {
            exp_params["bodies"] = json!(export_names);
        }
        if let Err(e) = b.call("engine.execute", json!({"command": "file.export", "params": exp_params})) {
            last_err = format!("export ({writer}) failed: {e}");
            continue;
        }
        exported = true;
        match back.run(|| roundtrip_verify_step(path, export_names.len(), pre_vol, posed_bbox, max_bytes)) {
            Ok(rt) => {
                roundtrip_ok = Some(rt);
                break;
            }
            Err((why, rt)) => {
                last_err = why;
                last_reread = rt;
            }
        }
    }

    // Capture a verification render of the finalized (posed if requested) part BEFORE restoring
    // the pre-pose checkpoint so the agent sees the exact exported orientation.
    let saved_cam = b.save_camera();
    let final_shot = if verify_views && !opts.conjure_text_only {
        render_view_png(b, "iso", DEFAULT_SHOT_WIDTH, DEFAULT_SHOT_HEIGHT, false, true).ok()
    } else {
        None
    };
    b.restore_camera(saved_cam);

    // Restore live design coordinates if canonical_pose moved the body, refusing if an external
    // edit moved the revision while STEP export/verification ran.
    if let Some(cp) = pose_cp
        && let Err(reason) = restore_internal_checkpoint_checked(b, cp, pose_expected_rev)
    {
        forget_internal_checkpoint(b, cp);
        return solidcraft_mcp_server::text_result(
            format!("finalize_part: did not restore pre-pose checkpoint after canonical pose export ({reason})"),
            true,
        );
    }

    // A refused export wrote nothing: a file already there is not this server's to read.
    let file_bytes = if exported { back.run(|| vfs::read(path, 256 << 20)).map(|bytes| bytes.len()).ok() } else { None };
    let pre_export = json!({
        "bodies": export_names,
        "volume_mm3": round3(pre_vol),
        "bbox": posed_bbox_json,
        "bbox_extents_mm": posed_extents.map(|e| [round3(e[0]), round3(e[1]), round3(e[2])]),
    });

    let (payload, is_err) = match roundtrip_ok {
        Some(rt) => (
            json!({
                "ok": true,
                "path": path,
                "writer": used_writer,
                "bytes": file_bytes,
                "canonical_pose": canonical_pose,
                "flip_z": flip_z,
                "pre_export": pre_export,
                "reread": rt,
            }),
            false,
        ),
        None => (
            json!({
                "ok": false,
                "path": path,
                "writer": used_writer,
                "bytes": file_bytes,
                "canonical_pose": canonical_pose,
                "flip_z": flip_z,
                "pre_export": pre_export,
                "reread": last_reread,
                "problems": [last_err],
            }),
            true,
        ),
    };

    let mut content = vec![json!({"type": "text", "text": opts.json_text(&payload)})];
    if let Some((png, _)) = final_shot {
        content.push(json!({
            "type": "image",
            "data": solidcraft_mcp_server::base64(&png),
            "mimeType": "image/png",
        }));
    }
    let mut out = json!({"content": content});
    if is_err {
        out["isError"] = json!(true);
    }
    out
}

fn xyz_arr(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
}

fn combined_bbox(bodies: &[Value]) -> Option<([f64; 3], [f64; 3])> {
    bodies.iter().filter_map(|body| xyz_arr(&body["bbox"]["min"]).zip(xyz_arr(&body["bbox"]["max"]))).reduce(|(lo, hi), (min, max)| {
        ([lo[0].min(min[0]), lo[1].min(min[1]), lo[2].min(min[2])], [hi[0].max(max[0]), hi[1].max(max[1]), hi[2].max(max[2])])
    })
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_pose_orders_extents_with_proper_rotation() {
        // Box with extents X=10, Y=40, Z=25 centered at [15, 30, 12.5].
        let min = [10.0, 10.0, 0.0];
        let max = [20.0, 50.0, 25.0];
        let m = canonical_pose_matrix(min, max, false);
        let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
        assert!((det - 1.0).abs() < 1e-12, "canonical pose must be a proper rotation (det=+1), got {det}");
        // Transform all 8 corners and verify bbox is centered at origin with Lx=40, Ly=25, Lz=10.
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for &x in &[min[0], max[0]] {
            for &y in &[min[1], max[1]] {
                for &z in &[min[2], max[2]] {
                    for row in 0..3 {
                        let p = m[row][0] * x + m[row][1] * y + m[row][2] * z + m[row][3];
                        lo[row] = lo[row].min(p);
                        hi[row] = hi[row].max(p);
                    }
                }
            }
        }
        assert!((hi[0] - lo[0] - 40.0).abs() < 1e-9);
        assert!((hi[1] - lo[1] - 25.0).abs() < 1e-9);
        assert!((hi[2] - lo[2] - 10.0).abs() < 1e-9);
        for axis in 0..3 {
            assert!(((lo[axis] + hi[axis]) * 0.5).abs() < 1e-9);
        }
    }

    #[test]
    fn canonical_pose_flip_z_keeps_proper_rotation() {
        let m = canonical_pose_matrix([0.0, 0.0, 0.0], [10.0, 20.0, 30.0], true);
        let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
        assert!((det - 1.0).abs() < 1e-12, "flip_z must preserve det=+1, got {det}");
    }
}
