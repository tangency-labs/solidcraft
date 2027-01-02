//! Sweep a parameter and check that the design holds together at every value: that each feature
//! still builds, that every joint still finds its origins and none turned over, and that no
//! sketch plane flipped or sketch solve folded. A template driven by its parameters (one
//! design, many sizes) can be checked across its whole range before it is trusted, and the
//! report says what moved where, so a lost face or a flipped joint is found before a part is.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec3;
use serde_json::{Value, json};

use super::CommandSpec;
use crate::params::{bad, num, str_};
use crate::schema::parameter_sweep::{
    FeatureFailed, FeatureWarned, JointFlipped, JointLost, JointSide, MAX_VALUES, MAX_VARIANT_FEATURES, MAX_VARIANT_PARAMETERS, MAX_VARIANTS,
    ParameterSweep, ParameterSweepParams, ParameterVariants, ParameterVariantsParams, SketchFailed, SketchFlipped, SweepChanges, SweepResult,
    SweepSummary, VariantExportParams, VariantMeshExports, VariantMeshFile, VariantMetrics, VariantResult, VariantValue,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<ParameterSweepParams> = TypedContract::new();
const VARIANTS_CONTRACT: TypedContract<ParameterVariantsParams> = TypedContract::new();
const VARIANTS_CMD: &str = "inspect.parameter_variants";

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("inspect.parameter_sweep", "Parameter Sweep", crate::checked!("inspect.parameter_sweep", sweep))
    .icon("params")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<ParameterSweep>)
    .params(
    "parameter: name; values: [number | expression] (at most 200) | from, to: numbers, steps? (default 10, at most 199: steps + 1 values) → \
     for each value, in a copy of the design (the design itself is not changed): {value, ms (the rebuild), ok, failed: [{feature, name, error}], warned: [{feature, name, warning}] \
     (features that build at the current value and fail or warn at this one), joints_lost: [{joint, name, origin?: a|b, why}], joints_flipped: [{joint, name, origin: a|b, degrees}] \
     (an origin's z turned more than 90° on its own part from where it is now), sketches_flipped: [{sketch, name, degrees}] (the sketch plane's normal turned more than 90°), \
     sketches_failed: [{sketch, name, failing, folded}] (a solve that fails, or keeps a triangle's turn or an offset's side only by flipping it)} \
     (or {value, ms, ok: false, error} where the parameter takes no such value); \
     summary: {values, ok, slowest_ms, failed, joints_lost, joints_flipped, sketches_flipped, sketches_failed} (how many values show each)",
    ),
    CommandSpec::new("inspect.parameter_variants", "Compare Parameter Variants", crate::checked!("inspect.parameter_variants", variants))
        .icon("params")
        .noundo()
        .contract(&VARIANTS_CONTRACT)
        .output(output_schema_for::<ParameterVariants>)
        .params("variants: [{name, set?: {parameter: number | expression}, suppress?: {feature name or id: bool}}] (1 to 12; `set`, `suppress` or both, up to 16 existing parameters and 16 existing features each; suppress: true switches the feature off, false on, after `set`); export?: {variant: name, paths: [one .stl, one .3mf, or both]}. Rebuild each variant's changes in a separate copy of the open design. Returns baseline and ordered results with volume, mass, body counts and rebuild regressions. Export uses the selected copy without rebuilding it again. No edits are kept."),
];

/// A frame's origin and z axis, in its occurrence's coordinates.
type Frame = (Vec3, Vec3);

/// What the design looks like at one value.
pub(super) struct Look {
    errors: BTreeMap<u64, (String, String)>,
    warnings: BTreeMap<u64, (String, String)>,
    /// Per joint: its name, its two origins (none: not found, with why).
    joints: BTreeMap<u64, (String, std::result::Result<Frame, String>, std::result::Result<Frame, String>)>,
    /// Joints the solve could not apply.
    unsolved: BTreeMap<u64, String>,
    /// Per sketch: its name, its plane's normal and whether its solve is sound (failing and
    /// folded constraints).
    sketches: BTreeMap<u64, (String, Vec3, Vec<String>, Vec<String>)>,
}

