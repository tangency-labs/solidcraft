//! The two ways out of a refused dimension change (#44694): another dimension already sets the
//! size, so either it follows the changed one or it only measures. `parameters.change` takes one
//! of them with the change (`repair`), in the same undo step. A caller that names neither is
//! refused as before.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::expr;
use solidcraft_doc::{Document, FeatureKind, ParamUser, SolvedSketch};
use solidcraft_sketch::{Constraint, Sketch};

use super::sketch::probe_holds;
use super::{sketch_group, sketch_store};
pub use crate::schema::parameters::RepairKind;
use crate::schema::parameters::{ParamRepair, ParamRepaired};
use crate::{EngineError, Result, Session, SketchValues};

const CHANGE: &str = "parameters.change";

/// A driving dimension of a sketch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DimensionRef {
    /// Its constraint id.
    pub constraint: String,
    /// The parameter that holds its value.
    pub param: String,
}

/// A refused change of a dimension's value: one other dimension sets the size already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldDimension {
    /// The refusal, as it is shown.
    pub error: String,
    /// The sketch's feature id.
    pub sketch: u64,
    /// The dimensions the change would give another value.
    pub changed: Vec<DimensionRef>,
    /// The dimension that sets the size already.
    pub by: DimensionRef,
    /// The other constraints of the conflict, which tie them together (ids).
    pub through: Vec<String>,
}

/// Why a repair is not made.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RepairRefusal {
    #[error("`{param}` does not refuse this value now: the sketch changed, so change the value again")]
    Changed { param: String },
    #[error("`{param}` follows the formula `{formula}`, which would be lost: change what the formula reads instead")]
    Formula { param: String, formula: String },
    #[error("`{param}` is a column of the configuration table, which sets it: change it there")]
    Configured { param: String },
    #[error("the new value reads `{param}` itself, so this would be a circular reference")]
    Circular { param: String },
    #[error("`{param}` does not always measure the same size, so the same value would not keep the two together")]
    Unequal { param: String },
    #[error("`{param}` sets this size too")]
    StillHeld { param: String },
    #[error("{0}")]
    Other(String),
}

/// A refusal about dimensions that says more than its text.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DimensionRefusal {
    #[error("{}", .0.error)]
    Held(HeldDimension),
    #[error("the repair can't be made: {0}; nothing was changed")]
    Repair(RepairRefusal),
}

fn refused(why: RepairRefusal) -> EngineError {
    EngineError::Dimension(Box::new(DimensionRefusal::Repair(why)))
}

/// What a repair does to one parameter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpressionChange {
    pub name: String,
    pub before: String,
    /// `None`: the dimension only measures now.
    pub after: Option<String>,
}

/// What a change with a repair would do, worked out on a copy.
#[derive(Clone, Debug)]
pub struct RepairPreview {
    pub expressions: Vec<ExpressionChange>,
    /// What reads the other dimension's parameter, and goes on reading it.
    pub readers: Vec<String>,
    /// The features that use the sketch or one of the two values, in the timeline's order.
    pub features: Vec<String>,
    /// The sketch as the change leaves it.
    pub sketch: Option<Arc<SolvedSketch>>,
}

/// The dimension that refuses `expression` for parameter `name`, when exactly one does. Works on
/// a copy.
pub fn held_dimension(s: &Session, name: &str, expression: &str) -> Option<HeldDimension> {
    held_by(s, &json!({"name": name, "expression": expression}))
}

fn held_by(s: &Session, change: &Value) -> Option<HeldDimension> {
    match s.scratch().execute(CHANGE, change) {
        Err(EngineError::Dimension(why)) => match *why {
            DimensionRefusal::Held(held) => Some(held),
            DimensionRefusal::Repair(_) => None,
        },
        _ => None,
    }
}

/// Try the repair `kind` of the refusal `held` with the change it refused, on a copy: what it
/// would do, or why it can't be made.
pub fn preview_repair(
    s: &Session,
    name: &str,
    expression: &str,
    held: &HeldDimension,
    kind: RepairKind,
) -> std::result::Result<RepairPreview, RepairRefusal> {
    let mut after = s.scratch();
    let change = json!({"name": name, "expression": expression, "repair": {"dimension": held.by.param, "how": kind}});
    after.execute(CHANGE, &change).map_err(|e| match e {
        EngineError::Dimension(why) => match *why {
            DimensionRefusal::Repair(why) => why,
            DimensionRefusal::Held(next) => RepairRefusal::StillHeld { param: next.by.param },
        },
        e => RepairRefusal::Other(e.to_string()),
    })?;
    let sketch = after.world_state().ok().and_then(|state| state.sketches.iter().find(|k| k.feature == held.sketch).cloned());
    Ok(RepairPreview {
        expressions: expression_changes(&s.doc, &after.doc, name, held),
        readers: readers(&s.doc, held).iter().map(reader_name).collect(),
        features: affected_features(&s.doc, held),
        sketch,
    })
}

