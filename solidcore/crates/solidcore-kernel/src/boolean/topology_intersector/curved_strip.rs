//! Not upstream (tangency-labs/solidcraft#18166, generalising #15718's
//! [`super::coincident_strip`] to a curved face): a surface/surface curve of a face pair
//! that runs, inside a face A, from an end of an edge E of A to A's boundary next to E's
//! other end, over a strip of A that lies within the intersection tolerance of the other
//! face's surface B, is no event: the pair's intersection there is E, which already lies
//! on B, and the curve is dropped from the pair before any edge or vertex definition is
//! made of it ([`drop_strip_crossings`]).
//!
//! A face A that leaves B tangentially along E (a rolling-ball blend leaving the cone it
//! rolls on, whose neighbour across E is B's coincident piece) lies within the tolerance
//! of B over a strip beside E. The surface/surface intersection of A and B is then fixed
//! only to that strip: the marching finds a curve C anywhere in it, from E's end X to the
//! point where it crosses A's boundary edge N next to E's other end V. C cuts a strip off
//! A that is within the tolerance of B (so of A's coincident neighbour) everywhere, and
//! leaves C's end on N and V as two vertices farther apart than any tolerance, which the
//! later merge cannot relate (`make_faceuse`: "the related vertex is not an end of the
//! edge use"). Within the tolerance, E and C are one intersection: E is kept (it is
//! imprinted on B by the coincident pair of B and A's neighbour), C is dropped, and C's
//! end is never made a vertex, so it and V need not be related.
//!
//! C may also run within the tolerance of E from X before it leaves E: its classification
//! on A then reads that stretch as on E and starts C's interval inside A at the point P
//! on E where C leaves it (an end classified on E, not at X). The strip is then the one
//! beside E's piece from P to V, and the same certificate decides it with that piece of
//! E's trim in place of the whole trim. Only C's interval inside A, from P, is dropped;
//! C's stretch along E stays, so P stays an end on E, a kept edge it lies on within the
//! tolerance (no event left far from anything it must be related to, unlike C's end on
//! N, which the event check on N guards).
//!
//! C may also touch A's boundary within the tolerance on its way, at a point J inside the
//! side edge N0 or N: its classification on A then splits it there into two intervals in
//! A, neither of which runs from E's side to the far side, so neither bounds a strip by
//! itself (MEASURED on a G2 round's join at the boss's foot: C leaves N0, dips 4.9e-4 into
//! the band and comes back to N0 within the tolerance after 3.3e-3, then runs 24 mm down
//! the band to N). A run of consecutive intervals of C in A, each running inside A and each
//! meeting the next at one parameter of C where both ends are classified on one edge of A,
//! is then decided as the one interval from the first's start to the last's end (at most
//! [`MAX_RUN`] intervals; each interval alone is tried first, so a strip one interval bounds
//! is decided as before). The certificate below holds for it unchanged: C's UV curve over
//! the run's whole range is one continuous piece of the boundary (one UV curve over one
//! parameter range, boxed and tied to C by the gap over that range), so the boundary is
//! still one closed curve. It touches itself where C meets a side piece at J, which cuts it
//! into lobes: the slab enclosure bounds every point the closed curve encloses, in any
//! lobe (a vertical line through such a point meets the curve on both sides of it), so the
//! proof needs no simple curve. Dropping the run also removes J as an event of the pair,
//! which is safe on the same terms as C's end on N: each junction must lie, at both its
//! parameters, inside the piece of N0 or N that the event check reads, which then finds no
//! interval of the intersection ending there other than the run's own (PROVEN by the
//! checks: a junction on any other edge, or outside its piece, refuses the run).
//!
//! **A corner.** The strip may also have no edge E at all (tangency-labs/solidcore#3747).
//! Where A meets B only at a vertex X of A, and a face at X is B's coincident piece (the
//! corner patch where a round over a slab's end runs over a curvature-continuous round of
//! its side: both rounds are tangent to the slab's top there), A is tangent to B at X and
//! lies within the tolerance of it over a whole corner beside X. A's surface is known only
//! to its fit there, and a fit that rises over B by far less than the tolerance (MEASURED
//! 3e-10) makes the marching find a curve C from X to a point J on A's edge N at X, 0.0112
//! along it, which cuts a sliver 7.5e-5 wide off A. Within the tolerance A meets B at X
//! alone: X is imprinted on B by the coincident pair, and C is dropped. The region is
//! bounded by C and N's piece from X to J (or, where C starts on another edge N0 of A at X,
//! by N0's piece, C and N's piece), and the certificate below decides it with E's trim
//! left out: the pieces close at X, one vertex, by identity. A curve that leaves the
//! corner past the tolerance on either side of B is a crossing, and stays.
//!
//! So is a curve the tolerance alone cannot tell from that sliver. This rule holds only
//! where B's surface passes through X itself, within the rounding of reading it
//! ([`passes_through`]). With B δ below X, δ within the tolerance, the whole corner is still
//! within the tolerance of B, yet the curve on A is a real part of the crossing: it joins
//! the curves B makes on the faces beside A, about √(2rδ) from X on a face of radius r
//! (7.7e-4 for δ = 1e-7 on a round of 3), and those end on it. Dropped, they end on
//! nothing and the union is refused. Whether the fit's sliver is there or not, such a B is
//! left as it was found.
//!
//! The decision is a certificate over A's strip, not a sample. A's surface `S` is its net
//! (a B-spline face's own surface, or a blend's or sweep's certified net) plus the net's
//! certified distance from its definition, `ε` (0 for a plain B-spline face). A round built
//! with "Certify geometry" off states a sampled `ε`: [`drop_strip_crossings`] takes it as
//! stated, so its certificate then holds given that bound; the rule for a detour beside a
//! coincident copy asks for a proved one ([`detour_faces`]). The strip is
//! the region of A's parameter plane bounded by E's trim on A, C's UV curve on A over the
//! curve's interval, and the piece of N's trim on A between V and C's end. E's trim and
//! N's are A's own boundary (a face is the region its trims bound), so that region is A's
//! strip beside E whatever the edges' 3D curves are. Two of the pieces are also tied to
//! their 3D curves at the same parameters by [`curve_uv_gap_bound`] (`sup |C(t) −
//! S(W(t))|` enclosed over the whole piece in rounded interval arithmetic, plus `ε`):
//! C's UV curve within the tolerance of C (PROVEN: the curve dropped is the one whose UV
//! image bounds the strip), and N's trim over the piece within the tolerance plus N's
//! tolerance of N's curve (PROVEN: the piece the event check below reads in N's 3D
//! parameters is the strip's side). E needs no such tie and has none: its trim is checked
//! only at its ends against E's vertices (MEASURED on the #18166 join: E's trim lies a
//! certified 3.77e-5 from E's curve, over E's 1e-5 tolerance, a defect of that B-rep the
//! certificate does not rest on). E's trim is assumed to share E's parameter interval:
//! it is cut over that interval, and its two ends are the ones checked against E's
//! vertices, so a trim parametrised otherwise is refused in practice by those checks (the
//! same assumption as for N's trim over N's piece). Each piece is cut into equal
//! parameter pieces, and each of those lies in the box of its certified hull points (`Curve::piece_hull_points`, their coordinates' errors added); where two
//! pieces meet, the segment closing the gap between their ends lies in the box of their
//! end boxes. So the closed boundary lies in the union of those boxes. The span of the
//! boxes in u is cut into equal slabs: a vertical line through the strip meets it between
//! points of its boundary on that line, each in a box meeting the slab, so the strip over
//! a slab lies in the slab times the span in v of the boxes meeting it. Every box must lie
//! in the net's domain (within the extraction's snapping), so no piece of the boundary
//! runs past a seam. A's surface over that box is the restriction of its net: the net's
//! sub-patch over the box (extracted by knot insertion and checked to cover it) is
//! enclosed against B's implicit equation by `implicit::off_surface_bound` (the Bernstein
//! coefficients of the equation, their rounding and the extraction's counted, turned into
//! a distance by the cone's least radius over the patch). When the largest of those bounds
//! plus `ε` is within the tolerance, every point of the strip is within the tolerance of
//! B's surface (PROVEN for the surface, given that the strip is what the three pieces
//! bound).
//!
//! The region is the strip's, not its complement (PROVEN by the checks that refuse
//! otherwise): V's end of N is found by vertex identity, and an N that starts and ends at
//! V is refused ([`end_at`]); the two UV points where two pieces meet (one 3D point) must
//! be less than half the net's domain apart in each direction, so a junction across a
//! periodic seam (where they are a period apart) is refused ([`junction`]); and every box
//! lies in the net's domain. In the parameter plane the three pieces and the junction
//! segments are then one closed curve in the domain, which bounds one region.
//!
//! The drop removes C's end P on N as an event. It is refused while any other interval of
//! any face pair in the intersection ends on N inside the certified piece of N, or at N's
//! end away from V when the piece reaches it ([`event_in_piece`]): such an event would be
//! left on N with nothing from A to relate it to (the class of failure this rule fixes).
//!
//! What is ARGUED, not proven: that the strip lies over B's face, not only its surface: E
//! and C both lie on B's face (E imprinted by the coincident pair, C classified inside
//! it).
//!
//! A crossing past the tolerance is not dropped: where A's points between E and C reach
//! farther from B than the tolerance (A passes to B's other side there, or leaves B before
//! C), the bound exceeds it and the curve stays (the unit test
//! `a_strip_off_b_keeps_its_curve`). A that changes sides of B along C but stays within
//! the tolerance of B between E and C is dropped: at that tolerance A meets B along E and
//! the strip, the case of a face that leaves B tangentially at C, and A past C is off B
//! either way.
//!
//! A plane A that leaves a cylinder or cone B at a shared corner edge by a tiny angle `s`
//! (tangency-labs/solidcraft#41702: a wall whose corner stands 8e-6 mm off its line) meets it
//! again `2 r s` further on, and is nowhere deeper in it than `r s² / 2`. When that is within
//! the tolerance, the second contact C is no event either, though it may be read anywhere
//! along the strip. The strip is enclosed as between two planes, from the 3D hulls of its
//! boundary pieces, but against the round wall ([`Wall::holds`]). Two things differ from the
//! planar strip:
//! - C may end inside A on B's rim, where B stops and A goes on. E crosses the rim beside it
//!   ([`Strip::run_to_rim`]); the segment between the two points closes the strip, and lies in
//!   the hull of its corners. An event on the rim between them refuses the strip.
//! - Other curves' runs along A's edges (A's neighbours on B's) are split where they pass
//!   C's end, by the same reading within the tolerance. Such a split has the same objects on
//!   both its sides ([`splits_a_run`]), so it is no event of its own: it does not refuse the
//!   strip, and goes with C. So does every other such split within the tolerance of an end of
//!   C ([`Strip::splits_beside_ends`]): where C ends on A's edge and B's rim at once, a pair
//!   may read that end a hair past N's piece, or on the edge beside N.
//!
//! Nothing is made on the B-rep while deciding: the trims used must already exist (the
//! curve's classification against A makes them), so a refused candidate leaves the
//! B-rep as upstream's path finds it.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`drop_strip_crossings`] (super) | none (own design) |
//!
//! Deviations: not upstream at all; always on. B is a plane or a cone (a cylinder
//! included), A a B-spline face (with or without a kept definition) or a procedural
//! blend; or A is a plane and B a plane (tangency-labs/solidcraft#35134) or a cone
//! (tangency-labs/solidcraft#41702), where the distance to B's surface is bounded directly
//! from the certified 3D hulls of the strip's boundary pieces (between two planes plus
//! [`boundary_slack`]) without needing UV trims, after confirming that the coincident pair
//! imprints each chain edge piece onto B and that the curve runs inside B's interior, and
//! clearing the abutting end on A of any immediately adjacent exterior (`Unknown`) overshoot
//! interval on the same curve when the strip is dropped; every other pair is intersected as
//! upstream does. No recursion.

use crate::curve::curve::p2::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::solution_array::SolutionObject;
use crate::intersect::curve_class::p1::{CurveClassification, CurveInterval};
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::geom::Rectangle;
use crate::nurbs::math::gamma;
use crate::nurbs::nurbs_crv::{is_clamped, nonempty_spans};
use crate::nurbs::srf_basic::Surface as NurbSurface;
use crate::nurbs::srf_tool::p1::{extract_patch, snap as patch_snap};
use crate::query::curve_surface_gap::curve_uv_gap_bound;
use crate::surface::implicit::{off_surface_bound, AnalyticSupport, Implicit};
use crate::surface::offset_wall::kept_bound_proved;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::brep::p1::uv_copy_3d;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertex, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, VertexId};
use crate::EntityRef;

use super::coincident_strip::{boundary_slack, FacePairIntersection, PlanePos};
use super::duplicate_edge_run::merge_interval_with_next;
use super::p1::can_imprint;
use super::p2::IntersectorBrepP2;

const OP: &str = "boolean::topology_intersector::curved_strip::drop_strip_crossings";

/// Drops from each face pair that is not coincident every curve interval, or run of
/// intervals of one curve joined on an edge of the first face, that runs over a strip of
/// one face within `tol` of the other face's surface, beside an edge of the first face that
/// the coincident pair of its neighbour and the other face imprints (module docs). The
/// intervals are removed from both faces' classifications.
///
/// Returns the number of intervals dropped.
///
/// # Errors
///
/// Those of the curve and surface evaluations, the topology walks and the enclosure;
/// cancellation.
pub(super) fn drop_strip_crossings<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    intersections: &mut [FacePairIntersection<O>],
    tol: f64,
) -> Result<usize> {
    let coincident: Vec<(O, O)> = intersections
        .iter()
        .filter(|x| x.2)
        .map(|x| (x.0, x.1))
        .collect();
    if coincident.is_empty() {
        return Ok(0);
    }
    // (decided over the intersection as it stands, then removed: the event check reads
    // every pair)
    // (pair, curve, the first and last interval of each run dropped, and whether A is the
    // pair's first face)
    let mut dropped: Vec<([usize; 4], bool)> = Vec::new();
    // (the splits of other curves' runs that go with them: pair, curve and the interval
    // before the split)
    let mut splits: Vec<[usize; 3]> = Vec::new();
    for (pi, (f1, f2, are_coincident, fi, _)) in intersections.iter().enumerate() {
        if *are_coincident {
            continue;
        }
        k.check_cancelled(OP)?;
        for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
            let Some(curve_h) = c1.curve() else {
                continue;
            };
            let Some(curve) = ClassGeometry::curve(brep, curve_h) else {
                continue;
            };
            // the curve's UV curves on the two faces: the surface/surface curve lists
            // hold them beside the 3D curve
            let [cc_3d, cc_uv1, cc_uv2] = &fi.cc_curves;
            let at = cc_3d.iter().position(|&h| Some(h) == c1.curve());
            let uv_on = |list: &[O]| at.and_then(|j| list.get(j).copied());
            let size = c1.size().min(c2.size());
            let mut ll = 0;
            while ll < size {
                // A is the face the curve runs inside; B the other
                let sides = [
                    (*f2, *f1, false, c2, c1, uv_on(cc_uv2)),
                    (*f1, *f2, true, c1, c2, uv_on(cc_uv1)),
                ];
                let mut last = None;
                // (each side's interval alone first, then the runs)
                for ((fa, fb, a_is_1, ca, cb, uv), runs) in [false, true]
                    .into_iter()
                    .flat_map(|runs| sides.into_iter().map(move |side| (side, runs)))
                {
                    let uv = uv.and_then(|c| ClassGeometry::curve(brep, c));
                    // the interval at `ll` alone, then the runs from it of the curve's
                    // stretches inside A that meet at a point on an edge of A (module docs)
                    let mut run = *ca.at(ll)?;
                    let mut junctions = Vec::new();
                    let mut lm = ll;
                    loop {
                        k.check_cancelled(OP)?;
                        if shape_fits(&run) && (lm > ll) == runs {
                            let strip = Strip {
                                fa,
                                fb,
                                a_is_1,
                                interval: &run,
                                other_interval: cb.at(ll)?,
                                curve,
                                uv,
                                coincident: &coincident,
                                all: intersections,
                                own: [pi, ci, ll, lm],
                                junctions: &junctions,
                                tol,
                            };
                            if let Some(joined) = strip.certified(k, brep)? {
                                splits.extend(joined);
                                last = Some((lm, a_is_1));
                                break;
                            }
                        }
                        if !runs || lm + 1 >= size || lm + 1 - ll >= MAX_RUN {
                            break;
                        }
                        let next = ca.at(lm + 1)?;
                        let Some(j) = run_junction(&run, next) else {
                            break;
                        };
                        junctions.push(j);
                        run.interval =
                            Extent1d::from_min_max(run.interval.min(), next.interval.max());
                        run.end = next.end;
                        lm += 1;
                    }
                    if last.is_some() {
                        break;
                    }
                }
                match last {
                    Some((lm, a_is_1)) => {
                        dropped.push(([pi, ci, ll, lm], a_is_1));
                        ll = lm + 1;
                    }
                    None => ll += 1,
                }
            }
        }
    }
    let mut count = 0;
    for &([pi, ci, ll, lm], a_is_1) in dropped.iter().rev() {
        let Some((_, _, _, fi, _)) = intersections.get_mut(pi) else {
            continue;
        };
        // Clear the abutting end on A of any immediately adjacent exterior (`Unknown`)
        // interval on the same curve so dropping the strip does not leave a stray
        // boundary proto-vertex from the overshoot segment (one interval alone; the
        // neighbours of a run stay as they are).
        let a_cc = if a_is_1 {
            fi.cc1.get_mut(ci)
        } else {
            fi.cc2.get_mut(ci)
        };
        if let (Some(ca), true) = (a_cc, ll == lm) {
            let dropped_ivl = *ca.at(ll)?;
            if let Some(prev) = ll.checked_sub(1) {
                let p = ca.at_mut(prev)?;
                if p.mid.point_class() == PointClassType::Unknown
                    && p.interval.max() == dropped_ivl.interval.min()
                {
                    p.end = PointClassification::new(tol);
                }
            }
            if let Some(next) = ll.checked_add(1) {
                if next < ca.size() {
                    let n = ca.at_mut(next)?;
                    if n.mid.point_class() == PointClassType::Unknown
                        && n.interval.min() == dropped_ivl.interval.max()
                    {
                        n.start = PointClassification::new(tol);
                    }
                }
            }
        }
        for l in (ll..=lm).rev() {
            if let Some(c) = fi.cc1.get_mut(ci) {
                c.remove_at(l)?;
            }
            if let Some(c) = fi.cc2.get_mut(ci) {
                c.remove_at(l)?;
            }
            count += 1;
        }
    }
    // (from the last of each curve, so that the ones before keep their places)
    splits.sort_unstable();
    splits.dedup();
    for [pi, ci, mut ll] in splits.into_iter().rev() {
        k.check_cancelled(OP)?;
        // its place once the intervals before it on its own curve are gone
        let mut gone = false;
        let mut before = 0;
        for ([pd, cd, first, last], _) in &dropped {
            if [pi, ci] != [*pd, *cd] {
                continue;
            }
            if *last < ll {
                before += last + 1 - first;
            } else if *first <= ll + 1 {
                gone = true;
            }
        }
        if gone {
            continue;
        }
        ll -= before;
        let Some((_, _, _, fi, _)) = intersections.get_mut(pi) else {
            continue;
        };
        for c in [fi.cc1.get_mut(ci), fi.cc2.get_mut(ci)]
            .into_iter()
            .flatten()
        {
            merge_interval_with_next(c, ll, None)?;
        }
    }
    Ok(count)
}

