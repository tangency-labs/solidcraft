//! Read-only statements run against the final rebuilt body. A check is a
//! measurement or advisory comparison. A requirement must be a comparison.
use crate::{replay::Input, values};
use serde_json::json;
use solidcraft_doc::{
    DocError,
    expr::{self, Kind as Dimension, Value},
};
use solidcraft_engine::Session;
use solidscript_lab::{ExprId, ExprKind, Item, Kind};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone)]
pub struct Reading {
    pub label: String,
    pub detail: String,
    pub line: Option<usize>,
    pub required: bool,
    pub passed: Option<bool>,
    pub evidence: serde_json::Value,
}

impl std::fmt::Display for Reading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let status = match (self.required, self.passed) {
            (_, None) => "MEASURE",
            (_, Some(true)) => "PASS",
            (true, Some(false)) => "FAIL",
            (false, Some(false)) => "WARN",
        };
        write!(f, "{status} {}  {}", self.label, self.detail)?;
        if let Some(line) = self.line
            && self.passed == Some(false)
        {
            write!(f, " (line {line})")?;
        }
        Ok(())
    }
}

struct Context {
    binding: String,
    row: Option<(String, crate::margin::Report)>,
    params: BTreeMap<String, Value>,
    names: HashSet<String>,
    measures: solidcraft_kernel::BodyMeasure,
}

impl Context {
    fn value(&self, input: &Input<'_>, mut id: ExprId) -> Result<Value, String> {
        while let ExprKind::Group(inner) = input.kind(id)? {
            id = *inner;
        }
        let result = if let ExprKind::Call { callee, args } = input.kind(id)? {
            if input.spelling(*callee)? == "edge_margin" {
                let [row, stock] = args.as_slice() else { return Err("expected edge_margin(row, stock)".into()) };
                let (name, margin) = self.row.as_ref().ok_or("no measurable linear hole row")?;
                if row.label.is_some() || stock.label.is_some() || input.spelling(row.value)? != name || input.spelling(stock.value)? != self.binding
                {
                    return Err(format!("expected edge_margin({name}, {})", self.binding));
                }
                return Ok(Value::length(margin.margin));
            }
            let [arg] = args.as_slice() else { return Err("measurement needs one body".into()) };
            if arg.label.is_some() || input.spelling(arg.value)? != self.binding {
                return Err(format!("expected the stock binding '{}'", self.binding));
            }
            let m = &self.measures;
            match input.spelling(*callee)? {
                "volume" => Value::of_kind(Dimension::Volume, m.volume),
                "area" => Value::of_kind(Dimension::Area, m.area),
                "face_count" => Value::num(m.faces as f64),
                _ => return Err("supported measurements are volume, area, face_count and edge_margin(row, stock)".into()),
            }
        } else {
            let text = values::formula(input.text, &input.file, id, &self.names)?;
            expr::eval_with(&text, &|k| self.params.get(k).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter '{k}'"))))
                .map_err(|e| e.to_string())?
        };
        if result.kind().is_none() || !result.v.is_finite() {
            return Err("unsupported dimension or non-finite result".into());
        }
        Ok(result)
    }

    fn evidence(&self, input: &Input<'_>, mut id: ExprId, value: Value) -> Result<serde_json::Value, String> {
        while let ExprKind::Group(inner) = input.kind(id)? {
            id = *inner;
        }
        let mut evidence = json!({"value": value.v, "unit": unit(value), "expression": input.spelling(id)?});
        if let ExprKind::Call { callee, .. } = input.kind(id)?
            && input.spelling(*callee)? == "edge_margin"
            && let Some((name, report)) = &self.row
        {
            evidence["witness"] = json!({
                "feature": name, "slot": report.slot, "side": report.side,
                "center_mm": report.centers.get(report.slot), "diameter_mm": report.diameter,
            });
        }
        Ok(evidence)
    }

    fn read(&self, input: &Input<'_>, item: &Item) -> Result<Reading, String> {
        let [root] = item.values.as_slice() else { return Err("expected one check expression".into()) };
        let mut id = *root;
        while let ExprKind::Group(inner) = input.kind(id)? {
            id = *inner;
        }
        let label = if item.name.is_empty() { input.spelling(id)?.to_owned() } else { item.name.clone() };
        let required = item.kind == Kind::Require;
        if let ExprKind::Binary { left, op, right } = input.kind(id)?
            && matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=")
        {
            let a = self.value(input, *left)?;
            let b = self.value(input, *right)?;
            if a.kind() != b.kind() {
                return Err("comparison requires matching units".into());
            }
            let passed = match op.as_str() {
                "==" => a.v == b.v,
                "!=" => a.v != b.v,
                "<" => a.v < b.v,
                "<=" => a.v <= b.v,
                ">" => a.v > b.v,
                _ => a.v >= b.v,
            };
            let evidence = json!({
                "left": self.evidence(input, *left, a)?, "operator": op, "right": self.evidence(input, *right, b)?
            });
            return Ok(Reading { label, line: None, required, evidence, passed: Some(passed), detail: format!("{} {op} {}", show(a), show(b)) });
        }
        if required {
            return Err("require needs a comparison".into());
        }
        let value = self.value(input, id)?;
        Ok(Reading { label, line: None, required, passed: None, evidence: self.evidence(input, id, value)?, detail: show(value) })
    }
}

fn unit(v: Value) -> &'static str {
    match v.kind() {
        Some(Dimension::Length) => "mm",
        Some(Dimension::Area) => "mm²",
        Some(Dimension::Volume) => "mm³",
        Some(Dimension::Angle) => "rad",
        Some(Dimension::Mass) => "g",
        _ => "",
    }
}

