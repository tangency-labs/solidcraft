//! The Solid Sweep feature: everything a tool body passes through as it is carried along a path,
//! slid, turned or screwed (its swept volume), built by the kernel and then made a new body,
//! joined or cut by the feature's operation, as a pipe's tube is. The tool body is left as it
//! is. The kernel builds the swept volume exactly or refuses by name; along a path it first
//! certifies that the path neither bends tighter than the tool nor comes back within the
//! tool's size of itself, so a looping path is refused, never built through itself.

use super::*;
use crate::SolidSweepMotion;
use kernel::api::sweep::SolidMotion;

/// The swept volume a Solid Sweep feature `f` makes.
///
/// # Errors
/// An unknown tool body or path sketch, a motion whose numbers are out of range, or the kernel's
/// refusal (a tool or a motion it cannot sweep yet), in words.
pub(crate) fn tool(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState) -> Result<Body> {
    let FeatureKind::SolidSweep { tool, motion, path_sketch, path, axis, origin, distance, angle, pitch, .. } = &f.kind else {
        return Err(DocError::Invalid("not a solid sweep".into()));
    };
    let stored = carried_index(st, f).and_then(|i| st.bodies.get(i)).ok_or_else(|| DocError::Unknown(format!("body `{}`", tool.0)))?;
    if stored.body.is_mesh() {
        return Err(DocError::Invalid("solid sweep: the tool is a mesh body; convert it to a solid first".into()));
    }
    // The tool is swept from where it is shown in the feature's component, the frame the path,
    // the motion and the result are in: a tool of another component, moved or turned, or a body
    // with an offset, is carried from there. The stored tool is left as it is.
    let frame = doc.component_transform(f.component);
    let inv = crate::mat_inverse(&frame).ok_or_else(|| DocError::Invalid(format!("component {}'s frame cannot be inverted", f.component)))?;
    let m = body_frame_in(doc, f.component, &frame, &inv, &[], stored);
    let placed;
    let carried = if crate::is_identity(&m) {
        stored
    } else {
        placed = st.body_in_frame(stored, &m)?;
        &placed
    };
    let need = |e: &Option<crate::Expr>, what: &str, k: Kind| -> Result<f64> {
        let e = e.as_ref().ok_or_else(|| DocError::Invalid(format!("solid sweep: give the {what}")))?;
        let v = val(vals, e, k)?;
        if v.is_finite() { Ok(v) } else { Err(DocError::Invalid(format!("solid sweep: the {what} is not a number"))) }
    };
    let swept = match motion {
        SolidSweepMotion::Path => {
            let sketch = path_sketch.ok_or_else(|| DocError::Invalid("solid sweep: pick the path's sketch".into()))?;
            if path.is_empty() {
                return Err(DocError::Invalid("solid sweep: pick the path's curves".into()));
            }
            let ps = require_sketch(doc, st, sketch.0, "sketch")?;
            // The path is read through the frame captured when the feature was made, as a pipe's
            // is, so it moves with the feature's own component.
            let owner = doc.feature(sketch.0).map(|g| g.component).unwrap_or(0);
            let frames = ReadFrames::of(doc, f, &[owner], true);
            let inverse = crate::mat_inverse(&doc.component_transform(f.component))
                .ok_or_else(|| DocError::Invalid("path consumer frame is not invertible".into()))?;
            let mapped = path_with_frame(ps, &frames.relative(doc, owner)?, &inverse)?;
            let segs = path_segments(mapped.as_ref(), path, Vec3::new(f64::NAN, f64::NAN, f64::NAN))?;
            kernel::swept_volume_along(&carried.body, &segs)?
        }
        SolidSweepMotion::Slide => {
            let d = direction(vals, axis, "direction")?;
            let by = need(distance, "distance", Kind::Length)?;
            if by == 0.0 {
                return Err(DocError::Invalid("solid sweep: the distance must not be zero".into()));
            }
            kernel::swept_volume(&carried.body, &SolidMotion::Slide { by: d * by })?
        }
        SolidSweepMotion::Turn | SolidSweepMotion::Screw => {
            let mut a = direction(vals, axis, "axis")?;
            let o = point(vals, origin)?;
            let mut turn = need(angle, "angle", Kind::Angle)?;
            // A negative angle turns the other way: the same motion as that turn about the
            // reversed axis. A screw keeps its hand: the rise goes along the reversed axis too.
            if turn < 0.0 {
                a = -a;
                turn = -turn;
            }
            let motion = if *motion == SolidSweepMotion::Turn {
                SolidMotion::Turn { point: o, axis: a, angle: turn }
            } else {
                let lead = need(pitch, "pitch", Kind::Length)?;
                SolidMotion::Screw { point: o, axis: a, angle: turn, rise: lead * turn / std::f64::consts::TAU }
            };
            kernel::swept_volume(&carried.body, &motion)?
        }
    };
    Ok(swept)
}

/// The index in `st` of the body a Solid Sweep `f` carries, `None` for any other feature or a
/// tool body that is gone.
pub(crate) fn carried_index(st: &ModelState, f: &Feature) -> Option<usize> {
    let FeatureKind::SolidSweep { tool, .. } = &f.kind else { return None };
    st.bodies.iter().position(|b| b.name == tool.0)
}
