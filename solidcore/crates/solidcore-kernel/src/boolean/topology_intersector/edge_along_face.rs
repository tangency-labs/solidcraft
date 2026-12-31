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
//! **Only for an edge that lies along the faces, all of it.** A piece near E at a small angle is
//! no sign that E should lie on G. A plane that dips 1e-3 into the arched top of an extruded bar
//! cuts the bar's end face beside the arch in just such a piece, and what lies between the two is
//! the material the operands share. Taken as on E, the piece was gone, the strip of the top above
//! the plane read as coincident with it, and the intersection came back empty and the cut
//! uncut, up to 5e-3 deep. Two things tell the bead's edge from the arch's:
//! - *E can be off by its construction* ([`is_fitted`]). Where all the faces at E are on analytic
//!   surfaces, E is where they meet, known to its own tolerance, and a piece farther from it than
//!   that is another curve. The bead's walls are fitted nets.
//! - *E stays beside G* ([`lies_along`]). The whole of E is proved within [`ALONG`] body tolerances
//!   of each face whose pieces would be merged, on an enclosure. The bead's edges are, their steep
//!   ends included (6.5e-3 off the cylinder at radius 40, where the chain is under 5e-3); the arch
//!   leaves the plane by its whole height. This is what tells them apart where the arch comes from
//!   a file as a net.
//!
//! Where either fails the curves are imprinted as before.
//!
//! **An edge that runs flush with G for a stretch is left to the rule**, whatever its faces are. No
//! curve crosses the wall where the flush stretch ends, so a wall that leaves G there and dips
//! through it by up to a few hundred body tolerances has an open intersection loop. The merge
//! closes the loop by raising the tolerance of the wall's edge until the dip lies on G as well, and
//! the wall from the flush stretch to the first crossing is then one face that coincides with G. A
//! union that keeps the wall's copy of that face loses what the dip leaves out of the other
//! operand. With the curves beside the edge imprinted, that face ends at the first crossing, and
//! more unions came out so than with the rule. The rule stays until the end of the flush stretch is
//! imprinted.
//!
//! **A bulging edge.** Not upstream (tangency-labs/solidcraft#44374). The bound of [`lies_along`]
//! is read off the edge's control polygon. The arc between two pieces of a round whose radius
//! changes stands a little askew: a cut whose side runs through the arc's ends leaves the arc by
//! 0.005 and its polygon by 0.012, past the limit. The curve beside the arc is then imprinted, and
//! most cuts build with it. Some are refused, as the sliver between the two is no wider than half a
//! hundredth. So such a cut is noted ([`crate::kernel::ContactReadings::along_bulging_edges`]), and
//! an operation that is refused is done again with the arc itself measured (its polygon halved
//! [`HALVINGS`] times) and the curve taken as on it. That is only for an edge whose two faces run on
//! into each other within [`RUNS_ON`]: the sliver given up lies along both, off either by no more
//! than its width times that angle. Under an arched top the faces meet at a right angle and the
//! sliver is material of its own, so nothing changes there.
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
//! # An edge both operands have
//!
//! Not upstream (tangency-labs/solidcraft#36677): where the two operands share an edge, E of
//! one and E' of the other, the curve in which a face F at E and a face G at E' cross runs
//! along that edge, and is dropped ([`drop_runs_beside_shared_edges`]).
//!
//! **The case.** A lofted half is joined to its mirror image. The two cut faces coincide and
//! the walls F and G that end on them share the cut edge. The walls lean only 6° to 7° out of
//! the mirror plane, so they cross at about 13°. Two surfaces known within `t` that cross at
//! an angle `a` fix their curve within about `t / sin a` across it, so the computed curve
//! weaves about the shared edge, up to 1.4e-4 beside it against a body tolerance of 1e-5.
//! Each piece beside it was imprinted on both walls, the edge had the four walls' slivers
//! around it, and the join was refused ("wrong sector").
//!
//! **The rule.** E and E' are shared when some curve of the intersection is E from end to end
//! on one operand and E' from end to end on the other (here that of each wall with the other
//! half's cut face). Of a curve of F and G, take every interval with both its ends on E (or
//! its vertices) on F and on E' (or its vertices) on G. When one of them is inside both faces,
//! and every one is proved within [`SHARED_LIMIT`] body tolerances of E and of E'
//! ([`CurveClassification::interval_gap_from_edge`]), they are all second readings of the
//! shared edge: E and E' take the largest distance as their tolerance and the intervals are
//! dropped. The curve that is the edge from end to end imprints it on both operands, and the
//! dropped intervals end on nothing but that edge, so no other split is lost. Otherwise the
//! curve is imprinted as before.
//!
//! F and G may be fitted nets here. The shared edge says where the boundary is, which is what
//! the rule above needs an exact face for. The screw groove of #23570 shares no edge with its
//! tool along the thread, so it stays as it was.
//!
//! ARGUED, not proven: F and G are within tolerance of each other all over the sliver between
//! the edge and the curve. They meet on both its sides, so across a width `g` they part by at
//! most `c g^2 / 8`, with `c` the difference of their curvatures there: at the limit
//! (1e-3 at a body tolerance of 1e-5) that is under the tolerance for every `c` up to 80 per
//! unit of length, a radius of 0.0125.
//!
//! Not covered: an edge of a face on a net that is within [`ALONG`] body tolerances of G over its
//! whole length by design (an arch under 1e-2 high, read from a file as a net) is still taken for
//! one that should lie on G. And the bead of the first rule at other sizes can still fail where a
//! steep piece at the bead's end meets the raised edge (radius 30 with height 8, radius 28 with
//! height 8).

