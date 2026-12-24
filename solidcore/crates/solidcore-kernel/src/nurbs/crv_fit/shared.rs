//! A family of curves on one knot vector refitted together on a coarser one: the clamped
//! splines of the family's degree, on one knot vector whose knots are among the family's, each
//! through its source's two end points (and, when asked, leaving and reaching them with the
//! source's end derivatives), with a certified bound of how far each is from its source.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`fit_shared_knots`] | none     |
//! | [`SharedFit`]        | none     |
//! | [`HeldKnot`]         | none     |
//!
//! **What for.** A construction that writes several curves on one dense knot vector (the rows
//! of a surface's net, its edges and their curves on other surfaces, all cubic Hermite pieces
//! with knots held three times) keeps them on one parameter by giving them one knot vector.
//! Refitting each alone would give each its own knots, and the curves that must meet (a
//! surface's boundary row and the edge on it) would meet only within the two fits' bounds.
//! Fitted here, they keep one knot vector: a boundary row and an edge given as the same curve
//! are fitted to the same curve, since the fit is linear in the points (it solves one system).
//!
//! **The fit.** The knots are a subset of the source's distinct inner knots, each held at most
//! as many times as the source holds it, starting from the knots the caller holds
//! ([`HeldKnot`]). Each round fits every curve by least squares on the same samples (`2 (p + 1)`
//! parameters at even steps strictly inside each of the source's spans: every span of the fit
//! holds at least `p + 1` distinct parameters, so the normal equations are regular), the end
//! points (and the end derivatives) held. A rational curve is fitted in its homogeneous
//! coordinates, which is linear, and its weights come from the fit. One banded normal matrix
//! serves every curve and every coordinate: the one [`approx_end_directions`] solves with
//! ([`free_normal_matrix`]), over the control points the ends do not hold.
//!
//! [`approx_end_directions`]: super::end_directions::approx_end_directions
//!
//! **The certificate.** Each curve is certified span by span against its source
//! ([`certified_distance_by_span`], or [`certified_rational_distance_by_span`] for a rational
//! curve): both curves are refined onto the union of their breakpoints, the source's, and on each
//! common span the difference lies in the convex hull of its control points; every rounding is
//! counted. A 2D curve is certified as the 3D curve with z = 0 (each coordinate copied, exact).
//!
//! **The search.** While a span of the fit has a curve past its budget there, the source knot
//! nearest that span's middle is added (one per span a round); a span of the fit with no source
//! knot left inside (a run of such spans) raises the multiplicity of its least smooth knots by one
//! instead, where the sources' highest derivative (of order at most 2) jumps most for their
//! budgets (the roughest, and those at least half as rough): up to `p - 1` (a joint
//! with one continuous derivative, what a cubic Hermite source has at its stations), and up to
//! the source's own (at most `p`) only in a round where nothing else is left to add.
//! Each round adds at least one knot, so the search ends within the source's knot count; with
//! every knot held as often as the source holds it, the fit's space holds the source and the
//! least-squares fit is the source (up to rounding). The search stops on a fit within every
//! budget, or when no span past its budget can take a knot (a budget below the rounding the
//! certificate counts). A fit with as many control points as the source, or more, is not made:
//! the source is returned as it is, bound 0.
//!
//! Numerics: the samples, the normal equations and the solve are plain floating point (a
//! least-squares solve is not a certificate); the bounds are the certificate's.
//!
//! Deviations: none (no upstream counterpart).

use crate::error::nurbs::NurbsFailure;
use crate::error::query::QueryFailure;
use crate::error::{Result, SolidError};
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_deviation::{
    certified_distance_by_span, certified_rational_distance_by_span, SpanDistance,
};
use crate::nurbs::crv_fit::end_directions::free_normal_matrix;
use crate::nurbs::knots::{KnotVector, Side, MAX_DEGREE};
use crate::nurbs::math::{CPoint, NOW, NOZ};

const OP: &str = "nurbs::crv_fit::shared::fit_shared_knots";

