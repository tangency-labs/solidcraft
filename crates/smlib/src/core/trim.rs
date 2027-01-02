//! Untrim and extend: the C API's `smlib_untrim_face` and `smlib_extend_sheet`.
//!
//! Untrim is solidcore-ops' ([`solidcore_ops::untrim::untrim_face`]): the face and the holes are
//! picked here as the capi's `smlib_untrim.cpp` picked them (the face nearest the point, the
//! inner loop nearest each hole point), and ops restores the face towards its surface.
//!
//! Extend is solidcore-ops' too ([`solidcore_ops::extend::extend_sheet`]): the edge is picked
//! here as `smlib_extend.cpp` picked it (the nearest to the point by the kernel's closest point,
//! within the tolerance), and ops continues the sheet past the side that edge runs along: its
//! surface extended exactly by the distance (a plane face that is its plane's whole box grows its
//! plane, a trimmed one its trim), given back its analytic kind, the new face and each of its
//! sides taking the attributes of the face and side they continue.

use super::Body;
use super::blend::refused;
use super::call::{ops_as, ops_on};
use crate::trim::{Continuation, ExtendNote, Measure, TurnRoom};
use crate::{Error, Result};

/// `MAX_HOLE_POINTS`.
const MAX_HOLE_POINTS: usize = 10_000;

/// The index of the least of `distances` within `tol`, the first of equal ones; an entry that
/// is `None` or not finite is passed over (`face_at` and the nearest hole, as the capi picked).
pub(super) fn nearest_within(distances: impl IntoIterator<Item = Option<f64>>, tol: f64) -> Option<usize> {
    let (mut best, mut d0) = (None, f64::INFINITY);
    for (i, d) in distances.into_iter().enumerate() {
        if let Some(d) = d.filter(|d| d.is_finite())
            && d < d0
        {
            d0 = d;
            best = Some(i);
        }
    }
    best.filter(|_| d0 <= tol)
}

/// `smlib_untrim_face`: the face of `body` nearest `point` (within `tol`) restored towards its
/// surface: the holes nearest `holes` (all of them for `None`) taken away and its outer boundary
/// as `outer` says (kept, back on the surface's parameter box, or full: grown where it closes).
/// The face alone, or with `in_place` the
/// whole body with it replaced ([`solidcore_ops::untrim::untrim_face`]).
///
/// The picks are the capi's: the face nearest `point` as it is trimmed
/// ([`solidcore_ops::Body::face_distances_within`]), and per hole point the inner loop of that
/// face whose nearest edge is nearest it ([`solidcore_ops::Body::face_loops`],
/// [`solidcore_ops::Body::edge_closest_point`]), each within `tol`, the first of equal ones.
pub(crate) fn untrim_face(
    body: &Body,
    point: [f64; 3],
    tol: f64,
    holes: Option<&[[f64; 3]]>,
    outer: impl Into<solidcore_ops::untrim::Outer>,
    in_place: bool,
) -> Result<Body> {
    let outer = outer.into();
    let n_holes = holes.map(<[_]>::len);
    if !point.iter().all(|x| x.is_finite())
        || !tol.is_finite()
        || !(tol > 0.0)
        || n_holes.is_some_and(|n| n > MAX_HOLE_POINTS)
        || holes.is_some_and(|h| !h.iter().flatten().all(|x| x.is_finite()))
        || (n_holes == Some(0) && outer == solidcore_ops::untrim::Outer::Kept)
    {
        return Err(Error::Argument);
    }
    if body.kernel_left_unfinished() {
        return Err(Error::Internal("smlib_untrim_face: the body was left unfinished by an earlier panic".to_owned()));
    }
    const CALL: &str = "smlib_untrim_face";
    // A pick that chose nothing is the call's refusal, its body left in the dump folder as a
    // failed call leaves it.
    let missed = || {
        let e = Error::NoMatch { point: 0 };
        super::dump::failed_ops(CALL, &e.to_string(), &[("brep", body)]);
        e
    };
    let order = body.own_order();
    let rows = ops_as(CALL, &[("brep", body)], refused, || body.face_distances_within(&order, &[point], tol))?;
    let face = nearest_within(rows.iter().map(|row| row.first().copied().flatten()), tol).ok_or_else(missed)?;
    // The holes taken away: all of them, or the one nearest each point, named by an edge of it.
    let mut along: Vec<usize> = Vec::new();
    if let Some(points) = holes {
        let loops = ops_as(CALL, &[("brep", body)], refused, || body.face_loops(&order, face))?;
        let inner = loops.get(1..).unwrap_or_default();
        let mut taken: Vec<usize> = Vec::new();
        for &p in points {
            let mut distances = Vec::with_capacity(inner.len());
            for edges in inner {
                let mut d = f64::INFINITY;
                for &e in edges {
                    let hit = ops_as(CALL, &[("brep", body)], refused, || body.edge_closest_point(&order, e, p))?;
                    if let Some(hit) = hit.filter(|h| h.distance.is_finite()) {
                        d = d.min(hit.distance);
                    }
                }
                distances.push(Some(d));
            }
            let l = nearest_within(distances, tol).ok_or_else(missed)?;
            if !taken.contains(&l) {
                taken.push(l);
                along.extend(inner.get(l).and_then(|edges| edges.first()));
            }
        }
    }
    let which = if holes.is_some() { solidcore_ops::untrim::Holes::Along(&along) } else { solidcore_ops::untrim::Holes::All };
    ops_as(CALL, &[("brep", body)], refused, || solidcore_ops::untrim::untrim_face(body, &order, face, which, outer, in_place))
}

