//! `cargo xtask drawing-remeasure`: for every dimension on a drawing sheet, independently
//! re-measure what it references with SolidCraft's exact kernel geometry (`model.faces` and
//! `model.edges`) and fail if the displayed paper value differs beyond its displayed precision.
//!
//! Separate from `drawing.check`; makes no engine command changes.

pub mod measure;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

use measure::{InspectedDimension, KernelBody, KernelEdge, KernelFace, RemeasureBundle, RemeasureReport, ViewBasis, check_bundle};

const USAGE: &str = "\
usage: cargo xtask drawing-remeasure (--bundle FILE | --design FILE) [options]

inputs (choose one):
  --bundle FILE         check a saved re-measure JSON bundle offline
  --design FILE         open a .sc design headlessly via solidcraft-cli and re-measure its sheet

options:
  --sheet NAME          sheet id or name to inspect in live mode (default: Sheet 1)
  --cli PATH            path to an already-built solidcraft-cli binary
  --json                print the structured JSON report to stdout
  --json-out FILE       write the structured JSON report to FILE
  --no-fail             exit 0 even when re-measure failures are reported
";

/// Format a [`RemeasureReport`] as human-readable text.
pub fn format_readable(report: &RemeasureReport) -> String {
    let mut out = String::new();
    let sheet_name = report.sheet.as_deref().unwrap_or("sheet");
    out.push_str(&format!(
        "drawing-remeasure ({}, units={}): {} ({} checked, {} failed)\n",
        sheet_name,
        report.units,
        if report.passed { "PASS" } else { "FAIL" },
        report.checked_count,
        report.failure_count
    ));
    for r in &report.results {
        let member = r.member.map(|m| format!("[{m}]")).unwrap_or_default();
        let state = if r.passed { "PASS" } else { "FAIL" };
        let text = r.paper_text.as_deref().unwrap_or("-");
        match (r.exact_value, r.delta, r.precision_tol) {
            (Some(exact), Some(delta), Some(tol)) => {
                out.push_str(&format!(
                    "  {state} {}{member} ({}) paper='{}' exact={exact:.6} delta={delta:.6} tol={tol:.6}\n",
                    r.dimension, r.kind, text
                ));
            }
            _ => {
                out.push_str(&format!("  {state} {}{member} ({}) paper='{}'\n", r.dimension, r.kind, text));
            }
        }
        if let Some(reason) = &r.reason {
            out.push_str(&format!("    reason: {reason}\n"));
        }
    }
    out
}

pub fn run(_root: &Path, rest: &[&str]) -> Result<(), String> {
    if rest.is_empty() || rest.contains(&"-h") || rest.contains(&"--help") {
        print!("{USAGE}");
        return Ok(());
    }
    let arg = |name: &str| rest.iter().position(|a| *a == name).and_then(|i| rest.get(i + 1)).copied();
    let bundle_path = arg("--bundle").map(PathBuf::from);
    let design_path = arg("--design").map(PathBuf::from);
    let sheet_name = arg("--sheet").unwrap_or("Sheet 1");
    let json_stdout = rest.contains(&"--json");
    let json_out = arg("--json-out").map(PathBuf::from);
    let no_fail = rest.contains(&"--no-fail");

    if usize::from(bundle_path.is_some()) + usize::from(design_path.is_some()) != 1 {
        return Err(format!("specify exactly one of --bundle or --design\n\n{USAGE}"));
    }

    let bundle = if let Some(path) = bundle_path {
        let raw = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str::<RemeasureBundle>(&raw).map_err(|e| format!("{}: {e}", path.display()))?
    } else if let Some(path) = design_path {
        let cli = resolve_cli(arg("--cli"));
        gather_live(&cli, &path, sheet_name)?
    } else {
        return Err("missing input file".into());
    };

    let report = check_bundle(&bundle);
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
        return Err(format!("drawing-remeasure: {} of {} dimension check(s) failed", report.failure_count, report.checked_count));
    }
    Ok(())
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

