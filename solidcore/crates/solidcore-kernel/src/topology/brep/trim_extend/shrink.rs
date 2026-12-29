//! An edge of a face moved by a distance across its surface where no surface has to be continued
//! for it: into the face ([`shrink_trim`]: the face pulled back from an edge of its outline, a
//! hole grown), the inverse of [`super::extend_trim`] and [`super::curved`]'s growth; and out of it
//! into the hole the edge bounds ([`extend_hole_trim`]: the hole shrunk).
//!
//! Not upstream. One construction, the same measure as the growth:
//! - The picked edge moves `distance` across the surface: on a plane to its in-plane offset
//!   ([`super::offset`]: a line's and an arc's exact, a spline's within a tenth of the tolerance;
//!   a straight edge exactly along its in-plane normal), on a curved surface to its geodesic
//!   offset ([`super::curved`]'s `offset_measured`), each point the end of the geodesic of length
//!   `distance` leaving the edge square to it, toward the face or away from it.
//! - Picked edges that follow one another in a loop (a run) move together: two next to each
//!   other end where their moved edges meet, end to end at a smooth corner, else where they cross,
//!   else where they do carried on past their ends. A whole loop picked has no neighbour at all.
//! - At either end of a run the corner says how its neighbour meets the moved edge, not the loop
//!   it is on. A neighbour that leaves the corner the way the corner moves (a convex corner pulled
//!   back, a hole's corner moved into the hole) is cut, at the meeting nearest the vertex it
//!   shares with the picked edge (along the neighbour): the moved edge's end itself where it lies
//!   on the neighbour (a rectangle's side, a cylinder's arc); else where the moved edge crosses
//!   the neighbour; else where the moved edge carried on past its end along the surface's
//!   geodesic leaving it along its own direction there crosses it (the moved edge then carried on
//!   to the corner by a new edge, a line on a plane, lengthening a straight moved edge). One that
//!   leaves it the other way (a re-entrant corner pulled back, a hole's corner moved into the
//!   face) is carried on past the corner along its own tangent (a line on a plane, else the
//!   geodesic) to the moved edge: a straight one lengthened, any other kept with an edge added.
//!   One the picked edge runs on into smoothly is cut where it bends the way the edge moves;
//!   bending away or not at all it never meets the moved edge: refused, saying to pick it too.
//!   So is a run that ends within a curve kept in several edges (an ellipse's quarters, a spline's
//!   spans: [`parts_a_curve`]): the rest of the curve would be left behind.
//!   Where the moved edge passes a neighbour shorter than the distance, the next corner of the
//!   loop is judged the same way ([`run_end`]): the edge that leaves it is carried on only where
//!   the region the run moves through goes on past the corner (a re-entrant one), and one the
//!   moved edge lies along, back toward the run, is passed as well: the far side is reached
//!   there, nothing of the region left between the two.
//! - A run that closes on itself on a face with a seam (the rim of a whole cylinder, of a cone, of
//!   any surface that closes on itself, in one edge or several) moves whole: its loop comes to it
//!   along the seam and leaves it along the same seam, so both uses of the seam are cut where the
//!   moved run crosses it, and the run starts and ends there ([`round_a_seam`]). Its geodesics need
//!   not run along the seam (a rim cut at a slant), so that crossing is not always the end of a
//!   moved edge: the run is then started at it instead.
//! - Every other edge and every other loop is kept; the surface is the face's own, unchanged (it
//!   goes on under a hole). The face is built again from its loops' 3D curves on it, facing the
//!   way it did, and checked valid.
//!
//! Too far, refused by its kind with the longest distance that builds ([`shrink_trim`]): the
//! moved edge passes a neighbour's far end (it reaches the far side, the face's or the hole's) or
//! two moved edges pass one another,
//! the edges next to it meet each other first (a triangle's apex), an edge carried on to it leaves
//! the face (or the hole) on the way, or it crosses another edge of
//! its loop, another hole or the face's outline, or passes one whole (a hole left outside the
//! face, a hole grown round another or round the face) are [`ExtendRefusal::PastFarSide`]; a plane
//! edge's offset that turns over or closes to nothing (an arc pulled back to or past its radius,
//! a round hole closed) is [`ExtendRefusal::Folds`]; one that crosses itself across a narrow part
//! of the face or of the hole (a neck no wider than twice the distance, both its sides one edge)
//! is [`ExtendRefusal::CrossesItself`]; one that crosses the seam of a face that closes on itself
//! (a hole grown up to it) is [`ExtendRefusal::ReachesSeam`]; a curved edge's geodesic offset that
//! folds over itself or leaves the surface keeps its own kind. A face rebuilt that is still not
//! valid is not a distance too far: it is passed on. The longest is the distance found by bisection
//! on the same construction that builds, to the body's tolerance or to a millionth of itself where
//! that is coarser (the application names it to the micrometre).
//!
//! Several runs of the face are moved one after another, in the order of their first picks, each
//! tracked through the previous step's edge map: a later run's neighbour may be an earlier one's
//! moved edge.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::BTreeMap;

use crate::curve::curve::Curve;
use crate::curve::geodesic_offset::{geodesic_end, Side};
use crate::curve::line::Line;
use crate::error::curve::CurveFailure;
use crate::error::{native_failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::USE_DEFAULT;
use crate::intersect::api_intersectors::curve_crossings;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::primitive::api_curves::create_line_segment;
use crate::query::face::p1::point_within_face_outline;
use crate::surface::extend::ExtendRefusal;
use crate::surface::surface::Surface;
use crate::topology::brep::p3::new_brep;
use crate::topology::brep::validation::{check_brep_with_keys, CheckLevel};
use crate::topology::face::p1 as face_p1;
use crate::topology::face::p2 as fp2;
use crate::topology::loopuse::notify_ref;
use crate::topology::{Brep, EdgeId, FaceId};

use super::curved::{
    breaks_of, end_to_end, geodesic_carried, grown, normal_at, offset_measured, overran,
    winds_left, Proof, GROWTH,
};
use super::{
    build_into, is_straight, loops_of, offset, segment, Built, Grown, NewCurve, TrimExtension, Use,
};
use crate::surface::extend::Continuity;
use crate::surface::side::BoxSide;

mod crossings;
mod heights;
mod one_curve;

use crossings::{crosses, crosses_nothing, folds_from, no_corner, starts_at, MovedLoop};
use heights::{comes_back, rises_past, swings_away};
use one_curve::parts_a_curve;

const OP: &str = "topology::brep::trim_extend::shrink_trim";

/// The most bisection steps [`shrink_trim`] takes to find the longest distance that builds: the
/// bracket halves each step, and 2^64 is past any ratio of finite lengths a tolerance resolves.
const MAX_HALVINGS: usize = 64;

/// The fraction of the least distance known not to build to which [`shrink_trim`]'s search for the
/// longest pull-back that builds closes, where that is coarser than the body's tolerance: a
/// millionth (the application names it to the micrometre), so a refusal costs about 20
/// constructions, not one per halving down to the tolerance. (Two where the refusal knows its
/// limit from the geometry and nothing else ends the pull-back before it.)
const SEARCH_STEP: f64 = 1.0e-6;

fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// Why a pull-back is too far, and the distance from which on it is known to be, where the step
/// that refused it has one from the geometry (a fold in a plane: the radius of the edge's tightest
/// bend).
type TooFar = (ExtendRefusal, Option<f64>);

/// A pull-back too far for the face, `refusal` saying why, by a step that knows no distance from
/// which on it is; [`shrink_trim`] names the longest that builds.
fn too_far(refusal: ExtendRefusal) -> SolidError {
    SolidError::ExtendRefused {
        operation: OP,
        refusal,
        distance: None,
    }
}

/// Face `f` of `b` pulled back `distance` from each of its edges `edges`, on its outline or on
/// its holes (a hole's edge moves away from the hole: the hole grows), across its surface (module
/// docs), as a new one-face body: each old edge with the edge it is now (a picked edge's the moved
/// edge, a neighbour's the cut or lengthened one) and the edges added where a moved edge or a
/// neighbour is carried on to the other. `b` is unchanged.
///
/// # Errors
///
/// - `InvalidInput`: a distance not finite and positive, no edges, an edge given twice, an edge
///   not on the face;
/// - `ExtendRefused` for a distance too far for the face, with the longest distance that builds
///   where one does (past the body's tolerance): [`ExtendRefusal::PastFarSide`] where a moved
///   edge passes a neighbour's far end, the neighbours meet it the wrong way round, or it
///   crosses the face's other edges or another loop, or passes one whole; [`ExtendRefusal::Folds`]
///   where a plane edge's offset turns over or closes to nothing;
///   [`ExtendRefusal::CrossesItself`] where the moved edge does, across a narrow part of the
///   face; [`ExtendRefusal::ReachesSeam`] where a hole's moved edge crosses the seam of the face;
///   [`ExtendRefusal::Folds`] or [`ExtendRefusal::LeavesSurface`] where a curved edge's geodesic
///   offset folds over itself or leaves the surface;
/// - `Unsupported`: a vertex loop, an edge the outer loop runs along twice (a seam), a face whose
///   outer loop does not run round it counter-clockwise about its normal, an edge curve that
///   cannot be offset, a picked edge with a corner within it (or where it closes, a loop's only
///   edge), some but not all pieces of a curve kept in several edges ([`parts_a_curve`]), a
///   neighbour the edge runs on into smoothly that never meets the moved edge, a neighbour whose
///   first meeting with the moved edge was not found ([`runs_past`]; the search for the longest
///   distance takes such a distance for one that does not build, so it can name a shorter one than
///   the longest, or none), a closed edge that turns at the seam of its surface, an edge that ends
///   on the seam with the face going on beside it, a face rebuilt that is not valid for any other
///   reason;
/// - `NotConverged`: an offset or a geodesic not within a tenth of the body's tolerance, or a moved
///   edge not proved clear of itself;
/// - those of the curve, intersection and face constructors.
pub fn shrink_trim(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    edges: &[EdgeId],
    distance: f64,
) -> Result<TrimExtension> {
    moved_trim(k, b, f, edges, distance, Way::IntoFace)
}

/// Face `f` of `b` with the edges `edges` of its holes (its inner loops) moved `distance` out of
/// the face, into the hole they bound, across its surface (module docs): the hole smaller, the
/// face larger. The same construction as [`shrink_trim`], turned the other way, and the same
/// result; `b` is unchanged. The surface goes on under a hole, so nothing is continued.
///
/// # Errors
///
/// Those of [`shrink_trim`], the far side being the hole's: [`ExtendRefusal::PastFarSide`] where
/// a moved edge reaches the hole's other edges, [`ExtendRefusal::Folds`] where its offset turns
/// over or closes to nothing (a round hole closed), [`ExtendRefusal::CrossesItself`] where it does,
/// across a narrow part of the hole; and `InvalidInput` for an edge of the face's outer loop
/// ([`super::extend_trim`] and [`super::curved`] grow the face past it).
pub fn extend_hole_trim(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    edges: &[EdgeId],
    distance: f64,
) -> Result<TrimExtension> {
    let loops = loops_of(k, b, f)?;
    let outer = fp2::outer_loops(b, f)?.len();
    if loops
        .iter()
        .take(outer)
        .flatten()
        .any(|u| edges.contains(&u.edge))
    {
        return Err(SolidError::invalid_input(
            OP,
            "an edge of the face's outer loop, not of a hole",
        ));
    }
    moved_trim(k, b, f, edges, distance, Way::OutOfFace)
}

/// Which way an edge of a face moves across its surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// Into the face: the face pulled back, a hole grown.
    IntoFace,
    /// Out of the face, into the hole the edge bounds: the hole shrunk.
    OutOfFace,
}

