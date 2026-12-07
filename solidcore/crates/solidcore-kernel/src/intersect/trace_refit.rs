//! A traced curve family refitted compact: an intersection's 3D curve and its UV curves (all
//! on one knot vector, as the surface intersector writes them) refitted together on one
//! coarser knot vector, with no span shorter than a parameter floor, each within a 3D budget
//! of its source, certified.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust              | Upstream |
//! |-------------------|----------|
//! | [`refit_trace`]   | none     |
//! | [`TraceMember`]   | none     |
//! | [`TraceRefit`]    | none     |
//! | [`TraceSkip`]     | none     |
//! | [`refit_trace_or_skip`] | none |
//!
//! **What for.** The intersector's trace writes one cubic Hermite piece per trace step
//! (`SurfaceIntersector::flush_curve`): knots at the trace parameters, each inner knot held
//! three times. Its first step is tiny (`10 SM_EFF_ZERO_SQRT` along the UV tangents), and it
//! shrinks its steps next to boundaries and breakpoints, so a trace holds runs of spans of
//! `1e-7` to `5e-5` in parameter. On a UV curve such spans have control legs of `1e-6` to
//! `1e-8` with small turns: the body check reads a radius of curvature under its floor or
//! coincident control points (`SmBSplineCurve` tests 13 and 15), though the curve is smooth.
//! Refitted here, the family keeps its shape within the budget and loses those spans.
//!
//! **The fit.** One call of the shared fitter ([`fit_shared_knots_spaced`]): the members on one
//! knot vector whose knots are among the source's, each through its source's two end points
//! with its end derivatives (the ends are the edge's vertices, kept exactly), a source knot where
//! a member's first derivative jumps (a corner of the trace on a C0 knot line) held as often as
//! the source holds it, and no source knot added closer than `min_span` to a knot of the fit. One
//! fitter serves every compact refit of the kernel: the planar offset's rim (`planar_offset`),
//! and this.
//!
//! **The budgets.** A 3D member is certified against its source directly: its bound is the
//! shared fitter's. A UV member on a surface `S` is certified in UV, and its 3D image is bounded
//! through `S`'s first partials: for parameters `a`, `b` with the segment between them in a box
//! where `|S_u| <= L_u` and `|S_v| <= L_v`,
//! `|S(a) - S(b)| <= L_u |du| + L_v |dv| <= sqrt(L_u^2 + L_v^2) |a - b|` (Cauchy-Schwarz). The
//! boxes are the source's spans' control polygons' boxes grown by `g` (a hundredth of the
//! member's UV extent) and cut to the surface's natural domain; `L` is the largest of their
//! certified partial bounds ([`MoveBound::speed_over`]: a B-spline surface or an offset of one,
//! rounding included). The UV budget is the smaller of `g` and `budget / sqrt(L_u^2 + L_v^2)`.
//! A plane is its own affine map `O + u su X + v sv Y`: its partials are `su X` and `sv Y`
//! everywhere, so its UV budget is `budget / sqrt(L_u^2 + L_v^2)` with no box, its domain the
//! one it evaluates on without clamping.
//! Proof that the image bound holds: at each parameter `t` the source's point `c(t)` is in its
//! span's polygon box `B`, the fit's `f(t)` is within the UV budget `<= g` of it, so both are in
//! `B` grown by `g`; the source's and the fit's control points are all in the domain (checked;
//! the domain is a rectangle, so each curve lies in it), so both points lie in the grown box cut
//! to the domain, which is convex and holds the segment between them.
//!
//! **What the caller gets.** `None` (the source stays as it is) where the family is not one the
//! fitter takes (a member that is not a polynomial B-spline, members on different knots or
//! degrees), a UV member's surface has no certified partials there, a member's control points
//! leave the surface's domain, the fit would not have fewer control points, or a member is past
//! its budget (a budget under the certificate's rounding, or a source that only spans under the
//! floor could follow). Otherwise each member's fit with its 3D bound. Two members that met
//! within `e` (the trace's own deviation) meet within `e` plus their two bounds.
//!
//! Deviations: none (no upstream counterpart).

