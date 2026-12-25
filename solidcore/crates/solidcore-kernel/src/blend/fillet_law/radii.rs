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

    /// One radius law along a tangent chain: the law of [`FilletLaw::of_radii`] running from
    /// the chain's end nearest `start` (0) to its other end (1), each edge of `edges` (of
    /// `b`, in any order) taking its share of the chain as its edge map. For a smooth law
    /// (which [`FilletLaw::along_arc_length`] converts to arc length on each edge), each edge's
    /// share is its arc length so the radius is one smooth function of arc length across
    /// joints. For a law with corners (which [`FilletLaw::along_arc_length`] leaves in curve
    /// parameter), each edge's share is its parameter interval stretched so the joined speed
    /// agrees at every joint, keeping `dr/ds` continuous across joints. An edge whose curve
    /// runs back along the chain takes the reversed law over the mirrored part. The laws come
    /// in the order of `edges`.
    ///
    /// `None` when `edges` are not one open chain (each edge's two vertices distinct, the
    /// edges joined end to end, no vertex on more than two of them, two ends) or an edge is
    /// no longer than the zone tolerance or stops at an end.
    ///
    /// # Errors
    /// Those of [`FilletLaw::of_radii`], of the edges' vertices and curves, and of the
    /// curves' lengths and derivatives.
    pub fn chain_of_radii(
        k: &Kernel,
        b: &Brep,
        edges: &[EdgeId],
        start: Vec3,
        degree: usize,
        knots: &[f64],
        radii: &[f64],
    ) -> Result<Option<Vec<Self>>> {
        Self::chain_of_radii_split(k, b, edges, start, degree, knots, radii, true)
    }

    /// [`FilletLaw::chain_of_radii`] splitting the chain by each edge's parameter interval
    /// stretched so the joined curve's speed agrees where two edges meet, rather than by arc
    /// length.
    ///
    /// # Errors
    /// As [`FilletLaw::chain_of_radii`].
    pub fn chain_of_radii_by_parameter(
        k: &Kernel,
        b: &Brep,
        edges: &[EdgeId],
        start: Vec3,
        degree: usize,
        knots: &[f64],
        radii: &[f64],
    ) -> Result<Option<Vec<Self>>> {
        Self::chain_of_radii_split(k, b, edges, start, degree, knots, radii, false)
    }

    /// Whether `self`'s edge map agrees with `other` within parameter tolerance.
    #[must_use]
    pub fn same_edge_map(&self, other: Extent1d) -> bool {
        (self.edge_map.min() - other.min()).abs() <= 1.0e-12
            && (self.edge_map.max() - other.max()).abs() <= 1.0e-12
    }

    #[allow(clippy::too_many_arguments)] // public chain_of_radii's inputs plus the split mode
    fn chain_of_radii_split(
        k: &Kernel,
        b: &Brep,
        edges: &[EdgeId],
        start: Vec3,
        degree: usize,
        knots: &[f64],
        radii: &[f64],
        prefer_arc_length: bool,
    ) -> Result<Option<Vec<Self>>> {
        let Some(path) = chain_path(b, edges, start)? else {
            return Ok(None);
        };
        let use_arc_length = prefer_arc_length
            && Self::of_radii(degree, knots, radii, false)?
                .corner_parameters(&Extent1d::from_raw(0.0, 1.0), false)?
                .is_empty();
        // each edge's share of the chain, in the chain's order: arc length for smooth laws
        // (matching `FilletLaw::along_arc_length` on each edge), or speed-matched parameter
        // width for laws with corners (which `along_arc_length` leaves in curve parameter) or
        // when retrying after an arc-length-split chain fails to close
        let mut shares = Vec::new();
        let (mut stretch, mut exit_speed) = (1.0, None);
        // a chain was refused before #32976 where an edge's own curve cannot be measured without
        // its edge's tolerance
        let mut short_proof = false;
        for &(i, reversed) in &path {
            let Some(&e) = edges.get(i) else {
                return Ok(None);
            };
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
                    .evaluate(k, t, 1, false, false)?
                    .get(1)
                    .copied()
                    .map_or(0.0, Vec3::length))
            };
            let (lo, hi) = (speed(interval.min())?, speed(interval.max())?);
            let (entry, exit) = if reversed { (hi, lo) } else { (lo, hi) };
            if !(entry.is_finite() && exit.is_finite() && entry > EFF_ZERO && exit > EFF_ZERO) {
                return Ok(None);
            }
            let share = if use_arc_length {
                length
            } else {
                if let Some(before) = exit_speed {
                    stretch *= entry / before;
                }
                exit_speed = Some(exit);
                interval.length() * stretch
            };
            if !(share.is_finite() && share > 0.0) {
                return Ok(None);
            }
            shares.push(share);
        }
        let total: f64 = shares.iter().sum();
        if !(total.is_finite() && total > 0.0) {
            return Err(SolidError::invalid_input(
                OP_CHAIN,
                "chain parameter total is not finite and positive",
            ));
        }
        let mut laws: Vec<Option<Self>> = vec![None; edges.len()];
        let mut run = 0.0;
        for (n, (&(i, reversed), &share)) in path.iter().zip(&shares).enumerate() {
            let from = run / total;
            run += share;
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
fn chain_path(b: &Brep, edges: &[EdgeId], start: Vec3) -> Result<Option<Vec<(usize, bool)>>> {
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

    /// #35969: `chain_of_radii` divides the chain by each edge's arc length, not its raw
    /// rational parameter width, so a circular rim split asymmetrically at a seam gives each
    /// edge its exact angular share regardless of which end `start` picks.
    #[test]
    fn chain_of_radii_splits_rational_arcs_by_arc_length() {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::curve::Curve;
        use crate::curve::ellipse::Ellipse;
        use crate::geom::vector3d::Point3;
        use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
        use crate::topology::{Edgeuse, Vertexuse};

        let k = Kernel::default();
        let a0 = 0.0;
        let a1 = 1.45; // ~83 deg (inside one quarter-circle rational span)
        let a2 = 5.95; // ~341 deg total (crosses 3 quarter-circle knots)
        let arc0 = Ellipse::arc(
            &k,
            &ArcDefinition {
                centre: Point3::new(0.0, 0.0, 0.0),
                axis: Vec3::new(0.0, 0.0, 1.0),
                reference: Vec3::new(1.0, 0.0, 0.0),
                radius: 20.0,
                start: a0,
                end: a1,
            },
        )
        .unwrap();
        let arc1 = Ellipse::arc(
            &k,
            &ArcDefinition {
                centre: Point3::new(0.0, 0.0, 0.0),
                axis: Vec3::new(0.0, 0.0, 1.0),
                reference: Vec3::new(1.0, 0.0, 0.0),
                radius: 20.0,
                start: a1,
                end: a2,
            },
        )
        .unwrap();
        let c0 = Curve::from(arc0);
        let c1 = Curve::from(arc1);
        let ivl0 = c0.natural_interval();
        let ivl1 = c1.natural_interval();

        let mut b = Brep::new();
        let p0 = c0.evaluate_point(&k, ivl0.min()).unwrap();
        let p1 = c0.evaluate_point(&k, ivl0.max()).unwrap();
        let p2 = c1.evaluate_point(&k, ivl1.max()).unwrap();
        let v0 = b.add_vertex(p0).unwrap();
        let v1 = b.add_vertex(p1).unwrap();
        let v2 = b.add_vertex(p2).unwrap();
        let mut wire_edge = |vs: VertexId, ve: VertexId, curve: Curve, ivl: Extent1d| {
            let e = b.add_edge(vs, ve).unwrap();
            let vu_s = b
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(vs),
                    ..Vertexuse::default()
                })
                .unwrap();
            let vu_e = b
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(ve),
                    ..Vertexuse::default()
                })
                .unwrap();
            let eu0 = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(e),
                    vertexuse: Some(vu_s),
                    orientation: OrientType::Same,
                    ..Edgeuse::default()
                })
                .unwrap();
            let eu1 = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(e),
                    vertexuse: Some(vu_e),
                    orientation: OrientType::Opposite,
                    ..Edgeuse::default()
                })
                .unwrap();
            let edge = b.edge_mut(e).unwrap();
            edge.curve = Some(curve);
            edge.interval = ivl;
            edge.edgeuses = vec![eu0, eu1];
            e
        };
        let e0 = wire_edge(v0, v1, c0, ivl0);
        let e1 = wire_edge(v1, v2, c1, ivl1);

        let want0 = (a1 - a0) / (a2 - a0);
        let want1 = (a2 - a1) / (a2 - a0);
        for start in [p0, p2] {
            let laws = FilletLaw::chain_of_radii(
                &k,
                &b,
                &[e0, e1],
                start,
                1,
                &[0.0, 0.0, 1.0, 1.0],
                &[1.0, 2.0],
            )
            .unwrap()
            .unwrap();
            assert!((laws[0].edge_map.length() - want0).abs() < 1e-11);
            assert!((laws[1].edge_map.length() - want1).abs() < 1e-11);
        }
    }

    /// `chain_of_radii` refuses a chain edge whose speed vanishes at an endpoint (since
    /// `ArcLengthMap::for_edge` cannot build a map there), and keeps speed-matched parameter
    /// shares when the law has corners (which `along_arc_length` leaves in curve parameter) so
    /// `dr/ds` stays continuous across the joint.
    #[test]
    fn chain_of_radii_refuses_zero_endpoint_speed_and_keeps_joint_slope_for_cornered_laws() {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
        use crate::topology::{Edgeuse, Vertexuse};

        let k = Kernel::default();
        let make_quad = |x0: f64, x1: f64, x2: f64| -> Curve {
            let cps = [
                Vec3::new(x0, 0.0, 0.0),
                Vec3::new(x1, 0.0, 0.0),
                Vec3::new(x2, 0.0, 0.0),
            ];
            let data = CanonicalData {
                dim: 3,
                degree: 2,
                control_points: &cps,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[3, 3],
                knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            };
            Curve::from(BSplineCurve::create_canonical(&data).unwrap())
        };
        let wire_chain = |c0: Curve, c1: Curve| -> (Brep, [EdgeId; 2], Vec3) {
            let ivl0 = c0.natural_interval();
            let ivl1 = c1.natural_interval();
            let p0 = c0.evaluate_point(&k, ivl0.min()).unwrap();
            let p1 = c0.evaluate_point(&k, ivl0.max()).unwrap();
            let p2 = c1.evaluate_point(&k, ivl1.max()).unwrap();
            let mut b = Brep::new();
            let v0 = b.add_vertex(p0).unwrap();
            let v1 = b.add_vertex(p1).unwrap();
            let v2 = b.add_vertex(p2).unwrap();
            let mut wire = |vs: VertexId, ve: VertexId, curve: Curve, ivl: Extent1d| {
                let e = b.add_edge(vs, ve).unwrap();
                let vu_s = b
                    .add_vertexuse_record(Vertexuse {
                        vertex: Some(vs),
                        ..Vertexuse::default()
                    })
                    .unwrap();
                let vu_e = b
                    .add_vertexuse_record(Vertexuse {
                        vertex: Some(ve),
                        ..Vertexuse::default()
                    })
                    .unwrap();
                let eu0 = b
                    .add_edgeuse_record(Edgeuse {
                        edge: Some(e),
                        vertexuse: Some(vu_s),
                        orientation: OrientType::Same,
                        ..Edgeuse::default()
                    })
                    .unwrap();
                let eu1 = b
                    .add_edgeuse_record(Edgeuse {
                        edge: Some(e),
                        vertexuse: Some(vu_e),
                        orientation: OrientType::Opposite,
                        ..Edgeuse::default()
                    })
                    .unwrap();
                let edge = b.edge_mut(e).unwrap();
                edge.curve = Some(curve);
                edge.interval = ivl;
                edge.edgeuses = vec![eu0, eu1];
                e
            };
            let e0 = wire(v0, v1, c0, ivl0);
            let e1 = wire(v1, v2, c1, ivl1);
            (b, [e0, e1], p0)
        };

        // 1. x(t) = 10(t + t^2) on [0, 1] has Bézier control points (0, 5, 20), length 20,
        //    speed 10 at t=0 and 30 at t=1. Two identical copies in sequence:
        let (b, [e0, e1], p0) = wire_chain(make_quad(0.0, 5.0, 20.0), make_quad(20.0, 25.0, 40.0));
        // Smooth law -> equal arc-length shares (0.5 / 0.5).
        let smooth =
            FilletLaw::chain_of_radii(&k, &b, &[e0, e1], p0, 1, &[0.0, 0.0, 1.0, 1.0], &[1.0, 2.0])
                .unwrap()
                .unwrap();
        assert!((smooth[0].edge_map.length() - 0.5).abs() < 1e-11);
        assert!((smooth[1].edge_map.length() - 0.5).abs() < 1e-11);

        // Cornered law -> speed-matched parameter shares (0.75 / 0.25), so dr/ds agrees at
        // the joint (both equal to 1/32).
        let mut cornered = FilletLaw::chain_of_radii(
            &k,
            &b,
            &[e0, e1],
            p0,
            1,
            &[0.0, 0.0, 0.1, 0.9, 1.0, 1.0],
            &[1.0, 2.0, 3.0, 4.0],
        )
        .unwrap()
        .unwrap();
        assert!((cornered[0].edge_map.length() - 0.75).abs() < 1e-11);
        assert!((cornered[1].edge_map.length() - 0.25).abs() < 1e-11);
        let ivl = Extent1d::from_raw(0.0, 1.0);
        let left = cornered[0].evaluate(1.0, &ivl, false).unwrap();
        let right = cornered[1].evaluate(0.0, &ivl, false).unwrap();
        assert!(
            (left[0] - right[0]).abs() < 1e-12,
            "joint radius mismatch: {} vs {}",
            left[0],
            right[0]
        );
        let dr_ds_left = left[1] / 30.0;
        let dr_ds_right = right[1] / 10.0;
        assert!(
            (dr_ds_left - 1.0 / 32.0).abs() < 1e-12,
            "left dr/ds = {dr_ds_left}"
        );
        assert!(
            (dr_ds_right - 1.0 / 32.0).abs() < 1e-12,
            "right dr/ds = {dr_ds_right}"
        );

        // 2. x(t) = 20 t^2 on [0, 1] has Bézier control points (0, 0, 20): positive length 20
        //    but zero speed at t = 0 -> chain_of_radii refuses with Ok(None).
        let (b_zero, [ez0, ez1], pz0) =
            wire_chain(make_quad(0.0, 0.0, 20.0), make_quad(20.0, 30.0, 40.0));
        assert!(FilletLaw::chain_of_radii(
            &k,
            &b_zero,
            &[ez0, ez1],
            pz0,
            1,
            &[0.0, 0.0, 1.0, 1.0],
            &[1.0, 2.0],
        )
        .unwrap()
        .is_none());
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
