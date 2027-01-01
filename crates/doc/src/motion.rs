//! Assembly extras: contact sets (occurrences that stop each other when joints are driven),
//! motion studies (joint values keyed along a timeline) and exploded views (occurrence moves
//! shown without changing the design).

use cad_values::Vec3;
use serde::{Deserialize, Serialize};

/// The motion retained by an associative trace. Joint bounds keep their expressions, in
/// command units (degrees or millimetres); studies are referenced by their stable identity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TraceMotion {
    Joint { joint: u64, index: usize, from: serde_json::Value, to: serde_json::Value },
    Study { study: u64 },
}

/// A generated root sketch curve and the inputs needed to regenerate it. The seed values
/// select the original assembly branch: playing or dragging the mechanism does not redefine
/// its trace. Older saved curves have no entry here and remain ordinary fixed sketch curves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotionTrace {
    pub sketch: u64,
    pub wire: String,
    pub occurrence: Vec<u64>,
    pub point: crate::joints::JointOrigin,
    pub motion: TraceMotion,
    pub samples: Option<usize>,
    pub seeds: Vec<(u64, Vec<f64>)>,
}

/// Occurrences whose bodies may touch but not pass through each other while joints move.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContactSet {
    pub id: u64,
    pub name: String,
    pub occurrences: Vec<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suppressed: bool,
}

/// Two parts that touch or overlap by design, and why (#32248): a wire soldered to its pad, a
/// plug seated in its socket. Interference and clearance checks list such a pair as intended,
/// apart from the clashes to fix.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntendedContact {
    pub a: ContactSide,
    pub b: ContactSide,
    /// Why the two are meant to meet, as the user wrote it.
    pub reason: String,
}

/// One side of an [`IntendedContact`]: a body by its name in the design, or an occurrence by
/// id, which means every body under it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactSide {
    Body(String),
    Occurrence(u64),
    /// A body side whose body is gone, by the name it had: another body was later renamed to
    /// that name, so the side keeps the name to be listed and removed by, and matches no body.
    GoneBody(String),
}

impl IntendedContact {
    /// Whether this is the pair `a`, `b`, in either order.
    pub fn is_pair(&self, a: &ContactSide, b: &ContactSide) -> bool {
        (&self.a == a && &self.b == b) || (&self.a == b && &self.b == a)
    }
}

/// Easing shape across a segment `points[i]..=points[i + 1]` in a [`StudyKey`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudyEasing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Step,
}

impl StudyEasing {
    pub fn is_linear(self) -> bool {
        self == StudyEasing::Linear
    }

    pub fn apply(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            StudyEasing::Linear => t,
            StudyEasing::EaseIn => t * t,
            StudyEasing::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            StudyEasing::EaseInOut => t * t * (3.0 - 2.0 * t),
            StudyEasing::Step => {
                if t >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}

/// One joint value along a motion study: `(step, value)` points, values in internal units
/// (radians, mm), interpolated per segment by `easings` / `curves` and held outside endpoints.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyKey {
    pub joint: u64,
    #[serde(default)]
    pub index: usize,
    pub points: Vec<(f64, f64)>,
    /// Expressions each point's value follows (over the design's parameters), parallel to `points`
    /// (`None` for a plain number, omitted when no point follows an expression).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exprs: Vec<Option<String>>,
    /// Per-segment easing (`linear`, `ease_in`, `ease_out`, `ease_in_out`, `step`), parallel to
    /// `points.windows(2)` and omitted when every segment is `linear`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub easings: Vec<StudyEasing>,
    /// Continuous per-segment formula expressions evaluated with local `step` and normalized `t`
    /// (`0..=1`), parallel to `points.windows(2)` and omitted when no segment uses a formula.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<Option<String>>,
}

impl StudyKey {
    pub fn expr(&self, i: usize) -> Option<&str> {
        self.exprs.get(i).and_then(Option::as_deref)
    }

    pub fn has_exprs(&self) -> bool {
        self.exprs.iter().any(Option::is_some)
    }

    pub fn normalize_exprs(&mut self) {
        self.exprs.truncate(self.points.len());
        while self.exprs.last().is_some_and(Option::is_none) {
            self.exprs.pop();
        }
        self.normalize_segments();
    }

