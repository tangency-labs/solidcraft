//! A face pulled back from one or more of its edges by a distance across its surface
//! ([`shrink_trim`]): the inverse of [`super::extend_trim`] and [`super::curved`]'s growth.
//!
//! Not upstream. The same measure as the growth, turned inward:
//! - The picked edge moves `distance` into the face across the surface: on a plane to its
//!   in-plane offset ([`super::offset`]: a line's and an arc's exact, a spline's within a tenth
//!   of the tolerance; a straight edge exactly along its in-plane normal), on a curved surface to
//!   its geodesic offset ([`super::curved`]'s `offset_measured`), each point the end of the
//!   geodesic of length `distance` leaving the edge square to it, toward the face.
//! - The face is trimmed along the moved edge, keeping the side away from the picked one: each
//!   neighbouring edge is cut where it meets the moved edge, at the meeting nearest the vertex it
//!   shares with the picked edge (along the neighbour): the moved edge's end itself where it lies
//!   on the neighbour (a rectangle's side, a cylinder's arc); else where the moved edge crosses
//!   the neighbour (the face narrowing inward); else where the moved edge carried on past its end
//!   along the surface's geodesic leaving it along its own direction there crosses it (the face
//!   widening inward: the moved edge then carried on to the corner by a new edge, a line on a
//!   plane, lengthening a straight moved edge). Every other edge and every inner loop is kept;
//!   the surface is the face's own, unchanged (the trim only shrinks within it).
//! - Where the moved edge passes a neighbour shorter than the distance (a chamfer, a round at the
//!   corner), the edge beyond it is cut and the short one goes. An edge that leaves its corner
//!   away from the move (an inner corner: an L's) is never passed so: it would have to be carried
//!   on past the corner to meet the moved edge, which is not built yet, and cutting what the moved
//!   edge meets beyond it would take the part of the face beside it away. Each corner the walk
//!   round the loop reaches is judged ([`side_met`]), and such a one is refused; so is an edge
//!   the picked one runs on into smoothly that never meets the moved edge.
//! - An edge that is one piece of a curve kept in several edges (an ellipse's quarter, a spline's
//!   span) is refused ([`parts_a_curve`]): moved alone it would leave the rest of the curve behind.
//! - The face is built again from its loops' 3D curves on its own surface, facing the way it
//!   did, and checked valid.
//! - A closed edge on a face with a seam (the rim of a whole cylinder, of a cone, of any surface
//!   that closes on itself) moves whole: its loop comes to it along the seam and leaves it along
//!   the same seam, so both uses of the seam are cut where the moved edge crosses it
//!   ([`seam_met`]), and the moved edge starts and ends there. Its geodesics need not run along
//!   the seam (a rim cut at a slant), so that crossing is not always the end of the moved edge:
//!   the closed curve is then started at it instead ([`started_at`]).
//!
//! Too far, refused by its kind with the longest distance that builds ([`shrink_trim`]): the
//! moved edge passes a neighbour's far end (it reaches the face's far side), the neighbours meet
//! the moved edge the wrong way round (they meet each other first: a triangle's apex), or the
//! moved edge crosses the face's other edges or a hole, or passes a hole whole (the hole left
//! outside the face) are [`ExtendRefusal::PastFarSide`]; a plane edge's offset that turns over
//! or closes to nothing (an arc pulled back to or past its radius) is [`ExtendRefusal::Folds`];
//! one that crosses itself across a narrow part of the face (a neck no wider than twice the
//! distance, both its sides one edge) is [`ExtendRefusal::CrossesItself`]; a curved edge's
//! geodesic offset that folds over itself or leaves the surface keeps its own kind. A face rebuilt that is still not valid is not a distance too far: it is passed on. The
//! longest is the distance found by bisection on the same construction that builds, to the
//! body's tolerance or to a millionth of itself where that is coarser (the application names it to
//! the micrometre).
//!
//! Several edges of the face are pulled back one after another, in the order given, each
//! tracked through the previous step's edge map: a later edge's neighbour may be an earlier one's
//! moved edge (two sides of a square meeting at their moved corner).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::BTreeMap;