/// Test-only seam ([`crate::kernel::StripProbe`]): makes each run the kernel's probe asks
/// for on a copy of the operation's real intersection list `intersections` at the drop's
/// call, and records the number of intervals each drops.
///
/// # Errors
///
/// Those of [`drop_strip_crossings`].
#[cfg(test)]
pub(super) fn probe<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    intersections: &[FacePairIntersection<O>],
) -> Result<()> {
    let runs = match k.strip_probe.lock() {
        Ok(mut p) => core::mem::take(&mut p.runs),
        Err(_) => return Ok(()),
    };
    for run in runs {
        if let Ok(mut p) = k.strip_probe.lock() {
            p.active = Some(run);
        }
        let mut copy = intersections.to_vec();
        let got = drop_strip_crossings(k, brep, &mut copy, run.tol);
        if let Ok(mut p) = k.strip_probe.lock() {
            p.active = None;
            if let Ok(n) = got {
                p.dropped.push(n);
            }
        }
        got?;
    }
    Ok(())
}

/// The active probe run's perturbations ([`crate::kernel::StripProbeRun`]): what is added
/// to the strip's bound, the curve's gap and N's piece's gap, and whether a synthetic
/// event lies on N's piece. None outside the crate's unit tests.
#[cfg(test)]
fn perturbed(k: &Kernel) -> ([f64; 3], bool) {
    k.strip_probe
        .lock()
        .ok()
        .and_then(|p| p.active)
        .map_or(([0.0; 3], false), |r| (r.extra, r.event_on_n))
}

/// See the test build's version: no perturbation. Outside the crate's unit tests this is
/// identically `([0.0; 3], false)`, so every use of it is a no-op there: `x + 0.0` and
/// `x − 0.0` are `x` for the finite values it meets, and the synthetic event is
/// `false && …`.
#[cfg(not(test))]
fn perturbed(_k: &Kernel) -> ([f64; 3], bool) {
    ([0.0; 3], false)
}

/// One candidate: the curve interval `interval` of `curve` as face `fa`'s classification
/// reads it, with the curve's UV curve `uv` on `fa`, against face `fb`; `all` the whole
/// intersection and `own` the interval's place in it (pair, curve, and its first and last
/// interval). A run of intervals (module docs) is read as the one interval from the
/// first's start to the last's end, with the points where they meet in `junctions`.
struct Strip<'a, O> {
    fa: O,
    fb: O,
    a_is_1: bool,
    interval: &'a CurveInterval<O>,
    other_interval: &'a CurveInterval<O>,
    curve: &'a Curve,
    uv: Option<&'a Curve>,
    coincident: &'a [(O, O)],
    all: &'a [FacePairIntersection<O>],
    own: [usize; 4],
    junctions: &'a [Junction<O>],
    tol: f64,
}

/// Where two intervals of a run meet: the edge of A both classify the point on (as
/// classified, not yet read on A's B-rep), and its parameters there as each reads it.
#[derive(Clone, Copy)]
struct Junction<O> {
    edge: O,
    t: [f64; 2],
}

/// The most intervals one run joins.
const MAX_RUN: usize = 4;

/// Where interval `a` of a curve meets the next one `b` on face A, when they are one run
/// (module docs): `a` ends where `b` starts, at the same parameter, both ends classified on
/// one edge, and `b` runs inside the face. `None` otherwise.
fn run_junction<O: ClassObject + PartialEq>(
    a: &CurveInterval<O>,
    b: &CurveInterval<O>,
) -> Option<Junction<O>> {
    let on_edge = |c: &PointClassification<O>| {
        (c.point_class() == PointClassType::Edge)
            .then(|| c.object())
            .flatten()
    };
    let (ea, eb) = (on_edge(&a.end)?, on_edge(&b.start)?);
    let joined = a.interval.max().to_bits() == b.interval.min().to_bits()
        && ea == eb
        && b.mid.point_class() == PointClassType::Face;
    joined.then_some(Junction {
        edge: ea,
        t: [a.end.t_param(), b.start.t_param()],
    })
}

/// Face A: its B-rep and id, its surface, the surface's net and the net's certified
/// distance from the surface `ε`.
struct FaceA<'b> {
    b: &'b Brep,
    fa: FaceId,
    surface: &'b Surface,
    net: BSplineSurface,
    net_bound: f64,
}

