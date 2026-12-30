//! Shell, offset faces, offset solid, transform face, draft and thicken on scx: each one scx
//! call (`scx_offset::shell`, `offset_faces`, `offset_sheet`, `thicken`; `scx_local::move_faces`,
//! `draft_faces`) on the body scx holds, its result held with the history scx's changes give
//! over `[body]` (`crate::scx::made`): a shell's inner wall and a thickened sheet's moved copy
//! are offsets of the faces they came from (`FaceOrigin::Offset`).

use scx_brep::FaceId;
use scx_brep::op::WarningKind;
use scx_num::error::ErrorKind;
use scx_num::units::Length;
use scx_offset::{Join, OffsetError, OffsetFacesError, OffsetSurfaceError, OffsetUnsupported, Part, SheetWhy, Thicken, WallLimit};
use solidcraft_values::Vec3;

use crate::body::Body;
use crate::failure::location::{Placed, Site, place};
use crate::scx::{made, point, vector, with_cx};
use crate::{KernelError, Result};

/// The error for scx's refusal of `op`, in the words of the operation; `wall` is its wall's
/// thickness, where it has one.
pub(crate) fn refused(op: &str, wall: Option<f64>, e: OffsetError) -> KernelError {
    refused_on(None, op, wall, e)
}

/// [`refused`] for an operation on `b`: a face scx names is said by its number in `b`'s face
/// order, counted from 1 (behaviour decision 98); without `b`, or where `b` has no such face, it
/// is "a face".
pub(crate) fn refused_on(b: Option<&Body>, op: &str, wall: Option<f64>, e: OffsetError) -> KernelError {
    let mm = crate::blend::trimmed_mm;
    // Under a limit of its work ([`crate::stop::within_polls`]) a search that ran out of its share has
    // spent the limit, as one that ran out of all of it has.
    if e.kind() == ErrorKind::Exhausted
        && let Some(limited) = crate::stop::current().filter(|stop| stop.work_limit().is_some())
    {
        limited.work_spent();
        return KernelError::Stopped(format!("{op} cancelled"));
    }
    match e {
        // The walls just meet: thinner they stay apart, thicker they cross and merge.
        OffsetError::WallsTouch { .. } => {
            let wall = wall.map(|t| format!(" {} mm", mm(t))).unwrap_or_default();
            KernelError::Invalid(format!(
                "{op}: the{wall} walls would meet along a line (between a hole and the side, for example), which leaves no solid there; \
                 use a thinner or thicker wall, or move the feature ({e})"
            ))
        }
        // scx PF5742: a face's offset folding past the wall is the pin's WallFolds, with the
        // pin's largest wall. scx's `room` here is the least inward radius of curvature of the
        // face, the wall at which its offset begins to fold, which is what the pin names as the
        // largest wall that works on that side (parity with the pin); no thinner wall is tried.
        OffsetError::WallTooThin { room, limit: WallLimit::Fold, .. } => KernelError::WallFolds { op: op.into(), largest: Some(room.mm()), at: None },
        OffsetError::WallTooThin { room, asked, .. } => KernelError::Invalid(format!(
            "{op}: a wall of {} mm does not fit: it leaves no room inside the body; the largest wall that fits is {} mm",
            mm(asked.mm()),
            mm(room.mm())
        )),
        // scx PF4533: a face moved in, or a wall, past the room the pin's sampled room test finds
        // is NoRoom, as the pin names it; the same words as a wall that collapses.
        OffsetError::Collapses { .. } | OffsetError::NoSolid | OffsetError::NoRoom { .. } if op == "offset faces" => no_room_left(op),
        // The pin's PastSide and FaceCloses (#18564, #19904), in main's words.
        OffsetError::PastSide { largest, .. } if op == "offset faces" => KernelError::Invalid(format!(
            "{op}: the face would move past the curved face beside it; keep the distance below {} mm in magnitude",
            mm(largest.mm())
        )),
        OffsetError::FaceCloses { largest, .. } if op == "offset faces" => KernelError::Invalid(format!(
            "{op}: the face would close between its neighbours; keep the distance below {} mm in magnitude",
            mm(largest.mm())
        )),
        // scx's NoSolid on a shell is its own cause, never told as a want of room: the walls
        // offset from the body wind round nothing (an L, say), whatever room there is (t2 zzLG (a)).
        OffsetError::NoSolid if op == "shell" => KernelError::Invalid(format!("{op}: {NO_SOLID}")),
        OffsetError::Collapses { .. } | OffsetError::NoSolid | OffsetError::NoRoom { .. } => {
            KernelError::Invalid(format!("{op}: the wall is too thick: it leaves no room inside the body"))
        }
        OffsetError::Unsupported(OffsetUnsupported::TopologyChanges { .. }) if op == "shell" => {
            let wall = wall.map(|t| format!(" of {} mm", mm(t))).unwrap_or_default();
            KernelError::Invalid(format!("{op}: a wall{wall} does not fit: the walls offset from this body do not close into a solid"))
        }
        // scx PF4420: a refused inward shell named by the pin's cause (#18284, #18239).
        OffsetError::BossInsetsPart { .. } | OffsetError::WallsMeetAcross { .. } => {
            let wall_mm = wall.unwrap_or(0.0);
            let wall = wall.map(|t| format!(" of {} mm", mm(t))).unwrap_or_default();
            let cause = boss_cause(&e, wall_mm);
            KernelError::Invalid(format!("{op}: a wall{wall} does not fit: {cause}"))
        }
        // PF3453: the offset result has a face that runs round its closed direction onto itself
        // (a fold the offset made): scx refuses to finish it.
        OffsetError::Defect(scx_offset::OffsetDefect::Finish(scx_brep::FinishCause::Geometry(scx_brep::GeometryCause::FaceWraps { .. }))) => {
            KernelError::Invalid(format!(
                "{op}: a face of the result would fold round onto itself and cover the same place twice; a thinner wall or a smaller distance builds ({e})"
            ))
        }
        // sc-911 G28 (scx PF4622): a face whose offset passes a radius of curvature of its surface,
        // as the pin names it: a fold is its WallFolds (the largest wall that works on that side
        // is where the radius of curvature reaches zero); a radius that reaches zero is its
        // OffsetRefusal::Collapses at the face.
        OffsetError::Faces(OffsetFacesError::Face { cause: OffsetSurfaceError::Collapses { part: Part::Fold { .. }, at, .. }, .. }) => {
            KernelError::WallFolds { op: op.into(), largest: Some(at.abs()), at: None }
        }
        // Every other cause at a face says which face could not be moved, how far, and why.
        OffsetError::Faces(OffsetFacesError::Face { face, cause }) if cause.kind() != ErrorKind::Cancelled => {
            let moved = if op == "shell" && wall.is_none_or(|t| t > 0.0) { "moved in" } else { "moved" };
            let by = asked_of(&cause, wall).map(|d| format!(" by {} mm", mm(d))).unwrap_or_default();
            let said = format!("{op}: {} could not be {moved}{by}: {}", face_named(b, face), face_cause(&cause));
            // A collapse is the distance's fault; the others are what scx cannot offset.
            if matches!(cause, OffsetSurfaceError::Collapses { .. }) { KernelError::Invalid(said) } else { KernelError::Failed(said) }
        }
        // scx PF5711: main's words for its own PastSide. The side is always curved: scx names it only
        // for a kept sphere, cylinder, cone or torus beside a moved plane.
        OffsetError::PastSide { largest, .. } if op == "offset faces" => KernelError::Invalid(format!(
            "{op}: the face would move past the curved face beside it; keep the distance below {} mm in magnitude",
            mm(largest.mm())
        )),
        // An edge of three faces or more that scx does not join the walls at (scx PF7243), and why.
        OffsetError::Unsupported(OffsetUnsupported::Sheet(SheetWhy::Shared { edge, why })) if op == "thicken" => {
            let said = format!("not supported yet: {op}: {}: take the sheet apart there with Unstitch and thicken the parts", why.words());
            let middle = b.and_then(|b| scx_bodyq::edge_middle(b.scx().ok()?, edge));
            let e = KernelError::Failed(said);
            match middle {
                Some(p) => e.at(crate::failure::location::Site::at([p.x, p.y, p.z])),
                None => e,
            }
        }
        // A sheet with such an edge refused for another place that scx names first: said so, at that edge.
        OffsetError::Unsupported(OffsetUnsupported::Sheet(_)) if op == "thicken" && many_faces(b).is_some() => {
            let (faces, at) = many_faces(b).unwrap_or_default();
            KernelError::Failed(format!(
                "not supported yet: {op}: the sheet has an edge that joins {faces}: take it apart there with Unstitch and thicken the parts"
            ))
            .at(crate::failure::location::Site::at(at))
        }
        OffsetError::Stopped => KernelError::Failed(format!("{op}: cancelled")),
        // scx PF7214: an open dome cut off by an open flat is taken as whole, and could not be made so.
        OffsetError::Local(scx_local::LocalError::Defect(scx_local::LocalDefect::Cap { face, .. })) => KernelError::Failed(format!(
            "{op}: {}, a dome cut off flat, could not be carried on over the flat to find where the wall ends: \
             opening only one of the two may build",
            face_named(b, face)
        )),
        // An offset made by moving the faces, refused as a move is: OffsetError's own words for it
        // are general, the move's say what is in the way.
        OffsetError::Local(e @ scx_local::LocalError::Refused(scx_local::LocalRefusal::Move(_))) => {
            leaves_no_solid(op, &e).unwrap_or_else(|| KernelError::Failed(format!("{op}: {e}")))
        }
        // What the moved faces do there, where scx says it (PF7212).
        OffsetError::Unsupported(OffsetUnsupported::TopologyChanges { cause: Some(cause), .. }) => {
            let (said, at) = topology_words(b, cause);
            KernelError::Failed(format!("not supported yet: {op}: {said}")).at(at)
        }
        // Without a cause that scx can tell: the first of the faces it names.
        OffsetError::Unsupported(OffsetUnsupported::TopologyChanges { ref faces, cause: None, .. }) if !faces.is_empty() => {
            let named = faces.first().copied();
            let said = named.map(|f| face_named(b, f)).unwrap_or_default();
            KernelError::Failed(format!("not supported yet: {op}: {said} and the faces beside it no longer meet as they did"))
                .at(named.map(|f| on_face(b, f)).unwrap_or_default())
        }
        // A round that stops square at another (scx PF9234), and rounds that meet in one point: which
        // face it is, in plain words.
        OffsetError::Unsupported(why @ OffsetUnsupported::Blend { face, .. }) => {
            let (said, face) = blend_words(b, face, &why);
            let site = crate::failure::location::Site { face: b.and_then(|b| b.face_index(face)), body: b.cloned(), ..Default::default() };
            KernelError::Failed(format!("not supported yet: {op}: {said}")).at(site)
        }
        OffsetError::Unsupported(why) => KernelError::Failed(format!("not supported yet: {op}: {why}")),
        e => KernelError::Failed(format!("{op}: {e}")),
    }
}

