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
    for group in &sk.groups {
        for gp in &group.patterns {
            others.extend(gp.expressions().map(|x| (format!("pattern {}", gp.pattern), x)));
        }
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

/// The sketch's own driven dimensions that each dimension in `users` moves: nudged, it changes
/// what they measure. `sk` is solved. By constraint index.
fn moved_by(sk: &Sketch, users: &[(usize, String, String)]) -> BTreeMap<usize, BTreeSet<String>> {
    let before = measured(sk);
    let mut moves: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    for (ci, _, _) in users {
        if moves.contains_key(ci) {
            continue;
        }
        let mut moved = BTreeSet::new();
        if let Some(v) = sk.constraints.get(*ci).and_then(|c| c.kind.value()).filter(|v| v.is_finite()) {
            let step = 1e-3 * v.abs().max(1.0);
            let mut nudged = sk.clone();
            if let Some(c) = nudged.constraints.get_mut(*ci) {
                c.kind.set_value(v + step);
                let kind = c.kind.clone();
                // A nudge the sketch can't take tells nothing.
                if nudged.validate(&kind).is_ok()
                    && solidcraft_sketch::solve_with(&mut nudged, &Hold::default(), None, Analysis::StatusOnly, None).ok()
                {
                    let after = measured(&nudged);
                    moved.extend(
                        before.iter().filter(|(d, w)| after.get(*d).is_some_and(|a| (a.v - w.v).abs() > 1e-4 * step)).map(|(d, _)| d.clone()),
                    );
                }
            }
        }
        moves.insert(*ci, moved);
    }
    moves
}

/// A loop among the edges `d → e` (`p` uses driven dimension `d` and moves driven dimension `e`):
/// its edges in order, as (p, d, e).
fn find_loop<'a>(edges: &BTreeMap<&'a str, Vec<(&'a str, &'a str)>>) -> Option<Vec<(&'a str, &'a str, &'a str)>> {
    let mut done: BTreeSet<&str> = BTreeSet::new();
    for &start in edges.keys() {
        if done.contains(start) {
            continue;
        }
        // Depth first without recursion: (node, next edge to follow), the edges taken, the nodes on
        // the way.
        let mut frames: Vec<(&str, usize)> = vec![(start, 0)];
        let mut taken: Vec<(&str, &str, &str)> = Vec::new();
        let mut on_way: BTreeSet<&str> = BTreeSet::from([start]);
        while let Some(&(node, i)) = frames.last() {
            let out = edges.get(node).map_or(&[][..], Vec::as_slice);
            match out.get(i) {
                Some(&(next, p)) => {
                    if let Some(f) = frames.last_mut() {
                        f.1 += 1;
                    }
                    if on_way.contains(next) {
                        taken.push((p, node, next));
                        let from = taken.iter().position(|(_, d, _)| *d == next).unwrap_or(0);
                        return Some(taken.split_off(from));
                    }
                    if !done.contains(next) {
                        on_way.insert(next);
                        taken.push((p, node, next));
                        frames.push((next, 0));
                    }
                }
                None => {
                    frames.pop();
                    on_way.remove(node);
                    done.insert(node);
                    taken.pop();
                }
            }
        }
    }
    None
}

/// Dimensions of a sketch that depend on themselves through its own driven dimensions: one that
/// moves what the driven dimension it uses measures, or several that each move what the next
/// one uses (#23774). `sk` is solved. (The first such dimension's parameter, the refusal.)
pub(crate) fn self_dependence(sk: &Sketch, users: &[(usize, String, String)]) -> Option<(String, String)> {
    let moves = moved_by(sk, users);
    for (ci, p, d) in users {
        if moves.get(ci).is_some_and(|m| m.contains(d)) {
            return Some((
                p.clone(),
                format!("circular reference: `{p}` would depend on itself through driven dimension `{d}`, which measures geometry `{p}` moves"),
            ));
        }
    }
    let mut edges: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for (ci, p, d) in users {
        for e in moves.get(ci).into_iter().flatten() {
            edges.entry(d.as_str()).or_default().push((e.as_str(), p.as_str()));
        }
    }
    let found = find_loop(&edges)?;
    let first = found.first().map(|(p, _, _)| p.to_string()).unwrap_or_default();
    let links: Vec<String> = found.iter().map(|(p, d, e)| format!("`{p}` uses `{d}` and moves `{e}`")).collect();
    Some((first, format!("circular reference: dimensions of this sketch depend on each other through its driven dimensions: {}", links.join(", "))))
}