    pub fn easing(&self, seg: usize) -> StudyEasing {
        self.easings.get(seg).copied().unwrap_or_default()
    }

    pub fn curve(&self, seg: usize) -> Option<&str> {
        self.curves.get(seg).and_then(Option::as_deref)
    }

    pub fn has_curves(&self) -> bool {
        self.curves.iter().any(Option::is_some)
    }

    pub fn has_non_linear_easings(&self) -> bool {
        self.easings.iter().any(|e| !e.is_linear())
    }

    pub fn normalize_segments(&mut self) {
        let segs = self.points.len().saturating_sub(1);
        self.easings.truncate(segs);
        while self.easings.last().is_some_and(|e| e.is_linear()) {
            self.easings.pop();
        }
        self.curves.truncate(segs);
        while self.curves.last().is_some_and(Option::is_none) {
            self.curves.pop();
        }
    }

    pub fn value_at(&self, step: f64) -> Option<f64> {
        let first = self.points.first()?;
        let last = self.points.last()?;
        if step <= first.0 {
            return Some(first.1);
        }
        if step >= last.0 {
            return Some(last.1);
        }
        self.points.windows(2).enumerate().find_map(|(i, w)| {
            let (a, b) = (w.first()?, w.get(1)?);
            (step >= a.0 && step <= b.0).then(|| {
                if b.0 - a.0 < 1e-12 {
                    b.1
                } else {
                    let u = (step - a.0) / (b.0 - a.0);
                    a.1 + (b.1 - a.1) * self.easing(i).apply(u)
                }
            })
        })
    }