/// [`shrink_trim`] and [`extend_hole_trim`]: the edges moved `way`.
fn moved_trim(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    edges: &[EdgeId],
    distance: f64,
    way: Way,
) -> Result<TrimExtension> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    if edges.is_empty() {
        return Err(SolidError::invalid_input(OP, "no edges to pull back"));
    }
    for (i, e) in edges.iter().enumerate() {
        if edges.iter().take(i).any(|x| x == e) {
            return Err(SolidError::invalid_input(OP, "an edge given twice"));
        }
    }
    // (told before any is moved: an edge a step before cut away is one too far, not a wrong one)
    let runs = runs_of(&loops_of(k, b, f)?, edges)?;
    let (refusal, bound) = match all_runs(k, b, f, &runs, distance, way, Proof::Now)? {
        Ok(made) => return Ok(made),
        Err(too_far) => too_far,
    };
    let longest = longest_that_builds(k, b.tolerance(), distance, bound, |k, at, proof| {
        fails_from(k, b, f, &runs, at, way, proof)
    })?;
    Err(SolidError::ExtendRefused {
        operation: OP,
        refusal,
        distance: longest,
    })
}

/// Whether the runs moved `way` by `at` build (`None`), and where not, the distance from which on
/// none does: `at` itself, or a shorter one its refusal knows from the geometry. A distance whose
/// construction fails does not build (a face left narrower than the kernel's shortest edge fails
/// its validity check); a stop (a cancellation, fuel run out) or a port defect is passed on
/// ([`native_failure`]).
fn fails_from(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    runs: &[Vec<EdgeId>],
    at: f64,
    way: Way,
    proof: Proof,
) -> Result<Option<f64>> {
    let made = native_failure(all_runs(k, b, f, runs, at, way, proof))?;
    Ok(match made {
        Some(Ok(_)) => None,
        Some(Err((_, Some(from)))) => Some(from.min(at)),
        _ => Some(at),
    })
}

/// The longest distance under `distance`, refused, that builds, `None` where none past `tol` does:
/// bisected on the construction itself (`tried`: what [`fails_from`] says of a distance), the
/// bracket's low end always one that built. `bound`: the distance from which on the refusal knows
/// that none does.
///
/// Not from the geometry of the refusal alone: the longest distance is where the first of several
/// events comes (a far corner reached, another edge or loop, a fold, two moved edges meeting), and
/// the one that refuses `distance` need not be the first. Only a fold in a plane has a proved
/// distance ([`folds_from`]); on a curved surface a fold and a side reached are read at the
/// geodesics shot, which bound nothing between them.
///
/// What it costs: each try halves the bracket at least, down to `tol` or a millionth of the
/// distance found (after a `bound`, but for the three just short of it): `log2(distance / tol)`
/// tries at most, never more than [`MAX_HALVINGS`], then one with its proof. Only where that proof
/// fails is there a second search, below what the first found.
fn longest_that_builds(
    k: &mut Kernel,
    tol: f64,
    distance: f64,
    bound: Option<f64>,
    mut tried: impl FnMut(&mut Kernel, f64, Proof) -> Result<Option<f64>>,
) -> Result<Option<f64>> {
    // to the body's tolerance, or a millionth of the least distance known not to build where that is
    // coarser (never of the distance asked: one far past the face would hide a small one that
    // builds): about 20 constructions from where the first builds
    let (mut lo, mut hi) = (0.0_f64, bound.unwrap_or(distance).min(distance));
    // where the search is done: at the body's tolerance, or at a part of the distance
    let near = |hi: f64| tol.max(SEARCH_STEP * hi);
    // a limit known from the geometry is likely the one that counts, unless the face ends first:
    // tried first are distances just short of it, each farther short than the one before
    let mut short: Vec<f64> = if bound.is_some() {
        vec![32.0, 4.0, 0.5]
    } else {
        Vec::new()
    };
    // proving the moved edge on a curved surface is most of a construction: the search leaves it
    // out and the distance found is built with it; where that fails, searched again below it, each
    // proved
    for proof in [Proof::Later, Proof::Now] {
        let mut steps = 0;
        while hi - lo > near(hi) && steps < MAX_HALVINGS {
            steps += 1;
            let at = short
                .pop()
                .map(|s| hi - s * near(hi))
                .filter(|at| *at > lo)
                .unwrap_or(0.5 * (lo + hi));
            match tried(k, at, proof)? {
                None => lo = at,
                Some(from) => hi = from,
            }
        }
        if proof == Proof::Now || lo <= tol || tried(k, lo, Proof::Now)?.is_none() {
            break;
        }
        (lo, hi) = (0.0, lo);
    }
    Ok((lo > tol).then_some(lo))
}

/// The picked `edges` as runs, in the order of each run's first pick: each the picked edges that
/// follow one another in one of `loops`, in the loop's order (all of a loop's, a closed run).
fn runs_of(loops: &[Vec<Use>], edges: &[EdgeId]) -> Result<Vec<Vec<EdgeId>>> {
    let mut runs: Vec<Vec<EdgeId>> = Vec::new();
    for e in edges {
        if runs.iter().flatten().any(|x| x == e) {
            continue;
        }
        let Some(l) = loops.iter().find(|l| l.iter().any(|u| u.edge == *e)) else {
            return Err(SolidError::invalid_input(OP, "an edge not on the face"));
        };
        if l.iter().filter(|u| u.edge == *e).count() > 1 {
            return Err(unsupported(
                "an edge the outer loop runs along twice (a seam): the face lies on both its sides",
            ));
        }
        // round the loop once from the edge after a gap in the picks before `e`
        let picked = |u: &&Use| edges.contains(&u.edge);
        let n = l.len();
        let at = l.iter().position(|u| u.edge == *e).unwrap_or(0);
        let back = (1..n)
            .take_while(|i| {
                l.iter()
                    .cycle()
                    .nth(at + n - i)
                    .as_ref()
                    .is_some_and(picked)
            })
            .count();
        runs.push(
            l.iter()
                .cycle()
                .skip(at + n - back)
                .take(n)
                .take_while(picked)
                .map(|u| u.edge)
                .collect(),
        );
    }
    Ok(runs)
}

/// The runs moved `way` by `distance`, one after another, a distance too far told by its kind
/// (`Ok(Err(_))`), with the one it is too far from on where the first run's own step knows it: the
/// runs after it are cut by how far it moved, so what one of theirs knows holds at this distance
/// alone.
fn all_runs(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    runs: &[Vec<EdgeId>],
    distance: f64,
    way: Way,
    proof: Proof,
) -> Result<std::result::Result<TrimExtension, TooFar>> {
    // each original edge and the edge it is now, the edges added so far, and those of them that
    // carry a moved edge on, each after the original one
    let mut now: BTreeMap<EdgeId, EdgeId> = BTreeMap::new();
    let mut added: Vec<EdgeId> = Vec::new();
    let mut run_on: Vec<(EdgeId, EdgeId)> = Vec::new();
    let mut made: Option<TrimExtension> = None;
    for run in runs {
        let step = match &made {
            None => once(k, b, f, run, distance, way, proof),
            Some(m) => {
                let cur: Option<Vec<EdgeId>> = run.iter().map(|e| now.get(e).copied()).collect();
                let Some(cur) = cur else {
                    // an edge an earlier step cut away entirely is refused there, as too far
                    return Ok(Err((ExtendRefusal::PastFarSide, None)));
                };
                once(k, &m.brep, m.face, &cur, distance, way, proof)
            }
        };
        let step = match step {
            Ok(step) => step,
            Err(SolidError::ExtendRefused {
                refusal, distance, ..
            }) => return Ok(Err((refusal, distance.filter(|_| made.is_none())))),
            Err(e) => return Err(e),
        };
        // (the step names the picked edges as they were by then)
        let carried: Vec<(EdgeId, EdgeId)> = step
            .run_on
            .iter()
            .filter_map(|(cur, c)| {
                let e = run.iter().find(|e| now.get(*e).unwrap_or(*e) == cur)?;
                Some((*e, *c))
            })
            .collect();
        let map: BTreeMap<EdgeId, EdgeId> = step.edges.iter().copied().collect();
        if made.is_none() {
            now = map;
        } else {
            now = now
                .into_iter()
                .filter_map(|(o, c)| map.get(&c).map(|n| (o, *n)))
                .collect();
            added = added.iter().filter_map(|c| map.get(c).copied()).collect();
            run_on = run_on
                .iter()
                .filter_map(|(o, c)| map.get(c).map(|n| (*o, *n)))
                .collect();
        }
        added.extend(step.added.iter().copied());
        run_on.extend(carried);
        made = Some(step);
    }
    let Some(last) = made else {
        return Err(SolidError::invalid_input(OP, "no edges to pull back"));
    };
    Ok(Ok(TrimExtension {
        brep: last.brep,
        face: last.face,
        edges: now.into_iter().collect(),
        added,
        run_on,
    }))
}

/// Where a neighbour of the picked edge is cut: the point, the neighbour's parameter there, the
/// moved edge's parameter there (`None` where it is met by the moved edge carried on past its
/// end), and the piece that carries the moved edge on from its end to it, if any.
struct Cut {
    point: Point3,
    on_neighbour: f64,
    on_moved: Option<f64>,
    added: Option<Curve>,
}

/// Where two curves meet: the point, and its parameters on the one and on the other.
type Meeting = (Point3, f64, f64);

/// The meetings of `a` and `b` within `tol` (the body's tolerance: curves farther apart than it
/// do not meet in the body, whatever the intersector's own default): each point with its
/// parameters on `a` and on `b`; none where they do not meet.
fn meetings(k: &Kernel, a: &Curve, b: &Curve, tol: f64) -> Result<Vec<Meeting>> {
    let found = curve_crossings(
        k,
        a,
        &a.natural_interval(),
        b,
        &b.natural_interval(),
        None,
        tol,
    )?;
    found
        .into_iter()
        .map(|(t1, t2)| Ok((a.evaluate_point(k, t1)?, t1, t2)))
        .collect()
}

/// Of the meetings `found`, the one at `at` (within `tol`) reached first along the curves: a piece
/// carried on round a face that closes on itself comes to the same point again a turn later.
fn soonest(found: &[Meeting], at: Meeting, tol: f64) -> Meeting {
    found
        .iter()
        .copied()
        .filter(|m| (m.0 - at.0).length() <= tol)
        .min_by(|a, b| (a.1 + a.2).total_cmp(&(b.1 + b.2)))
        .unwrap_or(at)
}

/// The neighbour `nb`'s parameter at the vertex it shares with the picked edge: its loop end for
/// the edge before (`before`), its loop start for the edge after.
fn shared_end(nb: &Use, before: bool) -> f64 {
    if nb.same == before {
        nb.interval.max()
    } else {
        nb.interval.min()
    }
}

