//! Scale to a size: the lengths asked for along X, Y and Z, kept in the feature as the factors
//! that reach them from the size the bodies have where the Scale is made.

use super::features::{built_length, check_expr, resolved_body_names, typed_length_unit};
use crate::params::{bad, expr, expr_problem};
use crate::{Result, Session};
use serde_json::Value;
use solidcraft_doc::expr::{Kind, is_bare_number, without_formula_marker};
use solidcraft_doc::{Expr, FeatureId, FeatureKind, Mat, ModelState};
use solidcraft_geom::Aabb3;

const CMD: &str = "solid.scale";
/// A side shorter than this (mm) is none: a flat sheet's thickness.
const NO_SIZE: f64 = 1e-9;

/// The size of the box round the bodies picked for a Scale, in mm, along the directions its factors
/// act along: X, Y and Z of the part the bodies are in, or those an edited Scale (`editing`) was
/// turned to with its part. An edited Scale's bodies count as the features before it leave them.
/// It is measured on the exact bodies, not on their display mesh.
pub fn present_size(s: &Session, bodies: &[String], body_features: &[FeatureId], editing: Option<u64>) -> Result<[f64; 3]> {
    let st = editing.map_or_else(|| s.model.state(), |id| s.model.state_before(id));
    let turn = editing.and_then(|id| s.doc.feature(id)).and_then(|f| match &f.kind {
        FeatureKind::Scale { turn, .. } => *turn,
        _ => None,
    });
    measured(s, &st, bodies, body_features, turn.as_ref())
}

fn measured(s: &Session, st: &ModelState, bodies: &[String], body_features: &[FeatureId], turn: Option<&Mat>) -> Result<[f64; 3]> {
    let mut names: Vec<String> = resolved_body_names(s, bodies, &[]);
    for name in body_features.iter().filter(|id| s.doc.feature(id.0).is_some_and(|f| !f.suppressed)).flat_map(|id| st.feature_body_names(id.0)) {
        if !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    // Each body by its own name and with where its part is placed.
    let placed = !(s.doc.occurrences.is_empty() && s.doc.body_offsets.is_empty());
    let frames = if placed { s.placed_document().body_frames_with_source(st) } else { Vec::new() };
    let square = turn.map(|t| solidcraft_doc::mat_inverse(t).ok_or_else(|| bad(CMD, "the scale's `turn` is not a rotation"))).transpose()?;
    let mut first: Option<Mat> = None;
    let mut all: Option<Aabb3> = None;
    for name in &names {
        let frame = frames.iter().find(|(world, own, ..)| world == name || own == name);
        if let Some((.., at)) = frame {
            let apart = first.is_some_and(|f| f.iter().flatten().zip(at.iter().flatten()).any(|(a, b)| (a - b).abs() > 1e-9));
            if apart {
                return Err(bad(
                    CMD,
                    "bodies of parts placed apart have no common X, Y and Z to size: scale them by a factor, or one part at a time",
                ));
            }
            first = Some(*at);
        }
        let own = frame.map_or(name.as_str(), |(_, own, ..)| own.as_str());
        let body = st.body(own).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?;
        let bounds = match square {
            Some(m) => solidcraft_kernel::transform_matrix(&body.body, m).and_then(|b| b.exact_bounds()),
            None => body.body.exact_bounds(),
        }
        .map_err(|e| bad(CMD, format!("`{name}` could not be measured: {e}")))?;
        all = Some(all.map_or(bounds, |a| a.union(&bounds)));
    }
    let size = all.ok_or_else(|| bad(CMD, "there are no bodies to size"))?.size();
    Ok([size.x, size.y, size.z])
}

/// The factors for `size`, three lengths of which a null one keeps the bodies as long as they are.
/// Each is written as the length over the size measured now, `(50 mm) / (40 mm)`, so a parameter in
/// the length still drives it.
pub(super) fn factors(s: &Session, size: &Value, bodies: &[String], body_features: &[FeatureId]) -> Result<[Expr; 3]> {
    let Some(given) = size.as_array().filter(|a| a.len() == 3) else {
        return Err(bad(CMD, "`size` must have three values"));
    };
    let now = present_size(s, bodies, body_features, s.redefining)?;
    let mut out: [Expr; 3] = ["1".into(), "1".into(), "1".into()];
    for (((factor, length), now), axis) in out.iter_mut().zip(given).zip(now).zip(["X", "Y", "Z"]) {
        if length.is_null() {
            continue;
        }
        let length =
            expr(&serde_json::json!({ "v": length }), "v").ok_or_else(|| bad(CMD, format!("`size` along {axis} {}", expr_problem(Some(length)))))?;
        check_expr(s, &length, Kind::Length, CMD, "size")?;
        if built_length(s, &length).is_ok_and(|v| !(v > 0.0)) {
            return Err(bad(CMD, format!("the size along {axis} must be more than 0")));
        }
        if !(now > NO_SIZE) {
            return Err(bad(CMD, format!("the bodies are flat along {axis}, so no factor gives them a size there: leave it out")));
        }
        *factor = format!("({}) / ({now} mm)", with_unit(s, &length)).into();
    }
    Ok(out)
}

/// `length` with the unit it is read in where its value has none, as a part of a larger expression
/// needs it.
fn with_unit(s: &Session, length: &str) -> String {
    let inner = without_formula_marker(length).trim();
    let unit = typed_length_unit(s);
    if is_bare_number(length) {
        format!("{inner} {unit}")
    } else if s.doc.eval(length, Kind::Unitless).is_ok() {
        format!("({inner}) * 1 {unit}")
    } else {
        inner.to_string()
    }
}

/// The lengths `factors` were made from, `None` for an axis that keeps its size, or `None` where
/// they are plain factors.
pub fn sizes_of(factors: &[Expr; 3]) -> Option<[Option<String>; 3]> {
    let mut any = false;
    let mut out = [None, None, None];
    for (size, factor) in out.iter_mut().zip(factors) {
        let factor = factor.trim();
        match factor.strip_prefix('(').and_then(|f| f.strip_suffix(" mm)")).and_then(|f| f.rsplit_once(") / (")) {
            Some((length, over)) if over.parse::<f64>().is_ok() && closed(length) => {
                *size = Some(length.to_string());
                any = true;
            }
            _ if factor == "1" => {}
            _ => return None,
        }
    }
    any.then_some(out)
}

/// Whether every parenthesis of `text` opens and closes within it.
fn closed(text: &str) -> bool {
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '(' => depth += 1,
            ')' => match depth.checked_sub(1) {
                Some(less) => depth = less,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}