    /// Evaluate the key's value at `step`, evaluating continuous `curves` formulas with local `step`
    /// and normalized `t` (`0..=1`) against `params`.
    pub fn value_at_with(
        &self,
        step: f64,
        params: &crate::joints::Params,
        kind: crate::expr::Kind,
        study_name: &str,
        joint_name: &str,
    ) -> crate::Result<Option<f64>> {
        if !self.has_curves() {
            return Ok(self.value_at(step));
        }
        let Some(first) = self.points.first() else {
            return Ok(None);
        };
        let Some(last) = self.points.last() else {
            return Ok(None);
        };
        if step < first.0 || self.points.len() < 2 {
            return Ok(Some(first.1));
        }
        if step > last.0 {
            return Ok(Some(last.1));
        }
        let total_segs = self.points.len() - 1;
        let seg = self
            .points
            .windows(2)
            .enumerate()
            .find(|(i, w)| {
                let (Some(a), Some(b)) = (w.first(), w.get(1)) else { return false };
                step >= a.0 && (step < b.0 || (*i + 1 == total_segs && step <= b.0))
            })
            .map(|(i, _)| i)
            .unwrap_or(total_segs - 1);
        let Some((a, b)) = self.points.get(seg).zip(self.points.get(seg + 1)) else {
            return Ok(Some(last.1));
        };
        let t = if b.0 - a.0 < 1e-12 { 1.0 } else { ((step - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) };
        if let Some(expr) = self.curve(seg) {
            return Ok(Some(eval_curve(params, study_name, joint_name, kind, step, t, expr)?));
        }
        Ok(Some(if b.0 - a.0 < 1e-12 { b.1 } else { a.1 + (b.1 - a.1) * self.easing(seg).apply(t) }))
    }
}

fn eval_curve(
    params: &crate::joints::Params,
    study_name: &str,
    joint_name: &str,
    kind: crate::expr::Kind,
    step: f64,
    t: f64,
    e: &str,
) -> crate::Result<f64> {
    let vars = [("step", crate::expr::Value::num(step)), ("t", crate::expr::Value::num(t))];
    let v = params
        .eval_with_vars(e, kind, &vars)
        .map_err(|err| crate::DocError::Invalid(format!("motion study {study_name}: joint {joint_name} step {step} `{e}`: {err}")))?;
    if v.is_finite() && v.abs() < crate::joints::MAX_EXPR_VALUE {
        Ok(v)
    } else {
        Err(crate::DocError::Invalid(format!("motion study {study_name}: joint {joint_name} step {step} `{e}` gives {v}")))
    }
}

/// Validates all segment `curves` formulas of `study` against `params` (testing segment midpoints).
pub fn study_curve_errors(params: &crate::joints::Params, doc: &crate::Document, study: &MotionStudy) -> Vec<String> {
    let mut errors = Vec::new();
    for key in &study.keys {
        if !key.has_curves() {
            continue;
        }
        let Some(joint) = doc.assembly.joints.iter().find(|j| j.id == key.joint).filter(|j| key.index < j.kind.dofs().len()) else {
            continue;
        };
        let kind = if joint.kind.is_angle(key.index) { crate::expr::Kind::Angle } else { crate::expr::Kind::Length };
        for (i, w) in key.points.windows(2).enumerate() {
            let Some(expr) = key.curve(i) else { continue };
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
            let mid = 0.5 * (a.0 + b.0);
            if let Err(err) = eval_curve(params, &study.name, &joint.name, kind, mid, 0.5, expr) {
                errors.push(err.to_string());
            }
        }
    }
    errors
}

/// Validates every segment curve formula of `study` against the configuration and parameter state
/// active at that segment's midpoint rather than only against the baseline document.
pub fn study_curve_errors_keyed(doc: &crate::Document, study: &MotionStudy) -> Vec<String> {
    if !study.has_model_keys() {
        let params = crate::joints::Params::new(doc);
        return study_curve_errors(&params, doc, study);
    }
    let mut errors = Vec::new();
    let mut cache: std::collections::BTreeMap<(Option<String>, Vec<(String, String)>), std::result::Result<crate::Document, String>> =
        std::collections::BTreeMap::new();
    let mut reported_states = std::collections::BTreeSet::new();
    for key in &study.keys {
        if !key.has_curves() {
            continue;
        }
        for (i, w) in key.points.windows(2).enumerate() {
            let Some(expr) = key.curve(i) else { continue };
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
            let mid = 0.5 * (a.0 + b.0);
            let state_key = (study.active_config_at(mid).map(str::to_string), study.active_params_at(mid));
            let state = cache.entry(state_key.clone()).or_insert_with(|| {
                let mut trial = doc.clone();
                if let Some(cfg) = &state_key.0 {
                    trial.apply_configuration(crate::config::RowKey::Name(cfg)).map_err(|e| e.to_string())?;
                }
                if !state_key.1.is_empty() {
                    trial.change_params_atomic(&state_key.1).map_err(|e| e.to_string())?;
                }
                Ok(trial)
            });
            let trial = match state {
                Ok(trial) => trial,
                Err(err) => {
                    if reported_states.insert(state_key) {
                        errors.push(format!("motion study {}: step {mid}: {err}", study.name));
                    }
                    continue;
                }
            };
            let Some(joint) = trial.assembly.joints.iter().find(|j| j.id == key.joint).filter(|j| key.index < j.kind.dofs().len()) else {
                continue;
            };
            let kind = if joint.kind.is_angle(key.index) { crate::expr::Kind::Angle } else { crate::expr::Kind::Length };
            let params = crate::joints::Params::new(trial);
            if let Err(err) = eval_curve(&params, &study.name, &joint.name, kind, mid, 0.5, expr) {
                errors.push(err.to_string());
            }
        }
    }
    errors
}

fn eval_point(params: &crate::joints::Params, study_name: &str, joint_name: &str, kind: crate::expr::Kind, step: f64, e: &str) -> crate::Result<f64> {
    let v = params
        .eval(e, kind)
        .map_err(|err| crate::DocError::Invalid(format!("motion study {study_name}: joint {joint_name} step {step} `{e}`: {err}")))?;
    if v.is_finite() && v.abs() < crate::joints::MAX_EXPR_VALUE {
        Ok(v)
    } else {
        Err(crate::DocError::Invalid(format!("motion study {study_name}: joint {joint_name} step {step} `{e}` gives {v}")))
    }
}

/// Evaluates `key`'s expressions against `params`, failing on the first invalid expression.
pub fn expressed_key_points(
    params: &crate::joints::Params,
    study_name: &str,
    key: &StudyKey,
    joint: Option<&crate::joints::Joint>,
) -> crate::Result<Vec<(f64, f64)>> {
    let Some(j) = joint.filter(|j| key.has_exprs() && key.index < j.kind.dofs().len()) else {
        return Ok(key.points.clone());
    };
    let kind = if j.kind.is_angle(key.index) { crate::expr::Kind::Angle } else { crate::expr::Kind::Length };
    key.points
        .iter()
        .enumerate()
        .map(|(i, &(step, val))| match key.expr(i) {
            Some(e) => Ok((step, eval_point(params, study_name, &j.name, kind, step, e)?)),
            None => Ok((step, val)),
        })
        .collect()
}

/// Evaluates `key`'s expressions against `params`, keeping the stored fallback value and recording
/// an error message for each expression that fails.
pub fn expressed_key_points_lenient(
    params: &crate::joints::Params,
    study_name: &str,
    key: &StudyKey,
    joint: Option<&crate::joints::Joint>,
) -> (Vec<(f64, f64)>, Vec<String>) {
    let Some(j) = joint.filter(|j| key.has_exprs() && key.index < j.kind.dofs().len()) else {
        return (key.points.clone(), Vec::new());
    };
    let kind = if j.kind.is_angle(key.index) { crate::expr::Kind::Angle } else { crate::expr::Kind::Length };
    let mut errors = Vec::new();
    let points = key
        .points
        .iter()
        .enumerate()
        .map(|(i, &(step, val))| match key.expr(i) {
            Some(e) => match eval_point(params, study_name, &j.name, kind, step, e) {
                Ok(v) => (step, v),
                Err(err) => {
                    errors.push(err.to_string());
                    (step, val)
                }
            },
            None => (step, val),
        })
        .collect();
    (points, errors)
}

/// Returns a copy of `study` with every key's point values evaluated against `params`.
pub fn expressed_study(params: &crate::joints::Params, doc: &crate::Document, study: &MotionStudy) -> crate::Result<MotionStudy> {
    let mut out = study.clone();
    for key in &mut out.keys {
        let joint = doc.assembly.joints.iter().find(|j| j.id == key.joint);
        key.points = expressed_key_points(params, &study.name, key, joint)?;
    }
    Ok(out)
}

/// A configuration switch keyed on a motion study timeline step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudyConfigKey {
    pub step: u32,
    pub config: String,
}

/// A parameter override keyed on a motion study timeline step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudyParamKey {
    pub step: u32,
    pub name: String,
    pub value: String,
}