/// Where the neighbour `nb` (the edge `before` the picked one in the loop, or the one after) is
/// cut by the moved edge `moved` (module docs): at the moved edge's end `end` (its parameter
/// `end_t`) where that lies on the neighbour; else at the moved edge's crossing nearest the
/// shared vertex along the neighbour; else where `carry` (the moved edge carried on past that
/// end, made only then) crosses it, nearest the shared vertex: by the first length of `reaches`,
/// and by the next while none meets it and the surface goes on; `carried` keeps the piece, with the
/// length asked, from one neighbour to the next. `None` where none meets it past the tolerance from
/// its far end: the moved edge passes it. A meeting at `passed`, a corner on the moved edge the
/// neighbour leaves on the side already passed, is none.
fn cut(
    k: &Kernel,
    nb: &Use,
    before: bool,
    moved: &Curve,
    (end, end_t): (Point3, f64),
    carried: &mut Option<(Curve, f64)>,
    carry: impl Fn(f64) -> Result<Curve>,
    reaches: &[f64],
    passed: Option<Point3>,
    tol: f64,
) -> Result<Option<Cut>> {
    let shared = shared_end(nb, before);
    let far = if shared == nb.interval.max() {
        nb.interval.min()
    } else {
        nb.interval.max()
    };
    let far_point = nb.curve.evaluate_point(k, far)?;
    // a cut within the tolerance of the neighbour's far end leaves nothing of it
    let is_passed = |p: Point3| passed.is_some_and(|w| (p - w).length() <= tol);
    let keeps = |p: Point3, t: f64| {
        (p - far_point).length() > tol && (t - far) * (shared - far) > 0.0 && !is_passed(p)
    };
    let dropped = nb.curve.drop_point(
        k,
        &nb.interval,
        end,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    if dropped.success && dropped.distance <= tol && !is_passed(end) {
        return Ok(keeps(end, dropped.parameter).then_some(Cut {
            point: end,
            on_neighbour: dropped.parameter,
            on_moved: Some(end_t),
            added: None,
        }));
    }
    // the meeting nearest the shared vertex along the neighbour
    let nearest = |found: &[Meeting]| {
        found
            .iter()
            .copied()
            .filter(|(p, t, _)| keeps(*p, *t))
            .min_by(|a, b| (a.1 - shared).abs().total_cmp(&(b.1 - shared).abs()))
    };
    if let Some((p, t, on)) = nearest(&meetings(k, &nb.curve, moved, tol)?) {
        return Ok(Some(Cut {
            point: p,
            on_neighbour: t,
            on_moved: Some(on),
            added: None,
        }));
    }
    for &reach in reaches {
        if let Some((on, had)) = carried.as_ref() {
            if stopped(on, *had, tol) || nearest(&meetings(k, &nb.curve, on, tol)?).is_some() {
                break;
            }
            if *had >= reach {
                continue;
            }
        }
        *carried = Some((carry(reach)?, reach));
    }
    let Some((on, _)) = carried.as_ref() else {
        return Ok(None);
    };
    let found = meetings(k, &nb.curve, on, tol)?;
    let Some(met) = nearest(&found) else {
        return Ok(None);
    };
    let (p, t, along) = soonest(&found, met, tol);
    // met at the moved edge's own end (within the tolerance): the corner is the end
    if (p - end).length() <= tol || along <= on.natural_interval().min() + tol {
        return Ok(Some(Cut {
            point: end,
            on_neighbour: t,
            on_moved: Some(end_t),
            added: None,
        }));
    }
    let mut piece = on.copy(k)?;
    let mut ivl = Extent1d::from_raw(on.natural_interval().min(), along);
    piece.trim(k, &mut ivl, TrimMode::Silent)?;
    Ok(Some(Cut {
        point: p,
        on_neighbour: t,
        on_moved: None,
        added: Some(piece),
    }))
}

/// How the end of a neighbour next to the moved run is made to meet it.
enum NeighbourEnd {
    /// Cut, at this parameter of its curve.
    Cut(f64),
    /// Carried on past the corner it had by this piece, run from there.
    Carried(Box<Curve>),
}

/// Where the moved run meets the neighbour at one of its ends: the neighbour (its place in the
/// loop round from the run) and how its end meets the point, and the moved edge's end there.
struct RunEnd {
    neighbour: usize,
    end: NeighbourEnd,
    meets: MovedEnd,
}

/// One end of a moved edge: the corner it runs to, its parameter there (`None` where it is
/// carried on past its own end) and the piece it is carried on by, if any, run from its end.
struct MovedEnd {
    point: Point3,
    on: Option<f64>,
    added: Option<Curve>,
}

/// What was found with curves carried on ([`Ground::carried_until`]), and the curves.
type Found<T> = Result<(Option<T>, Vec<Curve>)>;

/// The surface a face's edges move across, and how they move.
struct Ground {
    /// The face's own surface and its box: what the face is built again on.
    surf: Surface,
    dom: Extent2d,
    /// The surface continued as itself past every side of its box (a plane as it is), and its
    /// box: what the offsets and geodesics are found on.
    on: Surface,
    on_dom: Extent2d,
    plane: bool,
    /// The face lies to the left of its loops as its upward use runs them, about the surface's
    /// normal ([`winds_left`]: the outer loop's, and so every loop's of that use).
    left: bool,
    way: Way,
    distance: f64,
    /// The length of the loop and the distance: no point of the loop lies farther than it from a
    /// moved edge's end.
    size: f64,
    tol: f64,
    /// Whether a moved edge is proved on a curved surface.
    proof: Proof,
}

/// A picked edge moved ([`moved_edge`]).
struct Moved {
    /// Its curve, over the picked curve's own parameters and running as it does; a straight
    /// one's line, long enough both ways to meet its neighbours wherever they lie.
    curve: Curve,
    /// A straight edge on a plane, made exactly between its corners.
    straight: bool,
    picked: Use,
    /// Where the picked edge's loop start and end move to, and the parameters there.
    ends: [(Point3, f64); 2],
    /// The unit directions the moved edge runs on in past those ends, away from it.
    away: [Vec3; 2],
}

impl Ground {
    /// Whether the region the edges move through lies to the left of the loops, about the
    /// surface's normal: the face's own side, or the other (the hole's).
    fn to_left(&self) -> bool {
        self.left == (self.way == Way::IntoFace)
    }

    /// The unit direction an edge that runs along `run`, as its loop does, moves in at `p`: square
    /// to it in the surface.
    fn inward(&self, k: &Kernel, p: Point3, run: Vec3) -> Result<Vec3> {
        let left = normal_at(k, &self.surf, &self.dom, p)?.cross(run);
        Ok(if self.to_left() { left } else { -left })
    }

    /// The lengths a curve is carried on by ([`Self::carry`]) until it meets what it is cut by, the
    /// next while it does not: [`Self::size`] and `more` on a plane; else that at most ([`reaches`]).
    fn reaches(&self, more: f64) -> Vec<f64> {
        let most = self.size + more;
        if self.plane {
            vec![most]
        } else {
            reaches(GROWTH * self.distance + more, most)
        }
    }

    /// The lengths a moved edge is carried on by until it meets an edge that ends `walked` along the
    /// loop from its corner ([`cut`]).
    fn reaches_round(&self, walked: f64) -> Vec<f64> {
        if self.plane {
            vec![self.size]
        } else {
            reaches(GROWTH * self.distance, GROWTH * self.distance + walked)
        }
    }

    /// The curve leaving `from` along `along` straight on across the surface, `reach` long: a line
    /// on a plane, else the surface's geodesic, up to the side of the continued surface's box where
    /// it meets one before that.
    fn carry(&self, k: &Kernel, from: Point3, along: Vec3, reach: f64) -> Result<Curve> {
        if self.plane {
            // (on its own length, as a geodesic is: its parameters are read as lengths)
            let to = from + along * reach;
            let long = Extent1d::from_raw(0.0, reach);
            Line::create_line_segment(3, from, to, Some(&long)).map(Curve::from)
        } else {
            geodesic_carried(k, &self.on, &self.on_dom, from, along, reach, self.tol)
        }
    }

    /// The refusal of a corner not met by `carried` ([`Self::carry`] by `reach`): the surface left
    /// where one of them stopped at its side, else the edges moved past one another.
    fn missed(&self, carried: &[Curve], reach: f64) -> SolidError {
        let left = carried.iter().any(|c| stopped(c, reach, self.tol));
        too_far(if left {
            ExtendRefusal::LeavesSurface
        } else {
            ExtendRefusal::PastFarSide
        })
    }

    /// What `meet` finds with the curves it carries on by the first of [`Self::reaches`] of `more`,
    /// or by the next while it finds nothing and one of them did not stop at a side of the surface;
    /// it gives them with what it finds.
    ///
    /// # Errors
    ///
    /// Those of `meet`; [`Self::missed`] where it finds nothing.
    fn carried_until<T>(&self, more: f64, meet: impl Fn(f64) -> Found<T>) -> Result<T> {
        let (mut carried, mut asked) = (Vec::new(), 0.0);
        for reach in self.reaches(more) {
            let (met, on) = meet(reach)?;
            if let Some(met) = met {
                return Ok(met);
            }
            let all = on.iter().all(|c| stopped(c, reach, self.tol));
            (carried, asked) = (on, reach);
            if all {
                break;
            }
        }
        Err(self.missed(&carried, asked))
    }
}

/// `c` from its start to `to`.
fn up_to(k: &Kernel, c: &Curve, to: f64) -> Result<Curve> {
    let mut piece = c.copy(k)?;
    let mut ivl = Extent1d::from_raw(c.natural_interval().min(), to);
    piece.trim(k, &mut ivl, TrimMode::Silent)?;
    Ok(piece)
}

/// The lengths a curve is carried on by on a curved surface until it meets another, the next while
/// it does not: `least`, then four times as far each time, up to `most`. A corner is met near by
/// unless the two run nearly along one another, and a geodesic as long as the outline of a tall
/// face goes round it many times.
fn reaches(least: f64, most: f64) -> Vec<f64> {
    let mut out = Vec::new();
    let mut reach = least;
    while reach > 0.0 && reach < most {
        out.push(reach);
        reach *= 4.0;
    }
    out.push(most);
    out
}

/// Whether the geodesic `c`, asked for `reach` long, stopped short of it at a side of the surface.
fn stopped(c: &Curve, reach: f64, tol: f64) -> bool {
    c.natural_interval().length() < reach - tol
}

/// How far, as a fraction, the pace of an edge may differ either side of a knot, or its bend times
/// the distance it moves, for its offset to run evenly on there ([`breaks_at`]).
const EVEN: f64 = 1e-6;

/// Whether the plane curve `c` changes its pace or its bend at its parameter `t`: its offset by
/// `distance` then changes its own pace there at once, the curve's times one more or less
/// `distance` times the bend.
fn breaks_at(k: &Kernel, c: &Curve, t: f64, distance: f64) -> Result<bool> {
    let side = |after: bool| -> Result<(Vec3, Vec3)> {
        let d = c.evaluate(k, t, 2, after, true)?;
        let (Some(&pace), Some(&turn)) = (d.get(1), d.get(2)) else {
            return Err(SolidError::invalid_input(OP, "an edge's derivatives"));
        };
        let fast = pace.length();
        Ok((pace, pace.cross(turn) / (fast * fast * fast)))
    };
    let ((pace, bend), (next_pace, next_bend)) = (side(false)?, side(true)?);
    let even = (next_pace - pace).length() <= EVEN * pace.length()
        && (next_bend - bend).length() * distance <= EVEN;
    // (NaN, no pace there, is a break too)
    Ok(!even)
}

/// The plane curve `c` offset `distance` to its right seen from `normal`, within `tol`
/// ([`offset`]): span by span between the knots its pace or bend changes at ([`breaks_at`]), and
/// the spans joined. An edge of lines and arcs in one B-spline runs smoothly through such knots,
/// and one approximation of its whole offset has a jump in its pace to get round at each; its
/// spans are offset one by one, the arcs exactly.
///
/// # Errors
///
/// `ExtendRefused` ([`ExtendRefusal::Folds`]) for an arc's span that closes to its centre;
/// `Unsupported` where the spans' offsets do not meet (a corner within the edge); those of
/// [`offset`].
fn offset_in_plane(k: &Kernel, c: &Curve, normal: Vec3, distance: f64, tol: f64) -> Result<Curve> {
    let ivl = c.natural_interval();
    let mut breaks = vec![ivl.min()];
    for t in breaks_of(k, c, &ivl, tol)? {
        if t > ivl.min() && t < ivl.max() && breaks_at(k, c, t, distance)? {
            breaks.push(t);
        }
    }
    breaks.push(ivl.max());
    if breaks.len() == 2 {
        return offset(k, c, normal, distance, tol);
    }
    let mut pieces: Vec<BSplineCurve> = Vec::new();
    for w in breaks.windows(2) {
        let [a, z] = w else { continue };
        let mut span = c.copy(k)?;
        span.trim(k, &mut Extent1d::from_raw(*a, *z), TrimMode::Silent)?;
        let piece = offset(k, &span, normal, distance, tol)?;
        if piece.is_degenerate(k, tol, None)? {
            return Err(too_far(ExtendRefusal::Folds));
        }
        let piece = piece
            .bspline_part(k)?
            .ok_or_else(|| unsupported("an edge whose offset has no B-spline form"))?;
        pieces.push(piece.into_owned());
    }
    // (`tol` is a tenth of the body's, which its ends may part by)
    end_to_end(pieces, 10.0 * tol)
}

/// The use `picked` moved as `g` says (module docs), not yet cut at its corners.
fn moved_edge(k: &Kernel, g: &Ground, picked: &Use) -> Result<Moved> {
    let Ground {
        surf,
        dom,
        on,
        on_dom,
        plane,
        distance,
        size,
        tol,
        ..
    } = g;
    let (plane, distance, size, tol) = (*plane, *distance, *size, *tol);
    // the side of the loop the edge moves to: the face's, or the other
    let to_left = g.to_left();
    // and of the picked curve's own direction
    let curve_left = to_left == picked.same;
    let middle = picked
        .curve
        .evaluate_point(k, picked.interval.evaluate(0.5))?;
    let normal = normal_at(k, surf, dom, middle)?;
    let straight = plane && is_straight(&picked.curve, tol)?;
    // the moved edge over the picked curve's own parameters (a straight one exactly: its ends
    // moved along the in-plane normal), its loop start and end with their parameters, and the
    // directions it runs on past them (away from it)
    let (t_start, t_end) = if picked.same {
        (picked.interval.min(), picked.interval.max())
    } else {
        (picked.interval.max(), picked.interval.min())
    };
    let (moved, m0, m1, away0, away1) = if straight {
        let (v0, v1) = (picked.start(k)?, picked.end(k)?);
        let run = (v1 - v0)
            .unitize()
            .map_err(|_| unsupported("an edge of no length"))?;
        // left of the run about the normal: n x run
        let left_of_run = normal.cross(run);
        let inward = if to_left { left_of_run } else { -left_of_run };
        let (p, q) = (v0 + inward * distance, v1 + inward * distance);
        // its line, far enough both ways to meet the neighbours wherever they lie in the face
        // (the moved edge is then the segment between the cuts, exactly); on the curve's own
        // direction
        // (a corner as shallow as any met, [`SMOOTH`], lies REACH distances past them)
        let far = size + super::REACH * distance;
        let (a, z) = (p - run * far, q + run * far);
        let (a, z) = if picked.same { (a, z) } else { (z, a) };
        let c = Curve::from(create_line_segment(a, z)?);
        (c, p, q, -run, run)
    } else if plane {
        // moved past its radius of curvature on that side the offset turns over without failing (an
        // arc's is then the arc through its centre on the other side, a full circle's a smaller
        // circle running the other way; a spline's folds in part, between two cusps)
        if let Some(from) = folds_from(
            k,
            &picked.curve,
            &picked.interval,
            normal,
            curve_left,
            distance,
            tol,
        )? {
            return Err(SolidError::ExtendRefused {
                operation: OP,
                refusal: ExtendRefusal::Folds,
                distance: Some(from),
            });
        }
        // to its right seen from the side the face is not on
        let toward = if curve_left { -normal } else { normal };
        // an arc or spline moved past its radius of curvature folds (its offset turns over or
        // closes to nothing): too far, as on a curved surface
        let c = match offset_in_plane(k, &picked.curve, toward, distance, 0.1 * tol) {
            Ok(c) => c,
            Err(e)
                if matches!(
                    e.curve_failure(),
                    Some(CurveFailure::OffsetRadiusNegative { .. })
                ) =>
            {
                return Err(too_far(ExtendRefusal::Folds));
            }
            Err(e) => return Err(e),
        };
        // pulled back to its radius (within the offset's tolerance) an arc's offset closes to
        // its centre, a point with no tangent: the fold reached, too far as one past it
        if c.is_degenerate(k, tol, None)? {
            return Err(too_far(ExtendRefusal::Folds));
        }
        let ivl = c.natural_interval();
        let (a, z) = if picked.same {
            (ivl.min(), ivl.max())
        } else {
            (ivl.max(), ivl.min())
        };
        let dir = |t: f64, at_max: bool| -> Result<Vec3> {
            let d = c.evaluate(k, t, 1, at_max, true)?;
            d.get(1)
                .copied()
                .ok_or_else(|| SolidError::invalid_input(OP, "a moved edge without a tangent"))?
                .unitize()
                .map_err(|_| unsupported("a moved edge with no tangent at an end"))
        };
        let sense = if picked.same { 1.0 } else { -1.0 };
        let (d0, d1) = (dir(a, a == ivl.max())?, dir(z, z == ivl.max())?);
        let (p, q) = (c.evaluate_point(k, a)?, c.evaluate_point(k, z)?);
        (c, p, q, d0 * -sense, d1 * sense)
    } else {
        // about the continued surface's normal, which may face the other way from the face's own
        let flip = normal_at(k, on, on_dom, middle)?.dot(normal) < 0.0;
        let side = if curve_left == flip {
            Side::Right
        } else {
            Side::Left
        };
        let (c, _) = offset_measured(
            k,
            on,
            on_dom,
            &picked.curve,
            &picked.interval,
            distance,
            side,
            tol,
            g.proof,
        )?;
        let end = |t: f64| {
            geodesic_end(k, on, on_dom, &picked.curve, t, distance, side, 0.1 * tol)
                .map_err(overran)
        };
        let sense = if picked.same { 1.0 } else { -1.0 };
        let ((p, d0), (q, d1)) = (end(t_start)?, end(t_end)?);
        (c, p, q, d0 * -sense, d1 * sense)
    };
    // the moved edge's parameters at its loop start and end (a straight one's own segment runs
    // from the curve's min end, as the curve does)
    let ivl = moved.natural_interval();
    let (mt0, mt1) = if picked.same {
        (ivl.min(), ivl.max())
    } else {
        (ivl.max(), ivl.min())
    };
    Ok(Moved {
        curve: moved,
        straight,
        picked: picked.clone(),
        ends: [(m0, mt0), (m1, mt1)],
        away: [away0, away1],
    })
}

/// The cosine of the angle between a neighbour and the way its corner moves within which the two
/// edges run on smoothly into one another there: a neighbour carried on at a shallower angle would
/// run [`super::REACH`] times the distance or more before it met the moved edge.
const SMOOTH: f64 = 1.0 / super::REACH;

/// The cosine of that angle within which an edge that leaves the line of the picked one by no
/// more than the tolerance runs straight on along it ([`bends_along`]).
const STRAIGHT_ON: f64 = 1e-6;

/// Where along an edge its side of a line or a curve is read, from the corner it leaves.
const LOOKED_AT: [f64; 6] = [0.0625, 0.125, 0.25, 0.5, 0.75, 1.0];

/// Which way the neighbour `nb` (the edge `before` the run in the loop, or the one after), which
/// the run goes on smoothly into at the vertex `v` they share, bends between there and its
/// parameter `to`: `Some(true)` the way the run moves, `step`, `Some(false)` away from it. The
/// first of a few points of it, nearest `v` first, off the line across `step` by more than the
/// tolerance says; where none is (the start of a round, split off short), the way it runs at `to`.
/// One that these say goes the run's way, but that swings away between them first, bends away
/// ([`swings_away`]; `along` is the cosine of the angle between `step` and the way it leaves `v`).
/// `None` for one that runs straight on.
fn bends_along(
    k: &Kernel,
    nb: &Use,
    before: bool,
    to: f64,
    (v, step): (Point3, Vec3),
    along: f64,
    tol: f64,
) -> Result<Option<bool>> {
    let way = way_along(k, nb, before, to, (v, step), tol)?;
    if way != Some(true) || is_straight(&nb.curve, tol)? {
        return Ok(way);
    }
    let from = shared_end(nb, before);
    let away = swings_away(k, &nb.curve, [from, to], (v, step), along, tol)?;
    Ok(Some(!away))
}

/// [`bends_along`] by the points read alone.
fn way_along(
    k: &Kernel,
    nb: &Use,
    before: bool,
    to: f64,
    (v, step): (Point3, Vec3),
    tol: f64,
) -> Result<Option<bool>> {
    let from = shared_end(nb, before);
    for s in LOOKED_AT {
        let p = nb.curve.evaluate_point(k, from + (to - from) * s)?;
        let off = (p - v).dot(step);
        if off.abs() > tol {
            return Ok(Some(off > 0.0));
        }
    }
    let at_end = nb.curve.evaluate(k, to, 1, to > from, true)?;
    let along = at_end
        .get(1)
        .and_then(|d| (*d * (to - from).signum()).unitize().ok())
        .map_or(0.0, |d| d.dot(step));
    Ok((along.abs() > STRAIGHT_ON).then_some(along > 0.0))
}

/// Where the neighbour carried on past its corner `v` in direction `d` (unit, away from it, `along`
/// its part square to the moved edge, so met within `distance / along` of a straight one)
/// meets the moved edge `m` at its end `at` (0 its loop start, 1 its end): the end itself where
/// it lies on the neighbour's line, else the first crossing with the moved edge, else with the
/// moved edge carried on past that end.
fn carried_on(
    k: &Kernel,
    g: &Ground,
    v: Point3,
    (d, along): (Vec3, f64),
    m: &Moved,
    at: usize,
) -> Result<(NeighbourEnd, MovedEnd)> {
    g.carried_until(g.distance / along, |reach| {
        carried_by(k, g, (v, d), m, at, reach)
    })
}

/// What [`carried_on`] finds with the neighbour, and the moved edge past its end, carried on by
/// `reach`, `None` where they do not meet; and the curves carried on.
fn carried_by(
    k: &Kernel,
    g: &Ground,
    (v, d): (Point3, Vec3),
    m: &Moved,
    at: usize,
    reach: f64,
) -> Found<(NeighbourEnd, MovedEnd)> {
    let (&(end, end_t), &away) = m
        .ends
        .get(at)
        .zip(m.away.get(at))
        .ok_or_else(|| SolidError::invalid_input(OP, "a moved edge's end"))?;
    let line = g.carry(k, v, d, reach)?;
    let own_end = |line: &Curve, to: f64| -> Result<(NeighbourEnd, MovedEnd)> {
        Ok((
            NeighbourEnd::Carried(Box::new(up_to(k, line, to)?)),
            MovedEnd {
                point: end,
                on: Some(end_t),
                added: None,
            },
        ))
    };
    let dropped = line.drop_point(
        k,
        &line.natural_interval(),
        end,
        None,
        g.tol,
        None,
        SolverOperation::Minimize,
    )?;
    if dropped.success && dropped.distance <= g.tol && (end - v).length() > g.tol {
        return Ok((Some(own_end(&line, dropped.parameter)?), vec![line]));
    }
    let first = |found: Vec<Meeting>| {
        found
            .iter()
            .copied()
            .filter(|(p, _, _)| (*p - v).length() > g.tol)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|m| soonest(&found, m, g.tol))
    };
    if let Some((point, t, on)) = first(meetings(k, &line, &m.curve, g.tol)?) {
        let met = (
            NeighbourEnd::Carried(Box::new(up_to(k, &line, t)?)),
            MovedEnd {
                point,
                on: Some(on),
                added: None,
            },
        );
        return Ok((Some(met), vec![line]));
    }
    if m.straight {
        // its line already runs on both ways
        return Ok((None, vec![line]));
    }
    let on = g.carry(k, end, away, reach)?;
    let Some((point, t, along)) = first(meetings(k, &line, &on, g.tol)?) else {
        return Ok((None, vec![line, on]));
    };
    if (point - end).length() <= g.tol {
        return Ok((Some(own_end(&line, t)?), vec![line]));
    }
    let met = (
        NeighbourEnd::Carried(Box::new(up_to(k, &line, t)?)),
        MovedEnd {
            point,
            on: None,
            added: Some(up_to(k, &on, along)?),
        },
    );
    Ok((Some(met), vec![line, on]))
}