use std::collections::BTreeMap;

use crate::curve::curve::p2::CurveKind;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::tol::LARGE_SMALL_SIZE_RATIO;
use crate::intersect::curve_class::p1::{CurveClassification, CurveInterval};
use crate::intersect::point_class::{ClassGeometry, ClassObject, PointClassType};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::query::continuity::edge_seam_normal_angle;
use crate::query::curve_surface_gap::curve_surface_gap_bound_within;
use crate::surface::implicit::{curve_off_bound, AnalyticSupport};
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face;
use crate::topology::{edge, Brep, EdgeId, VertexId};
use crate::EntityRef;

use super::coincident_strip::FacePairIntersection;
use super::duplicate_edge_run::{edge_ends, end_on_edge, is_whole_edge};
use super::p2::IntersectorBrepP2;

const OP: &str = "boolean::topology_intersector::edge_along_face::merge_runs_beside_edges";
const OP_SHARED: &str =
    "boolean::topology_intersector::edge_along_face::drop_runs_beside_shared_edges";

/// The tolerance the rule may give an edge, in body tolerances: half of
/// [`LARGE_SMALL_SIZE_RATIO`] (module docs, "The limit").
const LIMIT: f64 = 0.5 * LARGE_SMALL_SIZE_RATIO;

/// How far from a face an edge that should lie on it may stray anywhere, in body tolerances: at
/// [`LARGE_SMALL_SIZE_RATIO`] no tolerance the kernel's check accepts puts the edge on the face
/// (module docs, "Only for an edge that lies along the faces, all of it"). Its chain is held to
/// [`LIMIT`]; its steep ends, imprinted as they are, may stray farther.
const ALONG: f64 = LARGE_SMALL_SIZE_RATIO;

/// How often a second look at a bulging edge halves it ([`lies_along`]).
const HALVINGS: usize = 3;

/// The most the normals of the two faces at a bulging edge may part (radians, read at stations
/// along it) for the faces to run on into each other (module docs, "A bulging edge").
const RUNS_ON: f64 = 0.3;

/// How far beside an edge both operands have a curve may run and still be that edge, in body
/// tolerances (module docs, "An edge both operands have"): over a wider strip two faces of
/// small radius could part by more than the tolerance.
const SHARED_LIMIT: f64 = 0.1 * LARGE_SMALL_SIZE_RATIO;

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