/// Why the blend `face` can't follow the offset, in the user's words, with the face they name.
fn blend_words(b: Option<&Body>, face: FaceId, why: &OffsetUnsupported) -> (String, FaceId) {
    use scx_offset::BlendWhy;
    match why {
        OffsetUnsupported::Blend { why: BlendWhy::StopsAt { at }, .. } => (
            format!(
                "a round stops square at {}, a round of another radius, and the wall that grows from both is not built: give the two one radius, or make this edit before rounding",
                face_named(b, *at)
            ),
            *at,
        ),
        OffsetUnsupported::Blend { why: BlendWhy::Chain, .. } => (
            format!("{} meets other rounds in a way that can't be made again after the edit: edit the part before rounding it", face_named(b, face)),
            face,
        ),
        OffsetUnsupported::Blend { why: BlendWhy::WhichEdge, .. } => (
            format!(
                "{} meets other rounds in one point, and which of them each new edge there belongs to can't be told: edit the part before rounding it",
                face_named(b, face)
            ),
            face,
        ),
        OffsetUnsupported::Blend { why: BlendWhy::Ball, .. } => (
            format!(
                "{} is the ball where rounds meet, and they would not all end with its radius: pick the rounds without the ball, or pick every round that meets in it",
                face_named(b, face)
            ),
            face,
        ),
        // (a round that rests on an edge beside a face that moves, scx PF11200, or one a bar or a slot cuts)
        OffsetUnsupported::Blend { why: BlendWhy::Unread, .. } => {
            (format!("{} is a round that can't follow this change: make this edit first, then the round", face_named(b, face)), face)
        }
        OffsetUnsupported::Blend { why: BlendWhy::FoldsBack, .. } => (
            format!(
                "{} would end on a flat along the edge of the face it stands on, and that face would fold back on itself: make this edit first, then the round",
                face_named(b, face)
            ),
            face,
        ),
        why => (why.to_string(), face),
    }
}

/// How far the face was to move: the wall asked for, or, without one, what scx's cause says. A
/// size falls to zero at `at` and would be `radius` (zero or below) at the distance asked, so for
/// all but a cone (whose size changes with its slope) the two add up to that distance.
fn asked_of(cause: &OffsetSurfaceError, wall: Option<f64>) -> Option<f64> {
    wall.map(f64::abs).or(match cause {
        OffsetSurfaceError::Collapses { part, radius, at } if *part != Part::Apex => Some(at.abs() + radius.abs()),
        _ => None,
    })
}

/// Why a face's offset is refused, in plain words: what closes and at which distance, as main says
/// it ("the distance must be less than 4 mm"), or scx's own words for what is not a size.
fn face_cause(cause: &OffsetSurfaceError) -> String {
    let mm = crate::blend::trimmed_mm;
    match cause {
        OffsetSurfaceError::Collapses { part, at, .. } => {
            let closes = match part {
                Part::Radius => "its radius would shrink to nothing",
                Part::Tube => "the radius of its tube would shrink to nothing",
                Part::Apex => "the cone would close at its tip",
                Part::Round => "the radius of the round would shrink to nothing",
                Part::Fold { .. } | Part::Everywhere => "it curves too tightly, so it would fold over itself",
                // A part scx names that this list does not have yet: scx's own words.
                _ => return cause.to_string(),
            };
            format!("{closes} at {} mm; the distance must be less than that", mm(at.abs()))
        }
        OffsetSurfaceError::Spindle { major, minor } => format!(
            "its tube would have a radius of {} mm, more than the {} mm of the ring it runs round, so it would pass through itself; \
             the distance must be at least {} mm smaller",
            mm(*minor),
            mm(*major),
            mm(minor - major)
        ),
        other => other.to_string(),
    }
}

/// How many faces the first edge of `b` where three or more meet joins, in words, and its middle.
fn many_faces(b: Option<&Body>) -> Option<(String, [f64; 3])> {
    let brep = b?.scx().ok()?;
    let (edge, faces) = crate::scx::many_faces::first(brep)?;
    let p = scx_bodyq::edge_middle(brep, edge)?;
    Some((faces, [p.x, p.y, p.z]))
}

/// The face `face` of `b` as a message names it: "face N", N its number in `b`'s face order
/// counted from 1 (behaviour decision 98), or "a face" where it has none.
pub(crate) fn face_named(b: Option<&Body>, face: FaceId) -> String {
    match b.and_then(|b| b.face_index(face)) {
        Some(i) => format!("face {}", solidcraft_values::numbering::shown(i)),
        None => "a face".to_string(),
    }
}

/// scx's NoSolid on a shell in the user's words: what [`refused`] says where no thinner wall
/// builds, and the cause a thinner-wall hint names ([`shell_cause`]).
const NO_SOLID: &str = "the walls offset from this body do not close into a solid";

/// How far a selection point may be from the face it picks: the kernel's own picking reach.
fn pick_tolerance(b: &Body) -> f64 {
    b.size() * 1e-3 + 1e-6
}

/// The pick reach widened by the display chord deviation: a near-rim click picks the
/// nearest exact trimmed face, including on a curved wall.
pub(crate) fn exact_pick_reach(b: &Body) -> f64 {
    2.0 * pick_tolerance(b)
}

/// The face indices of `b` under the points `at`, within the exact picking reach.
pub(crate) fn picked(b: &Body, at: &[Vec3]) -> Result<Vec<usize>> {
    let reach = exact_pick_reach(b);
    let mut out = Vec::new();
    for &p in at {
        let face = b.face_within(p, reach)?.ok_or_else(|| KernelError::Invalid(format!("no face at {p}")))?;
        if !out.contains(&face) {
            out.push(face);
        }
    }
    Ok(out)
}

/// The scx ids of the faces `faces` (indices) of `b`.
fn ids(b: &Body, faces: &[usize]) -> Result<Vec<FaceId>> {
    faces.iter().map(|&f| b.face_id(f)).collect()
}

/// Refuses `made`, what `op` left of a body by moving its faces, where no solid of it is left: a
/// face moved onto or past the far side. Where another lump is left, that lump is the result.
/// scx refuses most of these itself, which says the same ([`leaves_no_solid`]).
pub(crate) fn solid_left(op: &str, made: &scx_brep::Brep) -> Result<()> {
    if made.faces().next().is_some() {
        return Ok(());
    }
    Err(nothing_left(op))
}

/// The refusal of `op`, an offset that leaves no solid.
pub(crate) fn no_room_left(op: &str) -> KernelError {
    KernelError::Invalid(format!("{op}: the face moves in too far: it leaves no room inside the body, so nothing of the body would be left"))
}

fn nothing_left(op: &str) -> KernelError {
    KernelError::Failed(format!("{op}: the face moves onto or past the far side, so nothing of the body would be left"))
}

/// The refusal of `op` where scx says that the move leaves no solid (`NoSolid`, PF8079), in the words of
/// [`solid_left`]; `None` for any other.
pub(crate) fn leaves_no_solid(op: &str, e: &scx_local::LocalError) -> Option<KernelError> {
    matches!(e, scx_local::LocalError::Refused(scx_local::LocalRefusal::Move(scx_local::MoveRefusal::NoSolid { .. }))).then(|| nothing_left(op))
}

/// `brep` and `changes` from operation `what` on `input`, held with its history over `[input]`, and
/// what scx warns of said on the feature, but for the kinds the caller says itself (`own`).
fn result(what: &str, input: &Body, done: scx_brep::op::Done<impl Sized>, own: impl Fn(&WarningKind) -> bool) -> Result<Body> {
    crate::scx::warned::say(what, Some(input), &done.report.warnings, own);
    let raised = done.report.raised;
    let out = Body::held(made(done.body, &done.changes, &[input.scx_held()?])?);
    crate::scx::warned::say_coarser(what, &out, &raised);
    Ok(out)
}