/// The point of a moved edge, or of the piece it is carried on by, nearest some point
/// ([`nearest_on`]).
struct Foot {
    /// From the point to the foot.
    to: Vec3,
    /// The foot's parameter on its curve, and whether that is the piece carried on.
    t: f64,
    carried: bool,
    /// The unit direction back along the curve there, toward the run.
    back: Vec3,
}

/// The foot of `w` on the moved edge `m`, carried on past its end `at` by `carried`: the nearest
/// of the two. The way there is the way the run moves at `w`.
fn nearest_on(
    k: &Kernel,
    m: &Moved,
    at: usize,
    carried: Option<&Curve>,
    w: Point3,
    tol: f64,
) -> Result<Option<Foot>> {
    let mut best: Option<(Vec3, f64, &Curve, bool)> = None;
    for (c, on_piece) in std::iter::once((&m.curve, false)).chain(carried.map(|c| (c, true))) {
        let foot = c.drop_point(
            k,
            &c.natural_interval(),
            w,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        if foot.success {
            let to = c.evaluate_point(k, foot.parameter)? - w;
            if best.as_ref().is_none_or(|(b, ..)| to.length() < b.length()) {
                best = Some((to, foot.parameter, c, on_piece));
            }
        }
    }
    let Some((to, t, c, on_piece)) = best else {
        return Ok(None);
    };
    let d = c.evaluate(k, t, 1, t >= c.natural_interval().max(), true)?;
    let along = d
        .get(1)
        .ok_or_else(|| SolidError::invalid_input(OP, "a moved edge without a tangent"))?
        .unitize()
        .map_err(|_| unsupported("a moved edge with no tangent where a corner lies on it"))?;
    // a piece carried on runs away from the run; the moved edge as its picked one does, which
    // the loop runs along forward or not, toward the run from its start and away from it at its end
    let toward = !on_piece && (m.picked.same == (at == 0));
    Ok(Some(Foot {
        to,
        t,
        carried: on_piece,
        back: if toward { along } else { -along },
    }))
}

/// Whether the way `dir` from a corner of a loop lies in the region the run moves through: the
/// loop reaches the corner along `arriving` and leaves it along `leaving`, the region to its left
/// about the surface's `normal` there or to its right (all unit). A way along either edge
/// (within [`STRAIGHT_ON`]) does not.
fn opens_to(normal: Vec3, left: bool, arriving: Vec3, leaving: Vec3, dir: Vec3) -> bool {
    // the turn from the way it leaves through the region: the region ends at the way it came
    let turn = |v: Vec3| {
        let to_left = normal.cross(leaving).dot(v);
        let across = if left { to_left } else { -to_left };
        det::atan2(across, leaving.dot(v)).rem_euclid(std::f64::consts::TAU)
    };
    let at = turn(dir);
    at > STRAIGHT_ON && at < turn(-arriving) - STRAIGHT_ON
}

/// How an edge of the loop leaves a corner that lies on the moved edge ([`leaves_from`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaves {
    /// With the region past the moved edge beside it: the two meet at the corner.
    Kept,
    /// Into the side the moved edge has passed: it may meet it farther on.
    Passed,
    /// Along the moved edge itself, back toward the run, all of it within the tolerance: the far
    /// side, reached.
    Along,
}

