//! Isolated per-file runner for `cargo xtask drawing-corpus`.
//!
//! Spawns one fresh `solidcraft-cli mcp --headless --structured --allow-any-path` subprocess per
//! STEP file under a strict wall-clock budget, imports the part, generates ASME B 3rd-angle and
//! ISO A3 1st-angle drawings with standard views + auto-dimensions, exports PDF/SVG, and runs
//! `drawing-standards`, `drawing-remeasure`, and the `drawing-sufficiency` hook.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::drawing_standards::check_bundle as check_standards;
use crate::drawing_standards::remeasure::measure::{
    InspectedDimension, KernelBody, KernelEdge, KernelFace, RemeasureBundle, ViewBasis, check_bundle as check_remeasure,
};
use crate::drawing_standards::rules::ExportFiles;
use crate::drawing_standards::scene::{DrawingInfo, SheetBundle, Standard, ViewInfo, encode_crockford};

use super::report::{FileOutcome, FileResult, FindingRecord, RemeasureSummary, StandardsSummary, SufficiencySummary, VariantReport, VariantTimings};

/// Maximum auto-dimensions placed on one sheet so dense parts (e.g., 600-hole plates) stay fast.
const MAX_AUTO_DIMS: usize = 12;

/// Maximum bodies inspected up front for auto-dimensioning on multi-body files.
const MAX_AUTODIM_BODIES: usize = 2;

/// Fixed drawing recipe variants executed per STEP file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecipeVariant {
    /// ASME Y14 on ANSI B landscape, third-angle projection, 0.7 mm wide line group.
    AsmeB3rdAngle,
    /// ISO 128/129/5457 on ISO A3 landscape, first-angle projection.
    IsoA31stAngle,
}

impl RecipeVariant {
    pub fn id(self) -> &'static str {
        match self {
            Self::AsmeB3rdAngle => "asme_b",
            Self::IsoA31stAngle => "iso_a3",
        }
    }

    pub fn standard(self) -> Standard {
        match self {
            Self::AsmeB3rdAngle => Standard::Asme,
            Self::IsoA31stAngle => Standard::Iso,
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "asme" | "asme_b" | "ansi_b" => Ok(Self::AsmeB3rdAngle),
            "iso" | "iso_a3" | "a3" => Ok(Self::IsoA31stAngle),
            other => Err(format!("unknown standard/variant '{other}' (expected asme or iso)")),
        }
    }

    fn create_params(self) -> Value {
        match self {
            Self::AsmeB3rdAngle => json!({
                "name": "ASME_B",
                "projection": "third",
                "units": "mm",
                "first_sheet_paper": { "size": { "standard": "ansi_b" }, "orientation": "landscape" },
                "line_group": "0.7"
            }),
            Self::IsoA31stAngle => json!({
                "name": "ISO_A3",
                "projection": "first",
                "units": "mm",
                "first_sheet_paper": { "size": { "standard": "a3" }, "orientation": "landscape" }
            }),
        }
    }
}

/// Extension hook for `drawing-sufficiency` (codex2 `#26143`).
///
/// Once `#26143` lands, replace the `Pending` branch in [`SufficiencyHook::evaluate`] with a
/// direct call into `crate::drawing_standards::sufficiency::evaluate`. Until then, callers can
/// also wire an external checker command via `--sufficiency-cmd`.
#[derive(Clone, Debug, Default)]
pub enum SufficiencyHook {
    /// Default until codex2's `#26143` lands: record as skipped without failing the run.
    #[default]
    Pending,
    /// Invoke an external command `<prog> [args...] --bundle <json> --standard <asme|iso> --json`.
    External(Vec<String>),
}

impl SufficiencyHook {
    pub fn describe(&self) -> String {
        match self {
            Self::Pending => "pending codex2 #26143 (hook ready; pass --sufficiency-cmd to enable externally)".to_string(),
            Self::External(cmd) => format!("external: {}", cmd.join(" ")),
        }
    }

    pub fn evaluate(&self, standard: Standard, sheet: &SheetBundle, remeasure: &RemeasureBundle, work_dir: &Path) -> SufficiencySummary {
        match self {
            Self::Pending => SufficiencySummary::Skipped { reason: "hook pending codex2 #26143".to_string() },
            Self::External(cmd) => run_external_sufficiency(cmd, standard, sheet, remeasure, work_dir),
        }
    }
}

fn run_external_sufficiency(
    cmd: &[String],
    standard: Standard,
    sheet: &SheetBundle,
    remeasure: &RemeasureBundle,
    work_dir: &Path,
) -> SufficiencySummary {
    let Some((prog, args)) = cmd.split_first() else {
        return SufficiencySummary::Error { message: "empty --sufficiency-cmd".to_string() };
    };
    let bundle_path = work_dir.join("sufficiency_input.json");
    let payload = json!({
        "standard": standard.label(),
        "sheet": sheet.sheet,
        "views": sheet.views.iter().map(|v| json!({ "view": v.view })).collect::<Vec<_>>(),
        "dimensions": remeasure.dimensions.iter().map(|d| json!({
            "dimension": d.dimension,
            "view": d.view,
            "status": d.status,
            "value": d.value,
            "record": d.record,
        })).collect::<Vec<_>>(),
        "bodies": remeasure.bodies.keys().collect::<Vec<_>>(),
    });
    if let Err(e) = std::fs::write(&bundle_path, serde_json::to_vec(&payload).unwrap_or_default()) {
        return SufficiencySummary::Error { message: format!("write sufficiency bundle: {e}") };
    }
    let std_arg = match standard {
        Standard::Iso => "iso",
        Standard::Asme => "asme",
        Standard::AsmeInch => "asme_inch",
    };
    let out = Command::new(prog).args(args).args(["--bundle"]).arg(&bundle_path).args(["--standard", std_arg, "--json"]).output();
    let _ = std::fs::remove_file(&bundle_path);
    match out {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            match serde_json::from_str::<Value>(stdout.trim()) {
                Ok(val) => {
                    let mut findings_by_rule: BTreeMap<String, usize> = BTreeMap::new();
                    let mut count = 0usize;
                    if let Some(arr) = val.get("findings").and_then(Value::as_array) {
                        count = arr.len();
                        for f in arr {
                            let rid = f.get("rule_id").and_then(Value::as_str).unwrap_or("sufficiency.unknown");
                            *findings_by_rule.entry(rid.to_string()).or_insert(0) += 1;
                        }
                    } else if let Some(c) = val.get("finding_count").and_then(Value::as_u64) {
                        count = c as usize;
                    }
                    let passed = val.get("passed").and_then(Value::as_bool).unwrap_or(count == 0);
                    SufficiencySummary::Ran { passed, finding_count: count, findings_by_rule }
                }
                Err(e) => {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    SufficiencySummary::Error {
                        message: format!("invalid JSON from sufficiency hook ({}): {e}; stderr={}", output.status, stderr.trim()),
                    }
                }
            }
        }
        Err(e) => SufficiencySummary::Error { message: format!("failed to run sufficiency hook '{prog}': {e}") },
    }
}

