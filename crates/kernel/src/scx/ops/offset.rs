//! Offsets: shell, thicken, offset faces, move/turn a face, draft.
//!
//! Each function answers the `HeldKernel`/`HeldBody` method of its name; `None` falls back to
//! solidcore (counted). Every refusal of scx falls back too, so a refusal the user sees (a wall
//! too thick, a draft too steep) is solidcore's, in its words and of the kind SolidCraft
//! searches on; the text here names the scx gap for the fallback count.
//!
//! - **shell**: `scx_offset::shell` with the wall inward (scx's negative thickness), the faces
//!   at the picks open. Inner walls are `Origin::Offset` of the faces they line.
//! - **thicken**: `scx_offset::thicken`, the side named by a point off the sheet along the
//!   normal solidcore reads ([`Thicken::Toward`]), or half each way (`Thicken::Both`, the
//!   sheet's own faces kept on the skin behind, as solidcore keeps them).
//! - **offset faces**: `scx_offset::offset_faces` with [`Join::Extend`], each picked face by the
//!   distance (positive grows the solid, as solidcore's).
//! - **transform face**: `scx_local::move_faces`, the turn and then the move, their changes
//!   composed ([`scx_brep::Changes::then`]).
//! - **draft**: `scx_local::draft_faces` (positive turns the outward normal toward the pull:
//!   solidcore's "leans in going along the pull").
//!
//! Picks resolve as solidcore's offsets resolve them: the face within the exact picking reach
//! (twice the body's size by 1e-3, plus 1e-6), widened to every face on the same surface joined
//! to it (a hole's two halves), then mapped to scx's faces.

use crate::scx::gaps::{Gap, unported};
use std::sync::Arc;

use scx_brep::FaceId;
use scx_num::units::Length;
use scx_num::vector3d::UnitVec3;
use scx_offset::{Join, Thicken};
use solidcraft_kernel_api::{BackendError, HeldBody, Vec3};

use crate::scx::{ScxBody, ScxKernel, made, ours, point, vector, with_cx};

/// A refusal of scx, named for the gap list: `Unsupported` for what scx does not build yet,
/// `Failed` for its refusals of the input (solidcore then gives its own).
fn scx_refused(op: &str, kind: scx_num::error::ErrorKind, e: impl std::fmt::Display) -> BackendError {
    use scx_num::error::ErrorKind;
    match kind {
        ErrorKind::Unsupported => unported(Gap::ScxRefuses, format!("{op}: {e}")),
        _ => BackendError::Failed(format!("scx {op}: {e} ({kind:?})")),
    }
}

/// The scx faces at `points`, picked as solidcore's offsets pick them (module docs): each point
/// within the exact reach of a face, each face with the faces on its surface joined to it.
fn picked(b: &ScxBody, points: &[Vec3]) -> Result<Vec<FaceId>, BackendError> {
    let body = &b.as_body();
    let reach = 2.0 * (body.size() * 1e-3 + 1e-6);
    let mut chosen: Vec<usize> = Vec::new();
    for &p in points {
        let f = body.face_within(p, reach).map_err(|e| BackendError::Failed(format!("scx picks: {e}")))?.ok_or_else(|| {
            BackendError::Invalid(format!("no face at ({}, {}, {})", p.x, p.y, p.z)).at(crate::failure::location::Site::at([p.x, p.y, p.z]).into())
        })?;
        if !chosen.contains(&f) {
            chosen.push(f);
        }
    }
    let chosen = crate::with_same_surface(body, &chosen);
    let mut out: Vec<FaceId> = Vec::new();
    for i in chosen {
        let f = b.ids().faces.get(i).copied().ok_or_else(|| BackendError::Failed(format!("scx picks: face {i} is not the body's")))?;
        if !out.contains(&f) {
            out.push(f);
        }
    }
    Ok(out)
}

pub(crate) fn shell(_k: &ScxKernel, body: &dyn HeldBody, open: &[Vec3], thickness: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    // Solidcore's shell takes a positive wall, inward; anything else is its refusal to give.
    if !(thickness.is_finite() && thickness > 1e-6) {
        return Some(Err(unported(Gap::RefusalWords, format!("shell: a wall of {thickness} mm, which solidcore refuses"))));
    }
    Some((|| {
        let b = ours(body)?;
        let open = picked(b, open)?;
        let done = with_cx(|cx| scx_offset::shell(&b.body, &open, Length::from_mm(-thickness), Join::Extend, cx))
            .map_err(|e| scx_refused("shell", e.kind(), &e))?;
        crate::scx::warned::say_all("shell", Some(&b.as_body()), &done.report.warnings);
        made(done.body, &done.changes, &[b])
    })())
}

/// Two faces of the sheet `body` that share an edge and face different ways (their uses of the
/// edge run the same way), by face id. A sheet like that has no one side to thicken to.
fn faces_facing_apart(body: &scx_brep::Brep) -> Option<(FaceId, FaceId)> {
    body.edges().find_map(|e| {
        let fins: Vec<_> = e.fins().collect();
        match fins[..] {
            [x, y] if x.face != y.face && x.sense == y.sense => Some((x.face, y.face)),
            _ => None,
        }
    })
}

