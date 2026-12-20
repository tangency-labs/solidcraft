//! Not upstream (tangency-labs/solidcraft#15417): a face's own edge that runs along a
//! neighbour edge to the vertex the two share meets it there, at that vertex.
//!
//! Upstream: none.
//!
//! | Rust                               | Upstream |
//! |------------------------------------|----------|
//! | `contact_at_shared_vertex` (crate) | none     |
//!
//! In a coincident face pair each face's own edge curves are classified on both faces
//! ([`crate::topology::face::p3::face_intersect_breps_cached`]). On its own face an edge e
//! is intersected with itself, its end vertices and the face's edges that end at one of
//! them ([`crate::query::face::p2`]). Where e and such a neighbour a leave their common
//! vertex V tangent to each other (a face that ends in a cusp at V: the outline of the
//! material a round adds, running out along the round's contact arc), they stay within
//! the intersection tolerance of each other over a stretch far longer than the tolerance.
//! The curve/curve solve reports that stretch as a range of e on a that ends at V, and
//! as single points of e on a farther out, where the two are still within the tolerance
//! (the boss foot's round of 5.5: a range over the last 0.070 of e and a point 0.085
//! before V, the edges 1.3e-5 apart there at a tolerance of 2e-5). Inserted as upstream
//! inserts them, such a point P makes e meet a a second time: the pair's imprint puts a
//! vertex on e and on a there, and the tip of the cusp between P and V becomes a face of
//! its own between two edges within tolerance of each other all along, which the face
//! check refuses ("Face has Coincident Edges").
//!
//! The two edges already meet, at V. A solution whose stretches of the two edges, from
//! it to V, are proved within the tolerance of each other all along is part of one
//! connected contact, and V is in it: nowhere between the solution and V do the edges
//! part, so it is no second place where they meet. It is the contact the edges have at V,
//! and it is replaced by the single point at V, as the tangency witness replaces the
//! range of a face/face curve ([`super::witness`]). The face keeps its cusp, as its
//! operand has it.
//!
//! The proof is a bound over the whole stretch, never samples:
//! [`coincidence_bound`] of the curve from the solution to its end at V and the edge's
//! curve from the solution to its end at V (their Hausdorff distance, every rounding
//! included), within the intersection tolerance the solution was found at.
//!
//! The solution is kept unchanged (the classifier's own answer) whenever the rule does
//! not apply or cannot decide:
//! - the classification names no own edge (only
//!   [`crate::query::face::p2::curve_on_classify_mut_with_seams_and_own_edge`] sets one);
//! - the solution is not a point or a range of the curve on an edge, the edge is the own
//!   edge or a seam, or the two edges are not in one B-rep;
//! - the two edges share no end vertex, or none the classification met;
//! - the classified interval or the edge's does not end at the vertex at exactly one of
//!   its ends (a closed edge);
//! - the solution is within the vertex's tolerance of the vertex on both curves already,
//!   at either of the shared vertices the classification met;
//! - the pair of curves has no certain bound, or the bound is past the tolerance;
//! - the stretches to both of two shared vertices are proved (two edges within the
//!   tolerance of each other from end to end: a contact at one vertex does not account
//!   for the other).
//!
//! Deviations: not upstream.

use super::p1::CurveClassification;
use crate::boolean::api_brep::coincidence_bound;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::extent1d::Extent1d;
use crate::geom::solution_array::{Solution, SolutionEnd, SolutionType};
use crate::geom::vector3d::Point3;
use crate::intersect::curve_class::p9::BoundaryEdge;
use crate::intersect::point_class::{ClassGeometry, ClassObject};
use crate::kernel::Kernel;
use crate::math::{max2, min2};
use crate::topology::VertexId;

