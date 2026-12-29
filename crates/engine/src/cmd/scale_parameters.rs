//! Scale Parameters (`parameters.scale`, #12028): several user parameters multiplied by one factor
//! in one step, keeping the way each is written where that is possible.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::{Map, Value, json};
use solidcraft_doc::expr::{self, Factor, Kind, ParamDef};

use crate::params::bad;
use crate::schema::parameters::{ParamLeftAlone, ParamScaleParams, ParamsScaled};
use crate::{EngineError, Result, Session};

const CMD: &str = "parameters.scale";

type Values = BTreeMap<String, expr::Value>;

/// The whole change `parameters.scale` makes, worked out before anything is changed.
struct Plan {
    /// The new expressions, by parameter.
    changes: Map<String, Value>,
    /// The parameters that scale without a change, because what they read does.
    following: Vec<String>,
    left: Vec<ParamLeftAlone>,
}

pub(super) fn scale(s: &mut Session, p: &Value) -> Result<Value> {
    let input: ParamScaleParams = crate::schema::read(CMD, p)?;
    let Plan { changes, following, left } = plan(s, &input)?;
    if changes.is_empty() {
        let why = left.first().map_or_else(
            || "nothing to scale: with this factor every parameter keeps its value".to_string(),
            |l| format!("nothing to scale: `{}` is left as it is, {}", l.name, l.why),
        );
        return Err(bad(CMD, why));
    }
    let expressions = changes.iter().filter_map(|(name, e)| Some((name.clone(), e.as_str()?.to_string()))).collect();
    let change = super::parameters::change_param(s, &json!({ "changes": changes }))?;
    let mut reply = serde_json::to_value(ParamsScaled { expressions, following, left }).map_err(|e| EngineError::Other(e.to_string()))?;
    if let (Some(reply), Value::Object(change)) = (reply.as_object_mut(), change) {
        reply.extend(change);
    }
    Ok(reply)
}

fn plan(s: &Session, input: &ParamScaleParams) -> Result<Plan> {
    let live_driven = s.model.state().driven_params();
    let now = s.doc.param_values_with(Some(&live_driven)).0;
    let doc_len = expr::unit_info(s.doc.units.trim()).filter(|(k, _)| *k == Kind::Length).map_or(1.0, |(_, mm)| mm);
    let formula = input.factor.trim();
    super::features::typed(formula).map_err(|why| bad(CMD, format!("`factor`: {why}")))?;
    let value = expr::eval_with_defaults(formula, &reads(&now), expr::Defaults::for_unit("", doc_len))
        .and_then(|v| v.to_kind(Kind::Unitless))
        .map_err(|why| bad(CMD, format!("`factor`: {why}")))?;
    if !value.is_finite() || value <= 0.0 {
        return Err(bad(CMD, "`factor` must be more than 0"));
    }
    let read_by_factor = expr::references(formula);
    let factor = Factor { value, formula: (!read_by_factor.is_empty()).then_some(formula) };

    let defs = s.doc.param_defs();
    let index: BTreeMap<&str, usize> = defs.iter().enumerate().map(|(i, d)| (d.name.as_str(), i)).collect();
    let references: Vec<Vec<String>> = defs.iter().map(|d| expr::references(&d.expr)).collect();
    let behind_factor = behind(&read_by_factor, &index, &references);
    let picked = picked(s, input, &now, &behind_factor)?;

    let mut after = now.clone();
    let mut plan = Plan { changes: Map::new(), following: Vec::new(), left: Vec::new() };
    // What a parameter reads comes before it, so its new value is known by then.
    for i in in_order(&index, &references) {
        let (Some(def), Some(read)) = (defs.get(i), references.get(i)) else { continue };
        let was = now.get(&def.name).copied();
        let same = |v: f64, to: f64| (v - to).abs() <= 1e-9 * to.abs().max(1e-6);
        let with = |e: &str| {
            let def = ParamDef { expr: e.to_string(), ..def.clone() };
            expr::eval_def(&def, &reads(&after), doc_len).ok()
        };
        let Some(was) = was.filter(|_| picked.contains(&def.name)) else {
            // Not to be scaled: it goes with what it reads.
            if read.iter().any(|r| now.get(r) != after.get(r))
                && let Some(v) = with(&def.expr)
            {
                after.insert(def.name.clone(), v);
            }
            continue;
        };
        let to = was.v * factor.value;
        let scales = |e: &str| with(e).filter(|v| same(v.v, to));
        let measured = read.iter().find(|r| s.doc.is_driven_param(r));
        // As it is, when what it reads takes it there; else its own sizes scaled; else worked out
        // from what it read before, and scaled as a whole.
        let new = if let Some(d) = measured {
            Err(format!("it reads the measured dimension `{d}`"))
        } else if let Some(v) = scales(&def.expr) {
            Ok((None, v))
        } else {
            let sizes = expr::scaled(&def.expr, &factor);
            let whole = || rescaled(&def.expr, read, &factor, &now, &after);
            sizes
                .and_then(|e| scales(&e).map(|v| (Some(e), v)))
                .or_else(|| Some(whole()).and_then(|e| scales(&e).map(|v| (Some(e), v))))
                .ok_or_else(|| "it reads a parameter that changes in another proportion".to_string())
        };
        match new {
            Ok((expression, v)) => {
                after.insert(def.name.clone(), v);
                match expression {
                    Some(e) => drop(plan.changes.insert(def.name.clone(), Value::String(e))),
                    None if value != 1.0 => plan.following.push(def.name.clone()),
                    None => {}
                }
            }
            Err(why) => {
                if let Some(v) = with(&def.expr) {
                    after.insert(def.name.clone(), v);
                }
                plan.left.push(ParamLeftAlone { name: def.name.clone(), why });
            }
        }
    }
    Ok(plan)
}

