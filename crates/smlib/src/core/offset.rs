//! Shells, face offsets, thickening, sheet and solid offsets and drafts: the C API's
//! `smlib_shell`, `smlib_offset_faces`, `smlib_thicken`, `smlib_draft` (the fork's
//! `capi/src/smlib_ops.cpp`) and `smlib_offset_sheet` (`capi/src/smlib_sheets.cpp`), each
//! solidcore-ops' own ([`solidcore_ops::offset`]) on a copy of its body, its faces picked by
//! point ([`solidcore_ops::pick::faces`]) or, for Shell, Offset Faces and Draft, given by index.
//!
//! The capi's argument checks stay here, so a call they refuse is refused before any kernel
//! work (a draft direction of some length but not longer than 1e-12 is the kernel's own check,
//! after the pick); solidcore-ops' refusals are worded as this crate's errors ([`offset_error`]). A shell
//! that fails without saying why names where a face's outline touches itself, where one does
//! (#18568).

use super::Body;
use super::blend::{pick_miss, points_ok, tolerance_ok};
use super::call::ops_as;
use crate::{Error, Result, ShellRules};

/// Application errors for ops' offset refusals: specialised wall answers keep
/// their fields; other typed refusals keep the kernel diagnostic alongside them.
pub(super) fn refused(error: solidcore_ops::Error, diagnostic: String) -> Error {
    use solidcore_ops::Error as Ops;
    // this crate words a named solid test as the bare NotSolid it always was
    if error.not_solid_test().is_some() {
        return Error::RefusedWithDiagnostic { refusal: Ops::NotSolid, diagnostic };
    }
    match error {
        Ops::WallsTouch => Error::WallsTouch,
        Ops::WallFolds { largest, at } => Error::WallFolds { largest, at },
        // what the kernel cannot handle, in its words, as the draft's refusals keep it (#22792)
        error @ Ops::Unsupported(_) => Error::Refused(error),
        error @ Ops::OffsetRefused {
            why:
                solidcore_ops::OffsetRefusal::Phrase { .. }
                | solidcore_ops::OffsetRefusal::DraftConeCloses
                | solidcore_ops::OffsetRefusal::DraftNeutralPlanePastApex
                | solidcore_ops::OffsetRefusal::DraftBeyondHinge { .. }
                | solidcore_ops::OffsetRefusal::DraftLeansPastSquare { .. }
                | solidcore_ops::OffsetRefusal::SectionOrderLost { .. },
            ..
        } => Error::Refused(error),
        refusal => Error::RefusedWithDiagnostic { refusal, diagnostic },
    }
}

/// `std::fabs(x) > 1e6` and the rest of the capi's size checks: finite, not zero, at most 1e6.
fn distance_ok(x: f64) -> bool {
    x.is_finite() && x != 0.0 && x.abs() <= 1e6
}

/// solidcore-ops' refusal of an offset as this crate's error: the moves and walls that have
/// kinds of their own as those kinds, a kernel status as the kernel's words for it, a result
/// that is not a solid as [`Error::NotSolid`] (with the kernel's words where the kernel said
/// why), and the rest as [`refused`] words them.
fn offset_error(call: &'static str, e: solidcore_ops::Error, detail: Option<String>) -> Error {
    use solidcore_ops::Error as Ops;
    if e.not_solid_test().is_some() && detail.is_none() {
        return Error::NotSolid;
    }
    // (a kernel failure ops names by where it stopped is still the generic failure it was)
    if let Some(code) = e.generic_status() {
        return Error::Solidcore(detail.unwrap_or_else(|| format!("{call}: status {code}")));
    }
    match e {
        Ops::Argument => Error::Argument,
        Ops::Empty => Error::Empty,
        Ops::NoRoom => Error::NoRoom,
        Ops::WallLeavesNoRoom { wall, needs, deepest, unproved } => Error::WallLeavesNoRoom { wall, needs, deepest, unproved },
        Ops::NoEffect => Error::NoEffect,
        Ops::NotExact => Error::NotExact,
        Ops::NotSolid => Error::NotSolid,
        Ops::Cancelled => Error::Cancelled(call),
        Ops::Internal(what) => Error::Internal(what),
        Ops::BlendsNotFollowed { exact, why } => Error::BlendsNotFollowed { exact, why },
        Ops::DraftCutsThrough { at, depth } => Error::DraftCutsThrough { at, depth },
        e => refused(e, detail.unwrap_or_default()),
    }
}

