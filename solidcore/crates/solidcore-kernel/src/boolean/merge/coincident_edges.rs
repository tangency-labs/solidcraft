//! Not upstream: relating the unrelated edges of a coincident face pair that join the same
//! related vertices and whose curves are certified to lie within the edges' tolerance of each
//! other over their whole length.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust                        | Upstream |
//! |-----------------------------|----------|
//! | [`relate_coincident_edges`] | none     |
//! | [`certified_line_gap`]      | none     |
//!
//! `SmMerge::FixFoundFaceCoincidence` merges the faces of two coincident surfaces with
//! `MergeCoincidentSurfaces`, which imprints every unrelated edge of one face onto the other.
//! An edge of one operand and an edge of the other that join the same two related vertices
//! and run within tolerance of each other between them are one edge of the result. When the
//! intersection left them unrelated (a near-tangent arc that grazes a box face along a line
//! piece, #16640: the arc piece and the line piece meet at both vertices), the imprint copies
//! each onto the other face as a second edge between the same two vertices, a zero-area face
//! between the two copies on each side. Those coincident slivers keep the result from
//! closing. Relating the two edges first, as the vertices at both of their ends already are,
//! leaves the imprint nothing to copy.
//!
//! Shared ends are not enough: two arcs that bow apart can join the same two vertices. The
//! relation is made only when [`certified_line_gap`] bounds the Hausdorff distance of the two
//! curves over the edges' intervals, every rounding included, by the larger edge tolerance.
//! The bound needs one of the two curves to be a line; a pair of other kinds is left to the
//! imprint, as before. The bound is a certificate in code ([`certified_line_gap`]); its
//! proof is in that function's doc comment. A pair whose curves bow apart by more than the
//! tolerance is refused and imprinted as before (the `boolean_api` test
//! `relating_coincident_edges_needs_their_curves_within_tolerance`).
//!
//! #16640's guard (`proto_topology::p2`, an edge-to-edge definition whose ends lie farther
//! apart than every tolerance makes no relation of its own) is about a stretch that ends on
//! no vertex. This relation needs a related vertex at both ends of both edges, so that case
//! never reaches it.
//!
//! Deviations: none (no upstream counterpart).

use crate::boolean::topology_intersector::p1::Relations;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::math::Point3;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::gamma;
use crate::query::faces_continue::outward_orientation;
use crate::query::same_surface::{same_surface, Analytic};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, Brep, EdgeId, FaceId, VertexId};

/// Certified surface coincidence of two analytic faces (planes via [`same_surface`], quadrics via
/// `same_analytic_surface`). Unlike [`crate::boolean::merge::p1::faces_coincide`], returns `false`
/// when either surface is missing, their kinds differ, or the comparison is undecided.
pub(crate) fn same_analytic_faces_coincide(
    k: &crate::Kernel,
    brep_a: &Brep,
    fa: FaceId,
    brep_b: &Brep,
    fb: FaceId,
) -> Result<bool> {
    let (Some(sa), Some(sb)) = (
        brep_a.face(fa)?.surface.as_ref(),
        brep_b.face(fb)?.surface.as_ref(),
    ) else {
        return Ok(false);
    };
    let (tol, region) =
        crate::query::face::p1::surface_comparison_extent(k, brep_a, fa, brep_b, fb)?;
    let reach = region.size().length();
    if !(tol.is_finite() && tol >= 0.0 && reach.is_finite() && reach > 0.0) {
        return Ok(false);
    }
    match (sa.kind(), sb.kind()) {
        (SurfaceKind::Plane(p), SurfaceKind::Plane(q)) => {
            let (pp, qp) = (p.position(), q.position());
            let np = pp.x_axis().cross(pp.y_axis());
            let nq = qp.x_axis().cross(qp.y_axis());
            match same_surface(
                &Analytic::Plane {
                    point: pp.origin(),
                    normal: np,
                },
                &Analytic::Plane {
                    point: qp.origin(),
                    normal: nq,
                },
                tol,
                &region,
            ) {
                Ok(yes) => Ok(yes),
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Err(_) => Ok(false),
            }
        }
        _ => Ok(sa.same_analytic_surface(sb, tol, &region) == Some(true)),
    }
}