fn gather_live(cli: &[String], design_path: &Path, sheet_name: &str) -> Result<RemeasureBundle, String> {
    let mut session = McpSession::spawn(cli)?;
    session.cmd("file.open", json!({ "path": design_path.display().to_string() }))?;

    let di = session.cmd("drawing.inspect", json!({}))?;
    let units = extract_units(&di);
    let scene = session.cmd("drawing.scene", json!({ "sheet": sheet_name }))?;

    let mut paper_texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(groups) = scene.get("scene").and_then(|s| s.get("groups")).and_then(Value::as_array) {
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
    }

    let mut drawn_flags: BTreeMap<String, bool> = BTreeMap::new();
    let mut dim_ids: Vec<String> = Vec::new();
    let mut view_ids: BTreeSet<String> = BTreeSet::new();
    if let Some(dims) = scene.get("dimensions").and_then(Value::as_array) {
        for d in dims {
            if let Some(id) = d.get("dimension").and_then(Value::as_str) {
                dim_ids.push(id.to_string());
                if let Some(drawn) = d.get("drawn").and_then(Value::as_bool) {
                    drawn_flags.insert(id.to_string(), drawn);
                }
            }
            if let Some(vid) = d.get("view").and_then(Value::as_str) {
                view_ids.insert(vid.to_string());
            }
        }
    }

    let mut views: BTreeMap<String, ViewBasis> = BTreeMap::new();
    for vid in &view_ids {
        let vi = session.cmd("drawing.view.inspect", json!({ "view": vid }))?;
        if let Some(dir) = vi.get("direction")
            && let Ok(basis) = serde_json::from_value::<ViewBasis>(dir.clone())
        {
            views.insert(vid.clone(), basis);
        }
    }

    let mut dimensions: Vec<InspectedDimension> = Vec::new();
    let mut body_names: BTreeSet<String> = BTreeSet::new();
    for did in &dim_ids {
        let inspected = session.cmd("drawing.dimension.inspect", json!({ "dimension": did }))?;
        collect_body_names(&inspected, &mut body_names);
        if let Ok(dim) = serde_json::from_value::<InspectedDimension>(inspected) {
            dimensions.push(dim);
        }
    }

    let mut bodies: BTreeMap<String, KernelBody> = BTreeMap::new();
    for body in &body_names {
        let faces_val = session.cmd("model.faces", json!({ "body": body }))?;
        let edges_val = session.cmd("model.edges", json!({ "body": body }))?;
        let faces: Vec<KernelFace> = faces_val.get("faces").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        let edges: Vec<KernelEdge> = edges_val.get("edges").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        bodies.insert(body.clone(), KernelBody { faces, edges });
    }

    session.close();
    Ok(RemeasureBundle { sheet: Some(sheet_name.to_string()), units, bodies, views, dimensions, paper_texts, drawn_flags })
}

fn extract_units(di: &Value) -> String {
    match di.get("units") {
        Some(Value::String(s)) if s != "follow_model" => s.clone(),
        Some(Value::Object(o)) => o.get("unit").and_then(Value::as_str).unwrap_or("mm").to_string(),
        _ => "mm".to_string(),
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

const CROCKFORD: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

fn group_object_id(val: Option<&Value>) -> Option<String> {
    match val? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => {
            let mut v = n.as_u64()?;
            if v == 0 {
                return Some("0".to_string());
            }
            let mut out = Vec::new();
            while v > 0 {
                out.push(CROCKFORD[(v % 32) as usize] as char);
                v /= 32;
            }
            out.reverse();
            Some(out.into_iter().collect())
        }
        _ => None,
    }
}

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
                "clientInfo": { "name": "xtask-drawing-remeasure", "version": "0" }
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
        let res = self.rpc("tools/call", json!({ "name": "call_command", "arguments": { "id": id, "params": params } }))?;
        let text = res
            .get("content")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(|c| c.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        if res.get("isError").and_then(Value::as_bool).unwrap_or(false) {
            return Err(format!("{id}: {}", if text.is_empty() { "command failed" } else { &text }));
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
            return Err(format!("{id}: {err}"));
        }
        Ok(reply)
    }

    fn close(mut self) {
        drop(self.stdin);
        let _ = self.child.wait();
    }
}
