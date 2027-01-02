//! A radius law from its control radii: the B-spline law (`SmBSplineFilletLaw`) whose curve
//! has the radius as its x and its own parameter as its y, the control points at the
//! Greville abscissae, so its y runs along the edge as the parameter does.
//!
//! Not upstream: the fork's C API builds the same curve for its variable fillet
//! (`law_along`). No recursion.

use super::{FilletLaw, FilletLawKind};
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::p1::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::crv_nurb::greville_abscissa;
use crate::topology::edge as topo_edge;
use crate::topology::vertex as topo_vertex;
use crate::topology::{Brep, EdgeId, VertexId};
use crate::{Result, SolidError, Vec3};

const OP: &str = "blend::fillet_executive::FilletLaw::of_radii";
const OP_FROM: &str = "blend::fillet_executive::FilletLaw::radii_from";
const OP_CHAIN: &str = "blend::fillet_executive::FilletLaw::chain_of_radii";

impl FilletLaw {
    /// `knots` and `radii` of a law of `degree` without the control radii that have no effect:
    /// an end knot repeated more than `degree + 1` times carries, per knot too many, an
    /// outermost control radius whose basis function has no length to act over. Each goes with
    /// one of those knots, which leaves the radius as it was at every position, so the law is a
    /// part of the slices given: all of them for a law without such knots.
    ///
    /// The curve's own construction reduces such an end knot too, but keeps the outermost
    /// control point and drops the ones inside it, which is another radius (#38536).
    #[must_use]
    pub fn without_idle_ends<'a>(
        degree: usize,
        knots: &'a [f64],
        radii: &'a [f64],
    ) -> (&'a [f64], &'a [f64]) {
        let order = degree.saturating_add(1);
        let first = knots.iter().take_while(|&u| Some(u) == knots.first());
        let last = knots.iter().rev().take_while(|&u| Some(u) == knots.last());
        let from = first.count().saturating_sub(order);
        let idle_after = last.count().saturating_sub(order);
        let kept_knots = knots.get(from..knots.len().saturating_sub(idle_after));
        let kept_radii = radii.get(from..radii.len().saturating_sub(idle_after));
        match (kept_knots, kept_radii) {
            (Some(k), Some(r)) => (k, r),
            _ => (knots, radii),
        }
    }

    /// The law of a clamped B-spline radius of `degree` over `knots` (from 0 to 1, `n +
    /// degree + 1` of them) with the control radii `radii` (`n` of them): its curve's control
    /// points are `(r_i, g_i, 0)`, `g_i` the Greville abscissa of control point i. `reversed`
    /// runs it from the edge's end: the knots mirrored about 1/2 and the radii taken from
    /// the last. The law's edge map is the whole curve, 0 to 1. Control radii that have no
    /// effect are left out first ([`Self::without_idle_ends`]).
    ///
    /// # Errors
    /// [`SolidError::InvalidInput`] for knots and radii whose counts do not make a B-spline of
    /// `degree`; those of the Greville abscissae and the curve's construction.
    pub fn of_radii(degree: usize, knots: &[f64], radii: &[f64], reversed: bool) -> Result<Self> {
        let (nk, nr) = (knots.len(), radii.len());
        if degree == 0
            || nr <= degree
            || degree.checked_add(nr).and_then(|m| m.checked_add(1)) != Some(nk)
        {
            return Err(SolidError::invalid_input(
                OP,
                "a law has degree + 1 to n control radii and n + degree + 1 knots",
            ));
        }
        let (knots, radii) = Self::without_idle_ends(degree, knots, radii);
        let kv: Vec<f64> = if reversed {
            knots.iter().rev().map(|&u| 1.0 - u).collect()
        } else {
            knots.to_vec()
        };
        let rs: Vec<f64> = if reversed {
            radii.iter().rev().copied().collect()
        } else {
            radii.to_vec()
        };
        let mut cps = Vec::new();
        for (i, &r) in rs.iter().enumerate() {
            cps.push(Vec3::new(r, greville_abscissa(&kv, degree, i)?, 0.0));
        }
        let (mut unique, mut mults): (Vec<f64>, Vec<usize>) = (Vec::new(), Vec::new());
        for &x in &kv {
            match (unique.last(), mults.last_mut()) {
                (Some(&u), Some(m)) if u == x => *m += 1,
                _ => {
                    unique.push(x);
                    mults.push(1);
                }
            }
        }
        let data = CanonicalData {
            dim: 3,
            degree,
            control_points: &cps,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &mults,
            knots: &unique,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        };
        let law_curve = BSplineCurve::create_canonical(&data)?;
        Ok(FilletLaw::new(FilletLawKind::BSpline {
            law_curve,
            extended_law: None,
        }))
    }

    /// The knots and control radii of a closed edge's law (as [`FilletLaw::of_radii`] takes
    /// them, `reversed` too) read from the share `at` of the edge on, round to `at` again: at
    /// the share `s` of the edge the new law has the radius the law has at `s + at`, or at
    /// `s + at - 1` past the edge's end. Both run along the edge's own direction. The law is
    /// split at `at` by knot insertion, which moves no radius, and its two parts are put
    /// together the other way round: where it closed, it gets a knot of multiplicity `degree`
    /// with its end radius, so a law whose slopes differ there has a corner inside the edge.
    /// A knot within `EFF_ZERO` of `at` is taken for it.
    ///
    /// The law read is the one [`FilletLaw::of_radii`] makes, which never jumps inside the edge:
    /// the curve's construction reduces a knot held more than `degree` times to `degree` and
    /// takes the mean of the control radii there (`correct_curve_knots`).
    ///
    /// # Errors
    /// [`SolidError::InvalidInput`] for an `at` that is not inside (0, 1), or within `EFF_ZERO`
    /// of an end; those of [`FilletLaw::of_radii`] and of the knot insertion.
    pub fn radii_from(
        degree: usize,
        knots: &[f64],
        radii: &[f64],
        reversed: bool,
        at: f64,
    ) -> Result<(Vec<f64>, Vec<f64>)> {
        if at.is_nan() || at <= 0.0 || at >= 1.0 {
            return Err(SolidError::invalid_input(
                OP_FROM,
                "a closed law is read on from a place inside its edge",
            ));
        }
        let mut law = Self::of_radii(degree, knots, radii, reversed)?;
        let FilletLawKind::BSpline { law_curve, .. } = &mut law.kind else {
            return Err(SolidError::invalid_input(OP_FROM, "a law without radii"));
        };
        let (unique, mults) = law_curve.knots(None)?;
        let near = unique
            .iter()
            .zip(&mults)
            .find(|(u, _)| (**u - at).abs() <= EFF_ZERO);
        let (at, held) = near.map_or((at, 0), |(&u, &m)| (u, m));
        // only an end's knot holds more than `degree`: `of_radii` leaves no jump inside
        if held > degree {
            return Err(SolidError::invalid_input(
                OP_FROM,
                "a closed law is read on from a place inside its edge, clear of its ends",
            ));
        }
        if held < degree {
            law_curve.insert_one_knot(at, degree - held)?;
        }
        let (unique, mults) = law_curve.knots(None)?;
        let all: Vec<f64> = unique
            .iter()
            .zip(&mults)
            .flat_map(|(&u, &m)| std::iter::repeat_n(u, m))
            .collect();
        let before: Vec<f64> = all.iter().copied().filter(|&u| u < at).collect();
        let points = law_curve.control_polygon()?.0;
        // the part before `at` has as many control radii as knots before it, its last one (the
        // radius at `at`) the first of the part after it
        let mut from: Vec<f64> = points
            .iter()
            .skip(before.len().saturating_sub(1))
            .map(|p| p.x)
            .collect();
        from.extend(points.iter().take(before.len()).skip(1).map(|p| p.x));
        let closes = 1.0 - at;
        let mut turned = vec![0.0; degree + 1];
        turned.extend(all.iter().filter(|&&u| u > at && u < 1.0).map(|&u| u - at));
        turned.extend(std::iter::repeat_n(closes, degree));
        turned.extend(before.iter().filter(|&&u| u > 0.0).map(|&u| u + closes));
        turned.extend(std::iter::repeat_n(1.0, degree + 1));
        Ok((turned, from))
    }

    /// Whether the law of [`FilletLaw::of_radii`] is shared out along a chain by its edges' lengths
    /// ([`FilletLaw::chain_of_radii`]), where it is not read off the chain: a law without a corner
    /// inside it.
    ///
    /// # Errors
    /// Those of [`FilletLaw::of_radii`] and [`FilletLaw::corner_parameters`].
    pub fn shared_by_length(degree: usize, knots: &[f64], radii: &[f64]) -> Result<bool> {
        let whole = Extent1d::from_min_max(0.0, 1.0);
        let law = Self::of_radii(degree, knots, radii, false)?;
        Ok(law.corner_parameters(&whole, false)?.is_empty())
    }

    /// One radius law along a tangent chain: the law of [`FilletLaw::of_radii`] running from
    /// the chain's end nearest `start` (0) to its other end (1), each edge of `edges` (of
    /// `b`, in any order) taking the part of it that its share of the chain gives, as its edge
    /// map. An edge whose curve runs back along the chain takes the reversed law over the
    /// mirrored part, so the radius is one function of the position along the chain and agrees
    /// where two edges meet. The laws come in the order of `edges`.
    ///
    /// An edge's share is its length, as the round reads each edge's part along the edge's length
    /// ([`FilletLaw::along_arc_length`]): the radius then changes at one rate on both sides of a
    /// joint. At two rates the two rounds end on different arcs of the joint's ball, micrometres
    /// apart on a rim of 40 mm (solidcraft#44624). Two kinds of law are read at the edges' own
    /// parameter instead, a law with a corner inside it and one read off the chain (`measured`,
    /// [`FilletLaw::measured_along_its_edge`]). There the share is the edge's parameter interval as
    /// the smooth sequence joins the chain's curves (each stretched so the joined curve's speed
    /// agrees where two edges meet), and the radius is one smooth function of the joined curve's
    /// parameter.
    ///
    /// `None` when `edges` are not one open chain (each edge's two vertices distinct, the
    /// edges joined end to end, no vertex on more than two of them, two ends) or an edge is
    /// no longer than the zone tolerance or stops at an end.
    ///
    /// # Errors
    /// Those of [`FilletLaw::of_radii`], of the edges' vertices and curves, and of the
    /// curves' lengths and derivatives.
    #[allow(clippy::too_many_arguments)] // the chain and the law's own numbers
    pub fn chain_of_radii(
        k: &Kernel,
        b: &Brep,
        edges: &[EdgeId],
        start: Vec3,
        degree: usize,
        knots: &[f64],
        radii: &[f64],
        measured: bool,
    ) -> Result<Option<Vec<Self>>> {
        let Some(path) = chain_path(b, edges, start)? else {
            return Ok(None);
        };
        let Some((shares, short_proof)) = chain_shares(k, b, edges, &path)? else {
            return Ok(None);
        };
        let by_length = !measured && Self::shared_by_length(degree, knots, radii)?;
        let share = |s: &ChainShare| if by_length { s.length } else { s.parameter };
        let lengths: Vec<f64> = shares.iter().map(share).collect();
        let total: f64 = lengths.iter().sum();
        if !(total.is_finite() && total > 0.0) {
            return Err(SolidError::invalid_input(
                OP_CHAIN,
                "chain length is not finite and positive",
            ));
        }
        let mut laws: Vec<Option<Self>> = vec![None; edges.len()];
        let mut run = 0.0;
        for (n, (&(i, reversed), &length)) in path.iter().zip(&lengths).enumerate() {
            let from = run / total;
            run += length;
            // the chain's far end is 1 exactly
            let to = if n + 1 == path.len() {
                1.0
            } else {
                run / total
            };
            let mut law = Self::of_radii(degree, knots, radii, reversed)?;
            law.edge_map = chain_law_map(from, to, reversed)?;
            law.short_proof = short_proof;
            if let Some(slot) = laws.get_mut(i) {
                *slot = Some(law);
            }
        }
        Ok(laws.into_iter().collect())
    }
}