/// A motion study: a timeline of `steps` steps along which joints follow their keys.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotionStudy {
    /// Omitted for existing studies and studies with no keyed appearance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<crate::motion_finish::Timeline>,
    pub id: u64,
    pub name: String,
    pub steps: u32,
    pub keys: Vec<StudyKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configs: Vec<StudyConfigKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<StudyParamKey>,
}

impl MotionStudy {
    /// Camera, joints and finish inputs share one clock. Retiming the output
    /// leaves the original key times in seconds intact.
    pub fn output_step(&self, frame: usize, samples: usize, fps: Option<f64>) -> f64 {
        let last = f64::from(self.steps);
        if let Some(t) = &self.finish {
            return (frame as f64 * t.fps / fps.unwrap_or(t.fps)).clamp(0., last);
        }
        last * frame as f64 / samples.saturating_sub(1).max(1) as f64
    }

    /// Whether this study keys configuration switches or parameter overrides alongside/instead of joints.
    pub fn has_model_keys(&self) -> bool {
        !self.configs.is_empty() || !self.params.is_empty()
    }

    /// The last configuration key active at `step` (`<= step`), if any.
    pub fn active_config_at(&self, step: f64) -> Option<&str> {
        self.configs.iter().rfind(|k| f64::from(k.step) <= step + 1e-9).map(|k| k.config.as_str())
    }

    /// All parameter overrides active at `step` (`<= step`), last value winning per parameter name.
    pub fn active_params_at(&self, step: f64) -> Vec<(String, String)> {
        let mut active = std::collections::BTreeMap::new();
        for k in &self.params {
            if f64::from(k.step) <= step + 1e-9 {
                active.insert(k.name.as_str(), k.value.as_str());
            }
        }
        active.into_iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }
}

