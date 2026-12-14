//! SPIKE (code-backed designs, owner 12-14 "like build123d and FluidCAD but still SolidCraft"):
//! a design whose definition is a TypeScript source kept in the design itself, as plain text.
//!
//! - Storage: the design's properties hold `io.solidcraft.code` = `{lang, source, prov, baseline}`
//!   (plain JSON text, never base64). `source` is the code; `prov` maps every feature and
//!   parameter to the script call sites (line, column) that made it; `baseline` is what the
//!   model was when the code last ran (each parameter's expression, the features in order, a
//!   digest of each feature's record). The timeline is saved as always, so a design opens as
//!   fast as any other and opens identically; `set_design_code {revert: true}` runs the code again.
//! - Agents read the real source (`model_as_code` on a code-backed design) and change it with
//!   `set_design_code {edits | source}`: the design is cleared and the code runs again, rolled
//!   back with the line on any error.
//! - Edits made outside the code (the window's property fields and dimensions, the parameters
//!   table, `call_command`, `batch`) are written back into the code by `reconcile`: each changed
//!   parameter or feature input is followed from the call that made it, through helper
//!   arguments, out to the literal that holds it, and that literal's text is patched. A feature
//!   added outside is appended as a call. The patched code is then run again on the side and
//!   must rebuild exactly the model the window has; otherwise nothing is written and the design
//!   is reported as diverged, with what could not be written and the ways out (revert, detach,
//!   or a concrete code edit for "apply to every copy the loop makes").

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::codemap::{Index, Kind};
use super::runtime::{self, CallRec};
use crate::Backend;
use crate::tools::{CallContext, Undo, exec};

pub(crate) const KEY: &str = "io.solidcraft.code";

/// The code a design holds, if it is code-backed.
pub(crate) fn stored(b: &mut dyn Backend) -> Option<Value> {
    let m = exec(b, "document.metadata", json!({})).ok()?;
    m.get("metadata")?.get(KEY).filter(|v| v.get("source").and_then(Value::as_str).is_some()).cloned()
}

fn store(b: &mut dyn Backend, v: &Value) -> Result<(), String> {
    exec(b, "document.metadata.set", json!({"key": KEY, "value": v})).map(|_| ())
}

// ---------------------------------------------------------------- snapshots

/// A length expression as a comparable value: "7", "7 mm", "7.0mm" and 7 are the same.
fn norm_expr(e: &Value) -> Value {
    match e {
        Value::String(s) => {
            let t = s.trim();
            let t2 = t.strip_suffix("mm").map(str::trim_end).unwrap_or(t);
            match t2.parse::<f64>().ok().or_else(|| const_eval(t)) {
                Some(v) => json!(round(v)),
                None => Value::String(t.split_whitespace().collect::<Vec<_>>().join(" ")),
            }
        }
        Value::Number(n) => json!(round(n.as_f64().unwrap_or(0.0))),
        other => other.clone(),
    }
}

/// A constant length expression's value in mm (`(8 mm) / 2`, `2 * 3.5`): numbers, `mm`, + - * /
/// and brackets only; anything else (a parameter's name, another unit) is not constant here.
fn const_eval(s: &str) -> Option<f64> {
    struct P<'a> {
        b: &'a [u8],
        i: usize,
    }
    impl P<'_> {
        fn ws(&mut self) {
            while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
        }
        fn expr(&mut self) -> Option<f64> {
            let mut v = self.term()?;
            loop {
                self.ws();
                match self.b.get(self.i) {
                    Some(b'+') => {
                        self.i += 1;
                        v += self.term()?;
                    }
                    Some(b'-') => {
                        self.i += 1;
                        v -= self.term()?;
                    }
                    _ => return Some(v),
                }
            }
        }
        fn term(&mut self) -> Option<f64> {
            let mut v = self.atom()?;
            loop {
                self.ws();
                match self.b.get(self.i) {
                    Some(b'*') => {
                        self.i += 1;
                        v *= self.atom()?;
                    }
                    Some(b'/') => {
                        self.i += 1;
                        let d = self.atom()?;
                        if d == 0.0 {
                            return None;
                        }
                        v /= d;
                    }
                    _ => return Some(v),
                }
            }
        }
        fn atom(&mut self) -> Option<f64> {
            self.ws();
            match self.b.get(self.i)? {
                b'(' => {
                    self.i += 1;
                    let v = self.expr()?;
                    self.ws();
                    (self.b.get(self.i) == Some(&b')')).then(|| self.i += 1)?;
                    self.unit();
                    Some(v)
                }
                b'-' => {
                    self.i += 1;
                    Some(-self.atom()?)
                }
                _ => {
                    let st = self.i;
                    while self.i < self.b.len() && (self.b[self.i].is_ascii_digit() || self.b[self.i] == b'.') {
                        self.i += 1;
                    }
                    let v = std::str::from_utf8(&self.b[st..self.i]).ok()?.parse::<f64>().ok()?;
                    self.unit();
                    Some(v)
                }
            }
        }
        fn unit(&mut self) {
            self.ws();
            if self.b[self.i..].starts_with(b"mm") && !self.b.get(self.i + 2).is_some_and(|c| c.is_ascii_alphanumeric()) {
                self.i += 2;
            }
        }
    }
    let mut p = P { b: s.as_bytes(), i: 0 };
    let v = p.expr()?;
    p.ws();
    (p.i == p.b.len()).then_some(v)
}

fn round(v: f64) -> f64 {
    (v * 1e5).round() / 1e5
}

/// A feature record with what differs between two builds of the same code taken out: ids, model
/// parameter names, references by id (as names), float noise, and "7" vs "7 mm".
fn norm_record(v: &Value, names: &BTreeMap<u64, String>, key: &str) -> Value {
    match v {
        Value::Object(o) => {
            let mut out = Map::new();
            let has_at = o.contains_key("at");
            for (k, x) in o {
                if k == "position" && has_at {
                    continue; // evaluated from `at`
                }
                // Ids and what is named after them (persistent face and edge names carry the
                // making feature's id, which a rerun of the code changes).
                // Ids differ between builds; persistent names don't any more (a rerun keeps each
                // call site's feature id), so picks compare by name, not by the point clicked.
                if matches!(k.as_str(), "id" | "param_names" | "counters" | "edge_refs") {
                    continue;
                }
                let named = |n: &str| o.get(n).and_then(Value::as_array).is_some_and(|a| !a.is_empty());
                if (k == "edges" && named("edge_names")) || (k == "faces" && named("face_names")) {
                    continue;
                }
                if matches!(k.as_str(), "edge_names" | "face_names")
                    && let Value::Array(a) = x
                {
                    let mut v: Vec<String> = a.iter().map(|n| n.as_str().map_or_else(|| n.to_string(), String::from)).collect();
                    v.sort();
                    out.insert(k.clone(), json!(v));
                    continue;
                }
                let x = match (k.as_str(), x) {
                    ("sketch", Value::Number(n)) => n.as_u64().and_then(|i| names.get(&i)).map_or(x.clone(), |s| json!(s)),
                    ("features", Value::Array(a)) => {
                        json!(a.iter().map(|i| i.as_u64().and_then(|i| names.get(&i)).map_or(i.clone(), |s| json!(s))).collect::<Vec<_>>())
                    }
                    _ => norm_record(x, names, k),
                };
                out.insert(k.clone(), x);
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| norm_record(x, names, key)).collect()),
        Value::Number(n) => json!(round(n.as_f64().unwrap_or(0.0))),
        Value::String(_) => norm_expr(v),
        other => other.clone(),
    }
}