/// `smlib_extend_sheet`: the sheet `sheet` continued `distance` past the side of its surface's
/// box that its edge nearest `point` (within `tol`) runs along, as `how` says: solidcore-ops'
/// Extend ([`solidcore_ops::extend::extend_sheet`]), the face and each side carrying the
/// attributes of those they continue. The edge is picked as the capi picked it: the nearest by
/// the kernel's closest point, the first of equal ones in the face's loop order (a sheet of one
/// face; another sheet's edges in the body's order), within `tol`. A sheet ops cannot extend is
/// [`Error::Unported`] with ops' reason; a distance below the side's resolution, or one the extension cannot
/// meet, is [`Error::NotExact`], as before. How exactly an accepted extension meets `distance`
/// is ops' rule for its route: a surface continued past its box measures `distance` across the
/// side to within 1e-9, while a plane whose trim grows moves a line or arc edge out exactly and a
/// spline edge to within a tenth of the body's tolerance (the kernel's offset gate).
///
/// The distance is met where `measure` says (all along the edge, what
/// [`crate::Brep::extend_sheet`] asks, or at the middle of its side), with ops' note on the
/// extension ([`solidcore_ops::extend::extend_sheet_measured`]).
pub(crate) fn extend_sheet_measured(
    sheet: &Body,
    point: [f64; 3],
    tol: f64,
    distance: f64,
    how: Continuation,
    measure: Measure,
) -> Result<(Body, Option<ExtendNote>)> {
    extend_sheet_inner(sheet, point, tol, distance, how, measure, false)
}

/// [`extend_sheet_measured`] preserving interior split vertices along ungrown sides of a
/// whole-box face ([`solidcore_ops::extend::extend_sheet_keeping_splits`]), for a face taken from
/// a multi-face sheet.
pub(crate) fn extend_sheet_keeping_splits(
    sheet: &Body,
    point: [f64; 3],
    tol: f64,
    distance: f64,
    how: Continuation,
    measure: Measure,
) -> Result<(Body, Option<ExtendNote>)> {
    extend_sheet_inner(sheet, point, tol, distance, how, measure, true)
}

const EXTEND_FLAT_SHEET: &str = "smlib_extend_flat_sheet";

/// The edges of `sheet` nearest `points` (within `tol`), each picked as
/// [`extend_sheet_measured`] picks its one, for [`extend_flat_sheet`].
pub(crate) fn flat_sheet_edges(sheet: &Body, points: &[[f64; 3]], tol: f64) -> Result<Vec<usize>> {
    if !points.iter().flatten().all(|x| x.is_finite()) || !tol.is_finite() || !(tol > 0.0) {
        return Err(Error::Argument);
    }
    let order = sheet.own_order();
    let candidates = candidates(EXTEND_FLAT_SHEET, sheet, &order, extend_error)?;
    nearest_edges(EXTEND_FLAT_SHEET, sheet, &order, &candidates, points, tol, extend_error)
}

/// The sheet `sheet`, of one flat face, continued `distance` past its edges `edges`
/// ([`flat_sheet_edges`]) all at once ([`solidcore_ops::extend::extend_flat_sheet`]). `None` for
/// any other sheet and for fewer than two edges.
pub(crate) fn extend_flat_sheet(sheet: &Body, edges: &[usize], distance: f64) -> Result<Option<Body>> {
    if !distance.is_finite() || !(distance > 0.0) {
        return Err(Error::Argument);
    }
    let order = sheet.own_order();
    ops_as(EXTEND_FLAT_SHEET, &[("sheet", sheet)], extend_error, || solidcore_ops::extend::extend_flat_sheet(sheet, &order, edges, distance))
}

