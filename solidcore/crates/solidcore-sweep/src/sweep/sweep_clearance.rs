//! Points beside a swept solid's end sections, each with the side of the solid it belongs to,
//! for a sweep to test against itself: where one reads the other way, the solid's start (or
//! end) runs into the tube the path brings back past it.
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

/// Probe points beside each end section of the solid swept by `profile` along `path` (curves
/// end to end, in the path's direction), each with whether it belongs inside the solid: the
/// profile placed at the start by `start` and at the end by `end` (the sweep's motions carrying
/// the profile as given onto its first and last sections), [`STEPS`] steps along each of its
/// curves, each point moved a little across its curve in the section's plane to either side and
/// a little along the path into the solid (onwards from the start, back from the end).
///
/// Near an end section the solid is the profile swept on from it, so the point moved to the
/// profile's inner side (the side an even-odd test of the sampled profile puts inside) lies inside
/// the solid and the other outside. Where the solid runs into itself (an end section inside the
/// tube the path brings back past it), the solid covers those points twice or not at all, and a
/// ray's parity reads them the other way round: one probe reads against what it belongs to (a
/// disc swept leaning along a path that comes back behind its start, found by SCX's truth
/// catalogue). Each move is a thousandth of the section's reach, at least ten times `tol`.
/// `None` for a path whose ends meet (to ten times `tol`: no end sections), where the path has
/// no tangent at an end, a section spans no plane, or a point is not finite.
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
) -> Result<Option<Vec<([f64; 3], bool)>>> {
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
    // the profile as given: each curve's points and tangents
    let mut curves: Vec<Vec<(Vec3, Vec3)>> = Vec::new();
    for c in profile {
        let (t0, t1) = stretch(c);
        let mut samples = Vec::new();
        for i in 0..=STEPS {
            let t = t0 + (t1 - t0) * (i as f64 / STEPS as f64);
            let d = c.evaluate(k, t, 1, i == STEPS, true)?;
            let (Some(&p), Some(&v)) = (d.first(), d.get(1)) else {
                return Ok(None);
            };
            samples.push((p, v));
        }
        curves.push(samples);
    }
    let mut probes = Vec::new();
    for (placement, into) in [(start, t_start), (end, -t_end)] {
        let placed: Vec<Vec<(Vec3, Vec3)>> = curves
            .iter()
            .map(|c| {
                c.iter()
                    .map(|&(p, v)| (moved(placement, p), turned(placement, v)))
                    .collect()
            })
            .collect();
        let Some(side) = section_probes(&placed, into, tol) else {
            return Ok(None);
        };
        probes.extend(side);
    }
    Ok(Some(probes))
}

/// `v` turned by the linear part of the affine map `m`.
fn turned(m: &Transform, v: Vec3) -> Vec3 {
    moved(m, v) - moved(m, Vec3::new(0.0, 0.0, 0.0))
}

/// The probes of one placed section ([`end_section_probes`]): its curves' points and tangents,
/// and the direction into the solid.
fn section_probes(
    curves: &[Vec<(Vec3, Vec3)>],
    into: Vec3,
    tol: f64,
) -> Option<Vec<([f64; 3], bool)>> {
    let points: Vec<Vec3> = curves.iter().flatten().map(|&(p, _)| p).collect();
    let &first = points.first()?;
    let reach = points
        .iter()
        .map(|p| (*p - first).length())
        .fold(0.0_f64, f64::max);
    let off = (1e-3 * reach).max(10.0 * tol);
    // the section's plane: the Newell normal of each curve's chords
    let mut n = Vec3::new(0.0, 0.0, 0.0);
    for c in curves {
        for w in c.windows(2) {
            if let [(p, _), (q, _)] = w {
                n = n + Vec3::new(
                    (p.y - q.y) * (p.z + q.z),
                    (p.z - q.z) * (p.x + q.x),
                    (p.x - q.x) * (p.y + q.y),
                );
            }
        }
    }
    let n = n.unitize().ok()?;
    let helper = if n.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let u = n.cross(helper).unitize().ok()?;
    let v = n.cross(u);
    let flat = |p: Vec3| [(p - first).dot(u), (p - first).dot(v)];
    let edges: Vec<([f64; 2], [f64; 2])> = curves
        .iter()
        .flat_map(|c| {
            c.windows(2).filter_map(|w| match w {
                [(p, _), (q, _)] => Some((flat(*p), flat(*q))),
                _ => None,
            })
        })
        .collect();
    // even-odd: a ray along +u from `q` crosses the sampled profile an odd number of times
    let inside = |q: [f64; 2]| {
        let mut odd = false;
        for (a, b) in &edges {
            if (a[1] > q[1]) != (b[1] > q[1]) {
                let x = a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                if x > q[0] {
                    odd = !odd;
                }
            }
        }
        odd
    };
    let mut probes = Vec::new();
    for &(p, t) in curves.iter().flatten() {
        let Ok(across) = n.cross(t).unitize() else {
            continue;
        };
        for side in [across, -across] {
            let beside = p + side * off;
            let q = beside + into * off;
            if !(q.x.is_finite() && q.y.is_finite() && q.z.is_finite()) {
                return None;
            }
            probes.push(([q.x, q.y, q.z], inside(flat(beside))));
        }
    }
    Some(probes)
}
