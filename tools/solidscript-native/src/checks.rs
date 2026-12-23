//! Read-only statements run against the final rebuilt body. A check is a
//! measurement or advisory comparison. A requirement must be a comparison.
use crate::{replay::Input, values};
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
    pub required: bool,
    pub passed: Option<bool>,
}

impl std::fmt::Display for Reading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let status = match (self.required, self.passed) {
            (_, None) => "MEASURE",
            (_, Some(true)) => "PASS",
            (true, Some(false)) => "FAIL",
            (false, Some(false)) => "WARN",
        };
        write!(f, "{status} {}  {}", self.label, self.detail)
    }
}

struct Context {
    binding: String,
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
            let [arg] = args.as_slice() else { return Err("measurement needs one body".into()) };
            if arg.label.is_some() || input.spelling(arg.value)? != self.binding {
                return Err(format!("expected the stock binding '{}'", self.binding));
            }
            let m = &self.measures;
            match input.spelling(*callee)? {
                "volume" => Value::of_kind(Dimension::Volume, m.volume),
                "area" => Value::of_kind(Dimension::Area, m.area),
                "face_count" => Value::num(m.faces as f64),
                _ => return Err("supported measurements are volume, area and face_count".into()),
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
            return Ok(Reading { label, required, passed: Some(passed), detail: format!("{} {op} {}", show(a), show(b)) });
        }
        if required {
            return Err("require needs a comparison".into());
        }
        Ok(Reading { label, required, passed: None, detail: show(self.value(input, id)?) })
    }
}

fn show(v: Value) -> String {
    let unit = match v.kind() {
        Some(Dimension::Length) => " mm",
        Some(Dimension::Area) => " mm²",
        Some(Dimension::Volume) => " mm³",
        Some(Dimension::Angle) => " rad",
        Some(Dimension::Mass) => " g",
        _ => "",
    };
    format!("{}{unit}", v.v)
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
    let ctx = Context { binding, params, names, measures };
    let mut results = Vec::new();
    for item in part.items.iter().filter(|i| matches!(i.kind, Kind::Check | Kind::Require)) {
        results.push(ctx.read(input, item).map_err(|e| format!("check at byte {}: {e}", item.span.start))?);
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