/// The refusal of a sheet that has no one side to thicken to ([`faces_facing_apart`]), naming the
/// two faces.
pub(crate) fn one_side_to_thicken(body: &dyn HeldBody) -> Result<(), BackendError> {
    let b = ours(body)?;
    // A closed sheet that records its inside has a side to grow to however its faces look (scx PF11450).
    let sides = crate::offset_backend::closed_sides(&b.as_body()).map_err(|e| BackendError::Failed(e.to_string()))?;
    if sides.iter().all(Option::is_some) {
        return Ok(());
    }
    let Some((x, y)) = faces_facing_apart(&b.body) else { return Ok(()) };
    let index = |f: FaceId| b.ids().face_index(f).map_or_else(|| format!("{f:?}"), |i| i.to_string());
    let (x, y) = if b.ids().face_index(x) <= b.ids().face_index(y) { (index(x), index(y)) } else { (index(y), index(x)) };
    Err(BackendError::Invalid(format!(
        "not supported yet: thickening a sheet whose faces face different ways (faces {x} and {y}): turn them to one side with Reverse Normal first"
    )))
}

pub(crate) fn thicken(_k: &ScxKernel, body: &dyn HeldBody, thickness: f64, symmetric: bool) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    if !(thickness.is_finite() && thickness.abs() > 1e-9) {
        return Some(Err(unported(Gap::RefusalWords, format!("thicken by {thickness} mm, which solidcore refuses"))));
    }
    Some((|| {
        let b = ours(body)?;
        one_side_to_thicken(body)?;
        let how = if symmetric {
            let half = Length::from_mm(thickness.abs() / 2.0);
            Thicken::Both { out: half, inside: half }
        } else {
            // The side solidcore grows to: its normal of the sheet's first face, at a point of it.
            let sc = &b.as_body();
            let near = sc
                .closest_to_point(&[0], &[], centre(sc)?)
                .map_err(|e| BackendError::Failed(format!("scx thicken: a point of the sheet: {e}")))?
                .ok_or_else(|| BackendError::Failed("scx thicken: no point of the sheet's first face".into()))?;
            let at = Vec3::new(near.to[0], near.to[1], near.to[2]);
            let n = sc
                .face_normal_at(0, at)
                .map_err(|e| BackendError::Failed(format!("scx thicken: the sheet's normal: {e}")))?
                .ok_or_else(|| BackendError::Failed("scx thicken: no normal on the sheet's first face".into()))?;
            let len = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
            if !(len.is_finite() && len > 0.0) {
                return Err(BackendError::Failed("scx thicken: a zero normal on the sheet".into()));
            }
            // A step off the sheet small against its curvature, large against the resolution.
            let step = (sc.size() * 1e-3).max(1e-3) * thickness.signum() / len;
            // A closed sheet that records its inside grows outward, whichever way its faces look.
            let looks_in = matches!(crate::offset_backend::closed_sides(sc).map(|sides| sides.first().copied()), Ok(Some(Some((_, true)))));
            let step = if looks_in { -step } else { step };
            let p = [at.x + n.x * step, at.y + n.y * step, at.z + n.z * step];
            Thicken::Toward { point: point(p), thickness: Length::from_mm(thickness.abs()) }
        };
        let done = with_cx(|cx| scx_offset::thicken(&b.body, how, Join::Extend, cx)).map_err(|e| scx_refused("thicken", e.kind(), &e))?;
        crate::scx::warned::say_all("thicken", Some(&b.as_body()), &done.report.warnings);
        made(done.body, &done.changes, &[b])
    })())
}

/// The middle of the body's box.
fn centre(sc: &crate::Body) -> Result<[f64; 3], BackendError> {
    let bb = sc.exact_bounds().map_err(|e| BackendError::Failed(format!("scx: the sheet's box: {e}")))?;
    Ok([(bb.min.x + bb.max.x) / 2.0, (bb.min.y + bb.max.y) / 2.0, (bb.min.z + bb.max.z) / 2.0])
}

pub(crate) fn offset_faces(_k: &ScxKernel, body: &dyn HeldBody, at: &[Vec3], distance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    if !distance.is_finite() || distance.abs() > 1e6 {
        return Some(Err(unported(Gap::RefusalWords, format!("offset faces by {distance} mm, which solidcore refuses"))));
    }
    Some((|| {
        let b = ours(body)?;
        let faces = picked(b, at)?;
        let asks: Vec<(FaceId, Length)> = faces.iter().map(|&f| (f, Length::from_mm(distance))).collect();
        let done = with_cx(|cx| scx_offset::offset_faces(&b.body, &asks, Join::Extend, cx)).map_err(|e| {
            let gone = match &e {
                scx_offset::OffsetError::Local(e) => crate::offset_backend::leaves_no_solid("offset faces", e),
                scx_offset::OffsetError::NoSolid | scx_offset::OffsetError::NoRoom { .. } => {
                    Some(crate::offset_backend::no_room_left("offset faces"))
                }
                _ => None,
            };
            gone.map_or_else(|| scx_refused("offset_faces", e.kind(), &e), |gone| BackendError::Failed(gone.to_string()))
        })?;
        crate::offset_backend::solid_left("offset faces", &done.body).map_err(|e| BackendError::Failed(e.to_string()))?;
        crate::scx::warned::say_all("offset", Some(&b.as_body()), &done.report.warnings);
        made(done.body, &done.changes, &[b])
    })())
}

