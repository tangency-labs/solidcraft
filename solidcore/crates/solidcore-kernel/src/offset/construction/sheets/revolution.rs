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

use super::{
    breakpoints, greville, interpolate_1d_held, invalid, joint_meets, offset_knots, offset_patches,
    judge_patches, patch_evals, patches, point_and_normal_in, positive, prove_patches, record_bound,
    sampled_patch_bound,
    smooth_pole_boundary, span_of, Binomials, CertifiedOffset, PatchProof, PoleSide, ProofJob, DEGREE,
    MAX_ROUNDS, MAX_SPANS, OP,
};
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO};
use crate::nurbs::knots::Side;
use crate::nurbs::math::CPoint;
use crate::nurbs::srf_adv::p2::eval_pt_normal_deriv;
use crate::nurbs::srf_basic::{Direction, Surface as Nurb};
use crate::nurbs::srf_tool::p1::insert_knots;
use crate::nurbs::srf_tool::p2::elevate_degree;

/// `x > bound` (false when either is NaN).
fn exceeds(x: f64, bound: f64) -> bool {
    x > bound
}

/// The relative distance within which a control point of the base must be the turn of its
/// profile point for the base to be taken as a surface of revolution: a recognition only (the
/// net built is certified against the base itself, whatever it is).
const RECOGNITION: f64 = 1.0e3 * EFF_ZERO;

