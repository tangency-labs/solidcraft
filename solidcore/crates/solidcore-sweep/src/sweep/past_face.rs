//! A parallel projection onto a face that goes on past the face's edges, on the face's own
//! surface continued, until the projected curve ends: [`project_past_face`].
//!
//! The projection onto the face ([`create_parallel_projection_curves`] on that face) is cut
//! where it leaves the face. Here the same curve is also projected onto the face's surface
//! extended past every side of its box ([`Surface::extended_sides`], `Natural`: an analytic
//! widened as itself, a B-spline continued on its own boundary spans), untrimmed. Each piece on
//! the face lies on one of those curves (over the face's box the extension is the surface,
//! bit for bit); that curve, from the piece on to either side, is the piece continued.
//!
//! It is followed only as far as the projection keeps to the side of the surface it met the
//! face on. Where the projecting direction grazes the surface (a fold: the surface turns away
//! seen along the projection, as a cylinder at its outline), the projected curve turns back
//! along the source, onto the far side; it stops there. The fold is found on the curve alone:
//! the projected curve is `P(t) = C(u(t)) + v(t) d` (`C` the source, `d` the direction), so
//! its tangent square to `d` is `C'(u) u'(t)` made square to `d`, and it reverses exactly where
//! `u'` changes sign. It is sampled for a reversal between neighbours and bisected.
//!
//! A continuation that ends neither at the end of the source (its point on the projecting
//! line through one of the source's ends) nor at a fold was cut by the extension's own limit
//! (a quarter turn round an axis, an apex, a pole, a B-spline refused): it is reported as cut
//! ([`PastFace::cut`]). So is a piece that could not be continued at all (no extension made,
//! or its projection failed) and ends short of the source's ends: it is the face's piece, as
//! the projection onto the face alone gives it.
//!
//! Not upstream: SMLib projects onto the face's trimmed surface only. Deviations: none (no
//! upstream counterpart). No recursion.

use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::certified::unit;
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::surface::extend::Continuity;
use crate::surface::side::BoxSide;
use crate::surface::surface::Surface;
use crate::topology::brep::p1::{create_parallel_projection_curves, ParallelProjectionOptions};
use crate::topology::face::p2 as face_p2;
use crate::topology::{Brep, FaceId};

/// The operation name of this module's own refusals.
pub const OP: &str = "sweep::past_face";

/// Samples along a projected curve, looking for the point nearest a piece's middle and for a
/// fold. A fold reverses the tangent between two neighbours only if the source turns less
/// than a quarter turn between them; 256 samples hold that for any source turning less than
/// 64 quarter turns (16 full turns) along its projection.
const SAMPLES: usize = 256;

/// Golden-section and bisection steps: each narrows the bracket by at least 0.618, so 80
/// steps take a span of 1 below 1e-16 of it.
const NARROWING: usize = 80;

/// One piece of a projection onto a face and its continuation past the face's edges.
#[derive(Debug, Clone)]
pub struct PastFace {
    /// The projection onto the face (one or more pieces of it, each cut at the face's edges,
    /// as [`create_parallel_projection_curves`] on the face gives them).
    pub on_face: Vec<Curve>,
    /// The same projection continued past the face's edges on its extended surface, holding
    /// every piece of [`PastFace::on_face`]; `None` where it could not be continued.
    pub whole: Option<Curve>,
    /// The projection stops before the end of the source at a limit of the surface's
    /// extension, not at a fold: past there, it is not given.
    pub cut: bool,
}

