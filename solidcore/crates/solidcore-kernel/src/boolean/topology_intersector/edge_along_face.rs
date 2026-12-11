//! Not upstream (tangency-labs/solidcraft#29376): an edge E of one operand that lies along a
//! face G of the other within the error of E's own construction takes every curve G cuts
//! beside it: E's tolerance is raised to the certified distance of those curves from E, and
//! their intervals are classified as on E before any edge or vertex definition is made of
//! them ([`merge_runs_beside_edges`]).
//!
//! **The case.** A bead is swept along a helix on a cylinder, its profile starting on the
//! helix. Two of the bead's edges then lie on the cylinder in exact geometry. The helix is a
//! spline fitted to a tolerance (0.01 in the issue), so the two edges stray from the cylinder
//! instead: between 8.4e-3 inside and 1.0e-3 outside it on the issue's bead of radius 30,
//! against a body tolerance of 2e-5, crossing it five to eleven times. Where E is outside
//! the cylinder, the cylinder cuts the face on one side of E; where E is inside, it cuts the
//! face on the other side. Each such curve leaves E and comes back to it, and with E bounds
//! a sliver of its face no wider than its distance from E.
//!
//! **What went wrong.** Imprinted as they are, the curves make a chain of sliver faces along
//! E, each a few thousandths wide and millimetres long, meeting E at angles near 1e-3 rad.
//! Where a sliver's two sides run within tolerance of each other the result is not a valid
//! body (`docs/validity-and-tolerances.md` §8, "A tube must stay clear of what it does not
//! bound"; Face tests 33 and 34): the join was refused with "Face has Coincident Edges"
//! (933 faces at radius 28), or failed earlier with an open intersection loop or a face in
//! the wrong sector, depending on where the fit happened to put the crossings.
//!
//! **The rule.** For an open edge E whose curve is a B-spline, and a face G of the other
//! operand on an analytic surface, take every interval that G's curves have inside the
//! faces of E (their classification on E's side reads the interval's middle as inside the
//! face). An interval
//! is *near* E when it is proved within a distance under [`LIMIT`] times E's body tolerance
//! of the piece of E between the drops of its two ends, each point of either within that
//! distance of the other ([`CurveClassification::interval_gap_from_edge`], on enclosures,
//! never on samples). At an end classified to E or to one of E's vertices it *grazes* E
//! when the two curves are parallel there within the angle tolerance
//! ([`CurveClassification::interval_tangent_to_edge`]), and is *steep* otherwise.
//!
//! A near interval that runs parallel to E at both its ends is part of the chain along E:
//! with E it bounds a sliver that has no corner where it meets E, or it is a piece of such
//! a sliver cut off at G's seam (its end there is not on E, and still parallel to it).
//! E's tolerance is raised to the largest of those intervals' distances `g` (cascading to
//! its vertices), which states that the exact boundary there lies within `g` of E, and each
//! of them is classified as on E ([`CurveClassification::set_interval_on_edge`]). The merge
//! then imprints the curves on G as G's side of E, as it does for a curve that runs along
//! an edge within the tolerance. A near interval with a steep end crosses E at an angle the
//! kernel tells from E's direction: it has a corner there and is imprinted as before (the
//! bead's two ends, where the fitted path turns the edge 0.5° into the cylinder).
//!
//! **All or nothing.** The decision is taken once for E, over the curves of every face of
//! the other operand in E's faces, after every pair is classified: E has one tolerance, so
//! a raise accepted for one face G would also cover the pieces another face leaves beside
//! E. Raising E for some grazing intervals and
//! leaving another one's sliver beside it would leave that sliver inside E's raised tube,
//! where it is one more pair of sides within tolerance of each other (measured: raising E
//! for a single interval of the issue's bead at radius 20.975, which builds without the
//! rule, made that join fail). So when an interval grazes E and is not part of the chain
//! (its bound is `LIMIT` body tolerances or more, or its other end turns away from E: a
//! curve that leaves E for the inside of the face, as where two swept collars meet in
//! #20408's join), nothing changes for E, and the curves are imprinted as before.
//! Nothing changes either when no interval of the chain both leaves E and returns to it
//! (both its ends on E): a single piece that runs beside E from inside the face to E's
//! vertex is a curve arriving at the edge, not an edge weaving about the face (the rounded
//! pad of solidcore#4092's loft ribs). An interval with no
//! bound at all (a curve of a kind with no enclosure, an interval too short to drop onto E
//! at two parameters) is neither merged nor counted.
//!
//! **Only against an exact face.** G must lie on an analytic surface (a plane, a surface
//! of extrusion or of revolution, `Surface::is_analytic`): then G says where the boundary
//! is and E is the approximation.
//! When G is itself a fitted net, neither is the exact one. Measured: two screw sweeps
//! whose walls touch exactly (#23570's sector groove cut by a screwed disc, both walls
//! nets 4e-5 off their screw surfaces) have edges of each operand weaving about faces of
//! the other; with the rule applied to both, one of the two cuts built a body 0.03 mm^3
//! (5e-4) off its closed form, where it is refused by name without the rule. That cut
//! stays refused (#23885). A chain piece cut by a fitted face stops the rule for E like a
//! grazing piece that is no part of the chain.
//!
//! **What it leaves alone.** An edge whose curve is a line or a conic is exact, not an
//! approximation of where it should lie: a cut that takes a thin strip off a straight or a
//! circular edge is imprinted as before. A closed edge is left to the run test's seam
//! handling. A pair of coincident faces is the coincident rules'. An edge none of whose
//! faces G cuts beside it has no interval and is not touched.
//!
//! **The limit.** An edge tolerance at or past [`LARGE_SMALL_SIZE_RATIO`] times the body
//! tolerance is one the kernel's own check refuses (pointer test 59, §5.1), and the merge
//! refuses to grow an edge that far (`BooleanFailure::EdgeMergeOverreaches`). The raise
//! stays a factor of two under it, so the vertices it cascades to and the gap the merge
//! measures along the raised edge stay under it too.
//!
//! What is ARGUED, not proven: that the intervals classified as on E cover E's stretches
//! once each (they are the curves of G with E's two faces, which meet E where E crosses G;
//! between two crossings E is on one side of G and only one of its faces is cut), and that
//! a steep interval left beside the raised edge leaves its tube within a short stretch. The
//! tangent test at an end is a reading at one point, not an enclosure; it only chooses
//! between this rule and the imprint as before.
//!
//! Not covered: the same bead at other sizes can still fail where a steep piece at the
//! bead's end meets the raised edge (radius 30 with height 8, radius 28 with height 8).