/// A base's structure as a surface of revolution, its circles along the first parameter of
/// the net as held (`swapped` when they run along the base's v).
struct Revolution {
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
fn recognise(s: &Nurb) -> Option<Revolution> {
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
        (positive(c.w) && c.w.is_finite()).then(|| (Vec3::new(c.x / c.w, c.y / c.w, c.z / c.w), c.w))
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
    let w0 = at(0, widest)?.1;
    let dirs: Vec<Vec3> = (0..n)
        .map(|i| at(i, widest).map(|(x, _)| (x - origin) / radius))
        .collect::<Option<_>>()?;
    let weights: Vec<f64> = (0..n).map(|i| at(i, widest).map(|(_, w)| w / w0)).collect::<Option<_>>()?;
    let e0 = *dirs.first()?;
    // every point the turn of its profile point, every weight the circle's times the profile's
    for j in 0..m {
        let (p0, b0) = at(0, j)?;
        let x = (p0 - origin).dot(axis);
        let r = (p0 - origin).dot(e0);
        for (i, (dir, wi)) in dirs.iter().zip(&weights).enumerate() {
            let (pij, wij) = at(i, j)?;
            let turned = origin + axis * x + *dir * r;
            if (pij - turned).length() > near || (wij - wi * b0).abs() > RECOGNITION * wij {
                return None;
            }
        }
    }
    // a profile closed on itself (a torus's) is left to the general net, which closes seams
    if net.iter().all(|row| match (row.first(), row.last()) {
        (Some(f), Some(l)) => (f.0 - l.0).length() <= near,
        _ => false,
    }) {
        return None;
    }
    // a pole: the profile's end column one point of the base (its radius, taken through the
    // recognised centre, carries that centre's rounding and is not asked)
    let poles = [spread(0) <= near, spread(m - 1) <= near];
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

/// The certified offset of `s` by `d` built as a surface of revolution ([`recognise`]), within
/// `tol` at every parameter, in `s`'s parametrisation; `None` where `s` is not one or where a
/// pole of it has no offset (neither a common tangent plane nor a regular meridian): the general
/// net is built then.
///
/// # Errors
///
/// [`SolidError::NotConverged`] where the profile's net is not certified within `tol` in
/// [`MAX_ROUNDS`] rounds or [`MAX_SPANS`] spans (the general net is not tried in its place); a
/// cancel; those of the decompositions and of the net's construction.
pub(super) fn revolution_offset(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
) -> Result<Option<CertifiedOffset>> {
    revolution_offset_within(k, s, d, tol, Budget::FULL)
}

/// The rounds and spans [`revolution_offset_within`] may spend before it refuses.
#[derive(Debug, Clone, Copy)]
pub(super) struct Budget {
    /// The most rounds of sampling, and then of proofs.
    pub rounds: usize,
    /// The most spans along the profile and along the circles.
    pub spans: usize,
}

impl Budget {
    /// [`MAX_ROUNDS`] rounds, [`MAX_SPANS`] spans: the budget of every construction.
    pub const FULL: Self = Self { rounds: MAX_ROUNDS, spans: MAX_SPANS };
}

/// [`revolution_offset`] within `budget`, refused with [`SolidError::NotConverged`] where it is
/// spent (a test spends a smaller one on the same path).
///
/// # Errors
///
/// Those of [`revolution_offset`], with `budget` for its.
pub(super) fn revolution_offset_within(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
    budget: Budget,
) -> Result<Option<CertifiedOffset>> {
    if !positive(d.abs()) || !positive(tol) {
        return Ok(None);
    }
    let Some(rev) = recognise(s) else {
        return Ok(None);
    };
    let b = Binomials::new();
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
            if m == profile_deg {
                joint_meets(&ps, rev.swapped, at, d, tol, &b)
            } else {
                Ok(false)
            }
        })
        .collect::<Result<_>>()?;
    // the generator: the base at the circles' start
    let circle_start = rev.knots.first().copied().ok_or_else(|| invalid("circle knots"))?;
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
        profile_knots.first().copied().ok_or_else(|| invalid("profile knots"))?,
        profile_knots.last().copied().ok_or_else(|| invalid("profile knots"))?,
    ];
    let mut pole_points = [None, None];
    for (((on, side), slot), end) in rev.poles.iter().zip(pole_sides).zip(&mut pole_points).zip(profile_ends) {
        if *on {
            if let Some((pole, n)) = smooth_pole_boundary(&ps, side)? {
                *slot = Some(pole + n * d);
            } else {
                let (u, v) = if rev.swapped { (end, circle_start) } else { (circle_start, end) };
                if point_and_normal_in(&ub, &vb, &evals, u, v).is_err() {
                    return Ok(None);
                }
            }
        }
    }
    let e0 = *rev.dirs.first().ok_or_else(|| invalid("circle directions"))?;
    // the joints where the net is only C0 in the profile's parameter (a knot three times:
    // the base's tangent continuous there, its normal C0), each held G1 exactly
    let joints: Vec<ProfileJoint> = offset_knots(&pb, &pb_mults, &smooth, profile_deg, &[])?
        .chunk_by(|a, b| a == b)
        .skip(1)
        .filter(|run| run.len() == DEGREE)
        .filter_map(|run| run.first().copied())
        .map(|t| profile_joint(s, &rev, e0, circle_start, t, d))
        .collect::<Result<_>>()?;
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
        let kp = offset_knots(&pb, &pb_mults, &smooth, profile_deg, &extra_profile)?;
        let gp = greville(&kp);
        let last = gp.len().saturating_sub(1);
        // the profile's offset at the Greville abscissae, as (along the axis, from it, 0)
        let mut values = Vec::with_capacity(gp.len());
        for (j, &t) in gp.iter().enumerate() {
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
        let held = joint_rows(&kp, &joints)?;
        let mut profile = interpolate_1d_held(&kp, &gp, &values, &held)?;
        // a pole's control point on the axis exactly, the circle rows on it one point
        for (on, end) in pole_points.iter().zip([0, profile.len().saturating_sub(1)]) {
            if let (Some(_), Some(c), Some(v)) = (on, profile.get_mut(end), values.get(end)) {
                *c = *v;
            }
        }
        let g = turned_net(&rev, &profile, &kp, &extra_circle, pole_points)?;
        // certify it as any net, against the base
        let (gub, _) = breakpoints(g.u_knots(), DEGREE)?;
        let (gvb, _) = breakpoints(g.v_knots(), DEGREE)?;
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
                let Some(spatch) = ps.get(span_of(&ub, um)).and_then(|r| r.get(span_of(&vb, vm)))
                else {
                    walk = Err(invalid("no base patch under an offset patch"));
                    break 'rows;
                };
                jobs.push(ProofJob { spatch, sub: [a, bb, c, e], gpatch, mid: (um, vm) });
            }
        }
        if sampling {
            sampled_rounds += 1;
            let judged = match judge_patches(&jobs, |j| {
                sampled_patch_bound(&ub, &vb, &evals, j.sub, j.gpatch, d, tol, j.mid)
                    .map(|(bound, _)| (bound, j.mid))
            }) {
                Ok(judged) => Some(judged),
                Err(e) if e.is_cancelled() || e.is_out_of_fuel() => return Err(e),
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
        let proofs: Vec<PatchProof> = prove_patches(&jobs, d, tol, &b)?;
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
            let record_bound = record_bound(&ub, &vb, &ps, &gub, &gvb, &gpatches, &proofs, d, &b);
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
        for (extra, mut add) in [(&mut extra_profile, to_profile), (&mut extra_circle, to_circle)] {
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
    // a recognised surface of revolution is offset as one: where its construction is not
    // certified, that is the answer, with its reason, not another construction's attempt
    Err(SolidError::NotConverged {
        operation: OP,
        iterations: u32::try_from(proved_rounds).unwrap_or(u32::MAX),
    })
}

/// The exact offset of the profile at one of its joints where the net is only `C0` in the
/// profile's parameter ([`offset_knots`]: a knot three times), in the profile's coordinates
/// `(along the axis, from it, 0)`: its point, its unit tangent and its two one-sided speeds.
#[derive(Debug, Clone, Copy)]
struct ProfileJoint {
    at: f64,
    point: Vec3,
    tangent: Vec3,
    speeds: [f64; 2],
}

/// The [`ProfileJoint`] of the base `s` turned as `rev` at the profile's parameter `t`, on the
/// generator (the circles' parameter `circle_start`, where the profile runs in the plane of the
/// axis and `e0`). The exact offset `O = S + d N` has, on each side, `O' = S_t + d N_t` (`N_t`
/// by [`eval_pt_normal_deriv`], the base's one-sided derivatives): the base is tangent
/// continuous there, so the offset is too, `O'_-` and `O'_+` along one line. The tangent is the
/// mean of their two directions, one vector, so the net built on it is `G1` exactly, not within
/// a rounding of two directions.
///
/// # Errors
///
/// Those of the evaluations; invalid where a one-sided speed vanishes or the two sides turn
/// back on each other (no tangent: not a joint of this construction).
fn profile_joint(
    s: &Nurb,
    rev: &Revolution,
    e0: Vec3,
    circle_start: f64,
    t: f64,
    d: f64,
) -> Result<ProfileJoint> {
    let to_profile = |v: Vec3| Vec3::new(v.dot(rev.axis), v.dot(e0), 0.0);
    let mut point = Vec3::ZERO;
    let mut sides = [Vec3::ZERO; 2];
    // (a side names the span a knot is read in: `Side::Right` the one ending at it, before the
    // joint, `Side::Left` the one starting at it, after)
    for (side, slot) in [Side::Right, Side::Left].into_iter().zip(&mut sides) {
        // the circles start the domain: their side is its first span's, the one starting there
        let (u, v, ufl, vfl) = if rev.swapped {
            (t, circle_start, side, Side::Left)
        } else {
            (circle_start, t, Side::Left, side)
        };
        let sd = s.derivs(u, v, ufl, vfl, false, 1, 1)?;
        let at = |i: usize, j: usize| {
            sd.get(i).and_then(|r| r.get(j)).copied().ok_or_else(|| invalid("surface derivatives"))
        };
        let (su, sv) = (at(1, 0)?, at(0, 1)?);
        let normal = su.cross(sv);
        let len = normal.length();
        if !positive(len) || !len.is_finite() {
            return Err(invalid("a profile joint has no normal"));
        }
        let n = normal * (1.0 / len);
        let nd = eval_pt_normal_deriv(s, u, v, ufl, vfl)?;
        let (st, nt) = if rev.swapped { (su, nd.nu) } else { (sv, nd.nv) };
        point = at(0, 0)? + n * d - rev.origin;
        *slot = to_profile(st + nt * d);
    }
    let [before, after] = sides;
    let speeds = [before.length(), after.length()];
    if !speeds.iter().all(|&l| positive(l) && l.is_finite()) {
        return Err(invalid("a profile joint's offset speed vanishes"));
    }
    let mean = before * (1.0 / speeds[0]) + after * (1.0 / speeds[1]);
    let mean_len = mean.length();
    if !positive(mean_len) {
        return Err(invalid("a profile joint's offset turns back"));
    }
    Ok(ProfileJoint {
        at: t,
        point: to_profile(point),
        tangent: mean * (1.0 / mean_len),
        speeds,
    })
}

/// The profile's held control points on the knots `kp` ([`interpolate_1d_held`]): at each of
/// `joints` (its knot three times at `kp[i + 1 ..= i + 3]`) the cubic's control points
/// `P_i = O`, `P_(i -+ 1) = O -+ h_(-+) / 3 |O'_(-+)| T`, its one-sided derivatives there
/// `3 (P_i - P_(i - 1)) / h_-` and `3 (P_(i + 1) - P_i) / h_+` (`h` the spans beside the knot)
/// the exact offset's, along the one tangent `T`: the three on one line, the net `G1` there.
///
/// # Errors
///
/// Invalid where a joint is not a knot three times of `kp`.
fn joint_rows(kp: &[f64], joints: &[ProfileJoint]) -> Result<Vec<Option<Vec3>>> {
    let n = kp.len().saturating_sub(DEGREE + 1);
    let mut held = vec![None; n];
    for joint in joints {
        let first = kp
            .iter()
            .position(|&x| x == joint.at)
            .ok_or_else(|| invalid("a profile joint is not a knot"))?;
        let i = first.checked_sub(1).ok_or_else(|| invalid("a profile joint at the start"))?;
        let (Some(&lo), Some(&hi)) = (kp.get(i), kp.get(first + DEGREE)) else {
            return Err(invalid("a profile joint's spans"));
        };
        if kp.get(first..first + DEGREE).is_none_or(|run| run.iter().any(|&x| x != joint.at))
            || hi == joint.at
        {
            return Err(invalid("a profile joint is not a knot three times"));
        }
        let (h0, h1) = (joint.at - lo, hi - joint.at);
        let third = 1.0 / DEGREE as f64;
        let rows = [
            joint.point - joint.tangent * (h0 * third * joint.speeds[0]),
            joint.point,
            joint.point + joint.tangent * (h1 * third * joint.speeds[1]),
        ];
        let before = i.checked_sub(1).ok_or_else(|| invalid("a profile joint at the start"))?;
        for (j, row) in (before..).zip(rows) {
            *held.get_mut(j).ok_or_else(|| invalid("a profile joint's control points"))? = Some(row);
        }
    }
    Ok(held)
}

/// The net turning the cubic `profile` (control points `(x, r, 0)`: along the axis, from it;
/// knots `kp`) on `rev`'s circles: the control point of circle `i` and profile point `j` is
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
    let net = Nurb::new(rows, 2, DEGREE, rev.knots.clone(), kp.to_vec())?;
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
