//! (#28775, #28776) The offset net of a surface of revolution, built as one.
//!
//! The offset of a surface of revolution is the revolution of its profile's offset: a point of
//! the profile `c(v) = (x(v), r(v))` (along the axis, from it) moves by `d` along the profile's
//! normal, and the circle it turns on moves with it. Only that plane curve is approximated (the
//! offset of a polynomial or rational curve is not rational): the net turns a cubic B-spline of
//! it on the base's own circles, the same control directions and weights, so along the circles
//! the net is the offset exactly, and its error is the profile's at every turn. Across a joint of
//! the circles (a knot of full multiplicity, where the parametrisation is only `C0`) its normal
//! turns exactly as the base's does: the net's circle rows are the base's, scaled about the axis.
//! A fit of the offset as a general surface keeps no such structure, and its normal can turn at
//! those knots within its error (#22180).
//!
//! The net is certified as any other ([`super::patch_proof`], with the net's weights joined to
//! the base's, [`super::joint_weight`]): the recognition of the base's structure decides only
//! which net is built, never the bound.
//!
//! A smooth pole of the base (the profile leaves the axis square to it) has its offset on the
//! axis: the net's pole row is one point there ([`super::smooth_pole_boundary`]). A sharp pole
//! (the profile meets the axis at an angle `a`) is a regular point of the profile, only its turn
//! degenerates: the profile's offset leaves the axis by `d cos a`, and the net's pole row is that
//! circle (outward the rim of a hole, inward a circle past the axis, the part of the offset that
//! crosses it and is trimmed by its user). Its certificate is the pole patch's
//! ([`super::ErrorForms`], divided once by the vanishing parameter), regular at a sharp pole.

mod joint;

pub(super) use joint::MAX_ORDER;

use super::{
    breakpoints, greville_of, interpolate_1d_held, invalid, joint_meets, judge_patches,
    offset_patches, patch_evals, patches, point_and_normal_in, positive, prove_patches,
    record_bound, sample_tables, sampled_patch_bound, smooth_pole_boundary, span_of, strip_of,
    Binomials, CertifiedOffset, PatchEval, PatchProof, PoleSide, ProofJob, DEGREE,
    MAX_REGULARITY_PATCHES, MAX_ROUNDS, MAX_SPANS, OP,
};
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO};
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, MAX_DERIVATIVE};
use crate::nurbs::srf_basic::{Direction, Surface as Nurb};
use crate::nurbs::srf_tool::p1::insert_knots;
use crate::nurbs::srf_tool::p2::elevate_degree;
use crate::surface::offset_definition::offset_partials;

/// `x > bound` (false when either is NaN).
fn exceeds(x: f64, bound: f64) -> bool {
    x > bound
}

/// The relative distance within which a control point of the base must be the turn of its
/// profile point for the base to be taken as a surface of revolution: a recognition only (the
/// net built is certified against the base itself, whatever it is).
const RECOGNITION: f64 = 1.0e3 * EFF_ZERO;

/// How near a control point of a base must be to the turn of its profile point for the two to be
/// one point: [`RECOGNITION`] at the scale of `extent`, how far the shape reaches, and the
/// rounding of coordinates of magnitude `size`.
pub(crate) fn turn_tolerance(extent: f64, size: f64) -> f64 {
    RECOGNITION * (1.0 + extent) + 64.0 * f64::EPSILON * size
}

/// A base's structure as a surface of revolution, its circles along the first parameter of
/// the net as held (`swapped` when they run along the base's v).
pub(super) struct Revolution {
    /// A point of the axis, and its unit direction.
    origin: Vec3,
    axis: Vec3,
    /// The circles' control directions: the unit circle's control points about the axis (the
    /// first one the profile's direction from it), in the plane square to it.
    dirs: Vec<Vec3>,
    /// The circles' weights, the first one.
    weights: Vec<f64>,
    /// The circles' knots.
    knots: Vec<f64>,
    /// Whether the circles run along the base's v.
    swapped: bool,
    /// Whether the profile starts (ends) on the axis, a pole.
    poles: [bool; 2],
}

/// The base `s` as a surface of revolution, if it is one: rational of degree 2 along one
/// direction whose every control row (column) is one circle chain turned about one axis, the
/// weights the circle's times the profile's, each circle arc's control points
/// `O + x_j Z + r_j E_i`. `None` where it is not.
pub(super) fn recognise(s: &Nurb) -> Option<Revolution> {
    if !s.is_rational() {
        return None;
    }
    let (p, q) = s.degrees();
    for swapped in [false, true] {
        let deg = if swapped { q } else { p };
        if deg != 2 {
            continue;
        }
        let mut t = s.clone();
        if swapped {
            t.swap_uv();
        }
        if let Some(r) = recognise_along_u(&t, swapped) {
            return Some(r);
        }
    }
    None
}

