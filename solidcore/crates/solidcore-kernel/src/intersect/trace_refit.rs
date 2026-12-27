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
//! | [`collapse_short_runs`] | none |
//! | [`collapse_trace`] | none |
//! | [`smooth_short_ends`] | none |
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
//! certified partial bounds ([`MoveBound::speed_over`] of [`MoveBound::of_refit`]: a B-spline
//! surface or an offset of one, an offset sheet's net, or a plane or an offset of one, whose
//! partials are constant,
//! rounding included). The UV budget is the smaller of `g` and `budget / sqrt(L_u^2 + L_v^2)`.
//! An offset that evaluates past its base's domain on the extension it holds (the shell's
//! extended offsets, `OffsetSurface::with_extended_base_surface`) is bounded over a box running
//! past that domain piece by piece: the base's partials over the part inside, the extension's
//! over the strips outside ([`MoveBound::of_offset_extension`]). The extension is the base's
//! G1R extension (NLib's, `extend_toward`): the base's own net carried on with its tangent
//! plane, so the offset is continuous across the domain's edge (ARGUED from the extension's
//! construction), and a segment crossing it is bounded by the larger bound times its length,
//! piece by piece.
//! An offset whose base's net holds a knot line of multiplicity its degree (only C0 there:
//! the shell's extended base, whose old end knots at u = 0 and 1 are inside its domain now) is
//! bounded over a box holding the line piece by piece, cut at it, where the net is proved G1
//! across it from its control rows (the legs either side of the line in one positive ratio,
//! to a proved residual, [`MoveBound::speed_over_across_knots`]): then the offset jumps across
//! the line by at most a proved amount `J` (rounding, for a G1 extension), and a segment of the
//! box is as long in the offset as the bound times its length plus `J` per line it crosses, so
//! the 3D budget less the largest `J` is what the UV budget turns into.
//! A knot line where the net is not proved G1 (a crease: the offset's normal jumps there) is not
//! crossed: a span whose polygon keeps strictly to one side of it (but for the curve's own end
//! points, which the fit keeps exactly, on the line) has its box cut to that side, and the fit
//! must keep to it too over the span's parameters (each fit span meeting them, its polygon on
//! that side alike), so both points of every segment the bound reads are on that side, where
//! the offset reads that side's net alone. A span on both sides (a trace that crosses the crease,
//! or ends a rounding past it) is kept as it is: no fit could follow its image across the
//! crease's jump (the offset's normal turning there, `|d| |n+ - n-|`, far past any budget), so
//! where it starts and ends on knots the members hold `p` times (the trace's C0 joints) the
//! members are cut there exactly, the span kept and the parts either side refitted on their
//! own ([`refit_round_spans`]); a kept span is its source exactly, its ends included. A span
//! on both sides that cannot be cut so is left to the bound's refusal.
//! Proof that the image bound holds: at each parameter `t` the source's point `c(t)` is in its
//! span's polygon box `B`, the fit's `f(t)` is within the UV budget `<= g` of it, so both are in
//! `B` grown by `g`; the source's and the fit's control points are all in the domain (checked;
//! the domain is a rectangle, so each curve lies in it), so both points lie in the grown box cut
//! to the domain, which is convex and holds the segment between them.
//!
//! **A source past a clamping offset.** An offset that may not extend (extension not allowed,
//! none held, neither periodic nor singular) evaluates a point past its base's domain `D` at
//! that point clamped into `D` (`Pi`, per coordinate). A UV member whose control points leave
//! `D` there (a trace that runs a rounding past the domain's edge) is fitted in place of its
//! source `c'`: `c`'s control points clamped into `D`, each moved by at most `delta`. Then
//! `|c(t) - c'(t)| <= delta`, and `S(c(t)) = S(Pi(c(t)))` with `|Pi(c(t)) - c'(t)| =
//! |Pi(c(t)) - Pi(c'(t))| <= delta` (`Pi` does not lengthen, `c'(t)` is in `D`); both points
//! lie in `D` within `delta <= g` of `c'(t)`, so in its span's grown box, and the image moves
//! by at most `L delta`, charged to the member's bound (its UV budget is what is left). The
//! ends of `c'` are `Pi` of `c`'s, so the member's 3D ends are the same points.
//!
//! **Runs under the floor.** A fit can still hold spans under `min_span`: between two corners
//! it holds (the source's knots there), or in a kept span (the source's own). Each maximal run
//! of such spans `[a, b]` is collapsed into one C0 joint where the family's bounds allow it
//! ([`collapse_short_runs`]): every member holds `a`, `b` and the next knot past the run (`d`)
//! `p` times (knot insertion, exact), the run's points are dropped and the span after it is
//! moved onto `[a, d]` by an affine map, its first point replaced by the member's point at `a`
//! (at the curve's end the span before it is moved instead, so the ends stay exact). Proof of the bound: one control point moved by `m` moves the curve by at most `m`
//! (the basis is nonnegative and sums to one); the map moves a parameter by at most `b - a`;
//! over `[a, b]` the source lies in the hull of the run's points. So at every parameter the
//! collapsed member is within `D + L (b - a)` of the fit, `D` the largest distance from the
//! point at `a` to a point of the run (the run's image size) and `L` a bound of the piece's
//! first derivative (its derivative's control points, before and after the point is
//! replaced). For a UV member that is turned into 3D through the surface's partials over the
//! box of the run's and the piece's points (the joints of the old and new curve there lie in
//! it), with the offset's proved jump across a C0 knot line in it; a box holding a crease (no
//! jump proved) is not collapsed. A collapse moves the members over `[a, d]` only, and keeps
//! their points at `a` and `d` to the bit, so its bound adds to those of earlier collapses over
//! the same open parameters and a member's bound grows by the largest such sum; a run is collapsed only where that stays within the budget. The
//! parameters move inside that bound, so every
//! reader that pairs a member with another curve at one parameter stays within it too. Where a
//! run is left for want of room (the fit took most of the budget), the family is fitted again
//! within half the budget and its runs collapsed within the whole, kept where its shortest
//! span is longer.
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
use crate::geom::vector2d::Point2;
use crate::intersect::surface_drop_lib::boundary_moves::{MoveBound, SpeedRefusal};
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::crv_basic::Curve as NlCurve;
use crate::nurbs::crv_fit::shared::{fit_shared_knots_spaced, HeldKnot};
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW, NOZ};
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