/// Whether `fa` and `fb` in one B-rep are distinct back-to-back slit faces: coincident planar
/// faces whose outward normals point in opposite directions.
pub(crate) fn faces_back_to_back_coincident(
    k: &crate::Kernel,
    b: &Brep,
    fa: FaceId,
    fb: FaceId,
) -> Result<bool> {
    if fa == fb || !same_analytic_faces_coincide(k, b, fa, b, fb)? {
        return Ok(false);
    }
    let (Some(sa), Some(sb)) = (b.face(fa)?.surface.as_ref(), b.face(fb)?.surface.as_ref()) else {
        return Ok(false);
    };
    let (SurfaceKind::Plane(p), SurfaceKind::Plane(q)) = (sa.kind(), sb.kind()) else {
        return Ok(false);
    };
    let (pp, qp) = (p.position(), q.position());
    let np = pp.x_axis().cross(pp.y_axis());
    let nq = qp.x_axis().cross(qp.y_axis());
    let sign = |o: Option<OrientType>| match o {
        Some(OrientType::Same) => Some(1.0),
        Some(OrientType::Opposite) => Some(-1.0),
        _ => None,
    };
    Ok(
        match (
            sign(outward_orientation(b, fa)?),
            sign(outward_orientation(b, fb)?),
        ) {
            (Some(a), Some(c)) => np.dot(nq) * a * c < 0.0,
            _ => false,
        },
    )
}