/// [`recognise`] with the circles along `t`'s u.
fn recognise_along_u(t: &Nurb, swapped: bool) -> Option<Revolution> {
    let cpts = t.cpts();
    let n = cpts.len();
    let m = cpts.first()?.len();
    if n < 3 || m < 2 || n % 2 == 0 {
        return None;
    }
    // the circle's knots: clamped, every interior knot double (a chain of arcs)
    let knots = t.u_knots().to_vec();
    if knots.len() != n + 3 {
        return None;
    }
    let interior = knots.get(3..n)?;
    if interior.chunks(2).any(|c| !matches!(c, [a, b] if a == b)) {
        return None;
    }
    let point = |c: &CPoint| -> Option<(Vec3, f64)> {
        (positive(c.w) && c.w.is_finite())
            .then(|| (Vec3::new(c.x / c.w, c.y / c.w, c.z / c.w), c.w))
    };
    let net: Vec<Vec<(Vec3, f64)>> = cpts
        .iter()
        .map(|row| row.iter().map(point).collect::<Option<Vec<_>>>())
        .collect::<Option<_>>()?;
    let size = net
        .iter()
        .flatten()
        .map(|(x, _)| x.x.abs().max(x.y.abs()).max(x.z.abs()))
        .fold(0.0_f64, f64::max);
    let near = RECOGNITION * (1.0 + size);
    // the profile point farthest round its circle: its first arc fixes the axis
    let column = |j: usize| net.iter().map(move |row| row.get(j).copied());
    let spread = |j: usize| -> f64 {
        let first = net.first().and_then(|r| r.get(j)).map(|c| c.0);
        column(j)
            .flatten()
            .map(|(x, _)| first.map_or(0.0, |f| (x - f).length()))
            .fold(0.0, f64::max)
    };
    let widest = (0..m).max_by(|&a, &b| spread(a).total_cmp(&spread(b)))?;
    if !exceeds(spread(widest), near) {
        return None;
    }
    let at = |i: usize, j: usize| net.get(i).and_then(|r| r.get(j)).copied();
    let (a, _) = at(0, widest)?;
    let (mid, _) = at(1, widest)?;
    let (b, _) = at(2, widest)?;
    let axis = (mid - a).cross(b - mid).unitize().ok()?;
    // the centre: on the line from `a` square to its tangent `mid - a`, and square to `b - mid`
    // from `b`
    let inward = axis.cross(mid - a);
    let across = inward.dot(b - mid);
    if !exceeds(across.abs(), near * (b - mid).length()) {
        return None;
    }
    let origin = a + inward * ((b - a).dot(b - mid) / across);
    let radius = (a - origin).length();
    if !exceeds(radius, near) {
        return None;
    }
    // from here on the recognition's tolerance is the shape's own, not the distance of the
    // shape from the world origin's: `near` grows with `size`, so a quarter ellipse far from
    // the origin (axes 10 and 10.01 at 1e8) was within it of a circle, and its turned net could
    // then not converge (the offset refused, the general construction never tried). The first
    // term is the relative tolerance at the scale of the shape's radial extent, its farthest
    // point from the axis: the length along the axis is no part of a circle's shape, and with it
    // the same ellipse extruded from `z = 0` to `1e8` was again within it of a circle (#28777
    // review). The second term is the rounding of coordinates of magnitude `size` (axial ones
    // included) and of their subtraction from the centre, which keeps a genuine circle far from
    // the origin, or long along its axis, recognised
    let extent = net
        .iter()
        .flatten()
        .map(|(x, _)| {
            let from = *x - origin;
            (from - axis * from.dot(axis)).length()
        })
        .fold(0.0_f64, f64::max);
    let near_local = turn_tolerance(extent, size);
    let w0 = at(0, widest)?.1;
    let mut dirs: Vec<Vec3> = (0..n)
        .map(|i| at(i, widest).map(|(x, _)| (x - origin) / radius))
        .collect::<Option<_>>()?;
    let mut weights: Vec<f64> = (0..n)
        .map(|i| at(i, widest).map(|(_, w)| w / w0))
        .collect::<Option<_>>()?;
    // a full turn ends where it starts: its last control is its first, so the offset's seam
    // is closed bit for bit, as the general net closes a seam whose ends differ by rounding
    // (#29345); every point is still held to the turn below
    let (d0, wf) = (*dirs.first()?, *weights.first()?);
    if let (Some(dl), Some(wl)) = (dirs.last_mut(), weights.last_mut()) {
        if (*dl - d0).length() <= near_local / radius && (*wl - wf).abs() <= RECOGNITION * wf {
            *dl = d0;
            *wl = wf;
        }
    }
    // the widest column's turn a circle, which the columns below are only held to repeat
    if !unit_circle_chain(&dirs, &weights, axis, near_local / radius) {
        return None;
    }
    let e0 = *dirs.first()?;
    // every point the turn of its profile point, every weight the circle's times the profile's
    for j in 0..m {
        let (p0, b0) = at(0, j)?;
        let x = (p0 - origin).dot(axis);
        let r = (p0 - origin).dot(e0);
        for (i, (dir, wi)) in dirs.iter().zip(&weights).enumerate() {
            let (pij, wij) = at(i, j)?;
            let turned = origin + axis * x + *dir * r;
            if (pij - turned).length() > near_local || (wij - wi * b0).abs() > RECOGNITION * wij {
                return None;
            }
        }
    }
    // a profile closed on itself (a torus's) is left to the general net, which closes seams
    if net.iter().all(|row| match (row.first(), row.last()) {
        (Some(f), Some(l)) => (f.0 - l.0).length() <= near_local,
        _ => false,
    }) {
        return None;
    }
    // a pole: the profile's end column one point of the base (its radius, taken through the
    // recognised centre, carries that centre's rounding and is not asked)
    let poles = [spread(0) <= near_local, spread(m - 1) <= near_local];
    Some(Revolution {
        origin,
        axis,
        dirs,
        weights,
        knots,
        swapped,
        poles,
    })
}

