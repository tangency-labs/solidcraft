//! Parameters: user parameters, model parameters of sketch dimensions, and feature inputs
//! (extrude distance, fillet radius…) which also appear as model parameters `dN` without being
//! stored twice: the feature keeps its expression and the parameter name refers to it. Every
//! parameter can be referenced by name from any expression; the dependency graph and cycles
//! come from the expression references.

use cad_geom::det::DetMath;
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[path = "params_import_order.rs"]
mod import_order;

use serde::{Deserialize, Deserializer, Serialize};

use crate::expr::{self, Expr, Kind, ParamDef, Value};
use crate::measurements::Quantity;
use crate::sheet::rule_references;
use crate::walk::Walk;
use crate::{DocError, Document, FeatureKind, MAX_PARAMS, Result};

/// Most rows a refused import names one by one.
const MOST_ROWS_NAMED: usize = 10;

/// Whether an expression of a feature is one of its inputs, which become model parameters named
/// in walk order (`dN`), or a coordinate of a primitive's placement point, which gets no name and
/// keeps bare numbers in mm whatever the design's units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExprRole {
    Input,
    Placement,
}

/// References in a thread size, using the same literal precedence as evaluation.
pub(crate) fn thread_size_references(source: &str) -> Vec<String> {
    if is_literal_thread_size(source) { Vec::new() } else { crate::text_params::references(source) }
}

/// A designation the thread service reads is the size itself, not an expression to evaluate.
fn is_literal_thread_size(source: &str) -> bool {
    crate::read_thread(source).is_ok()
}

/// References in a clearance hole's bolt size (#36051): none in a size written out
/// ([`crate::hole_clearance::is_written_size`]), as the hole reads it.
pub(crate) fn bolt_size_references(source: &str) -> Vec<String> {
    if crate::hole_clearance::is_written_size(source) { Vec::new() } else { crate::text_params::references(source) }
}

impl FeatureKind {
    /// The texts a clearance hole's record keeps of its own length fields (#36051,
    /// [`crate::HoleClearance`]): the table's diameter and the head's recess diameters. Whatever
    /// rewrites those fields' texts (a parameter renamed, a paste, a unit written in) rewrites
    /// these the same way, so a size still stands as it was given.
    pub fn hole_record_texts_mut(&mut self) -> impl Iterator<Item = &mut String> {
        let bolt = match self {
            Self::Hole { clearance: Some(bolt), .. } => Some(bolt),
            _ => None,
        };
        bolt.into_iter().flat_map(|b| [&mut b.table_diameter, &mut b.head_diameter, &mut b.far_head_diameter]).flatten()
    }

    /// The size a feature's words give: a Thread's or tapped hole's designation, or a clearance
    /// hole's bolt size (#36051), which reads text parameters as a thread's size does.
    fn thread_size(&self) -> Option<&str> {
        match self {
            Self::Thread { designation, .. } => designation.as_deref(),
            Self::Hole { thread: Some(thread), .. } => Some(thread),
            Self::Hole { clearance, .. } => clearance.as_ref().map(|bolt| bolt.size.as_str()),
            _ => None,
        }
    }

    fn thread_size_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Thread { designation, .. } => designation.as_mut(),
            Self::Hole { thread: Some(thread), .. } => Some(thread),
            Self::Hole { clearance, .. } => clearance.as_mut().map(|bolt| &mut bolt.size),
            _ => None,
        }
    }

    /// What [`FeatureKind::thread_size`] is called where a parameter's users are listed.
    fn size_label(&self) -> &'static str {
        if self.size_is_bolt() { "Bolt size" } else { "Thread size" }
    }

    /// Whether [`FeatureKind::thread_size`] is a clearance hole's bolt, which is read by its own
    /// rule ([`bolt_size_references`]), not a thread's.
    fn size_is_bolt(&self) -> bool {
        matches!(self, Self::Hole { thread: None, clearance: Some(_), .. })
    }

    /// The parameters [`FeatureKind::thread_size`] reads, each by its own rule: a thread's
    /// designation as the thread service reads it, a bolt as the clearance hole reads it.
    pub(crate) fn size_references(&self) -> Vec<String> {
        let Some(source) = self.thread_size() else { return Vec::new() };
        if self.size_is_bolt() { bolt_size_references(source) } else { thread_size_references(source) }
    }

    /// Whether `size` is a literal size where [`FeatureKind::thread_size`] stands, by the rule of
    /// [`FeatureKind::size_references`].
    fn size_is_literal(&self, size: &str) -> bool {
        if self.size_is_bolt() { crate::hole_clearance::is_written_size(size) } else { is_literal_thread_size(size) }
    }

    /// The feature's numeric inputs: (label, expression, kind), in a fixed order.
    pub fn inputs_mut(&mut self) -> Vec<(&'static str, &mut Expr, Kind)> {
        let mut v = Vec::new();
        self.walk_exprs_mut(&mut |(label, e, kind, role)| {
            if role == ExprRole::Input {
                v.push((label, e, kind));
            }
        });
        v
    }

    /// Read-only view of [`FeatureKind::inputs_mut`]: (label, expression, kind).
    pub fn inputs(&self) -> Vec<(&'static str, String, Kind)> {
        let mut v = Vec::new();
        self.walk_exprs(&mut |(label, e, kind, role)| {
            if role == ExprRole::Input {
                v.push((label, e.to_string(), kind));
            }
        });
        v
    }

    /// The coordinates of the points that place the feature: a primitive's position, an
    /// explicit plane's origin. They are not inputs (no parameter names), but follow
    /// parameters as inputs do.
    pub fn placement_exprs_mut(&mut self) -> Vec<&mut Expr> {
        let mut v = Vec::new();
        self.walk_exprs_mut(&mut |(_, e, _, role)| {
            if role == ExprRole::Placement {
                v.push(e);
            }
        });
        v
    }

    /// The coordinates among [`FeatureKind::placement_exprs_mut`] that are lengths, without the
    /// direction components, which have no unit.
    pub fn placement_lengths_mut(&mut self) -> Vec<&mut Expr> {
        let mut v = Vec::new();
        self.walk_exprs_mut(&mut |(_, e, kind, role)| {
            if role == ExprRole::Placement && kind == Kind::Length {
                v.push(e);
            }
        });
        v
    }

    /// Read-only view of [`FeatureKind::placement_exprs_mut`].
    pub fn placement_exprs(&self) -> Vec<&str> {
        let mut v = Vec::new();
        self.walk_exprs(&mut |(_, e, _, role)| {
            if role == ExprRole::Placement {
                v.push(e.as_str());
            }
        });
        v
    }

    /// The feature's typed values, as (label, expression): its inputs and placement coordinates in
    /// a fixed order, and a Tab and Slot's seed, which is no parameter.
    pub fn values(&self) -> Vec<(&'static str, &str)> {
        let mut v = Vec::new();
        self.walk_exprs(&mut |(label, e, ..)| v.push((label, e.as_str())));
        if let FeatureKind::TabSlot { seed: Some(seed), .. } = self {
            v.push(("Seed", seed.as_str()));
        }
        v
    }

    /// The feature's values that `saved`, the same feature before an edit, does not hold in the same
    /// place, as (label, expression): inputs and placement coordinates. Where the edit gave the
    /// feature more or fewer values, one is held when `saved` has it under the same label.
    pub fn values_changed_from(&self, saved: &FeatureKind) -> Vec<(&'static str, &str)> {
        let (now, before) = (self.values(), saved.values());
        let same_places = now.iter().map(|(label, _)| label).eq(before.iter().map(|(label, _)| label));
        now.into_iter()
            .enumerate()
            .filter(|(i, value)| if same_places { before.get(*i) != Some(value) } else { !before.contains(value) })
            .map(|(_, value)| value)
            .collect()
    }

    /// Every expression the feature uses: its inputs, then a primitive's placement coordinates.
    pub fn expressions(&self) -> Vec<&str> {
        let (mut inputs, mut placement) = (Vec::new(), Vec::new());
        self.walk_exprs(&mut |(_, e, _, role)| match role {
            ExprRole::Input => inputs.push(e.as_str()),
            ExprRole::Placement => placement.push(e.as_str()),
        });
        inputs.extend(placement);
        if let FeatureKind::Sketch { sketch, .. } = self {
            inputs.extend(sketch.patterns.iter().filter_map(|p| p.count_expression.as_deref()));
            inputs.extend(sketch.patterns.iter().flat_map(|p| p.expressions.values().map(String::as_str)));
            inputs.extend(sketch.patterns.iter().flat_map(|p| p.kind.row_expressions().map(String::as_str)));
            inputs.extend(sketch.groups.iter().flat_map(|g| g.patterns.iter()).flat_map(|gp| gp.expressions().map(String::as_str)));
        }
        inputs
    }
}

/// Metadata for a named driven sketch dimension exposed as a read-only parameter (#14426).
#[derive(Clone, Debug, PartialEq)]
pub struct DrivenParam {
    pub name: String,
    pub feature_index: usize,
    pub feature_id: u64,
    pub feature_name: String,
    pub constraint_id: String,
    pub value: Option<Value>,
    pub is_angle: bool,
    pub active: bool,
    /// The kept measurement it is, instead of a sketch's dimension (#14145): the feature is then
    /// the step it is measured after.
    pub measured: Option<crate::ids::ObjectId>,
    /// Which of that measurement's numbers it is ([`crate::measurements::KeptMeasurement::parts`]).
    pub part: usize,
    pub quantity: Quantity,
    /// Why a kept measurement has no value.
    pub problem: Option<String>,
}

impl DrivenParam {
    /// The unit it is shown in for a design in `units`.
    fn unit(&self, units: &str) -> String {
        self.quantity.unit(units)
    }

    /// Why nothing reads it, a kept measurement without a value.
    pub fn no_number(&self) -> String {
        let why = self.problem.as_deref().unwrap_or("it was not measured yet");
        format!("the measurement `{}` has no value: {why}", self.name)
    }
}

/// Why the step `reader` (its place among the features) can't read the measurement `name`, taken
/// after the step at `after`.
pub(crate) fn measured_too_late(doc: &Document, name: &str, after: usize, reader: usize) -> String {
    let step = |i: usize| doc.features.get(i).map_or("?", |f| f.name.as_str());
    let (after_name, reader_name) = (step(after), step(reader));
    if after == reader {
        return format!(
            "circular reference: `{name}` is measured after `{after_name}`, so `{after_name}` cannot use it: only the steps after `{after_name}` can"
        );
    }
    format!(
        "circular reference: `{name}` is measured after `{after_name}`, which comes after `{reader_name}`, so `{reader_name}` cannot use it: only the steps after `{after_name}` can"
    )
}

/// One row of the parameters table.
#[derive(Clone, Debug, Serialize)]
pub struct ParamRow {
    pub name: String,
    pub expression: String,
    pub unit: String,
    /// Always millimetres for a length, degrees for an angle, whatever the parameter's own
    /// unit — the same meaning `value` has in every reply (#10747).
    pub value: Option<f64>,
    /// The value in the parameter's own `unit`, as the Parameters window shows it.
    pub display_value: Option<f64>,
    pub error: Option<String>,
    pub comment: String,
    /// "user", "sketch" (a dimension), "driven" (a read-only driven dimension), "measured" (a kept
    /// measurement, read-only) or "feature".
    pub source: &'static str,
    /// For feature inputs and driven dimensions: the owning feature or sketch name; for a kept
    /// measurement the step it is measured after.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<&'static str>,
    pub favorite: bool,
    /// Names this one's expression uses, and names whose expressions use this one.
    pub uses: Vec<String>,
    pub used_by: Vec<String>,
    /// A text parameter's text (its unit is `text`, its value none).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// True for read-only evaluated parameters (such as driven sketch dimensions, #14426).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
}