/// How the edge `u` leaves the corner `w`, which lies on the moved edge (`foot`, its foot there),
/// walking round the loop from the edge `last` away from the run's end `at`. The moved edge comes
/// to the corner from the run: where the region it moves through lies that way (a corner turned
/// round it), what lies past the moved edge is kept; else the corner only touches it from the side
/// passed. An edge that runs back beside the moved edge is told by the first of a few points of it
/// off the moved edge by more than the tolerance.
fn leaves_from(
    k: &Kernel,
    g: &Ground,
    (last, u): (&Use, &Use),
    (m, at, carried): (&Moved, usize, Option<&Curve>),
    (w, foot): (Point3, &Foot),
) -> Result<Leaves> {
    let before = at == 0;
    let (arriving, leaving) = if before {
        (u.direction(k, true)?, last.direction(k, false)?)
    } else {
        (last.direction(k, true)?, u.direction(k, false)?)
    };
    let away = if before { -arriving } else { leaving };
    // the loop's own direction along the moved edge there
    let run = |foot: &Foot| if before { foot.back } else { -foot.back };
    if away.dot(foot.back) > 0.0 && away.dot(g.inward(k, w, run(foot))?).abs() <= SMOOTH {
        let from = shared_end(u, before);
        let to = shared_end(u, !before);
        for s in LOOKED_AT {
            let p = u.curve.evaluate_point(k, from + (to - from) * s)?;
            let Some(near) = nearest_on(k, m, at, carried, p, g.tol)? else {
                continue;
            };
            if near.to.length() > g.tol {
                // past the moved edge where the way to it runs against the move
                let past = near.to.dot(g.inward(k, p, run(&near))?) < 0.0;
                return Ok(if past { Leaves::Kept } else { Leaves::Passed });
            }
        }
        return Ok(Leaves::Along);
    }
    let normal = normal_at(k, &g.surf, &g.dom, w)?;
    Ok(
        if opens_to(normal, g.to_left(), arriving, leaving, foot.back) {
            Leaves::Kept
        } else {
            Leaves::Passed
        },
    )
}

/// Whether the edge `u`, passed by the moved edge without meeting it, turns back on its way to its
/// far end `w`, where the run moves along `step`: part of it lies farther that way than `w`.
/// Enclosed ([`rises_past`]).
fn turns_back(k: &Kernel, u: &Use, w: Point3, step: Vec3, tol: f64) -> Result<bool> {
    Ok(!is_straight(&u.curve, tol)? && rises_past(k, &u.curve, &u.interval, (w, step), tol)?)
}

/// Whether the edge `u` dips on the way from the corner the walk reaches it at to its parameter
/// `to` ([`comes_back`]): it goes the way a straight edge on a plane moves, `step`, from the run's
/// corner `v`, and comes back. The moved edge meets the dip on its way, and what lies past
/// it would go with the strip, though the edge meets the moved one again farther on. `later`: not
/// the first edge walked.
fn dips(
    k: &Kernel,
    u: &Use,
    before: bool,
    to: f64,
    from: (Point3, Vec3),
    later: bool,
    tol: f64,
) -> Result<bool> {
    let start = shared_end(u, before);
    Ok(!is_straight(&u.curve, tol)? && comes_back(k, &u.curve, [start, to], from, later, tol)?)
}

/// The refusal of [`runs_past`].
const NOT_MET: &str =
    "the edge next to it runs past the moved edge, and where the two first meet was not found";

/// Whether the edge `u`, on the way from the corner the walk reaches it at to its parameter `to`,
/// where the moved edge is found to meet it first (or its far end, where none is found), lies more
/// than `tol` past the moved edge: a straight one on a plane through `on`, moved along `step`. The
/// two then met before, and the intersection lost that meeting: it starts from a few points of a
/// piece of a curve, and where the piece is crossed twice can come to one crossing from all of
/// them. Cut at the later one the sheet would be wrong. Enclosed ([`rises_past`]).
fn runs_past(
    k: &Kernel,
    u: &Use,
    before: bool,
    to: f64,
    (on, step): (Point3, Vec3),
    tol: f64,
) -> Result<bool> {
    let start = shared_end(u, before);
    let way = Extent1d::from_raw(start.min(to), start.max(to));
    Ok(!is_straight(&u.curve, tol)? && rises_past(k, &u.curve, &way, (on, step), tol)?)
}

/// Where the moved edge `m` at its end `at` (0: the start of the run; 1: its end) meets the loop
/// round from the run, `round` (the edge after the run first), walking round it away from the run.
/// Each corner the walk reaches is judged as the run's own is: an edge that leaves it against the
/// move is carried on to the moved edge, and what lies past it stays (the column of an L, a groove
/// or not at its corner), where the region the run moves through goes on past the corner
/// ([`opens_to`]; past a corner that points out of it the moved edge has left the region there,
/// and the walk goes on); one the moved edge meets is cut there; one passed (shorter than the
/// distance: a chamfer, a round at the corner, a groove's side) goes. A corner on the moved edge
/// itself is where the two meet, or is passed ([`leaves_from`]).
/// `None` where it meets none, or passes an edge that itself turns back (a groove's round bottom: a
/// far side, which the edge can be moved up to), or, moved straight on a plane, one that [`dips`]
/// before the moved edge meets it (not past a corner where it has left the region). A corner past a
/// short edge is read by the chord to the moved edge ([`nearest_on`]), so past half a turn of a
/// curved face it can be misread; the run's own is read in the surface.
///
/// # Errors
///
/// `Unsupported` for a neighbour the run goes on smoothly into that never meets the moved edge, and
/// for one whose first meeting with it was not found ([`runs_past`]).
fn run_end(k: &Kernel, g: &Ground, round: &[Use], m: &Moved, at: usize) -> Result<Option<RunEnd>> {
    let before = at == 0;
    let (Some(&(end, end_t)), Some(&away)) = (m.ends.get(at), m.away.get(at)) else {
        return Err(SolidError::invalid_input(OP, "a moved edge's end"));
    };
    let v = if before {
        m.picked.start(k)?
    } else {
        m.picked.end(k)?
    };
    // the way the run moves at its own corner, in the surface: far round a curved face the chord
    // to the moved edge's end points elsewhere
    let first = g.inward(k, v, m.picked.direction(k, !before)?)?;
    let mut carried: Option<(Curve, f64)> = None;
    let mut walked: Option<&Use> = None;
    // how long the edges walked are, this one with them: no point of it lies farther along the
    // surface from the moved edge's end than that and the distance the end moved
    let mut length = 0.0;
    // whether the walk is still beside the region the run moves through
    let mut beside = true;
    for passed in 0..round.len() {
        let i = if before {
            round.len().saturating_sub(passed.saturating_add(1))
        } else {
            passed
        };
        let Some(u) = round.get(i) else { continue };
        length += u.curve.length(k, &u.interval, g.tol)?;
        // the corner the walk reaches it at, and the way it leaves it
        let (w, leaving) = if before {
            (u.end(k)?, -u.direction(k, true)?)
        } else {
            (u.start(k)?, u.direction(k, false)?)
        };
        // the way the run moves there, unless the corner lies on the moved edge
        let mut step = Some(first);
        let mut touched = None;
        if let Some(last) = walked.replace(u) {
            let foot = nearest_on(k, m, at, carried.as_ref().map(|(c, _)| c), w, g.tol)?;
            step = foot
                .as_ref()
                .filter(|foot| foot.to.length() > g.tol)
                .and_then(|foot| foot.to.unitize().ok());
            if let Some(foot) = foot.filter(|_| step.is_none()) {
                match leaves_from(
                    k,
                    g,
                    (last, u),
                    (m, at, carried.as_ref().map(|(c, _)| c)),
                    (w, &foot),
                )? {
                    Leaves::Along => continue,
                    Leaves::Passed => touched = Some(w),
                    Leaves::Kept => {
                        let own = (w - end).length() <= g.tol;
                        let piece = carried
                            .as_ref()
                            .map(|(c, _)| c)
                            .filter(|_| foot.carried && !own);
                        return Ok(Some(RunEnd {
                            neighbour: i,
                            end: NeighbourEnd::Cut(shared_end(u, before)),
                            meets: MovedEnd {
                                point: w,
                                on: match (own, foot.carried) {
                                    (true, _) => Some(end_t),
                                    (false, true) => None,
                                    (false, false) => Some(foot.t),
                                },
                                added: piece.map(|c| up_to(k, c, foot.t)).transpose()?,
                            },
                        }));
                    }
                }
            }
            // carried on only into the region the run moves through
            if let Some(way) = step.filter(|way| leaving.dot(*way) < -SMOOTH) {
                let (arriving, out) = if before {
                    (-leaving, last.direction(k, false)?)
                } else {
                    (last.direction(k, true)?, leaving)
                };
                let normal = normal_at(k, &g.surf, &g.dom, w)?;
                if !opens_to(normal, g.to_left(), arriving, out, way) {
                    beside = false;
                    step = None;
                }
            }
        }
        let along = step.map_or(0.0, |step| leaving.dot(step));
        if along < -SMOOTH {
            let (how, meets) = carried_on(k, g, w, (-leaving, -along), m, at)?;
            return Ok(Some(RunEnd {
                neighbour: i,
                end: how,
                meets,
            }));
        }
        let found = cut(
            k,
            u,
            before,
            &m.curve,
            (end, end_t),
            &mut carried,
            |reach| g.carry(k, end, away, reach),
            &g.reaches_round(length),
            touched,
            g.tol,
        )?;
        let far = shared_end(u, !before);
        let to = found.as_ref().map_or(far, |c| c.on_neighbour);
        // (not past a corner on the moved edge, or one where it has left the region)
        let judged = m.straight && beside && step.is_some();
        if judged && runs_past(k, u, before, to, (end, first), g.tol)? {
            return Err(unsupported(NOT_MET));
        }
        // a neighbour the run goes on smoothly into is met, or passed, only where it bends the way
        // the run moves: up to the cut, or all of it
        if passed == 0
            && along <= SMOOTH
            && bends_along(k, u, before, to, (v, first), along, g.tol)? != Some(true)
        {
            return Err(unsupported(
                "it runs on smoothly into the edge next to it, which never meets the moved edge: pick that edge too",
            ));
        }
        if judged && dips(k, u, before, to, (v, first), passed > 0, g.tol)? {
            return Ok(None);
        }
        if let Some(c) = found {
            return Ok(Some(RunEnd {
                neighbour: i,
                end: NeighbourEnd::Cut(c.on_neighbour),
                meets: MovedEnd {
                    point: c.point,
                    on: c.on_moved,
                    added: c.added,
                },
            }));
        }
        let far = if before { u.start(k)? } else { u.end(k)? };
        let way = nearest_on(k, m, at, carried.as_ref().map(|(c, _)| c), far, g.tol)?
            .filter(|foot| foot.to.length() > g.tol)
            .and_then(|foot| foot.to.unitize().ok());
        if let Some(way) = way {
            if turns_back(k, u, far, way, g.tol)? {
                return Ok(None);
            }
        }
    }
    Ok(None)
}