/// The parameters to scale: those named, else every user parameter that is a length and that the
/// factor doesn't read.
fn picked(s: &Session, input: &ParamScaleParams, now: &Values, behind_factor: &BTreeSet<String>) -> Result<BTreeSet<String>> {
    let Some(names) = &input.names else {
        let length = |name: &str| now.get(name).is_some_and(|v| v.kind() == Some(Kind::Length));
        let all: BTreeSet<String> = s.doc.params.iter().map(|p| p.name.clone()).filter(|n| length(n) && !behind_factor.contains(n)).collect();
        return if all.is_empty() { Err(bad(CMD, "the design has no user parameter that is a length: give `names`")) } else { Ok(all) };
    };
    if names.is_empty() {
        return Err(bad(CMD, "`names` is empty: leave it out to scale every length"));
    }
    let mut picked = BTreeSet::new();
    for name in names.iter().map(|n| n.trim()) {
        if s.doc.text_param(name).is_some() {
            return Err(bad(CMD, format!("`{name}` is a text")));
        }
        if s.doc.param(name).is_none() {
            return Err(bad(CMD, format!("`{name}` is not a user parameter")));
        }
        if behind_factor.contains(name) {
            return Err(bad(CMD, format!("the factor reads `{name}`, so it can't be scaled with it")));
        }
        if !now.contains_key(name) {
            return Err(bad(CMD, format!("`{name}` has no value now: mend its expression first")));
        }
        picked.insert(name.to_string());
    }
    Ok(picked)
}

/// `e` multiplied by `factor`, with each scaled parameter it reads divided by it again:
/// `n * 1 mm + w` × 2, when `w` is scaled too, is `(n * 1 mm + (w / 2)) * 2`.
fn rescaled(e: &str, read: &[String], factor: &Factor<'_>, now: &Values, after: &Values) -> String {
    let by = factor.operand();
    let undone: BTreeMap<&str, String> =
        read.iter().filter(|r| now.get(*r) != after.get(*r)).map(|r| (r.as_str(), format!("({r} / {by})"))).collect();
    let e = expr::rename_references(e, &|name| undone.get(name).map(String::as_str));
    format!("({}) * {by}", e.trim())
}

/// `names` and everything they read, near or far.
fn behind(names: &[String], index: &BTreeMap<&str, usize>, references: &[Vec<String>]) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut open: Vec<&String> = names.iter().collect();
    while let Some(name) = open.pop() {
        if seen.insert(name.clone())
            && let Some(read) = index.get(name.as_str()).and_then(|i| references.get(*i))
        {
            open.extend(read);
        }
    }
    seen
}

/// Every parameter after those it reads; one in a circle, which has no value, is left out.
fn in_order(index: &BTreeMap<&str, usize>, references: &[Vec<String>]) -> Vec<usize> {
    let mut readers = vec![Vec::new(); references.len()];
    let mut waits = vec![0usize; references.len()];
    for (i, read) in references.iter().enumerate() {
        for used in read.iter().filter_map(|r| index.get(r.as_str())) {
            if let (Some(readers), Some(waits)) = (readers.get_mut(*used), waits.get_mut(i)) {
                readers.push(i);
                *waits += 1;
            }
        }
    }
    let mut open: VecDeque<usize> = waits.iter().enumerate().filter(|(_, w)| **w == 0).map(|(i, _)| i).collect();
    let mut order = Vec::with_capacity(references.len());
    while let Some(i) = open.pop_front() {
        order.push(i);
        for reader in readers.get(i).into_iter().flatten() {
            if let Some(w) = waits.get_mut(*reader) {
                *w -= 1;
                if *w == 0 {
                    open.push_back(*reader);
                }
            }
        }
    }
    order
}

fn reads(values: &Values) -> impl Fn(&str) -> solidcraft_doc::Result<expr::Value> + '_ {
    |name| values.get(name).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter `{name}`")))
}