use crate::curve::curve::{Curve, CurveKind};
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::intersect::surface_drop_lib::boundary_moves::MoveBound;
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::crv_basic::Curve as NlCurve;
use crate::nurbs::crv_fit::shared::{fit_shared_knots_spaced, HeldKnot};
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;

const OP: &str = "intersect::trace_refit::refit_trace";

/// The share of a UV member's extent its span boxes grow by (`g` of the module docs).
const GROW_SHARE: f64 = 0.01;

/// A relative jump in a member's first derivative across a knot past which the knot is a corner
/// of the trace (held as the source holds it). A trace's Hermite pieces share their tangent at a
/// station exactly up to the rounding of `d h / 3` and back; a corner turns by a visible angle.
const CORNER_JUMP: f64 = 1e-6;

/// A member of a traced family ([`refit_trace`]).
#[derive(Clone, Copy, Debug)]
pub enum TraceMember<'a> {
    /// A 3D curve, certified against its source in space.
    Space(&'a Curve),
    /// A UV curve on a surface, its 3D image bounded through the surface's partials.
    OnSurface(&'a Curve, &'a Surface),
}

impl<'a> TraceMember<'a> {
    const fn curve(&self) -> &'a Curve {
        match *self {
            Self::Space(c) | Self::OnSurface(c, _) => c,
        }
    }
}

/// A traced family refitted ([`refit_trace`]).
#[derive(Clone, Debug)]
pub struct TraceRefit {
    /// One fit per member, in order, all on one knot vector.
    pub curves: Vec<Curve>,
    /// For each member, a certified bound of how far its fit is from its source in space (for a
    /// UV member: its image on its surface from its source's image).
    pub bounds: Vec<f64>,
    /// The control points of each source curve.
    pub before: usize,
    /// The control points of each fit.
    pub after: usize,
}

/// `members` (one knot vector, one degree: an intersection's 3D curve and UV curves as the
/// intersector writes them) refitted on one coarser knot vector with no span shorter than
/// `min_span` in parameter, each within `budget` of its source in space (module docs).
///
/// # Errors
///
/// `InvalidInput` for no members, a budget not finite and positive, or a floor not finite or
/// negative; those of the surfaces' domains and of the fitter. Every family the fitter does not
/// take, and every fit that is not proved within, is `Ok(None)`.
pub fn refit_trace(
    k: &Kernel,
    members: &[TraceMember<'_>],
    budget: f64,
    min_span: f64,
) -> Result<Option<TraceRefit>> {
    Ok(refit_trace_or_skip(k, members, budget, min_span)?.ok())
}

/// Why [`refit_trace_or_skip`] left a family as it is (`member` the index in `members`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TraceSkip {
    /// A member is not a B-spline, or is rational with weights other than 1.
    NotPolynomial {
        /// The member.
        member: usize,
    },
    /// The members are not of one degree on one knot vector.
    KnotsDiffer,
    /// A UV member's surface has no certified partials: neither a plane, a B-spline surface nor
    /// an offset of one, or one with a procedural definition.
    SurfaceUnbounded {
        /// The member.
        member: usize,
    },
    /// A UV member's control points leave its surface's domain.
    OffDomain {
        /// The member.
        member: usize,
    },
    /// A UV member has no extent (all its control points at one point).
    NoExtent {
        /// The member.
        member: usize,
    },
    /// A UV member's surface's partials are not proved over the box of one of its spans (an
    /// offset's box past its net's domain or holding a C0 knot line of it, weights or `|N|` not
    /// proved positive).
    SpeedUnproved {
        /// The member.
        member: usize,
        /// The box `[u0, u1, v0, v1]`.
        boxed: [f64; 4],
    },
    /// The fit would not have fewer control points.
    NotFewer,
    /// A member's fit is past its budget (the bound is the member's, in its own coordinates).
    PastBudget {
        /// The member.
        member: usize,
        /// Its bound.
        bound: f64,
        /// Its budget.
        budget: f64,
    },
    /// A UV member's fit leaves its surface's domain.
    FitOffDomain {
        /// The member.
        member: usize,
    },
}