impl Document {
    /// `vals` with the driven dimensions in `measured` at those values, and the parameters that
    /// use them evaluated again. A parameter that had a value and fails with these keeps it for
    /// now, and the failure comes back: the error, if the driven dimensions measure the same
    /// once the sketch settles (#25097).
    pub(crate) fn with_driven_values(
        &self,
        vals: &BTreeMap<String, Value>,
        measured: &BTreeMap<String, Value>,
    ) -> (BTreeMap<String, Value>, Option<String>) {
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
        let (mut out, errors) = expr::eval_params_with_driven(&self.param_defs(), &driven, &unavailable, doc_len);
        let failed = errors
            .iter()
            .find(|(name, _)| vals.contains_key(*name))
            .map(|(name, e)| format!("`{name}` with what the sketch's driven dimensions measure now: {e}"));
        // What is not a parameter (the design's length unit), and what failed, stays as it was.
        for (k, v) in vals {
            out.entry(k.clone()).or_insert(*v);
        }
        (out, failed)
    }

    /// After the first solve of `sk` (`report`, with `vals`): when its own dimensions use its own
    /// driven dimensions, refuse a loop, then solve again with what the driven dimensions measure
    /// until it settles. `after_solve` finishes the sketch after each of the solves, before anything
    /// is measured on it; the check for a loop reads it as the solve left it.
    pub(crate) fn settle_own_driven(
        &self,
        vals: &BTreeMap<String, Value>,
        sk: &mut Sketch,
        mut report: SolveReport,
        analysis: Analysis,
        after_solve: &dyn Fn(&mut Sketch, &mut SolveReport),
    ) -> Result<SolveReport> {
        if sk.driven_dimensions().is_empty() {
            after_solve(sk, &mut report);
            return Ok(report);
        }
        let refs = reference_map(self);
        let users = own_users(sk, &refs).map_err(DocError::Expr)?;
        if users.is_empty() || !report.keeps_orientation() {
            after_solve(sk, &mut report);
            return Ok(report);
        }
        // A loop is refused before any solve again, which could not settle it.
        if let Some((_, why)) = self_dependence(sk, &users) {
            return Err(DocError::Expr(why));
        }
        let used: BTreeSet<&str> = users.iter().map(|(_, _, d)| d.as_str()).collect();
        let mut vals = vals.clone();
        // An expression that failed with what the driven dimensions measured on the last pass: it
        // may only be waiting for another one to settle, so it is the error only once they have.
        let mut failed: Option<String> = None;
        for pass in 1..=MAX_PASSES {
            after_solve(sk, &mut report);
            let now: BTreeMap<String, Value> = measured(sk).into_iter().filter(|(n, _)| used.contains(n.as_str())).collect();
            let stale = now.iter().any(|(n, v)| vals.get(n).is_none_or(|w| !close(w.v, v.v)));
            if !stale || !report.ok() || !report.keeps_orientation() {
                return match failed {
                    Some(e) => Err(DocError::Expr(e)),
                    None => Ok(report),
                };
            }
            if pass == MAX_PASSES {
                break;
            }
            (vals, failed) = self.with_driven_values(&vals, &now);
            let here = sk.driving_values();
            report = self.solve_sketch_once(&vals, sk, &here, None, analysis)?;
        }
        let names: Vec<&str> = used.into_iter().collect();
        Err(DocError::Expr(format!(
            "driven dimension `{}` does not settle: the dimensions that use it keep changing what it measures",
            names.join("`, `")
        )))
    }

    /// The first dimension of a sketch that depends on itself through driven dimensions of the
    /// same sketch, or another input of a sketch that uses one: (the parameter, when it is one,
    /// and the refusal). Checked on the sketches as stored (solved).
    pub(crate) fn own_driven_problem(&self, refs: &BTreeMap<String, Vec<String>>) -> Option<(Option<String>, String)> {
        for f in &self.features {
            let crate::FeatureKind::Sketch { sketch, .. } = &f.kind else { continue };
            if sketch.driven_dimensions().is_empty() {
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