/// An inner knot of the source that the fit keeps, at least `multiplicity` times
/// ([`fit_shared_knots`]): a place where the curves are only as smooth as that (a joint where
/// the source turns, or meets another piece only so smoothly).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldKnot {
    /// The knot: one of the source's distinct inner knots, exactly.
    pub at: f64,
    /// How many times the fit holds it at least: 1 to the source's multiplicity there.
    pub multiplicity: usize,
}

/// A family refitted on one knot vector ([`fit_shared_knots`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SharedFit {
    /// The fits' knot vector, clamped on the source's domain, its inner knots among the
    /// source's.
    pub knots: Vec<f64>,
    /// One fit per source curve, in order, all on `knots` (the sources themselves when the fit
    /// would have as many control points).
    pub curves: Vec<Curve>,
    /// For each curve, a certified bound of how far it is from its source at every parameter
    /// (0 for a source returned as it is). The caller compares it with its budget: the search
    /// stops past a budget when no span can take another knot.
    pub bounds: Vec<f64>,
    /// How many fits were made.
    pub fits: usize,
}

impl SharedFit {
    /// Whether every curve is within its budget.
    #[must_use]
    pub fn within(&self, budgets: &[f64]) -> bool {
        self.bounds.len() == budgets.len() && self.bounds.iter().zip(budgets).all(|(b, e)| *b <= *e)
    }
}

/// How a source curve's points are read: their coordinates, how many there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Non-rational, 2D (`z` is [`NOZ`]).
    Plane,
    /// Non-rational, 3D.
    Space,
    /// Rational 3D: the homogeneous `x, y, z` and the weight.
    Rational,
}

impl Kind {
    const fn dims(self) -> usize {
        match self {
            Self::Plane => 2,
            Self::Space => 3,
            Self::Rational => 4,
        }
    }

    const fn coords(self, p: CPoint) -> [f64; 4] {
        match self {
            Self::Plane => [p.x, p.y, 0.0, 0.0],
            Self::Space => [p.x, p.y, p.z, 0.0],
            Self::Rational => [p.x, p.y, p.z, p.w],
        }
    }

    const fn point(self, c: [f64; 4]) -> CPoint {
        match self {
            Self::Plane => CPoint::new(c[0], c[1], NOZ, NOW),
            Self::Space => CPoint::new(c[0], c[1], c[2], NOW),
            Self::Rational => CPoint::new(c[0], c[1], c[2], c[3]),
        }
    }
}

/// `members` (one knot vector, one degree) refitted on one coarser knot vector, each within its
/// budget of `budgets` where the search reaches it (module docs). `held` names the source's inner
/// knots the fit keeps, and how many times at least; `end_derivatives` holds each curve's
/// derivatives at both ends as well as its end points, so a curve that meets another at an end
/// with a matched derivative still does.
///
/// The sources are clamped, of one degree (1 to [`MAX_DEGREE`]), on the same knot vector to the
/// bit; each is non-rational 2D, non-rational 3D, or rational 3D with positive weights.
///
/// # Errors
///
/// `InvalidInput` for no curves, budgets not one per curve or not finite and positive, curves
/// of different degrees or knots, knots not clamped or not in order, a number not finite, a
/// curve mixing 2D and 3D points or rational and non-rational ones, a weight that is not
/// positive, an end knot held more than `p + 1` times or an inner knot more than `p`, or a held
/// knot that is not one of the source's inner knots or is held more times than the source holds
/// it; those of the basis evaluations and the certificates. A fit the samples do not fix (a pivot
/// at rounding) is not made: the sources come back as they are.
pub fn fit_shared_knots(
    members: &[Curve],
    budgets: &[f64],
    held: &[HeldKnot],
    end_derivatives: bool,
) -> Result<SharedFit> {
    fit_shared_knots_spaced(members, budgets, held, end_derivatives, 0.0)
}