fn extend_sheet_inner(
    sheet: &Body,
    point: [f64; 3],
    tol: f64,
    distance: f64,
    how: Continuation,
    measure: Measure,
    keep_side_splits: bool,
) -> Result<(Body, Option<ExtendNote>)> {
    const CALL: &str = "smlib_extend_sheet";
    if !point.iter().all(|x| x.is_finite()) || !tol.is_finite() || !(tol > 0.0) || !distance.is_finite() || !(distance > 0.0) {
        return Err(Error::Argument);
    }
    let order = sheet.own_order();
    let candidates = candidates(CALL, sheet, &order, extend_error)?;
    let edge = nearest_edge(CALL, sheet, &order, &candidates, point, tol, extend_error)?.ok_or(Error::NoMatch { point: 0 })?;
    let how = match how {
        Continuation::Natural => solidcore_ops::extend::Continuation::Natural,
        Continuation::Tangent => solidcore_ops::extend::Continuation::Tangent,
        Continuation::Curvature => solidcore_ops::extend::Continuation::Curvature,
        Continuation::Ruled => solidcore_ops::extend::Continuation::Ruled,
    };
    ops_as(CALL, &[("sheet", sheet)], extend_error, || {
        if keep_side_splits {
            solidcore_ops::extend::extend_sheet_keeping_splits(sheet, &order, edge, distance, how, measure)
        } else {
            solidcore_ops::extend::extend_sheet_measured(sheet, &order, edge, distance, how, measure)
        }
    })
}

/// The edge of `sheet`, in its own order, that [`extend_sheet_measured`] picks at `point` within
/// `tol`; `None` where it is near none.
pub(crate) fn extend_pick(sheet: &Body, point: [f64; 3], tol: f64) -> Result<Option<usize>> {
    const CALL: &str = "smlib_extend_pick";
    if !point.iter().all(|x| x.is_finite()) || !tol.is_finite() || !(tol > 0.0) {
        return Err(Error::Argument);
    }
    let order = sheet.own_order();
    let candidates = candidates(CALL, sheet, &order, extend_error)?;
    nearest_edge(CALL, sheet, &order, &candidates, point, tol, extend_error)
}

