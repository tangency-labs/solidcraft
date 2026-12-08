//! `cargo xtask drawing-standards`: check a drawing's `drawing.scene` (and optional exports)
//! against ASME Y14 / ISO 128 / ISO 129 / ISO 5455 / ISO 5457 / AWS A2.4 drafting rules.
//!
//! Separate from `drawing.check` (completeness and staleness); makes no engine command changes.

pub(crate) mod remeasure;
pub mod rules;
pub mod scene;
mod sufficiency;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde::Serialize;
use serde_json::{Value, json};

use rules::{ExportFiles, Finding, evaluate};
use scene::{DrawingInfo, SheetBundle, Standard, ViewInfo};

const USAGE: &str = "\
usage: cargo xtask drawing-standards (--scene FILE | --design FILE | --step FILE) [options]

inputs (choose one):
  --scene FILE          check a saved drawing.scene JSON (or enriched bundle) offline
  --design FILE         open a .sc design headlessly via solidcraft-cli and check its drawing
  --step FILE           insert a .step file headlessly, create standard views, and check the sheet

options:
  --standard NAME       asme (default), asme_inch, or iso
  --drawing ID_OR_NAME  saved drawing to open when a design contains several drawings
  --sheet NAME          sheet id or name to inspect in live mode (default: Sheet 1)
  --cli PATH            path to an already-built solidcraft-cli binary
  --pdf FILE            also validate an exported PDF file
  --svg FILE            also validate an exported SVG file
  --dxf FILE            also validate an exported DXF file
  --export-dir DIR      in live mode, export PDF/SVG/DXF into DIR and validate them
  --sufficiency         also check dimension coverage and redundancy (offline bundle needs sufficiency data)
  --remeasure           also compare paper values to the model (offline bundle needs remeasure data)
  --json                print the structured JSON report to stdout
  --json-out FILE       write the structured JSON report to FILE
  --no-fail             exit 0 even when findings are reported
";

/// Structured result of running the standards rule pack on one sheet.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub standard: Standard,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    pub passed: bool,
    pub finding_count: usize,
    pub findings: Vec<Finding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remeasure: Option<remeasure::RemeasureReport>,
}

/// Evaluate a [`SheetBundle`] and optional exports into a [`Report`].
pub fn check_bundle(bundle: &SheetBundle, standard: Standard, exports: &ExportFiles<'_>) -> Report {
    report(bundle, standard, evaluate(bundle, standard, exports))
}

fn report(bundle: &SheetBundle, standard: Standard, findings: Vec<Finding>) -> Report {
    Report { standard, sheet: bundle.sheet.clone(), passed: findings.is_empty(), finding_count: findings.len(), findings, remeasure: None }
}

impl Report {
    fn add_remeasure(&mut self, remeasured: remeasure::RemeasureReport) {
        self.findings.extend(remeasured.results.iter().filter(|check| !check.passed).map(|check| {
            let member = check.member.map_or_else(String::new, |index| format!(" (member {})", index + 1));
            let reason = check.reason.as_deref().unwrap_or("the value differs from the model");
            Finding {
                rule_id: "remeasure.dimension".into(),
                checklist: "38".into(),
                clause: "Model measurement and displayed precision".into(),
                object: Some(check.dimension.clone()),
                message: format!("{} dimension{member}: {reason}", check.kind),
                fix_hint: "Check the dimension references and the displayed value.".into(),
            }
        }));
        self.remeasure = Some(remeasured);
        self.finding_count = self.findings.len();
        self.passed = self.findings.is_empty();
    }
}