/// [`fit_shared_knots`] with a floor on the fit's spans: the search adds no source knot closer
/// than `min_span` (in parameter) to a knot the fit already has or to an end of the domain, so
/// no span it makes is shorter than that (the source's own dense runs, such as a trace's tiny
/// first steps, are never copied into the fit). Held knots are kept whatever their spacing. A
/// floor of 0 is [`fit_shared_knots`]. A span past its budget that only a knot under the floor
/// could split stays past it: the caller compares the bounds with its budgets.
///
/// # Errors
///
/// Those of [`fit_shared_knots`], and `InvalidInput` for a floor not finite or negative.
pub fn fit_shared_knots_spaced(
    members: &[Curve],
    budgets: &[f64],
    held: &[HeldKnot],
    end_derivatives: bool,
    min_span: f64,
) -> Result<SharedFit> {
    if !(min_span.is_finite() && min_span >= 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a span floor not finite or negative",
        ));
    }
    let Some(first) = members.first() else {
        return Err(SolidError::invalid_input(OP, "no curves"));
    };
    if budgets.len() != members.len() || !budgets.iter().all(|e| e.is_finite() && *e > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "budgets not one per curve, finite and positive",
        ));
    }
    let p = first.degree();
    let knots = first.knots();
    if !(1..=MAX_DEGREE).contains(&p) || knots.len() != first.cpts().len() + p + 1 {
        return Err(SolidError::invalid_input(
            OP,
            "a degree of 0 or past the most, or knots that do not fit the points",
        ));
    }
    let mut kinds = Vec::new();
    for c in members {
        if c.degree() != p || c.knots() != knots || c.cpts().len() != first.cpts().len() {
            return Err(SolidError::invalid_input(
                OP,
                "curves of different degrees or knots",
            ));
        }
        kinds.push(kind(c)?);
    }
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return Err(SolidError::invalid_input(OP, "no knots"));
    };
    let clamped = knots.get(..=p).is_some_and(|r| r.iter().all(|u| *u == lo))
        && knots
            .get(knots.len() - p - 1..)
            .is_some_and(|r| r.iter().all(|u| *u == hi));
    if !knots.iter().all(|u| u.is_finite())
        || !knots.windows(2).all(|w| matches!(w, [a, b] if a <= b))
        || !clamped
        || lo >= hi
    {
        return Err(SolidError::invalid_input(
            OP,
            "knots not finite, in order and clamped on a domain of some length",
        ));
    }
    // the source's distinct inner knots and how many times it holds each
    let mut inner: Vec<(f64, usize)> = Vec::new();
    for &u in knots.iter().filter(|u| **u > lo && **u < hi) {
        match inner.last_mut() {
            Some((v, m)) if *v == u => *m += 1,
            _ => inner.push((u, 1)),
        }
    }
    // an end held more than `p + 1` times, or an inner knot more than `p` (a curve in pieces), is
    // not a clamped curve of one piece
    let ends = knots.iter().filter(|u| **u == lo || **u == hi).count();
    if ends != 2 * (p + 1) || inner.iter().any(|(_, m)| *m > p) {
        return Err(SolidError::invalid_input(
            OP,
            "an end knot held more than the degree plus one times, or an inner knot more than \
             the degree",
        ));
    }
    let mut mult = vec![0_usize; inner.len()];
    for h in held {
        let at = inner.iter().position(|(u, _)| *u == h.at);
        match (at, at.and_then(|i| inner.get(i))) {
            (Some(i), Some(&(_, most))) if (1..=most).contains(&h.multiplicity) => {
                if let Some(m) = mult.get_mut(i) {
                    *m = (*m).max(h.multiplicity);
                }
            }
            _ => {
                return Err(SolidError::invalid_input(
                    OP,
                    "a held knot that is not one of the source's inner knots, or held more \
                     times than the source holds it",
                ))
            }
        }
    }
    let source = Source::new(members, &kinds, knots, p)?;
    let rough = roughness(members, &kinds, &inner, budgets, p)?;
    let fixed = 1 + usize::from(end_derivatives);
    let mut fits = 0_usize;
    loop {
        // enough control points for the ends held: two of them at each end with the derivatives
        while p + 1 + mult.iter().sum::<usize>() < 2 * fixed {
            if !add_middle(&inner, &mut mult, (lo, hi), (lo, hi), min_span) {
                return Ok(as_is(members, fits));
            }
        }
        let fit_knots = fit_knot_vector(&inner, &mult, lo, hi, p);
        if fit_knots.len() >= knots.len() {
            return Ok(as_is(members, fits));
        }
        // a fit the data do not fix (a pivot at rounding: source spans too short for their
        // samples to stay apart) is not made
        let Some(curves) = source.fit(&fit_knots, end_derivatives)? else {
            return Ok(as_is(members, fits));
        };
        fits += 1;
        // the fit's breaks, and for each the spans of a curve past its budget
        let breaks = breaks_of(&fit_knots);
        let mut over = vec![false; breaks.len().saturating_sub(1)];
        let mut bounds = Vec::new();
        for ((src, fit), (&kd, &budget)) in
            members.iter().zip(&curves).zip(kinds.iter().zip(budgets))
        {
            let Some(spans) = certify(src, fit, kd)? else {
                // a rational fit with a weight not positive (every span it reaches is past), or
                // one so near zero that the bound overflows (every span is)
                if !mark_bad_weights(fit, &breaks, &mut over) {
                    over.fill(true);
                }
                bounds.push(f64::INFINITY);
                continue;
            };
            let mut worst = 0.0_f64;
            for s in &spans {
                worst = worst.max(s.bound);
                if s.bound.is_nan() || s.bound > budget {
                    let j = breaks.partition_point(|&b| b <= s.from).saturating_sub(1);
                    if let Some(o) = over.get_mut(j) {
                        *o = true;
                    }
                }
            }
            bounds.push(worst);
        }
        if !over.contains(&true) {
            return Ok(SharedFit {
                knots: fit_knots,
                curves,
                bounds,
                fits,
            });
        }
        let mut grew = false;
        // each run of spans past their budgets with no source knot left inside raises the
        // multiplicity of its least smooth knots by one (`rough`: the roughest, and those at
        // least half as rough), first
        // only up to `p - 1` (a joint with one derivative: what a cubic Hermite source is at its
        // stations), and to the source's (at most `p`) only when nothing else is left to add
        let mut runs: Vec<(f64, f64)> = Vec::new();
        for (j, _) in over.iter().enumerate().filter(|(_, o)| **o) {
            let (Some(&a), Some(&b)) = (breaks.get(j), breaks.get(j + 1)) else {
                continue;
            };
            if add_middle(&inner, &mut mult, (a, b), (lo, hi), min_span) {
                grew = true;
                continue;
            }
            match runs.last_mut() {
                Some((_, end)) if *end == a => *end = b,
                _ => runs.push((a, b)),
            }
        }
        for top in [p.saturating_sub(1).max(1), p] {
            let mut raised = false;
            for &(a, b) in &runs {
                // the run's knots with room, and the roughest of them
                let room: Vec<(usize, f64)> = inner
                    .iter()
                    .zip(mult.iter().zip(&rough))
                    .enumerate()
                    .filter(|(_, ((u, most), (m, _)))| *u >= a && *u <= b && **m < (*most).min(top))
                    .map(|(i, (_, (_, r)))| (i, *r))
                    .collect();
                let worst = room.iter().fold(f64::NEG_INFINITY, |w, (_, r)| w.max(*r));
                // the roughest, and with it every knot of the run at least half as rough: one
                // round for the joints a run shares, not one each
                for (i, r) in room {
                    if r >= 0.5 * worst {
                        if let Some(m) = mult.get_mut(i) {
                            *m += 1;
                            raised = true;
                        }
                    }
                }
            }
            if raised || grew {
                grew |= raised;
                break;
            }
        }
        if !grew {
            // a fit with a weight not positive is no curve to hand back
            if bounds.iter().any(|b| b.is_infinite()) {
                return Ok(as_is(members, fits));
            }
            return Ok(SharedFit {
                knots: fit_knots,
                curves,
                bounds,
                fits,
            });
        }
    }
}

