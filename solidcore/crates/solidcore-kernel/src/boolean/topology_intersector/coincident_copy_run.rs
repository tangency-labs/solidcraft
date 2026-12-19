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
//! - B and T are the same analytic surface over E's box;
//! - every end of the run classified on T to an edge or vertex G of T is also an end of an
//!   interval of that coincident pair classified to G on T and to E or one of its vertices
//!   on B, at the same point within the larger zone tolerance of G and E (the copy of G that
//!   pair makes crosses E there), so the drop removes no split of T or E that the pair does
//!   not make too.
//!
//! Any other run is intersected as before. The interval is removed from both faces'
//! classifications; the curve's other intervals stay.
//!
//! **Tangent along E** (#33918). When F is tangent to B along E (an imported rib wall
//! within 1.1e-6 of the rib's flat side 1.4 mm from their common edge), F touches T
//! tangentially along E too, and the curve of (F, T) is fixed only to the strip beside E
//! where F lies within the intersection tolerance of T: it follows E near E's ends and
//! strays from it in between (6.96e-4 off E, past E's band of 5.16e-4). Its pieces off the
//! band end at points inside T beside the points where the coincident pair's copy of E
//! splits T's edge along E, two vertices and two edges of T for one, and `Relate` refused
//! them. Such a curve is read as a chain: consecutive intervals on F whose ends all lie on E
//! or its vertices, each a run along E or a detour (its middle on no edge or vertex), at
//! least one a detour. The whole chain is dropped from both faces when:
//! - no interval of it is vertex/edge/vertex on T;
//! - a coincident pair (B, T) as above (B the other face of E, the same sides) has a curve
//!   that is E whole on B, whatever it is on T (the copy of E it imprints);
//! - B and T are one surface over E's box: one plane by [`same_surface`]'s plane test (every
//!   point of either within `tol` of the other there, its rounding counted), or one
//!   analytic surface as above;
//! - the chain's first and last ends, where T's classification puts them on an edge or
//!   vertex of T, are ends that pair places there, as for a run;
//! - every detour's strip is certified within `tol` of T's surface by
//!   [`detour_within`]: F's net over the boxes bounding the region of F's parameter plane
//!   between the detour's UV curve and E's trim between its two ends, enclosed against T's
//!   implicit equation (a plane or a cone) with every rounding counted, plus the net's
//!   certified distance from F, and the detour tied to its UV curve by a certified gap.
//!
//! Then F lies within the tolerance of T over the whole strip between each detour and E, so
//! at that tolerance F meets T along the strip and E bounds it as well as the detour does,
//! and the runs are E within its band: the chain is E, which the pair copies. A detour
//! across which F crosses T at an angle θ is kept unless the strip lies within
//! `tol / sin θ` of E, where the crossing is itself undetermined; F rising off T between E
//! and the detour by more than `tol` fails the enclosure. Curved pairs are covered where B
//! and T are one cone or cylinder (the enclosure takes planes and cones); spheres and tori
//! are not, nor an F whose net is not certified (only B-spline faces and procedural blends
//! have one; an analytic F meets T in a curve from the two definitions, which does not
//! stray). A curve that stays in E's band throughout is left to the run rule above.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`drop_runs_along_coincident_copies`] (super) | none (own design) |
//!
//! Deviations: not upstream at all; always on. No recursion.

use std::collections::BTreeSet;

use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::geom::solution_array::SolutionObject;
use crate::intersect::curve_class::p1::{CurveClassification, CurveInterval};
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::query::same_surface::{same_surface, Analytic};
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::{edge, face, Brep, EdgeId, FaceId, VertexId};
use crate::EntityRef;