/// [`crate::shell`] on scx: walls of `thickness` inside, open at the selected faces (each
/// widened to the faces on its surface joined to it, a round wall stored in pieces).
pub(crate) fn shell(b: &Body, open: &[Vec3], thickness: f64) -> Result<Body> {
    if !(thickness.is_finite() && thickness > 1e-6) {
        return Err(KernelError::Invalid("shell thickness must be positive".into()));
    }
    b.require_brep("shell")?;
    let opened = crate::offset::with_same_surface(b, &picked(b, open)?);
    let open = ids(b, &opened)?;
    let brep = b.scx()?;
    let attempt = |t: f64| with_cx(|cx| scx_offset::shell(brep, &open, Length::from_mm(-t), Join::Extend, cx));
    let first = attempt(thickness);
    // The refusal is this call's failure, its code kept with the error whatever its words.
    if let Err(e) = &first {
        use solidcraft_kernel_api::runtime::{ErrorClass, FailureCode};
        let class = match e {
            OffsetError::Unsupported(OffsetUnsupported::TopologyChanges { .. }) => ErrorClass::Refusal,
            OffsetError::Unsupported(_) => ErrorClass::PortFailure,
            _ => ErrorClass::Refusal,
        };
        crate::route::runtime::record_failure(FailureCode {
            call: "shell",
            kind: FailureCode::OPS,
            operation: shell_error_name(e),
            class,
            row: None,
        });
    }
    match first {
        Ok(done) => {
            let gone = cavity_gone(b, &done.report.warnings, thickness);
            let openings = openings_said(b, &done.report.warnings);
            // Said by `cavity_gone` and `openings_said`.
            let out = result("shell", b, done, |k| {
                use scx_brep::op::NotHonoured as N;
                matches!(
                    k,
                    WarningKind::CavityGone
                        | WarningKind::RoundOpenedAcross
                        | WarningKind::PickNotHonoured { why: N::ShellWallsMeet | N::ShellCavityGone { .. } | N::ShellSealed | N::ShellNotOpened }
                )
            })?;
            openings.into_iter().for_each(crate::validation::notice);
            // Said only for a shell that built.
            for n in gone {
                crate::validation::feature_note_on(b, n);
            }
            Ok(out)
        }
        // A cavity that vanishes (NoSolid) or walls that part or cross (TopologyChanges) are
        // scx's intended refusals of the input, as the pin's: the user's error, with a hint.
        Err(
            e @ (OffsetError::WallTooThin { .. }
            | OffsetError::Collapses { .. }
            | OffsetError::NoSolid
            | OffsetError::NoRoom { .. }
            | OffsetError::BossInsetsPart { .. }
            | OffsetError::WallsMeetAcross { .. }
            | OffsetError::Unsupported(OffsetUnsupported::TopologyChanges { .. })),
        ) => {
            // A certified run of the same shell follows: its refusal is the one shown, so no
            // thinner wall is tried for this one (each is a whole shell).
            if crate::rigor::certified_retry_follows() {
                return Err(shell_said(refused_on(Some(b), "shell", Some(thickness), e)));
            }
            // A thinner wall is offered only where it builds and keeps a cavity: a trial whose
            // walls meet, or whose cavity is under the resolution, is the body as it was with a
            // gone-cavity warning, not a shell (t2 zzLG (b)).
            Err(shell_said(hinted_refusal_on(Some(b), e, thickness, |t| attempt(t).is_ok_and(|done| keeps_cavity(&done.report.warnings)))))
        }
        Err(e) => Err(shell_said(refused_on(Some(b), "shell", Some(thickness), e))),
    }
}

/// Whether a shell that built, with `warnings`, has its cavity: none of the warnings by which
/// scx says the cavity is gone and the body is returned as it was ([`cavity_gone`]).
pub(crate) fn keeps_cavity(warnings: &[scx_brep::op::Warning]) -> bool {
    use scx_brep::op::{NotHonoured, WarningKind};
    !warnings.iter().any(|w| {
        matches!(
            w.kind,
            WarningKind::CavityGone | WarningKind::PickNotHonoured { why: NotHonoured::ShellWallsMeet | NotHonoured::ShellCavityGone { .. } }
        )
    })
}

/// What a shell of `b` that built says of faces it opened otherwise than asked (scx PF7356): one
/// that stays closed, since the other faces' walls close the cavity before it (`ShellSealed`) or
/// for a reason scx can't tell (`ShellNotOpened`), and a round that went all the way across
/// (`RoundOpenedAcross`). Each names its faces by their numbers in `b`.
fn openings_said(b: &Body, warnings: &[scx_brep::op::Warning]) -> Vec<String> {
    use scx_brep::Entity;
    use scx_brep::op::{NotHonoured, WarningKind};
    let named = |kind: WarningKind| -> Option<String> {
        let mut any = false;
        let mut faces = std::collections::BTreeSet::new();
        for w in warnings.iter().filter(|w| w.kind == kind) {
            any = true;
            if let Entity::Face(f) = w.entity {
                faces.extend(b.face_index(f).map(solidcraft_values::numbering::shown));
            }
        }
        let list = faces.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
        any.then(|| match faces.len() {
            0 => "a face".to_string(),
            1 => format!("face {list}"),
            _ => format!("faces {list}"),
        })
    };
    let closed = |why| named(WarningKind::PickNotHonoured { why });
    let mut said = Vec::new();
    if let Some(f) = closed(NotHonoured::ShellSealed) {
        said.push(format!("shell: {f}, asked open, stays closed: the walls of the other faces close the hollow before it gets there"));
    }
    if let Some(f) = closed(NotHonoured::ShellNotOpened) {
        said.push(format!("shell: {f}, asked open, stays closed, and why could not be told: check the walls there"));
    }
    if let Some(f) = named(WarningKind::RoundOpenedAcross) {
        said.push(format!(
            "shell: the round asked open ({f}) is open all the way across: the walls beside it are so thick that they meet before they reach it"
        ));
    }
    said
}

/// The notes of a shell of `wall` on `b` that left no cavity (the owner's 12-12 ruling,
/// behaviour decision 32: geometry under the resolution is gone, with a warning, never
/// refused; scx PF6010), as typed data ([`crate::FeatureNote`], decision 95): the walls just
/// meet, so the cavity is flat (scx's `ShellWallsMeet` on each face asked open, or
/// `CavityGone` on the solid region of a closed shell), or the whole cavity is thinner than the
/// resolution (`ShellCavityGone` on each face asked open, or `CavityGone` on the deciding wall
/// of a closed shell). The body is returned as it was. One note per cause, naming every face
/// asked open that stays closed, by its index in `b`'s face order. A face scx names that `b`
/// cannot number is not dropped (t2 zzLG (c)): the note is then `unnumbered`, and its words say
/// every face asked open stays closed (which the body as it was makes true) without numbers.
pub(crate) fn cavity_gone(b: &Body, warnings: &[scx_brep::op::Warning], wall: f64) -> Vec<crate::FeatureNote> {
    use scx_brep::Entity;
    use scx_brep::op::{NotHonoured, WarningKind};
    /// The faces asked open a cause names, and whether one of them had no number in `b`.
    #[derive(Default)]
    struct Said {
        openings: Vec<usize>,
        unnumbered: bool,
    }
    let (mut meet, mut thin) = (None::<Said>, None::<Said>);
    for w in warnings {
        let (cause, opening) = match (w.kind, w.entity) {
            (WarningKind::PickNotHonoured { why: NotHonoured::ShellWallsMeet }, Entity::Face(f)) => (&mut meet, Some(f)),
            (WarningKind::PickNotHonoured { why: NotHonoured::ShellCavityGone { .. } }, Entity::Face(f)) => (&mut thin, Some(f)),
            (WarningKind::CavityGone, Entity::Region(_)) => (&mut meet, None),
            (WarningKind::CavityGone, _) => (&mut thin, None),
            _ => continue,
        };
        let said = cause.get_or_insert_with(Said::default);
        let Some(f) = opening else { continue };
        match b.face_index(f) {
            Some(i) if !said.openings.contains(&i) => said.openings.push(i),
            Some(_) => {}
            None => {
                log::warn!("shell: scx says face {f:?} asked open stays closed, but the shelled body has no such face");
                said.unnumbered = true;
            }
        }
    }
    let mut out = Vec::new();
    if let Some(Said { mut openings, unnumbered }) = meet {
        openings.sort_unstable();
        out.push(crate::FeatureNote::ShellWallsMeet { wall, openings, unnumbered });
    }
    if let Some(Said { mut openings, unnumbered }) = thin {
        openings.sort_unstable();
        out.push(crate::FeatureNote::ShellCavityGone { wall, openings, unnumbered });
    }
    out
}

/// The refusal of a shell of `thickness` that scx refused with `e` (a wall that leaves no
/// solid), with the first thinner wall that `builds` named ([`thinner_shell_hint`]). Where none
/// builds, the refusal is scx's own in the operation's words ([`refused`]), which names no wall
/// that was not built. A fold is the pin's WallFolds as it is, with no thinner wall tried.
#[cfg(test)]
pub(crate) fn hinted_shell_refusal(e: OffsetError, thickness: f64, builds: impl FnMut(f64) -> bool) -> KernelError {
    hinted_refusal_on(None, e, thickness, builds)
}

/// [`hinted_shell_refusal`] of a shell of `b`, whose faces and corners are named.
fn hinted_refusal_on(b: Option<&Body>, e: OffsetError, thickness: f64, builds: impl FnMut(f64) -> bool) -> KernelError {
    if let Some((said, at)) = parted_words(b, &e) {
        return parted_refusal(thickness, &said, builds).at(at);
    }
    // scx PF5742: a fold is the pin's WallFolds, which names its room as the largest wall and
    // gives no thinner-wall hint, so none is tried.
    if matches!(e, OffsetError::WallTooThin { limit: WallLimit::Fold, .. }) {
        return refused("shell", Some(thickness), e);
    }
    let (cause, largest) = shell_cause(&e, thickness);
    let cause = match &e {
        OffsetError::BossInsetsPart { .. } | OffsetError::WallsMeetAcross { .. } => boss_cause(&e, thickness),
        _ => cause.to_string(),
    };
    let first = refused("shell", Some(thickness), e);
    thinner_shell_hint(thickness, largest, &cause, first, builds)
}

/// The faces a shell's walls part, in words, with the place they name: `None` for a refusal of
/// another cause, and where scx doesn't say which faces part.
fn parted_words(b: Option<&Body>, e: &OffsetError) -> Option<(String, Placed)> {
    use scx_local::GapCause as G;
    let OffsetError::Unsupported(OffsetUnsupported::TopologyChanges { cause: Some(scx_offset::TopologyCause::Gap(gap)), .. }) = e else {
        return None;
    };
    if matches!(gap, G::NoCurve { .. } | G::NoPoint { .. } | G::OffSurface { .. }) { gap_words(b, *gap) } else { None }
}

/// The refusal of a shell of `thickness` whose walls part at a corner, `said` naming it (main's
/// #37063): the first of the thinner walls that `builds`, however wide the gap is (it doesn't
/// shrink in step with the wall), and what helps.
pub(crate) fn parted_refusal(thickness: f64, said: &str, mut builds: impl FnMut(f64) -> bool) -> KernelError {
    let mm = crate::blend::trimmed_mm;
    let thinner =
        thinner_walls(thickness, None).into_iter().find(|w| builds(*w)).map_or_else(String::new, |w| format!("; a wall of {} mm builds", mm(w)));
    KernelError::Invalid(format!(
        "shell: with a wall of {} mm {said}{thinner}; shell the body first, and round or shape that corner after the Shell",
        mm(thickness)
    ))
}

