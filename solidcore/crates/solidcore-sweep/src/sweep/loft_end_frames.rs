//! The frames a loft's end leaves act on: what the loft with no end condition does at a point
//! of an end section (its leaving direction and speed, the section's tangent, its plane's
//! normal towards the loft and its outward normal), read off the free skin the leaves are
//! measured against, for an application to draw them.
//!
//! Upstream: none (not in SMLib). The skin is `crate::sweep::api_surfaces`'s, so the frames sit
//! in this crate, above the kernel's `sweep::skin_ends`, whose angle frame ([`AngleFrame`]) they
//! read the normal and the winding with.
//!
//! | Rust                | Upstream |
//! |---------------------|----------|
//! | [`EndAt`], [`EndFrame`], [`loft_end_frames`] | (none) |
//!
//! Deviations: none (new code). Each search is of a fixed number of samples and refinement steps
//! per knot span.

use crate::curve::curve::Curve as KCurve;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, MODEL_TOL, NOW};
use crate::nurbs::srf_basic::Surface;
use crate::sweep::skin_ends::{span_swept, AngleFrame, SkinEnd, SkinStarts};
use crate::{Result, SolidError};

const OP_FRAMES: &str = "sweep::skin_ends::loft_end_frames";

/// A point of a loft's end section as its curves are given to the loft: the curve (its index
/// among that section's curves) and the fraction of that curve's own parameter range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndAt {
    /// The curve, an index among the end section's curves.
    pub curve: usize,
    /// The fraction of the curve's parameter range, in [0, 1].
    pub fraction: f64,
}

/// What a loft with no end condition does at a point of an end section: what a [`Leave`](crate::sweep::skin_ends::Leave)
/// turns and scales there ([`loft_end_frames`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndFrame {
    /// The point, on the skin.
    pub foot: Vec3,
    /// The unit direction the skin leaves the section in, into the loft: its derivative across
    /// the section (`D0`), negated at the last section, where the derivative points out.
    pub leaving: Vec3,
    /// The derivative's length, per the whole parameter range across the sections.
    pub speed: f64,
    /// The section's unit tangent there, along the skin's parameter along the section.
    pub tangent: Vec3,
    /// The section plane's unit normal towards the loft (the side the skin leaves to, summed
    /// over the section's control points); `None` where the section does not lie in a plane
    /// or the skin leaves along it, where an angle is refused
    /// ([`LoftEndAngleOffPlane`](crate::error::sweep::SweepFailure::LoftEndAngleOffPlane),
    /// [`LoftEndTurnedFlat`](crate::error::sweep::SweepFailure::LoftEndTurnedFlat)).
    pub normal: Option<Vec3>,
    /// The section's outward unit normal in its plane there (from the winding about `normal`
    /// for a closed section, `tangent × normal` for an open one); `None` with `normal`.
    pub outward: Option<Vec3>,
}

/// One end of the skin as [`loft_end_frames`] reads it: a face's NURB at the end and the
/// face's range along the section.
struct EndPatch<'a> {
    nurb: &'a Surface,
    v: (f64, f64),
}