#[cfg(test)]
thread_local! {
    /// The `dN` names [`Document::name_all_feature_inputs`] has tried on this thread.
    pub(crate) static INPUT_NAME_TRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Document {
    /// Every (name, expression, kind) the expressions can refer to: stored parameters and the
    /// named feature inputs.
    pub fn all_param_exprs(&self) -> Vec<(String, String, Kind)> {
        let mut v: Vec<(String, String, Kind)> = self.params.iter().map(|p| (p.name.clone(), p.expr.clone(), p.kind())).collect();
        for f in &self.features {
            for (name, (_, e, k)) in f.param_names.iter().zip(f.kind.inputs()) {
                if !name.is_empty() {
                    v.push((name.clone(), e, k));
                }
            }
        }
        v
    }

    /// Whether any sketch in this document exposes a named driven dimension parameter (#14426), or
    /// the design uses a kept measurement (#14145).
    pub fn has_driven_params(&self) -> bool {
        self.has_measured_values() || self.has_driven_dimensions()
    }

    /// Whether a kept measurement was measured to be read.
    fn has_measured_values(&self) -> bool {
        self.measurements.iter().any(|m| m.param.is_some()) && !self.measured_now.is_empty()
    }

    fn has_driven_dimensions(&self) -> bool {
        self.features.iter().any(|f| match &f.kind {
            FeatureKind::Sketch { sketch, .. } => {
                sketch.constraints.iter().any(|c| c.driven && c.driven_param.is_some())
                    || sketch.wire_constraints.iter().any(|c| c.driven && c.driven_param.is_some())
            }
            _ => false,
        })
    }

    /// Every named driven sketch dimension in timeline order (#14426), then the kept measurements
    /// measured so far ([`crate::measurements::MeasuredNow`]): those the design uses.
    pub fn driven_params(&self) -> Vec<DrivenParam> {
        let mut out = self.driven_dimensions();
        if self.has_measured_values() {
            out.extend(self.measured_params().into_iter().filter(|d| d.active || d.problem.is_some()));
        }
        out
    }

    /// What an evaluation of the design reads: the named driven dimensions, and the kept
    /// measurements some expression uses, which it measures as it gets to their steps.
    pub(crate) fn evaluated_driven_params(&self) -> Vec<DrivenParam> {
        let mut out = self.driven_dimensions();
        out.extend(self.measured_in_use().into_iter().flat_map(|m| self.measured_places(m)));
        out
    }

    /// Every kept measurement that is a parameter, in the order they were kept (#14145). One that
    /// nothing asked for has neither a value nor a `problem`.
    pub fn measured_params(&self) -> Vec<DrivenParam> {
        let with_value = |m| {
            let now = self.measured_now.of(self, m);
            self.measured_places(m).into_iter().map(move |mut d| {
                match &now {
                    Some(_) if d.problem.is_some() => {}
                    Some(Ok(v)) => d.value = v.get(d.part).map(|v| d.quantity.value(*v)),
                    Some(Err(why)) => d.problem = Some(why.clone()),
                    None => d = DrivenParam { active: false, problem: None, ..d },
                }
                d
            })
        };
        self.measurements.iter().flat_map(with_value).collect()
    }

    /// Where the kept measurement `m` is measured, with the reason if that alone gives it no value.
    /// One for each of its numbers; none: it is no parameter.
    pub fn measured_places(&self, m: &crate::measurements::KeptMeasurement) -> Vec<DrivenParam> {
        let Some(param) = m.param.as_deref() else { return Vec::new() };
        let at = m.after.and_then(|id| self.feature_index(id));
        let feature_name = at.and_then(|i| self.features.get(i)).map(|f| f.name.clone()).unwrap_or_default();
        let active = at.is_some_and(|i| i < self.marker.unwrap_or(usize::MAX));
        let problem = match at {
            None => Some("the step it was measured after was deleted".to_string()),
            Some(_) if !active => Some(format!("it is measured after `{feature_name}`, which is past the history marker")),
            Some(_) => None,
        };
        let of = |(part, &(name, quantity)): (usize, &crate::measurements::Part)| DrivenParam {
            name: crate::measurements::part_name(param, name),
            feature_index: at.unwrap_or(0),
            feature_id: m.after.unwrap_or(0),
            feature_name: feature_name.clone(),
            constraint_id: String::new(),
            value: None,
            is_angle: quantity == Quantity::Kind(Kind::Angle),
            active,
            measured: Some(m.id),
            part,
            quantity,
            problem: problem.clone(),
        };
        m.parts().iter().enumerate().map(of).collect()
    }

    /// The names of kept measurements of several numbers that stand for none of them, with what to
    /// use instead: `Balance` is no number, `Balance.x` is.
    pub(crate) fn measured_without_part(&self) -> impl Iterator<Item = (String, String)> {
        self.measurements.iter().filter_map(|m| {
            let (param, names) = (m.param.clone()?, m.param_names());
            let (first, last) = (names.first()?, names.last()?);
            (names.len() > 1).then(|| (param.clone(), format!("`{param}` has {} numbers: use one of `{first}` to `{last}`", names.len())))
        })
    }

    fn driven_dimensions(&self) -> Vec<DrivenParam> {
        let marker = self.marker.unwrap_or(usize::MAX);
        let mut out = Vec::new();
        for (feature_index, f) in self.features.iter().enumerate() {
            let FeatureKind::Sketch { sketch, .. } = &f.kind else { continue };
            let active = feature_index < marker && !f.suppressed;
            for (cid, name, val, is_angle) in sketch.driven_dimensions() {
                let value = val.filter(|v| v.is_finite()).map(|v| if is_angle { Value::angle(v) } else { Value::length(v) });
                out.push(DrivenParam {
                    name: name.to_string(),
                    feature_index,
                    feature_id: f.id,
                    feature_name: f.name.clone(),
                    constraint_id: cid.to_string(),
                    value,
                    is_angle,
                    active,
                    measured: None,
                    part: 0,
                    quantity: Quantity::Kind(if is_angle { Kind::Angle } else { Kind::Length }),
                    problem: None,
                });
            }
        }
        out
    }

    /// Whether `name` is a read-only parameter: a driven sketch dimension (#14426)
    /// or a kept measurement (#14145).
    pub fn is_driven_param(&self, name: &str) -> bool {
        self.measured_param(name).is_some() || self.is_driven_dimension(name)
    }

    /// What the read-only parameter `name` is.
    pub(crate) fn read_only_word(&self, name: &str) -> &'static str {
        if self.measured_param(name).is_some() { "measurement" } else { "driven dimension parameter" }
    }

    fn is_driven_dimension(&self, name: &str) -> bool {
        self.features.iter().any(|f| match &f.kind {
            FeatureKind::Sketch { sketch, .. } => {
                sketch.constraints.iter().any(|c| c.driven && c.driven_param.as_deref() == Some(name))
                    || sketch.wire_constraints.iter().any(|c| c.driven && c.driven_param.as_deref() == Some(name))
            }
            _ => false,
        })
    }

    /// Metadata for read-only parameter `name`, if any (#14426).
    pub fn driven_param(&self, name: &str) -> Option<DrivenParam> {
        self.driven_dimensions().into_iter().chain(self.measured_params()).find(|d| d.name == name)
    }

    /// Set or clear the read-only parameter name of driven constraint `constraint_id` in sketch
    /// `sketch_id` (#14426). Validates name syntax, uniqueness and timeline ordering.
    pub fn set_driven_dimension_param(&mut self, sketch_id: u64, constraint_id: &str, name: Option<&str>) -> Result<()> {
        let name = name.map(str::trim);
        if let Some(n) = name {
            if let Some(why) = Self::param_name_problem(n) {
                return Err(DocError::Invalid(why));
            }
            let current = self.sketch(sketch_id)?.driven_dimensions().into_iter().find(|(cid, ..)| *cid == constraint_id).map(|(_, p, ..)| p);
            if current != Some(n) && self.name_taken(n) {
                return Err(DocError::Invalid(format!("there is already a parameter `{n}`")));
            }
        }
        let mut next = self.clone();
        let sk = next.sketch_mut(sketch_id)?;
        let mut found = false;
        if let Some(c) = sk.constraints.iter_mut().find(|c| c.id == constraint_id) {
            if !c.driven || !c.kind.is_dimension() {
                return Err(DocError::Invalid(format!("`{constraint_id}` is not a driven dimension")));
            }
            c.driven_param = name.map(str::to_string);
            found = true;
        } else if let Some(c) = sk.wire_constraints.iter_mut().find(|c| c.id == constraint_id) {
            if !c.driven || !c.kind.is_dimension() {
                return Err(DocError::Invalid(format!("`{constraint_id}` is not a driven dimension")));
            }
            c.driven_param = name.map(str::to_string);
            found = true;
        }
        if !found {
            return Err(DocError::Unknown(format!("constraint `{constraint_id}`")));
        }
        next.check_driven_timeline()?;
        *self = next;
        Ok(())
    }

    /// Check that no feature or sketch references a driven dimension defined by itself or a later
    /// sketch in the timeline (directly or through other parameters) (#14426).
    pub fn check_driven_timeline(&self) -> Result<()> {
        if let Some(err) = self.driven_timeline_violations().1 {
            return Err(DocError::Expr(err));
        }
        // A sketch's dimension that would depend on itself through a driven dimension of the same
        // sketch (#11138). Checked here, before a change is kept, and not on every evaluation of
        // the parameters: it solves the sketches that do this.
        // Only a sketch with driven dimensions can: without one, the references of every parameter
        // are not gathered.
        if self.features.iter().any(|f| matches!(&f.kind, FeatureKind::Sketch { sketch, .. } if !sketch.driven_dimensions().is_empty()))
            && let Some((_, err)) = self.own_driven_problem(&crate::driven_own::reference_map(self))
        {
            return Err(DocError::Expr(err));
        }
        Ok(())
    }

    /// Timeline ordering violations for driven sketch dimensions: `(param_errors, first_error)`.
    pub(crate) fn driven_timeline_violations(&self) -> (BTreeMap<String, String>, Option<String>) {
        let mut measured_names: Vec<(String, usize)> = Vec::new();
        let mut driven_owner: BTreeMap<&str, (usize, &str)> = BTreeMap::new();
        let mut measured: BTreeSet<&str> = BTreeSet::new();
        for m in &self.measurements {
            // One without a step has no place to be read before.
            if let Some(at) = m.after.and_then(|id| self.feature_index(id)) {
                measured_names.extend(m.param_names().into_iter().map(|name| (name, at)));
            }
        }
        for (name, at) in &measured_names {
            measured.insert(name.as_str());
            driven_owner.entry(name.as_str()).or_insert((*at, name.as_str()));
        }
        for (i, f) in self.features.iter().enumerate() {
            if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                for (_, name, _, _) in sketch.driven_dimensions() {
                    driven_owner.entry(name).or_insert((i, f.name.as_str()));
                }
            }
        }
        if driven_owner.is_empty() {
            return (BTreeMap::new(), None);
        }
        let mut refs_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (name, e, _) in self.all_param_exprs() {
            refs_map.insert(name, expr::references(&e));
        }
        // For each name, the latest driven dimension it reaches: `(owner feature index, driven
        // name, owner name)`. Found once for all names, from the latest sketch back, so a check
        // is one lookup: walking the references again for every input of every feature took
        // minutes on a long chain of parameters (#23823).
        let mut readers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (name, refs) in &refs_map {
            for r in refs {
                readers.entry(r.as_str()).or_default().push(name.as_str());
            }
        }
        let mut latest_first: Vec<(&str, usize, &str)> = driven_owner.iter().map(|(name, &(idx, owner))| (*name, idx, owner)).collect();
        // (a measurement is taken after its step, so it comes after what the step's sketch measures)
        latest_first.sort_by_key(|&(name, idx, _)| std::cmp::Reverse((idx, measured.contains(name))));
        let mut reaches: BTreeMap<&str, (usize, &str, &str)> = BTreeMap::new();
        for (driven, idx, owner) in latest_first {
            let mut pending = vec![driven];
            while let Some(cur) = pending.pop() {
                if reaches.contains_key(cur) {
                    continue;
                }
                reaches.insert(cur, (idx, driven, owner));
                pending.extend(readers.get(cur).into_iter().flatten().copied());
            }
        }
        // `own`: a driven dimension of the feature itself is allowed (a sketch's planar
        // dimensions, #11138; `own_driven_problem` refuses the loops).
        let first_bad_in = |start: &[String], feat_idx: usize, own: bool| -> Option<String> {
            start.iter().rev().find_map(|name| {
                let &(owner_idx, driven, owner_name) = reaches.get(name.as_str())?;
                let is_measured = measured.contains(driven);
                if owner_idx < feat_idx || (own && owner_idx == feat_idx && !is_measured) {
                    return None;
                }
                if is_measured {
                    return Some(measured_too_late(self, driven, owner_idx, feat_idx));
                }
                Some(if owner_idx == feat_idx {
                    format!("circular reference: driven dimension `{driven}` cannot be used in the sketch `{owner_name}` that defines it")
                } else {
                    format!(
                        "forward reference: driven dimension `{driven}` (from `{owner_name}`) cannot be used before `{owner_name}` in the timeline"
                    )
                })
            })
        };
        let first_bad = |start: &[String], feat_idx: usize| first_bad_in(start, feat_idx, false);
        let mut param_errors: BTreeMap<String, String> = BTreeMap::new();
        let mut first_error: Option<String> = None;
        for (feat_idx, f) in self.features.iter().enumerate() {
            for (k, (_, e, _)) in f.kind.inputs().into_iter().enumerate() {
                let refs = expr::references(&e);
                if let Some(err) = first_bad(&refs, feat_idx) {
                    if let Some(pname) = f.param_names.get(k).filter(|n| !n.is_empty()) {
                        param_errors.entry(pname.clone()).or_insert_with(|| err.clone());
                    }
                    first_error.get_or_insert(err);
                }
            }
            for e in f.kind.placement_exprs() {
                let refs = expr::references(e);
                if let Some(err) = first_bad(&refs, feat_idx) {
                    first_error.get_or_insert(err);
                }
            }
            if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                let planar = sketch.constraints.iter().filter_map(|c| c.param.as_ref()).map(|p| (p, true));
                let wire = sketch.wire_constraints.iter().filter_map(|c| c.param.as_ref()).map(|p| (p, false));
                for (p, own) in planar.chain(wire) {
                    if let Some(err) = first_bad_in(std::slice::from_ref(p), feat_idx, own) {
                        param_errors.entry(p.clone()).or_insert_with(|| err.clone());
                        first_error.get_or_insert(err);
                    }
                }
                for p in &sketch.patterns {
                    for e in p.count_expression.iter().chain(p.expressions.values()).chain(p.kind.row_expressions()) {
                        let refs = expr::references(e);
                        if let Some(err) = first_bad(&refs, feat_idx) {
                            first_error.get_or_insert(err);
                        }
                    }
                }
                for e in sketch.groups.iter().flat_map(|g| g.patterns.iter()).flat_map(|gp| gp.expressions()) {
                    let refs = expr::references(e);
                    if let Some(err) = first_bad(&refs, feat_idx) {
                        first_error.get_or_insert(err);
                    }
                }
                if let Some(err) = first_bad(&text_reads(sketch), feat_idx) {
                    first_error.get_or_insert(err);
                }
            }
            if let FeatureKind::CapturePosition { joints, .. } = &f.kind {
                for e in joints.iter().flat_map(|cj| cj.exprs.iter().flatten()) {
                    let refs = expr::references(e);
                    if let Some(err) = first_bad(&refs, feat_idx) {
                        first_error.get_or_insert(err);
                    }
                }
            }
        }
        (param_errors, first_error)
    }

    /// Whether [`Self::driven_timeline_violations`] gives the parameter `name` an error: a
    /// feature input of that name reads a driven dimension of its own feature or of a later one,
    /// or a sketch dimension of that name one of a later sketch, directly or through other
    /// parameters. The same rule, walked from `name` alone. `index` is
    /// [`Self::param_def_index`].
    fn reads_driven_out_of_order(&self, name: &str, index: &std::collections::HashMap<&str, DefAt<'_>>) -> bool {
        // Places by halves: a measurement is taken after its whole step, later than what the step's
        // own sketch measures.
        let mut measured_names: Vec<(String, usize)> = Vec::new();
        for m in &self.measurements {
            if let Some(at) = m.after.and_then(|id| self.feature_index(id)) {
                measured_names.extend(m.param_names().into_iter().map(|name| (name, 2 * at + 1)));
            }
        }
        let mut driven_owner: BTreeMap<&str, usize> = BTreeMap::new();
        for (name, at) in &measured_names {
            driven_owner.entry(name.as_str()).or_insert(*at);
        }
        for (i, f) in self.features.iter().enumerate() {
            if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                for (_, driven, _, _) in sketch.driven_dimensions() {
                    driven_owner.entry(driven).or_insert(2 * i);
                }
            }
        }
        if driven_owner.is_empty() {
            return false;
        }
        // The latest feature owning a driven dimension that `start` reads, however far.
        let latest = |start: Vec<String>| -> Option<usize> {
            let mut seen = BTreeSet::new();
            let mut pending = start;
            let mut found = None;
            while let Some(cur) = pending.pop() {
                if !seen.insert(cur.clone()) {
                    continue;
                }
                if let Some(&owner) = driven_owner.get(cur.as_str()) {
                    found = found.max(Some(owner));
                }
                if let Some(at) = index.get(cur.as_str()) {
                    pending.extend(expr::references(at.expr()));
                }
            }
            found
        };
        let mut own_latest = None;
        for (feat_idx, f) in self.features.iter().enumerate() {
            if f.param_names.iter().any(|n| n == name) {
                for (k, (_, e, _)) in f.kind.inputs().into_iter().enumerate() {
                    if f.param_names.get(k).is_some_and(|n| n == name) && latest(expr::references(&e)).is_some_and(|owner| owner >= 2 * feat_idx) {
                        return true;
                    }
                }
            }
            if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                let named = |p: &Option<String>| p.as_deref() == Some(name);
                let planar = sketch.constraints.iter().filter(|c| named(&c.param)).map(|_| true);
                let wire = sketch.wire_constraints.iter().filter(|c| named(&c.param)).map(|_| false);
                for own in planar.chain(wire) {
                    let owner = *own_latest.get_or_insert_with(|| latest(vec![name.to_string()]));
                    if owner.is_some_and(|owner| owner > 2 * feat_idx || (!own && owner == 2 * feat_idx)) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Whether `n` names an actual parameter row (stored user/model parameter, text parameter,
    /// named feature input or driven dimension), excluding namespace folders.
    pub fn has_parameter(&self, n: &str) -> bool {
        self.param(n).is_some()
            || self.text_param(n).is_some()
            || self.features.iter().any(|f| f.param_names.iter().any(|x| x == n))
            || self.is_driven_param(n)
    }

    pub(crate) fn name_taken(&self, n: &str) -> bool {
        self.user_parameter_groups.roots().any(|name| name == n) || self.has_parameter(n) || self.measured_param(n).is_some()
    }

    /// Every name a parameter, a text parameter or a feature input has (the names `name_taken` refuses), to gather once:
    /// asking `name_taken` for each candidate searched the whole design once per candidate, quadratic in the named inputs.
    pub(crate) fn taken_names(&self) -> impl Iterator<Item = &str> {
        let inputs = self.features.iter().flat_map(|f| f.param_names.iter().map(String::as_str));
        self.params
            .iter()
            .map(|p| p.name.as_str())
            .chain(self.text_params.iter().map(|p| p.name.as_str()))
            .chain(inputs)
            .chain(self.user_parameter_groups.roots())
    }

    /// The first of `base`, `base2`, `base3`, … that no parameter or feature input has.
    fn free_name(&self, base: &str) -> String {
        let taken: std::collections::HashSet<&str> = self.taken_names().collect();
        // One candidate more than there are names, so one of them is free.
        (1..=taken.len() + 1)
            .map(|n| if n == 1 { base.to_string() } else { format!("{base}{n}") })
            .find(|name| !taken.contains(name.as_str()))
            .unwrap_or_else(|| base.to_string())
    }

    /// The first of `base`, `base2`, `base3`, … that names nothing yet: no parameter, text
    /// parameter, feature input or driven dimension. Suggests a name a person can keep.
    pub fn free_param_name(&self, base: &str) -> String {
        // One candidate more than there are names, so one of them is free.
        let names = self.params.len() + self.text_params.len() + self.features.iter().map(|f| f.param_names.len()).sum::<usize>();
        (1..=names + self.driven_names().count() + self.user_parameter_groups.groups.len() + 1)
            .map(|n| if n == 1 { base.to_string() } else { format!("{base}{n}") })
            .find(|name| !self.name_taken(name))
            .unwrap_or_else(|| base.to_string())
    }

    /// The next free `dN` name.
    pub fn next_d_name(&self) -> String {
        self.free_d_names().next().unwrap_or_else(|| "d1".into())
    }

    /// Available model parameter names in order, including when an edit adds several inputs.
    pub fn free_d_names(&self) -> impl Iterator<Item = String> + use<> {
        // Their numbers, so trying d1, d2 … writes no names: a design with thousands of named
        // inputs wrote that many for every new one.
        let taken = numbers_after("d", self.taken_names().chain(self.driven_names()));
        (1..=u64::MAX).filter(move |n| !taken.contains(n)).map(|n| format!("d{n}"))
    }

    /// The names of the sketches' named driven dimensions and of the kept measurements (read-only
    /// parameters).
    pub(crate) fn driven_names(&self) -> impl Iterator<Item = &str> {
        let measured = self.measurements.iter().filter_map(|m| m.param.as_deref());
        self.features
            .iter()
            .filter_map(|f| match &f.kind {
                FeatureKind::Sketch { sketch, .. } => Some(sketch.driven_dimension_params()),
                _ => None,
            })
            .flatten()
            .map(String::as_str)
            .chain(measured)
    }

    /// Give a feature's inputs parameter names (keeping existing names in place).
    pub fn name_feature_inputs(&mut self, id: u64) {
        let Some(idx) = self.feature_index(id) else { return };
        let n = self.features.get(idx).map(|f| f.kind.inputs().len()).unwrap_or(0);
        let missing = self.features.get(idx).is_some_and(|f| (0..n).any(|k| f.param_names.get(k).is_none_or(|x| x.is_empty())));
        if missing {
            // Text parameters too, as `next_d_name` counts them: an input never takes a text parameter's name,
            // nor a named driven dimension's, as `free_d_names` and the file reader leave those out too.
            let taken = numbers_after("d", self.taken_names().chain(self.driven_names()));
            let mut next = 1u64;
            if let Some(f) = self.features.get_mut(idx) {
                if f.param_names.len() < n {
                    f.param_names.resize(n, String::new());
                }
                for slot in f.param_names.iter_mut().take(n) {
                    if !slot.is_empty() {
                        continue;
                    }
                    while taken.contains(&next) {
                        next += 1;
                    }
                    *slot = format!("d{next}");
                    next += 1;
                }
            }
        }
        if let Some(f) = self.features.get_mut(idx) {
            f.param_names.truncate(n);
        }
    }

    /// Repair a loaded timeline in one pass, with the names `name_feature_inputs` gives feature
    /// by feature. Each input without a name takes the lowest free `dN`, counting the names of
    /// parameters and of every feature (later ones too) as taken, without a document scan for
    /// every `dN` candidate and without a search that starts again from a low number.
    pub(crate) fn name_all_feature_inputs(&mut self) {
        let mut taken: BTreeMap<String, usize> = BTreeMap::new();
        for name in self
            .params
            .iter()
            .map(|p| p.name.as_str())
            .chain(self.text_params.iter().map(|p| p.name.as_str()))
            .chain(self.features.iter().flat_map(|f| f.param_names.iter().map(String::as_str)))
            .chain(self.user_parameter_groups.roots())
        {
            *taken.entry(name.to_string()).or_default() += 1;
        }
        for name in self.driven_names() {
            *taken.entry(name.to_string()).or_default() += 1;
        }
        // `next` never goes down. Every `dN` with N below it is taken or in `freed` (the names
        // that surplus names gave back), so the lowest free name is the lowest of `freed`, or else
        // the first free one from `next` up. The search passes each taken name at most once.
        let mut next = 1usize;
        let mut freed: BTreeSet<usize> = BTreeSet::new();
        for f in &mut self.features {
            let n = f.kind.inputs().len();
            for k in 0..n {
                if f.param_names.get(k).is_some_and(|name| !name.is_empty()) {
                    continue;
                }
                let name = match freed.pop_first() {
                    Some(i) => format!("d{i}"),
                    None => loop {
                        #[cfg(test)]
                        INPUT_NAME_TRIES.set(INPUT_NAME_TRIES.get() + 1);
                        let name = format!("d{next}");
                        next += 1;
                        if !taken.contains_key(&name) {
                            break name;
                        }
                    },
                };
                if f.param_names.len() <= k {
                    f.param_names.resize(k + 1, String::new());
                }
                // Empty slots cannot collide with a generated name.
                if let Some(slot) = f.param_names.get_mut(k) {
                    *slot = name.clone();
                }
                taken.insert(name, 1);
            }
            // Match the single-feature repair: surplus names become available only after
            // this feature has been repaired. Counts preserve names shared with parameters.
            for name in f.param_names.drain(n..) {
                if let Some(count) = taken.get_mut(&name) {
                    *count -= 1;
                    if *count == 0 {
                        taken.remove(&name);
                        // A freed name at or above `next` is left to the search, which reads `taken`.
                        if let Some(i) = name.strip_prefix('d').and_then(|s| s.parse::<usize>().ok())
                            && name == format!("d{i}")
                            && i > 0
                            && i < next
                        {
                            freed.insert(i);
                        }
                    }
                }
            }
        }
    }

    /// Change a parameter: a stored one, or a feature input by its name.
    /// A typed length that is a bare number means the design's units: it gets that unit written
    /// in (feature inputs are stored in mm otherwise). Anything else is returned unchanged.
    pub fn with_design_unit(&self, e: &str, kind: Kind) -> String {
        // A definition's value reads as the value would (#4071): `w = 2` is `w = 2 in`.
        if let Some((name, rhs)) = expr::definition(e)
            && expr::is_bare_number(rhs)
        {
            return format!("{name} = {}", self.with_design_unit(rhs, kind));
        }
        let u = self.units.trim();
        let bare = expr::is_bare_number(e);
        if kind == Kind::Length && bare && !u.is_empty() && u != "mm" && expr::unit_info(u).is_some_and(|(k, _)| k == Kind::Length) {
            format!("{} {u}", e.trim())
        } else {
            e.to_string()
        }
    }

    /// A sheet metal or plastic rule's expression `e` read as a feature reads its own (#9015): a
    /// bare number beside a parameter or the rule's `Thickness` is in the rule's `units` (the
    /// design's when it was typed; mm when empty), so `w - 0.15` typed in an inch design is
    /// 0.15 in less than `w`. A bare number on its own keeps its saved reading.
    pub(crate) fn rule_expr(units: &str, e: &str, lookup: &dyn Fn(&str) -> Result<Value>, kind: Kind) -> Result<f64> {
        let scale = doc_len(units.trim());
        if kind == Kind::Length && scale != 1.0 && !expr::is_literal(e) {
            let defaults = expr::Defaults { len: scale, ..expr::Defaults::default() };
            return expr::eval_with_defaults(e, lookup, defaults)?.to_kind_in(kind, defaults);
        }
        expr::eval_with(e, lookup)?.to_kind(kind)
    }

    /// The `units` a sheet metal or plastic rule typed in this design reads its bare numbers in:
    /// the design's length unit, kept empty for mm (as a rule saved before reads them).
    pub fn rule_units(&self) -> String {
        if doc_len(self.units.trim()) == 1.0 { String::new() } else { self.units.trim().to_string() }
    }

    /// A measured length (mm) written as a value in the design's units, with its unit: `1 in`
    /// for 25.4 mm in an inch design. Kept to the micrometre, as a millimetre value would be, so
    /// a dimension that restates the geometry moves nothing. Returns (unit, expression).
    pub fn design_length(&self, mm: f64) -> (String, String) {
        self.design_length_to(mm, 6)
    }

    /// [`Document::design_length`] for a measured value that must not move its geometry (Auto
    /// Constrain, #26188): kept to a picometre, which only drops floating-point noise.
    pub fn measured_length(&self, mm: f64) -> (String, String) {
        self.design_length_to(mm, 12)
    }

    /// `mm` as an expression in the design's units, to `places` decimal places of a millimetre.
    fn design_length_to(&self, mm: f64, places: i32) -> (String, String) {
        let u = self.units.trim();
        let per_unit = match expr::unit_info(u) {
            Some((Kind::Length, s)) if u != "mm" && s.is_finite() && s > 0.0 => s,
            _ => {
                let scale = 10f64.det_powi(places);
                return ("mm".into(), format!("{} mm", (mm * scale).round() / scale));
            }
        };
        let decimals = (f64::from(places) + per_unit.det_log10()).ceil().clamp(0.0, 18.0) as usize;
        let text = format!("{:.*}", decimals, mm / per_unit);
        let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
        let text = if text == "-0" { "0" } else { text };
        (u.into(), format!("{text} {u}"))
    }

    /// Every length input of every feature as the geometry reads it (mm; a unit-less result is
    /// in the design's units), for checking that an edit moves nothing.
    pub fn length_inputs(&self) -> Vec<Option<f64>> {
        let read = self.length_reader();
        self.features.iter().flat_map(|f| f.kind.inputs()).filter(|(_, _, k)| *k == Kind::Length).map(|(_, e, _)| read(&e)).collect()
    }

    /// Feature `feature`'s length input `label` as the geometry reads it, as [`Document::length_inputs`]
    /// reads each; `None` when it has none so labelled, or it doesn't evaluate.
    pub fn length_input(&self, feature: u64, label: &str) -> Option<f64> {
        let inputs = self.feature(feature)?.kind.inputs();
        let (_, e, _) = inputs.iter().find(|(l, _, k)| *l == label && *k == Kind::Length)?;
        self.length_reader()(e)
    }

    /// How a length expression reads, with the design's parameters as they are now: the one rule
    /// of [`Document::length_inputs`] and [`Document::length_input`].
    pub(crate) fn length_reader(&self) -> impl Fn(&str) -> Option<f64> {
        let (vals, _) = self.param_values();
        let scale = expr::unit_info(self.units.trim()).filter(|(k, _)| *k == Kind::Length).map(|(_, s)| s).unwrap_or(1.0);
        move |e: &str| {
            let look = |n: &str| vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`")));
            let d = if expr::is_literal(e) { expr::Defaults::default() } else { expr::Defaults { len: scale, ..expr::Defaults::default() } };
            expr::eval_with_defaults(e, &look, d).and_then(|v| v.to_kind_in(Kind::Length, d)).ok()
        }
    }

    /// `e` for the feature input `name` of `kind`, with the `unit` given for it: a plain number gets
    /// the unit written after it, as a parameter in that unit would read it. An input keeps no unit
    /// of its own, so an expression whose value would be another one in that unit is refused, and so
    /// is a unit of another kind. An empty unit is none given.
    fn with_given_unit(&self, name: &str, e: &str, kind: Kind, unit: &str) -> Result<String> {
        let unit = unit_spelling(unit.trim());
        if unit.is_empty() {
            return Ok(e.to_string());
        }
        let Some((of, size)) = expr::unit_info(unit) else {
            return Err(DocError::Expr(expr::unit_problem(unit).unwrap_or_else(|| format!("unknown unit `{unit}`"))));
        };
        if of != kind {
            return Err(DocError::Invalid(format!("`{name}` takes {}, so its unit can't be `{unit}`", expr::kind_word(kind))));
        }
        if kind == Kind::Unitless {
            return Ok(e.to_string());
        }
        if expr::is_bare_number(e) {
            return Ok(format!("{} {unit}", e.trim()));
        }
        let (vals, _) = self.param_values();
        let look = |n: &str| vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`")));
        let value = |d: expr::Defaults| expr::eval_with_defaults(e, &look, d).and_then(|v| v.to_kind_in(kind, d));
        let own = expr::Defaults { len: doc_len(self.units.trim()), ..expr::Defaults::default() };
        let given = match kind {
            Kind::Length => expr::Defaults { len: size, ..own },
            Kind::Angle => expr::Defaults { ang: size, ..own },
            Kind::Mass => expr::Defaults { mass: size, ..own },
            Kind::Volume => expr::Defaults { vol: size, ..own },
            Kind::Area => expr::Defaults { area: size, ..own },
            Kind::Unitless => own,
        };
        match (value(own), value(given)) {
            (Ok(a), Ok(b)) if (a - b).abs() > 1e-9 * a.abs().max(b.abs()) => Err(DocError::Invalid(format!(
                "`{name}` is a feature's size, which has no unit of its own: write `{unit}` after the numbers in `{}` instead of giving `unit`",
                e.trim()
            ))),
            // The same either way, or an error the change reports itself.
            _ => Ok(e.to_string()),
        }
    }

    pub fn change_param(&mut self, name: &str, expr_s: &str, unit: Option<&str>, comment: Option<&str>) -> Result<()> {
        if self.is_driven_param(name) {
            return Err(DocError::Invalid(format!("`{name}` is a read-only {} and cannot be edited", self.read_only_word(name))));
        }
        let hit = self.features.iter().enumerate().find_map(|(i, f)| f.param_names.iter().position(|n| n == name).map(|k| (i, k)));
        let Some((i, k)) = hit else { return self.set_param(name, expr_s, unit, comment) };
        if expr_s.len() > 4096 {
            return Err(DocError::Expr("expression too long".into()));
        }
        let mut next = self.clone();
        let kind = self.features.get(i).and_then(|f| f.kind.inputs().get(k).map(|x| x.2)).unwrap_or(Kind::Unitless);
        let expr_s = self.with_given_unit(name, expr_s, kind, unit.unwrap_or_default())?;
        let expr_s = self.with_design_unit(&expr_s, kind);
        if let Some(f) = next.features.get_mut(i)
            && let Some((_, e, _)) = f.kind.inputs_mut().into_iter().nth(k)
        {
            *e = expr_s.clone().into();
        }
        if let Some(c) = comment {
            next.param_comments.insert(name.to_string(), c.to_string());
        }
        let (_, errors) = next.param_values();
        if let Some(e) = errors.get(name) {
            return Err(DocError::Expr(e.clone()));
        }
        next.check_driven_timeline()?;
        *self = next;
        Ok(())
    }

    /// Change existing expressions against their final dependency graph, independent of
    /// column order. Unlike `change_param`, this never creates a missing parameter.
    pub fn change_params_atomic(&mut self, changes: &[(String, String)]) -> Result<()> {
        if changes.len() > crate::config::MAX_COLUMNS {
            return Err(DocError::Invalid("too many parameter changes".into()));
        }
        let mut names = BTreeSet::new();
        let mut changed = BTreeSet::new();
        let (_, before_errors) = self.param_values();
        let mut next = self.clone();
        for (name, expression) in changes {
            if !names.insert(name.clone()) {
                return Err(DocError::Invalid(format!("duplicate parameter `{name}`")));
            }
            if expression.len() > 4096 || expression.trim().is_empty() {
                return Err(DocError::Expr("expression is empty or too long".into()));
            }
            if next.is_driven_param(name) {
                return Err(DocError::Invalid(format!("`{name}` is a read-only {} and cannot be edited", next.read_only_word(name))));
            }
            if let Some(p) = next.text_params.iter_mut().find(|p| p.name == *name) {
                let built = self.builds_text(expression);
                let text = if built { expression.trim().to_string() } else { crate::text_params::unquote(expression) };
                if p.text != text || p.built != built {
                    changed.insert(name.clone());
                }
                p.text = text;
                p.built = built;
                continue;
            }
            if let Some(p) = next.params.iter_mut().find(|p| p.name == *name) {
                if p.expr != expression.trim() {
                    changed.insert(name.clone());
                }
                p.expr = expression.trim().to_string();
                continue;
            }
            let hit = next.features.iter().enumerate().find_map(|(i, f)| f.param_names.iter().position(|n| n == name).map(|k| (i, k)));
            let Some((i, k)) = hit else { return Err(DocError::Unknown(format!("parameter `{name}`"))) };
            let kind = next.features.get(i).and_then(|f| f.kind.inputs().get(k).map(|x| x.2)).unwrap_or(Kind::Unitless);
            let normalized = next.with_design_unit(expression, kind);
            let Some(feature) = next.features.get_mut(i) else { return Err(DocError::Unknown(format!("parameter `{name}`"))) };
            let Some((_, target, _)) = feature.kind.inputs_mut().into_iter().nth(k) else {
                return Err(DocError::Unknown(format!("parameter `{name}`")));
            };
            if *target != normalized {
                changed.insert(name.clone());
            }
            *target = normalized.into();
        }
        let (vals, errors) = next.param_values();
        if let Some(name) = next.param_to_blame(&errors, &before_errors, &changed)
            && let Some(error) = errors.get(name)
        {
            return Err(DocError::Expr(format!("parameter `{name}`: {error}")));
        }
        // A text built from parameters must come to a text, read with this batch's numbers: an unknown
        // name or a circle is refused here as it is for one change (#26038).
        for p in next.text_params.iter().filter(|p| p.built && changed.contains(&p.name)) {
            if let Err(e) = next.text_value(&p.name, &vals) {
                return Err(DocError::Expr(format!("parameter `{}`: {}", p.name, e.to_string().trim_start_matches("expression: "))));
            }
        }
        next.check_driven_timeline()?;
        *self = next;
        Ok(())
    }

    /// The parameter to name when the change of `changed` is refused: of the `errors` it leaves in
    /// `changed` or adds to those there were `before`, first one of a changed parameter, and among
    /// those first one whose own expression is wrong. A parameter that reads a wrong one has an
    /// error too, and its name may sort first (#37610).
    fn param_to_blame<'e>(
        &self,
        errors: &'e BTreeMap<String, String>,
        before: &BTreeMap<String, String>,
        changed: &BTreeSet<String>,
    ) -> Option<&'e str> {
        let mut refused = errors.keys().filter(|n| changed.contains(*n) || !before.contains_key(*n)).peekable();
        refused.peek()?;
        let exprs: BTreeMap<String, String> = self.param_defs().into_iter().map(|d| (d.name, d.expr)).collect();
        let reads_a_wrong_one = |n: &String| exprs.get(n).is_some_and(|e| expr::references(e).iter().any(|r| r != n && errors.contains_key(r)));
        refused.min_by_key(|n| (!changed.contains(*n), reads_a_wrong_one(n))).map(String::as_str)
    }

    /// The parameters table (user, sketch dimensions, driven dimensions, feature inputs).
    pub fn param_rows(&self) -> Vec<ParamRow> {
        self.param_rows_with(None)
    }

    /// [`Document::param_rows`], using live evaluated driven dimension values when provided (#14426).
    pub fn param_rows_with(&self, live_driven: Option<&BTreeMap<String, Value>>) -> Vec<ParamRow> {
        self.param_rows_inner(live_driven, true)
    }

    /// Lighter [`Document::param_rows_with`] for expression completions: skips reference and
    /// `used_by` analysis across all features, which completion suggestions never read (#24011).
    pub fn param_completion_rows_with(&self, live_driven: Option<&BTreeMap<String, Value>>) -> Vec<ParamRow> {
        self.param_rows_inner(live_driven, false)
    }

    fn param_rows_inner(&self, live_driven: Option<&BTreeMap<String, Value>>, with_usage: bool) -> Vec<ParamRow> {
        let (vals, errs) = self.param_values_with(live_driven);
        // The names each text parameter built from parameters reads (#26038).
        let text_refs: BTreeMap<String, Vec<String>> =
            self.text_params.iter().filter(|p| p.built).map(|p| (p.name.clone(), crate::text_params::references(&p.text))).collect();
        // Who reads each built text parameter, in one pass over those references: asking per text
        // parameter which texts read it walked every reference once per text parameter (#29895).
        let mut built_readers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (n, reads) in &text_refs {
            for x in reads {
                built_readers.entry(x.as_str()).or_default().push(n.as_str());
            }
        }
        let (refs, users, text_readers): (BTreeMap<String, Vec<String>>, BTreeMap<String, Vec<String>>, BTreeMap<String, Vec<String>>) = if with_usage
        {
            let all = self.all_param_exprs();
            let refs: BTreeMap<String, Vec<String>> = all.iter().map(|(n, e, _)| (n.clone(), expr::references(e))).collect();
            // Who uses each name, in name order: one pass over the references (a design an agent
            // built names every feature input, so a search per row was quadratic).
            let mut users: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (k, r) in refs.iter().chain(&text_refs) {
                for x in r {
                    users.entry(x.clone()).or_default().push(k.clone());
                }
            }
            // A feature that reads a parameter itself (a sketch point at `a`) is one of its users
            // too, named as `parameters.graph` names it (#12293).
            let rules = self.rule_reads();
            let reads: Vec<(String, BTreeSet<String>)> =
                self.features.iter().map(|f| (format!("Feature:{}", f.name), Self::feature_reads(f, &rules))).collect();
            for (feature, names) in &reads {
                for n in names {
                    users.entry(n.clone()).or_default().push(feature.clone());
                }
            }
            // The sketches whose texts' words read each name, in timeline order, found in one pass
            // over the features. Asking for each text parameter's readers in turn walked every
            // feature once per text parameter.
            let mut text_readers: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for f in &self.features {
                let mut names = BTreeSet::new();
                if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                    names.extend(sketch.text_word_exprs().into_iter().flat_map(|e| crate::text_params::references(e)));
                }
                names.extend(f.kind.size_references());
                for n in names {
                    text_readers.entry(n).or_default().push(format!("Feature:{}", f.name));
                }
            }
            (refs, users, text_readers)
        } else {
            (BTreeMap::new(), BTreeMap::new(), BTreeMap::new())
        };
        let used_by = |n: &str| -> Vec<String> { users.get(n).cloned().unwrap_or_default() };
        let value = |n: &str, k: Kind| {
            vals.get(n).and_then(|v| v.to_kind(k).ok()).map(|x| if k == Kind::Angle { x.to_degrees() } else { x }).map(expr::round_reported)
        };
        // `value` is mm / degrees in every row (#10747); the parameter's own unit goes to
        // `display_value`. Both carry the number a person would read, not the float noise.
        let unified = |n: &str| vals.get(n).map(|v| expr::round_reported(expr::reported_value(*v)));
        // A user parameter's own unit is that of the first parameter of its name, as
        // `param_display_value` finds it, looked up here without a search of the list per row.
        let mut units: BTreeMap<&str, &str> = BTreeMap::new();
        for p in &self.params {
            units.entry(p.name.as_str()).or_insert(p.unit.as_str());
        }
        let mut rows = Vec::new();
        for p in &self.params {
            let unit = units.get(p.name.as_str()).copied().unwrap_or(p.unit.as_str());
            rows.push(ParamRow {
                name: p.name.clone(),
                expression: p.expr.clone(),
                unit: p.unit.clone(),
                value: unified(&p.name),
                display_value: vals.get(&p.name).map(|v| expr::round_reported(expr::value_in_unit(*v, unit))),
                error: errs.get(&p.name).cloned(),
                comment: p.comment.clone(),
                source: if p.model { "sketch" } else { "user" },
                feature: None,
                input: None,
                favorite: self.favorites.contains(&p.name),
                uses: refs.get(&p.name).cloned().unwrap_or_default(),
                used_by: used_by(&p.name),
                text: None,
                read_only: false,
            });
        }
        let measured = self.measured_params();
        for d in self.driven_dimensions().into_iter().chain(measured) {
            let unit = d.unit(&self.units);
            let is_measured = d.measured.is_some();
            // Nothing reads it yet, so it was not measured: no error of anything.
            let error = errs.get(&d.name).cloned().or_else(|| d.problem.is_some().then(|| d.no_number()));
            let v = vals.get(&d.name).or_else(|| live_driven.filter(|_| is_measured && error.is_none())?.get(&d.name)).copied();
            rows.push(ParamRow {
                name: d.name.clone(),
                expression: if is_measured { "(measured)" } else { "(driven)" }.into(),
                unit: unit.clone(),
                value: v.map(|v| expr::round_reported(expr::reported_value(v))),
                display_value: v.map(|v| expr::round_reported(d.quantity.in_unit(v, &self.units))),
                error,
                comment: self.param_comments.get(&d.name).cloned().unwrap_or_default(),
                source: if is_measured { "measured" } else { "driven" },
                feature: Some(d.feature_name).filter(|n| !n.is_empty()),
                input: Some(if is_measured { "Measurement" } else { "Driven Dimension" }),
                favorite: self.favorites.contains(&d.name),
                uses: Vec::new(),
                used_by: used_by(&d.name),
                text: None,
                read_only: true,
            });
        }
        for f in &self.features {
            for (name, (label, e, k)) in f.param_names.iter().zip(f.kind.inputs()) {
                if name.is_empty() {
                    continue;
                }
                rows.push(ParamRow {
                    name: name.clone(),
                    expression: e,
                    unit: k.default_unit().into(),
                    value: value(name, k),
                    // A feature input's own unit is mm / deg, so its display value is its value.
                    display_value: value(name, k),
                    error: errs.get(name).cloned(),
                    comment: self.param_comments.get(name).cloned().unwrap_or_default(),
                    source: "feature",
                    feature: Some(f.name.clone()),
                    input: Some(label),
                    favorite: self.favorites.contains(name),
                    uses: refs.get(name).cloned().unwrap_or_default(),
                    used_by: used_by(name),
                    text: None,
                    read_only: false,
                });
            }
        }
        // One index of the text parameters for the whole listing: reading each built text's words
        // looks up every name it reads, and a scan of the text list per name made many text
        // parameters quadratic to list (#29895).
        let text_lookup = crate::text_params::TextLookup::new(&self.text_params);
        for p in &self.text_params {
            // A text built from parameters shows what it comes to now, or why it can't. A plain text
            // shows its own text: looking it up by name would show another row's when two share a name.
            let (text, error) = if !p.built {
                (p.text.clone(), None)
            } else {
                match self.text_value_indexed(&text_lookup, &p.name, &vals) {
                    Ok(text) => (text, None),
                    Err(e) => (p.text.clone(), Some(e.to_string())),
                }
            };
            let mut readers = text_readers.get(&p.name).cloned().unwrap_or_default();
            if let Some(readers_of_it) = built_readers.get(p.name.as_str()) {
                readers.extend(readers_of_it.iter().map(|&n| n.to_string()));
            }
            rows.push(ParamRow {
                name: p.name.clone(),
                expression: p.text.clone(),
                unit: crate::text_params::TEXT_UNIT.into(),
                value: None,
                display_value: None,
                error,
                comment: p.comment.clone(),
                source: "user",
                feature: None,
                input: None,
                favorite: self.favorites.contains(&p.name),
                uses: text_refs.get(&p.name).cloned().unwrap_or_default(),
                used_by: readers,
                text: Some(text),
                read_only: false,
            });
        }
        rows
    }

    /// Move user parameter `name` to just before (or with `after`, just after) user parameter
    /// `target`: the order the Parameters dialog lists them in. Nothing else changes.
    pub fn move_user_param(&mut self, name: &str, target: &str, after: bool) -> Result<()> {
        fn user(params: &[crate::Param], n: &str) -> Option<usize> {
            params.iter().position(|p| p.name == n && !p.model)
        }
        let (Some(from), Some(_)) = (user(&self.params, name), user(&self.params, target)) else {
            let missing = if user(&self.params, name).is_none() { name } else { target };
            return Err(DocError::Unknown(format!("user parameter `{missing}`")));
        };
        if name == target {
            return Err(DocError::Invalid("a parameter cannot move next to itself".into()));
        }
        let moved = self.params.remove(from);
        let at = user(&self.params, target).map_or(self.params.len(), |i| if after { i + 1 } else { i });
        self.params.insert(at, moved);
        Ok(())
    }

    pub fn set_favorite(&mut self, name: &str, on: bool) -> Result<()> {
        if !self.has_parameter(name) {
            return Err(DocError::Unknown(format!("parameter `{name}`")));
        }
        if on {
            self.favorites.insert(name.to_string());
        } else {
            self.favorites.remove(name);
        }
        Ok(())
    }

    /// User parameters as CSV (`name,unit,expression,value,comment`). The `value` column is the
    /// number in the `unit` column, rounded for reading (#10747); import reads `expression`. A text
    /// field a spreadsheet would run as a formula is written as text ([`crate::csv`]).
    pub fn params_csv(&self) -> String {
        let q = crate::csv::field;
        let mut out = String::from("name,unit,expression,value,comment,favorite\n");
        for r in self.param_rows().into_iter().filter(|r| r.source == "user") {
            let expression = self.text_param(&r.name).map_or_else(|| r.expression.clone(), |p| crate::text_params::exported(&p.text, p.built));
            out += &format!(
                "{},{},{},{},{},{}\n",
                q(&r.name),
                q(&r.unit),
                q(&expression),
                r.display_value.or(r.value).map(|v| format!("{v}")).unwrap_or_default(),
                q(&r.comment),
                r.favorite
            );
        }
        out
    }

    /// Import user parameters (CSV with a header, or JSON `[{name, expression, unit?, comment?,
    /// favorite?}]`): existing ones are updated, new ones added, all checked before anything
    /// changes. A `favorite` column or field, which export writes, sets or clears the favourite mark.
    pub fn import_params(&mut self, text: &str) -> Result<Vec<String>> {
        // An editor may put a byte order mark in front of a JSON list; it is not part of the JSON.
        let json = text.strip_prefix('\u{feff}').unwrap_or(text);
        let rows: Vec<ImportRow> = if json.trim_start().starts_with('[') {
            let v: serde_json::Value = serde_json::from_str(json).map_err(|e| DocError::Invalid(format!("parameters JSON: {e}")))?;
            v.as_array()
                .ok_or_else(|| DocError::Invalid("parameters JSON must be a list".into()))?
                .iter()
                .map(|r| {
                    let s = |k: &str| r.get(k).and_then(|x| x.as_str().map(str::to_string).or_else(|| x.as_f64().map(|n| n.to_string())));
                    Ok((
                        s("name").ok_or_else(|| DocError::Invalid("a parameter without `name`".into()))?,
                        s("expression").or_else(|| s("value")).unwrap_or_default(),
                        s("unit"),
                        s("comment"),
                        match r.get("favorite") {
                            None | Some(serde_json::Value::Null) => None,
                            Some(serde_json::Value::Bool(b)) => Some(*b),
                            Some(other) => Some(favorite_mark(other.as_str().unwrap_or_default())?),
                        },
                        r.get("value").and_then(serde_json::Value::as_f64),
                    ))
                })
                .collect::<Result<_>>()?
        } else {
            let text = crate::csv::line_feeds(text.strip_prefix('\u{feff}').unwrap_or(text));
            let mut records = split_csv(&text, '\n');
            let header_line = records.next().unwrap_or_default();
            let separator = crate::csv::separator(header_line);
            let header = csv_fields(header_line, separator)?;
            let col = |n: &str| header.iter().position(|h| h.trim().eq_ignore_ascii_case(n));
            let (Some(ni), Some(ei)) = (col("name"), col("expression").or(col("value"))) else {
                return Err(DocError::Invalid("the CSV needs `name` and `expression` columns".into()));
            };
            let (ui, ci, fi, vi) = (col("unit"), col("comment"), col("favorite"), col("value"));
            records
                .filter(|record| !record.trim().is_empty())
                .take(MAX_PARAMS + 1)
                .map(|record| {
                    let c = csv_fields(record, separator)?;
                    let get = |i: Option<usize>| i.and_then(|i| c.get(i)).map(|s| s.trim().to_string());
                    let comment = ci.and_then(|i| c.get(i)).cloned();
                    let favorite = match get(fi).filter(|mark| !mark.is_empty()) {
                        Some(mark) => Some(favorite_mark(&mark)?),
                        None => None,
                    };
                    // A spreadsheet may write the number back with a decimal comma.
                    let value = get(vi).and_then(|v| v.replace(',', ".").parse().ok());
                    Ok((get(Some(ni)).unwrap_or_default(), get(Some(ei)).unwrap_or_default(), get(ui), comment, favorite, value))
                })
                .collect::<Result<_>>()?
        };
        if rows.len() > MAX_PARAMS {
            return Err(DocError::Invalid("too many parameters".into()));
        }
        let own_values: BTreeSet<&str> = self.features.iter().flat_map(|f| f.param_names.iter().map(String::as_str)).collect();
        let mut row_by_name: BTreeMap<&str, usize> = BTreeMap::new();
        let mut previous_row = vec![None; rows.len()];
        let mut text_rows = vec![false; rows.len()];
        for (index, (name, expression, unit, ..)) in rows.iter().enumerate() {
            // Validate before reference extraction, which caches expressions independently
            // of the document transaction.
            if expression.len() > 4096 {
                return Err(DocError::Expr("expression too long".into()));
            }
            previous_row[index] = row_by_name.insert(name, index);
            let was_text = previous_row[index].map_or(self.text_param(name).is_some(), |previous| text_rows[previous]);
            // A feature's own value is a number, whatever unit its row gives (`import_row`).
            text_rows[index] = !own_values.contains(name.as_str()) && unit.as_deref().map_or(was_text, crate::text_params::is_text_unit);
        }
        let imported = self.with_imported_rows(&rows, &text_rows);
        // A table is typed too: `2 500 mm` in it would come in as 1000 mm. Nothing is guessed, and
        // every such row is named, so that the file can be put right in one go. A table exported from
        // an older design that holds such a product has the product in its `value` column too, so
        // that row is what it says.
        let is_product = |name: &str, given: Option<f64>| {
            let read = imported.as_ref().ok().and_then(|(next, vals)| next.param_display_value(vals, name));
            given.zip(read).is_some_and(|(given, read)| (given - read).abs() <= 1e-9 * read.abs())
        };
        let mut separated = rows.iter().zip(&text_rows).filter(|(_, is_text)| !**is_text).filter_map(|((name, expression, .., value), _)| {
            let why = expr::thousands_separator(expression)?;
            (!is_product(name, *value)).then(|| format!("`{name}`: {why}"))
        });
        let named: Vec<String> = separated.by_ref().take(MOST_ROWS_NAMED).collect();
        if !named.is_empty() {
            let more = match separated.count() {
                0 => String::new(),
                n => format!("; and {n} more"),
            };
            return Err(DocError::Expr(format!("{}{more}. Nothing was imported", named.join("; "))));
        }
        let (next, _) = imported?;
        *self = next;
        Ok(rows.into_iter().map(|(name, ..)| name).collect())
    }

    /// The design with an imported table's rows in it, all checked, and its values.
    fn with_imported_rows(&self, rows: &[ImportRow], text_rows: &[bool]) -> Result<(Self, BTreeMap<String, Value>)> {
        let graph: Vec<_> =
            rows.iter().zip(text_rows).map(|((name, expression, ..), is_text)| (name.as_str(), expression.as_str(), *is_text)).collect();
        let ordered_rows =
            import_order::order(&graph, expr::references).ok_or_else(|| DocError::Expr("circular parameter references in import".into()))?;

        // Evaluate in dependency order, but keep the Parameters table and reply in input
        // order. Existing parameters retain their positions; new ones follow first appearance.
        let mut next = self.clone();
        let (mut vals, _) = next.param_values();
        for index in ordered_rows {
            let (n, e, u, c, ..) = &rows[index];
            next.import_row(n, e, u.as_deref(), c.as_deref(), &mut vals)?;
        }
        for (name, .., favorite, _) in rows {
            if let Some(on) = favorite {
                next.set_favorite(name.trim(), *on)?;
            }
        }
        let numeric_order: BTreeMap<String, usize> =
            self.params.iter().map(|p| p.name.clone()).chain(rows.iter().map(|(n, ..)| n.clone())).enumerate().fold(
                BTreeMap::new(),
                |mut order, (index, name)| {
                    order.entry(name).or_insert(index);
                    order
                },
            );
        next.params.sort_by_key(|p| numeric_order.get(&p.name).copied().unwrap_or(usize::MAX));
        let text_order: BTreeMap<String, usize> =
            self.text_params.iter().map(|p| p.name.clone()).chain(rows.iter().map(|(n, ..)| n.clone())).enumerate().fold(
                BTreeMap::new(),
                |mut order, (index, name)| {
                    order.entry(name).or_insert(index);
                    order
                },
            );
        next.text_params.sort_by_key(|p| text_order.get(&p.name).copied().unwrap_or(usize::MAX));
        let (vals, errors) = next.param_values();
        if let Some(e) = rows.iter().find_map(|(n, ..)| errors.get(n)) {
            return Err(DocError::Expr(e.clone()));
        }
        // A text built from parameters must come to a text, as `parameters.add` asks of it: one
        // that reads an unknown name, or texts built from each other in a circle, are refused.
        if let Some((n, e)) = rows.iter().find_map(|(n, ..)| next.text_param(n).and_then(|_| next.text_value(n, &vals).err()).map(|e| (n, e))) {
            return Err(DocError::Expr(format!("`{n}`: {}", e.to_string().trim_start_matches("expression: "))));
        }
        next.check_driven_timeline()?;
        Ok((next, vals))
    }

    /// One imported row: the checks and change of `change_param` (a feature's parameter) or
    /// `set_param` (a user parameter, a new one taking the unit of its value) without evaluating
    /// every parameter. `vals` are the values so far, for the units of the rows after it.
    fn import_row(&mut self, name: &str, expr_s: &str, unit: Option<&str>, comment: Option<&str>, vals: &mut BTreeMap<String, Value>) -> Result<()> {
        if expr_s.len() > 4096 {
            return Err(DocError::Expr("expression too long".into()));
        }
        if self.is_driven_param(name) {
            return Err(DocError::Invalid(format!("`{name}` is a read-only {} and cannot be edited", self.read_only_word(name))));
        }
        let hit = self.features.iter().enumerate().find_map(|(i, f)| f.param_names.iter().position(|n| n == name).map(|k| (i, k)));
        if let Some((i, k)) = hit {
            let kind = self.features.get(i).and_then(|f| f.kind.inputs().get(k).map(|x| x.2)).unwrap_or(Kind::Unitless);
            let expr_s = self.with_design_unit(expr_s, kind);
            if let Some(f) = self.features.get_mut(i)
                && let Some((_, e, _)) = f.kind.inputs_mut().into_iter().nth(k)
            {
                *e = expr_s.into();
            }
            if let Some(c) = comment {
                self.param_comments.insert(name.to_string(), c.to_string());
            }
            return Ok(());
        }
        if unit.map_or(self.text_param(name).is_some(), crate::text_params::is_text_unit) {
            return self.set_text_param(name, expr_s, comment);
        }
        let namespace = self.user_parameter_namespace(name)?;
        if expr_s.trim().is_empty() {
            return Err(DocError::Expr("empty expression".into()));
        }
        if let Some(why) = unit.and_then(expr::unit_problem) {
            return Err(DocError::Expr(why));
        }
        if comment.is_some_and(|c| c.len() > 4096) {
            return Err(DocError::Invalid("comment too long".into()));
        }
        match self.params.iter_mut().find(|p| p.name == name) {
            Some(p) => {
                p.expr = expr_s.trim().to_string();
                if let Some(u) = unit {
                    p.unit = u.trim().to_string();
                }
                if let Some(c) = comment {
                    p.comment = c.to_string();
                }
            }
            None => {
                if self.params.len() >= MAX_PARAMS {
                    return Err(DocError::Invalid("too many parameters".into()));
                }
                let unit = match unit {
                    Some(u) => u.trim().to_string(),
                    None => Self::infer_unit_in(vals, expr_s, &self.units),
                };
                self.params.push(crate::Param {
                    name: name.into(),
                    expr: expr_s.trim().into(),
                    unit,
                    comment: comment.unwrap_or_default().into(),
                    model: false,
                });
            }
        }
        self.user_parameter_groups.bind(name, namespace);
        let def = self.params.iter().find(|p| p.name == name).map(|p| ParamDef { name: p.name.clone(), expr: p.expr.clone(), unit: p.unit.clone() });
        let value = def.and_then(|d| {
            expr::eval_def(&d, &|n| vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`"))), doc_len(&self.units)).ok()
        });
        match value {
            Some(v) => vals.insert(name.to_string(), v),
            None => vals.remove(name),
        };
        Ok(())
    }
}

/// A named group in the Parameters window, in creation order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserParameterGroup {
    pub id: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
    /// Only an explicitly created namespace participates in expression names.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub namespace: bool,
}

/// Document organization for the Named view.
#[derive(Clone, Debug, Default, Eq, Serialize, Deserialize)]
pub struct UserParameterGroups {
    #[serde(default)]
    groups: Vec<UserParameterGroup>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    members: BTreeMap<String, u64>,
    #[serde(skip)]
    malformed_groups: usize,
    #[serde(skip)]
    malformed_members: usize,
    // Allocation provenance for two render snapshots separated by a create
    // and delete. It is neither persisted nor part of design equality.
    #[serde(skip)]
    last_deleted_allocation: Option<u64>,
}

impl PartialEq for UserParameterGroups {
    fn eq(&self, other: &Self) -> bool {
        self.groups == other.groups
            && self.members == other.members
            && self.malformed_groups == other.malformed_groups
            && self.malformed_members == other.malformed_members
    }
}

/// Lenient open-gate decoder for `Document.user_parameter_groups`: a single malformed group or
/// membership record (for example a string `parent`) is counted and discarded so
/// `validate_user_parameter_groups` can report a load warning while keeping valid groups and
/// parameters intact. Live mutating commands use their own strict typed schemas.
pub(crate) fn deserialize_user_parameter_groups<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<UserParameterGroups, D::Error> {
    let raw = serde_json::Value::deserialize(d)?;
    let mut out = UserParameterGroups::default();
    let Some(obj) = raw.as_object() else {
        if !raw.is_null() {
            out.malformed_groups = 1;
        }
        return Ok(out);
    };
    if let Some(groups_val) = obj.get("groups") {
        match groups_val.as_array() {
            Some(items) => {
                for item in items {
                    match serde_json::from_value::<UserParameterGroup>(item.clone()) {
                        Ok(group) => out.groups.push(group),
                        Err(_) => out.malformed_groups = out.malformed_groups.saturating_add(1),
                    }
                }
            }
            None if !groups_val.is_null() => {
                out.malformed_groups = out.malformed_groups.saturating_add(1);
            }
            None => {}
        }
    }
    if let Some(members_val) = obj.get("members") {
        match members_val.as_object() {
            Some(map) => {
                for (name, id_val) in map {
                    match id_val.as_u64() {
                        Some(id) => {
                            out.members.insert(name.clone(), id);
                        }
                        None => out.malformed_members = out.malformed_members.saturating_add(1),
                    }
                }
            }
            None if !members_val.is_null() => {
                out.malformed_members = out.malformed_members.saturating_add(1);
            }
            None => {}
        }
    }
    Ok(out)
}

impl UserParameterGroups {
    /// Whether this snapshot still knows that a group allocated this ID.
    pub fn allocated_group_id(&self, id: u64) -> bool {
        self.last_deleted_allocation == Some(id) || self.groups.iter().any(|group| group.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.members.is_empty()
    }

    pub fn groups(&self) -> &[UserParameterGroup] {
        &self.groups
    }

    pub fn group(&self, id: u64) -> Result<&UserParameterGroup> {
        self.groups.iter().find(|g| g.id == id).ok_or_else(|| DocError::Unknown(format!("parameter group {id}")))
    }

    pub fn membership(&self, name: &str) -> Option<u64> {
        self.members.get(name).copied()
    }

    /// Keep only the folders needed by a subset of parameters when a component
    /// becomes a separate design. A nested member also needs every ancestor.
    pub fn retain_members(&mut self, names: &BTreeSet<String>) {
        self.members.retain(|name, _| names.contains(name));
        let parents: BTreeMap<_, _> = self.groups.iter().map(|g| (g.id, g.parent)).collect();
        let mut keep = HashSet::new();
        for &id in self.members.values() {
            let mut current = Some(id);
            while let Some(group) = current {
                if !keep.insert(group) {
                    break;
                }
                current = parents.get(&group).copied().flatten();
            }
        }
        self.groups.retain(|g| keep.contains(&g.id));
    }

    pub(crate) fn remove_member(&mut self, name: &str) {
        self.members.remove(name);
    }

    fn roots(&self) -> impl Iterator<Item = &str> {
        self.groups.iter().filter(|g| g.namespace && g.parent.is_none()).map(|g| g.name.as_str())
    }

    /// Ancestors before children, in insertion order among siblings. The walk
    /// visits at most eight levels even for cyclic or hostile input.
    pub fn tree(&self) -> Result<Vec<(&UserParameterGroup, String, usize)>> {
        let mut children = BTreeMap::<_, Vec<_>>::new();
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for group in &self.groups {
            check_group_label(&group.name)?;
            if group.id == 0 || group.name.trim() != group.name || !ids.insert(group.id) || !names.insert((group.parent, &group.name)) {
                return Err(DocError::Invalid(format!("invalid or duplicate parameter group `{}`", group.name)));
            }
            if group.namespace
                && let Some(why) = Document::param_name_problem(&group.name)
            {
                return Err(DocError::Invalid(why));
            }
            children.entry(group.parent).or_default().push(group);
        }
        let mut out = Vec::with_capacity(self.groups.len());
        let mut stack = Vec::new();
        if let Some(roots) = children.get(&None) {
            stack.extend(roots.iter().rev().map(|&g| (g, g.name.clone(), 0usize)));
        }
        while let Some((group, path, depth)) = stack.pop() {
            if depth >= 8 || (group.namespace && path.len() > 62) {
                return Err(DocError::Invalid("a parameter path allows eight groups and 64 bytes including the parameter".into()));
            }
            if let Some(nested) = children.get(&Some(group.id)) {
                for child in nested.iter().rev() {
                    if child.namespace != group.namespace {
                        return Err(DocError::Invalid("a namespace and an ordinary group cannot contain each other".into()));
                    }
                    let separator = if group.namespace { "." } else { " / " };
                    stack.push((*child, format!("{path}{separator}{}", child.name), depth + 1));
                }
            }
            out.push((group, path, depth));
        }
        if out.len() != self.groups.len() {
            return Err(DocError::Invalid("parameter groups have a missing parent or a cycle".into()));
        }
        Ok(out)
    }

    fn namespaces(&self) -> Result<BTreeMap<String, u64>> {
        Ok(self.tree()?.into_iter().filter(|(g, ..)| g.namespace).map(|(g, path, _)| (path, g.id)).collect())
    }

    pub(crate) fn bind(&mut self, name: &str, namespace: Option<u64>) {
        if let Some(id) = namespace {
            self.members.insert(name.to_string(), id);
        }
    }
}

fn qualified_group(name: &str, paths: &BTreeMap<String, u64>) -> Result<u64> {
    if name.len() > 64 || !expr::parameter_path(name) || name.split('.').any(expr::is_reserved) || paths.contains_key(name) {
        return Err(DocError::Invalid(format!("invalid or reserved parameter path `{name}`")));
    }
    let (prefix, _) = name.rsplit_once('.').ok_or_else(|| DocError::Invalid(format!("expected a qualified name, got `{name}`")))?;
    paths.get(prefix).copied().ok_or_else(|| DocError::Unknown(format!("parameter namespace `{prefix}`")))
}

fn check_group_label(name: &str) -> Result<()> {
    if name.is_empty() || name.chars().count() > 128 || name.chars().any(char::is_control) {
        return Err(DocError::Invalid("a parameter group name needs 1 to 128 characters without control characters".into()));
    }
    Ok(())
}

impl Document {
    pub fn is_groupable_parameter(&self, name: &str) -> bool {
        self.text_param(name).is_some() || self.param(name).is_some_and(|p| !p.model)
    }

    pub fn create_user_parameter_group(&mut self, name: &str) -> Result<UserParameterGroup> {
        self.create_parameter_group(name, None, false)
    }

    pub fn create_parameter_group(&mut self, name: &str, parent: Option<u64>, namespace: bool) -> Result<UserParameterGroup> {
        self.create_parameter_group_with_id(name, parent, namespace, None)
    }

    /// Create a user parameter group, optionally with an explicit replay id (used by script
    /// export when a required namespace must precede features that keep lower recorded ids).
    pub fn create_parameter_group_with_id(
        &mut self,
        name: &str,
        parent: Option<u64>,
        namespace: bool,
        explicit_id: Option<u64>,
    ) -> Result<UserParameterGroup> {
        if self.user_parameter_groups.groups.len() >= MAX_PARAMS {
            return Err(DocError::Invalid("too many parameter groups".into()));
        }
        let name = name.trim().to_string();
        if namespace && parent.is_none() && self.name_taken(&name) {
            return Err(DocError::Invalid(format!("the name `{name}` is already used")));
        }
        // An explicit id takes at most half of the range, so what is made after it stays in it.
        let limit = crate::MAX_FEATURE_ID / 2;
        let id = match explicit_id {
            Some(id) => {
                if id == 0 || id > limit {
                    return Err(DocError::Invalid(format!("parameter group id {id} is out of range (1 to {limit})")));
                }
                if id < self.next_id || self.item_id_used(id) {
                    return Err(DocError::Invalid(format!("parameter group id {id} is already used or retired")));
                }
                id
            }
            None => self.next_item_id()?,
        };
        // Opening a design drops a group past the largest id.
        if id > crate::MAX_FEATURE_ID {
            return Err(DocError::Invalid("too many items in the design".into()));
        }
        let mut groups = self.user_parameter_groups.clone();
        let group = UserParameterGroup { id, name, parent, namespace };
        groups.groups.push(group.clone());
        let paths = groups.namespaces()?;
        if namespace
            && parent.is_some()
            && let Some((path, _)) = paths.iter().find(|(_, gid)| **gid == group.id)
            && self.name_taken(path)
        {
            return Err(DocError::Invalid(format!("parameter `{path}` already exists")));
        }
        if namespace {
            // Rebind any existing orphaned qualified user parameters whose path now resolves to
            // this restored namespace (for example after load repair dropped a missing folder).
            let orphans: Vec<String> = self
                .params
                .iter()
                .filter(|p| !p.model)
                .map(|p| p.name.as_str())
                .chain(self.text_params.iter().map(|p| p.name.as_str()))
                .filter(|n| n.contains('.') && groups.membership(n).is_none() && qualified_group(n, &paths).ok() == Some(group.id))
                .map(str::to_owned)
                .collect();
            for orphan in orphans {
                groups.bind(&orphan, Some(group.id));
            }
        }
        match explicit_id {
            Some(id) => {
                self.next_id = self.next_id.max(id.saturating_add(1));
            }
            None => {
                self.allocate_id()?;
            }
        }
        self.user_parameter_groups = groups;
        Ok(group)
    }

    pub fn rename_user_parameter_group(&mut self, id: u64, name: &str) -> Result<UserParameterGroup> {
        let parent = self.user_parameter_groups.group(id)?.parent;
        self.edit_parameter_group(id, name, parent)?;
        self.user_parameter_groups.group(id).cloned()
    }

    /// Qualified user parameters currently unbound and without a matching namespace (left over
    /// after load repair dropped a damaged or missing namespace folder).
    fn orphaned_qualified_parameters(&self) -> HashSet<String> {
        let Ok(paths) = self.user_parameter_groups.namespaces() else {
            return HashSet::new();
        };
        self.params
            .iter()
            .filter(|p| !p.model)
            .map(|p| p.name.as_str())
            .chain(self.text_params.iter().map(|p| p.name.as_str()))
            .filter(|name| name.contains('.') && self.user_parameter_groups.membership(name).is_none() && qualified_group(name, &paths).is_err())
            .map(str::to_owned)
            .collect()
    }

    /// Change the tree and its canonical names as one edit. The caller also
    /// applies the returned renames to session-only pending edits.
    pub fn edit_parameter_group(&mut self, id: u64, name: &str, parent: Option<u64>) -> Result<Vec<(String, String)>> {
        let mut preexisting_orphans = self.orphaned_qualified_parameters();
        let mut groups = self.user_parameter_groups.clone();
        let group = groups.groups.iter_mut().find(|g| g.id == id).ok_or_else(|| DocError::Unknown(format!("parameter group {id}")))?;
        group.name = name.trim().to_string();
        group.parent = parent;
        let namespace = group.namespace;
        let paths = groups.namespaces()?;
        if !namespace {
            self.user_parameter_groups = groups;
            return Ok(Vec::new());
        }
        let by_id: BTreeMap<_, _> = paths.iter().map(|(path, &id)| (id, path)).collect();
        let mut edits = Vec::new();
        for (old, group) in &groups.members {
            if let Some(prefix) = by_id.get(group)
                && let Some((_, leaf)) = old.rsplit_once('.')
            {
                let new = format!("{prefix}.{leaf}");
                if new != *old {
                    edits.push((old.clone(), new));
                }
            }
        }
        let mut next = self.clone();
        next.user_parameter_groups = groups;
        if let Some((old, new)) = edits.first() {
            // Every destination is qualified. Validate against the complete original name
            // set (including orphans) before changing any keys, then visit each formula once.
            let mut taken: HashSet<_> = self.taken_names().chain(self.driven_names()).collect();
            let mut names = BTreeMap::new();
            for (from, to) in &edits {
                qualified_group(to, &paths)?;
                if !taken.insert(to.as_str()) {
                    return Err(DocError::Invalid(format!("there is already a parameter `{to}`")));
                }
                names.insert(from.as_str(), to.as_str());
                if let Some(id) = next.user_parameter_groups.members.remove(from) {
                    next.user_parameter_groups.bind(to, Some(id));
                }
            }
            let lookup = |key: &str| names.get(key).copied();
            next.apply_parameter_rename(&ParameterRename { old, new, lookup: &lookup, numeric: &|e| expr::rename_references(e, &lookup) })?;
        }
        // If moving or renaming a namespace restores the path of a pre-existing orphaned
        // qualified parameter, rebind it cleanly now that conflicting member renames have run.
        for orphan in &preexisting_orphans {
            if next.user_parameter_groups.membership(orphan).is_none()
                && let Ok(gid) = qualified_group(orphan, &paths)
            {
                next.user_parameter_groups.bind(orphan, Some(gid));
            }
        }
        // Only user keys participate in rebinding above.
        preexisting_orphans.extend(self.dotted_model_names().map(str::to_owned));
        next.check_user_parameter_groups_allowing(&preexisting_orphans)?;
        *self = next;
        Ok(edits)
    }

    /// Model and driven names stay flat and cannot shadow a namespace root.
    pub fn flat_parameter_name_problem(&self, name: &str) -> Option<String> {
        Self::param_name_problem(name)
            .or_else(|| self.user_parameter_groups.roots().any(|root| root == name).then(|| format!("`{name}` names a namespace")))
    }

    /// Validate only user keys here. Model names and driven dimensions
    /// continue to use the original single-segment validator.
    pub fn user_parameter_namespace(&self, name: &str) -> Result<Option<u64>> {
        if !name.contains('.') {
            if let Some(why) = self.flat_parameter_name_problem(name) {
                return Err(DocError::Invalid(why));
            }
            return Ok(None);
        }
        qualified_group(name, &self.user_parameter_groups.namespaces()?).map(Some)
    }

    pub fn delete_user_parameter_group(&mut self, id: u64) -> Result<usize> {
        let groups = &self.user_parameter_groups;
        let current = groups.group(id)?;
        if groups.groups.iter().any(|g| g.parent == Some(id)) || (current.namespace && groups.members.values().any(|member| *member == id)) {
            return Err(DocError::Invalid("move the child groups and qualified parameters first".into()));
        }
        if self.next_id.checked_sub(1) == Some(id) {
            self.user_parameter_groups.last_deleted_allocation = Some(id);
        }
        self.user_parameter_groups.groups.retain(|g| g.id != id);
        let members = &mut self.user_parameter_groups.members;
        let before = members.len();
        members.retain(|_, group| *group != id);
        Ok(before - members.len())
    }

    pub fn check_user_parameter_group_assignment(&self, name: &str, group: Option<u64>) -> Result<()> {
        if !self.is_groupable_parameter(name) {
            return Err(DocError::Invalid(format!("`{name}` is not a stored user parameter")));
        }
        let target = group.map(|id| self.user_parameter_groups.group(id)).transpose()?;
        if (name.contains('.') || target.is_some_and(|g| g.namespace)) && group != self.user_parameter_groups.membership(name) {
            return Err(DocError::Invalid("rename the parameter to its full destination name to change namespace".into()));
        }
        Ok(())
    }

    pub fn assign_user_parameter_group(&mut self, name: &str, group: Option<u64>) -> Result<()> {
        self.check_user_parameter_group_assignment(name, group)?;
        if let Some(id) = group {
            self.user_parameter_groups.members.insert(name.to_string(), id);
        } else {
            self.user_parameter_groups.remove_member(name);
        }
        Ok(())
    }

    /// Strict invariant check for live group/namespace edits. Unchanged pre-existing orphaned
    /// qualified parameters (left behind by load repair) are allowed while unbound, whereas any
    /// newly invalid path or assignment is still rejected.
    fn check_user_parameter_groups_allowing(&self, preexisting_orphans: &HashSet<String>) -> Result<()> {
        if self.user_parameter_groups.groups.iter().any(|g| g.namespace)
            && self.driven_names().any(|name| self.user_parameter_groups.roots().any(|root| name == root))
        {
            return Err(DocError::Invalid("a driven dimension name conflicts with a namespace".into()));
        }
        let groups = &self.user_parameter_groups;
        if groups.groups.len() > MAX_PARAMS || groups.members.len() > MAX_PARAMS.saturating_mul(2) {
            return Err(DocError::Invalid("too many parameter groups or members".into()));
        }
        let paths = groups.namespaces()?;
        let namespaces: HashSet<_> = paths.values().copied().collect();
        let mut qualified = HashSet::new();
        let keys = self
            .params
            .iter()
            .map(|p| (p.name.as_str(), p.model))
            .chain(self.text_params.iter().map(|p| (p.name.as_str(), false)))
            .chain(self.features.iter().flat_map(|f| f.param_names.iter().map(|n| (n.as_str(), true))));
        for (name, model) in keys {
            if paths.contains_key(name) {
                return Err(DocError::Invalid(format!("parameter and namespace both named `{name}`")));
            }
            if name.contains('.') {
                if model {
                    // A group edit never creates or renames model keys. Preserve an
                    // already-damaged input only when it is still unassigned.
                    if groups.membership(name).is_none() && preexisting_orphans.contains(name) {
                        continue;
                    }
                    return Err(DocError::Invalid(format!("invalid namespace membership for `{name}`")));
                }
                match qualified_group(name, &paths) {
                    Ok(id) => {
                        if !qualified.insert(name) || groups.membership(name) != Some(id) {
                            return Err(DocError::Invalid(format!("invalid namespace membership for `{name}`")));
                        }
                    }
                    Err(err) => {
                        if !(preexisting_orphans.contains(name) && groups.membership(name).is_none()) {
                            return Err(err);
                        }
                    }
                }
            }
        }
        if groups.members.iter().any(|(n, id)| namespaces.contains(id) && !qualified.contains(n.as_str())) {
            return Err(DocError::Invalid("invalid namespace member".into()));
        }
        Ok(())
    }

    fn dotted_model_names(&self) -> impl Iterator<Item = &str> {
        self.params
            .iter()
            .filter(|p| p.model)
            .map(|p| p.name.as_str())
            .chain(self.features.iter().flat_map(|f| f.param_names.iter().map(String::as_str)))
            .filter(|name| name.contains('.'))
    }

    /// Repair saved user parameter groups and namespaces on load so invalid, cyclic, over-deep or
    /// duplicate metadata never prevents a design from opening. Invalid groups and descendants are
    /// dropped, surviving groups keep their original creation order, mismatched assignments are
    /// repaired or returned to Ungrouped, and any repair is reported in `load_warnings`.
    pub(crate) fn validate_user_parameter_groups(&mut self) {
        if self.dotted_model_names().next().is_some() {
            self.load_warnings.push("Parameters: retained invalid dotted model input names without namespace membership".into());
        }
        let malformed_groups = std::mem::take(&mut self.user_parameter_groups.malformed_groups);
        let malformed_members = std::mem::take(&mut self.user_parameter_groups.malformed_members);
        let taken_names: HashSet<String> = self
            .params
            .iter()
            .map(|p| p.name.clone())
            .chain(self.text_params.iter().map(|p| p.name.clone()))
            .chain(self.features.iter().flat_map(|f| f.param_names.iter().take(f.kind.inputs().len()).cloned()))
            .chain(self.driven_names().map(str::to_owned))
            .collect();

        let original_groups = std::mem::take(&mut self.user_parameter_groups.groups);
        let original_group_count = original_groups.len();
        // The group vector is detached, so this contains just the other owners.
        let mut seen_ids: HashSet<_> = self.item_ids().collect();
        let mut children = BTreeMap::<Option<u64>, Vec<(usize, UserParameterGroup)>>::new();
        for (idx, group) in original_groups.into_iter().enumerate() {
            let valid_id = (1..=crate::MAX_FEATURE_ID).contains(&group.id) && !seen_ids.contains(&group.id);
            let valid_name = check_group_label(&group.name).is_ok() && group.name.trim() == group.name;
            let valid_segment = !group.namespace || Self::param_name_problem(&group.name).is_none();
            if valid_id && valid_name && valid_segment {
                seen_ids.insert(group.id);
                children.entry(group.parent).or_default().push((idx, group));
            }
        }

        let mut kept: Vec<(usize, UserParameterGroup)> = Vec::with_capacity(seen_ids.len().min(MAX_PARAMS));
        let mut kept_ids = HashSet::new();
        let mut ns_paths = BTreeMap::<String, u64>::new();
        let mut ns_ids = HashSet::new();
        let mut seen_siblings = HashSet::<(Option<u64>, String)>::new();
        let mut stack: Vec<(usize, UserParameterGroup, String, usize)> = Vec::new();
        if let Some(roots) = children.remove(&None) {
            for (idx, group) in roots.into_iter().rev() {
                let path = group.name.clone();
                stack.push((idx, group, path, 0));
            }
        }
        while let Some((idx, group, path, depth)) = stack.pop() {
            if kept.len() >= MAX_PARAMS || depth >= 8 || (group.namespace && path.len() > 62) {
                continue;
            }
            if group.namespace && taken_names.contains(&path) {
                continue;
            }
            if !seen_siblings.insert((group.parent, group.name.clone())) {
                continue;
            }
            let id = group.id;
            let namespace = group.namespace;
            if let Some(nested) = children.remove(&Some(id)) {
                let separator = if namespace { "." } else { " / " };
                for (child_idx, child) in nested.into_iter().rev() {
                    if child.namespace == namespace {
                        let child_path = format!("{path}{separator}{}", child.name);
                        stack.push((child_idx, child, child_path, depth + 1));
                    }
                }
            }
            kept_ids.insert(id);
            if namespace {
                ns_paths.insert(path, id);
                ns_ids.insert(id);
            }
            kept.push((idx, group));
        }
        // Preserve original creation order for storage and `parameters.list`.
        kept.sort_by_key(|(idx, _)| *idx);
        let dropped_groups = (original_group_count - kept.len()).saturating_add(malformed_groups);
        self.user_parameter_groups.groups = kept.into_iter().map(|(_, group)| group).collect();

        let eligible: HashSet<String> =
            self.params.iter().filter(|p| !p.model).map(|p| p.name.clone()).chain(self.text_params.iter().map(|p| p.name.clone())).collect();
        let mut dropped_members = malformed_members;
        let mut repaired_members = 0usize;
        let mut orphaned_qualified = 0usize;
        let mut qualified_expected = BTreeMap::<String, u64>::new();
        for name in &eligible {
            if name.contains('.') {
                match qualified_group(name, &ns_paths) {
                    Ok(id) => {
                        qualified_expected.insert(name.clone(), id);
                    }
                    Err(_) => {
                        orphaned_qualified += 1;
                    }
                }
            }
        }
        if !self.user_parameter_groups.members.is_empty() {
            let before = self.user_parameter_groups.members.len();
            self.user_parameter_groups.members.retain(|name, id| {
                if !eligible.contains(name.as_str()) || !kept_ids.contains(id) {
                    return false;
                }
                if name.contains('.') {
                    return qualified_expected.contains_key(name.as_str());
                }
                !ns_ids.contains(id)
            });
            dropped_members = dropped_members.saturating_add(before - self.user_parameter_groups.members.len());
        }
        for (name, expected_id) in qualified_expected {
            if self.user_parameter_groups.members.get(&name).copied() != Some(expected_id) {
                self.user_parameter_groups.members.insert(name, expected_id);
                repaired_members += 1;
            }
        }
        if let Some(floor) = self.user_parameter_groups.groups.iter().filter_map(|g| g.id.checked_add(1)).max() {
            self.next_id = self.next_id.max(floor).max(1);
        }
        if dropped_groups > 0 || dropped_members > 0 || repaired_members > 0 || orphaned_qualified > 0 {
            let mut details = Vec::new();
            if dropped_groups > 0 {
                let noun =
                    if dropped_groups == 1 { "invalid or duplicate parameter group was" } else { "invalid or duplicate parameter groups were" };
                details.push(format!("{dropped_groups} {noun} dropped"));
            }
            if dropped_members > 0 {
                let noun = if dropped_members == 1 { "parameter assignment was" } else { "parameter assignments were" };
                details.push(format!("{dropped_members} {noun} returned to Ungrouped"));
            }
            if repaired_members > 0 {
                let noun = if repaired_members == 1 { "namespace parameter assignment was" } else { "namespace parameter assignments were" };
                details.push(format!("{repaired_members} {noun} repaired"));
            }
            if orphaned_qualified > 0 {
                let noun = if orphaned_qualified == 1 { "qualified parameter had" } else { "qualified parameters had" };
                details.push(format!("{orphaned_qualified} {noun} no matching namespace"));
            }
            self.load_warnings.push(format!("Parameters: {}", details.join("; ")));
        }
    }

    /// Group edits leave the evaluated model and placements intact.
    pub fn differs_only_in_user_parameter_groups(&self, previous: &Document) -> bool {
        if self.user_parameter_groups == previous.user_parameter_groups {
            return false;
        }
        let mut normalized = previous.clone();
        normalized.user_parameter_groups.clone_from(&self.user_parameter_groups);
        normalized.next_id = self.next_id;
        *self == normalized
    }
}

/// Something that uses a parameter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ParamUser {
    /// Another parameter's expression (a stored one or a feature input).
    Parameter { name: String },
    /// A feature input (`input` is its label, e.g. `Distance`).
    Feature { feature: u64, name: String, input: String },
    /// A sketch dimension (`constraint` is its id).
    Dimension { feature: u64, name: String, constraint: String },
    /// A configured column or an expression saved in a configuration row.
    Configuration { row: Option<String>, column: String },
    /// A joint's offset, angle or value, or a motion link's gear, rack or screw length (`input`
    /// says which; a link is named by the joint it drives).
    Joint { joint: u64, name: String, input: String },
    /// A component's quantity in bills of materials ([`crate::metadata::BOM_QUANTITY`]).
    Quantity { component: u64, name: String },
    /// A part number built from an expression ([`crate::metadata::PART_NUMBER_EXPRESSION`]): a
    /// component's, or the design's own (component 0).
    PartNumber { component: u64, name: String },
    /// A sheet metal or plastic rule's value (`kind` says which, `field` which value).
    Rule { kind: String, name: String, field: String },
    /// The plane a canvas lies on (`input` is its label, e.g. `Offset`).
    Canvas { canvas: crate::ids::ObjectId, name: String, input: String },
    /// The plane a mirrored occurrence is placed across (`input` is its label, e.g. `Offset`).
    Mirror { occurrence: u64, name: String, input: String },
    /// An occurrence moved by an expression (`input` names the axis, e.g. `translate y`).
    Occurrence { occurrence: u64, name: String, input: String },
    /// A weld sized by an expression (`field` says which of its settings, e.g. `size.a`).
    Weld { weld: u64, name: String, field: String },
    /// A saved plane's distance from its support.
    Section { section: u64, name: String, plane: u64 },
}

impl ParamUser {
    pub fn describe(&self) -> String {
        match self {
            ParamUser::Parameter { name } => format!("parameter {name}"),
            ParamUser::Feature { name, input, .. } => format!("{name} ({input})"),
            ParamUser::Dimension { name, constraint, .. } => format!("{name} dimension {constraint}"),
            ParamUser::Configuration { row, column } => match row {
                Some(row) => format!("configuration `{row}` ({column})"),
                None => format!("configuration column {column}"),
            },
            ParamUser::Joint { name, input, .. } => format!("joint {name} ({input})"),
            ParamUser::Quantity { name, .. } => format!("component {name} (quantity)"),
            ParamUser::PartNumber { component: 0, .. } => "the design's part number".into(),
            ParamUser::PartNumber { name, .. } => format!("component {name} (part number)"),
            ParamUser::Rule { kind, name, field } => format!("{kind} rule {name} ({field})"),
            ParamUser::Canvas { name, input, .. } => format!("canvas {name} ({input})"),
            ParamUser::Mirror { name, input, .. } => format!("mirror plane of {name} ({input})"),
            ParamUser::Section { name, plane, .. } => format!("section {name} (plane {plane})"),
            ParamUser::Occurrence { name, input, .. } => format!("occurrence {name} ({input})"),
            ParamUser::Weld { name, field, .. } => format!("weld {name} ({field})"),
        }
    }
}

/// The spelling an expression reads the unit `unit` in: the inch, foot and degree marks and words as
/// `in`, `ft` and `deg`, and a unit typed in capitals (`MM`) as [`expr::UNITS`] lists it. Any other
/// text comes back as it is.
fn unit_spelling(unit: &str) -> &str {
    let listed = |name: &str| expr::UNITS.iter().map(|(n, _, _)| *n).find(|n| *n == name);
    let lower = unit.to_lowercase();
    match lower.as_str() {
        "\"" | "″" => "in",
        "'" | "′" => "ft",
        "°" | "degree" | "degrees" => "deg",
        lower => listed(unit).or_else(|| listed(expr::canonical_unit(lower))).unwrap_or(unit),
    }
}

/// Length unit of the document in mm (bare numbers of unit-less parameters next to lengths).
fn doc_len(units: &str) -> f64 {
    match expr::unit_info(units) {
        Some((Kind::Length, s)) => s,
        _ => 1.0,
    }
}

/// The names the texts, points and equation curves of `sketch` read. An equation curve's own
/// variable (`t`, or `x`) is none of them in its formulas, though a parameter may have that name.
pub(crate) fn text_reads(sketch: &solidcraft_sketch::Sketch) -> Vec<String> {
    let own = |e: &String, name: &str| {
        matches!(name, "t" | "x") && sketch.equations.iter().any(|q| q.list().into_iter().any(|(what, f)| std::ptr::eq(f, e) && q.hides(what, name)))
    };
    sketch.text_exprs().into_iter().flat_map(|(_, e)| expr::references(e).into_iter().filter(move |name| !own(e, name))).collect()
}

/// Rename parameter `old` to `new` in a sketch: its dimensions, pattern counts and spacings,
/// point and text expressions, equation formulas and text words. How many references changed.
/// [`Document::rename_param`] renames a design's sketches with it, and the model the solved
/// copies it keeps of them (#611).
pub(crate) fn rename_param_in_sketch(sketch: &mut solidcraft_sketch::Sketch, old: &str, new: &str) -> usize {
    rename_param_in_sketch_with(
        sketch,
        &ParameterRename { old, new, lookup: &|key| (key == old).then_some(new), numeric: &|e| expr::rename_reference(e, old, new) },
    )
    .unwrap_or(0)
}

// A namespace edit uses a simultaneous lookup for all its members. A single rename
// can also supply the numeric lexer of the format a legacy document was saved in.
struct ParameterRename<'a> {
    old: &'a str,
    new: &'a str,
    lookup: &'a dyn Fn(&str) -> Option<&'a str>,
    numeric: &'a dyn Fn(&str) -> String,
}

/// What `name` is called after the renames `pairs`.
fn renamed_to<'a>(pairs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    pairs.iter().find(|(old, _)| old == name).map(|(_, new)| new.as_str())
}

pub(crate) fn check_rewritten_len(old: &str, new: &str, before: &str, after: &str, what: &str) -> Result<()> {
    if after != before && after.len() > 4096 {
        return Err(DocError::Invalid(format!("renaming `{old}` to `{new}` makes {what} longer than 4096 bytes")));
    }
    Ok(())
}

fn rename_param_in_sketch_with(sketch: &mut solidcraft_sketch::Sketch, plan: &ParameterRename<'_>) -> Result<usize> {
    let ParameterRename { old, new, lookup, numeric } = *plan;
    let mut n = 0;
    for param in sketch.dimension_params_mut() {
        if let Some(to) = param.as_deref().and_then(lookup) {
            *param = Some(to.to_owned());
            n += 1;
        }
    }
    for param in sketch.driven_dimension_params_mut() {
        if let Some(to) = param.as_deref().and_then(lookup) {
            *param = Some(to.to_owned());
        }
    }
    for e in sketch
        .patterns
        .iter_mut()
        .flat_map(|p| p.count_expression.iter_mut().chain(p.expressions.values_mut()).chain(p.kind.row_expressions_mut()))
        .chain(sketch.groups.iter_mut().flat_map(|g| g.patterns.iter_mut()).flat_map(|gp| gp.expressions_mut()))
    {
        let r = numeric(e);
        check_rewritten_len(old, new, e, &r, "sketch pattern expression")?;
        if r != *e {
            *e = r;
            n += 1;
        }
    }
    for e in sketch.text_exprs_mut() {
        let r = numeric(e);
        check_rewritten_len(old, new, e, &r, "sketch text expression")?;
        if r != *e {
            *e = r;
            n += 1;
        }
    }
    // An equation curve's variable hides a parameter of its name from its x, y and z: such a
    // parameter is not what those formulas refer to.
    for (variable, e) in sketch.equation_exprs_mut() {
        if variable == old {
            continue;
        }
        let r = numeric(e);
        check_rewritten_len(old, new, e, &r, "equation curve expression")?;
        if r != *e {
            *e = r;
            n += 1;
        }
    }
    for e in sketch.text_word_exprs_mut() {
        let r = crate::text_params::rename_references(e, lookup);
        check_rewritten_len(old, new, e, &r, "sketch text expression")?;
        if r != *e {
            *e = r;
            n += 1;
        }
    }
    Ok(n)
}

/// Where the definition of a parameter is: a stored parameter, or a named feature input with
/// its expression and kind.
enum DefAt<'a> {
    Stored(&'a crate::Param),
    Input(&'a Expr, Kind),
}

impl DefAt<'_> {
    fn expr(&self) -> &str {
        match self {
            Self::Stored(p) => &p.expr,
            Self::Input(e, _) => e,
        }
    }
}

/// The definition of the named input `name` as [`Document::param_defs`] lists it. A bare number
/// stored in an input is mm (the design's units are written in when it is typed); anything else
/// that comes out unit-less (a unit-less parameter used as a length) is in the design's units,
/// `design_unit` ([`Document::input_design_unit`]).
fn input_def(name: &str, e: &Expr, k: Kind, design_unit: Option<&str>) -> ParamDef {
    let unit = match (k, design_unit) {
        (Kind::Length, Some(u)) if !expr::is_literal(e) => u.to_string(),
        _ => k.default_unit().to_string(),
    };
    ParamDef { name: name.to_string(), expr: e.to_string(), unit }
}

/// The parameters the design's sheet metal rules and its plastic rules read. Every sheet metal
/// or plastic feature reads all the rules of its kind, so they are read once for a whole list of
/// features ([`Document::feature_reads`]), not again for each feature.
#[derive(Default)]
struct RuleReads {
    sheet: BTreeSet<String>,
    plastic: BTreeSet<String>,
}

impl Document {
    /// Every parameter with its unit, for evaluation: stored parameters and named feature
    /// inputs (mm / deg / none by their kind).
    pub fn param_defs(&self) -> Vec<ParamDef> {
        let mut v: Vec<ParamDef> =
            self.params.iter().map(|p| ParamDef { name: p.name.clone(), expr: p.expr.clone(), unit: p.unit.clone() }).collect();
        let design_unit = self.input_design_unit();
        self.walk_named_inputs(&mut |name, e, k| v.push(input_def(name, e, k, design_unit)));
        v
    }

    /// The unit of a named length input that is not a bare number: the design's length unit when
    /// it is not mm. In a design in mm a length input is in mm whether or not it is a bare number,
    /// so its expression is not read to tell: every command builds the definitions of every named
    /// input.
    fn input_design_unit(&self) -> Option<&str> {
        expr::unit_info(self.units.trim())
            .is_some_and(|(k, _)| k == Kind::Length)
            .then(|| self.units.trim())
            .filter(|u| *u != Kind::Length.default_unit())
    }

    /// Each named feature input, in the order [`Self::param_defs`] lists them: its name,
    /// expression and kind.
    fn walk_named_inputs<'a>(&'a self, visit: &mut dyn FnMut(&'a str, &'a Expr, Kind)) {
        for f in &self.features {
            if f.param_names.is_empty() {
                continue;
            }
            let mut slot = 0usize;
            f.kind.walk_exprs(&mut |(_, e, k, role)| {
                if role != ExprRole::Input {
                    return;
                }
                if let Some(name) = f.param_names.get(slot)
                    && !name.is_empty()
                {
                    visit(name, e, k);
                }
                slot += 1;
            });
        }
    }

    /// The definition [`Self::param_defs`] lists last for each name, which is the one an
    /// evaluation of them all takes.
    fn param_def_index(&self) -> std::collections::HashMap<&str, DefAt<'_>> {
        let mut index = std::collections::HashMap::new();
        for p in &self.params {
            index.insert(p.name.as_str(), DefAt::Stored(p));
        }
        self.walk_named_inputs(&mut |name, e, k| {
            index.insert(name, DefAt::Input(e, k));
        });
        index
    }

    /// The values [`Self::param_values`] gives the parameters `names`, to the bit, worked out
    /// from the definitions they read, directly or through other parameters, instead of from
    /// every parameter of the design. A name without a value there is left out here too.
    ///
    /// A parameter's value depends only on what it reads: it has one when nothing it reads,
    /// however far, has an error, is missing or reads itself again. A parameter of a loop, or one
    /// that reads a parameter of a loop, has no value in any order of evaluation. The driven
    /// dimensions and the timeline's refusals are taken as [`Self::param_values`] takes them.
    pub(crate) fn param_values_of(&self, names: &[&str]) -> BTreeMap<String, Value> {
        let index = self.param_def_index();
        let design_unit = self.input_design_unit();
        let mut defs = Vec::new();
        let mut seen = BTreeSet::new();
        let mut pending: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        while let Some(name) = pending.pop() {
            let Some(at) = index.get(name.as_str()) else { continue };
            if !seen.insert(name.clone()) {
                continue;
            }
            let def = match at {
                DefAt::Stored(p) => ParamDef { name: p.name.clone(), expr: p.expr.clone(), unit: p.unit.clone() },
                DefAt::Input(e, k) => input_def(&name, e, *k, design_unit),
            };
            pending.extend(expr::references(&def.expr));
            defs.push(def);
        }
        let driven = self.has_driven_params();
        let (driven_vals, unavailable) = if driven { self.driven_param_tables(None) } else { (BTreeMap::new(), BTreeMap::new()) };
        let (mut vals, _) = expr::eval_params_uncached_with(&defs, driven_vals, unavailable, doc_len(&self.units));
        vals.retain(|name, _| names.contains(&name.as_str()));
        if driven {
            vals.retain(|name, _| !self.reads_driven_out_of_order(name, &index));
        }
        vals
    }

    /// The error [`Document::param_values`] gives `p`, a stored parameter whose expression reads
    /// nothing, worked out from it alone.
    pub(crate) fn check_constant_param(&self, p: &crate::Param) -> Result<()> {
        let def = ParamDef { name: p.name.clone(), expr: p.expr.clone(), unit: p.unit.clone() };
        match expr::eval_def(&def, &|n| Err(DocError::Expr(format!("unknown parameter `{n}`"))), doc_len(&self.units)) {
            Ok(_) => Ok(()),
            Err(e) => {
                let msg = e.to_string();
                Err(DocError::Expr(msg.strip_prefix("expression: ").unwrap_or(&msg).to_string()))
            }
        }
    }

    /// The values of [`Document::param_values_with`] for a reader of `name` alone: only `name` is
    /// sure to be among them. Without driven dimensions only what it reads is evaluated.
    pub fn param_values_for(&self, name: &str, live_driven: Option<&BTreeMap<String, Value>>) -> BTreeMap<String, Value> {
        if self.has_driven_params() || live_driven.is_some_and(|live| !live.is_empty()) {
            return self.param_values_with(live_driven).0;
        }
        self.param_values_of(&[name])
    }

    /// Evaluate all parameters: values (mm, rad, g, unit-less…) and errors by name. Errors name
    /// the problem (`circular reference: a → b → a`, `cannot add a length and an angle`).
    pub fn param_values(&self) -> (BTreeMap<String, Value>, BTreeMap<String, String>) {
        self.param_values_with(None)
    }

    /// Evaluate all parameters, incorporating named driven sketch dimensions (#14426). When
    /// `live_driven` is `Some`, active driven dimensions read their values from it (so failed or
    /// unevaluated sketches report unavailable rather than stale stored values); when `None`,
    /// active driven dimensions read the measured values stored on the sketch constraints.
    pub fn param_values_with(&self, live_driven: Option<&BTreeMap<String, Value>>) -> (BTreeMap<String, Value>, BTreeMap<String, String>) {
        if !self.has_driven_params() && live_driven.is_none_or(BTreeMap::is_empty) {
            return expr::eval_params(&self.param_defs(), doc_len(&self.units));
        }
        let (driven, unavailable) = self.driven_param_tables(live_driven);
        let (mut vals, mut errs) = expr::eval_params_with_driven(&self.param_defs(), &driven, &unavailable, doc_len(&self.units));
        let (timeline_errs, _) = self.driven_timeline_violations();
        for (name, err) in timeline_errs {
            vals.remove(&name);
            errs.insert(name, err);
        }
        (vals, errs)
    }

    /// The driven dimensions [`Self::param_values_with`] reads: the values of the active ones,
    /// and the error of each one that has none.
    fn driven_param_tables(&self, live_driven: Option<&BTreeMap<String, Value>>) -> (BTreeMap<String, Value>, BTreeMap<String, String>) {
        let mut driven = BTreeMap::new();
        let mut unavailable: BTreeMap<String, String> = self.measured_without_part().collect();
        for d in self.driven_params() {
            if d.measured.is_some() {
                // Worked out as the design was evaluated, wherever its sketches are read from.
                match d.value {
                    Some(v) => driven.insert(d.name, v).map(|_| ()),
                    None => unavailable.insert(d.name.clone(), d.no_number()).map(|_| ()),
                };
                continue;
            }
            if !d.active {
                unavailable.insert(
                    d.name.clone(),
                    format!(
                        "driven dimension `{}` (from `{}`) is unavailable because `{}` is suppressed or rolled back",
                        d.name, d.feature_name, d.feature_name
                    ),
                );
                continue;
            }
            match live_driven {
                Some(live) => match live.get(&d.name) {
                    Some(&v) => {
                        driven.insert(d.name, v);
                    }
                    None => {
                        unavailable.insert(
                            d.name.clone(),
                            format!(
                                "driven dimension `{}` (from `{}`) is unavailable because `{}` was not evaluated",
                                d.name, d.feature_name, d.feature_name
                            ),
                        );
                    }
                },
                None => match d.value {
                    Some(v) => {
                        driven.insert(d.name, v);
                    }
                    None => {
                        unavailable
                            .insert(d.name.clone(), format!("driven dimension `{}` (from `{}`) has no measured value", d.name, d.feature_name));
                    }
                },
            }
        }
        (driven, unavailable)
    }

    /// A parameter's value in its own unit (e.g. 2 for a 50.8 mm parameter in inches).
    pub fn param_display_value(&self, vals: &BTreeMap<String, Value>, name: &str) -> Option<f64> {
        let v = vals.get(name)?;
        let unit = match self.param(name) {
            Some(p) => p.unit.clone(),
            None => match self.driven_param(name) {
                Some(d) => return Some(d.quantity.in_unit(*v, &self.units)),
                None => v.kind().map(|k| k.default_unit().to_string()).unwrap_or_default(),
            },
        };
        Some(expr::value_in_unit(*v, &unit))
    }

    /// The unit for a new parameter with this expression: its kind's (`50 g` is a mass, shown in
    /// kg), a length, an area or a volume in the design's units ([`expr::unit_for_design`]); a bare
    /// number, or a value of no kind, is a length, as a typed length reads it (#8865).
    pub(crate) fn infer_unit(&self, e: &str) -> String {
        Self::infer_unit_in(&self.param_values().0, e, &self.units)
    }

    /// [`Document::infer_unit`] against parameter values already worked out, a length taking
    /// `units` (the design's, or `mm` where a bare number reads as millimetres).
    pub(crate) fn infer_unit_in(vals: &BTreeMap<String, Value>, e: &str, units: &str) -> String {
        let v = expr::eval_with(e, &|n| vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`"))));
        match v.ok().and_then(|v| v.kind()) {
            Some(Kind::Unitless) if !expr::references(e).is_empty() => String::new(),
            Some(Kind::Unitless) | None => expr::unit_for_design(Kind::Length, units),
            Some(k) => expr::unit_for_design(k, units),
        }
    }

    /// Everything that uses a parameter: other parameters (and feature inputs) whose
    /// expressions refer to it, and the sketch dimensions it drives.
    pub fn param_users(&self, name: &str) -> Vec<ParamUser> {
        self.collect_param_users(name, true)
    }

    /// Uses that read the value, excluding configuration columns and motion study keys
    /// that only assign it. Those targets still count for rename and deletion checks.
    pub fn param_readers(&self, name: &str) -> Vec<ParamUser> {
        self.collect_param_users(name, false)
    }

    fn collect_param_users(&self, name: &str, include_targets: bool) -> Vec<ParamUser> {
        let mut out = Vec::new();
        for section in &self.saved_sections {
            for plane in &section.planes {
                if plane.attachment.as_ref().is_some_and(|a| expr::references(&a.offset).iter().any(|r| r == name)) {
                    out.push(ParamUser::Section { section: section.id, name: section.name.clone(), plane: plane.id });
                }
            }
        }
        for rule in &self.configs.rules {
            if rule.parameter_references().iter().any(|reference| reference == name) {
                out.push(ParamUser::Configuration { row: None, column: format!("rule `{}`", rule.name) });
            }
        }
        for (index, column) in self.configs.columns.iter().enumerate() {
            if let crate::config::Column::Param(target) = column {
                let key = self.config_key(column);
                if include_targets && target == name {
                    out.push(ParamUser::Configuration { row: None, column: key.clone() });
                }
                // A text column's cell names parameters only when it is built from them.
                let text = self.text_param(target).is_some();
                let references = |value: &String| match text {
                    true if self.builds_text(value) => crate::text_params::references(value),
                    true => Vec::new(),
                    false => expr::references(value),
                };
                for row in &self.configs.rows {
                    if row.cells.get(index).is_some_and(|value| references(value).iter().any(|reference| reference == name)) {
                        out.push(ParamUser::Configuration { row: Some(row.name.clone()), column: key.clone() });
                    }
                }
            }
        }
        for p in &self.params {
            if p.name != name && expr::references(&p.expr).iter().any(|r| r == name) {
                out.push(ParamUser::Parameter { name: p.name.clone() });
            }
        }
        for p in &self.text_params {
            if p.built && p.name != name && crate::text_params::references(&p.text).iter().any(|r| r == name) {
                out.push(ParamUser::Parameter { name: p.name.clone() });
            }
        }
        for f in &self.features {
            for (k, (label, e, _)) in f.kind.inputs().into_iter().enumerate() {
                if expr::references(&e).iter().any(|r| r == name) {
                    match f.param_names.get(k).filter(|n| !n.is_empty()) {
                        Some(n) => out.push(ParamUser::Parameter { name: n.clone() }),
                        None => out.push(ParamUser::Feature { feature: f.id, name: f.name.clone(), input: label.to_string() }),
                    }
                }
            }
            if f.kind.size_references().iter().any(|r| r == name) {
                out.push(ParamUser::Feature { feature: f.id, name: f.name.clone(), input: f.kind.size_label().into() });
            }
            // A placement expression is a point that places the feature (a length), or a
            // primitive's axis (unitless, #18822).
            let (mut position, mut axis) = (false, false);
            f.kind.walk_exprs(&mut |(_, e, kind, role)| {
                if role == ExprRole::Placement && expr::references(e).iter().any(|r| r == name) {
                    if kind == Kind::Unitless { axis = true } else { position = true }
                }
            });
            for (used, input) in [(position, "Position"), (axis, "Axis")] {
                if used {
                    out.push(ParamUser::Feature { feature: f.id, name: f.name.clone(), input: input.into() });
                }
            }
            if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                for (id, param) in sketch.dimension_param_ids() {
                    if param == name {
                        out.push(ParamUser::Dimension { feature: f.id, name: f.name.clone(), constraint: id.to_string() });
                    }
                }
                for pattern in &sketch.patterns {
                    if pattern.count_expression.as_ref().is_some_and(|e| expr::references(e).iter().any(|r| r == name)) {
                        out.push(ParamUser::Feature { feature: f.id, name: f.name.clone(), input: format!("{} Quantity", pattern.id) });
                    }
                }
                let formulas = sketch.equations.iter().flat_map(|q| q.list().into_iter().filter(move |(what, _)| !q.hides(what, name)));
                for (what, e) in sketch
                    .text_exprs()
                    .into_iter()
                    .filter(|(what, _)| !what.starts_with("Curve "))
                    .chain(formulas)
                    .chain(sketch.patterns.iter().flat_map(|p| p.expressions.iter().map(|(k, e)| (k.as_str(), e)).chain(p.kind.row_inputs())))
                {
                    if expr::references(e).iter().any(|r| r == name) {
                        out.push(ParamUser::Feature { feature: f.id, name: f.name.clone(), input: what.to_string() });
                    }
                }
                if sketch.text_word_exprs().iter().any(|e| crate::text_params::references(e).iter().any(|r| r == name)) {
                    out.push(ParamUser::Feature { feature: f.id, name: f.name.clone(), input: "Text".into() });
                }
            }
            if let FeatureKind::CapturePosition { joints, .. } = &f.kind {
                for cj in joints {
                    let joint = self.assembly.joints.iter().find(|j| j.id == cj.joint);
                    let jname = joint.map(|j| j.name.clone()).unwrap_or_else(|| cj.joint.to_string());
                    let dofs = joint.map(|j| j.kind.dofs()).unwrap_or(&[]);
                    for (idx, e) in cj.exprs.iter().enumerate() {
                        if let Some(e) = e.as_deref()
                            && expr::references(e).iter().any(|r| r == name)
                        {
                            let dof = dofs.get(idx).copied().unwrap_or("value");
                            out.push(ParamUser::Feature { feature: f.id, name: f.name.clone(), input: format!("{jname} ({dof})") });
                        }
                    }
                }
            }
        }
        for (joint, input, e) in self.assembly.exprs() {
            if expr::references(e).iter().any(|r| r == name) {
                let jname = self.assembly.joints.iter().find(|j| j.id == joint).map(|j| j.name.clone()).unwrap_or_else(|| joint.to_string());
                out.push(ParamUser::Joint { joint, name: jname, input });
            }
        }
        if name != "step" && name != "t" {
            for study in &self.assembly.studies {
                for key in &study.keys {
                    for e in key.curves.iter().flatten() {
                        if expr::references(e).iter().any(|r| r == name) {
                            let jname = self
                                .assembly
                                .joints
                                .iter()
                                .find(|j| j.id == key.joint)
                                .map(|j| j.name.clone())
                                .unwrap_or_else(|| key.joint.to_string());
                            out.push(ParamUser::Joint { joint: key.joint, name: jname, input: format!("motion study {} curve", study.name) });
                        }
                    }
                }
            }
        }
        for study in &self.assembly.studies {
            for pk in &study.params {
                // A text parameter's override names parameters only when it is built from them.
                let references = match self.text_param(&pk.name) {
                    Some(_) if self.builds_text(&pk.value) => crate::text_params::references(&pk.value),
                    Some(_) => Vec::new(),
                    None => expr::references(&pk.value),
                };
                if (include_targets && pk.name == name) || references.iter().any(|r| r == name) {
                    out.push(ParamUser::Configuration { row: None, column: format!("motion study `{}` param `{}`", study.name, pk.name) });
                }
            }
        }
        for c in &self.components {
            if c.metadata.bom_quantity().is_some_and(|e| expr::references(e).iter().any(|r| r == name)) {
                out.push(ParamUser::Quantity { component: c.id, name: c.name.clone() });
            }
        }
        // Part numbers built from an expression (#26038).
        let part_number_uses = |m: &crate::Metadata| {
            m.text(crate::metadata::PART_NUMBER_EXPRESSION).is_some_and(|e| crate::text_params::references(e).iter().any(|r| r == name))
        };
        if part_number_uses(&self.metadata) {
            out.push(ParamUser::PartNumber { component: 0, name: "the design".into() });
        }
        for c in self.components.iter().filter(|c| part_number_uses(&c.metadata)) {
            out.push(ParamUser::PartNumber { component: c.id, name: c.name.clone() });
        }
        let uses = |e: &str| expr::references(e).iter().any(|r| r == name);
        let rule_uses = |field: &str, e: &str| rule_references(field, e).iter().any(|r| r == name);
        for o in &self.occurrences {
            let inputs: BTreeSet<String> =
                o.expressed_moves.iter().flat_map(|m| m.exprs()).filter(|(_, e)| uses(e)).map(|(input, _)| input).collect();
            for input in inputs {
                out.push(ParamUser::Occurrence { occurrence: o.id, name: o.name.clone(), input });
            }
        }
        for r in &self.sheet.rules {
            for (field, _, _) in r.fields().into_iter().filter(|(f, e, _)| rule_uses(f, e)) {
                out.push(ParamUser::Rule { kind: "sheet metal".into(), name: r.name.clone(), field: field.into() });
            }
        }
        for r in &self.plastic.rules {
            for (field, _, _) in r.fields().into_iter().filter(|(f, e, _)| rule_uses(f, e)) {
                out.push(ParamUser::Rule { kind: "plastic".into(), name: r.name.clone(), field: field.into() });
            }
        }
        for c in &self.canvases {
            c.plane.walk_exprs(&mut |(label, e, _, _)| {
                if uses(e) {
                    out.push(ParamUser::Canvas { canvas: c.id, name: c.name.clone(), input: label.into() });
                }
            });
        }
        for m in &self.assembly.mirrors {
            m.plane.walk_exprs(&mut |(label, e, _, _)| {
                if uses(e) {
                    let name = self.occurrences.iter().find(|o| o.id == m.occurrence).map_or_else(|| m.occurrence.to_string(), |o| o.name.clone());
                    out.push(ParamUser::Mirror { occurrence: m.occurrence, name, input: label.into() });
                }
            });
        }
        for w in &self.welds {
            for (field, _) in w.settings.expressions.iter().filter(|(_, e)| uses(e)) {
                out.push(ParamUser::Weld { weld: w.id, name: w.name(), field: field.clone() });
            }
        }
        out
    }

    /// Every name an expression of the design reads, wherever [`Self::param_users`] finds one.
    pub(crate) fn names_read_anywhere(&self) -> HashSet<String> {
        let mut used = self.names_referenced(text_reads);
        for f in &self.features {
            used.extend(f.kind.size_references());
            if matches!(f.kind, FeatureKind::Sketch { .. }) {
                used.extend(Self::feature_reads(f, &RuleReads::default()));
            }
        }
        let rules = self.rule_reads();
        used.extend(rules.sheet);
        used.extend(rules.plastic);
        used.extend(
            self.saved_sections.iter().flat_map(|s| &s.planes).filter_map(|p| p.attachment.as_ref()).flat_map(|a| expr::references(&a.offset)),
        );
        used.extend(self.components.iter().filter_map(|c| c.metadata.bom_quantity()).flat_map(expr::references));
        for m in std::iter::once(&self.metadata).chain(self.components.iter().map(|c| &c.metadata)) {
            used.extend(m.text(crate::metadata::PART_NUMBER_EXPRESSION).into_iter().flat_map(crate::text_params::references));
        }
        used.extend(self.occurrences.iter().flat_map(|o| &o.expressed_moves).flat_map(|m| m.exprs()).flat_map(|(_, e)| expr::references(e)));
        let planes = self.canvases.iter().map(|c| &c.plane).chain(self.assembly.mirrors.iter().map(|m| &m.plane));
        for plane in planes {
            plane.walk_exprs(&mut |(_, e, _, _)| used.extend(expr::references(e)));
        }
        used.extend(self.welds.iter().flat_map(|w| w.settings.expressions.values()).flat_map(|e| expr::references(e)));
        used
    }

    /// The feature still in the design whose unread input may use `name`, if any.
    fn unread_input_feature(&self, name: &str) -> Option<&str> {
        fn uses(field: &serde_json::Value, name: &str) -> bool {
            let mut used = false;
            solidcraft_format::newer::strings_in(field, &mut |s| {
                if !used && s.contains(name) {
                    used = expr::references(s).iter().any(|n| n == name) || crate::text_params::references(s).iter().any(|n| n == name);
                }
            });
            used
        }
        let newer = self.newer_file.as_ref()?;
        let id = newer.unread_live_field_owner("features", |id| self.features.iter().any(|f| f.id == id), |field| uses(field, name))?;
        self.features.iter().find(|f| f.id == id).map(|f| f.name.as_str())
    }

    /// Remove a stored parameter; refused while something uses it (the error lists the users),
    /// or while an unread feature input of a newer file may use it.
    pub fn remove_param(&mut self, name: &str) -> Result<()> {
        // A newer feature input is restored verbatim on save. Deleting a parameter
        // it uses would leave a dangling reference or silently bind it to a reused name.
        if let Some(feature) = self.unread_input_feature(name) {
            return Err(DocError::Invalid(format!("update SolidCraft before deleting `{name}`: an unread input of feature `{feature}` may use it")));
        }
        if self.text_param(name).is_some() {
            return self.remove_text_param(name);
        }
        if self.param(name).is_none() {
            if self.measured_param(name).is_some() {
                return Err(DocError::Invalid(format!("`{name}` is a kept measurement: delete it in the Measure window instead")));
            }
            if self.is_driven_param(name) {
                return Err(DocError::Invalid(format!("`{name}` is a driven dimension parameter: delete or edit the sketch dimension instead")));
            }
            if self.features.iter().any(|f| f.param_names.iter().any(|n| n == name)) {
                return Err(DocError::Invalid(format!("`{name}` is a feature's input: delete or edit the feature instead")));
            }
            return Err(DocError::Unknown(format!("parameter `{name}`")));
        }
        let users = self.param_users(name);
        if !users.is_empty() {
            let list: Vec<String> = users.iter().map(ParamUser::describe).collect();
            return Err(DocError::Invalid(format!("`{name}` is used by {}", list.join(", "))));
        }
        self.params.retain(|p| p.name != name);
        self.user_parameter_groups.members.remove(name);
        self.favorites.remove(name);
        Ok(())
    }

    /// Rename a parameter (stored or a feature input); every expression, feature input,
    /// dimension, favourite and comment that refers to it follows. Returns how many
    /// references were updated.
    pub fn rename_param(&mut self, old: &str, new: &str) -> Result<usize> {
        let (old, new) = self.measured_stems(old, new);
        let pairs = self.renamed_names(&old, &new);
        // A newer feature input is restored verbatim on save. Renaming a parameter
        // it uses would leave a dangling reference or silently bind it to a reused name.
        if old != new
            && let Some((name, feature)) = pairs.iter().find_map(|(name, _)| Some((name, self.unread_input_feature(name)?)))
        {
            return Err(DocError::Invalid(format!("update SolidCraft before renaming `{name}`: an unread input of feature `{feature}` may use it")));
        }
        self.rename_param_with(&old, &new, &|e| expr::rename_references(e, &|name| renamed_to(&pairs, name)))
    }

    /// `old` and `new` as the names of a whole kept measurement: renaming `Balance.x` to `Centre.x`
    /// renames `Balance` to `Centre`.
    fn measured_stems(&self, old: &str, new: &str) -> (String, String) {
        let new = new.trim();
        match self.measured_param(old).and_then(|m| m.param.as_deref()) {
            Some(param) if param != old => (param.into(), old.strip_prefix(param).and_then(|part| new.strip_suffix(part)).unwrap_or(new).into()),
            _ => (old.into(), new.into()),
        }
    }

    /// Every name that changes with the parameter `old`, and what it is then: a kept measurement
    /// takes the names of its numbers along.
    fn renamed_names(&self, old: &str, new: &str) -> Vec<(String, String)> {
        let parts = self.measured_param(old).into_iter().flat_map(|m| m.parts()).filter(|(part, _)| !part.is_empty());
        let part = |(part, _): &crate::measurements::Part| (format!("{old}.{part}"), format!("{new}.{part}"));
        std::iter::once((old.to_string(), new.to_string())).chain(parts.map(part)).collect()
    }

    /// Rename the parameters and feature inputs of an older design whose names are now units
    /// (`names`, which a format step listed as the design opened): `g` becomes `g_param` (or
    /// `g_param2`, … when that is taken), every expression that uses it follows as the build that
    /// saved the design read it (`2 g` was 2 × `g`, not 2 grams), and its comment says why. No
    /// value changes. A listed name that isn't reserved now, or that nothing has, is left alone.
    pub(crate) fn rename_unit_word_params(&mut self, names: &[String]) -> Result<()> {
        self.rename_unit_params_with(names, expr::rename_word)
    }

    /// Recover names from readers that already recognised unit literals.
    pub(crate) fn recover_unit_word_params(&mut self, names: &[String]) -> Result<()> {
        self.rename_unit_params_with(names, expr::rename_reference)
    }

    fn rename_unit_params_with(&mut self, names: &[String], rename: fn(&str, &str, &str) -> String) -> Result<()> {
        for old in names {
            if !expr::is_reserved(old) || !self.has_parameter(old) {
                continue;
            }
            let mut new = self.free_name(&format!("{old}_param"));
            // Only numeric expressions have insignificant runs of whitespace. Never
            // trim quoted text, join tokens, or relax the limit on interactive edits.
            let migrate = |doc: &mut Self, to: &str| {
                doc.rename_param_with(old, to, &|input| {
                    let rewritten = rename(input, old, to);
                    if rewritten.len() > 4096 && rewritten != input { rewritten.split_whitespace().collect::<Vec<_>>().join(" ") } else { rewritten }
                })
            };
            if let Err(error) = migrate(self, &new) {
                // At the byte limit even a quoted label can have no room to grow.
                // Retry atomically with a free, non-unit, single-byte identifier.
                let short = ('A'..='Z')
                    .chain('a'..='z')
                    .map(|c| c.to_string())
                    .find(|s| !matches!(s.as_str(), "e" | "E" | "t") && Self::param_name_problem(s).is_none() && !self.name_taken(s));
                let Some(short) = short else { return Err(error) };
                migrate(self, &short)?;
                self.load_warnings.push(format!("Renamed unit parameter `{old}` to `{short}` to fit saved expressions."));
                new = short;
            }
            let note = format!("renamed from `{old}`, which is now a unit");
            let had = self.param_comment(&new);
            let comment = if had.is_empty() { note } else { format!("{had} ({note})") };
            // A comment already at its longest keeps its own text: the rename is what matters.
            let _ = self.set_param_comment(&new, &comment);
        }
        Ok(())
    }

    /// [`Document::rename_param`], renaming the name in expressions with `rename`.
    fn rename_param_with(&mut self, old: &str, new: &str, rename: &dyn Fn(&str) -> String) -> Result<usize> {
        let new = new.trim();
        if !self.has_parameter(old) {
            return Err(DocError::Unknown(format!("parameter `{old}`")));
        }
        if old == new {
            return Ok(0);
        }
        let namespace = self.user_parameter_namespace(new)?;
        if namespace.is_some() && !self.is_groupable_parameter(old) {
            return Err(DocError::Invalid("only a user parameter can enter a namespace".into()));
        }
        if self.name_taken(new) {
            return Err(DocError::Invalid(format!("there is already a parameter `{new}`")));
        }
        // Outside a rule's own thickness, `Thickness` is the rule's thickness (#9623): renaming to
        // it would turn those references into the rule's thickness and change their values.
        if new == "Thickness" {
            let uses_old = |field: &str, e: &str| field != "thickness" && expr::references(e).iter().any(|r| r == old);
            let sheet = self.sheet.rules.iter().flat_map(|r| r.fields().into_iter().map(move |(f, e, _)| ("sheet metal", &r.name, f, e)));
            let plastic = self.plastic.rules.iter().flat_map(|r| r.fields().into_iter().map(move |(f, e, _)| ("plastic", &r.name, f, e)));
            let list: Vec<String> =
                sheet.chain(plastic).filter(|(_, _, f, e)| uses_old(f, e)).map(|(kind, name, f, _)| format!("{kind} rule {name} ({f})")).collect();
            if !list.is_empty() {
                return Err(DocError::Invalid(format!(
                    "`{old}` can't be renamed to `Thickness`: {} would read the rule's thickness instead",
                    list.join(", ")
                )));
            }
        }
        // Outside a motion study curve's own `step`/`t` locals, renaming a referenced parameter to
        // `step` or `t` would make those curves read the local variable instead.
        if (new == "step" || new == "t")
            && old != "step"
            && old != "t"
            && self.assembly.study_curve_exprs().iter().any(|e| expr::references(e).iter().any(|r| r == old))
        {
            return Err(DocError::Invalid(format!(
                "`{old}` can't be renamed to `{new}`: motion study curve formulas reserve `{new}` for local step/progress"
            )));
        }
        // Check before mutating any parameter, expression or feature.
        for f in &self.features {
            if let Some(source) = f.kind.thread_size()
                && f.kind.size_references().iter().any(|r| r == old)
            {
                let rewritten = crate::text_params::rename_reference(source, old, new);
                if f.kind.size_is_literal(&rewritten) {
                    return Err(DocError::Invalid(format!(
                        "renaming `{old}` to `{new}` would make {}'s size the literal {rewritten}; pick another name",
                        f.name
                    )));
                }
            }
        }
        let mut next = self.clone();
        let previous = next.user_parameter_groups.members.remove(old);
        let target = if old.contains('.') || namespace.is_some() { namespace } else { previous };
        next.user_parameter_groups.bind(new, target);
        let pairs = self.renamed_names(old, new);
        let count = next.apply_parameter_rename(&ParameterRename { old, new, lookup: &|key| renamed_to(&pairs, key), numeric: rename })?;
        *self = next;
        Ok(count)
    }

    // Only called on a private candidate. A failed preflight discards all changes.
    fn apply_parameter_rename(&mut self, plan: &ParameterRename<'_>) -> Result<usize> {
        let ParameterRename { old, new, lookup, numeric } = *plan;
        let next = self;
        let mut n = 0;
        let renamed: BTreeMap<String, String> = next
            .params
            .iter()
            .map(|p| p.name.as_str())
            .chain(next.text_params.iter().map(|p| p.name.as_str()))
            .chain(next.features.iter().flat_map(|f| f.param_names.iter().map(String::as_str)))
            .chain([old])
            .map(str::to_owned)
            .chain(next.measurements.iter().flat_map(|m| m.param.clone().into_iter().chain(m.param_names())))
            .filter_map(|name| {
                let to = lookup(&name)?.to_owned();
                Some((name, to))
            })
            .collect();
        next.note_param_renames(renamed);
        // The sketches on the drawings' sheets and views (#39397); a drawing without the name keeps
        // its `Arc`.
        for d in &mut next.drawings {
            let Some((renamed, count)) = crate::drawing::with_params_renamed(d, old, new, numeric)? else { continue };
            *d = std::sync::Arc::new(renamed);
            n += count;
        }
        // Numeric configuration cells and motion overrides never read a text
        // parameter, even when an unrelated token has the same spelling.
        let renamed_texts: HashSet<_> = next.text_params.iter().filter(|p| lookup(&p.name).is_some()).map(|p| p.name.clone()).collect();
        let numeric_override = |input: &str| {
            if renamed_texts.is_empty() {
                numeric(input)
            } else {
                expr::rename_references(input, &|name| if renamed_texts.contains(name) { None } else { lookup(name) })
            }
        };
        for section in &mut next.saved_sections {
            for a in section.planes.iter_mut().filter_map(|p| p.attachment.as_mut()) {
                let r = numeric_override(&a.offset);
                check_rewritten_len(old, new, &a.offset, &r, &format!("section `{}`", section.name))?;
                if r != a.offset {
                    a.offset = r;
                    n += 1;
                }
            }
        }
        for p in &mut next.text_params {
            if let Some(to) = lookup(&p.name) {
                p.name = to.to_owned();
            }
            if p.built {
                let r = crate::text_params::rename_references(&p.text, lookup);
                check_rewritten_len(old, new, &p.text, &r, &format!("text parameter `{}`", p.name))?;
                if r != p.text {
                    p.text = r;
                    n += 1;
                }
            }
        }
        for p in &mut next.params {
            if let Some(to) = lookup(&p.name) {
                p.name = to.to_owned();
            }
            let r = numeric(&p.expr);
            check_rewritten_len(old, new, &p.expr, &r, &format!("parameter `{}`", p.name))?;
            if r != p.expr {
                p.expr = r;
                n += 1;
            }
        }
        for f in &mut next.features {
            for x in &mut f.param_names {
                if let Some(to) = lookup(x) {
                    *x = to.to_owned();
                }
            }
            for e in f.kind.placement_exprs_mut() {
                let r = numeric(e);
                check_rewritten_len(old, new, e, &r, &format!("feature `{}` placement", f.name))?;
                if r != *e {
                    *e = r.into();
                    n += 1;
                }
            }
            for (_, e, _) in f.kind.inputs_mut() {
                let r = numeric(e);
                check_rewritten_len(old, new, e, &r, &format!("feature `{}` expression", f.name))?;
                if r != *e {
                    *e = r.into();
                    n += 1;
                }
            }
            let reads = f.kind.size_references().iter().any(|r| lookup(r).is_some());
            if reads && let Some(e) = f.kind.thread_size_mut() {
                let r = crate::text_params::rename_references(e, lookup);
                check_rewritten_len(old, new, e, &r, &format!("feature `{}` thread size", f.name))?;
                *e = r;
                n += 1;
            }
            // A clearance hole's record of the texts its fields were given (#36051) follows the
            // rename with them, so they still match.
            for e in f.kind.hole_record_texts_mut() {
                let r = numeric(e);
                check_rewritten_len(old, new, e, &r, &format!("feature `{}` expression", f.name))?;
                if r != *e {
                    *e = r;
                    n += 1;
                }
            }
            // A Coil's sizing record (#31021) keeps the height as typed; its parameter follows
            // the rename, as the coil's own inputs do.
            if let FeatureKind::Coil { sizing: Some(sizing), .. } = &mut f.kind
                && let Some(h) = &mut sizing.height
            {
                let r = numeric(h);
                check_rewritten_len(old, new, h, &r, &format!("feature `{}` coil height", f.name))?;
                if r != *h {
                    *h = r.into();
                    n += 1;
                }
            }
            if let FeatureKind::Sketch { sketch, .. } = &mut f.kind {
                n += rename_param_in_sketch_with(sketch, plan)?;
            }
            if let FeatureKind::CapturePosition { joints, .. } = &mut f.kind {
                for e in joints.iter_mut().flat_map(|cj| cj.exprs.iter_mut()).flatten() {
                    let r = numeric(e);
                    check_rewritten_len(old, new, e, &r, &format!("feature `{}` joint expression", f.name))?;
                    if r != *e {
                        *e = r;
                        n += 1;
                    }
                }
            }
        }
        for m in &mut next.measurements {
            // One name: the measurement is called what its parameter is.
            if let Some(to) = m.param.as_deref().and_then(lookup) {
                (m.param, m.name) = (Some(to.to_owned()), to.to_owned());
            }
        }
        next.favorites = std::mem::take(&mut next.favorites).into_iter().map(|key| lookup(&key).map_or(key, str::to_owned)).collect();
        for c in &mut next.configs.columns {
            if let crate::config::Column::Param(key) = c
                && let Some(to) = lookup(key)
            {
                *key = to.to_owned();
            }
        }
        // Configuration cells and rules refer to parameters too.
        for rule in &mut next.configs.rules {
            rule.rename_parameters(lookup, numeric)?;
        }
        // A text parameter's cells are texts, not expressions: only one built from parameters
        // names them, in its own words (`'STRIP-' + number(k, 0)`).
        let texts: BTreeSet<String> = next.text_params.iter().map(|p| p.name.clone()).collect();
        // Rows another snapshot shares are copied only when one of their cells changes.
        for r in &mut next.configs.rows {
            let mut changed: Vec<(usize, String)> = Vec::new();
            for (i, (column, cell)) in next.configs.columns.iter().zip(&r.cells).enumerate() {
                let crate::config::Column::Param(c) = column else { continue };
                let renamed = if texts.contains(c) {
                    if !crate::text_params::is_built(cell) {
                        continue;
                    }
                    crate::text_params::rename_references(cell, lookup)
                } else {
                    numeric_override(cell)
                };
                check_rewritten_len(old, new, cell, &renamed, &format!("configuration cell for `{c}`"))?;
                if renamed != *cell {
                    changed.push((i, renamed));
                }
            }
            if changed.is_empty() {
                continue;
            }
            let r = std::sync::Arc::make_mut(r);
            for (i, renamed) in changed {
                if let Some(cell) = r.cells.get_mut(i) {
                    *cell = renamed;
                }
            }
        }
        for e in next.occurrences.iter_mut().flat_map(|o| &mut o.expressed_moves).flat_map(|m| m.exprs_mut()) {
            let r = numeric(e);
            check_rewritten_len(old, new, e, &r, "occurrence move expression")?;
            if r != *e {
                *e = r;
                n += 1;
            }
        }
        for e in next.assembly.exprs_mut() {
            let r = numeric(e);
            check_rewritten_len(old, new, e, &r, "assembly expression")?;
            if r != *e {
                *e = r;
                n += 1;
            }
        }
        if old != "step" && old != "t" {
            for e in next.assembly.study_curve_exprs_mut() {
                let r = numeric(e);
                check_rewritten_len(old, new, e, &r, "motion study curve expression")?;
                if r != *e {
                    *e = r;
                    n += 1;
                }
            }
        }
        for study in &mut next.assembly.studies {
            for pk in &mut study.params {
                if let Some(to) = lookup(&pk.name) {
                    pk.name = to.to_owned();
                    n += 1;
                }
                let target_is_text = texts.contains(&pk.name);
                if target_is_text {
                    if crate::text_params::is_built(&pk.value) {
                        let r = crate::text_params::rename_references(&pk.value, lookup);
                        check_rewritten_len(old, new, &pk.value, &r, &format!("motion study override for `{}`", pk.name))?;
                        if r != pk.value {
                            pk.value = r;
                            n += 1;
                        }
                    }
                } else {
                    let r = numeric_override(&pk.value);
                    check_rewritten_len(old, new, &pk.value, &r, &format!("motion study override for `{}`", pk.name))?;
                    if r != pk.value {
                        pk.value = r;
                        n += 1;
                    }
                }
            }
        }
        for c in &mut next.components {
            let Some(e) = c.metadata.bom_quantity() else { continue };
            let r = numeric(e);
            if r != e {
                c.metadata.set(crate::metadata::Owner::Component, crate::metadata::BOM_QUANTITY, r.into())?;
                n += 1;
            }
        }
        // Part numbers built from an expression (#26038).
        let owners = std::iter::once((crate::metadata::Owner::Design, &mut next.metadata))
            .chain(next.components.iter_mut().map(|c| (crate::metadata::Owner::Component, &mut c.metadata)));
        for (owner, m) in owners {
            let Some(e) = m.text(crate::metadata::PART_NUMBER_EXPRESSION) else { continue };
            let r = crate::text_params::rename_references(e, lookup);
            if r != e {
                m.set(owner, crate::metadata::PART_NUMBER_EXPRESSION, r.into())?;
                n += 1;
            }
        }
        // Sheet metal and plastic rules and canvas planes hold expressions too (#4420).
        let rules = next.sheet.rules.iter_mut().flat_map(|r| r.fields_mut()).chain(next.plastic.rules.iter_mut().flat_map(|r| r.fields_mut()));
        // `Thickness` outside a rule's own thickness is the rule's, not the parameter (#9623).
        for (_, e) in rules.filter(|(field, _)| old != "Thickness" || *field == "thickness") {
            let r = numeric(e);
            check_rewritten_len(old, new, e, &r, "rule expression")?;
            if r != *e {
                *e = r;
                n += 1;
            }
        }
        // Welds sized by expressions (#24180 W35).
        for w in &mut next.welds {
            for (field, e) in &mut w.settings.expressions {
                let r = numeric(e);
                if r != *e && r.len() > crate::weld::MAX_EXPRESSION_LEN {
                    return Err(DocError::Invalid(format!(
                        "renaming `{old}` to `{new}` makes weld W{}'s {field} longer than {} bytes",
                        w.number,
                        crate::weld::MAX_EXPRESSION_LEN
                    )));
                }
                if r != *e {
                    *e = r;
                    n += 1;
                }
            }
        }
        // Canvas planes, and the planes mirrored occurrences are placed across.
        let planes = next.canvases.iter_mut().map(|c| &mut c.plane).chain(next.assembly.mirrors.iter_mut().map(|m| &mut m.plane));
        let mut plane_err = None;
        for plane in planes {
            plane.walk_exprs_mut(&mut |(_, e, _, _)| {
                if plane_err.is_some() {
                    return;
                }
                let r = numeric(e);
                if let Err(err) = check_rewritten_len(old, new, e, &r, "plane expression") {
                    plane_err = Some(err);
                    return;
                }
                if r != *e {
                    *e = r.into();
                    n += 1;
                }
            });
            if let Some(err) = plane_err {
                return Err(err);
            }
        }
        next.param_comments =
            std::mem::take(&mut next.param_comments).into_iter().map(|(key, comment)| (lookup(&key).map_or(key, str::to_owned), comment)).collect();
        Ok(n)
    }

    /// Set a parameter's comment (stored parameters keep it, feature inputs in `param_comments`).
    /// The comment of a parameter, a text parameter or a feature input, where
    /// [`Document::set_param_comment`] keeps it.
    fn param_comment(&self, name: &str) -> &str {
        if let Some(p) = self.param(name) {
            return &p.comment;
        }
        if let Some(p) = self.text_param(name) {
            return &p.comment;
        }
        self.param_comments.get(name).map_or("", String::as_str)
    }

    pub fn set_param_comment(&mut self, name: &str, comment: &str) -> Result<()> {
        if comment.len() > 4096 {
            return Err(DocError::Invalid("comment too long".into()));
        }
        if let Some(p) = self.params.iter_mut().find(|p| p.name == name) {
            p.comment = comment.to_string();
            return Ok(());
        }
        if let Some(p) = self.text_params.iter_mut().find(|p| p.name == name) {
            p.comment = comment.to_string();
            return Ok(());
        }
        if !self.has_parameter(name) {
            return Err(DocError::Unknown(format!("parameter `{name}`")));
        }
        if comment.is_empty() {
            self.param_comments.remove(name);
        } else {
            self.param_comments.insert(name.to_string(), comment.to_string());
        }
        Ok(())
    }

    /// Dependency edges: (user, parameter used). Users are parameter names, or
    /// `Feature:<name>` for a feature whose inputs or dimensions use the parameter.
    pub fn param_graph(&self) -> Vec<(String, String)> {
        let mut out = expr::param_edges(&self.param_defs());
        let rules = self.rule_reads();
        for f in &self.features {
            let mut names: BTreeSet<String> = f.param_names.iter().filter(|n| !n.is_empty()).cloned().collect();
            if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                names.extend(sketch.dimension_params().into_iter().cloned());
            }
            names.extend(Self::feature_reads(f, &rules));
            out.extend(names.into_iter().map(|n| (format!("Feature:{}", f.name), n)));
        }
        out
    }

    /// The parameters a feature reads through expressions it holds itself, not through a named
    /// input or dimension of its own: the coordinates that place it (a hole's or a primitive's
    /// position and axis, a placed plane's origin), a sketch's point coordinates, texts,
    /// equations and pattern expressions, and the rules a sheet metal or plastic feature is built
    /// with. What the rules read comes from [`Document::rule_reads`], worked out once for all the
    /// features.
    fn feature_reads(f: &crate::Feature, rules: &RuleReads) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        // Placement coordinates get no parameter name, so no named input reads them for the
        // feature: a parameter only a hole's position read looked unused.
        names.extend(f.kind.placement_exprs().into_iter().flat_map(expr::references));
        names.extend(f.kind.size_references());
        if let FeatureKind::Sketch { sketch, .. } = &f.kind {
            names.extend(sketch.patterns.iter().flat_map(|p| p.expressions.values()).flat_map(|e| expr::references(e)));
            names.extend(sketch.patterns.iter().flat_map(|p| p.kind.row_expressions()).flat_map(|e| expr::references(e)));
            names.extend(sketch.groups.iter().flat_map(|g| g.patterns.iter()).flat_map(|gp| gp.expressions()).flat_map(|e| expr::references(e)));
            names.extend(text_reads(sketch));
            names.extend(sketch.patterns.iter().filter_map(|p| p.count_expression.as_deref()).flat_map(expr::references));
            names.extend(sketch.text_word_exprs().into_iter().flat_map(|e| crate::text_params::references(e)));
        }
        if let FeatureKind::CapturePosition { joints, .. } = &f.kind {
            names.extend(joints.iter().flat_map(|cj| cj.exprs.iter().flatten()).flat_map(|e| expr::references(e)));
        }
        // Sheet metal and plastic features rebuild when their rules' parameters change (#4420).
        if f.kind.is_sheet() {
            names.extend(rules.sheet.iter().cloned());
        }
        if f.kind.is_plastic() {
            names.extend(rules.plastic.iter().cloned());
        }
        names
    }

    /// The parameters the design's sheet metal rules and its plastic rules read, each rule read
    /// once.
    fn rule_reads(&self) -> RuleReads {
        let sheet = self.sheet.rules.iter().flat_map(|r| r.fields()).flat_map(|(f, e, _)| rule_references(f, e)).collect();
        let plastic = self.plastic.rules.iter().flat_map(|r| r.fields()).flat_map(|(f, e, _)| rule_references(f, e)).collect();
        RuleReads { sheet, plastic }
    }

    /// Features whose result depends on a parameter (directly or through other parameters).
    pub fn features_using_param(&self, name: &str) -> Vec<u64> {
        let defs = self.param_defs();
        let mut affected: BTreeSet<String> = BTreeSet::from([name.to_string()]);
        // Each parameter's readers, so a change walks only the parameters it reaches: one pass
        // over the list per round took minutes on a long chain of parameters (#23823).
        let mut readers: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for d in &defs {
            for r in expr::references(&d.expr) {
                readers.entry(r).or_default().push(&d.name);
            }
        }
        // A text parameter built from others (`'M' + number(n / (1 mm), 0)`) reads them too, and
        // a thread or bolt size names it.
        for t in self.text_params.iter().filter(|t| t.built) {
            for r in crate::text_params::references(&t.text) {
                readers.entry(r).or_default().push(&t.name);
            }
        }
        let propagate = |affected: &mut BTreeSet<String>, mut pending: Vec<String>| {
            while let Some(changed) = pending.pop() {
                for reader in readers.get(&changed).into_iter().flatten() {
                    if affected.insert((*reader).to_string()) {
                        pending.push((*reader).to_string());
                    }
                }
            }
        };
        propagate(&mut affected, vec![name.to_string()]);
        let mut out = Vec::new();
        for f in &self.features {
            // A rule that uses it changes every sheet metal (or plastic) feature: the evaluation
            // hashes the rules into their fingerprint.
            let uses = |field: &str, e: &str| rule_references(field, e).iter().any(|r| affected.contains(r));
            let sheet = f.kind.is_sheet() && self.sheet.rules.iter().any(|r| r.fields().iter().any(|(fld, e, _)| uses(fld, e)));
            let plastic = f.kind.is_plastic() && self.plastic.rules.iter().any(|r| r.fields().iter().any(|(fld, e, _)| uses(fld, e)));
            let mut hit = f.param_names.iter().any(|n| affected.contains(n));
            hit |= sheet || plastic;
            hit |= f.kind.expressions().iter().any(|e| expr::references(e).iter().any(|r| affected.contains(r)));
            hit |= f.kind.size_references().iter().any(|r| affected.contains(r));
            if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                hit |= sketch.dimension_params().into_iter().any(|p| affected.contains(p));
                hit |= sketch.patterns.iter().flat_map(|p| p.expressions.values()).any(|e| expr::references(e).iter().any(|r| affected.contains(r)));
                hit |= sketch.text_exprs().iter().any(|(_, e)| expr::references(e).iter().any(|r| affected.contains(r)));
                hit |= sketch.text_word_exprs().iter().any(|e| crate::text_params::references(e).iter().any(|r| affected.contains(r)));
            }
            if let FeatureKind::CapturePosition { joints, .. } = &f.kind {
                hit |= joints.iter().flat_map(|cj| cj.exprs.iter().flatten()).any(|e| expr::references(e).iter().any(|r| affected.contains(r)));
            }
            if hit {
                out.push(f.id);
                // Any driven dimension exposed by an affected sketch also propagates downstream (#14426).
                if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                    let added: Vec<String> =
                        sketch.driven_dimension_params().into_iter().filter(|dp| affected.insert((*dp).clone())).cloned().collect();
                    propagate(&mut affected, added);
                }
            }
        }
        out
    }

    /// Add a user parameter (refused when the name exists).
    pub fn add_user_param(&mut self, name: &str, expr_s: &str, unit: Option<&str>, comment: Option<&str>) -> Result<()> {
        if self.name_taken(name.trim()) {
            return Err(DocError::Invalid(format!("there is already a parameter `{}`", name.trim())));
        }
        if self.params.len() >= MAX_PARAMS {
            return Err(DocError::Invalid("too many parameters".into()));
        }
        self.set_param(name.trim(), expr_s, unit, comment)
    }
}

