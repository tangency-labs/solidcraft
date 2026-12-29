//! Not upstream (tangency-labs/solidcore#3655): a surface/surface curve of a face pair
//! (F, T) that runs along an edge E of F, where E's other face B lies on the same analytic
//! surface as T and the coincident pair (B, T) already copies E onto T, is a second copy of E
//! on T: the interval is dropped from the pair before any edge or vertex definition is made
//! of it ([`drop_runs_along_coincident_copies`]).
//!
//! A cut whose tool face T lies on the surface of a face B of the target, such as a hole
//! recut coaxially at the bore's own radius, meets the target in the coincident pair (B, T),
//! which copies each edge of B onto T, and in the pairs of T with B's neighbours. A neighbour
//! F of B across an edge E meets T where it meets B, so the surface/surface curve of F and T
//! runs along E. Both make an edge on T for E: the copy from (B, T) and the curve of (F, T),
//! a few microns apart where E stands off the surface by its tolerance (an imported bore's
//! intersection edge 1.6e-6 off its cylinder). The two edges of T are each related to E's
//! edge of the target, and the second relation was refused ("another entity is already
//! related to the other one").
//!
//! The decision is made from the surfaces' definitions, not from samples:
//! [`same_analytic_surface`](crate::surface::surface::Surface::same_analytic_surface)
//! proves B and T one surface within the intersection tolerance over E's box (two cones or
//! cylinders coaxial with equal radii, two spheres or two tori with equal definitions). Then
//! T meets F along E wherever B does, and the curve's run along E is E. A run is dropped only
//! when all of these hold:
//! - on F, its middle is classified to E and each end to E or one of E's vertices (a piece
//!   of E or the whole of it);
//! - on T it is not vertex/edge/vertex (the whole of an edge of T is kept, as
//!   `duplicate_edge_run` keeps it);
//! - a coincident pair of the intersection pairs E's other face B (B is not F) with T on
//!   the same sides, and has a curve whose interval on B is E whole and whose interval on T
//!   is classified as the run's middle on T (so that pair imprints the same edge on T);
//! - B and T are the same analytic surface over E's box, or round walls whose axes lean apart
//!   by a hair and that are one there within the reach of the two faces' tolerances, which
//!   made them a coincident pair (#36787);
//! - every end of the run classified on T to an edge or vertex G of T is also an end of an
//!   interval of that coincident pair classified to G on T and to E or one of its vertices
//!   on B, at the same point within the larger zone tolerance of G and E (the copy of G that
//!   pair makes crosses E there), so the drop removes no split of T or E that the pair does
//!   not make too.
//!
//! Any other run is intersected as before. The interval is removed from both faces'
//! classifications; the curve's other intervals stay.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`drop_runs_along_coincident_copies`] (super) | none (own design) |
//!
//! Deviations: not upstream at all; always on. No recursion.

use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::xsect_tol_3d_from_zones;
use crate::intersect::curve_class::p1::{CurveClassification, CurveInterval};
use crate::intersect::point_class::{ClassGeometry, ClassObject, PointClassType};
use crate::kernel::Kernel;
use crate::topology::{edge, face, Brep, EdgeId, FaceId, VertexId};
use crate::EntityRef;

use super::coincident_strip::FacePairIntersection;
use super::duplicate_edge_run::{edge_ends, end_on_edge, is_whole_edge, point_of};

const OP: &str =
    "boolean::topology_intersector::coincident_copy_run::drop_runs_along_coincident_copies";

/// An edge's ends, with its B-rep and the edge.
type EdgeEnds<'g> = (&'g Brep, EdgeId, VertexId, VertexId);

/// The face a classification object names, with its B-rep.
fn face_of<O: ClassObject>(g: &impl ClassGeometry<O>, o: O) -> Option<(&Brep, FaceId)> {
    match g.topology_entity(o)? {
        (b, EntityRef::Face(f)) => Some((b, f)),
        _ => None,
    }
}

/// Whether `ivl` runs along an edge E (a piece of it or the whole): its middle is classified
/// to E and each end to E or one of E's vertices. Returns E's ends if so.
fn run_along<'g, O: ClassObject>(
    g: &'g impl ClassGeometry<O>,
    ivl: &CurveInterval<O>,
) -> Option<EdgeEnds<'g>> {
    if ivl.mid.point_class() != PointClassType::Edge {
        return None;
    }
    let ends = edge_ends(g, ivl.mid.object()?)?;
    (end_on_edge(g, ends, ivl.start.point_class(), ivl.start.object())
        && end_on_edge(g, ends, ivl.end.point_class(), ivl.end.object()))
    .then_some(ends)
}