/// The end of `interval` at which `curve` is within `tolerance` of `point`; `None` where
/// neither end or both ends are.
fn end_at(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    point: Point3,
    tolerance: f64,
) -> Result<Option<f64>> {
    let at = |t: f64| -> Result<bool> {
        Ok((curve.evaluate_point(k, t)? - point).length() <= tolerance)
    };
    Ok(match (at(interval.min())?, at(interval.max())?) {
        (true, false) => Some(interval.min()),
        (false, true) => Some(interval.max()),
        _ => None,
    })
}

/// The contact at the shared vertex (see the module docs): `Some` single-value solution
/// that replaces `solution` (a point or a range of the classified curve `source`, handle
/// `source_handle`, the curve of the classification's own edge, on `edge`), `None` to keep
/// it. `tolerance` is the intersection tolerance the solution was found at.
///
/// # Errors
///
/// Those of the curves' evaluations and of the topology reads.
#[allow(clippy::too_many_arguments)]
pub(crate) fn contact_at_shared_vertex<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    source: &Curve,
    source_handle: O,
    edge: &BoundaryEdge<O>,
    solution: &Solution<O>,
    tolerance: f64,
) -> Result<Option<Solution<O>>> {
    if edge.seam.is_some() {
        return Ok(None);
    }
    let ends = match solution.solution_type {
        SolutionType::SingleValue => [solution.start, solution.start],
        SolutionType::RangeOfValues => [solution.start, solution.end],
        _ => return Ok(None),
    };
    let Some(own) = cc.own_edge else {
        return Ok(None);
    };
    if own == edge.edge {
        return Ok(None);
    }
    // which parameter is the curve's and which the edge's
    let (ci, ei) = match (solution.objects.first(), solution.objects.get(1)) {
        (Some(&Some(s)), Some(&Some(t))) if s == source_handle && t == edge.curve => (0, 1),
        (Some(&Some(t)), Some(&Some(s))) if s == source_handle && t == edge.curve => (1, 0),
        _ => return Ok(None),
    };
    let Some(target) = geometry.curve(edge.curve) else {
        return Ok(None);
    };
    if core::ptr::eq(target, source) {
        return Ok(None);
    }

    // 1. the topology: the two edges of one B-rep, and the end vertices they share
    let Some((brep, EntityRef::Edge(own_e))) = geometry.topology_entity(own) else {
        return Ok(None);
    };
    let Some((edge_brep, EntityRef::Edge(e))) = geometry.topology_entity(edge.edge) else {
        return Ok(None);
    };
    if !core::ptr::eq(brep, edge_brep) || own_e == e {
        return Ok(None);
    }
    let (own_start, own_end) = crate::topology::edge::start_end_vertices(brep, own_e)?;
    let (start, end) = crate::topology::edge::start_end_vertices(brep, e)?;
    let mut shared: Vec<VertexId> = Vec::new();
    for v in [own_start, own_end].into_iter().flatten() {
        if (start == Some(v) || end == Some(v)) && !shared.contains(&v) {
            shared.push(v);
        }
    }

    // 2. the solution's extent on the curve and on the edge
    let [first, second] = ends;
    let (c0, c1) = (first.param(ci)?, second.param(ci)?);
    let (e0, e1) = (first.param(ei)?, second.param(ei)?);
    let source_interval = cc.interval();

    // 3. the proof, for each shared vertex the classification met: from the solution to
    // the vertex, the two stretches within the tolerance of each other all along
    let mut contact: Option<SolutionEnd> = None;
    for v in shared {
        let Some(handle) = geometry.topology_handle_in(brep, EntityRef::Vertex(v)) else {
            continue;
        };
        let met = cc.intervals().iter().any(|ivl| {
            [&ivl.start, &ivl.end]
                .iter()
                .any(|p| p.vertex_object() == Some(handle))
        });
        if !met {
            continue;
        }
        let record = brep.vertex(v)?;
        let (point, tol_v) = (record.point, record.tolerance);
        let Some(c_v) = end_at(k, source, &source_interval, point, tol_v)? else {
            continue;
        };
        let Some(e_v) = end_at(k, target, &edge.interval, point, tol_v)? else {
            continue;
        };
        // a solution at the vertex already is the classifier's own contact there: it is
        // kept as it is, also where the edges share a second vertex the stretch to which
        // is proved too (the contact is at this vertex, not moved to the other)
        let mut at_vertex = true;
        for (c, e) in [(c0, e0), (c1, e1)] {
            at_vertex = at_vertex
                && (source.evaluate_point(k, c)? - point).length() <= tol_v
                && (target.evaluate_point(k, e)? - point).length() <= tol_v;
        }
        if at_vertex {
            return Ok(None);
        }
        let stretch_c = Extent1d::from_min_max(min2(min2(c0, c1), c_v), max2(max2(c0, c1), c_v));
        let stretch_e = Extent1d::from_min_max(min2(min2(e0, e1), e_v), max2(max2(e0, e1), e_v));
        let Some(bound) = coincidence_bound(source, &stretch_c, target, &stretch_e) else {
            continue;
        };
        // (a NaN bound or tolerance proves nothing)
        let proved = bound <= tolerance;
        if !proved {
            continue;
        }
        if contact.is_some() {
            // both shared vertices: the edges run together from end to end
            return Ok(None);
        }
        let mut at_v = first;
        *at_v.param_mut(ci)? = c_v;
        *at_v.param_mut(ei)? = e_v;
        at_v.solution_value =
            (source.evaluate_point(k, c_v)? - target.evaluate_point(k, e_v)?).length();
        contact = Some(at_v);
    }
    let Some(contact) = contact else {
        return Ok(None);
    };

    let mut point = *solution;
    point.solution_type = SolutionType::SingleValue;
    point.start = contact;
    point.end = contact;
    Ok(Some(point))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::curve::curve::CurveKind;
    use crate::intersect::point_class::PointClassType;
    use crate::topology::face::p3::{IntersectObject, IntersectObjects};
    use crate::topology::{edge, Brep, EdgeId};

    /// MEASURED on the fixture (the curve/curve solve of the classification, at the
    /// tolerance 2e-5): the single point of e on the arc, as (e's parameter, the arc's).
    const POINT: (f64, f64) = (7.853_536_036_948_291, 71.822_433_697_331_48);
    /// MEASURED likewise: the two ends of the range of e on the arc, the second at V.
    const RANGE: [(f64, f64); 2] = [
        (7.867_771_854_000_501, 71.808_920_169_288_4),
        (7.938_051_393_043_888, 71.742_213_287_514_97),
    ];

    /// The material the boss foot's G2 round of 5.5 adds (tangency-labs/solidcraft#15417),
    /// read with every fix on: its top face, in z = 0, ends in a cusp between its outline
    /// e (a B-spline) and the round's contact arc on the boss.
    fn fill(k: &mut Kernel) -> Brep {
        use crate::geom::attribute::AttributeStore;
        use crate::topology::api_files::read_brep_from_file;
        use crate::topology::brep::p10::TopologyEnv;
        use crate::topology::topology::NotifyRecords;
        let bytes: &[u8] = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/g2_band_outline_fill_5_5.smb"
        ));
        let fresh = Brep::new();
        let mut store = AttributeStore::new();
        let mut records = NotifyRecords::new();
        let key_of = |e| fresh.owner_identity(e);
        let mut env = TopologyEnv {
            all_attributes: &[],
            attributes: &mut store,
            key_of: &key_of,
            records: &mut records,
            next_key: 1 << 50,
        };
        let mut b = read_brep_from_file(k, Some(bytes.to_vec()), false, false, &mut env).unwrap();
        b.refresh_cached_topology();
        b
    }

    /// The cusp of the top face: e, the arc, and the vertex V they share, at the end of
    /// e's interval.
    fn cusp(k: &Kernel, b: &Brep) -> (EdgeId, EdgeId, VertexId) {
        let in_top = |e: EdgeId| {
            let (s, t) = edge::start_end_vertices(b, e).unwrap();
            [s, t]
                .into_iter()
                .all(|v| v.is_some_and(|v| b.vertex(v).unwrap().point.z.abs() <= 1e-9))
        };
        let edges = crate::topology::brep::p1::edges(b, None).unwrap();
        let of_kind = |spline: bool| -> Vec<EdgeId> {
            edges
                .iter()
                .copied()
                .filter(|&e| {
                    let kind = edge::curve(b, e).unwrap().unwrap().kind();
                    in_top(e)
                        && match kind {
                            CurveKind::BSpline(_) => spline,
                            CurveKind::Ellipse(_) => !spline,
                            _ => false,
                        }
                })
                .collect()
        };
        let splines = of_kind(true);
        assert_eq!(splines.len(), 1, "the outline e");
        let e = splines.first().copied().unwrap();
        let end = edge::curve(b, e)
            .unwrap()
            .unwrap()
            .evaluate_point(k, edge::interval(b, e).unwrap().max())
            .unwrap();
        let (s, t) = edge::start_end_vertices(b, e).unwrap();
        let v = [s, t]
            .into_iter()
            .flatten()
            .find(|&v| (b.vertex(v).unwrap().point - end).length() <= 1e-5)
            .unwrap();
        let arcs: Vec<EdgeId> = of_kind(false)
            .into_iter()
            .filter(|&a| {
                let (s, t) = edge::start_end_vertices(b, a).unwrap();
                s == Some(v) || t == Some(v)
            })
            .collect();
        assert_eq!(arcs.len(), 1, "the contact arc");
        (e, arcs.first().copied().unwrap(), v)
    }

    /// A solution of e on the arc: a point for one pair of parameters, a range for two.
    fn solution(arc: EdgeId, ends: &[(f64, f64)]) -> Solution<IntersectObject> {
        let mut sol = Solution::new();
        sol.solution_type = if ends.len() == 1 {
            SolutionType::SingleValue
        } else {
            SolutionType::RangeOfValues
        };
        sol.num_variables = 2;
        sol.num_objects = 2;
        *sol.objects.get_mut(0).unwrap() = Some(IntersectObject::Curve(0));
        *sol.objects.get_mut(1).unwrap() = Some(IntersectObject::EdgeCurve(arc, false));
        let first = ends.first().copied().unwrap();
        let last = ends.last().copied().unwrap();
        *sol.start.param_mut(0).unwrap() = first.0;
        *sol.start.param_mut(1).unwrap() = first.1;
        if ends.len() > 1 {
            *sol.end.param_mut(0).unwrap() = last.0;
            *sol.end.param_mut(1).unwrap() = last.1;
        }
        sol
    }

    /// What the rule makes of `ends` (see [`solution`]) at `tolerance`, for the
    /// classification of e's curve on its own face: naming e as its own edge or not
    /// (`own`), having met V or not (`met`).
    fn contact(
        ends: &[(f64, f64)],
        tolerance: f64,
        own: bool,
        met: bool,
    ) -> Option<Solution<IntersectObject>> {
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let b = fill(&mut k);
        let (e, arc, v) = cusp(&k, &b);
        // (the classification's curve is a copy of the edge's, as the face pair makes it)
        let curves = [edge::curve(&b, e).unwrap().unwrap().clone()];
        let none: [Option<Curve>; 1] = [None];
        let geometry = IntersectObjects {
            b: &b,
            other: &b,
            side: false,
            curves_3d: &curves,
            uv1: &none,
            uv2: &none,
        };
        let handle = IntersectObject::Curve(0);
        let mut cc = CurveClassification::with_curve_interval(
            &k,
            handle,
            edge::interval(&b, e).unwrap(),
            edge::tolerance(&b, e).unwrap(),
        );
        if own {
            cc.set_own_edge(Some(IntersectObject::Topology(EntityRef::Edge(e), false)));
        }
        if met {
            cc.at_mut(0).unwrap().end.set_class_object(
                PointClassType::Vertex,
                Some(IntersectObject::Topology(EntityRef::Vertex(v), false)),
            );
        }
        let boundary = BoundaryEdge {
            edge: IntersectObject::Topology(EntityRef::Edge(arc), false),
            curve: IntersectObject::EdgeCurve(arc, false),
            interval: edge::interval(&b, arc).unwrap(),
            zone_tol_3d: edge::tolerance(&b, arc).unwrap(),
            face_gap: None,
            seam: None,
        };
        let source = curves.first().unwrap();
        let out = contact_at_shared_vertex(
            &k,
            &geometry,
            &cc,
            source,
            handle,
            &boundary,
            &solution(arc, ends),
            tolerance,
        )
        .unwrap();
        if let Some(point) = &out {
            // the single point at V: the end of e's interval and the start of the arc's
            assert_eq!(point.solution_type, SolutionType::SingleValue);
            let at_v = RANGE.last().copied().unwrap();
            for end in [&point.start, &point.end] {
                assert!((end.param(0).unwrap() - at_v.0).abs() <= 1e-12);
                assert!((end.param(1).unwrap() - at_v.1).abs() <= 1e-12);
                assert!(end.solution_value <= b.vertex(v).unwrap().tolerance);
            }
        }
        out
    }

    /// The point and the range the solve reports along the cusp, at its tolerance 2e-5,
    /// are the contact e and the arc have at V (MEASURED bounds of the stretches to V:
    /// 1.3182e-5 from the point, 6.2806e-6 over the range).
    #[test]
    fn a_point_and_a_range_of_the_run_to_the_shared_vertex_are_its_contact() {
        assert!(contact(&[POINT], 2e-5, true, true).is_some());
        assert!(contact(&RANGE, 2e-5, true, true).is_some());
    }

    /// The proof is the bound, at the tolerance the solution was found at: just above
    /// the MEASURED bound of each stretch the solution is the contact at V, just below
    /// it the classifier's answer stands. A point of e 1 mm before V, where the two edges
    /// have long parted, is kept at any tolerance near the classifier's.
    #[test]
    fn a_run_not_proved_within_the_tolerance_is_kept() {
        assert!(contact(&[POINT], 1.32e-5, true, true).is_some());
        assert!(contact(&[POINT], 1.31e-5, true, true).is_none());
        assert!(contact(&RANGE, 6.3e-6, true, true).is_some());
        assert!(contact(&RANGE, 6.2e-6, true, true).is_none());
        let at_v = RANGE.last().copied().unwrap();
        let parted = (at_v.0 - 1.0, at_v.1 + 0.95);
        assert!(contact(&[parted], 2e-5, true, true).is_none());
        assert!(contact(&[parted], 1e-3, true, true).is_none());
    }

    /// The rule is for a face's own edge only, at a vertex the classification met; a
    /// solution at the vertex already is left as the classifier found it.
    #[test]
    fn the_rule_needs_the_own_edge_and_the_vertex_met() {
        for ends in [&[POINT][..], &RANGE[..]] {
            assert!(contact(ends, 2e-5, false, true).is_none(), "no own edge");
            assert!(contact(ends, 2e-5, true, false).is_none(), "V not met");
        }
        let at_v = RANGE.last().copied().unwrap();
        assert!(contact(&[at_v], 2e-5, true, true).is_none());
    }

    /// The edge of `f` from `v1` to `v2`, either way round.
    fn edge_between(b: &Brep, f: crate::topology::FaceId, v1: VertexId, v2: VertexId) -> EdgeId {
        crate::topology::face::p4::edges(b, f, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                let (s, t) = edge::start_end_vertices(b, e).unwrap();
                (s, t) == (Some(v1), Some(v2)) || (s, t) == (Some(v2), Some(v1))
            })
            .unwrap()
    }

    /// Two edges of one face that share both end vertices and lie on each other from end
    /// to end (a box face's edge from v1 to v2 laid onto the edge from v0 to v1, its end
    /// at v2 re-pointed to v0). The stretch from a solution at either shared vertex to the
    /// other is proved (the curves are the same), yet the solution stays where the
    /// classifier found it: it is not moved to the other vertex.
    #[test]
    fn a_solution_at_either_of_two_shared_vertices_is_kept() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 2.0, 3.0, 4.0).unwrap();
        let f = b.faces().ids().next().unwrap();
        let vs = crate::topology::face::p4::vertices(&b, f, None, false, None).unwrap();
        let (v0, v1, v2) = (vs[0], vs[1], vs[2]);
        let own = edge_between(&b, f, v0, v1);
        let other = edge_between(&b, f, v1, v2);
        let (curve, interval) = {
            let e = b.edge(own).unwrap();
            (e.curve.clone(), e.interval)
        };
        {
            let e = b.edge_mut(other).unwrap();
            e.curve = curve;
            e.interval = interval;
        }
        for eu in edge::edgeuses(&b, other, None, None).unwrap() {
            let vu = crate::topology::edgeuse::p1::vertexuse(&b, eu)
                .unwrap()
                .unwrap();
            if b.vertexuse(vu).unwrap().vertex == Some(v2) {
                b.vertexuse_mut(vu).unwrap().vertex = Some(v0);
            }
        }
        let (s, t) = edge::start_end_vertices(&b, other).unwrap();
        assert!((s, t) == (Some(v0), Some(v1)) || (s, t) == (Some(v1), Some(v0)));

        let curves = [edge::curve(&b, own).unwrap().unwrap().clone()];
        let none: [Option<Curve>; 1] = [None];
        let geometry = IntersectObjects {
            b: &b,
            other: &b,
            side: false,
            curves_3d: &curves,
            uv1: &none,
            uv2: &none,
        };
        let source = curves.first().unwrap();
        let target = edge::curve(&b, other).unwrap().unwrap();
        let tolerance = 1e-5;
        // the whole of the two edges is within the tolerance of each other: a stretch
        // from one shared vertex to the other is proved
        let bound = coincidence_bound(source, &interval, target, &interval).unwrap();
        assert!(bound <= tolerance, "{bound}");

        let handle = IntersectObject::Curve(0);
        let mut cc = CurveClassification::with_curve_interval(&k, handle, interval, tolerance);
        cc.set_own_edge(Some(IntersectObject::Topology(EntityRef::Edge(own), false)));
        let ivl = cc.at_mut(0).unwrap();
        for (end, v) in [(&mut ivl.start, v0), (&mut ivl.end, v1)] {
            end.set_class_object(
                PointClassType::Vertex,
                Some(IntersectObject::Topology(EntityRef::Vertex(v), false)),
            );
        }
        let boundary = BoundaryEdge {
            edge: IntersectObject::Topology(EntityRef::Edge(other), false),
            curve: IntersectObject::EdgeCurve(other, false),
            interval,
            zone_tol_3d: edge::tolerance(&b, other).unwrap(),
            face_gap: None,
            seam: None,
        };
        for v in [v0, v1] {
            let record = b.vertex(v).unwrap();
            let t = end_at(&k, source, &interval, record.point, record.tolerance)
                .unwrap()
                .unwrap();
            // the same curve and interval: the same parameter on both
            let out = contact_at_shared_vertex(
                &k,
                &geometry,
                &cc,
                source,
                handle,
                &boundary,
                &solution(other, &[(t, t)]),
                tolerance,
            )
            .unwrap();
            assert!(out.is_none(), "the solution at {v:?} is kept");
        }
    }
}
