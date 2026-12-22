//! Rebuild Spline (#34065): a sketch spline replaced in place by a control spline with fewer
//! control points, within a tolerance, with the bound reached.
//!
//! The kernel rebuilds the curve and certifies how far it moved
//! (`solidcraft_kernel::curves::rebuild_spline`: the halving least-squares search of
//! `refit_within`, through the spline's ends and along its own end tangents from degree 2);
//! the sketch reads the spline's own form and writes the rebuilt one on the same curve
//! (`Sketch::spline_rebuild_source`, `Sketch::replace_with_control_spline`). A closed spline
//! curvature-continuous at its seam is refused: the rebuild holds its seam tangent, not its
//! curvature. 3D sketch splines are not rebuilt yet: a drawn 3D control spline holds no knots of
//! its own.

use cad_values::Vec2;
use serde_json::Value;
use solidcraft_kernel::api::record::brep::Curve;
use solidcraft_kernel::curves::{RebuiltSpline, SplineSource, rebuild_spline};
use solidcraft_sketch::{MAX_SPLINE_POINTS, RebuildSource};

use super::sketch::edit;
use super::{CommandSpec, in_sketch};
use crate::params::{bad, num, str_};
use crate::schema::sketch_rebuild::{RebuildParams, RebuildResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CONTRACT: TypedContract<RebuildParams> = TypedContract::new();

/// The highest degree a sketch control spline takes.
const MAX_DEGREE: f64 = cad_values::MAX_BEZIER_DEGREE as f64;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("sketch.spline.rebuild", "Rebuild Spline", crate::checked!("sketch.spline.rebuild", rebuild))
    .icon("spline")
    .enabled(in_sketch)
    .contract(&CONTRACT)
    .output(output_schema_for::<RebuildResult>)
    .params(concat!(
        "curve: spline id (fit point, control point or closed spline); tolerance?: mm (0.0001 to 10), how far the rebuilt spline may be from the old one anywhere; points?: whole number from 2 to 500, the most control points (with tolerance) or how many (without); at least one of the two; degree?: 1 to 9 (default: the spline's own, 3 for a fit point spline). Replaces the spline in place by a control point spline on its own knots with as few control points as its search needs to keep it within the tolerance (the bound is certified, not sampled): same id, same end points (a closed spline only tangent-continuous at its closing point keeps that point and closes tangent), from degree 2 leaving and reaching its ends along the old spline's own tangents, so tangent joins stay tangent. Its other points and tangent handles go, with the constraints on them. Refused with the bound the search reaches when it cannot meet the tolerance within the points; refused for a projected, fixed, offset or patterned spline, one showing its control polygon, an equation curve, one held Smooth (G2), a weighted (rational) one, a closed spline curvature-continuous at its seam (a closed control spline, a closed fit spline whose seam handle was not turned: not supported yet, the rebuild would leave it only tangent there), and when constraints on it would move the rebuilt control points. 3D sketch splines are not rebuilt yet. Returns curve, points, degree, bound (mm), closed, removed_points, removed_constraints",
        sketch_target_doc!(),
        created_doc!()
    ))];

/// A whole number under `key` within `lo..=hi`, or none when it is absent.
fn whole(cmd: &str, p: &Value, key: &str, lo: f64, hi: f64) -> Result<Option<usize>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => num(p, key)
            .filter(|n| n.fract() == 0.0 && (lo..=hi).contains(n))
            .map(|n| Some(n as usize))
            .ok_or_else(|| bad(cmd, format!("`{key}` must be a whole number from {lo} to {hi}"))),
    }
}