/// A versioned, stable digest (FNV-1a 64 of the normalized record's JSON text).
fn digest(v: &Value) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in v.to_string().bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("v2:{h:016x}")
}

/// What the model is now: parameters, features in order, normalized records, volume.
pub(crate) fn snapshot(b: &mut dyn Backend) -> Result<Value, String> {
    let pl = exec(b, "parameters.list", json!({}))?;
    let mut params = Map::new();
    for p in pl["parameters"].as_array().into_iter().flatten() {
        let Some(name) = p["name"].as_str() else { continue };
        params.insert(
            name.into(),
            json!({"expression": p["expression"], "source": p["source"], "feature": p.get("feature"), "input": p.get("input"), "unit": p["unit"]}),
        );
    }
    let ex = exec(b, "timeline.export_script", json!({}))?;
    let mut recs: Vec<Value> = Vec::new();
    for c in ex["script"]["commands"].as_array().into_iter().flatten() {
        if c["command"] == "timeline.add" {
            recs.push(c["params"]["feature"].clone());
        }
    }
    let names: BTreeMap<u64, String> = recs.iter().filter_map(|f| Some((f["id"].as_u64()?, f["name"].as_str()?.to_string()))).collect();
    let mut features = Vec::new();
    let mut records = Map::new();
    for f in &recs {
        let name = f["name"].as_str().unwrap_or("").to_string();
        let n = norm_record(f, &names, "");
        features.push(json!({"name": name, "type": f["type"], "suppressed": f["suppressed"], "id": f["id"]}));
        records.insert(name, n);
    }
    let tl = exec(b, "document.inspect", json!({"timeline": "summary"}))?;
    let failing: Vec<Value> = tl["timeline"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| x.get("error").is_some_and(|e| !e.is_null()))
        .map(|x| json!({"name": x["name"], "error": x["error"]}))
        .collect();
    let m = exec(b, "inspect.measure", json!({}))?;
    Ok(json!({"params": params, "features": features, "records": records, "failing": failing,
              "volume": m["total"]["volume_mm3"], "bodies": m["bodies"].as_array().map_or(0, Vec::len)}))
}

/// What a code-backed design keeps of a snapshot.
fn baseline_of(s: &Value) -> Value {
    let digests: Map<String, Value> = s["records"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), json!(digest(v)))).collect();
    json!({"params": s["params"], "features": s["features"], "digests": digests})
}

/// How two snapshots differ, in words; empty when they are the same model.
fn differences(a: &Value, b: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let names = |s: &Value| s["features"].as_array().into_iter().flatten().map(|f| f["name"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
    let (na, nb) = (names(a), names(b));
    if na != nb {
        out.push(format!("features {na:?} in the window, {nb:?} from the code"));
    }
    for n in na.iter().filter(|n| nb.contains(n)) {
        if a["records"][n] != b["records"][n] {
            out.push(format!("feature {n} differs: window {} / code {}", short(&a["records"][n]), short(&b["records"][n])));
        }
    }
    let pa = a["params"].as_object().cloned().unwrap_or_default();
    let pb = b["params"].as_object().cloned().unwrap_or_default();
    for (k, v) in &pa {
        match pb.get(k) {
            None => out.push(format!("parameter {k} is missing from the code's model")),
            Some(w) if norm_expr(&v["expression"]) != norm_expr(&w["expression"]) => {
                out.push(format!("parameter {k}: window {} / code {}", v["expression"], w["expression"]))
            }
            _ => {}
        }
    }
    for k in pb.keys().filter(|k| !pa.contains_key(*k)) {
        out.push(format!("parameter {k} only in the code's model"));
    }
    let (va, vb) = (a["volume"].as_f64().unwrap_or(0.0), b["volume"].as_f64().unwrap_or(0.0));
    if (va - vb).abs() > 1e-6 * va.abs().max(1.0) || a["bodies"] != b["bodies"] {
        out.push(format!("volume {va} / {vb} mm3, bodies {} / {}", a["bodies"], b["bodies"]));
    }
    out
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.len() > 300 { format!("{}…", &s[..300]) } else { s }
}

// ---------------------------------------------------------------- running the code

/// Clear the design: every feature and user parameter (the design's properties stay).
fn wipe(b: &mut dyn Backend) -> Result<(), String> {
    let tl = exec(b, "document.inspect", json!({"timeline": "summary"}))?;
    let ids: Vec<Value> = tl["timeline"].as_array().into_iter().flatten().filter_map(|f| f.get("id").cloned()).collect();
    if !ids.is_empty() {
        exec(b, "timeline.delete", json!({"features": ids}))?;
    }
    let pl = exec(b, "parameters.list", json!({}))?;
    let users: Vec<String> = pl["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["source"] == "user")
        .filter_map(|p| p["name"].as_str().map(String::from))
        .collect();
    // A parameter another one uses can't go first, whatever order they were made in (an edit
    // outside the code may have made an earlier one use a later one): retry until none is left.
    let mut left: Vec<String> = users.into_iter().rev().collect();
    while !left.is_empty() {
        let mut next = Vec::new();
        let mut last = String::new();
        for n in &left {
            if let Err(e) = exec(b, "parameters.delete", json!({"name": n})) {
                last = e;
                next.push(n.clone());
            }
        }
        if next.len() == left.len() {
            return Err(last);
        }
        left = next;
    }
    Ok(())
}

/// Call sites per feature and per parameter, from the commands a run made.
fn provenance(calls: &[CallRec]) -> Value {
    let fr = |c: &CallRec| json!(c.sites);
    let mut features = Map::new();
    let mut params = Map::new();
    let mut ids = Map::new();
    for c in calls {
        if let Some((k, id)) = &c.made {
            ids.insert(k.clone(), json!(id));
            if let Some(n) = c.result["name"].as_str() {
                ids.insert(format!("name:{n}"), json!(id));
            }
        }
        if c.sites.is_empty() {
            continue;
        }
        match c.id.as_str() {
            "parameters.add" => {
                if let Some(n) = c.params["name"].as_str() {
                    params.entry(n.to_string()).or_insert_with(|| fr(c));
                }
            }
            "sketch.dimension" => {
                if let Some(n) = c.result["param"].as_str() {
                    params.entry(n.to_string()).or_insert_with(|| fr(c));
                }
            }
            "timeline.add" => {
                if let Some(n) = c.params["feature"]["name"].as_str() {
                    features.entry(n.to_string()).or_insert_with(|| fr(c));
                }
                for p in c.params["params"].as_array().into_iter().flatten() {
                    if let Some(n) = p["name"].as_str() {
                        params.entry(n.to_string()).or_insert_with(|| fr(c));
                    }
                }
            }
            _ => {
                if let (Some(_), Some(n)) = (c.result.get("feature").or(c.result.get("sketch")), c.result["name"].as_str()) {
                    features.entry(n.to_string()).or_insert_with(|| fr(c));
                }
            }
        }
    }
    json!({"features": features, "params": params, "ids": ids})
}

/// The feature ids a stored code's last run gave each site key: its rerun's plan.
/// A feature is matched by its site key first, then by its name (`name:X`), so restructuring
/// the code (a loop rewritten, a block moved into a helper) keeps the ids of features whose
/// names stay; the keys of earlier runs are kept too, so moving a line back gets its ids back.
fn plan_of(st: Option<&Value>) -> BTreeMap<String, u64> {
    st.and_then(|s| s["prov"]["ids"].as_object()).map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_u64()?))).collect()).unwrap_or_default()
}

