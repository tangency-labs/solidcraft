//! A driving dimension may use a named driven dimension of its own sketch (#11138, #9913): a
//! slot's width set to half the measured span of the part it sits in. The sketch is solved with
//! the value the driven dimension measured last, then again with what it measures now, until
//! the value settles. A dimension that would depend on itself that way (the driven dimension
//! measures geometry the dimension moves) is refused as a circular reference, as is any other
//! input of the sketch (a point placed by expressions, a pattern, a text, an equation curve, a
//! 3D dimension) that uses one of its own driven dimensions.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_sketch::{Analysis, Hold, Sketch, SolveReport};

use crate::expr::{self, Value};
use crate::{DocError, Document, Result};

/// Solves of one sketch, the first one included, before a driven value that dimensions of the
/// same sketch use must have settled.
const MAX_PASSES: usize = 8;
/// Names followed through parameter expressions at most: a bound on a design's chains.
const MAX_REACH: usize = 1 << 16;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * (1.0 + a.abs().max(b.abs()))
}

/// What `sk`'s named driven dimensions measure, by name.
fn measured(sk: &Sketch) -> BTreeMap<String, Value> {
    sk.driven_dimensions()
        .into_iter()
        .filter_map(|(_, name, v, is_angle)| {
            let v = v.filter(|v| v.is_finite())?;
            Some((name.to_string(), if is_angle { Value::angle(v) } else { Value::length(v) }))
        })
        .collect()
}

/// Every parameter's name and the names its expression refers to.
pub(crate) fn reference_map(doc: &Document) -> BTreeMap<String, Vec<String>> {
    doc.all_param_exprs().into_iter().map(|(name, e, _)| (name, expr::references(&e))).collect()
}

/// The names `start` reaches through parameter expressions, `start` included.
pub(crate) fn reached<'a>(refs: &BTreeMap<String, Vec<String>>, start: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    let mut stack: Vec<String> = start.into_iter().map(str::to_string).collect();
    let mut seen = BTreeSet::new();
    while let Some(cur) = stack.pop() {
        if seen.len() >= MAX_REACH || !seen.insert(cur.clone()) {
            continue;
        }
        if let Some(next) = refs.get(&cur) {
            stack.extend(next.iter().cloned());
        }
    }
    seen
}

/// The planar driving dimensions of `sk` that use one of its own named driven dimensions:
/// (constraint index, the dimension's parameter, the driven dimension's name). Its other inputs
/// may not use one: the refusal is the error.
pub(crate) fn own_users(sk: &Sketch, refs: &BTreeMap<String, Vec<String>>) -> std::result::Result<Vec<(usize, String, String)>, String> {
    let own: BTreeSet<&str> = sk.driven_dimensions().into_iter().map(|(_, name, _, _)| name).collect();
    if own.is_empty() {
        return Ok(Vec::new());
    }
    let mut users = Vec::new();
    for (i, c) in sk.constraints.iter().enumerate().filter(|(_, c)| !c.driven) {
        let Some(p) = c.param.as_deref() else { continue };
        for d in reached(refs, [p]).into_iter().filter(|d| own.contains(d.as_str())) {
            users.push((i, p.to_string(), d));
        }
    }
    let mut others: Vec<(String, &String)> = Vec::new();
    for c in sk.wire_constraints.iter().filter(|c| !c.driven) {
        others.extend(c.param.iter().map(|p| (format!("3D dimension {}", c.id), p)));
    }
    for p in &sk.points {
        if let Some(e) = p.exprs.as_deref() {
            others.extend(e.x.iter().chain(&e.y).map(|x| (format!("point {}", p.id), x)));
        }
    }
    for pattern in &sk.patterns {
        others.extend(
            pattern
                .count_expression
                .iter()
                .chain(pattern.expressions.values())
                .chain(pattern.kind.row_expressions())
                .map(|x| (format!("pattern {}", pattern.id), x)),
        );
    }
    others.extend(sk.text_exprs().into_iter().map(|(what, x)| (format!("text {what}"), x)));
    for eq in &sk.equations {
        others.extend(eq.list().into_iter().map(|(_, x)| (format!("equation curve {}", eq.curve), x)));
    }
    for (what, e) in others {
        let names = expr::references(e);
        if let Some(d) = reached(refs, names.iter().map(String::as_str)).into_iter().find(|d| own.contains(d.as_str())) {
            return Err(format!(
                "circular reference: the {what} of this sketch cannot use driven dimension `{d}` of the same sketch (only its dimensions can)"
            ));
        }
    }
    Ok(users)
}