use crate::curve::curve::Curve;
use crate::curve::geodesic_offset::{geodesic_end, Side};
use crate::curve::line::Line;
use crate::error::curve::CurveFailure;
use crate::error::{native_failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::USE_DEFAULT;
use crate::intersect::api_intersectors::curve_crossings;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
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

use crossings::{crosses_nothing, folds_from, no_corner, MovedLoop};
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

/// Face `f` of `b` pulled back `distance` from each of its edges `edges` (on its outer loop),
/// one after another in that order, across its surface (module docs), as a new one-face body:
/// each old edge with the edge it is now (a picked edge's the moved edge, a neighbour's the cut
/// one) and the edges added where a moved edge is carried on to its neighbour. `b` is
/// unchanged.
///
/// # Errors
///
/// - `InvalidInput`: a distance not finite and positive, no edges, an edge given twice, an edge
///   not on the face's outer loop;
/// - `ExtendRefused` for a distance too far for the face, with the longest distance that builds
///   where one does (past the body's tolerance): [`ExtendRefusal::PastFarSide`] where a moved
///   edge passes a neighbour's far end, the neighbours meet it the wrong way round, or it
///   crosses the face's other edges or a hole or passes a hole whole; [`ExtendRefusal::Folds`]
///   where a plane edge's offset turns over or closes to nothing;
///   [`ExtendRefusal::CrossesItself`] where the moved edge does, across a narrow part of the
///   face; [`ExtendRefusal::Folds`] or [`ExtendRefusal::LeavesSurface`] where a curved edge's
///   geodesic offset folds over itself or leaves the surface;
/// - `Unsupported`: a vertex loop, an outer loop of two edges, an edge the outer loop runs along
///   twice (a seam), a face whose outer loop does not run round it counter-clockwise about its
///   normal, an edge curve that cannot be offset, a picked edge with a corner within it (or where
///   it closes, the loop's only edge), a picked edge that is one piece of a curve kept in several
///   edges ([`parts_a_curve`]), an inner corner at the moved edge's end or a smooth one
///   whose next edge never meets it ([`side_met`]), a next edge whose first meeting with the moved
///   one was not found ([`runs_past`]; the search for the longest distance takes such a distance for
///   one that does not build, so it can name a shorter one than the longest, or none), a closed edge
///   that turns at the seam of its surface, an edge that ends on the seam with the face going on
///   beside it, a face rebuilt that is not valid for any other reason;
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
    // told before any is moved: an edge a step before cut away is one too far, not a wrong one
    let loops = loops_of(k, b, f)?;
    let on_outer = |e: &EdgeId| {
        loops
            .first()
            .is_some_and(|l| l.iter().any(|u| u.edge == *e))
    };
    if !edges.iter().all(on_outer) {
        return Err(SolidError::invalid_input(
            OP,
            "an edge not on the face's outer loop",
        ));
    }
    let (refusal, bound) = match all_edges(k, b, f, edges, distance, Proof::Now)? {
        Ok(made) => return Ok(made),
        Err(too_far) => too_far,
    };
    // the longest that builds: bisected on the same construction, to the body's tolerance; the
    // bracket's low end always one that built (none past the tolerance names none)
    let tol = b.tolerance();
    // to the body's tolerance, or a millionth of the distance where that is coarser (the note
    // names the distance to the micrometre): about 20 constructions, and one more for each time
    // the distance asked is twice too long
    let (mut lo, mut hi) = (0.0_f64, bound.unwrap_or(distance).min(distance));
    // whether a distance builds, and where not, the one from which on none does: itself, or a
    // shorter one its refusal knows from the geometry. A distance whose construction fails does
    // not build (a face left narrower than the kernel's shortest edge fails its validity check);
    // a stop (a cancellation, fuel run out) or a port defect is passed on ([`native_failure`])
    let fails_from = |k: &mut Kernel, at: f64, proof: Proof| -> Result<Option<f64>> {
        let made = native_failure(all_edges(k, b, f, edges, at, proof))?;
        Ok(match made {
            Some(Ok(_)) => None,
            Some(Err((_, Some(from)))) => Some(from.min(at)),
            _ => Some(at),
        })
    };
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
            match fails_from(k, at, proof)? {
                None => lo = at,
                Some(from) => hi = from,
            }
        }
        if proof == Proof::Now || lo <= tol || fails_from(k, lo, Proof::Now)?.is_none() {
            break;
        }
        (lo, hi) = (0.0, lo);
    }
    Err(SolidError::ExtendRefused {
        operation: OP,
        refusal,
        distance: (lo > tol).then_some(lo),
    })
}

