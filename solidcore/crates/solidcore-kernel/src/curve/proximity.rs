//! (not upstream) Whether one curve stays within a distance of another over an interval of
//! each, certified: an enclosure of the two curves as defined, rounding included, never
//! samples.
//!
//! Upstream: none. `SmTools::FindCoincidentEdge` ([`crate::geom::tools::find_coincident_edge`])
//! samples the distance at 30 points; a decision that two curves are one edge needs every
//! point of each within the tolerance of the other (docs/booleans.md, "One edge or two").
//!
//! | Rust                       | Kind                                                    |
//! |----------------------------|---------------------------------------------------------|
//! | [`Curve::proved_near`]     | a line, a B-spline, and a conic by its rational B-spline |
//! | [`Curve::proved_together`] | both ways                                               |
//! | [`Curve::proved_overlap`]  | where two curves run together, the run proved both ways |
//! | [`Curve::certified_overlap`] | the same, two curves along one circle or two copies of one spline proved without the tubes |
//!
//! **A tube.** A piece of a curve is enclosed by its chord and a radius `rho`: every point
//! of the piece lies within `rho` of the chord's segment. A line's piece is its segment,
//! `rho` the rounding of its ends ([`Line::segment_over`](crate::curve::line::Line::segment_over)).
//! A B-spline's piece within a knot span lies in the convex hull of its Bezier control
//! points (positive weights; Piegl and Tiller, *The NURBS Book*, 2nd ed., §4.4), read off
//! the span by blossoming on the piece's own interval with a derived rounding bound
//! ([`Span::hull`]); the distance to a segment is convex, so `rho` is the largest distance
//! of a control point from the chord, plus the points' rounding. A piece over several knot
//! spans takes the points of each span's part against the one chord between its ends.
//!
//! At a full-multiplicity interior knot, the one-sided endpoints must coincide for a
//! piece touching the knot to receive a tube.
//!
//! The converse holds too: the piece is a continuous path between the chord's ends (to
//! their rounding `e`) within `rho` of the chord, so its projection onto the chord's line
//! covers the chord but for `e` at each end, and the point of the piece above a point of
//! the chord is within `rho` of it. Every point of the chord is within `rho` of the piece,
//! `rho` taken at least `2e`.
//!
//! **The bound.** For a piece of `A` with tube `(S_A, rho_A)` and a piece of `B` with tube
//! `(S_B, rho_B)`: a point of the piece of `A` is within `rho_A` of `S_A`; a point of `S_A`
//! is no farther from `S_B` than the farther of its two ends (convexity again); a point of
//! `S_B` is within `rho_B` of the piece of `B`. So the piece of `A` lies within
//! `rho_A + max(d(a_0, S_B), d(a_1, S_B)) + rho_B` of `B`, each distance an upper bound
//! (the foot's parameter is clamped to the segment, so its rounding only moves the foot
//! along the segment; the difference and the norm round by `gamma_4`).
//!
//! **The search.** `A`'s interval is cut at its knots, and each piece is tried against the
//! piece of `B` between the feet of its two ends (`B`'s own point drop: only a guess of
//! where to look, any piece of `B` inside its interval gives a true bound). A piece whose
//! bound exceeds the radius is halved, at most [`DEPTH`] times and [`MAX_PIECES`] pieces
//! in all; past that nothing is proved. A tube's radius falls with the square of its
//! length (the sagitta), so pieces whose curves run `d` apart are proved within any radius
//! above `d` once they are about `sqrt(8 R (radius - d))` long, `R` their radius of
//! curvature.
//!
//! **A seam.** A closed curve's two ends are one point, its seam, and a point about the seam
//! drops on either end of its interval. Where the other curve is closed within the radius
//! (its ends within the radius of each other), the piece of it between two feet may run
//! either way round: between the feet, or from the higher foot to the interval's end and
//! from its start to the lower one. Each of those parts is a piece of the other curve, so
//! each gives a true bound and the least is kept. This curve is cut where the other's seam
//! drops on it, so that no piece of it runs past the other's seam and the pieces on either
//! side are each faced by one of those parts (#18163).
//!
//! **The run.** Two curves that run together over part of each (two sheets' edges along one
//! seam, one shorter or shifted along the other) meet over a run whose ends are ends of the
//! curves: at each end of the run, one curve ends on the other. [`Curve::proved_overlap`] drops
//! each curve's two ends on the other; the ends that land within the radius bound the run
//! (on this curve, the first and last of them by its parameter), and the run is then proved by
//! [`Curve::proved_together`] over its two intervals. The drops only find where to look: a run
//! is reported only as proved, or as found and not proved.
//!
//! **A loop.** Where the first and last of those ends lie within the radius of each other, the
//! run's two ends are one point. Between them this curve either stays at that point (the
//! curves touch) or goes round a loop back to it: the whole of a closed curve, whose two ends
//! are its seam (#18163). Its parameters alone cannot tell which: two closed curves that touch
//! where both their seams are have both of each curve's ends at the point of contact, as two
//! coincident ones do. The middle of the run's interval tells: a loop leaves the ball of the
//! radius about its ends there, and runs along the other curve only if the middle lies within
//! the radius of it. The run then spans the ends' parameters on each curve (on a closed curve
//! the seam's foot may fall at either end of its interval, so the first and last ends by this
//! curve's parameter need not hold the other's), and the other runs the loop's way where their
//! tangents at the middle and its foot agree.
//!
//! **A certified run.** The tubes need pieces about `sqrt(8 R radius)` long, so two circles
//! along each other within `1e-6` of their radius are past [`MAX_PIECES`] before their whole
//! turn is proved, and a run of thousands of pieces is slow. [`Curve::certified_overlap`] finds
//! the run the same way and asks two closed bounds first: where one of the curves is a circle or
//! an arc of one, each piece between knots by
//! [`hausdorff_about_circle`](crate::nurbs::circle_deviation::hausdorff_about_circle) (in
//! [`Curve::proved_near`], with an allowance of its own); for two B-splines,
//! [`certified_hausdorff`](crate::nurbs::crv_deviation::certified_hausdorff) over the run. That
//! bound cuts both whole curves into their Bézier pieces, so it is asked of [`MAX_PIECES`] control
//! points at most, the two together, and polls the kernel's cancel token as it cuts. Where neither
//! holds, the tubes decide.
//!
//! Deviations: not a port. Curves of other kinds (offset, composite, iso, projected and
//! curve-on-surface curves, a Hermite curve, a conic without its B-spline) have no hull
//! here, and nothing is proved for them. No recursion: the pieces wait on a stack bounded
//! by [`MAX_PIECES`].

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::length_bound::Span;
use crate::error::Result;
use crate::geom::certified::{next_down, next_up};
use crate::geom::context::ProofWork;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::crv_deviation::certified_hausdorff_with_poll;
use crate::nurbs::math::gamma;
use crate::nurbs::nurbs_crv::MAX_DEGREE;
use std::cell::OnceCell;

const OP: &str = "curve::proximity::proved_near";
const OP_DISJOINT: &str = "curve::proximity::proved_disjoint";
const OP_LEAVING: &str = "curve::proximity::leaving_sine";

/// How many times a piece is halved at most.
pub const DEPTH: usize = 32;

/// How many windows, each four times the last, [`Curve::crossing_reach`] tries.
pub const CROSSING_WINDOWS: usize = 8;

/// How many 1.5x steps [`Curve::crossing_reach`] tries on each one-sided exit search.
const EXIT_WIDTH_STEPS: usize = 24;

/// How many bisections [`Curve::crossing_reach`] runs when bracketing a parallel turn.
const EXIT_BISECT_STEPS: usize = 8;

/// Maximum tube-subdivision depth for [`point_past_curve`].
const EXIT_SUBDIV_DEPTH: usize = 6;

/// Maximum tube evaluations per [`point_past_curve`] check.
const EXIT_MAX_PIECES: usize = 64;

/// The most pieces tried for one bound.
pub const MAX_PIECES: usize = 4096;

/// The most control points of two B-splines together that [`Curve::certified_overlap`] bounds
/// whole: as many as the pieces tried for one tube bound.
const SPLINE_POINTS: usize = MAX_PIECES;

/// The most knots of a curve that [`Curve::leaving_sine`] is asked about: what it reads of a whole
/// curve, whatever the stretch (whether its knots can be searched, its weights and its jumps), stays
/// below a thousandth of a second, too short to stop in.
const LEAVING_KNOTS: usize = 16 * MAX_PIECES;

/// The most work [`Curve::certified_overlap`] gives the proof of one run about a circle.
const CIRCLE_WORK: usize = 2_000_000;

/// A piece of a curve enclosed by a segment: the piece lies within `rho` of the segment
/// from `a` to `b`, and the segment within `rho` of the piece (module docs).
#[derive(Clone, Copy, Debug)]
struct Tube {
    a: Vec3,
    b: Vec3,
    rho: f64,
}

/// The form a curve is enclosed by.
enum Form<'c> {
    Line(&'c crate::curve::line::Line),
    /// The B-spline, and whether its knots can be searched ([`searchable_knots`]), found by
    /// the first piece that asks.
    Spline(&'c BSplineCurve, OnceCell<bool>),
}

/// The knots of `c` where they are the ones its spans are read with
/// ([`raw_knots_exact`](crate::curve::length_bound::raw_knots_exact)) and do not decrease, so
/// that the span of a piece is found by bisection; `None` otherwise. Whether they are is a
/// pass over all of them, kept in `seen`: a proof asks for thousands of pieces of one curve,
/// and a pass for each made it cost the pieces times the knots (#27212).
fn searchable_knots<'c>(c: &'c BSplineCurve, seen: &OnceCell<bool>) -> Option<&'c [f64]> {
    let nurb = c.nurb_ref().ok()?;
    let knots = nurb.knot_vector().ok()?.knots();
    seen.get_or_init(|| {
        crate::curve::length_bound::raw_knots_exact(knots) && nurb.knots_are_nondecreasing()
    })
    .then_some(knots)
}

/// The enclosing form of `curve`: `None` for a kind without one (module docs).
fn form(curve: &Curve) -> Option<Form<'_>> {
    let spline = match curve.kind() {
        CurveKind::Line(l) => return Some(Form::Line(l)),
        CurveKind::BSpline(c) => c,
        CurveKind::Ellipse(c) => c.base(),
        CurveKind::Hyperbola(c) => c.base(),
        CurveKind::Parabola(c) => c.base(),
        _ => return None,
    };
    spline
        .nurb
        .is_some()
        .then(|| Form::Spline(spline, OnceCell::new()))
}

/// A whole native piece's convex hull, including each coordinate's outward
/// rounding allowance. No sampled or approximation box participates in separation.
fn native_piece_box(curve: &Curve, domain: &Extent1d) -> Option<Extent3d> {
    let points = curve.piece_hull_points(domain)?;
    let mut bounds = Extent3d::new();
    for (p, error) in points {
        if !(p.x.is_finite()
            && p.y.is_finite()
            && p.z.is_finite()
            && error.is_finite()
            && error >= 0.0)
        {
            return None;
        }
        bounds.add_point(Vec3::new(
            next_down(p.x - error),
            next_down(p.y - error),
            next_down(p.z - error),
        ));
        bounds.add_point(Vec3::new(
            next_up(p.x + error),
            next_up(p.y + error),
            next_up(p.z + error),
        ));
    }
    bounds.is_defined().then_some(bounds)
}

/// A failed evaluation proves nothing (`None`); a cancellation and an unported callee are
/// passed on.
fn soft<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The foot of `p` on `curve` over `interval`: its parameter, clamped to the interval, and the
/// drop's distance. Where to look, never part of a proof (the drop snaps a foot to an end of
/// the interval only within the scaled zero). `None` where the drop finds none.
pub(crate) fn foot_on(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    p: Vec3,
) -> Result<Option<(f64, f64)>> {
    let zero = EFF_ZERO * (1.0 + p.x.abs().max(p.y.abs()).max(p.z.abs()));
    let dropped =
        soft(curve.drop_point(k, interval, p, None, zero, None, SolverOperation::Minimize))?;
    Ok(dropped
        .filter(|d| d.success && d.parameter.is_finite())
        .map(|d| {
            (
                d.parameter.max(interval.min()).min(interval.max()),
                d.distance,
            )
        }))
}

/// Where two curves run together ([`Curve::proved_overlap`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Overlap {
    /// No run: fewer than two ends of the curves lie within the radius of the other, or the
    /// ends that do are within the radius of each other and the curves touch at a point there
    /// or meet only there (module docs, "A loop").
    Apart,
    /// The curves run together over the run, proved: every point of each part within the
    /// radius of the other part.
    Proved(Run),
    /// The run's ends were found within the radius, but the run is not proved: the curves may
    /// part between its ends, be of a kind without a hull, or be closer than the pieces tried
    /// could show.
    Unproved(Run),
}

/// The run of two curves ([`Overlap`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    /// The run's part of this curve's interval, then of the other's.
    pub intervals: [Extent1d; 2],
    /// The same as fractions of the intervals given (0 at the start, 1 at the end), this
    /// curve's, then the other's, each `[low, high]`.
    pub fractions: [[f64; 2]; 2],
    /// Whether the other curve runs along the run in this curve's sense.
    pub same_sense: bool,
}

/// An upper bound of the distance from `p` to the segment from `a` to `b` (module docs).
fn segment_distance(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let along = b - a;
    let w = p - a;
    let len2 = along.dot(along);
    let t = if len2 > 0.0 {
        (w.dot(along) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((w - along * t).length() + gamma(4) * (w.length() + along.length())) * (1.0 + gamma(2))
}

fn charged_order(values: &mut [f64], mut spend: impl FnMut(usize) -> bool) -> Option<()> {
    fn exchange(
        values: &mut [f64],
        a: usize,
        b: usize,
        spend: &mut impl FnMut(usize) -> bool,
    ) -> Option<()> {
        if !spend(4) {
            return None;
        }
        let first = *values.get(a)?;
        let second = *values.get(b)?;
        *values.get_mut(a)? = second;
        *values.get_mut(b)? = first;
        Some(())
    }
    fn sift(
        values: &mut [f64],
        mut root: usize,
        end: usize,
        spend: &mut impl FnMut(usize) -> bool,
    ) -> Option<()> {
        if !spend(1) {
            return None;
        }
        loop {
            let left = root.checked_mul(2)?.checked_add(1)?;
            if left >= end {
                return Some(());
            }
            let right = left.checked_add(1)?;
            let mut greatest = left;
            if right < end {
                if !spend(1) {
                    return None;
                }
                if values.get(left)?.total_cmp(values.get(right)?).is_lt() {
                    greatest = right;
                }
            }
            if !spend(1) {
                return None;
            }
            if !values.get(root)?.total_cmp(values.get(greatest)?).is_lt() {
                return Some(());
            }
            exchange(values, root, greatest, spend)?;
            root = greatest;
        }
    }
    let n = values.len();
    for root in (0..n / 2).rev() {
        sift(values, root, n, &mut spend)?;
    }
    for end in (1..n).rev() {
        exchange(values, 0, end, &mut spend)?;
        sift(values, 0, end, &mut spend)?;
    }
    Some(())
}

// Checked accounting for the same native span/hull helpers, not a new hull.
fn proof_spline_counts(c: &BSplineCurve) -> Option<(u64, u64, u64)> {
    let nurb = c.nurb.as_ref()?;
    let k = u64::try_from(nurb.knots().len()).ok()?;
    let p = u64::try_from(nurb.degree()).ok()?;
    (p < 32).then_some((k, p, p.checked_add(1)?))
}

fn charge_optional(work: Option<&ProofWork>, cost: Option<u64>) -> Result<()> {
    if let Some(work) = work {
        if !work.charge(cost) {
            return Err(work.stopped(OP));
        }
    }
    Ok(())
}

fn charge_span_hull(c: &BSplineCurve, work: Option<&ProofWork>) -> Result<()> {
    let Some(work) = work else {
        return Ok(());
    };
    let cost = (|| {
        let (k, p, q) = proof_spline_counts(c)?;
        let growth = k.checked_mul(2)?.checked_add(8)?;
        // Two unique-knot/multiplicity vectors plus expanded knots and H points.
        let span_storage = growth
            .checked_mul(48)?
            .checked_add(k.checked_mul(8)?)?
            .checked_add(q.checked_mul(32)?)?
            .checked_add(p.checked_mul(16)?)?
            .checked_add(120)?;
        let span_events = k
            .checked_mul(3)?
            .checked_add(q.checked_mul(4)?)?
            .checked_add(p.checked_mul(2)?)?
            .checked_add(1)?;
        let t = p.checked_mul(q)?.checked_div(2)?;
        let hull_events = q
            .checked_mul(p.checked_add(q)?.checked_add(t)?)?
            .checked_add(q.checked_mul(4)?)?;
        let hull_storage = q.checked_mul(56)?.checked_add(48)?.checked_add(
            q.checked_mul(
                p.checked_mul(8)?
                    .checked_add(q.checked_mul(32)?)?
                    .checked_add(48)?,
            )?,
        )?;
        span_storage
            .checked_add(span_events)?
            .checked_add(hull_events)?
            .checked_add(hull_storage)
    })();
    charge_optional(Some(work), cost)
}

/// `a`, and the unique knots of `c` strictly inside `(a, b)`, and `b`.
fn spline_breaks(c: &BSplineCurve, a: f64, b: f64) -> Result<Vec<f64>> {
    spline_breaks_observed(c, a, b, None)
}

fn spline_breaks_observed(
    c: &BSplineCurve,
    a: f64,
    b: f64,
    work: Option<&ProofWork>,
) -> Result<Vec<f64>> {
    if let Some(work) = work {
        let cost = proof_spline_counts(c).and_then(|(k, _, _)| {
            let growth = k.checked_mul(2)?.checked_add(8)?;
            growth
                .checked_mul(48)?
                .checked_add(48)?
                .checked_add(k.checked_mul(2)?)
        });
        charge_optional(Some(work), cost)?;
    }
    let nurb = c.nurb_ref()?;
    let knt = nurb.knot_vector()?;
    let raw = knt.knots();
    let mut logical = 0;
    let mut out = if work.is_some() {
        let mut values = Vec::new();
        crate::curve::curve::p2::proof_vec_capacity(work, &mut values, &mut logical, 1, 8, OP)?;
        values.push(a);
        values
    } else {
        vec![a]
    };
    if crate::curve::length_bound::raw_knots_exact(raw) {
        let mut prev: Option<f64> = None;
        for &t in raw {
            if prev == Some(t) {
                continue;
            }
            prev = Some(t);
            if t > a && t < b {
                if work.is_some() {
                    crate::curve::curve::p2::proof_vec_capacity(
                        work,
                        &mut out,
                        &mut logical,
                        1,
                        8,
                        OP,
                    )?;
                }
                out.push(t);
            }
        }
    } else {
        let (unique, _) = c.knots(None)?;
        // Iterator order and cut values remain the existing ones.
        let inside = unique.into_iter().filter(|&t| t > a && t < b);
        if work.is_some() {
            for t in inside {
                crate::curve::curve::p2::proof_vec_capacity(
                    work,
                    &mut out,
                    &mut logical,
                    1,
                    8,
                    OP,
                )?;
                out.push(t);
            }
        } else {
            out.extend(inside);
        }
    }
    crate::curve::curve::p2::proof_vec_capacity(work, &mut out, &mut logical, 1, 8, OP)?;
    out.push(b);
    Ok(out)
}

/// The chord-to-curve part of the tube proof requires a connected spline piece.
/// At a knot of multiplicity degree + 1, the two one-sided limits are separate control
/// points. Equal homogeneous points prove the limits agree; otherwise decline the tube.
/// Check the closed interval so that a trim endpoint cannot silently use the other limit.
fn spline_piece_connected(c: &BSplineCurve, a: f64, b: f64) -> Result<bool> {
    let nurb = c.nurb_ref()?;
    let knots = nurb.knots();
    let Some((&first, &last)) = knots.first().zip(knots.last()) else {
        return Ok(false);
    };
    // Use the actual knots. Grouping nearby values by a tolerance can hide a break.
    let mut start = knots.partition_point(|&t| t < a || t == first);
    let end = knots.partition_point(|&t| t <= b && t < last);
    let Some(inside) = knots.get(start..end) else {
        return Ok(false);
    };
    for run in inside.chunk_by(|x, y| x == y) {
        if run.len() > nurb.degree() {
            let endpoints = start
                .checked_sub(1)
                .and_then(|i| nurb.cpts().get(i))
                .zip(nurb.cpts().get(start));
            if run.len() - 1 != nurb.degree() || !endpoints.is_some_and(|(p, q)| p == q) {
                return Ok(false);
            }
        }
        start += run.len();
    }
    Ok(true)
}

/// Builds a [`Tube`] from its hull control points and rounding bound.
fn tube_from_hull(pts: &[Vec3], rounding: f64) -> Option<Tube> {
    let (Some(&first), Some(&last)) = (pts.first(), pts.last()) else {
        return None;
    };
    let reach = pts
        .iter()
        .fold(0.0_f64, |m, &p| m.max(segment_distance(p, first, last)));
    let rho = reach + 2.0 * 3.0_f64.sqrt() * rounding;
    rho.is_finite().then_some(Tube {
        a: first,
        b: last,
        rho,
    })
}

/// Converts a [`Tube`] into its enclosing ball `(centre, radius)` (bit-identical to
/// [`Curve::piece_ball`]).
fn ball_from_tube(tube: Tube) -> Option<(Vec3, f64)> {
    let centre = (tube.a + tube.b) * 0.5;
    let half = 0.5 * (tube.b - tube.a).length();
    let size = tube.a.length() + tube.b.length();
    let radius = (half + tube.rho + gamma(4) * size) * (1.0 + gamma(4));
    radius.is_finite().then_some((centre, radius))
}

impl Form<'_> {
    /// The parameters to cut `[a, b]` at so that each piece lies in one knot span.
    fn breaks(&self, a: f64, b: f64) -> Result<Vec<f64>> {
        self.breaks_observed(a, b, None)
    }

    fn breaks_observed(&self, a: f64, b: f64, work: Option<&ProofWork>) -> Result<Vec<f64>> {
        match self {
            Form::Line(_) => {
                charge_optional(work, Some(42))?;
                Ok(vec![a, b])
            }
            Form::Spline(c, _) => spline_breaks_observed(c, a, b, work),
        }
    }

    /// The tube of the piece over `[a, b]` (`a <= b`); `None` where it has no certified
    /// hull (a weight not positive, a number not finite, a malformed B-spline).
    fn tube(&self, a: f64, b: f64) -> Result<Option<Tube>> {
        self.tube_observed(a, b, None)
    }

    fn tube_observed(&self, a: f64, b: f64, work: Option<&ProofWork>) -> Result<Option<Tube>> {
        charge_optional(work, Some(1))?;
        let sqrt3 = 3.0_f64.sqrt();
        match self {
            Form::Line(l) => {
                let Some([(p, ep), (q, eq)]) = l.segment_over(&Extent1d::from_min_max(a, b)) else {
                    return Ok(None);
                };
                Ok(Some(Tube {
                    a: p,
                    b: q,
                    rho: 2.0 * sqrt3 * ep.max(eq),
                }))
            }
            Form::Spline(c, seen) => {
                if work.is_none() && a < b {
                    if let Some(knots) = searchable_knots(c, seen) {
                        // the first knot past `a`: none lies inside the piece
                        let next = knots.get(knots.partition_point(|&t| t <= a));
                        if !next.is_some_and(|&t| t < b) {
                            if !spline_piece_connected(c, a, b)? {
                                return Ok(None);
                            }
                            let mid = 0.5 * (a + b);
                            let Some(span) = soft(Span::of_searchable(c, knots, mid))? else {
                                return Ok(None);
                            };
                            return Ok(span.hull_with(a, b, tube_from_hull).flatten());
                        }
                    }
                }
                if let Some(work) = work {
                    let cost = proof_spline_counts(c)
                        .and_then(|(k, _, _)| k.checked_mul(4)?.checked_add(1));
                    charge_optional(Some(work), cost)?;
                }
                if !spline_piece_connected(c, a, b)? {
                    return Ok(None);
                }
                let cuts = spline_breaks_observed(c, a, b, work)?;
                let mut points: Vec<Vec3> = Vec::new();
                let mut logical_points = 0;
                let mut rounding = 0.0_f64;
                for w in cuts.windows(2) {
                    let [x, y] = *w else { continue };
                    charge_optional(work, Some(1))?;
                    let hull = if y > x {
                        charge_span_hull(c, work)?;
                        soft(Span::of(c, 0.5 * (x + y)))?.and_then(|span| span.hull(x, y))
                    } else {
                        // a piece of no length: its point as evaluated
                        if let Some(work) = work {
                            charge_optional(Some(work), c.proof_native_point_work(work))?;
                        }
                        charge_optional(work, Some(48))?;
                        let p = c.evaluate_point(x)?;
                        let size = p.x.abs().max(p.y.abs()).max(p.z.abs());
                        let e = gamma(16 * (c.degree()? + 2)) * (1.0 + size);
                        Some((vec![p], e))
                    };
                    let Some((pts, e)) = hull else {
                        return Ok(None);
                    };
                    crate::curve::curve::p2::proof_vec_capacity(
                        work,
                        &mut points,
                        &mut logical_points,
                        pts.len(),
                        24,
                        OP,
                    )?;
                    points.extend(pts);
                    rounding = rounding.max(e);
                }
                if points.is_empty() {
                    return Ok(None);
                }
                charge_optional(work, u64::try_from(points.len()).ok())?;
                Ok(tube_from_hull(&points, rounding))
            }
        }
    }
}

/// Compact per-span load state for [`PieceBallPrep`]; loaded [`Span`] evaluators live in a
/// separate pool so unloaded spans do not reserve inline evaluator arrays.
#[derive(Clone, Copy)]
enum SpanState {
    Unloaded,
    Invalid,
    Ready(usize),
}

enum PieceBallPrepInner<'c> {
    Line {
        line: &'c crate::curve::line::Line,
        bounds: Option<(f64, f64)>,
    },
    Spline {
        curve: &'c BSplineCurve,
        intervals: Vec<(f64, f64)>,
        states: Vec<SpanState>,
        loaded: Vec<Span>,
    },
}