/// The shell's refusal `e`, its words kept with the shell's failure code ([`crate::failure::said`]).
fn shell_said(e: KernelError) -> KernelError {
    crate::failure::said(&e.to_string());
    e
}

/// The name of scx's shell error, for its failure code.
fn shell_error_name(e: &OffsetError) -> &'static str {
    match e {
        OffsetError::WallTooThin { .. } => "scx_offset::shell::WallTooThin",
        OffsetError::Collapses { .. } => "scx_offset::shell::Collapses",
        OffsetError::NoSolid => "scx_offset::shell::NoSolid",
        OffsetError::NoRoom { .. } => "scx_offset::shell::NoRoom",
        OffsetError::WallsTouch { .. } => "scx_offset::shell::WallsTouch",
        OffsetError::BossInsetsPart { .. } => "scx_offset::shell::BossInsetsPart",
        OffsetError::WallsMeetAcross { .. } => "scx_offset::shell::WallsMeetAcross",
        OffsetError::Unsupported(OffsetUnsupported::TopologyChanges { .. }) => "scx_offset::shell::TopologyChanges",
        OffsetError::Unsupported(_) => "scx_offset::shell::Unsupported",
        _ => "scx_offset::shell",
    }
}

/// Why a shell of `thickness` that left no solid was refused, in the user's words, and the
/// largest wall that leaves one where scx measures it (the wall less its overshoot).
pub(crate) fn shell_cause(e: &OffsetError, thickness: f64) -> (&'static str, Option<f64>) {
    match e {
        OffsetError::Collapses { short } => ("the wall's inner side closes up before it reaches that depth", Some(thickness - short)),
        // `room` is the bound, not a wall proved to build (#20781): the hint tries under it.
        // scx PF5742: a fold's `room` is the least inward radius of curvature, the wall at which
        // the face's offset begins to fold, as the pin's WallFolds names it (#20961); the shell
        // tries no thinner wall for a fold ([`hinted_shell_refusal`]).
        OffsetError::WallTooThin { room, limit: WallLimit::Fold, .. } => {
            ("the wall is thicker than a face curves, so the face's offset would fold there", Some(room.mm()))
        }
        OffsetError::WallTooThin { room, .. } => ("it leaves no room inside the body", Some(room.mm())),
        // scx 1115: an inward shell's wall the room test finds no room for (the pin's
        // `shell_with` WallLeavesNoRoom, PF4924). Its `deepest` is sampled, no bound, so the hint
        // tries half and a quarter of the wall, as the pin's hint does.
        OffsetError::NoRoom { .. } => ("it leaves no room inside the body", None),
        // scx PF4420, the pin's causes. Every wall thinner than `below` keeps the bosses' insets
        // crossing; at `largest` two opposite faces' insets meet, so the hint tries under it.
        OffsetError::BossInsetsPart { below, .. } => {
            ("the wall parts the insets of two bosses whose sides cross, so there is no offset where the sides meet", Some(below.mm()))
        }
        OffsetError::WallsMeetAcross { largest, .. } if is_half(thickness, largest.mm()) => {
            ("the wall is exactly half the width between two opposite faces of a boss, so their insets meet there", Some(largest.mm()))
        }
        OffsetError::WallsMeetAcross { largest, .. } => ("the wall reaches half the width between two opposite faces of a boss", Some(largest.mm())),
        _ => (NO_SOLID, None),
    }
}

/// Whether a wall of `thickness` is `half` the width between two faces, as main tells it (#17272).
fn is_half(thickness: f64, half: f64) -> bool {
    (thickness.abs() - half).abs() <= 1e-3
}

/// The cause of `e` (bosses whose insets part, or walls that meet across) for a wall of
/// `thickness`, with what to do about it: a wall under the limit the kernel names, or, where the
/// refused wall is exactly half the width, a wall to either side of it (#17272). Only at that wall
/// do the two insets lie on one plane, so it is not the largest that fits.
fn boss_cause(e: &OffsetError, thickness: f64) -> String {
    let (cause, limit) = shell_cause(e, thickness);
    match e {
        OffsetError::WallsMeetAcross { largest, .. } if is_half(thickness, largest.mm()) => {
            format!("{cause}; use a wall slightly thinner or slightly thicker than {} mm", crate::blend::trimmed_mm(largest.mm()))
        }
        _ => with_wall_limit(cause, limit),
    }
}

/// `cause` (a [`shell_cause`] of the bosses' insets or of opposite walls) with the limit the
/// kernel names, as main words it (#18284): "; a wall there must be thinner than {limit} mm".
fn with_wall_limit(cause: &str, limit: Option<f64>) -> String {
    match limit.filter(|l| l.is_finite() && *l > 0.0) {
        Some(l) => format!("{cause}; a wall there must be thinner than {} mm", crate::blend::trimmed_mm(l)),
        None => cause.to_string(),
    }
}

/// The walls tried under a refused one of `thickness`: from just under the wall the kernel
/// names as the largest (when it names one) down to half of it, else half and a quarter of the wall.
/// Three tries at most: each is a whole shell, and the dialog previews every edit.
pub(crate) fn thinner_walls(thickness: f64, largest: Option<f64>) -> Vec<f64> {
    let (base, steps): (f64, &[f64]) = match largest.filter(|l| l.is_finite() && *l > 0.0 && *l < thickness) {
        Some(l) => (l, &[0.95, 0.75, 0.5]),
        None => (thickness, &[0.5, 0.25]),
    };
    // Rounded to the micrometre first, so the wall tried is the wall the message names.
    steps.iter().map(|k| (base * k * 1e6).round() / 1e6).filter(|w| *w > 1e-6 && *w < thickness).collect()
}

/// The refusal of a shell of `thickness` with a hint that has been tried: the first of the
/// thinner walls that `builds` is the one named, so the wall the message offers does work.
/// `cause` is the kernel's reason in its words. Where none builds, `first` is kept as it is.
pub(crate) fn thinner_shell_hint(
    thickness: f64,
    largest: Option<f64>,
    cause: &str,
    first: KernelError,
    mut builds: impl FnMut(f64) -> bool,
) -> KernelError {
    let t = crate::blend::trimmed_mm(thickness);
    match thinner_walls(thickness, largest).into_iter().find(|w| builds(*w)) {
        Some(w) => {
            let w = crate::blend::trimmed_mm(w);
            KernelError::Invalid(format!("shell: the kernel refused a wall of {t} mm: {cause}; a wall of {w} mm builds"))
        }
        None => first,
    }
}

/// [`crate::offset_faces`] on scx: the faces `chosen` (indices in `b`'s face order) moved
/// `distance` along their outward normals.
pub(crate) fn offset_faces(b: &Body, chosen: &[usize], distance: f64) -> Result<Body> {
    offset_faces_warned(b, chosen, distance).map(|(moved, _)| moved)
}

/// [`offset_faces`] with scx's warnings, for a caller that says them ([`say_offset`]).
pub(crate) fn offset_faces_warned(b: &Body, chosen: &[usize], distance: f64) -> Result<(Body, Vec<scx_brep::op::Warning>)> {
    if !distance.is_finite() || distance.abs() > 1e6 {
        return Err(KernelError::Invalid("the offset distance must be finite and at most 1e6 mm".into()));
    }
    b.require_brep("offset faces")?;
    let asks: Vec<(FaceId, Length)> = ids(b, chosen)?.into_iter().map(|f| (f, Length::from_mm(distance))).collect();
    let done = with_cx(|cx| scx_offset::offset_faces(b.scx()?, &asks, Join::Extend, cx).map_err(|e| refused_on(Some(b), "offset faces", None, e)))?;
    solid_left("offset faces", &done.body)?;
    let warnings = done.report.warnings.to_vec();
    // Said by `say_offset`, for the feature alone (decision 172).
    let moved = |k: &WarningKind| {
        matches!(
            k,
            WarningKind::FaceUsedUp { .. } | WarningKind::EndedShort { .. } | WarningKind::PieceGone { .. } | WarningKind::LeftStanding { .. }
        )
    };
    Ok((result("offset", b, done, moved)?, warnings))
}

/// Says on the feature what an offset of `b`'s faces used up, and where it ended short (scx PF7500,
/// Brett's D163): call it once the result is made. A face has its index in `b`'s face order; one
/// `b` doesn't hold (`b` was healed first, and the id is new) is said without a number. `moved` is
/// the result: a separate piece the move left nothing of, and a face beside the moved one that it
/// went past (scx PF8520), are said too, but for a boss pushed into the face it stands on, which
/// is what was asked ([`pushed_in`]).
pub(crate) fn say_offset(b: &Body, moved: &Body, warnings: &[scx_brep::op::Warning]) {
    use scx_brep::Entity;
    use scx_brep::op::WarningKind;
    for w in warnings {
        let (Entity::Face(f), WarningKind::FaceUsedUp { at: [x, y, z], others, .. }) = (w.entity, w.kind) else { continue };
        let at = Vec3::new(x.mm(), y.mm(), z.mm());
        let face = b.face_index(f);
        if face.is_none() {
            crate::validation::warning_at(crate::failure::location::Site::point(at));
        }
        crate::validation::feature_note_on(b, crate::FeatureNote::OffsetUsedUp { at, face, others });
    }
    crate::validation::ended_short(warnings);
    let others: Vec<scx_brep::op::Warning> = warnings
        .iter()
        .filter(|w| match w.kind {
            WarningKind::PieceGone { .. } => true,
            WarningKind::LeftStanding { at, above, .. } => !(above.mm() > 0.0 && pushed_in(moved, w.entity, at.map(scx_brep::op::Mm::mm))),
            _ => false,
        })
        .copied()
        .collect();
    crate::scx::warned::say_all("offset", Some(b), &others);
    rounds_rolled_past(b, moved).into_iter().for_each(crate::validation::notice);
}