impl<O: ClassObject + SolutionObject + Ord> Strip<'_, O> {
    /// Whether the strip the interval cuts off A beside an edge E is certified within
    /// the tolerance of B (module docs): the edges E beside it are found on the B-rep as
    /// it is and each strip enclosed. Nothing is made on the B-rep. `Some` when it is, with
    /// the splits of other curves' runs that go with the interval (a flat strip beside a
    /// round wall alone has any).
    fn certified(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrepP2<O>,
    ) -> Result<Option<Vec<[usize; 3]>>> {
        let Some(fb_surface) = brep
            .face_surface(self.fb)
            .flatten()
            .and_then(|s| ClassGeometry::surface(brep, s))
        else {
            return Ok(None);
        };
        let Some((b, EntityRef::Face(fa))) = ClassGeometry::topology_entity(brep, self.fa) else {
            return Ok(None);
        };
        let Some(surface) = b.face(fa)?.surface.as_ref() else {
            return Ok(None);
        };
        if let Some(pa) = PlanePos::from_surface(surface) {
            let c0 = self.curve.evaluate_point(k, self.interval.interval.min())?;
            let Some(wall) = Wall::of(pa, fb_surface, c0) else {
                return Ok(None);
            };
            // (one interval alone: a run's junctions are read only below)
            if !self.junctions.is_empty()
                || self.other_interval.mid.point_class() != PointClassType::Face
            {
                return Ok(None);
            }
            for cand in self.candidates(k, brep, b, fa, wall.is_round())? {
                k.check_cancelled(OP)?;
                let mut splits = Vec::new();
                if self.planar_strip_beside(k, brep, b, fa, pa, wall, cand, &mut splits)? {
                    if wall.is_round() {
                        self.splits_beside_ends(k, brep, &mut splits)?;
                    }
                    return Ok(Some(splits));
                }
            }
            return Ok(None);
        }
        let Some(uv) = self.uv else {
            return Ok(None);
        };
        let Some(implicit) = AnalyticSupport::of(fb_surface).map(|s| s.implicit()) else {
            return Ok(None);
        };
        // B is a plane or a cone (a cylinder included)
        if !matches!(implicit, Implicit::Plane { .. } | Implicit::Cone { .. }) {
            return Ok(None);
        }
        let Some((net, net_bound)) = net_of(surface) else {
            return Ok(None);
        };
        let a = FaceA {
            b,
            fa,
            surface,
            net,
            net_bound,
        };
        for cand in self.candidates(k, brep, b, fa, false)? {
            k.check_cancelled(OP)?;
            if self.strip_beside(k, brep, &a, uv, &implicit, cand)? {
                return Ok(Some(Vec::new()));
            }
        }
        Ok(None)
    }

    /// Adds to `splits` every place within the tolerance of one of the curve's ends where
    /// another curve only splits a run along an edge ([`splits_a_run`]). The curve's end is
    /// one point of the intersection, but each pair reads it on its own: one may put it a
    /// hair past the certified piece of N, or on the edge beside N, where
    /// [`Strip::other_event_on`] does not meet it. A split left there would be a vertex on
    /// one body's edge with none on the other's.
    fn splits_beside_ends(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrepP2<O>,
        splits: &mut Vec<[usize; 3]>,
    ) -> Result<()> {
        let ends = [
            self.curve.evaluate_point(k, self.interval.interval.min())?,
            self.curve.evaluate_point(k, self.interval.interval.max())?,
        ];
        for (pi, (_, _, _, fi, _)) in self.all.iter().enumerate() {
            for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
                k.check_cancelled(OP)?;
                let Some(curve) = c1.curve().and_then(|h| ClassGeometry::curve(brep, h)) else {
                    continue;
                };
                for ll in 0..c1.size().min(c2.size()) {
                    if [pi, ci] == self.own[..2] || !splits_a_run(c1, c2, ll)? {
                        continue;
                    }
                    let at = curve.evaluate_point(k, c1.at(ll)?.interval.max())?;
                    if ends.iter().any(|&p| points_meet(at, p, self.tol)) {
                        splits.push([pi, ci, ll]);
                    }
                }
            }
        }
        Ok(())
    }

    /// The edges E of A the strip may lie beside: the curve's end X is an end of E (a
    /// vertex) or lies on E (the classification's point on E where the curve leaves it,
    /// [`XOn::Edge`]), E's other face is coincident with B in this intersection, and the
    /// curve's other end is E's end V away from X or lies on an edge N of A at V. With
    /// `past_rim` it may also lie inside A, on an edge of B, where B ends ([`Far::Rim`]).
    fn candidates(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrepP2<O>,
        b: &Brep,
        fa: FaceId,
        past_rim: bool,
    ) -> Result<Vec<Candidate>> {
        let mut out = Vec::new();
        let ivl = self.interval;
        let t = ivl.interval;
        let on_b = self.other_interval;
        let ends = [
            (&ivl.start, t.min(), &ivl.end, t.max(), &on_b.end),
            (&ivl.end, t.max(), &ivl.start, t.min(), &on_b.start),
        ];
        for (x_class, tx, n_class, tn, n_on_b) in ends {
            let x_on = match x_class.point_class() {
                PointClassType::Vertex => {
                    match x_class.object().and_then(|o| vertex_of(brep, b, o)) {
                        Some(x) => XOn::Vertex(x),
                        None => continue,
                    }
                }
                PointClassType::Edge => match x_class.object().and_then(|o| edge_of(brep, b, o)) {
                    Some(e) => XOn::Edge(e, x_class.t_param()),
                    None => continue,
                },
                _ => continue,
            };
            let far = match n_class.point_class() {
                PointClassType::Edge => match n_class.object().and_then(|o| edge_of(brep, b, o)) {
                    Some(n) => Far::Edge(n, n_class.t_param()),
                    None => continue,
                },
                PointClassType::Vertex => {
                    match n_class.object().and_then(|o| vertex_of(brep, b, o)) {
                        Some(v) => Far::Vertex(v),
                        None => continue,
                    }
                }
                PointClassType::Face
                    if past_rim && n_on_b.point_class() == PointClassType::Edge =>
                {
                    Far::Rim(n_on_b.t_param())
                }
                _ => continue,
            };
            match x_on {
                XOn::Vertex(x) => {
                    if self.corner(k, brep, b, fa, x, far)? {
                        out.push(Candidate {
                            chain: Vec::new(),
                            x,
                            v: x,
                            far,
                            t: [tx, tn],
                            e_at_x: None,
                            near: None,
                        });
                    }
                    for e in vertex::edges(b, x, Some(fa))? {
                        k.check_cancelled(OP)?;
                        if let Some((chain, v)) = self.beside(k, brep, b, fa, e, x, far)? {
                            out.push(Candidate {
                                chain,
                                x,
                                v,
                                far,
                                t: [tx, tn],
                                e_at_x: None,
                                near: None,
                            });
                        }
                    }
                }
                XOn::Edge(e, te) => {
                    // (V is either end of E, read as the end away from the other one); or,
                    // when the curve's end lies on an edge N0 of A without B's coincident
                    // piece across it, the chain starts at an end X of N0 along another
                    // edge of A there and N0's piece from X to the curve closes the strip
                    let imprinted = self.imprinted(brep, b, fa, e)?;
                    for x in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
                        .into_iter()
                        .flatten()
                    {
                        k.check_cancelled(OP)?;
                        if imprinted {
                            if let Some((chain, v)) = self.beside(k, brep, b, fa, e, x, far)? {
                                out.push(Candidate {
                                    chain,
                                    x,
                                    v,
                                    far,
                                    t: [tx, tn],
                                    e_at_x: Some(te),
                                    near: None,
                                });
                            }
                            continue;
                        }
                        if matches!(far, Far::Edge(n, _) if n == e) {
                            continue;
                        }
                        if self.corner(k, brep, b, fa, x, far)? {
                            out.push(Candidate {
                                chain: Vec::new(),
                                x,
                                v: x,
                                far,
                                t: [tx, tn],
                                e_at_x: None,
                                near: Some((e, te)),
                            });
                        }
                        for g in vertex::edges(b, x, Some(fa))? {
                            k.check_cancelled(OP)?;
                            if g == e {
                                continue;
                            }
                            if let Some((chain, v)) = self.beside(k, brep, b, fa, g, x, far)? {
                                out.push(Candidate {
                                    chain,
                                    x,
                                    v,
                                    far,
                                    t: [tx, tn],
                                    e_at_x: None,
                                    near: Some((e, te)),
                                });
                            }
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// The chain E of A's edges from `x` along `e` that the strip may lie beside, and its
    /// end V, when it may bound the strip ([`Strip::candidates`]): each edge of the chain
    /// has B's coincident piece across it ([`Strip::imprinted`]), the chain goes on at each
    /// of its vertices along the one other such edge of A there, and it ends at the first
    /// vertex V the curve's far end reaches (V itself, or an end of the edge N it lies on,
    /// N not in the chain). At most [`MAX_CHAIN`] edges; a chain that comes back to a
    /// vertex it passed, or forks, is none.
    #[allow(clippy::too_many_arguments)]
    fn beside(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrepP2<O>,
        b: &Brep,
        fa: FaceId,
        e: EdgeId,
        x: VertexId,
        far: Far,
    ) -> Result<Option<(Vec<EdgeId>, VertexId)>> {
        let mut chain: Vec<EdgeId> = Vec::new();
        let mut passed: Vec<VertexId> = vec![x];
        let (mut e, mut at) = (e, x);
        loop {
            k.check_cancelled(OP)?;
            if !self.imprinted(brep, b, fa, e)? {
                return Ok(None);
            }
            let Some(v) = edge::other_vertex(b, e, Some(at))? else {
                return Ok(None);
            };
            if passed.contains(&v) || chain.contains(&e) {
                return Ok(None);
            }
            chain.push(e);
            passed.push(v);
            let reaches_v = match far {
                Far::Vertex(w) => w == v,
                // (B's rim crosses the chain's first edge: `run_to_rim`)
                Far::Rim(_) => true,
                Far::Edge(n, _) => {
                    !chain.contains(&n)
                        && (edge::start_vertex(b, n)? == Some(v)
                            || edge::end_vertex(b, n)? == Some(v))
                }
            };
            if reaches_v {
                return Ok(Some((chain, v)));
            }
            if chain.len() >= MAX_CHAIN {
                return Ok(None);
            }
            // the chain goes on along the one other edge of A at V with B's coincident
            // piece across it
            let mut next = None;
            for g in vertex::edges(b, v, Some(fa))? {
                if g == e || !self.imprinted(brep, b, fa, g)? {
                    continue;
                }
                if next.replace(g).is_some_and(|h| h != g) {
                    return Ok(None);
                }
            }
            let Some(g) = next else {
                return Ok(None);
            };
            (e, at) = (g, v);
        }
    }

    /// Whether the curve may cut off A's corner at `x` (module docs, "A corner"): its far
    /// end lies on an edge N of A that ends at `x`, and a face at `x` is coincident with B
    /// in this intersection, whose pair imprints `x` on B.
    fn corner(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrepP2<O>,
        b: &Brep,
        fa: FaceId,
        x: VertexId,
        far: Far,
    ) -> Result<bool> {
        let Far::Edge(n, _) = far else {
            return Ok(false);
        };
        if end_at(edge::start_vertex(b, n)?, edge::end_vertex(b, n)?, x).is_none() {
            return Ok(false);
        }
        for e in vertex::edges(b, x, None)? {
            k.check_cancelled(OP)?;
            for f in edge::faces(b, e, None)? {
                if f != fa && self.coincident_with_b(brep, b, f) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether edge `e` of A meets A once and its neighbour across it is a face coincident
    /// with B in this intersection (E's coincident pair imprints it on B).
    fn imprinted(
        &self,
        brep: &impl IntersectorBrepP2<O>,
        b: &Brep,
        fa: FaceId,
        e: EdgeId,
    ) -> Result<bool> {
        let faces = edge::faces(b, e, None)?;
        let Some(&neighbour) = faces.iter().find(|&&f| f != fa) else {
            return Ok(false);
        };
        if faces.iter().filter(|&&f| f == fa).count() != 1 {
            return Ok(false);
        }
        Ok(self.coincident_with_b(brep, b, neighbour))
    }

    /// Whether face `f` of A's B-rep `b` is coincident with B in this intersection.
    fn coincident_with_b(&self, brep: &impl IntersectorBrepP2<O>, b: &Brep, f: FaceId) -> bool {
        self.coincident.iter().any(|&(g1, g2)| {
            let other = if g1 == self.fb {
                g2
            } else if g2 == self.fb {
                g1
            } else {
                return false;
            };
            matches!(
                ClassGeometry::topology_entity(brep, other),
                Some((ob, EntityRef::Face(g))) if core::ptr::eq(ob, b) && g == f
            )
        })
    }

    /// Whether the coincident pair of `e`'s neighbour face across `e` and `self.fb` has
    /// an imprintable interval running along `e` that covers `piece` in `e`'s parameter
    /// space.
    fn coincident_covers_edge_piece(
        &self,
        brep: &impl IntersectorBrepP2<O>,
        b: &Brep,
        fa: FaceId,
        e: EdgeId,
        piece: Extent1d,
    ) -> Result<bool> {
        let faces = edge::faces(b, e, None)?;
        let Some(&neighbour) = faces.iter().find(|&&f| f != fa) else {
            return Ok(false);
        };
        if faces.iter().filter(|&&f| f == fa).count() != 1 {
            return Ok(false);
        }
        let e_ivl = b.edge(e)?.interval;
        let (start_v, end_v) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
        let param_slack = 1.0e-9 * (1.0 + (e_ivl.max() - e_ivl.min()).abs());
        if !(piece.min().is_finite() && piece.max().is_finite() && param_slack.is_finite()) {
            return Ok(false);
        }
        let param_of = |pc: &PointClassification<O>| -> Option<f64> {
            match pc.point_class() {
                PointClassType::Vertex => {
                    let v = pc.object().and_then(|o| vertex_of(brep, b, o))?;
                    if Some(v) == start_v && Some(v) != end_v {
                        Some(e_ivl.min())
                    } else if Some(v) == end_v && Some(v) != start_v {
                        Some(e_ivl.max())
                    } else {
                        None
                    }
                }
                PointClassType::Edge => {
                    let oe = pc.object().and_then(|o| edge_of(brep, b, o))?;
                    (oe == e).then(|| pc.t_param())
                }
                _ => None,
            }
        };
        for (f1, f2, are_coincident, fi, _) in self.all {
            if !*are_coincident {
                continue;
            }
            let (other, on_a, on_b) = if *f1 == self.fb {
                (*f2, &fi.cc2, &fi.cc1)
            } else if *f2 == self.fb {
                (*f1, &fi.cc1, &fi.cc2)
            } else {
                continue;
            };
            if !matches!(
                ClassGeometry::topology_entity(brep, other),
                Some((ob, EntityRef::Face(f))) if core::ptr::eq(ob, b) && f == neighbour
            ) {
                continue;
            }
            for (ac, bc) in on_a.iter().zip(on_b) {
                for m in 0..ac.size().min(bc.size()) {
                    let (ai, bi) = (ac.at(m)?, bc.at(m)?);
                    if ai.mid.point_class() != PointClassType::Edge
                        || ai.mid.object().and_then(|o| edge_of(brep, b, o)) != Some(e)
                        || !can_imprint(bi.mid.point_class())
                    {
                        continue;
                    }
                    let (Some(t0), Some(t1)) = (param_of(&ai.start), param_of(&ai.end)) else {
                        continue;
                    };
                    if !t0.is_finite() || !t1.is_finite() {
                        continue;
                    }
                    let (lo, hi) = (t0.min(t1), t0.max(t1));
                    if lo <= piece.min() + param_slack && piece.max() <= hi + param_slack {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// Where the coincident pair's run along edge `e` of A from its end on A's side of B
    /// reaches B's rim, the edge of B the curve ends on at the rim's parameter `tc`: `e`'s
    /// parameter there. `None` when no such run is found, or when another event lies on the
    /// rim between the two (as [`Strip::other_event_on`] reads one, with `splits`). A point at a vertex that is one
    /// end of the rim is read at that end.
    fn run_to_rim(
        &self,
        brep: &impl IntersectorBrepP2<O>,
        b: &Brep,
        fa: FaceId,
        e: EdgeId,
        tc: f64,
        splits: &mut Vec<[usize; 3]>,
    ) -> Result<Option<f64>> {
        let ends = [&self.other_interval.start, &self.other_interval.end];
        let Some((ob, rim)) = ends
            .into_iter()
            .filter(|p| p.point_class() == PointClassType::Edge && p.t_param() == tc)
            .find_map(PointClassification::object)
            .and_then(|o| match ClassGeometry::topology_entity(brep, o)? {
                (ob, EntityRef::Edge(r)) => Some((ob, r)),
                (ob, EntityRef::Edgeuse(eu)) => Some((ob, eu1::edge(ob, eu).ok()??)),
                _ => None,
            })
        else {
            return Ok(None);
        };
        let rim_ivl = ob.edge(rim)?.interval;
        let rim_ends = [edge::start_vertex(ob, rim)?, edge::end_vertex(ob, rim)?];
        // (a point's parameter on the rim; none at the vertex of a closed rim, which is both
        // its ends)
        let on_rim = |p: &PointClassification<O>| match end_on(brep, ob, p) {
            EndOn::Edge(r, t) if r == rim => Some(t),
            EndOn::Vertex(x) => end_at(rim_ends[0], rim_ends[1], x).map(|at_start| {
                if at_start {
                    rim_ivl.min()
                } else {
                    rim_ivl.max()
                }
            }),
            _ => None,
        };
        // (E's own crossing of the rim, from the coincident pair's run along E)
        let mut crossing: Option<[f64; 2]> = None;
        for (f1, f2, are_coincident, fi, _) in self.all {
            if !*are_coincident || (*f1 != self.fb && *f2 != self.fb) {
                continue;
            }
            for (c1, c2) in fi.cc1.iter().zip(&fi.cc2) {
                let (ac, bc) = if *f1 == self.fb { (c2, c1) } else { (c1, c2) };
                for m in 0..ac.size().min(bc.size()) {
                    let (ai, bi) = (ac.at(m)?, bc.at(m)?);
                    if ai.mid.point_class() != PointClassType::Edge
                        || ai.mid.object().and_then(|o| edge_of(brep, b, o)) != Some(e)
                        || !can_imprint(bi.mid.point_class())
                    {
                        continue;
                    }
                    for (a_end, b_end) in [(&ai.start, &bi.start), (&ai.end, &bi.end)] {
                        if let (EndOn::Edge(at, t), Some(r)) =
                            (end_on(brep, b, a_end), on_rim(b_end))
                        {
                            if at == e {
                                crossing = Some([t, r]);
                            }
                        }
                    }
                }
            }
        }
        let Some([te, tr]) = crossing else {
            return Ok(None);
        };
        let finite = te.is_finite() && tr.is_finite() && tc.is_finite();
        if !finite || !self.imprinted(brep, b, fa, e)? {
            return Ok(None);
        }
        // no other event on the rim between E's crossing and the curve's end
        let slack = 1.0e-9 * (1.0 + tr.abs());
        let mut splits = Some(splits);
        for (pi, (_, _, _, fi, _)) in self.all.iter().enumerate() {
            for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
                if [pi, ci] == self.own[..2] {
                    continue;
                }
                for cc in [c1, c2] {
                    for ll in 0..cc.size() {
                        let ivl = cc.at(ll)?;
                        for (end, before) in [(&ivl.start, ll.checked_sub(1)), (&ivl.end, Some(ll))]
                        {
                            let Some(t) = on_rim(end) else {
                                continue;
                            };
                            let apart = (t - tr).abs();
                            let clear =
                                apart <= slack || t < tr.min(tc) - slack || t > tr.max(tc) + slack;
                            if !clear && !note_split(c1, c2, before, [pi, ci], &mut splits)? {
                                return Ok(None);
                            }
                        }
                    }
                }
            }
        }
        Ok(Some(te))
    }

    /// Certifies a planar strip on planar face `A` (`pa`) against planar face `B` (`pb`)
    /// directly in 3D from the planes and the certified 3D hulls of the strip's boundary
    /// pieces (`C`, the chain edges `E`, and any side pieces `N0`, `N`). Because the signed
    /// distance to `pb` is affine on `pa`, its supremum over the compact planar strip is
    /// bounded by the maximum over the boundary hulls plus each piece's [`boundary_slack`].
    #[allow(clippy::too_many_arguments)]
    fn planar_strip_beside(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrepP2<O>,
        b: &Brep,
        fa: FaceId,
        pa: PlanePos,
        wall: Wall,
        cand: Candidate,
        splits: &mut Vec<[usize; 3]>,
    ) -> Result<bool> {
        let Candidate {
            chain,
            x,
            v,
            far,
            t: [tx, tn],
            e_at_x: x_inside_e,
            near,
        } = cand;
        if !tx.is_finite() || !tn.is_finite() {
            return Ok(false);
        }
        let (extra, _) = perturbed(k);
        let c_piece = Extent1d::from_min_max(tx.min(tn), tx.max(tn));
        if !wall.holds(pa, self.curve, c_piece, 0.0, extra[0], self.tol) {
            return Ok(false);
        }
        let c_x = self.curve.evaluate_point(k, tx)?;
        let c_far = self.curve.evaluate_point(k, tn)?;

        let mut e_x_end: Option<(Point3, f64)> = None;
        let mut at = x;
        for (i, &e) in chain.iter().enumerate() {
            k.check_cancelled(OP)?;
            let rec = b.edge(e)?;
            let (Some(e_curve), e_ivl, e_tol) = (rec.curve.as_ref(), rec.interval, rec.tolerance)
            else {
                return Ok(false);
            };
            let (start, end) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
            let Some(at_start) = end_at(start, end, at) else {
                return Ok(false);
            };
            let (at_param, next_param, next) = if at_start {
                (e_ivl.min(), e_ivl.max(), end)
            } else {
                (e_ivl.max(), e_ivl.min(), start)
            };
            let from_param = match (i, x_inside_e) {
                (0, Some(te)) => te,
                _ => at_param,
            };
            if !(e_ivl.min() <= from_param && from_param <= e_ivl.max()) {
                return Ok(false);
            }
            let Some(next_v) = next else {
                return Ok(false);
            };
            let from_pt = e_curve.evaluate_point(k, from_param)?;
            let next_pt = e_curve.evaluate_point(k, next_param)?;
            // (past B's rim the strip ends where E crosses it)
            let next_param = match far {
                Far::Rim(tc) => match self.run_to_rim(brep, b, fa, e, tc, splits)? {
                    Some(t) => t,
                    None => return Ok(false),
                },
                _ => next_param,
            };
            if !points_meet(
                next_pt,
                vertex::point(b, next_v)?,
                self.tol + vertex::tolerance(b, next_v)?,
            ) {
                return Ok(false);
            }
            if i == 0 {
                if x_inside_e.is_none()
                    && !points_meet(
                        from_pt,
                        vertex::point(b, x)?,
                        self.tol + vertex::tolerance(b, x)?,
                    )
                {
                    return Ok(false);
                }
                let meet_tol = if x_inside_e.is_some() {
                    self.tol + e_tol
                } else {
                    self.tol + vertex::tolerance(b, x)?
                };
                e_x_end = Some((from_pt, meet_tol));
            } else if !points_meet(
                from_pt,
                vertex::point(b, at)?,
                self.tol + vertex::tolerance(b, at)?,
            ) {
                return Ok(false);
            }
            if !(from_param.is_finite()
                && next_param.is_finite()
                && e_tol.is_finite()
                && self.tol.is_finite())
            {
                return Ok(false);
            }
            let piece =
                Extent1d::from_min_max(from_param.min(next_param), from_param.max(next_param));
            if !self.coincident_covers_edge_piece(brep, b, fa, e, piece)? {
                return Ok(false);
            }
            let e_zone = e_tol.max(self.tol);
            if !wall.holds(pa, e_curve, piece, e_zone, extra[0], self.tol) {
                return Ok(false);
            }
            at = next_v;
        }
        let (Some((e_x_pt, e_x_tol)), true) = (e_x_end, at == v) else {
            return Ok(false);
        };

        match near {
            None => {
                if !points_meet(c_x, e_x_pt, e_x_tol) {
                    return Ok(false);
                }
            }
            Some((n0, t0)) => {
                if !self
                    .planar_side_piece(k, brep, b, n0, x, t0, c_x, pa, wall, extra[0], splits)?
                {
                    return Ok(false);
                }
            }
        }
        match far {
            // (E's run and the curve both end on B's rim: the segment between them closes
            // the strip, inside the hull of its corners)
            Far::Rim(_) => {}
            Far::Vertex(_) => {
                if !points_meet(
                    c_far,
                    vertex::point(b, v)?,
                    self.tol + vertex::tolerance(b, v)?,
                ) {
                    return Ok(false);
                }
            }
            Far::Edge(n, tc) => {
                if !self
                    .planar_side_piece(k, brep, b, n, v, tc, c_far, pa, wall, extra[0], splits)?
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Certifies a side edge piece of a planar strip (between vertex `v` and curve end
    /// `c_end` at parameter `tc` on edge `n`): non-closed, ends meet within tolerance, no
    /// other event on the piece, and certified within `self.tol` of `pb`.
    #[allow(clippy::too_many_arguments)]
    fn planar_side_piece(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrepP2<O>,
        b: &Brep,
        n: EdgeId,
        v: VertexId,
        tc: f64,
        c_end: Point3,
        pa: PlanePos,
        wall: Wall,
        extra: f64,
        splits: &mut Vec<[usize; 3]>,
    ) -> Result<bool> {
        let rec = b.edge(n)?;
        let (Some(n_curve), n_ivl, n_tol) = (rec.curve.as_ref(), rec.interval, rec.tolerance)
        else {
            return Ok(false);
        };
        let (start, end) = (edge::start_vertex(b, n)?, edge::end_vertex(b, n)?);
        let Some(v_at_start) = end_at(start, end, v) else {
            return Ok(false);
        };
        let (tv, tw, w) = if v_at_start {
            (n_ivl.min(), n_ivl.max(), end)
        } else {
            (n_ivl.max(), n_ivl.min(), start)
        };
        if !(n_ivl.min() <= tc
            && tc <= n_ivl.max()
            && tv.is_finite()
            && tc.is_finite()
            && n_tol.is_finite()
            && self.tol.is_finite())
        {
            return Ok(false);
        }
        if !points_meet(
            n_curve.evaluate_point(k, tv)?,
            vertex::point(b, v)?,
            self.tol + vertex::tolerance(b, v)?,
        ) {
            return Ok(false);
        }
        if !points_meet(n_curve.evaluate_point(k, tc)?, c_end, self.tol + n_tol) {
            return Ok(false);
        }
        let piece = Extent1d::from_min_max(tv.min(tc), tv.max(tc));
        let at_split = wall.is_round().then_some(splits);
        if self.other_event_on(k, brep, b, n, v, w, tw, piece, at_split)? {
            return Ok(false);
        }
        let n_zone = n_tol.max(self.tol);
        Ok(wall.holds(pa, n_curve, piece, n_zone, extra, self.tol))
    }

    /// Whether the strip beside the candidate's edge E is certified (module docs): the
    /// boxes of the pieces of the curve's UV curve, E's trim and N's trim between V and
    /// the curve's end, and of the junctions where they meet; no other event on N's
    /// piece; the net's bound over each slab of the boxes; and each piece's certified gap
    /// to its 3D curve.
    fn strip_beside(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrepP2<O>,
        a: &FaceA<'_>,
        uv: &Curve,
        implicit: &Implicit,
        cand: Candidate,
    ) -> Result<bool> {
        let Candidate {
            chain,
            x,
            v,
            far,
            t: [tx, tn],
            e_at_x: x_inside_e,
            near,
        } = cand;
        let b = a.b;
        // (at a corner, B passes through X: module docs, "A corner")
        if chain.is_empty() && !passes_through(implicit, vertex::point(b, x)?) {
            return Ok(false);
        }
        let domain = a.net.natural_uv_domain();
        let c_range = [tx.min(tn), tx.max(tn)];

        // the curve's UV curve over its interval (its ends checked first: a cheap filter,
        // the gap below is the certificate)
        for t in [tx, tn] {
            let p = self.curve.evaluate_point(k, t)?;
            if !uv_meets(k, a.surface, uv, t, p, self.tol)? {
                return Ok(false);
            }
        }
        let Some(c_boxes) =
            piece_boxes(uv, Extent1d::from_min_max(c_range[0], c_range[1]), &domain)?
        else {
            return Ok(false);
        };
        // (the box at the curve's end at X, and at its far end)
        let (c_at_x, c_far) = ends(&c_boxes, tx <= tn);
        let c_x_uv = uv_at(k, uv, tx)?;
        let c_far_uv = uv_at(k, uv, tn)?;

        // E's trims on A between the curve's end at E and V (A's own boundary there), edge
        // by edge along the chain from X: each whole edge, but the first from the curve's
        // point on it when that end lies on E rather than at X; each piece checked at its
        // ends (against the edge's vertex at an end, against its curve inside it), and
        // the junction where two edges of the chain meet (one vertex) closed by a box
        let mut e_boxes: Vec<Extent2d> = Vec::new();
        // (the box and UV point at X, and at the end of the chain so far)
        let mut at_x: Option<(Extent2d, Point2)> = None;
        let mut at_end: Option<(Extent2d, Point2)> = None;
        let mut at = x;
        for (i, &e) in chain.iter().enumerate() {
            let e_ivl = b.edge(e)?.interval;
            let Some(e_trim) = trim_on(b, e, a.fa)? else {
                return Ok(false);
            };
            // (the edge's end at the chain so far by identity: `beside` refuses a closed
            // edge, as it comes back to the vertex it left)
            let (start, end) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
            let Some(at_start) = end_at(start, end, at) else {
                return Ok(false);
            };
            let (at_param, next_param, next) = if at_start {
                (e_ivl.min(), e_ivl.max(), end)
            } else {
                (e_ivl.max(), e_ivl.min(), start)
            };
            let from_param = match (i, x_inside_e) {
                (0, Some(te)) => te,
                _ => at_param,
            };
            if !(e_ivl.min() <= from_param && from_param <= e_ivl.max()) {
                return Ok(false);
            }
            for t in [next_param, from_param] {
                if !trim_meets(k, b, e, a.surface, e_trim, t, self.tol)? {
                    return Ok(false);
                }
            }
            let piece =
                Extent1d::from_min_max(from_param.min(next_param), from_param.max(next_param));
            let Some(pieces) = piece_boxes(e_trim, piece, &domain)? else {
                return Ok(false);
            };
            let (at_from, at_next) = ends(&pieces, from_param <= next_param);
            let from_uv = uv_at(k, e_trim, from_param)?;
            match at_end {
                None => at_x = Some((at_from, from_uv)),
                Some((end_box, end_uv)) => {
                    let Some(j) = junction(end_box, at_from, end_uv, from_uv, &domain) else {
                        return Ok(false);
                    };
                    e_boxes.push(j);
                }
            }
            e_boxes.extend(pieces);
            at_end = Some((at_next, uv_at(k, e_trim, next_param)?));
            let Some(next) = next else {
                return Ok(false);
            };
            at = next;
        }
        // (the chain ends at V, as `beside` found it; at a corner it has no edge and V is X)
        let chain_ends = match (at_x, at_end) {
            (Some(first), Some(last)) if at == v => Some((first, last)),
            (None, None) if x == v => None,
            _ => return Ok(false),
        };

        // the pieces of N0's trim between X and the curve's end on N0, and of N's between V
        // and the curve's far end
        let near_side = match near {
            None => None,
            Some((n0, t0)) => match self.side_piece(k, brep, a, n0, x, t0, &domain)? {
                None => return Ok(false),
                side => side,
            },
        };
        let far_side = match far {
            Far::Rim(_) => return Ok(false),
            Far::Vertex(_) => None,
            Far::Edge(n, tc) => match self.side_piece(k, brep, a, n, v, tc, &domain)? {
                None => return Ok(false),
                side => side,
            },
        };
        // what meets at X and at V: the side pieces, or the curve's own ends without them
        let from_x = near_side.as_ref().map_or((c_at_x, c_x_uv), |s| s.at_end);
        let to_v = far_side.as_ref().map_or((c_far, c_far_uv), |s| s.at_end);
        let mut meets = match chain_ends {
            Some((first, last)) => vec![(from_x, first), (last, to_v)],
            None => vec![(from_x, to_v)],
        };
        // (the junctions of a run each lie on N0's or N's piece: counted as the sides find them)
        let mut met = 0;
        let mut boxes: Vec<Extent2d> = Vec::new();
        // the side pieces' 3D curves, trims, ranges and tolerances, for the gaps below
        let mut n_pieces: Vec<(&Curve, &Curve, [f64; 2], f64)> = Vec::new();
        for (side, curve_end) in [(near_side, (c_at_x, c_x_uv)), (far_side, (c_far, c_far_uv))] {
            let Some(side) = side else {
                continue;
            };
            met += side.junctions;
            meets.push((side.at_curve, curve_end));
            boxes.extend(side.boxes);
            n_pieces.push(side.gap);
        }
        for ((box_a, uv_a), (box_b, uv_b)) in meets {
            let Some(j) = junction(box_a, box_b, uv_a, uv_b, &domain) else {
                return Ok(false);
            };
            boxes.push(j);
        }
        if met != self.junctions.len() {
            return Ok(false);
        }
        boxes.extend(c_boxes);
        boxes.extend(e_boxes);

        // the strip over each slab of the boxes' span in u, enclosed
        // (`extra` is the test seam's perturbation, 0 outside the unit tests)
        let (extra, _) = perturbed(k);
        if !strip_within(
            k,
            &a.net,
            a.net_bound + extra[0],
            &boxes,
            implicit,
            self.tol,
        )? {
            return Ok(false);
        }

        // the dropped curve and N's piece are their 3D curves' images on S at the same
        // parameters (module docs): the curve within the tolerance, N's piece within it
        // plus N's tolerance
        let floor = 0.01 * self.tol;
        if !gap_within(k, a, self.curve, uv, c_range, self.tol - extra[1], floor)? {
            return Ok(false);
        }
        for (n_curve, n_trim, range, n_tol) in n_pieces {
            if !gap_within(
                k,
                a,
                n_curve,
                n_trim,
                range,
                self.tol + n_tol - extra[2],
                floor,
            )? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The piece of A's edge `n` (a side of the strip, not in the chain) between its end
    /// `v` at the chain and the curve's end on it at parameter `tc`: `n`'s trim checked at
    /// the piece's two ends, no other event on the piece, and its boxes; none when any of
    /// those fails. `v`'s parameter on `n` is read by identity: an `n` that starts and ends
    /// at `v` (closed) has two, and either piece may be the strip's: none.
    #[allow(clippy::too_many_arguments)]
    fn side_piece<'b>(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrepP2<O>,
        a: &FaceA<'b>,
        n: EdgeId,
        v: VertexId,
        tc: f64,
        domain: &Extent2d,
    ) -> Result<Option<Side<'b>>> {
        let b = a.b;
        let rec = b.edge(n)?;
        let (Some(n_curve), n_ivl, n_tol) = (rec.curve.as_ref(), rec.interval, rec.tolerance)
        else {
            return Ok(None);
        };
        let Some(n_trim) = trim_on(b, n, a.fa)? else {
            return Ok(None);
        };
        let (start, end) = (edge::start_vertex(b, n)?, edge::end_vertex(b, n)?);
        let Some(v_at_start) = end_at(start, end, v) else {
            return Ok(None);
        };
        let (tv, tw, w) = if v_at_start {
            (n_ivl.min(), n_ivl.max(), end)
        } else {
            (n_ivl.max(), n_ivl.min(), start)
        };
        if !(n_ivl.min() <= tc && tc <= n_ivl.max()) {
            return Ok(None);
        }
        for t in [tv, tc] {
            if !trim_meets(k, b, n, a.surface, n_trim, t, self.tol)? {
                return Ok(None);
            }
        }
        let piece = Extent1d::from_min_max(tv.min(tc), tv.max(tc));
        // the run's junctions on `n`, each inside the piece (module docs)
        let mut junctions = 0;
        for j in self.junctions {
            if edge_of(brep, b, j.edge) != Some(n) {
                continue;
            }
            if !j.t.iter().all(|&t| piece.min() <= t && t <= piece.max()) {
                return Ok(None);
            }
            junctions += 1;
        }
        // no other event on the piece (module docs)
        if self.other_event_on(k, brep, b, n, v, w, tw, piece, None)? {
            return Ok(None);
        }
        let Some(boxes) = piece_boxes(n_trim, piece, domain)? else {
            return Ok(None);
        };
        let (at_v, at_c) = ends(&boxes, tv <= tc);
        Ok(Some(Side {
            at_end: (at_v, uv_at(k, n_trim, tv)?),
            at_curve: (at_c, uv_at(k, n_trim, tc)?),
            boxes,
            gap: (n_curve, n_trim, [piece.min(), piece.max()], n_tol),
            junctions,
        }))
    }

    /// Whether any interval of the intersection other than this one ends on edge `n` of
    /// A's B-rep `b` inside `piece`, or at `n`'s end `w` away from `v` (at parameter `tw`)
    /// when `piece` reaches it ([`event_in_piece`]). With `splits`, an end that only splits a
    /// run along an edge ([`splits_a_run`]) is no event there: its place is added to them.
    #[allow(clippy::too_many_arguments)]
    fn other_event_on(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrepP2<O>,
        b: &Brep,
        n: EdgeId,
        v: VertexId,
        w: Option<VertexId>,
        tw: f64,
        piece: Extent1d,
        mut splits: Option<&mut Vec<[usize; 3]>>,
    ) -> Result<bool> {
        for (pi, (_, _, _, fi, _)) in self.all.iter().enumerate() {
            for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
                // (beside one interval alone, as `drop_strip_crossings` clears those ends;
                // beside a run every end counts)
                let same_curve = [pi, ci] == self.own[..2] && self.own[2] == self.own[3];
                for (side_idx, cc) in [c1, c2].into_iter().enumerate() {
                    let is_a_side = (side_idx == 0) == self.a_is_1;
                    for ll in 0..cc.size() {
                        let [opi, oci, first, last] = self.own;
                        if [pi, ci] == [opi, oci] && (first..=last).contains(&ll) {
                            continue;
                        }
                        let ivl = cc.at(ll)?;
                        let skip_end = same_curve
                            && is_a_side
                            && ivl.mid.point_class() == PointClassType::Unknown
                            && ll.checked_add(1) == Some(self.own[2])
                            && ivl.interval.max() == self.interval.interval.min();
                        let skip_start = same_curve
                            && is_a_side
                            && ivl.mid.point_class() == PointClassType::Unknown
                            && self.own[2].checked_add(1) == Some(ll)
                            && ivl.interval.min() == self.interval.interval.max();
                        if !skip_start
                            && event_in_piece(end_on(brep, b, &ivl.start), n, v, w, tw, piece)
                            && !note_split(c1, c2, ll.checked_sub(1), [pi, ci], &mut splits)?
                        {
                            return Ok(true);
                        }
                        if !skip_end
                            && event_in_piece(end_on(brep, b, &ivl.end), n, v, w, tw, piece)
                            && !note_split(c1, c2, Some(ll), [pi, ci], &mut splits)?
                        {
                            return Ok(true);
                        }
                    }
                }
            }
        }
        // (the test seam's synthetic end on N, at its piece's middle: none otherwise, where
        // `perturbed` is identically zero and this is `Ok(false)`)
        let synthetic = EndOn::Edge(n, 0.5 * (piece.min() + piece.max()));
        Ok(perturbed(k).1 && event_in_piece(synthetic, n, v, w, tw, piece))
    }
}

/// Not upstream (#33918): face A of a tangent chain and the implicit equation of the other
/// face's surface B (a plane or a cone), looked up once per chain for [`detour_within`].
pub(super) struct DetourFaces<'b> {
    a: FaceA<'b>,
    implicit: Implicit,
}

/// [`DetourFaces`] of faces `fa` (A) and `fb` (B): `None` when B's surface is not a plane or
/// a cone, or A has no certified net ([`net_of`], its bound proved: a blend or offset sheet
/// built with "Certify geometry" off, or a weld bead's shaped end, only states one, and the
/// strip's certificate rests on it).
///
/// # Errors
///
/// Those of the topology reads.
pub(super) fn detour_faces<O: ClassObject + SolutionObject + Ord>(
    brep: &impl IntersectorBrepP2<O>,
    fa: O,
    fb: O,
) -> Result<Option<DetourFaces<'_>>> {
    let Some(implicit) = brep
        .face_surface(fb)
        .flatten()
        .and_then(|s| ClassGeometry::surface(brep, s))
        .and_then(AnalyticSupport::of)
        .map(|s| s.implicit())
    else {
        return Ok(None);
    };
    if !matches!(implicit, Implicit::Plane { .. } | Implicit::Cone { .. }) {
        return Ok(None);
    }
    let Some((b, EntityRef::Face(fa))) = ClassGeometry::topology_entity(brep, fa) else {
        return Ok(None);
    };
    let Some(surface) = b.face(fa)?.surface.as_ref() else {
        return Ok(None);
    };
    if !kept_bound_proved(surface) {
        return Ok(None);
    }
    let Some((net, net_bound)) = net_of(surface) else {
        return Ok(None);
    };
    Ok(Some(DetourFaces {
        a: FaceA {
            b,
            fa,
            surface,
            net,
            net_bound,
        },
        implicit,
    }))
}

/// Not upstream (#33918): whether the interval `ivl` of `curve` (its UV curve `uv` on face
/// A of `faces`), as A's classification reads it, leaves an edge E of A and comes back to it
/// over a strip of A within `tol` of B's surface: both ends of the interval lie on one edge
/// E of A (classified to E, or to an end of E that is not also its other end; at least one
/// classified to E itself, which names E: a detour from one vertex of E to the other is
/// refused), E's trim on
/// A and the curve's UV curve meet their 3D points at those ends (a cheap filter), and
/// [`detour_strip_within`] certifies the strip between the interval and E's trim between
/// those two points. Nothing is made on the B-rep.
///
/// What it does not decide: whether E is imprinted on B by a coincident pair, which the
/// caller checks (`coincident_copy_run`).
///
/// # Errors
///
/// Those of the evaluations, the topology walks and the enclosure; cancellation.
pub(super) fn detour_within<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    faces: &DetourFaces<'_>,
    ivl: &CurveInterval<O>,
    curve: &Curve,
    uv: &Curve,
    tol: f64,
) -> Result<bool> {
    let a = &faces.a;
    let b = a.b;
    // E, and its parameter at each end of the interval: an end classified to E at the
    // classification's parameter on it, or to an end vertex of E at E's end there
    let edge_at = |end: &PointClassification<O>| -> Option<EdgeId> {
        (end.point_class() == PointClassType::Edge)
            .then(|| end.object().and_then(|o| edge_of(brep, b, o)))
            .flatten()
    };
    let Some(e) = edge_at(&ivl.start).or_else(|| edge_at(&ivl.end)) else {
        return Ok(false);
    };
    let e_ivl = b.edge(e)?.interval;
    let (e_start, e_end) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
    let param_on_e = |end: &PointClassification<O>| -> Option<f64> {
        match end.point_class() {
            PointClassType::Edge => (edge_at(end) == Some(e)).then(|| end.t_param()),
            PointClassType::Vertex => {
                let v = end.object().and_then(|o| vertex_of(brep, b, o))?;
                end_at(e_start, e_end, v).map(
                    |at_start| {
                        if at_start {
                            e_ivl.min()
                        } else {
                            e_ivl.max()
                        }
                    },
                )
            }
            _ => None,
        }
    };
    let (Some(e_from), Some(e_to)) = (param_on_e(&ivl.start), param_on_e(&ivl.end)) else {
        return Ok(false);
    };
    if ![e_from, e_to]
        .iter()
        .all(|&t| e_ivl.min() <= t && t <= e_ivl.max())
    {
        return Ok(false);
    }
    let (c_from, c_to) = (ivl.interval.min(), ivl.interval.max());
    for t in [c_from, c_to] {
        let p = curve.evaluate_point(k, t)?;
        if !uv_meets(k, a.surface, uv, t, p, tol)? {
            return Ok(false);
        }
    }
    // E's trim on A (A's own boundary there), checked at both ends against E's curve or
    // vertex
    let Some(e_trim) = trim_on(b, e, a.fa)? else {
        return Ok(false);
    };
    for t in [e_from, e_to] {
        if !trim_meets(k, b, e, a.surface, e_trim, t, tol)? {
            return Ok(false);
        }
    }
    detour_strip_within(
        k,
        a,
        &faces.implicit,
        (curve, uv, [c_from, c_to]),
        (e_trim, [e_from, e_to]),
        tol,
    )
}

/// The certificate of [`detour_within`], on no B-rep: whether the region of A's parameter
/// plane bounded by `uv` over `c` (the detour's UV curve, its start meeting E at `e[0]` and
/// its end at `e[1]`) and by E's trim `e_trim` between `e[0]` and `e[1]` lies, on A's net,
/// within `tol` of B's surface (`implicit`), and the detour's 3D `curve` lies within `tol` of
/// A at its UV curve. The two pieces' certified hull boxes and the boxes of their two
/// junctions bound the region (a junction a half domain or more apart is refused: across a
/// seam the segment is not the region's side); [`strip_within`] encloses A's net over every
/// slab of them against `implicit` (plus the net's bound `ε`), and [`gap_within`] ties the
/// curve to its UV curve. The two pieces must have distinct ends (`c[0] < c[1]`,
/// `e[0] != e[1]`).
///
/// # Errors
///
/// Those of the evaluations and the enclosure; cancellation.
fn detour_strip_within(
    k: &Kernel,
    a: &FaceA<'_>,
    implicit: &Implicit,
    (curve, uv, [c_from, c_to]): (&Curve, &Curve, [f64; 2]),
    (e_trim, [e_from, e_to]): (&Curve, [f64; 2]),
    tol: f64,
) -> Result<bool> {
    if !(e_from != e_to && c_from < c_to) {
        return Ok(false);
    }
    let domain = a.net.natural_uv_domain();
    let Some(c_boxes) = piece_boxes(uv, Extent1d::from_min_max(c_from, c_to), &domain)? else {
        return Ok(false);
    };
    let (c_at_from, c_at_to) = ends(&c_boxes, true);
    let piece = Extent1d::from_min_max(e_from.min(e_to), e_from.max(e_to));
    let Some(e_boxes) = piece_boxes(e_trim, piece, &domain)? else {
        return Ok(false);
    };
    let (e_at_from, e_at_to) = ends(&e_boxes, e_from <= e_to);
    // the two junctions, the detour's start with E at `e_from` and its end at `e_to`
    let (Some(j_from), Some(j_to)) = (
        junction(
            c_at_from,
            e_at_from,
            uv_at(k, uv, c_from)?,
            uv_at(k, e_trim, e_from)?,
            &domain,
        ),
        junction(
            c_at_to,
            e_at_to,
            uv_at(k, uv, c_to)?,
            uv_at(k, e_trim, e_to)?,
            &domain,
        ),
    ) else {
        return Ok(false);
    };
    let mut boxes = vec![j_from, j_to];
    boxes.extend(c_boxes);
    boxes.extend(e_boxes);
    if !strip_within(k, &a.net, a.net_bound, &boxes, implicit, tol)? {
        return Ok(false);
    }
    gap_within(k, a, curve, uv, [c_from, c_to], tol, 0.01 * tol)
}

/// Whether the end between intervals `before` and the next one of a curve, classified by `c1`
/// and `c2`, only splits a run along an edge ([`splits_a_run`]), adding its place (`at`: the
/// pair and the curve) to `splits`; `false` with none to add to.
fn note_split<O: ClassObject>(
    c1: &CurveClassification<O>,
    c2: &CurveClassification<O>,
    before: Option<usize>,
    at: [usize; 2],
    splits: &mut Option<&mut Vec<[usize; 3]>>,
) -> Result<bool> {
    let (Some(splits), Some(ll)) = (splits, before) else {
        return Ok(false);
    };
    let split = splits_a_run(c1, c2, ll)?;
    if split {
        splits.push([at[0], at[1], ll]);
    }
    Ok(split)
}

/// Whether intervals `ll` and `ll + 1` of a curve are one run along an edge: on each face
/// both middles are read on one object, an edge on one of the faces at least, and the two
/// meet at one parameter. The point between them is then only where the classification met
/// another edge within the tolerance.
fn splits_a_run<O: ClassObject>(
    c1: &CurveClassification<O>,
    c2: &CurveClassification<O>,
    ll: usize,
) -> Result<bool> {
    let Some(next) = ll.checked_add(1).filter(|&n| n < c1.size().min(c2.size())) else {
        return Ok(false);
    };
    let mut on_edge = false;
    for c in [c1, c2] {
        let (a, b) = (c.at(ll)?, c.at(next)?);
        if a.mid.point_class() != b.mid.point_class()
            || a.mid.object() != b.mid.object()
            || !can_imprint(a.mid.point_class())
            || a.interval.max() != b.interval.min()
        {
            return Ok(false);
        }
        on_edge |= a.mid.point_class() == PointClassType::Edge;
    }
    Ok(on_edge)
}

/// Whether B's surface (`implicit`, a plane or a cone) passes through `p`: its distance is
/// within the rounding of reading it, a few operations on coordinates and radius no larger
/// than these. False for every other surface.
fn passes_through(implicit: &Implicit, p: Point3) -> bool {
    let size = match *implicit {
        Implicit::Plane { origin, .. } => p.length() + origin.length(),
        Implicit::Cone { origin, radius, .. } => p.length() + origin.length() + radius.abs(),
        Implicit::Sphere { .. } | Implicit::Torus { .. } => return false,
    };
    implicit.distance(p) <= gamma(16) * size
}

/// Where an interval's end lies on A's B-rep: on an edge at its parameter, at a vertex,
/// or elsewhere (another B-rep, a face, nothing).
#[derive(Clone, Copy, Debug)]
enum EndOn {
    Edge(EdgeId, f64),
    Vertex(VertexId),
    Elsewhere,
}

/// [`EndOn`] of a point classification read on A's B-rep `b`.
fn end_on<O: ClassObject>(
    brep: &impl ClassGeometry<O>,
    b: &Brep,
    end: &PointClassification<O>,
) -> EndOn {
    match end.point_class() {
        PointClassType::Edge => match end.object().and_then(|o| edge_of(brep, b, o)) {
            Some(e) => EndOn::Edge(e, end.t_param()),
            None => EndOn::Elsewhere,
        },
        PointClassType::Vertex => match end.object().and_then(|o| vertex_of(brep, b, o)) {
            Some(x) => EndOn::Vertex(x),
            None => EndOn::Elsewhere,
        },
        _ => EndOn::Elsewhere,
    }
}

/// Whether an interval end `at` is an event on N's certified `piece` other than at V: on
/// edge `n` at a parameter inside `piece` (its ends included; a parameter that is not a
/// number counts as inside), or at N's end `w` away from V (parameter `tw`) when `piece`
/// reaches `tw`. An end at V itself is E's end, kept as an event by the drop.
fn event_in_piece(
    at: EndOn,
    n: EdgeId,
    v: VertexId,
    w: Option<VertexId>,
    tw: f64,
    piece: Extent1d,
) -> bool {
    let inside = |t: f64| !(t < piece.min() || t > piece.max());
    match at {
        EndOn::Edge(e, t) => e == n && inside(t),
        EndOn::Vertex(x) => x != v && Some(x) == w && inside(tw),
        EndOn::Elsewhere => false,
    }
}

/// Which end of an edge running from `start` to `end` is the vertex `v`: `Some(true)` at
/// its start, `Some(false)` at its end; `None` when neither is, or both are (a closed
/// edge, whose two pieces either may be the strip's).
fn end_at(start: Option<VertexId>, end: Option<VertexId>, v: VertexId) -> Option<bool> {
    match (start == Some(v), end == Some(v)) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// The box closing the junction of two pieces whose ends' boxes are `a` and `b` and whose
/// UV points there are `pa` and `pb` (one 3D point): the box of both boxes, which holds
/// the segment between the points. `None` when the points are half the net's `domain` or
/// more apart in u or in v, or are not numbers: across a periodic seam they are a period
/// apart, and the segment is not the strip's boundary.
fn junction(
    a: Extent2d,
    b: Extent2d,
    pa: Point2,
    pb: Point2,
    domain: &Extent2d,
) -> Option<Extent2d> {
    let (lo, hi) = (domain.min(), domain.max());
    let near =
        (pa.x - pb.x).abs() < 0.5 * (hi.x - lo.x) && (pa.y - pb.y).abs() < 0.5 * (hi.y - lo.y);
    near.then(|| union(a, b))
}

/// The UV point of a UV curve or trim at `t`.
fn uv_at(k: &Kernel, uv: &Curve, t: f64) -> Result<Point2> {
    let q = uv.evaluate_point(k, t)?;
    Ok(Point2::new(q.x, q.y))
}

/// Whether `a` and `b` lie within `reach` of each other (`false` on any NaN).
fn points_meet(a: Point3, b: Point3, reach: f64) -> bool {
    a.distance(b) <= reach
}

/// Whether `bound` plus the net's `net_bound`, grown by its roundings, is within `reach`
/// (not a number is not within).
fn within(bound: f64, net_bound: f64, reach: f64) -> bool {
    (bound + net_bound) * (1.0 + 4.0 * f64::EPSILON) <= reach
}

/// Whether every certified 3D hull point `(q, e)` of `curve` over `piece`, with its
/// [`boundary_slack`] onto `pa` at angle sine `sine` and zone tolerance `zone`, lies
/// within `reach` of plane `pb` (with test-seam perturbation `extra`). Any missing hull,
/// non-finite bound or invalid range refuses.
#[allow(clippy::too_many_arguments)]
fn planar_piece_within(
    pa: PlanePos,
    pb: PlanePos,
    sine: f64,
    curve: &Curve,
    piece: Extent1d,
    zone: f64,
    extra: f64,
    reach: f64,
) -> bool {
    let (lo, hi) = (piece.min(), piece.max());
    if !(lo <= hi && lo.is_finite() && hi.is_finite() && zone.is_finite() && zone >= 0.0) {
        return false;
    }
    let Some(hull) = curve.piece_hull_points(&piece) else {
        return false;
    };
    if hull.is_empty() {
        return false;
    }
    hull.iter().all(|&(q, e)| {
        let (g, g_round) = pb.signed_distance(q);
        let slack = boundary_slack(pa, sine, zone, q, e);
        let bound = g.abs() + g_round + slack;
        bound.is_finite() && within(bound, extra, reach)
    })
}

/// B's surface as a strip on a planar face A is measured against it
/// ([`Strip::planar_strip_beside`]).
#[derive(Clone, Copy)]
enum Wall {
    /// A plane, with the sine of its angle to A's.
    Flat {
        /// The plane.
        plane: PlanePos,
        /// The sine of its angle to A's.
        sine: f64,
    },
    /// A cylinder or a cone, a convex body on the nappe where its radius is positive.
    Round {
        /// A point of the axis, where the radius is `radius`.
        origin: Point3,
        /// The unit axis.
        axis: Vec3,
        /// The radius at `origin`.
        radius: f64,
        /// The radius gained per unit along the axis.
        slope: f64,
        /// A unit vector square to the axis, towards the strip.
        towards: Vec3,
    },
}

impl Wall {
    /// Whether it is a cylinder or a cone.
    fn is_round(self) -> bool {
        matches!(self, Self::Round { .. })
    }

    /// `surface` as the wall a strip on the plane `pa` near the point `at` is measured
    /// against: `None` for a surface that is no plane, cylinder or cone, and at its axis.
    fn of(pa: PlanePos, surface: &Surface, at: Point3) -> Option<Self> {
        if let Some(plane) = PlanePos::from_surface(surface) {
            let sine = pa.unit_normal.cross(plane.unit_normal).length();
            return sine.is_finite().then_some(Self::Flat { plane, sine });
        }
        let Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } = AnalyticSupport::of(surface)?.implicit()
        else {
            return None;
        };
        let w = at - origin;
        let out = w - axis * w.dot(axis);
        let length = out.length();
        (length > EFF_ZERO).then(|| Self::Round {
            origin,
            axis,
            radius,
            slope: tan_angle,
            towards: out / length,
        })
    }

    /// Whether A's own boundary (on its plane `pa`) along `curve` over `piece`, an edge
    /// followed to its zone tolerance `zone`, bounds on A only points within `reach` of this
    /// wall, `extra` being the test seam's perturbation. It is asked of every certified 3D
    /// hull point `(q, e)` of the curve:
    /// - of a flat wall, whose signed distance is affine on A, the distance with its
    ///   [`boundary_slack`] ([`planar_piece_within`]);
    /// - of a round one, how far the point is outside the body, a convex function, and how
    ///   far below the plane that touches the body in the direction `towards`, an affine one
    ///   that bounds the depth inside the body from above. Both are taken at the corners of
    ///   a square on A about the point's foot, which holds every point of A's boundary within
    ///   the zone tolerance of it, and their largest values over a strip are at its corners.
    ///
    /// A missing hull, a bound that is not finite or an invalid range refuses.
    fn holds(
        self,
        pa: PlanePos,
        curve: &Curve,
        piece: Extent1d,
        zone: f64,
        extra: f64,
        reach: f64,
    ) -> bool {
        if let Self::Flat { plane, sine } = self {
            return planar_piece_within(pa, plane, sine, curve, piece, zone, extra, reach);
        }
        let (lo, hi) = (piece.min(), piece.max());
        if !(lo <= hi && lo.is_finite() && hi.is_finite() && zone.is_finite() && zone >= 0.0) {
            return false;
        }
        let Some(hull) = curve.piece_hull_points(&piece) else {
            return false;
        };
        if hull.is_empty() {
            return false;
        }
        let Some([u, v]) = axes_of(pa) else {
            return false;
        };
        hull.iter().all(|&(q, e)| {
            let (h, h_round) = pa.signed_distance(q);
            let foot = q - pa.unit_normal * h;
            let half = (zone + e + h_round) * (1.0 + gamma(8));
            [(-half, -half), (-half, half), (half, -half), (half, half)]
                .into_iter()
                .all(|(a, b)| {
                    self.round_bounds(foot + u * a + v * b, reach)
                        .is_some_and(|sides| {
                            sides.into_iter().all(|d| within(d, h_round + extra, reach))
                        })
                })
        })
    }

    /// For a round wall and a point `p` of A: how far `p` is outside the body and how far
    /// below the plane that touches it towards the strip, each measured square to the axis
    /// (no less than the distance itself) with its rounding. `None` for a flat wall, where
    /// the body is not wider than twice `reach` (near a cone's tip its other nappe is as
    /// near), and for a value that is not finite.
    fn round_bounds(self, p: Point3, reach: f64) -> Option<[f64; 2]> {
        let Self::Round {
            origin,
            axis,
            radius,
            slope,
            towards,
        } = self
        else {
            return None;
        };
        let w = p - origin;
        let along = w.dot(axis);
        let square = w - axis * along;
        let r = radius + slope * along;
        let rounding = gamma(32)
            * (1.0 + slope.abs())
            * (p.length() + origin.length() + w.length() + radius.abs());
        let sides = [
            square.length() - r + rounding,
            r - square.dot(towards) + rounding,
        ];
        (r > 2.0 * reach + rounding && sides.iter().all(|d| d.is_finite())).then_some(sides)
    }
}

/// Two unit vectors along the plane `pa`, square to each other.
fn axes_of(pa: PlanePos) -> Option<[Vec3; 2]> {
    let n = pa.unit_normal;
    let least = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        Vec3::new(1.0, 0.0, 0.0)
    } else if n.y.abs() <= n.z.abs() {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let u = n.cross(least);
    let length = u.length();
    (length > 0.5).then(|| {
        let u = u / length;
        [u, n.cross(u)]
    })
}

/// Whether the 3D curve `curve` lies within `reach` of A's surface at its UV curve `uv`'s
/// points over `range`: [`curve_uv_gap_bound`] against A's net, plus the net's bound.
/// Either curve not a B-spline (or a kind derived from one), or a gap not enclosed, is
/// not within.
fn gap_within(
    k: &Kernel,
    a: &FaceA<'_>,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    reach: f64,
    floor: f64,
) -> Result<bool> {
    let (Some(c), Some(w)) = (curve.b_spline_base(), uv.b_spline_base()) else {
        return Ok(false);
    };
    let Some(gap) = curve_uv_gap_bound(k, c, w, a.surface, range, floor)? else {
        return Ok(false);
    };
    Ok(within(gap, a.net_bound, reach))
}

/// The number of equal parameter pieces each boundary piece's hull is taken over, and of
/// equal slabs in u the strip is enclosed over.
const PIECES: u32 = 32;

/// The most pieces [`piece_boxes`] halves, over all of one curve's pieces.
const MAX_SPLITS: u32 = 64;

/// The boxes of the hulls of `uv` over [`PIECES`] equal pieces of `ivl` in parameter
/// order, each widened by its points' errors: every point of `uv` over `ivl` lies in one.
/// The hulls are those of a 3D copy of `uv` ([`uv_copy_3d`]: its `u` and `v` at the same
/// parameters), so a UV curve kept 2D has them too. A piece whose box reaches past the
/// net's `domain` ([`inside_domain`]) is halved, and its halves' boxes taken in its place,
/// at most [`MAX_SPLITS`] times: the hull of a shorter piece lies closer to the curve, so a
/// curve inside the domain whose control polygon reaches past it (a UV curve bending
/// sharply at its end on the domain's edge) gets boxes inside it. The boxes still hold
/// every point of `uv` over `ivl` and stay in parameter order. `None` when a hull cannot be
/// taken or is not finite.
///
/// # Errors
///
/// Those of the copy.
fn piece_boxes(uv: &Curve, ivl: Extent1d, domain: &Extent2d) -> Result<Option<Vec<Extent2d>>> {
    let (lo, hi) = (ivl.min(), ivl.max());
    if !(lo <= hi && lo.is_finite() && hi.is_finite()) {
        return Ok(None);
    }
    let Some(uv) = uv_copy_3d(uv)? else {
        return Ok(None);
    };
    Ok(hull_boxes(&uv, lo, hi, domain))
}

/// [`piece_boxes`] of the 3D copy `uv` over `[lo, hi]`.
fn hull_boxes(uv: &Curve, lo: f64, hi: f64, domain: &Extent2d) -> Option<Vec<Extent2d>> {
    let mut boxes = Vec::new();
    let mut splits = MAX_SPLITS;
    let mut a = lo;
    for i in 1..=PIECES {
        // (the last piece ends at `hi` exactly: the pieces cover the interval)
        let b = if i == PIECES {
            hi
        } else {
            lo + (hi - lo) * (f64::from(i) / f64::from(PIECES))
        };
        let b = b.max(a);
        // (the pieces still to box, the next one last: the boxes keep parameter order)
        let mut pending = vec![(a, b)];
        while let Some((p, q)) = pending.pop() {
            let piece = hull_box(uv, p, q)?;
            let m = 0.5 * (p + q);
            if splits > 0 && !inside_domain(&piece, domain) && p < m && m < q {
                splits -= 1;
                pending.push((m, q));
                pending.push((p, m));
            } else {
                boxes.push(piece);
            }
        }
        a = b;
    }
    Some(boxes)
}

/// The box of the hull of the 3D copy `uv` over `[a, b]`, widened by its points' errors;
/// `None` when the hull cannot be taken or is not finite.
fn hull_box(uv: &Curve, a: f64, b: f64) -> Option<Extent2d> {
    let mut piece = Extent2d::new();
    for (q, err) in uv.piece_hull_points(&Extent1d::from_min_max(a, b))? {
        if !(q.x.is_finite() && q.y.is_finite() && err.is_finite()) {
            return None;
        }
        piece.add_point(Point2::new(q.x - err, q.y - err));
        piece.add_point(Point2::new(q.x + err, q.y + err));
    }
    (piece.min().x <= piece.max().x).then_some(piece)
}

/// Whether `box_uv` lies in the net's natural `domain` within the extraction's snapping (it
/// snaps a bound to a knot within 1e-8: [`net_cut`] widens past it).
fn inside_domain(box_uv: &Extent2d, domain: &Extent2d) -> bool {
    let widen = |a: f64| 2.0e-8 * (1.0 + a.abs());
    let (n_lo, n_hi) = (domain.min(), domain.max());
    let (lo, hi) = (box_uv.min(), box_uv.max());
    n_lo.x - widen(n_lo.x) <= lo.x
        && n_lo.y - widen(n_lo.y) <= lo.y
        && hi.x <= n_hi.x + widen(n_hi.x)
        && hi.y <= n_hi.y + widen(n_hi.y)
}

/// The boxes at a piece's two ends: (at its parameter's start, at its end) when
/// `start_first`, else swapped.
fn ends(boxes: &[Extent2d], start_first: bool) -> (Extent2d, Extent2d) {
    let first = boxes.first().copied().unwrap_or_default();
    let last = boxes.last().copied().unwrap_or_default();
    if start_first {
        (first, last)
    } else {
        (last, first)
    }
}

/// The box of two boxes: it holds every segment between their points (where two pieces'
/// ends meet across a gap).
fn union(a: Extent2d, b: Extent2d) -> Extent2d {
    let mut u = a;
    u.add_point(b.min());
    u.add_point(b.max());
    u
}

/// The strip cut into [`PIECES`] equal slabs of the boxes' span in u, each the slab times
/// the span in v of the boxes meeting it (`None` for a slab no box meets). A vertical
/// line through the strip meets it between points of its boundary on that line, and each
/// such point lies in a box meeting the slab, so the strip over a slab lies in its box.
fn slabs(boxes: &[Extent2d]) -> Vec<Option<Extent2d>> {
    let mut span = Extent2d::new();
    for bx in boxes {
        span.add_point(bx.min());
        span.add_point(bx.max());
    }
    let (u0, u1) = (span.min().x, span.max().x);
    let mut out = Vec::new();
    let mut a = u0;
    for i in 1..=PIECES {
        let b = if i == PIECES {
            u1
        } else {
            u0 + (u1 - u0) * (f64::from(i) / f64::from(PIECES))
        };
        let b = b.max(a);
        let mut v: Option<(f64, f64)> = None;
        for bx in boxes {
            if bx.min().x <= b && a <= bx.max().x {
                let (lo, hi) = v.unwrap_or_else(|| (bx.min().y, bx.max().y));
                v = Some((lo.min(bx.min().y), hi.max(bx.max().y)));
            }
        }
        out.push(v.map(|(lo, hi)| Extent2d::from_bounds(a, lo, b, hi)));
        a = b;
    }
    out
}

/// Whether A's net plus its bound `net_bound` lies within `tol` of B's surface
/// (`implicit`) over the strip whose boundary lies in `boxes` (module docs): every slab
/// of [`slabs`] meets a box, lies in the net's domain, and its sub-patch's
/// [`off_surface_bound`] plus `net_bound`, grown by its roundings, is within `tol`.
///
/// # Errors
///
/// Cancellation (polled at every slab).
fn strip_within(
    k: &Kernel,
    net: &BSplineSurface,
    net_bound: f64,
    boxes: &[Extent2d],
    implicit: &Implicit,
    tol: f64,
) -> Result<bool> {
    let mut worst = 0.0_f64;
    for slab in slabs(boxes) {
        k.check_cancelled(OP)?;
        let Some(slab) = slab else {
            return Ok(false);
        };
        let Some(bound) = net_bound_over(net, &slab, implicit) else {
            return Ok(false);
        };
        worst = worst.max(bound);
        if !within(worst, net_bound, tol) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The most edges a chain E ([`Strip::beside`]) runs along.
const MAX_CHAIN: usize = 8;

/// A chain of edges E the strip may lie beside: its edges from the curve's end at E,
/// the vertex X it starts at (on the first edge's side away from the chain), its end V
/// away from the curve's end at E, the curve's far end, the curve's parameters at its
/// two ends (at E first), and the first edge's parameter at the curve's end on it when
/// that end lies on it rather than at X, or the edge N0 of A at X (not in the chain) and
/// its parameter when that end lies on N0 instead. At a corner ([`Strip::corner`]) the chain
/// is empty and V is X.
#[derive(Clone)]
struct Candidate {
    chain: Vec<EdgeId>,
    x: VertexId,
    v: VertexId,
    far: Far,
    t: [f64; 2],
    e_at_x: Option<f64>,
    near: Option<(EdgeId, f64)>,
}

/// The piece of a side edge N of A ([`Strip::side_piece`]) from its end at the chain to
/// the curve's end on it: the box and UV point at each of its two ends, the boxes of the
/// piece, and its 3D curve, trim, range and tolerance (for its gap).
struct Side<'b> {
    at_end: (Extent2d, Point2),
    at_curve: (Extent2d, Point2),
    boxes: Vec<Extent2d>,
    gap: (&'b Curve, &'b Curve, [f64; 2], f64),
    junctions: usize,
}

/// Where the curve's end at E lies: at a vertex X (an end of the candidate E), or on the
/// edge E at E's parameter. The second is the classification of a curve that runs
/// within the tolerance of E from E's end and leaves it: the curve's interval in A then
/// starts where it leaves E, on E.
#[derive(Clone, Copy)]
enum XOn {
    Vertex(VertexId),
    Edge(EdgeId, f64),
}

/// Where the curve ends away from E: on A's boundary edge N at N's parameter, or at a
/// vertex.
#[derive(Clone, Copy)]
enum Far {
    Edge(EdgeId, f64),
    Vertex(VertexId),
    /// Inside A, on an edge of B (its rim) at the parameter: B ends there.
    Rim(f64),
}

/// A's net and its certified distance `ε` from A's surface: a B-spline surface is its own
/// net, `ε` the bound of the definition it is kept as the net of (a round's, a corner's, a
/// draft's, a section blend's or a sweep's) or 0 for a plain one; a procedural blend its
/// net with the net's bound. `None` for every other kind, and for a bound that is not a
/// finite number at least 0. The bound may be stated, not proved: a caller whose decision
/// needs a proved one asks [`kept_bound_proved`] itself ([`detour_faces`] does).
pub fn net_of(surface: &Surface) -> Option<(BSplineSurface, f64)> {
    let net = match surface.kind() {
        SurfaceKind::BSpline(b) => b,
        SurfaceKind::ProceduralBlend(pb) => pb.net(),
        _ => return None,
    };
    let bound = match surface.procedural_definition() {
        Some(definition) => definition.bound(),
        None if matches!(surface.kind(), SurfaceKind::BSpline(_)) => 0.0,
        // (a procedural blend always has its definition)
        None => return None,
    };
    // (`clone` fixes the knots up, which can move near-coincident ones: the net certified
    // is the face's own)
    (bound >= 0.0 && bound.is_finite()).then(|| (net.clone_exact(), bound))
}

/// The bound of [`off_surface_bound`] over the net's sub-patch covering `box_uv`: the
/// net's knots in u and in v must be finite and non-decreasing (each knot insertion's
/// ratio then lies in `[0, 1]`, as the rounding count assumes) and clamped with end
/// multiplicity exactly `d + 1` (the extraction takes the net as clamped: on an unclamped
/// net its patch at an end on the valid domain's end knot is not A, and above `d + 1` A's
/// point at the domain end is a control point the cut drops), the box
/// must lie in the net's domain within the extraction's snapping (a box past it would
/// hold points of no face, or of the surface across a seam), and the sub-patch is
/// extracted over the box widened by that snapping and must cover the box; else `None`.
///
/// The sub-patch is A's own surface over its domain, by construction: it is cut by
/// [`extract_patch`] from A's NURB directly, its ends first snapped here as the extraction
/// would, and refused unless each snapped end is a fixed point of that snap (so the
/// extraction's snap moves nothing and no reparametrisation rescales or shifts its knots;
/// where A has knots closer than the snapping, a second snap could move an end to an
/// earlier knot and shift the patch off A), and it is never passed through a knot fixup (`copy_sub_patch` and
/// `from_gw_nurb` spread knots closer than 1.2e-8 without moving the control points, a
/// different surface the bound would not count). Its knots must then be bit-equal to A's
/// inside its domain and its ends the snapped box's, else `None`.
///
/// A bound that cannot be made is `None` too, a refusal: the drop is then not decided and
/// the pair goes down today's path (an interior knot of multiplicity `d + 1` makes the
/// Bézier decomposition fail, and that must not fail the boolean).
fn net_bound_over(net: &BSplineSurface, box_uv: &Extent2d, implicit: &Implicit) -> Option<f64> {
    let cut = net_cut(net, box_uv)?;
    // (borrowed: no knot fixup)
    off_surface_bound(&BSplineSurface::from_nurb(cut, true), implicit, net)
        .ok()
        .flatten()
}

/// [`net_bound_over`]'s sub-patch of `net` covering `box_uv`, its knots `net`'s own;
/// `None` where there is none, and for a net whose knots do not meet
/// [`net_bound_over`]'s conditions (unclamped, non-monotone, non-finite, or an end
/// multiplicity other than `d + 1`).
pub fn net_cut(net: &BSplineSurface, box_uv: &Extent2d) -> Option<NurbSurface> {
    let nurb = net.gw_nurb()?;
    let natural = net.natural_uv_domain();
    let (n_lo, n_hi) = (natural.min(), natural.max());
    // (the extraction snaps a bound to a knot within 1e-8: widen past it, and check)
    let widen = |a: f64| 2.0e-8 * (1.0 + a.abs());
    let (lo, hi) = (box_uv.min(), box_uv.max());
    if !inside_domain(box_uv, &natural) {
        return None;
    }
    // (A's points are its surface's over its domain: the box is cut to the domain, the
    // hulls' errors may reach past it)
    let (lo, hi) = (
        Point2::new(lo.x.max(n_lo.x), lo.y.max(n_lo.y)),
        Point2::new(hi.x.min(n_hi.x), hi.y.min(n_hi.y)),
    );
    if !(lo.x <= hi.x && lo.y <= hi.y) {
        return None;
    }
    let (_, _, r, s) = nurb.array_sizes();
    let uk = nurb.u_knots().get(..=r)?;
    let vk = nurb.v_knots().get(..=s)?;
    // the extraction takes the net as clamped: at an end on `k_p` or `k_{r-p}` of an
    // unclamped net its patch is not A (its domain `[k_0, k_r]` is wider than the valid
    // `[k_p, k_{r-p}]` too), so only clamped nets are cut, as `srf_piece_box` requires
    let (p, q) = nurb.degrees();
    if !is_clamped(uk, p) || !is_clamped(vk, q) {
        return None;
    }
    // and as a net of finite, non-decreasing knots (each insertion's ratio in [0, 1], as
    // the rounding count assumes) whose ends have multiplicity exactly `d + 1` (a first
    // or last point with no support is still A's point at the domain end, and the cut
    // would drop it), else no cut
    if !knots_fit_a_cut(uk, p, nurb.n()) || !knots_fit_a_cut(vk, q, nurb.m()) {
        return None;
    }
    // the widened box in the domain (as `copy_sub_patch` cut it), each end snapped as
    // `extract_patch` snaps it: to the first of the knots `0..r` within its tolerance
    let snap = |x: f64, knots: &[f64]| {
        let mut x = x;
        let _ = patch_snap(
            &mut x,
            knots,
            isize::try_from(knots.len().saturating_sub(1)).unwrap_or(0),
        );
        x
    };
    let rect = Rectangle {
        ul: snap((lo.x - widen(lo.x)).max(n_lo.x), uk),
        ur: snap((hi.x + widen(hi.x)).min(n_hi.x), uk),
        vb: snap((lo.y - widen(lo.y)).max(n_lo.y), vk),
        vt: snap((hi.y + widen(hi.y)).min(n_hi.y), vk),
    };
    // the extraction snaps each end again: only where that snap is the identity is its
    // patch A over `rect` (a knot within the tolerance of a snapped end would move it,
    // and the reparametrisation back to `rect` would shift the patch off A)
    let fixed = snap(rect.ul, uk) == rect.ul
        && snap(rect.ur, uk) == rect.ur
        && snap(rect.vb, vk) == rect.vb
        && snap(rect.vt, vk) == rect.vt;
    if !fixed {
        return None;
    }
    let cut = extract_patch(nurb, rect).ok()?;
    let (_, _, cr, cs) = cut.array_sizes();
    let (p, q) = cut.degrees();
    let own = knots_are_nets(cut.u_knots().get(..=cr)?, uk, p, rect.ul, rect.ur)
        && knots_are_nets(cut.v_knots().get(..=cs)?, vk, q, rect.vb, rect.vt);
    let covers = rect.ul <= lo.x && rect.vb <= lo.y && hi.x <= rect.ur && hi.y <= rect.vt;
    (own && covers).then_some(cut)
}

/// Whether a clamped knot vector of degree `d` with last control index `n` can be cut:
/// `n + d + 2` finite, non-decreasing knots ([`nonempty_spans`], as `srf_piece_box`
/// requires) whose first and last values occur exactly `d + 1` times, and whose range
/// `last − first` is finite (each insertion's ratio divides by a span: an overflowing one
/// is infinite and the ratio 0, a cut that is not the net's).
fn knots_fit_a_cut(knots: &[f64], d: usize, n: usize) -> bool {
    let len = knots.len();
    let simple_end = |i: Option<usize>| {
        i.and_then(|i| Some((knots.get(i)?, knots.get(i.checked_add(1)?)?)))
            .is_some_and(|(a, b)| a < b)
    };
    let finite_range = match (knots.first(), knots.last()) {
        (Some(&a), Some(&b)) => (b - a).is_finite(),
        _ => false,
    };
    nonempty_spans(knots, d, n).is_some()
        && finite_range
        && simple_end(Some(d))
        && simple_end(len.checked_sub(d.saturating_add(2)))
}

/// Whether the knots `cut` of a patch of degree `d` cut from a net with knots `net` over
/// `[a, b]` are the net's own: `d + 1` of `a`, the net's knots strictly between `a` and
/// `b` bit for bit, and `d + 1` of `b`.
fn knots_are_nets(cut: &[f64], net: &[f64], d: usize, a: f64, b: f64) -> bool {
    let ends = d.saturating_add(1);
    let Some(inner) = cut.len().checked_sub(ends) else {
        return false;
    };
    let (Some(head), Some(tail), Some(mid)) = (
        cut.get(..ends),
        cut.get(inner..),
        cut.get(ends.min(inner)..inner),
    ) else {
        return false;
    };
    inner >= ends
        && head.iter().all(|&k| k == a)
        && tail.iter().all(|&k| k == b)
        && mid
            .iter()
            .copied()
            .eq(net.iter().copied().filter(|&k| a < k && k < b))
}

/// Whether edge `e`'s UV trim `trim` on `surface` meets the edge at parameter `t`: at an
/// end of the edge's interval it meets the end's vertex within `tol` plus the vertex's
/// tolerance (the edge's curve and its trims each end within that of the vertex), inside
/// the interval the edge's curve within `tol` plus the edge's tolerance. A cheap filter
/// before the certified gap ([`gap_within`]).
///
/// # Errors
///
/// Those of the topology walk and of the evaluations.
fn trim_meets(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    surface: &Surface,
    trim: &Curve,
    t: f64,
    tol: f64,
) -> Result<bool> {
    let rec = b.edge(e)?;
    let (Some(curve), ivl, edge_tol) = (rec.curve.as_ref(), rec.interval, rec.tolerance) else {
        return Ok(false);
    };
    let end = if t == ivl.min() {
        edge::start_vertex(b, e)?
    } else if t == ivl.max() {
        edge::end_vertex(b, e)?
    } else {
        None
    };
    match end {
        Some(v) => uv_meets(
            k,
            surface,
            trim,
            t,
            vertex::point(b, v)?,
            tol + vertex::tolerance(b, v)?,
        ),
        None => uv_meets(
            k,
            surface,
            trim,
            t,
            curve.evaluate_point(k, t)?,
            tol + edge_tol,
        ),
    }
}

/// Whether the surface's point at `uv_curve(t)` lies within `reach` of `p`.
fn uv_meets(
    k: &Kernel,
    surface: &Surface,
    uv_curve: &Curve,
    t: f64,
    p: Point3,
    reach: f64,
) -> Result<bool> {
    let q = uv_curve.evaluate_point(k, t)?;
    let s = surface.evaluate_point(k, Point2::new(q.x, q.y))?;
    Ok(s.distance(p) <= reach)
}

/// Whether a curve interval can be a strip's curve on its face: it runs inside the face
/// and one of its ends is a vertex or on an edge (the end at E).
fn shape_fits<O: ClassObject>(ivl: &CurveInterval<O>) -> bool {
    let on_boundary = |c: &PointClassification<O>| {
        matches!(
            c.point_class(),
            PointClassType::Vertex | PointClassType::Edge
        )
    };
    ivl.mid.point_class() == PointClassType::Face
        && (on_boundary(&ivl.start) || on_boundary(&ivl.end))
}

/// An edge use of edge `e` on face `fa`, where the edge meets the face once: its uses
/// on the face are one use and its mate (the face's two sides). `None` for none, or for
/// a use besides those (a seam, the face on both sides of the edge).
fn single_edgeuse_on(b: &Brep, e: EdgeId, fa: FaceId) -> Result<Option<EdgeuseId>> {
    let mut found: Option<(EdgeuseId, Option<EdgeuseId>)> = None;
    for eu in edge::edgeuses(b, e, None, None)? {
        if eu1::face(b, eu)? != Some(fa) {
            continue;
        }
        match found {
            None => found = Some((eu, eu1::mate(b, eu)?)),
            Some((first, mate)) => {
                if eu != first && Some(eu) != mate {
                    return Ok(None);
                }
            }
        }
    }
    Ok(found.map(|(eu, _)| eu))
}

/// The UV trim curve on face `fa` of edge `e`'s single edge use there, as the B-rep holds
/// it (none is made: a missing trim refuses the strip).
fn trim_on(b: &Brep, e: EdgeId, fa: FaceId) -> Result<Option<&Curve>> {
    match single_edgeuse_on(b, e, fa)? {
        // (its own or its mate's: both on the face)
        Some(eu) => Ok(eu1::uv_trim_curve(b, eu)?.0),
        None => Ok(None),
    }
}

/// The vertex a classification object of A's B-rep names (a vertex or its use).
fn vertex_of<O: ClassObject>(brep: &impl ClassGeometry<O>, b: &Brep, o: O) -> Option<VertexId> {
    match ClassGeometry::topology_entity(brep, o)? {
        (ob, EntityRef::Vertex(v)) if core::ptr::eq(ob, b) => Some(v),
        (ob, EntityRef::Vertexuse(vu)) if core::ptr::eq(ob, b) => vertexuse::vertex(b, vu).ok()?,
        _ => None,
    }
}

/// The edge a classification object of A's B-rep names (an edge or its use).
fn edge_of<O: ClassObject>(brep: &impl ClassGeometry<O>, b: &Brep, o: O) -> Option<EdgeId> {
    match ClassGeometry::topology_entity(brep, o)? {
        (ob, EntityRef::Edge(e)) if core::ptr::eq(ob, b) => Some(e),
        (ob, EntityRef::Edgeuse(eu)) if core::ptr::eq(ob, b) => eu1::edge(b, eu).ok()?,
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    const N: EdgeId = EdgeId::from_index(7);
    const V: VertexId = VertexId::from_index(1);
    const W: VertexId = VertexId::from_index(2);

    /// V's end of an edge is found by identity; a closed edge (both ends V) and an edge
    /// not at V are refused, whatever their points' distances.
    #[test]
    fn the_end_at_v_is_found_by_identity_and_a_closed_edge_is_refused() {
        assert_eq!(end_at(Some(V), Some(W), V), Some(true));
        assert_eq!(end_at(Some(W), Some(V), V), Some(false));
        assert_eq!(end_at(Some(V), Some(V), V), None);
        assert_eq!(end_at(Some(W), Some(W), V), None);
        assert_eq!(end_at(None, None, V), None);
    }

    /// A junction of two UV points of one 3D point: near points (a ten-thousandth of the
    /// domain apart) close it with the box of both end boxes; points across a periodic
    /// seam (u 0.001 and 0.999 of a domain 0..1: a period less 0.002 apart), or not
    /// numbers, are refused.
    #[test]
    fn a_junction_across_a_seam_is_refused() {
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let a = Extent2d::from_bounds(0.40, 0.10, 0.45, 0.20);
        let b = Extent2d::from_bounds(0.45, 0.20, 0.50, 0.30);
        let got = junction(
            a,
            b,
            Point2::new(0.45, 0.2),
            Point2::new(0.4501, 0.2),
            &domain,
        )
        .unwrap();
        assert_eq!(got.min(), Point2::new(0.40, 0.10));
        assert_eq!(got.max(), Point2::new(0.50, 0.30));
        let seam_u = junction(
            a,
            b,
            Point2::new(0.001, 0.2),
            Point2::new(0.999, 0.2),
            &domain,
        );
        assert!(seam_u.is_none());
        let seam_v = junction(a, b, Point2::new(0.4, 0.0), Point2::new(0.4, 1.0), &domain);
        assert!(seam_v.is_none());
        let nan = junction(
            a,
            b,
            Point2::new(f64::NAN, 0.2),
            Point2::new(0.4, 0.2),
            &domain,
        );
        assert!(nan.is_none());
    }

    /// An interval end on N inside the certified piece (its ends included), or at N's far
    /// end when the piece reaches it, is an event that refuses the drop; an end on N past
    /// the piece, at V, at N's far end the piece does not reach, on another edge or
    /// elsewhere is not; a parameter that is not a number refuses.
    #[test]
    fn an_event_on_the_piece_of_n_refuses_the_drop() {
        let piece = Extent1d::from_min_max(0.0, 0.25);
        let other = EdgeId::from_index(8);
        let at = |end| event_in_piece(end, N, V, Some(W), 1.0, piece);
        assert!(at(EndOn::Edge(N, 0.1)));
        assert!(at(EndOn::Edge(N, 0.0)));
        assert!(at(EndOn::Edge(N, 0.25)));
        assert!(at(EndOn::Edge(N, f64::NAN)));
        assert!(!at(EndOn::Edge(N, 0.5)));
        assert!(!at(EndOn::Edge(other, 0.1)));
        assert!(!at(EndOn::Vertex(V)));
        assert!(!at(EndOn::Vertex(W)));
        assert!(!at(EndOn::Elsewhere));
        // (the piece reaching N's far end W: an end at W is on it)
        let whole = Extent1d::from_min_max(0.0, 1.0);
        assert!(event_in_piece(EndOn::Vertex(W), N, V, Some(W), 1.0, whole));
    }

    /// The bilinear patch z = 1e-3 x (x, y in 0..1) against the plane z = 0, over the
    /// strip x in 0..0.5 (its boundary's boxes): the strip reaches 5e-4 from the plane, so
    /// it is within 1e-3 and the curve beside it is dropped, but a strip off B by more
    /// than the tolerance keeps its curve: held to 4e-4, or within 1e-3 with a net bound of
    /// 6e-4 added, it is not within.
    #[test]
    fn a_strip_off_b_keeps_its_curve() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 0.0, 1e-3),
                Point3::new(1.0, 1.0, 1e-3),
            ],
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        })
        .unwrap();
        let plane = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        let k = Kernel::default();
        // (the strip's boundary: its sides x = 0 and x = 0.5, and its ends y = 0 and 1)
        let boxes = [
            Extent2d::from_bounds(0.0, 0.0, 0.0, 1.0),
            Extent2d::from_bounds(0.5, 0.0, 0.5, 1.0),
            Extent2d::from_bounds(0.0, 0.0, 0.5, 0.0),
            Extent2d::from_bounds(0.0, 1.0, 0.5, 1.0),
        ];
        assert!(strip_within(&k, &net, 0.0, &boxes, &plane, 1e-3).unwrap());
        assert!(!strip_within(&k, &net, 0.0, &boxes, &plane, 4e-4).unwrap());
        assert!(!strip_within(&k, &net, 6e-4, &boxes, &plane, 1e-3).unwrap());
        // (not a number is not within)
        assert!(!strip_within(&k, &net, f64::NAN, &boxes, &plane, 1e-3).unwrap());
        // (a cancelled kernel stops the enclosure: cancellation, not a refusal)
        let token = crate::kernel::CancelToken::default();
        token.cancel();
        let cancelled = Kernel {
            cancel: Some(token),
            ..Kernel::default()
        };
        let stopped = strip_within(&cancelled, &net, 0.0, &boxes, &plane, 1e-3);
        assert!(
            matches!(&stopped, Err(e) if e.is_cancelled()),
            "{stopped:?}"
        );
    }

    /// [`gap_within`] of a line 4.2e-7 above the plane patch z = 0 at the UV line under it
    /// (the same parameters): within a reach of 5e-6, not within 1e-7 (the curve is not
    /// the image of its UV curve there), nor within 5e-6 once a net bound of 5e-6 is added.
    #[test]
    fn a_curve_off_its_uv_image_is_not_tied() {
        use crate::nurbs::b_spline_curve::{BSplineCurve, KnotType};
        use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        })
        .unwrap();
        let surface = Surface::from(net.clone());
        let line = |z: f64| {
            let c = NurbCurve::new(
                vec![CPoint::new(0.2, 0.3, z, NOW), CPoint::new(0.7, 0.6, z, NOW)],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap();
            Curve::from(BSplineCurve::from_nurb(c, 3, false))
        };
        let (curve, uv) = (line(4.2e-7), line(0.0));
        let b = Brep::new();
        let face = |net_bound| FaceA {
            b: &b,
            fa: FaceId::from_index(0),
            surface: &surface,
            net: net.clone(),
            net_bound,
        };
        let tied =
            |a: &FaceA<'_>, reach| gap_within(&k, a, &curve, &uv, [0.0, 1.0], reach, 1e-9).unwrap();
        assert!(tied(&face(0.0), 5e-6));
        assert!(!tied(&face(0.0), 1e-7));
        assert!(!tied(&face(5e-6), 5e-6));
    }

    /// [`detour_strip_within`] on the patch z = 1e-3 u over the unit square (the plane
    /// z = 0 its B, tangent to it nowhere but within 5e-4 of it for u up to 0.5): a detour
    /// leaving E's trim u = 0 at v = 0.2 for (0.5, 0.5) and coming back at v = 0.8, its 3D
    /// curve the patch's image of its UV polyline, bounds a strip reaching 5e-4 off the
    /// plane. It is within 1e-3, not within 4e-4; a 3D curve lifted 2e-3 off its UV image is
    /// not tied to it; and with E's trim a whole domain away (u = 1) the junctions are
    /// refused.
    #[test]
    fn a_detour_over_a_strip_within_the_tolerance_is_certified() {
        use crate::nurbs::b_spline_curve::{BSplineCurve, KnotType};
        use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 0.0, 1e-3),
                Point3::new(1.0, 1.0, 1e-3),
            ],
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        })
        .unwrap();
        let surface = Surface::from(net.clone());
        let plane = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        let polyline = |points: &[[f64; 3]], knots: Vec<f64>| {
            let c = NurbCurve::new(
                points
                    .iter()
                    .map(|p| CPoint::new(p[0], p[1], p[2], NOW))
                    .collect(),
                1,
                knots,
            )
            .unwrap();
            Curve::from(BSplineCurve::from_nurb(c, 3, false))
        };
        let knots = || vec![0.0, 0.0, 0.5, 1.0, 1.0];
        let uv = polyline(
            &[[0.0, 0.2, 0.0], [0.5, 0.5, 0.0], [0.0, 0.8, 0.0]],
            knots(),
        );
        let lifted = |z: f64| {
            polyline(
                &[[0.0, 0.2, z], [0.5, 0.5, 5e-4 + z], [0.0, 0.8, z]],
                knots(),
            )
        };
        let trim_at = |u: f64| polyline(&[[u, 0.0, 0.0], [u, 1.0, 0.0]], vec![0.0, 0.0, 1.0, 1.0]);
        let b = Brep::new();
        let a = FaceA {
            b: &b,
            fa: FaceId::from_index(0),
            surface: &surface,
            net,
            net_bound: 0.0,
        };
        let within = |curve: &Curve, trim: &Curve, tol| {
            detour_strip_within(
                &k,
                &a,
                &plane,
                (curve, &uv, [0.0, 1.0]),
                (trim, [0.2, 0.8]),
                tol,
            )
            .unwrap()
        };
        let (exact, e) = (lifted(0.0), trim_at(0.0));
        assert!(within(&exact, &e, 1e-3));
        assert!(!within(&exact, &e, 4e-4));
        assert!(!within(&lifted(2e-3), &e, 1e-3));
        assert!(!within(&exact, &trim_at(1.0), 1e-3));
    }

    /// A box past the net's domain by more than the extraction's snapping (a boundary
    /// piece running across a seam, or off the face) has no bound.
    #[test]
    fn a_box_past_the_net_has_no_bound() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        })
        .unwrap();
        let plane = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        let inside = Extent2d::from_bounds(0.25, 0.25, 0.75, 0.75);
        let on = net_bound_over(&net, &inside, &plane).unwrap();
        assert!((0.0..=1e-13).contains(&on), "{on:e}");
        let past = Extent2d::from_bounds(0.25, 0.25, 1.01, 0.75);
        assert_eq!(net_bound_over(&net, &past, &plane), None);
    }

    /// r4 B8: the sub-patch whose bound is taken is A's own surface. A cubic net in u with
    /// an interior knot at 0.5 and a box starting 1.9e-8 past it: the widened end
    /// (0.5 − 1.1e-8) is outside the extraction's snapping (1e-8) but within the knot
    /// fixup's 1.2e-8, which `copy_sub_patch` ran and moved the knot by 1.1e-9 without
    /// moving a control point. The cut keeps the knot 0.5 bit for bit; a box whose
    /// widened end falls within the snapping starts at the knot exactly (no
    /// reparametrisation); both cover their boxes and have a bound.
    #[test]
    fn the_cut_keeps_the_nets_knots() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
        let points: Vec<Point3> = (0..5)
            .flat_map(|i| {
                (0..2).map(move |j| {
                    let x = f64::from(i) / 4.0;
                    Point3::new(x, f64::from(j), 0.1 * det::sin(3.0 * x))
                })
            })
            .collect();
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[4, 1, 4],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 0.5, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let plane = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        // past the snapping, inside the fixup's reach
        let near = Extent2d::from_bounds(0.5 + 1.9e-8, 0.25, 0.9, 0.75);
        let lo = near.min().x;
        let wide = lo - 2.0e-8 * (1.0 + lo);
        assert!(0.5 - wide > 1e-8 && 0.5 - wide < 1.2e-8, "{:e}", 0.5 - wide);
        let cut = net_cut(&net, &near).unwrap();
        let (_, _, r, _) = cut.array_sizes();
        let u = &cut.u_knots()[..=r];
        assert_eq!(u.iter().filter(|&&k| k == 0.5).count(), 1, "{u:?}");
        assert!(u[0] <= lo && 0.9 <= u[r], "{u:?}");
        assert!(net_bound_over(&net, &near, &plane).is_some());
        // within the snapping: the cut starts at the knot
        let snapped = Extent2d::from_bounds(0.5 + 2.5e-8, 0.25, 0.9, 0.75);
        let cut = net_cut(&net, &snapped).unwrap();
        assert_eq!(cut.u_knots()[0], 0.5);
        assert!(net_bound_over(&net, &snapped, &plane).is_some());
    }

    /// r5 B9: where A has distinct knots closer than the snapping, the extraction would
    /// snap an end already snapped onto `k_i` again, to an earlier `k_j`, and reparametrise
    /// `[k_j, k_l]` back to `[k_i, k_m]`: a translation (exact for these dyadic knots) whose
    /// knots pass the bitwise check while the patch is A shifted in u (2.0 off A here). A
    /// cubic net with 31 knots 2⁻²⁸ apart, zig-zag points (set without a knot fixup), and
    /// a box whose widened ends fall 8e-9 above `k_3` and `k_25`: the cut is refused, and
    /// any cut that were given would have to be A.
    #[test]
    fn a_cut_whose_ends_the_extraction_would_snap_again_is_refused() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
        use crate::nurbs::knots::Side;
        let g = det::powi(2f64, -28);
        let interior: Vec<f64> = (0..31).map(|t| 0.5 + f64::from(t) * g).collect();
        let points: Vec<Point3> = (0..35u32)
            .flat_map(|i| {
                (0..2u32).map(move |j| Point3::new(f64::from(i), f64::from(j), f64::from(i % 2)))
            })
            .collect();
        // built with spaced knots, then the dense ones set without a fixup (borrowed)
        let mut knots = vec![0.0];
        knots.extend((0..31).map(|t| 0.1 + 0.025 * f64::from(t)));
        knots.push(1.0);
        let mut mults = vec![4];
        mults.extend(std::iter::repeat_n(1, 31));
        mults.push(4);
        let base = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &mults,
            v_multiplicities: &[2, 2],
            u_knots: &knots,
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let mut nurb = base.gw_nurb().unwrap().clone();
        for (k, &x) in nurb.u_knots_mut()[4..4 + 31].iter_mut().zip(&interior) {
            *k = x;
        }
        let net = BSplineSurface::from_nurb(nurb.clone(), true);
        // widened ends within the snapping above k_3 and k_25, outside it above k_2, k_24
        let (kn_i, kn_m) = (interior[3], interior[25]);
        let mut lo = (kn_i + 8.0e-9 + 2.0e-8) / (1.0 - 2.0e-8);
        while lo - 2.0e-8 * (1.0 + lo) < kn_i - g + 1.0e-8 {
            lo += 1e-12;
        }
        let mut hi = (kn_m + 8.0e-9 - 2.0e-8) / (1.0 + 2.0e-8);
        while hi + 2.0e-8 * (1.0 + hi) < kn_m - g + 1.0e-8 {
            hi += 1e-12;
        }
        assert!(lo < hi, "{lo} {hi}");
        let bx = Extent2d::from_bounds(lo, 0.25, hi, 0.75);
        if let Some(cut) = net_cut(&net, &bx) {
            let (_, _, r, _) = cut.array_sizes();
            let (a, b) = (cut.u_knots()[0], cut.u_knots()[r]);
            let worst = (0..=20)
                .map(|t| {
                    let u = a + (b - a) * f64::from(t) / 20.0;
                    let on_a = nurb.eval(u, 0.5, Side::Left, Side::Left).unwrap();
                    let on_cut = cut.eval(u, 0.5, Side::Left, Side::Left).unwrap();
                    (on_a - on_cut).length()
                })
                .fold(0.0f64, f64::max);
            panic!("a cut over [{a}, {b}] was given, {worst:e} off A");
        }
        let plane = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        assert_eq!(net_bound_over(&net, &bx, &plane), None);
    }

    /// r6 B10: the extraction takes the net as clamped. On a cubic net with unclamped u
    /// knots `0, 1, …, 11` (valid domain `[3, 8]`; set without a knot fixup), a box whose
    /// widened end snaps onto `k_{r-p} = 8` or `k_p = 3` was cut to a patch that is not A
    /// (1.30 and 1.46 off it), and with these control-point heights the bound over the
    /// upper box was 0.50000006 while A is 0.545 off the plane inside it. Both cuts are
    /// refused; any cut that were given would have to be A.
    #[test]
    fn a_net_with_unclamped_knots_is_not_cut() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
        use crate::nurbs::knots::Side;
        let z = [0.0, 0.0, 0.0, -1.0, 1.0, -1.0, 0.0, 0.0];
        let points: Vec<Point3> = (0..8u32)
            .flat_map(|i| {
                (0..2u32).map(move |j| Point3::new(f64::from(i), f64::from(j), z[i as usize]))
            })
            .collect();
        let base = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[4, 1, 1, 1, 1, 4],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 0.2, 0.4, 0.6, 0.8, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let mut nurb = base.gw_nurb().unwrap().clone();
        let (_, _, r, _) = nurb.array_sizes();
        assert_eq!(r, 11);
        for (i, k) in nurb.u_knots_mut()[..=r].iter_mut().enumerate() {
            *k = i as f64;
        }
        let net = BSplineSurface::from_nurb(nurb.clone(), true);
        let plane = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        let hi = (8.0 - 5e-9 - 2e-8) / (1.0 + 2e-8);
        let lo = (3.0 + 5e-9 + 2e-8) / (1.0 - 2e-8);
        for (a, b) in [(5.0, hi), (lo, 6.0)] {
            let bx = Extent2d::from_bounds(a, 0.25, b, 0.75);
            if let Some(cut) = net_cut(&net, &bx) {
                let (_, _, cr, _) = cut.array_sizes();
                let (ca, cb) = (cut.u_knots()[0], cut.u_knots()[cr]);
                let worst = (0..=40)
                    .map(|t| {
                        let u = ca + (cb - ca) * f64::from(t) / 40.0;
                        let on_a = nurb.eval(u, 0.5, Side::Left, Side::Left).unwrap();
                        let on_cut = cut.eval(u, 0.5, Side::Left, Side::Left).unwrap();
                        (on_a - on_cut).length()
                    })
                    .fold(0.0f64, f64::max);
                let bound = net_bound_over(&net, &bx, &plane);
                panic!("box [{a}, {b}]: a cut over [{ca}, {cb}] was given, {worst:e} off A, bound {bound:?}");
            }
            assert_eq!(net_bound_over(&net, &bx, &plane), None);
        }
    }

    /// A cubic × linear net of 8 × 2 points at heights `z` (one per u row), built clamped
    /// and then given the u knots `u` without a knot fixup (borrowed).
    fn cubic_net_with_u_knots(u: &[f64; 12], z: &[f64; 8]) -> (BSplineSurface, NurbSurface) {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
        let points: Vec<Point3> = (0..8u32)
            .flat_map(|i| {
                (0..2u32).map(move |j| Point3::new(f64::from(i), f64::from(j), z[i as usize]))
            })
            .collect();
        let base = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[4, 1, 1, 1, 1, 4],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 0.2, 0.4, 0.6, 0.8, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let mut nurb = base.gw_nurb().unwrap().clone();
        let (_, _, r, _) = nurb.array_sizes();
        assert_eq!(r, 11);
        nurb.u_knots_mut()[..=r].copy_from_slice(u);
        (BSplineSurface::from_nurb(nurb.clone(), true), nurb)
    }

    /// The largest `|A.z|` over the box at 101 × 5 parameters, for a panic's diagnostic only.
    fn sampled_height(nurb: &NurbSurface, bx: &Extent2d) -> f64 {
        use crate::nurbs::knots::Side;
        let (lo, hi) = (bx.min(), bx.max());
        (0..=100)
            .flat_map(|s| (0..=4).map(move |t| (s, t)))
            .filter_map(|(s, t)| {
                let u = lo.x + (hi.x - lo.x) * f64::from(s) / 100.0;
                let v = lo.y + (hi.y - lo.y) * f64::from(t) / 4.0;
                nurb.eval(u, v, Side::Left, Side::Left).ok()
            })
            .fold(0.0f64, |m, p| m.max(p.z.abs()))
    }

    /// r7 B11: knots that are clamped but not non-decreasing (`0⁴, 0.6, 0.4, 0.7, 0.8, 1⁴`)
    /// break the extraction's insertion ratios in `[0, 1]`, and the bitwise knot check
    /// matches them in order; the review measured a bound of 1.6949e-4 against A 1.6980e-4
    /// off the plane inside such a box. The net is not cut.
    #[test]
    fn a_net_with_decreasing_knots_is_not_cut() {
        let u = [0.0, 0.0, 0.0, 0.0, 0.6, 0.4, 0.7, 0.8, 1.0, 1.0, 1.0, 1.0];
        let z = [0.3, -0.2, 1.0, 0.5, -0.7, 0.2, 0.9, -0.4];
        let (net, nurb) = cubic_net_with_u_knots(&u, &z);
        let plane = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        for (a, b) in [(-5e-9, 0.6), (0.3, 0.9), (0.0, 1.0)] {
            let bx = Extent2d::from_bounds(a, 0.0, b, 1.0);
            if net_cut(&net, &bx).is_some() {
                let bound = net_bound_over(&net, &bx, &plane);
                let height = sampled_height(&nurb, &bx);
                panic!("box [{a}, {b}]: a cut was given, bound {bound:?}, A sampled {height:e}");
            }
            assert_eq!(net_bound_over(&net, &bx, &plane), None);
        }
    }

    /// A net whose knot range overflows (`(−1e308)⁴, −1, 0, 1, 2, (1e308)⁴`): finite,
    /// non-decreasing and clamped, but `1e308 − (−1e308)` is infinite, so an insertion's
    /// ratio over the end span is 0 and the cut is not the net. The net is not cut.
    #[test]
    fn a_net_whose_knot_range_overflows_is_not_cut() {
        let (lo, hi) = (-1e308, 1e308);
        let u = [lo, lo, lo, lo, -1.0, 0.0, 1.0, 2.0, hi, hi, hi, hi];
        let z = [0.3, -0.2, 1.0, 0.5, -0.7, 0.2, 0.9, -0.4];
        let (net, nurb) = cubic_net_with_u_knots(&u, &z);
        let plane = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        for (a, b) in [(-0.5, 0.5), (-1.0, 2.0), (0.25, 0.75)] {
            let bx = Extent2d::from_bounds(a, 0.0, b, 1.0);
            if net_cut(&net, &bx).is_some() {
                let bound = net_bound_over(&net, &bx, &plane);
                let height = sampled_height(&nurb, &bx);
                panic!("box [{a}, {b}]: a cut was given, bound {bound:?}, A sampled {height:e}");
            }
            assert_eq!(net_bound_over(&net, &bx, &plane), None);
        }
    }

    /// The net certified is the face's own: a plain B-spline face whose knots are closer
    /// than the knot fixup's 1.2e-8 (`0⁴, 0.2, 0.4, 0.4 + 5e-9, 0.8, 1⁴`) keeps them bit
    /// for bit (`clone` would spread them, moving the surface without its bound).
    #[test]
    fn the_net_of_a_face_keeps_its_knots() {
        let u = [
            0.0,
            0.0,
            0.0,
            0.0,
            0.2,
            0.4,
            0.4 + 5e-9,
            0.8,
            1.0,
            1.0,
            1.0,
            1.0,
        ];
        let z = [0.3, -0.2, 1.0, 0.5, -0.7, 0.2, 0.9, -0.4];
        let (net, _) = cubic_net_with_u_knots(&u, &z);
        let (of, bound) = net_of(&Surface::from(net)).unwrap();
        assert_eq!(bound, 0.0);
        let knots = of.gw_nurb().unwrap().u_knots();
        assert_eq!(knots.get(..12), Some(&u[..]), "{knots:?}");
    }

    /// r7 B11: a start knot of multiplicity `p + 2` (`0⁵, 0.4, 0.6, 0.8, 1⁴`): the first
    /// control point has no support, but the evaluator still returns it at exactly `u = 0`,
    /// and the cut starts at the second one, so the bound missed A's point at the domain
    /// end (review: 4.342e-5 against 6.482e-5). The same at both ends. The net is not cut.
    #[test]
    fn a_net_with_an_end_knot_above_degree_plus_one_is_not_cut() {
        let z = [0.3, -0.2, 1.0, 0.5, -0.7, 0.2, 0.9, -0.4];
        let start = [0.0, 0.0, 0.0, 0.0, 0.0, 0.4, 0.6, 0.8, 1.0, 1.0, 1.0, 1.0];
        let both = [0.0, 0.0, 0.0, 0.0, 0.0, 0.4, 0.6, 1.0, 1.0, 1.0, 1.0, 1.0];
        let plane = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        for u in [start, both] {
            let (net, nurb) = cubic_net_with_u_knots(&u, &z);
            for (a, b) in [(-5e-9, 0.0), (0.0, 0.37), (0.55, 1.0)] {
                let bx = Extent2d::from_bounds(a, 0.25, b, 0.75);
                if net_cut(&net, &bx).is_some() {
                    let bound = net_bound_over(&net, &bx, &plane);
                    let height = sampled_height(&nurb, &bx);
                    panic!("knots {u:?} box [{a}, {b}]: a cut was given, bound {bound:?}, A sampled {height:e}");
                }
                assert_eq!(net_bound_over(&net, &bx, &plane), None);
            }
        }
    }

    /// r8 N6: the knot guard holds in v too. The transposed net (linear in u, cubic in v
    /// with 8 points) with v knots `0⁵, 0.4, 0.6, 0.8, 1⁴`, set without a knot fixup, is
    /// not cut.
    #[test]
    fn a_net_with_an_end_knot_above_degree_plus_one_in_v_is_not_cut() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
        let z = [0.3, -0.2, 1.0, 0.5, -0.7, 0.2, 0.9, -0.4];
        let points: Vec<Point3> = (0..2u32)
            .flat_map(|i| {
                (0..8u32).map(move |j| Point3::new(f64::from(i), f64::from(j), z[j as usize]))
            })
            .collect();
        let base = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 3,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[4, 1, 1, 1, 1, 4],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 0.2, 0.4, 0.6, 0.8, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let mut nurb = base.gw_nurb().unwrap().clone();
        let (_, _, _, s) = nurb.array_sizes();
        assert_eq!(s, 11);
        let v = [0.0, 0.0, 0.0, 0.0, 0.0, 0.4, 0.6, 0.8, 1.0, 1.0, 1.0, 1.0];
        nurb.v_knots_mut()[..=s].copy_from_slice(&v);
        let net = BSplineSurface::from_nurb(nurb, true);
        let plane = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        for (a, b) in [(-5e-9, 0.0), (0.0, 0.37), (0.55, 1.0)] {
            let bx = Extent2d::from_bounds(0.25, a, 0.75, b);
            assert!(
                net_cut(&net, &bx).is_none(),
                "box v [{a}, {b}]: a cut was given"
            );
            assert_eq!(net_bound_over(&net, &bx, &plane), None);
        }
    }

    /// r7 M1: an interior knot of multiplicity `p + 1` (`0⁴, 0.5⁴, 1⁴`) is a valid clamped
    /// net, and its cut is A's, but the Bézier decomposition fails on it. That is no
    /// bound (a refusal, the pair goes down today's path), not an error of the boolean.
    #[test]
    fn a_bound_that_cannot_be_made_is_a_refusal() {
        let u = [0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
        let z = [0.3, -0.2, 1.0, 0.5, -0.7, 0.2, 0.9, -0.4];
        let (net, _) = cubic_net_with_u_knots(&u, &z);
        let plane = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        let bx = Extent2d::from_bounds(0.3, 0.0, 0.9, 1.0);
        assert!(net_cut(&net, &bx).is_some());
        assert_eq!(net_bound_over(&net, &bx, &plane), None);
    }

    /// The fixture of `tests/wr_614_coincident_strip_crossing.rs`
    /// (`curved_strip_join_union_is_one_valid_solid`): the body and the kept part, read
    /// with every fix on.
    fn curved_strip_join(k: &mut Kernel) -> (Brep, Brep) {
        use crate::geom::attribute::AttributeStore;
        use crate::topology::api_files::read_brep_from_file;
        use crate::topology::brep::p10::TopologyEnv;
        use crate::topology::topology::NotifyRecords;
        let mut load = |bytes: &[u8]| {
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
            let mut b =
                read_brep_from_file(k, Some(bytes.to_vec()), false, false, &mut env).unwrap();
            b.refresh_cached_topology();
            b
        };
        let body = load(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/curved_strip_join_body.smb"
        )));
        let kept = load(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/curved_strip_join_kept.smb"
        )));
        (body, kept)
    }

    /// The drop decided on the fixture's real intersection list (the kernel's test seam
    /// runs [`drop_strip_crossings`] on a copy of it where the union's topology intersector
    /// calls it): the dropped curve C goes at the intersector's tolerance 5e-6 (one
    /// interval), and at 1e-7, above every certified quantity (C's interval starts where
    /// C leaves E, on E: MEASURED the strip's enclosure 9.8e-11, C's gap 2.7e-11 and N's
    /// piece's gap 1.38e-8, each plus the net's bound `ε` 1.21e-8, all below 2.6e-8), and
    /// stays (none) when any one check refuses:
    /// - at 1e-8 (below the net's bound `ε`, MEASURED 1.21e-8): the strip's enclosure and
    ///   other checks refuse (likewise);
    /// - at 5e-6 with 1 added to the strip's enclosure ([`strip_within`]), to C's gap or
    ///   to N's piece's gap ([`gap_within`]), or with a synthetic interval end on N at the
    ///   middle of its piece ([`Strip::other_event_on`]).
    ///
    /// The union itself goes on with the real drop at the real tolerance.
    ///
    /// Since `det` calls the libm crate (#13866) the join's surface/surface intersection no
    /// longer makes C: the face pairs that are not coincident hold 31 curve intervals where
    /// they held 32 (MEASURED; `det::sin` and `det::cos` alone account for it), so no run
    /// finds a curve to drop and every run drops none. The union is the same body either way
    /// (MEASURED 14 faces, 36 edges and 24 vertices with C dropped and without C), which is
    /// what the drop is for: C is no event (module docs). The refusals each run checked are
    /// held by the unit tests above on their own fixtures.
    #[test]
    fn the_strip_drop_keeps_the_curve_when_a_check_refuses() {
        use crate::boolean::api_brep::boolean_union;
        use crate::kernel::{StripProbeRun, UpstreamFixes};
        let mut k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        };
        let (body, kept) = curved_strip_join(&mut k);
        let run = |tol: f64, extra: [f64; 3], event_on_n: bool| StripProbeRun {
            tol,
            extra,
            event_on_n,
        };
        let runs = vec![
            run(5e-6, [0.0; 3], false),
            run(1e-7, [0.0; 3], false),
            run(1e-8, [0.0; 3], false),
            run(5e-6, [1.0, 0.0, 0.0], false),
            run(5e-6, [0.0, 1.0, 0.0], false),
            run(5e-6, [0.0, 0.0, 1.0], false),
            run(5e-6, [0.0; 3], true),
        ];
        k.strip_probe.lock().unwrap().runs = runs;
        let joined = boolean_union(&mut k, body, kept).unwrap();
        let dropped = core::mem::take(&mut k.strip_probe.lock().unwrap().dropped);
        assert_eq!(dropped, [0; 7]);
        assert_eq!(
            (
                joined.face_list().len(),
                joined.edge_list().len(),
                joined.vertex_list().len()
            ),
            (14, 36, 24)
        );
    }

    /// A body read from its `.smb` bytes with every fix on, as [`curved_strip_join`]'s.
    fn read_fixture(k: &mut Kernel, bytes: &[u8]) -> Brep {
        use crate::geom::attribute::AttributeStore;
        use crate::topology::api_files::read_brep_from_file;
        use crate::topology::brep::p10::TopologyEnv;
        use crate::topology::topology::NotifyRecords;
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

    /// tangency-labs/solidcraft#15417: the drop on the joins of the added material of a G2
    /// round to the body at the boss's foot (the fixtures of
    /// `tests/wr_614_coincident_strip_crossing.rs`, `g2_band_join_union_is_one_valid_solid`),
    /// decided on each join's real intersection list (the kernel's test seam). The round A
    /// leaves the boss's cylinder B at third order along its contact edge, and the
    /// surface/surface curve of A and B runs inside the band where A lies within the
    /// tolerance of B.
    /// - G2 6: the curve runs from A's corner X at one end of the round (z = −24), which an
    ///   earlier boolean of the same build left 4.9e-3 off the contact line, on a 0.116 long
    ///   edge between X and the contact line, to A's edge N at the other end (z = 0),
    ///   1.3e-3 from the contact edge's end V there. E is two edges (that short edge and the contact edge), each with the
    ///   cylinder's coincident piece across it: the strip beside both is certified and the
    ///   curve (one interval) dropped. With 1 added to the strip's enclosure, none.
    /// - G2 7.5: E is one edge, whose trim on A is kept 2D: its hulls are those of a 3D copy,
    ///   and the curve's two intervals in A are dropped. With 1 added, none.
    /// - G2 6 with the boss at its constructed radius (tangency-labs/solidcraft#35485): the
    ///   curve leaves A's edge N0 at the round's top, comes back to it within the tolerance
    ///   after 3.3e-3 and runs to N at the foot. Neither of its two intervals in A bounds a
    ///   strip alone (the first has no candidate, the second's piece of N0 holds the first's
    ///   ends); as one run, joined on N0 inside the piece the event check reads, they are
    ///   certified beside the contact edge and both dropped. With 1 added, none.
    #[test]
    fn a_strip_beside_a_chain_of_edges_or_a_2d_trim_is_dropped() {
        use crate::boolean::api_brep::boolean_union;
        use crate::kernel::{StripProbeRun, UpstreamFixes};
        let joins: [(&[u8], &[u8], usize); 3] = [
            (
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/data/g2_band_join_body_6.smb"
                )),
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/data/g2_band_join_kept_6.smb"
                )),
                1,
            ),
            (
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/data/g2_band_join_body_7_5.smb"
                )),
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/data/g2_band_join_kept_7_5.smb"
                )),
                2,
            ),
            (
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/data/g2_band_join_body_6_built_radius.smb"
                )),
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/data/g2_band_join_kept_6_built_radius.smb"
                )),
                2,
            ),
        ];
        for (body, kept, want) in joins {
            let mut k = Kernel {
                fixes: UpstreamFixes::all(),
                ..Kernel::default()
            };
            let body = read_fixture(&mut k, body);
            let kept = read_fixture(&mut k, kept);
            let run = |extra: [f64; 3]| StripProbeRun {
                tol: 5e-6,
                extra,
                event_on_n: false,
            };
            k.strip_probe.lock().unwrap().runs = vec![run([0.0; 3]), run([1.0, 0.0, 0.0])];
            boolean_union(&mut k, body, kept).unwrap();
            let dropped = core::mem::take(&mut k.strip_probe.lock().unwrap().dropped);
            assert_eq!(dropped, [want, 0]);
        }
    }

    /// tangency-labs/solidcraft#35134: planar strip boundary bound [`planar_piece_within`]:
    /// a grazing planar face (`sin θ = 1e-3`) whose edge sits `2e-8` off its own plane
    /// lies well within `tol = 1e-5` of the other plane; a genuine crossing past `tol`, a
    /// steep angle where `sin θ · zone` pushes past `tol`, and any non-finite input are
    /// refused.
    #[test]
    fn planar_strip_piece_bound_accepts_grazing_and_refuses_genuine_or_steep_cuts() {
        use crate::curve::line::Line;
        use crate::math::Vec3;

        let pb = PlanePos {
            origin: Point3::ZERO,
            unit_normal: Vec3::X,
        };
        // Grazing plane tilted 1e-3 rad from pb (x = 0)
        let theta = 1.0e-3_f64;
        let pa_grazing = PlanePos {
            origin: Point3::ZERO,
            unit_normal: Vec3::new(det::cos(theta), 0.0, -det::sin(theta)),
        };
        let sine_grazing = pa_grazing.unit_normal.cross(pb.unit_normal).length();
        // Edge lying on pb (x = 0) from z = 0 to z = 2e-5 (h_a = 2e-8 at z = 2e-5)
        let edge_grazing = Curve::from(Line::from_points(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 2.0e-5),
            3,
        ));
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        assert!(planar_piece_within(
            pa_grazing,
            pb,
            sine_grazing,
            &edge_grazing,
            ivl,
            1.0e-5,
            0.0,
            1.0e-5
        ));
        // Genuine crossing: edge moves 2e-5 off pb -> refused
        let edge_cut = Curve::from(Line::from_points(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0e-5, 0.0, 2.0e-5),
            3,
        ));
        assert!(!planar_piece_within(
            pa_grazing,
            pb,
            sine_grazing,
            &edge_cut,
            ivl,
            1.0e-5,
            0.0,
            1.0e-5
        ));
        // Steep angle (45 deg): sin(theta)*zone (~7.07e-6) + 5e-6 offset > 1e-5 -> refused
        let pa_steep = PlanePos {
            origin: Point3::ZERO,
            unit_normal: Vec3::new(
                det::cos(core::f64::consts::FRAC_PI_4),
                0.0,
                -det::sin(core::f64::consts::FRAC_PI_4),
            ),
        };
        let sine_steep = pa_steep.unit_normal.cross(pb.unit_normal).length();
        let edge_steep = Curve::from(Line::from_points(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(5.0e-6, 0.0, 5.0e-6),
            3,
        ));
        assert!(!planar_piece_within(
            pa_steep,
            pb,
            sine_steep,
            &edge_steep,
            ivl,
            1.0e-5,
            0.0,
            1.0e-5
        ));
        // Non-finite perturbation / zone / reach -> refused
        assert!(!planar_piece_within(
            pa_grazing,
            pb,
            sine_grazing,
            &edge_grazing,
            ivl,
            f64::NAN,
            0.0,
            1.0e-5
        ));
        assert!(!planar_piece_within(
            pa_grazing,
            pb,
            sine_grazing,
            &edge_grazing,
            ivl,
            1.0e-5,
            f64::NAN,
            1.0e-5
        ));
        assert!(!planar_piece_within(
            pa_grazing,
            pb,
            sine_grazing,
            &edge_grazing,
            ivl,
            1.0e-5,
            0.0,
            f64::NAN
        ));
    }

    /// A plane that leaves the round wall of a cylinder of radius r (or of a cone, by its
    /// radius there) from the point (−r, 0) at a slope s into it is `s·y − y²/2r` deep in it
    /// at y (to second order), at most `r s²/2`, and comes out at `2 r s`. Its lines from
    /// there lie within the tolerance 1e-5 while that depth, and past the way out the
    /// distance outside, does: at the slope 3e-6 up to y = 0.0155 (outside `y²/2r − s·y`
    /// = 9.3e-6) and not up to 0.017 (1.1e-5); at the slope 1e-2 (6.4e-4 deep at y = 0.128)
    /// not up to there, though the line's other end, at the way out, is on the wall. A line a
    /// tolerance inside the body all along is refused too. An edge followed to a zone
    /// tolerance may lie that far to the side on the plane, which is harmless at 1e-5 and
    /// reaches 1.6e-5 outside at 0.02.
    #[test]
    fn a_strip_on_a_plane_beside_a_round_wall_is_held_by_its_depth_and_its_distance() {
        use crate::primitive::{api_curves, api_primitives as ap};
        let k = Kernel::default();
        let tol = 1.0e-5;
        let r = 12.8125;
        let round = [
            ap::create_cylinder_surface(&k, Point3::ZERO, r, 20.0).unwrap(),
            ap::create_cone_surface(&k, Point3::ZERO, r, 0.5 * r, 20.0).unwrap(),
        ];
        for (i, surface) in round.into_iter().enumerate() {
            let surface = Surface::from(surface);
            let at = Point3::new(-r, 0.0, 0.0);
            let held = |s: f64, y: f64, inside: f64, zone: f64| {
                let n = Vec3::new(1.0, -s, 0.0);
                let pa = PlanePos {
                    origin: at + Vec3::new(inside, 0.0, 0.0),
                    unit_normal: n / n.length(),
                };
                let to = pa.origin + Vec3::new(s * y, y, 0.0);
                let line = Curve::from(api_curves::create_line_segment(pa.origin, to).unwrap());
                let wall = Wall::of(pa, &surface, at).unwrap();
                assert!(wall.is_round());
                wall.holds(pa, &line, line.natural_interval(), zone, 0.0, tol)
            };
            assert!(held(3.0e-6, 4.0e-5, 0.0, 0.0), "{i}: the touch");
            assert!(held(3.0e-6, 0.0155, 0.0, 0.0), "{i}: past it");
            assert!(!held(3.0e-6, 0.017, 0.0, 0.0), "{i}: out of reach");
            assert!(!held(1.0e-2, 2.0e-2 * r, 0.0, 0.0), "{i}: a deep chord");
            assert!(!held(3.0e-6, 4.0e-5, 1.1e-5, 0.0), "{i}: inside");
            assert!(
                held(3.0e-6, 4.0e-5, 0.0, 1.0e-5),
                "{i}: an edge's tolerance"
            );
            assert!(!held(3.0e-6, 4.0e-5, 0.0, 0.02), "{i}: a wide edge");
        }
    }
}