/// For each distinct inner knot of the sources, how far from smooth they are there: the largest,
/// over the curves, of the jump in their highest derivative of order at most 2 across the knot,
/// over the curve's budget. Where a span of the fit has no source knot left, the end that is
/// least smooth is the one held once more.
fn roughness(
    members: &[Curve],
    kinds: &[Kind],
    inner: &[(f64, usize)],
    budgets: &[f64],
    p: usize,
) -> Result<Vec<f64>> {
    let der = p.min(2);
    let mut rough = vec![0.0_f64; inner.len()];
    for ((c, kd), budget) in members.iter().zip(kinds).zip(budgets) {
        let lifted;
        let c = if *kd == Kind::Plane {
            let pw = c
                .cpts()
                .iter()
                .map(|q| CPoint::new(q.x, q.y, 0.0, NOW))
                .collect();
            lifted = Curve::new(pw, c.degree(), c.knots().to_vec())?;
            &lifted
        } else {
            c
        };
        for ((u, _), r) in inner.iter().zip(rough.iter_mut()) {
            let left = c.derivs(*u, Side::Left, der)?;
            let right = c.derivs(*u, Side::Right, der)?;
            if let (Some(l), Some(q)) = (left.get(der), right.get(der)) {
                let jump = (*q - *l).length() / budget;
                if jump.is_finite() {
                    *r = r.max(jump);
                }
            }
        }
    }
    Ok(rough)
}