/// One row of an imported parameter table: name, expression, unit, comment, favourite mark, and
/// the number in the `value` column beside an expression.
type ImportRow = (String, String, Option<String>, Option<String>, Option<bool>, Option<f64>);

/// The `favorite` cell export writes: `true` or `false`.
fn favorite_mark(text: &str) -> Result<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(DocError::Invalid(format!("`favorite` must be true or false, not `{other}`"))),
    }
}

/// Split records or fields only outside quotes. A doubled quote toggles twice
/// before the next separator, leaving it inside the same field.
fn split_csv(text: &str, separator: char) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    text.split(move |c| {
        if c == '"' {
            quoted = !quoted;
        }
        c == separator && !quoted
    })
}

fn csv_fields(record: &str, separator: char) -> Result<Vec<String>> {
    split_csv(record, separator)
        .map(|raw| {
            // `unguard` takes off the `'` an export put before a value a spreadsheet would run.
            let field = raw.trim();
            if !field.contains('"') {
                return Ok(crate::csv::unguard(field).to_string());
            }
            let inner = field.strip_prefix('"').and_then(|s| s.strip_suffix('"'));
            match inner {
                Some(s) if s.split("\"\"").all(|part| !part.contains('"')) => Ok(crate::csv::unguard(&s.replace("\"\"", "\"")).to_string()),
                _ => Err(DocError::Invalid("invalid quoting in parameter CSV".into())),
            }
        })
        .collect()
}