/// [`refit_trace`] saying why a family is left as it is ([`TraceSkip`]).
///
/// # Errors
///
/// As [`refit_trace`].
pub fn refit_trace_or_skip(
    k: &Kernel,
    members: &[TraceMember<'_>],
    budget: f64,
    min_span: f64,
) -> Result<core::result::Result<TraceRefit, TraceSkip>> {
    if members.is_empty() {
        return Err(SolidError::invalid_input(OP, "no members"));
    }
    if !(budget.is_finite() && budget > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a budget not finite and positive",
        ));
    }
    if !(min_span.is_finite() && min_span >= 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a span floor not finite or negative",
        ));
    }
    let mut sources = Vec::new();
    for (member, m) in members.iter().enumerate() {
        let Some(nl) = polynomial_form(m.curve()) else {
            return Ok(Err(TraceSkip::NotPolynomial { member }));
        };
        sources.push(nl);
    }
    let Some((first, _)) = sources.first() else {
        return Ok(Err(TraceSkip::KnotsDiffer));
    };
    let (p, knots) = (first.degree(), first.knots().to_vec());
    if sources
        .iter()
        .any(|(c, _)| c.degree() != p || c.knots() != knots.as_slice())
    {
        return Ok(Err(TraceSkip::KnotsDiffer));
    }
    // each member's budget in its own coordinates, and for a UV member its speed and domain
    let mut budgets = Vec::new();
    let mut images: Vec<Option<(f64, Extent2d)>> = Vec::new();
    for (member, (m, (c, _))) in members.iter().zip(&sources).enumerate() {
        match m {
            TraceMember::Space(_) => {
                budgets.push(budget);
                images.push(None);
            }
            TraceMember::OnSurface(_, s) => {
                let (uv_budget, speed, domain) = match uv_budget(k, c, s, budget, member)? {
                    Ok(b) => b,
                    Err(why) => return Ok(Err(why)),
                };
                budgets.push(uv_budget);
                images.push(Some((speed, domain)));
            }
        }
    }
    let curves: Vec<NlCurve> = sources.iter().map(|(c, _)| c.clone()).collect();
    let held = corners(&curves)?;
    let fit = fit_shared_knots_spaced(&curves, &budgets, &held, true, min_span)?;
    if fit.knots.len() >= knots.len() {
        return Ok(Err(TraceSkip::NotFewer));
    }
    for (member, (&bound, &member_budget)) in fit.bounds.iter().zip(&budgets).enumerate() {
        if bound.is_nan() || bound > member_budget {
            return Ok(Err(TraceSkip::PastBudget {
                member,
                bound,
                budget: member_budget,
            }));
        }
    }
    let mut out = Vec::new();
    let mut bounds = Vec::new();
    for (member, ((c, (_, dim)), (image, &b))) in fit
        .curves
        .iter()
        .zip(&sources)
        .zip(images.iter().zip(&fit.bounds))
        .enumerate()
    {
        match image {
            None => bounds.push(b),
            Some((speed, domain)) => {
                if !inside(c, domain) {
                    return Ok(Err(TraceSkip::FitOffDomain { member }));
                }
                bounds.push(up(speed * b));
            }
        }
        out.push(Curve::from(BSplineCurve::from_nurb(c.clone(), *dim, false)));
    }
    for (member, &bound) in bounds.iter().enumerate() {
        if bound.is_nan() || bound > budget {
            return Ok(Err(TraceSkip::PastBudget {
                member,
                bound,
                budget,
            }));
        }
    }
    let after = fit.curves.first().map_or(0, |c| c.cpts().len());
    Ok(Ok(TraceRefit {
        curves: out,
        bounds,
        before: first.cpts().len(),
        after,
    }))
}