/// The sources as they are, bound 0: a fit would not have fewer control points.
fn as_is(members: &[Curve], fits: usize) -> SharedFit {
    SharedFit {
        knots: members
            .first()
            .map(|c| c.knots().to_vec())
            .unwrap_or_default(),
        curves: members.to_vec(),
        bounds: vec![0.0; members.len()],
        fits,
    }
}

/// How `c`'s points are read, or the refusal of a curve mixing kinds or holding a number not
/// finite or a weight not positive.
fn kind(c: &Curve) -> Result<Kind> {
    let pts = c.cpts();
    let rational = pts.iter().any(|q| q.w != NOW);
    let plane = pts.iter().any(|q| q.z == NOZ);
    if (rational && pts.iter().any(|q| q.w == NOW)) || (plane && pts.iter().any(|q| q.z != NOZ)) {
        return Err(SolidError::invalid_input(
            OP,
            "a curve mixing 2D and 3D points, or rational and non-rational ones",
        ));
    }
    let k = match (rational, plane) {
        (false, true) => Kind::Plane,
        (false, false) => Kind::Space,
        (true, false) => Kind::Rational,
        (true, true) => {
            return Err(SolidError::invalid_input(OP, "a rational 2D curve"));
        }
    };
    let dims = k.dims();
    for q in pts {
        let v = k.coords(*q);
        if !v.iter().take(dims).all(|x| x.is_finite()) {
            return Err(SolidError::invalid_input(OP, "numbers not finite"));
        }
        if k == Kind::Rational && q.w <= 0.0 {
            return Err(SolidError::invalid_input(
                OP,
                "a weight that is not positive",
            ));
        }
    }
    Ok(k)
}