/// Whether `query` spells the starts of some words of `name`, in order, ignoring case: for
/// `tooth_outward_flange_diameter`, `toodia`, `toofla`, `outdia` and `toofladia` all match
/// (#11978). Words may be skipped but not reordered. Underscores, hyphens, spaces and other
/// separators split `name` into words, and so do camelCase and letter-digit boundaries.
/// Underscores, hyphens and spaces in `query` are ignored. A query with any other symbol (an
/// expression such as `width *`) or with no letters or digits never matches here. This only adds
/// to a plain substring search: callers keep that one too.
pub fn name_words_match(name: &str, query: &str) -> bool {
    if query.chars().any(|c| !(c.is_alphanumeric() || matches!(c, '_' | '-' | ' '))) {
        return false;
    }
    let query: Vec<char> = query.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    let words = name_words(name);
    // Every query character must come from some word, so a longer query can never match;
    // this also bounds the work below by the name's length.
    if query.is_empty() || query.len() > words.iter().map(Vec::len).sum::<usize>() {
        return false;
    }
    // `reached[i]`: the first `i` query characters are spelled by word starts seen so far.
    let mut reached = vec![false; query.len() + 1];
    if let Some(first) = reached.first_mut() {
        *first = true;
    }
    for word in &words {
        // From the highest start down, so each word extends a match at most once.
        for start in (0..query.len()).rev() {
            if !reached.get(start).copied().unwrap_or(false) {
                continue;
            }
            let rest = query.get(start..).unwrap_or_default();
            for (k, _) in word.iter().zip(rest).take_while(|(a, b)| a == b).enumerate() {
                if let Some(r) = reached.get_mut(start + k + 1) {
                    *r = true;
                }
            }
        }
        if reached.last().copied().unwrap_or(false) {
            return true;
        }
    }
    false
}