thread_local! {
    static KEPT_ROUNDS: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The rounds [`kept_rounds_scope`] named, until it is dropped, when those before it are back.
#[must_use = "the rounds are named only while the scope is kept"]
#[derive(Debug)]
pub struct KeptRounds {
    before: Vec<usize>,
}

impl Drop for KeptRounds {
    fn drop(&mut self) {
        KEPT_ROUNDS.with(|r| r.replace(std::mem::take(&mut self.before)));
    }
}

/// Every Offset Face this thread makes until the returned scope is dropped is told that the
/// faces `faces` of its body (in the body's face order) are rounds made keeping the far edges of
/// faces they are bigger than (main's #30685). scx rolls a round beside a moved face past such an
/// edge and has no way to keep it, so one that comes to end elsewhere is said on the feature
/// ([`rounds_rolled_past`]).
pub fn kept_rounds_scope(faces: Vec<usize>) -> KeptRounds {
    KeptRounds { before: KEPT_ROUNDS.with(|r| r.replace(faces)) }
}

/// What to say of the rounds [`kept_rounds_scope`] named on `b` that have other faces beside them
/// on `moved`, the body an Offset Face made of it: the move rolled them past an edge they kept.
fn rounds_rolled_past(b: &Body, moved: &Body) -> Vec<String> {
    use crate::history::FaceOrigin;
    use std::collections::BTreeSet;
    let kept: Vec<usize> = KEPT_ROUNDS.with(|r| r.borrow().iter().copied().filter(|&f| f < b.face_count()).collect());
    let Some(history) = moved.history().filter(|_| !kept.is_empty()) else { return Vec::new() };
    let origins = |f: usize| -> BTreeSet<usize> {
        let of = history.faces.get(f).map(|made| made.origins.as_slice()).unwrap_or_default();
        of.iter().filter_map(|o| if let FaceOrigin::Face { operand: 0, face } = o { Some(*face) } else { None }).collect()
    };
    // A round rolled again on another face is a new face to the history: it is known by its radius.
    let radius = |b: &Body, f: usize| match crate::surface_kind::face_surface(b, f) {
        Some(crate::FaceSurface::Cylinder { radius, .. } | crate::FaceSurface::Sphere { radius, .. }) => Some(radius),
        Some(crate::FaceSurface::Torus { minor, .. }) => Some(minor),
        _ => None,
    };
    let mut said = Vec::new();
    for round in kept {
        let mut again: Vec<usize> = (0..moved.face_count()).filter(|&f| origins(f).contains(&round)).collect();
        if again.is_empty()
            && let Some(r) = radius(b, round)
        {
            again = (0..moved.face_count()).filter(|&f| origins(f).is_empty() && radius(moved, f).is_some_and(|s| (s - r).abs() < 1e-9)).collect();
        }
        let was: BTreeSet<usize> = crate::surface_kind::face_neighbours(b, round).into_iter().collect();
        let now: BTreeSet<usize> =
            again.into_iter().flat_map(|f| crate::surface_kind::face_neighbours(moved, f)).flat_map(origins).filter(|&f| f != round).collect();
        if !now.is_empty() && now != was {
            said.push(format!(
                "offset faces: the round on face {} was made keeping the edges beside it; the move rolled it past one, as rounds can't keep such an edge through a move yet",
                solidcraft_values::numbering::shown(round)
            ));
        }
    }
    said
}

/// Whether the ledge at `at` is the rim of an opening in the face `entity` of `moved`: the moved face
/// lies inside that face's outline, as a boss's top pushed down into its plate does. `false`
/// where it can't be told, so that the face is said.
fn pushed_in(moved: &Body, entity: scx_brep::Entity, at: [f64; 3]) -> bool {
    let (scx_brep::Entity::Face(f), Ok(brep)) = (entity, moved.scx()) else { return false };
    let Some(f) = brep.face(f) else { return false };
    let mut nearest: Option<(f64, bool)> = None;
    for (l, record) in f.loops().zip(&f.record().loops) {
        let edges: Vec<usize> = l.uses().filter_map(|u| moved.edge_index(u.edge().id())).collect();
        let Ok(Some(near)) = moved.closest_to_point(&[], &edges, at) else { continue };
        if nearest.is_none_or(|(d, _)| near.distance < d) {
            nearest = Some((near.distance, record.is_outer(f.surface()) == Some(false)));
        }
    }
    nearest.is_some_and(|(_, inner)| inner)
}

/// Refuses a move of the one picked face `faces` of `body` where a second face lies on it at the
/// picked point `at` (main's #39345): two solids that touch, in one body. The point does not tell
/// which of the two is meant. `made` is `body` with the picked face moved, `other` makes it with
/// the other face moved instead. The two come to the same body only where neither changes it: each
/// goes into the solid beside it. A click in the window lands where a face can be seen, and only
/// one lies there.
///
/// # Errors
/// The two give different bodies, or the other's is not known; stopped work.
pub(crate) fn one_meant(op: &str, body: &Body, faces: &[usize], at: &[Vec3], made: &Body, other: impl FnOnce(usize) -> Result<Body>) -> Result<()> {
    /// The least cosine between the normals of two planes that lie on each other.
    const SAME_WAY: f64 = 1.0 - 1e-9;
    /// How much of the volume a body's own measure may differ by and still be the same.
    const SAME_VOLUME: f64 = 1e-9;
    let (&[face], &[at]) = (faces, at) else { return Ok(()) };
    use solidcraft_math::{PlaneGeom as _, Vec3Geom as _};
    if body.material_region_count() < 2 {
        return Ok(());
    }
    let Some(plane) = body.planar_face(face) else { return Ok(()) };
    let (normal, tol) = (plane.normal(), body.tolerance());
    let lies_on = |p: &solidcraft_values::Plane| -normal.dot(p.normal()) >= SAME_WAY && (p.origin - plane.origin).dot(normal).abs() <= tol;
    let there = body.faces_within(at, tol)?;
    let Some(second) = there.into_iter().map(|(g, _)| g).find(|&g| g != face && body.planar_face(g).is_some_and(|p| lies_on(&p))) else {
        return Ok(());
    };
    let before = body.measured_volume()?;
    let unchanged = |to: &Body| to.measured_volume().is_ok_and(|v| (v - before).abs() <= SAME_VOLUME * before.abs());
    if unchanged(made) {
        match other(second) {
            Ok(moved) if unchanged(&moved) => return Ok(()),
            Err(e) if crate::blend::cancelled() => return Err(e),
            _ => {}
        }
    }
    Err(KernelError::Invalid(format!("{op}: two faces of the body lie on each other at the picked point; pick the face where no other lies on it")))
}

/// The motion of [`transform_face`]: a turn of `angle` radians about `axis` through `origin`, then
/// `translate`, and what a tilt below the plate a block stands on does.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FaceTurn {
    pub translate: Vec3,
    pub origin: Vec3,
    pub axis: Vec3,
    pub angle: f64,
    pub at_plate: crate::AtPlate,
}

/// Move or turn the one face under `at` (not widened): the turn about `origin`/`axis` by
/// `angle`, then the move by `translate`.
pub(crate) fn transform_face(b: &Body, at: Vec3, by: FaceTurn) -> Result<Body> {
    const NAME: &str = "transform face";
    let _span = solidcraft_profile::span("kernel", "transform_face");
    b.require_brep(NAME)?;
    let chosen = b.face_within(at, exact_pick_reach(b))?.ok_or_else(|| KernelError::Invalid(format!("no face at {at}")))?;
    let made = match transform_numbered(b, chosen, by) {
        // Neighbours in several pieces on one surface can't follow a move that uses up a wall
        // between them, though the whole faces can (#41723): the body is healed first, as for
        // Offset Face. What moves without it is as it was, and the first refusal stands where the
        // healed body is no other or is refused too.
        Err(refusal) => {
            let whole = if crate::blend::cancelled() { None } else { transform_healed(b, at, chosen, by)? };
            whole.ok_or(refusal)?
        }
        Ok(made) => made,
    };
    if by.angle == 0.0 {
        // Moved the same way, a face that lies on this one goes into its own solid where this goes out.
        one_meant(NAME, b, &[chosen], &[at], &made, |second| transform_numbered(b, second, by))?;
    }
    Ok(made)
}