/// Adds the source knot nearest the middle of `(a, b)` not yet in the fit (`mult` 0), once;
/// whether one was. A knot closer than `min_span` to a knot of the fit (or to an end of the
/// domain `(lo, hi)`) is not a candidate. `inner` is in order, each knot once.
fn add_middle(
    inner: &[(f64, usize)],
    mult: &mut [usize],
    (a, b): (f64, f64),
    (lo, hi): (f64, f64),
    min_span: f64,
) -> bool {
    let mid = 0.5 * a + 0.5 * b;
    let near = |u: f64, i: usize| inner.get(i).is_some_and(|(v, _)| (u - *v).abs() < min_span);
    // whether `u`, the knot `i`, keeps `min_span` from the fit's knots and the domain's ends:
    // the knots are in order, so only those either side that are nearer than that are read
    let spaced = |i: usize, u: f64| {
        u - lo >= min_span
            && hi - u >= min_span
            && (0..i)
                .rev()
                .take_while(|j| near(u, *j))
                .all(|j| mult.get(j) == Some(&0))
            && (i + 1..inner.len())
                .take_while(|j| near(u, *j))
                .all(|j| mult.get(j) == Some(&0))
    };
    // the knots inside `(a, b)` alone: a fit asks this of every span it has
    let from = inner.partition_point(|(u, _)| *u <= a);
    let to = inner.partition_point(|(u, _)| *u < b);
    let mut best: Option<(usize, f64)> = None;
    for i in from..to {
        let (Some((u, _)), Some(0)) = (inner.get(i), mult.get(i)) else {
            continue;
        };
        let d = (*u - mid).abs();
        if best.is_none_or(|(_, e)| d < e) && (min_span == 0.0 || spaced(i, *u)) {
            best = Some((i, d));
        }
    }
    match best.and_then(|(i, _)| mult.get_mut(i)) {
        Some(m) => {
            *m = 1;
            true
        }
        None => false,
    }
}

/// The clamped knot vector of degree `p` on `[lo, hi]` holding each inner knot `mult` times.
fn fit_knot_vector(inner: &[(f64, usize)], mult: &[usize], lo: f64, hi: f64, p: usize) -> Vec<f64> {
    let mut k = vec![lo; p + 1];
    for ((u, _), m) in inner.iter().zip(mult) {
        k.extend(std::iter::repeat_n(*u, *m));
    }
    k.extend(std::iter::repeat_n(hi, p + 1));
    k
}

/// A knot vector's distinct values, in order.
fn breaks_of(knots: &[f64]) -> Vec<f64> {
    let mut b: Vec<f64> = Vec::new();
    for &u in knots {
        if b.last() != Some(&u) {
            b.push(u);
        }
    }
    b
}

/// The spans of `fit` over which a weight that is not positive (or not finite) is not zero,
/// marked past their budget; whether there was such a weight.
fn mark_bad_weights(fit: &Curve, breaks: &[f64], over: &mut [bool]) -> bool {
    let mut any = false;
    let p = fit.degree();
    let knots = fit.knots();
    for (i, q) in fit.cpts().iter().enumerate() {
        if q.w.is_finite() && q.w > 0.0 {
            continue;
        }
        any = true;
        // control point i is not zero over knots[i] to knots[i + p + 1]
        let (Some(&a), Some(&b)) = (knots.get(i), knots.get(i + p + 1)) else {
            continue;
        };
        for (j, o) in over.iter_mut().enumerate() {
            if let (Some(&s), Some(&e)) = (breaks.get(j), breaks.get(j + 1)) {
                if s < b && e > a {
                    *o = true;
                }
            }
        }
    }
    any
}

/// `fit`'s spans certified against `src`, or `None` for a rational fit with a weight that is
/// not positive or so near zero that its bound overflows.
fn certify(src: &Curve, fit: &Curve, kd: Kind) -> Result<Option<Vec<SpanDistance>>> {
    match kd {
        Kind::Space => Ok(Some(certified_distance_by_span(src, fit)?)),
        Kind::Plane => {
            let lift = |c: &Curve| {
                let pw = c
                    .cpts()
                    .iter()
                    .map(|q| CPoint::new(q.x, q.y, 0.0, NOW))
                    .collect();
                Curve::new(pw, c.degree(), c.knots().to_vec())
            };
            Ok(Some(certified_distance_by_span(&lift(src)?, &lift(fit)?)?))
        }
        Kind::Rational => {
            if !fit.cpts().iter().all(|q| q.w.is_finite() && q.w > 0.0) {
                return Ok(None);
            }
            match certified_rational_distance_by_span(src, fit) {
                Ok(spans) => Ok(Some(spans)),
                // a weight so near zero that the bound leaves the floating range
                Err(e) if e.query_failure() == Some(&QueryFailure::BoundOverflows) => Ok(None),
                Err(e) => Err(e),
            }
        }
    }
}