fn rebuild(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.rebuild";
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?.to_string();
    let degree = whole(cmd, p, "degree", 1.0, MAX_DEGREE)?;
    let most = whole(cmd, p, "points", 2.0, MAX_SPLINE_POINTS as f64)?;
    let tolerance = match p.get("tolerance") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_f64()
                .filter(|t| t.is_finite() && (1e-4..=10.0).contains(t))
                .ok_or_else(|| bad(cmd, "`tolerance` must be a number of mm from 0.0001 to 10"))?,
        ),
    };
    if tolerance.is_none() && most.is_none() {
        return Err(bad(cmd, "give a `tolerance`, a number of control `points`, or both"));
    }
    let ((reply, removed), info) = edit(s, p, cmd, true, |sk, doc| {
        let ci = sk.curve_index(&id).ok_or_else(|| match sk.wire_index(&id) {
            Some(_) => bad(cmd, format!("`{id}` is a 3D sketch curve; 3D sketch splines are not rebuilt yet")),
            None => bad(cmd, format!("unknown curve `{id}`")),
        })?;
        super::sketch_group::refuse_members(sk, std::slice::from_ref(&id), cmd)?;
        let spline = sk.spline_rebuild_source(ci).map_err(|e| bad(cmd, e.to_string()))?;
        let degree = degree.unwrap_or(usize::from(spline.degree));
        let limit = most.unwrap_or(MAX_SPLINE_POINTS);
        // the first fit: degree + 1 control points, two spans (degree + 2) for a quadratic held
        // along both end tangents
        let least = degree + 1 + usize::from(degree == 2);
        if limit < least {
            return Err(bad(cmd, format!("a degree {degree} spline needs at least {least} control points here")));
        }
        let xyz = |q: &Vec2| [q.x, q.y, 0.0];
        let (pieces, own);
        let source = match &spline.source {
            RebuildSource::Pieces(p) => {
                pieces = p.iter().map(|piece| piece.iter().map(xyz).collect()).collect::<Vec<Vec<[f64; 3]>>>();
                SplineSource::Pieces(&pieces)
            }
            RebuildSource::Knots { knots, points, .. } => {
                own = Curve::Spline { knots: knots.clone(), points: points.iter().map(xyz).collect() };
                SplineSource::Curve(&own)
            }
        };
        let rebuilt = rebuild_spline(source, degree, tolerance, limit).map_err(|e| bad(cmd, format!("the spline can't be rebuilt: {e}")))?;
        let (curve, bound) = match rebuilt {
            RebuiltSpline::Built { curve, bound } => (curve, bound),
            RebuiltSpline::PastTolerance { bound } => {
                return Err(bad(
                    cmd,
                    format!(
                        "the rebuild's search reaches {bound:.6} mm with {limit} control points of degree {degree}, past the tolerance of {} mm; allow more points or a looser tolerance",
                        tolerance.unwrap_or_default()
                    ),
                ));
            }
        };
        let Curve::Spline { knots, points } = curve else {
            return Err(EngineError::Internal(String::new(), "the rebuilt spline is not a polynomial spline".into()));
        };
        let ctrl: Vec<Vec2> = points.iter().map(|q| Vec2::new(q[0], q[1])).collect();
        let degree_u8 = u8::try_from(degree).map_err(|_| bad(cmd, "`degree` must be a whole number from 1 to 9"))?;
        let removed = sk.replace_with_control_spline(ci, &ctrl, degree_u8, knots).map_err(|e| bad(cmd, e.to_string()))?;
        // The bound is the rebuilt curve's: a constraint on the curve that the solve would
        // satisfy by moving its control points (a point held on it, a tangent inside it) would
        // leave a curve the bound does not describe, so such a rebuild is refused.
        let placed = spline_points(sk, &id);
        super::sketch::solve_current(sk, doc)?;
        let solved = spline_points(sk, &id);
        // Exact: the bound is for the control points as placed, and a solve with nothing to
        // satisfy on them leaves them as they are.
        if placed != solved {
            return Err(bad(
                cmd,
                "constraints on the spline would move the rebuilt control points away from the certified fit; remove the constraints on its inside (points on it, tangents, Divide points) first",
            ));
        }
        let reply = RebuildResult {
            curve: id.clone(),
            points: ctrl.len(),
            degree: degree_u8,
            bound,
            closed: spline.closed,
            removed_points: Vec::new(),
            removed_constraints: Vec::new(),
            sketch: Value::Null,
            created: None,
            param_warnings: Vec::new(),
        };
        Ok((reply, removed))
    })?;
    let reply = RebuildResult { removed_points: removed.points, removed_constraints: removed.constraints, sketch: info, ..reply };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The positions of spline `id`'s points, in order (none for another curve).
fn spline_points(sk: &solidcraft_sketch::Sketch, id: &str) -> Vec<Vec2> {
    let kind = sk.curve_index(id).and_then(|c| sk.curves.get(c)).map(|c| &c.kind);
    match kind {
        Some(solidcraft_sketch::CurveKind::Spline { pts, .. }) => pts.iter().filter_map(|q| sk.point(*q)).collect(),
        _ => Vec::new(),
    }
}