/// Whether the controls `dirs` (from the centre, in units of the radius) and `weights` of a
/// chain of rational quadratic arcs are arcs of the unit circle square to `axis`, within `tol`
/// (and [`RECOGNITION`] on the weights): each arc's ends on that circle, its middle control
/// point where their tangents meet, and its middle weight the cosine of its half angle,
/// `w1 |d1| = sqrt(w0 w2)` (The NURBS Book, §7.3). A conic arc that fails any of them is not
/// that circle: an ellipse's quarter puts an end off it, a symmetric elliptic arc its middle
/// weight.
fn unit_circle_chain(dirs: &[Vec3], weights: &[f64], axis: Vec3, tol: f64) -> bool {
    let in_plane = |d: Vec3| d.dot(axis).abs() <= tol;
    let on_circle = |d: Vec3| in_plane(d) && (d.length() - 1.0).abs() <= tol;
    // the leg from an end to the middle square to the end's radius
    let tangent =
        |end: Vec3, mid: Vec3| (mid - end).dot(end).abs() <= tol * (1.0 + (mid - end).length());
    dirs.len() % 2 == 1
        && dirs.len() == weights.len()
        && dirs
            .windows(3)
            .step_by(2)
            .zip(weights.windows(3).step_by(2))
            .all(|arc| match arc {
                ([d0, d1, d2], [w0, w1, w2]) => {
                    let ends = (*w0 * *w2).sqrt();
                    on_circle(*d0)
                        && on_circle(*d2)
                        && in_plane(*d1)
                        && tangent(*d0, *d1)
                        && tangent(*d2, *d1)
                        && (*w1 * d1.length() - ends).abs() <= (tol + RECOGNITION) * ends
                }
                _ => false,
            })
}

/// The certified offset of `s` by `d` built as a surface of revolution ([`recognise`]), within
/// `tol` at every parameter, in `s`'s parametrisation; `None` where the general net is built in
/// its place: where `s` is not one, where a pole of it has no offset (neither a common tangent
/// plane nor a regular meridian), and (#28777 review) where the turned construction fails for
/// any other reason than a cancel, as main built the general net for every surface: a failure
/// ([`Refusal::Failed`]), and a base, or the spans its joints hold, over [`MAX_SPANS`] spans or
/// [`MAX_REGULARITY_PATCHES`] patches ([`Refusal::OverBudget`]: [`MAX_SPANS`] does not count
/// the spans the base brings to the general net, which may still build it).
///
/// # Errors
///
/// A cancel or an empty fuel tank.
pub(super) fn revolution_offset(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
) -> Result<Option<CertifiedOffset>> {
    revolution_offset_or_general(k, s, d, tol, Budget::FULL)
}

/// [`revolution_offset`] within `budget`.
///
/// # Errors
///
/// Those of [`revolution_offset`], with `budget` for its.
pub(super) fn revolution_offset_or_general(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
    budget: Budget,
) -> Result<Option<CertifiedOffset>> {
    match turned(k, s, d, tol, budget) {
        Ok(made) => Ok(made),
        Err(Refusal::Failed(_) | Refusal::OverBudget(_)) => Ok(None),
        Err(Refusal::Stopped(e)) => Err(e),
    }
}