/// An exploded view: occurrences moved apart (shown only; the design keeps its placements).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExplodedView {
    pub id: u64,
    pub name: String,
    /// (occurrence, world translation)
    pub moves: Vec<(u64, Vec3)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finish_clock_is_random_access_and_round_trips() {
        use crate::ids::ObjectId;
        use crate::motion_finish::{Curve, Input, Key, Missing, Owner, Sequence, Timeline, Track, Value};
        let old = serde_json::json!({"id":1, "name":"LED", "steps":47, "keys":[]});
        let mut study: MotionStudy = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&study).unwrap(), old);
        let lamp = Owner { feature: 2, body: "Lamp".into(), decal: None };
        let mut track = Track {
            owners: vec![lamp.clone()],
            input: Input::Strength,
            keys: vec![
                Key { step: 0, value: Value::Number(0.), curve: Curve::Linear },
                Key { step: 24, value: Value::Number(4.), curve: Curve::Linear },
            ],
            sequence: None,
        };
        let mut seq = Sequence { start: 0, fps: 12., repeat: false, missing: Missing::Error, images: (1..=24).map(ObjectId::numbered).collect() };
        let display =
            Track { owners: vec![Owner { decal: Some(seq.images[0]), ..lamp }], input: Input::Image, keys: vec![], sequence: Some(seq.clone()) };
        let timeline = Timeline { fps: 24., tracks: vec![track.clone(), display] };
        timeline.check(47).unwrap();
        study.finish = Some(timeline);
        let data = serde_json::to_value(&study).unwrap();
        assert_eq!(serde_json::from_value::<MotionStudy>(data).unwrap(), study);
        for k in [24, 0, 12].into_iter().chain((0..48).rev()) {
            let at = study.output_step(k, 48, Some(24.));
            assert_eq!(seq.index(at, 24.), Some(k / 2));
            let Some(Value::Number(strength)) = track.sample(at) else { panic!("expected strength") };
            assert!((strength - k.min(24) as f64 / 6.).abs() < 1e-12);
        }
        let at = study.output_step(15, 60, Some(30.));
        assert_eq!(track.sample(at), Some(Value::Number(2.)));
        assert_eq!(seq.index(at, 24.), Some(6));
        seq.start = 2;
        assert_eq!(seq.index(1., 24.), None);
        assert_eq!(seq.index(50., 24.), Some(23));
        seq.repeat = true;
        assert_eq!(seq.index(50., 24.), Some(0));
        track.keys[0].curve = Curve::Hold;
        assert_eq!(track.sample(23.9), Some(Value::Number(0.)));
        assert_eq!(track.sample(24.), Some(Value::Number(4.)));
        track.keys[0].curve = Curve::Ease;
        assert_eq!(track.sample(6.), Some(Value::Number(0.625)));
        track.input = Input::EmissionColor;
        track.keys[0].value = Value::Color([0; 3]);
        track.keys[1].value = Value::Color([255; 3]);
        assert_eq!(track.sample(12.), Some(Value::Color([188; 3])));
    }

    #[test]
    fn finish_keys_reject_wrong_types_domains_and_duplicate_bindings() {
        use crate::motion_finish::{Timeline, Value};
        let mut data = serde_json::json!({"fps":24,"tracks":[{"owners":[{"feature":9,"body":"Lamp"}],"input":"roughness",
            "keys":[{"step":0,"curve":"linear","value":0.4}]}]});
        let mut t: Timeline = serde_json::from_value(data.clone()).unwrap();
        t.check(47).unwrap();
        data["tracks"][0]["shader"] = serde_json::json!("untrusted");
        assert!(serde_json::from_value::<Timeline>(data).is_err());
        t.tracks.push(t.tracks[0].clone());
        assert!(t.check(47).is_err());
        t.tracks.pop();
        let k = t.tracks[0].keys[0];
        t.tracks[0].keys.push(k);
        assert!(t.check(47).is_err());
        t.tracks[0].keys.pop();
        for bad in [Value::Number(1.1), Value::Number(f64::NAN), Value::Color([0; 3])] {
            t.tracks[0].keys[0].value = bad;
            assert!(t.check(47).is_err());
        }
    }

    #[test]
    fn keys_interpolate_and_hold() {
        let k = StudyKey {
            joint: 1,
            index: 0,
            points: vec![(0.0, 0.0), (10.0, 1.0), (20.0, -1.0)],
            exprs: Vec::new(),
            easings: Vec::new(),
            curves: Vec::new(),
        };
        assert_eq!(k.value_at(-5.0), Some(0.0));
        assert_eq!(k.value_at(5.0), Some(0.5));
        assert_eq!(k.value_at(15.0), Some(0.0));
        assert_eq!(k.value_at(99.0), Some(-1.0));
        assert_eq!(StudyKey { joint: 1, index: 0, points: vec![], exprs: Vec::new(), easings: Vec::new(), curves: Vec::new() }.value_at(1.0), None);
    }

    #[test]
    fn study_key_exprs_round_trip_and_normalize() {
        let mut plain = StudyKey {
            joint: 1,
            index: 0,
            points: vec![(0.0, 0.0), (10.0, 5.0)],
            exprs: vec![None, None, Some("extra".into())],
            easings: vec![StudyEasing::Linear, StudyEasing::EaseIn],
            curves: vec![None, Some("extra".into())],
        };
        plain.normalize_exprs();
        assert!(!plain.has_exprs());
        assert!(plain.exprs.is_empty());
        assert!(plain.easings.is_empty());
        assert!(plain.curves.is_empty());
        let saved_plain = serde_json::to_value(&plain).unwrap_or_default();
        assert!(saved_plain.get("exprs").is_none(), "{saved_plain}");
        assert!(saved_plain.get("easings").is_none(), "{saved_plain}");
        assert!(saved_plain.get("curves").is_none(), "{saved_plain}");

        let legacy = serde_json::json!({"joint": 1, "index": 0, "points": [[0.0, 0.0], [10.0, 5.0]]});
        let back_legacy: StudyKey = serde_json::from_value(legacy).unwrap();
        assert_eq!(back_legacy, plain);

        let mut expr_key = StudyKey {
            joint: 1,
            index: 0,
            points: vec![(0.0, 0.0), (10.0, 5.0), (20.0, 10.0)],
            exprs: vec![None, Some("stroke".into()), None],
            easings: vec![StudyEasing::EaseInOut, StudyEasing::Linear],
            curves: vec![None, Some("stroke * t".into())],
        };
        expr_key.normalize_exprs();
        assert_eq!(expr_key.exprs, vec![None, Some("stroke".into())]);
        assert_eq!(expr_key.easings, vec![StudyEasing::EaseInOut]);
        assert_eq!(expr_key.curves, vec![None, Some("stroke * t".into())]);
        assert!(expr_key.has_exprs());
        assert!(expr_key.has_curves());
        assert_eq!(expr_key.expr(0), None);
        assert_eq!(expr_key.expr(1), Some("stroke"));
        assert_eq!(expr_key.expr(2), None);
        let saved_expr = serde_json::to_value(&expr_key).unwrap_or_default();
        assert_eq!(saved_expr["exprs"], serde_json::json!([null, "stroke"]));
        assert_eq!(saved_expr["easings"], serde_json::json!(["ease_in_out"]));
        assert_eq!(saved_expr["curves"], serde_json::json!([null, "stroke * t"]));
        let back_expr: StudyKey = serde_json::from_value(saved_expr).unwrap();
        assert_eq!(back_expr, expr_key);
    }

    #[test]
    fn easings_and_step_t_curves_evaluate_segments_and_protect_local_vars() {
        let k = StudyKey {
            joint: 1,
            index: 0,
            points: vec![(0.0, 0.0), (10.0, 100.0), (20.0, 0.0)],
            exprs: Vec::new(),
            easings: vec![StudyEasing::EaseIn, StudyEasing::Step],
            curves: Vec::new(),
        };
        assert!((k.value_at(5.0).unwrap() - 25.0).abs() < 1e-9);
        assert_eq!(k.value_at(10.0), Some(100.0));
        assert_eq!(k.value_at(15.0), Some(100.0));
        assert_eq!(k.value_at(20.0), Some(0.0));

        let mut doc = crate::Document::new("test");
        doc.set_param("stroke", "40", Some("mm"), None).unwrap();
        doc.set_param("t", "999", Some("mm"), None).unwrap();
        let params = crate::joints::Params::new(&doc);
        let curve_key = StudyKey {
            joint: 1,
            index: 0,
            points: vec![(0.0, 0.0), (10.0, 40.0)],
            exprs: Vec::new(),
            easings: Vec::new(),
            curves: vec![Some("stroke * t^2 + step".into())],
        };
        // Local `t` (0.5) shadows document parameter `t` (999).
        let mid = curve_key.value_at_with(5.0, &params, crate::expr::Kind::Length, "S", "J").unwrap().unwrap();
        assert!((mid - (40.0 * 0.25 + 5.0)).abs() < 1e-9, "{mid}");
        let end = curve_key.value_at_with(10.0, &params, crate::expr::Kind::Length, "S", "J").unwrap().unwrap();
        assert!((end - (40.0 * 1.0 + 10.0)).abs() < 1e-9, "{end}");

        // Adding the study referencing `stroke` and local `t`: `used_params` includes `stroke` (via curve_exprs)
        // and parameter renaming skips local `t` on curves, while blocking renames to `t`/`step` when referenced.
        doc.assembly.studies.push(MotionStudy {
            finish: None,
            id: 1,
            name: "S".into(),
            steps: 10,
            keys: vec![curve_key],
            configs: Vec::new(),
            params: Vec::new(),
        });
        assert!(doc.rename_param("t", "thick").is_ok());
        assert_eq!(doc.assembly.studies[0].keys[0].curve(0), Some("stroke * t^2 + step"));
        assert!(doc.rename_param("stroke", "travel").is_ok());
        assert_eq!(doc.assembly.studies[0].keys[0].curve(0), Some("travel * t^2 + step"));
        assert!(doc.rename_param("travel", "t").is_err(), "cannot shadow local `t` in study curve");
        assert!(doc.rename_param("travel", "step").is_err(), "cannot shadow local `step` in study curve");
        doc.set_param("unused", "1", Some("mm"), None).unwrap();
        assert!(doc.rename_param("unused", "t").is_ok());
        assert!(doc.rename_param("t", "step").is_ok());
        assert!(doc.remove_param("travel").is_err(), "study curve still references `travel`");
    }

    #[test]
    fn config_and_param_keys_round_trip_resolve_at_steps_and_follow_param_renames() {
        let legacy = serde_json::json!({"id": 1, "name": "S", "steps": 10, "keys": []});
        let back: MotionStudy = serde_json::from_value(legacy).unwrap();
        assert!(back.configs.is_empty());
        assert!(back.params.is_empty());
        let saved = serde_json::to_value(&back).unwrap();
        assert!(saved.get("configs").is_none());
        assert!(saved.get("params").is_none());

        let study = MotionStudy {
            finish: None,
            id: 2,
            name: "Modes".into(),
            steps: 20,
            keys: Vec::new(),
            configs: vec![StudyConfigKey { step: 0, config: "Closed".into() }, StudyConfigKey { step: 10, config: "Open".into() }],
            params: vec![
                StudyParamKey { step: 0, name: "gap".into(), value: "base * 1".into() },
                StudyParamKey { step: 5, name: "gap".into(), value: "base * 2".into() },
                StudyParamKey { step: 15, name: "angle".into(), value: "45 deg".into() },
            ],
        };
        assert_eq!(study.active_config_at(0.0), Some("Closed"));
        assert_eq!(study.active_config_at(9.5), Some("Closed"));
        assert_eq!(study.active_config_at(10.0), Some("Open"));
        assert_eq!(study.active_params_at(0.0), vec![("gap".into(), "base * 1".into())]);
        assert_eq!(study.active_params_at(10.0), vec![("gap".into(), "base * 2".into())]);
        assert_eq!(study.active_params_at(20.0), vec![("angle".into(), "45 deg".into()), ("gap".into(), "base * 2".into())]);

        let mut doc = crate::Document::new("test");
        doc.set_param("base", "10", Some("mm"), None).unwrap();
        doc.set_param("gap", "10", Some("mm"), None).unwrap();
        doc.set_param("angle", "10", Some("deg"), None).unwrap();
        doc.assembly.studies.push(study);
        assert!(!doc.param_users("base").is_empty());
        assert!(!doc.param_users("gap").is_empty());
        assert!(!doc.param_users("angle").is_empty());
        assert!(doc.remove_param("base").is_err(), "referenced in study.params value");
        assert!(doc.remove_param("gap").is_err(), "targeted in study.params");
        assert!(doc.rename_param("base", "root_span").is_ok());
        assert_eq!(doc.assembly.studies[0].params[0].value, "root_span * 1");
        assert!(doc.rename_param("gap", "clearance").is_ok());
        assert_eq!(doc.assembly.studies[0].params[0].name, "clearance");
    }
}