impl FilletLaw {
    /// This law as one read off its edge (a hold line's, [`FilletLaw::hold_line_radii`]): the
    /// radius at a point of the edge is the law's at the edge's own parameter there, never at the
    /// share of its length ([`FilletLaw::along_arc_length`]).
    #[must_use]
    pub const fn measured_along_its_edge(mut self) -> Self {
        self.measured = true;
        self
    }
}

/// What an edge of a chain has of it ([`FilletLaw::chain_of_radii`]).
#[derive(Debug, Clone, Copy)]
pub(super) struct ChainShare {
    /// Its parameter interval as the smooth sequence joins it, stretched so the joined curve's
    /// speed agrees where two edges meet.
    pub(super) parameter: f64,
    /// Its length.
    pub(super) length: f64,
}

/// Each edge's share of the chain `path` (of `edges`, as [`chain_path`] gives it), in the
/// chain's order; and whether
/// an edge's own curve cannot be measured without its edge's tolerance, so that the chain was
/// refused before #32976 (`FilletLaw::short_proof`). `None` for an edge no longer than the zone
/// tolerance or one that stops at an end.
pub(super) fn chain_shares(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    path: &[(usize, bool)],
) -> Result<Option<(Vec<ChainShare>, bool)>> {
    // each edge's share of the chain, in the chain's order: its parameter interval as the
    // smooth sequence joins it (`CreateSmoothEdgeSequence`), stretched so the joined
    // curve's speed agrees where two edges meet, so the law is one function of the
    // joined curve's parameter and as smooth along it as its own curve
    let mut shares = Vec::new();
    let (mut stretch, mut exit_speed) = (1.0, None);
    let mut short_proof = false;
    for &(i, reversed) in path {
        let Some(&e) = edges.get(i) else {
            return Ok(None);
        };
        // with the edge's tolerance, which a B-spline's length is measured to
        let curve = topo_edge::evaluation_curve(b, e)?
            .ok_or_else(|| SolidError::invalid_input(OP_CHAIN, "an edge without a curve"))?;
        let interval = topo_edge::interval(b, e)?;
        let length = curve.length(k, &interval, EFF_ZERO)?;
        short_proof |= b.edge(e)?.curve.as_ref().is_some_and(|own| {
            own.length(k, &interval, EFF_ZERO)
                .is_err_and(|e| e.is_unported())
        });
        if !(length.is_finite() && length > k.tolerances.zone_tol_3d) {
            return Ok(None);
        }
        let speed = |t: f64| -> Result<f64> {
            Ok(curve
                .evaluate(k, t, 1, false, true)?
                .get(1)
                .copied()
                .map_or(0.0, Vec3::length))
        };
        let (lo, hi) = (speed(interval.min())?, speed(interval.max())?);
        let (entry, exit) = if reversed { (hi, lo) } else { (lo, hi) };
        if !(entry.is_finite() && exit.is_finite() && entry > EFF_ZERO && exit > EFF_ZERO) {
            return Ok(None);
        }
        if let Some(before) = exit_speed {
            stretch *= entry / before;
        }
        exit_speed = Some(exit);
        let share = interval.length() * stretch;
        if !(share.is_finite() && share > 0.0) {
            return Ok(None);
        }
        shares.push(ChainShare {
            parameter: share,
            length,
        });
    }
    Ok(Some((shares, short_proof)))
}

