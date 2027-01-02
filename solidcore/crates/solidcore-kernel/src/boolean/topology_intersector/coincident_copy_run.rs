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
//! **Tangent along E** (#33918). When F is tangent to B along E (an imported rib wall
//! within 1.1e-6 of the rib's flat side 1.4 mm from their common edge), F touches T
//! tangentially along E too, and the curve of (F, T) is fixed only to the strip beside E
//! where F lies within the intersection tolerance of T: it follows E near E's ends and
//! strays from it in between (6.96e-4 off E, past E's band of 5.16e-4). Its pieces off the
//! band end at points inside T beside the points where the coincident pair's copy of E
//! splits T's edge along E, two vertices and two edges of T for one, and `Relate` refused
//! them. Such a curve is read as a chain: consecutive intervals on F whose ends all lie on E
//! or its vertices, each a run along E or a detour (its middle inside F, or left unknown as
//! the #33918 wall's is; any other class ends the chain). At least one is a detour, or a run
//! along E whose middle T's classification reads inside T or leaves unknown rather than on
//! T's edge G along E ([`mark`]): the far side of the same rib, where the curve stays in E's
//! band all along but strays past G's band (1e-5) in the middle, so its middle piece would
//! be a second edge inside T beside the copy. Such a run marks a chain only where the
//! coincident pair's copy of E lies on an edge G of T ([`copied_onto_an_edge`]), so that the
//! run and the copy are read apart. Where E lies inside T, as under a block standing on a
//! larger face, T reads the run and the copy alike inside itself, the merge makes them one
//! edge, and the run is intersected as before. (E's band is the cross-section tolerance from
//! both zones, `xsect_tol_3d_from_zones`, up to twice E's tolerance: 5.16e-4 against
//! 2.58e-4 here.) A chain of runs alone is dropped on three facts together: each run's
//! middle is classified to E on F; the coincident pair (B, T) copies E whole; B and T are one
//! plane within tolerance over E's box. They put the dropped piece within about E's band plus
//! G's band of G, so it is the copy. If F is not tangent but crosses T's plane next to E, the
//! drop only moves T's split from the run to G, across a strip of T no wider than E's band.
//! This is an argument at E's tolerance, like the detour's; it does not need the run rule's
//! tie (the run's middle on T reading as the copy's does). The whole chain is dropped from
//! both faces when:
//! - no interval of it is vertex/edge/vertex on T;
//! - no other interval of the intersection ends on E strictly inside the chain's stretch of
//!   E (between its outer ends): that end would be left with nothing to meet;
//! - every other interval of the intersection that ends where the chain does on F (at the same
//!   vertex of E, or on E at the chain's outer parameter) is read by the other body at the
//!   chain's end there, the same vertex or edge ([`outer_end_read_elsewhere`]). Where one is
//!   not, the chain's end is what ties that curve's end to the copy's (below);
//! - a coincident pair (B, T) as above (B the other face of E, the same sides) has a curve
//!   that is E whole on B, whatever it is on T (the copy of E it imprints);
//! - B and T are one surface over E's box: one plane by [`same_surface`]'s plane test (every
//!   point of either within `tol` of the other there, its rounding counted), or one
//!   analytic surface as above;
//! - the chain's first and last ends, and every inner end that T's classification puts on a
//!   vertex of T or on an edge of T other than the ones the pair's copy of E runs along,
//!   are ends that pair places there, as for a run (an edge of T crossing E inside the
//!   chain must be split where the pair splits it);
//! - every detour's strip is certified within `tol` of T's surface by
//!   [`detour_within`]: F's net over the boxes bounding the region of F's parameter plane
//!   between the detour's UV curve and E's trim between its two ends, enclosed against T's
//!   implicit equation (a plane or a cone) with every rounding counted, plus the net's
//!   certified distance from F, and the detour tied to its UV curve by a certified gap.
//!
//! Then F lies within the tolerance of T over the whole strip between each detour and E, so
//! at that tolerance F meets T along the strip and E bounds it as well as the detour does,
//! and the runs are E within its band: the chain is E, which the pair copies. The
//! certificate bounds F's distance from T over the strip, not F's angle to T: F may really
//! cross T at the detour (F tangent to T at E with height `a s² (d − s)` at distance `s`
//! from E passes while `4 a d³ / 27 <= tol`, and crosses T at `s = d`). The drop is still
//! right at the tolerance: moving the cut from the detour to E only changes the side of
//! the cut a strip falls on that lies within `tol` of T everywhere, which no result at that
//! tolerance tells apart. F rising off T between E and the detour by more than `tol` fails
//! the enclosure, and the curve is kept. Curved pairs are covered where B
//! and T are one cone or cylinder (the enclosure takes planes and cones); spheres and tori
//! are not, nor an F whose net is not certified (only B-spline faces and procedural blends
//! have one, and the rule takes it only with a proved bound ([`detour_faces`] asks for the
//! proof, not [`net_of`](super::curved_strip::net_of), which the older strip rule reads with a
//! stated bound too): not one built with "Certify geometry" off; an
//! analytic F meets T in a curve from the two definitions, which does not stray). Nor is a
//! detour whose two ends are both at E's vertices, none classified to E itself: the
//! certificate names E from such an end, so that chain is refused and the curve kept. A curve that stays in E's band throughout and that T reads on its edges all along
//! is left to the run rule above.
//!
//! **A chain whose end another curve needs.** A vertex V of an imported edge can stand well off
//! the curves that end there (its tolerance 2.8e-2, its distance from T 3.4e-3, on a torus round
//! beside a flat strip pressed inwards). The curve of (F, T) runs from V to the corner of T at
//! E's end, as the copy does, but another curve of the coincident pair, along B's next edge at V,
//! is read as ending on T's next edge, 2.8e-3 short of that corner. With the chain, V and the
//! corner are one vertex definition and that curve's end joins it. Without it the end keeps a
//! definition of its own, which splits T's next edge beside the corner; V must then be one with
//! both points, and the tolerance the corner needs (1.38e-2, the same with the chain) reaches the
//! split ("a merged vertex needs tolerance 0.0138", MEASURED on that cut). The chain itself is
//! the copy (its middle about 3.3e-4 from E, within E's 2.0e-3), so its closeness is not what
//! decides this: the drop is refused because the chain's end is one another curve still needs.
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
use crate::geom::tol::xsect_tol_3d_from_zones;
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
use super::curved_strip::{detour_faces, detour_within};
use super::duplicate_edge_run::{edge_ends, end_on_edge, is_whole_edge, point_of, vertex_of};
use super::p2::IntersectorBrepP2;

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

    /// The edges of T the pair's copies of E whole run along on T (the middles, classified
    /// to an edge, of its intervals that are E whole on B).
    fn copy_edges_on_t(&self, g: &impl ClassGeometry<O>, ends: EdgeEnds<'_>) -> Result<Vec<O>> {
        let mut out = Vec::new();
        for (bc, tc) in self.on_b.iter().zip(self.on_t) {
            for m in 0..bc.size().min(tc.size()) {
                let (bi, ti) = (bc.at(m)?, tc.at(m)?);
                if is_whole_edge(g, bi, ends) && ti.mid.point_class() == PointClassType::Edge {
                    out.extend(ti.mid.object());
                }
            }
        }
        Ok(out)
    }

    /// Whether every end of the run (`run_ends`: its ends as T's classification reads them,
    /// each with the curve's parameter there, on `run_cc`'s curve) classified to an
    /// edge or vertex G of T is an end of an interval of the pair classified
    /// to G on T and to E or one of its vertices on B, at the same point: for a vertex, G
    /// itself; for an edge, within the larger of G's and E's zone tolerances.
    fn keeps_ends(
        &self,
        k: &Kernel,
        g: &impl ClassGeometry<O>,
        ends: EdgeEnds<'_>,
        run_cc: &CurveClassification<O>,
        run_ends: &[(&PointClassification<O>, f64)],
    ) -> Result<bool> {
        for &(end, t) in run_ends {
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
        let run_ends = [
            (&on_t.start, run.interval.min()),
            (&on_t.end, run.interval.max()),
        ];
        if pair.keeps_ends(k, g, ends, run_cc, &run_ends)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The coincident pairs (B, T) of the intersection that pair `t` with the other face B of `f`'s
/// edge E (`ends`), on the same sides as a pair with `f` on side `side`: B's surface, with the
/// pair's classifications.
fn pairs_across<'a, O: ClassObject>(
    g: &'a impl ClassGeometry<O>,
    all: &'a [FacePairIntersection<O>],
    side: usize,
    ends: EdgeEnds<'_>,
    (f, t): (O, O),
) -> Result<Vec<(&'a Surface, CoincidentSide<'a, O>)>> {
    let (eb, e, _, _) = ends;
    let e_faces = edge::faces(eb, e, None)?;
    let mut out = Vec::new();
    for (q1, q2, are_coincident, fi, _) in all {
        if !*are_coincident {
            continue;
        }
        let (b, qt, on_b, on_t) = if side == 0 {
            (*q1, *q2, &fi.cc1, &fi.cc2)
        } else {
            (*q2, *q1, &fi.cc2, &fi.cc1)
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
        if let Some(surface) = face::p2::surface(bb, bf)? {
            out.push((surface, CoincidentSide { on_b, on_t }));
        }
    }
    Ok(out)
}

/// Whether a coincident pair across E ([`pairs_across`]) copies E whole onto an edge G of `t`,
/// not into its inside.
fn copied_onto_an_edge<O: ClassObject>(
    g: &impl ClassGeometry<O>,
    all: &[FacePairIntersection<O>],
    side: usize,
    ends: EdgeEnds<'_>,
    faces: (O, O),
) -> Result<bool> {
    for (_, pair) in pairs_across(g, all, side, ends, faces)? {
        if !pair.copy_edges_on_t(g, ends)?.is_empty() {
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

/// A link to E ([`chain_link`]) marked when the chain rule must take it: a detour on F, or a
/// run along E whose middle `t_mid` T reads inside T or leaves unknown, asked only where the
/// pair's copy of E lies on an edge of T ([`copied_onto_an_edge`]; the run rule, which needs the
/// run read as the copy's, does not take it). An unlinked interval stays
/// unlinked.
fn mark(link: Option<bool>, t_mid: PointClassType) -> Option<bool> {
    link.map(|detour| detour || detour_class(t_mid))
}

/// Whether a middle classified `class` on F may be a detour's: inside the face (`Face`), or
/// left undecided (`Unknown`, as the classification leaves a piece it finds neither on the
/// edge nor clearly inside: the #33918 wall's detour); the certificate decides it. Any other
/// class (a region, nothing, an edge or a vertex) ends a chain.
fn detour_class(class: PointClassType) -> bool {
    matches!(class, PointClassType::Face | PointClassType::Unknown)
}

/// How interval `ivl` on F continues a chain along E (`ends`): `Some(false)` when it runs
/// along E (its middle classified to E), `Some(true)` when it leaves E and comes back (a
/// detour: [`detour_class`]), `None` when it does neither (an end off E, or any other
/// middle).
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
        class => detour_class(class).then_some(true),
    }
}

/// The chains in the marked links of a curve's intervals to one edge E (`None` for an
/// interval [`chain_link`] does not link, `Some(marked)` for one it does, in the curve's
/// order): the maximal runs of consecutive linked intervals (first and last index) that
/// hold at least one marked link, a detour on F or a run along E that T reads inside T.
/// Runs along E that T reads on its edges are the run rule's.
fn chains(links: &[Option<bool>]) -> Vec<[usize; 2]> {
    let mut out = Vec::new();
    let mut start: Option<(usize, bool)> = None;
    for (i, link) in links.iter().chain(core::iter::once(&None)).enumerate() {
        match (link, start) {
            (Some(detour), None) => start = Some((i, *detour)),
            (Some(detour), Some((a, any))) => start = Some((a, any || *detour)),
            (None, Some((a, any))) => {
                if any {
                    out.push([a, i - 1]);
                }
                start = None;
            }
            (None, None) => {}
        }
    }
    out
}

/// E's parameter at an end of an interval on F classified to E (its parameter on E) or to
/// an end vertex of E that is not also its other end; `None` otherwise.
fn param_on_edge<O: ClassObject>(
    g: &impl ClassGeometry<O>,
    ends: EdgeEnds<'_>,
    end: &PointClassification<O>,
) -> Option<f64> {
    let (b, e, _, _) = ends;
    match end.point_class() {
        PointClassType::Edge => {
            end_on_edge(g, ends, PointClassType::Edge, end.object()).then(|| end.t_param())
        }
        PointClassType::Vertex => {
            let v = vertex_of(g, b, end.object()?)?;
            let ivl = b.edge(e).ok()?.interval;
            let (s, z) = (
                edge::start_vertex(b, e).ok()??,
                edge::end_vertex(b, e).ok()??,
            );
            match (v == s, v == z) {
                (true, false) => Some(ivl.min()),
                (false, true) => Some(ivl.max()),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether an interval of the intersection other than the chain's own (`own`: pair,
/// curve, side and the chain's first and last index) ends on E strictly between E's
/// parameters `lo` and `hi` (or at a parameter that is not a number): dropping the chain
/// would leave that end with nothing of this curve to meet on E.
fn other_end_on_stretch<O: ClassObject>(
    g: &impl ClassGeometry<O>,
    all: &[FacePairIntersection<O>],
    own: (usize, usize, usize, [usize; 2]),
    ends: EdgeEnds<'_>,
    [lo, hi]: [f64; 2],
) -> Result<bool> {
    let (pi, ci, side, [first, last]) = own;
    for (pj, (_, _, _, fi, _)) in all.iter().enumerate() {
        for (cj, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
            for (sj, cc) in [(0, c1), (1, c2)] {
                for l in 0..cc.size() {
                    if (pj, cj, sj) == (pi, ci, side) && first <= l && l <= last {
                        continue;
                    }
                    let ivl = cc.at(l)?;
                    for end in [&ivl.start, &ivl.end] {
                        if end.point_class() == PointClassType::Edge
                            && end_on_edge(g, ends, PointClassType::Edge, end.object())
                            && !(end.t_param() <= lo || end.t_param() >= hi)
                        {
                            return Ok(true);
                        }
                    }
                }
            }
        }
    }
    Ok(false)
}

/// How the bodies read an end of an interval: `on_f` on the body of the chain's face, `on_t` on
/// the other.
type EndPair<'a, O> = (&'a PointClassification<O>, &'a PointClassification<O>);

/// Whether `end` lies, on F's body, where the chain's outer end `outer` does: at the same vertex,
/// or on E (`ends`) at the same parameter.
fn same_place_on_edge<O: ClassObject>(
    g: &impl ClassGeometry<O>,
    ends: EdgeEnds<'_>,
    end: &PointClassification<O>,
    outer: &PointClassification<O>,
) -> bool {
    let class = outer.point_class();
    if end.point_class() != class
        || !end_on_edge(g, ends, class, end.object())
        || !end_on_edge(g, ends, class, outer.object())
    {
        return false;
    }
    match (class, end.object(), outer.object()) {
        (PointClassType::Vertex, Some(x), Some(y)) => {
            vertex_of(g, ends.0, x) == vertex_of(g, ends.0, y)
        }
        // (a parameter that is not a number is read as the chain's: the drop is then refused
        // unless T reads both ends alike)
        _ => end.t_param() == outer.t_param() || end.t_param().is_nan(),
    }
}

/// Whether another interval of the intersection than the chain's own (`own`: pair, curve, side
/// and the chain's first and last index) ends on F's body where the chain's outer end does
/// ([`same_place_on_edge`]), but is read by the other body elsewhere: another class or another
/// object than the chain's end. The two ends are one point of E and two places of the other
/// body; the chain's end is what ties them, so the chain is not a mere copy there.
fn outer_end_read_elsewhere<O: ClassObject>(
    g: &impl ClassGeometry<O>,
    all: &[FacePairIntersection<O>],
    own: (usize, usize, usize, [usize; 2]),
    ends: EdgeEnds<'_>,
    outer: [EndPair<'_, O>; 2],
) -> Result<bool> {
    let (pi, ci, side, [first, last]) = own;
    for (pj, (_, _, _, fi, _)) in all.iter().enumerate() {
        for (cj, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
            let (on_f, on_t) = if side == 0 { (c1, c2) } else { (c2, c1) };
            for l in 0..on_f.size().min(on_t.size()) {
                if (pj, cj) == (pi, ci) && first <= l && l <= last {
                    continue;
                }
                let (x, y) = (on_f.at(l)?, on_t.at(l)?);
                for (end, end_t) in [(&x.start, &y.start), (&x.end, &y.end)] {
                    for (chain_end, chain_t) in outer {
                        if same_place_on_edge(g, ends, end, chain_end)
                            && (end_t.point_class() != chain_t.point_class()
                                || end_t.object() != chain_t.object())
                        {
                            return Ok(true);
                        }
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Whether the intervals `chain` (from the first to the last, consecutive in the curve's
/// classifications) of a pair's curve `own` (pair, curve, side), `run_cc` on face `f` and
/// `t_cc` on face `t`, are one copy of an edge E of `f` that a coincident pair copies onto
/// `t`, though some of them leave E's band over a strip of `f` tangent to `t`, or T reads them
/// inside `t` (module docs,
/// "Tangent along E"): none is vertex/edge/vertex on T; no other interval ends on E inside
/// the chain's stretch, and none that ends where the chain does is read elsewhere on the other
/// body ([`outer_end_read_elsewhere`]); a coincident pair (B, T) with B the other face of E
/// copies E whole, B and T are one surface over E's box (one plane, or
/// [`Surface::same_analytic_surface`]), and every end of the chain's intervals that T reads on a
/// vertex of T or on an edge of T the copy does not run along is an end that pair places on T
/// ([`CoincidentSide::keeps_ends`]); and every detour's strip is certified by [`detour_within`].
#[allow(clippy::too_many_arguments)]
fn tangent_chain_copied<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    all: &[FacePairIntersection<O>],
    (pi, ci, side): (usize, usize, usize),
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
    let (eb, e, _, _) = ends;
    let Some((tb, tf)) = face_of(g, t) else {
        return Ok(false);
    };
    let Some(t_surface) = face::p2::surface(tb, tf)? else {
        return Ok(false);
    };
    // every end of the chain's intervals as T reads them, with the curve's parameter there
    let mut t_ends: Vec<(&PointClassification<O>, f64)> = Vec::new();
    for l in first..=last {
        let (on_t, run) = (t_cc.at(l)?, run_cc.at(l)?);
        t_ends.push((&on_t.start, run.interval.min()));
        t_ends.push((&on_t.end, run.interval.max()));
    }
    let mut region: Option<Extent3d> = None;
    let mut copied = false;
    for (b_surface, pair) in pairs_across(g, all, side, ends, (f, t))? {
        if !pair.copies_whole(g, ends)? {
            continue;
        }
        if region.is_none() {
            region = edge_box(k, eb, e);
        }
        let Some(region) = region.as_ref() else {
            return Ok(false);
        };
        if !(one_plane(b_surface, t_surface, tol, region)
            || b_surface.same_analytic_surface(t_surface, tol, region) == Some(true))
        {
            continue;
        }
        // (the chain's outer ends, and its inner ends that T reads on a vertex of T or on an
        // edge of T other than the ones the copy runs along: those the drop removes from T
        // must be ends the pair makes there too)
        let along = pair.copy_edges_on_t(g, ends)?;
        let last_end = t_ends.len().saturating_sub(1);
        let checked: Vec<(&PointClassification<O>, f64)> = t_ends
            .iter()
            .enumerate()
            .filter(|&(i, &(end, _))| {
                i == 0
                    || i == last_end
                    || end.point_class() == PointClassType::Vertex
                    || (end.point_class() == PointClassType::Edge
                        && end.object().is_none_or(|o| !along.contains(&o)))
            })
            .map(|(_, &x)| x)
            .collect();
        if pair.keeps_ends(k, g, ends, run_cc, &checked)? {
            copied = true;
            break;
        }
    }
    if !copied {
        return Ok(false);
    }
    // the chain's stretch of E, between its outer ends, holds no other curve's end (read
    // after the pair is found, the cheaper test)
    let (Some(e0), Some(e1)) = (
        param_on_edge(g, ends, &run_cc.at(first)?.start),
        param_on_edge(g, ends, &run_cc.at(last)?.end),
    ) else {
        return Ok(false);
    };
    if other_end_on_stretch(
        g,
        all,
        (pi, ci, side, chain),
        ends,
        [e0.min(e1), e0.max(e1)],
    )? {
        return Ok(false);
    }
    // nor is an outer end of the chain what ties another curve's end on E to the copy's
    let outer = [
        (&run_cc.at(first)?.start, &t_cc.at(first)?.start),
        (&run_cc.at(last)?.end, &t_cc.at(last)?.end),
    ];
    if outer_end_read_elsewhere(g, all, (pi, ci, side, chain), ends, outer)? {
        return Ok(false);
    }
    // every detour's strip certified (A's net and B's equation looked up once for the
    // chain, and only for a chain with a detour)
    let mut faces = None;
    for l in first..=last {
        k.check_cancelled(OP)?;
        let ivl = run_cc.at(l)?;
        if chain_link(g, ivl, ends) != Some(true) {
            continue;
        }
        if faces.is_none() {
            faces = detour_faces(brep, f, t)?;
        }
        let (Some(faces), Some(curve), Some(uv)) = (
            faces.as_ref(),
            run_cc.curve().and_then(|h| ClassGeometry::curve(g, h)),
            uv.and_then(|h| ClassGeometry::curve(g, h)),
        ) else {
            return Ok(false);
        };
        if !detour_within(k, brep, faces, ivl, curve, uv, tol)? {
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
                // (each edge E an interval may chain along, once, in the curve's order)
                let mut edges: Vec<EdgeEnds<'_>> = Vec::new();
                for l in 0..n {
                    if let Some(x) = chain_edge(g, ccs.0.at(l)?) {
                        if !edges.iter().any(|y| core::ptr::eq(y.0, x.0) && y.1 == x.1) {
                            edges.push(x);
                        }
                    }
                }
                for ends in edges {
                    // (a run is marked only where the copy lies on an edge of T: module docs)
                    let on_an_edge = copied_onto_an_edge(g, intersections, side, ends, faces)?;
                    let mut links = Vec::new();
                    for l in 0..n {
                        let mut link = chain_link(g, ccs.0.at(l)?, ends);
                        if on_an_edge {
                            link = mark(link, ccs.1.at(l)?.mid.point_class());
                        }
                        links.push(link);
                    }
                    for chain in chains(&links) {
                        if tangent_chain_copied(
                            k,
                            brep,
                            intersections,
                            (pi, ci, side),
                            ccs,
                            (ends, chain),
                            faces,
                            uv,
                            tol,
                        )? {
                            let [a, z] = chain;
                            dropped.extend((a..=z).map(|l| [pi, ci, l]));
                        }
                    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A chain is a maximal run of linked intervals holding a marked one (a detour, or a run
    /// T reads inside T): marked, unmarked and marked links around an unlinked interval give
    /// the run before it and the lone marked link after it (a chain of its own); unmarked
    /// runs alone give none.
    #[test]
    fn chains_are_the_linked_runs_that_hold_a_detour() {
        let (run, detour) = (Some(false), Some(true));
        assert_eq!(
            chains(&[run, detour, run, None, detour]),
            vec![[0, 2], [4, 4]]
        );
        assert_eq!(chains(&[run, detour, run, None, run]), vec![[0, 2]]);
        assert!(chains(&[run, run, None, run]).is_empty());
        assert!(chains(&[]).is_empty());
    }

    /// A run along E is marked when T reads its middle inside T or leaves it unknown, not
    /// when T reads it on an edge; a detour stays marked and an unlinked interval unlinked;
    /// a marked run makes its linked neighbours one chain.
    #[test]
    fn a_run_that_t_reads_inside_t_marks_a_chain() {
        let (run, detour) = (Some(false), Some(true));
        assert_eq!(mark(run, PointClassType::Face), Some(true));
        assert_eq!(mark(run, PointClassType::Unknown), Some(true));
        assert_eq!(mark(run, PointClassType::Edge), Some(false));
        assert_eq!(mark(None, PointClassType::Face), None);
        for t_mid in [
            PointClassType::Face,
            PointClassType::Unknown,
            PointClassType::Edge,
            PointClassType::Vertex,
        ] {
            assert_eq!(mark(detour, t_mid), Some(true));
        }
        let marked_run = mark(run, PointClassType::Face);
        assert_eq!(chains(&[run, marked_run, run]), vec![[0, 2]]);
    }

    /// Only a middle inside the face or left unknown can be a detour's; a region, nothing,
    /// an edge or a vertex ends the chain.
    #[test]
    fn a_detour_runs_inside_the_face_or_unknown() {
        assert!(detour_class(PointClassType::Face));
        assert!(detour_class(PointClassType::Unknown));
        for class in [
            PointClassType::Region,
            PointClassType::Nothing,
            PointClassType::Edge,
            PointClassType::Vertex,
        ] {
            assert!(!detour_class(class), "{class:?}");
        }
    }
}