/// The sources sampled once: the sample parameters, and each curve's (homogeneous) point
/// at each, with its ends and end derivatives' control points.
struct Source {
    p: usize,
    lo_span: f64,
    hi_span: f64,
    kinds: Vec<Kind>,
    params: Vec<f64>,
    /// `values[c][s]`: curve c's coordinates at sample s.
    values: Vec<Vec<[f64; 4]>>,
    /// Each curve's first two and last two control points' coordinates.
    ends: Vec<[[f64; 4]; 4]>,
}

impl Source {
    fn new(members: &[Curve], kinds: &[Kind], knots: &[f64], p: usize) -> Result<Self> {
        let kv = KnotVector::from_slice(knots)?;
        let mut params = Vec::new();
        let steps = 2 * (p + 1);
        for w in knots.windows(2) {
            let [a, b] = w else { continue };
            if a >= b {
                continue;
            }
            for i in 1..=steps {
                let s = i as f64 / (steps + 1) as f64;
                let t = *a * (1.0 - s) + *b * s;
                if t > *a && t < *b {
                    params.push(t);
                }
            }
        }
        let mut values: Vec<Vec<[f64; 4]>> = vec![Vec::new(); members.len()];
        for &t in &params {
            let basis = kv.basis_eval(p, t, Side::Left)?;
            let start = basis.span.checked_sub(p).ok_or_else(defect_span)?;
            for ((c, &kd), out) in members.iter().zip(kinds).zip(values.iter_mut()) {
                let mut v = [0.0_f64; 4];
                for (j, nj) in basis.values.iter().enumerate() {
                    let q = c.cpts().get(start + j).ok_or_else(defect_span)?;
                    let x = kd.coords(*q);
                    for (vi, xi) in v.iter_mut().zip(x) {
                        *vi += nj * xi;
                    }
                }
                out.push(v);
            }
        }
        let mut ends = Vec::new();
        for (c, &kd) in members.iter().zip(kinds) {
            let pts = c.cpts();
            let n = pts.len();
            let at = |i: usize| -> Result<[f64; 4]> {
                pts.get(i).map(|q| kd.coords(*q)).ok_or_else(defect_span)
            };
            ends.push([
                at(0)?,
                at(1.min(n - 1))?,
                at(n.saturating_sub(2))?,
                at(n - 1)?,
            ]);
        }
        let n = first_len(members);
        let lo_span = knots.get(p + 1).zip(knots.get(1)).map(|(a, b)| a - b);
        let hi_span = knots.get(n + p).zip(knots.get(n)).map(|(a, b)| a - b);
        let (Some(lo_span), Some(hi_span)) = (lo_span, hi_span) else {
            return Err(defect_span());
        };
        Ok(Self {
            p,
            lo_span,
            hi_span,
            kinds: kinds.to_vec(),
            params,
            values,
            ends,
        })
    }

