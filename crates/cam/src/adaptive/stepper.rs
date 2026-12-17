//! The step choice: how far a pass advances into material, and the measurement that decides it.
//!
//! The advance is the distance between one pass and the material edge it leaves. For a straight
//! wall a cutter whose centre is `b` from the edge engages `2 acos(b / R)`, so an engaged-arc
//! limit `L` admits `b = R cos(L/2)` — an advance of `s = R (1 − cos(L/2))`, the same relation
//! [`crate::limited`] uses. That closed form is only the *starting* step: a candidate pass is
//! measured with [`crate::engagement`] along its whole length, and the largest step whose
//! measurement stays under `L + ANGLE_SLACK` is the one taken. A step is never bisected until the
//! arc equals the limit — a straight wall never reaches it, so equality is not what is sought;
//! the pass at the closed-form step is measured first, and only a refused pass is retried with a
//! smaller step.

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use cad_values::{Region2, Vec2, Vec3};

use crate::engagement::{EngagementParams, MAX_SAMPLES, engagement};
use crate::path::{Move, Toolpath};
use crate::tool::Tool;
use crate::{Result, invalid};

/// The advance into material a straight wall admits under `limit` (mm): `R (1 − cos(limit/2))`.
/// Above π the straight-wall constraint is inactive — no straight pass engages more than half a
/// turn — so the limit is clamped there.
pub(crate) fn max_advance(limit: f64, r: f64) -> f64 {
    let half = limit.clamp(0.0, PI) * 0.5;
    r * (1.0 - half.det_cos())
}

/// Largest chord along a curve of `radius` whose sagitta is at most `tol` (mm): the step a
/// curved boundary may be followed in. It bounds how far a cut goes between two points on a
/// curve, which is where the chord tolerance of [`AdaptiveParams::tolerance`] applies; a
/// straight stretch is unbounded.
pub(crate) fn chord_step(radius: f64, tol: f64) -> f64 {
    if !(radius > 0.0) || !radius.is_finite() || !(tol > 0.0) {
        return f64::INFINITY;
    }
    (8.0 * tol * radius).sqrt().max(tol)
}

/// Distance between the samples of the step choice (mm): fine enough that a peak between two
/// samples shows up, and never coarser than a tenth of the tool radius.
pub(crate) fn gate_step(r: f64) -> f64 {
    (r * 0.1).clamp(0.02, 0.5)
}

/// The sampling every emitted path is judged at before it is handed out (mm): the acceptance's
/// own step, never coarser.
pub(crate) fn judge_step() -> f64 {
    crate::limited::ACCEPTANCE_STEP
}

/// One cutting move of a measured candidate: its index in the candidate, the largest arc found
/// along it (radians), and where that arc is.
pub(crate) type Found = (usize, f64, Vec3);

/// Measures the cutting moves of `candidate`, with the already-cut `context` in the path before
/// it.
///
/// Each context entry is a run of moves and the position the tool is in before its first move;
/// the runs are put back in the order they were cut (they are given in that order) with a rapid
/// between, so every move starts where it really started. `start` is where the tool is before
/// the candidate's first move. `limit` only marks what the report calls over; the returned arcs
/// are the measurement itself.
pub(crate) fn measure(
    material: &[Region2],
    tool: &Tool,
    context: &[(&[Move], Vec3)],
    start: Vec3,
    candidate: &[Move],
    limit: f64,
    step: f64,
) -> Result<Vec<Found>> {
    if !(step > 0.0) || !step.is_finite() {
        return invalid("the sampling step must be above 0");
    }
    let mut moves = Vec::new();
    for (run, from) in context {
        moves.push(Move::Rapid { to: *from });
        moves.extend_from_slice(run);
    }
    moves.push(Move::Rapid { to: start });
    let base = moves.len();
    moves.extend_from_slice(candidate);
    let params = EngagementParams { limit, step, max_samples: MAX_SAMPLES, rpm: None };
    let report = engagement(material, tool, &Toolpath { moves }, &params)?;
    let mut out = Vec::new();
    for m in &report.moves {
        if m.index >= base {
            out.push((m.index - base, m.max_arc, m.at));
        }
    }
    Ok(out)
}

/// Whether two boxes are within `margin` of each other.
pub(crate) fn near(a: (Vec2, Vec2), b: (Vec2, Vec2), margin: f64) -> bool {
    a.0.x <= b.1.x + margin && b.0.x <= a.1.x + margin && a.0.y <= b.1.y + margin && b.0.y <= a.1.y + margin
}

/// A box around a run of moves.
pub(crate) fn box_of_moves(moves: &[Move]) -> (Vec2, Vec2) {
    let mut lo = Vec2::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for m in moves {
        if let Some(to) = m.target() {
            lo = Vec2::new(lo.x.min(to.x), lo.y.min(to.y));
            hi = Vec2::new(hi.x.max(to.x), hi.y.max(to.y));
        }
    }
    (lo, hi)
}