/// [`shrink_trim`] at `distance`, a distance too far told by its kind (`Ok(Err(_))`), with the one
/// it is too far from on where the first edge's own step knows it: the edges after it are cut by
/// how far it moved, so what one of theirs knows holds at this distance alone.
fn all_edges(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    edges: &[EdgeId],
    distance: f64,
    proof: Proof,
) -> Result<std::result::Result<TrimExtension, TooFar>> {
    // each original edge and the edge it is now, the edges added so far, and those of them that
    // carry a moved edge on, each after the original one
    let mut now: BTreeMap<EdgeId, EdgeId> = BTreeMap::new();
    let mut added: Vec<EdgeId> = Vec::new();
    let mut run_on: Vec<(EdgeId, EdgeId)> = Vec::new();
    let mut made: Option<TrimExtension> = None;
    for &e in edges {
        let (from, face, picked) = match &made {
            None => (b, f, e),
            Some(m) => {
                let Some(&cur) = now.get(&e) else {
                    // an edge an earlier step cut away entirely is refused there, as too far
                    return Ok(Err((ExtendRefusal::PastFarSide, None)));
                };
                (&m.brep, m.face, cur)
            }
        };
        let step = match once(k, from, face, picked, distance, proof) {
            Ok(step) => step,
            Err(SolidError::ExtendRefused {
                refusal, distance, ..
            }) => return Ok(Err((refusal, distance.filter(|_| made.is_none())))),
            Err(e) => return Err(e),
        };
        let map: BTreeMap<EdgeId, EdgeId> = step.edges.iter().copied().collect();
        if made.is_none() {
            now = step.edges.iter().copied().collect();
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
        run_on.extend(step.run_on.iter().map(|(_, c)| (e, *c)));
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

/// The meetings of `a` and `b` within `tol` (the body's tolerance: curves farther apart than it
/// do not meet in the body, whatever the intersector's own default): each point with its
/// parameters on `a` and on `b`; none where they do not meet.
fn meetings(k: &Kernel, a: &Curve, b: &Curve, tol: f64) -> Result<Vec<(Point3, f64, f64)>> {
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
fn soonest(found: &[(Point3, f64, f64)], at: (Point3, f64, f64), tol: f64) -> (Point3, f64, f64) {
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
/// length asked, from one neighbour to the next. `None` where none meets it past the
/// tolerance from its far end: the moved edge passes it.
fn cut(
    k: &Kernel,
    nb: &Use,
    before: bool,
    moved: &Curve,
    (end, end_t): (Point3, f64),
    carried: &mut Option<(Curve, f64)>,
    carry: impl Fn(f64) -> Result<Curve>,
    reaches: &[f64],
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
    let keeps =
        |p: Point3, t: f64| (p - far_point).length() > tol && (t - far) * (shared - far) > 0.0;
    let dropped = nb.curve.drop_point(
        k,
        &nb.interval,
        end,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    if dropped.success && dropped.distance <= tol {
        return Ok(keeps(end, dropped.parameter).then_some(Cut {
            point: end,
            on_neighbour: dropped.parameter,
            on_moved: Some(end_t),
            added: None,
        }));
    }
    // the meeting nearest the shared vertex along the neighbour
    let nearest = |found: &[(Point3, f64, f64)]| {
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

/// The neighbour `nb` kept from its far end to `cut` (at its parameter `t` there): a straight one
/// as a segment, any other its own curve trimmed; the old edge it is.
fn kept(k: &Kernel, nb: &Use, before: bool, at: Point3, t: f64, tol: f64) -> Result<NewCurve> {
    if is_straight(&nb.curve, tol)? {
        let mut c = if before {
            segment(nb.start(k)?, at)?
        } else {
            segment(at, nb.end(k)?)?
        };
        c.from = Some(nb.edge);
        return Ok(c);
    }
    let shared = shared_end(nb, before);
    let far = if shared == nb.interval.max() {
        nb.interval.min()
    } else {
        nb.interval.max()
    };
    let mut curve = nb.curve.copy(k)?;
    let mut ivl = Extent1d::from_raw(far.min(t), far.max(t));
    curve.trim(k, &mut ivl, TrimMode::Silent)?;
    Ok(NewCurve {
        from: Some(nb.edge),
        curve,
        orientation: nb.orientation(),
    })
}

/// The edge `u` kept as it is.
fn whole(k: &Kernel, u: &Use) -> Result<NewCurve> {
    Ok(NewCurve {
        from: Some(u.edge),
        curve: u.curve.copy(k)?,
        orientation: u.orientation(),
    })
}

/// The cosine of the angle between an edge and the way its corner moves within which the picked
/// edge runs on smoothly into it: carried on at a shallower angle it would run [`super::REACH`]
/// times the distance or more before it met the moved edge.
const SMOOTH: f64 = 1.0 / super::REACH;

/// The cosine of that angle within which an edge that leaves the line of the picked one by no
/// more than the tolerance runs straight on along it ([`bends_along`]).
const STRAIGHT_ON: f64 = 1e-6;

/// What one side of the moved edge meets, walking round the loop away from the picked edge
/// ([`side_met`]).
enum Met {
    /// The edge at this place of the walk's loop, cut there.
    Cut(usize, Box<Cut>),
    /// The corner before the edge at this place, which leaves it away from the move: an inner one.
    Inner(usize),
}

impl Met {
    fn at(&self) -> usize {
        match self {
            Met::Cut(i, _) | Met::Inner(i) => *i,
        }
    }
}

/// Which way the neighbour `nb`, which the picked edge runs on smoothly into at the vertex `v`
/// they share, bends between there and its parameter `to`: `Some(true)` the way the picked edge
/// moves, `step`, `Some(false)` away from it. The first of a few points of it, nearest `v` first,
/// off the line across `step` by more than the tolerance says; where none is (the start of a
/// round, split off short), the way it runs at `to`. One that these say goes the edge's way, but
/// that swings away between them first, bends away ([`swings_away`]; `along` is the cosine of the
/// angle between `step` and the way it leaves `v`). `None` for one that runs straight on.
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
    for s in [0.0625, 0.125, 0.25, 0.5, 0.75, 1.0] {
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

/// The unit direction from `w` to the nearest of the moved edge `moved` and the piece it is
/// `carried` on by: the way the edge moves at `w`. `None` where `w` lies on it.
fn way_to(
    k: &Kernel,
    moved: &Curve,
    carried: Option<&Curve>,
    w: Point3,
    tol: f64,
) -> Result<Option<Vec3>> {
    let mut best: Option<Vec3> = None;
    for c in std::iter::once(moved).chain(carried) {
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
            if best.is_none_or(|b| to.length() < b.length()) {
                best = Some(to);
            }
        }
    }
    Ok(match best {
        Some(to) if to.length() > tol => to.unitize().ok(),
        _ => None,
    })
}

/// Whether the edge `u`, passed by the moved edge without meeting it, turns back on its way to its
/// far end `w`, where the edge moves along `step`: part of it lies farther that way than `w` (a
/// round groove). Enclosed ([`rises_past`]).
fn turns_back(k: &Kernel, u: &Use, w: Point3, step: Vec3, tol: f64) -> Result<bool> {
    Ok(!is_straight(&u.curve, tol)? && rises_past(k, &u.curve, &u.interval, (w, step), tol)?)
}

/// Whether the edge `u` dips on the way from the corner the walk reaches it at to its parameter
/// `to` ([`comes_back`]): it goes the way a straight edge on a plane moves, `step`, from the picked
/// edge's vertex `v`, and comes back. The moved edge meets the dip on its way, and what lies past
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

/// What the moved edge `moved`, whose end `end` (its parameter `end_t`) the picked edge's vertex
/// `v` moved to, meets walking round the loop from the picked edge, `round` (the edge after it
/// first), `before` it or after. `step` is the unit direction the edge leaves `v` along in the
/// surface: far round a curved face the chord to its end points elsewhere. Each corner the walk
/// reaches is judged as the picked edge's own is: an edge that leaves it away from the move is an
/// inner corner's; one the moved edge meets is cut there; one passed (shorter than the distance:
/// a chamfer, a round at the corner, a groove's side) goes. `None` where it
/// meets none, or passes an edge that itself turns back (a groove's round bottom: a far side,
/// which the edge can be pulled back up to), or, for a `straight` one on a plane, one that
/// [`dips`] before the moved edge meets it. `carry` makes the piece the moved edge is carried on
/// by, of a length of `reaches` ([`cut`]) of the length walked, the neighbour's with it: no point
/// of the neighbour lies farther along the surface from the moved edge's end than that and the
/// distance the end moved. A corner past a short edge is read by the chord to the moved edge
/// ([`way_to`]), so past half a turn of a curved face it can be misread.
fn side_met(
    k: &Kernel,
    round: &[Use],
    before: bool,
    (v, step): (Point3, Vec3),
    (moved, straight): (&Curve, bool),
    (end, end_t): (Point3, f64),
    carry: impl Fn(f64) -> Result<Curve>,
    reaches: impl Fn(f64) -> Vec<f64>,
    tol: f64,
) -> Result<Option<Met>> {
    let mut carried: Option<(Curve, f64)> = None;
    let mut walked = 0.0;
    let walk: Vec<(usize, &Use)> = if before {
        round.iter().enumerate().rev().collect()
    } else {
        round.iter().enumerate().collect()
    };
    for (passed, (i, u)) in walk.into_iter().enumerate() {
        // the corner the walk reaches it at, the way it leaves it, and the way the edge moves
        let (w, leaving) = if before {
            (u.end(k)?, -u.direction(k, true)?)
        } else {
            (u.start(k)?, u.direction(k, false)?)
        };
        let way = if passed == 0 {
            Some(step)
        } else {
            way_to(k, moved, carried.as_ref().map(|(c, _)| c), w, tol)?
        };
        let along = way.map_or(0.0, |step| leaving.dot(step));
        if along < -SMOOTH {
            return Ok(Some(Met::Inner(i)));
        }
        walked += u.curve.length(k, &u.interval, tol)?;
        let found = cut(
            k,
            u,
            before,
            moved,
            (end, end_t),
            &mut carried,
            &carry,
            &reaches(walked),
            tol,
        )?;
        let far = shared_end(u, !before);
        let to = found.as_ref().map_or(far, |c| c.on_neighbour);
        if straight && runs_past(k, u, before, to, (end, step), tol)? {
            return Err(unsupported(NOT_MET));
        }
        // a neighbour the picked edge runs on smoothly into is met, or passed, only where it
        // bends the way the edge moves: up to the cut, or all of it
        if passed == 0
            && along <= SMOOTH
            && bends_along(k, u, before, to, (v, step), along, tol)? != Some(true)
        {
            return Err(unsupported(
                "it runs on smoothly into the edge next to it, which never meets the moved edge",
            ));
        }
        if straight && dips(k, u, before, to, (v, step), passed > 0, tol)? {
            return Ok(None);
        }
        if let Some(c) = found {
            return Ok(Some(Met::Cut(i, Box::new(c))));
        }
        let far = if before { u.start(k)? } else { u.end(k)? };
        if let Some(step) = way_to(k, moved, carried.as_ref().map(|(c, _)| c), far, tol)? {
            if turns_back(k, u, far, step, tol)? {
                return Ok(None);
            }
        }
    }
    Ok(None)
}

/// The places in `round` (the loop from the edge after a picked closed edge round to the one
/// before it) of the two uses of each edge the loop comes to the closed edge along and leaves it
/// along again, from the closed edge on: the seam of a surface that closes on itself. Empty where
/// the edges either side of the picked one are not one edge.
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

/// Where a closed moved edge cuts the seam it runs round to again.
struct SeamCut {
    /// The two uses of the seam edge cut ([`seam_uses`]): the one after the picked edge in the
    /// loop, and the one before it.
    uses: (usize, usize),
    point: Point3,
    /// The parameter on the seam edge.
    on_seam: f64,
    /// The parameter on the moved edge; `None` at the end it closes at.
    on_moved: Option<f64>,
}

/// Where the closed moved edge `moved`, which closes at `end`, cuts the seam `uses` of the loop
/// `round`: of all its crossings the farthest along the seam from the picked edge, since the seam
/// bounds nothing, and what is left of it has to lie on the face that is left, clear of the moved
/// edge. The seam's edges are looked at from the far one back; the ones passed (shorter than the
/// distance) are dropped. `None` where it crosses none, or only at the far end within the
/// tolerance: the edge has moved past the seam.
fn seam_met(
    k: &Kernel,
    round: &[Use],
    uses: &[(usize, usize)],
    moved: &Curve,
    end: Point3,
    tol: f64,
) -> Result<Option<SeamCut>> {
    for &(i, j) in uses.iter().rev() {
        let Some(u) = round.get(i) else { continue };
        let near = shared_end(u, false);
        let far = u.end(k)?;
        let mut found: Vec<(Point3, f64, Option<f64>)> = meetings(k, &u.curve, moved, tol)?
            .into_iter()
            .map(|(p, t, on)| (p, t, Some(on)))
            .collect();
        // the moved edge's own end lies on the seam where its geodesic runs along it: the crossing
        // is that end, not a parameter within the tolerance of it
        let foot = u.curve.drop_point(
            k,
            &u.interval,
            end,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        if foot.success && foot.distance <= tol {
            found.retain(|(p, ..)| (*p - end).length() > 2.0 * tol);
            found.push((end, foot.parameter, None));
        }
        let farthest = found
            .into_iter()
            .max_by(|a, b| (a.1 - near).abs().total_cmp(&(b.1 - near).abs()));
        if let Some((point, on_seam, on_moved)) = farthest {
            return Ok(((point - far).length() > tol).then_some(SeamCut {
                uses: (i, j),
                point,
                on_seam,
                on_moved,
            }));
        }
    }
    Ok(None)
}

/// The outer loop of the face whose closed edge `picked` moved to `moved` on a face with a seam
/// (module docs): `round` the loop from the edge after it round to the one before it, `seam` the
/// uses of the seam in it ([`seam_uses`]). The seam is cut at both its uses where the moved edge
/// crosses it, and the edges between them are kept whole: that the moved edge crosses none of them
/// is left to [`crosses_nothing`].
fn moved_round_a_seam(
    k: &Kernel,
    picked: &Use,
    round: &[Use],
    seam: &[(usize, usize)],
    moved: Curve,
    [start, end]: [Point3; 2],
    tol: f64,
) -> Result<MovedLoop> {
    // each end is its own geodesic's: where the edge turns at the seam they part
    if (end - start).length() > tol {
        return Err(unsupported(
            "it closes on itself with a corner on the seam of its surface",
        ));
    }
    let Some(cut) = seam_met(k, round, seam, &moved, start, tol)? else {
        return Err(too_far(ExtendRefusal::PastFarSide));
    };
    let (after, before) = cut.uses;
    let (Some(first), Some(last)) = (round.get(after), round.get(before)) else {
        return Err(SolidError::invalid_input(OP, "the seam cut"));
    };
    let curve = match cut.on_moved {
        Some(t) => started_at(k, &moved, t)?,
        None => moved,
    };
    let mut curves: Vec<(NewCurve, bool)> = Vec::new();
    for u in round.iter().take(before).skip(after + 1) {
        curves.push((whole(k, u)?, false));
    }
    let left = kept(k, last, true, cut.point, cut.on_seam, tol)?;
    curves.push((left, false));
    let moved = NewCurve {
        from: Some(picked.edge),
        curve,
        orientation: picked.orientation(),
    };
    curves.push((moved, true));
    let left = kept(k, first, false, cut.point, cut.on_seam, tol)?;
    curves.push((left, false));
    Ok(MovedLoop {
        curves,
        pinch: Some(cut.point),
    })
}

/// The closed curve `c` started at its parameter `at` instead: the same points, run from there
/// through its old start round to there again (a conic as its B-spline).
fn started_at(k: &Kernel, c: &Curve, at: f64) -> Result<Curve> {
    let ivl = c.natural_interval();
    let mut pieces: Vec<BSplineCurve> = Vec::new();
    for (a, z) in [(at, ivl.max()), (ivl.min(), at)] {
        let mut piece = c.copy(k)?;
        let mut span = Extent1d::from_raw(a, z);
        piece.trim(k, &mut span, TrimMode::Silent)?;
        let part = piece
            .bspline_part(k)?
            .ok_or_else(|| unsupported("a closed edge whose offset has no B-spline form"))?;
        pieces.push(part.into_owned());
    }
    Ok(Curve::from(BSplineCurve::create_by_joining(
        &mut pieces,
        None,
    )?))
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

/// Face `f` of `b` pulled back `distance` from its edge `e` (module docs), one step of
/// [`shrink_trim`]; a distance too far refused as `ExtendRefused`, naming none.
fn once(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    distance: f64,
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
    // the moved edge, the geodesics carrying it on and the cuts are found on the surface continued
    // as itself past every side of its box (a face that narrows inward from a side of its box: the
    // geodesic square to its edge at a corner leaves the box at once); the face is built again on
    // its own surface, which holds every cut (they lie on the face)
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
    let outer = loops
        .first()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without loops"))?;
    let Some(at) = outer.iter().position(|u| u.edge == e) else {
        return Err(SolidError::invalid_input(
            OP,
            "an edge not on the face's outer loop",
        ));
    };
    if outer.iter().filter(|u| u.edge == e).count() > 1 {
        return Err(unsupported(
            "an edge the outer loop runs along twice (a seam): the face lies on both its sides",
        ));
    }
    let n = outer.len();
    if n == 2 {
        return Err(unsupported("an outer loop of two edges"));
    }
    let picked = outer
        .get(at)
        .cloned()
        .ok_or_else(|| SolidError::invalid_input(OP, "the picked edge"))?;
    let old_same = match fp2::upward_faceuse(b, f)? {
        Some(fu) => b.faceuse(fu)?.orientation == OrientType::Same,
        None => true,
    };
    // the face lies to its outer loop's left about the surface's normal where the loop winds
    // counter-clockwise about it; inward is to the left of the picked curve's own direction where
    // the face lies to the loop's left and the loop runs along the curve (or neither)
    let left = winds_left(k, b, f, old_same)?;
    let inward_left = left == picked.same;
    let middle = picked
        .curve
        .evaluate_point(k, picked.interval.evaluate(0.5))?;
    let normal = normal_at(k, &surf, &dom, middle)?;
    let straight = plane && is_straight(&picked.curve, tol)?;
    no_corner(k, &picked.curve, &picked.interval, n == 1, distance, tol)?;
    // told before the edge is moved, as a corner is: at no distance would it build
    if parts_a_curve(k, (&surf, &dom), plane, outer, (at, 1), tol)? {
        return Err(unsupported(
            "it is one piece of a curve kept in several edges, which would have to move together",
        ));
    }
    let (v0, v1) = (picked.start(k)?, picked.end(k)?);

    // the face's size: no corner lies farther from the moved edge's end along its continuation
    let mut size = distance;
    for u in outer {
        size += (u.end(k)? - u.start(k)?).length();
    }

    // the moved edge over the picked curve's own parameters (a straight one exactly: its ends
    // moved along the in-plane normal), its loop start and end with their parameters, and the
    // directions it runs on past them (away from it)
    let (t_start, t_end) = if picked.same {
        (picked.interval.min(), picked.interval.max())
    } else {
        (picked.interval.max(), picked.interval.min())
    };
    // about the continued surface's normal, which may face the other way from the face's own
    let flip = !plane && normal_at(k, &on, &on_dom, middle)?.dot(normal) < 0.0;
    let side = if inward_left == flip {
        Side::Right
    } else {
        Side::Left
    };
    let (moved, m0, m1, away0, away1) = if straight {
        let run = (v1 - v0)
            .unitize()
            .map_err(|_| unsupported("an edge of no length"))?;
        // left of the run about the normal: n x run
        let left_of_run = normal.cross(run);
        let inward = if left { left_of_run } else { -left_of_run };
        let (p, q) = (v0 + inward * distance, v1 + inward * distance);
        // its line, far enough both ways to meet the neighbours wherever they lie in the face
        // (the moved edge is then the segment between the cuts, exactly); on the curve's own
        // direction
        let (a, z) = (p - run * size, q + run * size);
        let (a, z) = if picked.same { (a, z) } else { (z, a) };
        let c = Curve::from(create_line_segment(a, z)?);
        (c, p, q, -run, run)
    } else if plane {
        // pulled back past its radius of curvature on the face's side the offset turns over without
        // failing (an arc's is then the arc through its centre on the other side, a full circle's
        // a smaller circle running the other way; a spline's folds in part, between two cusps):
        // the fold the geodesic offset tells on a curved face
        if let Some(from) = folds_from(
            k,
            &picked.curve,
            &picked.interval,
            normal,
            inward_left,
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
        let toward = if inward_left { -normal } else { normal };
        // an arc or spline pulled back past its radius of curvature folds (its offset turns
        // over or closes to nothing): too far, as on a curved surface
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
        let (c, _) = offset_measured(
            k,
            &on,
            &on_dom,
            &picked.curve,
            &picked.interval,
            distance,
            side,
            tol,
            proof,
        )?;
        let end = |t: f64| {
            geodesic_end(k, &on, &on_dom, &picked.curve, t, distance, side, 0.1 * tol)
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
    let carry = |from: Point3, along: Vec3, reach: f64| -> Result<Curve> {
        if plane {
            // (on its own length, as a geodesic is: its parameters are read as lengths)
            let to = from + along * reach;
            let long = Extent1d::from_raw(0.0, reach);
            Line::create_line_segment(3, from, to, Some(&long)).map(Curve::from)
        } else {
            geodesic_carried(k, &on, &on_dom, from, along, reach, tol)
        }
    };
    let long = |walked: f64| {
        if plane {
            vec![size]
        } else {
            reaches(GROWTH * distance, GROWTH * distance + walked)
        }
    };

    // the loop from the edge after the picked one round to the one before it, and the seam a closed
    // edge is joined to it by
    let round: Vec<Use> = outer
        .iter()
        .cycle()
        .skip(at + 1)
        .take(n - 1)
        .cloned()
        .collect();
    let seam = if (v1 - v0).length() <= tol {
        seam_uses(&round)
    } else {
        Vec::new()
    };
    let new_loop = if n == 1 {
        // a closed edge: no neighbours, the moved edge alone
        let moved = NewCurve {
            from: Some(e),
            curve: moved,
            orientation: picked.orientation(),
        };
        MovedLoop {
            curves: vec![(moved, true)],
            pinch: None,
        }
    } else if !seam.is_empty() {
        moved_round_a_seam(k, &picked, &round, &seam, moved, [m0, m1], tol)?
    } else {
        // each side cut on the first edge the moved edge meets, walking round the loop away
        // from the picked edge: its neighbour, or past a neighbour shorter than the distance (a
        // chamfer or a round at the corner) the edge beyond, the edges passed dropped
        // the way each end of the edge leaves its corner: into the face, square to the edge
        let inward = |v: Point3, at_end: bool| -> Result<Vec3> {
            let to_left = normal_at(k, &surf, &dom, v)?.cross(picked.direction(k, at_end)?);
            Ok(if left { to_left } else { -to_left })
        };
        let first = side_met(
            k,
            &round,
            true,
            (v0, inward(v0, false)?),
            (&moved, straight),
            (m0, mt0),
            |reach| carry(m0, away0, reach),
            long,
            tol,
        )?;
        let last = side_met(
            k,
            &round,
            false,
            (v1, inward(v1, true)?),
            (&moved, straight),
            (m1, mt1),
            |reach| carry(m1, away1, reach),
            long,
            tol,
        )?;
        // both sides cut on one edge, or the walks crossed: nothing of the face between them
        let (first, last) = match (first, last) {
            (Some(first), Some(last)) if last.at() < first.at() => (first, last),
            _ => return Err(too_far(ExtendRefusal::PastFarSide)),
        };
        let (Met::Cut(i0, c0), Met::Cut(i1, c1)) = (first, last) else {
            return Err(unsupported(
                "it ends at or passes an inner corner, where an edge leaves away from the move and would have to be lengthened to meet the moved edge",
            ));
        };
        let (c0, c1) = (*c0, *c1);
        let (Some(before), Some(after)) = (round.get(i0).cloned(), round.get(i1).cloned()) else {
            return Err(SolidError::invalid_input(OP, "the edges cut"));
        };
        // a seam (an edge the loop runs along twice) is cut at both its uses or not at all: cut at
        // one, the other would run on past the cut
        let is_seam = |i: &Use| round.iter().filter(|u| u.edge == i.edge).count() > 1;
        let one_seam = before.edge == after.edge && (c1.point - c0.point).length() <= tol;
        if (is_seam(&before) || is_seam(&after)) && !one_seam {
            return Err(unsupported(
                "it ends on the seam where its surface closes on itself, and the edge on the other side of the seam stays",
            ));
        }
        // the cuts in the loop's order along the moved edge: the other way round, the
        // neighbours meet each other before the distance
        let (a, z) = (c0.on_moved.unwrap_or(mt0), c1.on_moved.unwrap_or(mt1));
        let sense = if picked.same { 1.0 } else { -1.0 };
        let ordered = if straight {
            // along the run (the long line's parameters are not the edge's)
            (c1.point - c0.point).dot(away1) > tol
        } else {
            (z - a) * sense > 0.0 && (one_seam || (c1.point - c0.point).length() > tol)
        };
        if !ordered {
            return Err(too_far(ExtendRefusal::PastFarSide));
        }
        let mut fresh: Vec<NewCurve> = Vec::new();
        if let Some(added) = c0.added.filter(|_| !straight) {
            // carried from the moved edge's start to the cut, run toward the moved edge
            fresh.push(NewCurve {
                from: None,
                curve: added,
                orientation: OrientType::Opposite,
            });
        }
        if straight {
            let mut c = segment(c0.point, c1.point)?;
            c.from = Some(e);
            fresh.push(c);
        } else {
            let mut piece = moved;
            let mut span = Extent1d::from_raw(a.min(z), a.max(z));
            piece.trim(k, &mut span, TrimMode::Silent)?;
            fresh.push(NewCurve {
                from: Some(e),
                curve: piece,
                orientation: picked.orientation(),
            });
        }
        if let Some(added) = c1.added.filter(|_| !straight) {
            fresh.push(NewCurve {
                from: None,
                curve: added,
                orientation: OrientType::Same,
            });
        }
        // the edges kept whole: from the one after the edge cut after the picked one round to
        // the one before the edge cut before it
        let mut curves: Vec<(NewCurve, bool)> = Vec::new();
        for u in round.iter().take(i0).skip(i1 + 1) {
            curves.push((whole(k, u)?, false));
        }
        let left = kept(k, &before, true, c0.point, c0.on_neighbour, tol)?;
        curves.push((left, false));
        curves.extend(fresh.into_iter().map(|c| (c, true)));
        let left = kept(k, &after, false, c1.point, c1.on_neighbour, tol)?;
        curves.push((left, false));
        MovedLoop {
            curves,
            pinch: one_seam.then_some(c0.point),
        }
    };
    // the moved edge crosses neither itself, nor an edge of the loop, nor a hole: where it does,
    // the pull-back reaches past the face's far side there (a neck, a notch, a hole)
    let inner: Vec<&Use> = loops.iter().skip(1).flatten().collect();
    crosses_nothing(k, &new_loop, &inner, tol)?;
    let mut curves: Vec<NewCurve> = new_loop.curves.into_iter().map(|(c, _)| c).collect();
    // every edge added carries the moved one on to a neighbour
    let run_on: Vec<(EdgeId, usize)> = (0..)
        .zip(&curves)
        .filter(|(_, c)| c.from.is_none())
        .map(|(at, _)| (e, at))
        .collect();
    let mut counts = vec![curves.len()];
    // a point of each hole: one the new curves pass whole lies outside the face's new outer loop
    let holes = loops
        .iter()
        .skip(1)
        .filter_map(|l| l.first().map(|u| u.start(k)))
        .collect::<Result<Vec<Point3>>>()?;
    for l in loops.into_iter().skip(1) {
        counts.push(l.len());
        for u in l {
            curves.push(NewCurve {
                from: Some(u.edge),
                orientation: u.orientation(),
                curve: u.curve,
            });
        }
    }
    let g = Grown {
        surface: surf,
        domain: dom,
        counts,
        curves,
        run_on,
        tol,
    };
    let mut nb = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    nb.set_tolerance(tol);
    let Built {
        face,
        edges,
        added,
        run_on,
    } = build_into(k, &mut nb, g)?;
    // the new curves cross no hole (refused above), so a hole lies wholly inside the face's new
    // outer loop or wholly in the part pulled back past: there the pull-back reaches past the
    // face's far side, as where it crosses one
    for p in holes {
        if point_within_face_outline(k, &mut nb, face, p, tol)?.is_none() {
            return Err(too_far(ExtendRefusal::PastFarSide));
        }
    }
    // built facing the surface's normal (`build_into`): turned over where the old face did not
    if !old_same {
        face_p1::turn_over(k, &mut nb, face)?;
        nb.refresh_cached_topology();
    }
    let check = check_brep_with_keys(k, &mut nb, CheckLevel::Level2, &notify_ref)?;
    if !check.is_valid() {
        // the crossings that make a pull-back too far are refused above, from the geometry
        return Err(unsupported("the pulled-back trim is not valid"));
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