pub(crate) fn transform_face(
    _k: &ScxKernel,
    body: &dyn HeldBody,
    at: Vec3,
    translate: Vec3,
    origin: Vec3,
    axis: Vec3,
    angle: f64,
) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    Some((|| {
        let b = ours(body)?;
        let body = &b.as_body();
        // One face, not widened: solidcore's transform face moves the face picked alone.
        let reach = 2.0 * (body.size() * 1e-3 + 1e-6);
        let i = body.face_within(at, reach).map_err(|e| BackendError::Failed(format!("scx picks: {e}")))?.ok_or_else(|| {
            BackendError::Invalid(format!("no face at ({}, {}, {})", at.x, at.y, at.z))
                .at(crate::failure::location::Site::at([at.x, at.y, at.z]).into())
        })?;
        let face = b.ids().faces.get(i).copied().ok_or_else(|| BackendError::Failed(format!("scx picks: face {i} is not the body's")))?;
        let turn = angle != 0.0;
        let shift = translate.x != 0.0 || translate.y != 0.0 || translate.z != 0.0;
        let refused = |e: scx_local::LocalError| {
            crate::offset_backend::leaves_no_solid("transform face", &e)
                .map_or_else(|| scx_refused("transform_face (move_faces)", e.kind(), &e), |gone| BackendError::Failed(gone.to_string()))
        };
        with_cx(|cx| {
            let axis = || vector([axis.x, axis.y, axis.z]).normalized().ok_or_else(|| BackendError::Invalid("transform face: a zero axis".into()));
            let (at, by) = (point([origin.x, origin.y, origin.z]), vector([translate.x, translate.y, translate.z]));
            // A turn and a shift are one rigid motion, the turn first: one rebuild, with no body between that may refuse.
            let motion = match (turn, shift) {
                (true, true) => scx_local::Motion::TurnThenShift { point: at, axis: axis()?, angle, shift: by },
                (true, false) => scx_local::Motion::Rotate { point: at, axis: axis()?, angle },
                (false, true) => scx_local::Motion::Translate(by),
                // No motion: solidcore gives the body unchanged.
                (false, false) => return Err(unported(Gap::RefusalWords, "transform face: no motion (solidcore keeps the body)")),
            };
            let done = scx_local::move_faces(&b.body, &[face], motion, cx).map_err(refused)?;
            crate::offset_backend::solid_left("transform face", &done.body).map_err(|e| BackendError::Failed(e.to_string()))?;
            crate::scx::warned::say_all("face move", Some(&b.as_body()), &done.report.warnings);
            made(done.body, &done.changes, &[b])
        })
    })())
}

pub(crate) fn draft(
    _k: &ScxKernel,
    body: &dyn HeldBody,
    faces: &[Vec3],
    neutral: &solidcraft_kernel_api::Plane,
    pull: Vec3,
    angle: f64,
) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    if !angle.is_finite() || angle == 0.0 || angle.abs() >= std::f64::consts::FRAC_PI_2 - 1e-3 {
        return Some(Err(unported(Gap::RefusalWords, format!("draft by {angle} rad, which solidcore refuses"))));
    }
    Some((|| {
        let b = ours(body)?;
        let chosen = picked(b, faces)?;
        let pull: UnitVec3 =
            vector([pull.x, pull.y, pull.z]).normalized().ok_or_else(|| BackendError::Invalid("draft: the pull direction".into()))?;
        let (x, y) = (neutral.x, neutral.y);
        let frame = scx_num::frame::Frame::new(
            point([neutral.origin.x, neutral.origin.y, neutral.origin.z]),
            vector([x.y * y.z - x.z * y.y, x.z * y.x - x.x * y.z, x.x * y.y - x.y * y.x]),
            vector([x.x, x.y, x.z]),
        )
        .ok_or_else(|| BackendError::Invalid("draft: the neutral plane".into()))?;
        let plane = scx_surface::Plane::new(frame);
        let done = with_cx(|cx| scx_offset::draft_faces(&b.body, &chosen, &plane, pull, scx_local::DraftAngle::FromFace(angle), cx))
            .map_err(|e| scx_refused("draft (draft_faces)", e.kind(), &e))?;
        crate::scx::warned::say_all("draft", Some(&b.as_body()), &done.report.warnings);
        made(done.body, &done.changes, &[b])
    })())
}