/// The faces of `body` nearest `points` (each within `tolerance`), each once, in the order its
/// first point picked it, as indices of the body's own list; a point that picks none, or is as
/// near two faces, refused ([`pick_miss`]).
fn picked_faces(call: &'static str, body: &Body, points: &[[f64; 3]], tolerance: f64) -> Result<Vec<usize>> {
    let each = ops_as(call, &[("brep", body)], offset_error, || solidcore_ops::pick::faces(body, points, tolerance))?;
    let each = each.map_err(|m| {
        let e = pick_miss(m);
        super::dump::failed_ops(call, &e.to_string(), &[("brep", body)]);
        e
    })?;
    let mut once: Vec<usize> = Vec::with_capacity(each.len());
    for f in each {
        if !once.contains(&f) {
            once.push(f);
        }
    }
    Ok(once)
}

fn require_finished(call: &'static str, body: &Body) -> Result<()> {
    if body.kernel_left_unfinished() {
        return Err(Error::Internal(format!("{call}: the body was left unfinished by an earlier panic")));
    }
    Ok(())
}

/// A copy of `body` for an operation to work on (`SmApiBrepCopy`): solidcore-ops' offsets
/// change the body they are given.
fn working_copy(call: &'static str, body: &Body) -> Result<Body> {
    require_finished(call, body)?;
    ops_as(call, &[("brep", body)], offset_error, || body.copy())
}

/// [`working_copy`] with the body's own face order carried through the copy, so a face index in
/// the body's order names the same face of the copy.
fn ordered_copy(call: &'static str, body: &Body) -> Result<(Body, solidcore_ops::Order)> {
    require_finished(call, body)?;
    ops_as(call, &[("brep", body)], offset_error, || body.copy_with_order(&body.own_order()))
}

/// `smlib_shell`: the faces nearest `points` (each within `tolerance`) opened, the rest offset
/// by `thickness` (negative: inward) into a wall; none gives a closed hollow body. An inward
/// wall of a solid that leaves no cavity is [`Error::WallLeavesNoRoom`], refused before the
/// shell.
pub(crate) fn shell(body: &Body, points: &[[f64; 3]], tolerance: f64, thickness: f64) -> Result<Body> {
    if !points_ok(points, true) || !tolerance_ok(tolerance) || !distance_ok(thickness) {
        return Err(Error::Argument);
    }
    let open = picked_faces("smlib_shell", body, points, tolerance)?;
    shell_faces(body, &open, thickness, ShellRules::Usual).map(|(made, _)| made)
}

/// Open faces identified in the operand's own order, carrying that order through the copy. With
/// the shell, made by `rules`, the walls it left thicker than asked.
pub(crate) fn shell_faces(body: &Body, open: &[usize], thickness: f64, rules: ShellRules) -> Result<(Body, Vec<solidcore_ops::offset::ThickWall>)> {
    if open.len() > crate::MAX_POINTS || !distance_ok(thickness) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_shell";
    let (w, order) = ordered_copy(CALL, body)?;
    match ops_as(CALL, &[("brep", body)], offset_error, || {
        solidcore_ops::offset::shell_with_walls(&w, &order, open, thickness, solidcore_ops::Contract::Closed, rules)
    }) {
        Ok(walls) => Ok((w, walls)),
        // (#18568) said why where a face's outline touches itself: the copy was put back as it
        // came in, so its faces are the body's
        Err(e) if is_bare_failure(&e) => match ops_as(CALL, &[], offset_error, || w.outline_touch())? {
            Some(at) => Err(Error::OutlineTouches { at, detail: e.to_string() }),
            None => Err(e),
        },
        Err(e) => Err(e),
    }
}

/// Whether four faces or more meet at a corner of `body`, one of them curved
/// ([`solidcore_ops::Body::curved_wall_at_four_face_corner`]).
pub(crate) fn curved_wall_at_four_face_corner(body: &Body) -> Result<bool> {
    const CALL: &str = "curved_wall_at_four_face_corner";
    require_finished(CALL, body)?;
    ops_as(CALL, &[], offset_error, || body.curved_wall_at_four_face_corner())
}

/// The parts of the flat ends a shell opens at the faces `open` of `body` (its own order) that are
/// not open, and whether an inward wall of `wall` can hold no lid over them
/// ([`solidcore_ops::Body::rest_of_flat_ends`]).
pub(crate) fn rest_of_flat_ends(body: &Body, open: &[usize], wall: f64) -> Result<(Vec<usize>, bool)> {
    const CALL: &str = "rest_of_flat_ends";
    require_finished(CALL, body)?;
    ops_as(CALL, &[], offset_error, || body.rest_of_flat_ends(&body.own_order(), open, wall))
}