/// `members` (as [`refit_trace`]) with their runs of spans under `min_span` collapsed as they
/// are, with no fit: each run into one C0 joint within `budget` in space (module docs, "Runs
/// under the floor"; the sources' own points and knots elsewhere, to the bit). For a family
/// whose spans under the floor are where its image stops (a run whose points lie within the
/// budget in space), the source's shape is kept everywhere else, where a fit would follow it
/// only within its budget. `None` where no run is collapsed, a member is not a polynomial
/// B-spline, or the members are not on one knot vector.
///
/// # Errors
///
/// `InvalidInput` for no members, a budget not finite and positive, or a floor not finite or
/// positive.
pub fn collapse_trace(
    k: &Kernel,
    members: &[TraceMember<'_>],
    budget: f64,
    min_span: f64,
) -> Result<Option<TraceRefit>> {
    if members.is_empty() {
        return Err(SolidError::invalid_input(OP, "no members"));
    }
    if !(budget.is_finite() && budget > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a budget not finite and positive",
        ));
    }
    if !(min_span.is_finite() && min_span > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a span floor not finite or positive",
        ));
    }
    let mut curves = Vec::new();
    let mut first: Option<(usize, Vec<f64>)> = None;
    for m in members {
        let Some((c, _)) = polynomial_form(m.curve()) else {
            return Ok(None);
        };
        match &first {
            None => first = Some((c.degree(), c.knots().to_vec())),
            Some((p, kv)) if *p == c.degree() && kv.as_slice() == c.knots() => {}
            Some(_) => return Ok(None),
        }
        curves.push(m.curve().clone());
    }
    let before = match members.first().and_then(|m| polynomial_form(m.curve())) {
        Some((c, _)) => c.cpts().len(),
        None => return Ok(None),
    };
    let source = TraceRefit {
        bounds: vec![0.0; curves.len()],
        curves,
        before,
        after: before,
    };
    let out = collapse_short_runs(k, members, source, budget, min_span);
    Ok((out.after < before).then_some(out))
}

/// The cubic `curve` with the run of spans under `min_span` at each of its ends drawn as one
/// span: from the run's inner joint, in the direction and at the speed the curve arrives there
/// from its long span, to the curve's own end point (the parabola those three give). The rest of
/// the curve, its parameters and its ends are the source's. `None` where neither end has such a
/// run, or for any curve but a polynomial cubic B-spline.
///
/// For a trace that ends a rounding past a crease of an offset's net: in (u, v) it turns at the
/// crease, and the last span, fitted across it, hooks round there, though its image runs
/// straight on. No bound through the surface's partials crosses the crease, so none is given:
/// the caller proves the curve's distance from what it is drawn for.
#[must_use]
pub fn smooth_short_ends(curve: &Curve, min_span: f64) -> Option<Curve> {
    const P: usize = 3;
    let (mut c, dim) = polynomial_form(curve)?;
    let mut changed = false;
    for start in [true, false] {
        let (&lo, &hi) = (c.knots().first()?, c.knots().last()?);
        let mut breaks = c.knots().to_vec();
        breaks.dedup();
        if !start {
            breaks.reverse();
        }
        // the run's inner joint: where the first span that is not under the floor starts
        let long = breaks
            .windows(2)
            .find(|w| matches!(w, [a, b] if (b - a).abs() >= min_span))?;
        let &joint = long.first()?;
        if c.degree() != P || joint == lo || joint == hi {
            continue;
        }
        let held = c.knots().iter().filter(|&&q| q == joint).count();
        let whole = c
            .refine(&vec![joint; P.saturating_sub(held)])
            .ok()
            .filter(|_| held < P)
            .unwrap_or_else(|| c.clone());
        let rest = if start {
            slice(&whole, joint, hi)?
        } else {
            slice(&whole, lo, joint)?
        };
        // the curve's end point, and the joint's point and derivative on the long span
        let (from, end, side) = if start {
            (rest.cpts().first()?, c.cpts().first()?, Side::Right)
        } else {
            (rest.cpts().last()?, c.cpts().last()?, Side::Left)
        };
        let to = if start { lo } else { hi };
        let lifted = |q: &CPoint| [q.x, q.y, if dim == 2 { 0.0 } else { q.z }];
        let d = *rest.derivs(joint, side, 1).ok()?.get(1)?;
        let (p0, p2, d) = (lifted(from), lifted(end), [d.x, d.y, d.z]);
        let point = |f: &dyn Fn(f64, f64, f64) -> f64| {
            let [x, y, z] = [0, 1, 2].map(|i| {
                let at = |v: &[f64; 3]| v.get(i).copied().unwrap_or(f64::NAN);
                f(at(&p0), at(&d), at(&p2))
            });
            CPoint::new(x, y, if dim == 2 { NOZ } else { z }, NOW)
        };
        // the parabola's middle point `m = p0 + (to - joint) d / 2`, raised to a cubic
        let h = to - joint;
        let near = point(&|a, d, _| a + h * d / 3.0);
        let far = point(&|a, d, b| (2.0 * (a + h * d / 2.0) + b) / 3.0);
        let mut pts = vec![*from, near, far, *end];
        let mut knots = [[joint; P + 1], [to; P + 1]].concat();
        if start {
            pts.reverse();
            knots.reverse();
        }
        let span = NlCurve::new(pts, P, knots).ok()?;
        c = if start {
            join(&span, &rest)?
        } else {
            join(&rest, &span)?
        };
        changed = true;
    }
    changed.then(|| Curve::from(BSplineCurve::from_nurb(c, dim, false)))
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
        /// The part of the box whose bound failed: `0` the whole box on the surface's net, `1`
        /// its part inside an extended offset's base, `2` a strip of it on the extension.
        part: u8,
        /// Why that part's bound failed.
        why: SpeedRefusal,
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
    /// A UV member's fit leaves its surface's domain, or crosses a crease of an offset's net
    /// its source keeps to one side of.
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
    let fit = match fit_family(k, members, budget, min_span)? {
        Ok(fit) => collapse_short_runs(k, members, fit, budget, min_span),
        Err(why) => return Ok(Err(why)),
    };
    let shortest = shortest_span(&fit);
    if shortest >= min_span {
        return Ok(Ok(fit));
    }
    // a run left under the floor for want of room (the fit took most of the budget): the
    // family fitted within half the budget, its runs collapsed within the whole, kept where
    // its shortest span is longer
    if let Ok(tight) = fit_family(k, members, 0.5 * budget, min_span)? {
        let tight = collapse_short_runs(k, members, tight, budget, min_span);
        if shortest_span(&tight) > shortest {
            return Ok(Ok(tight));
        }
    }
    Ok(Ok(fit))
}