/// Format a [`Report`] as human-readable text with clause, object, message, and fix hint.
pub fn format_readable(report: &Report) -> String {
    let mut out = String::new();
    let sheet_name = report.sheet.as_deref().unwrap_or("sheet");
    out.push_str(&format!(
        "drawing-standards ({}, {}): {} ({} finding{})\n",
        report.standard.label(),
        sheet_name,
        if report.passed { "PASS" } else { "FAIL" },
        report.finding_count,
        if report.finding_count == 1 { "" } else { "s" }
    ));
    for f in &report.findings {
        let obj = f.object.as_deref().unwrap_or("-");
        out.push_str(&format!(
            "  [{}] (checklist {}, {}) object={}\n    {}\n    fix: {}\n",
            f.rule_id, f.checklist, f.clause, obj, f.message, f.fix_hint
        ));
    }
    out
}

pub fn run(_root: &Path, rest: &[&str]) -> Result<(), String> {
    if rest.is_empty() || rest.contains(&"-h") || rest.contains(&"--help") {
        print!("{USAGE}");
        return Ok(());
    }
    let arg = |name: &str| rest.iter().position(|a| *a == name).and_then(|i| rest.get(i + 1)).copied();
    let standard = match arg("--standard") {
        Some(s) => Standard::parse(s)?,
        None => Standard::Asme,
    };
    let scene_path = arg("--scene").map(PathBuf::from);
    let design_path = arg("--design").map(PathBuf::from);
    let step_path = arg("--step").map(PathBuf::from);
    let sheet_name = arg("--sheet").unwrap_or("Sheet 1");
    let drawing = arg("--drawing");
    let export_dir = arg("--export-dir").map(PathBuf::from);
    let pdf_arg = arg("--pdf").map(PathBuf::from);
    let svg_arg = arg("--svg").map(PathBuf::from);
    let dxf_arg = arg("--dxf").map(PathBuf::from);
    let json_stdout = rest.contains(&"--json");
    let json_out = arg("--json-out").map(PathBuf::from);
    let no_fail = rest.contains(&"--no-fail");
    let passes = Passes { sufficiency: rest.contains(&"--sufficiency"), remeasure: rest.contains(&"--remeasure") };

    let modes = usize::from(scene_path.is_some()) + usize::from(design_path.is_some()) + usize::from(step_path.is_some());
    if modes != 1 {
        return Err(format!("specify exactly one of --scene, --design, or --step\n\n{USAGE}"));
    }

    let gathered = if let Some(path) = scene_path {
        let raw = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let bundle: SheetBundle = serde_json::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))?;
        LiveGathered { bundle, pdf: None, svg: None, dxf: None }
    } else {
        let cli = resolve_cli(arg("--cli"));
        let source = if let Some(p) = design_path {
            LiveInput::Design(p)
        } else if let Some(p) = step_path {
            LiveInput::Step(p)
        } else {
            return Err("missing input file".into());
        };
        gather_live(&cli, source, standard, sheet_name, drawing, export_dir.as_deref(), passes)?
    };

    let pdf_path = pdf_arg.or(gathered.pdf);
    let svg_path = svg_arg.or(gathered.svg);
    let dxf_path = dxf_arg.or(gathered.dxf);
    let exports = ExportFiles { pdf: pdf_path.as_deref(), svg: svg_path.as_deref(), dxf: dxf_path.as_deref() };

    let mut report = check_bundle(&gathered.bundle, standard, &exports);
    if passes.sufficiency {
        let input =
            gathered.bundle.sufficiency.as_ref().ok_or("--sufficiency requires live model inspection or a scene bundle with a sufficiency field")?;
        report.findings.extend(sufficiency::evaluate(&gathered.bundle, input, standard));
    }
    if passes.remeasure {
        let input =
            gathered.bundle.remeasure.as_ref().ok_or("--remeasure requires live model inspection or a scene bundle with a remeasure field")?;
        report.add_remeasure(remeasure::check_bundle(input));
    }
    report.finding_count = report.findings.len();
    report.passed = report.findings.is_empty();
    if let Some(path) = &json_out {
        let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(path, format!("{text}\n")).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    if json_stdout {
        let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
        println!("{text}");
    } else {
        print!("{}", format_readable(&report));
    }

    if !report.passed && !no_fail {
        return Err(format!("drawing-standards: {} finding(s) reported", report.finding_count));
    }
    Ok(())
}