/// Parameters for executing the drawing corpus pipeline on one STEP file.
pub struct FileRunSpec<'a> {
    pub cli: &'a [String],
    pub name: &'a str,
    pub family: &'a str,
    pub step_path: &'a Path,
    pub display_path: &'a str,
    pub variants: &'a [RecipeVariant],
    pub budget: Duration,
    pub export_root: &'a Path,
    pub keep_exports: bool,
    pub sufficiency: &'a SufficiencyHook,
}

/// Execute the full import -> drawing -> export -> checks pipeline on one STEP file inside an
/// isolated `solidcraft-cli` subprocess with a hard per-file wall-clock timeout.
pub fn run_file_with_budget(spec: &FileRunSpec<'_>) -> FileResult {
    let started = Instant::now();
    let Some((prog, args)) = spec.cli.split_first() else {
        return error_result(spec, FileOutcome::Crash, Some("spawn"), "empty CLI command".to_string(), 0);
    };

    let mut child = match Command::new(prog)
        .args(args)
        .args(["mcp", "--headless", "--structured", "--allow-any-path"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return error_result(
                spec,
                FileOutcome::Crash,
                Some("spawn"),
                format!("failed to spawn solidcraft-cli ({prog}): {e}"),
                started.elapsed().as_millis() as u64,
            );
        }
    };

    let Some(stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return error_result(spec, FileOutcome::Crash, Some("spawn"), "failed to open child stdin".into(), 0);
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return error_result(spec, FileOutcome::Crash, Some("spawn"), "failed to open child stdout".into(), 0);
    };
    let stderr_pipe = child.stderr.take();

    // Drain stderr on a tiny background thread (capped to 4 KiB) so a noisy child can never block.
    let stderr_buf = Arc::new(Mutex::new(String::new()));
    let stderr_handle = stderr_pipe.map(|mut pipe| {
        let buf = Arc::clone(&stderr_buf);
        std::thread::spawn(move || {
            let mut raw = Vec::new();
            let mut chunk = [0u8; 1024];
            while let Ok(n) = pipe.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                if raw.len() < 4096 {
                    let take = (4096 - raw.len()).min(n);
                    raw.extend_from_slice(&chunk[..take]);
                }
            }
            if let Ok(mut guard) = buf.lock() {
                *guard = String::from_utf8_lossy(&raw).trim().to_string();
            }
        })
    });

    let stage = Arc::new(Mutex::new("init".to_string()));
    let stage_worker = Arc::clone(&stage);
    let step_path = spec.step_path.to_path_buf();
    let export_dir = spec.export_root.join(spec.name);
    let variants = spec.variants.to_vec();
    let keep_exports = spec.keep_exports;
    let sufficiency = spec.sufficiency.clone();
    let name = spec.name.to_string();
    let family = spec.family.to_string();
    let display_path = spec.display_path.to_string();

    let (tx, rx) = mpsc::sync_channel::<FileResult>(1);
    let worker = std::thread::spawn(move || {
        let res = execute_session(
            stdin,
            stdout,
            &stage_worker,
            &name,
            &family,
            &step_path,
            &display_path,
            &variants,
            &export_dir,
            keep_exports,
            &sufficiency,
        );
        let _ = tx.send(res);
    });

    match rx.recv_timeout(spec.budget) {
        Ok(mut res) => {
            let exit_status = child.wait().ok();
            let _ = worker.join();
            if let Some(h) = stderr_handle {
                let _ = h.join();
            }
            res.total_ms = started.elapsed().as_millis() as u64;
            if res.outcome == FileOutcome::Crash {
                let stderr_text = stderr_buf.lock().ok().map(|s| s.clone()).unwrap_or_default();
                let status_note = exit_status.map(|s| format!("exit={s}")).unwrap_or_default();
                let mut detail = res.error.unwrap_or_default();
                if !status_note.is_empty() && !detail.contains(&status_note) {
                    if !detail.is_empty() {
                        detail.push_str("; ");
                    }
                    detail.push_str(&status_note);
                }
                if !stderr_text.is_empty() {
                    if !detail.is_empty() {
                        detail.push_str("; stderr: ");
                    }
                    detail.push_str(&stderr_text);
                }
                res.error = Some(detail);
            }
            res
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let last_stage = stage.lock().ok().map(|s| s.clone());
            let _ = child.kill();
            let _ = child.wait();
            let _ = worker.join();
            if let Some(h) = stderr_handle {
                let _ = h.join();
            }
            if !spec.keep_exports {
                let _ = std::fs::remove_dir_all(spec.export_root.join(spec.name));
            }
            error_result(
                spec,
                FileOutcome::Timeout,
                last_stage.as_deref(),
                format!("exceeded per-file budget of {} s", spec.budget.as_secs()),
                started.elapsed().as_millis() as u64,
            )
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let last_stage = stage.lock().ok().map(|s| s.clone());
            let _ = child.kill();
            let status = child.wait().ok();
            let _ = worker.join();
            if let Some(h) = stderr_handle {
                let _ = h.join();
            }
            let stderr_text = stderr_buf.lock().ok().map(|s| s.clone()).unwrap_or_default();
            let msg = format!(
                "worker exited unexpectedly ({}){}",
                status.map(|s| s.to_string()).unwrap_or_else(|| "unknown status".into()),
                if stderr_text.is_empty() { String::new() } else { format!(": {stderr_text}") }
            );
            error_result(spec, FileOutcome::Crash, last_stage.as_deref(), msg, started.elapsed().as_millis() as u64)
        }
    }
}