/// The shortest span of the family's knot vector (infinite for none).
fn shortest_span(refit: &TraceRefit) -> f64 {
    refit
        .curves
        .first()
        .and_then(polynomial_form)
        .map_or(f64::INFINITY, |(c, _)| {
            let mut breaks = c.knots().to_vec();
            breaks.dedup();
            breaks
                .windows(2)
                .filter_map(|w| match w {
                    [a, b] => Some(b - a),
                    _ => None,
                })
                .fold(f64::INFINITY, f64::min)
        })
}

/// [`refit_trace_or_skip`] before its runs under the floor are collapsed.
fn fit_family(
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
    let (p, knots, before) = (first.degree(), first.knots().to_vec(), first.cpts().len());
    if sources
        .iter()
        .any(|(c, _)| c.degree() != p || c.knots() != knots.as_slice())
    {
        return Ok(Err(TraceSkip::KnotsDiffer));
    }
    // each member's budget in its own coordinates, and for a UV member its speed and domain
    let mut budgets = Vec::new();
    let mut images: Vec<Option<(f64, Extent2d, Vec<CreaseSide>)>> = Vec::new();
    let mut kept_spans: Vec<(f64, f64, TraceSkip)> = Vec::new();
    let mut clamped: Vec<(usize, NlCurve)> = Vec::new();
    let mut charges = vec![0.0_f64; members.len()];
    for (member, (m, (c, _))) in members.iter().zip(&sources).enumerate() {
        match m {
            TraceMember::Space(_) => {
                budgets.push(budget);
                images.push(None);
            }
            TraceMember::OnSurface(_, s) => {
                let b = match uv_budget(k, c, s, budget, member)? {
                    Ok(b) => b,
                    Err(why) => return Ok(Err(why)),
                };
                budgets.push(b.uv);
                images.push(Some((b.speed, b.domain, b.sides)));
                kept_spans.extend(b.kept_spans);
                if let Some((x, charge)) = b.clamped {
                    clamped.push((member, x));
                    if let Some(slot) = charges.get_mut(member) {
                        *slot = charge;
                    }
                }
            }
        }
    }
    for (member, x) in clamped {
        if let Some(slot) = sources.get_mut(member) {
            slot.0 = x;
        }
    }
    if !kept_spans.is_empty() {
        return Ok(
            refit_round_spans(k, members, &sources, kept_spans, budget, min_span)
                .and_then(|fit| charged(fit, &charges, budget)),
        );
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
            Some((speed, domain, sides)) => {
                if !inside(c, domain) || !keeps_sides(c, sides) {
                    return Ok(Err(TraceSkip::FitOffDomain { member }));
                }
                let charge = charges.get(member).copied().unwrap_or(0.0);
                bounds.push(up(up(speed * b) + charge));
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
        before,
        after,
    }))
}