/// `curve` projected along `direction` (any length, from the curve toward the face) onto face
/// `face` of `b`, each piece on the face continued past the face's edges on the face's
/// surface extended (module docs), every curve within `tolerance` of the true projection.
/// No piece on the face is an empty list.
///
/// A failure of the extension or of its projection (but a cancellation) leaves each piece
/// as the face gives it, never refusing what the projection onto the face makes.
///
/// # Errors
///
/// `InvalidInput` ([`OP`]) for a direction not finite or not longer than `1e-12`, or a
/// tolerance not finite and positive; those of the projection onto the face; a cancellation.
pub fn project_past_face(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    curve: &Curve,
    direction: Vec3,
    tolerance: f64,
) -> Result<Vec<PastFace>> {
    let dir = unit(direction).ok_or_else(|| {
        SolidError::invalid_input(
            OP,
            "a projection direction not finite or not longer than 1e-12",
        )
    })?;
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a tolerance not finite and positive",
        ));
    }
    let faces = [face];
    let opts = ParallelProjectionOptions {
        approx_tol_3d: Some(tolerance),
        subset_faces: Some(&faces),
        want_3d: true,
        ..ParallelProjectionOptions::default()
    };
    let on = create_parallel_projection_curves(k, b, curve, dir, &opts)?
        .curves_3d
        .unwrap_or_default();
    if on.is_empty() {
        return Ok(Vec::new());
    }
    let ends = source_ends(k, curve)?;
    // How close a point must be to count as on a curve: both curves are within `tolerance`
    // of the true projection, so 2 tolerance apart at most; ten for the sampling's search.
    let near = 10.0 * tolerance;
    let ending = |p: Point3| ends.iter().any(|&s| off_line(p, s, dir) <= near);
    let continued = continued_projections(k, b, face, curve, dir, tolerance)?;

    let mut out: Vec<PastFace> = Vec::new();
    // (continuation index, its stretch, the index in `out`) for the stretches already made
    let mut made: Vec<(usize, Extent1d, usize)> = Vec::new();
    for piece in on {
        let ivl = piece.natural_interval();
        let mid = piece.evaluate_point(k, ivl.mid())?;
        let found = match continued.as_deref() {
            Some(all) => nearest_on_any(k, all, mid, near)?,
            None => None,
        };
        let Some((i, t)) = found else {
            out.push(alone(k, piece, &ending)?);
            continue;
        };
        if let Some(&(_, _, o)) = made
            .iter()
            .find(|(j, s, _)| *j == i && s.min() <= t && t <= s.max())
        {
            if let Some(p) = out.get_mut(o) {
                p.on_face.push(piece);
            }
            continue;
        }
        let Some(whole) = continued.as_ref().and_then(|all| all.get(i)) else {
            out.push(alone(k, piece, &ending)?);
            continue;
        };
        let wi = whole.natural_interval();
        // a closed continuation has no ends to go on to; the face's piece stands
        if whole.is_closed(k, &wi, near)? {
            out.push(alone(k, piece, &ending)?);
            continue;
        }
        let Some((stretch, folded)) = stretch(k, whole, t, dir)? else {
            out.push(alone(k, piece, &ending)?);
            continue;
        };
        let mut cut = false;
        for (at, fold) in [(stretch.min(), folded[0]), (stretch.max(), folded[1])] {
            if !fold && !ending(whole.evaluate_point(k, at)?) {
                cut = true;
            }
        }
        let mut kept = whole.clone();
        if stretch.min() > wi.min() || stretch.max() < wi.max() {
            let mut trim = stretch;
            match kept.trim(k, &mut trim, TrimMode::Silent) {
                Ok(()) => {}
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => {
                    out.push(alone(k, piece, &ending)?);
                    continue;
                }
            }
        }
        made.push((i, stretch, out.len()));
        out.push(PastFace {
            on_face: vec![piece],
            whole: Some(kept),
            cut,
        });
    }
    Ok(out)
}

/// A piece of the face that is not continued: cut when either end is short of the source's
/// ends (`ending`).
fn alone(k: &Kernel, piece: Curve, ending: &dyn Fn(Point3) -> bool) -> Result<PastFace> {
    let ivl = piece.natural_interval();
    let cut = !ending(piece.evaluate_point(k, ivl.min())?)
        || !ending(piece.evaluate_point(k, ivl.max())?);
    Ok(PastFace {
        on_face: vec![piece],
        whole: None,
        cut,
    })
}