/// A dimension that depends on itself through a driven dimension of its sketch: nudged, it
/// changes what that driven dimension measures. `sk` is solved. (Its parameter, the refusal.)
pub(crate) fn self_dependence(sk: &Sketch, users: &[(usize, String, String)]) -> Option<(String, String)> {
    let at = |s: &Sketch, d: &str| measured(s).get(d).map(|v| v.v);
    for (ci, p, d) in users {
        let (Some(v), Some(before)) = (sk.constraints.get(*ci).and_then(|c| c.kind.value()), at(sk, d)) else { continue };
        if !v.is_finite() {
            continue;
        }
        let step = 1e-3 * v.abs().max(1.0);
        let mut nudged = sk.clone();
        let Some(c) = nudged.constraints.get_mut(*ci) else { continue };
        c.kind.set_value(v + step);
        let kind = c.kind.clone();
        if nudged.validate(&kind).is_err() {
            continue;
        }
        let r = solidcraft_sketch::solve_with(&mut nudged, &Hold::default(), None, Analysis::StatusOnly, None);
        // A nudge the sketch can't take tells nothing.
        if !r.ok() {
            continue;
        }
        if let Some(after) = at(&nudged, d)
            && (after - before).abs() > 1e-4 * step
        {
            return Some((
                p.clone(),
                format!("circular reference: `{p}` would depend on itself through driven dimension `{d}`, which measures geometry `{p}` moves"),
            ));
        }
    }
    None
}

impl Document {
    /// `vals` with the driven dimensions in `measured` at those values, and the parameters that
    /// use them evaluated again.
    pub(crate) fn with_driven_values(&self, vals: &BTreeMap<String, Value>, measured: &BTreeMap<String, Value>) -> BTreeMap<String, Value> {
        let mut driven = BTreeMap::new();
        let mut unavailable = BTreeMap::new();
        for d in self.driven_params() {
            match measured.get(&d.name).or_else(|| vals.get(&d.name)) {
                Some(&v) => {
                    driven.insert(d.name, v);
                }
                None => {
                    let why = format!("driven dimension `{}` (from `{}`) is unavailable", d.name, d.feature_name);
                    unavailable.insert(d.name, why);
                }
            }
        }
        let doc_len = expr::unit_info(self.units.trim()).filter(|(k, _)| *k == expr::Kind::Length).map_or(1.0, |(_, s)| s);
        let (mut out, _) = expr::eval_params_with_driven(&self.param_defs(), &driven, &unavailable, doc_len);
        // What is not a parameter (the design's length unit) stays as it was.
        for (k, v) in vals {
            out.entry(k.clone()).or_insert(*v);
        }
        out
    }

    /// After the first solve of `sk` (`report`, with `vals`): when its own dimensions use its own
    /// driven dimensions, refuse a loop, then solve again with what the driven dimensions measure
    /// until it settles.
    pub(crate) fn settle_own_driven(
        &self,
        vals: &BTreeMap<String, Value>,
        sk: &mut Sketch,
        mut report: SolveReport,
        analysis: Analysis,
    ) -> Result<SolveReport> {
        if !sk.constraints.iter().any(|c| c.driven && c.driven_param.is_some()) {
            return Ok(report);
        }
        let refs = reference_map(self);
        let users = own_users(sk, &refs).map_err(DocError::Expr)?;
        if users.is_empty() || !report.keeps_orientation() {
            return Ok(report);
        }
        // A loop is refused before any solve again, which could not settle it.
        if let Some((_, why)) = self_dependence(sk, &users) {
            return Err(DocError::Expr(why));
        }
        let used: BTreeSet<&str> = users.iter().map(|(_, _, d)| d.as_str()).collect();
        let mut vals = vals.clone();
        for pass in 1..=MAX_PASSES {
            let now: BTreeMap<String, Value> = measured(sk).into_iter().filter(|(n, _)| used.contains(n.as_str())).collect();
            let stale = now.iter().any(|(n, v)| vals.get(n).is_none_or(|w| !close(w.v, v.v)));
            if !stale || !report.ok() || !report.keeps_orientation() {
                return Ok(report);
            }
            if pass == MAX_PASSES {
                break;
            }
            vals = self.with_driven_values(&vals, &now);
            let here = sk.driving_values();
            report = self.solve_sketch_once(&vals, sk, &here, None, analysis)?;
        }
        let names: Vec<&str> = used.into_iter().collect();
        Err(DocError::Expr(format!(
            "driven dimension `{}` does not settle: the dimensions that use it keep changing what it measures",
            names.join("`, `")
        )))
    }

    /// The first dimension of a sketch that depends on itself through a driven dimension of the
    /// same sketch, or another input of a sketch that uses one: (the parameter, when it is one,
    /// and the refusal). Checked on the sketches as stored (solved).
    pub(crate) fn own_driven_problem(&self, refs: &BTreeMap<String, Vec<String>>) -> Option<(Option<String>, String)> {
        for f in &self.features {
            let crate::FeatureKind::Sketch { sketch, .. } = &f.kind else { continue };
            if !sketch.constraints.iter().any(|c| c.driven && c.driven_param.is_some()) {
                continue;
            }
            let users = match own_users(sketch, refs) {
                Ok(users) => users,
                Err(why) => return Some((None, why)),
            };
            if let Some((p, why)) = self_dependence(sketch, &users) {
                return Some((Some(p), why));
            }
        }
        None
    }
}