/// For each open B-spline edge of either operand whose grazing curves from the other operand's
/// faces, all of them exact, lie within one certified distance of the edge, under [`LIMIT`] body
/// tolerances, and which either may be off by its own construction ([`is_fitted`]) and lies along
/// those faces over its whole length ([`lies_along`]), or runs flush with one of them for a
/// stretch: raises the edge's tolerance to that distance and classifies those intervals as on the
/// edge (module docs). Returns the number of intervals classified.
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
        // whether the edge runs flush with one of those faces somewhere
        let mut flush = false;
        for &(pi, exact) in &pairs {
            let Some(pair) = intersections.get(pi).filter(|_| exact) else {
                continue;
            };
            for cc in side_classes(pair, second) {
                for ll in 0..cc.size() {
                    let ivl = cc.at(ll)?;
                    let returns = on_edge(ivl.start.point_class(), ivl.start.object())
                        && on_edge(ivl.end.point_class(), ivl.end.object());
                    match ivl.mid.point_class() {
                        PointClassType::Face => may_return |= returns,
                        PointClassType::Edge => {
                            flush |= on_edge(PointClassType::Edge, ivl.mid.object());
                        }
                        _ => {}
                    }
                }
            }
        }
        if !may_return || !(flush || is_fitted(eb, id)?) {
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
        // The chain is the edge's own error only where the edge should lie on the faces that cut
        // it: a chain beside an edge that leaves them bounds material of its own
        let mut cutting: Vec<&Surface> = Vec::new();
        let mut last = None;
        for &(pi, ..) in &runs {
            if last.replace(pi) == Some(pi) {
                continue;
            }
            let Some(pair) = intersections.get(pi) else {
                continue;
            };
            let other = if second { pair.0 } else { pair.1 };
            if let Some((ob, EntityRef::Face(f))) = brep.topology_entity(other) {
                cutting.extend(face::surface(ob, f)?);
            }
        }
        if !flush && !lies_along(k, eb, id, &cutting, ALONG * body_tol, 0)? {
            // (#44374) an edge that bulges may lie there though its control polygon does not
            // (module docs, "A bulging edge"); one that cannot be measured does not
            let along = lies_along(k, eb, id, &cutting, ALONG * body_tol, HALVINGS);
            k.check_cancelled(OP)?;
            if !along.unwrap_or(false) {
                continue;
            }
            // (an edge with one face, or whose faces' angle cannot be read, does not run on)
            let angle = edge_seam_normal_angle(k, eb, id).ok().flatten();
            k.check_cancelled(OP)?;
            if angle.is_none_or(|a| a > RUNS_ON) {
                continue;
            }
            let readings = k.contact_readings();
            if !readings.runs_along_bulges() {
                readings.note_cut_beside_bulge();
                continue;
            }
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

/// Whether edge `e` may lie off its place by the error of its own construction: one of its faces
/// is on a fitted surface, or on none. Between analytic surfaces only, the edge is where they
/// meet, known to its own tolerance (module docs, "Only for an edge that lies along the faces").
///
/// # Errors
///
/// Those of the edge's face walk and of the surfaces' kinds.
fn is_fitted(b: &Brep, e: EdgeId) -> Result<bool> {
    for f in edge::faces(b, e, None)? {
        let exact = match face::surface(b, f)? {
            Some(surface) => surface.is_analytic()?,
            None => false,
        };
        if !exact {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the B-spline edge `e` is proved within `limit` of each of `surfaces` over its whole
/// length, on an enclosure: of a plane, a cylinder or a cone as it runs on past its face
/// ([`curve_off_bound`]), of any other surface over its own domain
/// ([`curve_surface_gap_bound_within`]). `false` where no bound is found. A piece whose bound is not
/// under `limit` is halved up to `halvings` times: the first bound is that of the control polygon,
/// up to about 2.4 times an arc's own distance, and three halvings come within a few percent of it.
///
/// # Errors
///
/// Those of the edge and domain queries, the curve's copy and trim, and the bounds; the kernel's
/// unported and cancelled statuses.
fn lies_along(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    surfaces: &[&Surface],
    limit: f64,
    halvings: usize,
) -> Result<bool> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(false);
    };
    let whole = edge::interval(b, e)?;
    for surface in surfaces {
        let support = AnalyticSupport::of(surface).map(|s| s.implicit());
        let mut parts = vec![(whole, halvings)];
        while let Some((mut interval, left)) = parts.pop() {
            k.check_cancelled(OP)?;
            let mut piece = curve.copy(k)?;
            if !interval.are_same(&piece.natural_interval()) {
                piece.trim(k, &mut interval, TrimMode::Notify)?;
            }
            let CurveKind::BSpline(piece) = piece.kind() else {
                return Ok(false);
            };
            let unbounded = match &support {
                Some(implicit) => curve_off_bound(piece, implicit)?,
                None => None,
            };
            let gap = if unbounded.is_some() {
                unbounded
            } else {
                let domain = surface.natural_uv_domain_with_nurb(k)?;
                let range = [interval.min(), interval.max()];
                let within = [limit, limit];
                curve_surface_gap_bound_within(
                    k, surface, &domain, piece, range, limit, within, false,
                )?
            };
            // written so that a NaN bound is not near
            if gap.is_some_and(|g| g < limit) {
                continue;
            }
            // (the other bound halves by itself)
            if left == 0 || unbounded.is_none() {
                return Ok(false);
            }
            let middle = 0.5 * (interval.min() + interval.max());
            parts.push((Extent1d::from_min_max(interval.min(), middle), left - 1));
            parts.push((Extent1d::from_min_max(middle, interval.max()), left - 1));
        }
    }
    Ok(true)
}

/// An edge's ends, with its B-rep and the edge.
type EdgeEnds<'g> = (&'g Brep, EdgeId, VertexId, VertexId);

/// The pair of `shared` edges a curve's interval leaves and returns to: on each side
/// (`on_1`, `on_2`) both its ends are classified to that side's edge or to one of its
/// vertices.
fn shared_edge_beside<O: ClassObject>(
    g: &impl ClassGeometry<O>,
    shared: &[[O; 2]],
    [on_1, on_2]: [&CurveInterval<O>; 2],
) -> Option<[O; 2]> {
    let beside = |ivl: &CurveInterval<O>, e: O| {
        edge_ends(g, e).is_some_and(|ends: EdgeEnds<'_>| {
            end_on_edge(g, ends, ivl.start.point_class(), ivl.start.object())
                && end_on_edge(g, ends, ivl.end.point_class(), ivl.end.object())
        })
    };
    shared
        .iter()
        .copied()
        .find(|&[a, b]| beside(on_1, a) && beside(on_2, b))
}

/// The edge pairs (one edge of each operand) that some curve of the intersection is from end
/// to end on both operands, the first operand's edge first.
///
/// # Errors
///
/// Cancellation; those of the classification reads.
fn shared_edges<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &[FacePairIntersection<O>],
) -> Result<Vec<[O; 2]>> {
    let mut shared: Vec<[O; 2]> = Vec::new();
    for (_, _, _, fi, _) in intersections {
        k.check_cancelled(OP_SHARED)?;
        for (c1, c2) in fi.cc1.iter().zip(&fi.cc2) {
            for ll in 0..c1.size().min(c2.size()) {
                let (i1, i2) = (c1.at(ll)?, c2.at(ll)?);
                let (Some(a), Some(b)) = (i1.mid.object(), i2.mid.object()) else {
                    continue;
                };
                let whole = |ivl: &CurveInterval<O>, e: O| {
                    edge_ends(g, e).is_some_and(|ends| is_whole_edge(g, ivl, ends))
                };
                if whole(i1, a)
                    && whole(i2, b)
                    && !shared
                        .iter()
                        .any(|&[x, y]| same_edge(g, x, a) && same_edge(g, y, b))
                {
                    shared.push([a, b]);
                }
            }
        }
    }
    Ok(shared)
}