/// Where two moved edges of one run that follow one another meet, `a` at its end and `b` at its
/// start: end to end where their ends lie together (a smooth corner); else where they cross; else
/// where one or both, carried on past that end, do: of several meetings, the nearest to both
/// ends. Edges that meet nowhere have moved past one another: too far.
fn joint(k: &Kernel, g: &Ground, a: &Moved, b: &Moved) -> Result<(MovedEnd, MovedEnd)> {
    let ([_, (p, pt)], [(q, qt), _]) = (a.ends, b.ends);
    if (p - q).length() <= g.tol {
        return Ok((own(p, pt), own(p, qt)));
    }
    if let Some((_, (point, s, t))) =
        nearest_to(&meetings(k, &a.curve, &b.curve, g.tol)?, [p, q], g.tol)
    {
        return Ok((own(point, s), own(point, t)));
    }
    // each carried on past its end (a straight one's line already runs on), far enough for the
    // corner of two straight ones: `distance` by the tangent of half the angle `a` runs on into
    // `b` turned by
    let turn = (-a.away[1].dot(b.away[0])).clamp(-1.0, 1.0);
    let more = if turn > SMOOTH - 1.0 {
        g.distance * ((1.0 - turn) / (1.0 + turn)).sqrt()
    } else {
        super::REACH * g.distance
    };
    g.carried_until(more, |reach| joint_by(k, g, a, b, reach))
}

/// A moved edge ending at `point`, its own parameter `t`.
fn own(point: Point3, t: f64) -> MovedEnd {
    MovedEnd {
        point,
        on: Some(t),
        added: None,
    }
}

/// The meeting of `found` nearest to both `p` and `q`, and how far it lies from them.
fn nearest_to(found: &[Meeting], [p, q]: [Point3; 2], tol: f64) -> Option<(f64, Meeting)> {
    found
        .iter()
        .map(|m| ((m.0 - p).length() + (m.0 - q).length(), *m))
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(far, m)| (far, soonest(found, m, tol)))
}

/// What [`joint`] finds with the two moved edges carried on by `reach`, `None` where they do not
/// meet; and, then, the curves carried on.
fn joint_by(
    k: &Kernel,
    g: &Ground,
    a: &Moved,
    b: &Moved,
    reach: f64,
) -> Found<(MovedEnd, MovedEnd)> {
    let ([_, (p, pt)], [(q, qt), _]) = (a.ends, b.ends);
    let on_a = if a.straight {
        None
    } else {
        Some(g.carry(k, p, a.away[1], reach)?)
    };
    let on_b = if b.straight {
        None
    } else {
        Some(g.carry(k, q, b.away[0], reach)?)
    };
    // the nearest meeting so far, and which of the two are carried on to it
    let mut best: Option<(f64, Meeting)> = None;
    let mut carried_to = (false, false);
    for (from_a, from_b) in [(true, false), (false, true), (true, true)] {
        let ca = if from_a {
            on_a.as_ref()
        } else {
            Some(&a.curve)
        };
        let cb = if from_b {
            on_b.as_ref()
        } else {
            Some(&b.curve)
        };
        let (Some(ca), Some(cb)) = (ca, cb) else {
            continue;
        };
        if let Some((far, m)) = nearest_to(&meetings(k, ca, cb, g.tol)?, [p, q], g.tol) {
            if best.as_ref().is_none_or(|b| far < b.0) {
                best = Some((far, m));
                carried_to = (from_a, from_b);
            }
        }
    }
    let (from_a, from_b) = carried_to;
    let Some((_, (point, s, t))) = best else {
        return Ok((None, on_a.into_iter().chain(on_b).collect()));
    };
    // carried on by no more than the tolerance: the corner is the end
    let side = |line: &Option<Curve>, carried: bool, to: f64, end: Point3, end_t: f64| {
        let Some(line) = line.as_ref().filter(|_| carried) else {
            return Ok(own(point, to));
        };
        if (point - end).length() <= g.tol {
            return Ok(own(point, end_t));
        }
        Ok::<MovedEnd, SolidError>(MovedEnd {
            point,
            on: None,
            added: Some(up_to(k, line, to)?),
        })
    };
    let met = (
        side(&on_a, from_a, s, p, pt)?,
        side(&on_b, from_b, t, q, qt)?,
    );
    Ok((Some(met), Vec::new()))
}

/// A piece of a moved run: the picked edge it is, or carries on past its end, and its curve.
type Piece = (EdgeId, NewCurve);

/// The moved edge `m` between its corners `start` and `end`, as the loop runs: the pieces it is
/// carried on by and itself, `None` where its corners come the wrong way round along it (the
/// edges next to it meet each other before the distance). Its corners are one point only where it
/// `closes`: the whole rim of a face with a seam.
fn between(
    k: &Kernel,
    m: Moved,
    start: MovedEnd,
    end: MovedEnd,
    closes: bool,
    tol: f64,
) -> Result<Option<Vec<Piece>>> {
    let edge = m.picked.edge;
    let from = Some(edge);
    let chord = end.point - start.point;
    if m.straight {
        // along the run (the long line's parameters are not the edge's)
        if chord.dot(m.away[1]) <= tol {
            return Ok(None);
        }
        let mut c = segment(start.point, end.point)?;
        c.from = from;
        return Ok(Some(vec![(edge, c)]));
    }
    let [(_, t0), (_, t1)] = m.ends;
    let (a, z) = (start.on.unwrap_or(t0), end.on.unwrap_or(t1));
    let sense = if m.picked.same { 1.0 } else { -1.0 };
    if (z - a) * sense <= 0.0 || (chord.length() <= tol && !closes) {
        return Ok(None);
    }
    // a straight edge of a curved surface (a ruling) carried on straight is lengthened, as a
    // neighbour is ([`kept`])
    let mut straight = start.added.is_some() || end.added.is_some();
    for c in [Some(&m.curve), start.added.as_ref(), end.added.as_ref()]
        .into_iter()
        .flatten()
    {
        straight = straight && is_straight(c, tol)?;
    }
    if straight && !closes {
        let mut c = segment(start.point, end.point)?;
        c.from = from;
        return Ok(Some(vec![(edge, c)]));
    }
    let mut out = Vec::new();
    if let Some(added) = start.added {
        // carried from the moved edge's start to the corner, run toward the moved edge
        out.push(NewCurve {
            from: None,
            curve: added,
            orientation: OrientType::Opposite,
        });
    }
    let orientation = m.picked.orientation();
    let mut curve = m.curve;
    let mut span = Extent1d::from_raw(a.min(z), a.max(z));
    curve.trim(k, &mut span, TrimMode::Silent)?;
    out.push(NewCurve {
        from,
        curve,
        orientation,
    });
    if let Some(added) = end.added {
        out.push(NewCurve {
            from: None,
            curve: added,
            orientation: OrientType::Same,
        });
    }
    Ok(Some(out.into_iter().map(|c| (edge, c)).collect()))
}

/// A neighbour's new end: the corner and how the neighbour gets there.
type NewEnd = (Point3, NeighbourEnd);

/// The neighbour `nb` between its new ends (`None` an end it keeps), as the loop runs: a
/// straight one as a segment (lengthened by a carried piece that is straight too), any other its
/// own curve trimmed, a carried piece an edge of its own. `None` where the two ends come the
/// wrong way round along it: nothing of it is left.
fn kept(
    k: &Kernel,
    nb: &Use,
    start: Option<NewEnd>,
    end: Option<NewEnd>,
    tol: f64,
) -> Result<Option<Vec<NewCurve>>> {
    let straight = is_straight(&nb.curve, tol)?;
    // the end's point on the neighbour, its parameter there, and the piece added past it
    let place =
        |new: Option<NewEnd>, own: Point3, t: f64| -> Result<(Point3, f64, Option<Curve>)> {
            Ok(match new {
                None => (own, t, None),
                Some((p, NeighbourEnd::Cut(t))) => (p, t, None),
                Some((p, NeighbourEnd::Carried(c))) if straight && is_straight(&c, tol)? => {
                    (p, t, None)
                }
                Some((_, NeighbourEnd::Carried(c))) => (own, t, Some(*c)),
            })
        };
    let (t0, t1) = if nb.same {
        (nb.interval.min(), nb.interval.max())
    } else {
        (nb.interval.max(), nb.interval.min())
    };
    let (a, ta, added0) = place(start, nb.start(k)?, t0)?;
    let (z, tz, added1) = place(end, nb.end(k)?, t1)?;
    let sense = if nb.same { 1.0 } else { -1.0 };
    if (tz - ta) * sense <= 0.0 {
        return Ok(None);
    }
    let mut out = Vec::new();
    if let Some(curve) = added0 {
        out.push(NewCurve {
            from: None,
            curve,
            orientation: OrientType::Opposite,
        });
    }
    if straight {
        if (z - a).length() <= tol {
            return Ok(None);
        }
        let mut c = segment(a, z)?;
        c.from = Some(nb.edge);
        out.push(c);
    } else {
        let mut curve = nb.curve.copy(k)?;
        let mut ivl = Extent1d::from_raw(ta.min(tz), ta.max(tz));
        curve.trim(k, &mut ivl, TrimMode::Silent)?;
        out.push(NewCurve {
            from: Some(nb.edge),
            curve,
            orientation: nb.orientation(),
        });
    }
    if let Some(curve) = added1 {
        out.push(NewCurve {
            from: None,
            curve,
            orientation: OrientType::Same,
        });
    }
    Ok(Some(out))
}

/// Refuses, as past the far side, a run's `end` whose pieces carried on (the neighbour's to the
/// moved edge, or the moved edge's to the neighbour) cross an edge of the loop as it was: they
/// leave the region the run moves through there, and the loop they close would take in what never
/// was the face's. The kept edges are read again with the moved ones ([`crosses_nothing`]); the
/// edges passed are read only here. `walked` were read against the moved edge's piece by the walk
/// that made it ([`cut`]).
fn stays_in(
    k: &Kernel,
    uses: &[Use],
    round: &[Use],
    end: &RunEnd,
    walked: &[Use],
    tol: f64,
) -> Result<()> {
    let neighbour = round.get(end.neighbour).map(|u| u.edge);
    let leaves = |piece: &Curve, u: &Use| -> Result<bool> {
        let from = piece.evaluate_point(k, piece.natural_interval().min())?;
        crosses(k, piece, &u.curve, &[from], tol)
    };
    for u in uses.iter().filter(|u| Some(u.edge) != neighbour) {
        if let NeighbourEnd::Carried(piece) = &end.end {
            if leaves(piece, u)? {
                return Err(too_far(ExtendRefusal::PastFarSide));
            }
        }
        if let Some(piece) = &end.meets.added {
            if walked.iter().all(|w| w.edge != u.edge) && leaves(piece, u)? {
                return Err(too_far(ExtendRefusal::PastFarSide));
            }
        }
    }
    Ok(())
}

/// The places in `round` (the loop from the edge after a run that closes on itself round to the
/// one before it) of the two uses of each edge the loop comes to the run along and leaves it along
/// again, from the run on: the seam of a surface that closes on itself. Empty where the edges
/// either side of the run are not one edge.
fn seam_uses(round: &[Use]) -> Vec<(usize, usize)> {
    (0..round.len())
        .zip((0..round.len()).rev())
        .take_while(|(i, j)| {
            i < j
                && round
                    .get(*i)
                    .zip(round.get(*j))
                    .is_some_and(|(a, b)| a.edge == b.edge)
        })
        .collect()
}