/// Whether `ivl` is vertex/edge/vertex: the whole of some edge.
fn is_vertex_edge_vertex<O: ClassObject>(ivl: &CurveInterval<O>) -> bool {
    ivl.start.point_class() == PointClassType::Vertex
        && ivl.mid.point_class() == PointClassType::Edge
        && ivl.end.point_class() == PointClassType::Vertex
}

/// The box of edge `e`'s curve over its interval, grown by the edge's tolerance; `None` when
/// it cannot be computed or holds nothing.
fn edge_box(k: &Kernel, b: &Brep, e: EdgeId) -> Option<Extent3d> {
    let request = crate::nurbs::b_spline_curve::p2::BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let mut x = crate::query::edge::calculate_bounding_box(k, b, e, request, false)
        .ok()?
        .normal
        .filter(|x| !x.has_negative_volume())?;
    x.expand_absolute(edge::tolerance(b, e).ok()?);
    Some(x)
}

/// One side of a coincident pair: its classifications on B (the side of the run's face F)
/// and on T.
struct CoincidentSide<'a, O> {
    on_b: &'a [CurveClassification<O>],
    on_t: &'a [CurveClassification<O>],
}

impl<O: ClassObject> CoincidentSide<'_, O> {
    /// Whether a curve of the pair is E whole on B and is classified on T in the middle as
    /// `mid_on_t` is (same class and object).
    fn copies(
        &self,
        g: &impl ClassGeometry<O>,
        ends: EdgeEnds<'_>,
        mid_on_t: &CurveInterval<O>,
    ) -> Result<bool> {
        for (bc, tc) in self.on_b.iter().zip(self.on_t) {
            for m in 0..bc.size().min(tc.size()) {
                let (bi, ti) = (bc.at(m)?, tc.at(m)?);
                if is_whole_edge(g, bi, ends)
                    && ti.mid.point_class() == mid_on_t.mid.point_class()
                    && ti.mid.object() == mid_on_t.mid.object()
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether every end of the run (`run_cc`'s interval `ll`, `on_t` its interval on T)
    /// classified to an edge or vertex G of T is an end of an interval of the pair classified
    /// to G on T and to E or one of its vertices on B, at the same point: for a vertex, G
    /// itself; for an edge, within the larger of G's and E's zone tolerances.
    fn keeps_ends(
        &self,
        k: &Kernel,
        g: &impl ClassGeometry<O>,
        ends: EdgeEnds<'_>,
        run_cc: &CurveClassification<O>,
        ll: usize,
        on_t: &CurveInterval<O>,
    ) -> Result<bool> {
        let run = run_cc.at(ll)?;
        for (end, t) in [
            (&on_t.start, run.interval.min()),
            (&on_t.end, run.interval.max()),
        ] {
            let class = end.point_class();
            if class != PointClassType::Edge && class != PointClassType::Vertex {
                continue;
            }
            let at = if class == PointClassType::Edge {
                let Some(p) = point_of(k, g, run_cc, t)? else {
                    return Ok(false);
                };
                Some((p, end.obj_zone_tol_3d(k, g)?))
            } else {
                None
            };
            let mut found = false;
            'curves: for (bc, tc) in self.on_b.iter().zip(self.on_t) {
                for m in 0..bc.size().min(tc.size()) {
                    let (bi, ti) = (bc.at(m)?, tc.at(m)?);
                    for (b_end, t_end, tq) in [
                        (&bi.start, &ti.start, ti.interval.min()),
                        (&bi.end, &ti.end, ti.interval.max()),
                    ] {
                        if t_end.point_class() != class
                            || t_end.object() != end.object()
                            || !end_on_edge(g, ends, b_end.point_class(), b_end.object())
                        {
                            continue;
                        }
                        let Some((p, g_tol)) = at else {
                            found = true;
                            break 'curves;
                        };
                        let Some(q) = point_of(k, g, bc, tq)? else {
                            continue;
                        };
                        let tol = g_tol.max(b_end.obj_zone_tol_3d(k, g)?);
                        if (p - q).length() <= tol {
                            found = true;
                            break 'curves;
                        }
                    }
                }
            }
            if !found {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Whether interval `ll` of a pair's curve, `run_cc` on face `f` and `t_cc` on face `t`, is a
/// second copy of an edge of `f` that a coincident pair already copies onto `t` (module docs).
#[allow(clippy::too_many_arguments)]
fn copied_by_coincident_pair<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    all: &[FacePairIntersection<O>],
    side: usize,
    (run_cc, t_cc): (&CurveClassification<O>, &CurveClassification<O>),
    ll: usize,
    (f, t): (O, O),
    tol: f64,
) -> Result<bool> {
    let run = run_cc.at(ll)?;
    let on_t = t_cc.at(ll)?;
    let Some(ends) = run_along(g, run) else {
        return Ok(false);
    };
    if is_vertex_edge_vertex(on_t) {
        return Ok(false);
    }
    let (eb, e, _, _) = ends;
    let Some((tb, tf)) = face_of(g, t) else {
        return Ok(false);
    };
    let Some(t_surface) = face::p2::surface(tb, tf)? else {
        return Ok(false);
    };
    let Some(region) = edge_box(k, eb, e) else {
        return Ok(false);
    };
    let e_faces = edge::faces(eb, e, None)?;
    for (q1, q2, are_coincident, qfi, _) in all {
        if !*are_coincident {
            continue;
        }
        let (b, qt, pair) = if side == 0 {
            (
                *q1,
                *q2,
                CoincidentSide {
                    on_b: &qfi.cc1,
                    on_t: &qfi.cc2,
                },
            )
        } else {
            (
                *q2,
                *q1,
                CoincidentSide {
                    on_b: &qfi.cc2,
                    on_t: &qfi.cc1,
                },
            )
        };
        if qt != t || b == f {
            continue;
        }
        let Some((bb, bf)) = face_of(g, b) else {
            continue;
        };
        if !core::ptr::eq(bb, eb) || !e_faces.contains(&bf) {
            continue;
        }
        if !pair.copies(g, ends, on_t)? {
            continue;
        }
        let Some(b_surface) = face::p2::surface(bb, bf)? else {
            continue;
        };
        // (two walls whose axes lean apart by a hair are a pair within the reach of the two
        // faces' tolerances, the tolerance that made them coincident: #36787)
        let reach = xsect_tol_3d_from_zones(
            k,
            face::p2::tolerance(bb, bf)?,
            face::p2::tolerance(tb, tf)?,
        );
        if b_surface.same_analytic_surface(t_surface, tol, &region) != Some(true)
            && (k.caches.leaning_walls_apart.get()
                || !b_surface.is_one_wall_inside(t_surface, reach, &region))
        {
            continue;
        }
        if pair.keeps_ends(k, g, ends, run_cc, ll, on_t)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Drops from each face pair that is not coincident every curve interval that runs along an
/// edge of one face whose other face is the same analytic surface as the pair's other face
/// and already copies the edge onto it (module docs). The interval is removed from both
/// faces' classifications.
///
/// Returns the number of intervals dropped.
///
/// # Errors
///
/// Cancellation; those of the classification reads, the edge walks and the evaluations.
pub(super) fn drop_runs_along_coincident_copies<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &mut [FacePairIntersection<O>],
    tol: f64,
) -> Result<usize> {
    if !intersections.iter().any(|x| x.2) {
        return Ok(0);
    }
    // (decided over the intersection as it stands, then removed)
    let mut dropped: Vec<[usize; 3]> = Vec::new();
    for (pi, (f1, f2, are_coincident, fi, _)) in intersections.iter().enumerate() {
        if *are_coincident {
            continue;
        }
        k.check_cancelled(OP)?;
        for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
            for ll in 0..c1.size().min(c2.size()) {
                for side in 0..2 {
                    let (ccs, faces) = if side == 0 {
                        ((c1, c2), (*f1, *f2))
                    } else {
                        ((c2, c1), (*f2, *f1))
                    };
                    if copied_by_coincident_pair(k, g, intersections, side, ccs, ll, faces, tol)? {
                        dropped.push([pi, ci, ll]);
                        break;
                    }
                }
            }
        }
    }
    // (pushed in increasing order: removed from the last, so the earlier indices hold)
    for &[pi, ci, ll] in dropped.iter().rev() {
        let Some((_, _, _, fi, _)) = intersections.get_mut(pi) else {
            continue;
        };
        if let Some(c) = fi.cc1.get_mut(ci) {
            c.remove_at(ll)?;
        }
        if let Some(c) = fi.cc2.get_mut(ci) {
            c.remove_at(ll)?;
        }
    }
    Ok(dropped.len())
}