/// The parameter a constraint drives by, with its expression.
fn driving(doc: &Document, sketch: u64, constraint: &str) -> Option<(String, String)> {
    let c = doc.sketch(sketch).ok()?.constraints.iter().find(|c| c.id == constraint)?;
    let name = c.param.clone().filter(|_| !c.driven)?;
    let expr = doc.param(&name)?.expr.clone();
    Some((name, expr))
}

fn expression_changes(before: &Document, after: &Document, name: &str, held: &HeldDimension) -> Vec<ExpressionChange> {
    let mut out: Vec<ExpressionChange> = Vec::new();
    // The changed parameter itself, when it is one the dimensions read.
    if !held.changed.iter().any(|d| d.param == name)
        && let (Some(was), Some(now)) = (before.param(name), after.param(name))
    {
        out.push(ExpressionChange { name: name.to_string(), before: was.expr.clone(), after: Some(now.expr.clone()) });
    }
    for d in held.changed.iter().chain([&held.by]) {
        let Some((was, expr)) = driving(before, held.sketch, &d.constraint) else { continue };
        // `w = 65` typed for a dimension names it too.
        let now = driving(after, held.sketch, &d.constraint).map(|(now, e)| if now == was { e } else { format!("{now} = {e}") });
        if now.as_ref() != Some(&expr) {
            out.push(ExpressionChange { name: was, before: expr, after: now });
        }
    }
    out
}

/// What reads the value of the other dimension, itself left out.
fn readers(doc: &Document, held: &HeldDimension) -> Vec<ParamUser> {
    let mut users = doc.param_users(&held.by.param);
    users.retain(|u| !matches!(u, ParamUser::Dimension { feature, constraint, .. } if *feature == held.sketch && *constraint == held.by.constraint));
    users
}

fn reader_name(user: &ParamUser) -> String {
    match user {
        ParamUser::Parameter { name } => name.clone(),
        user => user.describe(),
    }
}

/// The features that use the sketch, or a parameter that follows one of the two values.
fn affected_features(doc: &Document, held: &HeldDimension) -> Vec<String> {
    let mut hit: std::collections::BTreeSet<u64> = held.changed.iter().chain([&held.by]).flat_map(|d| doc.features_using_param(&d.param)).collect();
    hit.extend(doc.features.iter().filter(|f| f.kind.input_sketches().contains(&held.sketch)).map(|f| f.id));
    hit.remove(&held.sketch);
    doc.features.iter().filter(|f| hit.contains(&f.id)).map(|f| f.name.clone()).collect()
}

/// A repair asked for with a change, checked against the design as it is now.
pub(super) struct Asked {
    held: HeldDimension,
    kind: RepairKind,
    before: BTreeMap<String, f64>,
}

/// The repair `p` asks for. The change is tried without it first: the dimension it names must
/// be the one that refuses the value now.
pub(super) fn asked(s: &Session, p: &Value, solved: &SketchValues) -> Result<Option<Asked>> {
    let Some(repair) = p.get("repair").filter(|r| !r.is_null()) else { return Ok(None) };
    let repair: ParamRepair = serde_json::from_value(repair.clone())?;
    let mut change = p.clone();
    if let Some(keys) = change.as_object_mut() {
        keys.remove("repair");
    }
    let param = repair.dimension.trim();
    let held = held_by(s, &change).filter(|h| h.by.param == param).ok_or_else(|| refused(RepairRefusal::Changed { param: param.into() }))?;
    let before = solved.get(&held.sketch).cloned().unwrap_or_default();
    Ok(Some(Asked { held, kind: repair.how, before }))
}

impl Asked {
    /// Make the repair in the document, which holds the new value already. The caller settles
    /// both together.
    pub(super) fn apply(&self, s: &mut Session) -> Result<ParamRepaired> {
        let Asked { held, kind, before } = self;
        let by = &held.by;
        let sk = sketch_store::read(&s.doc, held.sketch)?.clone();
        let Some((_, formula)) = driving(&s.doc, held.sketch, &by.constraint) else {
            return Err(refused(RepairRefusal::Changed { param: by.param.clone() }));
        };
        if s.doc.configs.columns.iter().any(|c| matches!(c, solidcraft_doc::config::Column::Param(name) if *name == by.param)) {
            return Err(refused(RepairRefusal::Configured { param: by.param.clone() }));
        }
        if !expr::references(&formula).is_empty() {
            return Err(refused(RepairRefusal::Formula { param: by.param.clone(), formula }));
        }
        let own: Vec<(&DimensionRef, String)> =
            held.changed.iter().filter_map(|d| driving(&s.doc, held.sketch, &d.constraint).map(|(name, _)| (d, name))).collect();
        if own.iter().any(|(_, name)| reads(&s.doc, name, &by.param)) {
            return Err(refused(RepairRefusal::Circular { param: by.param.clone() }));
        }
        sketch_group::refuse_held(&sk, &by.constraint, CHANGE)?;
        let follows = match kind {
            RepairKind::Link => {
                let (_, name) = own
                    .iter()
                    .find(|(d, _)| same_size(&s.doc, &sk, held, d, before))
                    .ok_or_else(|| refused(RepairRefusal::Unequal { param: by.param.clone() }))?;
                s.doc_mut().change_param(&by.param, name, None, None)?;
                Some(name.clone())
            }
            RepairKind::Reference => {
                make_reference(s, held, sk)?;
                None
            }
        };
        s.doc.check_driven_timeline()?;
        Ok(ParamRepaired { dimension: by.param.clone(), constraint: by.constraint.clone(), how: *kind, follows })
    }
}