/// Whether `face` in `b` has a distinct back-to-back coincident planar sibling face in `b`.
pub(crate) fn face_has_back_to_back_sibling(
    k: &crate::Kernel,
    b: &Brep,
    face: FaceId,
) -> Result<bool> {
    if !matches!(
        b.face(face)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Plane(_))
    ) {
        return Ok(false);
    }
    for &other in b.face_list() {
        if other != face
            && matches!(
                b.face(other)?.surface.as_ref().map(Surface::kind),
                Some(SurfaceKind::Plane(_))
            )
            && faces_back_to_back_coincident(k, b, face, other)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `face` or `other_face` is one side of a zero-width slit in its own B-rep.
fn beside_slit(
    k: &crate::Kernel,
    primary: &Brep,
    face: FaceId,
    other: &Brep,
    other_face: FaceId,
) -> Result<bool> {
    Ok(face_has_back_to_back_sibling(k, primary, face)?
        || face_has_back_to_back_sibling(k, other, other_face)?)
}

/// The two end vertices of an edge, `None` for an edge without both or a closed edge.
fn ends(b: &Brep, e: EdgeId) -> Result<Option<(VertexId, VertexId)>> {
    let vs = edge::vertices(b, e, None)?;
    Ok(match vs.as_slice() {
        [Some(a), Some(z)] if a != z => Some((*a, *z)),
        _ => None,
    })
}

/// Relates each edge of `face` (primary) to the one edge of `other_face` that joins the
/// vertices related to its ends, when [`certified_line_gap`] proves the two curves within the
/// larger of the two edge tolerances of each other (module docs). An edge related already to an
/// edge of the other face is left alone, and so is an edge with more than one such partner. An
/// edge related to an edge outside the other face that joins the same two vertices counts as
/// unrelated: that operand has two edges at one place, and the relation moves to the edge the
/// coincident pair shares, under the same gap test; the edge outside is left unrelated. Returns
/// how many pairs were related.
///
/// # Errors
///
/// Those of the topology walks and of [`Relations::relate_edges`].
pub fn relate_coincident_edges(
    primary: &mut Brep,
    other: &mut Brep,
    face: FaceId,
    other_face: FaceId,
    relations: &mut Relations,
) -> Result<usize> {
    relate_coincident_edges_with_kernel(
        &crate::Kernel::default(),
        primary,
        other,
        face,
        other_face,
        relations,
    )
}

/// [`relate_coincident_edges`] using the caller's [`crate::Kernel`] settings for surface
/// coincidence checks.
///
/// # Errors
///
/// Those of [`relate_coincident_edges`].
pub(crate) fn relate_coincident_edges_with_kernel(
    k: &crate::Kernel,
    primary: &mut Brep,
    other: &mut Brep,
    face: FaceId,
    other_face: FaceId,
    relations: &mut Relations,
) -> Result<usize> {
    let mut related = 0;
    // (each edge once, in id order: a loop walk lists an edge twice when both its uses
    // bound the face, not always next to each other)
    let mut edges = face_edges(primary, face)?;
    edges.sort_unstable();
    edges.dedup();
    let mut other_edges = face_edges(other, other_face)?;
    other_edges.sort_unstable();
    other_edges.dedup();
    // An other edge related here is skipped by every later primary edge, so of two primary
    // edges with the same unique partner, the first in this order is related.
    for &pe in &edges {
        let Some((a, z)) = ends(primary, pe)? else {
            continue;
        };
        let (Some(oa), Some(oz)) = (relations.vertices.other(a), relations.vertices.other(z))
        else {
            continue;
        };
        // An edge's relation stands, unless it is to an edge outside the other face that
        // joins the same two vertices: a second edge at this place (moved below).
        if let Some(mate) = relations.edges.other(pe) {
            if other_edges.binary_search(&mate).is_ok() || !joins(ends(other, mate)?, (oa, oz)) {
                continue;
            }
            // Do not steal a mate that already borders a face of `other` coincident with `face`
            // (e.g. two back-to-back slit faces sharing the same geometric edge).
            let mut mate_coincident = false;
            for mf in edge::faces(other, mate, None)? {
                if same_analytic_faces_coincide(k, primary, face, other, mf)?
                    && beside_slit(k, primary, face, other, other_face)?
                {
                    mate_coincident = true;
                    break;
                }
            }
            if mate_coincident {
                continue;
            }
        }
        let mut found = None;
        let mut count = 0;
        for &oe in &other_edges {
            if found == Some(oe) || !joins(ends(other, oe)?, (oa, oz)) {
                continue;
            }
            // A related edge is a partner only as a second edge at this place, and only when
            // its curve is certified on `pe`'s: one that bows away is no partner and leaves an
            // unrelated partner unique, as it did before.
            if let Some(mate) = relations.edges.primary(oe) {
                if edges.binary_search(&mate).is_ok()
                    || !joins(ends(primary, mate)?, (a, z))
                    || !within(primary, pe, other, oe, (oa, oz))?
                {
                    continue;
                }
                // Do not steal `oe` from an edge `mate` whose own face is already coincident with
                // `other_face` (prevents ping-pong across back-to-back slit faces).
                let mut mate_coincident = false;
                for mf in edge::faces(primary, mate, None)? {
                    if same_analytic_faces_coincide(k, primary, mf, other, other_face)?
                        && beside_slit(k, primary, face, other, other_face)?
                    {
                        mate_coincident = true;
                        break;
                    }
                }
                if mate_coincident {
                    continue;
                }
            }
            count += 1;
            found = Some(oe);
        }
        let (1, Some(oe)) = (count, found) else {
            continue;
        };
        if !within(primary, pe, other, oe, (oa, oz))? {
            continue;
        }
        // A relation to a second edge at this place (a trough tangent to the bottom plane has
        // the edge between the trough's two faces and the edge between the bottom's two faces
        // on the line where they touch, #24090) moves to the edge the coincident pair shares;
        // the second edge keeps none. The gap above is read against tolerances that relation
        // may have raised to the second edge's: both edges join the same two vertices, so that
        // is the tolerance the place already has.
        relations.edges.forget(pe);
        if let Some(mate) = relations.edges.primary(oe) {
            relations.edges.forget(mate);
        }
        relations.relate_edges(primary, pe, other, oe)?;
        related += 1;
    }
    Ok(related)
}

/// Whether [`certified_line_gap`] proves the curves of `pe` and `oe`, whose ends meet the
/// vertices `(oa, oz)` related to `pe`'s, within the larger of the two edge tolerances of each
/// other. A pair without curves, without a bound or with a NaN tolerance is not.
fn within(
    primary: &Brep,
    pe: EdgeId,
    other: &Brep,
    oe: EdgeId,
    (oa, oz): (VertexId, VertexId),
) -> Result<bool> {
    let reversed = ends(other, oe)? == Some((oz, oa));
    let (Some(pc), Some(oc)) = (edge::curve(primary, pe)?, edge::curve(other, oe)?) else {
        return Ok(false);
    };
    let (p_rec, o_rec) = (primary.edge(pe)?, other.edge(oe)?);
    let tol = p_rec.tolerance.max(o_rec.tolerance);
    let Some(gap) = certified_line_gap(pc, &p_rec.interval, oc, &o_rec.interval, reversed) else {
        return Ok(false);
    };
    // a NaN tolerance relates nothing
    Ok(!tol.is_nan() && gap <= tol)
}

/// Whether an edge's end vertices `e` are `(a, z)` in either order.
fn joins(e: Option<(VertexId, VertexId)>, (a, z): (VertexId, VertexId)) -> bool {
    e == Some((a, z)) || e == Some((z, a))
}

/// How far the convex hull of `hull` (each point with its coordinate error) reaches from the
/// segment between two points (likewise), every rounding included; `None` for a segment of
/// zero length and for numbers not finite. The distance to a segment is convex, so its largest
/// value over the hull is at one of the points.
fn hull_from_segment(hull: &[(Point3, f64)], segment: [(Point3, f64); 2]) -> Option<f64> {
    let [(s0, e0), (s1, e1)] = segment;
    let size = |p: Point3| p.x.abs().max(p.y.abs()).max(p.z.abs());
    let e_seg = e0.max(e1);
    let v = s1 - s0;
    let vv = v.dot(v);
    if vv.is_nan() || vv <= 0.0 || hull.is_empty() {
        return None;
    }
    let mut d1 = 0.0_f64;
    for &(h, e) in hull {
        let t = ((h - s0).dot(v) / vv).clamp(0.0, 1.0);
        let foot = s0 + v * t;
        // the computed foot is a point of the true segment to within the segment's error and
        // the rounding of its four operations on coordinates of size `m`
        let m = size(s0).max(size(s1)).max(size(h));
        let d = (h.distance(foot) + 2.0 * (e + e_seg) + 2.0 * gamma(8) * m) * (1.0 + gamma(4));
        if !d.is_finite() {
            return None;
        }
        d1 = d1.max(d);
    }
    Some(d1)
}

/// A bound on how far `a` over `ia` parts from `b` over `ib`, every rounding included: every point
/// of the one that is not a line lies within it of the other. That bounds the line's points too
/// only where the two stretches' ends lie by each other. `None` for a pair with no bound.
///
/// Two curves are bounded by [`coincidence_bound`] or through the chord of either, whichever is
/// less: each point of the one is within `d1` of the other's chord, and each point of that chord
/// within `d2` of the other, whose projection onto the chord runs from end to end, so `d1 + d2`
/// bounds the pair. That is what a straight edge written as a spline needs.
///
/// [`coincidence_bound`]: crate::boolean::api_brep::coincidence_bound
pub(crate) fn certified_parting(a: &Curve, ia: &Extent1d, b: &Curve, ib: &Extent1d) -> Option<f64> {
    let whole = crate::boolean::api_brep::coincidence_bound;
    let (ha, hb) = (a.piece_hull_points(ia), b.piece_hull_points(ib));
    let through_chord = |curve: &[(Point3, f64)], other: &[(Point3, f64)]| {
        let chord = [*other.first()?, *other.last()?];
        let (d1, d2) = (
            hull_from_segment(curve, chord)?,
            hull_from_segment(other, chord)?,
        );
        Some((d1 + d2) * (1.0 + gamma(1)))
    };
    let lines = [a, b].map(|c| matches!(c.kind(), CurveKind::Line(_)));
    match (lines, ha, hb) {
        // (a line is its own chord)
        ([true, _], Some(ha), Some(hb)) => {
            hull_from_segment(&hb, <[(Point3, f64); 2]>::try_from(ha).ok()?)
        }
        ([_, true], Some(ha), Some(hb)) => {
            hull_from_segment(&ha, <[(Point3, f64); 2]>::try_from(hb).ok()?)
        }
        ([false, false], Some(ha), Some(hb)) => [
            whole(a, ia, b, ib),
            through_chord(&ha, &hb),
            through_chord(&hb, &ha),
        ]
        .into_iter()
        .flatten()
        .reduce(f64::min),
        ([false, false], ..) => whole(a, ia, b, ib),
        _ => None,
    }
}

/// A bound `d` on the Hausdorff distance between `a` over `ia` and `b` over `ib`, every
/// rounding included, when one of them is a line; `reversed` when `a`'s start meets `b`'s
/// end. `None` when neither is a line, when the other has no certain hull
/// ([`Curve::piece_hull_points`]), for a segment of zero length, and for numbers not finite.
///
/// Proof. Let `S = [s0, s1]` be the line's segment and `h_i` the hull points of the other
/// curve `B` (each with its coordinate error `e_i`; `B` lies in their convex hull, its ends
/// are the first and last). The distance to the convex set `S` is convex, so every point of
/// `B` is within `d1 = max_i dist(h_i, S)` of `S` (each computed distance widened by the
/// points' errors and the rounding of the foot and the norm). Every point `q` of `S`: let
/// `τ` be the parameter of the projection onto the line, continuous along `B`. If `τ(q)`
/// lies between `τ` of `B`'s two ends, some point of `B` projects onto `q` and is within its
/// distance to the line, at most `d1`, of `q`. Otherwise `q` lies between an end of `S` and
/// the projection of the end of `B` that meets it, at most the gap `g` between those two
/// ends from that end of `S`, so within `2 g` of that end of `B`. Hence `d1 + 2 g` bounds both
/// directions.
#[must_use]
pub fn certified_line_gap(
    a: &Curve,
    ia: &Extent1d,
    b: &Curve,
    ib: &Extent1d,
    reversed: bool,
) -> Option<f64> {
    let ((line, il), (curve, ic)) = if matches!(a.kind(), CurveKind::Line(_)) {
        ((a, ia), (b, ib))
    } else if matches!(b.kind(), CurveKind::Line(_)) {
        ((b, ib), (a, ia))
    } else {
        return None;
    };
    let segment = <[(Point3, f64); 2]>::try_from(line.piece_hull_points(il)?).ok()?;
    let [(s0, e0), (s1, e1)] = segment;
    let hull = curve.piece_hull_points(ic)?;
    let (first, last) = (hull.first()?, hull.last()?);
    let d1 = hull_from_segment(&hull, segment)?;
    // a line's own start meets the curve's start unless reversed (whichever of a, b it is)
    let (near0, near1) = if reversed {
        (last, first)
    } else {
        (first, last)
    };
    let gap = |p: &(Point3, f64), s: Point3, es: f64| {
        let m = p.0.max_dimension().max(s.max_dimension());
        (p.0.distance(s) + 2.0 * (p.1 + es) + 2.0 * gamma(2) * m) * (1.0 + gamma(4))
    };
    let g = gap(near0, s0, e0).max(gap(near1, s1, e1));
    let bound = (d1 + 2.0 * g) * (1.0 + gamma(2));
    bound.is_finite().then_some(bound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::primitive::api_curves as curves;

    fn line(a: Point3, b: Point3) -> Curve {
        Curve::from(curves::create_line_segment(a, b).unwrap())
    }

    fn arc(centre: (f64, f64), r: f64, from: f64, to: f64) -> Curve {
        Curve::from(curves::create_arc(Point3::new(centre.0, centre.1, 0.0), r, from, to).unwrap())
    }

    fn whole(c: &Curve) -> Extent1d {
        c.natural_interval()
    }

    /// The grazing arc of #16640 against the line piece that joins its ends: within a micron.
    #[test]
    fn a_grazing_arc_piece_is_within_tolerance_of_its_chord() {
        // radius 5 about (5, 10) over 0.02 degrees from (10, 10): 1.75e-3 long, its sagitta
        // over the chord 5 (1 - cos 0.01°) = 7.6e-8
        let (r, deg) = (5.0_f64, 0.02_f64);
        let a = arc((5.0, 10.0), r, 0.0, deg);
        let end = Point3::new(
            5.0 + r * det::cos(deg.to_radians()),
            10.0 + r * det::sin(deg.to_radians()),
            0.0,
        );
        let l = line(Point3::new(10.0, 10.0, 0.0), end);
        let sagitta = r * (1.0 - det::cos(deg.to_radians() / 2.0));
        let d = certified_line_gap(&l, &whole(&l), &a, &whole(&a), false).unwrap();
        assert!(d >= sagitta, "{d} below the sagitta {sagitta}");
        assert!(d < 1e-5, "{d}");
        // either order, either direction
        let d2 = certified_line_gap(&a, &whole(&a), &l, &whole(&l), false).unwrap();
        assert!(d2 < 1e-5, "{d2}");
        let back = line(end, Point3::new(10.0, 10.0, 0.0));
        let d3 = certified_line_gap(&back, &whole(&back), &a, &whole(&a), true).unwrap();
        assert!(d3 < 1e-5, "{d3}");
    }

    /// Two arcs that join the same two points but bow to opposite sides are not one edge.
    #[test]
    fn two_arcs_that_share_ends_are_not_certified() {
        let up = arc((0.0, 0.0), 1.0, 0.0, 90.0);
        let down = arc((1.0, 1.0), 1.0, 180.0, 270.0);
        assert!(certified_line_gap(&up, &whole(&up), &down, &whole(&down), false).is_none());
        assert!(certified_line_gap(&up, &whole(&up), &down, &whole(&down), true).is_none());
    }

    /// A line and an arc that join the same two points with a sagitta far past tolerance:
    /// the bound is at least the sagitta, so no tolerance below it relates them.
    #[test]
    fn a_bowed_arc_and_its_chord_are_farther_than_the_sagitta() {
        let a = arc((0.0, 0.0), 1.0, 0.0, 90.0);
        let l = line(Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0));
        let sagitta = 1.0 - det::cos((45.0_f64).to_radians());
        let d = certified_line_gap(&l, &whole(&l), &a, &whole(&a), false).unwrap();
        assert!(d >= sagitta, "{d} below the sagitta {sagitta}");
        // reversed pairing of the ends is farther still
        let r = certified_line_gap(&l, &whole(&l), &a, &whole(&a), true).unwrap();
        assert!(r >= 1.0, "{r}");
    }
}