/// The family fitted round spans kept as they are ([`UvBudget::kept_spans`]: a UV member's
/// span on both sides of a crease of an offset's net, whose image the fit could only follow
/// across the crease's jump): where each run of such spans starts and ends on a knot the
/// members hold `p` times (a C0 joint of the trace, or the curve's end), the members are cut
/// there exactly (a slice of their control points and knots), the runs kept as they are and
/// each part between refitted on its own ([`refit_trace_or_skip`], its own budgets and boxes),
/// a part not refitted kept as it is too, and the pieces joined again at the joints. A kept
/// span is the source's own control points on the source's own knots there (the members
/// hold the joints `p` times, so its evaluation reads nothing past them), so it is its
/// source exactly: no bound, no end moved. Each fit keeps its part's ends exactly, so the
/// joined members meet where their sources did; a member's bound is the largest of its parts'.
/// Where a run cannot be cut so, or no part is refitted, the first span's refusal stands.
fn refit_round_spans(
    k: &Kernel,
    members: &[TraceMember<'_>],
    sources: &[(NlCurve, u64)],
    mut spans: Vec<(f64, f64, TraceSkip)>,
    budget: f64,
    min_span: f64,
) -> core::result::Result<TraceRefit, TraceSkip> {
    let Some(&(_, _, refusal)) = spans.first() else {
        return Err(TraceSkip::NotFewer);
    };
    let Some((first, _)) = sources.first() else {
        return Err(refusal);
    };
    let (p, knots) = (first.degree(), first.knots());
    let (Some(&start), Some(&end)) = (knots.first(), knots.last()) else {
        return Err(refusal);
    };
    // the runs of kept spans, in order
    spans.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut runs: Vec<[f64; 2]> = Vec::new();
    for &(a, b, _) in &spans {
        match runs.last_mut() {
            Some(r) if a <= r[1] => r[1] = r[1].max(b),
            _ => runs.push([a, b]),
        }
    }
    // each cut on a joint held p times (or an end)
    let joint = |x: f64| x == start || x == end || knots.iter().filter(|&&q| q == x).count() == p;
    if runs.iter().any(|r| !(joint(r[0]) && joint(r[1]))) {
        return Err(refusal);
    }
    // the pieces: (from, to, kept)
    let mut pieces: Vec<(f64, f64, bool)> = Vec::new();
    let mut at = start;
    for r in &runs {
        if at < r[0] {
            pieces.push((at, r[0], false));
        }
        pieces.push((r[0], r[1], true));
        at = r[1];
    }
    if at < end {
        pieces.push((at, end, false));
    }
    let mut joined: Vec<Option<NlCurve>> = vec![None; sources.len()];
    let mut bounds = vec![0.0_f64; sources.len()];
    let mut fitted = false;
    for &(x, y, kept) in &pieces {
        let mut slices = Vec::new();
        for (c, dim) in sources {
            let Some(sl) = slice(c, x, y) else {
                return Err(refusal);
            };
            slices.push((sl, *dim));
        }
        let mut parts: Vec<NlCurve> = slices.iter().map(|(c, _)| c.clone()).collect();
        if !kept {
            let curves: Vec<Curve> = slices
                .iter()
                .map(|(c, dim)| Curve::from(BSplineCurve::from_nurb(c.clone(), *dim, false)))
                .collect();
            let part_members: Vec<TraceMember<'_>> = members
                .iter()
                .zip(&curves)
                .map(|(m, c)| match m {
                    TraceMember::Space(_) => TraceMember::Space(c),
                    TraceMember::OnSurface(_, s) => TraceMember::OnSurface(c, s),
                })
                .collect();
            // (a part the fitter does not take, or fails on, stays as it is: nothing that was
            // left as it was before refuses now)
            if let Ok(Ok(fit)) = refit_trace_or_skip(k, &part_members, budget, min_span) {
                let fits: Option<Vec<NlCurve>> = fit
                    .curves
                    .iter()
                    .zip(&parts)
                    .map(|(f, src)| {
                        let (f, _) = polynomial_form(f)?;
                        same_ends(&f, src).then_some(f)
                    })
                    .collect();
                if let Some(fits) = fits {
                    for (b, &fb) in bounds.iter_mut().zip(&fit.bounds) {
                        *b = b.max(fb);
                    }
                    parts = fits;
                    fitted = true;
                }
            }
        }
        for (slot, part) in joined.iter_mut().zip(parts) {
            *slot = match slot.take() {
                None => Some(part),
                Some(c) => match join(&c, &part) {
                    Some(j) => Some(j),
                    None => return Err(refusal),
                },
            };
        }
    }
    if !fitted {
        return Err(refusal);
    }
    let Some(out) = joined.into_iter().collect::<Option<Vec<NlCurve>>>() else {
        return Err(refusal);
    };
    let after = out.first().map_or(0, |c| c.cpts().len());
    if after >= first.cpts().len() {
        return Err(TraceSkip::NotFewer);
    }
    for (member, &bound) in bounds.iter().enumerate() {
        if bound.is_nan() || bound > budget {
            return Err(TraceSkip::PastBudget {
                member,
                bound,
                budget,
            });
        }
    }
    Ok(TraceRefit {
        curves: out
            .into_iter()
            .zip(sources)
            .map(|(c, (_, dim))| Curve::from(BSplineCurve::from_nurb(c, *dim, false)))
            .collect(),
        bounds,
        before: first.cpts().len(),
        after,
    })
}

/// Whether `s` is an offset that evaluates a point past its base's domain at that point
/// clamped into it (`OffsetSurface::select_surface` without extension: extension not allowed,
/// none held, neither periodic nor singular), and that domain is `domain`.
fn clamps_past(s: &Surface, base: Option<Extent2d>, domain: &Extent2d) -> bool {
    use crate::surface::surface::SurfaceKind;
    let SurfaceKind::OffsetSurface(o) = s.kind() else {
        return false;
    };
    let same = base.is_some_and(|b| {
        b.u_min() == domain.u_min()
            && b.u_max() == domain.u_max()
            && b.v_min() == domain.v_min()
            && b.v_max() == domain.v_max()
    });
    same && !o.allow_extension()
        && o.is_periodic() == [0, 0]
        && o.singularities() == 0
        && o.with_extended_base_surface(|e| e.is_none())
}

/// `fit` with each member's charge for a clamped source added to its bound, within `budget`.
fn charged(
    mut fit: TraceRefit,
    charges: &[f64],
    budget: f64,
) -> core::result::Result<TraceRefit, TraceSkip> {
    for (member, (b, &c)) in fit.bounds.iter_mut().zip(charges).enumerate() {
        *b = up(*b + c);
        if b.is_nan() || *b > budget {
            return Err(TraceSkip::PastBudget {
                member,
                bound: *b,
                budget,
            });
        }
    }
    Ok(fit)
}

/// The bound of a UV member's surface's partials ([`MoveBound::of_refit`]).
fn surface_bound(k: &Kernel, s: &Surface) -> Option<MoveBound> {
    MoveBound::of_refit(k, s)
}

/// `refit` with each maximal run of its spans under `min_span` collapsed into one C0 joint
/// where every member's bound plus its collapse bound stays within `budget` (module docs, "Runs
/// under the floor"); a run that cannot be collapsed so is kept as it is, and so is `refit`
/// where nothing is collapsed or the result would not have fewer control points than its
/// source.
fn collapse_short_runs(
    k: &Kernel,
    members: &[TraceMember<'_>],
    refit: TraceRefit,
    budget: f64,
    min_span: f64,
) -> TraceRefit {
    if !(min_span > 0.0 && min_span.is_finite()) || members.len() != refit.curves.len() {
        return refit;
    }
    let mut curves: Family = Vec::new();
    for c in &refit.curves {
        let Some(x) = polynomial_form(c) else {
            return refit;
        };
        curves.push(x);
    }
    // each collapse moves its members over its own parameters only (`[a, d]`, or the piece
    // before at the end): its bound adds to those of earlier collapses over the same
    // parameters, and the members' bounds grow by the largest such sum
    let mut regions: Vec<([f64; 2], Vec<f64>)> = Vec::new();
    let mut grown = vec![0.0_f64; refit.bounds.len()];
    let mut changed = false;
    let mut from = f64::NEG_INFINITY;
    // (each pass collapses a run or moves past it: at most one pass per knot)
    let passes = curves.first().map_or(0, |(c, _)| c.knots().len());
    for _ in 0..passes {
        let Some(run) = curves
            .first()
            .and_then(|(c, _)| short_run(c.knots(), min_span, from))
        else {
            break;
        };
        let collapsed = collapse_run(k, members, &curves, run).map(|(next, extra, over)| {
            // (the extra over earlier collapses meeting these parameters: one ending where
            // this one starts moves nothing there, the joint's point is kept to the bit)
            let mut sum = extra;
            for (r, s) in &regions {
                if r[0] < over[1] && over[0] < r[1] {
                    for (x, y) in sum.iter_mut().zip(s) {
                        *x = up(*x + y);
                    }
                }
            }
            (next, sum, over)
        });
        let fits = |sum: &[f64]| {
            refit
                .bounds
                .iter()
                .zip(sum.iter().zip(&grown))
                .all(|(&b, (&e, &g))| up(b + e.max(g)) <= budget)
        };
        match collapsed.filter(|(_, sum, _)| fits(sum)) {
            Some((next, sum, over)) => {
                for (g, e) in grown.iter_mut().zip(&sum) {
                    *g = g.max(*e);
                }
                regions.push((over, sum));
                curves = next;
                changed = true;
                // (the span starting at `a` is the moved piece's first now, not under the
                // floor: the next run starts past it)
                from = run[0];
            }
            None => from = run[1],
        }
    }
    let after = curves.first().map_or(0, |(c, _)| c.cpts().len());
    if !changed || after >= refit.before {
        return refit;
    }
    let bounds = refit
        .bounds
        .iter()
        .zip(&grown)
        .map(|(&b, &g)| up(b + g))
        .collect();
    TraceRefit {
        curves: curves
            .into_iter()
            .map(|(c, dim)| Curve::from(BSplineCurve::from_nurb(c, dim, false)))
            .collect(),
        bounds,
        before: refit.before,
        after,
    }
}

/// A family's members as polynomial NLib curves with their dimensions.
type Family = Vec<(NlCurve, u64)>;

/// The first maximal run `[a, b]` of spans under `min_span` of the clamped knot vector
/// `knots` starting at `from` or later, but for one that is the whole domain.
fn short_run(knots: &[f64], min_span: f64, from: f64) -> Option<[f64; 2]> {
    let mut breaks = knots.to_vec();
    breaks.dedup();
    let (&lo, &hi) = (breaks.first()?, breaks.last()?);
    let mut run: Option<[f64; 2]> = None;
    for w in breaks.windows(2) {
        let [a, b] = *w else {
            continue;
        };
        if a < from {
            continue;
        }
        if b - a < min_span {
            run = Some(match run {
                Some([x, _]) => [x, b],
                None => [a, b],
            });
        } else if run.is_some() {
            break;
        }
    }
    run.filter(|r| !(r[0] == lo && r[1] == hi))
}

/// The family `curves` (one clamped knot vector and degree) with the run `[a, b]` collapsed
/// into one C0 joint (module docs), and each member's collapse bound (in space; for a UV
/// member its image's); `None` where it cannot be collapsed or bounded so.
fn collapse_run(
    k: &Kernel,
    members: &[TraceMember<'_>],
    curves: &[(NlCurve, u64)],
    [a, b]: [f64; 2],
) -> Option<(Family, Vec<f64>, [f64; 2])> {
    let (first, _) = curves.first()?;
    let p = first.degree();
    let kv = first.knots();
    let (&lo, &hi) = (kv.first()?, kv.last()?);
    if !(lo <= a && a < b && b <= hi) || p == 0 {
        return None;
    }
    // into the piece after the run, or at the curve's end the one before it
    let right = b < hi;
    if !right && a <= lo {
        return None;
    }
    let held = |x: f64| kv.iter().filter(|&&q| q == x).count();
    // the piece's far joint: the next knot past the run (or the end), held p times after the
    // insertion below, so the collapse moves the members over the run and one span only
    let far = if right {
        kv.iter().copied().find(|&q| q > b)?
    } else {
        kv.iter().rev().copied().find(|&q| q < a)?
    };
    let mut insert = Vec::new();
    for x in [a, b, far] {
        if x > lo && x < hi {
            insert.extend(core::iter::repeat_n(x, p.saturating_sub(held(x))));
        }
    }
    let len = b - a;
    let mut out = Vec::new();
    let mut extra = Vec::new();
    for (m, (c, dim)) in members.iter().zip(curves) {
        let r = if insert.is_empty() {
            c.clone()
        } else {
            c.refine(&insert).ok()?
        };
        let (rk, rp) = (r.knots(), r.cpts());
        let last = rp.len().checked_sub(1)?;
        // the point at a knot held p times (the one before its first copy) or at an end
        let at = |x: f64| -> Option<usize> {
            if x == lo {
                Some(0)
            } else if x == hi {
                Some(last)
            } else {
                rk.iter().position(|&q| q == x)?.checked_sub(1)
            }
        };
        let (ja, jb, jf) = (at(a)?, at(b)?, at(far)?);
        let dist = |x: &CPoint, y: &CPoint| {
            let dz = if *dim == 2 { 0.0 } else { x.z - y.z };
            det::hypot(det::hypot(x.x - y.x, x.y - y.y), dz)
        };
        // the joint's point, the point it replaces, and the piece's points (old parameters)
        let (keep, gone, piece) = if right {
            (*rp.get(ja)?, jb, (jb, jf))
        } else {
            (*rp.get(jb)?, ja, (jf, ja))
        };
        // D: the run's image lies in the hull of its points
        let run_size = rp
            .get(ja..=jb)?
            .iter()
            .map(|q| dist(q, &keep))
            .fold(0.0_f64, f64::max);
        // L: the piece's derivative's control points, with the point replaced and without
        #[allow(clippy::cast_precision_loss)]
        let pf = p as f64;
        let mut speed = 0.0_f64;
        for j in piece.0..piece.1 {
            let (q0, q1) = (rp.get(j)?, rp.get(j + 1)?);
            let (s0, s1) = (
                if j == gone { &keep } else { q0 },
                if j + 1 == gone { &keep } else { q1 },
            );
            let h = rk.get(j + p + 1)? - rk.get(j + 1)?;
            if !(h > 0.0 && h.is_finite()) {
                return None;
            }
            speed = speed.max(up(pf * dist(q0, q1).max(dist(s0, s1)) / h));
        }
        // (the points' rounding in the refinement and the moved knots: a few units in the last
        // place of the largest coordinate)
        let scale = rp
            .iter()
            .map(|q| {
                q.x.abs()
                    .max(q.y.abs())
                    .max(if *dim == 2 { 0.0 } else { q.z.abs() })
            })
            .fold(0.0_f64, f64::max);
        let e = up(run_size + up(speed * len) + 64.0 * f64::EPSILON * scale);
        // the collapsed member
        let (pts, knots): (Vec<CPoint>, Vec<f64>) = if right {
            let mut pts = rp.get(..=ja)?.to_vec();
            pts.extend_from_slice(rp.get(jb + 1..)?);
            let scale = (far - a) / (far - b);
            let mut knots: Vec<f64> = rk.iter().copied().filter(|&q| q <= a).collect();
            knots.extend(rk.iter().copied().filter(|&q| q > b).map(|q| {
                if q >= far {
                    q
                } else {
                    a + (q - b) * scale
                }
            }));
            (pts, knots)
        } else {
            let mut pts = rp.get(..ja)?.to_vec();
            pts.extend_from_slice(rp.get(jb..)?);
            let scale = (b - far) / (a - far);
            let mut knots: Vec<f64> = rk
                .iter()
                .copied()
                .filter(|&q| q < a)
                .map(|q| if q <= far { q } else { far + (q - far) * scale })
                .collect();
            knots.extend(rk.iter().copied().filter(|&q| q >= b));
            (pts, knots)
        };
        if !knots.windows(2).all(|w| matches!(w, [x, y] if x <= y)) {
            return None;
        }
        let collapsed = NlCurve::new(pts, p, knots).ok()?;
        let bound = match m {
            TraceMember::Space(_) => e,
            TraceMember::OnSurface(_, s) => {
                // the box of the run's and the piece's points: the old curve over [a, far]
                // lies in their hull, the new one over it in the hull of a part of them
                let span = rp.get(ja.min(jf)..=jb.max(jf))?;
                let lo_hi = |f: fn(&CPoint) -> f64| {
                    [
                        span.iter().map(f).fold(f64::INFINITY, f64::min),
                        span.iter().map(f).fold(f64::NEG_INFINITY, f64::max),
                    ]
                };
                let (su, sv, jump) = surface_bound(k, s)?
                    .speed_over_across_knots(lo_hi(|q| q.x), lo_hi(|q| q.y))
                    .ok()?;
                up(up(up(det::hypot(su, sv)) * e) + jump)
            }
        };
        if !bound.is_finite() {
            return None;
        }
        out.push((collapsed, *dim));
        extra.push(bound);
    }
    // (the parameters the collapse moves the members over)
    let over = if right { [a, far] } else { [far, b] };
    Some((out, extra, over))
}

/// The part of the clamped curve `c` over `[x, y]`, each a knot it holds `p` times or an end
/// of it: its own control points and knots there, the ends clamped (exact, no knot inserted);
/// `None` for any other cut.
fn slice(c: &NlCurve, x: f64, y: f64) -> Option<NlCurve> {
    let (p, kv, pts) = (c.degree(), c.knots(), c.cpts());
    let n = pts.len();
    let clamped = |r: &[f64]| r.iter().all(|&q| Some(&q) == r.first());
    if !(x < y && kv.len() == n + p + 1 && clamped(kv.get(..=p)?) && clamped(kv.get(n..)?)) {
        return None;
    }
    // (f: the knot index after which the part's inner knots start, s its first point)
    let (s, inner_from) = if Some(&x) == kv.first() {
        (0, p + 1)
    } else {
        let f = kv.iter().position(|&q| q == x)?;
        if kv.iter().filter(|&&q| q == x).count() != p {
            return None;
        }
        (f.checked_sub(1)?, f + p)
    };
    let (e, inner_to) = if Some(&y) == kv.last() {
        (n - 1, n)
    } else {
        let g = kv.iter().position(|&q| q == y)?;
        if kv.iter().filter(|&&q| q == y).count() != p {
            return None;
        }
        (g.checked_sub(1)?, g)
    };
    if !(s < e && inner_from <= inner_to) {
        return None;
    }
    let mut knots = vec![x; p + 1];
    knots.extend_from_slice(kv.get(inner_from..inner_to)?);
    knots.extend(core::iter::repeat_n(y, p + 1));
    NlCurve::new(pts.get(s..=e)?.to_vec(), p, knots).ok()
}

/// Whether `f` runs over the same parameters as `src`, from the same point to the same point.
fn same_ends(f: &NlCurve, src: &NlCurve) -> bool {
    f.degree() == src.degree()
        && f.knots().first() == src.knots().first()
        && f.knots().last() == src.knots().last()
        && f.cpts().first() == src.cpts().first()
        && f.cpts().last() == src.cpts().last()
}

/// `a` then `b` (both clamped, of one degree, `b` starting where `a` ends, at the same point) as
/// one curve, the joint held `p` times; `None` where they do not meet so.
fn join(a: &NlCurve, b: &NlCurve) -> Option<NlCurve> {
    let p = a.degree();
    let (ka, kb) = (a.knots(), b.knots());
    let (Some(&ya), Some(&xb), Some(&qa), Some(qb)) =
        (ka.last(), kb.first(), a.cpts().last(), b.cpts().first())
    else {
        return None;
    };
    if b.degree() != p || ya != xb || qa != *qb {
        return None;
    }
    let mut pts = a.cpts().to_vec();
    pts.extend_from_slice(b.cpts().get(1..)?);
    let mut knots = ka.get(..ka.len().checked_sub(1)?)?.to_vec();
    knots.extend_from_slice(kb.get(p + 1..)?);
    NlCurve::new(pts, p, knots).ok()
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
) -> Result<core::result::Result<UvBudget, TraceSkip>> {
    let Some(speed) = surface_bound(k, s) else {
        return Ok(Err(TraceSkip::SurfaceUnbounded { member }));
    };
    // an offset that evaluates past its base's domain on the extension it holds: the
    // extension's bound there (module docs)
    let extension = MoveBound::of_offset_extension(k, s);
    // the domain both curves must stay in: the surface's own, and for an offset that holds no
    // extension (or wraps or clamps past its base, a periodic or singular one) only the part of
    // it on its base's net, where its bound reads (a closed loft's offset: its seam at u = 0 = 1)
    let natural = s.natural_uv_domain_with_nurb(k)?;
    let domain = match (speed.offset_domain(), &extension) {
        (Some(base), None) => {
            let (u0, u1) = (
                natural.u_min().max(base.u_min()),
                natural.u_max().min(base.u_max()),
            );
            let (v0, v1) = (
                natural.v_min().max(base.v_min()),
                natural.v_max().min(base.v_max()),
            );
            if !(u0 <= u1 && v0 <= v1) {
                return Ok(Err(TraceSkip::OffDomain { member }));
            }
            Extent2d::from_points(Point2::new(u0, v0), Point2::new(u1, v1))
        }
        _ => natural,
    };
    // a source past the domain of an offset that clamps there: its control points clamped
    // into the domain, the move charged (module docs, "A source past a clamping offset")
    let clamped = if inside(c, &domain) {
        None
    } else if clamps_past(s, speed.offset_domain(), &domain) {
        let pts: Vec<CPoint> = c
            .cpts()
            .iter()
            .map(|q| {
                let at = domain.clamp_point(Point2::new(q.x, q.y));
                CPoint::new(at.x, at.y, q.z, q.w)
            })
            .collect();
        let delta = c
            .cpts()
            .iter()
            .zip(&pts)
            .map(|(a, b)| det::hypot(a.x - b.x, a.y - b.y))
            .fold(0.0_f64, f64::max);
        Some((
            NlCurve::new(pts, c.degree(), c.knots().to_vec())?,
            up(delta),
        ))
    } else {
        return Ok(Err(TraceSkip::OffDomain { member }));
    };
    let c = clamped.as_ref().map_or(c, |(x, _)| x);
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
    // (a clamp's move within the boxes' growth: both points the bound reads in one box)
    if clamped.as_ref().is_some_and(|(_, delta)| *delta > g) {
        return Ok(Err(TraceSkip::OffDomain { member }));
    }
    let p = c.degree();
    let knots = c.knots();
    let (mut lu, mut lv) = (0.0_f64, 0.0_f64);
    let mut jump = 0.0_f64;
    let mut sides: Vec<CreaseSide> = Vec::new();
    let mut kept_spans: Vec<(f64, f64, TraceSkip)> = Vec::new();
    let ends = [pts.first().copied(), pts.last().copied()];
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
        let mut ub = lo_hi(|q| q.x, domain.u_min(), domain.u_max());
        let mut vb = lo_hi(|q| q.y, domain.v_min(), domain.v_max());
        // a crease of an offset's net in the box (a knot line not proved G1, where the offset's
        // normal jumps): the span's polygon on one side of it, the box is cut to that side and
        // the fit must stay there too over the span (checked after the fit, `sides`); a polygon
        // on both sides is left to the bound's refusal
        let mut straddles = false;
        for (dir, kn) in speed.unproved_knot_lines(ub, vb, budget) {
            let range = if dir == 0 { &mut ub } else { &mut vb };
            let mut kept = false;
            for above in [true, false] {
                let side = CreaseSide {
                    span: [*a, *b],
                    dir,
                    kn,
                    above,
                };
                if side.holds(poly, ends) {
                    if above {
                        range[0] = range[0].max(kn);
                    } else {
                        range[1] = range[1].min(kn);
                    }
                    sides.push(side);
                    kept = true;
                    break;
                }
            }
            straddles |= !kept;
        }
        // (a box holding a knot line where the offset's net is only C0: cut there, the
        // offset's jump across proved small and taken off the budget, module docs)
        let over = match speed.speed_over_across_knots(ub, vb) {
            Ok((su, sv, j)) if j < budget => {
                jump = jump.max(j);
                Ok((su, sv))
            }
            // (a jump the budget does not cover: the net turns at the line)
            Ok(_) => Err((0, SpeedRefusal::KnotJump)),
            Err(whole) => match extension.as_ref() {
                Some((ext, base)) => split_speed(&speed, ext, base, ub, vb),
                None => Err((0, whole)),
            },
        };
        let (su, sv) = match over {
            Ok(b) => b,
            Err((part, why)) => {
                let [u0, u1] = ub;
                let [v0, v1] = vb;
                let skip = TraceSkip::SpeedUnproved {
                    member,
                    boxed: [u0, u1, v0, v1],
                    part,
                    why,
                };
                // (a span on both sides of a crease: kept as it is if the family can be cut
                // round it, `refit_round_spans`; its box holds no bound the rest needs)
                if straddles {
                    kept_spans.push((*a, *b, skip));
                    continue;
                }
                return Ok(Err(skip));
            }
        };
        lu = lu.max(su);
        lv = lv.max(sv);
    }
    // (every span on both sides of a crease: nothing between them to refit)
    if let (Some(&(_, _, skip)), true) = (kept_spans.first(), lu == 0.0 && lv == 0.0) {
        return Ok(Err(skip));
    }
    let hyp = up(det::hypot(lu, lv));
    // (budget / hyp rounded down, so that hyp times it, rounded up, stays within the budget)
    // (less the offset's largest jump across a C0 knot line a span's box holds)
    // (a clamped source: its move, `hyp` times the control points' largest move, charged)
    let charge = clamped.as_ref().map_or(0.0, |(_, delta)| up(hyp * delta));
    let uv = ((budget - jump - charge) / hyp * (1.0 - 4.0 * f64::EPSILON)).min(g);
    if !(hyp.is_finite() && hyp > 0.0 && uv > 0.0) {
        return Ok(Err(TraceSkip::SurfaceUnbounded { member }));
    }
    Ok(Ok(UvBudget {
        clamped: clamped.map(|(x, _)| (x, charge)),
        uv,
        speed: hyp,
        domain,
        sides,
        kept_spans,
    }))
}

/// A side of a crease of an offset's net that a source span keeps to ([`uv_budget`]): its fit
/// must keep to it too over the span's parameters (its box's bound holds there only).
#[derive(Clone, Copy, Debug)]
struct CreaseSide {
    /// The source span's parameters.
    span: [f64; 2],
    /// The crease's direction (0 a line of constant u) and knot.
    dir: usize,
    kn: f64,
    /// Whether the span keeps to the side past the knot (else before it).
    above: bool,
}

impl CreaseSide {
    /// Whether the polygon `poly` keeps to the side strictly, but for the curve's own end
    /// points (`ends`, kept exactly by the fit), which may lie on the crease: then the curve
    /// off its ends is strictly on the side (a convex combination with a share of a point
    /// strictly there), where the offset reads that side's net alone; on the crease itself it
    /// is only at an end, where the fit and its source are one point.
    fn holds(&self, poly: &[CPoint], ends: [Option<CPoint>; 2]) -> bool {
        poly.iter().all(|q| {
            let x = if self.dir == 0 { q.x } else { q.y };
            let strictly = if self.above { x > self.kn } else { x < self.kn };
            strictly || (x == self.kn && ends.iter().any(|e| e.is_some_and(|e| e == *q)))
        })
    }
}

/// A UV member's budget in UV, its surface's speed bound, its domain and the sides of creases
/// its spans keep to ([`uv_budget`]).
struct UvBudget {
    /// A source past the domain of an offset that clamps there: its control points clamped
    /// into the domain (the curve fitted in its place), and the 3D charge of that move.
    clamped: Option<(NlCurve, f64)>,
    uv: f64,
    speed: f64,
    domain: Extent2d,
    sides: Vec<CreaseSide>,
    /// The spans (their parameters) whose polygons lie on both sides of a crease, unbounded,
    /// with the refusal each box's bound gave: the family is fitted round them or not at all.
    kept_spans: Vec<(f64, f64, TraceSkip)>,
}

/// Whether the fit `c` keeps to each side over its span: the control points of every fit span
/// meeting the span's parameters (the fit there lies in their hull) on that side.
fn keeps_sides(c: &NlCurve, sides: &[CreaseSide]) -> bool {
    let p = c.degree();
    let (knots, pts) = (c.knots(), c.cpts());
    let ends = [pts.first().copied(), pts.last().copied()];
    sides.iter().all(|sd| {
        (p..pts.len()).all(|i| {
            let (Some(&a), Some(&b)) = (knots.get(i), knots.get(i + 1)) else {
                return true;
            };
            if a >= b || b <= sd.span[0] || a >= sd.span[1] {
                return true;
            }
            i.checked_sub(p)
                .and_then(|j| pts.get(j..=i))
                .is_some_and(|poly| sd.holds(poly, ends))
        })
    })
}

/// The partial bounds of an offset over a box that runs past its base's domain `base`: the
/// base's over the box's part inside it, the extension's over the strips outside it (the
/// strips and that part cover the box), the larger of each. The part (`1` inside, `2` a strip)
/// and the reason where one is not proved.
fn split_speed(
    inner: &MoveBound,
    ext: &MoveBound,
    base: &Extent2d,
    [u0, u1]: [f64; 2],
    [v0, v1]: [f64; 2],
) -> core::result::Result<(f64, f64), (u8, SpeedRefusal)> {
    let (bu0, bu1, bv0, bv1) = (base.u_min(), base.u_max(), base.v_min(), base.v_max());
    let mut parts: Vec<(&MoveBound, u8, [f64; 2], [f64; 2])> = Vec::new();
    // inside the base's domain
    let (iu, iv) = ([u0.max(bu0), u1.min(bu1)], [v0.max(bv0), v1.min(bv1)]);
    if iu[0] <= iu[1] && iv[0] <= iv[1] {
        parts.push((inner, 1, iu, iv));
    }
    // the strips past each side, whole across u past the u sides and within them past the v
    if u0 < bu0 {
        parts.push((ext, 2, [u0, u1.min(bu0)], [v0, v1]));
    }
    if u1 > bu1 {
        parts.push((ext, 2, [u0.max(bu1), u1], [v0, v1]));
    }
    let mid = [u0.max(bu0), u1.min(bu1)];
    if mid[0] <= mid[1] {
        if v0 < bv0 {
            parts.push((ext, 2, mid, [v0, v1.min(bv0)]));
        }
        if v1 > bv1 {
            parts.push((ext, 2, mid, [v0.max(bv1), v1]));
        }
    }
    let (mut lu, mut lv) = (0.0_f64, 0.0_f64);
    for (bound, part, u, v) in parts {
        let (su, sv) = bound.speed_over_or_why(u, v).map_err(|why| (part, why))?;
        lu = lu.max(su);
        lv = lv.max(sv);
    }
    Ok((lu, lv))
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
