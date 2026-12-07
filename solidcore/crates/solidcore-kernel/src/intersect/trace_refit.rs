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
//! | [`respace`]       | none     |
//! | [`ParamMap`]      | none     |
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
    let mut images: Vec<Option<(f64, Extent2d, Vec<CreaseSide>)>> = Vec::new();
    let mut kept_spans: Vec<(f64, f64, TraceSkip)> = Vec::new();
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
            }
        }
    }
    if !kept_spans.is_empty() {
        return Ok(refit_round_spans(
            k, members, &sources, kept_spans, budget, min_span,
        ));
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

/// The family `refit` (its curves on one clamped knot vector) with no span shorter than
/// `min_span` in parameter, where its spans under it lie in pieces between joints: knots every
/// member holds `p` times (a C0 joint: a corner held, the end of a kept run) or the ends. Each
/// piece is moved onto new parameters by its own affine map, a piece holding a span under
/// `min_span` stretched until that span is `min_span`, the others shrunk by one factor so the
/// family keeps its domain; the control points are not touched. Within a piece the B-spline
/// basis on the mapped knots at the mapped parameter is the basis at the old one (the basis is
/// invariant under an affine map of all its knots and its parameter), and a span next to a
/// joint held `p` times reads only knots on its own side of it (and the joint), so each piece's
/// image is its old image point for point: every member at a new parameter is where it was at
/// the old one, the members still meet where they met, and each bound holds as the distance to
/// the source at the old parameter.
///
/// The map moves parameters by up to about `min_span`: a curve the caller keeps on the old
/// parameters (an edge's 3D curve, or its other trims, read with this one at one edge
/// parameter) is then that far apart from the respaced members at equal parameters, though
/// not as curves. Such a caller maps those curves too ([`ParamMap::apply`]), or does not
/// respace. `None` where nothing is under `min_span` or no such map keeps every span at
/// `min_span` or more (a single piece, or too little room in the other pieces): the caller
/// keeps the refit as it is.
#[must_use]
pub fn respace(refit: &TraceRefit, min_span: f64) -> Option<(TraceRefit, ParamMap)> {
    if !(min_span.is_finite() && min_span > 0.0) {
        return None;
    }
    let mut members: Vec<(&BSplineCurve, NlCurve)> = Vec::new();
    for c in &refit.curves {
        let CurveKind::BSpline(b) = c.kind() else {
            return None;
        };
        members.push((b, b.nurb_ref().ok()?.clone()));
    }
    let (_, first) = members.first()?;
    let (p, knots) = (first.degree(), first.knots().to_vec());
    if members
        .iter()
        .any(|(_, c)| c.degree() != p || c.knots() != knots.as_slice())
    {
        return None;
    }
    let (&lo, &hi) = (knots.first()?, knots.last()?);
    // the distinct knots and how often each is held
    let mut breaks: Vec<(f64, usize)> = Vec::new();
    for &q in &knots {
        match breaks.last_mut() {
            Some((v, m)) if *v == q => *m += 1,
            _ => breaks.push((q, 1)),
        }
    }
    let wide = |w: &[(f64, usize)]| matches!(w, [a, b] if b.0 - a.0 >= min_span);
    if breaks.windows(2).all(wide) {
        return None;
    }
    // the pieces between joints: (from, to, shortest span)
    let mut pieces: Vec<(f64, f64, f64)> = Vec::new();
    let mut from = lo;
    let mut shortest = f64::INFINITY;
    for w in breaks.windows(2) {
        let [(a, _), (b, held)] = *w else {
            return None;
        };
        shortest = shortest.min(b - a);
        if b == hi || held >= p {
            pieces.push((from, b, shortest));
            from = b;
            shortest = f64::INFINITY;
        }
    }
    // the stretched pieces' lengths, and the factor the others shrink by
    let stretched: f64 = pieces
        .iter()
        .filter(|x| x.2 < min_span)
        .map(|x| (x.1 - x.0) * (min_span / x.2))
        .sum();
    let rest: f64 = pieces
        .iter()
        .filter(|x| x.2 >= min_span)
        .map(|x| x.1 - x.0)
        .sum();
    let shrink = (hi - lo - stretched) / rest;
    let room = pieces
        .iter()
        .filter(|x| x.2 >= min_span)
        .all(|x| x.2 * shrink >= min_span);
    if !(shrink.is_finite() && shrink > 0.0 && shrink <= 1.0 && room) {
        return None;
    }
    // each piece's map (a joint is its piece's end, the next one's start)
    let mut map = ParamMap {
        lo,
        hi,
        pieces: Vec::new(),
    };
    let mut at = lo;
    for x in &pieces {
        let scale = if x.2 < min_span {
            min_span / x.2
        } else {
            shrink
        };
        map.pieces.push((x.0, at, scale));
        at += (x.1 - x.0) * scale;
    }
    let mapped: Vec<f64> = knots.iter().map(|&q| map.at(q)).collect();
    let mut breaks_new = mapped.clone();
    breaks_new.dedup();
    if !breaks_new
        .windows(2)
        .all(|w| matches!(w, [a, b] if b - a >= min_span))
    {
        return None;
    }
    let mut curves = Vec::new();
    for (b, c) in &members {
        let moved = NlCurve::new(c.cpts().to_vec(), p, mapped.clone()).ok()?;
        curves.push(Curve::from(BSplineCurve::from_nurb(moved, b.dim(), false)));
    }
    Some((
        TraceRefit {
            curves,
            bounds: refit.bounds.clone(),
            before: refit.before,
            after: refit.after,
        },
        map,
    ))
}

/// The parameter map of a [`respace`]: affine on each piece between its joints, the identity
/// at and outside the ends of the family's domain (which it keeps).
#[derive(Clone, Debug, PartialEq)]
pub struct ParamMap {
    lo: f64,
    hi: f64,
    /// Each piece's old start, new start and scale, in order.
    pieces: Vec<(f64, f64, f64)>,
}

impl ParamMap {
    /// The new parameter of the old parameter `t`.
    #[must_use]
    pub fn at(&self, t: f64) -> f64 {
        if t <= self.lo || t >= self.hi {
            return t;
        }
        match self.pieces.iter().rfind(|x| x.0 <= t) {
            Some(&(a, start, scale)) => start + (t - a) * scale,
            None => t,
        }
    }

    /// The parameters where the map changes its scale: the domain's ends and the joints.
    fn joints(&self) -> impl Iterator<Item = f64> + '_ {
        self.pieces
            .iter()
            .map(|x| x.0)
            .chain(core::iter::once(self.hi))
    }

    /// The B-spline `c` on the new parameters, point for point: `c` at the old parameter `t` is
    /// the result at `at(t)`, for a curve read on the family's parameter (an edge's 3D curve
    /// or another trim of it, with the respaced members at one parameter). Each joint inside
    /// `c`'s domain is first inserted until `c` holds it `p` times (exact: knot insertion
    /// keeps the curve), so each piece is moved by its own affine map as in [`respace`].
    /// `None` for a curve that is not a B-spline, whose domain does not hold the map's, or whose
    /// mapped knots would not keep their order.
    #[must_use]
    pub fn apply(&self, c: &Curve) -> Option<Curve> {
        let CurveKind::BSpline(b) = c.kind() else {
            return None;
        };
        let moved = self.mapped(b)?;
        Some(Curve::from(BSplineCurve::from_nurb(moved, b.dim(), false)))
    }

    /// [`ParamMap::apply`] on `c` itself (the curve object kept, its owner and identity with
    /// it, its B-spline's NURB replaced): `false`, and `c` untouched, where `apply` is `None`.
    pub fn apply_in_place(&self, c: &mut Curve) -> bool {
        let moved = match c.kind() {
            CurveKind::BSpline(b) => self.mapped(b),
            _ => None,
        };
        let Some(moved) = moved else {
            return false;
        };
        match c.kind_mut() {
            CurveKind::BSpline(b) => b.set_from_gw_nurb(Some(&moved)).is_ok(),
            _ => false,
        }
    }

    /// `b`'s NURB with the joints inserted `p` times and its knots mapped ([`ParamMap::apply`]).
    fn mapped(&self, b: &BSplineCurve) -> Option<NlCurve> {
        let nurb = b.nurb_ref().ok()?;
        let p = nurb.degree();
        let knots = nurb.knots();
        let (&k0, &k1) = (knots.first()?, knots.last()?);
        if !(k0 <= self.lo && self.hi <= k1) {
            return None;
        }
        let mut insert = Vec::new();
        for x in self.joints() {
            if x > k0 && x < k1 {
                let held = knots.iter().filter(|&&q| q == x).count();
                insert.extend(core::iter::repeat_n(x, p.saturating_sub(held)));
            }
        }
        let refined = if insert.is_empty() {
            nurb.clone()
        } else {
            nurb.refine(&insert).ok()?
        };
        let mapped: Vec<f64> = refined.knots().iter().map(|&q| self.at(q)).collect();
        if !mapped.windows(2).all(|w| matches!(w, [a, b] if a <= b)) {
            return None;
        }
        NlCurve::new(refined.cpts().to_vec(), p, mapped).ok()
    }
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
    let Some(speed) = MoveBound::of(k, s, 0.0) else {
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
    let uv = ((budget - jump) / hyp * (1.0 - 4.0 * f64::EPSILON)).min(g);
    if !(hyp.is_finite() && hyp > 0.0 && uv > 0.0) {
        return Ok(Err(TraceSkip::SurfaceUnbounded { member }));
    }
    Ok(Ok(UvBudget {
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