fn show(v: Value) -> String {
    let u = unit(v);
    if u.is_empty() { v.v.to_string() } else { format!("{} {u}", v.v) }
}

pub(crate) fn evaluate(input: &Input<'_>, session: &Session, extra: Option<&str>) -> Result<Vec<Reading>, String> {
    let part = input.part()?;
    let (params, errors) = session.doc.param_values();
    if let Some((name, error)) = errors.first_key_value() {
        return Err(format!("{name}: {error}"));
    }
    let names = part.items.iter().filter(|i| matches!(i.kind, Kind::Param | Kind::Let)).map(|i| i.name.clone()).collect();
    let binding = part.items.iter().find(|i| i.kind == Kind::Feature).ok_or("missing stock")?.name.clone();
    let state = session.model.state();
    let [body] = state.bodies.as_slice() else { return Err("expected one solid".into()) };
    let measures = body.measure().map_err(|e| e.to_string())?;
    if measures.measured_by == "mesh" {
        return Err("native measures unavailable".into());
    }
    let row = match input.row()? {
        Some(name) => Some((name.to_owned(), crate::margin::measure(session)?)),
        None => None,
    };
    let ctx = Context { binding, row, params, names, measures };
    let mut results = Vec::new();
    for item in part.items.iter().filter(|i| matches!(i.kind, Kind::Check | Kind::Require)) {
        let line = input.text.get(..item.span.start).ok_or("invalid check span")?.bytes().filter(|c| *c == b'\n').count() + 1;
        let mut reading = ctx.read(input, item).map_err(|e| format!("check at line {line}: {e}"))?;
        reading.line = Some(line);
        results.push(reading);
    }
    if let Some(query) = extra {
        if query.len() > 4096 {
            return Err("one-off check too long".into());
        }
        let src = format!("solidscript 1\npart Inspection {{ check {query}\n}}");
        let parsed = Input::new(&src)?;
        let [item] = parsed.part()?.items.as_slice() else { return Err("provide exactly one expression".into()) };
        if item.kind != Kind::Check || !item.name.is_empty() || src.get(item.rhs.clone()) != Some(query.trim()) {
            return Err("provide exactly one check expression".into());
        }
        results.push(ctx.read(&parsed, item)?);
    }
    Ok(results)
}

pub(crate) fn enforce(readings: &[Reading]) -> Result<(), String> {
    let failures = readings.iter().filter(|r| r.required && r.passed == Some(false)).map(ToString::to_string).collect::<Vec<_>>();
    if failures.is_empty() { Ok(()) } else { Err(failures.join("\n")) }
}
