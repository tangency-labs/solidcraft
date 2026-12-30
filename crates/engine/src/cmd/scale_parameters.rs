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

/// The parameters' values before and after, with the factor at one value.
struct World {
    now: Values,
    after: Values,
    factor: f64,
}

impl World {
    /// The value `e` gives `def` once what it reads has changed, when that is `def`'s old value
    /// times the factor. `None` too when `def` has no old value here.
    fn scaled_by(&self, def: &ParamDef, e: &str, doc_len: f64) -> Option<bool> {
        let to = self.now.get(&def.name)?.v * self.factor;
        Some(value_with(def, e, &self.after, doc_len).is_some_and(|v| (v.v - to).abs() <= 1e-9 * to.abs().max(1e-6)))
    }

    /// Whether what it reads has changed.
    fn changed(&self, name: &str) -> bool {
        self.now.get(name) != self.after.get(name)
    }

    /// `def` with the expression `e` from now on. One that has no value has none here.
    fn write(&mut self, def: &ParamDef, e: &str, doc_len: f64) {
        match value_with(def, e, &self.after, doc_len) {
            Some(v) => drop(self.after.insert(def.name.clone(), v)),
            None => drop(self.after.remove(&def.name)),
        }
    }
}

fn value_with(def: &ParamDef, e: &str, values: &Values, doc_len: f64) -> Option<expr::Value> {
    let def = ParamDef { expr: e.to_string(), ..def.clone() };
    expr::eval_def(&def, &reads(values), doc_len).ok()
}

fn factor_value(formula: &str, values: &Values, doc_len: f64) -> std::result::Result<f64, String> {
    let value = expr::eval_with_defaults(formula, &reads(values), expr::Defaults::for_unit("", doc_len))
        .and_then(|v| v.to_kind(Kind::Unitless))
        .map_err(|why| why.to_string())?;
    if value.is_finite() && value > 0.0 { Ok(value) } else { Err("must be more than 0".into()) }
}

fn plan(s: &Session, input: &ParamScaleParams) -> Result<Plan> {
    let live_driven = s.model.state().driven_params();
    let now = s.doc.param_values_with(Some(&live_driven)).0;
    let doc_len = expr::unit_info(s.doc.units.trim()).filter(|(k, _)| *k == Kind::Length).map_or(1.0, |(_, mm)| mm);
    let typed = input.factor.trim();
    let formula = typed.strip_prefix('=').unwrap_or(typed).trim();
    super::features::typed(formula).map_err(|why| bad(CMD, format!("`factor`: {why}")))?;
    let value = factor_value(formula, &now, doc_len).map_err(|why| bad(CMD, format!("`factor`: {why}")))?;
    let read_by_factor = expr::references(formula);
    let factor = Factor { value, formula: (!read_by_factor.is_empty()).then_some(formula) };

    let defs = s.doc.param_defs();
    let index: BTreeMap<&str, usize> = defs.iter().enumerate().map(|(i, d)| (d.name.as_str(), i)).collect();
    let references: Vec<Vec<String>> = defs.iter().map(|d| expr::references(&d.expr)).collect();
    let order = in_order(&index, &references);
    let behind_factor = behind(&read_by_factor, &index, &references);
    let picked = picked(s, input, &now, &behind_factor)?;

    // The design as it is, and as it would be with each parameter the factor reads much smaller and
    // much larger: an expression that scales in all of them goes on following the factor.
    let mut worlds = vec![World { after: now.clone(), now, factor: value }];
    for name in &read_by_factor {
        for times in [0.01, 100.0] {
            let Some(design) = worlds.first() else { continue };
            let mut other = World { now: design.now.clone(), after: design.now.clone(), factor: value };
            let Some(v) = other.after.get_mut(name) else { continue };
            v.v *= times;
            for i in &order {
                let (Some(def), Some(read)) = (defs.get(*i), references.get(*i)) else { continue };
                if def.name != *name && !s.doc.is_driven_param(&def.name) && read.iter().any(|r| other.changed(r)) {
                    other.write(def, &def.expr, doc_len);
                }
            }
            if let Ok(factor) = factor_value(formula, &other.after, doc_len) {
                worlds.push(World { now: other.after.clone(), after: other.after, factor });
            }
        }
    }

    let mut plan = Plan { changes: Map::new(), following: Vec::new(), left: Vec::new() };
    // What a parameter reads comes before it, so its new value is known by then.
    for i in order {
        let (Some(def), Some(read)) = (defs.get(i), references.get(i)) else { continue };
        if !picked.contains(&def.name) {
            // Not to be scaled: it goes with what it reads.
            for w in &mut worlds {
                if !s.doc.is_driven_param(&def.name) && read.iter().any(|r| w.changed(r)) {
                    w.write(def, &def.expr, doc_len);
                }
            }
            continue;
        }
        // A measured dimension behind it changes only with the shape, by an amount not known here.
        let measured = behind(read, &index, &references).into_iter().find(|r| s.doc.is_driven_param(r));
        // As it is, when what it reads takes it there; else its own sizes scaled; else worked out
        // from what it read before, and scaled as a whole.
        let ways = || {
            let sizes = expr::scaled(&def.expr, &factor);
            [Some(def.expr.clone()), sizes, Some(rescaled(&def.expr, read, &factor, &worlds))].into_iter().flatten()
        };
        let scales_now = |e: &String| worlds.first().and_then(|w| w.scaled_by(def, e, doc_len)) == Some(true);
        let scales_always = |e: &String| scales_now(e) && worlds.iter().all(|w| w.scaled_by(def, e, doc_len) != Some(false));
        let found = if let Some(d) = measured {
            Err(format!("it reads the measured dimension `{d}`"))
        } else if let Some(e) = ways().find(scales_always) {
            Ok((e, true))
        } else {
            let e = ways().find(scales_now).map(|e| (e, false));
            e.ok_or_else(|| "it reads a parameter that changes in another proportion".to_string())
        };
        let written = match found {
            Ok((e, always)) if e == def.expr => {
                if value != 1.0 || (always && factor.formula.is_some()) {
                    plan.following.push(def.name.clone());
                }
                e
            }
            Ok((e, _)) => {
                plan.changes.insert(def.name.clone(), Value::String(e.clone()));
                e
            }
            Err(why) => {
                plan.left.push(ParamLeftAlone { name: def.name.clone(), why });
                def.expr.clone()
            }
        };
        for w in &mut worlds {
            w.write(def, &written, doc_len);
        }
    }
    Ok(plan)
}

/// The parameters to scale: those named, else every user parameter that is a length and that the
/// factor doesn't read. A dimension of a sketch or feature is no user parameter.
fn picked(s: &Session, input: &ParamScaleParams, now: &Values, behind_factor: &BTreeSet<String>) -> Result<BTreeSet<String>> {
    let Some(names) = &input.names else {
        let length = |name: &str| now.get(name).is_some_and(|v| v.kind() == Some(Kind::Length));
        let all: BTreeSet<String> =
            s.doc.params.iter().filter(|p| !p.model).map(|p| p.name.clone()).filter(|n| length(n) && !behind_factor.contains(n)).collect();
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
        if s.doc.param(name).is_none_or(|p| p.model) {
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
fn rescaled(e: &str, read: &[String], factor: &Factor<'_>, worlds: &[World]) -> String {
    let by = factor.operand();
    let undone: BTreeMap<&str, String> =
        read.iter().filter(|r| worlds.iter().any(|w| w.changed(r))).map(|r| (r.as_str(), format!("({r} / {by})"))).collect();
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