/// Where a closed moved run crosses the seam it runs round to again.
struct SeamCut {
    /// The two uses of the seam edge cut ([`seam_uses`]): the one after the run in the loop, and
    /// the one before it.
    uses: (usize, usize),
    point: Point3,
    /// The parameter on the seam edge.
    on_seam: f64,
    /// The piece of the run crossed, and the parameter on it; `None` at the corner it starts at.
    piece: usize,
    on_piece: Option<f64>,
}

/// Where the closed run `rim` (its pieces in the loop's order) crosses the seam `uses` of the loop
/// `round`: of all its crossings the farthest along the seam from the run, since the seam bounds
/// nothing, and what is left of it has to lie on the face that is left, clear of the moved run. The
/// seam's edges are looked at from the far one back; the ones passed (shorter than the distance)
/// are dropped. `None` where it crosses none, or only at the far end within the tolerance: the run
/// has moved past the seam.
fn seam_met(
    k: &Kernel,
    round: &[Use],
    uses: &[(usize, usize)],
    rim: &[Piece],
    tol: f64,
) -> Result<Option<SeamCut>> {
    let corners = rim
        .iter()
        .map(|(_, c)| starts_at(k, c))
        .collect::<Result<Vec<Point3>>>()?;
    for &(i, j) in uses.iter().rev() {
        let Some(u) = round.get(i) else { continue };
        let near = shared_end(u, false);
        let mut found: Vec<SeamCut> = Vec::new();
        for (piece, (_, c)) in rim.iter().enumerate() {
            for (point, on_seam, on) in meetings(k, &u.curve, &c.curve, tol)? {
                // a corner that lies on the seam is met there, not at a parameter within the
                // tolerance of it (below)
                if corners.iter().all(|q| (point - *q).length() > 2.0 * tol) {
                    found.push(SeamCut {
                        uses: (i, j),
                        point,
                        on_seam,
                        piece,
                        on_piece: Some(on),
                    });
                }
            }
        }
        for (piece, corner) in corners.iter().enumerate() {
            let foot = u.curve.drop_point(
                k,
                &u.interval,
                *corner,
                None,
                tol,
                None,
                SolverOperation::Minimize,
            )?;
            if foot.success && foot.distance <= tol {
                found.push(SeamCut {
                    uses: (i, j),
                    point: *corner,
                    on_seam: foot.parameter,
                    piece,
                    on_piece: None,
                });
            }
        }
        let farthest = found.into_iter().max_by(|a, b| {
            (a.on_seam - near)
                .abs()
                .total_cmp(&(b.on_seam - near).abs())
        });
        if let Some(cut) = farthest {
            let far = u.end(k)?;
            return Ok(((cut.point - far).length() > tol).then_some(cut));
        }
    }
    Ok(None)
}

/// The angle (radians) within which two pieces of a moved rim run on into one another as one edge.
const RUNS_ON: f64 = 1e-4;

/// The unit direction the loop runs along `c` in at its start there, or at its end.
fn runs_along(k: &Kernel, c: &NewCurve, at_end: bool) -> Result<Vec3> {
    let ivl = c.curve.natural_interval();
    let same = c.orientation == OrientType::Same;
    let at_max = same == at_end;
    let t = if at_max { ivl.max() } else { ivl.min() };
    let d = c.curve.evaluate(k, t, 1, at_max, true)?;
    let along = d
        .get(1)
        .ok_or_else(|| SolidError::invalid_input(OP, "a moved edge without a tangent"))?
        .unitize()
        .map_err(|_| unsupported("a moved edge with no tangent at an end"))?;
    Ok(if same { along } else { -along })
}

/// The pieces `a` and `b`, which follow one another in the loop, as one edge (a conic as its
/// B-spline) running as `a` does, the edge `from`.
fn joined(k: &Kernel, a: &NewCurve, b: &NewCurve, from: Option<EdgeId>) -> Result<NewCurve> {
    let part = |c: &NewCurve| -> Result<BSplineCurve> {
        Ok(c.curve
            .bspline_part(k)?
            .ok_or_else(|| unsupported("a closed edge whose offset has no B-spline form"))?
            .into_owned())
    };
    let orientation = a.orientation;
    let as_a = b.orientation == orientation;
    let (mut pieces, senses) = if orientation == OrientType::Same {
        (vec![part(a)?, part(b)?], [true, as_a])
    } else {
        (vec![part(b)?, part(a)?], [as_a, true])
    };
    Ok(NewCurve {
        from,
        curve: Curve::from(BSplineCurve::create_by_joining(&mut pieces, Some(&senses))?),
        orientation,
    })
}

/// The closed run `rim` started where the seam crosses it (`cut`) instead of at its own first
/// corner: the same pieces, the one crossed in its interior parted there. Where that is the run's
/// first or last, the part on the other side of the first corner, where the seam no longer is, is
/// joined to the piece it runs on into smoothly there, so the run keeps its edges; any other
/// part is an edge added, the longer the old edge.
fn started_at(k: &Kernel, rim: Vec<Piece>, cut: &SeamCut) -> Result<Vec<Piece>> {
    // round from the piece crossed: it, the ones after it, and from the old first corner on the
    // ones before it
    let (mut earlier, mut later) = (Vec::new(), Vec::new());
    for (i, c) in rim.into_iter().enumerate() {
        if i < cut.piece {
            earlier.push(c);
        } else {
            later.push(c);
        }
    }
    let Some(t) = cut.on_piece else {
        later.append(&mut earlier);
        return Ok(later);
    };
    let mut later = later.into_iter();
    let Some((of, crossed)) = later.next() else {
        return Err(SolidError::invalid_input(OP, "the rim crossed"));
    };
    let mut later: Vec<Piece> = later.collect();
    let ivl = crossed.curve.natural_interval();
    let same = crossed.orientation == OrientType::Same;
    let part = |from_t: f64, to_t: f64| -> Result<NewCurve> {
        let mut curve = crossed.curve.copy(k)?;
        let mut span = Extent1d::from_raw(from_t, to_t);
        curve.trim(k, &mut span, TrimMode::Silent)?;
        Ok(NewCurve {
            from: crossed.from,
            curve,
            orientation: crossed.orientation,
        })
    };
    let (low, high) = (part(ivl.min(), t)?, part(t, ivl.max())?);
    // as the loop runs: what comes before the seam, and what comes after it
    let (mut head, mut tail) = if same { (low, high) } else { (high, low) };
    let smooth =
        |a: &NewCurve, b: &NewCurve| -> Result<bool> {
            let (d, e) = (runs_along(k, a, true)?, runs_along(k, b, false)?);
            Ok(a.from.is_some()
                && b.from.is_some()
                && d.dot(e) > 0.0
                && d.cross(e).length() <= RUNS_ON)
        };
    if earlier.is_empty() && later.is_empty() {
        let from = crossed.from;
        return Ok(vec![(of, joined(k, &tail, &head, from)?)]);
    }
    if earlier.is_empty() {
        // the first crossed: its head now follows the last
        if let Some((its, last)) = later.pop() {
            if smooth(&last, &head)? {
                let from = last.from;
                let mut out = vec![(of, tail)];
                out.append(&mut later);
                out.push((its, joined(k, &last, &head, from)?));
                return Ok(out);
            }
            later.push((its, last));
        }
    } else if later.is_empty() {
        // the last crossed: its tail now comes before the first
        let mut others = earlier.into_iter();
        let Some((its, first)) = others.next() else {
            return Err(SolidError::invalid_input(OP, "the rim crossed"));
        };
        if smooth(&tail, &first)? {
            let from = first.from;
            let mut out = vec![(its, joined(k, &tail, &first, from)?)];
            out.extend(others);
            out.push((of, head));
            return Ok(out);
        }
        earlier = std::iter::once((its, first)).chain(others).collect();
    }
    if (t - ivl.min() > ivl.max() - t) == same {
        tail.from = None;
    } else {
        head.from = None;
    }
    let mut out = vec![(of, tail)];
    out.append(&mut later);
    out.append(&mut earlier);
    out.push((of, head));
    Ok(out)
}

/// The loop whose run, moved to `run`, closes on itself on a face with a seam (module docs).
/// `later` and `ends` are the corners between the run's own edges as [`moved_loop`] finds them
/// (where each edge but the first starts, and each but the last ends), `round` the loop from the
/// edge after the run round to the one before it, and `seam` the uses of the seam in it
/// ([`seam_uses`]). The seam is cut at both its uses where the run crosses it, and the edges
/// between them are kept whole.
fn round_a_seam(
    k: &Kernel,
    g: &Ground,
    run: Vec<Moved>,
    (later, mut ends): (Vec<MovedEnd>, Vec<MovedEnd>),
    round: &[Use],
    seam: &[(usize, usize)],
) -> Result<MovedLoop> {
    let past = || too_far(ExtendRefusal::PastFarSide);
    let (Some(first), Some(last)) = (run.first(), run.last()) else {
        return Err(SolidError::invalid_input(OP, "no edges to move"));
    };
    let alone = run.len() == 1;
    let ([(p, _), _], [_, (q, _)]) = (first.ends, last.ends);
    // each end is its own geodesic's: where the edge turns at the seam they part
    if alone && (p - q).length() > g.tol {
        return Err(unsupported(
            "it closes on itself with a corner on the seam of its surface",
        ));
    }
    let (end, start) = joint(k, g, last, first)?;
    ends.push(end);
    let starts = std::iter::once(start).chain(later);
    let mut rim: Vec<Piece> = Vec::new();
    for ((m, start), end) in run.into_iter().zip(starts).zip(ends) {
        rim.extend(between(k, m, start, end, alone, g.tol)?.ok_or_else(past)?);
    }
    let cut = seam_met(k, round, seam, &rim, g.tol)?.ok_or_else(past)?;
    let (after, before) = cut.uses;
    let (Some(a), Some(b)) = (round.get(after), round.get(before)) else {
        return Err(SolidError::invalid_input(OP, "the seam cut"));
    };
    let mut curves: Vec<(NewCurve, bool)> = Vec::new();
    for u in round.iter().take(before).skip(after.saturating_add(1)) {
        curves.push((
            NewCurve {
                from: Some(u.edge),
                curve: u.curve.copy(k)?,
                orientation: u.orientation(),
            },
            false,
        ));
    }
    let new_end = || Some((cut.point, NeighbourEnd::Cut(cut.on_seam)));
    let left = kept(k, b, None, new_end(), g.tol)?.ok_or_else(past)?;
    curves.extend(left.into_iter().map(|c| (c, false)));
    let mut run_on = Vec::new();
    take_run(&mut curves, &mut run_on, started_at(k, rim, &cut)?);
    let left = kept(k, a, new_end(), None, g.tol)?.ok_or_else(past)?;
    curves.extend(left.into_iter().map(|c| (c, false)));
    Ok(MovedLoop {
        curves,
        run_on,
        pinch: Some(cut.point),
    })
}

/// The run's `pieces` after the loop's `curves` so far, those that carry a moved edge on noted in
/// `run_on` ([`MovedLoop::run_on`]).
fn take_run(
    curves: &mut Vec<(NewCurve, bool)>,
    run_on: &mut Vec<(EdgeId, usize)>,
    pieces: Vec<Piece>,
) {
    for (of, c) in pieces {
        if c.from.is_none() {
            run_on.push((of, curves.len()));
        }
        curves.push((c, true));
    }
}