use std::collections::BTreeMap;

use crate::curve::curve::p2::CurveKind;
use crate::error::Result;
use crate::geom::tol::LARGE_SMALL_SIZE_RATIO;
use crate::intersect::curve_class::p1::CurveClassification;
use crate::intersect::point_class::{ClassGeometry, ClassObject, PointClassType};
use crate::kernel::Kernel;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face;
use crate::topology::{edge, Brep, EdgeId};
use crate::EntityRef;

use super::coincident_strip::FacePairIntersection;
use super::p2::IntersectorBrepP2;

const OP: &str = "boolean::topology_intersector::edge_along_face::merge_runs_beside_edges";

/// The tolerance the rule may give an edge, in body tolerances: half of
/// [`LARGE_SMALL_SIZE_RATIO`] (module docs, "The limit").
const LIMIT: f64 = 0.5 * LARGE_SMALL_SIZE_RATIO;

/// The edge a classification object names (an edge or its use), with its B-rep.
fn edge_of<O: ClassObject>(g: &impl ClassGeometry<O>, o: O) -> Option<(&Brep, EdgeId)> {
    match g.topology_entity(o)? {
        (b, EntityRef::Edge(e)) => Some((b, e)),
        (b, EntityRef::Edgeuse(eu)) => Some((b, eu1::edge(b, eu).ok()??)),
        _ => None,
    }
}