/// A run's site keys and names, with the earlier runs' keys whose ids nothing took this time.
fn merged_ids(mut prov: Value, earlier: &BTreeMap<String, u64>) -> Value {
    let Some(ids) = prov["ids"].as_object_mut() else { return prov };
    let taken: BTreeSet<u64> = ids.values().filter_map(Value::as_u64).collect();
    for (k, v) in earlier {
        if !ids.contains_key(k) && !taken.contains(v) && !k.starts_with("name:") {
            ids.insert(k.clone(), json!(v));
        }
    }
    prov
}

struct Ran {
    snap: Value,
    prov: Value,
    value: Value,
    output: String,
}

/// Clear the design and run `source`. `keep`: the result stays (and the code is stored);
/// else the design is put back as it was. Any error, or a feature left failing, rolls back.
fn run_code(b: &mut dyn Backend, ctx: &CallContext, source: &str, keep: bool, plan: BTreeMap<String, u64>) -> Result<Ran, Value> {
    let earlier = plan.clone();
    let start = Undo::begin(b);
    if let Err(e) = wipe(b) {
        start.rollback(b, 0);
        return Err(json!({"name": "Internal", "message": format!("could not clear the design to run its code: {e}")}));
    }
    let src = source.to_owned();
    let (result, ran) = super::on_worker(b, ctx, false, move |run, stop| runtime::run_planned(&src, run, stop, plan));
    let fail = |b: &mut dyn Backend, start: Undo, mut e: Value| {
        start.rollback(b, ran.len());
        if let Some(l) = e.get("line").and_then(Value::as_u64)
            && let Some(text) = source.lines().nth(l.saturating_sub(1) as usize)
        {
            e["source_line"] = json!(text.trim_end());
        }
        if let Some(o) = e.as_object_mut() {
            o.remove("stack");
        }
        e
    };
    let out = match result {
        Ok(o) => o,
        Err(e) => return Err(fail(b, start, e)),
    };
    let snap = match snapshot(b) {
        Ok(s) => s,
        Err(e) => return Err(fail(b, start, json!({"name": "Internal", "message": e}))),
    };
    if snap["failing"].as_array().is_some_and(|f| !f.is_empty()) {
        let e = json!({"name": "FeatureFailed", "message": "the code left features failing", "failing": snap["failing"]});
        return Err(fail(b, start, e));
    }
    let prov = merged_ids(provenance(&out.calls), &earlier);
    if keep {
        if let Err(e) = store(b, &json!({"lang": "ts", "source": source, "prov": prov, "baseline": baseline_of(&snap)})) {
            return Err(fail(b, start, json!({"name": "Internal", "message": e})));
        }
        start.finish(b);
    } else {
        start.rollback(b, ran.len());
    }
    Ok(Ran { snap, prov, value: out.value, output: out.output })
}

// ---------------------------------------------------------------- write-back

/// One value changed outside the code.
#[derive(Clone, Debug)]
struct Edit {
    param: String,
    old: Value,
    new: String,
    source: String,
    feature: Option<String>,
    input: Option<String>,
    unit: String,
}

/// The calls of the code (indices, innermost first) a value was made through.
fn frames_of(v: &Value) -> Vec<usize> {
    v.as_array().into_iter().flatten().filter_map(|f| f.as_u64().map(|i| i as usize)).collect()
}

/// The call sites that made a parameter's value: its own call, or its feature's.
fn param_frames(prov: &Value, name: &str, p: &Value) -> Vec<usize> {
    let own = frames_of(&prov["params"][name]);
    if !own.is_empty() {
        return own;
    }
    p["feature"].as_str().map(|f| frames_of(&prov["features"][f])).unwrap_or_default()
}

/// What the value is for: two values with the same role and the same call sites are copies.
fn role(p: &Value) -> String {
    match p["source"].as_str() {
        Some("user") => "user".into(),
        Some("feature") => format!("in:{}", p["input"].as_str().unwrap_or("")),
        _ => "dim".into(),
    }
}

fn label_norm(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase()
}

fn num_of(e: &Value) -> Option<f64> {
    match norm_expr(e) {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// Where a value lives in the source.
#[derive(Clone, Debug)]
enum Site {
    /// A number or string literal at a span.
    Literal { span: (u32, u32), depth: usize, num: bool },
    /// A name bound to a user parameter (`const span = param(...)`): replaced by the new value.
    ParamRef { span: (u32, u32), depth: usize },
    /// The ` = expr` tail of a `sketch()` constraint string.
    Tail { span: (u32, u32), depth: usize },
}

impl Site {
    fn depth(&self) -> usize {
        match self {
            Site::Literal { depth, .. } | Site::ParamRef { depth, .. } | Site::Tail { depth, .. } => *depth,
        }
    }
    fn span(&self) -> (u32, u32) {
        match self {
            Site::Literal { span, .. } | Site::ParamRef { span, .. } | Site::Tail { span, .. } => *span,
        }
    }
}

fn text<'s>(src: &'s str, s: (u32, u32)) -> &'s str {
    src.get(s.0 as usize..s.1 as usize).unwrap_or("")
}