/// Drops the curves of two faces that run beside an edge the two operands share (module
/// docs, "An edge both operands have"), and raises the tolerances of the edge's two copies
/// to the certified distance of those curves. Returns the number of intervals dropped.
///
/// # Errors
///
/// Those of the curve evaluations, the drops and the tolerance setter; cancellation.
pub(super) fn drop_runs_beside_shared_edges<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    intersections: &mut [FacePairIntersection<O>],
) -> Result<usize> {
    crate::profile::profile_scope!(k, "boolean::drop_runs_beside_shared_edges");
    let inside = |ivl: &CurveInterval<O>| ivl.mid.point_class() == PointClassType::Face;
    // (read only when a curve that leaves an edge and returns to it is there)
    let mut shared: Option<Vec<[O; 2]>> = None;
    let mut dropped: Vec<[usize; 3]> = Vec::new();
    let mut raises: Vec<(O, f64)> = Vec::new();
    for (pi, (_, _, are_coincident, fi, _)) in intersections.iter().enumerate() {
        if *are_coincident {
            continue;
        }
        k.check_cancelled(OP_SHARED)?;
        for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
            let size = c1.size().min(c2.size());
            let mut leaves = false;
            for ll in 0..size {
                leaves |= inside(c1.at(ll)?) && inside(c2.at(ll)?);
            }
            if !leaves {
                continue;
            }
            let shared = match &mut shared {
                Some(found) => found,
                none => none.insert(shared_edges(k, &*brep, intersections)?),
            };
            // the intervals beside each shared edge, with whether one is inside both faces
            let mut beside: Vec<([O; 2], bool, Vec<usize>)> = Vec::new();
            for ll in 0..size {
                let ivls = [c1.at(ll)?, c2.at(ll)?];
                let Some(edges) = shared_edge_beside(&*brep, shared, ivls) else {
                    continue;
                };
                let leaves = ivls.into_iter().all(inside);
                match beside.iter_mut().find(|(e, _, _)| *e == edges) {
                    Some((_, any, list)) => {
                        *any |= leaves;
                        list.push(ll);
                    }
                    None => beside.push((edges, leaves, vec![ll])),
                }
            }
            for (edges, _, list) in beside.into_iter().filter(|(_, leaves, _)| *leaves) {
                let mut gaps = [0.0_f64; 2];
                let mut all_near = true;
                'edges: for ((cc, e), gap) in [c1, c2].into_iter().zip(edges).zip(&mut gaps) {
                    let Some((eb, id)) = edge_of(&*brep, e) else {
                        all_near = false;
                        break;
                    };
                    let (edge_tol, body_tol) = (edge::tolerance(eb, id)?, eb.tolerance());
                    let limit = SHARED_LIMIT * body_tol;
                    for &ll in &list {
                        let found = cc.interval_gap_from_edge(
                            k,
                            &*brep,
                            ll,
                            e,
                            edge_tol.max(body_tol),
                            limit,
                        )?;
                        match found {
                            // written so that a NaN bound is not near
                            Some((g, _)) if g < limit => *gap = gap.max(g),
                            _ => {
                                all_near = false;
                                break 'edges;
                            }
                        }
                    }
                }
                if !all_near {
                    continue;
                }
                dropped.extend(list.into_iter().map(|ll| [pi, ci, ll]));
                raises.extend(edges.into_iter().zip(gaps));
            }
        }
    }
    for (e, gap) in raises {
        let raise = match edge_of(&*brep, e) {
            Some((eb, id)) => edge::tolerance(eb, id)? < gap,
            None => false,
        };
        if raise {
            brep.set_topology_tolerance(k, e, gap, true, true)?;
        }
    }
    // (removed from the last interval of each curve, so the earlier indices hold)
    dropped.sort_unstable();
    for &[pi, ci, ll] in dropped.iter().rev() {
        let Some((_, _, _, fi, _)) = intersections.get_mut(pi) else {
            continue;
        };
        for cc in [fi.cc1.get_mut(ci), fi.cc2.get_mut(ci)]
            .into_iter()
            .flatten()
        {
            cc.remove_at(ll)?;
        }
    }
    Ok(dropped.len())
}