/// The words of a parameter name, in lower case: see [`name_words_match`].
fn name_words(name: &str) -> Vec<Vec<char>> {
    let mut words = Vec::new();
    let mut word: Vec<char> = Vec::new();
    let mut previous: Option<char> = None;
    for c in name.chars() {
        let split = match previous {
            _ if !c.is_alphanumeric() => true,
            Some(p) => (p.is_lowercase() && c.is_uppercase()) || p.is_numeric() != c.is_numeric(),
            None => false,
        };
        if split && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
            previous = Some(c);
        } else {
            previous = None;
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Parameters whose definitions depend on each other in a loop.
pub fn cycles(list: &[(String, String, Kind)]) -> BTreeSet<String> {
    // The loops are the groups of parameters that reach each other, found in one pass over the
    // references (Tarjan's algorithm, without recursion): a walk from every parameter took
    // minutes on a long chain of them (#23823).
    let ids: BTreeMap<&str, usize> = list.iter().enumerate().map(|(i, (n, _, _))| (n.as_str(), i)).collect();
    let reads: Vec<Vec<usize>> = list
        .iter()
        .enumerate()
        .map(|(i, (n, e, _))| {
            if ids.get(n.as_str()) == Some(&i) {
                expr::references(e).iter().filter_map(|r| ids.get(r.as_str()).copied()).collect()
            } else {
                Vec::new()
            }
        })
        .collect();
    const UNSEEN: usize = usize::MAX;
    let mut order = vec![UNSEEN; list.len()];
    let mut low = vec![0usize; list.len()];
    let mut open = vec![false; list.len()];
    let mut group: Vec<usize> = Vec::new();
    let mut walk: Vec<(usize, usize)> = Vec::new();
    let mut next = 0usize;
    let mut bad = BTreeSet::new();
    for &root in ids.values() {
        if order[root] != UNSEEN {
            continue;
        }
        walk.push((root, 0));
        while let Some(&(node, at)) = walk.last() {
            if at == 0 {
                order[node] = next;
                low[node] = next;
                next += 1;
                group.push(node);
                open[node] = true;
            }
            if let Some(&to) = reads[node].get(at) {
                if let Some(top) = walk.last_mut() {
                    top.1 += 1;
                }
                if order[to] == UNSEEN {
                    walk.push((to, 0));
                } else if open[to] {
                    low[node] = low[node].min(order[to]);
                }
                continue;
            }
            walk.pop();
            if let Some(&(parent, _)) = walk.last() {
                low[parent] = low[parent].min(low[node]);
            }
            if low[node] != order[node] {
                continue;
            }
            // `node` closes a group: a loop when it has several members or reads itself.
            let from = group.iter().rposition(|&m| m == node).unwrap_or(0);
            let looped = group.len() - from > 1 || reads[node].contains(&node);
            for member in group.drain(from..) {
                open[member] = false;
                if looped && let Some((name, _, _)) = list.get(member) {
                    bad.insert(name.clone());
                }
            }
        }
    }
    bad
}

/// The numbers `n` for which `{base}{n}` is among `names` (written as `n` is: no sign or
/// leading zeros).
pub(crate) fn numbers_after<'a>(base: &str, names: impl Iterator<Item = &'a str>) -> std::collections::HashSet<u64> {
    names
        .filter_map(|name| name.strip_prefix(base))
        .filter(|digits| !digits.is_empty() && !digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|digits| digits.parse().ok())
        .collect()
}

#[cfg(test)]
mod design_length_tests {
    use crate::Document;

    fn written(units: &str, mm: f64) -> (String, String) {
        let mut doc = Document::new("Units");
        doc.units = units.into();
        doc.design_length(mm)
    }

    #[test]
    fn a_measured_length_is_written_in_the_design_units() {
        let w = |u: &str, e: &str| (u.to_string(), e.to_string());
        assert_eq!(written("in", 25.4), w("in", "1 in"));
        assert_eq!(written("in", 12.7), w("in", "0.5 in"));
        assert_eq!(written("in", 10.0), w("in", "0.39370079 in"));
        assert_eq!(written("cm", 12.34), w("cm", "1.234 cm"));
        assert_eq!(written("mm", 12.3456789), w("mm", "12.345679 mm"));
        assert_eq!(written("in", -25.4), w("in", "-1 in"));
        assert_eq!(written("in", -1e-12), w("in", "0 in"));
        // Unknown or non-length units keep millimetres.
        assert_eq!(written("parsec", 5.0), w("mm", "5 mm"));
        assert_eq!(written("deg", 5.0), w("mm", "5 mm"));
        assert_eq!(written("", 5.0), w("mm", "5 mm"));
    }

    /// A bare number typed as a formula (`=5`) means the design's units like `5` does.
    #[test]
    fn a_formula_that_is_a_bare_number_gets_the_design_unit() {
        let mut doc = Document::new("Units");
        doc.units = "in".into();
        let length = crate::expr::Kind::Length;
        assert_eq!(doc.with_design_unit("5", length), "5 in");
        assert_eq!(doc.with_design_unit("=5", length), "=5 in");
        assert_eq!(doc.with_design_unit("=5 mm", length), "=5 mm");
        let inches = doc.eval(&doc.with_design_unit("=5", length), length).unwrap();
        assert!((inches - 127.0).abs() < 1e-9, "{inches}");
    }

    /// A bare number written with a decimal comma (`2,5`) or as a mixed number (`2 1/8`) means the
    /// design's units like `2.5` does, not millimetres.
    #[test]
    fn a_decimal_comma_or_mixed_number_gets_the_design_unit() {
        let mut doc = Document::new("Units");
        doc.units = "in".into();
        let length = crate::expr::Kind::Length;
        assert_eq!(doc.with_design_unit("2,5", length), "2,5 in");
        assert_eq!(doc.with_design_unit("-,5", length), "-,5 in");
        assert_eq!(doc.with_design_unit("=2 1/8", length), "=2 1/8 in");
        assert_eq!(doc.with_design_unit("w = 2,5", length), "w = 2,5 in");
        let inches = doc.eval(&doc.with_design_unit("2 1/8", length), length).unwrap();
        assert!((inches - 2.125 * 25.4).abs() < 1e-9, "{inches}");
        // Anything that is not one bare number is left as typed.
        for e in ["2,5 mm", "2 1/8\"", "(2,5)", "2,5 + 1", "1/2", "d3"] {
            assert_eq!(doc.with_design_unit(e, length), e, "{e}");
        }
    }

    #[test]
    fn the_written_value_reads_back_within_a_micrometre() {
        for units in ["mm", "cm", "m", "in", "ft"] {
            let mut doc = Document::new("Units");
            doc.units = units.into();
            for mm in [0.001, 1.0, 12.345_678_9, 25.4, 999.999, 12_345.678] {
                let (_, e) = doc.design_length(mm);
                let back = doc.eval(&e, crate::expr::Kind::Length).unwrap();
                assert!((back - mm).abs() <= 1e-6, "{units} {mm}: {e} reads {back}");
            }
        }
    }
}

#[cfg(test)]
mod name_words_tests {
    use super::name_words_match;

    #[test]
    fn the_starts_of_words_in_order_find_a_long_name() {
        let name = "tooth_outward_flange_diameter";
        for query in ["too", "dia", "toodia", "toofla", "outdia", "toofladia", "TooDia", "too_dia", "tooth outward", "toothoutwardflangediameter"] {
            assert!(name_words_match(name, query), "{query}");
        }
        // Out of order, from inside a word, more than the words hold, or not a name at all.
        for query in ["diatoo", "ooth", "toodiax", "toox", "", "_", "-  ", "tooth *", "too.dia"] {
            assert!(!name_words_match(name, query), "{query}");
        }
    }

    #[test]
    fn camel_case_hyphens_and_digits_split_words() {
        assert!(name_words_match("boltHoleDepth", "bhd"));
        assert!(name_words_match("boltHoleDepth", "holedep"));
        assert!(name_words_match("rib-count-max", "rcm"));
        assert!(name_words_match("hole2_depth", "h2d"));
        assert!(name_words_match("Länge_Außen", "läau"));
        assert!(!name_words_match("boltholedepth", "bhd"));
    }

    #[test]
    fn a_later_word_can_take_over_part_of_a_match() {
        // `ab` must not be taken whole from `abc` when the match needs `a` and then `bd...`.
        assert!(name_words_match("abc_bd", "abd"));
        assert!(name_words_match("aa_ab", "aab"));
    }

    #[test]
    fn hostile_names_and_queries_never_panic() {
        let long = "a_".repeat(5_000);
        assert!(name_words_match(&long, &"a".repeat(5_000)));
        assert!(!name_words_match(&long, &"a".repeat(5_001)));
        for (name, query) in [("", "a"), ("\u{0}", "\u{0}"), ("İ", "i"), ("ß", "ss"), ("🙂_x", "x"), ("x", "🙂")] {
            let _ = name_words_match(name, query);
        }
    }
}

#[cfg(test)]
pub(crate) mod param_rows_tests {
    //! The parameters table against the rows as they were built before the readers of text
    //! parameters and of rules were found in one pass, and what building it costs.

    use std::cell::Cell;
    use std::collections::{BTreeMap, BTreeSet};

    use cad_values::Vec3;
    use serde_json::json;
    use solidcraft_sketch::{Link, Sketch};

    use super::{ParamRow, thread_size_references};
    use crate::expr::{self, Expr, Kind};
    use crate::plastic::PlasticRule;
    use crate::sheet::{SheetRule, rule_references};
    use crate::text_params::TextParam;
    use crate::{Document, FacePick, Feature, FeatureKind, Operation, Param, PlaneRef, ProfileSel, SketchId};

    thread_local! {
        static PARAM_SEARCHES: Cell<usize> = const { Cell::new(0) };
        static RULES_READ: Cell<usize> = const { Cell::new(0) };
        static WORDS_READ: Cell<usize> = const { Cell::new(0) };
        static TEXT_SEARCHES: Cell<usize> = const { Cell::new(0) };
        static TEXTS_INDEXED: Cell<usize> = const { Cell::new(0) };
        static TEXT_SCANS: Cell<usize> = const { Cell::new(0) };
    }

    /// A search of the parameter list by name on this thread ([`Document::param`]).
    pub(crate) fn count_param_search() {
        PARAM_SEARCHES.set(PARAM_SEARCHES.get() + 1);
    }

    /// A search of the text parameter list by name on this thread ([`Document::text_param`]).
    pub(crate) fn count_text_search() {
        TEXT_SEARCHES.set(TEXT_SEARCHES.get() + 1);
    }

    /// Text parameters put into a name index on this thread
    /// ([`crate::text_params::TextLookup`]).
    pub(crate) fn count_texts_indexed(n: usize) {
        TEXTS_INDEXED.set(TEXTS_INDEXED.get() + n);
    }

    /// A scan of the text list for one name by a lookup on this thread
    /// ([`crate::text_params::TextLookup`]).
    pub(crate) fn count_text_scan() {
        TEXT_SCANS.set(TEXT_SCANS.get() + 1);
    }

    /// A rule's expression read for the names it uses on this thread
    /// ([`crate::sheet::rule_references`]).
    pub(crate) fn count_rule_read() {
        RULES_READ.set(RULES_READ.get() + 1);
    }

    /// A words expression read for the names it uses on this thread
    /// ([`crate::text_params::references`]).
    pub(crate) fn count_words_read() {
        WORDS_READ.set(WORDS_READ.get() + 1);
    }

    /// `feature_reads` as it was before this change. It read every rule again for each sheet
    /// metal or plastic feature.
    fn old_feature_reads(doc: &Document, f: &Feature) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        if let FeatureKind::Sketch { sketch, .. } = &f.kind {
            names.extend(sketch.patterns.iter().flat_map(|p| p.expressions.values()).flat_map(|e| expr::references(e)));
            names.extend(sketch.patterns.iter().flat_map(|p| p.kind.row_expressions()).flat_map(|e| expr::references(e)));
            names.extend(sketch.groups.iter().flat_map(|g| g.patterns.iter()).flat_map(|gp| gp.expressions()).flat_map(|e| expr::references(e)));
            names.extend(sketch.text_exprs().into_iter().flat_map(|(_, e)| expr::references(e)));
            names.extend(sketch.patterns.iter().filter_map(|p| p.count_expression.as_deref()).flat_map(expr::references));
            names.extend(sketch.text_word_exprs().into_iter().flat_map(|e| crate::text_params::references(e)));
        }
        if f.kind.is_sheet() {
            names.extend(doc.sheet.rules.iter().flat_map(|r| r.fields()).flat_map(|(f, e, _)| rule_references(f, e)));
        }
        if f.kind.is_plastic() {
            names.extend(doc.plastic.rules.iter().flat_map(|r| r.fields()).flat_map(|(f, e, _)| rule_references(f, e)));
        }
        names
    }

    /// `param_rows` as it was before this change, to compare with. It walked every feature for
    /// each text parameter's readers, searched the features for each reader, searched the
    /// parameters for each user or sketch row's unit and read every rule again for each sheet
    /// metal or plastic feature.
    fn old_param_rows(doc: &Document) -> Vec<ParamRow> {
        let (vals, errs) = doc.param_values();
        let all = doc.all_param_exprs();
        let refs: BTreeMap<String, Vec<String>> = all.iter().map(|(n, e, _)| (n.clone(), expr::references(e))).collect();
        let mut users: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (k, r) in &refs {
            for x in r {
                users.entry(x.as_str()).or_default().push(k.clone());
            }
        }
        let reads: Vec<(String, BTreeSet<String>)> =
            doc.features.iter().map(|f| (format!("Feature:{}", f.name), old_feature_reads(doc, f))).collect();
        for (feature, names) in &reads {
            for n in names {
                users.entry(n.as_str()).or_default().push(feature.clone());
            }
        }
        let used_by = |n: &str| -> Vec<String> { users.get(n).cloned().unwrap_or_default() };
        let value = |n: &str, k: Kind| {
            vals.get(n).and_then(|v| v.to_kind(k).ok()).map(|x| if k == Kind::Angle { x.to_degrees() } else { x }).map(expr::round_reported)
        };
        let unified = |n: &str| vals.get(n).map(|v| expr::round_reported(expr::reported_value(*v)));
        let mut rows = Vec::new();
        for p in &doc.params {
            rows.push(ParamRow {
                name: p.name.clone(),
                expression: p.expr.clone(),
                unit: p.unit.clone(),
                value: unified(&p.name),
                display_value: doc.param_display_value(&vals, &p.name).map(expr::round_reported),
                error: errs.get(&p.name).cloned(),
                comment: p.comment.clone(),
                source: if p.model { "sketch" } else { "user" },
                feature: None,
                input: None,
                favorite: doc.favorites.contains(&p.name),
                uses: refs.get(&p.name).cloned().unwrap_or_default(),
                used_by: used_by(&p.name),
                text: None,
                read_only: false,
            });
        }
        for f in &doc.features {
            for (name, (label, e, k)) in f.param_names.iter().zip(f.kind.inputs()) {
                if name.is_empty() {
                    continue;
                }
                rows.push(ParamRow {
                    name: name.clone(),
                    expression: e,
                    unit: k.default_unit().into(),
                    value: value(name, k),
                    display_value: value(name, k),
                    error: errs.get(name).cloned(),
                    comment: doc.param_comments.get(name).cloned().unwrap_or_default(),
                    source: "feature",
                    feature: Some(f.name.clone()),
                    input: Some(label),
                    favorite: doc.favorites.contains(name),
                    uses: refs.get(name).cloned().unwrap_or_default(),
                    used_by: used_by(name),
                    text: None,
                    read_only: false,
                });
            }
        }
        for p in &doc.text_params {
            // What `features_reading_texts` gave for this one name, a walk over every feature.
            let names = BTreeSet::from([p.name.clone()]);
            let readers: Vec<u64> = doc
                .features
                .iter()
                .filter(|f| match &f.kind {
                    FeatureKind::Sketch { sketch, .. } => {
                        sketch.text_word_exprs().iter().any(|e| crate::text_params::references(e).iter().any(|r| names.contains(r)))
                    }
                    _ => false,
                })
                .map(|f| f.id)
                .collect();
            rows.push(ParamRow {
                name: p.name.clone(),
                expression: p.text.clone(),
                unit: crate::text_params::TEXT_UNIT.into(),
                value: None,
                display_value: None,
                error: None,
                comment: p.comment.clone(),
                source: "user",
                feature: None,
                input: None,
                favorite: doc.favorites.contains(&p.name),
                uses: Vec::new(),
                used_by: readers.iter().filter_map(|id| doc.feature(*id)).map(|f| format!("Feature:{}", f.name)).collect(),
                text: Some(p.text.clone()),
                read_only: false,
            });
        }
        rows
    }

    /// Numbers picked the same way on every run (a linear congruential generator).
    struct Pick(u64);

    impl Pick {
        fn of(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as usize % n.max(1)
        }

        fn from<'a>(&mut self, list: &[&'a str]) -> &'a str {
            list[self.of(list.len())]
        }
    }

    fn cube(sizes: [&str; 3]) -> FeatureKind {
        let [length, width, height] = sizes.map(Expr::new);
        FeatureKind::Box { corner: crate::point_expr(Vec3::ZERO), length, width, height, operation: Operation::NewBody, centred: false, turn: None }
    }

    /// A feature as `add_feature` makes one, to give another id, name, kind and input names.
    fn template() -> Feature {
        let mut doc = Document::new("template");
        let id = doc.add_feature(cube(["1", "1", "1"]), None).unwrap();
        doc.feature(id).unwrap().clone()
    }

    fn feature(template: &Feature, id: u64, name: &str, kind: FeatureKind, param_names: Vec<String>) -> Feature {
        Feature { id, name: name.into(), kind, param_names, ..template.clone() }
    }

    /// A sketch text whose words are `words` and whose height is `height`.
    fn text_link(k: usize, words: &str, height: &str) -> Link {
        let source = json!({"type": "text", "text": "", "at": [0.0, 0.0], "height": 5.0, "exprs": {"text": words, "height": height}});
        serde_json::from_value(json!({"id": format!("j{k}"), "kind": "text", "source": source})).unwrap()
    }

    fn sketch(links: Vec<Link>) -> FeatureKind {
        let mut sketch = Sketch::new();
        sketch.links = links;
        FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }
    }

    /// A sheet metal base flange (its sketch is never built here).
    fn sheet_base() -> FeatureKind {
        FeatureKind::SheetBase { sketch: SketchId(1), profiles: ProfileSel::All, rule: None, flip: false }
    }

    /// A plastic lip whose width and height are `sizes`.
    fn lip(sizes: [&str; 2]) -> FeatureKind {
        let [width, height] = sizes.map(Expr::new);
        FeatureKind::Lip { face: FacePick(Vec3::ZERO), width, height, groove: false, gap: None, outside: false, body: None }
    }

    /// Names that parameters, text parameters and feature inputs share, so names repeat.
    /// Expressions, words and rules read `nobody` too, which only some designs give to a row, so
    /// the others read a name nothing has.
    const SHARED: [&str; 6] = ["a", "w", "d1", "t0", "t1", "nobody"];

    fn name(pick: &mut Pick, prefix: &str, i: usize) -> String {
        if pick.of(3) == 0 { pick.from(&SHARED).to_string() } else { format!("{prefix}{i}") }
    }

    /// Names for the inputs of feature `i`, more or fewer than it has. Some are empty, some
    /// shared with other rows and some its own.
    fn input_names(pick: &mut Pick, i: usize) -> Vec<String> {
        (0..pick.of(5))
            .map(|k| match pick.of(3) {
                0 => String::new(),
                1 => pick.from(&SHARED).into(),
                _ => format!("x{i}_{k}"),
            })
            .collect()
    }

    /// A design picked by `seed` with about `n` of each thing the rows are built from. It holds
    /// user and sketch parameters, feature inputs named, unnamed and repeated, text parameters,
    /// sketches whose texts' words and heights read them, and sheet metal and plastic features
    /// with the rules they are built with. Names repeat, and some name nothing.
    fn mixed(seed: u64, n: usize) -> Document {
        let mut pick = Pick(seed);
        let mut doc = Document::new("rows");
        doc.units = pick.from(&["mm", "in"]).into();
        let exprs = ["10 mm", "a + 2 mm", "w * 2", "a + w", "nobody + 1", "2", "30 deg", "t0", "d1 / 2", "p1 + 1", "x0_0"];
        for i in 0..n {
            let (expr, unit) = (pick.from(&exprs).into(), pick.from(&["mm", "in", "", "deg"]).into());
            doc.params.push(Param { name: name(&mut pick, "p", i), expr, unit, comment: format!("c{i}"), model: pick.of(4) == 0 });
            doc.text_params.push(TextParam { name: name(&mut pick, "t", i), text: format!("T{i}"), comment: String::new(), built: false });
        }
        let template = template();
        let words = ["t0", "t1 + '-' + t0", "'A' + t2", "nobody", "'x'", "t0 + number(a)", "t3 + t3", "'open"];
        for i in 0..n {
            let (id, fname) = (i as u64 + 1, format!("F{}", pick.of(n)));
            match pick.of(6) {
                0 | 1 => {
                    let links = (0..pick.of(3)).map(|k| text_link(k, pick.from(&words), pick.from(&["5", "a", "w + 1", "t1"]))).collect();
                    doc.features.push(feature(&template, id, &fname, sketch(links), Vec::new()));
                }
                2 | 3 => {
                    let sizes = [pick.from(&exprs), pick.from(&exprs), pick.from(&exprs)];
                    let names = input_names(&mut pick, i);
                    doc.features.push(feature(&template, id, &fname, cube(sizes), names));
                }
                4 => doc.features.push(feature(&template, id, &fname, sheet_base(), Vec::new())),
                _ => {
                    let sizes = [pick.from(&exprs), pick.from(&exprs)];
                    let names = input_names(&mut pick, i);
                    doc.features.push(feature(&template, id, &fname, lip(sizes), names));
                }
            }
            if pick.of(3) == 0 {
                doc.favorites.insert(pick.from(&SHARED).into());
            }
            if pick.of(3) == 0 {
                doc.param_comments.insert(format!("x{i}_0"), format!("input {i}"));
            }
        }
        // Outside a rule's own `thickness`, `Thickness` is that rule's thickness, not a name.
        let rule_exprs = ["1 mm", "a", "Thickness", "Thickness * 2", "w + Thickness", "nobody", "d1 / 2"];
        let plastic = PlasticRule::library().swap_remove(0);
        for i in 0..pick.of(n + 1) {
            let mut e = || pick.from(&rule_exprs).to_string();
            let (thickness, bend_radius, gap) = (e(), e(), e());
            doc.sheet.rules.push(SheetRule { thickness, bend_radius, gap, ..SheetRule::named(&format!("R{i}")) });
            let (thickness, clearance, draft) = (e(), e(), e());
            doc.plastic.rules.push(PlasticRule { name: format!("P{i}"), thickness, clearance, draft, ..plastic.clone() });
        }
        doc
    }

    /// The rows are the ones `param_rows` gave before, field for field and in the same order, in
    /// designs mixing every kind of row with repeated, unused and unknown names.
    #[test]
    fn the_rows_are_the_ones_built_one_text_parameter_at_a_time() {
        let (mut read, mut unread, mut repeated, mut unknown, mut sheet, mut plastic) = (0, 0, 0, 0, 0, 0);
        for seed in 0..60 {
            for n in [0, 1, 4, 16] {
                let doc = mixed(seed, n);
                let (rows, old) = (doc.param_rows(), old_param_rows(&doc));
                assert_eq!(rows.len(), old.len(), "seed {seed}, n {n}");
                for (row, old) in rows.iter().zip(&old) {
                    assert_eq!(format!("{row:?}"), format!("{old:?}"), "seed {seed}, n {n}");
                }
                assert_eq!(serde_json::to_value(&rows).unwrap(), serde_json::to_value(&old).unwrap(), "seed {seed}, n {n}");
                read += rows.iter().filter(|r| r.text.is_some() && !r.used_by.is_empty()).count();
                unread += rows.iter().filter(|r| r.text.is_some() && r.used_by.is_empty()).count();
                let names: BTreeSet<&str> = rows.iter().map(|r| r.name.as_str()).collect();
                repeated += rows.len() - names.len();
                unknown += rows.iter().flat_map(|r| &r.uses).filter(|u| !names.contains(u.as_str())).count();
                let read_by = |is: fn(&FeatureKind) -> bool, rules_read: bool| usize::from(rules_read && doc.features.iter().any(|f| is(&f.kind)));
                sheet += read_by(
                    FeatureKind::is_sheet,
                    doc.sheet.rules.iter().flat_map(|r| r.fields()).any(|(f, e, _)| !rule_references(f, e).is_empty()),
                );
                plastic += read_by(
                    FeatureKind::is_plastic,
                    doc.plastic.rules.iter().flat_map(|r| r.fields()).any(|(f, e, _)| !rule_references(f, e).is_empty()),
                );
            }
        }
        // The designs hold text parameters that sketches read and ones none reads, names given
        // to more than one row, names read that no row has, and sheet metal and plastic features
        // whose rules read a name.
        assert!(
            read > 0 && unread > 0 && repeated > 0 && unknown > 0 && sheet > 0 && plastic > 0,
            "{read} {unread} {repeated} {unknown} {sheet} {plastic}"
        );
    }

    /// `params` user parameters, `texts` text parameters and `sketches` sketches whose one text
    /// reads `t0`, as a design file can hold them.
    fn texts_read_by_sketches(params: usize, texts: usize, sketches: usize) -> Document {
        let mut doc = Document::new("texts");
        doc.params = (0..params)
            .map(|i| Param { name: format!("p{i}"), expr: "1 mm".into(), unit: "mm".into(), comment: String::new(), model: false })
            .collect();
        doc.text_params =
            (0..texts).map(|i| TextParam { name: format!("t{i}"), text: String::new(), comment: String::new(), built: false }).collect();
        let template = template();
        doc.features =
            (0..sketches).map(|i| feature(&template, i as u64 + 1, &format!("S{i}"), sketch(vec![text_link(0, "t0", "5")]), Vec::new())).collect();
        doc
    }

    #[test]
    fn thread_size_rename_refuses_literal_collisions_without_changing_document() {
        for (kind, field) in [
            (json!({"type": "thread", "face": [0, 0, 0], "designation": "size_name"}), "designation"),
            (json!({"type": "hole", "position": [0, 0, 0], "direction": [0, 0, -1], "diameter": "5", "thread": "size_name"}), "thread"),
        ] {
            for new in ["M8", "M6x1"] {
                let mut doc = Document::new("rename collision");
                doc.set_text_param("size_name", "M6x1", None).unwrap();
                doc.add_feature(serde_json::from_value(kind.clone()).unwrap(), Some("Thread1")).unwrap();
                let before = doc.to_json();
                let error = doc.rename_param("size_name", new).unwrap_err().to_string();
                assert!(
                    error.contains("Thread1") && error.contains(new) && error.contains("literal") && error.contains("pick another name"),
                    "{error}"
                );
                assert_eq!(doc.to_json(), before);
            }
            // Renaming a parameter sharing a literal's name must leave the literal alone.
            let mut doc = Document::new("literal rename");
            doc.set_text_param("M8", "M6x1", None).unwrap();
            let mut literal = kind;
            literal[field] = json!("M8");
            let id = doc.add_feature(serde_json::from_value(literal).unwrap(), Some("Thread1")).unwrap();
            doc.rename_param("M8", "other_size").unwrap();
            let saved = serde_json::to_value(&doc.feature(id).unwrap().kind).unwrap();
            assert_eq!(saved[field], "M8");
        }
    }

    #[test]
    fn thread_size_expressions_track_parameter_users_and_renames() {
        for (kind, field) in [
            (json!({"type": "thread", "face": [0, 0, 0], "designation": "size_name + ''"}), "designation"),
            (json!({"type": "hole", "position": [0, 0, 0], "direction": [0, 0, -1], "diameter": "5", "thread": "size_name + ''"}), "thread"),
        ] {
            let mut doc = Document::new("thread references");
            doc.set_text_param("size_name", "M6x1", None).unwrap();
            let kind: FeatureKind = serde_json::from_value(kind).unwrap();
            let id = doc.add_feature(kind, Some("Tap")).unwrap();
            let row = doc.param_rows().into_iter().find(|r| r.name == "size_name").unwrap();
            assert_eq!(row.used_by, ["Feature:Tap"]);
            assert_eq!(doc.param_users("size_name").len(), 1);
            assert_eq!(doc.features_using_param("size_name"), [id]);
            assert!(doc.remove_param("size_name").is_err());
            doc.rename_param("size_name", "new_size").unwrap();
            let saved = serde_json::to_value(&doc.feature(id).unwrap().kind).unwrap();
            assert_eq!(saved[field], "new_size + ''");
            assert_eq!(doc.param_users("new_size").len(), 1);
            assert!(doc.param_users("size_name").is_empty());
        }
        // A literal designation takes precedence over a parameter of the same name.
        assert!(thread_size_references("M8").is_empty());
        assert_eq!(thread_size_references("'M' + number(size)"), ["size"]);
    }

    /// Building the rows reads each sketch text's words twice, however many text parameters
    /// there are, and searches the features or the parameters for no row. Asking for each text
    /// parameter's readers in turn read every sketch's words once per text parameter, then
    /// searched the features for each reader and the parameters for each user row's unit, so a
    /// design with many text parameters and sketches took far longer to list than to read.
    #[test]
    fn the_rows_read_each_sketch_text_twice_whatever_the_number_of_text_parameters() {
        let (params, texts, sketches) = (300, 300, 200);
        let doc = texts_read_by_sketches(params, texts, sketches);
        WORDS_READ.set(0);
        PARAM_SEARCHES.set(0);
        let mut rows = Vec::new();
        let work = crate::eval::cost_tests::counted(|| rows = doc.param_rows());
        // Each sketch has one text, read once for what the sketch itself reads (#12293) and once
        // for the readers of the text parameters. Asking per text parameter read it once more for
        // each one, 200 × (1 + 300) = 60,200 reads.
        assert!(WORDS_READ.get() <= 2 * sketches, "{}", WORDS_READ.get());
        // Every feature and parameter is met walking the lists in order. The old way searched
        // the features once per reader of `t0` (200) and the parameters once per user row (300).
        assert_eq!((work.feature_searches, PARAM_SEARCHES.get()), (0, 0));
        // `t0` lists every sketch in timeline order, and no other text parameter has a reader.
        let texts: Vec<&ParamRow> = rows.iter().filter(|r| r.text.is_some()).collect();
        assert_eq!(texts.len(), 300);
        let all: Vec<String> = (0..sketches).map(|i| format!("Feature:S{i}")).collect();
        assert_eq!(texts[0].used_by, all);
        assert!(texts[1..].iter().all(|r| r.used_by.is_empty()));
    }

    /// Listing a design of many text parameters built from parameters took quadratic time: every
    /// built text's words looked each name they read up in the text list by a scan, and every row
    /// walked every built text's references to find its readers (#29895). The rows read through
    /// one index of the text parameters, so listing them searches the text list not at all.
    #[test]
    fn the_listing_searches_the_text_list_no_thing_like_its_number_of_text_parameters() {
        let texts = 2000;
        let mut doc = Document::new("many texts");
        doc.params = vec![Param { name: "h".into(), expr: "5 mm".into(), unit: "mm".into(), comment: String::new(), model: false }];
        doc.text_params =
            (0..texts).map(|i| TextParam { name: format!("t{i}"), text: "'S' + number(h, 0)".into(), comment: String::new(), built: true }).collect();
        TEXT_SEARCHES.set(0);
        TEXT_SCANS.set(0);
        let rows = doc.param_rows();
        // Reading the words of the 2000 built texts used to search the list once per name per
        // text, 2000 × 2000 at least; the index makes it none.
        assert_eq!(TEXT_SEARCHES.get(), 0, "{}", TEXT_SEARCHES.get());
        // One lookup serves the whole listing, so it scans the list for its first names only, a
        // fixed number however many texts there are; a lookup per text would scan it for each.
        assert!(TEXT_SCANS.get() <= crate::text_params::SCANNED_NAMES, "{}", TEXT_SCANS.get());
        // Every text reads the same words and comes to the same text.
        let built: Vec<&ParamRow> = rows.iter().filter(|r| r.text.is_some()).collect();
        assert_eq!(built.len(), texts);
        assert!(built.iter().all(|r| r.text.as_deref() == Some("S5")));
        // Each text reads `h`, so `h` lists every one of them, in name order.
        let h = rows.iter().find(|r| r.name == "h").unwrap();
        assert_eq!(h.used_by.len(), texts);
        assert_eq!(h.used_by.first().map(String::as_str), Some("t0"));
        assert_eq!(h.used_by.last().map(String::as_str), Some("t999"));
    }

    /// What `parameters.add` asks the document for a new text parameter: add it, evaluate the
    /// numbers, and read what it comes to. Reading it built an index of every text parameter, so
    /// adding many cost the square of their number on top of the rest (#29895). One text that
    /// reads a number asks for fewer names than are indexed for, however long the list is.
    #[test]
    fn adding_a_text_parameter_indexes_no_thing_like_the_number_of_text_parameters() {
        for texts in [10, 2000] {
            let mut doc = Document::new("many texts");
            doc.params = vec![Param { name: "h".into(), expr: "5 mm".into(), unit: "mm".into(), comment: String::new(), model: false }];
            doc.text_params = (0..texts)
                .map(|i| TextParam { name: format!("t{i}"), text: "'S' + number(h, 0)".into(), comment: String::new(), built: true })
                .collect();
            TEXTS_INDEXED.set(0);
            doc.add_user_param("added", "'S' + number(h, 0)", Some("text"), None).unwrap();
            let (vals, _) = doc.param_values();
            assert_eq!(doc.text_value("added", &vals).unwrap(), "S5");
            assert_eq!(TEXTS_INDEXED.get(), 0, "{texts} texts: {}", TEXTS_INDEXED.get());
        }
    }

    /// The names read by a scan and those read through the index, which takes over after a few
    /// ([`crate::text_params::TextLookup`]), give the same texts and the same refusals (#29895).
    #[test]
    fn texts_read_the_same_before_and_after_the_names_are_indexed() {
        let mut doc = Document::new("mixed");
        doc.add_user_param("h", "5 mm", None, None).unwrap();
        doc.add_user_param("t0", "'S' + number(h, 0)", Some("text"), None).unwrap();
        // A chain far longer than the names found by a scan: each text reads the one before.
        for i in 1..20 {
            doc.add_user_param(&format!("t{i}"), &format!("t{} + '-' + number(h, 0)", i - 1), Some("text"), None).unwrap();
        }
        let (vals, _) = doc.param_values();
        let chained = format!("S5{}", "-5".repeat(19));
        TEXTS_INDEXED.set(0);
        assert_eq!(doc.text_value("t19", &vals).unwrap(), chained);
        assert_eq!(TEXTS_INDEXED.get(), 20, "the chain is read through the index");
        assert_eq!(doc.text_value("t1", &vals).unwrap(), "S5-5");
        assert_eq!(doc.eval_words("t19 + '/' + t0", &vals).unwrap(), format!("{chained}/S5"));
        // A duplicate name adds nothing.
        let before = doc.clone();
        for (name, unit) in [("t3", Some("text")), ("h", Some("text")), ("t3", None)] {
            let refused = doc.add_user_param(name, "'x'", unit, None).unwrap_err().to_string();
            assert!(refused.ends_with(&format!("there is already a parameter `{name}`")), "{refused}");
        }
        assert!(doc == before);
        // A loop is refused when it is read, before and after the index takes over.
        doc.set_text_param("t0", "t19 + ''", None).unwrap();
        for name in ["t0", "t19"] {
            let refused = doc.text_value(name, &vals).unwrap_err().to_string();
            assert!(refused.contains(&format!("in a circle: {name} → ")) && refused.ends_with(&format!(" → {name}")), "{refused}");
        }
        // Of two texts that share a name, as a design file can hold, the first is read, whether
        // the name is found by a scan or through the index.
        let text = |name: &str, text: &str, built: bool| TextParam { name: name.into(), text: text.into(), comment: String::new(), built };
        let mut twice = Document::new("twice");
        twice.text_params = vec![text("a", "first", false), text("a", "second", false)];
        assert_eq!(twice.text_value("a", &vals).unwrap(), "first");
        assert_eq!(twice.eval_words("a + ".repeat(12).trim_end_matches(" + "), &vals).unwrap(), "first".repeat(12));
    }

    /// User parameter `p0`, `rules` sheet metal rules and `rules` plastic rules, and `features`
    /// features, sheet metal and plastic in turn, as a design file can hold them. The first rule
    /// of each kind reads `p0`, the others hold numbers and `Thickness` only.
    fn rules_read_by_features(rules: usize, features: usize) -> Document {
        let mut doc = texts_read_by_sketches(1, 0, 0);
        let thickness = |i: usize| String::from(if i == 0 { "p0" } else { "1 mm" });
        doc.sheet.rules = (0..rules).map(|i| SheetRule { thickness: thickness(i), ..SheetRule::named(&format!("R{i}")) }).collect();
        let plastic = PlasticRule::library().swap_remove(0);
        doc.plastic.rules = (0..rules).map(|i| PlasticRule { name: format!("P{i}"), thickness: thickness(i), ..plastic.clone() }).collect();
        let template = template();
        let kind = |i: usize| if i.is_multiple_of(2) { sheet_base() } else { lip(["1", "1"]) };
        doc.features = (0..features).map(|i| feature(&template, i as u64 + 1, &format!("F{i}"), kind(i), Vec::new())).collect();
        doc
    }

    /// Building the rows reads each sheet metal and plastic rule once, however many features are
    /// built with them. Reading every rule again for each such feature made the work grow with
    /// rules times features, even when the rules read no parameter.
    #[test]
    fn the_rows_read_each_rule_once_whatever_the_number_of_sheet_metal_and_plastic_features() {
        let (rules, features) = (40, 60);
        let doc = rules_read_by_features(rules, features);
        RULES_READ.set(0);
        let rows = doc.param_rows();
        // A sheet metal rule holds 9 expressions and a plastic rule 10, each read once. Reading
        // the rules again for each of the 30 sheet metal and 30 plastic features read
        // 30 × 40 × 9 + 30 × 40 × 10 = 22,800.
        assert!(RULES_READ.get() <= rules * (9 + 10), "{}", RULES_READ.get());
        // `p0` lists every feature, in timeline order.
        let all: Vec<String> = (0..features).map(|i| format!("Feature:F{i}")).collect();
        assert_eq!(rows[0].used_by, all);
    }

    #[test]
    fn renaming_numeric_param_keeps_text_study_param_values_unchanged() {
        let mut doc = Document::new("rename-study-param");
        doc.set_param("width", "10 mm", None, None).unwrap();
        doc.set_text_param("caption", "width", None).unwrap();
        doc.set_param("height", "20 mm", None, None).unwrap();
        doc.assembly.studies.push(crate::motion::MotionStudy {
            id: 1,
            name: "S".into(),
            steps: 10,
            keys: Vec::new(),
            configs: Vec::new(),
            params: vec![
                crate::motion::StudyParamKey { step: 0, name: "caption".into(), value: "width".into() },
                crate::motion::StudyParamKey { step: 0, name: "height".into(), value: "width * 2".into() },
            ],
        });
        doc.rename_param("width", "span").unwrap();
        let pks = &doc.assembly.studies[0].params;
        assert_eq!(pks[0].value, "width");
        assert_eq!(pks[1].value, "span * 2");
    }

    #[test]
    fn a_text_study_override_uses_only_the_parameters_it_is_built_from() {
        let mut doc = Document::new("study-param-users");
        doc.set_param("A", "10 mm", None, None).unwrap();
        doc.set_text_param("caption", "none", None).unwrap();
        doc.assembly.studies.push(crate::motion::MotionStudy {
            id: 1,
            name: "S".into(),
            steps: 10,
            keys: Vec::new(),
            configs: Vec::new(),
            params: vec![crate::motion::StudyParamKey { step: 0, name: "caption".into(), value: "REV-A".into() }],
        });
        // The text "REV-A" is a text as typed, not parameter `A` taken from `REV`.
        assert!(doc.param_users("A").is_empty(), "{:?}", doc.param_users("A"));
        doc.clone().remove_param("A").unwrap();
        doc.assembly.studies[0].params[0].value = "'REV ' + number(A)".into();
        assert!(doc.remove_param("A").is_err(), "built from `A`");
        assert!(doc.remove_param("caption").is_err(), "the study sets it");
    }
}