/// Follow a changed value from the call that made it out to the literal that holds it.
fn resolve(ix: &Index, src: &str, frames: &[usize], e: &Edit) -> Result<(Site, Inverse), String> {
    let call = *frames.first().ok_or("no call site was recorded for it")?;
    if call >= ix.calls.len() {
        return Err("the recorded call is not in the code".into());
    }
    let l = ix.line_of(ix.calls[call].span.0);
    let cand = ix.nodes_in(call);
    let call_text = text(src, ix.calls[call].span);
    let want_label = e.input.as_deref().map(label_norm).unwrap_or_default();
    let old_s = e.old.as_str().unwrap_or("").trim().to_string();
    let old_n = num_of(&e.old);
    let matches_value = |k: &Kind| match k {
        Kind::Num(v) => old_n.is_some_and(|o| (o - v).abs() < 1e-9),
        Kind::Str(s) => norm_expr(&json!(s)) == norm_expr(&e.old),
        Kind::Ident(n) => *n == old_s,
        _ => false,
    };
    let by_key: Vec<usize> = if want_label.is_empty() {
        vec![]
    } else {
        cand.iter().copied().filter(|&i| ix.nodes[i].key.as_deref().map(label_norm).as_deref() == Some(want_label.as_str())).collect()
    };
    let by_val: Vec<usize> = cand.iter().copied().filter(|&i| matches_value(&ix.nodes[i].kind)).collect();
    // A sketch() constraint "type ... = expr": its expression tail.
    let tails: Vec<(usize, (u32, u32))> = cand
        .iter()
        .copied()
        .filter_map(|i| {
            let Kind::Str(s) = &ix.nodes[i].kind else { return None };
            let at = s.find(" = ")?;
            let tail = s[at + 3..].split(" @").next()?.trim();
            (norm_expr(&json!(tail)) == norm_expr(&e.old)).then_some(())?;
            // The tail's span in the source: inside the literal's quotes.
            let lit = text(src, ix.nodes[i].span);
            let lat = lit.find(" = ")? + 3;
            let start = ix.nodes[i].span.0 + lat as u32;
            Some((i, (start, start + tail.len() as u32)))
        })
        .collect();
    // A stored field made from another argument (per-command inverse): `cylinder({diameter})`
    // keeps `radius: "(7 mm) / 2"`.
    let by_inverse = |from: &str| -> Vec<usize> { cand.iter().copied().filter(|&i| ix.nodes[i].key.as_deref() == Some(from)).collect() };
    if by_key.is_empty() {
        for (stored, arg, inv) in [("radius", "diameter", Inverse::Double), ("diameter", "radius", Inverse::Half)] {
            if want_label == stored
                && let [one] = by_inverse(arg)[..]
            {
                return follow(ix, src, frames, one, 0, e).map(|s| (s, inv));
            }
        }
    }
    let chosen = if by_key.len() == 1 {
        by_key[0]
    } else if let [one] = by_key.iter().copied().filter(|i| by_val.contains(i)).collect::<Vec<_>>()[..] {
        one
    } else if by_val.len() == 1 {
        by_val[0]
    } else if tails.len() == 1 {
        return Ok((Site::Tail { span: tails[0].1, depth: 0 }, Inverse::Same));
    } else {
        return Err(format!(
            "can't tell which argument of `{}` (line {l}) holds {} = {}",
            call_text.lines().next().unwrap_or(""),
            e.input.as_deref().unwrap_or(&e.param),
            e.old
        ));
    };
    follow(ix, src, frames, chosen, 0, e).map(|s| (s, Inverse::Same))
}

/// How the argument written relates to the stored field.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Inverse {
    Same,
    /// The argument is twice the field (a diameter for a stored radius).
    Double,
    /// The argument is half the field.
    Half,
}

impl Inverse {
    fn apply(self, new: &str, unit: &str) -> String {
        let t = new.trim();
        let t2 = if unit == "mm" { t.strip_suffix("mm").map(str::trim_end).unwrap_or(t) } else { t };
        let num = t2.parse::<f64>().ok();
        match (self, num) {
            (Inverse::Same, _) => new.to_string(),
            (Inverse::Double, Some(v)) => format!("{}", v * 2.0),
            (Inverse::Half, Some(v)) => format!("{}", v / 2.0),
            (Inverse::Double, None) => format!("2 * ({t})"),
            (Inverse::Half, None) => format!("({t}) / 2"),
        }
    }
}