pub(super) fn look(s: &Session) -> Look {
    let st = s.model.state();
    let mut errors = BTreeMap::new();
    let mut warnings = BTreeMap::new();
    for r in &s.model.results {
        if let Some(e) = &r.error {
            errors.insert(r.id, (r.name.clone(), e.clone()));
        }
        if let Some(w) = &r.warning {
            warnings.insert(r.id, (r.name.clone(), w.clone()));
        }
    }
    // In its own part's frame: an origin that turns over on its part is a lost reference; a part
    // the joints place anew is only its consequence. The bodies are grouped by component once for
    // every origin, as the solver groups them.
    let origins = solidcraft_doc::joints::OriginResolver::new(&s.doc, &st);
    let frame = |o: &solidcraft_doc::joints::JointOrigin, joint: Option<&solidcraft_doc::joints::Joint>| -> std::result::Result<Frame, String> {
        let f = origins.resolve(o).map_err(|e| e.to_string())?;
        let f = joint.map_or(f, |j| j.offset_frame_a(f));
        Ok((Vec3::new(f[3][0], f[3][1], f[3][2]), Vec3::new(f[2][0], f[2][1], f[2][2])))
    };
    let joints =
        s.doc.assembly.joints.iter().filter(|j| !j.suppressed).map(|j| (j.id, (j.name.clone(), frame(&j.a, Some(j)), frame(&j.b, None)))).collect();
    let unsolved = if s.doc.assembly.joints.is_empty() {
        BTreeMap::new()
    } else {
        solidcraft_doc::joints::solve(&s.doc, &st).errors.into_iter().map(|(id, _, why)| (id, why)).collect()
    };
    let sketches = st
        .sketches
        .iter()
        .map(|k| {
            let failing = if k.report.status == solidcraft_sketch::SolveStatus::Failed { k.report.failing.clone() } else { Vec::new() };
            (k.feature, (k.name.clone(), k.plane.normal(), failing, k.report.folded.clone()))
        })
        .collect();
    Look { errors, warnings, joints, unsolved, sketches }
}

/// The angle between two directions, in degrees (none if either has no length).
fn degrees(a: Vec3, b: Vec3) -> Option<f64> {
    let (a, b) = (a.normalized()?, b.normalized()?);
    Some(a.dot(b).clamp(-1.0, 1.0).det_acos().to_degrees())
}

/// What changed from `base` (the design as it is) to `at` (at one value).
pub(super) fn compare(base: &Look, at: &Look) -> SweepChanges {
    let failed = at
        .errors
        .iter()
        .filter(|(id, _)| !base.errors.contains_key(id))
        .map(|(id, (name, e))| FeatureFailed { feature: *id, name: name.clone(), error: e.clone() })
        .collect();
    let warned = at
        .warnings
        .iter()
        .filter(|(id, (_, w))| base.warnings.get(id).is_none_or(|(_, b)| b != w) && !at.errors.contains_key(id))
        .map(|(id, (name, w))| FeatureWarned { feature: *id, name: name.clone(), warning: w.clone() })
        .collect();
    let mut joints_lost = Vec::new();
    let mut joints_flipped = Vec::new();
    for (id, (name, a, b)) in &at.joints {
        let Some((_, a0, b0)) = base.joints.get(id) else { continue };
        for (side, now, was) in [(JointSide::A, a, a0), (JointSide::B, b, b0)] {
            match (now, was) {
                (Err(why), Ok(_)) => joints_lost.push(JointLost { joint: *id, name: name.clone(), origin: Some(side), why: why.clone() }),
                (Ok(f), Ok(f0)) => {
                    if let Some(d) = degrees(f.1, f0.1).filter(|d| *d > 90.0) {
                        joints_flipped.push(JointFlipped { joint: *id, name: name.clone(), origin: side, degrees: (d * 10.0).round() / 10.0 });
                    }
                }
                _ => {}
            }
        }
        if let (Some(why), None) = (at.unsolved.get(id), base.unsolved.get(id))
            && a.is_ok()
            && b.is_ok()
        {
            joints_lost.push(JointLost { joint: *id, name: name.clone(), origin: None, why: why.clone() });
        }
    }
    let mut sketches_flipped = Vec::new();
    let mut sketches_failed = Vec::new();
    for (id, (name, n, failing, folded)) in &at.sketches {
        let Some((_, n0, failing0, folded0)) = base.sketches.get(id) else { continue };
        if let Some(d) = degrees(*n, *n0).filter(|d| *d > 90.0) {
            sketches_flipped.push(SketchFlipped { sketch: *id, name: name.clone(), degrees: (d * 10.0).round() / 10.0 });
        }
        if (!failing.is_empty() && failing0.is_empty()) || (!folded.is_empty() && folded0.is_empty()) {
            sketches_failed.push(SketchFailed { sketch: *id, name: name.clone(), failing: failing.clone(), folded: folded.clone() });
        }
    }
    SweepChanges { failed, warned, joints_lost, joints_flipped, sketches_flipped, sketches_failed }
}

