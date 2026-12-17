//! Points just outside a swept solid's end sections, for a sweep to test against itself: where
//! one lies inside the solid, the solid's start (or end) runs into the tube the path brings
//! back past it.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`end_section_probes`] | (none) |
//!
//! Deviations: none (new code).

use crate::curve::curve::{Curve as KCurve, CurveKind};
use crate::kernel::Kernel;
use crate::math::{Transform, Vec3};
use crate::Result;

/// Points on each profile curve, its ends included: each curve at this many steps of its
/// parameter.
const STEPS: usize = 16;

/// A curve's own stretch: an analytic curve's step interval (a line's natural interval is
/// unbounded), else its natural interval.
fn stretch(c: &KCurve) -> (f64, f64) {
    let d = match c.kind() {
        CurveKind::Line(l) => l.step_interval(),
        CurveKind::Ellipse(e) => e.step_interval(),
        CurveKind::Hyperbola(h) => h.step_interval(),
        CurveKind::Parabola(p) => p.step_interval(),
        _ => c.natural_interval(),
    };
    (d.min(), d.max())
}

/// `p` moved by the affine map `m` (rows the images of the axes, row 3 the translation).
fn moved(m: &Transform, p: Vec3) -> Vec3 {
    let r = |i: usize| m.m.get(i).map_or([0.0; 4], |row| *row);
    let (x, y, z, t) = (r(0), r(1), r(2), r(3));
    Vec3::new(
        p.x * x[0] + p.y * y[0] + p.z * z[0] + t[0],
        p.x * x[1] + p.y * y[1] + p.z * z[1] + t[1],
        p.x * x[2] + p.y * y[2] + p.z * z[2] + t[2],
    )
}

/// Points just outside the end sections of the solid swept by `profile` along `path` (curves
/// end to end, in the path's direction): the profile placed at the start by `start` and at the
/// end by `end` (the sweep's motions carrying the profile as given onto its first and last
/// sections), [`STEPS`] steps along each of its curves, each moved off its section along the
/// path, backwards from the start and onwards from the end, by a thousandth of the section's
/// reach (at least ten times `tol`).
///
/// Near an end section the solid is the profile swept on from it, so a point just behind the
/// start (or past the end) along the path lies outside it; one that lies inside the solid lies
/// in another part of it, the tube the path brings back past that end: the solid runs into
/// itself there (a disc swept leaning along a path that comes back behind its start, found by
/// SCX's truth catalogue). `None` for a path whose ends meet (to ten times `tol`), where the
/// path has no tangent at an end, or a point is not finite.
///
/// # Errors
///
/// Those of the curves' evaluations.
pub fn end_section_probes(
    k: &Kernel,
    profile: &[KCurve],
    path: &[KCurve],
    start: &Transform,
    end: &Transform,
    tol: f64,
) -> Result<Option<Vec<[f64; 3]>>> {
    let (Some(first), Some(last)) = (path.first(), path.last()) else {
        return Ok(None);
    };
    let tangent = |c: &KCurve, at_end: bool| -> Result<Option<Vec3>> {
        let (t0, t1) = stretch(c);
        let t = if at_end { t1 } else { t0 };
        let d = c.evaluate(k, t, 1, at_end, true)?;
        Ok(d.get(1).and_then(|v| v.unitize().ok()))
    };
    let (Some(t_start), Some(t_end)) = (tangent(first, false)?, tangent(last, true)?) else {
        return Ok(None);
    };
    // a path that closes has no end sections: its last section lies on its first
    let point_at = |c: &KCurve, at_end: bool| -> Result<Option<Vec3>> {
        let (t0, t1) = stretch(c);
        Ok(
            c.evaluate(k, if at_end { t1 } else { t0 }, 0, at_end, false)?
                .first()
                .copied(),
        )
    };
    if let (Some(a), Some(b)) = (point_at(first, false)?, point_at(last, true)?) {
        if (a - b).length() <= 10.0 * tol.max(0.0) {
            return Ok(None);
        }
    }
    let mut on = Vec::new();
    for c in profile {
        let (t0, t1) = stretch(c);
        for i in 0..=STEPS {
            let t = t0 + (t1 - t0) * (i as f64 / STEPS as f64);
            let p = c.evaluate(k, t, 0, false, false)?;
            let Some(&p) = p.first() else {
                return Ok(None);
            };
            on.push(p);
        }
    }
    let Some(&first_point) = on.first() else {
        return Ok(None);
    };
    let reach = on
        .iter()
        .map(|p| (*p - first_point).length())
        .fold(0.0_f64, f64::max);
    let off = (1e-3 * reach).max(10.0 * tol);
    let mut probes = Vec::new();
    for (placement, along) in [(start, -t_start), (end, t_end)] {
        for &p in &on {
            let q = moved(placement, p) + along * off;
            if !(q.x.is_finite() && q.y.is_finite() && q.z.is_finite()) {
                return Ok(None);
            }
            probes.push([q.x, q.y, q.z]);
        }
    }
    Ok(Some(probes))
}