fn follow(ix: &Index, src: &str, frames: &[usize], mut node: usize, mut k: usize, e: &Edit) -> Result<Site, String> {
    for _ in 0..32 {
        let n = ix.nodes[node].clone();
        let line = ix.line_of(n.span.0);
        match &n.kind {
            Kind::Num(_) => return Ok(Site::Literal { span: n.span, depth: k, num: true }),
            Kind::Str(_) => return Ok(Site::Literal { span: n.span, depth: k, num: false }),
            Kind::Ident(name) | Kind::Member(name, _) => {
                let prop = if let Kind::Member(_, p) = &n.kind { Some(p.clone()) } else { None };
                let pos = n.span.0;
                // A parameter of the function the value is used in: the caller's argument.
                if let Some(f) = ix.func_at(pos) {
                    let hit = f.params.iter().enumerate().find_map(|(i, p)| {
                        if p.name.as_deref() == Some(name.as_str()) {
                            Some((i, prop.clone(), p.default))
                        } else {
                            p.props.iter().find(|(_, local)| local == name).map(|(key, _)| (i, Some(key.clone()), None))
                        }
                    });
                    if let Some((i, key, default)) = hit {
                        let call =
                            *frames.get(k + 1).ok_or_else(|| format!("`{name}` (line {line}) is an argument, but its caller wasn't recorded"))?;
                        if call >= ix.calls.len() {
                            return Err("the recorded caller is not in the code".into());
                        }
                        let cl = ix.line_of(ix.calls[call].span.0);
                        let Some(arg) = ix.calls[call].args.get(i).copied() else {
                            if let Some(d) = default {
                                node = ix.node_at(d).ok_or("the default value is not a literal")?;
                                continue;
                            }
                            return Err(format!("the call at line {cl} leaves `{name}` out"));
                        };
                        let arg_node = ix.node_at(arg).ok_or_else(|| format!("argument {} at line {cl} is not a value I can follow", i + 1))?;
                        node = match key {
                            None => arg_node,
                            Some(key) => ix
                                .nodes
                                .iter()
                                .position(|m| m.key.as_deref() == Some(key.as_str()) && m.span.0 >= arg.0 && m.span.1 <= arg.1)
                                .ok_or_else(|| format!("the call at line {cl} gives no `{key}`"))?,
                        };
                        k += 1;
                        continue;
                    }
                }
                if prop.is_some() {
                    return Err(format!("`{}` (line {line}) is not an argument I can follow", text(src, n.span)));
                }
                let d = ix.decl_of(name, pos).ok_or_else(|| format!("`{name}` (line {line}) is not declared in the code"))?;
                let init = d.init.ok_or_else(|| format!("`{name}` has no value where it is declared"))?;
                let init_text = text(src, init);
                if init_text.trim_start().starts_with("param(") {
                    return Ok(Site::ParamRef { span: n.span, depth: k });
                }
                let uses = ix.refs.get(name).copied().unwrap_or(0);
                if uses > 1 {
                    return Err(format!(
                        "it comes from `const {name} = {init_text}` (line {}), which {uses} places use: changing it changes all of them",
                        ix.line_of(d.span.0)
                    ));
                }
                node = ix.node_at(init).ok_or_else(|| format!("`{name}` = `{init_text}` is computed"))?;
            }
            Kind::Other => {
                return Err(format!(
                    "{} comes from `{}` (line {line}), computed in the code: the window's value can't be written into it",
                    e.input.as_deref().unwrap_or(&e.param),
                    text(src, n.span)
                ));
            }
        }
    }
    Err("the value goes through too many calls".into())
}