fn has_regressions(c: &SweepChanges) -> bool {
    !c.failed.is_empty()
        || !c.joints_lost.is_empty()
        || !c.joints_flipped.is_empty()
        || !c.sketches_flipped.is_empty()
        || !c.sketches_failed.is_empty()
}

fn metrics(s: &mut Session) -> Result<VariantMetrics> {
    let m = s.execute("inspect.measure", &json!({}))?;
    let invalid = || bad(VARIANTS_CMD, "could not read the design's measurements");
    let total = &m["total"];
    let unmeasured_bodies = m["bodies"].as_array().ok_or_else(invalid)?.iter().filter(|b| b["error"].is_string()).count();
    Ok(VariantMetrics {
        bodies: m["body_count"].as_u64().ok_or_else(invalid)?,
        open_bodies_skipped: total["open_bodies_skipped"].as_u64().ok_or_else(invalid)?,
        unmeasured_bodies,
        volume_mm3: total["volume_mm3"].as_f64().ok_or_else(invalid)?,
        mass_g: total["mass_g"].as_f64().ok_or_else(invalid)?,
    })
}

/// The features a variant switches: those to switch off, then those to switch on.
#[derive(Default)]
struct Switched {
    off: Vec<u64>,
    on: Vec<u64>,
}

/// The features `suppress` names, each once (a name and an id may name the same one).
fn switched_features(s: &Session, suppress: Option<&BTreeMap<String, bool>>) -> Result<Switched> {
    let mut switched = Switched::default();
    let Some(suppress) = suppress else { return Ok(switched) };
    if suppress.is_empty() || suppress.len() > MAX_VARIANT_FEATURES {
        return Err(bad(VARIANTS_CMD, format!("`suppress` must contain 1…{MAX_VARIANT_FEATURES} features")));
    }
    for (name, off) in suppress {
        let id = s.doc.resolve_feature_name_in(name, s.active_component).map_err(|e| bad(VARIANTS_CMD, e.to_string()))?.id;
        if switched.off.contains(&id) || switched.on.contains(&id) {
            return Err(bad(VARIANTS_CMD, format!("`suppress` names feature {id} twice")));
        }
        if *off { switched.off.push(id) } else { switched.on.push(id) }
    }
    Ok(switched)
}

/// Makes a variant's changes in its copy. The parameters go first: a configuration rule may switch
/// a feature by them, and what the variant says about that feature has the last word. Features go
/// off before others come on, since one may stand in the way of another (`timeline.suppress`
/// refuses to bring back a sheet metal change that a later feature would drop).
fn apply_variant(trial: &mut Session, set: Option<&BTreeMap<String, VariantValue>>, switched: &Switched) -> Result<()> {
    if let Some(set) = set {
        trial.execute("parameters.change", &json!({"changes": set}))?;
    }
    // Behind the history marker nothing is built, so the variant couldn't say whether it works.
    if let Some(f) = trial.doc.features.iter().skip(trial.doc.marker.unwrap_or(usize::MAX)).find(|f| switched.on.contains(&f.id)) {
        return Err(bad(VARIANTS_CMD, format!("{} is behind the history marker, so it isn't built: move the marker past it first", f.name)));
    }
    for (features, suppressed) in [(&switched.off, true), (&switched.on, false)] {
        if !features.is_empty() {
            trial.execute("timeline.suppress", &json!({"features": features, "suppressed": suppressed}))?;
        }
    }
    Ok(())
}