/// Pre-hoisted per-knot-span evaluator for repeated [`Curve::piece_ball`] queries over
/// sub-intervals of a single curve (such as `surface::normal_cone::least_crossing_sine`).
///
/// Builds each knot span's [`Span`] and runs [`spline_piece_connected`] lazily at most once
/// per span instead of re-extracting knots and control points on every bisected sub-piece,
/// while returning bit-for-bit identical `(centre, radius)` balls to [`Curve::piece_ball`].
pub(crate) struct PieceBallPrep<'c>(PieceBallPrepInner<'c>);

impl<'c> PieceBallPrep<'c> {
    /// Prepares `curve` over `[a, b]`, returning `None` wherever [`Curve::hull_breaks`] would.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    pub(crate) fn of(curve: &'c Curve, a: f64, b: f64) -> Result<Option<Self>> {
        if !(a.is_finite() && b.is_finite() && a <= b) {
            return Ok(None);
        }
        let Some(f) = form(curve) else {
            return Ok(None);
        };
        match f {
            Form::Line(line) => Ok(Some(Self(PieceBallPrepInner::Line {
                line,
                bounds: (a < b).then_some((a, b)),
            }))),
            Form::Spline(c, _) => {
                let Some(cuts) = soft(spline_breaks_observed(c, a, b, None))? else {
                    return Ok(None);
                };
                let mut intervals = Vec::new();
                let mut states = Vec::new();
                for w in cuts.windows(2) {
                    if let [x, y] = *w {
                        if x < y {
                            intervals.push((x, y));
                            states.push(SpanState::Unloaded);
                        }
                    }
                }
                Ok(Some(Self(PieceBallPrepInner::Spline {
                    curve: c,
                    intervals,
                    states,
                    loaded: Vec::new(),
                })))
            }
        }
    }

    /// Initial non-empty knot-span pieces `(x, y, span_idx)` in the exact order of
    /// [`Curve::hull_breaks`].
    pub(crate) fn initial_pieces(&self) -> Vec<(f64, f64, usize)> {
        match &self.0 {
            PieceBallPrepInner::Line { bounds, .. } => {
                bounds.iter().map(|&(x, y)| (x, y, 0)).collect()
            }
            PieceBallPrepInner::Spline { intervals, .. } => intervals
                .iter()
                .enumerate()
                .map(|(i, &(x, y))| (x, y, i))
                .collect(),
        }
    }

    /// Evaluates [`Curve::piece_ball`] on `[x, y]` within knot span `span_idx` (zero heap
    /// allocations for `p <= 7` once the span is loaded).
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    pub(crate) fn piece_ball(
        &mut self,
        span_idx: usize,
        x: f64,
        y: f64,
    ) -> Result<Option<(Vec3, f64)>> {
        if !(x.is_finite() && y.is_finite() && x <= y) {
            return Ok(None);
        }
        match &mut self.0 {
            PieceBallPrepInner::Line { line, .. } => {
                let Some(tube) = soft(Form::Line(line).tube(x, y))?.flatten() else {
                    return Ok(None);
                };
                Ok(ball_from_tube(tube))
            }
            PieceBallPrepInner::Spline {
                curve,
                intervals,
                states,
                loaded,
            } => {
                if x >= y {
                    let Some(tube) =
                        soft(Form::Spline(curve, OnceCell::new()).tube(x, y))?.flatten()
                    else {
                        return Ok(None);
                    };
                    return Ok(ball_from_tube(tube));
                }
                let Some(&(span_a, span_b)) = intervals.get(span_idx) else {
                    return Ok(None);
                };
                let Some(state) = states.get_mut(span_idx) else {
                    return Ok(None);
                };
                let loaded_idx = match *state {
                    SpanState::Unloaded => {
                        if !spline_piece_connected(curve, span_a, span_b)? {
                            *state = SpanState::Invalid;
                            return Ok(None);
                        }
                        if let Some(span) = soft(Span::of(curve, 0.5 * (span_a + span_b)))? {
                            let idx = loaded.len();
                            loaded.push(span);
                            *state = SpanState::Ready(idx);
                            idx
                        } else {
                            *state = SpanState::Invalid;
                            return Ok(None);
                        }
                    }
                    SpanState::Invalid => return Ok(None),
                    SpanState::Ready(idx) => idx,
                };
                let Some(span) = loaded.get(loaded_idx) else {
                    return Ok(None);
                };
                Ok(span
                    .hull_with(x, y, tube_from_hull)
                    .flatten()
                    .and_then(ball_from_tube))
            }
        }
    }
}

/// The least length a direction is read from: the square of a much shorter vector is below the smallest
/// numbers, and its length and its angle to another come out as nothing (#35649 review).
const LEAST_LENGTH: f64 = 1e-140;

/// A cone that holds every tangent direction of a curve piece, and the piece's two ends.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TangentCone {
    /// The cone's unit axis (the direction of the piece's chord).
    pub(crate) axis: Vec3,
    /// Its half angle in radians, rounding included.
    pub(crate) half_angle: f64,
    /// The piece's ends, each within `rounding` of the exact one.
    pub(crate) ends: [Vec3; 2],
    /// The rounding bound of the ends (a length).
    pub(crate) rounding: f64,
}

/// The angle between `a` and `b`, by `atan2` of the cross and the dot products.
fn angle(a: Vec3, b: Vec3) -> f64 {
    det::atan2(a.cross(b).length(), a.dot(b))
}

/// A cone of the directions in which a curve's points beside one of them are seen from it
/// ([`Curve::chord_cone`]).
#[derive(Debug, Clone, Copy)]
struct ChordCone {
    axis: Vec3,
    /// In radians, rounding included.
    half_angle: f64,
    /// The curve's point the directions are taken from.
    start: Vec3,
    /// The curve's point at the window's other end.
    end: Vec3,
    /// How far the points' rounding may move them.
    rounding: f64,
}

/// A Bezier piece of a curve: its control points and the rounding of their coordinates.
type Piece = (Vec<Vec3>, f64);

/// [`spline_breaks`] of a curve whose knots are searched ([`searchable_knots`]): the ends of the piece
/// `[a, b]` found by bisection, and only the knots between them passed. `None` once there are more
/// than `most` spans, so that a proof with an allowance collects no more than it may read
/// (#40645 review). Pinned by `the_spans_of_a_piece_are_collected_up_to_the_allowance`.
fn breaks_between(knots: &[f64], a: f64, b: f64, most: Option<usize>) -> Option<Vec<f64>> {
    let past = knots.partition_point(|&t| t <= a);
    let mut cuts = vec![a];
    for &t in knots.iter().skip(past).take_while(|&&t| t < b) {
        if cuts.last() != Some(&t) {
            cuts.push(t);
        }
        if most.is_some_and(|most| cuts.len() > most) {
            return None;
        }
    }
    cuts.push(b);
    Some(cuts)
}

/// The control points of `form` over `[a, b]` (`a < b`), one hull for each piece within a knot
/// span, in the curve's order, each with the rounding of its points' coordinates. `None` where a
/// piece has no hull. For a proof with an allowance of its own (`within` its kernel) also `None`
/// where there are more than [`MAX_PIECES`] of them, found before the first is read, or where they are
/// of a degree no evaluation takes ([`MAX_DEGREE`]): the points of one piece cost the cube of it
/// (#39522 review). And each asks that kernel whether to stop.
///
/// The span of a piece is found by bisection where the knots allow it ([`searchable_knots`]): a pass
/// over all of them for each made one question cost their square (#34749 review). For such a proof a
/// curve whose knots do not has none: a scan takes knots next to each other for one, and passes over
/// the piece of the curve between them (#39522 review). Pinned by
/// `a_piece_between_two_knots_next_to_each_other_is_not_passed_over`.
///
/// # Errors
///
/// The kernel's cancellation.
fn control_pieces(
    form: &Form<'_>,
    a: f64,
    b: f64,
    within: Option<&Kernel>,
) -> Result<Option<Vec<Piece>>> {
    let mut pieces: Vec<Piece> = Vec::new();
    match form {
        Form::Line(l) => {
            let Some([(p, ep), (q, eq)]) = l.segment_over(&Extent1d::from_min_max(a, b)) else {
                return Ok(None);
            };
            pieces.push((vec![p, q], ep.max(eq)));
        }
        Form::Spline(c, seen) => {
            let knots = searchable_knots(c, seen);
            // The allowance is asked before the spans are collected, too: only the knots inside the
            // piece are passed, as many as it covers (#40645 review).
            let cuts = match knots {
                Some(knots) => breaks_between(knots, a, b, within.map(|_| MAX_PIECES)),
                None if within.is_some() => None,
                None => soft(spline_breaks(c, a, b))?,
            };
            let Some(cuts) = cuts else {
                return Ok(None);
            };
            if within.is_some() && c.degree()? >= MAX_DEGREE {
                return Ok(None);
            }
            for w in cuts.windows(2) {
                let [x, y] = *w else { continue };
                if y <= x {
                    continue;
                }
                if let Some(k) = within {
                    k.check_cancelled(OP_LEAVING)?;
                }
                let mid = 0.5 * (x + y);
                let span = match knots {
                    Some(knots) => Span::of_searchable(c, knots, mid),
                    None => Span::of(c, mid),
                };
                let Some(hull) = soft(span)?.and_then(|span| span.hull(x, y)) else {
                    return Ok(None);
                };
                pieces.push(hull);
            }
        }
    }
    Ok(Some(pieces))
}

/// (#34749 review) Whether `curve` has no jump over `[a, b]`: a line has none, a B-spline by
/// [`spline_piece_connected`]. `false` for a kind without a hull.
fn connected_over(curve: &Curve, a: f64, b: f64) -> Result<bool> {
    match form(curve) {
        Some(Form::Line(_)) => Ok(true),
        Some(Form::Spline(c, _)) => spline_piece_connected(c, a, b),
        None => Ok(false),
    }
}

/// (#35649 review) Whether the pieces of `curve` are read with its knots as they are stored. Knots
/// nearer than the kernel's zero are read as one, and then the short stretch between them, which
/// may run any way, is in no piece: a cone of the pieces' tangents does not hold it.
fn reads_stored_knots(curve: &Curve) -> Result<bool> {
    match form(curve) {
        Some(Form::Line(_)) => Ok(true),
        Some(Form::Spline(c, _)) => Ok(crate::curve::length_bound::raw_knots_exact(
            c.nurb_ref()?.knots(),
        )),
        None => Ok(false),
    }
}

/// Whether the curve has no more knots than [`LEAVING_KNOTS`].
fn few_knots(curve: &Curve) -> bool {
    let Some(Form::Spline(c, _)) = form(curve) else {
        return true;
    };
    c.gw_nurb()
        .is_none_or(|nurb| nurb.knots().len() <= LEAVING_KNOTS)
}

/// Whether the products of the curve's weights with each other and with its weighted points stay far
/// from the smallest numbers, below which a rounding is no share of what it rounds and the bounds of a
/// hull do not hold: of two weights of 2e-162 nothing is left, nor of a point 2^-415 from the origin
/// times weights of 2^-330 (#35649 review). A curve without weights has no such products.
fn weights_leave_room(curve: &Curve) -> bool {
    use crate::nurbs::math::{NOW, NOZ};
    let Some(Form::Spline(c, _)) = form(curve) else {
        return true;
    };
    c.gw_nurb().is_some_and(|nurb| {
        let fits = |x: f64| x.abs() > 1e-100 && x.abs() < 1e100;
        nurb.cpts().iter().all(|q| {
            let at = [q.x, q.y, q.z];
            q.w == NOW
                || (q.w > 0.0 && fits(q.w) && at.iter().all(|&x| x == 0.0 || x == NOZ || fits(x)))
        })
    })
}

impl Curve {
    /// Proves that two native curves have no common point. Each parameter rectangle
    /// is discarded only when outward native hull boxes separate it on a coordinate axis.
    /// Subdivision changes the enclosure, never a geometric tolerance. Unsupported
    /// definitions or exhausted work leave separation unproved.
    ///
    /// # Errors
    /// The kernel's cancellation.
    pub(crate) fn proved_disjoint(
        &self,
        k: &Kernel,
        interval: Extent1d,
        other: &Self,
        other_interval: Extent1d,
    ) -> Result<bool> {
        self.proved_apart(k, interval, other, other_interval, 0.0)
    }

    /// Not upstream (#27249): proves that no point of this curve over `interval` lies within
    /// `gap` of a point of `other` over `other_interval`, as [`Curve::proved_disjoint`]
    /// proves them disjoint (`gap` 0): a parameter rectangle is discarded only when the
    /// outward native hull boxes of its two pieces are farther apart than `gap` on a
    /// coordinate axis, the sum each side is compared with rounded up. A `gap` that is not
    /// finite and non-negative proves nothing.
    ///
    /// # Errors
    /// The kernel's cancellation.
    pub fn proved_apart(
        &self,
        k: &Kernel,
        interval: Extent1d,
        other: &Self,
        other_interval: Extent1d,
        gap: f64,
    ) -> Result<bool> {
        if !(gap.is_finite() && gap >= 0.0) {
            return Ok(false);
        }
        // `side + gap` rounded up: the boxes are apart only past it
        let past = |side: f64| {
            let sum = side + gap;
            if gap > 0.0 {
                next_up(sum)
            } else {
                sum
            }
        };
        for (curve, domain) in [(self, interval), (other, other_interval)] {
            let natural = curve.natural_interval();
            if !(domain.min().is_finite()
                && domain.max().is_finite()
                && natural.min() <= domain.min()
                && domain.min() < domain.max()
                && domain.max() <= natural.max())
            {
                return Ok(false);
            }
        }
        let mut work = vec![(interval, other_interval, 0_usize)];
        let mut visits = 0;
        while let Some((a, b, depth)) = work.pop() {
            k.check_cancelled(OP_DISJOINT)?;
            visits += 1;
            if visits > MAX_PIECES {
                return Ok(false);
            }
            let (Some(x), Some(y)) = (native_piece_box(self, &a), native_piece_box(other, &b))
            else {
                return Ok(false);
            };
            let (lo, hi, other_lo, other_hi) = (x.min(), x.max(), y.min(), y.max());
            if past(hi.x) < other_lo.x
                || past(other_hi.x) < lo.x
                || past(hi.y) < other_lo.y
                || past(other_hi.y) < lo.y
                || past(hi.z) < other_lo.z
                || past(other_hi.z) < lo.z
            {
                continue;
            }
            // Twice the one-parameter depth allows alternating splits of both curves.
            if depth >= 2 * DEPTH {
                return Ok(false);
            }
            let split_first = x.size().length_squared() >= y.size().length_squared();
            let domain = if split_first { a } else { b };
            let mid = domain.mid();
            if !(domain.min() < mid && mid < domain.max()) {
                return Ok(false);
            }
            for piece in [
                Extent1d::from_min_max(domain.min(), mid),
                Extent1d::from_min_max(mid, domain.max()),
            ] {
                work.push(if split_first {
                    (piece, b, depth + 1)
                } else {
                    (a, piece, depth + 1)
                });
            }
        }
        Ok(true)
    }