/// `x` rounded up by a few units in its last place (a product's and a square root's rounding).
fn up(x: f64) -> f64 {
    x * (1.0 + 4.0 * f64::EPSILON)
}

/// The curve as a polynomial NLib curve (2D points with [`NOZ`]), and its dimension; `None` for
/// any curve but a B-spline whose weights, if any, are all 1.
fn polynomial_form(c: &Curve) -> Option<(NlCurve, u64)> {
    let CurveKind::BSpline(b) = c.kind() else {
        return None;
    };
    let nl = b.nurb_ref().ok()?;
    let dim = b.dim();
    if nl.is_rational() && nl.cpts().iter().any(|q| q.w != 1.0) {
        return None;
    }
    let pw = nl
        .cpts()
        .iter()
        .map(|q| {
            let z = if dim == 2 { NOZ } else { q.z };
            CPoint::new(q.x, q.y, z, NOW)
        })
        .collect();
    Some((
        NlCurve::new(pw, nl.degree(), nl.knots().to_vec()).ok()?,
        dim,
    ))
}

/// A UV member's budget in UV, the bound of its surface's speed (`sqrt(L_u^2 + L_v^2)`, rounded
/// up) and the surface's domain (module docs); `None` where a partial bound is not proved or the
/// source leaves the domain.
fn uv_budget(
    k: &Kernel,
    c: &NlCurve,
    s: &Surface,
    budget: f64,
    member: usize,
) -> Result<core::result::Result<(f64, f64, Extent2d), TraceSkip>> {
    // a plane is its own affine map `O + u su X + v sv Y` over its domain: its speeds are
    // `|su| |X|` and `|sv| |Y|` everywhere, so no box is needed (only the domain, where it
    // clamps)
    if let SurfaceKind::Plane(plane) = s.kind() {
        let domain = plane.step_uv_domain();
        if domain != s.natural_uv_domain_with_nurb(k)? || !inside(c, &domain) {
            return Ok(Err(TraceSkip::OffDomain { member }));
        }
        let (scale, at) = (plane.uv_scale(), plane.position());
        let lu = up(scale.x.abs() * up(at.x_axis().length()));
        let lv = up(scale.y.abs() * up(at.y_axis().length()));
        let hyp = up(det::hypot(lu, lv));
        let uv = budget / hyp * (1.0 - 4.0 * f64::EPSILON);
        if !(hyp.is_finite() && hyp > 0.0 && uv > 0.0) {
            return Ok(Err(TraceSkip::SurfaceUnbounded { member }));
        }
        return Ok(Ok((uv, hyp, domain)));
    }
    let Some(speed) = MoveBound::of(k, s, 0.0) else {
        return Ok(Err(TraceSkip::SurfaceUnbounded { member }));
    };
    let domain = s.natural_uv_domain_with_nurb(k)?;
    if !inside(c, &domain) {
        return Ok(Err(TraceSkip::OffDomain { member }));
    }
    let pts = c.cpts();
    let extent = |f: fn(&CPoint) -> f64| {
        pts.iter().map(f).fold(f64::INFINITY, f64::min)
            ..=pts.iter().map(f).fold(f64::NEG_INFINITY, f64::max)
    };
    let (us, vs) = (extent(|q| q.x), extent(|q| q.y));
    let size = (us.end() - us.start()).max(vs.end() - vs.start());
    let g = GROW_SHARE * size;
    if !(g.is_finite() && g > 0.0) {
        return Ok(Err(TraceSkip::NoExtent { member }));
    }
    let p = c.degree();
    let knots = c.knots();
    let (mut lu, mut lv) = (0.0_f64, 0.0_f64);
    // span i (knots[i] < knots[i + 1], p <= i < number of points) is held by points i - p ..= i
    for i in p..pts.len() {
        let (Some(a), Some(b)) = (knots.get(i), knots.get(i + 1)) else {
            continue;
        };
        if a >= b {
            continue;
        }
        let Some(poly) = i.checked_sub(p).and_then(|j| pts.get(j..=i)) else {
            continue;
        };
        let lo_hi = |f: fn(&CPoint) -> f64, lo: f64, hi: f64| {
            let a = poly.iter().map(f).fold(f64::INFINITY, f64::min) - g;
            let b = poly.iter().map(f).fold(f64::NEG_INFINITY, f64::max) + g;
            [a.max(lo), b.min(hi)]
        };
        let ub = lo_hi(|q| q.x, domain.u_min(), domain.u_max());
        let vb = lo_hi(|q| q.y, domain.v_min(), domain.v_max());
        let Some((su, sv)) = speed.speed_over(ub, vb) else {
            let [u0, u1] = ub;
            let [v0, v1] = vb;
            return Ok(Err(TraceSkip::SpeedUnproved {
                member,
                boxed: [u0, u1, v0, v1],
            }));
        };
        lu = lu.max(su);
        lv = lv.max(sv);
    }
    let hyp = up(det::hypot(lu, lv));
    // (budget / hyp rounded down, so that hyp times it, rounded up, stays within the budget)
    let uv = (budget / hyp * (1.0 - 4.0 * f64::EPSILON)).min(g);
    if !(hyp.is_finite() && hyp > 0.0 && uv > 0.0) {
        return Ok(Err(TraceSkip::SurfaceUnbounded { member }));
    }
    Ok(Ok((uv, hyp, domain)))
}