fn validate_export(export: &VariantExportParams, labels: &BTreeSet<&str>) -> Result<()> {
    if !labels.contains(export.variant.trim()) {
        return Err(bad(VARIANTS_CMD, "`export.variant` must name a variant in this request"));
    }
    if !(1..=2).contains(&export.paths.len()) {
        return Err(bad(VARIANTS_CMD, "`export.paths` must contain one STL or 3MF path, or one of each"));
    }
    let mut formats = BTreeSet::new();
    for path in &export.paths {
        if path.len() >= 4096 || path.contains('\0') {
            return Err(bad(VARIANTS_CMD, "invalid mesh output path"));
        }
        let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        if !matches!(ext.as_str(), "stl" | "3mf") || !formats.insert(ext) {
            return Err(bad(VARIANTS_CMD, "`export.paths` must name at most one .stl and one .3mf file"));
        }
        solidcraft_io::vfs::check(path).map_err(|e| bad(VARIANTS_CMD, format!("{path}: {e}")))?;
    }
    Ok(())
}

fn export_variant(trial: &mut Session, result: &VariantResult, paths: &[String]) -> VariantMeshExports {
    if !result.ok || result.metrics.as_ref().is_none_or(|m| m.bodies == 0) || trial.model.results.iter().any(|feature| feature.error.is_some()) {
        return VariantMeshExports { files: Vec::new(), error: Some("the selected variant needs a successful rebuild and at least one body".into()) };
    }
    let files = paths
        .iter()
        .map(|path| match trial.execute("file.export", &json!({"path": path})) {
            Ok(reply) => match reply["bytes"].as_u64() {
                Some(bytes) => {
                    let warnings = reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
                    VariantMeshFile::Written { path: path.clone(), bytes, warnings }
                }
                None => VariantMeshFile::Failed { path: path.clone(), error: "export did not return a file size".into() },
            },
            Err(e) => VariantMeshFile::Failed { path: path.clone(), error: e.to_string() },
        })
        .collect();
    VariantMeshExports { files, error: None }
}

fn variants(s: &mut Session, p: &Value) -> Result<Value> {
    let input: ParameterVariantsParams = serde_json::from_value(p.clone()).map_err(|e| bad(VARIANTS_CMD, e.to_string()))?;
    if input.variants.is_empty() || input.variants.len() > MAX_VARIANTS {
        return Err(bad(VARIANTS_CMD, format!("`variants` must list 1…{MAX_VARIANTS} candidates")));
    }
    let mut labels = BTreeSet::new();
    let mut switches = Vec::with_capacity(input.variants.len());
    for variant in &input.variants {
        let label = variant.name.trim();
        if label.is_empty() || variant.name.len() > 80 || !labels.insert(label) {
            return Err(bad(VARIANTS_CMD, "each variant needs a distinct nonblank name (at most 80 bytes)"));
        }
        if variant.set.is_none() && variant.suppress.is_none() {
            return Err(bad(VARIANTS_CMD, "each variant needs `set` (parameters), `suppress` (features) or both"));
        }
        if variant.set.as_ref().is_some_and(|set| set.is_empty() || set.len() > MAX_VARIANT_PARAMETERS) {
            return Err(bad(VARIANTS_CMD, format!("`set` must contain 1…{MAX_VARIANT_PARAMETERS} parameters")));
        }
        for (name, value) in variant.set.iter().flatten() {
            if name != name.trim() || !super::parameters::known(s, name) {
                return Err(bad(VARIANTS_CMD, format!("no parameter `{name}` (parameters.list)")));
            }
            let usable = match value {
                VariantValue::Number(n) => n.is_finite(),
                VariantValue::Expression(e) => !e.trim().is_empty() && e.len() <= 1000,
            };
            if !usable {
                return Err(bad(VARIANTS_CMD, "each value must be a finite number or a nonblank expression of at most 1000 bytes"));
            }
        }
        switches.push(switched_features(s, variant.suppress.as_ref())?);
    }

    if let Some(export) = &input.export {
        validate_export(export, &labels)?;
    }
    let base = look(s);
    let baseline = metrics(&mut s.scratch())?;
    let mut results = Vec::with_capacity(input.variants.len());
    for (variant, switched) in input.variants.into_iter().zip(switches) {
        let mut trial = s.scratch();
        let start = web_time::Instant::now();
        let changed = apply_variant(&mut trial, variant.set.as_ref(), &switched);
        let ms = (start.elapsed().as_secs_f64() * 1e4).round() / 10.0;
        let mut result = VariantResult { name: variant.name, ms, ok: false, error: None, diagnostics: None, metrics: None, export: None };
        match changed {
            Ok(()) => {
                let diagnostics = compare(&base, &look(&trial));
                if !has_regressions(&diagnostics) {
                    match metrics(&mut trial) {
                        Ok(m) => {
                            result.ok = m.unmeasured_bodies == 0;
                            result.metrics = Some(m);
                        }
                        Err(e) => result.error = Some(e.to_string()),
                    }
                }
                result.diagnostics = Some(diagnostics);
            }
            Err(e) => result.error = Some(e.to_string()),
        }
        if let Some(export) = &input.export
            && result.name.trim() == export.variant.trim()
        {
            result.export = Some(export_variant(&mut trial, &result, &export.paths));
        }
        results.push(result);
    }
    serde_json::to_value(ParameterVariants { baseline, results }).map_err(|e| bad(VARIANTS_CMD, e.to_string()))
}