/// Normalization and mirroring must both preserve a positive parameter width.
fn chain_law_map(from: f64, to: f64, reversed: bool) -> Result<Extent1d> {
    let (lo, hi) = if reversed {
        (1.0 - to, 1.0 - from)
    } else {
        (from, to)
    };
    if !(lo.is_finite() && hi.is_finite() && hi > lo) {
        return Err(SolidError::invalid_input(
            OP_CHAIN,
            "tangent chain has an unrepresentable radius-law parameter interval",
        ));
    }
    Ok(Extent1d::from_min_max(lo, hi))
}

/// The edges of `edges` (of `b`) as one open chain from its end nearest `start`: each edge's
/// index in `edges` and whether its curve runs back along the chain (from its end vertex).
/// `None` for edges that are not one open chain.
pub(super) fn chain_path(
    b: &Brep,
    edges: &[EdgeId],
    start: Vec3,
) -> Result<Option<Vec<(usize, bool)>>> {
    let mut ends = Vec::new();
    for (n, &e) in edges.iter().enumerate() {
        if edges.get(..n).is_some_and(|before| before.contains(&e)) {
            return Ok(None);
        }
        let (Some(s), Some(t)) = topo_edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        if s == t {
            return Ok(None);
        }
        ends.push([s, t]);
    }
    // each vertex with the number of the edges' ends on it
    let mut counts: Vec<(VertexId, usize)> = Vec::new();
    for &v in ends.iter().flatten() {
        match counts.iter_mut().find(|(w, _)| *w == v) {
            Some((_, c)) => *c += 1,
            None => counts.push((v, 1)),
        }
    }
    if counts.iter().any(|&(_, c)| c > 2) {
        return Ok(None);
    }
    let open: Vec<VertexId> = counts
        .iter()
        .filter(|&&(_, c)| c == 1)
        .map(|&(v, _)| v)
        .collect();
    let [a, z] = open[..] else {
        return Ok(None);
    };
    let near = |v: VertexId| -> Result<f64> { Ok(topo_vertex::point(b, v)?.distance(start)) };
    let mut at = if near(z)? < near(a)? { z } else { a };
    let mut used = vec![false; edges.len()];
    let mut path = Vec::new();
    while path.len() < edges.len() {
        let Some((i, &[s, t])) = ends
            .iter()
            .enumerate()
            .find(|&(i, [s, t])| !used.get(i).copied().unwrap_or(true) && (*s == at || *t == at))
        else {
            return Ok(None);
        };
        let reversed = t == at;
        at = if reversed { s } else { t };
        if let Some(u) = used.get_mut(i) {
            *u = true;
        }
        path.push((i, reversed));
    }
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_law::RunOn;
    use crate::geom::extent1d::Extent1d;
    use crate::math::det;

    /// #32976: a law's round is proved as it always was, unless its trace runs on per end or
    /// its chain was refused before.
    #[test]
    fn only_a_round_not_tried_before_is_proved_shortly() {
        let law = FilletLaw::of_radii(1, &[0.0, 0.0, 1.0, 1.0], &[1.0, 2.0], false).unwrap();
        assert!(!law.proves_shortly());
        assert!(!law.clone().with_run_on(RunOn::Held).proves_shortly());
        assert!(law.clone().with_run_on(RunOn::PerEnd).proves_shortly());
        let chain = FilletLaw {
            short_proof: true,
            ..law
        };
        assert!(chain.with_run_on(RunOn::Held).proves_shortly());
    }

    #[test]
    fn chain_radius_maps_reject_collapsed_normalization() {
        // 56 shares 1, 1/2, ... are individually positive, but their running sum
        // rounds to the total before the last two shares in binary64.
        let shares: Vec<f64> = (0..56).map(|i| det::powi(2.0_f64, -i)).collect();
        let total: f64 = shares.iter().sum();
        let mut run = 0.0;
        let mut refused = 0;
        for share in shares {
            let from = run / total;
            run += share;
            if chain_law_map(from, run / total, false).is_err() {
                refused += 1;
            }
        }
        assert!(refused > 0);
        assert!(chain_law_map(0.0, f64::EPSILON / 4.0, true).is_err());
        for reversed in [false, true] {
            let map = chain_law_map(0.25, 0.75, reversed).unwrap();
            assert_eq!(map.length(), 0.5);
        }
    }

    /// A closed law read from another place on its edge. 1 -> 2 -> 1 from a quarter: 1.5, up to
    /// 2 a quarter on, down to 1 where it closed (three quarters on), back to 1.5. The parabola
    /// 2 + 2 u (1 - u) (control radii 2, 3, 2) from a half: 2.5 at both ends, 2 at the middle,
    /// where its slope turns from -2 to +2, its control radii the tangents' crossings, 2.5 at
    /// the ends' slope 0. A reversed law is read along the edge, and a place outside the edge
    /// is refused.
    #[test]
    fn a_closed_law_is_read_on_from_another_place() {
        let bent = [0.0, 0.0, 0.5, 1.0, 1.0];
        let (knots, radii) =
            FilletLaw::radii_from(1, &bent, &[1.0, 2.0, 1.0], false, 0.25).unwrap();
        assert_eq!(knots, [0.0, 0.0, 0.25, 0.75, 1.0, 1.0]);
        assert_eq!(radii, [1.5, 2.0, 1.0, 1.5]);
        let (knots, radii) = FilletLaw::radii_from(
            2,
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            &[2.0, 3.0, 2.0],
            false,
            0.5,
        )
        .unwrap();
        assert_eq!(knots, [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]);
        assert_eq!(radii, [2.5, 2.5, 2.0, 2.5, 2.5]);
        // 1 -> 3 at a quarter -> 1, reversed: its peak lies three quarters along the edge; from
        // a half on it is a quarter on, and the closure a half on
        let early = [0.0, 0.0, 0.25, 1.0, 1.0];
        let (knots, radii) = FilletLaw::radii_from(1, &early, &[1.0, 3.0, 1.0], true, 0.5).unwrap();
        assert_eq!(knots, [0.0, 0.0, 0.25, 0.5, 1.0, 1.0]);
        for (r, want) in radii.iter().zip([7.0 / 3.0, 3.0, 1.0, 7.0 / 3.0]) {
            assert!((r - want).abs() < 1e-14, "{radii:?}");
        }
        assert_eq!(radii.len(), 4);
        let hair = EFF_ZERO / 2.0;
        for at in [0.0, 1.0, f64::NAN, hair, 1.0 - hair] {
            assert!(FilletLaw::radii_from(1, &bent, &[1.0, 2.0, 1.0], false, at).is_err());
        }
        // 1 -> 2, then 3 -> 1, a jump at a half: the law made of it has the mean there,
        // (2 + 3) / 2, and is read on from it, 2.5 -> 1 -> 2.5
        let jumps = [0.0, 0.0, 0.5, 0.5, 1.0, 1.0];
        let (knots, radii) =
            FilletLaw::radii_from(1, &jumps, &[1.0, 2.0, 3.0, 1.0], false, 0.5).unwrap();
        assert_eq!(knots, [0.0, 0.0, 0.5, 1.0, 1.0]);
        assert_eq!(radii, [2.5, 1.0, 2.5]);
    }

    /// A straight law's radius runs from its first radius to its last, reversed from the
    /// last; a bent one has its corner at the inner knot, mirrored when reversed.
    #[test]
    fn a_law_of_radii_runs_along_its_curve() {
        let law = FilletLaw::of_radii(1, &[0.0, 0.0, 1.0, 1.0], &[1.0, 2.0], false).unwrap();
        let c = law.law_curve().unwrap();
        let (lo, hi) = (
            c.evaluate(0.0, 0, false, false).unwrap(),
            c.evaluate(1.0, 0, false, false).unwrap(),
        );
        assert_eq!((lo[0].x, hi[0].x), (1.0, 2.0));
        assert_eq!((lo[0].y, hi[0].y), (0.0, 1.0));
        let back = FilletLaw::of_radii(1, &[0.0, 0.0, 1.0, 1.0], &[1.0, 2.0], true).unwrap();
        assert_eq!(
            back.law_curve()
                .unwrap()
                .evaluate(0.0, 0, false, false)
                .unwrap()[0]
                .x,
            2.0
        );

        let edge = Extent1d::from_raw(0.0, 10.0);
        let bent =
            FilletLaw::of_radii(1, &[0.0, 0.0, 0.25, 1.0, 1.0], &[1.0, 2.0, 1.0], false).unwrap();
        assert_eq!(bent.corner_parameters(&edge, false).unwrap(), vec![2.5]);
        let bent =
            FilletLaw::of_radii(1, &[0.0, 0.0, 0.25, 1.0, 1.0], &[1.0, 2.0, 1.0], true).unwrap();
        assert_eq!(bent.corner_parameters(&edge, false).unwrap(), vec![7.5]);
        let straight =
            FilletLaw::of_radii(1, &[0.0, 0.0, 0.5, 1.0, 1.0], &[1.0, 1.5, 2.0], false).unwrap();
        assert!(straight.corner_parameters(&edge, false).unwrap().is_empty());
        assert!(FilletLaw::of_radii(1, &[0.0, 0.0, 1.0], &[1.0, 2.0], false).is_err());
    }

    /// #38536: a degree 2 law needs each end knot three times. Given four times, the outermost
    /// control radius there has no effect, and the law is the shorter one without it, at one end
    /// or both, from either side. By hand the shorter law is 0.6 at its start, 2.081 at its end
    /// and, at its one inner knot, halfway between 2.417 and 0.9: 1.6585.
    #[test]
    fn a_law_with_an_end_knot_too_many_is_the_law_without_it() {
        let short_knots = [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
        let short_radii = [0.6, 2.417, 0.9, 2.081];
        let radius = |knots: &[f64], radii: &[f64], reversed: bool, t: f64| {
            let law = FilletLaw::of_radii(2, knots, radii, reversed).unwrap();
            law.law_curve()
                .unwrap()
                .evaluate(t, 0, false, false)
                .unwrap()[0]
                .x
        };
        for (t, r) in [(0.0, 0.6), (0.5, 1.6585), (1.0, 2.081)] {
            assert!((radius(&short_knots, &short_radii, false, t) - r).abs() < 1e-12);
        }
        let start = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
        let end = [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let both = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let cases: [(&[f64], &[f64]); 3] = [
            (&start, &[2.35, 0.6, 2.417, 0.9, 2.081]),
            (&end, &[0.6, 2.417, 0.9, 2.081, 2.351]),
            (&both, &[2.35, 0.6, 2.417, 0.9, 2.081, 2.351]),
        ];
        for (knots, radii) in cases {
            assert_eq!(
                FilletLaw::without_idle_ends(2, knots, radii),
                (&short_knots[..], &short_radii[..])
            );
            for reversed in [false, true] {
                for t in [0.0, 0.125, 0.25, 0.5, 0.75, 1.0] {
                    assert_eq!(
                        radius(knots, radii, reversed, t),
                        radius(&short_knots, &short_radii, reversed, t),
                        "{knots:?} reversed {reversed} at {t}"
                    );
                }
            }
        }
        // a law without such knots is given back whole
        assert_eq!(
            FilletLaw::without_idle_ends(2, &short_knots, &short_radii),
            (&short_knots[..], &short_radii[..])
        );
    }
}