    /// Every curve fitted by least squares on `knots`, the ends (and end derivatives) held;
    /// `None` when the samples do not fix the fit ([`free_normal_matrix`]).
    fn fit(&self, knots: &[f64], end_derivatives: bool) -> Result<Option<Vec<Curve>>> {
        let p = self.p;
        let count = knots.len() - p - 1;
        let last = count - 1;
        let fixed = 1 + usize::from(end_derivatives);
        // the held control points of each curve (index, coordinates)
        let reach_lo = knots.get(p + 1).zip(knots.get(1)).map(|(a, b)| a - b);
        let reach_hi = knots.get(last + p).zip(knots.get(last)).map(|(a, b)| a - b);
        let (Some(reach_lo), Some(reach_hi)) = (reach_lo, reach_hi) else {
            return Err(defect_span());
        };
        let (f_lo, f_hi) = (reach_lo / self.lo_span, reach_hi / self.hi_span);
        let mut held: Vec<Vec<(usize, [f64; 4])>> = Vec::new();
        for [q0, q1, qm, qn] in &self.ends {
            let mut h = vec![(0, *q0), (last, *qn)];
            if end_derivatives {
                let a = toward(q0, q1, f_lo);
                let b = toward(qn, qm, f_hi);
                h.push((1, a));
                h.push((last - 1, b));
            }
            held.push(h);
        }
        // the free control points fixed..=last-fixed, as unknowns 0..free
        let free = (last + 1).saturating_sub(2 * fixed);
        let kv = KnotVector::from_slice(knots)?;
        let mut solved: Vec<Vec<[f64; 4]>> = vec![vec![[0.0; 4]; free]; self.ends.len()];
        // the normal matrix over the free points: one build for the fits that hold their ends
        let m = match free_normal_matrix(&self.params, &kv, last, p, fixed..fixed + free) {
            Ok(m) => m,
            Err(e) if e.nurbs_failure() == Some(&NurbsFailure::Input) => return Ok(None),
            Err(e) => return Err(e),
        };
        if let Some(m) = m {
            let mut rhs: Vec<Vec<[f64; 4]>> = vec![vec![[0.0; 4]; free]; self.ends.len()];
            for (s, &t) in self.params.iter().enumerate() {
                let basis = kv.basis_eval(p, t, Side::Left)?;
                let start = basis.span.checked_sub(p).ok_or_else(defect_span)?;
                for ((vals, h), out) in self.values.iter().zip(&held).zip(rhs.iter_mut()) {
                    // the sample less the held points' share
                    let mut r = vals.get(s).copied().ok_or_else(defect_span)?;
                    for (j, nj) in basis.values.iter().enumerate() {
                        for (hi, hv) in h {
                            if *hi == start + j {
                                for (ri, xi) in r.iter_mut().zip(hv) {
                                    *ri -= nj * xi;
                                }
                            }
                        }
                    }
                    for (j, nj) in basis.values.iter().enumerate() {
                        let a = (start + j).checked_sub(fixed).filter(|a| *a < free);
                        if let Some(o) = a.and_then(|a| out.get_mut(a)) {
                            for (oi, ri) in o.iter_mut().zip(&r) {
                                *oi += nj * ri;
                            }
                        }
                    }
                }
            }
            for ((out, r), kd) in solved.iter_mut().zip(&rhs).zip(&self.kinds) {
                for d in 0..kd.dims() {
                    let col: Vec<f64> =
                        r.iter().map(|x| x.get(d).copied().unwrap_or(0.0)).collect();
                    let x = m.right_for_back(&col)?;
                    for (o, xi) in out.iter_mut().zip(x) {
                        if let Some(od) = o.get_mut(d) {
                            *od = xi;
                        }
                    }
                }
            }
        }
        let mut curves = Vec::new();
        for ((out, h), kd) in solved.iter().zip(&held).zip(&self.kinds) {
            let mut pts = vec![[0.0_f64; 4]; last + 1];
            for (i, x) in out.iter().enumerate() {
                if let Some(pt) = pts.get_mut(i + fixed) {
                    *pt = *x;
                }
            }
            for (i, x) in h {
                if let Some(pt) = pts.get_mut(*i) {
                    *pt = *x;
                }
            }
            let pw = pts.into_iter().map(|c| kd.point(c)).collect();
            curves.push(Curve::new(pw, p, knots.to_vec())?);
        }
        Ok(Some(curves))
    }
}

/// `x + f (y - x)`, coordinate by coordinate.
fn toward(x: &[f64; 4], y: &[f64; 4], f: f64) -> [f64; 4] {
    let mut out = *x;
    for ((o, xi), yi) in out.iter_mut().zip(x).zip(y) {
        *o = xi + f * (yi - xi);
    }
    out
}

/// The number of control points of the first curve (the sources share it).
fn first_len(members: &[Curve]) -> usize {
    members
        .first()
        .map_or(0, |c| c.cpts().len())
        .saturating_sub(1)
}

fn defect_span() -> SolidError {
    SolidError::query(
        OP,
        QueryFailure::Defect {
            why: "a clamped knot vector of degree p puts every parameter of its domain in a span \
                  past its first p knots, with p + 1 control points",
        },
    )
}

#[cfg(test)]
#[path = "shared_tests.rs"]
mod tests;