/// The values to sweep.
fn values(p: &Value, cmd: &str) -> Result<Vec<Value>> {
    match (p.get("values"), p.get("from"), p.get("to")) {
        (Some(Value::Array(list)), None, None) => {
            if list.is_empty() || list.len() > MAX_VALUES {
                return Err(bad(cmd, format!("`values` must list 1…{MAX_VALUES} values")));
            }
            list.iter()
                .map(|v| match v {
                    Value::Number(n) if n.as_f64().is_some_and(f64::is_finite) => Ok(v.clone()),
                    Value::String(x) if !x.trim().is_empty() && x.len() <= 1000 => Ok(v.clone()),
                    _ => Err(bad(cmd, "each value is a number or an expression")),
                })
                .collect()
        }
        (None, Some(_), Some(_)) => {
            let finite = |k: &str| num(p, k).filter(|x| x.is_finite() && x.abs() <= 1e9).ok_or_else(|| bad(cmd, format!("`{k}` must be a number")));
            let (from, to) = (finite("from")?, finite("to")?);
            let steps = match p.get("steps") {
                None | Some(Value::Null) => 10,
                Some(_) => num(p, "steps")
                    .filter(|k| k.fract() == 0.0 && *k >= 1.0 && *k < MAX_VALUES as f64)
                    .ok_or_else(|| bad(cmd, format!("`steps` must be a whole number 1…{}", MAX_VALUES - 1)))? as usize,
            };
            Ok((0..=steps).map(|i| json!(from + (to - from) * i as f64 / steps as f64)).collect())
        }
        _ => Err(bad(cmd, "give `values`, or `from` and `to`")),
    }
}

fn sweep(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.parameter_sweep";
    let name = str_(p, "parameter").ok_or_else(|| bad(cmd, "`parameter` is required (parameters.list)"))?.to_string();
    if !super::parameters::known(s, &name) {
        return Err(bad(cmd, format!("no parameter `{name}` (parameters.list)")));
    }
    let values = values(p, cmd)?;
    let base = look(s);
    let mut results = Vec::new();
    let mut summary =
        SweepSummary { values: 0, ok: 0, slowest_ms: 0.0, failed: 0, joints_lost: 0, joints_flipped: 0, sketches_flipped: 0, sketches_failed: 0 };
    for value in values {
        let mut x = s.scratch();
        let t0 = web_time::Instant::now();
        let changed = x.execute("parameters.change", &json!({"name": name, "expression": value}));
        let ms = (t0.elapsed().as_secs_f64() * 1e4).round() / 10.0;
        summary.slowest_ms = summary.slowest_ms.max(ms);
        let r = match changed {
            Ok(_) => {
                let c = compare(&base, &look(&x));
                summary.failed += usize::from(!c.failed.is_empty());
                summary.joints_lost += usize::from(!c.joints_lost.is_empty());
                summary.joints_flipped += usize::from(!c.joints_flipped.is_empty());
                summary.sketches_flipped += usize::from(!c.sketches_flipped.is_empty());
                summary.sketches_failed += usize::from(!c.sketches_failed.is_empty());
                let ok = !has_regressions(&c);
                SweepResult { value, ms, ok, error: None, changes: Some(c) }
            }
            Err(e) => SweepResult { value, ms, ok: false, error: Some(e.to_string()), changes: None },
        };
        summary.ok += usize::from(r.ok);
        results.push(r);
    }
    summary.values = results.len();
    serde_json::to_value(ParameterSweep { parameter: name, results, summary, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}