/// The new value's text at a site.
fn render(site: &Site, new: &str, unit: &str) -> String {
    let t = new.trim();
    let plain = {
        let t2 = if unit == "mm" { t.strip_suffix("mm").map(str::trim_end).unwrap_or(t) } else { t };
        t2.parse::<f64>().ok().map(|v| if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") })
    };
    match site {
        Site::Tail { .. } => t.replace('"', "\\\""),
        Site::Literal { num: true, .. } | Site::ParamRef { .. } => plain.unwrap_or_else(|| json!(t).to_string()),
        Site::Literal { num: false, .. } => json!(t).to_string(),
    }
}

/// Bring the code up to date with the model: write back what changed outside it.
/// `{status: "none"}` for a design without code; `in_sync`; `synced` with the changes written;
/// or `diverged` with `problems` and `options`.
pub(crate) fn reconcile(b: &mut dyn Backend, ctx: &CallContext) -> Value {
    let Some(st) = stored(b) else { return json!({"status": "none"}) };
    let source = st["source"].as_str().unwrap_or("").to_string();
    let base = &st["baseline"];
    let prov = &st["prov"];
    let cur = match snapshot(b) {
        Ok(s) => s,
        Err(e) => return json!({"status": "error", "message": e}),
    };
    let mut problems: Vec<String> = Vec::new();
    let mut options: Vec<Value> = Vec::new();
    let names = |s: &Value| s["features"].as_array().into_iter().flatten().map(|f| f["name"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
    let (bn, cn) = (names(base), names(&cur));
    let added: Vec<String> = cn.iter().filter(|n| !bn.contains(n)).cloned().collect();
    for n in bn.iter().filter(|n| !cn.contains(n)) {
        problems.push(format!("feature {n} was deleted or renamed outside the code"));
    }
    let kept_c: Vec<&String> = cn.iter().filter(|n| bn.contains(n)).collect();
    let kept_b: Vec<&String> = bn.iter().filter(|n| cn.contains(n)).collect();
    if kept_c != kept_b {
        problems.push("features were reordered outside the code".into());
    }
    if let Some(at) = cn.iter().position(|n| added.contains(n))
        && cn[at..].iter().any(|n| !added.contains(n))
    {
        problems.push(format!(
            "feature {} was inserted before the end of the timeline: only features added at the end can be appended to the code",
            cn[at]
        ));
    }
    for f in cur["features"].as_array().into_iter().flatten() {
        let n = f["name"].as_str().unwrap_or("");
        if let Some(bf) = base["features"].as_array().into_iter().flatten().find(|x| x["name"] == n)
            && bf["suppressed"] != f["suppressed"]
        {
            problems.push(format!("feature {n} was {} outside the code", if f["suppressed"] == true { "suppressed" } else { "unsuppressed" }));
        }
    }
    // Parameters and feature inputs.
    let bp = base["params"].as_object().cloned().unwrap_or_default();
    let cp = cur["params"].as_object().cloned().unwrap_or_default();
    let mut edits: Vec<Edit> = Vec::new();
    let mut new_params: Vec<(String, String)> = Vec::new();
    for (name, p) in &cp {
        match bp.get(name) {
            Some(q) if norm_expr(&q["expression"]) != norm_expr(&p["expression"]) => edits.push(Edit {
                param: name.clone(),
                old: q["expression"].clone(),
                new: p["expression"].as_str().unwrap_or("").to_string(),
                source: p["source"].as_str().unwrap_or("").to_string(),
                feature: p["feature"].as_str().map(String::from),
                input: p["input"].as_str().map(String::from),
                unit: p["unit"].as_str().unwrap_or("mm").to_string(),
            }),
            Some(_) => {}
            None if p["source"] == "user" => new_params.push((name.clone(), p["expression"].as_str().unwrap_or("").to_string())),
            None if p["feature"].as_str().is_some_and(|f| added.iter().any(|a| a == f)) => {}
            None => {
                // A model parameter of a feature added outside (sketch dimensions carry no feature name).
                if !added.is_empty() && p["source"] == "sketch" {
                    continue;
                }
                problems.push(format!("parameter {name} was added outside the code"));
            }
        }
    }
    for name in bp.keys().filter(|k| !cp.contains_key(*k)) {
        if bp[name]["feature"].as_str().is_some_and(|f| !cn.iter().any(|n| n == f)) {
            continue; // its feature's deletion is already reported
        }
        problems.push(format!("parameter {name} was deleted outside the code"));
    }
    // Feature changes that are not parameters or dimensions (a typed position, a pick, an
    // option): the code can't say them yet. Sketches are left out (a solve moves their points
    // when a parameter changes); the side run still compares them.
    let changed_by_param: BTreeSet<String> = edits.iter().filter_map(|e| e.feature.clone()).collect();
    for f in cur["features"].as_array().into_iter().flatten() {
        let n = f["name"].as_str().unwrap_or("");
        if f["type"] == "sketch" || changed_by_param.contains(n) {
            continue;
        }
        if let Some(d) = base["digests"].get(n)
            && *d != json!(digest(&cur["records"][n]))
        {
            problems.push(format!(
                "feature {n} was changed outside the code in a way that is not a parameter or dimension (a typed position, a pick or an option)"
            ));
        }
    }
    if edits.is_empty() && new_params.is_empty() && added.is_empty() && problems.is_empty() {
        return json!({"status": "in_sync"});
    }
    // Write each changed value back to its literal.
    let ix = match Index::build(&source) {
        Ok(ix) => ix,
        Err(e) => return json!({"status": "error", "message": format!("the stored code does not parse: {e}")}),
    };
    let changed: BTreeMap<String, String> = edits.iter().map(|e| (e.param.clone(), e.new.clone())).collect();
    let mut patches: BTreeMap<(u32, u32), (String, String)> = BTreeMap::new();
    let mut written: Vec<Value> = Vec::new();
    for e in &edits {
        let frames = param_frames(prov, &e.param, &cp[&e.param]);
        let what = match (&e.feature, &e.input) {
            (Some(f), Some(i)) => format!("{f} {i}"),
            _ => e.param.clone(),
        };
        let (site, inv) = match resolve(&ix, &source, &frames, e) {
            Ok(s) => s,
            Err(why) => {
                problems.push(format!("{what} {} -> {}: {why}", e.old, e.new));
                continue;
            }
        };
        // Copies: values of the same role made through the same call sites up to the site.
        let k = site.depth();
        let mine: Vec<usize> = frames.iter().take(k + 1).copied().collect();
        let r = role(&cp[&e.param]);
        let copies: Vec<String> = cp
            .iter()
            .filter(|(n, p)| {
                role(p) == r && {
                    let f = param_frames(prov, n, p);
                    f.len() > k && f.iter().take(k + 1).copied().collect::<Vec<_>>() == mine
                }
            })
            .map(|(n, _)| n.clone())
            .collect();
        let new_text = render(&site, &inv.apply(&e.new, &e.unit), &e.unit);
        let same_everywhere = copies.iter().all(|n| changed.get(n).is_some_and(|v| norm_expr(&json!(v)) == norm_expr(&json!(e.new))));
        if copies.len() > 1 && !same_everywhere {
            let line = ix.line_of(site.span().0);
            let who: Vec<String> = copies.iter().map(|n| cp[n]["feature"].as_str().map_or(n.clone(), |f| format!("{f} ({n})"))).collect();
            problems.push(format!(
                "{what} {} -> {}: the code makes {} copies of this value from one place (line {line}: `{}`), and only some changed",
                e.old,
                e.new,
                copies.len(),
                text(&source, site.span())
            ));
            apply_to_all_options(b, ctx, &ix, &source, &site, &e.old, &new_text, &who, plan_of(Some(&st)), &mut options);
            continue;
        }
        if let Some((prev, _)) = patches.get(&site.span())
            && *prev != new_text
        {
            problems.push(format!("{what}: two different values for the same place in the code (line {})", ix.line_of(site.span().0)));
            continue;
        }
        if !patches.contains_key(&site.span()) {
            written.push(json!({"line": ix.line_of(site.span().0), "was": text(&source, site.span()), "now": new_text, "for": what}));
        }
        patches.insert(site.span(), (new_text, what));
    }
    if !problems.is_empty() {
        return diverged(problems, options);
    }
    // Apply: patches back to front, then new parameters at the top, new features at the end.
    let mut code = source.clone();
    for ((s, e), (t, _)) in patches.iter().rev() {
        code.replace_range(*s as usize..*e as usize, t);
    }
    if !new_params.is_empty() {
        let at = leading_comments_end(&code);
        let lines: String = new_params.iter().map(|(n, x)| format!("param({}, {}); // added outside the code\n", json!(n), json!(x))).collect();
        code.insert_str(at, &lines);
        for (n, x) in &new_params {
            written.push(json!({"added": format!("param({n}, {x})")}));
        }
    }
    for n in &added {
        let q = format!("featureCode({})", json!(n));
        // Reading a pick back as a selector rolls the marker: the design goes back exactly.
        let u = Undo::begin(b);
        let (r, ran) = super::on_worker(b, ctx, true, move |run, stop| runtime::run(&q, run, stop));
        if ran.iter().any(|c| c.starts_with("timeline.roll")) {
            u.rollback(b, ran.len());
        } else {
            u.finish(b);
        }
        match r {
            Ok(o) => {
                let line = o.value.as_str().unwrap_or("").to_string();
                if !code.ends_with('\n') {
                    code.push('\n');
                }
                code.push_str(&format!("{line} // added outside the code\n"));
                written.push(json!({"added": line}));
            }
            Err(e) => {
                return diverged(vec![format!("feature {n} was added outside the code and could not be written as code: {}", e["message"])], options);
            }
        }
    }
    // The patched code must rebuild exactly the model the window has.
    let plan = plan_of(Some(&st));
    let ran = match run_code(b, ctx, &code, false, plan.clone()) {
        Ok(r) => r,
        Err(e) => {
            return diverged(vec![format!("the code with the window's changes written in fails: {} (line {})", e["message"], e["line"])], options);
        }
    };
    let diffs = differences(&cur, &ran.snap);
    if diffs.is_empty() {
        // The code rebuilds exactly the window's model: keep the model (and its feature ids).
        if let Err(e) = store(b, &json!({"lang": "ts", "source": code, "prov": window_ids(ran.prov, &ran.snap, &cur), "baseline": baseline_of(&cur)}))
        {
            return json!({"status": "error", "message": e});
        }
        return json!({"status": "synced", "written": written});
    }
    // The code makes more of the change than the window did (it reads a parameter's value to
    // place things, or a loop uses it): the code is the design, so its model is the design's,
    // as long as every value changed outside is in it and features added outside came out the same.
    let same_names = names(&cur) == names(&ran.snap);
    let added_same = added.iter().all(|n| cur["records"][n] == ran.snap["records"][n]);
    let lost: Vec<String> = edits
        .iter()
        .filter(|e| norm_expr(&ran.snap["params"][&e.param]["expression"]) != norm_expr(&json!(e.new)))
        .map(|e| format!("{} = {} did not come through the code (it has {})", e.param, e.new, ran.snap["params"][&e.param]["expression"]))
        .collect();
    if !same_names || !added_same || !lost.is_empty() {
        let mut p = vec!["the code with the window's changes written in does not rebuild the window's model".to_string()];
        p.extend(lost);
        p.extend(diffs);
        return diverged(p, options);
    }
    match run_code(b, ctx, &code, true, plan) {
        Ok(_) => json!({"status": "synced", "written": written,
                        "also_changed": diffs, "note": "the code computes more from the changed values than the window moved: the model is now what the code builds"}),
        Err(e) => diverged(vec![format!("the code with the window's changes written in fails: {} (line {})", e["message"], e["line"])], options),
    }
}

/// The side run's ids, made the window's: the window's model is kept, so each site key maps to
/// the id the window's feature of the same name has (a feature added outside keeps its id).
fn window_ids(mut prov: Value, side: &Value, cur: &Value) -> Value {
    let name_of: BTreeMap<u64, String> =
        side["features"].as_array().into_iter().flatten().filter_map(|f| Some((f["id"].as_u64()?, f["name"].as_str()?.to_string()))).collect();
    let id_of: BTreeMap<String, u64> =
        cur["features"].as_array().into_iter().flatten().filter_map(|f| Some((f["name"].as_str()?.to_string(), f["id"].as_u64()?))).collect();
    if let Some(ids) = prov["ids"].as_object_mut() {
        for v in ids.values_mut() {
            if let Some(w) = v.as_u64().and_then(|i| name_of.get(&i)).and_then(|n| id_of.get(n)) {
                *v = json!(w);
            }
        }
    }
    prov
}

/// Other places in the same function as `site` (or at the top level) that hold the same number
/// as `old`: a numeric literal, or a number inside an expression string (`"wall + 8 mm"`). They
/// may mean the same thing (a post's height and where its hole starts).
fn coupled(ix: &Index, src: &str, site: &Site, old: f64) -> Vec<(u32, u32)> {
    let at = site.span().0;
    let scope = ix.func_at(at).map(|f| f.span);
    let same_scope = |p: u32| match (scope, ix.func_at(p).map(|f| f.span)) {
        (Some(a), Some(b)) => a == b,
        (None, None) => true,
        _ => false,
    };
    let mut out = Vec::new();
    for n in &ix.nodes {
        if n.span == site.span() || !same_scope(n.span.0) {
            continue;
        }
        match &n.kind {
            Kind::Num(v) if (v - old).abs() < 1e-9 && n.key.as_deref() != Some("name") => out.push(n.span),
            Kind::Str(s) if s.contains(['+', '-', '*', '/']) => {
                // A number token in an expression string: its span inside the quotes.
                let lit = text(src, n.span);
                let bytes = lit.as_bytes();
                let mut i = 0;
                while i < bytes.len() {
                    if bytes[i].is_ascii_digit()
                        && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_' || bytes[i - 1] == b'.'))
                    {
                        let j = (i..bytes.len()).find(|&j| !(bytes[j].is_ascii_digit() || bytes[j] == b'.')).unwrap_or(bytes.len());
                        if lit[i..j].parse::<f64>().is_ok_and(|v| (v - old).abs() < 1e-9) {
                            out.push((n.span.0 + i as u32, n.span.0 + j as u32));
                        }
                        i = j;
                    } else {
                        i += 1;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The "apply to every copy" options for a value a loop or helper makes several of, each tried on
/// the side first: the literal alone, and with the other places that hold the same number. Each
/// says whether its code runs and which features it leaves failing.
#[allow(clippy::too_many_arguments)]
fn apply_to_all_options(
    b: &mut dyn Backend,
    ctx: &CallContext,
    ix: &Index,
    source: &str,
    site: &Site,
    old: &Value,
    new_text: &str,
    who: &[String],
    plan: BTreeMap<String, u64>,
    options: &mut Vec<Value>,
) {
    let line = ix.line_of(site.span().0);
    let mut tries: Vec<(&str, Vec<(u32, u32)>, String)> =
        vec![("apply_to_all", vec![site.span()], format!("write {new_text} at line {line}, so every copy gets it: {}", who.join(", ")))];
    let old_n = num_of(old);
    let new_n = num_of(&json!(new_text));
    if let (Some(o), Some(_)) = (old_n, new_n) {
        let more = coupled(ix, source, site, o);
        if !more.is_empty() {
            let places: Vec<String> = more
                .iter()
                .map(|s| format!("line {} `{}`", ix.line_of(s.0), source.lines().nth(ix.line_of(s.0) as usize - 1).unwrap_or("").trim()))
                .collect();
            let mut spans = vec![site.span()];
            spans.extend(more.iter().copied());
            tries.push((
                "apply_to_all_with_coupled",
                spans,
                format!("also write {new_text} where the same function holds the same number {o}: {}", places.join("; ")),
            ));
        }
    }
    for (what, spans, why) in tries {
        let mut code = source.to_string();
        let mut sorted = spans.clone();
        sorted.sort();
        for (s, e) in sorted.iter().rev() {
            let plain = new_text.trim_matches('"');
            code.replace_range(*s as usize..*e as usize, if text(source, (*s, *e)).starts_with('"') { new_text } else { plain });
        }
        let verdict = match run_code(b, ctx, &code, false, plan.clone()) {
            Ok(_) => json!({"runs": true}),
            Err(e) => json!({"runs": false, "error": e["message"], "line": e["line"], "failing": e["failing"]}),
        };
        let edits: Vec<Value> = {
            // One edit per line touched, applied together.
            let mut by_line: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
            for s in &sorted {
                by_line.entry(ix.line_of(s.0)).or_default().push(*s);
            }
            by_line
                .values()
                .map(|ss| {
                    let s0 = ss[0].0 as usize;
                    let ls = source[..s0].rfind('\n').map_or(0, |i| i + 1);
                    let le = source[s0..].find('\n').map_or(source.len(), |i| s0 + i);
                    let old_line = &source[ls..le];
                    let mut neu = old_line.to_string();
                    for (s, e) in ss.iter().rev() {
                        let plain = new_text.trim_matches('"');
                        neu.replace_range(*s as usize - ls..*e as usize - ls, if text(source, (*s, *e)).starts_with('"') { new_text } else { plain });
                    }
                    json!({"old": old_line, "new": neu})
                })
                .collect()
        };
        options.push(json!({"do": what, "what": why, "tried": verdict, "call": {"tool": "set_design_code", "arguments": {"edits": edits}}}));
    }
}

fn leading_comments_end(code: &str) -> usize {
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        if line.trim_start().starts_with("//") {
            at += line.len();
        } else {
            break;
        }
    }
    at
}

fn diverged(problems: Vec<String>, mut options: Vec<Value>) -> Value {
    // One option per distinct code edit (several copies changed give the same one).
    let mut seen = BTreeSet::new();
    options.retain(|o| seen.insert(o["call"].to_string()));
    options.push(json!({"do": "revert", "what": "run the code again: the changes listed are dropped", "call": {"tool": "set_design_code", "arguments": {"revert": true}}}));
    options.push(json!({"do": "detach", "what": "keep the model as it is, as plain features: the design stops being defined by its code (undo brings the code back)",
                        "call": {"tool": "set_design_code", "arguments": {"detach": true}}}));
    options.push(json!({"do": "edit", "what": "change the code yourself so it says what the window did: set_design_code {edits} or {source}"}));
    json!({"status": "diverged", "message": "the model was changed outside its code in ways the code can't take yet; the code is unchanged and still says the old values. Nothing is lost: choose an option.",
           "problems": problems, "options": options})
}

// ---------------------------------------------------------------- tools

/// `set_design_code {source? | edits? | revert? | detach?}`.
pub(crate) fn set_design_code(b: &mut dyn Backend, a: &Map<String, Value>, ctx: &CallContext) -> (Value, bool) {
    if a.get("detach").and_then(Value::as_bool) == Some(true) {
        return match exec(b, "document.metadata.remove", json!({"key": KEY})) {
            Ok(_) => (json!({"ok": true, "detached": true, "note": "the design is plain features now; undo brings its code back"}), false),
            Err(e) => (json!({"ok": false, "error": e}), true),
        };
    }
    let st = stored(b);
    let mut notes: Vec<Value> = Vec::new();
    let source = if let Some(s) = a.get("source").and_then(Value::as_str) {
        if st.is_some() {
            let r = reconcile(b, ctx);
            if r["status"] == "diverged" {
                notes.push(json!({"dropped_outside_changes": r["problems"]}));
            }
        }
        s.to_string()
    } else if let Some(list) = a.get("edits").and_then(Value::as_array) {
        if st.is_none() {
            return (json!({"ok": false, "error": "this design has no code yet: give `source` (model_as_code gives a start)"}), true);
        }
        let r = reconcile(b, ctx);
        if r["status"] == "diverged" && a.get("edits").is_some() {
            notes.push(json!({"dropped_outside_changes": r["problems"]}));
        } else if r["status"] == "synced" {
            notes.push(json!({"written_back_first": r["written"]}));
        }
        let mut code = stored(b).and_then(|s| s["source"].as_str().map(String::from)).unwrap_or_default();
        for (i, e) in list.iter().enumerate() {
            let (Some(old), Some(new)) = (e["old"].as_str(), e["new"].as_str()) else {
                return (json!({"ok": false, "error": format!("edits[{i}]: give `old` and `new` text")}), true);
            };
            match code.matches(old).count() {
                1 => code = code.replacen(old, new, 1),
                0 => {
                    return (json!({"ok": false, "error": format!("edits[{i}]: `old` is not in the code (read it again with model_as_code)")}), true);
                }
                n => return (json!({"ok": false, "error": format!("edits[{i}]: `old` is in the code {n} times: give more of the line")}), true),
            }
        }
        code
    } else if a.get("revert").and_then(Value::as_bool) == Some(true) {
        match &st {
            Some(s) => s["source"].as_str().unwrap_or("").to_string(),
            None => return (json!({"ok": false, "error": "this design has no code to run"}), true),
        }
    } else {
        return (json!({"ok": false, "error": "give `source` (the whole code), `edits` ([{old, new}]), `revert: true` or `detach: true`"}), true);
    };
    let plan = plan_of(stored(b).as_ref());
    match run_code(b, ctx, &source, true, plan) {
        Ok(r) => {
            let feats: Vec<Value> = r.snap["features"].as_array().into_iter().flatten().map(|f| f["name"].clone()).collect();
            let mut reply =
                json!({"ok": true, "features": feats, "bodies": r.snap["bodies"], "volume_mm3": r.snap["volume"], "lines": source.lines().count()});
            if !r.value.is_null() {
                reply["value"] = r.value;
            }
            if !r.output.trim().is_empty() {
                reply["output"] = json!(r.output.trim_end());
            }
            if !notes.is_empty() {
                reply["notes"] = json!(notes);
            }
            (reply, false)
        }
        Err(e) => (json!({"ok": false, "error": e, "rolled_back": true}), true),
    }
}

/// `model_as_code` on a code-backed design: the design's own source, brought up to date.
pub(crate) fn read_code(b: &mut dyn Backend, ctx: &CallContext) -> Option<String> {
    stored(b)?;
    let r = reconcile(b, ctx);
    let st = stored(b)?;
    let src = st["source"].as_str()?.to_string();
    let head = match r["status"].as_str() {
        Some("diverged") => format!(
            "// CODE-BACKED DESIGN, DIVERGED: the model was changed outside this code. {}\n",
            json!({"problems": r["problems"], "options": r["options"]})
        ),
        Some("synced") => format!("// code-backed design: this code IS the design. Changes made outside it were just written in: {}\n", r["written"]),
        _ => "// code-backed design: this code IS the design (in sync). Change it with set_design_code {edits: [{old, new}]} or {source}.\n".into(),
    };
    Some(format!("{head}{src}"))
}

pub(crate) const SET_DESIGN_CODE_DESCRIPTION: &str = "Make TypeScript code the definition of the design (a code-backed design, \
stored in the design file as plain text), or change that code. The design is cleared and the code runs (run_script's verbs and \
commands: helpers, loops and variables stay in the code); any error, or a feature left failing, rolls back and gives the line. \
`source`: the whole code; `edits`: [{old, new}] exact text replacements in the current code (each `old` must occur once), \
the short way to change a value; `revert: true`: run the stored code again; `detach: true`: keep the model as plain features \
and drop the code. Edits made outside the code (the window, call_command, batch, run_script) are written back into it \
automatically: each changed value goes to the literal that made it (through helper arguments); a value a loop makes for \
several features can't be changed for one of them alone, and is reported with options (each tried first). A change in the \
parameters table reruns the code, so what the code computes from a parameter (`L.value`) follows it. Each feature keeps its id \
and its faces' and edges' persistent names across reruns (by the call that makes it), so drawings, mates and selections keep \
their references. Pick edges and faces with selectors (`edgesOf`, `select`, `face`), not points: a point can miss after a \
parameter moves the geometry. model_as_code returns the code.";