#[cfg(test)]
mod user_group_tests {
    use super::*;

    #[test]
    fn namespace_groups_are_part_of_document_equality_even_when_render_is_ignored() {
        let mut doc = Document::new("groups");
        let id = doc.create_user_parameter_group("Mount").unwrap().id;
        let mut other = doc.clone();
        assert!(doc.same_apart_from(&other, &[]));
        other.rename_user_parameter_group(id, "Frame").unwrap();
        // A rename keeps the allocation counter unchanged, isolating the field.
        assert_eq!(doc.next_id, other.next_id);
        assert!(!doc.same_apart_from(&other, &[]));
        assert!(!doc.same_apart_from(&other, &[crate::document::DesignPart::Render]));
        assert!(other.differs_only_in_user_parameter_groups(&doc));
    }

    #[test]
    fn namespace_repairs_preserve_unrelated_edits_and_do_not_reissue_ids() {
        let mut doc = Document::new("old");
        let id = doc.create_parameter_group("servo", None, true).unwrap().id;
        doc.params.push(crate::Param { name: "legacy.d1".into(), expr: "3 mm".into(), unit: "mm".into(), comment: String::new(), model: true });
        let mut restored = Document::from_json(&doc.to_json()).unwrap();
        assert!(restored.load_warnings.iter().any(|warning| warning.contains("dotted model")));
        restored.rename_user_parameter_group(id, "drive").unwrap();
        assert!(restored.param("legacy.d1").is_some());
        assert_eq!(restored.user_parameter_groups.membership("legacy.d1"), None);
        restored.delete_user_parameter_group(id).unwrap();
        assert!(restored.create_parameter_group_with_id("stale", None, true, Some(id)).is_err());
    }