/// The frames at `at` of the skin with no end condition through the profiles of `curves`
/// (`curves_in_each_profile` curves each), `degree` across them, `cap_ends` as
/// [`crate::sweep::api_surfaces::create_skin_primitive`] takes them: the skin a [`Leave`](crate::sweep::skin_ends::Leave)
/// measures against (the kernel's `skin_leaving`). `at[0]` is on the first profile, `at[1]` on the last.
/// The given point is found on the skin's end iso-line (the nearest point, by a sampled
/// golden-section search on each knot span of each side face's NURB there), and the frame is
/// the skin's exact evaluation there. The sections are spaced as
/// `starts` says ([`SkinStarts::homogeneous_spacing`], [`SkinStarts::section_params`]) and
/// matched, whatever `starts` says of it.
///
/// # Errors
///
/// `InvalidInput` for fewer than two profiles, a point whose curve is not one of its
/// profile's or whose fraction is not in [0, 1], a point the skin's end does not pass within
/// `MODEL_TOL` (relative to its size) of, and a skin with no derivative along or across the
/// section there; those of the curve evaluations and of the skin.
pub fn loft_end_frames(
    k: &mut Kernel,
    curves_in_each_profile: &[usize],
    curves: &[Option<&KCurve>],
    degree: usize,
    cap_ends: bool,
    at: [EndAt; 2],
    starts: SkinStarts,
) -> Result<[EndFrame; 2]> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP_FRAMES, reason);
    let last = curves_in_each_profile
        .len()
        .checked_sub(1)
        .filter(|l| *l >= 1)
        .ok_or_else(|| bad("a loft needs two sections"))?;
    // Each end's given point, and whether its profile closes.
    let mut given: Vec<(Vec3, bool)> = Vec::new();
    let [first_at, last_at] = at;
    for (profile, place) in [(0, first_at), (last, last_at)] {
        let count = curves_in_each_profile.get(profile).copied().unwrap_or(0);
        let first = curves_in_each_profile
            .iter()
            .take(profile)
            .try_fold(0usize, |a, n| a.checked_add(*n))
            .ok_or_else(|| bad("too many profile curves"))?;
        if place.curve >= count || !(0.0..=1.0).contains(&place.fraction) {
            return Err(bad("a loft end's point is not on its section"));
        }
        let curve = |i: usize| -> Result<&KCurve> {
            curves
                .get(first + i)
                .copied()
                .flatten()
                .ok_or_else(|| bad("a loft end's point is not on its section"))
        };
        let on = curve(place.curve)?;
        let foot = on.evaluate_point(k, on.natural_interval().evaluate(place.fraction))?;
        let (head, tail) = (curve(0)?, curve(count - 1)?);
        let start = head.evaluate_point(k, head.natural_interval().min())?;
        let end = tail.evaluate_point(k, tail.natural_interval().max())?;
        given.push((
            foot,
            (start - end).length() <= MODEL_TOL.max(1e-9 * start.length()),
        ));
    }
    // The skin of matched sections, as a leave conditions it: starts kept.
    let skin = crate::sweep::api_surfaces::create_skin_primitive_with_ends(
        k,
        curves_in_each_profile,
        curves,
        degree,
        cap_ends,
        [SkinEnd::Free; 2],
        SkinStarts {
            matched: true,
            ..starts
        },
    )?;
    let kernel: &Kernel = k;
    // The side faces' domains, and the skin's range across the sections.
    let mut faces = Vec::new();
    let (mut u_min, mut u_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for &f in &skin.side_faces {
        let domain = crate::topology::face::p2::uv_domain(&skin.brep, f)?;
        u_min = u_min.min(domain.min().x);
        u_max = u_max.max(domain.max().x);
        let Some(surface) = crate::topology::face::p2::surface(&skin.brep, f)? else {
            continue;
        };
        let kind = surface.kind_with_nurb(kernel)?;
        if let crate::surface::surface::SurfaceKind::BSpline(b) = kind {
            if let Some(nurb) = b.gw_nurb() {
                faces.push((domain, nurb));
            }
        }
    }
    let range = u_max - u_min;
    if !(range > 0.0 && range.is_finite()) {
        return Err(bad("the loft has no range across its sections"));
    }
    let mut out = Vec::new();
    for (end, &(foot, closed)) in given.iter().enumerate() {
        let (u, side, sign) = if end == 0 {
            (u_min, Side::Left, 1.0)
        } else {
            (u_max, Side::Right, -1.0)
        };
        let patches: Vec<EndPatch> = faces
            .iter()
            .filter(|(d, _)| {
                let edge = if end == 0 { d.min().x } else { d.max().x };
                (edge - u).abs() <= crate::math::EFF_ZERO_SQRT
            })
            .map(|(d, nurb)| EndPatch {
                nurb,
                v: (d.min().y, d.max().y),
            })
            .collect();
        out.push(end_frame(&patches, u, side, sign, foot, closed, range)?);
    }
    match <[EndFrame; 2]>::try_from(out) {
        Ok(frames) => Ok(frames),
        Err(_) => Err(bad("a loft has two ends")),
    }
}

/// The parameter along the section of the point of `nurb`'s iso-line at `u` (from `side`)
/// nearest `p` within `v`, and how far it is: the nearest of nine points on each knot span,
/// then a golden-section search beside it.
fn nearest_on_end(
    nurb: &Surface,
    u: f64,
    side: Side,
    v: (f64, f64),
    p: Vec3,
) -> Option<(f64, f64)> {
    let gap = |t: f64| -> f64 {
        nurb.eval(u, t, side, Side::Left)
            .map_or(f64::INFINITY, |q| (q - p).length())
    };
    let mut breaks = vec![v.0];
    breaks.extend(
        nurb.v_knots()
            .iter()
            .copied()
            .filter(|t| *t > v.0 && *t < v.1),
    );
    breaks.push(v.1);
    breaks.dedup();
    let mut best: Option<(f64, f64, f64)> = None;
    for pair in breaks.windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let step = (b - a) / 8.0;
        for i in 0..=8 {
            let t = a + step * f64::from(i);
            let d = gap(t);
            if best.is_none_or(|x| d < x.1) {
                best = Some((t, d, step));
            }
        }
    }
    let (t, _, step) = best?;
    let (mut lo, mut hi) = ((t - step).max(v.0), (t + step).min(v.1));
    let g = 0.5 * (5f64.sqrt() - 1.0);
    for _ in 0..80 {
        let (x, y) = (hi - g * (hi - lo), lo + g * (hi - lo));
        if gap(x) < gap(y) {
            hi = y;
        } else {
            lo = x;
        }
    }
    let t = 0.5 * (lo + hi);
    let d = gap(t);
    d.is_finite().then_some((t, d))
}