/// Why [`turned`] made no net.
#[derive(Debug)]
enum Refusal {
    /// (#28777 review) The base, or the spans its joints hold, is over the budget before a net is
    /// built: every net of this construction would be at least as large, so the general net is
    /// tried in its place (main's path, which does not count the base's own spans).
    OverBudget(#[cfg_attr(not(test), allow(dead_code))] SolidError),
    /// A cancel or an empty fuel tank.
    Stopped(SolidError),
    /// The construction failed otherwise (no certificate within the budget's rounds or spans, a
    /// decomposition or a proof that fails): the general net is tried in its place.
    Failed(#[cfg_attr(not(test), allow(dead_code))] SolidError),
}

impl From<SolidError> for Refusal {
    fn from(e: SolidError) -> Self {
        if e.is_cancelled() || e.is_out_of_fuel() {
            Self::Stopped(e)
        } else {
            Self::Failed(e)
        }
    }
}

impl Refusal {
    /// The error refused with.
    #[cfg(test)]
    fn into_error(self) -> SolidError {
        match self {
            Self::OverBudget(e) | Self::Stopped(e) | Self::Failed(e) => e,
        }
    }
}

/// The rounds and spans [`turned`] may spend before it refuses; the patches
/// of the net are bounded as well, by [`MAX_REGULARITY_PATCHES`].
#[derive(Debug, Clone, Copy)]
pub(super) struct Budget {
    /// The most rounds of sampling, and then of proofs.
    pub rounds: usize,
    /// The most spans along the profile and along the circles.
    pub spans: usize,
}

impl Budget {
    /// [`MAX_ROUNDS`] rounds, [`MAX_SPANS`] spans: the budget of every construction.
    pub const FULL: Self = Self {
        rounds: MAX_ROUNDS,
        spans: MAX_SPANS,
    };
}

/// The turned construction alone within `budget`, refused with [`SolidError::NotConverged`] where
/// it is spent, and with the error of any step that fails, where [`revolution_offset`] builds the
/// general net instead (a test spends a smaller budget on the same path).
///
/// # Errors
///
/// [`SolidError::NotConverged`] where the profile's net is not certified within `tol` in the
/// budget's rounds, its spans or [`MAX_REGULARITY_PATCHES`] patches; a cancel; those of the
/// decompositions and of the net's construction.
#[cfg(test)]
pub(super) fn revolution_offset_within(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
    budget: Budget,
) -> Result<Option<CertifiedOffset>> {
    turned(k, s, d, tol, budget).map_err(Refusal::into_error)
}

/// The turned construction within `budget`, saying why it made no net ([`Refusal`]).
fn turned(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
    budget: Budget,
) -> Result<Option<CertifiedOffset>, Refusal> {
    if !positive(d.abs()) || !positive(tol) {
        return Ok(None);
    }
    let apart = super::poles_apart(s)?;
    let s = apart.as_ref();
    let Some(rev) = recognise(s) else {
        return Ok(None);
    };
    let b = Binomials::new();
    // (#28777 review) the net's spans and patches are at least the base's own (it keeps every
    // breakpoint of the base's and the circles' knots, refinement and holds only add), so a base
    // that is over the budget alone is refused here, before its patches are decomposed. Where it
    // has a pole, the strip beside the pole says first whether the pole has an offset here or the
    // general net is built instead, in work linear in the pole's circle spans
    let (p, q) = s.degrees();
    let base_spans = |knots: &[f64], deg: usize| -> Result<usize> {
        Ok(breakpoints(knots, deg)?.0.len().saturating_sub(1))
    };
    let (base_u, base_v) = (base_spans(s.u_knots(), p)?, base_spans(s.v_knots(), q)?);
    if over_budget(base_u, base_v, budget) {
        return if poles_have_offsets(k, s, &rev, d, tol)? {
            Err(Refusal::OverBudget(not_converged(0)))
        } else {
            Ok(None)
        };
    }
    let (ub, vb, ps) = patches(s)?;
    let evals = patch_evals(&ps);
    // the profile's parameter: the base's v, or its u where the circles run along v
    let (profile_knots, profile_deg) = if rev.swapped {
        (s.u_knots(), s.p())
    } else {
        (s.v_knots(), s.q())
    };
    let (pb, pb_mults) = breakpoints(profile_knots, profile_deg)?;
    let smooth: Vec<bool> = pb_mults
        .iter()
        .zip(1..)
        .map(|(&m, at)| {
            // (#28777 review) a cancel polled at each of the profile's joints
            k.check_cancelled(OP)?;
            if m == profile_deg {
                joint_meets(&ps, rev.swapped, at, d, tol, &b)
            } else {
                Ok(false)
            }
        })
        .collect::<Result<_>>()?;
    // the generator: the base at the circles' start
    let circle_start = rev
        .knots
        .first()
        .copied()
        .ok_or_else(|| invalid("circle knots"))?;
    // the pole rows. A smooth pole's offset is one point on the axis, from the common tangent
    // plane: its column is clamped there. A sharp pole's profile is regular there (only the
    // turn degenerates): its offset is a circle of radius `d cos a` about the axis, its point on
    // the generator the profile's offset along the meridian's limit normal (the pole patch's
    // once-divided form), taken as any other; a pole with neither is not this construction's
    let pole_sides = if rev.swapped {
        [PoleSide::U0, PoleSide::U1]
    } else {
        [PoleSide::V0, PoleSide::V1]
    };
    let profile_ends = [
        profile_knots
            .first()
            .copied()
            .ok_or_else(|| invalid("profile knots"))?,
        profile_knots
            .last()
            .copied()
            .ok_or_else(|| invalid("profile knots"))?,
    ];
    let mut pole_points = [None, None];
    for (((on, side), slot), end) in rev
        .poles
        .iter()
        .zip(pole_sides)
        .zip(&mut pole_points)
        .zip(profile_ends)
    {
        if *on {
            if let Some((pole, n)) = smooth_pole_boundary(k, &ps, side, d, tol)? {
                *slot = Some(pole + n * d);
            } else {
                let (u, v) = if rev.swapped {
                    (end, circle_start)
                } else {
                    (circle_start, end)
                };
                if point_and_normal_in(&ub, &vb, &evals, u, v).is_err() {
                    return Ok(None);
                }
            }
        }
    }
    let e0 = *rev
        .dirs
        .first()
        .ok_or_else(|| invalid("circle directions"))?;
    // The profile's continuity at each interior breakpoint, and the net's degree along it: a
    // profile of degree `p` carries at most `C^(p - 1)` at a knot, the order the net is built to
    // keep (at most [`MAX_ORDER`]); its degree is one more, so that its own inserted knots carry
    // it too, and at least the circles' [`DEGREE`]. At a breakpoint of multiplicity `m < p` the
    // base is `C^(p - m)` (its offset `G^(p - m)`: a plane curve's offset keeps its geometric
    // continuity, [`joint`]); at one of multiplicity `p` it is `G1` where [`joint_meets`] proved
    // its joint tangent continuous, a crease otherwise.
    let target = profile_deg.saturating_sub(1).clamp(1, MAX_ORDER);
    let net_deg = (target + 1).max(DEGREE);
    let joints: Vec<Joint> = pb
        .iter()
        .skip(1)
        .zip(pb_mults.iter().zip(&smooth))
        .map(|(&t, (&m, &tangent))| {
            k.check_cancelled(OP)?;
            let order = match profile_deg.checked_sub(m) {
                Some(c) if c > 0 => c.min(target),
                Some(0) if tangent => 1,
                _ => {
                    return Err(invalid(
                        "a crease inside the face: its offset is not one surface",
                    ))
                }
            };
            let [before, after] = profile_jets(s, &rev, e0, circle_start, t, d, order)?;
            Ok(Joint {
                at: t,
                order,
                sides: joint::one_jet(&before, &after, order)?,
            })
        })
        .collect::<Result<_>>()?;
    // (#28777 review) the holds' spans are mandatory too: the net's knots without any refinement
    // are the base's with the knots each span's two joints need ([`profile_net_knots`]), and every
    // later net holds them, so counted before the profile is interpolated and a net is built
    let circle_spans = if rev.swapped { base_v } else { base_u };
    let held_knots = profile_net_knots(&pb, &joints, net_deg, &[])?;
    let held_spans = breakpoints(&held_knots, net_deg)?.0.len().saturating_sub(1);
    if over_budget(circle_spans, held_spans, budget) {
        return Err(Refusal::OverBudget(not_converged(0)));
    }
    let mut extra_profile: Vec<f64> = Vec::new();
    let mut extra_circle: Vec<f64> = Vec::new();
    // The knots are first refined by sampling the exact offset on each patch
    // ([`sampled_patch_bound`], a fraction of a proof's cost), along the profile only: along its
    // circles the net is the offset exactly. The net sampling settles is then proved, and refined
    // by its proofs where it is not within `tol`. Sampling decides only which net is proved, never
    // its bound; where a sample fails or sampling spends its budget, the proofs start again from
    // the base's own knots, as they did without it.
    let mut sampling = true;
    let (mut sampled_rounds, mut proved_rounds) = (0, 0);
    loop {
        if sampling && sampled_rounds == budget.rounds {
            sampling = false;
            extra_profile.clear();
            extra_circle.clear();
        }
        if !sampling && proved_rounds == budget.rounds {
            break;
        }
        k.check_cancelled(OP)?;
        let kp = profile_net_knots(&pb, &joints, net_deg, &extra_profile)?;
        let gp = greville_of(&kp, net_deg);
        let last = gp.len().saturating_sub(1);
        // the profile's offset at the Greville abscissae, as (along the axis, from it, 0)
        let mut values = Vec::with_capacity(gp.len());
        for (j, &t) in gp.iter().enumerate() {
            // (#28777 review) a cancel polled at each Greville point: a profile of thousands
            // of spans evaluates as many exact offsets a round
            k.check_cancelled(OP)?;
            let clamp = match j {
                0 => pole_points[0],
                _ if j == last => pole_points[1],
                _ => None,
            };
            let at = if let Some(q) = clamp {
                q
            } else {
                let (u, v) = if rev.swapped {
                    (t, circle_start)
                } else {
                    (circle_start, t)
                };
                let (point, n) = point_and_normal_in(&ub, &vb, &evals, u, v)?;
                point + n * d
            };
            let rel = at - rev.origin;
            let r = if clamp.is_some() { 0.0 } else { rel.dot(e0) };
            values.push(Vec3::new(rel.dot(rev.axis), r, 0.0));
        }
        let held = joint_rows(&kp, &joints, net_deg)?;
        let mut profile = interpolate_1d_held(net_deg, &kp, &gp, &values, &held)?;
        // a pole's control point on the axis exactly, the circle rows on it one point
        for (on, end) in pole_points.iter().zip([0, profile.len().saturating_sub(1)]) {
            if let (Some(_), Some(c), Some(v)) = (on, profile.get_mut(end), values.get(end)) {
                *c = *v;
            }
        }
        let g = turned_net(&rev, &profile, net_deg, &kp, &extra_circle, pole_points)?;
        // certify it as any net, against the base
        let (gub, _) = breakpoints(g.u_knots(), g.p())?;
        let (gvb, _) = breakpoints(g.v_knots(), g.q())?;
        // the budget counts every span of the net, the base's and the ones its joints hold as
        // well as the ones refinement adds, before a patch of it is built, and so does their
        // product, the patches the net holds ([`MAX_REGULARITY_PATCHES`], as the regularity
        // test's): sampling past either starts the proofs from the base's own knots, the proofs
        // past it refuse
        if over_budget(
            gub.len().saturating_sub(1),
            gvb.len().saturating_sub(1),
            budget,
        ) {
            if sampling {
                sampling = false;
                extra_profile.clear();
                extra_circle.clear();
                continue;
            }
            break;
        }
        let gpatches = offset_patches(&g)?;
        // the patches to prove, row by row, each row's cancel check where a loop proving them
        // makes it; a malformed net that stops the walk is met after the proofs of the patches
        // before it, as a loop would meet it, a cancel at once
        let mut jobs: Vec<ProofJob<'_>> = Vec::new();
        let mut walk = Ok(());
        'rows: for (iu, row) in gpatches.iter().enumerate() {
            let (Some(&a), Some(&bb)) = (gub.get(iu), gub.get(iu + 1)) else {
                walk = Err(invalid("offset u breakpoint"));
                break;
            };
            // a cancel stops here: no queued proof is run for an operation no one waits for
            k.check_cancelled(OP)?;
            for (iv, gpatch) in row.iter().enumerate() {
                let (Some(&c), Some(&e)) = (gvb.get(iv), gvb.get(iv + 1)) else {
                    walk = Err(invalid("offset v breakpoint"));
                    break 'rows;
                };
                let (um, vm) = (0.5 * (a + bb), 0.5 * (c + e));
                let Some(spatch) = ps
                    .get(span_of(&ub, um))
                    .and_then(|r| r.get(span_of(&vb, vm)))
                else {
                    walk = Err(invalid("no base patch under an offset patch"));
                    break 'rows;
                };
                jobs.push(ProofJob {
                    spatch,
                    sub: [a, bb, c, e],
                    gpatch,
                    mid: (um, vm),
                });
            }
        }
        if sampling {
            sampled_rounds += 1;
            let tables = sample_tables(gpatches.iter().flatten());
            let judged = match judge_patches(k, &jobs, |j| {
                sampled_patch_bound(&ub, &vb, &evals, j.sub, j.gpatch, d, tol, j.mid, &tables)
                    .map(|(bound, _)| (bound, j.mid))
            }) {
                Ok(judged) => Some(judged),
                Err(e) if e.is_cancelled() || e.is_out_of_fuel() => {
                    return Err(Refusal::Stopped(e))
                }
                Err(_) => None,
            };
            walk?;
            k.check_cancelled(OP)?;
            let Some(judged) = judged else {
                // a sample failed: the proofs decide from the base's own knots
                sampling = false;
                extra_profile.clear();
                extra_circle.clear();
                continue;
            };
            let mut worst: f64 = 0.0;
            let mut add: Vec<f64> = Vec::new();
            for (bound, (um, vm)) in judged {
                worst = worst.max(bound);
                if bound > tol {
                    add.push(if rev.swapped { um } else { vm });
                }
            }
            if worst <= tol {
                // settled: this net is proved next
                sampling = false;
                continue;
            }
            add.sort_by(f64::total_cmp);
            add.dedup();
            add.retain(|x| !extra_profile.contains(x));
            extra_profile.extend(add);
            extra_profile.sort_by(f64::total_cmp);
            if extra_profile.len() > budget.spans {
                sampling = false;
                extra_profile.clear();
                extra_circle.clear();
            }
            continue;
        }
        proved_rounds += 1;
        let proofs: Vec<PatchProof> = prove_patches(k, &jobs, d, tol, &b)?;
        walk?;
        // a cancel that came while the proofs ran (they take no kernel) is met before the net
        // is accepted
        k.check_cancelled(OP)?;
        let mut worst: f64 = 0.0;
        let mut splits: [Vec<f64>; 2] = [Vec::new(), Vec::new()];
        for proof in &proofs {
            for (dir, split) in splits.iter_mut().zip(proof.splits) {
                dir.extend(split);
            }
            worst = worst.max(proof.bound);
        }
        if worst <= tol {
            let record_bound =
                record_bound(k, &ub, &vb, &ps, &gub, &gvb, &gpatches, &proofs, d, &b)?;
            return Ok(Some(CertifiedOffset {
                surface: g,
                bound: worst,
                record_bound,
                circle_joints: true,
            }));
        }
        // the splits, in the base's u and v, to the profile's and the circles' parameters
        let [su, sv] = splits;
        let (to_profile, to_circle) = if rev.swapped { (su, sv) } else { (sv, su) };
        for (extra, mut add) in [
            (&mut extra_profile, to_profile),
            (&mut extra_circle, to_circle),
        ] {
            add.sort_by(f64::total_cmp);
            add.dedup();
            add.retain(|x| !extra.contains(x));
            extra.extend(add);
            extra.sort_by(f64::total_cmp);
        }
        if extra_profile.len() > budget.spans || extra_circle.len() > budget.spans {
            break;
        }
    }
    // (#28777 review) not certified within the budget: [`revolution_offset`] builds the general
    // net in its place, as main did
    Err(Refusal::Failed(not_converged(proved_rounds)))
}

/// Whether every pole of `rev` has an offset in this construction: a common tangent plane
/// ([`smooth_pole_boundary`]) or a meridian regular at the circles' start, read from the strip of
/// `s` beside the pole alone ([`strip_of`], which polls the cancel token), as
/// [`turned`] reads it from the patches of a base within its budget.
///
/// # Errors
///
/// A cancel; those of the strip's decomposition and arithmetic.
fn poles_have_offsets(k: &Kernel, s: &Nurb, rev: &Revolution, d: f64, tol: f64) -> Result<bool> {
    let sides = if rev.swapped {
        [PoleSide::U0, PoleSide::U1]
    } else {
        [PoleSide::V0, PoleSide::V1]
    };
    let end = |knots: &[f64]| match (knots.first(), knots.last()) {
        (Some(&lo), Some(&hi)) => Ok([lo, hi]),
        _ => Err(invalid("no knots")),
    };
    let ([u0, u1], [v0, v1]) = (end(s.u_knots())?, end(s.v_knots())?);
    for (on, side) in rev.poles.iter().zip(sides) {
        if !*on {
            continue;
        }
        let Some(strip) = strip_of(k, s, [u0, u1, v0, v1], side)? else {
            return Ok(false);
        };
        if smooth_pole_boundary(k, &strip, side, d, tol)?.is_some() {
            continue;
        }
        let (u, v) = match side {
            PoleSide::U0 | PoleSide::V0 => (u0, v0),
            PoleSide::U1 => (u1, v0),
            PoleSide::V1 => (u0, v1),
        };
        let regular = strip
            .first()
            .and_then(|row| row.first())
            .is_some_and(|patch| PatchEval::of(patch).point_and_normal(u, v).is_ok());
        if !regular {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a net of `u_spans` by `v_spans` spans is over `budget`: either count is past its
/// spans, or their product, the patches the net holds, past [`MAX_REGULARITY_PATCHES`] (as the
/// regularity test's).
fn over_budget(u_spans: usize, v_spans: usize, budget: Budget) -> bool {
    u_spans.max(v_spans) > budget.spans || u_spans.saturating_mul(v_spans) > MAX_REGULARITY_PATCHES
}

/// The refusal after `proved_rounds` rounds of proofs.
fn not_converged(proved_rounds: usize) -> SolidError {
    SolidError::NotConverged {
        operation: OP,
        iterations: u32::try_from(proved_rounds).unwrap_or(u32::MAX),
    }
}

/// An interior breakpoint of the profile, where the net is only `C0` in the profile's parameter
/// (a knot of its full multiplicity) and holds the exact offset's one-sided derivatives up to the
/// order of continuity the profile carries there, rebuilt on one jet ([`joint::one_jet`]): in
/// the profile's coordinates `(along the axis, from it, 0)`, the point and its derivatives on
/// the span ending at the knot (`sides[0]`) and on the one starting there (`sides[1]`).
#[derive(Debug, Clone)]
struct Joint {
    at: f64,
    order: usize,
    sides: [Vec<Vec3>; 2],
}

/// The exact offset `O = S + d n` of the base `s` turned as `rev`, on the generator (the circles'
/// parameter `circle_start`, where the profile runs in the plane of the axis and `e0`), at the
/// profile's parameter `t`: its point and its derivatives along the profile up to `order` on
/// the span ending at `t` and on the one starting there, in the profile's coordinates. They are
/// [`offset_partials`]' (Leibniz's rule on `S_u x S_v`, a rational base's partials by the
/// rational rule), from the base's partials one order higher: the one place the order is bounded
/// by the evaluation's [`MAX_DERIVATIVE`] (a `G4` hold would take the base's fifth derivatives).
///
/// # Errors
///
/// Invalid for an order past what the evaluation gives; those of the evaluations.
fn profile_jets(
    s: &Nurb,
    rev: &Revolution,
    e0: Vec3,
    circle_start: f64,
    t: f64,
    d: f64,
    order: usize,
) -> Result<[Vec<Vec3>; 2]> {
    if order + 1 > MAX_DERIVATIVE {
        return Err(invalid(
            "a profile joint's order past the base's derivatives",
        ));
    }
    let to_profile = |v: Vec3| Vec3::new(v.dot(rev.axis), v.dot(e0), 0.0);
    let (pu, pv) = if rev.swapped { (order, 0) } else { (0, order) };
    let mut sides = [Vec::new(), Vec::new()];
    // (a side names the span a knot is read in: `Side::Right` the one ending at it, before the
    // joint, `Side::Left` the one starting at it, after; the circles start the domain, their
    // side the span starting there)
    for (side, slot) in [Side::Right, Side::Left].into_iter().zip(&mut sides) {
        let (u, v, ufl, vfl) = if rev.swapped {
            (t, circle_start, side, Side::Left)
        } else {
            (circle_start, t, Side::Left, side)
        };
        let base = s.derivs(u, v, ufl, vfl, false, pu + 1, pv + 1)?;
        let o = offset_partials(&base, d, (pu, pv))?;
        // flat, `[p][q]` at `p (pv + 1) + q`: along the profile
        *slot = (0..=order)
            .map(|r| {
                let at = if rev.swapped { r * (pv + 1) } else { r };
                o.get(at).map(|&x| {
                    if r == 0 {
                        to_profile(x - rev.origin)
                    } else {
                        to_profile(x)
                    }
                })
            })
            .collect::<Option<_>>()
            .ok_or_else(|| invalid("a profile joint's partials"))?;
    }
    Ok(sides)
}

/// The knots of the net along the profile, of degree `deg`: each of `joints` `deg` times, the
/// inserted `extra` knots once, and in each of the base's spans between two breakpoints
/// (`breaks`) as many evenly spaced simple knots as its two joints' held control points need to
/// leave one free between them: the span's `deg + 1 + e` control points, from one joint's point
/// to the next one's, at least `o_0 + o_1 + 3` (`o` the joints' orders, none at the domain's
/// ends).
///
/// # Errors
///
/// Invalid where there are no breakpoints or a joint is not one of them.
fn profile_net_knots(
    breaks: &[f64],
    joints: &[Joint],
    deg: usize,
    extra: &[f64],
) -> Result<Vec<f64>> {
    let (Some(&lo), Some(&hi)) = (breaks.first(), breaks.last()) else {
        return Err(invalid("no breakpoints"));
    };
    let order_at = |x: f64| joints.iter().find(|j| j.at == x).map_or(0, |j| j.order);
    let mut interior: Vec<(f64, usize)> = joints.iter().map(|j| (j.at, deg)).collect();
    for (&a, &b) in breaks.iter().zip(breaks.iter().skip(1)) {
        let room = (order_at(a) + order_at(b) + 3).saturating_sub(deg + 1);
        #[allow(clippy::cast_precision_loss)] // a handful of knots
        let step = (b - a) / (room + 1) as f64;
        #[allow(clippy::cast_precision_loss)]
        interior.extend((1..=room).map(|e| (a + step * e as f64, 1)));
    }
    interior.extend(
        extra
            .iter()
            .filter(|x| !interior.iter().any(|(y, _)| y == *x))
            .map(|&x| (x, 1))
            .collect::<Vec<_>>(),
    );
    interior.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut k = vec![lo; deg + 1];
    for (x, m) in interior {
        k.extend(core::iter::repeat_n(x, m));
    }
    k.extend(core::iter::repeat_n(hi, deg + 1));
    Ok(k)
}

/// The profile's held control points on the knots `kp` of degree `deg`
/// ([`interpolate_1d_held`]): at each of `joints` (its knot `deg` times at `kp[i + 1 ..= i + deg]`)
/// the control points `P_(i - r)` and `P_(i + r)`, `r = 0 ..= order`, that give the net the
/// joint's derivatives on its two sides ([`joint::held_before`], [`joint::held_after`]).
///
/// # Errors
///
/// Invalid where a joint is not a knot of `kp` `deg` times, or two joints' held points meet.
fn joint_rows(kp: &[f64], joints: &[Joint], deg: usize) -> Result<Vec<Option<Vec3>>> {
    let n = kp.len().saturating_sub(deg + 1);
    let mut held = vec![None; n];
    for joint in joints {
        let first = kp
            .iter()
            .position(|&x| x == joint.at)
            .ok_or_else(|| invalid("a profile joint is not a knot"))?;
        let i = first
            .checked_sub(1)
            .ok_or_else(|| invalid("a profile joint at the start"))?;
        let [before, after] = &joint.sides;
        let points = joint::held_before(kp, deg, first, before)?
            .into_iter()
            .enumerate()
            .map(|(r, p)| (i.checked_sub(r), p))
            .chain(
                joint::held_after(kp, deg, first, after)?
                    .into_iter()
                    .enumerate()
                    .skip(1)
                    .map(|(r, p)| (Some(i + r), p)),
            );
        for (j, p) in points {
            let slot = j
                .and_then(|j| held.get_mut(j))
                .ok_or_else(|| invalid("a profile joint's control points"))?;
            if slot.is_some() {
                return Err(invalid("two profile joints hold one control point"));
            }
            *slot = Some(p);
        }
    }
    Ok(held)
}

/// The net turning the degree-`deg` `profile` (control points `(x, r, 0)`: along the axis, from
/// it; knots `kp`) on `rev`'s circles: the control point of circle `i` and profile point `j` is
/// `O + x_j Z + r_j E_i`, weighted by the circle's `w_i`; then raised to degree [`DEGREE`] along
/// the circles (exact) and refined there at `extra` (exact), in the base's orientation. A pole
/// of `poles` (the profile's start, end) is its column's one point on every circle.
///
/// # Errors
///
/// Those of the net's construction, its degree elevation and knot insertion.
fn turned_net(
    rev: &Revolution,
    profile: &[Vec3],
    deg: usize,
    kp: &[f64],
    extra: &[f64],
    poles: [Option<Vec3>; 2],
) -> Result<Nurb> {
    let rows: Vec<Vec<CPoint>> = rev
        .dirs
        .iter()
        .zip(&rev.weights)
        .map(|(dir, &w)| {
            profile
                .iter()
                .map(|c| {
                    let x = rev.origin + rev.axis * c.x + *dir * c.y;
                    CPoint::new(x.x * w, x.y * w, x.z * w, w)
                })
                .collect()
        })
        .collect();
    let net = Nurb::new(rows, 2, deg, rev.knots.clone(), kp.to_vec())?;
    let mut net = elevate_degree(&net, DEGREE - 2, Direction::U)?;
    if !extra.is_empty() {
        net = insert_knots(&net, extra, Direction::U)?;
    }
    // a pole column is the offset's pole itself on every circle, not its turn about the
    // recognised axis (which carries that axis's rounding): one point, its weight the row's
    if poles.iter().any(Option::is_some) {
        let mut rows = net.cpts();
        for row in &mut rows {
            let last = row.len().saturating_sub(1);
            for (q, j) in poles.iter().zip([0, last]) {
                if let (Some(q), Some(c)) = (q, row.get_mut(j)) {
                    *c = CPoint::new(q.x * c.w, q.y * c.w, q.z * c.w, c.w);
                }
            }
        }
        let (u, v) = (net.u_knots().to_vec(), net.v_knots().to_vec());
        net.set_cpts_and_knots(rows, u, v)?;
    }
    if rev.swapped {
        net.swap_uv();
    }
    Ok(net)
}