/// The loop with its run of picked uses `at` to `at + m` moved (module docs).
fn moved_loop(k: &Kernel, g: &Ground, uses: &[Use], at: usize, m: usize) -> Result<MovedLoop> {
    let past = || too_far(ExtendRefusal::PastFarSide);
    let n = uses.len();
    let from_run = || uses.iter().cycle().skip(at).take(n);
    // told before an edge is moved, as a corner within one is: at no distance would it build
    if parts_a_curve(k, (&g.surf, &g.dom), g.plane, uses, (at, m), g.tol)? {
        return Err(unsupported(
            "it is one piece of a curve kept in several edges, which only move together: pick the others too",
        ));
    }
    let mut run = from_run()
        .take(m)
        .map(|u| {
            no_corner(k, &u.curve, &u.interval, n == 1, g.distance, g.tol)?;
            moved_edge(k, g, u)
        })
        .collect::<Result<Vec<Moved>>>()?;
    let round: Vec<Use> = from_run().skip(m).cloned().collect();
    if n == 1 {
        // a closed edge: no neighbours, the moved edge alone
        let Some(moved) = run.pop() else {
            return Err(SolidError::invalid_input(OP, "no edges to move"));
        };
        return Ok(MovedLoop {
            curves: vec![(
                NewCurve {
                    from: Some(moved.picked.edge),
                    orientation: moved.picked.orientation(),
                    curve: moved.curve,
                },
                true,
            )],
            run_on: Vec::new(),
            pinch: None,
        });
    }
    // the corners between the run's own edges, and at its two ends: with each other where the
    // whole loop moves, else with the loop round from it
    let mut later: Vec<MovedEnd> = Vec::new();
    let mut ends: Vec<MovedEnd> = Vec::new();
    for w in run.windows(2) {
        let [a, b] = w else { continue };
        let (end, start) = joint(k, g, a, b)?;
        ends.push(end);
        later.push(start);
    }
    let (Some(first), Some(last)) = (run.first(), run.last()) else {
        return Err(SolidError::invalid_input(OP, "no edges to move"));
    };
    let closed = (first.picked.start(k)? - last.picked.end(k)?).length() <= g.tol;
    if closed && !g.plane && !round.is_empty() {
        let seam = seam_uses(&round);
        if !seam.is_empty() {
            return round_a_seam(k, g, run, (later, ends), &round, &seam);
        }
    }
    let mut sides = None;
    let mut starts: Vec<MovedEnd> = Vec::new();
    let mut pinch = None;
    if round.is_empty() {
        let (end, start) = joint(k, g, last, first)?;
        ends.push(end);
        starts.push(start);
    } else {
        let c0 = run_end(k, g, &round, first, 0)?.ok_or_else(past)?;
        let c1 = run_end(k, g, &round, last, 1)?.ok_or_else(past)?;
        // the walks crossed: nothing of the loop between them
        if c1.neighbour > c0.neighbour {
            return Err(past());
        }
        // a seam (an edge the loop runs along twice) is cut at both its uses, at one point, or
        // not at all: cut at one, the other would run on past the cut
        let seam_at = |i: usize| {
            round.get(i).is_some_and(|u| {
                round
                    .iter()
                    .enumerate()
                    .any(|(j, w)| j != i && w.edge == u.edge)
            })
        };
        if seam_at(c0.neighbour) || seam_at(c1.neighbour) {
            let one = round.get(c0.neighbour).map(|u| u.edge)
                == round.get(c1.neighbour).map(|u| u.edge)
                && c0.neighbour != c1.neighbour;
            if !one || (c0.meets.point - c1.meets.point).length() > g.tol {
                return Err(unsupported(
                    "it ends on the seam where its surface closes on itself, and the edge on the other side of the seam stays",
                ));
            }
            pinch = Some(c0.meets.point);
        }
        let walked = round.get(c0.neighbour.saturating_add(1)..);
        stays_in(k, uses, &round, &c0, walked.unwrap_or_default(), g.tol)?;
        let walked = round.get(..c1.neighbour);
        stays_in(k, uses, &round, &c1, walked.unwrap_or_default(), g.tol)?;
        sides = Some((
            c0.neighbour,
            (c0.meets.point, c0.end),
            c1.neighbour,
            (c1.meets.point, c1.end),
        ));
        starts.push(c0.meets);
        ends.push(c1.meets);
    }
    starts.extend(later);
    let mut out: Vec<(NewCurve, bool)> = Vec::new();
    let mut after = Vec::new();
    if let Some((i0, before, i1, next)) = sides {
        // the edges kept whole: from the one after the edge met after the run round to the one
        // before the edge met before it
        for u in round.iter().take(i0).skip(i1.saturating_add(1)) {
            out.push((
                NewCurve {
                    from: Some(u.edge),
                    curve: u.curve.copy(k)?,
                    orientation: u.orientation(),
                },
                false,
            ));
        }
        let (Some(b), Some(a)) = (round.get(i0), round.get(i1)) else {
            return Err(SolidError::invalid_input(OP, "the edges met"));
        };
        // a neighbour only cut lies where it did
        let is_new = |e: &NewEnd| matches!(e.1, NeighbourEnd::Carried(_));
        let (new0, new1) = (is_new(&before), is_new(&next));
        if i0 == i1 {
            // one edge meets the run at both its ends (a hole of two edges)
            let left = kept(k, b, Some(next), Some(before), g.tol)?.ok_or_else(past)?;
            out.extend(left.into_iter().map(|c| (c, new0 || new1)));
        } else {
            let left = kept(k, b, None, Some(before), g.tol)?.ok_or_else(past)?;
            out.extend(left.into_iter().map(|c| (c, new0)));
            let left = kept(k, a, Some(next), None, g.tol)?.ok_or_else(past)?;
            after.extend(left.into_iter().map(|c| (c, new1)));
        }
    }
    let alone = run.len() == 1;
    let mut run_on = Vec::new();
    for ((m, start), end) in run.into_iter().zip(starts).zip(ends) {
        let made = between(k, m, start, end, alone && pinch.is_some(), g.tol)?.ok_or_else(past)?;
        take_run(&mut out, &mut run_on, made);
    }
    out.extend(after);
    Ok(MovedLoop {
        curves: out,
        run_on,
        pinch,
    })
}

/// Refuses, as past the far side, the moved hole `curves` where it holds one of `points` (one of
/// each other loop of the face): grown past it whole, without crossing it. Read against the face
/// the hole's loop bounds alone, on the same surface.
fn holds_none(
    k: &mut Kernel,
    g: &Ground,
    curves: &[(NewCurve, bool)],
    points: &[Point3],
) -> Result<()> {
    if points.is_empty() {
        return Ok(());
    }
    // the hole's loop runs the other way round the face the hole itself would be
    let turned = curves
        .iter()
        .rev()
        .map(|(c, _)| {
            Ok(NewCurve {
                from: c.from,
                curve: c.curve.copy(k)?,
                orientation: if c.orientation == OrientType::Same {
                    OrientType::Opposite
                } else {
                    OrientType::Same
                },
            })
        })
        .collect::<Result<Vec<NewCurve>>>()?;
    let mut inside = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    inside.set_tolerance(g.tol);
    let Built { face, .. } = build_into(
        k,
        &mut inside,
        Grown {
            surface: g.surf.clone(),
            domain: g.dom,
            counts: vec![turned.len()],
            curves: turned,
            run_on: Vec::new(),
            tol: g.tol,
        },
    )?;
    for p in points {
        if point_within_face_outline(k, &mut inside, face, *p, g.tol)?.is_some() {
            return Err(too_far(ExtendRefusal::PastFarSide));
        }
    }
    Ok(())
}

/// Face `f` of `b` with the edges `run`, which follow one another in one of its loops, moved
/// `way` by `distance` (module docs), one step of [`moved_trim`]; a distance too far refused as
/// `ExtendRefused`, naming none.
fn once(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    run: &[EdgeId],
    distance: f64,
    way: Way,
    proof: Proof,
) -> Result<TrimExtension> {
    let surf: Surface = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?
        .clone();
    let tol = b.tolerance();
    let dom = surf.natural_uv_domain_with_nurb(k)?;
    let plane = surf.reaches_past_trims();
    // the moved edges, the geodesics carrying them on and the cuts are found on the surface
    // continued as itself past every side of its box (a face that narrows inward from a side of its
    // box: the geodesic square to its edge at a corner leaves the box at once); the face is built
    // again on its own surface, which holds every cut (they lie on the face, or in its hole)
    let (on, on_dom) = if plane {
        (surf.clone(), dom)
    } else {
        let on = grown(
            k,
            &surf,
            &BoxSide::ALL,
            Continuity::Natural,
            GROWTH * distance,
        )?;
        let on_dom = on.natural_uv_domain_with_nurb(k)?;
        (on, on_dom)
    };
    let loops = loops_of(k, b, f)?;
    let place = run.first().and_then(|e| {
        loops
            .iter()
            .enumerate()
            .find_map(|(l, uses)| Some((l, uses.iter().position(|u| u.edge == *e)?)))
    });
    let Some((own, at)) = place else {
        return Err(SolidError::invalid_input(OP, "an edge not on the face"));
    };
    let uses = loops
        .get(own)
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without loops"))?;
    if run.len() > uses.len()
        || uses
            .iter()
            .cycle()
            .skip(at)
            .zip(run)
            .any(|(u, e)| u.edge != *e)
    {
        return Err(SolidError::invalid_input(
            OP,
            "edges that do not follow one another in a loop",
        ));
    }
    let hole = own >= fp2::outer_loops(b, f)?.len();
    let old_same = match fp2::upward_faceuse(b, f)? {
        Some(fu) => b.faceuse(fu)?.orientation == OrientType::Same,
        None => true,
    };
    let mut size = distance;
    for u in uses {
        size += u.curve.length(k, &u.interval, tol)?;
    }
    let g = Ground {
        surf,
        dom,
        on,
        on_dom,
        plane,
        left: winds_left(k, b, f, old_same)?,
        way,
        distance,
        size,
        tol,
        proof,
    };
    let new_loop = moved_loop(k, &g, uses, at, run.len())?;
    let others: Vec<&Use> = loops
        .iter()
        .enumerate()
        .filter(|(l, _)| *l != own)
        .flat_map(|(_, l)| l)
        .collect();
    crosses_nothing(k, &new_loop, &others, tol)?;
    let MovedLoop {
        curves: new_loop,
        run_on: carrying,
        ..
    } = new_loop;
    // a point of each other loop: one the moved loop passes whole without crossing lies outside
    // the face's new outline, or in the grown hole
    let points = loops
        .iter()
        .enumerate()
        .filter(|(l, _)| *l != own)
        .filter_map(|(_, l)| l.first().map(|u| u.start(k)))
        .collect::<Result<Vec<Point3>>>()?;
    if hole && way == Way::IntoFace {
        holds_none(k, &g, &new_loop, &points)?;
    }

    let mut new_loop = Some(new_loop);
    let mut counts = Vec::new();
    let mut curves: Vec<NewCurve> = Vec::new();
    let mut run_on: Vec<(EdgeId, usize)> = Vec::new();
    for (l, uses) in loops.into_iter().enumerate() {
        if l == own {
            let before = curves.len();
            run_on.extend(carrying.iter().map(|(of, at)| (*of, before + at)));
            let moved = new_loop.take().unwrap_or_default();
            counts.push(moved.len());
            curves.extend(moved.into_iter().map(|(c, _)| c));
            continue;
        }
        counts.push(uses.len());
        curves.extend(uses.into_iter().map(|u| NewCurve {
            from: Some(u.edge),
            orientation: u.orientation(),
            curve: u.curve,
        }));
    }
    let mut nb = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    nb.set_tolerance(tol);
    let Built {
        face,
        edges,
        added,
        run_on,
    } = build_into(
        k,
        &mut nb,
        Grown {
            surface: g.surf,
            domain: g.dom,
            counts,
            curves,
            run_on,
            tol,
        },
    )?;
    if !hole {
        // the new curves cross no hole (refused above), so a hole lies wholly inside the face's
        // new outer loop or wholly in the part pulled back past: there the pull-back reaches past
        // the face's far side, as where it crosses one
        for p in points {
            if point_within_face_outline(k, &mut nb, face, p, tol)?.is_none() {
                return Err(too_far(ExtendRefusal::PastFarSide));
            }
        }
    }
    // built facing the surface's normal (`build_into`): turned over where the old face did not
    if !old_same {
        face_p1::turn_over(k, &mut nb, face)?;
        nb.refresh_cached_topology();
    }
    let check = check_brep_with_keys(k, &mut nb, CheckLevel::Level2, &notify_ref)?;
    if !check.is_valid() {
        // the crossings that make a distance too far are refused above, from the geometry
        return Err(unsupported("the moved trim is not valid"));
    }
    Ok(TrimExtension {
        brep: nb,
        face,
        edges,
        added,
        run_on,
    })
}

#[cfg(test)]
mod tests;
