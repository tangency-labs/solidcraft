//! Assembly extras: contact sets (occurrences that stop each other when joints are driven),
//! motion studies (joint values keyed along a timeline) and exploded views (occurrence moves
//! shown without changing the design).

use serde::{Deserialize, Serialize};
use solidcore_record::Vec3;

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

/// One joint value along a motion study: (step, value) points, values in internal units
/// (radians, mm), linear in between and held before the first and after the last.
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
        self.points.windows(2).find_map(|w| {
            let (a, b) = (w.first()?, w.get(1)?);
            (step >= a.0 && step <= b.0).then(|| if b.0 - a.0 < 1e-12 { b.1 } else { a.1 + (b.1 - a.1) * (step - a.0) / (b.0 - a.0) })
        })
    }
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

/// A motion study: a timeline of `steps` steps along which joints follow their keys.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotionStudy {
    pub id: u64,
    pub name: String,
    pub steps: u32,
    pub keys: Vec<StudyKey>,
    /// The study's length in seconds, when it was given in time (`sample_rate_hz` is then set
    /// too): `steps` is `round(duration_s * sample_rate_hz)`, or, for a study made from a trajectory
    /// file (an import), that product rounded up so the last sample is never past `steps`. Saved
    /// only when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f64>,
    /// Steps per second, when the study's keys were given in time: step `k` is at `k / sample_rate_hz`
    /// seconds, and a key's step is its time times this rate. Saved only when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate_hz: Option<f64>,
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
    fn keys_interpolate_and_hold() {
        let k = StudyKey { joint: 1, index: 0, points: vec![(0.0, 0.0), (10.0, 1.0), (20.0, -1.0)], exprs: Vec::new() };
        assert_eq!(k.value_at(-5.0), Some(0.0));
        assert_eq!(k.value_at(5.0), Some(0.5));
        assert_eq!(k.value_at(15.0), Some(0.0));
        assert_eq!(k.value_at(99.0), Some(-1.0));
        assert_eq!(StudyKey { joint: 1, index: 0, points: vec![], exprs: Vec::new() }.value_at(1.0), None);
    }

    #[test]
    fn study_key_exprs_round_trip_and_normalize() {
        let mut plain = StudyKey { joint: 1, index: 0, points: vec![(0.0, 0.0), (10.0, 5.0)], exprs: vec![None, None, Some("extra".into())] };
        plain.normalize_exprs();
        assert!(!plain.has_exprs());
        assert!(plain.exprs.is_empty());
        let saved_plain = serde_json::to_value(&plain).unwrap_or_default();
        assert!(saved_plain.get("exprs").is_none(), "{saved_plain}");

        let legacy = serde_json::json!({"joint": 1, "index": 0, "points": [[0.0, 0.0], [10.0, 5.0]]});
        let back_legacy: StudyKey = serde_json::from_value(legacy).unwrap();
        assert_eq!(back_legacy, plain);

        let mut expr_key =
            StudyKey { joint: 1, index: 0, points: vec![(0.0, 0.0), (10.0, 5.0), (20.0, 10.0)], exprs: vec![None, Some("stroke".into()), None] };
        expr_key.normalize_exprs();
        assert_eq!(expr_key.exprs, vec![None, Some("stroke".into())]);
        assert!(expr_key.has_exprs());
        assert_eq!(expr_key.expr(0), None);
        assert_eq!(expr_key.expr(1), Some("stroke"));
        assert_eq!(expr_key.expr(2), None);
        let saved_expr = serde_json::to_value(&expr_key).unwrap_or_default();
        assert_eq!(saved_expr["exprs"], serde_json::json!([null, "stroke"]));
        let back_expr: StudyKey = serde_json::from_value(saved_expr).unwrap();
        assert_eq!(back_expr, expr_key);
    }
}