/// The frame at the end `u` of the skin (its end patches `patches`, read from `side`; `sign`
/// 1 at the first section and -1 at the last) at its point nearest `foot`, `closed` whether
/// the section closes, `range` the skin's parameter range across the sections.
fn end_frame(
    patches: &[EndPatch],
    u: f64,
    side: Side,
    sign: f64,
    foot: Vec3,
    closed: bool,
    range: f64,
) -> Result<EndFrame> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP_FRAMES, reason);
    let mut best: Option<(usize, f64, f64)> = None;
    for (i, patch) in patches.iter().enumerate() {
        if let Some((v, d)) = nearest_on_end(patch.nurb, u, side, patch.v, foot) {
            if best.is_none_or(|b| d < b.2) {
                best = Some((i, v, d));
            }
        }
    }
    let (i, v, d) = best.ok_or_else(|| bad("a loft end's point is not on its section"))?;
    let tolerance = MODEL_TOL.max(1e-9 * foot.length());
    if d.is_nan() || d > tolerance {
        return Err(bad("a loft end's point is not on its section"));
    }
    let patch = patches
        .get(i)
        .ok_or_else(|| bad("a loft end's point is not on its section"))?;
    let v_last = patch.nurb.v_knots().last().copied().unwrap_or(v);
    let v_side = if v >= v_last { Side::Right } else { Side::Left };
    let sd = patch.nurb.derivs(u, v, side, v_side, false, 1, 1)?;
    let at = |i: usize, j: usize| sd.get(i).and_then(|r| r.get(j)).copied();
    let (Some(point), Some(across), Some(along)) = (at(0, 0), at(1, 0), at(0, 1)) else {
        return Err(bad("the loft has no derivative at an end's point"));
    };
    let (speed, leaving) = (across * sign)
        .length_and_unit()
        .ok_or_else(|| bad("the loft has no derivative across an end's section"))?;
    let tangent = along
        .unitize()
        .map_err(|_| bad("the loft has no derivative along an end's section"))?;
    // The section's plane and the side the skin leaves to, from the end rows of the patches'
    // control nets: today's derivative across the section at each control point, as the
    // angle rule reads it.
    let mut points = Vec::new();
    let mut leaves = Vec::new();
    for patch in patches {
        let n = patch.nurb.n();
        let knots = patch.nurb.u_knots();
        let (u0, un) = knots
            .first()
            .zip(knots.last())
            .map_or((u, u), |(a, b)| (*a, *b));
        let (edge, next) = if (u - u0).abs() <= (u - un).abs() {
            (0, 1)
        } else {
            (n, n.saturating_sub(1))
        };
        let (Ok(row), Ok(beside)) = (patch.nurb.row(edge), patch.nurb.row(next)) else {
            continue;
        };
        for (p, q) in row.iter().zip(beside) {
            let (at, w) = (p.to_euclid(), if p.w == NOW { 1.0 } else { p.w });
            // Into the loft: from the end row to the row beside it.
            let l = CPoint::diff(*q, *p);
            let l3 = Vec3::new(l.x, l.y, l.z);
            points.push(at);
            leaves.push(if l.w == NOW {
                l3
            } else {
                (l3 - at * l.w) * (1.0 / w)
            });
        }
    }
    // Twice the area the section sweeps about a normal, along the skin's parameter, as the
    // build's frame measures it (`span_swept`).
    let swept = |n: Vec3| -> Option<f64> {
        let mut area = 0.0;
        let origin = points.first().copied().unwrap_or(point);
        for patch in patches {
            let (v0, v1) = patch.v;
            let mut knots = vec![v0];
            knots.extend(
                patch
                    .nurb
                    .v_knots()
                    .iter()
                    .copied()
                    .filter(|t| *t > v0 && *t < v1),
            );
            knots.push(v1);
            for pair in knots.windows(2) {
                let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                    continue;
                };
                if a.is_nan() || b.is_nan() || b <= a {
                    continue;
                }
                area += span_swept(origin, n, a, b, |t| {
                    let d = patch
                        .nurb
                        .derivs(u, t, side, Side::Left, false, 0, 1)
                        .ok()?;
                    let row = d.first()?;
                    Some((*row.first()?, *row.get(1)?))
                })?;
            }
        }
        area.is_finite().then_some(area)
    };
    let frame = AngleFrame::of(&points, &leaves, closed, swept).ok();
    Ok(EndFrame {
        foot: point,
        leaving,
        speed: speed * range,
        tangent,
        normal: frame.as_ref().map(|f| f.n),
        outward: frame
            .as_ref()
            .and_then(|f| f.outward(tangent).unitize().ok()),
    })
}