/// The two end points of `curve` over its natural interval.
fn source_ends(k: &Kernel, curve: &Curve) -> Result<[Point3; 2]> {
    let ivl = curve.natural_interval();
    Ok([
        curve.evaluate_point(k, ivl.min())?,
        curve.evaluate_point(k, ivl.max())?,
    ])
}

/// The distance of `p` from the line through `s` along unit `dir`.
fn off_line(p: Point3, s: Point3, dir: Vec3) -> f64 {
    let w = p - s;
    (w - dir * w.dot(dir)).length()
}

/// `curve` projected along unit `dir` onto face `face`'s surface extended past every side of
/// its box, untrimmed; `None` where the face has no surface, the extension is refused (after
/// one retry at the distance a refusal names) or its projection fails. Only a cancellation is
/// an error.
fn continued_projections(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    curve: &Curve,
    dir: Vec3,
    tolerance: f64,
) -> Result<Option<Vec<Curve>>> {
    let Some(surface) = face_p2::surface(b, face)?.cloned() else {
        return Ok(None);
    };
    let reach = reach(k, curve)?;
    // a reach not past the tolerance (or not a number) has nothing to extend
    if reach.partial_cmp(&tolerance) != Some(core::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let extended = match extended(k, &surface, reach) {
        Ok(Some(s)) => s,
        Ok(None) => return Ok(None),
        Err(e) => return Err(e),
    };
    let domain = match extended.natural_uv_domain_with_nurb(k) {
        Ok(d) => d,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    match extended.create_parallel_projection_curves(
        k,
        &domain,
        curve,
        dir,
        None,
        Some(tolerance),
        None,
    ) {
        Ok((curves, _)) => Ok(Some(curves)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// `surface` extended `reach` past every side of its box, `Natural`; a refusal naming a
/// shorter distance is tried once more at that distance. `None` where it cannot be made.
fn extended(k: &Kernel, surface: &Surface, reach: f64) -> Result<Option<Surface>> {
    match surface.extended_sides(k, &BoxSide::ALL, Continuity::Natural, reach) {
        Ok(x) => Ok(Some(x.surface)),
        Err(SolidError::ExtendRefused {
            distance: Some(d), ..
        }) if d.is_finite() && d > 0.0 && d < reach => {
            match surface.extended_sides(k, &BoxSide::ALL, Continuity::Natural, d) {
                Ok(x) => Ok(Some(x.surface)),
                Err(e) if e.is_cancelled() => Err(e),
                Err(_) => Ok(None),
            }
        }
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// How far past the face's box to extend its surface: four times the diagonal of the box of
/// the source's sampled points. The part of the projection past the face is no longer than the
/// source times the stretch of its slope on the surface; four covers slopes up to 75 degrees
/// off square, and steeper ones end at the extension's limit, reported as cut.
fn reach(k: &Kernel, curve: &Curve) -> Result<f64> {
    let ivl = curve.natural_interval();
    let mut lo = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for i in 0..=32 {
        let p = curve.evaluate_point(k, param(ivl, i, 32))?;
        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    Ok(4.0 * (hi - lo).length())
}

/// Parameter `i` of `n` equal steps over `ivl`.
fn param(ivl: Extent1d, i: usize, n: usize) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let f = i as f64 / n as f64;
    ivl.min() + (ivl.max() - ivl.min()) * f
}

/// The curve of `all` that passes within `near` of `p`, and its parameter there.
fn nearest_on_any(k: &Kernel, all: &[Curve], p: Point3, near: f64) -> Result<Option<(usize, f64)>> {
    let mut best: Option<(usize, f64, f64)> = None;
    for (i, c) in all.iter().enumerate() {
        let (t, d) = nearest_on(k, c, p)?;
        if d <= near && best.is_none_or(|(_, _, bd)| d < bd) {
            best = Some((i, t, d));
        }
    }
    Ok(best.map(|(i, t, _)| (i, t)))
}

/// The parameter of `c` nearest `p`, and the distance: the nearest of [`SAMPLES`] samples,
/// narrowed by golden section between its neighbours.
fn nearest_on(k: &Kernel, c: &Curve, p: Point3) -> Result<(f64, f64)> {
    let ivl = c.natural_interval();
    let dist = |t: f64| -> Result<f64> { Ok(c.evaluate_point(k, t)?.distance(p)) };
    let mut best = (0usize, f64::INFINITY);
    for i in 0..=SAMPLES {
        let d = dist(param(ivl, i, SAMPLES))?;
        if d < best.1 {
            best = (i, d);
        }
    }
    let (mut a, mut b) = (
        param(ivl, best.0.saturating_sub(1), SAMPLES),
        param(ivl, (best.0 + 1).min(SAMPLES), SAMPLES),
    );
    let g = 0.5 * (5f64.sqrt() - 1.0);
    let (mut x1, mut x2) = (b - g * (b - a), a + g * (b - a));
    let (mut f1, mut f2) = (dist(x1)?, dist(x2)?);
    for _ in 0..NARROWING {
        if f1 <= f2 {
            b = x2;
            x2 = x1;
            f2 = f1;
            x1 = b - g * (b - a);
            f1 = dist(x1)?;
        } else {
            a = x1;
            x1 = x2;
            f1 = f2;
            x2 = a + g * (b - a);
            f2 = dist(x2)?;
        }
    }
    let t = 0.5 * (a + b);
    let d = dist(t)?;
    Ok(if d < best.1 {
        (t, d)
    } else {
        (param(ivl, best.0, SAMPLES), best.1)
    })
}

/// The tangent of `c` at `t` made square to unit `dir`.
fn across(k: &Kernel, c: &Curve, t: f64, dir: Vec3) -> Result<Vec3> {
    let d = c.evaluate(k, t, 1, false, false)?;
    let v = d.get(1).copied().unwrap_or_default();
    Ok(v - dir * v.dot(dir))
}

/// The stretch of `c` round `t` that keeps to one side of its surface seen along `dir`: out to
/// each end of its interval, or to the first fold on the way (module docs), and whether each
/// end is a fold. `None` where the tangent at `t` itself runs along `dir`.
fn stretch(k: &Kernel, c: &Curve, t: f64, dir: Vec3) -> Result<Option<(Extent1d, [bool; 2])>> {
    let ivl = c.natural_interval();
    let w0 = across(k, c, t, dir)?;
    if w0.length().partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let mut ends = [ivl.min(), ivl.max()];
    let mut folded = [false, false];
    for (side, end) in [ivl.min(), ivl.max()].into_iter().enumerate() {
        let mut prev = (t, w0);
        for i in 1..=SAMPLES {
            let s = param(Extent1d::from_raw(t, end), i, SAMPLES);
            let w = across(k, c, s, dir)?;
            if w.dot(prev.1) <= 0.0 {
                // bisect between the last sample on this side of the fold and the first past it
                let (mut a, mut wa, mut b) = (prev.0, prev.1, s);
                for _ in 0..NARROWING {
                    let m = 0.5 * (a + b);
                    let wm = across(k, c, m, dir)?;
                    if wm.dot(wa) > 0.0 {
                        a = m;
                        wa = wm;
                    } else {
                        b = m;
                    }
                }
                if let (Some(e), Some(f)) = (ends.get_mut(side), folded.get_mut(side)) {
                    *e = a;
                    *f = true;
                }
                break;
            }
            prev = (s, w);
        }
    }
    let [lo, hi] = ends;
    Ok((hi > lo).then(|| (Extent1d::from_min_max(lo, hi), folded)))
}