/// Whether every control point of the 2D curve `c` lies in `domain` (then the curve does: the
/// domain is a rectangle, convex).
fn inside(c: &NlCurve, domain: &Extent2d) -> bool {
    c.cpts().iter().all(|q| {
        q.x >= domain.u_min()
            && q.x <= domain.u_max()
            && q.y >= domain.v_min()
            && q.y <= domain.v_max()
    })
}

/// The source's inner knots where a member's first derivative jumps (by more than
/// [`CORNER_JUMP`] of its size), held as often as the source holds them.
fn corners(members: &[NlCurve]) -> Result<Vec<HeldKnot>> {
    let Some(first) = members.first() else {
        return Ok(Vec::new());
    };
    let knots = first.knots();
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return Ok(Vec::new());
    };
    let mut inner: Vec<(f64, usize)> = Vec::new();
    for &u in knots.iter().filter(|u| **u > lo && **u < hi) {
        match inner.last_mut() {
            Some((v, m)) if *v == u => *m += 1,
            _ => inner.push((u, 1)),
        }
    }
    let lifted: Vec<NlCurve> = members
        .iter()
        .map(|c| {
            let pw = c
                .cpts()
                .iter()
                .map(|q| CPoint::new(q.x, q.y, if q.z == NOZ { 0.0 } else { q.z }, NOW))
                .collect();
            NlCurve::new(pw, c.degree(), c.knots().to_vec())
        })
        .collect::<Result<_>>()?;
    let mut held = Vec::new();
    for &(u, m) in &inner {
        let mut corner = false;
        for c in &lifted {
            let l = c.derivs(u, Side::Left, 1)?;
            let r = c.derivs(u, Side::Right, 1)?;
            if let (Some(dl), Some(dr)) = (l.get(1), r.get(1)) {
                let size = dl.length().max(dr.length());
                if (*dl - *dr).length() > CORNER_JUMP * size {
                    corner = true;
                }
            }
        }
        if corner {
            held.push(HeldKnot {
                at: u,
                multiplicity: m,
            });
        }
    }
    Ok(held)
}

#[cfg(test)]
#[path = "trace_refit_tests.rs"]
mod tests;