    #[test]
    fn namespace_rename_refuses_to_reuse_a_stale_diagnostic() {
        let mut doc = Document::new("diagnostic");
        doc.create_parameter_group("servo", None, true).unwrap();
        doc.set_param("servo.width", "2 mm", None, None).unwrap();
        let kind: FeatureKind = serde_json::from_value(serde_json::json!({
            "type":"box","length":"servo.width","width":"10 mm","height":"10 mm","corner":[0,0,0]
        }))
        .unwrap();
        doc.add_feature(kind, Some("Box")).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let mut updated = doc.clone();
        updated.rename_param("servo.width", "servo.length").unwrap();
        model.results[0].warning = Some("Check servo.width.".into());
        assert!(!model.rename_param(&doc, &updated, "servo.width", "servo.length"));
    }

    /// #37610: a refused change of several parameters names the changed one whose expression is
    /// wrong, not one that only reads it and sorts first.
    #[test]
    fn a_refused_change_of_several_names_the_wrong_one() {
        let mut d = Document::new("d");
        for (name, expr, unit) in [
            ("len", "25", "mm"),
            ("n", "2", ""),
            ("area", "len * n", "mm"),
            ("b", "1", "mm"),
            ("quotient", "10 mm / n", "mm"),
            ("c", "quotient * 2", "mm"),
        ] {
            d.set_param(name, expr, Some(unit), None).unwrap();
        }
        let before = d.clone();
        let mut refused = |changes: &[(&str, &str)]| {
            let changes: Vec<(String, String)> = changes.iter().map(|(n, e)| (n.to_string(), e.to_string())).collect();
            let e = d.change_params_atomic(&changes).unwrap_err().to_string();
            assert_eq!(d, before, "nothing changes");
            e
        };
        // `area` reads `len` and is not changed.
        let e = refused(&[("len", "len * n"), ("n", "3")]);
        assert!(e.contains("parameter `len`: circular reference: len → len (a parameter can't use itself)"), "{e}");
        // `b` is changed too, but only reads the wrong one.
        let e = refused(&[("b", "len + 1 mm"), ("len", "nosuch")]);
        assert!(e.contains("parameter `len`: unknown parameter `nosuch`"), "{e}");
        // The changed one is right, and what it breaks is named: `quotient`, not `c` that reads it.
        let e = refused(&[("n", "0")]);
        assert!(e.contains("parameter `quotient`: "), "{e}");
        // A loop of two changed ones names the loop.
        let e = refused(&[("len", "b"), ("b", "len")]);
        assert!(e.contains("parameter `b`: circular reference: ") && !e.contains("itself"), "{e}");
    }