/// Whether the expression of `name` reads `target`, directly or through other parameters.
fn reads(doc: &Document, name: &str, target: &str) -> bool {
    let uses: BTreeMap<String, Vec<String>> = doc.all_param_exprs().into_iter().map(|(n, e, _)| (n, expr::references(&e))).collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut pending = vec![name];
    while let Some(at) = pending.pop() {
        for read in uses.get(at).into_iter().flatten() {
            if read == target {
                return true;
            }
            if seen.insert(read.as_str()) {
                pending.push(read);
            }
        }
    }
    false
}

/// Whether the other dimension measures the size `own` does, so that one value fits both: the
/// same kind of size, equal before the change, and solved with equal values at the new value and
/// halfway to it. Two values that only happen to be equal fail there.
fn same_size(doc: &Document, sk: &Sketch, held: &HeldDimension, own: &DimensionRef, before: &BTreeMap<String, f64>) -> bool {
    let find = |sk: &Sketch, id: &str| -> Option<Constraint> { sk.constraints.iter().find(|c| c.id == id).cloned() };
    let (Some(a), Some(b)) = (find(sk, &own.constraint), find(sk, &held.by.constraint)) else { return false };
    let (Some(was), Some(other)) = (before.get(&a.id).copied(), before.get(&b.id).copied()) else { return false };
    if std::mem::discriminant(&a.kind) != std::mem::discriminant(&b.kind) || (was - other).abs() > 1e-9 * was.abs().max(other.abs()).max(1.0) {
        return false;
    }
    let mut now = sk.clone();
    if doc.apply_dimension_values(&doc.evaluation_values(), &mut now).is_err() {
        return false;
    }
    [1.0, 0.5].into_iter().all(|part| {
        let mut trial = now.clone();
        for d in &held.changed {
            let (Some(from), Some(c)) = (before.get(&d.constraint), trial.constraints.iter_mut().find(|c| c.id == d.constraint)) else {
                return false;
            };
            let Some(to) = c.kind.value() else { return false };
            c.kind.set_value(from + (to - from) * part);
        }
        let Some(value) = trial.constraints.iter().find(|c| c.id == a.id).and_then(|c| c.kind.value()) else { return false };
        let Some(c) = trial.constraints.iter_mut().find(|c| c.id == b.id) else { return false };
        c.kind.set_value(value);
        probe_holds(&trial)
    })
}

/// Make the other dimension measure only. Its parameter's name stays with it, read only, when
/// something reads it or the person gave it a name, a comment or a star: nothing that names it
/// is left without it.
fn make_reference(s: &mut Session, held: &HeldDimension, mut sk: Sketch) -> Result<()> {
    let name = held.by.param.as_str();
    let users = readers(&s.doc, held);
    // Another dimension driven by the same parameter keeps it.
    let shared = s.doc.features.iter().any(|f| match &f.kind {
        FeatureKind::Sketch { sketch, .. } => {
            sketch.constraints.iter().any(|c| !c.driven && c.param.as_deref() == Some(name) && (f.id != held.sketch || c.id != held.by.constraint))
        }
        _ => false,
    });
    let numbered = name.strip_prefix('d').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let comment = s.doc.param(name).map(|p| p.comment.clone()).unwrap_or_default();
    let keep = !shared && (!users.is_empty() || !numbered || !comment.is_empty() || s.doc.favorites.contains(name));
    let Some(slot) = sk.constraints.iter_mut().find(|c| c.id == held.by.constraint) else {
        return Err(refused(RepairRefusal::Changed { param: name.into() }));
    };
    slot.param = None;
    slot.driven = true;
    slot.driven_param = keep.then(|| name.to_string());
    let doc = s.doc_mut();
    if keep {
        doc.params.retain(|p| p.name != name);
        if !comment.is_empty() {
            doc.param_comments.insert(name.to_string(), comment);
        }
    }
    sketch_store::write(doc, held.sketch, sk)?;
    doc.prune_model_params();
    Ok(())
}