/// (#18568) A failure that does not say why: a bare status, solidcore's text, a result that is
/// not a solid, or an offset refused as unsound.
fn is_bare_failure(e: &Error) -> bool {
    e.is_solid_leak()
        || matches!(
            e,
            Error::Status(_) | Error::Solidcore(_) | Error::NotSolid | Error::Exception | Error::Refused(solidcore_ops::Error::OffsetRefused { .. })
        )
}

/// `smlib_offset_faces`: the faces nearest `points` (each within `tolerance`) of a solid moved
/// `distance` along their outward normals; faces moved in so far that the body leaves no
/// material behind them are [`Error::NoRoom`].
pub(crate) fn offset_faces(body: &Body, points: &[[f64; 3]], tolerance: f64, distance: f64) -> Result<Body> {
    if !points_ok(points, false) || !tolerance_ok(tolerance) || !distance_ok(distance) {
        return Err(Error::Argument);
    }
    let picked = picked_faces("smlib_offset_faces", body, points, tolerance)?;
    offset_faces_by_index(body, &picked, distance).map(|(moved, _)| moved)
}

/// [`offset_faces`] of `faces`, indices in the body's own order carried through the copy, for an
/// application that already knows which faces it means: no point is picked again. Also the
/// axes of the cylinders, cones, spheres and tori beside them that were extended and are on their
/// own surface again.
pub(crate) fn offset_faces_by_index(body: &Body, faces: &[usize], distance: f64) -> Result<(Body, Vec<solidcore_ops::offset::RoundAxis>)> {
    if faces.len() > crate::MAX_POINTS || !distance_ok(distance) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_offset_faces";
    let (w, order) = ordered_copy(CALL, body)?;
    // Closed: the input's orientation taken as given and the result tested by topology alone;
    // SolidCraft checks the feature's body itself, so neither is proved here as well
    let rounds_kept = ops_as(CALL, &[("brep", body)], offset_error, || {
        solidcore_ops::offset::offset_faces_with(&w, &order, faces, distance, solidcore_ops::Contract::Closed)
    })?;
    Ok((w, rounds_kept))
}

/// Move the chosen faces with the named edge-supported rounds on a private copy. Each round
/// carries the surviving faces named as its original supports; solidcore selects the ledge
/// among those candidates by geometry. A motion takes precedence over the normal offset distance.
pub(crate) fn move_faces_with_edge_rounds(
    body: &Body,
    faces: &[usize],
    distance: f64,
    motion: Option<([f64; 3], [f64; 3], [f64; 3], f64)>,
    rounds: &[(usize, Vec<usize>)],
) -> Result<Body> {
    if faces.is_empty() || faces.len() > crate::MAX_POINTS || rounds.is_empty() || rounds.len() > crate::MAX_POINTS {
        return Err(Error::Argument);
    }
    if rounds.iter().any(|(_, candidates)| candidates.len() > crate::MAX_POINTS) {
        return Err(Error::Argument);
    }
    if motion.is_none() && !distance_ok(distance) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_move_faces_with_edge_rounds";
    let (w, order) = ordered_copy(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || {
        let motion = motion.map(|(translate, origin, axis, angle)| solidcore_ops::offset::Motion { translate, origin, axis, angle });
        solidcore_ops::offset::move_faces_with_edge_rounds(&w, &order, faces, distance, motion, rounds, solidcore_ops::Contract::Closed)
    })?;
    Ok(w)
}

/// Retrim the face numbered `face` in the tagged operand, carrying that order through the copy.
pub(crate) fn transform_face(body: &Body, face: usize, translate: [f64; 3], origin: [f64; 3], axis: [f64; 3], angle: f64) -> Result<(Body, bool)> {
    const CALL: &str = "smlib_transform_face";
    require_finished(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || {
        let (w, order) = body.copy_with_order(&body.own_order())?;
        // Closed, as offset_faces: the feature's body is checked by SolidCraft, not proved here too
        let motion = solidcore_ops::offset::Motion { translate, origin, axis, angle };
        let changed = solidcore_ops::offset::transform_face_with(&w, &order, face, motion, solidcore_ops::Contract::Closed)?;
        Ok((w, changed))
    })
}

/// The faces that look like a round resting on a sharp edge which a move of `faces` leaves behind
/// ([`solidcore_ops::offset::rounds_left_on_edges`]), in the body's own order; `motion` is a
/// transform's translation, origin, axis and angle, none for a move along the normals.
pub(crate) fn rounds_left_on_edges(
    body: &Body,
    faces: &[usize],
    motion: Option<([f64; 3], [f64; 3], [f64; 3], f64)>,
) -> Result<Vec<solidcore_ops::offset::LeftOnEdge>> {
    const CALL: &str = "smlib_rounds_left_on_edges";
    require_finished(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || {
        let motion = motion.map(|(translate, origin, axis, angle)| solidcore_ops::offset::Motion { translate, origin, axis, angle });
        solidcore_ops::offset::rounds_left_on_edges(body, &body.own_order(), faces, motion)
    })
}