enum LiveInput {
    Design(PathBuf),
    Step(PathBuf),
}

fn resolve_cli(cli_arg: Option<&str>) -> Vec<String> {
    match cli_arg {
        Some(p) => vec![p.to_string()],
        None => {
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            vec![cargo, "run".into(), "-q".into(), "--profile".into(), "ci".into(), "-p".into(), "solidcraft-cli".into(), "--".into()]
        }
    }
}

#[derive(Clone, Copy)]
struct Passes {
    sufficiency: bool,
    remeasure: bool,
}

#[derive(Default)]
struct ModelInspection {
    replies: BTreeMap<(&'static str, String), Value>,
    placements: Option<BTreeMap<(String, Vec<u64>), String>>,
}

impl ModelInspection {
    fn read(&mut self, session: &mut McpSession, command: &'static str, body: &str) -> Result<Value, String> {
        use std::collections::btree_map::Entry;
        match self.replies.entry((command, body.to_string())) {
            Entry::Occupied(entry) => Ok(entry.get().clone()),
            Entry::Vacant(entry) => Ok(entry.insert(session.cmd(command, json!({"body": body}))?).clone()),
        }
    }

    fn placed_name(&mut self, session: &mut McpSession, definition: &str, path: &[u64]) -> Result<Option<String>, String> {
        if path.is_empty() {
            return Ok(Some(definition.to_string()));
        }
        if self.placements.is_none() {
            #[derive(serde::Deserialize)]
            struct Browser {
                found: Vec<Placement>,
            }

            #[derive(serde::Deserialize)]
            struct Placement {
                name: String,
                path: Vec<u64>,
                item: Option<BodyItem>,
            }

            #[derive(serde::Deserialize)]
            struct BodyItem {
                name: String,
            }

            let response = session.cmd("browser.find", json!({"kinds": ["body"]}))?;
            let browser: Browser = serde_json::from_value(response).map_err(|error| format!("browser.find: {error}"))?;
            self.placements = Some(browser.found.into_iter().filter_map(|body| Some(((body.name, body.path), body.item?.name))).collect());
        }
        Ok(self.placements.as_ref().and_then(|names| names.get(&(definition.to_string(), path.to_vec()))).cloned())
    }
}

struct LiveGathered {
    bundle: SheetBundle,
    pdf: Option<PathBuf>,
    svg: Option<PathBuf>,
    dxf: Option<PathBuf>,
}

/// Drive `solidcraft-cli mcp --headless` to inspect a drawing sheet (creating one if needed for a
/// STEP or part-only design) and optionally export PDF/SVG/DXF.
fn gather_live(
    cli: &[String],
    input: LiveInput,
    standard: Standard,
    sheet_name: &str,
    drawing: Option<&str>,
    export_dir: Option<&Path>,
    passes: Passes,
) -> Result<LiveGathered, String> {
    let mut session = McpSession::spawn(cli)?;
    match &input {
        LiveInput::Design(path) => {
            session.cmd("doc.open", json!({ "path": path.display().to_string() }))?;
        }
        LiveInput::Step(path) => {
            session.cmd("file.insert_step", json!({ "path": path.display().to_string() }))?;
        }
    }

    // Check whether a drawing is already open; if not, create one matching `standard` with standard views.
    let mut roles: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut sheet_scale: Option<String> = None;
    let has_drawing = open_saved_drawing(&mut session, drawing)?;
    if !has_drawing {
        let create_params = match standard {
            Standard::Asme => json!({
                "projection": "third",
                "units": "mm",
                "first_sheet_paper": { "size": {"standard": "ansi_b"}, "orientation": "landscape" },
                "line_group": "0.7"
            }),
            Standard::AsmeInch => json!({
                "projection": "third",
                "units": "in",
                "first_sheet_paper": { "size": {"standard": "ansi_b"}, "orientation": "landscape" },
                "line_group": "0.7"
            }),
            Standard::Iso => json!({
                "projection": "first",
                "units": "mm",
                "first_sheet_paper": { "size": {"standard": "a3"}, "orientation": "landscape" }
            }),
        };
        session.cmd("drawing.create", create_params)?;
        let std_views = session.cmd("drawing.view.standard", json!({ "sheet": sheet_name }))?;
        for key in ["view", "top", "right", "iso"] {
            if let Some(vid) = std_views.get(key).and_then(Value::as_str) {
                roles.insert(key.to_string(), Some(vid.to_string()));
            }
        }
        sheet_scale = std_views.get("scale").and_then(|s| s.get("text")).and_then(Value::as_str).map(str::to_string);
    }

    let scene_val = session.cmd("drawing.scene", json!({ "sheet": sheet_name }))?;
    let mut bundle: SheetBundle = serde_json::from_value(scene_val).map_err(|e| format!("parse drawing.scene: {e}"))?;
    bundle.roles.extend(roles);
    if bundle.scale.is_none() {
        bundle.scale = sheet_scale;
    }

    let mut input = sufficiency::Input::default();
    let mut models = ModelInspection::default();
    let drawing_info = session.cmd_optional("drawing.inspect", json!({}));
    // Enrich with drawing.view.inspect for every view on the sheet.
    let mut view_replies = BTreeMap::new();
    for v in &bundle.views {
        let reply = session.cmd_optional("drawing.view.inspect", json!({ "view": v.view }));
        if passes.sufficiency || passes.remeasure {
            view_replies.insert(v.view.clone(), reply.as_ref().map_err(Clone::clone)?.clone());
        }
        if let Ok(info_val) = reply
            && let Ok(vi) = serde_json::from_value::<ViewInfo>(info_val)
        {
            bundle.view_info.insert(v.view.clone(), vi);
        }
    }

    if passes.sufficiency {
        sufficiency::gather_model(&mut session, &mut models, drawing_info.as_ref().map_err(Clone::clone)?, &view_replies, &mut input)?;
    }
    if let Ok(di_val) = &drawing_info
        && let Ok(di) = serde_json::from_value::<DrawingInfo>(di_val.clone())
    {
        bundle.drawing_info = Some(di);
    }

    // Reuse dimension inspection for all three passes.
    let mut inspections = Vec::new();
    for d in &bundle.dimensions {
        let reply = session.cmd_optional("drawing.dimension.inspect", json!({ "dimension": d.dimension }));
        if passes.sufficiency && d.usable() && input.views.contains(&d.view) {
            sufficiency::gather_dimension(&mut session, &d.dimension, reply.as_ref().map_err(Clone::clone)?, &mut input)?;
        }
        if passes.remeasure {
            inspections.push(reply.as_ref().map_err(Clone::clone)?.clone());
        }
        if let Ok(dim_val) = reply
            && let Some(kind_name) = extract_dimension_kind(&dim_val)
        {
            bundle.dim_kinds.insert(d.dimension.clone(), kind_name);
        }
    }
    if passes.sufficiency {
        bundle.sufficiency = Some(input);
    }
    if passes.remeasure {
        bundle.remeasure =
            Some(remeasure::gather(&mut session, &mut models, &bundle, drawing_info.as_ref().map_err(Clone::clone)?, &view_replies, inspections)?);
    }

    let mut pdf_out = None;
    let mut svg_out = None;
    let mut dxf_out = None;
    if let Some(dir) = export_dir {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let pdf_p = dir.join("sheet.pdf");
        let svg_p = dir.join("sheet.svg");
        let dxf_p = dir.join("sheet.dxf");
        if session.cmd_optional("drawing.export", json!({ "sheet": sheet_name, "format": "pdf", "path": pdf_p.display().to_string() })).is_ok() {
            pdf_out = Some(pdf_p);
        }
        if session.cmd_optional("drawing.export", json!({ "sheet": sheet_name, "format": "svg", "path": svg_p.display().to_string() })).is_ok() {
            svg_out = Some(svg_p);
        }
        if session.cmd_optional("drawing.export", json!({ "sheet": sheet_name, "format": "dxf", "path": dxf_p.display().to_string() })).is_ok() {
            dxf_out = Some(dxf_p);
        }
    }

    Ok(LiveGathered { bundle, pdf: pdf_out, svg: svg_out, dxf: dxf_out })
}

fn open_saved_drawing(session: &mut McpSession, drawing: Option<&str>) -> Result<bool, String> {
    if let Some(name) = drawing {
        session.cmd("drawing.open", json!({"drawing": name}))?;
        return Ok(true);
    }

    let listed = session.cmd("drawing.list", json!({}))?;
    let drawings = listed["drawings"].as_array().ok_or("drawing.list returned no list of drawings")?;
    match drawings.as_slice() {
        [] => Ok(false),
        [drawing] => {
            let id = drawing["id"].as_str().ok_or("drawing.list returned a drawing without an id")?;
            if drawing["open"].as_bool() != Some(true) {
                session.cmd("drawing.open", json!({"drawing": id}))?;
            }
            Ok(true)
        }
        _ if drawings.iter().any(|drawing| drawing["open"].as_bool() == Some(true)) => Ok(true),
        _ => Err("the design has several drawings; select one with --drawing ID_OR_NAME".into()),
    }
}

fn extract_dimension_kind(dim_val: &Value) -> Option<String> {
    let kind = dim_val.get("record")?.get("kind")?;
    if let Some(s) = kind.as_str() {
        return Some(s.to_string());
    }
    kind.as_object()?.keys().next().cloned()
}

/// Minimal newline-delimited JSON-RPC client for `solidcraft-cli mcp --headless --structured`.
struct McpSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpSession {
    fn spawn(cli: &[String]) -> Result<Self, String> {
        let Some((prog, args)) = cli.split_first() else {
            return Err("empty CLI command".into());
        };
        let mut child = Command::new(prog)
            .args(args)
            .args(["mcp", "--headless", "--structured", "--allow-any-path"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("failed to spawn solidcraft-cli ({prog}): {e}"))?;
        let stdin = child.stdin.take().ok_or("failed to open child stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("failed to open child stdout")?);
        let mut s = Self { child, stdin, stdout, next_id: 1 };
        let _ = s.rpc(
            "initialize",
            json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "xtask-drawing-standards", "version": "0" }
            }),
        )?;
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        writeln!(s.stdin, "{note}").map_err(|e| format!("mcp write: {e}"))?;
        s.stdin.flush().map_err(|e| format!("mcp flush: {e}"))?;
        Ok(s)
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(self.stdin, "{req}").map_err(|e| format!("mcp write {method}: {e}"))?;
        self.stdin.flush().map_err(|e| format!("mcp flush {method}: {e}"))?;

        let mut line = String::new();
        loop {
            line.clear();
            let n = self.stdout.read_line(&mut line).map_err(|e| format!("mcp read {method}: {e}"))?;
            if n == 0 {
                return Err(format!("solidcraft-cli mcp exited before replying to {method}"));
            }
            let msg: Value = serde_json::from_str(&line).map_err(|e| format!("mcp json {method}: {e}"))?;
            if msg.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = msg.get("error") {
                    return Err(format!("rpc {method}: {err}"));
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    fn cmd(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.cmd_optional(id, params).map_err(|e| format!("{id}: {e}"))
    }

    fn cmd_optional(&mut self, id: &str, params: Value) -> Result<Value, String> {
        let res = self.rpc("tools/call", json!({ "name": "call_command", "arguments": { "id": id, "params": params } }))?;
        let text = res
            .get("content")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(|c| c.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        if res.get("isError").and_then(Value::as_bool).unwrap_or(false) {
            return Err(if text.is_empty() { "command failed".into() } else { text });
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
            return Err(err.to_string());
        }
        Ok(reply)
    }
}

impl Drop for McpSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