    /// A cone holding every tangent direction of this curve over `[a, b]` (`a < b`), from
    /// its control points: a line's direction; for a B-spline (and a conic by its rational
    /// B-spline) the tangent of a Bezier piece with positive weights is a combination with
    /// non-negative coefficients of the differences `P_j - P_i`, `i < j`, of its control
    /// points (Floater, "Derivatives of rational Bezier curves", CAGD 9, 1992), so the cone
    /// about the chord that holds those differences, each widened by the `asin` of its
    /// points' rounding over its length, holds the tangent. `None` for a kind without a
    /// hull, a piece of no length, a difference no longer than its rounding (its direction
    /// is not known), or a cone of a quarter turn or more.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    pub(crate) fn tangent_cone(&self, a: f64, b: f64) -> Result<Option<TangentCone>> {
        self.tangent_cone_within(a, b, None)
    }

    /// [`Self::tangent_cone`], with the allowance and the polls of [`control_pieces`] where `within`
    /// is a proof's kernel.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    fn tangent_cone_within(
        &self,
        a: f64,
        b: f64,
        within: Option<&Kernel>,
    ) -> Result<Option<TangentCone>> {
        if !(a.is_finite() && b.is_finite() && a < b) {
            return Ok(None);
        }
        let Some(form) = form(self) else {
            return Ok(None);
        };
        let Some(pieces) = control_pieces(&form, a, b, within)? else {
            return Ok(None);
        };
        let (Some(first), Some(last)) = (
            pieces.first().and_then(|(p, _)| p.first().copied()),
            pieces.last().and_then(|(p, _)| p.last().copied()),
        ) else {
            return Ok(None);
        };
        let rounding = pieces.iter().fold(0.0_f64, |m, (_, e)| m.max(*e)) * 3.0_f64.sqrt();
        let chord = last - first;
        let length = chord.length();
        if length.is_nan() || length <= 2.0 * rounding || length < LEAST_LENGTH {
            return Ok(None);
        }
        let axis = chord / length;
        // the chord's own direction to its rounding
        let mut half_angle = det::asin((2.0 * rounding / length).min(1.0));
        let own = half_angle;
        for (points, _) in &pieces {
            if let Some(k) = within {
                k.check_cancelled(OP_LEAVING)?;
            }
            for (i, &p) in points.iter().enumerate() {
                for &q in points.iter().skip(i + 1) {
                    let d = q - p;
                    let len = d.length();
                    if len.is_nan() || len <= 2.0 * rounding || len < LEAST_LENGTH {
                        return Ok(None);
                    }
                    let wide = angle(axis, d) + det::asin((2.0 * rounding / len).min(1.0)) + own;
                    half_angle = half_angle.max(wide * (1.0 + gamma(8)));
                }
            }
        }
        if half_angle.is_nan() || half_angle >= 0.5 * std::f64::consts::PI {
            return Ok(None);
        }
        Ok(Some(TangentCone {
            axis,
            half_angle,
            ends: [first, last],
            rounding,
        }))
    }

    /// Not upstream (#34749 review): the sine of the least angle at which this curve over `own` and
    /// `other` over `theirs` leave the point both have at an end of those stretches (`true`: at the
    /// start of the stretch), 1 for a quarter turn or more. It holds for every pair of their
    /// tangents, by the cones that hold them ([`Curve::tangent_cone`]), and so for the directions
    /// in which any two of their points are seen from that point: a point of `other` a distance `d`
    /// from it lies at least `d` times that sine from this curve. `None` where a stretch has no
    /// cone, or the two cones meet, or a stretch jumps: the cone holds the direction from one of
    /// its points to another only where the curve runs between them. `None` where knots lie too close
    /// to be read apart ([`reads_stored_knots`]), and `None` too where a stretch has
    /// more than [`MAX_PIECES`] spans, so that one question has a bounded cost: ask for a shorter one.
    /// And where a curve has more than [`LEAVING_KNOTS`] knots, for the part of the cost that goes with
    /// the whole curve (#39522 review).
    ///
    /// Pinned by `a_leaving_angle_reads_no_more_than_its_share_of_spans`.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    pub fn leaving_sine(
        &self,
        k: &Kernel,
        ([a, b], starts): ([f64; 2], bool),
        other: &Self,
        ([c, d], others_starts): ([f64; 2], bool),
    ) -> Result<Option<f64>> {
        k.check_cancelled(OP_LEAVING)?;
        if !(few_knots(self) && few_knots(other)) {
            return Ok(None);
        }
        if !(connected_over(self, a, b)? && connected_over(other, c, d)?) {
            return Ok(None);
        }
        if !(weights_leave_room(self) && weights_leave_room(other)) {
            return Ok(None);
        }
        if !(reads_stored_knots(self)? && reads_stored_knots(other)?) {
            return Ok(None);
        }
        let Some(own) = self.tangent_cone_within(a, b, Some(k))? else {
            return Ok(None);
        };
        let Some(theirs) = other.tangent_cone_within(c, d, Some(k))? else {
            return Ok(None);
        };
        let away = |cone: &TangentCone, starts: bool| if starts { cone.axis } else { -cone.axis };
        let between = angle(away(&own, starts), away(&theirs, others_starts));
        let least = (between - own.half_angle - theirs.half_angle) * (1.0 - gamma(8)) - gamma(8);
        if least.is_nan() || least <= 0.0 {
            return Ok(None);
        }
        Ok(Some(det::sin(least.min(0.5 * std::f64::consts::PI))))
    }

    /// The parameters to cut `[a, b]` at so that each piece has one hull (a line whole, a
    /// B-spline or a conic at its knots); `None` for a kind without a hull or a curve that
    /// cannot be read.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    pub(crate) fn hull_breaks(&self, a: f64, b: f64) -> Result<Option<Vec<f64>>> {
        if !(a.is_finite() && b.is_finite() && a <= b) {
            return Ok(None);
        }
        let Some(form) = form(self) else {
            return Ok(None);
        };
        soft(form.breaks(a, b))
    }

    /// A ball that holds the piece of this curve over `[a, b]`: the middle of the piece's
    /// chord, and half the chord plus the piece's hull radius about it (module docs, "A
    /// tube"), the middle's and the length's rounding included. `None` where the piece has
    /// no certified hull.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    pub(crate) fn piece_ball(&self, a: f64, b: f64) -> Result<Option<(Vec3, f64)>> {
        if !(a.is_finite() && b.is_finite() && a <= b) {
            return Ok(None);
        }
        let Some(form) = form(self) else {
            return Ok(None);
        };
        let Some(tube) = soft(form.tube(a, b))?.flatten() else {
            return Ok(None);
        };
        Ok(ball_from_tube(tube))
    }

    /// Not upstream (#19680): a segment and a radius that enclose the piece of this curve
    /// over `[a, b]`: every point of the piece within the radius of the segment between the
    /// two points (module docs, "A tube"), rounding included. `None` where the piece has no
    /// certified hull.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    pub(crate) fn piece_tube(&self, a: f64, b: f64) -> Result<Option<([Vec3; 2], f64)>> {
        if !(a.is_finite() && b.is_finite() && a <= b) {
            return Ok(None);
        }
        let Some(form) = form(self) else {
            return Ok(None);
        };
        Ok(soft(form.tube(a, b))?
            .flatten()
            .filter(|t| t.rho.is_finite())
            .map(|t| ([t.a, t.b], t.rho)))
    }
}