/// Whether handles `a` and `b` name one edge of one B-rep.
fn same_edge<O: ClassObject>(g: &impl ClassGeometry<O>, a: O, b: O) -> bool {
    match (edge_of(g, a), edge_of(g, b)) {
        (Some((ba, ea)), Some((bb, eb))) => core::ptr::eq(ba, bb) && ea == eb,
        _ => false,
    }
}

/// One side's classifications of a face pair: the first face's or the second's.
fn side_classes<O>(pair: &FacePairIntersection<O>, second: bool) -> &[CurveClassification<O>] {
    if second {
        &pair.3.cc2
    } else {
        &pair.3.cc1
    }
}

/// The handle an edge was first listed under, and the face pairs that cut one of its
/// faces, each with whether the other operand's face is exact.
type EdgePairs<O> = (O, Vec<(usize, bool)>);

/// An interval to classify as on its edge: the pair, the curve, the interval, and the
/// parameters on the edge its two ends drop onto.
type Run = (usize, usize, usize, [f64; 2]);

/// For each open B-spline edge of either operand whose grazing curves from the other
/// operand's faces, all of them exact, lie within one certified distance of the edge, under
/// [`LIMIT`] body tolerances: raises the edge's tolerance to that distance and classifies
/// those intervals as on the edge (module docs). Returns the number of intervals
/// classified.
///
/// # Errors
///
/// Those of the curve evaluations, the drops and the tolerance setter; cancellation.
pub(super) fn merge_runs_beside_edges<O: ClassObject + Ord>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    intersections: &mut [FacePairIntersection<O>],
) -> Result<usize> {
    crate::profile::profile_scope!(k, "boolean::merge_runs_beside_edges");
    // the pairs that cut a face of each open B-spline edge, by the edge's operand and the
    // edge, with the handle the edge was first listed under; each pair with whether the
    // other operand's face is exact
    let mut spline: BTreeMap<(bool, EdgeId), bool> = BTreeMap::new();
    let mut pairs_of: BTreeMap<(bool, EdgeId), EdgePairs<O>> = BTreeMap::new();
    for (pi, pair) in intersections.iter().enumerate() {
        if pair.2 {
            continue;
        }
        for second in [false, true] {
            // a side with no interval inside its face has nothing to merge
            let inside = side_classes(pair, second).iter().any(|cc| {
                (0..cc.size()).any(|ll| {
                    cc.at(ll)
                        .is_ok_and(|i| i.mid.point_class() == PointClassType::Face)
                })
            });
            if !inside {
                continue;
            }
            let (face, other) = if second {
                (pair.1, pair.0)
            } else {
                (pair.0, pair.1)
            };
            // only an exact face of the other operand tells where the edge should lie
            let exact = match brep.topology_entity(other) {
                Some((ob, EntityRef::Face(f))) => match face::surface(ob, f)? {
                    Some(surface) => surface.is_analytic()?,
                    None => false,
                },
                _ => false,
            };
            for e in brep.face_edges(face)? {
                let Some((eb, id)) = edge_of(&*brep, e) else {
                    continue;
                };
                let is_spline = if let Some(known) = spline.get(&(second, id)) {
                    *known
                } else {
                    let found = edge::curve(eb, id)?
                        .is_some_and(|c| matches!(c.kind(), CurveKind::BSpline(_)));
                    spline.insert((second, id), found);
                    found
                };
                if is_spline {
                    pairs_of
                        .entry((second, id))
                        .or_insert_with(|| (e, Vec::new()))
                        .1
                        .push((pi, exact));
                }
            }
        }
    }

    let mut merged = 0_usize;
    for ((second, _), (e, pairs)) in pairs_of {
        k.check_cancelled(OP)?;
        let Some((eb, id)) = edge_of(&*brep, e) else {
            continue;
        };
        let (edge_tol, body_tol) = (edge::tolerance(eb, id)?, eb.tolerance());
        let limit = LIMIT * body_tol;

        // whether an end is classified to the edge or to one of its vertices
        let on_edge = |class: PointClassType, object: Option<O>| -> bool {
            match (class, object) {
                (PointClassType::Edge, Some(o)) => same_edge(&*brep, o, e),
                (PointClassType::Vertex, Some(o)) => brep
                    .topology_entity(o)
                    .and_then(|(vb, ent)| match ent {
                        EntityRef::Vertex(v) if core::ptr::eq(vb, eb) => Some(v),
                        _ => None,
                    })
                    .is_some_and(|v| {
                        edge::start_vertex(eb, id).ok().flatten() == Some(v)
                            || edge::end_vertex(eb, id).ok().flatten() == Some(v)
                    }),
                _ => false,
            }
        };
        // The rule needs a piece of an exact face that leaves the edge and returns to it
        // (`any_returns` below). Where no interval has both its ends on the edge, the edge
        // is left as it is whatever the distances are, so none is measured: reading the
        // ends' classes costs nothing, a certified distance costs drops onto the edge.
        let mut may_return = false;
        'scan: for &(pi, exact) in &pairs {
            let Some(pair) = intersections.get(pi).filter(|_| exact) else {
                continue;
            };
            for cc in side_classes(pair, second) {
                for ll in 0..cc.size() {
                    let ivl = cc.at(ll)?;
                    if ivl.mid.point_class() == PointClassType::Face
                        && on_edge(ivl.start.point_class(), ivl.start.object())
                        && on_edge(ivl.end.point_class(), ivl.end.object())
                    {
                        may_return = true;
                        break 'scan;
                    }
                }
            }
        }
        if !may_return {
            continue;
        }
        // every interval inside the edge's faces: the near ones parallel to the edge at both
        // ends are the chain along it; another one that grazes the edge stops the rule
        let mut runs: Vec<Run> = Vec::new();
        let mut gap = 0.0_f64;
        let mut any_returns = false;
        let mut all_near = true;
        'pairs: for &(pi, exact) in &pairs {
            let Some(pair) = intersections.get(pi) else {
                continue;
            };
            for (kk, cc) in side_classes(pair, second).iter().enumerate() {
                for ll in 0..cc.size() {
                    let ivl = cc.at(ll)?;
                    if ivl.mid.point_class() != PointClassType::Face {
                        continue;
                    }
                    let touches = [
                        on_edge(ivl.start.point_class(), ivl.start.object()),
                        on_edge(ivl.end.point_class(), ivl.end.object()),
                    ];
                    // no bound: the piece is imprinted as before
                    let Some((g, params)) =
                        cc.interval_gap_from_edge(k, &*brep, ll, e, edge_tol.max(body_tol), limit)?
                    else {
                        continue;
                    };
                    let tangent = cc.interval_tangent_to_edge(k, &*brep, ll, e, params)?;
                    let grazes = (touches[0] && tangent[0]) || (touches[1] && tangent[1]);
                    // written so that a NaN bound is not near
                    if exact && g < limit && tangent == [true, true] {
                        any_returns |= touches == [true, true];
                        gap = gap.max(g);
                        runs.push((pi, kk, ll, params));
                    } else if grazes || (g < limit && tangent == [true, true]) {
                        // a piece that grazes the edge and is no part of the chain, or a
                        // piece of a chain cut by a fitted face
                        all_near = false;
                        break 'pairs;
                    }
                }
            }
        }
        if !all_near || !any_returns {
            continue;
        }

        brep.set_topology_tolerance(k, e, gap, true, true)?;
        for (pi, kk, ll, params) in runs {
            let Some(pair) = intersections.get_mut(pi) else {
                continue;
            };
            let classes = if second {
                &mut pair.3.cc2
            } else {
                &mut pair.3.cc1
            };
            if let Some(cc) = classes.get_mut(kk) {
                cc.set_interval_on_edge(k, &*brep, ll, e, params)?;
                merged += 1;
            }
        }
    }
    Ok(merged)
}