/// [`transform_face`] on `b` healed ([`crate::boolean_record::healed`]), its history over `b`.
/// `None` where healing joins no faces, where it joins the picked face `chosen` to another (more
/// than the picked face would move), and where the healed body is refused.
///
/// # Errors
/// The healing's; stopped work.
fn transform_healed(b: &Body, at: Vec3, chosen: usize, by: FaceTurn) -> Result<Option<Body>> {
    use crate::history::FaceOrigin;
    let healed = crate::boolean_record::healed(b)?.with_split_lines(b.splits.clone());
    if healed.face_count() == b.face_count() {
        return Ok(None);
    }
    let Some(face) = healed.face_within(at, exact_pick_reach(&healed))? else { return Ok(None) };
    let alone = healed
        .history()
        .and_then(|h| h.faces.get(face))
        .is_some_and(|f| matches!(f.origins.as_slice(), [FaceOrigin::Face { operand: 0, face }] if *face == chosen));
    if !alone {
        return Ok(None);
    }
    match transform_numbered(&healed, face, by) {
        Ok(moved) => Ok(Some(crate::record::after(moved, &healed, &crate::record::counts(&[b])).inherit_split_lines(&[b]))),
        Err(e) if crate::blend::cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// [`transform_face`] of the face numbered `chosen` in `b`'s face order.
fn transform_numbered(b: &Body, chosen: usize, by: FaceTurn) -> Result<Body> {
    const NAME: &str = "transform face";
    let FaceTurn { translate, origin, axis, angle, at_plate } = by;
    let face = b.face_id(chosen)?;
    let turn = angle != 0.0;
    let shift = translate.x != 0.0 || translate.y != 0.0 || translate.z != 0.0;
    if !turn && !shift {
        return Ok(b.unchanged_step());
    }
    let brep = b.scx()?;
    let refused = |e: scx_local::LocalError| {
        use scx_local::{LocalError, MoveUnsupported};
        if let LocalError::Unsupported(scx_local::LocalCause::Move(MoveUnsupported::StopAtPlate { .. })) = &e {
            return KernelError::Invalid(format!(
                "{NAME}: not supported yet: stopping this tilt at the plate the block stands on. Choose Cut In instead"
            ));
        }
        leaves_no_solid(NAME, &e).unwrap_or_else(|| KernelError::Failed(format!("{NAME}: {e}")))
    };
    // A strip too narrow to build comes first: it says what to do, whichever way scx met it.
    let refused = |e: scx_local::LocalError, motion: scx_local::Motion| {
        let moved = || Some((face, brep.face(face)?.surface().transformed(&motion.rigid()?).ok()?.0));
        narrow_strip(b, &e, || moved().map(|m| vec![m]))
            .map_or_else(|| refused(e), |(said, at)| KernelError::Invalid(format!("{NAME}: {said}")).at(at))
    };
    let at_plate = match at_plate {
        crate::AtPlate::CutIn => scx_local::AtPlate::CutIn,
        crate::AtPlate::Stop => scx_local::AtPlate::Stop,
        crate::AtPlate::AsBefore => scx_local::AtPlate::AsBefore,
    };
    let axis = || vector([axis.x, axis.y, axis.z]).normalized().ok_or_else(|| KernelError::Invalid(format!("{NAME}: a zero axis")));
    let (at, by) = (point([origin.x, origin.y, origin.z]), vector([translate.x, translate.y, translate.z]));
    // A turn and a shift are one rigid motion, the turn first: one rebuild, with no body between that may refuse.
    let motion = match (turn, shift) {
        (true, true) => scx_local::Motion::TurnThenShift { point: at, axis: axis()?, angle, shift: by },
        (true, false) => scx_local::Motion::Rotate { point: at, axis: axis()?, angle },
        (false, _) => scx_local::Motion::Translate(by),
    };
    let done = with_cx(|cx| scx_local::move_faces_with(brep, &[face], motion, at_plate, cx).map_err(|e| refused(e, motion)))?;
    // A motion that leaves the face where it was (a plane slid along itself, a face turned
    // about its own axis) changes nothing: the body as it was, with identity history.
    if done.changes.is_empty() {
        return Ok(b.unchanged_step());
    }
    solid_left(NAME, &done.body)?;
    Ok(result("face move", b, done, |_| false)?.with_split_lines(b.split_lines().cloned()).inherit_regularization_protection(b))
}

/// For each face of `b`, where it lies between the outside and an empty space the sheet encloses (a
/// closed sheet whose record tells the two apart): that space, and whether the face looks into it.
/// `None` for a face of an open sheet, of a solid, and of a closed sheet that records no inside.
pub(crate) fn closed_sides(b: &Body) -> Result<Vec<Option<(scx_brep::RegionId, bool)>>> {
    use scx_brep::FaceSide;
    let brep = b.scx()?;
    let of = |f: FaceId| {
        let f = brep.face(f)?;
        let [front, back] = [FaceSide::Front, FaceSide::Back].map(|side| f.shell(side).region());
        match [front.is_outside(), back.is_outside()] {
            [true, false] if !back.is_solid() => Some((back.id(), false)),
            [false, true] if !front.is_solid() => Some((front.id(), true)),
            _ => None,
        }
    };
    (0..b.face_count()).map(|i| b.face_id(i).map(of)).collect()
}

/// [`crate::thicken_to`] on scx: the sheet `b` grown by `thickness` along its natural normal
/// (negative: against it), or half each way when `symmetric`.
pub(crate) fn thicken(b: &Body, thickness: f64, symmetric: bool, side: crate::ThickenSide) -> Result<Body> {
    if !(thickness.is_finite() && thickness.abs() > 1e-9) {
        return Err(KernelError::Invalid("thickness must be non-zero".into()));
    }
    b.require_brep("thicken")?;
    // Main's limit, in its words.
    if thickness.abs() > 1e6 {
        return Err(KernelError::Invalid("thicken: the thickness must be at most 1000000 mm either way".into()));
    }
    // scx takes Out of a closed sheet that records its inside as its outside (D196). A step from before
    // that grew such a sheet the way its faces look.
    let turned =
        side == crate::ThickenSide::AsFacesLook && b.scx()?.regions().len() == 2 && closed_sides(b)?.iter().all(|f| matches!(f, Some((_, true))));
    let thickness = if turned { -thickness } else { thickness };
    let how = if symmetric {
        let half = Length::from_mm(thickness.abs() / 2.0);
        Thicken::Both { out: half, inside: half }
    } else if thickness > 0.0 {
        Thicken::Out(Length::from_mm(thickness))
    } else {
        Thicken::In(Length::from_mm(-thickness))
    };
    let mut done =
        with_cx(|cx| scx_offset::thicken(b.scx()?, how, Join::Extend, cx).map_err(|e| refused_on(Some(b), "thicken", Some(thickness.abs()), e)))?;
    if symmetric {
        both_skins_offset(&mut done.changes);
    }
    result("thicken", b, done, |_| false)
}

/// A symmetric thicken's new skin, made by scx as a copy of a sheet face, as that face's offset;
/// the other skin keeps the sheet face's id, as solidcore's history had it (one skin the face's
/// offset, the other the face itself, #16784).
fn both_skins_offset(changes: &mut scx_brep::Changes) {
    use scx_brep::{Entity, Origin, Origins};
    for (_, origins) in changes.faces.created.iter_mut() {
        if let [Origin::Face(g)] = origins.as_slice() {
            *origins = Origins::new(vec![Origin::Offset(Entity::Face(*g))]);
        }
    }
}

/// [`crate::offset_solid`] on scx: the closed solid `b` grown by `distance` along its faces'
/// outward normals (negative: shrunk), the convex edges extended or (`round`) rounded.
pub(crate) fn offset_solid(b: &Body, distance: f64, round: bool) -> Result<Body> {
    if !(distance.is_finite() && distance.abs() > 1e-9 && distance.abs() <= 1e6) {
        return Err(KernelError::Invalid("the offset distance must be non-zero and at most 1e6 mm".into()));
    }
    b.require_brep("offset")?;
    let join = if round { Join::Round } else { Join::Extend };
    let done =
        with_cx(|cx| scx_offset::offset_sheet(b.scx()?, Length::from_mm(distance), join, cx).map_err(|e| refused_on(Some(b), "offset", None, e)))?;
    result("offset", b, done, |_| false)
}

/// [`crate::draft`] on scx: the faces under the points `at` tilted by `angle` about their lines
/// on `neutral`, leaning in going along `pull`, the angle measured from `from`; the faces around
/// them extended or trimmed.
pub(crate) fn draft(b: &Body, at: &[Vec3], neutral: &solidcraft_values::Plane, pull: Vec3, angle: f64, from: DraftFrom) -> Result<Body> {
    draft_of(b, Draft::At(at), neutral, pull, angle, from)
}

/// What a draft's angle is measured from (behaviour decision 262). It differs only for a face that
/// leans already.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DraftFrom {
    /// Where the face stands, as solidcore turns it: the angle is added to its lean. 0 is refused.
    #[default]
    Face,
    /// The pull direction: the face leans by the angle, wherever it stood, and 0 stands it upright
    /// (behaviour decision 95). Only for drafts saved by the port's own builds that meant it so.
    Pull,
}

impl DraftFrom {
    fn ops(self, angle: f64) -> scx_local::DraftAngle {
        match self {
            Self::Pull => scx_local::DraftAngle::FromPull(angle),
            Self::Face => scx_local::DraftAngle::FromFace(angle),
        }
    }
}

/// Which faces [`draft`] tilts.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Draft<'a> {
    /// The faces at these points ([`picked`]).
    At(&'a [Vec3]),
    /// The faces with these numbers in the body's face order, as a feature that sorts the faces
    /// itself has them (Parting Draft): each once, so the faces drafted are exactly these.
    Numbered(&'a [usize]),
}

/// [`draft`] of the faces `faces` names.
pub(crate) fn draft_of(b: &Body, faces: Draft<'_>, neutral: &solidcraft_values::Plane, pull: Vec3, angle: f64, from: DraftFrom) -> Result<Body> {
    // Measured from the pull, 0° sets each picked face upright, parallel to the pull about its trace on
    // the neutral plane (scx PF5888, behaviour decision 95): one already upright is left as it is, a
    // tilted one is straightened and said so ([`straightened`]). Added to the face's lean it tilts
    // nothing, and is refused as on solidcore. The largest angle taken is a right angle less
    // 0.001 rad (89.9427°) either way.
    let past = !angle.is_finite() || angle.abs() >= MAX_DRAFT;
    match from {
        DraftFrom::Face if past || angle == 0.0 => return Err(KernelError::Invalid(DRAFT_ANGLES.into())),
        DraftFrom::Pull if past => return Err(KernelError::Invalid(DRAFT_RANGE.into())),
        _ => {}
    }
    let pull = vector([pull.x, pull.y, pull.z]).normalized().ok_or_else(|| KernelError::Invalid("pull direction".into()))?;
    let (x, y) = (neutral.x, neutral.y);
    let normal = [x.y * y.z - x.z * y.y, x.z * y.x - x.x * y.z, x.x * y.y - x.y * y.x];
    let frame = scx_num::frame::Frame::new(point([neutral.origin.x, neutral.origin.y, neutral.origin.z]), vector(normal), vector([x.x, x.y, x.z]))
        .ok_or_else(|| KernelError::Invalid("neutral plane".into()))?;
    if (vector(normal).normalized().map_or(0.0, |n| n.dot(*pull))).abs() < 1e-9 {
        return Err(KernelError::Failed("the neutral plane is parallel to the pull direction".into()));
    }
    b.require_brep("draft")?;
    let chosen = match faces {
        Draft::At(at) => ids(b, &picked(b, at)?)?,
        Draft::Numbered(faces) => {
            if let Some(f) = faces.iter().find(|&&f| f >= b.face_count()) {
                return Err(KernelError::Invalid(format!("draft: the body has no face {f}")));
            }
            let mut input: Vec<usize> = Vec::with_capacity(faces.len());
            for &f in faces {
                if !input.contains(&f) {
                    input.push(f);
                }
            }
            ids(b, &input)?
        }
    };
    let plane = scx_surface::Plane::new(frame);
    // scx_offset's draft carries the blends on the drafted faces (made again on the drafted
    // faces' new edges); with none beside them it is scx_local's draft, to the bit (PF2679).
    let done = with_cx(|cx| {
        scx_offset::draft_faces(b.scx()?, &chosen, &plane, pull, from.ops(angle), cx).map_err(|e| match e {
            OffsetError::Local(e) => {
                let place = moved_place(b, &chosen, &e);
                let drafted = || scx_local::draft_surfaces(b.scx().ok()?, &chosen, &plane, pull, from.ops(angle)).ok();
                match narrow_strip(b, &e, drafted) {
                    Some((said, at)) => KernelError::Invalid(format!("draft: {said}")).at(at.or(place)),
                    None => draft_refused(b, e).at(place),
                }
            }
            e => refused_on(Some(b), "draft", None, e),
        })
    })?;
    let mut said = straightened(b, &done.report.warnings, chosen.len() > 1);
    said.extend(used_up(b, &done.report.warnings));
    // Said by `straightened` and `used_up`.
    let out = result("draft", b, done, |k| {
        matches!(k, WarningKind::DraftStraightened { .. } | WarningKind::FaceUsedUp { .. } | WarningKind::EndedShort { lost: Some(_), .. })
    })?;
    // Said only for a draft that built.
    for n in said {
        crate::validation::feature_note_on(b, n);
    }
    Ok(out)
}

/// The largest draft angle taken, either way: a right angle less 0.001 rad (about 89.9427°).
const MAX_DRAFT: f64 = std::f64::consts::FRAC_PI_2 - 1e-3;
/// The refusal of an angle no draft takes, in solidcore's words.
const DRAFT_ANGLES: &str = "draft angle must be between −90° and 90°, and not 0°";
/// The refusal of an angle measured from the pull past [`MAX_DRAFT`], with the bound as it is.
pub(crate) const DRAFT_RANGE: &str = "draft angle must be less than about 89.9427° either way (a right angle less 0.001 rad)";

/// Each face of `b` a draft of 0° stood upright (scx's `DraftStraightened` warning, PF5888,
/// behaviour decision 95), by its index in `b`'s face order, with the signed draft it had
/// (radians, positive where its outward normal leaned toward the pull); `named` where several
/// faces were picked, so the notice names the face. A face already upright is not among them.
fn straightened(b: &Body, warnings: &[scx_brep::op::Warning], named: bool) -> Vec<crate::FeatureNote> {
    use scx_brep::Entity;
    use scx_brep::op::WarningKind;
    warnings
        .iter()
        .filter_map(|w| match (w.entity, w.kind) {
            (Entity::Face(f), WarningKind::DraftStraightened { tilt }) => {
                Some(crate::FeatureNote::DraftStraightened { face: b.face_index(f), tilt: tilt.rad(), named })
            }
            _ => None,
        })
        .collect()
}

/// Each face of `b` a draft left nothing of (scx's `EndedShort` with a lost face and `FaceUsedUp`,
/// PF7500, behaviour decision 152), by its index in `b`'s face order.
fn used_up(b: &Body, warnings: &[scx_brep::op::Warning]) -> Vec<crate::FeatureNote> {
    use scx_brep::Entity;
    use scx_brep::op::WarningKind;
    let place = |[x, y, z]: [scx_brep::op::Mm; 3]| Vec3::new(x.mm(), y.mm(), z.mm());
    warnings
        .iter()
        .filter_map(|w| match (w.entity, w.kind) {
            (_, WarningKind::EndedShort { at, reached, asked, lost: Some(f), .. }) => {
                let (at, reached, asked) = (place(at), reached.map(|r| r.mm()), asked.mm());
                Some(crate::FeatureNote::DraftEndedShort { at, reached, asked, face: b.face_index(f)? })
            }
            (Entity::Face(f), WarningKind::FaceUsedUp { at, others, .. }) => {
                Some(crate::FeatureNote::FaceUsedUp { at: place(at), face: b.face_index(f)?, others })
            }
            _ => None,
        })
        .collect()
}

/// Where scx's refusal `e` to move or draft faces `moved` of `b` is, and why where it says
/// ([`crate::offset_cause`]): of several faces it names, one of those moved first.
fn moved_place(b: &Body, moved: &[FaceId], e: &scx_local::LocalError) -> crate::failure::location::Placed {
    use crate::OffsetCause as Cause;
    use scx_local::{DraftRefusal, LocalError, LocalRefusal, ReplaceRefusal as R};
    // Two drafted walls that grow into each other: neither had a corner or an edge in common with
    // the other before. A wall that breaks into a face left as it was is another matter (a hole's
    // or a pocket's wall), and has no cause here.
    if let LocalError::Refused(LocalRefusal::Draft(DraftRefusal::BreaksThrough { face, hole, .. })) = e
        && moved.contains(face)
        && moved.contains(hole)
    {
        let face = b.face_index(*face);
        let site = crate::failure::location::Site { face, body: Some(b.clone()), ..Default::default() };
        return crate::failure::location::Placed { cause: face.map(|_| Cause::LoopsCross), ..site.into() };
    }
    let LocalError::Refused(LocalRefusal::Replace(why)) = e else { return Default::default() };
    let one_of = |faces: &[FaceId]| faces.iter().find(|&f| moved.contains(f)).or(faces.first()).and_then(|&f| b.face_index(f));
    let (face, cause) = match why {
        R::ConePastApex { face } => (b.face_index(*face), Some(Cause::FaceCloses)),
        R::ClosesBand { faces } => (one_of(faces), Some(Cause::EdgeVanishes)),
        R::EndsPassed { edge } => {
            let faces = b.edge_index(*edge).map(|e| crate::surfaces::use_faces(b, e)).unwrap_or_default();
            let moved: Vec<usize> = moved.iter().filter_map(|&f| b.face_index(f)).collect();
            (faces.iter().find(|f| moved.contains(f)).or(faces.first()).copied(), Some(Cause::EdgeVanishes))
        }
        R::LoopsCross { face } | R::LoopCrossesItself { face } => (b.face_index(*face), Some(Cause::LoopsCross)),
        R::GapDoesNotClose { faces, cause } => {
            let (at, why) = gap_place(b, *cause);
            let moved: Vec<usize> = moved.iter().filter_map(|&f| b.face_index(f)).collect();
            (at.iter().find(|f| moved.contains(f)).or(at.first()).copied().or_else(|| one_of(faces)), why)
        }
        _ => (None, None),
    };
    let site = crate::failure::location::Site { face, body: Some(b.clone()), ..Default::default() };
    crate::failure::location::Placed { cause: cause.filter(|_| face.is_some()), ..site.into() }
}

/// Words for scx's refusal `e` to move or draft flat faces of `b` onto `onto`, where such a face
/// passes or falls short of the end of a wall beside it by once to twice the resolution, so that a
/// strip that narrow would be left (scx PF11477, behaviour decision 264): how wide it is, where, and
/// what to do. scx names the edge that finds no end but not the strip, so its width is measured here
/// as scx decides it: from the wall's end, across the flat face it stands on, to the line where the
/// moved face meets that one. `None` for any other refusal, and where no such strip is found.
fn narrow_strip(b: &Body, e: &scx_local::LocalError, onto: impl FnOnce() -> Option<Vec<(FaceId, scx_surface::Surface)>>) -> Option<(String, Placed)> {
    use scx_local::{LocalCause, LocalError, LocalRefusal};
    use scx_surface::Surface;
    if !matches!(e, LocalError::Refused(LocalRefusal::Replace(_)) | LocalError::Unsupported(LocalCause::Replace(_) | LocalCause::Move(_))) {
        return None;
    }
    let brep = b.scx().ok()?;
    let zone = brep.resolution().zone().mm();
    let narrow = zone * (1.0 - 1e-6)..=2.0 * zone * (1.0 + 1e-6);
    let tol = scx_algo::geom::datum::Tolerances::of_model(brep.resolution(), scx_num::units::Length::from_mm(scx_num::tol::MODEL_SIZE_ESTIMATE));
    let mut least: Option<(f64, scx_num::vector3d::Point3)> = None;
    for (moved, new) in onto()? {
        let Surface::Plane(new) = new else { continue };
        for corner in brep.face(moved)?.uses().map(|u| u.start()) {
            for wall in corner.edges().filter(|w| w.fins().all(|f| f.face != moved)) {
                let end = if wall.start().id() == corner.id() { wall.end() } else { wall.start() };
                for ground in end.edges().flat_map(|x| x.fins()).map(|f| f.face).filter(|g| *g != moved && wall.fins().all(|f| f.face != *g)) {
                    let Some(Surface::Plane(ground)) = brep.face(ground).map(|f| f.surface()) else { continue };
                    let Ok(meet) = scx_algo::geom::datum::planes_meet(new.frame(), ground.frame(), &tol) else { continue };
                    let Some((wide, _)) = scx_num::line::line_point_distance(meet.origin, *meet.direction, end.point()) else { continue };
                    if narrow.contains(&wide) && least.is_none_or(|(w, _)| wide < w) {
                        least = Some((wide, end.point()));
                    }
                }
            }
        }
    }
    let (wide, at) = least?;
    let mm = crate::blend::trimmed_mm;
    Some(place(
        format!(
            "a strip only {} mm wide would be left at ({}, {}, {}), too narrow to build. Move the face by a little more or a little less, so that the strip is gone or wider; if one way is refused too, the other may build",
            mm(wide),
            mm(at.x),
            mm(at.y),
            mm(at.z)
        ),
        Site::at([at.x, at.y, at.z]),
    ))
}

/// The faces of `b` that scx's gap that does not close (PF7212) is at, by index (the two beside an
/// edge; none for a vertex, where three or more meet), and the cause it is: main's `LoopGap` where
/// the moved faces have no edge or corner in common.
pub(crate) fn gap_place(b: &Body, gap: scx_local::GapCause) -> (Vec<usize>, Option<crate::OffsetCause>) {
    use crate::OffsetCause as Cause;
    use scx_local::GapCause as G;
    let beside = |edge| b.edge_index(edge).map(|e| crate::surfaces::use_faces(b, e)).unwrap_or_default();
    match gap {
        G::EdgeVanishes { edge } => (beside(edge), Some(Cause::EdgeVanishes)),
        G::FaceCloses { face } => (b.face_index(face).into_iter().collect(), Some(Cause::FaceCloses)),
        G::NoCurve { edge } => (beside(edge), Some(Cause::LoopGap)),
        G::NoPoint { .. } => (Vec::new(), Some(Cause::LoopGap)),
        G::OffSurface { face, .. } => (b.face_index(face).into_iter().collect(), Some(Cause::LoopGap)),
        _ => (Vec::new(), None),
    }
}

/// What does not follow the moved faces of `b` at scx's gap, in the user's words, with the place
/// of the corner they name; `None` for a cause a newer scx adds.
pub(crate) fn gap_words(b: Option<&Body>, gap: scx_local::GapCause) -> Option<(String, Placed)> {
    use scx_local::GapCause as G;
    let corner = |vertex| {
        let p = b?.scx().ok()?.vertex(vertex)?.point();
        let [x, y, z] = [p.x, p.y, p.z].map(crate::blend::trimmed_mm);
        Some(place(format!("the corner at ({x}, {y}, {z})"), Site::at([p.x, p.y, p.z])))
    };
    let corner = |vertex| corner(vertex).unwrap_or_else(|| ("a corner".into(), Placed::default()));
    Some(match gap {
        G::EdgeVanishes { edge } => (format!("{} would shrink to nothing", edge_between(b, edge)), Placed::default()),
        G::FaceCloses { face } => (format!("{} would close to nothing between the faces beside it", face_named(b, face)), Placed::default()),
        G::NoCurve { edge } => (format!("the faces beside {} would no longer meet along it", edge_between(b, edge)), Placed::default()),
        G::NoPoint { vertex } => {
            let (corner, at) = corner(vertex);
            (format!("the faces round {corner} would no longer meet in one point"), at)
        }
        G::OffSurface { vertex, face } => {
            let (corner, at) = corner(vertex);
            (format!("{corner} would come off {}", face_named(b, face)), at)
        }
        _ => return None,
    })
}

/// How the offsets of `b`'s faces change its shape there, in the user's words, with the place they
/// name.
fn topology_words(b: Option<&Body>, cause: scx_offset::TopologyCause) -> (String, Placed) {
    use scx_offset::TopologyCause as T;
    let said = match cause {
        T::Gap(gap) => gap_words(b, gap),
        T::ThreadFlanksMeet { faces: [f, g] } => Some((
            format!(
                "{} and {}, two flanks of a thread, would meet, or leave less between them than can be told apart",
                face_named(b, f),
                face_named(b, g)
            ),
            Site { face: b.and_then(|b| b.face_index(f)), body: b.cloned(), ..Default::default() }.into(),
        )),
        T::LoopCrossesItself { face } => Some((format!("the outline of {} would cross itself", face_named(b, face)), on_face(b, face))),
        T::MayPass { face, passed } => Some((
            format!("{} would pass {}, which would be left where it is: move both, or move it less far", face_named(b, face), face_named(b, passed)),
            on_face(b, face),
        )),
        T::EdgesMeet { edges } => {
            let on = edges.iter().flatten().next().copied();
            let middle = on.and_then(|e| scx_bodyq::edge_middle(b?.scx().ok()?, e));
            let edge = b.and_then(|b| b.edge_index(on?));
            let point = middle.map(|p| Vec3::new(p.x, p.y, p.z));
            let what = on.map(|e| format!(" at {}", edge_between(b, e))).unwrap_or_default();
            Some((
                format!("two edges would come to lie on each other{what}, with nothing left between them: use a slightly larger or smaller distance"),
                Site { point, edge, body: b.cloned(), ..Default::default() }.into(),
            ))
        }
        T::ShellsMeet { on } => {
            let at = on.iter().flatten().find_map(|e| if let scx_brep::Entity::Face(f) = e { Some(*f) } else { None });
            let what = at.map(|f| format!(" at {}", face_named(b, f))).unwrap_or_default();
            Some((
                format!("a hollow would just touch another wall of the body{what}: use a slightly larger or smaller distance"),
                at.map(|f| on_face(b, f)).unwrap_or_default(),
            ))
        }
        T::CornerUndecided { face } => Some((
            format!(
                "it can't be told whether {} rounds a corner or cuts through it after the change: use a slightly larger or smaller distance",
                face_named(b, face)
            ),
            on_face(b, face),
        )),
        _ => None,
    };
    said.unwrap_or_else(|| ("the moved faces no longer meet as they did".into(), Placed::default()))
}

/// The place of the face `face` of `b`; none where `b` has no such face.
fn on_face(b: Option<&Body>, face: FaceId) -> Placed {
    Site { face: b.and_then(|b| b.face_index(face)), body: b.cloned(), ..Default::default() }.into()
}

/// The edge `edge` of `b` by the faces beside it, their numbers counted from 1 (behaviour
/// decision 98): "the edge between faces 2 and 5", or "an edge of face 2" for a face's own seam.
fn edge_between(b: Option<&Body>, edge: scx_brep::EdgeId) -> String {
    let mut faces = b.and_then(|b| Some(crate::surfaces::use_faces(b, b.edge_index(edge)?))).unwrap_or_default();
    faces.sort_unstable();
    faces.dedup();
    let shown = solidcraft_values::numbering::shown;
    match faces[..] {
        [f] => format!("an edge of face {}", shown(f)),
        [f, g] => format!("the edge between faces {} and {}", shown(f), shown(g)),
        _ => "an edge".into(),
    }
}

/// A largest draft angle in radians, in degrees to four places rounded toward zero, so that the
/// angle shown is within the limit too (rounding 84.99999° up to 85° could name one past it).
fn fitting_degrees(radians: f64) -> String {
    let degrees = radians * (180.0 / std::f64::consts::PI);
    format!("{:.4}", (degrees * 1e4).trunc() / 1e4)
}

/// The error for scx's refusal of a draft: a refusal is the input's (`Invalid`), in the
/// draft's words; a drafted wall scx does not build yet is told as such; anything else is the
/// kernel's failure. A drafted wall's net is typed since PF2645: refused where the wall's shape
/// allows none, unsupported where it was not made within its budget or aim.
fn draft_refused(b: &Body, e: scx_local::LocalError) -> KernelError {
    use scx_local::{DraftRefusal, DraftUnsupported, LocalCause, LocalError, LocalRefusal, MoveUnsupported, ReplaceRefusal};
    let face = |f: scx_brep::FaceId| face_named(Some(b), f);
    match e {
        // (a draft has no choice to cut in, so scx's words, which offer it, are not for it)
        LocalError::Unsupported(LocalCause::Move(MoveUnsupported::StopAtPlate { face: f })) => KernelError::Invalid(format!(
            "draft: not supported yet: {} would tilt below the face its block stands on; use a smaller draft angle",
            face(f)
        )),
        LocalError::Refused(LocalRefusal::Replace(ReplaceRefusal::ConePastApex { .. })) => {
            KernelError::Invalid(format!("draft: a drafted cone would close within the face: {}", e))
        }
        LocalError::Refused(LocalRefusal::Draft(DraftRefusal::WallNet { face: f, ref cause })) => KernelError::Invalid(format!(
            "draft: the drafted wall of {} cannot take that angle: its shape folds or runs along the pull there ({cause}); try a smaller angle",
            face(f)
        )),
        LocalError::Unsupported(LocalCause::Draft(DraftUnsupported::WallNet { face: f, ref cause })) => {
            KernelError::Failed(format!("not supported yet: draft: the drafted wall of {} is not built yet ({cause})", face(f)))
        }
        // A point of the face broken into, in the band the draft sweeps (scx RBE2, the pin's
        // `drafted_through` witness): the pin's words. A break-through proved by sections with
        // no such point keeps scx's words below.
        LocalError::Refused(LocalRefusal::Draft(DraftRefusal::BreaksThrough { through: Some(t), .. })) => {
            use crate::blend::trimmed_mm;
            KernelError::Invalid(format!(
                    "draft: the drafted face would cut through the face at ({}, {}, {}), which reaches at least {} mm past it without meeting it (a hole's or pocket's wall near the side); a draft only extends or trims the faces around the drafted face: use a smaller draft angle, or move that face farther from the drafted one",
                    trimmed_mm(t.at.x),
                    trimmed_mm(t.at.y),
                    trimmed_mm(t.at.z),
                    trimmed_mm(t.depth)
                )).at(crate::failure::location::Site::at([t.at.x, t.at.y, t.at.z]))
        }
        // Main's words (#29743), with the largest angle scx proves the face can turn by.
        LocalError::Refused(LocalRefusal::Draft(DraftRefusal::AngleTooSteep { clear: Some(largest), .. })) => KernelError::Invalid(format!(
            "draft: a drafted plane's line on the neutral plane is too near the pull for the draft angle; the face can turn by at most {}°",
            fitting_degrees(largest)
        )),
        // What does not follow the drafted faces, and where (scx PF7212).
        LocalError::Refused(LocalRefusal::Replace(ReplaceRefusal::GapDoesNotClose { cause, .. })) if gap_words(Some(b), cause).is_some() => {
            let (said, at) = gap_words(Some(b), cause).unwrap_or_default();
            KernelError::Invalid(format!("draft: {said}")).at(at)
        }
        LocalError::Refused(_) => KernelError::Invalid(format!("draft: {e}")),
        LocalError::Stopped => KernelError::Failed("draft: cancelled".into()),
        e => KernelError::Failed(format!("draft: {e}")),
    }
}