/// Certified lower bound on the Euclidean distance from `q` to any point on the segment
/// `[a, b]`, accounting for floating-point rounding (`0.0` when degenerate or unproved).
///
/// For any nonzero direction `w`, the affine function `y -> (q - y) . w` attains its minimum
/// over `[a, b]` at an endpoint, so `||q - y|| >= min((q - a).w, (q - b).w) / ||w||` holds
/// unconditionally even if `w` is not the exact shortest vector.
fn point_segment_lower_bound(q: Vec3, a: Vec3, b: Vec3) -> f64 {
    let along = b - a;
    let r0 = q - a;
    let len2 = along.dot(along);
    let lam = if len2 > 0.0 {
        (r0.dot(along) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let foot = a + along * lam;
    let w = q - foot;
    let w_len = w.length();
    if !(w_len.is_finite() && w_len > 0.0) {
        return 0.0;
    }
    let r1 = q - b;
    let min_dot = r0.dot(w).min(r1.dot(w));
    let scale = q.length() + a.length().max(b.length());
    let rel = r0.length().max(r1.length());
    let rounding = (gamma(2) * scale + gamma(4) * rel) * w_len;
    let gap = min_dot * (1.0 - gamma(1)) - rounding;
    if gap > 0.0 {
        (gap / w_len) * (1.0 - gamma(4))
    } else {
        0.0
    }
}

/// Proves that every point on `curve` over `[a, b]` (`a < b`) lies strictly farther than
/// `tol` from every point within `q_err` of `q`, using certified tube enclosures
/// ([`Curve::piece_tube`]) and [`point_segment_lower_bound`].
fn point_past_curve(
    k: &Kernel,
    q: Vec3,
    q_err: f64,
    curve: &Curve,
    a: f64,
    b: f64,
    tol: f64,
) -> Result<bool> {
    if !(a.is_finite() && b.is_finite() && a < b && q_err.is_finite() && q_err >= 0.0) {
        return Ok(false);
    }
    let Some(breaks) = curve.hull_breaks(a, b)? else {
        return Ok(false);
    };
    let mut work: Vec<(f64, f64, usize)> = Vec::new();
    for i in 0..breaks.len().saturating_sub(1) {
        let (Some(&x), Some(&y)) = (breaks.get(i), breaks.get(i + 1)) else {
            return Ok(false);
        };
        if y > x {
            work.push((x, y, 0));
        }
    }
    if work.is_empty() {
        return Ok(false);
    }
    let mut visits = 0usize;
    while let Some((lo, hi, depth)) = work.pop() {
        k.check_cancelled(OP)?;
        visits += 1;
        if visits > EXIT_MAX_PIECES {
            return Ok(false);
        }
        let Some(([u0, u1], rho)) = curve.piece_tube(lo, hi)? else {
            return Ok(false);
        };
        let lower = point_segment_lower_bound(q, u0, u1);
        let clear = (lower - rho - q_err) * (1.0 - gamma(2));
        if clear > tol {
            continue;
        }
        let near0 = (q - u0).length() + q_err + rho;
        let near1 = (q - u1).length() + q_err + rho;
        if near0 <= tol || near1 <= tol || depth >= EXIT_SUBDIV_DEPTH {
            return Ok(false);
        }
        let mid = 0.5 * (lo + hi);
        if !(lo < mid && mid < hi) {
            return Ok(false);
        }
        work.push((lo, mid, depth + 1));
        work.push((mid, hi, depth + 1));
    }
    Ok(true)
}

/// One side of a crossing's certified exit rectangle ([`Curve::crossing_reach_by_exit`]).
#[derive(Clone, Copy)]
struct SideExit {
    t_end: f64,
    q_c: Vec3,
    err_c: f64,
    c_open_end: bool,
    s_end: f64,
    q_e: Vec3,
    err_e: f64,
    e_open_end: bool,
}

/// Result of testing one candidate arc-length width on one side of a crossing.
enum SideProbe {
    /// Both curves stayed strictly transverse and both far ends exited the `tol`-tube.
    Exited(SideExit),
    /// Both curves stayed strictly transverse, but at least one end is still within `tol`.
    Transverse,
    /// Tangent cones overlapped (curve turned parallel to edge) or lacked a cone.
    NotTransverse,
}

impl Curve {
    /// Whether `self`'s endpoints at `dom.min()` and `dom.max()` are farther than `2 * tol`
    /// apart (so hitting a domain bound truly terminates the curve rather than reaching a
    /// periodic seam).
    fn has_open_domain(&self, k: &Kernel, dom: Extent1d, tol: f64) -> Result<bool> {
        let (Some(p0), Some(p1)) = (
            soft(self.evaluate_point(k, dom.min()))?,
            soft(self.evaluate_point(k, dom.max()))?,
        ) else {
            return Ok(false);
        };
        let d = (p1 - p0).length();
        Ok(d.is_finite() && d > 2.0 * tol)
    }

    /// How far along `edge` the crossing of this curve with it is known, enclosed: this
    /// curve at parameter `t` and `edge` at `s` meet at `p`, each known to `tolerance`
    /// across itself. Over a stretch about `p` on which every tangent of this curve makes
    /// at least the angle `theta` with every tangent of `edge`, a curve moved by
    /// `tolerance` moves the crossing by at most `tolerance / sin theta` along the edge.
    /// The stretch is a parameter window about `t` and `s`, widened until the reach
    /// `tolerance / sin theta` lies inside what both windows cover (a curve whose tangents
    /// stay in a cone of half angle `alpha` about an axis leaves its window no nearer `p`
    /// than its window's end times `cos alpha`; an end of the curve's own domain covers
    /// everything). `theta` is the angle between the two cones' axes (as lines) less both
    /// half angles ([`Curve::tangent_cone`]).
    ///
    /// When the symmetric tangent-cone window does not prove a reach (for instance a curved
    /// arc crossing a line at a shallow angle whose bite past the line exceeds `tolerance`
    /// but is near `2 * tolerance`, where a symmetric cone's worst tangent angle drops by
    /// twice the chord's angle drop), [`Curve::crossing_reach_by_exit`] proves a reach
    /// independently on each side of `(t, s)` by bracketing a strictly transverse
    /// `[t0, t1] x [s0, s1]` rectangle whose non-open boundary ends are certified strictly
    /// farther than `tolerance` from the opposite curve interval. Returns the reach; `None`
    /// where no window proves one: the curves may run along or graze each other within
    /// `tolerance`, or have no hull. How far `edge` strays from its tangent line within the
    /// reach is [`Curve::stray_from_line`].
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    pub(crate) fn crossing_reach(
        &self,
        k: &Kernel,
        t: f64,
        edge: &Self,
        s: f64,
        p: Vec3,
        tolerance: f64,
    ) -> Result<Option<f64>> {
        self.crossing_reach_within(k, t, edge, s, p, tolerance, None)
    }

    /// [`Curve::crossing_reach`] restricted to `self_domain` on `self` when given (intersected
    /// with `self`'s natural interval): used when an intersection curve continues past a face's
    /// boundary edge only because that face's padded UV domain extends outside its trim loop.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn crossing_reach_within(
        &self,
        k: &Kernel,
        t: f64,
        edge: &Self,
        s: f64,
        p: Vec3,
        tolerance: f64,
        self_domain: Option<Extent1d>,
    ) -> Result<Option<f64>> {
        if !(tolerance > 0.0 && tolerance.is_finite() && t.is_finite() && s.is_finite()) {
            return Ok(None);
        }
        if form(self).is_none() || form(edge).is_none() {
            return Ok(None);
        }
        let natural_self = self.natural_interval();
        let dom_self = match self_domain {
            Some(bound) => {
                let lo = natural_self.min().max(bound.min());
                let hi = natural_self.max().min(bound.max());
                if !(lo.is_finite() && hi.is_finite() && lo < hi) {
                    return Ok(None);
                }
                Extent1d::from_min_max(lo, hi)
            }
            None => natural_self,
        };
        let domains = [dom_self, edge.natural_interval()];
        // the window's first half width on each curve: a few tolerances of length
        let deriv = |c: &Self, at: f64, dom: Extent1d| -> Result<Option<(Vec3, f64)>> {
            Ok(soft(c.evaluate(k, at, 1, at < dom.max(), false))?
                .and_then(|d| d.get(1).copied())
                .and_then(|v| {
                    let len = v.length();
                    (len.is_finite() && len > 0.0).then_some((v / len, len))
                }))
        };
        let (Some((dir_c, v_c)), Some((dir_e, v_e))) =
            (deriv(self, t, domains[0])?, deriv(edge, s, domains[1])?)
        else {
            return Ok(None);
        };
        let mut width = 4.0 * tolerance;
        'symmetric: for _ in 0..CROSSING_WINDOWS {
            k.check_cancelled(OP)?;
            let mut cones = Vec::new();
            for (c, at, v, domain) in [(self, t, v_c, domains[0]), (edge, s, v_e, domains[1])] {
                let h = width / v;
                let (lo, hi) = ((at - h).max(domain.min()), (at + h).min(domain.max()));
                let Some(cone) = c.tangent_cone(lo, hi)? else {
                    break 'symmetric;
                };
                // how far from `p` the window is sure to hold the curve
                let cos = det::cos(cone.half_angle);
                let mut covered = f64::INFINITY;
                for (end, limit, bound) in [
                    (cone.ends[0], lo, domain.min()),
                    (cone.ends[1], hi, domain.max()),
                ] {
                    if (limit - bound).abs() > 0.0 {
                        let reach = ((end - p).length() - cone.rounding) * cos * (1.0 - gamma(8));
                        covered = covered.min(reach);
                    }
                }
                cones.push((cone, covered));
            }
            let [(cone_c, covered_c), (cone_e, covered_e)] = cones.as_slice() else {
                break;
            };
            // the angle between the two axes as lines, less both cones
            let between = angle(cone_c.axis, cone_e.axis);
            let acute = between.min(std::f64::consts::PI - between);
            let theta = acute * (1.0 - gamma(8)) - cone_c.half_angle - cone_e.half_angle;
            if theta > 0.0 {
                let reach = tolerance / det::sin(theta) * (1.0 + gamma(8));
                if reach <= covered_c.min(*covered_e) {
                    return Ok(Some(reach));
                }
            }
            width *= 4.0;
        }
        self.crossing_reach_by_exit(
            k,
            t,
            edge,
            s,
            p,
            tolerance,
            domains,
            [v_c, v_e],
            [dir_c, dir_e],
        )
    }

    /// One-sided certified rectangle-exit fallback for [`Curve::crossing_reach`]: finds
    /// `[t0, t1]` about `t` and `[s0, s1]` about `s` such that each side stays strictly
    /// transverse (never reaching a parallel turn) and every non-open boundary of
    /// `[t0, t1] x [s0, s1]` is certified strictly farther than `2 * tolerance` (the combined
    /// band of two curves each known to `tolerance`, matching `xsect_tol_3d_from_zones`) from
    /// the opposing curve interval. By connectedness, the local crossing component
    /// `||self(u) - edge(v)|| <= 2 * tolerance` stays inside `[t0, t1] x [s0, s1]`, so
    /// `max_{v in [s0, s1]} ||edge(v) - p||` (enclosed by [`Curve::piece_tube`]) bounds the
    /// reach along `edge`.
    #[allow(clippy::too_many_arguments)]
    fn crossing_reach_by_exit(
        &self,
        k: &Kernel,
        t: f64,
        edge: &Self,
        s: f64,
        p: Vec3,
        tolerance: f64,
        domains: [Extent1d; 2],
        speeds: [f64; 2],
        dirs: [Vec3; 2],
    ) -> Result<Option<f64>> {
        let [dom_c, dom_e] = domains;
        let [v_c, v_e] = speeds;
        if !(dom_c.min() <= t && t <= dom_c.max() && dom_e.min() <= s && s <= dom_e.max()) {
            return Ok(None);
        }
        let exit_tol = 2.0 * tolerance;
        let c_open = self.has_open_domain(k, dom_c, tolerance)?;
        let e_open = edge.has_open_domain(k, dom_e, tolerance)?;
        let same_dir = dirs[0].dot(dirs[1]) >= 0.0;

        let probe_side = |upper: bool, edge_upper: bool, w: f64| -> Result<SideProbe> {
            let h_c = w / v_c;
            let h_e = w / v_e;
            let (t_lo, t_hi) = if upper {
                (t, (t + h_c).min(dom_c.max()))
            } else {
                ((t - h_c).max(dom_c.min()), t)
            };
            let (s_lo, s_hi) = if edge_upper {
                (s, (s + h_e).min(dom_e.max()))
            } else {
                ((s - h_e).max(dom_e.min()), s)
            };
            let c_open_end =
                c_open && ((upper && t_hi >= dom_c.max()) || (!upper && t_lo <= dom_c.min()));
            let e_open_end = e_open
                && ((edge_upper && s_hi >= dom_e.max()) || (!edge_upper && s_lo <= dom_e.min()));

            if t_lo >= t_hi {
                if !c_open_end {
                    return Ok(SideProbe::NotTransverse);
                }
                if s_lo >= s_hi {
                    if !e_open_end {
                        return Ok(SideProbe::NotTransverse);
                    }
                    return Ok(SideProbe::Exited(SideExit {
                        t_end: t,
                        q_c: p,
                        err_c: 0.0,
                        c_open_end: true,
                        s_end: s,
                        q_e: p,
                        err_e: 0.0,
                        e_open_end: true,
                    }));
                }
                let Some(cone_e) = edge.tangent_cone(s_lo, s_hi)? else {
                    return Ok(SideProbe::NotTransverse);
                };
                let (s_end, q_e) = if edge_upper {
                    (s_hi, cone_e.ends[1])
                } else {
                    (s_lo, cone_e.ends[0])
                };
                return Ok(SideProbe::Exited(SideExit {
                    t_end: t,
                    q_c: p,
                    err_c: 0.0,
                    c_open_end: true,
                    s_end,
                    q_e,
                    err_e: cone_e.rounding,
                    e_open_end,
                }));
            }
            if s_lo >= s_hi {
                if !e_open_end {
                    return Ok(SideProbe::NotTransverse);
                }
                let Some(cone_c) = self.tangent_cone(t_lo, t_hi)? else {
                    return Ok(SideProbe::NotTransverse);
                };
                let (t_end, q_c) = if upper {
                    (t_hi, cone_c.ends[1])
                } else {
                    (t_lo, cone_c.ends[0])
                };
                return Ok(SideProbe::Exited(SideExit {
                    t_end,
                    q_c,
                    err_c: cone_c.rounding,
                    c_open_end,
                    s_end: s,
                    q_e: p,
                    err_e: 0.0,
                    e_open_end: true,
                }));
            }

            let (Some(cone_c), Some(cone_e)) = (
                self.tangent_cone(t_lo, t_hi)?,
                edge.tangent_cone(s_lo, s_hi)?,
            ) else {
                return Ok(SideProbe::NotTransverse);
            };
            let between = angle(cone_c.axis, cone_e.axis);
            let acute = between.min(std::f64::consts::PI - between);
            let theta = acute * (1.0 - gamma(8)) - cone_c.half_angle - cone_e.half_angle;
            if !(theta.is_finite() && theta > 0.0) {
                return Ok(SideProbe::NotTransverse);
            }
            let (t_end, q_c) = if upper {
                (t_hi, cone_c.ends[1])
            } else {
                (t_lo, cone_c.ends[0])
            };
            let (s_end, q_e) = if edge_upper {
                (s_hi, cone_e.ends[1])
            } else {
                (s_lo, cone_e.ends[0])
            };
            let c_exited = c_open_end
                || point_past_curve(k, q_c, cone_c.rounding, edge, s_lo, s_hi, exit_tol)?;
            if !c_exited {
                return Ok(SideProbe::Transverse);
            }
            let e_exited = e_open_end
                || point_past_curve(k, q_e, cone_e.rounding, self, t_lo, t_hi, exit_tol)?;
            if !e_exited {
                return Ok(SideProbe::Transverse);
            }
            Ok(SideProbe::Exited(SideExit {
                t_end,
                q_c,
                err_c: cone_c.rounding,
                c_open_end,
                s_end,
                q_e,
                err_e: cone_e.rounding,
                e_open_end,
            }))
        };

        let find_side = |upper: bool| -> Result<Option<SideExit>> {
            let edge_upper = if same_dir { upper } else { !upper };
            let mut w = 2.0 * tolerance;
            let mut last_transverse: Option<f64> = None;
            for _ in 0..EXIT_WIDTH_STEPS {
                k.check_cancelled(OP)?;
                match probe_side(upper, edge_upper, w)? {
                    SideProbe::Exited(exit) => return Ok(Some(exit)),
                    SideProbe::Transverse => {
                        last_transverse = Some(w);
                        w *= 1.5;
                    }
                    SideProbe::NotTransverse => {
                        if let Some(mut lo_w) = last_transverse {
                            let mut hi_w = w;
                            for _ in 0..EXIT_BISECT_STEPS {
                                k.check_cancelled(OP)?;
                                let mid_w = 0.5 * (lo_w + hi_w);
                                match probe_side(upper, edge_upper, mid_w)? {
                                    SideProbe::Exited(exit) => return Ok(Some(exit)),
                                    SideProbe::Transverse => lo_w = mid_w,
                                    SideProbe::NotTransverse => hi_w = mid_w,
                                }
                            }
                        }
                        break;
                    }
                }
            }
            Ok(None)
        };

        let (Some(lo_side), Some(hi_side)) = (find_side(false)?, find_side(true)?) else {
            return Ok(None);
        };
        let (t0, t1) = (lo_side.t_end, hi_side.t_end);
        let (s0, q_s0, err_s0, s0_open, s1, q_s1, err_s1, s1_open) = if same_dir {
            (
                lo_side.s_end,
                lo_side.q_e,
                lo_side.err_e,
                lo_side.e_open_end,
                hi_side.s_end,
                hi_side.q_e,
                hi_side.err_e,
                hi_side.e_open_end,
            )
        } else {
            (
                hi_side.s_end,
                hi_side.q_e,
                hi_side.err_e,
                hi_side.e_open_end,
                lo_side.s_end,
                lo_side.q_e,
                lo_side.err_e,
                lo_side.e_open_end,
            )
        };
        if !(t0 < t1 && s0 < s1) {
            return Ok(None);
        }

        // Certify all four non-open rectangle boundaries against the full opposing intervals.
        if !lo_side.c_open_end
            && !point_past_curve(k, lo_side.q_c, lo_side.err_c, edge, s0, s1, exit_tol)?
        {
            return Ok(None);
        }
        if !hi_side.c_open_end
            && !point_past_curve(k, hi_side.q_c, hi_side.err_c, edge, s0, s1, exit_tol)?
        {
            return Ok(None);
        }
        if !s0_open && !point_past_curve(k, q_s0, err_s0, self, t0, t1, exit_tol)? {
            return Ok(None);
        }
        if !s1_open && !point_past_curve(k, q_s1, err_s1, self, t0, t1, exit_tol)? {
            return Ok(None);
        }

        // Every point of the crossing component on `edge` lies in `[s0, s1]`.
        let mut reach = 0.0_f64;
        for (a, b) in [(s0, s), (s, s1)] {
            if a < b {
                let Some(([u0, u1], rho)) = edge.piece_tube(a, b)? else {
                    return Ok(None);
                };
                let d = (u0 - p).length().max((u1 - p).length());
                let bound = (d + rho) * (1.0 + gamma(4));
                if !bound.is_finite() {
                    return Ok(None);
                }
                reach = reach.max(bound);
            }
        }
        Ok((reach > 0.0 && reach.is_finite()).then_some(reach))
    }

    /// The reach of [`Curve::crossing_reach`] where the tangents prove none, from the chords
    /// that run from the crossing to the points beside it (not upstream,
    /// tangency-labs/solidcraft#32231); the arguments are the same.
    ///
    /// Proof. Take a parameter window about the crossing on each curve, and let every chord
    /// from the crossing to a point of this curve's window make at least the angle `theta`, as
    /// a line, with every chord to a point of `edge`'s window. Let a point `e` of the one be
    /// within `tolerance` of a point `c` of the other, both in their windows. The distance
    /// from `e` to the line through the crossing and `c` is `|e - p| sin phi` for the angle
    /// `phi` between the two chords, `theta <= phi <= pi - theta`, and no more than
    /// `|e - c|`: so `|e - p| <= tolerance / sin theta`, and the same holds of `|c - p|`. Now
    /// follow the pairs `(c, e)` within `tolerance` of each other from the crossing without a
    /// jump. To leave the windows they pass a window's end, which lies farther than
    /// `tolerance / sin theta` from `p` by the check on `covered`: they never do, and that is
    /// the reach. Where the two curves' points at `t` and `s` are themselves apart by `gap`, the
    /// chords start `gap` apart, which adds to the tolerance; where they are off `p`, that
    /// adds to the reach.
    ///
    /// `tolerance` is one distance between the two curves, not one for each: what the tangents'
    /// bound proves too, where one curve moves by `tolerance` and the other stays. The caller
    /// passes the larger of the two operands' tolerances, not their sum
    /// (`proto_vertex_tolerance_of_pcs`), as the coincidence rule has it for two points
    /// (docs/booleans.md, "One point or two").
    ///
    /// The chords tell curves apart that the tangents do not: along a steady bend of radius
    /// `R` the chord over a length `w` turns by `w / 2R` and the tangent by `w / R`. A line
    /// that cuts a cap of depth `d` off a circle crosses it at about `sqrt(2 d / R)`, and
    /// `w sin(theta)` with the chord's turn taken off is at most `d`: a cap clearly deeper than
    /// the tolerance is proved, by the tangents one of over twice the tolerance. It is
    /// proved only over a short range of windows, so these double.
    ///
    /// Each side of the crossing has its own cone ([`Curve::chord_cone`]), and `theta` is the
    /// least over a side of one curve and a side of the other. A side where the curve ends at
    /// the crossing has no points. An end of the curve's own domain ends the window with
    /// nothing past it, except on a closed curve, which runs on there: that proves nothing.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    pub(crate) fn crossing_reach_by_chords(
        &self,
        k: &Kernel,
        t: f64,
        edge: &Self,
        s: f64,
        p: Vec3,
        tolerance: f64,
    ) -> Result<Option<f64>> {
        if !(tolerance > 0.0 && tolerance.is_finite() && t.is_finite() && s.is_finite()) {
            return Ok(None);
        }
        // the first window's half width on each curve: a few tolerances of length
        let speed = |c: &Self, at: f64| -> Result<Option<f64>> {
            Ok(soft(c.evaluate(k, at, 1, true, false))?
                .and_then(|d| d.get(1).map(|v| v.length()))
                .filter(|v| v.is_finite() && *v > 0.0))
        };
        let (Some(v_c), Some(v_e)) = (speed(self, t)?, speed(edge, s)?) else {
            return Ok(None);
        };
        let mut width = 4.0 * tolerance;
        for _ in 0..2 * CROSSING_WINDOWS {
            k.check_cancelled(OP)?;
            let mut covered = f64::INFINITY;
            let mut sides: [Vec<ChordCone>; 2] = [Vec::new(), Vec::new()];
            for (((curve, at), speed), cones) in [self, edge]
                .into_iter()
                .zip([t, s])
                .zip([v_c, v_e])
                .zip(&mut sides)
            {
                let domain = curve.natural_interval();
                let h = width / speed;
                for (to, bound) in [
                    ((at - h).max(domain.min()), domain.min()),
                    ((at + h).min(domain.max()), domain.max()),
                ] {
                    let at_end = (to - bound).abs() <= 0.0;
                    if at_end && soft(curve.is_closed(k, &domain, tolerance))? != Some(false) {
                        return Ok(None);
                    }
                    if (to - at).abs() <= 0.0 {
                        continue;
                    }
                    let Some(cone) = curve.chord_cone(at, to)? else {
                        return Ok(None);
                    };
                    if !at_end {
                        covered = covered
                            .min(((cone.end - p).length() - cone.rounding) * (1.0 - gamma(8)));
                    }
                    cones.push(cone);
                }
            }
            let [of_curve, of_edge] = &sides;
            let mut theta = f64::INFINITY;
            let (mut gap, mut off) = (0.0_f64, 0.0_f64);
            for c in of_curve {
                for e in of_edge {
                    let between = angle(c.axis, e.axis);
                    let acute = between.min(std::f64::consts::PI - between);
                    theta = theta.min(acute * (1.0 - gamma(8)) - c.half_angle - e.half_angle);
                    let rounding = c.rounding + e.rounding;
                    gap = gap.max((c.start - e.start).length() + rounding);
                    off = off.max((c.start - p).length().max((e.start - p).length()) + rounding);
                }
            }
            if theta.is_finite() && theta > 0.0 {
                let reach = ((tolerance + gap) / det::sin(theta) + off) * (1.0 + gamma(8));
                if reach < covered {
                    return Ok(Some(reach));
                }
            }
            width *= 2.0;
        }
        Ok(None)
    }

    /// A cone holding the direction from this curve's point at `from` to each of its other
    /// points as far as `to`, on either side of `from`. Every point of a Bezier piece with
    /// positive weights is a convex combination of its control points, so its direction from
    /// any point is a combination with non-negative coefficients of theirs, and lies in every
    /// cone of less than a quarter turn that holds them. The first control point is the
    /// curve's point at `from` itself and has no direction. The axis halves the angle between
    /// the directions to the nearest and the farthest control point, the two extremes of a
    /// steady bend. `None` as [`Curve::tangent_cone`].
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    fn chord_cone(&self, from: f64, to: f64) -> Result<Option<ChordCone>> {
        let (a, b) = (from.min(to), from.max(to));
        if !(a.is_finite() && b.is_finite() && a < b) {
            return Ok(None);
        }
        let Some(form) = form(self) else {
            return Ok(None);
        };
        let Some(pieces) = control_pieces(&form, a, b, None)? else {
            return Ok(None);
        };
        let rounding = pieces.iter().fold(0.0_f64, |m, (_, e)| m.max(*e)) * 3.0_f64.sqrt();
        let mut points: Vec<Vec3> = pieces.into_iter().flat_map(|(points, _)| points).collect();
        if to < from {
            points.reverse();
        }
        let (Some((&start, rest)), Some(&end)) = (points.split_first(), points.last()) else {
            return Ok(None);
        };
        // each direction with the angle its points' rounding may turn it by
        let mut directions = Vec::new();
        for &q in rest {
            let d = q - start;
            let len = d.length();
            if len.is_nan() || len <= 2.0 * rounding {
                return Ok(None);
            }
            directions.push((d / len, det::asin((2.0 * rounding / len).min(1.0))));
        }
        let (Some((near, _)), Some((far, _))) = (directions.first(), directions.last()) else {
            return Ok(None);
        };
        let sum = *near + *far;
        let length = sum.length();
        // (two directions a third of a turn apart or more)
        if length.is_nan() || length <= 1.0 {
            return Ok(None);
        }
        let axis = sum / length;
        let half_angle = directions.iter().fold(0.0_f64, |m, (d, own)| {
            m.max((angle(axis, *d) + own) * (1.0 + gamma(8)) + gamma(8))
        });
        Ok(
            (half_angle < 0.5 * std::f64::consts::PI).then_some(ChordCone {
                axis,
                half_angle,
                start,
                end,
                rounding,
            }),
        )
    }

    /// How far this curve strays from the line through `p` along `along` (a tangent of the
    /// curve at parameter `s`, `p` a point near the curve there), enclosed over the curve
    /// from `s` out to `reach` from `p` either way. On each side of `s` a parameter window
    /// is widened until it is sure to hold the curve out to `reach` from `p` (its far end
    /// times the cosine of its cone, as [`Curve::crossing_reach`]) or ends at the end of
    /// the domain. Every tangent over the window lies in its cone of half angle `alpha`
    /// about the axis ([`Curve::tangent_cone`]), so every point `q` of the window lies in
    /// that cone from the curve's point `c` at `s` (the window's end there, within the
    /// cone's rounding), and `q - c` makes at most `phi`, the angle between the axis and
    /// `along` as lines plus `alpha`, with the line. A point within `reach` of `p` is
    /// within `reach + |c - p|` of `c`, so within `|c - p| + (reach + |c - p|) sin phi` of
    /// the line. `None` where a window has no cone, none holds the reach, or `phi` reaches
    /// a quarter turn: nothing is enclosed.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation.
    pub(crate) fn stray_from_line(
        &self,
        k: &Kernel,
        s: f64,
        along: Vec3,
        p: Vec3,
        reach: f64,
    ) -> Result<Option<f64>> {
        let finite = [s, reach, along.x, along.y, along.z, p.x, p.y, p.z]
            .iter()
            .all(|v| v.is_finite());
        if !(finite && reach > 0.0 && along.length() > 0.0) {
            return Ok(None);
        }
        let domain = self.natural_interval();
        let Some(speed) = soft(self.evaluate(k, s, 1, true, false))?
            .and_then(|d| d.get(1).map(|v| v.length()))
            .filter(|v| v.is_finite() && *v > 0.0)
        else {
            return Ok(None);
        };
        let mut stray = 0.0_f64;
        for upper in [false, true] {
            let mut width = 1.25 * reach;
            let mut held = None;
            for _ in 0..CROSSING_WINDOWS {
                k.check_cancelled(OP)?;
                let h = width / speed;
                let (lo, hi) = if upper {
                    (s, (s + h).min(domain.max()))
                } else {
                    ((s - h).max(domain.min()), s)
                };
                if lo >= hi {
                    if (upper && s >= domain.max()) || (!upper && s <= domain.min()) {
                        // `s` is the domain's end on this side: no curve beyond it
                        held = Some(None);
                        break;
                    }
                    width *= 4.0;
                    continue;
                }
                let Some(cone) = self.tangent_cone(lo, hi)? else {
                    return Ok(None);
                };
                let (near, far, far_t, bound) = if upper {
                    (cone.ends[0], cone.ends[1], hi, domain.max())
                } else {
                    (cone.ends[1], cone.ends[0], lo, domain.min())
                };
                let covered = if (far_t - bound).abs() > 0.0 {
                    ((far - p).length() - cone.rounding)
                        * det::cos(cone.half_angle)
                        * (1.0 - gamma(8))
                } else {
                    f64::INFINITY
                };
                if covered >= reach {
                    held = Some(Some((cone, near)));
                    break;
                }
                width *= 4.0;
            }
            let Some(window) = held else {
                return Ok(None);
            };
            let Some((cone, near)) = window else {
                continue;
            };
            let between = angle(cone.axis, along);
            let acute = between.min(std::f64::consts::PI - between);
            let phi = (acute + cone.half_angle) * (1.0 + gamma(8)) + gamma(8);
            if phi.is_nan() || phi >= 0.5 * std::f64::consts::PI {
                return Ok(None);
            }
            let off = ((near - p).length() + cone.rounding) * (1.0 + gamma(4));
            let side = (off + (reach + off) * det::sin(phi)) * (1.0 + gamma(4)) + gamma(4) * reach;
            stray = stray.max(side);
        }
        Ok((!stray.is_nan()).then_some(stray))
    }

    /// Whether every point of this curve over `interval` is proved to lie within `radius`
    /// of `other` over `other_interval`, or within one of the balls `ends` (a centre and a
    /// radius each: the vertices `other` runs between, with their tolerances, which hold
    /// its ends) (module docs). `false` proves nothing: the curves may be farther apart, of
    /// a kind without a hull, or closer than the pieces tried could show.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation (a failed evaluation or point drop proves nothing).
    pub fn proved_near(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        other: &Self,
        other_interval: &Extent1d,
        radius: f64,
        ends: &[(Vec3, f64)],
    ) -> Result<bool> {
        let work = k.context.proof_work();
        charge_optional(work, Some(64))?;
        let (a, b) = (interval.min(), interval.max());
        let (lo, hi) = (other_interval.min(), other_interval.max());
        let finite = [a, b, lo, hi, radius].iter().all(|v| v.is_finite());
        if !(finite && a <= b && lo <= hi && radius >= 0.0) {
            return Ok(false);
        }
        let (Some(mine), Some(theirs)) = (form(self), form(other)) else {
            return Ok(false);
        };
        let reference = if work.is_some() {
            charge_optional(work, Some(128))?;
            let hint = |curve: &Curve| match curve.kind() {
                CurveKind::Ellipse(e) if e.is_circle() => {
                    Some(crate::nurbs::circle_deviation::RefCircle {
                        center: e.position().origin(),
                        x_axis: e.position().x_axis(),
                        y_axis: e.position().y_axis(),
                        radius: e.x_radius(),
                    })
                }
                _ => None,
            };
            hint(self).or_else(|| hint(other))
        } else {
            None
        };
        let Some(mut cuts) = soft(mine.breaks_observed(a, b, work))? else {
            return Ok(false);
        };
        // the other curve closed within the radius: this one is cut where its seam drops
        // (module docs, "A seam")
        let closed = soft(other.is_closed(k, other_interval, radius))?.unwrap_or(false);
        if closed {
            if let Some(seam) = soft(other.evaluate_point(k, lo))? {
                if let Some((t, _)) = foot_on(k, self, interval, seam)? {
                    charge_optional(work, u64::try_from(cuts.len()).ok())?;
                    if a < t && t < b && !cuts.contains(&t) {
                        let mut logical = cuts.len();
                        crate::curve::curve::p2::proof_vec_capacity(
                            work,
                            &mut cuts,
                            &mut logical,
                            1,
                            8,
                            OP,
                        )?;
                        cuts.push(t);
                        if let Some(work) = work {
                            if charged_order(&mut cuts, |n| work.charge(u64::try_from(n).ok()))
                                .is_none()
                            {
                                work.disable();
                                return Err(work.stopped(OP));
                            }
                        } else {
                            cuts.sort_by(f64::total_cmp);
                        }
                    }
                }
            }
        }
        let windows = cuts.windows(2).filter_map(|w| match *w {
            [x, y] => Some((x, y, DEPTH)),
            _ => None,
        });
        let mut logical_stack = 0;
        let mut stack: Vec<(f64, f64, usize)> = if work.is_some() {
            let mut values = Vec::new();
            crate::curve::curve::p2::proof_vec_capacity(
                work,
                &mut values,
                &mut logical_stack,
                cuts.len().saturating_sub(1),
                24,
                OP,
            )?;
            values.extend(windows);
            values
        } else {
            windows.collect()
        };
        // the foot of a point on the other curve: where to look, not part of the proof
        let foot = |p: Vec3| -> Result<Option<f64>> {
            Ok(foot_on(k, other, other_interval, p)?.map(|(t, _)| t))
        };
        let mut tried = 0_usize;
        while let Some((x, y, depth)) = {
            if work.is_some() && !stack.is_empty() {
                charge_optional(work, Some(25))?;
            }
            stack.pop()
        } {
            k.check_cancelled(OP)?;
            tried += 1;
            if tried > MAX_PIECES {
                return Ok(false);
            }
            let Some(piece) = soft(mine.tube_observed(x, y, work))?.flatten() else {
                return Ok(false);
            };
            // in a ball: the tube's segment is no farther from the centre than its ends
            let in_ball = |&(centre, reach): &(Vec3, f64)| {
                let far = (piece.a - centre).length().max((piece.b - centre).length());
                let far = far * (1.0 + gamma(4)) + gamma(4) * centre.length();
                (piece.rho + far) * (1.0 + gamma(1)) <= reach
            };
            charge_optional(work, u64::try_from(ends.len()).ok())?;
            if ends.iter().any(in_ball) {
                continue;
            }
            let (Some(s), Some(t)) = (foot(piece.a)?, foot(piece.b)?) else {
                return Ok(false);
            };
            // the bound against the other curve's piece over `[u, v]`
            let against = |u: f64, v: f64| -> Result<Option<f64>> {
                if let (Some(work), Some(reference), Form::Spline(a, _), Form::Spline(b, _)) =
                    (work, reference.as_ref(), &mine, &theirs)
                {
                    k.check_cancelled(OP)?;
                    if let (Some(a), Some(b)) = (a.nurb.as_ref(), b.nurb.as_ref()) {
                        let certified =
                            crate::nurbs::circle_deviation::hausdorff_about_circle_with_work(
                                a,
                                [x, y],
                                b,
                                [u, v],
                                reference,
                                work,
                            );
                        k.check_cancelled(OP)?;
                        charge_optional(Some(work), Some(0))?;
                        if let Some(Some(bound)) = soft(certified)? {
                            if bound <= radius {
                                return Ok(Some(bound));
                            }
                        }
                    }
                }
                // Ineligible, unproved or loose certificates retain the old tube proof.
                Ok(soft(theirs.tube_observed(u, v, work))?
                    .flatten()
                    .map(|facing| {
                        let reach = segment_distance(piece.a, facing.a, facing.b)
                            .max(segment_distance(piece.b, facing.a, facing.b));
                        (piece.rho + reach + facing.rho) * (1.0 + gamma(3))
                    }))
            };
            let (low, high) = (s.min(t), s.max(t));
            let Some(mut bound) = against(low, high)? else {
                return Ok(false);
            };
            if closed && bound > radius {
                // the other curve's piece round its seam (module docs, "A seam")
                for (u, v) in [(lo, low), (high, hi)] {
                    if let Some(round) = against(u, v)? {
                        bound = bound.min(round);
                    }
                }
            }
            if bound <= radius {
                continue;
            }
            let mid = 0.5 * (x + y);
            if depth == 0 || !(x < mid && mid < y) {
                return Ok(false);
            }
            crate::curve::curve::p2::proof_vec_capacity(
                work,
                &mut stack,
                &mut logical_stack,
                2,
                24,
                OP,
            )?;
            stack.push((mid, y, depth - 1));
            stack.push((x, mid, depth - 1));
        }
        Ok(true)
    }

    /// Whether the proofs here can enclose this curve at all (a line, or a B-spline form
    /// with its NURB: a B-spline, ellipse, hyperbola or parabola). Of any other kind
    /// ([`Curve::proved_near`] and [`Curve::proved_together`]) nothing is proved.
    pub(crate) fn can_be_proved(&self) -> bool {
        form(self).is_some()
    }

    /// The same finite proof on query-owned copies with one optional allowance.
    /// A proof-work stop is caught here only; actual Boolean geometry is untouched.
    pub(crate) fn proved_together_with_work(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        other: (&Self, &Extent1d),
        radius: f64,
        ends: &[(Vec3, f64)],
        work: &ProofWork,
    ) -> Result<bool> {
        const OP_WORK: &str = "curve::proximity::proved_together_with_work";
        k.check_real_cancelled(OP_WORK)?;
        let result = (|| {
            let Some(query) = k.optional_proof_view(work) else {
                return Ok(false);
            };
            let Some(mine) = self.clone_for_optional_proof(work)? else {
                return Ok(false);
            };
            let Some(theirs) = other.0.clone_for_optional_proof(work)? else {
                return Ok(false);
            };
            mine.proved_together(&query, interval, &theirs, other.1, radius, ends)
        })();
        k.check_real_cancelled(OP_WORK)?;
        match result {
            Err(error @ crate::error::SolidError::Cancelled { .. }) => Err(error),
            _ if work.is_disabled() => Ok(false),
            other => other,
        }
    }

    /// Whether the two curves are proved to stay within `radius` of each other over their
    /// intervals: every point of each within `radius` of the other or in one of the balls
    /// `ends` ([`Curve::proved_near`] both ways).
    ///
    /// # Errors
    ///
    /// Those of [`Curve::proved_near`].
    pub fn proved_together(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        other: &Self,
        other_interval: &Extent1d,
        radius: f64,
        ends: &[(Vec3, f64)],
    ) -> Result<bool> {
        Ok(
            self.proved_near(k, interval, other, other_interval, radius, ends)?
                && other.proved_near(k, other_interval, self, interval, radius, ends)?,
        )
    }

    /// Where this curve over `interval` and `other` over `other_interval` run together within
    /// `radius` (module docs, "The run"): each curve's two ends dropped on the other, those
    /// within `radius` bounding the run, and the run proved by [`Curve::proved_together`].
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`](crate::error::SolidError::InvalidInput) for a radius not finite
    /// and positive or an interval not finite or reversed; the evaluations' errors and those
    /// of the proof (its cancellation).
    pub fn proved_overlap(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        other: &Self,
        other_interval: &Extent1d,
        radius: f64,
    ) -> Result<Overlap> {
        let Some(run) = self.run_with(k, interval, other, other_interval, radius)? else {
            return Ok(Overlap::Apart);
        };
        let [mine, theirs] = &run.intervals;
        Ok(
            if self.proved_together(k, mine, other, theirs, radius, &[])? {
                Overlap::Proved(run)
            } else {
                Overlap::Unproved(run)
            },
        )
    }

    /// [`Curve::proved_overlap`], the run proved first by the closed bounds for two curves along
    /// one circle and for two copies of one spline (module docs, "A certified run"): a run they
    /// prove takes a few pieces however small `radius` is. What [`Curve::proved_overlap`] proves
    /// is proved here too, and the run is the same.
    ///
    /// # Errors
    ///
    /// Those of [`Curve::proved_overlap`].
    pub fn certified_overlap(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        other: &Self,
        other_interval: &Extent1d,
        radius: f64,
    ) -> Result<Overlap> {
        let Some(run) = self.run_with(k, interval, other, other_interval, radius)? else {
            return Ok(Overlap::Apart);
        };
        let [mine, theirs] = &run.intervals;
        let circle = |c: &Self| matches!(c.kind(), CurveKind::Ellipse(e) if e.is_circle());
        let certified = match (self.kind(), other.kind()) {
            (CurveKind::BSpline(a), CurveKind::BSpline(b)) => {
                match (a.nurb.as_ref(), b.nurb.as_ref()) {
                    (Some(a), Some(b))
                        if a.cpts().len().saturating_add(b.cpts().len()) <= SPLINE_POINTS =>
                    {
                        // a bound that can't be formed proves nothing; a stop is passed on
                        soft(certified_hausdorff_with_poll(
                            a,
                            [mine.min(), mine.max()],
                            b,
                            [theirs.min(), theirs.max()],
                            || k.check_cancelled(OP),
                        ))?
                        .is_some_and(|bound| bound <= radius)
                    }
                    _ => false,
                }
            }
            _ if circle(self) || circle(other) => {
                let work = ProofWork::new(CIRCLE_WORK);
                self.proved_together_with_work(k, mine, (other, theirs), radius, &[], &work)?
            }
            _ => false,
        };
        Ok(
            if certified || self.proved_together(k, mine, other, theirs, radius, &[])? {
                Overlap::Proved(run)
            } else {
                Overlap::Unproved(run)
            },
        )
    }

    /// The run of [`Curve::proved_overlap`], found and not proved; `None` for curves apart.
    ///
    /// # Errors
    ///
    /// Those of [`Curve::proved_overlap`] but for the proof's.
    fn run_with(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        other: &Self,
        other_interval: &Extent1d,
        radius: f64,
    ) -> Result<Option<Run>> {
        let bounds = [
            interval.min(),
            interval.max(),
            other_interval.min(),
            other_interval.max(),
        ];
        if !(bounds.iter().all(|v| v.is_finite())
            && interval.min() <= interval.max()
            && other_interval.min() <= other_interval.max()
            && radius.is_finite()
            && radius > 0.0)
        {
            return Err(crate::error::SolidError::invalid_input(
                "curve::proximity::proved_overlap",
                "a radius not finite and positive, or an interval not finite or reversed",
            ));
        }
        // each end within the radius of the other curve: (this curve's parameter, the
        // other's, the point)
        let mut ends: Vec<(f64, f64, Vec3)> = Vec::new();
        for t in [interval.min(), interval.max()] {
            let p = self.evaluate_point(k, t)?;
            if let Some((s, d)) = foot_on(k, other, other_interval, p)? {
                if d <= radius {
                    ends.push((t, s, p));
                }
            }
        }
        for s in [other_interval.min(), other_interval.max()] {
            let q = other.evaluate_point(k, s)?;
            if let Some((t, d)) = foot_on(k, self, interval, q)? {
                if d <= radius {
                    ends.push((t, s, q));
                }
            }
        }
        let first = ends.iter().min_by(|a, b| a.0.total_cmp(&b.0));
        let last = ends.iter().max_by(|a, b| a.0.total_cmp(&b.0));
        let (Some(&(t0, s0, p0)), Some(&(t1, s1, p1))) = (first, last) else {
            return Ok(None);
        };
        let (mine, theirs, same_sense) = if (p1 - p0).length() > radius {
            // the run lies between its two ends
            (
                Extent1d::from_min_max(t0, t1),
                Extent1d::from_min_max(s0.min(s1), s0.max(s1)),
                s0 <= s1,
            )
        } else {
            // its ends are one point: a point of contact, or a loop through it
            let span = |pick: fn(&(f64, f64, Vec3)) -> f64| {
                ends.iter()
                    .map(pick)
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                        (lo.min(v), hi.max(v))
                    })
            };
            let (t_lo, t_hi) = span(|e| e.0);
            let (s_lo, s_hi) = span(|e| e.1);
            let mine = Extent1d::from_min_max(t_lo, t_hi);
            let theirs = Extent1d::from_min_max(s_lo, s_hi);
            match self.loop_along(k, &mine, other, &theirs, p0, radius)? {
                Some(same_sense) => (mine, theirs, same_sense),
                None => return Ok(None),
            }
        };
        let fraction = |ivl: &Extent1d, v: f64| ivl.inversion(v).parameter;
        let (Some(a0), Some(a1), Some(b0), Some(b1)) = (
            fraction(interval, mine.min()),
            fraction(interval, mine.max()),
            fraction(other_interval, theirs.min()),
            fraction(other_interval, theirs.max()),
        ) else {
            return Ok(None);
        };
        Ok(Some(Run {
            intervals: [mine, theirs],
            fractions: [[a0, a1], [b0, b1]],
            same_sense,
        }))
    }

    /// Whether this curve over `mine`, whose ends both lie at `at` (to `radius`), is a loop
    /// along `other` over `theirs` (module docs, "A loop"): its middle leaves the ball of
    /// radius `radius` about `at` and lies within `radius` of `other`. `Some` with whether
    /// `other` runs the loop's way there (their tangents at the middle and its foot), `None`
    /// for a point of contact, a loop away from `other` or a failed evaluation. The drop only
    /// finds where to look.
    fn loop_along(
        &self,
        k: &Kernel,
        mine: &Extent1d,
        other: &Self,
        theirs: &Extent1d,
        at: Vec3,
        radius: f64,
    ) -> Result<Option<bool>> {
        let middle = 0.5 * (mine.min() + mine.max());
        let Some(at_middle) = soft(self.evaluate(k, middle, 1, false, false))? else {
            return Ok(None);
        };
        let &[p, dp, ..] = at_middle.as_slice() else {
            return Ok(None);
        };
        if (p - at).length() <= radius {
            return Ok(None);
        }
        let Some((s, d)) = foot_on(k, other, theirs, p)? else {
            return Ok(None);
        };
        if d > radius {
            return Ok(None);
        }
        let Some(at_foot) = soft(other.evaluate(k, s, 1, false, false))? else {
            return Ok(None);
        };
        let &[_, dq, ..] = at_foot.as_slice() else {
            return Ok(None);
        };
        Ok(Some(dp.dot(dq) > 0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::ellipse::{Ellipse, EllipseOptions};
    use crate::curve::line::Line;
    use crate::math::Point3;

    /// (#34749 review) The sine two curves leave a common point at bounds how far a point of the one
    /// lies from the other. A line from the origin along x and a parabola from there, up at a slope
    /// of 1/10 that only grows: the bound is at most the least slope's sine, 0.0995, and every point
    /// of the parabola lies at least its distance from the origin times the bound off the line. Read
    /// the other way along the line, away from the parabola, the two part at a quarter turn or more;
    /// and from a parabola that starts along the line there is no bound.
    #[test]
    fn two_curves_leave_a_common_point_at_least_at_their_bounded_sine() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;

        let k = Kernel::default();
        let parabola = |slope: f64| {
            let points = [[0.0, 0.0], [1.0, slope], [2.0, 2.0 * slope + 0.3]];
            let points = points.map(|[x, y]| CPoint::new(x, y, 0.0, 1.0)).to_vec();
            let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            let net = NurbCurve::new(points, 2, knots).unwrap();
            Curve::from(BSplineCurve::from_nurb(net, 3, false))
        };
        let line = Curve::from(Line::from_points(
            Point3::ZERO,
            Point3::new(2.0, 0.0, 0.0),
            3,
        ));
        let along = line.natural_interval();
        let along = [along.min(), along.max()];
        let rising = parabola(0.1);
        let sine = |own: bool, other: &Curve| {
            let leaving = line.leaving_sine(&k, (along, own), other, ([0.0, 1.0], true));
            leaving.unwrap()
        };

        let least = sine(true, &rising).expect("they part");
        let slope = 0.1 / 1.01_f64.sqrt();
        assert!((0.9 * slope..=slope).contains(&least), "{least} {slope}");
        for i in 1..=50 {
            let p = rising.evaluate_point(&k, f64::from(i) / 50.0).unwrap();
            assert!(p.y >= least * p.distance(Point3::ZERO), "{p:?}");
        }
        assert_eq!(sine(false, &rising), Some(1.0), "to opposite sides");
        assert_eq!(sine(true, &parabola(0.0)), None, "one along the other");
    }

    /// (#34749 review) Two curves have no leaving angle where one of them jumps. The spline runs
    /// up from the origin to `(0, 1)`, jumps to `(1, 0)`, on the line along x, and runs up again to
    /// `(1, 10)`. Its tangents all lie within 12 degrees of a quarter turn from the line, so without
    /// the check for a jump the angle was given as one of 0.98 in sine, which puts `(1, 0)` that
    /// far off the line it lies on. The first piece alone does leave the line, and so do two pieces
    /// that meet at such a knot.
    #[test]
    fn a_curve_that_jumps_has_no_leaving_angle() {
        use crate::nurbs::math::CPoint;

        let k = Kernel::default();
        let line = Curve::from(Line::from_points(
            Point3::ZERO,
            Point3::new(10.0, 0.0, 0.0),
            3,
        ));
        let along = line.natural_interval();
        let along = ([along.min(), along.max()], true);
        let two_pieces = |second_from: [f64; 2]| {
            let points = [[0.0, 0.0], [0.0, 1.0], second_from, [1.0, 10.0]];
            let points = points.map(|[x, y]| CPoint::new(x, y, 0.0, 1.0));
            let knots = [0.0, 0.0, 0.5, 0.5, 1.0, 1.0];
            Curve::from(BSplineCurve::from_data(3, 3, 5, 1, &points, &knots).unwrap())
        };
        let jumps = two_pieces([1.0, 0.0]);
        let whole = ([0.0, 1.0], true);
        assert_eq!(line.leaving_sine(&k, along, &jumps, whole).unwrap(), None);
        assert_eq!(jumps.leaving_sine(&k, whole, &line, along).unwrap(), None);
        let start = line
            .leaving_sine(&k, along, &jumps, ([0.0, 0.25], true))
            .unwrap();
        assert!(start.is_some_and(|s| s > 0.99), "{start:?}");
        let joined = line.leaving_sine(&k, along, &two_pieces([0.0, 1.0]), whole);
        let joined = joined.unwrap();
        assert!(joined.is_some_and(|s| s > 0.9), "{joined:?}");

        // (#35649 review) no jump, but a stretch of 1e-15 of the range from (0, 1) down to (1, 0),
        // between two knots read as one: it was in no cone, and the angle came out as for the jump
        // (its net is borrowed, so taken as it stands: an owned one has the two knots made one, a jump)
        let points = [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 10.0]];
        let points = points.map(|[x, y]| CPoint::new(x, y, 0.0, 1.0));
        let knots = vec![0.0, 0.0, 0.5, 0.5 + 1e-15, 1.0, 1.0];
        let net = crate::nurbs::crv_basic::Curve::new(points.to_vec(), 1, knots.clone()).unwrap();
        let falls = Curve::from(BSplineCurve::from_nurb(net, 3, true));
        let Some(Form::Spline(stored, _)) = form(&falls) else {
            panic!("a spline");
        };
        assert_eq!(stored.nurb_ref().unwrap().knots(), knots, "two knots");
        assert!(connected_over(&falls, 0.0, 1.0).unwrap(), "no jump");
        assert!(!reads_stored_knots(&falls).unwrap());
        assert_eq!(line.leaving_sine(&k, along, &falls, whole).unwrap(), None);
        assert_eq!(falls.leaving_sine(&k, whole, &line, along).unwrap(), None);
    }

    /// (#39522 review) A curve can run back between two knots next to each other: up from the origin to
    /// `(0, 1)`, down to `(1, 0)` on the line along x, and up to `(1, 10)`. Read by a scan, the two
    /// knots were one, and the piece between them was passed over: the angle was given as one of
    /// 0.98 in sine, though the curve comes back to the line.
    #[test]
    fn a_piece_between_two_knots_next_to_each_other_is_not_passed_over() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;

        let k = Kernel::default();
        let end = Point3::new(10.0, 0.0, 0.0);
        let line = Curve::from(Line::from_points(Point3::ZERO, end, 3));
        let along = line.natural_interval();
        let along = ([along.min(), along.max()], true);
        let points = [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 10.0]];
        let points = points.map(|[x, y]| CPoint::new(x, y, 0.0, 1.0)).to_vec();
        let knots = vec![0.0, 0.0, 0.5, 0.5_f64.next_up(), 1.0, 1.0];
        let nurb = NurbCurve::new(points, 1, knots).unwrap();
        let back = Curve::from(BSplineCurve::from_nurb(nurb, 3, true));
        let whole = ([0.0, 1.0], true);
        assert_eq!(line.leaving_sine(&k, along, &back, whole).unwrap(), None);
        assert_eq!(back.leaving_sine(&k, whole, &line, along).unwrap(), None);
    }

    /// (#40645 review) One segment written twice leaves its start at no angle, also where the
    /// weights of the one are so small that their products are lost.
    #[test]
    fn a_leaving_angle_is_not_read_off_weights_too_small_to_multiply() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;

        let end = Point3::new(1.0, 0.5, 0.0);
        let line = Curve::from(Line::from_points(Point3::ZERO, end, 3));
        let along = line.natural_interval();
        let along = ([along.min(), along.max()], true);
        let sine = |w: f64, y: f64| {
            let points = vec![CPoint::new(0.0, 0.0, 0.0, w), CPoint::new(w, w * y, 0.0, w)];
            let net = NurbCurve::new(points, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
            let same = Curve::from(BSplineCurve::from_nurb(net, 3, true));
            line.leaving_sine(&Kernel::default(), along, &same, ([0.0, 1.0], true))
                .unwrap()
        };
        assert_eq!(sine(1.0, 0.5), None, "one segment twice");
        assert_eq!(sine(2e-162, 0.5), None, "the same with small weights");
        assert!(sine(1.0, 0.0).is_some_and(|s| s > 0.44), "two segments");

        // (#35649 review) a segment 2^-410 long, whose end falls out of the products with a weight of
        // 2^-330 though that weight alone leaves room for its own square
        let tiny = |w: f64| {
            let s = det::powi(2.0, -410);
            let end = CPoint::new(s * w, s * w / 32.0, 0.0, w);
            let points = vec![CPoint::new(0.0, 0.0, 0.0, w), end];
            let net = NurbCurve::new(points, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
            Curve::from(BSplineCurve::from_nurb(net, 3, true))
        };
        let whole = ([0.0, 1.0], true);
        let (one, other) = (tiny(1.0), tiny(det::powi(2.0, -330)));
        let k = Kernel::default();
        assert_eq!(one.leaving_sine(&k, whole, &other, whole).unwrap(), None);
    }

    /// #34749 review: one question for a leaving angle has a bounded cost. Against a line, a curve of
    /// 5000 spans, all in one direction, is told nothing of as a whole, before a span of it is read;
    /// over its first 2500 the angle comes out. No span is looked for by a scan of the 5003 knots,
    /// as each was, and a question cancelled meanwhile stops there.
    #[test]
    fn a_leaving_angle_reads_no_more_than_its_share_of_spans() {
        use crate::curve::length_bound::SCANS;
        use crate::kernel::CancelToken;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;

        let spans = 5000_u32;
        let points = (0..=spans).map(|i| CPoint::new(f64::from(i), 0.5 * f64::from(i), 0.0, 1.0));
        let knots = [0].into_iter().chain(0..=spans).chain([spans]);
        let knots = knots.map(f64::from).collect();
        let net = NurbCurve::new(points.collect(), 1, knots).unwrap();
        let long = Curve::from(BSplineCurve::from_nurb(net, 3, false));
        let end = Point3::new(1.0, 0.0, 0.0);
        let line = Curve::from(Line::from_points(Point3::ZERO, end, 3));
        let along = line.natural_interval();
        let along = ([along.min(), along.max()], true);

        let mut k = Kernel::default();
        let counted = CancelToken::after_polls(u64::MAX);
        k.set_cancel_token(counted.clone());
        let scans = SCANS.get();
        let whole = line.leaving_sine(&k, along, &long, ([0.0, 5000.0], true));
        assert_eq!(whole.unwrap(), None);
        assert!(counted.polls().is_some_and(|n| n < 10), "{counted:?}");
        let half = ([0.0, 2500.0], true);
        let sine = line.leaving_sine(&k, along, &long, half).unwrap();
        let slope = 1.0 / 5.0_f64.sqrt();
        let near = |s: f64| s <= slope && s > slope - 1e-9;
        assert!(sine.is_some_and(near), "{sine:?} {slope}");
        assert_eq!(SCANS.get() - scans, 0);

        k.set_cancel_token(CancelToken::after_polls(100));
        let stopped = line.leaving_sine(&k, along, &long, half);
        assert!(stopped.is_err_and(|e| e.is_cancelled()));
        // (and before a knot is read, where the curve has more spans than are read)
        k.set_cancel_token(CancelToken::after_polls(0));
        let stopped = long.leaving_sine(&k, ([0.0, 5000.0], true), &line, along);
        assert!(stopped.is_err_and(|e| e.is_cancelled()));
    }

    /// (#35649 review) Two curves that start together and meet again have no leaving angle, however
    /// small they are: an arch over `(2 s, 0)`, `s / 1024` high at its middle control point, and a
    /// segment to its top. At `s = 2^-530` the squares of the cross products are below the smallest
    /// numbers, the arch's cone came out too narrow, and an angle of 0.0005 was told.
    #[test]
    fn a_leaving_angle_is_not_read_from_lengths_whose_squares_are_nothing() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        for s in [0_u64, 300, 530].map(|e| f64::from_bits((1023 - e) << 52)) {
            let of = |points: &[[f64; 2]], knots: Vec<f64>| {
                let points = points.iter().map(|&[x, y]| CPoint::new(x, y, 0.0, NOW));
                let net = NurbCurve::new(points.collect(), points_degree(&knots), knots).unwrap();
                let curve = Curve::from(BSplineCurve::from_nurb(net, 3, false));
                // (without weights, so that nothing but the length itself declines)
                assert!(weights_leave_room(&curve));
                curve
            };
            let arch = [[0.0, 0.0], [s, s / 1024.0], [2.0 * s, 0.0]];
            let arch = of(&arch, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
            let chord = of(&[[0.0, 0.0], [s, s / 2048.0]], vec![0.0, 0.0, 1.0, 1.0]);
            let whole = ([0.0, 1.0], true);
            assert_eq!(
                chord.leaving_sine(&k, whole, &arch, whole).unwrap(),
                None,
                "{s:e}"
            );
            assert_eq!(
                arch.leaving_sine(&k, whole, &chord, whole).unwrap(),
                None,
                "{s:e}"
            );
        }
    }

    /// The degree of one Bezier span with these knots.
    fn points_degree(knots: &[f64]) -> usize {
        knots.len() / 2 - 1
    }

    /// (#39522 review) What a leaving angle reads of a whole curve is bounded as well: a curve of more
    /// knots than that is not asked about, however short the stretch.
    #[test]
    fn a_leaving_angle_is_not_asked_of_a_curve_with_too_many_knots() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;
        let line = Line::from_points(Point3::ZERO, Point3::new(1.0, 0.0, 0.0), 3);
        let line = Curve::from(line);
        let along = line.natural_interval();
        let along = ([along.min(), along.max()], true);
        let sine = |knots: usize| {
            // a polyline: as many points as knots, less two
            let spans = u32::try_from(knots - 3).unwrap();
            let points = (0..=spans).map(f64::from);
            let points = points.map(|i| CPoint::new(i, 0.5 * i, 0.0, 1.0));
            let knots = [0].into_iter().chain(0..=spans).chain([spans]);
            let net = NurbCurve::new(points.collect(), 1, knots.map(f64::from).collect()).unwrap();
            let long = Curve::from(BSplineCurve::from_nurb(net, 3, false));
            line.leaving_sine(&Kernel::default(), along, &long, ([0.0, 1.0], true))
                .unwrap()
        };
        assert!(sine(LEAVING_KNOTS).is_some_and(|s| s > 0.4));
        assert_eq!(sine(LEAVING_KNOTS + 1), None);
    }

    /// (#40645 review) The spans a proof with an allowance collects: the ends of the piece and each
    /// knot value strictly inside it once, as [`spline_breaks`] gives them; none at all once they are
    /// one more than the allowance. They used to be collected whole, of a million knots too, before
    /// the allowance was asked.
    #[test]
    fn the_spans_of_a_piece_are_collected_up_to_the_allowance() {
        let knots = [0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 3.0, 4.0, 5.0, 5.0];
        let between = |a, b, most| breaks_between(&knots, a, b, most);
        let whole = vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(between(0.0, 5.0, None), Some(whole.clone()));
        assert_eq!(
            between(0.0, 5.0, Some(5)),
            Some(whole),
            "five spans of five"
        );
        assert_eq!(between(0.0, 5.0, Some(4)), None, "five spans of four");
        assert_eq!(between(1.0, 2.5, Some(2)), Some(vec![1.0, 2.0, 2.5]));
        assert_eq!(between(2.0, 3.0, Some(1)), Some(vec![2.0, 3.0]));
        assert_eq!(between(3.25, 3.75, Some(1)), Some(vec![3.25, 3.75]));
    }

    #[test]
    fn subnormal_split_rounding_cannot_prove_crossing_curves_disjoint() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;

        let k = Kernel::default();
        let domain = Extent1d::from_min_max(0.0, 1.0);
        let left = Extent1d::from_min_max(0.0, 0.5);
        let crossing = Curve::from(Line::from_points(
            Point3::new(3.0 / 10.0, 1.0 / 40.0, 0.0),
            Point3::new(9.0 / 20.0, 1.0 / 40.0, 0.0),
            3,
        ));
        for weight in [f64::from_bits(16), f64::MIN_POSITIVE, 1.0] {
            // Equal weights define exactly (u, u/16, 0). At the smallest
            // weight, splitting at 1/2 rounds the weighted y = 2^-1075 to zero.
            let curve = Curve::from(BSplineCurve::from_nurb(
                NurbCurve::new(
                    vec![
                        CPoint::new(0.0, 0.0, 0.0, weight),
                        CPoint::new(weight, weight / 16.0, 0.0, weight),
                    ],
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                )
                .unwrap(),
                3,
                false,
            ));
            if let Some(bounds) = native_piece_box(&curve, &left) {
                assert!(
                    bounds.contains_point(Point3::new(0.5, 1.0 / 32.0, 0.0), 0.0),
                    "weight {weight}: {bounds:?} misses the exact endpoint"
                );
            }
            // At the stored horizontal y = fl(1/40), x = 16y is strictly inside
            // both pieces. This is an exact intersection of the stored inputs.
            assert!(!curve.proved_disjoint(&k, left, &crossing, domain).unwrap());
        }
    }

    #[test]
    fn disjoint_curves_need_whole_span_separation() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let seam = Curve::from(Line::from_points(
            Point3::new(-1.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            3,
        ));
        let cubic = |heights: [f64; 4]| {
            let points = [-1.0, -1.0 / 3.0, 1.0 / 3.0, 1.0]
                .into_iter()
                .zip(heights)
                .map(|(x, y)| CPoint::new(x, y, 0.0, NOW))
                .collect();
            Curve::from(BSplineCurve::from_nurb(
                NurbCurve::new(points, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap(),
                3,
                false,
            ))
        };
        let domain = Extent1d::from_min_max(0.0, 1.0);
        // Negative controls, but y(t) = 1 - 3.3t(1-t) >= 0.175 everywhere.
        let apart = cubic([1.0, -0.1, -0.1, 1.0]);
        assert!(seam.proved_disjoint(&k, domain, &apart, domain).unwrap());
        // All three stations are positive, but y(1/4) = -13/32: two crossings.
        let crossing = cubic([1.0, -3.0, 3.0, 1.0]);
        for t in [0.0, 0.5, 1.0] {
            assert!(crossing.evaluate_point(&k, t).unwrap().y > 0.0);
        }
        assert!(!seam.proved_disjoint(&k, domain, &crossing, domain).unwrap());
        assert!(seam
            .proved_disjoint(&k, domain, &crossing, Extent1d::from_min_max(0.5, 1.0))
            .unwrap());
        assert!(!seam.proved_disjoint(&k, domain, &seam, domain).unwrap());
        let tangent = cubic([3.0, -1.0, -1.0, 3.0]);
        assert!(!seam.proved_disjoint(&k, domain, &tangent, domain).unwrap());
        assert!(!seam
            .proved_disjoint(&k, domain, &apart, Extent1d::from_min_max(-1.0, 1.0))
            .unwrap());
    }

    /// A full circle or ellipse about `centre` in the plane z = `centre.z`.
    fn ellipse(k: &Kernel, centre: Point3, rx: f64, ry: f64) -> Curve {
        circle_along(k, centre, Vec3::X, Vec3::Y, rx, ry)
    }

    /// A full circle or ellipse about `centre`, radius `rx` along `x` (its seam, angle 0, at
    /// `centre + rx x`) and `ry` along `y` (angle 90 degrees).
    fn circle_along(k: &Kernel, centre: Point3, x: Vec3, y: Vec3, rx: f64, ry: f64) -> Curve {
        let domain = Extent1d::from_min_max(0.0, 360.0);
        let opts = EllipseOptions::default();
        Curve::from(Ellipse::new(k, centre, x, y, domain, rx, ry, &opts).unwrap())
    }

    /// The parameter of `curve` nearest `p`.
    fn at(k: &Kernel, curve: &Curve, p: Point3) -> f64 {
        let ivl = curve.natural_interval();
        curve
            .drop_point(k, &ivl, p, None, 1e-9, None, SolverOperation::Minimize)
            .unwrap()
            .parameter
    }

    /// The seat tube's end circle and the top tube's wall cut by its plane (WR-579): a
    /// circle of radius 16 and an ellipse of radii 71 and 16 whose centres are 1.6e-3
    /// apart along the long axis. Near their common top, `y = 16 - u^2 / 32` against
    /// `16 - 16 (u - 1.6e-3)^2 / (2 71^2)`: 4.1e-9 apart at `u = 0`, 1.2e-7 at `u = 2e-3`,
    /// 4.7e-6 at `u = 1.25e-2`.
    #[test]
    fn a_circle_and_an_ellipse_through_one_top_are_together_as_far_as_their_gap() {
        let k = Kernel::default();
        let circle = ellipse(&k, Point3::new(0.0, 0.0, 0.0), 16.0, 16.0);
        let other = ellipse(&k, Point3::new(1.6e-3, 0.0, 0.0), 71.0, 16.0);
        let on_circle = |u: f64| Point3::new(u, (256.0 - u * u).sqrt(), 0.0);
        let on_other = |u: f64| {
            let s = (u - 1.6e-3) / 71.0;
            Point3::new(u, 16.0 * (1.0 - s * s).sqrt(), 0.0)
        };
        let piece = |c: &Curve, p: Point3, q: Point3| {
            let (s, t) = (at(&k, c, p), at(&k, c, q));
            Extent1d::from_min_max(s.min(t), s.max(t))
        };
        let gap = |u: f64| (on_circle(u).y - on_other(u).y).abs();
        // from the corner to the crossing, the stretch of WR-579
        let (u0, u1) = (-8.6e-5, 2.94e-4);
        let (ic, io) = (
            piece(&circle, on_circle(u0), on_circle(u1)),
            piece(&other, on_other(u0), on_other(u1)),
        );
        let widest = gap(0.0).max(gap(u0)).max(gap(u1));
        assert!(widest < 5e-9, "{widest}");
        assert!(circle
            .proved_together(&k, &ic, &other, &io, 1e-8, &[])
            .unwrap());
        assert!(!circle
            .proved_together(&k, &ic, &other, &io, 1e-9, &[])
            .unwrap());
        // a longer stretch parts farther: together within 5e-6, not within 2e-6
        let (u0, u1) = (0.0, 1.25e-2);
        let (ic, io) = (
            piece(&circle, on_circle(u0), on_circle(u1)),
            piece(&other, on_other(u0), on_other(u1)),
        );
        assert!((gap(u1) - 4.7e-6).abs() < 1e-7, "{}", gap(u1));
        assert!(circle
            .proved_together(&k, &ic, &other, &io, 5e-6, &[])
            .unwrap());
        assert!(!circle
            .proved_together(&k, &ic, &other, &io, 2e-6, &[])
            .unwrap());
    }

    /// #39522 (review): a file may hold a single span of any degree, and the points of one cost the
    /// cube of it. A degree no evaluation takes is told before they are read, for a proof with an
    /// allowance of its own.
    #[test]
    fn a_span_of_a_degree_no_evaluation_takes_is_told_before_its_points_are_read() {
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let pieces = |degree: usize| {
            let points = (0..=degree)
                .map(|i| CPoint::new(i as f64 / degree as f64, 0.0, 0.0, NOW))
                .collect();
            let knots = [vec![0.0; degree + 1], vec![1.0; degree + 1]].concat();
            let nurb = Nurb::new(points, degree, knots).unwrap();
            let curve = Curve::from(BSplineCurve::from_nurb(nurb, 3, true));
            let form = form(&curve).unwrap();
            let found = control_pieces(&form, 0.0, 1.0, Some(&k)).unwrap();
            found.map(|p| p.len())
        };
        assert_eq!(pieces(5), Some(1));
        assert_eq!(pieces(MAX_DEGREE), None);
        assert_eq!(pieces(1024), None);
    }

    #[test]
    fn a_spline_with_a_gap_does_not_prove_an_unbroken_seam() {
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let line = Curve::from(Line::from_points(Point3::ZERO, Vec3::X, 3));
        let spline = |xs: &[f64], knots: &[f64]| {
            let points = xs.iter().map(|&x| CPoint::new(x, 0.0, 0.0, NOW)).collect();
            let nurb = Nurb::new(points, 1, knots.to_vec()).unwrap();
            Curve::from(BSplineCurve::from_nurb(nurb, 3, true))
        };
        let broken = spline(&[0.0, 0.1, 0.9, 1.0], &[0.0, 0.0, 0.5, 0.5, 1.0, 1.0]);
        let whole = Extent1d::from_min_max(0.0, 1.0);
        // The line midpoint is 0.4 from either component.
        assert!(matches!(
            line.proved_overlap(&k, &whole, &broken, &whole, 0.01)
                .unwrap(),
            Overlap::Unproved(_)
        ));
        assert!(!line
            .proved_near(&k, &whole, &broken, &whole, 0.01, &[])
            .unwrap());
        assert!(!broken
            .proved_together(&k, &whole, &line, &whole, 0.01, &[])
            .unwrap());

        // A subinterval away from the break and a continuous spline still certify.
        let first = Extent1d::from_min_max(0.0, 0.25);
        let first_line = Extent1d::from_min_max(0.0, 0.05);
        assert!(line
            .proved_together(&k, &first_line, &broken, &first, 1e-8, &[])
            .unwrap());
        let joined = spline(&[0.0, 0.5, 1.0], &[0.0, 0.0, 0.5, 1.0, 1.0]);
        assert!(line
            .proved_together(&k, &whole, &joined, &whole, 1e-8, &[])
            .unwrap());
        // A repeated knot is also continuous when its two endpoint controls agree.
        let touching = spline(&[0.0, 0.5, 0.5, 1.0], &[0.0, 0.0, 0.5, 0.5, 1.0, 1.0]);
        assert!(line
            .proved_together(&k, &whole, &touching, &whole, 1e-8, &[])
            .unwrap());
        let broken_form = form(&broken).unwrap();
        assert!(broken_form.tube(0.0, 0.5).unwrap().is_none());
        assert!(broken_form.tube(0.5, 1.0).unwrap().is_none());
        // The last two interior knots coincide, one representable step after the first.
        let t = 0.5_f64.next_up();
        let clustered = spline(&[0.0, 0.1, 0.1, 0.9, 1.0], &[0.0, 0.0, 0.5, t, t, 1.0, 1.0]);
        assert!(form(&clustered).unwrap().tube(0.0, 1.0).unwrap().is_none());
    }

    /// #27212: a piece's tube, its span found by bisection, is the one built on the span a
    /// scan of the knots finds ([`Span::of`]), to the last bit: a rational cubic with single,
    /// double and triple knots, for pieces inside each span and ending on its knots. A piece
    /// across a knot is not read off one span.
    #[test]
    fn a_tube_is_read_off_the_span_a_scan_finds() {
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::nurbs::math::CPoint;

        let mut knots = vec![0.0; 4];
        for i in 1..=30_u32 {
            let u = f64::from(i) + 0.03 * f64::from(i % 5);
            knots.extend(std::iter::repeat_n(u, 1 + i as usize % 3));
        }
        knots.extend([31.5; 4]);
        let points = (0..knots.len() - 4)
            .map(|i| {
                let i = i as f64;
                let w = 1.0 + 0.25 * (i % 4.0);
                CPoint::new(w * i, w * ((i * i) % 7.0), w * (0.1 * i), w)
            })
            .collect();
        let curve = Curve::from(BSplineCurve::from_nurb(
            Nurb::new(points, 3, knots.clone()).unwrap(),
            3,
            true,
        ));
        let CurveKind::BSpline(spline) = curve.kind() else {
            panic!("a B-spline");
        };
        let form = form(&curve).unwrap();
        let mut spans = 0;
        for w in knots.windows(2).filter(|w| w[0] < w[1]) {
            let at = |s: f64| w[0] + s * (w[1] - w[0]);
            for (a, b) in [
                (w[0], w[1]),
                (w[0], at(0.3)),
                (at(0.3), at(0.4)),
                (at(0.9), w[1]),
            ] {
                let span = Span::of(spline, 0.5 * (a + b)).unwrap();
                let want = span.hull_with(a, b, tube_from_hull).flatten().unwrap();
                let got = form.tube(a, b).unwrap().unwrap();
                assert_eq!(
                    (got.a, got.b, got.rho),
                    (want.a, want.b, want.rho),
                    "[{a}, {b}]"
                );
            }
            spans += 1;
        }
        assert_eq!(spans, 31);
        // over the knot at 1.03 the hull holds both spans' points: a wider tube than either's
        let across = form.tube(0.5, 1.5).unwrap().unwrap();
        for (a, b) in [(0.5, 1.03), (1.03, 1.5)] {
            assert!(across.rho > form.tube(a, b).unwrap().unwrap().rho);
        }
    }

    /// #27249: two parallel segments of length 10 one unit apart. Along the x axis they are
    /// proved apart by 0.5 and by 0.9 but not by 1.0 or 1.5, and disjoint (`proved_disjoint`, a
    /// gap of 0). Turned to run along (1, 1, 0), the boxes that prove a gap separate on one
    /// coordinate axis, where facing pieces are only 1 / sqrt 2 apart: proved apart by 0.5,
    /// not by 0.9 though they are 1 apart (the limit `faces_that_meet` takes for a touch). A
    /// gap that is not finite or is negative proves nothing.
    #[test]
    fn parallel_segments_are_proved_apart_by_less_than_their_axis_separation_only() {
        let k = Kernel::default();
        let pair = |along: Vec3, across: Vec3| {
            let start = Point3::new(3.0, -2.0, 1.0);
            (
                Curve::from(Line::from_points(start, start + along * 10.0, 3)),
                Curve::from(Line::from_points(
                    start + across,
                    start + across + along * 10.0,
                    3,
                )),
            )
        };
        let axis = pair(Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let diagonal = pair(
            Vec3::new(1.0, 1.0, 0.0).unitize().unwrap(),
            Vec3::new(-1.0, 1.0, 0.0).unitize().unwrap(),
        );
        for ((one, other), gaps) in [
            (
                &axis,
                [
                    (0.0, true),
                    (0.5, true),
                    (0.9, true),
                    (1.0, false),
                    (1.5, false),
                ],
            ),
            (
                &diagonal,
                [
                    (0.0, true),
                    (0.5, true),
                    (0.9, false),
                    (1.0, false),
                    (1.5, false),
                ],
            ),
        ] {
            let (i, j) = (one.natural_interval(), other.natural_interval());
            for (gap, proved) in gaps {
                assert_eq!(
                    one.proved_apart(&k, i, other, j, gap).unwrap(),
                    proved,
                    "gap {gap}"
                );
            }
            assert!(one.proved_disjoint(&k, i, other, j).unwrap());
            for gap in [-0.1, f64::NAN, f64::INFINITY] {
                assert!(
                    !one.proved_apart(&k, i, other, j, gap).unwrap(),
                    "gap {gap}"
                );
            }
        }
    }

    /// #27249: the long close sides of `faces_with_long_close_diagonal_sides_are_not_grouped`
    /// (solidcore-ops' prism tests): (0, 1) to (100, 101) and (0, 1.1) to (100, 101.1), 0.07
    /// apart along (1, 1) for 141. The proof runs out of pieces before it shows them apart even
    /// by 1e-6, so `faces_that_meet` intersects them instead.
    #[test]
    fn long_close_diagonal_segments_are_not_proved_apart() {
        let k = Kernel::default();
        let one = Curve::from(Line::from_points(
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(100.0, 101.0, 0.0),
            3,
        ));
        let other = Curve::from(Line::from_points(
            Point3::new(0.0, 1.1, 0.0),
            Point3::new(100.0, 101.1, 0.0),
            3,
        ));
        let (i, j) = (one.natural_interval(), other.natural_interval());
        assert!(!one.proved_apart(&k, i, &other, j, 1e-6).unwrap());
    }

    /// A chord of a circle strays from its arc by the sagitta, and the arc from the chord
    /// by as much: 1.25e-3 for a chord 0.2 long on a radius of 4.
    #[test]
    fn a_chord_and_its_arc_are_together_within_the_sagitta() {
        let k = Kernel::default();
        let circle = ellipse(&k, Point3::new(1.0, -2.0, 3.0), 4.0, 4.0);
        let half = det::asin(0.1_f64 / 4.0);
        // about the circle's top, away from its seam
        let p = Point3::new(1.0 - 0.1, -2.0 + 4.0 * det::cos(half), 3.0);
        let q = Point3::new(1.0 + 0.1, -2.0 + 4.0 * det::cos(half), 3.0);
        let line = Curve::from(Line::from_points(p, q, 3));
        let (s, t) = (at(&k, &circle, p), at(&k, &circle, q));
        let arc = Extent1d::from_min_max(s.min(t), s.max(t));
        let (s, t) = (at(&k, &line, p), at(&k, &line, q));
        let seg = Extent1d::from_min_max(s.min(t), s.max(t));
        let sagitta = 4.0 * (1.0 - det::cos(half));
        assert!((sagitta - 1.25e-3).abs() < 1e-6);
        for (a, ia, b, ib) in [(&line, &seg, &circle, &arc), (&circle, &arc, &line, &seg)] {
            assert!(a.proved_near(&k, ia, b, ib, sagitta * 1.001, &[]).unwrap());
            assert!(!a.proved_near(&k, ia, b, ib, sagitta * 0.999, &[]).unwrap());
        }
        // the whole circle is not within the chord's reach, nor of a kind refused
        let whole = circle.natural_interval();
        assert!(!circle
            .proved_near(&k, &whole, &line, &seg, 1.0, &[])
            .unwrap());
        assert!(!line
            .proved_near(&k, &seg, &circle, &arc, f64::NAN, &[])
            .unwrap());
        // within half the sagitta only where the chord is in a ball about an end of the arc:
        // balls that reach the chord's middle hold all of it, shorter ones leave the middle
        let half_way = 0.5 * sagitta;
        let balls = |r: f64| [(p, r), (q, r)];
        let within = |ends: &[(Vec3, f64)]| {
            line.proved_near(&k, &seg, &circle, &arc, half_way, ends)
                .unwrap()
        };
        assert!(!within(&[]));
        assert!(within(&balls(0.11)));
        assert!(!within(&balls(0.04)));
    }

    /// Two lines along x: one from 0 to 10, one from 5 to 15 (either way along), run together
    /// from 5 to 10, the second half of the first and the first half of the second; a copy
    /// of the first runs with it all along; one half a unit off runs with neither at a
    /// hundredth; one meeting it end to end only touches.
    #[test]
    fn lines_along_one_another_run_together_over_their_shared_part() {
        let k = Kernel::default();
        let line = |a: f64, b: f64, y: f64| {
            Curve::from(Line::from_points(
                Point3::new(a, y, 0.0),
                Point3::new(b, y, 0.0),
                3,
            ))
        };
        let a = line(0.0, 10.0, 0.0);
        let ia = a.natural_interval();
        for (b, same) in [(line(5.0, 15.0, 0.0), true), (line(15.0, 5.0, 0.0), false)] {
            let ib = b.natural_interval();
            let Overlap::Proved(run) = a.proved_overlap(&k, &ia, &b, &ib, 1e-2).unwrap() else {
                panic!("not proved");
            };
            assert_eq!(run.same_sense, same);
            let near = |x: [f64; 2], y: [f64; 2]| {
                (x[0] - y[0]).abs() <= 1e-12 && (x[1] - y[1]).abs() <= 1e-12
            };
            assert!(near(run.fractions[0], [0.5, 1.0]), "{run:?}");
            let theirs = if same { [0.0, 0.5] } else { [0.5, 1.0] };
            assert!(near(run.fractions[1], theirs), "{run:?}");
        }
        let copy = line(0.0, 10.0, 0.0);
        let Overlap::Proved(run) = a
            .proved_overlap(&k, &ia, &copy, &copy.natural_interval(), 1e-2)
            .unwrap()
        else {
            panic!("not proved");
        };
        assert_eq!(run.fractions, [[0.0, 1.0]; 2]);
        let off = line(0.0, 10.0, 0.5);
        assert_eq!(
            a.proved_overlap(&k, &ia, &off, &off.natural_interval(), 1e-2)
                .unwrap(),
            Overlap::Apart
        );
        let after = line(10.0, 20.0, 0.0);
        assert_eq!(
            a.proved_overlap(&k, &ia, &after, &after.natural_interval(), 1e-2)
                .unwrap(),
            Overlap::Apart
        );
        assert!(a.proved_overlap(&k, &ia, &copy, &ia, f64::NAN).is_err());
        assert!(a.proved_overlap(&k, &ia, &copy, &ia, 0.0).is_err());
    }

    /// Two circles of radius 4 about the origin in z = 0 (#18163): a closed curve has no ends,
    /// and its two ends, at its seam, are one point; the run is the whole of both, whether
    /// their seams fall together (angle 0 of both along x), apart (the other's along y) or
    /// the other runs the other way (its angle 90 along -y). A circle that touches it at one
    /// point, (0, 4, 0) away from both seams or (4, 0, 0) where both seams are, is apart.
    #[test]
    fn two_closed_curves_along_one_another_run_together_over_the_whole_of_each() {
        let k = Kernel::default();
        let o = Point3::new(0.0, 0.0, 0.0);
        let a = ellipse(&k, o, 4.0, 4.0);
        let ia = a.natural_interval();
        // 1e-3: the circles' tubes are proved in pieces of about sqrt(8 * 4 * 1e-3) = 0.18
        let radius = 1e-3;
        for (x, y, same) in [
            (Vec3::X, Vec3::Y, true),
            (Vec3::Y, -Vec3::X, true),
            (Vec3::X, -Vec3::Y, false),
        ] {
            let b = circle_along(&k, o, x, y, 4.0, 4.0);
            let ib = b.natural_interval();
            let Overlap::Proved(run) = a.proved_overlap(&k, &ia, &b, &ib, radius).unwrap() else {
                panic!("not proved: x {x:?}, y {y:?}");
            };
            assert_eq!(run.intervals, [ia, ib], "x {x:?}, y {y:?}");
            assert_eq!(run.fractions, [[0.0, 1.0]; 2], "x {x:?}, y {y:?}");
            assert_eq!(run.same_sense, same, "x {x:?}, y {y:?}");
        }
        for (centre, x) in [
            (Point3::new(0.0, 8.0, 0.0), Vec3::X),
            (Point3::new(8.0, 0.0, 0.0), -Vec3::X),
        ] {
            let b = circle_along(&k, centre, x, Vec3::Y, 4.0, 4.0);
            assert_eq!(
                a.proved_overlap(&k, &ia, &b, &b.natural_interval(), radius)
                    .unwrap(),
                Overlap::Apart,
                "{centre:?}"
            );
        }
    }

    /// Two circles of radius 50 along each other, whichever way each starts and runs, at a
    /// radius of 1e-6: the tubes would need pieces of about sqrt(8 * 50 * 1e-6) = 0.02 mm, over
    /// 15000 for the turn of 314 mm, and give up; the circle's certificate proves them. One moved
    /// by 1e-3, a thousand times the radius, is not along the first.
    #[test]
    fn two_circles_are_certified_along_one_another_at_a_radius_the_tubes_give_up_at() {
        let k = Kernel::default();
        let o = Point3::ZERO;
        let (a, radius) = (circle_along(&k, o, Vec3::X, Vec3::Y, 50.0, 50.0), 1e-6);
        let ia = a.natural_interval();
        for (x, y, same) in [
            (Vec3::X, Vec3::Y, true),
            (Vec3::Y, -Vec3::X, true),
            (Vec3::X, -Vec3::Y, false),
        ] {
            let b = circle_along(&k, o, x, y, 50.0, 50.0);
            let ib = b.natural_interval();
            let run = Run {
                intervals: [ia, ib],
                fractions: [[0.0, 1.0]; 2],
                same_sense: same,
            };
            assert_eq!(
                a.proved_overlap(&k, &ia, &b, &ib, radius).unwrap(),
                Overlap::Unproved(run),
                "x {x:?}, y {y:?}"
            );
            assert_eq!(
                a.certified_overlap(&k, &ia, &b, &ib, radius).unwrap(),
                Overlap::Proved(run),
                "x {x:?}, y {y:?}"
            );
        }
        let moved = circle_along(
            &k,
            Point3::new(0.0, 0.0, 1e-3),
            Vec3::X,
            Vec3::Y,
            50.0,
            50.0,
        );
        let im = moved.natural_interval();
        assert_eq!(
            a.certified_overlap(&k, &ia, &moved, &im, radius).unwrap(),
            Overlap::Apart
        );
    }

    /// A spline and its copy moved by 1e-7 are certified along each other at 1e-6. A spline with
    /// the same ends whose inner points are 0.01 off, so 0.0075 off at its middle (the inner
    /// weights there are 3/8 + 3/8), has its ends on the first and is not proved along it.
    #[test]
    fn copies_of_a_spline_are_certified_along_one_another() {
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let spline = |lift: f64, inner: f64| {
            let points = [(-200.0, 0.0), (-100.0, 120.0), (100.0, 120.0), (200.0, 0.0)];
            let points = points.into_iter().map(|(x, y)| {
                let z = if y > 0.0 { lift + inner } else { lift };
                CPoint::new(x, y, z, NOW)
            });
            let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
            let nurb = Nurb::new(points.collect(), 3, knots).unwrap();
            Curve::from(BSplineCurve::from_nurb(nurb, 3, true))
        };
        let a = spline(0.0, 0.0);
        let whole = a.natural_interval();
        let copy = a
            .certified_overlap(&k, &whole, &spline(1e-7, 0.0), &whole, 1e-6)
            .unwrap();
        assert!(
            matches!(copy, Overlap::Proved(run) if run.same_sense),
            "{copy:?}"
        );
        let bowed = a
            .certified_overlap(&k, &whole, &spline(0.0, 0.01), &whole, 1e-6)
            .unwrap();
        assert!(matches!(bowed, Overlap::Unproved(_)), "{bowed:?}");
    }

    /// The splines' bound is asked of so many control points at most. Two copies of a cubic drawn
    /// along half a circle of radius 500 (1571 mm), at 1e-6: with half of [`SPLINE_POINTS`] each
    /// they are proved; with one more each only the tubes are left, whose pieces of about
    /// sqrt(8 * 500 * 1e-6) = 0.06 mm would be over 20000, and they give up.
    #[test]
    fn splines_of_too_many_points_are_left_to_the_tubes() {
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let half = SPLINE_POINTS / 2;
        for (count, proved) in [(half, true), (half + 1, false)] {
            let number = |i: usize| f64::from(u32::try_from(i).unwrap());
            let points = (0..count).map(|i| {
                let turn = std::f64::consts::PI * number(i) / number(count - 1);
                CPoint::new(500.0 * det::cos(turn), 500.0 * det::sin(turn), 0.0, NOW)
            });
            let last = number(count - 3);
            let mut knots = vec![0.0; 4];
            knots.extend((1..count - 3).map(number));
            knots.extend([last; 4]);
            let nurb = Nurb::new(points.collect(), 3, knots).unwrap();
            let curve = || Curve::from(BSplineCurve::from_nurb(nurb.clone(), 3, true));
            let (a, b) = (curve(), curve());
            let whole = a.natural_interval();
            let run = a.certified_overlap(&k, &whole, &b, &whole, 1e-6).unwrap();
            assert_eq!(
                matches!(run, Overlap::Proved(_)),
                proved,
                "{count}: {run:?}"
            );
            assert_eq!(
                matches!(run, Overlap::Unproved(_)),
                !proved,
                "{count}: {run:?}"
            );
        }
    }

    /// A stop that comes while two long splines are bounded whole ends the overlap with the stop,
    /// and is not read as a run that isn't proved. Each spline has 1000 points of degree 3, so
    /// 997 Bezier pieces, and the bound asks at least once for each of the two's.
    #[test]
    fn a_stop_during_the_splines_bound_ends_the_overlap() {
        use crate::kernel::CancelToken;
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::nurbs::knots::clamped_uniform;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::SolidError;
        let count = 1000_u32;
        let points = (0..count).map(|i| {
            let x = f64::from(i);
            CPoint::new(x, 0.001 * x * x, 0.0, NOW)
        });
        let knots = clamped_uniform(1000, 3).unwrap();
        let nurb = Nurb::new(points.collect(), 3, knots).unwrap();
        let curve = || Curve::from(BSplineCurve::from_nurb(nurb.clone(), 3, true));
        let (a, b) = (curve(), curve());
        let whole = a.natural_interval();
        let with = |n: u64| {
            let mut k = Kernel::default();
            let token = CancelToken::after_polls(n);
            k.set_cancel_token(token.clone());
            (k, token)
        };
        // the polls of finding the run, which come before the bound's
        let (k, token) = with(u64::MAX);
        let found = a.run_with(&k, &whole, &b, &whole, 1e-6).unwrap();
        assert!(found.is_some());
        let before = token.polls().unwrap();
        let (k, token) = with(u64::MAX);
        let run = a.certified_overlap(&k, &whole, &b, &whole, 1e-6);
        assert!(matches!(run, Ok(Overlap::Proved(_))), "{run:?}");
        let polls = token.polls().unwrap();
        assert!(polls >= before + 2 * 997, "{before}, {polls}");
        for n in [before + 1, before + 997, polls - 1, polls] {
            let (k, _) = with(n);
            let run = a.certified_overlap(&k, &whole, &b, &whole, 1e-6);
            assert!(
                run.as_ref().is_err_and(SolidError::is_cancelled),
                "{n}: {run:?}"
            );
        }
    }

    /// An arc and its chord share their ends but part by the sagitta between them: at a
    /// radius below it the run's ends are found and the run is not proved; above it, proved.
    #[test]
    fn a_chord_and_its_arc_run_together_only_within_the_sagitta() {
        let k = Kernel::default();
        let circle = ellipse(&k, Point3::new(0.0, 0.0, 0.0), 4.0, 4.0);
        let half = det::asin(0.1_f64 / 4.0);
        let p = Point3::new(-0.1, 4.0 * det::cos(half), 0.0);
        let q = Point3::new(0.1, 4.0 * det::cos(half), 0.0);
        let chord = Curve::from(Line::from_points(p, q, 3));
        let (s, t) = (at(&k, &circle, p), at(&k, &circle, q));
        let arc = Extent1d::from_min_max(s.min(t), s.max(t));
        let sagitta = 4.0 * (1.0 - det::cos(half));
        let seg = chord.natural_interval();
        assert!(matches!(
            chord
                .proved_overlap(&k, &seg, &circle, &arc, 0.5 * sagitta)
                .unwrap(),
            Overlap::Unproved(_)
        ));
        assert!(matches!(
            chord
                .proved_overlap(&k, &seg, &circle, &arc, 1.01 * sagitta)
                .unwrap(),
            Overlap::Proved(_)
        ));
    }

    /// A line across a circle of radius 2 at the origin: the crossing's reach along the
    /// circle is the tolerance over the sine of the angle, enclosed. At 30 degrees it is
    /// within a hair of `1e-5 / sin 30`; at 0.16 degrees (sine 0.0028), where the first
    /// order gives 3.6e-3, the circle turns by more than that angle within the reach and
    /// nothing is proved; a line along the tangent proves nothing either.
    #[test]
    fn a_crossing_s_reach_is_enclosed_and_a_grazing_one_has_none() {
        let k = Kernel::default();
        let circle = ellipse(&k, Point3::new(0.0, 0.0, 0.0), 2.0, 2.0);
        // the circle's top, away from its seam: tangent along x
        let p = Point3::new(0.0, 2.0, 0.0);
        let s = at(&k, &circle, p);
        let reach = |degrees: f64| {
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            let d = Vec3::new(cos, sin, 0.0);
            let line = Curve::from(Line::from_points(p - d, p + d, 3));
            let t = at(&k, &line, p);
            line.crossing_reach(&k, t, &circle, s, p, 1e-5).unwrap()
        };
        let steep = reach(30.0).unwrap();
        assert!((2e-5..2.001e-5).contains(&steep), "{steep}");
        let stray = circle
            .stray_from_line(&k, s, Vec3::new(1.0, 0.0, 0.0), p, steep)
            .unwrap()
            .unwrap();
        assert!(stray < 1e-9, "{stray}");
        assert_eq!(reach(0.16), None);
        assert_eq!(reach(0.0), None);
    }

    /// A line that cuts a shallow cap of depth `d` off a circle of radius 0.08 crosses it twice,
    /// `2 h` apart, `h = sqrt(2 r d - d^2)` (tangency-labs/solidcraft#32231). Going from a
    /// crossing towards the other, the circle is `sqrt(r^2 - (h - x)^2) - (r - d)` off the line
    /// at `x`: with the tolerance for that distance, `x` is how far the crossing is truly known, so
    /// the reach is at least that; and it is short of `h` by more than the tolerance, so that the
    /// regions of the two crossings, `2 h` apart, are proved apart, either curve the edge. A cap no
    /// deeper than the tolerance leaves the line within it from one crossing to the other: no
    /// reach. Nor is there one where the crossing is at the circle's seam, past which the
    /// chords do not look.
    #[test]
    fn a_line_cutting_a_shallow_cap_off_a_circle_has_a_reach_short_of_the_other_crossing() {
        let k = Kernel::default();
        let (r, tol) = (0.08_f64, 1e-5_f64);
        // `turn`: from the circle's seam to the cap's middle
        let reach = |d: f64, turn: f64| {
            let h = (2.0 * r * d - d * d).sqrt();
            let (sin, cos) = det::sin_cos(turn);
            let (out, along) = (Vec3::new(cos, sin, 0.0), Vec3::new(-sin, cos, 0.0));
            let circle = ellipse(&k, Point3::new(0.0, 0.0, 0.0), r, r);
            let foot = out * (r - d);
            let line = Curve::from(Line::from_points(
                foot - along * 0.17,
                foot + along * 0.17,
                3,
            ));
            [h, -h].map(|x| {
                let p = foot + along * x;
                let (t, s) = (at(&k, &circle, p), at(&k, &line, p));
                [
                    circle
                        .crossing_reach_by_chords(&k, t, &line, s, p, tol)
                        .unwrap(),
                    line.crossing_reach_by_chords(&k, s, &circle, t, p, tol)
                        .unwrap(),
                ]
            })
        };
        for d in [1.8e-5, 2e-5, 2.2e-5, 3e-5, 5e-5, 1e-4, 5e-4] {
            let h = (2.0 * r * d - d * d).sqrt();
            let known = h - (r * r - (r - d + tol) * (r - d + tol)).sqrt();
            for turn in [2.0, 2.7, 4.0] {
                for found in reach(d, turn).into_iter().flatten() {
                    let found = found.unwrap_or_else(|| panic!("cap {d}, turn {turn}: none"));
                    assert!(
                        (known..h - tol).contains(&found),
                        "cap {d}, turn {turn}: {found} not in {known} to {h}"
                    );
                }
            }
        }
        for d in [2e-6, 0.99e-5] {
            assert_eq!(reach(d, 2.0), [[None; 2]; 2], "cap {d}");
        }
        // the crossing at the seam
        let d = 2e-5;
        let turn = det::atan2((2.0 * r * d - d * d).sqrt(), r - d);
        assert_eq!(reach(d, turn)[1], [None; 2]);
    }

    /// A circle biting past a line by more than `2 * tol` (where the symmetric `4^n`
    /// tangent-cone window still has a dead zone up to ~`2.67 * tol`) gets a certified reach
    /// strictly less than half the chord in both directions, while a bite at or below
    /// `2 * tol` (`xsect_tol`) returns `None` on the full circle so grazing contacts stay
    /// merged. When the circle's domain is restricted to the inside-face side of the crossing
    /// (`crossing_reach_within`), even `bite = 2 * tol` certifies its tight one-sided reach.
    #[test]
    fn a_shallow_arc_biting_past_tolerance_has_a_certified_crossing_reach() {
        let k = Kernel::default();
        let tol = 1e-5;
        let r = 0.05;
        for (bite, expect_some) in [
            (0.5e-5, false),
            (1.5e-5, false),
            (2.0e-5, false),
            (2.05e-5, true),
            (2.2e-5, true),
            (2.5e-5, true),
        ] {
            let cx = 0.03 + r - bite;
            let circle = ellipse(&k, Point3::new(cx, 0.2, 0.03), r, r);
            let line = Curve::from(Line::from_points(
                Point3::new(0.03, 0.03, 0.03),
                Point3::new(0.03, 0.37, 0.03),
                3,
            ));
            let dy = (r * r - (r - bite) * (r - bite)).sqrt();
            let p = Point3::new(0.03, 0.2 + dy, 0.03);
            let t = at(&k, &circle, p);
            let s = at(&k, &line, p);
            let reach_cl = circle.crossing_reach(&k, t, &line, s, p, tol).unwrap();
            let reach_lc = line.crossing_reach(&k, s, &circle, t, p, tol).unwrap();
            if expect_some {
                let r_cl = reach_cl.unwrap_or_else(|| panic!("bite={bite:e}: circle->line None"));
                let r_lc = reach_lc.unwrap_or_else(|| panic!("bite={bite:e}: line->circle None"));
                assert!(r_cl < dy, "bite={bite:e}: r_cl={r_cl:e} >= dy={dy:e}");
                assert!(r_lc < dy, "bite={bite:e}: r_lc={r_lc:e} >= dy={dy:e}");
            } else {
                assert_eq!(reach_cl, None, "bite={bite:e}: circle->line must be None");
                assert_eq!(reach_lc, None, "bite={bite:e}: line->circle must be None");
            }
            if (bite - 2.0e-5).abs() < 1e-12 {
                // Restricted to the inside-face side `[0, t]`: proves tight reach `< dy`.
                let dom = circle.natural_interval();
                let inside = Extent1d::from_min_max(dom.min(), t);
                let r_in = circle
                    .crossing_reach_within(&k, t, &line, s, p, tol, Some(inside))
                    .unwrap()
                    .expect("inside-face domain should certify reach at bite=2e-5");
                assert!(r_in < dy, "r_in={r_in:e} >= dy={dy:e}");
            }
        }
    }

    /// A unit circle strays from its tangent line at its top by `1 - cos a` at the angle
    /// `a` from it: over a reach of 1e-3 the stray enclosed is at least the 5e-7 of the
    /// circle's points there (the point at 5e-4 rad is 1.25e-7 off, which a stray of zero
    /// left outside a region of radius 1e-8) and within a few times it; a line does not
    /// stray at all, to its rounding; a reach of zero or NaN encloses nothing.
    #[test]
    fn a_curved_edge_s_stray_from_its_tangent_is_enclosed() {
        let k = Kernel::default();
        let circle = ellipse(&k, Point3::new(0.0, 0.0, 0.0), 1.0, 1.0);
        let top = Point3::new(0.0, 1.0, 0.0);
        let s = at(&k, &circle, top);
        let reach = 1e-3;
        let stray = circle
            .stray_from_line(&k, s, Vec3::new(1.0, 0.0, 0.0), top, reach)
            .unwrap()
            .unwrap();
        for a in [5e-4_f64, -5e-4, 0.999e-3, -0.999e-3] {
            let off = 1.0 - det::cos(a);
            assert!(stray >= off, "stray {stray:e} below {off:e} at {a}");
        }
        assert!(stray < 4.0 * (1.0 - det::cos(1e-3_f64)), "{stray:e}");
        let line = Curve::from(Line::from_points(top - Vec3::X, top + Vec3::X, 3));
        let t = at(&k, &line, top);
        let flat = line
            .stray_from_line(&k, t, Vec3::new(1.0, 0.0, 0.0), top, reach)
            .unwrap()
            .unwrap();
        assert!(flat < 1e-13, "{flat:e}");
        for bad in [0.0, f64::NAN] {
            assert_eq!(
                circle
                    .stray_from_line(&k, s, Vec3::new(1.0, 0.0, 0.0), top, bad)
                    .unwrap(),
                None
            );
        }
    }

    fn optional_linear_spline() -> Curve {
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::nurbs::math::{CPoint, NOW};
        let points = [0.0, 5.0, 10.0]
            .into_iter()
            .map(|x| CPoint::new(x, 0.0, 0.0, NOW))
            .collect();
        let nurb = Nurb::new(points, 2, vec![7.0, 7.0, 7.0, 19.0, 19.0, 19.0]).unwrap();
        Curve::from(BSplineCurve::from_nurb(nurb, 3, true))
    }

    fn assert_optional_pair(
        k: &Kernel,
        a: &Curve,
        ia: &Extent1d,
        b: &Curve,
        ib: &Extent1d,
        radius: f64,
        expected: bool,
    ) {
        use crate::geom::context::ProofWork;
        assert_eq!(
            a.proved_together(k, ia, b, ib, radius, &[]).unwrap(),
            expected,
            "plain geometric control"
        );
        let work = ProofWork::new(crate::prism::sheet::READ_WORK);
        assert_eq!(
            a.proved_together_with_work(k, ia, (b, ib), radius, &[], &work)
                .unwrap(),
            expected,
            "optional finite proof owner: {work:?}"
        );
        assert!(
            !work.is_disabled(),
            "a negative geometry verdict must not be quota exhaustion"
        );
    }

    #[test]
    fn optional_finite_proof_covers_full_reversed_and_reparameterized_domains() {
        let k = Kernel::default();
        let a = Curve::from(Line::from_points(
            Point3::ZERO,
            Point3::new(10.0, 0.0, 0.0),
            3,
        ));
        let whole = a.natural_interval();
        let forward = Curve::from(Line::from_points(
            Point3::ZERO,
            Point3::new(10.0, 0.0, 0.0),
            3,
        ));
        let reversed = Curve::from(Line::from_points(
            Point3::new(10.0, 0.0, 0.0),
            Point3::ZERO,
            3,
        ));
        let spline = optional_linear_spline();
        assert_ne!(
            whole,
            spline.natural_interval(),
            "the reparameterized control must use a different numeric domain"
        );
        for b in [&forward, &reversed, &spline] {
            assert_optional_pair(&k, &a, &whole, b, &b.natural_interval(), 1e-4, true);
            assert_optional_pair(&k, b, &b.natural_interval(), &a, &whole, 1e-4, true);
        }
    }

    #[test]
    fn optional_finite_proof_rejects_strict_subspans_and_disjoint_domains() {
        let k = Kernel::default();
        let a = Curve::from(Line::from_points(
            Point3::ZERO,
            Point3::new(10.0, 0.0, 0.0),
            3,
        ));
        let b = Curve::from(Line::from_points(
            Point3::ZERO,
            Point3::new(10.0, 0.0, 0.0),
            3,
        ));
        let whole = a.natural_interval();
        let half = Extent1d::from_min_max(whole.min(), whole.evaluate(0.5));
        // The missing half is five units long; a 1e-4 radius cannot cover it.
        assert_optional_pair(&k, &a, &whole, &b, &half, 1e-4, false);
        assert_optional_pair(&k, &b, &half, &a, &whole, 1e-4, false);
        let offset = Curve::from(Line::from_points(
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(10.0, 1.0, 0.0),
            3,
        ));
        assert_optional_pair(
            &k,
            &a,
            &whole,
            &offset,
            &offset.natural_interval(),
            1e-4,
            false,
        );
    }

    #[test]
    fn optional_finite_proof_handles_closed_curves_without_matching_seams() {
        let k = Kernel::default();
        let a = circle_along(&k, Point3::ZERO, Vec3::X, Vec3::Y, 4.0, 4.0);
        for (x, y) in [(Vec3::Y, -Vec3::X), (Vec3::X, -Vec3::Y)] {
            let b = circle_along(&k, Point3::ZERO, x, y, 4.0, 4.0);
            // Both finite point sets are the same radius-four circle, despite seam/direction.
            assert_optional_pair(
                &k,
                &a,
                &a.natural_interval(),
                &b,
                &b.natural_interval(),
                1e-3,
                true,
            );
        }
    }

    #[test]
    fn optional_finite_proof_exhaustion_is_shared_and_does_not_change_the_plain_query() {
        use crate::geom::context::ProofWork;
        let k = Kernel::default();
        let a = Curve::from(Line::from_points(
            Point3::ZERO,
            Point3::new(10.0, 0.0, 0.0),
            3,
        ));
        let b = Curve::from(Line::from_points(
            Point3::new(10.0, 0.0, 0.0),
            Point3::ZERO,
            3,
        ));
        let ia = a.natural_interval();
        let ib = b.natural_interval();
        let work = ProofWork::new(crate::prism::sheet::READ_WORK);
        let shared = work.clone();
        assert!(work.same_operation(&shared));
        assert!(a
            .proved_together_with_work(&k, &ia, (&b, &ib), 1e-4, &[], &shared)
            .unwrap());
        // Exceed the whole operation allowance, without assuming the query's exact charge.
        assert!(!work.charge(Some(crate::prism::sheet::READ_WORK as u64 + 1)));
        assert!(shared.is_disabled());
        assert!(!b
            .proved_together_with_work(&k, &ib, (&a, &ia), 1e-4, &[], &shared)
            .unwrap());
        assert!(!a
            .proved_together_with_work(&k, &ia, (&b, &ib), 1e-4, &[], &work)
            .unwrap());
        assert!(a.proved_together(&k, &ia, &b, &ib, 1e-4, &[]).unwrap());
        let fresh = ProofWork::new(crate::prism::sheet::READ_WORK);
        assert!(!fresh.same_operation(&work));
        assert!(b
            .proved_together_with_work(&k, &ib, (&a, &ia), 1e-4, &[], &fresh)
            .unwrap());
    }

    #[test]
    fn optional_finite_proof_budget_sweep_preserves_a_nonanalytic_spline() {
        use crate::geom::context::ProofWork;
        let k = Kernel::default();
        let a = Curve::from(Line::from_points(
            Point3::ZERO,
            Point3::new(10.0, 0.0, 0.0),
            3,
        ));
        let b = optional_linear_spline();
        let ia = a.natural_interval();
        let ib = b.natural_interval();
        let allowance = crate::prism::sheet::READ_WORK;
        let mut trace = Vec::new();
        // These are varied headrooms, not expected implementation charges or stage names.
        for headroom in [0, 64, 512, 4096, 32768, 262144, allowance] {
            let work = ProofWork::new(allowance);
            let _ = work.charge(Some((allowance - headroom) as u64));
            let proved = a
                .proved_together_with_work(&k, &ia, (&b, &ib), 1e-4, &[], &work)
                .unwrap();
            assert_eq!(
                proved,
                !work.is_disabled(),
                "a matching spline either proves or runs out of optional work"
            );
            if headroom == 0 {
                assert!(!proved);
            }
            if headroom == allowance {
                assert!(proved);
            }
            assert!(a.proved_together(&k, &ia, &b, &ib, 1e-4, &[]).unwrap());
            trace.push((headroom, proved, work.is_disabled()));
        }
        // A native/wasm run may compare this deterministic trace; no platform sizes enter it.
        eprintln!("optional-finite-proof-headroom-trace: {trace:?}");
    }

    #[test]
    fn optional_finite_proof_does_not_draw_geometry_keys() {
        use crate::geom::context::ProofWork;
        fn next_key(k: &mut Kernel) -> crate::geom::attribute::ObjectKey {
            let mut marker = Curve::from(Line::from_points(Point3::ZERO, Vec3::X, 3));
            k.context
                .geometry_key(marker.notify_identity_slot())
                .unwrap()
        }
        let mut control = Kernel::default();
        let mut queried = Kernel::default();
        assert_eq!(next_key(&mut control), next_key(&mut queried));
        let a = Curve::from(Line::from_points(
            Point3::ZERO,
            Point3::new(10.0, 0.0, 0.0),
            3,
        ));
        let b = optional_linear_spline();
        let ia = a.natural_interval();
        let ib = b.natural_interval();
        assert!(a.notify_key().is_none());
        assert!(b.notify_key().is_none());
        let work = ProofWork::new(crate::prism::sheet::READ_WORK);
        assert!(a
            .proved_together_with_work(&queried, &ia, (&b, &ib), 1e-4, &[], &work)
            .unwrap());
        assert!(!work.charge(Some(crate::prism::sheet::READ_WORK as u64 + 1)));
        assert!(!a
            .proved_together_with_work(&queried, &ia, (&b, &ib), 1e-4, &[], &work)
            .unwrap());
        assert!(a.notify_key().is_none());
        assert!(b.notify_key().is_none());
        assert_eq!(
            next_key(&mut control),
            next_key(&mut queried),
            "optional success/exhaustion must not advance the model's geometry-key sequence"
        );
    }

    fn optional_point_kernel_with_headroom(headroom: usize) -> (Kernel, ProofWork) {
        let original = Kernel::default();
        assert!(original.cancel.is_none());
        let allowance = crate::prism::sheet::READ_WORK;
        let work = ProofWork::new(allowance);
        let query = original.optional_proof_view(&work).unwrap();
        // Owner64 + this uncancelled query view4096 are paid before headroom.
        let setup = 64 + 4096;
        let debit = allowance.checked_sub(setup + headroom).unwrap();
        assert!(work.charge(Some(u64::try_from(debit).unwrap())));
        (query, work)
    }

    #[test]
    fn optional_native_point_on_a_clamped_circle_keeps_the_point_and_general_routes_separate() {
        use crate::error::SolidError;
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::nurbs::knots::Side;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::nurbs_crv::crv_eval;

        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
        // Four rational quadratic quarter circles. At the first span's midpoint,
        // Bernstein weights1/4,1/2,1/4 give (2sqrt(2), +/-2sqrt(2), 0).
        // Six256-byte classes separate the proved native Point credit1354 from
        // the unchanged generic-family2250 and the unclamped derivative fallback.
        let headroom = 6 * 256;
        for y_sign in [1.0, -1.0] {
            let w = 0.5_f64.sqrt();
            let xy = [
                (4.0, 0.0),
                (4.0, 4.0),
                (0.0, 4.0),
                (-4.0, 4.0),
                (-4.0, 0.0),
                (-4.0, -4.0),
                (0.0, -4.0),
                (4.0, -4.0),
                (4.0, 0.0),
            ];
            let pw = xy
                .into_iter()
                .enumerate()
                .map(|(i, (x, y))| {
                    let weight = if i % 2 == 0 { 1.0 } else { w };
                    CPoint::new(x * weight, y_sign * y * weight, 0.0, weight)
                })
                .collect();
            // Borrowed=true preserves the authored clamping, without knot fixup.
            let curve = Curve::from(BSplineCurve::from_nurb(
                Nurb::new(pw, 2, knots.clone()).unwrap(),
                3,
                true,
            ));
            let CurveKind::BSpline(native) = curve.kind() else {
                panic!("raw circle fixture kind")
            };
            assert_eq!(native.nurb_ref().unwrap().knots(), knots.as_slice());
            assert_eq!(native.natural_interval(), Extent1d::from_min_max(0.0, 4.0));
            let expected = Point3::new(2.0 * 2.0_f64.sqrt(), y_sign * 2.0 * 2.0_f64.sqrt(), 0.0);
            let ordinary = Kernel::default();
            let plain = curve.evaluate_point(&ordinary, 0.5).unwrap();
            assert!((plain - expected).length() < 1e-12);
            assert_eq!(
                crv_eval(native.nurb_ref().unwrap(), 0.5, Side::Left).unwrap(),
                plain
            );
            for (t, point) in [
                (0.0, Point3::new(4.0, 0.0, 0.0)),
                (0.5, plain),
                (1.0, Point3::new(0.0, y_sign * 4.0, 0.0)),
                (4.0, Point3::new(4.0, 0.0, 0.0)),
            ] {
                assert_eq!(curve.evaluate_point(&ordinary, t).unwrap(), point);
                let (query, work) = optional_point_kernel_with_headroom(headroom);
                assert_eq!(
                    curve.evaluate_point(&query, t).unwrap(),
                    point,
                    "{t}: {work:?}"
                );
                assert!(!work.is_disabled(), "{t}: {work:?}");
            }
            // Generic Evaluate(0) retains its distinct conservative family guard.
            let (query, work) = optional_point_kernel_with_headroom(headroom);
            assert!(matches!(
                curve.evaluate(&query, 0.5, 0, true, false),
                Err(SolidError::OutOfFuel { .. })
            ));
            assert!(work.is_disabled());
            let (query, work) =
                optional_point_kernel_with_headroom(crate::prism::sheet::READ_WORK - 64 - 4096);
            assert_eq!(
                curve.evaluate(&query, 0.5, 0, true, false).unwrap(),
                vec![plain]
            );
            assert!(!work.is_disabled());
            assert_eq!(native.nurb_ref().unwrap().knots(), knots.as_slice());
        }
    }

    #[test]
    fn optional_native_point_keeps_the_unclamped_inner_end_derivative_guard() {
        use crate::error::SolidError;
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::nurbs::knots::Side;
        use crate::nurbs::math::{CPoint, NOW, NOZ};
        use crate::nurbs::nurbs_crv::{crv_derivs_into, crv_eval};

        // The unchanged existing p1 unclamped-end fixture and its hand-derived
        // 3/4,1/4 basis weights: borrowed=true must not repair these knots.
        let knots = vec![0.0, 0.1, 0.2, 0.5, 0.8, 0.9, 1.0];
        let controls = [(0.1, 0.2), (0.5, 0.9), (0.9, 0.3), (0.6, 0.1)];
        for (weights, expected) in [
            (
                None,
                [Vec3::new(0.2, 0.375, 0.0), Vec3::new(0.675, 0.15, 0.0)],
            ),
            (
                Some([2.0, 1.0, 3.0, 1.0]),
                [Vec3::new(11.0 / 70.0, 0.3, 0.0), Vec3::new(0.75, 0.2, 0.0)],
            ),
        ] {
            let pw = controls
                .iter()
                .enumerate()
                .map(|(i, &(x, y))| match weights {
                    Some(w) => CPoint::new(x * w[i], y * w[i], NOZ, w[i]),
                    None => CPoint::new(x, y, NOZ, NOW),
                })
                .collect();
            let curve = Curve::from(BSplineCurve::from_nurb(
                Nurb::new(pw, 2, knots.clone()).unwrap(),
                2,
                true,
            ));
            let CurveKind::BSpline(native) = curve.kind() else {
                panic!("unclamped fixture kind")
            };
            assert_eq!(native.nurb_ref().unwrap().knots(), knots.as_slice());
            assert_eq!(native.natural_interval(), Extent1d::from_min_max(0.0, 1.0));
            let ordinary = Kernel::default();
            for (t, expected) in [0.2, 0.8].into_iter().zip(expected) {
                assert!(0.0 < t && t < 1.0);
                let raw = native.nurb_ref().unwrap();
                assert!(
                    raw.knots().get(2) == Some(&t) || raw.knots().iter().rev().nth(2) == Some(&t)
                );
                // Actual legacy Point rejects this valid inner end. The successful
                // model Point therefore needs the real derivative fallback.
                assert!(crv_eval(raw, t, Side::Left).is_err());
                let plain = curve.evaluate_point(&ordinary, t).unwrap();
                assert!((plain - expected).length() < 1e-12, "{t}: {plain:?}");
                let mut from_derivative = [Vec3::ZERO];
                crv_derivs_into(raw, t, Side::Left, &mut from_derivative).unwrap();
                assert_eq!(from_derivative[0], plain);
                let (query, work) = optional_point_kernel_with_headroom(6 * 256);
                // This must stop at the charged heavy branch before its matrix work.
                assert!(matches!(
                    curve.evaluate_point(&query, t),
                    Err(SolidError::OutOfFuel { .. })
                ));
                assert!(work.is_disabled());
                let (query, work) =
                    optional_point_kernel_with_headroom(crate::prism::sheet::READ_WORK - 64 - 4096);
                assert_eq!(curve.evaluate_point(&query, t).unwrap(), plain);
                assert!(!work.is_disabled());
            }
            assert_eq!(native.nurb_ref().unwrap().knots(), knots.as_slice());
        }
    }

    #[test]
    fn optional_circle_certificate_checks_the_native_base_instead_of_the_ellipse_label() {
        use crate::nurbs::circle_deviation::{hausdorff_about_circle_with_work, RefCircle};

        let k = Kernel::default();
        let domain = Extent1d::from_min_max(0.0, 360.0);
        let mut stale = Ellipse::new(
            &k,
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            domain,
            4.0,
            4.0,
            &EllipseOptions::default(),
        )
        .unwrap();
        let actual = Ellipse::new(
            &k,
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            domain,
            5.0,
            5.0,
            &EllipseOptions::default(),
        )
        .unwrap();
        // Keep the radius-four analytic reference and Polar table, but install
        // the actual radius-five native curve through the existing base seam.
        *stale.base_mut() = actual.base().clone_exact();
        assert_eq!(stale.radius_x, 4.0);
        let a = ellipse(&k, Point3::ZERO, 4.0, 4.0);
        let CurveKind::Ellipse(reference) = a.kind() else {
            panic!("ellipse fixture")
        };
        let whole = a.natural_interval();
        let quarter = Extent1d::from_min_max(whole.min(), whole.evaluate(0.25));
        assert_eq!(
            reference.base().evaluate_point(quarter.min()).unwrap(),
            Point3::new(4.0, 0.0, 0.0)
        );
        assert_eq!(
            stale.base().evaluate_point(quarter.min()).unwrap(),
            Point3::new(5.0, 0.0, 0.0)
        );
        let circle = RefCircle {
            center: Point3::ZERO,
            x_axis: Vec3::X,
            y_axis: Vec3::Y,
            radius: 4.0,
        };
        let work = ProofWork::new(crate::prism::sheet::READ_WORK);
        let bound = hausdorff_about_circle_with_work(
            reference.base().nurb_ref().unwrap(),
            [quarter.min(), quarter.max()],
            stale.base().nurb_ref().unwrap(),
            [quarter.min(), quarter.max()],
            &circle,
            &work,
        )
        .unwrap()
        .unwrap();
        // The concentric arcs are one unit apart, regardless of the stale label.
        assert!(bound >= 1.0);
        assert!(!work.is_disabled());
        let b = Curve::from(stale);
        // These arcs are separated by the independently checked native geometry.
        // A bounded proof may decline on work exhaustion; false does not certify
        // separation, but these point sets must not be certified at this radius.
        assert!(!a
            .proved_together(&k, &quarter, &b, &quarter, 1e-3, &[])
            .unwrap());
        let pair_work = ProofWork::new(crate::prism::sheet::READ_WORK);
        assert!(
            !a.proved_together_with_work(&k, &quarter, (&b, &quarter), 1e-3, &[], &pair_work)
                .unwrap(),
            "a stale ellipse label must not certify its changed native base: {pair_work:?}"
        );
    }

    #[test]
    fn optional_circle_certificate_keeps_strict_subspans_and_disjoint_arcs_apart() {
        use crate::nurbs::circle_deviation::{hausdorff_about_circle_with_work, RefCircle};

        let k = Kernel::default();
        let a = ellipse(&k, Point3::ZERO, 4.0, 4.0);
        let CurveKind::Ellipse(native) = a.kind() else {
            panic!("ellipse fixture")
        };
        let whole = a.natural_interval();
        let quarter = Extent1d::from_min_max(whole.min(), whole.evaluate(0.25));
        let half_quarter = Extent1d::from_min_max(whole.min(), whole.evaluate(0.125));
        let opposite = Extent1d::from_min_max(whole.evaluate(0.5), whole.evaluate(0.75));
        let circle = RefCircle {
            center: Point3::ZERO,
            x_axis: Vec3::X,
            y_axis: Vec3::Y,
            radius: 4.0,
        };
        let nurb = native.base().nurb_ref().unwrap();
        let work = ProofWork::new(crate::prism::sheet::READ_WORK);
        let bound = hausdorff_about_circle_with_work(
            nurb,
            [quarter.min(), quarter.max()],
            nurb,
            [half_quarter.min(), half_quarter.max()],
            &circle,
            &work,
        )
        .unwrap()
        .unwrap();
        // The 90-degree end is more than one unit from the 0..45-degree arc.
        assert!(bound > 1.0);
        assert_eq!(
            hausdorff_about_circle_with_work(
                nurb,
                [quarter.min(), quarter.max()],
                nurb,
                [opposite.min(), opposite.max()],
                &circle,
                &work,
            )
            .unwrap(),
            None,
            "opposite arcs have no common strict half-turn chart"
        );
        assert!(!work.is_disabled());
        // The closed-form arc extents establish separation; the direct bounds
        // above exercise coefficient handling independently. The optional API's
        // false means unproved, including exhausted work; these
        // cases require no false positive, not a definitive separation verdict.
        for (left, right) in [
            (&quarter, &half_quarter),
            (&half_quarter, &quarter),
            (&quarter, &opposite),
        ] {
            assert!(!a.proved_together(&k, left, &a, right, 1e-3, &[]).unwrap());
            let pair_work = ProofWork::new(crate::prism::sheet::READ_WORK);
            assert!(
                !a.proved_together_with_work(&k, left, (&a, right), 1e-3, &[], &pair_work)
                    .unwrap(),
                "a strict subspan or disjoint arc must not be certified: {pair_work:?}"
            );
        }
    }

    #[test]
    fn optional_circle_certificate_declines_a_whole_turn_while_the_finite_cover_still_proves_it() {
        use crate::nurbs::circle_deviation::{hausdorff_about_circle_with_work, RefCircle};

        let k = Kernel::default();
        let a = ellipse(&k, Point3::ZERO, 4.0, 4.0);
        let CurveKind::Ellipse(native) = a.kind() else {
            panic!("ellipse fixture")
        };
        let whole = a.natural_interval();
        let circle = RefCircle {
            center: Point3::ZERO,
            x_axis: Vec3::X,
            y_axis: Vec3::Y,
            radius: 4.0,
        };
        let work = ProofWork::new(crate::prism::sheet::READ_WORK);
        assert_eq!(
            hausdorff_about_circle_with_work(
                native.base().nurb_ref().unwrap(),
                [whole.min(), whole.max()],
                native.base().nurb_ref().unwrap(),
                [whole.min(), whole.max()],
                &circle,
                &work,
            )
            .unwrap(),
            None,
            "the existing coefficient certificate covers finite charts, not a whole turn"
        );
        assert!(!work.is_disabled());
        // The same finite-piece path as the original unchanged seam regression
        // remains responsible for the full curve. The total allowance stays 2M.
        assert_optional_pair(&k, &a, &whole, &a, &whole, 1e-3, true);
    }

    #[test]
    fn real_cancellation_escapes_an_already_declined_optional_pair() {
        use crate::geom::context::ProofWork;
        use crate::kernel::CancelToken;
        use crate::SolidError;
        let a = Curve::from(Line::from_points(
            Point3::ZERO,
            Point3::new(1.0, 0.0, 0.0),
            3,
        ));
        let b = Curve::from(Line::from_points(
            Point3::ZERO,
            Point3::new(1.0, 0.0, 0.0),
            3,
        ));
        for declined in [false, true] {
            let token = CancelToken::with_fuel(3);
            let mut k = Kernel::default();
            k.set_cancel_token(token.clone());
            let work = ProofWork::new(crate::prism::sheet::READ_WORK);
            if declined {
                work.disable();
            }
            token.cancel();
            let error = a
                .proved_together_with_work(
                    &k,
                    &a.natural_interval(),
                    (&b, &b.natural_interval()),
                    1e-4,
                    &[],
                    &work,
                )
                .unwrap_err();
            assert!(matches!(error, SolidError::Cancelled { .. }));
            assert_eq!(
                token.polls(),
                Some(0),
                "observing a real flag spends no geometry fuel"
            );
        }
    }

    #[test]
    fn piece_ball_prep_matches_curve_piece_ball_bit_for_bit() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        use crate::nurbs::math::CPoint;

        // 1. Rational circle (Ellipse): 4 quadratic spans, subdivide 4 levels deep.
        let k = Kernel::default();
        let circle = Curve::from(
            Ellipse::new_circle(
                &k,
                Point3::new(1.5, -2.5, 3.0),
                Vec3::new(3.0, 4.0, 0.0).unitize().unwrap(),
                Vec3::new(-4.0, 3.0, 0.0).unitize().unwrap(),
                Extent1d::from_min_max(0.0, 360.0),
                2.5,
                &EllipseOptions::default(),
            )
            .unwrap(),
        );
        // 2. Cubic polynomial B-spline with multiple spans.
        let cubic = Curve::from(
            BSplineCurve::from_data(
                3,
                3,
                8,
                5,
                &[
                    CPoint::new(0.0, 0.0, 0.0, 1.0),
                    CPoint::new(1.0, 2.0, 0.5, 1.0),
                    CPoint::new(2.0, -1.0, 1.0, 1.0),
                    CPoint::new(3.0, 1.5, -0.5, 1.0),
                    CPoint::new(4.0, 0.0, 0.25, 1.0),
                    CPoint::new(5.0, 2.0, 1.5, 1.0),
                ],
                &[0.0, 0.0, 0.0, 0.0, 0.3, 0.7, 1.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        // 3. Bounded Line.
        let line = Curve::from(Line::from_points(
            Point3::new(-1.0, 2.0, 3.0),
            Point3::new(4.0, -5.0, 6.0),
            3,
        ));

        for curve in [&circle, &cubic, &line] {
            let ivl = curve.natural_interval();
            let mut prep = PieceBallPrep::of(curve, ivl.min(), ivl.max())
                .unwrap()
                .expect("prep succeeds");
            let mut stack = prep.initial_pieces();
            assert!(!stack.is_empty());
            let mut checked = 0usize;
            while let Some((x, y, idx)) = stack.pop() {
                let fast = prep.piece_ball(idx, x, y).unwrap();
                let ref_ball = curve.piece_ball(x, y).unwrap();
                match (fast, ref_ball) {
                    (Some((fc, fr)), Some((rc, rr))) => {
                        assert_eq!(fc.x.to_bits(), rc.x.to_bits());
                        assert_eq!(fc.y.to_bits(), rc.y.to_bits());
                        assert_eq!(fc.z.to_bits(), rc.z.to_bits());
                        assert_eq!(fr.to_bits(), rr.to_bits());
                    }
                    (None, None) => {}
                    other => panic!("mismatch on [{x}, {y}]: {other:?}"),
                }
                checked += 1;
                if y - x > 0.125 * (ivl.max() - ivl.min()) {
                    let mid = 0.5 * (x + y);
                    stack.push((mid, y, idx));
                    stack.push((x, mid, idx));
                }
            }
            assert!(checked >= 4);
        }

        // 4. Disconnected C^{-1} spline (full-multiplicity interior knot with jump): both return None.
        let jump = Curve::from(
            BSplineCurve::from_data(
                3,
                1,
                5,
                3,
                &[
                    CPoint::new(0.0, 0.0, 0.0, 1.0),
                    CPoint::new(1.0, 0.0, 0.0, 1.0),
                    CPoint::new(2.0, 1.0, 0.0, 1.0),
                    CPoint::new(3.0, 1.0, 0.0, 1.0),
                ],
                &[0.0, 0.0, 0.5, 0.5, 1.0, 1.0],
            )
            .unwrap(),
        );
        let mut prep = PieceBallPrep::of(&jump, 0.0, 1.0).unwrap().unwrap();
        for (x, y, idx) in prep.initial_pieces() {
            assert_eq!(
                prep.piece_ball(idx, x, y).unwrap(),
                jump.piece_ball(x, y).unwrap()
            );
            assert_eq!(prep.piece_ball(idx, x, y).unwrap(), None);
        }

        // 5. Unloaded span entries stay compact (no inline `Span` array reserved per span).
        assert!(size_of::<SpanState>() <= 16);
    }
}