fn error_result(spec: &FileRunSpec<'_>, outcome: FileOutcome, stage: Option<&str>, error: String, total_ms: u64) -> FileResult {
    FileResult {
        name: spec.name.to_string(),
        family: spec.family.to_string(),
        path: spec.display_path.to_string(),
        outcome,
        stage: stage.map(str::to_string),
        error: Some(error),
        body_count: 0,
        face_count: 0,
        import_ms: 0,
        total_ms,
        variants: Vec::new(),
    }
}

fn set_stage(stage: &Mutex<String>, label: impl Into<String>) {
    if let Ok(mut guard) = stage.lock() {
        *guard = label.into();
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_session(
    stdin: ChildStdin,
    stdout: ChildStdout,
    stage: &Mutex<String>,
    name: &str,
    family: &str,
    step_path: &Path,
    display_path: &str,
    variants: &[RecipeVariant],
    export_dir: &Path,
    keep_exports: bool,
    sufficiency: &SufficiencyHook,
) -> FileResult {
    let file_started = Instant::now();
    let mut session = match McpPipe::init(stdin, stdout) {
        Ok(s) => s,
        Err(err) => {
            return FileResult {
                name: name.to_string(),
                family: family.to_string(),
                path: display_path.to_string(),
                outcome: FileOutcome::Crash,
                stage: Some("mcp_init".into()),
                error: Some(err.message),
                body_count: 0,
                face_count: 0,
                import_ms: 0,
                total_ms: file_started.elapsed().as_millis() as u64,
                variants: Vec::new(),
            };
        }
    };

    // 1. Import STEP
    set_stage(stage, "import");
    let import_started = Instant::now();
    if let Err(err) = session.cmd("file.insert_step", json!({ "path": step_path.display().to_string() })) {
        let outcome = if err.transport { FileOutcome::Crash } else { FileOutcome::ImportFail };
        return FileResult {
            name: name.to_string(),
            family: family.to_string(),
            path: display_path.to_string(),
            outcome,
            stage: Some("import".into()),
            error: Some(err.message),
            body_count: 0,
            face_count: 0,
            import_ms: import_started.elapsed().as_millis() as u64,
            total_ms: file_started.elapsed().as_millis() as u64,
            variants: Vec::new(),
        };
    }

    // Measure imported bodies and collect body names.
    let (body_names, body_count, face_count) = match session.cmd("inspect.measure", json!({})) {
        Ok(m) => {
            let names: Vec<String> = m
                .get("bodies")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(|b| b.get("name").and_then(Value::as_str).map(str::to_string)).collect())
                .unwrap_or_default();
            let bodies = m.get("body_count").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(names.len());
            let faces = m.get("total").and_then(|t| t.get("faces")).and_then(Value::as_u64).unwrap_or(0) as usize;
            (names, bodies, faces)
        }
        Err(err) if err.transport => {
            return FileResult {
                name: name.to_string(),
                family: family.to_string(),
                path: display_path.to_string(),
                outcome: FileOutcome::Crash,
                stage: Some("inspect_measure".into()),
                error: Some(err.message),
                body_count: 0,
                face_count: 0,
                import_ms: import_started.elapsed().as_millis() as u64,
                total_ms: file_started.elapsed().as_millis() as u64,
                variants: Vec::new(),
            };
        }
        Err(_) => (Vec::new(), 0, 0),
    };
    let import_ms = import_started.elapsed().as_millis() as u64;

    if body_count == 0 {
        return FileResult {
            name: name.to_string(),
            family: family.to_string(),
            path: display_path.to_string(),
            outcome: FileOutcome::ImportFail,
            stage: Some("import".into()),
            error: Some("STEP import produced zero bodies".into()),
            body_count: 0,
            face_count: 0,
            import_ms,
            total_ms: file_started.elapsed().as_millis() as u64,
            variants: Vec::new(),
        };
    }

    // Cache kernel faces/edges for up to MAX_AUTODIM_BODIES bodies once; reused for auto-dims and re-measure.
    set_stage(stage, "inspect_model");
    let mut cached_bodies: BTreeMap<String, KernelBody> = BTreeMap::new();
    for bname in body_names.iter().take(MAX_AUTODIM_BODIES) {
        match fetch_kernel_body(&mut session, bname) {
            Ok(kb) => {
                cached_bodies.insert(bname.clone(), kb);
            }
            Err(err) if err.transport => {
                return FileResult {
                    name: name.to_string(),
                    family: family.to_string(),
                    path: display_path.to_string(),
                    outcome: FileOutcome::Crash,
                    stage: Some("inspect_model".into()),
                    error: Some(err.message),
                    body_count,
                    face_count,
                    import_ms,
                    total_ms: file_started.elapsed().as_millis() as u64,
                    variants: Vec::new(),
                };
            }
            Err(_) => {}
        }
    }

    // Populate user-supplied design properties (material, finish, author) once per imported STEP
    // so title-block cells measure the drawing engine rather than an untitled blank recipe.
    let _ = session
        .cmd("document.metadata.set", json!({ "values": { "material": "6061-T6 Aluminum", "finish": "As machined", "author": "Corpus Runner" } }));

    // 2. Run each drawing recipe variant
    let mut variant_reports = Vec::with_capacity(variants.len());
    for &variant in variants {
        let var_dir = export_dir.join(variant.id());
        match run_variant(&mut session, stage, name, variant, &body_names, &mut cached_bodies, &var_dir, sufficiency) {
            Ok(vr) => variant_reports.push(vr),
            Err(err) if err.transport => {
                if !keep_exports {
                    let _ = std::fs::remove_dir_all(export_dir);
                }
                return FileResult {
                    name: name.to_string(),
                    family: family.to_string(),
                    path: display_path.to_string(),
                    outcome: FileOutcome::Crash,
                    stage: stage.lock().ok().map(|s| s.clone()),
                    error: Some(err.message),
                    body_count,
                    face_count,
                    import_ms,
                    total_ms: file_started.elapsed().as_millis() as u64,
                    variants: variant_reports,
                };
            }
            Err(err) => {
                variant_reports.push(VariantReport {
                    variant: variant.id().to_string(),
                    standard: variant.standard().label().to_string(),
                    passed: false,
                    recipe_error: Some(err.message),
                    view_count: 0,
                    dimensions_placed: 0,
                    pdf_ok: false,
                    svg_ok: false,
                    pdf_bytes: None,
                    svg_bytes: None,
                    standards: StandardsSummary::default(),
                    remeasure: RemeasureSummary::default(),
                    sufficiency: SufficiencySummary::default(),
                    timings: VariantTimings::default(),
                });
            }
        }
        // Close the open drawing before creating the next variant.
        let _ = session.cmd("drawing.close", json!({}));
    }

    if !keep_exports {
        let _ = std::fs::remove_dir_all(export_dir);
    }

    let any_recipe_err = variant_reports.iter().any(|v| v.recipe_error.is_some());
    let all_passed = !variant_reports.is_empty() && variant_reports.iter().all(|v| v.passed);
    let outcome = if any_recipe_err {
        FileOutcome::RecipeFail
    } else if all_passed {
        FileOutcome::Pass
    } else {
        FileOutcome::CheckFail
    };

    FileResult {
        name: name.to_string(),
        family: family.to_string(),
        path: display_path.to_string(),
        outcome,
        stage: None,
        error: None,
        body_count,
        face_count,
        import_ms,
        total_ms: file_started.elapsed().as_millis() as u64,
        variants: variant_reports,
    }
}

#[allow(clippy::too_many_arguments)]
fn run_variant(
    session: &mut McpPipe,
    stage: &Mutex<String>,
    part_name: &str,
    variant: RecipeVariant,
    body_names: &[String],
    cached_bodies: &mut BTreeMap<String, KernelBody>,
    var_dir: &Path,
    sufficiency: &SufficiencyHook,
) -> Result<VariantReport, RpcErr> {
    let var_started = Instant::now();
    let vid_tag = variant.id();
    let standard = variant.standard();
    let sheet_name = "Sheet 1";

    // Create drawing, fill user-supplied title-block fields (title, drawing number, drawn-by,
    // date, material, finish), and place standard views (front/top/right + iso).
    set_stage(stage, format!("{vid_tag}:views"));
    let views_started = Instant::now();
    let created = session.cmd("drawing.create", variant.create_params())?;
    let source_id = created.get("sources").and_then(Value::as_array).and_then(|arr| arr.first()).and_then(|s| s.get("id")).and_then(Value::as_str);
    let _ = session.cmd(
        "drawing.properties.set",
        json!({ "values": { "part_number": drawing_number_for(part_name), "author": "Corpus Runner", "organization": "SolidCraft" } }),
    );
    let _ = session.cmd(
        "drawing.revision.add",
        json!({ "set": { "revision": "A", "description": "Initial release", "designer": "Corpus Runner", "date": "2026-12-03" } }),
    );
    let mut sheet_set = json!({
        "sheet": sheet_name,
        "title_block_overrides": {
            "title": part_name,
            "material": "6061-T6 Aluminum",
            "finish": "As machined"
        }
    });
    if let Some(src) = source_id
        && let Some(obj) = sheet_set.as_object_mut()
    {
        obj.insert("documents".into(), json!({ "source": src, "component": 0 }));
    }
    let _ = session.cmd("drawing.sheet.set", sheet_set);
    let std_views = session.cmd("drawing.view.standard", json!({ "sheet": sheet_name, "iso": true }))?;

    let mut roles: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut ortho_views: Vec<(&'static str, String)> = Vec::new();
    for key in ["view", "top", "right", "iso"] {
        if let Some(vid) = std_views.get(key).and_then(Value::as_str) {
            roles.insert(key.to_string(), Some(vid.to_string()));
            if key != "iso" {
                ortho_views.push((key, vid.to_string()));
            }
        }
    }
    let sheet_scale = std_views.get("scale").and_then(|s| s.get("text")).and_then(Value::as_str).map(str::to_string);

    // Inspect view bases for auto-dimensioning and re-measure.
    let mut view_info_map: BTreeMap<String, ViewInfo> = BTreeMap::new();
    let mut view_bases: BTreeMap<String, ViewBasis> = BTreeMap::new();
    for vid in roles.values().flatten() {
        if let Ok(vi_val) = session.cmd("drawing.view.inspect", json!({ "view": vid })) {
            if let Ok(vi) = serde_json::from_value::<ViewInfo>(vi_val.clone()) {
                view_info_map.insert(vid.clone(), vi);
            }
            if let Some(dir) = vi_val.get("direction")
                && let Ok(basis) = serde_json::from_value::<ViewBasis>(dir.clone())
            {
                view_bases.insert(vid.clone(), basis);
            }
        }
    }
    let views_ms = views_started.elapsed().as_millis() as u64;

    // Auto centre marks + auto dimensions
    set_stage(stage, format!("{vid_tag}:dims"));
    let dims_started = Instant::now();
    for (_, vid) in &ortho_views {
        let _ = session.cmd("drawing.auto_center_mark.set", json!({ "view": vid, "enabled": true }));
    }
    let dimensions_placed = place_auto_dimensions(session, &ortho_views, &view_bases, body_names, cached_bodies)?;
    let dims_ms = dims_started.elapsed().as_millis() as u64;

    // Export PDF and SVG
    set_stage(stage, format!("{vid_tag}:export"));
    let export_started = Instant::now();
    std::fs::create_dir_all(var_dir).map_err(|e| RpcErr::engine(format!("create export dir {}: {e}", var_dir.display())))?;
    let pdf_path = var_dir.join("sheet.pdf");
    let svg_path = var_dir.join("sheet.svg");
    let pdf_res = session.cmd("drawing.export", json!({ "sheet": sheet_name, "format": "pdf", "path": pdf_path.display().to_string() }));
    let svg_res = session.cmd("drawing.export", json!({ "sheet": sheet_name, "format": "svg", "path": svg_path.display().to_string() }));
    // Propagate transport crash if either export crashed the child.
    if let Err(ref e) = pdf_res
        && e.transport
    {
        return Err(e.clone());
    }
    if let Err(ref e) = svg_res
        && e.transport
    {
        return Err(e.clone());
    }
    let pdf_bytes = if pdf_res.is_ok() { std::fs::metadata(&pdf_path).ok().map(|m| m.len()) } else { None };
    let svg_bytes = if svg_res.is_ok() { std::fs::metadata(&svg_path).ok().map(|m| m.len()) } else { None };
    let pdf_ok = pdf_bytes.is_some_and(|b| b > 0);
    let svg_ok = svg_bytes.is_some_and(|b| b > 0);
    let export_ms = export_started.elapsed().as_millis() as u64;

    // If both exports failed with an engine error, capture the error as recipe_error.
    let mut export_errors = Vec::new();
    if let Err(e) = &pdf_res {
        export_errors.push(format!("pdf: {}", e.message));
    }
    if let Err(e) = &svg_res {
        export_errors.push(format!("svg: {}", e.message));
    }

    // Gather scene + drawing metadata + inspected dimensions once for all checkers.
    set_stage(stage, format!("{vid_tag}:scene"));
    let scene_val = session.cmd("drawing.scene", json!({ "sheet": sheet_name }))?;
    let mut sheet_bundle: SheetBundle = serde_json::from_value(scene_val.clone()).map_err(|e| RpcErr::engine(format!("parse drawing.scene: {e}")))?;
    sheet_bundle.roles.extend(roles);
    if sheet_bundle.scale.is_none() {
        sheet_bundle.scale = sheet_scale;
    }
    // Enrich any views in the scene not yet inspected.
    for v in &sheet_bundle.views {
        if !view_info_map.contains_key(&v.view)
            && let Ok(vi_val) = session.cmd("drawing.view.inspect", json!({ "view": v.view }))
        {
            if let Ok(vi) = serde_json::from_value::<ViewInfo>(vi_val.clone()) {
                view_info_map.insert(v.view.clone(), vi);
            }
            if let Some(dir) = vi_val.get("direction")
                && let Ok(basis) = serde_json::from_value::<ViewBasis>(dir.clone())
            {
                view_bases.insert(v.view.clone(), basis);
            }
        }
    }
    sheet_bundle.view_info = view_info_map;

    let drawing_info_val = session.cmd("drawing.inspect", json!({})).ok();
    let units = drawing_info_val.as_ref().map(extract_units).unwrap_or_else(|| "mm".to_string());
    if let Some(di_val) = drawing_info_val
        && let Ok(di) = serde_json::from_value::<DrawingInfo>(di_val)
    {
        sheet_bundle.drawing_info = Some(di);
    }

    // Inspect dimensions once for both `sheet_bundle.dim_kinds` and `RemeasureBundle`.
    let paper_texts = extract_paper_texts(&scene_val);
    let drawn_flags = extract_drawn_flags(&scene_val);
    let mut inspected_dims: Vec<InspectedDimension> = Vec::new();
    let mut referenced_bodies: BTreeSet<String> = BTreeSet::new();
    for d in &sheet_bundle.dimensions {
        match session.cmd("drawing.dimension.inspect", json!({ "dimension": d.dimension })) {
            Ok(dim_val) => {
                if let Some(kind_name) = extract_dimension_kind(&dim_val) {
                    sheet_bundle.dim_kinds.insert(d.dimension.clone(), kind_name);
                }
                collect_body_names(&dim_val, &mut referenced_bodies);
                if let Ok(insp) = serde_json::from_value::<InspectedDimension>(dim_val) {
                    inspected_dims.push(insp);
                }
            }
            Err(err) if err.transport => return Err(err),
            Err(_) => {}
        }
    }

    // Lazily fetch kernel geometry for any referenced body not yet in `cached_bodies`.
    for bname in &referenced_bodies {
        if !cached_bodies.contains_key(bname) {
            match fetch_kernel_body(session, bname) {
                Ok(kb) => {
                    cached_bodies.insert(bname.clone(), kb);
                }
                Err(err) if err.transport => return Err(err),
                Err(_) => {}
            }
        }
    }

    // 3a. Run drawing-standards
    set_stage(stage, format!("{vid_tag}:standards"));
    let std_started = Instant::now();
    let exports = ExportFiles { pdf: pdf_ok.then_some(pdf_path.as_path()), svg: svg_ok.then_some(svg_path.as_path()), dxf: None };
    let std_report = check_standards(&sheet_bundle, standard, &exports);
    let mut findings_by_rule: BTreeMap<String, usize> = BTreeMap::new();
    let mut finding_records = Vec::with_capacity(std_report.findings.len());
    for f in &std_report.findings {
        *findings_by_rule.entry(f.rule_id.clone()).or_insert(0) += 1;
        finding_records.push(FindingRecord {
            rule_id: f.rule_id.clone(),
            checklist: f.checklist.clone(),
            object: f.object.clone(),
            message: f.message.clone(),
        });
    }
    let standards_summary =
        StandardsSummary { passed: std_report.passed, finding_count: std_report.finding_count, findings_by_rule, findings: finding_records };
    let standards_ms = std_started.elapsed().as_millis() as u64;

    // 3b. Run drawing-remeasure
    set_stage(stage, format!("{vid_tag}:remeasure"));
    let rm_started = Instant::now();
    let remeasure_bodies: BTreeMap<String, KernelBody> =
        referenced_bodies.iter().filter_map(|b| cached_bodies.get(b).map(|kb| (b.clone(), kb.clone()))).collect();
    let remeasure_bundle = RemeasureBundle {
        sheet: Some(sheet_name.to_string()),
        units,
        bodies: remeasure_bodies,
        views: view_bases,
        dimensions: inspected_dims,
        paper_texts,
        drawn_flags,
    };
    let rm_report = check_remeasure(&remeasure_bundle);
    let rm_failures: Vec<String> = rm_report
        .results
        .iter()
        .filter(|r| !r.passed)
        .map(|r| {
            let reason = r.reason.as_deref().unwrap_or("mismatch");
            format!("{} ({}): {reason}", r.dimension, r.kind)
        })
        .collect();
    let remeasure_summary = RemeasureSummary {
        passed: rm_report.passed,
        checked_count: rm_report.checked_count,
        failure_count: rm_report.failure_count,
        failures: rm_failures,
    };
    let remeasure_ms = rm_started.elapsed().as_millis() as u64;

    // 3c. Run drawing-sufficiency hook
    set_stage(stage, format!("{vid_tag}:sufficiency"));
    let suff_started = Instant::now();
    let sufficiency_summary = sufficiency.evaluate(standard, &sheet_bundle, &remeasure_bundle, var_dir);
    let sufficiency_ms = suff_started.elapsed().as_millis() as u64;

    let recipe_error = if export_errors.is_empty() { None } else { Some(export_errors.join("; ")) };
    let passed =
        recipe_error.is_none() && pdf_ok && svg_ok && standards_summary.passed && remeasure_summary.passed && sufficiency_summary.passed_or_skipped();

    Ok(VariantReport {
        variant: vid_tag.to_string(),
        standard: standard.label().to_string(),
        passed,
        recipe_error,
        view_count: sheet_bundle.views.len(),
        dimensions_placed,
        pdf_ok,
        svg_ok,
        pdf_bytes,
        svg_bytes,
        standards: standards_summary,
        remeasure: remeasure_summary,
        sufficiency: sufficiency_summary,
        timings: VariantTimings {
            views_ms,
            dims_ms,
            export_ms,
            standards_ms,
            remeasure_ms,
            sufficiency_ms,
            total_ms: var_started.elapsed().as_millis() as u64,
        },
    })
}

/// Deterministic auto-dimension recipe for imported STEP parts.
///
/// Tries `drawing.dimension.from_model` first (for designs with feature history), then places
/// overall/face extents, cylinder diameters, radial hole diameters, cone angles, sphere sizes,
/// and straight-edge length fallbacks across Front, Top, and Right views, up to `MAX_AUTO_DIMS`.
fn place_auto_dimensions(
    session: &mut McpPipe,
    ortho_views: &[(&'static str, String)],
    view_bases: &BTreeMap<String, ViewBasis>,
    body_names: &[String],
    cached_bodies: &BTreeMap<String, KernelBody>,
) -> Result<usize, RpcErr> {
    let mut added_total = 0usize;

    // 1. Bring in any model dimensions if the design carries feature/sketch history.
    for (_, vid) in ortho_views {
        match session.cmd("drawing.dimension.from_model", json!({ "view": vid })) {
            Ok(v) => {
                if let Some(arr) = v.get("added").and_then(Value::as_array) {
                    added_total += arr.len();
                }
            }
            Err(e) if e.transport => return Err(e),
            Err(_) => {}
        }
    }

    let Some(primary_body) = body_names.first() else {
        return Ok(added_total);
    };

    // Track per-view paper offset so stacked dimensions stay separated.
    let mut placer = DimPlacer { total: added_total, next_offset: BTreeMap::new() };

    // 2. Overall width / height / depth on Front, Top, Right.
    for (role, vid) in ortho_views {
        let Some(basis) = view_bases.get(vid) else {
            continue;
        };
        let dirs: &[(&str, [f64; 3])] = match *role {
            "view" => &[("horizontal", basis.x), ("vertical", basis.y)],
            "top" => &[("vertical", basis.y)],
            "right" => &[("horizontal", basis.x)],
            _ => &[],
        };
        for &(dir_name, axis_vec) in dirs {
            if placer.at_cap() {
                break;
            }
            let ok = placer.add(session, vid, json!({ "overall": { "body": primary_body, "direction": dir_name } }))?;
            if !ok && let Some(kb) = cached_bodies.get(primary_body) {
                // Fallback: extremal parallel planar faces seen edge-on along `axis_vec`.
                if let Some((fa, fb)) = find_extremal_parallel_faces(&kb.faces, axis_vec, basis.direction) {
                    let _ = placer.add(
                        session,
                        vid,
                        json!({
                            "faces": {
                                "a": { "body": primary_body, "index": fa },
                                "b": { "body": primary_body, "index": fb }
                            }
                        }),
                    )?;
                } else if let Some(edge_idx) = find_longest_aligned_edge(&kb.edges, axis_vec) {
                    let _ = placer.add(
                        session,
                        vid,
                        json!({ "length": { "edge": { "body": primary_body, "index": edge_idx }, "direction": dir_name } }),
                    )?;
                }
            }
        }
    }

    // 3. Feature dimensions (cylinders, holes/circles, cones, spheres) across up to MAX_AUTODIM_BODIES bodies.
    let mut placed_cyl_radii: Vec<f64> = Vec::new();
    let mut placed_rad_lengths: Vec<f64> = Vec::new();
    let mut placed_cone = false;
    let mut placed_sphere = false;

    for bname in body_names.iter().take(MAX_AUTODIM_BODIES) {
        if placer.at_cap() {
            break;
        }
        let Some(kb) = cached_bodies.get(bname) else {
            continue;
        };
        for (_, vid) in ortho_views {
            if placer.at_cap() {
                break;
            }
            let Some(basis) = view_bases.get(vid) else {
                continue;
            };

            // Cylinder diameters (side views where cylinder axis is perpendicular to view direction).
            let mut cyl_on_view = 0usize;
            for (fi, face) in kb.faces.iter().enumerate() {
                if cyl_on_view >= 2 || placer.at_cap() {
                    break;
                }
                let Some(cyl) = face.cylinder else {
                    continue;
                };
                if dot3(cyl.axis, basis.direction).abs() > 0.1 {
                    continue;
                }
                if placed_cyl_radii.iter().any(|&r| (r - cyl.radius).abs() < 1e-3) {
                    continue;
                }
                if placer.add(session, vid, json!({ "cylinder": { "face": { "body": bname, "index": fi } } }))? {
                    placed_cyl_radii.push(cyl.radius);
                    cyl_on_view += 1;
                }
            }

            // Cone included angle (at most one per sheet).
            if !placed_cone && !placer.at_cap() {
                for (fi, face) in kb.faces.iter().enumerate() {
                    if face.cone.is_some() && placer.add(session, vid, json!({ "cone": { "face": { "body": bname, "index": fi } } }))? {
                        placed_cone = true;
                        break;
                    }
                }
            }

            // Sphere diameter/radius (at most one per sheet).
            if !placed_sphere && !placer.at_cap() {
                for (fi, face) in kb.faces.iter().enumerate() {
                    if face.sphere.is_some() && placer.add(session, vid, json!({ "sphere": { "face": { "body": bname, "index": fi } } }))? {
                        placed_sphere = true;
                        break;
                    }
                }
            }

            // Radial / hole diameters (closed circular edges seen face-on).
            let mut rad_on_view = 0usize;
            for (ei, edge) in kb.edges.iter().enumerate() {
                if rad_on_view >= 2 || placer.at_cap() {
                    break;
                }
                if !is_closed_loop_edge(edge) {
                    continue;
                }
                if placed_rad_lengths.iter().any(|&l| (l - edge.length).abs() < 1e-2) {
                    continue;
                }
                if placer.add(session, vid, json!({ "radial": { "edge": { "body": bname, "index": ei } } }))? {
                    placed_rad_lengths.push(edge.length);
                    rad_on_view += 1;
                }
            }
        }
    }

    Ok(placer.total)
}

struct DimPlacer {
    total: usize,
    next_offset: BTreeMap<String, f64>,
}

impl DimPlacer {
    fn at_cap(&self) -> bool {
        self.total >= MAX_AUTO_DIMS
    }

    fn add(&mut self, session: &mut McpPipe, vid: &str, kind: Value) -> Result<bool, RpcErr> {
        if self.at_cap() {
            return Ok(false);
        }
        let off = *self.next_offset.get(vid).unwrap_or(&10.0);
        match session.cmd("drawing.dimension.add", json!({ "view": vid, "kind": kind, "offset_mm": off })) {
            Ok(_) => {
                self.total += 1;
                self.next_offset.insert(vid.to_string(), off + 7.5);
                Ok(true)
            }
            Err(e) if e.transport => Err(e),
            Err(_) => Ok(false),
        }
    }
}

/// Find the pair of parallel planar faces with maximum span along `axis` that are seen edge-on
/// by a view looking along `view_dir`.
pub(crate) fn find_extremal_parallel_faces(faces: &[KernelFace], axis: [f64; 3], view_dir: [f64; 3]) -> Option<(usize, usize)> {
    let mut best_min: Option<(usize, f64)> = None;
    let mut best_max: Option<(usize, f64)> = None;
    for (idx, f) in faces.iter().enumerate() {
        let (Some(n), Some(pt)) = (f.plane_normal, f.point) else {
            continue;
        };
        if dot3(n, view_dir).abs() > 1e-3 {
            continue;
        }
        if dot3(n, axis).abs() < 0.999 {
            continue;
        }
        let proj = dot3(pt, axis);
        if best_min.is_none_or(|(_, v)| proj < v) {
            best_min = Some((idx, proj));
        }
        if best_max.is_none_or(|(_, v)| proj > v) {
            best_max = Some((idx, proj));
        }
    }
    let (a, lo) = best_min?;
    let (b, hi) = best_max?;
    (a != b && (hi - lo) > 1e-3).then_some((a, b))
}

/// Find the longest straight edge roughly parallel to `axis`.
pub(crate) fn find_longest_aligned_edge(edges: &[KernelEdge], axis: [f64; 3]) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (idx, e) in edges.iter().enumerate() {
        let (Some(a), Some(b)) = (e.start, e.end) else {
            continue;
        };
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let chord = dot3(d, d).sqrt();
        if chord < 1e-3 || (chord - e.length).abs() > 1e-2 * chord.max(1.0) {
            continue;
        }
        let align = dot3(d, axis).abs() / chord;
        if align < 0.99 {
            continue;
        }
        if best.is_none_or(|(_, len)| e.length > len) {
            best = Some((idx, e.length));
        }
    }
    best.map(|(idx, _)| idx)
}

fn is_closed_loop_edge(edge: &KernelEdge) -> bool {
    let (Some(a), Some(b)) = (edge.start, edge.end) else {
        return false;
    };
    if edge.length < 1e-2 {
        return false;
    }
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    dot3(d, d).sqrt() < 1e-3
}

/// Format a compact drawing identification number (at most 12 ASCII characters so it fits inside
/// the default 68 mm `identification_number` title-block cell without overflowing).
pub(crate) fn drawing_number_for(part_name: &str) -> String {
    let digits: String = part_name.rsplit('_').next().unwrap_or("").chars().filter(char::is_ascii_digit).collect();
    if !digits.is_empty() && digits.len() <= 8 {
        return format!("SC-{digits}");
    }
    let clean: String = part_name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(9).map(|c| c.to_ascii_uppercase()).collect();
    if clean.is_empty() { "SC-0000".to_string() } else { format!("SC-{clean}") }
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn fetch_kernel_body(session: &mut McpPipe, body: &str) -> Result<KernelBody, RpcErr> {
    let faces_val = session.cmd("model.faces", json!({ "body": body }))?;
    let edges_val = session.cmd("model.edges", json!({ "body": body }))?;
    let faces: Vec<KernelFace> = faces_val.get("faces").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    let edges: Vec<KernelEdge> = edges_val.get("edges").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    Ok(KernelBody { faces, edges })
}

fn extract_units(di: &Value) -> String {
    match di.get("units") {
        Some(Value::String(s)) if s != "follow_model" => s.clone(),
        Some(Value::Object(o)) => o.get("unit").and_then(Value::as_str).unwrap_or("mm").to_string(),
        _ => "mm".to_string(),
    }
}

fn extract_dimension_kind(dim_val: &Value) -> Option<String> {
    let kind = dim_val.get("record")?.get("kind")?;
    if let Some(s) = kind.as_str() {
        return Some(s.to_string());
    }
    kind.as_object()?.keys().next().cloned()
}

fn extract_drawn_flags(scene: &Value) -> BTreeMap<String, bool> {
    let mut drawn_flags: BTreeMap<String, bool> = BTreeMap::new();
    if let Some(dims) = scene.get("dimensions").and_then(Value::as_array) {
        for d in dims {
            if let Some(id) = d.get("dimension").and_then(Value::as_str)
                && let Some(drawn) = d.get("drawn").and_then(Value::as_bool)
            {
                drawn_flags.insert(id.to_string(), drawn);
            }
        }
    }
    drawn_flags
}

fn extract_paper_texts(scene: &Value) -> BTreeMap<String, Vec<String>> {
    let mut paper_texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let Some(groups) = scene.get("scene").and_then(|s| s.get("groups")).and_then(Value::as_array) else {
        return paper_texts;
    };
    for g in groups {
        if g.get("kind").and_then(Value::as_str) != Some("dimension") {
            continue;
        }
        let Some(obj_id) = group_object_id(g.get("object")) else {
            continue;
        };
        let entry = paper_texts.entry(obj_id).or_default();
        if let Some(items) = g.get("items").and_then(Value::as_array) {
            for it in items {
                if it.get("kind").and_then(Value::as_str) == Some("text")
                    && let Some(t) = it.get("text").and_then(Value::as_str)
                {
                    entry.push(t.to_string());
                }
            }
        }
    }
    paper_texts
}

fn group_object_id(val: Option<&Value>) -> Option<String> {
    match val? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(encode_crockford(n.as_u64()?)),
        _ => None,
    }
}

fn collect_body_names(val: &Value, out: &mut BTreeSet<String>) {
    match val {
        Value::Object(map) => {
            if let Some(b) = map.get("body").and_then(Value::as_str)
                && !b.is_empty()
            {
                out.insert(b.to_string());
            }
            for v in map.values() {
                collect_body_names(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_body_names(v, out);
            }
        }
        _ => {}
    }
}

#[derive(Clone, Debug)]
struct RpcErr {
    message: String,
    /// True when the subprocess pipe closed/errored (crash), false for a structured engine error.
    transport: bool,
}

impl RpcErr {
    fn transport(message: impl Into<String>) -> Self {
        Self { message: message.into(), transport: true }
    }

    fn engine(message: impl Into<String>) -> Self {
        Self { message: message.into(), transport: false }
    }
}

struct McpPipe {
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpPipe {
    fn init(stdin: ChildStdin, stdout: ChildStdout) -> Result<Self, RpcErr> {
        let mut s = Self { stdin, stdout: BufReader::new(stdout), next_id: 1 };
        let _ = s.rpc(
            "initialize",
            json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "xtask-drawing-corpus", "version": "0" }
            }),
        )?;
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        writeln!(s.stdin, "{note}").map_err(|e| RpcErr::transport(format!("mcp write initialized: {e}")))?;
        s.stdin.flush().map_err(|e| RpcErr::transport(format!("mcp flush initialized: {e}")))?;
        Ok(s)
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value, RpcErr> {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(self.stdin, "{req}").map_err(|e| RpcErr::transport(format!("mcp write {method}: {e}")))?;
        self.stdin.flush().map_err(|e| RpcErr::transport(format!("mcp flush {method}: {e}")))?;

        let mut line = String::new();
        loop {
            line.clear();
            let n = self.stdout.read_line(&mut line).map_err(|e| RpcErr::transport(format!("mcp read {method}: {e}")))?;
            if n == 0 {
                return Err(RpcErr::transport(format!("solidcraft-cli exited before replying to {method}")));
            }
            let msg: Value = serde_json::from_str(&line).map_err(|e| RpcErr::transport(format!("mcp json {method}: {e}")))?;
            if msg.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = msg.get("error") {
                    return Err(RpcErr::engine(format!("rpc {method}: {err}")));
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    fn cmd(&mut self, id: &str, params: Value) -> Result<Value, RpcErr> {
        let res = self.rpc("tools/call", json!({ "name": "call_command", "arguments": { "id": id, "params": params } }))?;
        let text = res
            .get("content")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(|c| c.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        if res.get("isError").and_then(Value::as_bool).unwrap_or(false) {
            return Err(RpcErr::engine(format!("{id}: {}", if text.is_empty() { "command failed" } else { &text })));
        }
        let reply = res
            .get("structuredContent")
            .and_then(|sc| sc.get("result"))
            .cloned()
            .or_else(|| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or(Value::String(text));
        if let Some(obj) = reply.as_object()
            && obj.len() <= 3
            && let Some(err) = obj.get("error")
        {
            return Err(RpcErr::engine(format!("{id}: {err}")));
        }
        Ok(reply)
    }
}