    #[test]
    fn namespace_bulk_rename_is_atomic_across_a_large_dependency_set() {
        let mut doc = Document::new("bulk");
        let id = doc.create_parameter_group("ax", None, true).unwrap().id;
        for index in 0..200 {
            let expr = if index == 0 { "2 mm".to_owned() } else { format!("ax.v0 + {index} mm") };
            doc.add_user_param(&format!("ax.v{index}"), &expr, None, None).unwrap();
        }
        let before = doc.clone();
        assert!(doc.edit_parameter_group(id, &"z".repeat(62), None).is_err());
        assert_eq!(doc, before);
        assert_eq!(doc.edit_parameter_group(id, "motor", None).unwrap().len(), 200);
        let (values, errors) = doc.param_values();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(values["motor.v199"].v, 201.0);
        assert!(doc.params.iter().all(|p| p.name.starts_with("motor.") && doc.user_parameter_groups.membership(&p.name) == Some(id)));
    }

    #[test]
    fn replayed_namespace_cannot_reuse_a_numbered_folder_id() {
        use crate::ids::ObjectId;
        let mut doc = Document::new("folders");
        doc.browser_groups.push(crate::BrowserGroup {
            id: ObjectId::numbered(41),
            name: "Parts".into(),
            component: 0,
            folder: "Bodies".into(),
            parent: None,
            items: vec![],
        });
        doc.timeline_groups.push(crate::TimelineGroup {
            id: ObjectId::numbered(42),
            name: "Cuts".into(),
            parent: None,
            features: vec![],
            joints: vec![],
        });
        for id in [41, 42] {
            assert!(doc.create_parameter_group_with_id("servo", None, true, Some(id)).is_err());
        }
        assert!(doc.user_parameter_groups.groups().is_empty());
        assert_eq!(doc.create_parameter_group("servo", None, true).unwrap().id, 43);
    }

    #[test]
    fn nested_groups_are_bounded_and_renames_follow_identity() {
        let mut doc = Document::new("paths");
        let servo = doc.create_parameter_group("servo", None, true).unwrap();
        let mount = doc.create_parameter_group("mount", Some(servo.id), true).unwrap();
        let board = doc.create_parameter_group("pcb", None, true).unwrap();
        for invalid in ["servo", "servo.mount", "servo.x", "servo.y", "servo.pi", "missing.width", "servo..width"] {
            assert!(doc.add_user_param(invalid, "1", None, None).is_err(), "{invalid}");
        }
        doc.add_user_param("servo_width", "10 mm", None, None).unwrap();
        doc.add_user_param("servo.mount.width", "servo_width + 1 mm", None, None).unwrap();
        doc.add_user_param("pcb.width", "servo.mount.width * 2", None, None).unwrap();
        doc.add_user_param("servo.label", "Part", Some("text"), None).unwrap();
        doc.add_user_param("caption", r#"servo.label + " " + number(servo.mount.width)"#, Some("text"), None).unwrap();
        let before = doc.clone();
        assert!(doc.edit_parameter_group(servo.id, "servo", Some(mount.id)).is_err());
        assert!(doc.edit_parameter_group(mount.id, "width", Some(board.id)).is_err());
        assert!(doc.delete_user_parameter_group(mount.id).is_err());
        assert!(doc.remove_param("servo.mount.width").is_err());
        assert_eq!(doc, before);
        doc.edit_parameter_group(mount.id, "holes", Some(board.id)).unwrap();
        doc.rename_user_parameter_group(servo.id, "motor").unwrap();
        let doc = Document::from_json(&doc.to_json_checked().unwrap()).unwrap();
        assert_eq!(doc.user_parameter_groups.membership("pcb.holes.width"), Some(mount.id));
        assert_eq!(doc.param("pcb.width").unwrap().expr, "pcb.holes.width * 2");
        let vals = doc.param_values().0;
        assert_eq!(vals["pcb.width"], Value::length(22.0));
        assert!(doc.text_value("caption", &vals).unwrap().starts_with("Part 11"));
        // Corrupted saved hierarchy/membership repairs gracefully on open with load_warnings
        // rather than failing to open the design.
        let mut value = serde_json::to_value(&doc).unwrap();
        value["user_parameter_groups"]["groups"][0]["parent"] = servo.id.into();
        let cyclic = Document::from_json(&value.to_string()).unwrap();
        assert!(cyclic.user_parameter_groups.group(servo.id).is_err());
        assert_eq!(cyclic.user_parameter_groups.membership("pcb.holes.width"), Some(mount.id));
        assert_eq!(cyclic.load_warnings.len(), 1);
        assert!(cyclic.load_warnings[0].contains("dropped"), "{:?}", cyclic.load_warnings);

        let mut value = serde_json::to_value(&doc).unwrap();
        value["user_parameter_groups"]["members"]["pcb.width"] = servo.id.into();
        let repaired_member = Document::from_json(&value.to_string()).unwrap();
        assert_eq!(repaired_member.user_parameter_groups.membership("pcb.width"), Some(board.id));
        assert_eq!(repaired_member.load_warnings.len(), 1);
        assert!(repaired_member.load_warnings[0].contains("repaired"), "{:?}", repaired_member.load_warnings);
        assert!(Document::from_json(&repaired_member.to_json_checked().unwrap()).unwrap().load_warnings.is_empty());

        // Missing parent, mutual cycle, depth > 8, mixed namespace/ordinary child, invalid
        // namespace identifier, namespace colliding with a parameter, and ordinary param in a
        // namespace group all repair on load and emit load_warnings.
        let mut corrupt = serde_json::to_value(&doc).unwrap();
        let groups = corrupt["user_parameter_groups"]["groups"].as_array_mut().unwrap();
        groups.push(serde_json::json!({"id": 500, "name": "Orphan", "parent": 999999}));
        groups.push(serde_json::json!({"id": 501, "name": "CycleA", "parent": 502}));
        groups.push(serde_json::json!({"id": 502, "name": "CycleB", "parent": 501}));
        groups.push(serde_json::json!({"id": 503, "name": "MixedChild", "parent": board.id, "namespace": false}));
        groups.push(serde_json::json!({"id": 504, "name": "1bad", "namespace": true}));
        groups.push(serde_json::json!({"id": 505, "name": "servo_width", "namespace": true}));
        let mut deep_parent: Option<u64> = None;
        for depth in 0..9u64 {
            let id = 600 + depth;
            groups.push(serde_json::json!({"id": id, "name": format!("lvl{depth}"), "parent": deep_parent}));
            deep_parent = Some(id);
        }
        corrupt["user_parameter_groups"]["members"]["servo_width"] = board.id.into();
        let opened = Document::from_json(&corrupt.to_string()).unwrap();
        assert!(opened.user_parameter_groups.group(500).is_err());
        assert!(opened.user_parameter_groups.group(501).is_err());
        assert!(opened.user_parameter_groups.group(502).is_err());
        assert!(opened.user_parameter_groups.group(503).is_err());
        assert!(opened.user_parameter_groups.group(504).is_err());
        assert!(opened.user_parameter_groups.group(505).is_err());
        assert!(opened.user_parameter_groups.group(607).is_ok());
        assert!(opened.user_parameter_groups.group(608).is_err(), "9th nesting level must be dropped");
        assert_eq!(opened.user_parameter_groups.membership("servo_width"), None);
        assert_eq!(opened.load_warnings.len(), 1);
        assert!(opened.load_warnings[0].contains("7 invalid or duplicate parameter groups were dropped"), "{:?}", opened.load_warnings);
        assert!(opened.load_warnings[0].contains("1 parameter assignment was returned to Ungrouped"), "{:?}", opened.load_warnings);
        assert!(Document::from_json(&opened.to_json_checked().unwrap()).unwrap().load_warnings.is_empty());

        let mut doc = doc;
        let mut parent = None;
        for _ in 0..8 {
            parent = Some(doc.create_parameter_group("layer", parent, false).unwrap().id);
        }
        assert!(doc.create_parameter_group("too deep", parent, false).is_err());
    }

    #[test]
    fn user_parameter_groups_validate_saved_membership() {
        let mut doc = Document::new("groups");
        let old = doc.to_json_checked().unwrap();
        assert!(!old.contains("user_parameter_groups"));
        let empty = Document::from_json(&old).unwrap();
        assert!(empty.user_parameter_groups.is_empty());
        assert!(empty.load_warnings.is_empty());

        doc.add_user_param("span", "25 mm", None, None).unwrap();
        doc.add_user_param("bolt", "4 mm", None, None).unwrap();
        doc.add_user_param("gap", "1 mm", None, None).unwrap();
        let group = doc.create_user_parameter_group(" Mount ").unwrap();
        assert_eq!(group.name, "Mount");
        // Live mutating commands keep strict validation errors.
        assert!(doc.create_user_parameter_group("Mount").is_err());
        assert!(doc.create_user_parameter_group("   ").is_err());
        assert!(doc.create_user_parameter_group(&"a".repeat(129)).is_err());
        assert!(doc.create_user_parameter_group("Bad\nName").is_err());
        assert!(doc.rename_user_parameter_group(group.id, "").is_err());
        assert!(doc.rename_user_parameter_group(group.id, "Bad\tName").is_err());
        let model = doc.new_model_param("10 mm", "mm").unwrap();
        assert!(doc.assign_user_parameter_group(&model, Some(group.id)).is_err());
        doc.assign_user_parameter_group("span", Some(group.id)).unwrap();
        let clean = Document::from_json(&doc.to_json_checked().unwrap()).unwrap();
        assert_eq!(clean.user_parameter_groups, doc.user_parameter_groups);
        assert!(clean.load_warnings.is_empty());

        // Non-eligible and missing members are dropped to Ungrouped with an open warning.
        let mut value = serde_json::to_value(&doc).unwrap();
        value["user_parameter_groups"]["members"][&model] = group.id.into();
        value["user_parameter_groups"]["members"]["missing"] = group.id.into();
        let opened = Document::from_json(&value.to_string()).unwrap();
        assert_eq!(opened.user_parameter_groups, doc.user_parameter_groups);
        assert_eq!(opened.load_warnings.len(), 1);
        assert!(opened.load_warnings[0].contains("Ungrouped"), "{:?}", opened.load_warnings);

        // A duplicate group entry opens with one `Mount` group and records an open warning.
        let duplicate = value["user_parameter_groups"]["groups"][0].clone();
        value["user_parameter_groups"]["groups"].as_array_mut().unwrap().push(duplicate);
        let opened_dup = Document::from_json(&value.to_string()).unwrap();
        assert_eq!(opened_dup.user_parameter_groups.groups().len(), 1);
        assert_eq!(opened_dup.user_parameter_groups.groups()[0].name, "Mount");
        assert_eq!(opened_dup.user_parameter_groups.membership("span"), Some(group.id));
        assert_eq!(opened_dup.load_warnings.len(), 1);
        assert!(opened_dup.load_warnings[0].contains("dropped"), "{:?}", opened_dup.load_warnings);

        // Malformed IDs, names, duplicate IDs/names, and members pointing to dropped groups are
        // repaired on open while keeping `next_id` strictly above surviving group IDs.
        let mut repaired_value = serde_json::to_value(&doc).unwrap();
        repaired_value["next_id"] = 2u64.into();
        let groups = repaired_value["user_parameter_groups"]["groups"].as_array_mut().unwrap();
        groups.push(serde_json::json!({"id": 0, "name": "Zero"}));
        groups.push(serde_json::json!({"id": 20, "name": " Untrimmed "}));
        groups.push(serde_json::json!({"id": 21, "name": ""}));
        groups.push(serde_json::json!({"id": 22, "name": "x".repeat(129)}));
        groups.push(serde_json::json!({"id": 23, "name": "Bad\nControl"}));
        groups.push(serde_json::json!({"id": group.id, "name": "DuplicateId"}));
        groups.push(serde_json::json!({"id": 24, "name": "Mount"}));
        groups.push(serde_json::json!({"id": 75, "name": "Hardware"}));
        repaired_value["user_parameter_groups"]["members"]["bolt"] = 24u64.into();
        repaired_value["user_parameter_groups"]["members"]["gap"] = 20u64.into();

        let mut repaired = Document::from_json(&repaired_value.to_string()).unwrap();
        let surviving: Vec<(u64, &str)> = repaired.user_parameter_groups.groups().iter().map(|g| (g.id, g.name.as_str())).collect();
        assert_eq!(surviving, vec![(group.id, "Mount"), (75, "Hardware")]);
        assert_eq!(repaired.user_parameter_groups.membership("span"), Some(group.id));
        assert_eq!(repaired.user_parameter_groups.membership("bolt"), None);
        assert_eq!(repaired.user_parameter_groups.membership("gap"), None);
        assert!(repaired.next_id > 75, "next_id={} must stay above surviving group id 75", repaired.next_id);
        let created = repaired.create_user_parameter_group("Fasteners").unwrap();
        assert!(created.id > 75);
        assert_eq!(repaired.load_warnings.len(), 1);
        assert!(repaired.load_warnings[0].contains("7 invalid or duplicate parameter groups were dropped"), "{:?}", repaired.load_warnings);
        assert!(repaired.load_warnings[0].contains("2 parameter assignments were returned to Ungrouped"), "{:?}", repaired.load_warnings);
        assert!(Document::from_json(&repaired.to_json_checked().unwrap()).unwrap().load_warnings.is_empty());
    }

    #[test]
    fn load_repair_handles_malformed_records_exhausted_ids_order_and_d_names() {
        // 1. Malformed group record (`parent` is a string) and malformed member value are dropped
        //    with a warning while valid groups and parameters survive.
        let mut doc = Document::new("open_gate");
        doc.add_user_param("span", "10 mm", None, None).unwrap();
        let a = doc.create_parameter_group("A", None, false).unwrap();
        let _b = doc.create_parameter_group("B", None, false).unwrap();
        let c = doc.create_parameter_group("C", Some(a.id), false).unwrap();
        doc.assign_user_parameter_group("span", Some(c.id)).unwrap();
        let mut raw = serde_json::to_value(&doc).unwrap();
        raw["user_parameter_groups"]["groups"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"id": 90, "name": "BadParent", "parent": "not-an-id"}));
        raw["user_parameter_groups"]["groups"].as_array_mut().unwrap().push(serde_json::json!({"id": u64::MAX, "name": "MaxId"}));
        raw["user_parameter_groups"]["groups"].as_array_mut().unwrap().push(serde_json::json!({"id": u64::MAX - 1, "name": "MaxMinusOne"}));
        raw["user_parameter_groups"]["members"]["bad_member"] = serde_json::json!("not-an-id");

        let mut opened = Document::from_json(&raw.to_string()).unwrap();
        // Original creation order A, B, C is preserved (not DFS A, C, B).
        let names: Vec<&str> = opened.user_parameter_groups.groups().iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, vec!["A", "B", "C"]);
        assert_eq!(opened.user_parameter_groups.membership("span"), Some(c.id));
        assert!(
            opened.load_warnings.iter().any(|w| w.contains("3 invalid or duplicate parameter groups were dropped")),
            "{:?}",
            opened.load_warnings
        );
        // `u64::MAX` and `u64::MAX - 1` did not poison `next_id`: allocating a new feature works.
        assert!(opened.allocate_id().is_ok());
        assert!(opened.create_parameter_group("D", None, false).is_ok());

        // 2. Load-time feature-input naming reserves surviving namespace roots like `d1`, while
        //    an explicitly saved `d1` feature input still triggers collision repair.
        let mut ns_doc = Document::new("d1_ns");
        let d1 = ns_doc.create_parameter_group("d1", None, true).unwrap();
        ns_doc.add_user_param("d1.width", "12 mm", None, None).unwrap();
        let box_kind: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "box",
            "length": "10 mm",
            "width": "10 mm",
            "height": "10 mm",
            "corner": [0, 0, 0]
        }))
        .unwrap();
        ns_doc.add_feature(box_kind, Some("Box")).unwrap();
        let mut unnamed_raw = serde_json::to_value(&ns_doc).unwrap();
        unnamed_raw["features"][0]["param_names"] = serde_json::json!([]);
        let unnamed_opened = Document::from_json(&unnamed_raw.to_string()).unwrap();
        assert!(unnamed_opened.user_parameter_groups.group(d1.id).is_ok());
        assert_eq!(unnamed_opened.user_parameter_groups.membership("d1.width"), Some(d1.id));
        assert!(!unnamed_opened.features[0].param_names.iter().any(|n| n == "d1"), "{:?}", unnamed_opened.features[0].param_names);

        unnamed_raw["features"][0]["param_names"] = serde_json::json!(["a1", "a2", "a3", "d1"]);
        let groups = unnamed_raw["user_parameter_groups"]["groups"].as_array_mut().unwrap();
        groups.push(serde_json::json!({"id": ns_doc.features[0].id, "name": "Collision"}));
        groups.push(serde_json::json!({"id": u64::MAX-2, "name": "Overflow"}));
        let mut repaired = Document::from_json(&unnamed_raw.to_string()).unwrap();
        assert_eq!(repaired.user_parameter_groups.groups(), std::slice::from_ref(&d1));
        assert_eq!(repaired.user_parameter_groups.membership("d1.width"), Some(d1.id));
        assert!(!repaired.load_warnings.is_empty());
        assert!(repaired.allocate_id().unwrap() < crate::MAX_FEATURE_ID);
        let mut feature = ns_doc.features[0].clone();
        feature.id = d1.id;
        assert!(ns_doc.insert_feature(feature, vec![]).is_err());

        let mut explicit_raw = serde_json::to_value(&ns_doc).unwrap();
        explicit_raw["features"][0]["param_names"] = serde_json::json!(["d1", "d2", "d3"]);
        let explicit_opened = Document::from_json(&explicit_raw.to_string()).unwrap();
        assert!(explicit_opened.user_parameter_groups.group(d1.id).is_err());
        assert!(!explicit_opened.load_warnings.is_empty());
    }

    #[test]
    fn namespaces_stay_separate_from_parameter_metadata_and_recover_from_orphans() {
        // Favorite and Comment must reject an empty namespace root as an unknown parameter.
        let mut doc = Document::new("meta_and_orphan");
        let servo = doc.create_parameter_group("servo", None, true).unwrap();
        assert!(doc.set_favorite("servo", true).is_err());
        assert!(doc.set_param_comment("servo", "not a parameter").is_err());
        doc.delete_user_parameter_group(servo.id).unwrap();
        doc.add_user_param("servo", "5 mm", None, None).unwrap();
        assert!(!doc.favorites.contains("servo"));
        assert_eq!(doc.param_comment("servo"), "");

        // Orphaned qualified parameter after load repair leaves unrelated namespaces editable and
        // rebinds automatically when its missing namespace is recreated.
        let mut repaired_base = Document::new("orphans");
        let s_ns = repaired_base.create_parameter_group("servo", None, true).unwrap();
        let pcb_ns = repaired_base.create_parameter_group("pcb", None, true).unwrap();
        let plain = repaired_base.create_parameter_group("Plain", None, false).unwrap();
        repaired_base.add_user_param("servo.width", "20 mm", None, None).unwrap();
        repaired_base.add_user_param("pcb.gap", "2 mm", None, None).unwrap();
        let mut raw = serde_json::to_value(&repaired_base).unwrap();
        raw["user_parameter_groups"]["groups"].as_array_mut().unwrap().retain(|g| g["id"] != s_ns.id);
        let mut opened = Document::from_json(&raw.to_string()).unwrap();
        assert_eq!(opened.user_parameter_groups.membership("servo.width"), None);

        // Editing an unrelated valid namespace succeeds despite orphaned `servo.width`.
        opened.rename_user_parameter_group(pcb_ns.id, "board").unwrap();
        assert!(opened.param("board.gap").is_some());
        // Still rejects assigning the orphan to a plain folder or creating newly invalid paths.
        assert!(opened.assign_user_parameter_group("servo.width", Some(plain.id)).is_err());
        assert!(opened.add_user_param("missing.x", "1 mm", None, None).is_err());

        // Recreating namespace `servo` rebinds `servo.width` so subsequent renames rewrite it.
        let restored = opened.create_parameter_group("servo", None, true).unwrap();
        assert_eq!(opened.user_parameter_groups.membership("servo.width"), Some(restored.id));
        opened.rename_user_parameter_group(restored.id, "motor").unwrap();
        assert!(opened.param("motor.width").is_some());
        assert_eq!(opened.user_parameter_groups.membership("motor.width"), Some(restored.id));
    }

    #[test]
    fn namespace_rename_rewrites_built_motion_text_and_preflights_length_limits() {
        // 1. Motion study overrides for text targets rewrite built expressions and keep literals.
        let mut doc = Document::new("motion_text");
        let servo = doc.create_parameter_group("servo", None, true).unwrap();
        doc.add_user_param("servo.hole", "4 mm", None, None).unwrap();
        doc.add_user_param("servo.label", "A1", Some("text"), None).unwrap();
        doc.add_user_param("tag", "literal", Some("text"), None).unwrap();
        let study_id = doc.allocate_id().unwrap();
        doc.assembly.studies.push(crate::motion::MotionStudy {
            id: study_id,
            name: "Study".into(),
            steps: 10,
            keys: Vec::new(),
            configs: Vec::new(),
            params: vec![
                crate::motion::StudyParamKey { step: 0, name: "tag".into(), value: "'Part ' + servo.label + '-' + number(servo.hole, 0)".into() },
                crate::motion::StudyParamKey { step: 5, name: "servo.label".into(), value: "servo.label".into() },
            ],
        });
        doc.rename_user_parameter_group(servo.id, "motor").unwrap();
        assert_eq!(doc.assembly.studies[0].params[0].value, "'Part ' + motor.label + '-' + number(motor.hole, 0)");
        assert_eq!(doc.assembly.studies[0].params[1].name, "motor.label");
        assert_eq!(doc.assembly.studies[0].params[1].value, "servo.label", "literal text override must stay unchanged");

        // 2. Oversized rewrites fail atomically without mutating the document across numeric
        //    expressions, text expressions, config rules, motion overrides, BOM quantity, and
        //    part_number_expression.
        let base_doc = || {
            let mut d = Document::new("limits");
            let a = d.create_parameter_group("a", None, true).unwrap();
            d.add_user_param("a.width", "10 mm", None, None).unwrap();
            (d, a.id)
        };
        let exact_4096_num = format!("a.width{} + 1", " ".repeat(4096 - "a.width".len() - " + 1".len()));
        assert_eq!(exact_4096_num.len(), 4096);
        let exact_4096_text = format!("'{}' + number(a.width, 0)", "x".repeat(4096 - "'' + number(a.width, 0)".len()));
        assert_eq!(exact_4096_text.len(), 4096);

        // Numeric parameter expression overflow
        let (mut d, a) = base_doc();
        d.add_user_param("derived", &exact_4096_num, None, None).unwrap();
        let before = d.clone();
        assert!(d.rename_user_parameter_group(a, "aa").is_err());
        assert_eq!(d, before);

        // Text parameter expression overflow
        let (mut d, a) = base_doc();
        d.add_user_param("caption", &exact_4096_text, Some("text"), None).unwrap();
        let before = d.clone();
        assert!(d.rename_user_parameter_group(a, "aa").is_err());
        assert_eq!(d, before);

        // Config rule expression overflow
        let (mut d, a) = base_doc();
        d.configs.rules.push(
            serde_json::from_value(serde_json::json!({
                "id": "r1",
                "name": "Rule",
                "condition": {"type": "always"},
                "effect": {"type": "drive_parameter", "parameter": "a.width", "expression": exact_4096_num}
            }))
            .unwrap(),
        );
        let before = d.clone();
        assert!(d.rename_user_parameter_group(a, "aa").is_err());
        assert_eq!(d, before);

        // Motion study override overflow
        let (mut d, a) = base_doc();
        let study_id = d.allocate_id().unwrap();
        d.assembly.studies.push(crate::motion::MotionStudy {
            id: study_id,
            name: "Study".into(),
            steps: 5,
            keys: Vec::new(),
            configs: Vec::new(),
            params: vec![crate::motion::StudyParamKey { step: 0, name: "a.width".into(), value: exact_4096_num.clone() }],
        });
        let before = d.clone();
        assert!(d.rename_user_parameter_group(a, "aa").is_err());
        assert_eq!(d, before);

        // BOM_QUANTITY overflow
        let (mut d, a) = base_doc();
        let cid = d.add_component(Some("Sub"), 0).unwrap();
        d.components
            .iter_mut()
            .find(|c| c.id == cid)
            .unwrap()
            .metadata
            .set(crate::metadata::Owner::Component, crate::metadata::BOM_QUANTITY, exact_4096_num.clone().into())
            .unwrap();
        let before = d.clone();
        assert!(d.rename_user_parameter_group(a, "aa").is_err());
        assert_eq!(d, before);

        // PART_NUMBER_EXPRESSION overflow (and shorter rewrite still succeeds)
        let (mut d, a) = base_doc();
        d.metadata.set(crate::metadata::Owner::Design, crate::metadata::PART_NUMBER_EXPRESSION, exact_4096_text.into()).unwrap();
        let before = d.clone();
        assert!(d.rename_user_parameter_group(a, "aa").is_err());
        assert_eq!(d, before);
        // Same-length rename fits in 4,096 bytes and updates metadata cleanly.
        d.rename_user_parameter_group(a, "b").unwrap();
        assert!(d.metadata.text(crate::metadata::PART_NUMBER_EXPRESSION).unwrap().contains("b.width"));
    }
}