/// How a call words a failure of solidcore-ops.
type Worded = fn(&'static str, solidcore_ops::Error, Option<String>) -> Error;

/// The edges of `sheet` a point can pick, in the order the capi met them: one face's loops in its
/// loop order, so a pick at a corner keeps the edge it always kept; another sheet's edges in the
/// body's order.
pub(super) fn candidates(call: &'static str, sheet: &Body, order: &solidcore_ops::Order, worded: Worded) -> Result<Vec<usize>> {
    if order.faces.len() == 1 {
        Ok(ops_as(call, &[("sheet", sheet)], worded, || sheet.face_loops(order, 0))?.concat())
    } else {
        Ok((0..order.edges.len()).collect())
    }
}

/// The edge of `candidates` nearest `point` by the kernel's closest point, within `tol`, the
/// first of equal ones.
fn nearest_edge(
    call: &'static str,
    sheet: &Body,
    order: &solidcore_ops::Order,
    candidates: &[usize],
    point: [f64; 3],
    tol: f64,
    worded: Worded,
) -> Result<Option<usize>> {
    let mut distances = Vec::with_capacity(candidates.len());
    for &e in candidates {
        let at = ops_as(call, &[("sheet", sheet)], worded, || sheet.edge_closest_point(order, e, point))?;
        distances.push(at.map(|c| c.distance));
    }
    Ok(nearest_within(distances, tol).and_then(|i| candidates.get(i).copied()))
}

/// `smlib_shrink_sheet`: the one-face sheet `sheet` pulled back `distance` from each edge
/// nearest one of `points` (within `tol`, each picked as [`extend_sheet_measured`] picks one: the
/// nearest by the kernel's closest point, the first of equal ones in the face's loop order),
/// one after another in the order of the points: solidcore-ops' [`solidcore_ops::extend::shrink_sheet`],
/// each edge moved into the face across its surface by `distance`, the face trimmed along it.
/// The edges are picked on `sheet` before any moves, so a later point names the edge it was on.
/// A point near no edge is [`Error::NoMatch`] (its index); two points on one edge
/// [`Error::Argument`]; a distance too far for the face [`Error::ExtendTooFar`] with the kernel's
/// reason and the longest that builds; the rest as [`extend_error`] words them.
pub(crate) fn shrink_sheet(sheet: &Body, points: &[[f64; 3]], tol: f64, distance: f64) -> Result<Body> {
    moved_within("smlib_shrink_sheet", sheet, points, tol, distance, solidcore_ops::extend::shrink_sheet)
}

/// `smlib_extend_hole`: the one-face sheet `sheet` extended `distance` past each edge nearest one
/// of `points` into the hole it bounds: solidcore-ops' [`solidcore_ops::extend::extend_hole`], its
/// picks and refusals as [`shrink_sheet`]'s; an edge of the face's outline is [`Error::Argument`].
pub(crate) fn extend_hole(sheet: &Body, points: &[[f64; 3]], tol: f64, distance: f64) -> Result<Body> {
    moved_within("smlib_extend_hole", sheet, points, tol, distance, solidcore_ops::extend::extend_hole)
}

/// solidcore-ops' `trim` (its entry `call`) of the sheet's edges nearest `points`.
fn moved_within(
    call: &'static str,
    sheet: &Body,
    points: &[[f64; 3]],
    tol: f64,
    distance: f64,
    trim: fn(&Body, &solidcore_ops::Order, &[usize], f64) -> solidcore_ops::Result<Body>,
) -> Result<Body> {
    if points.is_empty()
        || !points.iter().flatten().all(|x| x.is_finite())
        || !tol.is_finite()
        || !(tol > 0.0)
        || !distance.is_finite()
        || !(distance > 0.0)
    {
        return Err(Error::Argument);
    }
    let order = sheet.own_order();
    let candidates = candidates(call, sheet, &order, extend_error)?;
    let mut edges = Vec::with_capacity(points.len());
    for (i, point) in points.iter().enumerate() {
        let edge = nearest_edge(call, sheet, &order, &candidates, *point, tol, extend_error)?.ok_or(Error::NoMatch { point: i })?;
        if edges.contains(&edge) {
            return Err(Error::Argument);
        }
        edges.push(edge);
    }
    ops_as(call, &[("sheet", sheet)], extend_error, || trim(sheet, &order, &edges, distance))
}

/// How far each edge of `sheet` nearest one of `points` (within `tol`, each the nearest by the
/// kernel's closest point, the first of equal ones in the body's order) moves across its face
/// when they are extended `distance` together as `how` says, in the order of the points, so that
/// faces whose edges meet at a side they share end on one point of it: solidcore-ops'
/// [`solidcore_ops::extend::extend_distances_at_corners`]. A point near no edge is
/// [`Error::NoMatch`] (its index); a corner ops cannot solve is [`Error::Unported`] with ops'
/// reason; a corner it cannot meet to the kernel's stop is [`Error::NotExact`].
pub(crate) fn extend_distances_at_corners(sheet: &Body, points: &[[f64; 3]], tol: f64, distance: f64, how: Continuation) -> Result<Vec<f64>> {
    const CALL: &str = "smlib_extend_distances_at_corners";
    if points.is_empty()
        || !points.iter().flatten().all(|x| x.is_finite())
        || !tol.is_finite()
        || !(tol > 0.0)
        || !distance.is_finite()
        || !(distance > 0.0)
    {
        return Err(Error::Argument);
    }
    let order = sheet.own_order();
    let all: Vec<usize> = (0..order.edges.len()).collect();
    let edges = nearest_edges(CALL, sheet, &order, &all, points, tol, corner_error)?;
    let how = match how {
        Continuation::Natural => solidcore_ops::extend::Continuation::Natural,
        Continuation::Tangent => solidcore_ops::extend::Continuation::Tangent,
        Continuation::Curvature => solidcore_ops::extend::Continuation::Curvature,
        Continuation::Ruled => solidcore_ops::extend::Continuation::Ruled,
    };
    ops_as(CALL, &[("sheet", sheet)], corner_error, || solidcore_ops::extend::extend_distances_at_corners(sheet, &order, &edges, distance, how))
}

/// The edge of `candidates` nearest each of `points` ([`nearest_edge`]), by its index in `order`;
/// a point near no edge is [`Error::NoMatch`] (its index).
fn nearest_edges(
    call: &'static str,
    sheet: &Body,
    order: &solidcore_ops::Order,
    candidates: &[usize],
    points: &[[f64; 3]],
    tol: f64,
    worded: Worded,
) -> Result<Vec<usize>> {
    let mut edges = Vec::new();
    for (i, point) in points.iter().enumerate() {
        edges.push(nearest_edge(call, sheet, order, candidates, *point, tol, worded)?.ok_or(Error::NoMatch { point: i })?);
    }
    Ok(edges)
}

/// [`solidcore_ops::extend::extend_room_to_a_turn`] of the edges of `sheet` nearest `points`, each
/// the edge [`extend_sheet_measured`] picks at that point.
pub(crate) fn extend_room_to_a_turn(sheet: &Body, points: &[[f64; 3]], tol: f64) -> Result<Option<TurnRoom>> {
    const CALL: &str = "smlib_extend_room_to_a_turn";
    if points.is_empty() || !points.iter().flatten().all(|x| x.is_finite()) || !tol.is_finite() || !(tol > 0.0) {
        return Err(Error::Argument);
    }
    let order = sheet.own_order();
    let candidates = candidates(CALL, sheet, &order, corner_error)?;
    let edges = nearest_edges(CALL, sheet, &order, &candidates, points, tol, corner_error)?;
    ops_as(CALL, &[("sheet", sheet)], corner_error, || solidcore_ops::extend::extend_room_to_a_turn(sheet, &order, &edges))
}

/// solidcore-ops' refusal of a corner Extend as this crate words it: a sheet it cannot extend so
/// is [`Error::Unported`] with ops' reason, kept for the application to show; a distance too far
/// for a face's surface is [`Error::ExtendTooFar`] with the kernel's reason (a shorter one may
/// meet); a distance it cannot meet exactly is [`Error::NotExact`]; the rest as solidcore-ops'
/// calls are worded ([`refused`]).
fn corner_error(call: &'static str, e: solidcore_ops::Error, detail: Option<String>) -> Error {
    use solidcore_ops::Error as Ops;
    match e {
        Ops::Argument => Error::Argument,
        Ops::Unsupported(why) => Error::Unported(why),
        Ops::TooFar { largest, why } => Error::ExtendTooFar { largest, why },
        Ops::NotExact | Ops::NoEffect => Error::NotExact,
        e => refused(call, e, detail),
    }
}

/// solidcore-ops' refusal of an Extend as the capi words it: a sheet it cannot extend is
/// [`Error::Unported`] with ops' reason (a trimmed edge whose trim cannot grow, a sheet no route
/// takes), kept for the application to show; a distance too far for the surface is
/// [`Error::ExtendTooFar`] with the kernel's reason and the longest that works, when it names
/// one (a shorter one may build); a distance it cannot meet exactly is [`Error::NotExact`]; one
/// too short to move the edge (within the body's tolerance, or below
/// the side's resolution) is [`Error::NoEffect`]; the rest as solidcore-ops' calls are worded
/// ([`refused`]).
pub(super) fn extend_error(call: &'static str, e: solidcore_ops::Error, detail: Option<String>) -> Error {
    use solidcore_ops::Error as Ops;
    match e {
        Ops::Argument => Error::Argument,
        Ops::Unsupported(why) => Error::Unported(why),
        Ops::NoEffect => Error::NoEffect,
        Ops::TooFar { largest, why } => Error::ExtendTooFar { largest, why },
        Ops::NotExact => Error::NotExact,
        e => refused(call, e, detail),
    }
}

/// A point inside each face, in the body's face order (`smlib_brep_face_points`:
/// `SmFace::CalculateAnInternalPoint`, [`Body::face_internal_points`]).
pub(crate) fn face_points(body: &Body) -> Result<Vec<[f64; 3]>> {
    finished(body)?;
    points_inside(body, &body.own_order())
}

/// [`face_points`]' point of face `face` alone ([`Body::face_internal_point`]). `None` past the
/// body's last face.
pub(crate) fn face_point(body: &Body, face: usize) -> Result<Option<[f64; 3]>> {
    finished(body)?;
    let order = body.own_order();
    if face >= order.faces.len() {
        return Ok(None);
    }
    crate::stop::unstoppable(|| ops_on("smlib_brep_face_point", &[("brep", body)], || body.face_internal_point(&order, face))).map(Some)
}

fn finished(body: &Body) -> Result<()> {
    if body.kernel_left_unfinished() {
        return Err(Error::Internal("smlib_brep_face_points: the body was left unfinished by an earlier panic".to_owned()));
    }
    Ok(())
}

fn points_inside(body: &Body, order: &solidcore_ops::Order) -> Result<Vec<[f64; 3]>> {
    // A query on a body itself is not stopped by a cancelled token (as before with `with_body`).
    crate::stop::unstoppable(|| ops_on("smlib_brep_face_points", &[("brep", body)], || body.face_internal_points(order)))
}