use super::coincident_strip::FacePairIntersection;
use super::curved_strip::detour_within;
use super::p2::IntersectorBrepP2;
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

    /// Whether a curve of the pair is E whole on B, whatever T's classification reads it as
    /// (the copy of E the pair imprints on T, on T's boundary or inside it).
    fn copies_whole(&self, g: &impl ClassGeometry<O>, ends: EdgeEnds<'_>) -> Result<bool> {
        for bc in self.on_b {
            for m in 0..bc.size() {
                if is_whole_edge(g, bc.at(m)?, ends) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether every end of the run (`run_ends`: its two ends as T's classification reads
    /// them, each with the curve's parameter there, on `run_cc`'s curve) classified to an
    /// edge or vertex G of T is an end of an interval of the pair classified
    /// to G on T and to E or one of its vertices on B, at the same point: for a vertex, G
    /// itself; for an edge, within the larger of G's and E's zone tolerances.
    fn keeps_ends(
        &self,
        k: &Kernel,
        g: &impl ClassGeometry<O>,
        ends: EdgeEnds<'_>,
        run_cc: &CurveClassification<O>,
        run_ends: [(&PointClassification<O>, f64); 2],
    ) -> Result<bool> {
        for (end, t) in run_ends {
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
        if b_surface.same_analytic_surface(t_surface, tol, &region) != Some(true) {
            continue;
        }
        let run_ends = [
            (&on_t.start, run.interval.min()),
            (&on_t.end, run.interval.max()),
        ];
        if pair.keeps_ends(k, g, ends, run_cc, run_ends)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether B's and T's surfaces are one plane over `region` ([`same_surface`]'s plane test,
/// every rounding counted).
fn one_plane(b: &Surface, t: &Surface, tol: f64, region: &Extent3d) -> bool {
    let plane = |s: &Surface| match s.kind() {
        SurfaceKind::Plane(p) => Some(Analytic::Plane {
            point: p.position().origin(),
            normal: p.position().z_axis(),
        }),
        _ => None,
    };
    match (plane(b), plane(t)) {
        (Some(x), Some(y)) => matches!(same_surface(&x, &y, tol, region), Ok(true)),
        _ => false,
    }
}

/// The edge E a chain of intervals on F starting with `ivl` runs along: the edge its middle
/// is classified to when it runs along it, else the edge one of its ends is classified to.
fn chain_edge<'g, O: ClassObject>(
    g: &'g impl ClassGeometry<O>,
    ivl: &CurveInterval<O>,
) -> Option<EdgeEnds<'g>> {
    if let Some(ends) = run_along(g, ivl) {
        return Some(ends);
    }
    [&ivl.start, &ivl.end]
        .into_iter()
        .find(|end| end.point_class() == PointClassType::Edge)
        .and_then(|end| edge_ends(g, end.object()?))
}

/// How interval `ivl` on F continues a chain along E (`ends`): `Some(false)` when it runs
/// along E (its middle classified to E), `Some(true)` when it leaves E and comes back (a
/// detour: its middle classified to anything but an edge or a vertex), `None` when it
/// does neither (an end off E, or a middle on another edge or a vertex).
fn chain_link<O: ClassObject>(
    g: &impl ClassGeometry<O>,
    ivl: &CurveInterval<O>,
    ends: EdgeEnds<'_>,
) -> Option<bool> {
    if !(end_on_edge(g, ends, ivl.start.point_class(), ivl.start.object())
        && end_on_edge(g, ends, ivl.end.point_class(), ivl.end.object()))
    {
        return None;
    }
    match ivl.mid.point_class() {
        PointClassType::Edge => {
            end_on_edge(g, ends, PointClassType::Edge, ivl.mid.object()).then_some(false)
        }
        PointClassType::Vertex => None,
        _ => Some(true),
    }
}

/// Whether the intervals `chain` (from the first to the last, consecutive in the curve's
/// classifications) of a pair's curve, `run_cc` on face `f` and `t_cc` on face `t`, are
/// one copy of an edge E of `f` that a coincident pair copies onto `t`, though some of them
/// leave E's band over a strip of `f` tangent to `t` (module docs, "Tangent along E"):
/// every interval runs along E or is a detour whose strip [`detour_within`] certifies,
/// none is vertex/edge/vertex on T, and a coincident pair (B, T) with B the other face of
/// E copies E whole, B and T are one surface over E's box (one plane, or
/// [`Surface::same_analytic_surface`]) and the chain's two outer ends are ends that pair
/// places on T ([`CoincidentSide::keeps_ends`]).
#[allow(clippy::too_many_arguments)]
fn tangent_chain_copied<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    all: &[FacePairIntersection<O>],
    side: usize,
    (run_cc, t_cc): (&CurveClassification<O>, &CurveClassification<O>),
    (ends, chain): (EdgeEnds<'_>, [usize; 2]),
    (f, t): (O, O),
    uv: Option<O>,
    tol: f64,
) -> Result<bool> {
    let g = brep;
    let [first, last] = chain;
    for l in first..=last {
        if is_vertex_edge_vertex(t_cc.at(l)?) {
            return Ok(false);
        }
    }
    let (Some(curve), Some(uv)) = (
        run_cc.curve().and_then(|h| ClassGeometry::curve(g, h)),
        uv.and_then(|h| ClassGeometry::curve(g, h)),
    ) else {
        return Ok(false);
    };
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
    let run_ends = [
        (&t_cc.at(first)?.start, run_cc.at(first)?.interval.min()),
        (&t_cc.at(last)?.end, run_cc.at(last)?.interval.max()),
    ];
    let mut copied = false;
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
        if !core::ptr::eq(bb, eb) || !e_faces.contains(&bf) || !pair.copies_whole(g, ends)? {
            continue;
        }
        let Some(b_surface) = face::p2::surface(bb, bf)? else {
            continue;
        };
        if !(one_plane(b_surface, t_surface, tol, &region)
            || b_surface.same_analytic_surface(t_surface, tol, &region) == Some(true))
        {
            continue;
        }
        if pair.keeps_ends(k, g, ends, run_cc, run_ends)? {
            copied = true;
            break;
        }
    }
    if !copied {
        return Ok(false);
    }
    for l in first..=last {
        k.check_cancelled(OP)?;
        let ivl = run_cc.at(l)?;
        if chain_link(g, ivl, ends) == Some(true)
            && !detour_within(k, brep, (f, t), ivl, curve, uv, tol)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Drops from each face pair that is not coincident every curve interval that runs along an
/// edge of one face whose other face is the same analytic surface as the pair's other face
/// and already copies the edge onto it, and every chain of intervals that runs along such
/// an edge, leaving it only over strips tangent to the other face (module docs). The
/// interval is removed from both faces' classifications.
///
/// Returns the number of intervals dropped.
///
/// # Errors
///
/// Cancellation; those of the classification reads, the edge walks and the evaluations.
pub(super) fn drop_runs_along_coincident_copies<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    intersections: &mut [FacePairIntersection<O>],
    tol: f64,
) -> Result<usize> {
    if !intersections.iter().any(|x| x.2) {
        return Ok(0);
    }
    let g = brep;
    // (decided over the intersection as it stands, then removed)
    let mut dropped: BTreeSet<[usize; 3]> = BTreeSet::new();
    for (pi, (f1, f2, are_coincident, fi, _)) in intersections.iter().enumerate() {
        if *are_coincident {
            continue;
        }
        k.check_cancelled(OP)?;
        let [cc_3d, cc_uv1, cc_uv2] = &fi.cc_curves;
        for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
            let n = c1.size().min(c2.size());
            for ll in 0..n {
                for side in 0..2 {
                    let (ccs, faces) = if side == 0 {
                        ((c1, c2), (*f1, *f2))
                    } else {
                        ((c2, c1), (*f2, *f1))
                    };
                    if copied_by_coincident_pair(k, g, intersections, side, ccs, ll, faces, tol)? {
                        dropped.insert([pi, ci, ll]);
                        break;
                    }
                }
            }
            // the chains along an edge with a detour tangent to the other face (module
            // docs, "Tangent along E"); the curve's UV curves on the two faces are listed
            // beside its 3D curve
            let at = cc_3d.iter().position(|&h| Some(h) == c1.curve());
            for side in 0..2 {
                let (ccs, faces, uv_list) = if side == 0 {
                    ((c1, c2), (*f1, *f2), cc_uv1)
                } else {
                    ((c2, c1), (*f2, *f1), cc_uv2)
                };
                let uv = at.and_then(|j| uv_list.get(j).copied());
                let mut first = 0;
                while first < n {
                    let Some(ends) = chain_edge(g, ccs.0.at(first)?) else {
                        first += 1;
                        continue;
                    };
                    let (mut next, mut detours) = (first, 0_usize);
                    while next < n {
                        match chain_link(g, ccs.0.at(next)?, ends) {
                            Some(detour) => detours += usize::from(detour),
                            None => break,
                        }
                        next += 1;
                    }
                    if next == first {
                        first += 1;
                        continue;
                    }
                    let chain = [first, next - 1];
                    if detours > 0
                        && std::env::var_os("SC33918_OFF").is_none() // PROBE33918
                        && tangent_chain_copied(
                            k,
                            brep,
                            intersections,
                            side,
                            ccs,
                            (ends, chain),
                            faces,
                            uv,
                            tol,
                        )?
                    {
                        dropped.extend((first..next).map(|l| [pi, ci, l]));
                    }
                    first = next;
                }
            }
        }
    }
    // (in increasing order: removed from the last, so the earlier indices hold)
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