/// `smlib_thicken`: a sheet thickened by `thickness` along its normals, or (symmetric) moved back
/// by half first; a closed solid is [`Error::Argument`].
pub(crate) fn thicken(body: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
    if !distance_ok(thickness) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_thicken";
    let w = working_copy(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || solidcore_ops::offset::thicken(&w, thickness, symmetric))?;
    Ok(w)
}

/// [`thicken`] with the sheet's rim edges cut at their joints first
/// ([`solidcore_ops::offset::thicken_by_joints`]).
pub(crate) fn thicken_by_joints(body: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
    if !distance_ok(thickness) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_thicken_by_joints";
    let w = working_copy(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || solidcore_ops::offset::thicken_by_joints(&w, thickness, symmetric))?;
    Ok(w)
}

/// [`thicken`], or (`by_joints`) [`thicken_by_joints`], its offsets made by `rules`
/// ([`solidcore_ops::offset::thicken_with`]).
pub(crate) fn thicken_with(body: &Body, thickness: f64, symmetric: bool, by_joints: bool, rules: ShellRules) -> Result<Body> {
    if !distance_ok(thickness) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_thicken_with";
    let w = working_copy(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || solidcore_ops::offset::thicken_with(&w, thickness, symmetric, by_joints, rules))?;
    Ok(w)
}

/// Whether two faces of `body` touch at an end of an edge they meet sharply along
/// ([`solidcore_ops::Body::faces_touch_at_edge_end`]).
pub(crate) fn faces_touch_at_edge_end(body: &Body) -> Result<bool> {
    const CALL: &str = "smlib_faces_touch_at_edge_end";
    require_finished(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || body.faces_touch_at_edge_end())
}

/// Whether a rim edge of `body` has a joint inside it ([`solidcore_ops::offset::has_rim_joints`]).
pub(crate) fn has_rim_joints(body: &Body) -> Result<bool> {
    const CALL: &str = "smlib_has_rim_joints";
    require_finished(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || solidcore_ops::offset::has_rim_joints(body))
}

/// [`thicken`] with the sheet's trims lifted onto its planes exactly, for a sheet it refuses.
pub(crate) fn thicken_lifting_exactly(body: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
    if !distance_ok(thickness) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_thicken_lifting_exactly";
    let w = working_copy(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || solidcore_ops::offset::thicken_lifting_exactly(&w, thickness, symmetric))?;
    Ok(w)
}

/// Thickens a closed single-shell sheet into a hollow two-shell solid by `thickness` along its
/// faces' normals (negative: against them), or half each way when `symmetric`.
pub(crate) fn thicken_closed(body: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
    if !distance_ok(thickness) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_thicken_closed";
    let w = working_copy(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || solidcore_ops::offset::thicken_closed(&w, thickness, symmetric))?;
    Ok(w)
}

/// `smlib_offset_sheet`: every face of a sheet moved onto its surface's offset by `distance`
/// along its normal; faces that close into a solid (a sphere's one face, a block's six) give the
/// offset solid (tangency-labs/smlib#17, which dropped the capi's refusal of a closed solid).
pub(crate) fn offset_sheet(body: &Body, distance: f64) -> Result<Body> {
    if !distance_ok(distance) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_offset_sheet";
    let w = working_copy(CALL, body)?;
    // Closed, as offset_faces: the feature's body is checked by SolidCraft, not proved here too
    ops_as(CALL, &[("brep", body)], offset_error, || solidcore_ops::offset::offset_sheet_with(&w, distance, solidcore_ops::Contract::Closed))?;
    Ok(w)
}

/// The faces of a sheet moved by `distance` along their normals as one sheet
/// (tangency-labs/solidcraft#32027): across a sharp edge the faces are extended until their
/// offsets meet, or trimmed where they cross ([`solidcore_ops::offset::offset_sheet_joined`]).
/// Faces that close (a block's six) give the offset solid. Each face carries its source face's
/// attributes, so a tagged input's history names each face's source.
pub(crate) fn offset_sheet_joined(body: &Body, distance: f64) -> Result<Body> {
    if !distance_ok(distance) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_offset_sheet_joined";
    let w = working_copy(CALL, body)?;
    // Closed, as offset_sheet: the feature's body is checked by SolidCraft, not proved here too
    ops_as(CALL, &[("brep", body)], offset_error, || solidcore_ops::offset::offset_sheet_joined(&w, distance, solidcore_ops::Contract::Closed))?;
    Ok(w)
}

