//! Scale to a size: the lengths asked for along X, Y and Z, kept in the feature as the factors
//! that reach them from the size the bodies have where the Scale is made.

use super::features::{built_length, check_expr, resolved_body_names, typed_length_unit};
use crate::params::{bad, expr, expr_problem};
use crate::{Result, Session};
use serde_json::Value;
use solidcraft_doc::expr::{Kind, definition, eval_with_units_given, is_bare_number, unit_info, with_unit_on_added_numbers, without_formula_marker};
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
    let own_name =
        |name: &str| frames.iter().find(|(world, own, ..)| world == name || own == name).map_or(name.to_string(), |(_, own, ..)| own.clone());
    if !body_features.is_empty() {
        // Beside features, a listed body that is gone is skipped, as the Scale itself skips it.
        names.retain(|name| st.body(&own_name(name)).is_some());
    }
    let square = turn.map(|t| solidcraft_doc::mat_inverse(t).ok_or_else(|| bad(CMD, "the scale's `turn` is not a rotation"))).transpose()?;
    let mut first: Option<Mat> = None;
    let mut all: Option<Aabb3> = None;
    let mut seen: Vec<&str> = Vec::new();
    for name in &names {
        let frame = frames.iter().find(|(world, own, ..)| world == name || own == name);
        // Copies of one part are one body, sized once.
        let own = frame.map_or(name.as_str(), |(_, own, ..)| own.as_str());
        if seen.contains(&own) {
            continue;
        }
        seen.push(own);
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
        // `long = 100` makes the parameter `long` once the command is through (`Document::define_inline`).
        let (name, value) = definition(&length).map_or((None, &*length), |(name, value)| (Some(name), value));
        let Some(value) = with_unit(s, value) else {
            return Err(bad(CMD, format!("`size` along {axis}: give each number in `{length}` that is a length its unit")));
        };
        *factor = match name {
            Some(name) => format!("({name} = {value}) / ({now} mm)"),
            None => format!("({value}) / ({now} mm)"),
        }
        .into();
    }
    Ok(out)
}

/// `length` with the units it is read in written out, as a part of a larger expression needs it: that
/// one is a plain number, whose bare lengths count in mm whatever the design's unit is. `None` where a
/// number has no place for its unit (`max(w, 1)`).
fn with_unit(s: &Session, length: &str) -> Option<String> {
    let inner = without_formula_marker(length).trim();
    let unit = typed_length_unit(s);
    if is_bare_number(length) {
        return Some(format!("{inner} {unit}"));
    }
    if s.doc.eval(length, Kind::Unitless).is_ok() {
        return Some(format!("({inner}) * 1 {unit}"));
    }
    let values = s.doc.evaluation_values();
    let look = |n: &str| values.get(n).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter `{n}`")));
    let scale = unit_info(&unit).map_or(1.0, |(_, scale)| scale);
    if scale == 1.0 || eval_with_units_given(inner, &look).is_some() {
        return Some(inner.to_string());
    }
    with_unit_on_added_numbers(inner, &unit, scale, &look)
}

/// The sizes Scale feature `id` can be edited as: the lengths its factors were made from, `None` for
/// an axis that keeps its size. `None` where asking for those sizes again would not give the factors
/// it has: plain ones, ones made while its bodies had another size, which now are factors like any
/// others, or ones along a picked direction.
pub fn saved_sizes(s: &Session, id: u64) -> Option<[Option<String>; 3]> {
    let FeatureKind::Scale { bodies, body_features, factors: Some(factors), along: None, .. } = &s.doc.feature(id)?.kind else { return None };
    let made = made_from(factors)?;
    let bodies: Vec<String> = bodies.iter().map(|b| b.0.clone()).collect();
    let now = present_size(s, &bodies, body_features, Some(id)).ok()?;
    let same = made.iter().zip(now).all(|(made, now)| match made {
        Some((length, over)) => (over - now).abs() <= 1e-9 * now && with_unit(s, length).as_deref() == Some(*length),
        None => true,
    });
    same.then(|| made.map(|made| made.map(|(length, _)| length.to_string())))
}

/// The length and the size in mm each of `factors` is written as (see [`factors`]), `None` for a
/// factor of 1, or `None` where they are plain factors.
fn made_from(factors: &[Expr; 3]) -> Option<[Option<(&str, f64)>; 3]> {
    let mut out = [None; 3];
    for (made, factor) in out.iter_mut().zip(factors) {
        let factor = factor.trim();
        if factor == "1" {
            continue;
        }
        let (length, over) = factor.strip_prefix('(')?.strip_suffix(" mm)")?.rsplit_once(") / (")?;
        if !closed(length) {
            return None;
        }
        *made = Some((length, over.parse().ok()?));
    }
    out.iter().any(Option::is_some).then_some(out)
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