/// Whether two faces of `body` turn sharply across an edge they share, for an offset by
/// `distance` ([`solidcore_ops::offset::sheet_turns_sharply`]): a sheet [`offset_sheet_joined`]
/// joins.
pub(crate) fn sheet_turns_sharply(body: &Body, distance: f64) -> Result<bool> {
    const CALL: &str = "smlib_sheet_turns_sharply";
    require_finished(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || solidcore_ops::offset::sheet_turns_sharply(body, distance))
}

/// The closed solid `body` grown by `distance` along its faces' outward normals (negative: shrunk):
/// the convex edges extended until the moved faces meet, or (`round`) rounded with `distance` as
/// the radius (then every point of the result's surface is `distance` from the body's). A body that is
/// not a closed manifold solid is [`Error::Argument`]; a result that is not one is
/// [`Error::NotSolid`].
pub(crate) fn offset_solid(body: &Body, distance: f64, round: bool) -> Result<Body> {
    if !distance_ok(distance) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_offset_solid";
    let w = working_copy(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || solidcore_ops::offset::offset_solid(&w, distance, round))?;
    Ok(w)
}

/// A direction as `smlib_draft`'s `unit` checks it first, before any face is picked: finite and
/// of some length ([`solidcore_ops::unit_direction`]); a length the draft still refuses (not
/// longer than 1e-12) is refused by [`solidcore_ops::offset::draft`] itself.
fn direction_ok(v: [f64; 3]) -> bool {
    solidcore_ops::unit_direction(v).is_some()
}

/// `smlib_draft`: the faces nearest `points` (each within `tolerance`) of a solid drafted by
/// `angle` radians about the neutral plane through `neutral_origin` with normal
/// `neutral_normal`, leaning in going along `pull` ([`solidcore_ops::offset::draft`]: a plane
/// not square to the pull turned about its line on the neutral plane, the angle added to its
/// lean, a cone or cylinder about the pull about its circle on it, the side of an extrusion
/// along the pull its ruled wall; the faces around them extended or trimmed to meet them, the
/// tangent blends on them following); a face it cannot draft refused with what it is.
pub(crate) fn draft(
    body: &Body,
    points: &[[f64; 3]],
    tolerance: f64,
    neutral_origin: [f64; 3],
    neutral_normal: [f64; 3],
    pull: [f64; 3],
    angle: f64,
) -> Result<Body> {
    if !points_ok(points, false) || !tolerance_ok(tolerance) || !draft_ok(neutral_origin, neutral_normal, pull, angle) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_draft";
    if !super::is_manifold_solid(body)? {
        return Err(Error::Argument);
    }
    let picked = picked_faces(CALL, body, points, tolerance)?;
    drafted(body, &picked, neutral_origin, neutral_normal, pull, angle)
}

/// [`draft`] of `faces`, indices in the body's own order carried through the copy, for an
/// application that already knows which faces it means: no point is picked again.
pub(crate) fn draft_faces(
    body: &Body,
    faces: &[usize],
    neutral_origin: [f64; 3],
    neutral_normal: [f64; 3],
    pull: [f64; 3],
    angle: f64,
) -> Result<Body> {
    if faces.len() > crate::MAX_POINTS || !draft_ok(neutral_origin, neutral_normal, pull, angle) {
        return Err(Error::Argument);
    }
    if !super::is_manifold_solid(body)? {
        return Err(Error::Argument);
    }
    drafted(body, faces, neutral_origin, neutral_normal, pull, angle)
}

/// The capi's checks of a draft's plane, pull and angle, before any face is picked.
fn draft_ok(neutral_origin: [f64; 3], neutral_normal: [f64; 3], pull: [f64; 3], angle: f64) -> bool {
    direction_ok(neutral_normal)
        && direction_ok(pull)
        && neutral_origin.iter().all(|x| x.is_finite() && x.abs() <= 1e9)
        && angle.is_finite()
        && angle != 0.0
        && angle.abs() < 1.5697963267948966
}

/// The draft itself, on a copy of `body`, of `faces` in the body's own order.
fn drafted(body: &Body, faces: &[usize], neutral_origin: [f64; 3], neutral_normal: [f64; 3], pull: [f64; 3], angle: f64) -> Result<Body> {
    const CALL: &str = "smlib_draft";
    let (w, order) = ordered_copy(CALL, body)?;
    ops_as(CALL, &[("brep", body)], offset_error, || solidcore_ops::offset::draft(&w, &order, faces, neutral_origin, neutral_normal, pull, angle))?;
    Ok(w)
}
