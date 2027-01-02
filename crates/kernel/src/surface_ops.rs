//! The router's surface operations on bodies (docs/design/kernel-layer.md §1): for each, the
//! router asks a registered kernel that holds every operand first, after solidcore's checks of
//! the inputs (`solidcraft_kernel_solidcore::checks`), and has the adapter adopt what it made;
//! else solidcore runs it.
//!
//! Faces taken out or away: [`copy_faces`], [`unstitch`], [`unstitch_edges`], [`remove_faces`],
//! [`reverse_faces`].
//! Faces added or grown: [`patch_edges`], [`patch_edges_report`], [`patch_edges_across`],
//! [`patch_edges_on_face`], [`extend`],
//! [`extend_surface`], [`extend_surface_growing_target`], [`blend_between`].
//! Bodies joined or reshaped: [`stitch`], [`stitch_sheets`], [`morph_surface`].

use std::sync::Arc;

use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::{BackendError, HeldBody, HeldKernel};

use crate::{Body, Continuity, Result};
use solidcraft_kernel_api::op_values::{MorphOptions, PatchReport, PatchSpec};
use solidcraft_kernel_solidcore as adapter;
use solidcraft_kernel_solidcore::{adopt, checks};

/// What the kernel interface gives back for one body made.
type Made = Option<std::result::Result<Arc<dyn HeldBody>, BackendError>>;

/// `what` on `bodies`, made by the registered kernel the route asks first for it when that kernel
/// holds (or imports) every body and `check` takes the inputs, with what the operation also gives back (`T`),
/// adopted by `adopt`. `None` when no kernel is asked, it does not hold a body (counted), or it
/// does not take the operation: solidcore runs it then, checking the inputs itself.
pub(crate) fn held_as<M, T>(
    bodies: &[&Body],
    what: &str,
    check: impl FnOnce() -> Result<()>,
    ask: impl FnOnce(&dyn HeldKernel, &[&dyn HeldBody]) -> Option<std::result::Result<M, BackendError>>,
    adopt: impl FnOnce(M) -> Result<T>,
) -> Option<Result<T>> {
    let operands = match crate::held_kernel::holds_all(bodies, what)? {
        Ok(operands) => operands,
        Err(e) => return Some(Err(e)),
    };
    let held: Vec<&dyn HeldBody> = operands.iter().map(crate::held_kernel::Operand::held).collect();
    if let Err(e) = check() {
        return Some(Err(e));
    }
    Some(crate::held_kernel::ask(what, |k| ask(k, &held))?.and_then(adopt))
}

/// [`held_as`] on one body, adopting the body made from it (`adopt::made_from`).
fn held_one(
    body: &Body,
    what: &str,
    check: impl FnOnce() -> Result<()>,
    ask: impl FnOnce(&dyn HeldKernel, &dyn HeldBody) -> Made,
) -> Option<Result<Body>> {
    held_as(&[body], what, check, |k, held| ask(k, *held.first()?), |made| adopt::made_from(made, body))
}

/// Morph `target` by mapping `base`'s face `base_face` onto `control`'s face `control_face`
/// ([`adapter::morph_surface`]).
///
/// # Errors
/// The run was cancelled, or the kernel's refusal (a face out of range, a map it cannot make).
pub fn morph_surface(target: &Body, base: &Body, base_face: usize, control: &Body, control_face: usize, options: &MorphOptions) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::OffsetFaces);
    if adapter::watch::cancelled() {
        return Err(adapter::watch::cancelled_error("morph"));
    }
    let bodies = [target, base, control];
    // The faces by the kernel's ids: a face it gives no id for leaves the morph to solidcore.
    let ask = |k: &dyn HeldKernel, held: &[&dyn HeldBody]| {
        let kernel = k.backend().0;
        let faces = match &options.faces {
            Some(f) if !f.is_empty() => Some(adopt::face_ids(target, kernel, f)?),
            _ => None,
        };
        let (base_id, control_id) = (adopt::face_ids(base, kernel, &[base_face])?, adopt::face_ids(control, kernel, &[control_face])?);
        let ([t, b, c], [bf], [cf]) = (held, base_id.as_slice(), control_id.as_slice()) else { return None };
        k.morph(*t, *b, *bf, *c, *cf, &adopt::held_morph(options, faces))
    };
    if let Some(made) = held_as(&bodies, "morph", || Ok(()), ask, |made| adopt::made_of(made, &bodies)) {
        return made;
    }
    crate::held_kernel::reran("morph", || adapter::morph_surface(target, base, base_face, control, control_face, options))
}

/// A surface filling a closed loop of a body's edges, each picked by a point on it
/// ([`adapter::patch_edges`]).
///
/// # Errors
/// The kernel's refusal (no loop picked, one it cannot fill).
pub fn patch_edges(body: &Body, at: &[Vec3]) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    if let Some(made) = held_one(body, "patch", || checks::patch_edges(at), |k, h| k.patch_edges(h, at)) {
        return made;
    }
    crate::held_kernel::reran("patch", || adapter::patch_edges(body, at))
}

/// [`patch_edges`] as `spec` asks (how the patch meets the faces beside the loop, the points it
/// passes through, its crown), and what the fill achieved ([`adapter::patch_edges_report`]).
///
/// # Errors
/// The kernel's refusal (no loop picked, a value out of range, a loop it cannot fill so).
pub fn patch_edges_report(body: &Body, at: &[Vec3], spec: &PatchSpec) -> Result<(Body, PatchReport)> {
    let ask = |k: &dyn HeldKernel, held: &[&dyn HeldBody]| k.patch_edges_with(*held.first()?, at, spec);
    let adopt = |(made, report)| Ok((adopt::made_from(made, body)?, report));
    if let Some(made) = held_as(&[body], "patch", || checks::patch_edges_with(at, spec), ask, adopt) {
        return made;
    }
    crate::held_kernel::reran("patch", || adapter::patch_edges_report(body, at, spec))
}

/// [`patch_edges_report`] on a loop that may run over several of the surfaces `bodies`, the first
/// among them: those it runs over are sewn together for it ([`adapter::patch_edges_across`]), each
/// step by the kernel that holds them. The others are not touched, whoever holds them.
///
/// # Errors
/// As [`patch_edges_report`], the stitch's refusal, and surfaces of two kernels.
pub fn patch_edges_across(bodies: &[&Body], at: &[Vec3], spec: &PatchSpec) -> Result<(Body, PatchReport)> {
    let parts = adapter::patch_parts(bodies, at)?;
    if let [one] = parts[..] {
        return patch_edges_report(one, at, spec);
    }
    if parts.iter().any(|b| b.held_body().is_some()) {
        crate::held_kernel::one_kernel(&parts, "patch")?;
        return patch_edges_report(&stitch(&parts, 0.0)?, at, spec);
    }
    crate::held_kernel::only_solidcore(&parts, "patch")?;
    patch_edges_report(&adapter::stitch(&parts, 0.0)?, at, spec)
}

/// [`patch_edges_across`] on picks that may lie on several closed loops apart from each other, a
/// patch for each ([`adapter::patch_loops_across_with`]), each step by the kernel that holds the
/// surfaces.
///
/// # Errors
/// As [`patch_edges_across`], and points to pass through with several loops.
pub fn patch_loops_across(bodies: &[&Body], at: &[Vec3], spec: &PatchSpec) -> Result<Vec<(Body, PatchReport)>> {
    let sew = |parts: &[&Body]| {
        if parts.iter().any(|b| b.held_body().is_some()) {
            crate::held_kernel::one_kernel(parts, "patch")?;
            return stitch(parts, 0.0);
        }
        crate::held_kernel::only_solidcore(parts, "patch")?;
        adapter::stitch(parts, 0.0)
    };
    adapter::patch_loops_across_with(bodies, at, spec, patch_edges_across, sew)
}

/// One rim of `body` closed on `support`'s face `face`, to `tolerance`
/// ([`adapter::patch_edges_on_face`]).
///
/// # Errors
/// The kernel's refusal (picks or a tolerance out of range, a rim not on the face).
pub fn patch_edges_on_face(body: &Body, at: &[Vec3], support: &Body, face: usize, tolerance: f64) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    let bodies = [body, support];
    let ask = |k: &dyn HeldKernel, held: &[&dyn HeldBody]| {
        let ids = adopt::face_ids(support, k.backend().0, &[face])?;
        let ([hb, hs], [id]) = (held, ids.as_slice()) else { return None };
        k.patch_edges_on_face(*hb, at, *hs, *id, tolerance)
    };
    let check = || checks::patch_edges_on_face(at, tolerance);
    if let Some(made) = held_as(&bodies, "supported cap", check, ask, |made| adopt::made_of(made, &bodies)) {
        return made;
    }
    crate::held_kernel::reran("supported cap", || adapter::patch_edges_on_face(body, at, support, face, tolerance))
}

/// A body's faces as a surface body: a closed solid becomes a closed surface, the same faces,
/// edges and vertices with nothing inside ([`adapter::as_surface`]).
///
/// # Errors
/// The kernel's refusal (a mesh body).
pub fn as_surface(body: &Body) -> Result<Body> {
    if let Some(made) = held_one(body, "as surface", || Ok(()), |k, h| k.as_surface(h)) {
        return made;
    }
    crate::held_kernel::reran("as surface", || adapter::as_surface(body))
}

/// [`as_surface`] undone: the closed shells of a surface body round material again, its open ones
/// as they were ([`adapter::fill_closed_shells`]).
///
/// # Errors
/// The kernel's refusal (a mesh body).
pub fn fill_closed_shells(body: &Body) -> Result<Body> {
    crate::held_kernel::reran("fill closed shells", || adapter::fill_closed_shells(body))
}

/// Faces of a body, picked by points on them, copied out as a surface body ([`adapter::copy_faces`]).
///
/// # Errors
/// The kernel's refusal (no faces picked).
pub fn copy_faces(body: &Body, at: &[Vec3]) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    if let Some(made) = held_one(body, "copy faces", || checks::copy_faces(at), |k, h| k.copy_faces(h, at)) {
        return made;
    }
    crate::held_kernel::reran("copy faces", || adapter::copy_faces(body, at))
}

/// A body's faces taken apart: each picked face its own surface body, and the faces left, if
/// any, one surface body ([`adapter::unstitch`]).
///
/// # Errors
/// The kernel's refusal (a body of one face).
pub fn unstitch(body: &Body, at: &[Vec3]) -> Result<(Vec<Body>, Option<Body>)> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Split);
    let ask = |k: &dyn HeldKernel, held: &[&dyn HeldBody]| k.unstitch(*held.first()?, at);
    let adopt = |(pieces, rest): (Vec<Arc<dyn HeldBody>>, Option<Arc<dyn HeldBody>>)| {
        Ok((adopt::pieces(pieces, body)?, rest.map(|m| adopt::made_from(m, body)).transpose()?))
    };
    if let Some(made) = held_as(&[body], "unstitch", || Ok(()), ask, adopt) {
        return made;
    }
    crate::held_kernel::reran("unstitch", || adapter::unstitch(body, at))
}

/// A body opened along the picked edges: each picked edge an open edge of each face it bounded,
/// and each set of faces the cuts separate off a surface body of its own; the faces left, one body
/// ([`adapter::unstitch_edges`]). Solidcore runs it: no kernel interface takes it yet.
///
/// # Errors
/// The kernel's refusal (a point near no edge, an edge open already, a solid with a cavity).
pub fn unstitch_edges(body: &Body, at: &[Vec3]) -> Result<(Vec<Body>, Option<Body>)> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Split);
    crate::held_kernel::reran("unstitch edges", || adapter::unstitch_edges(body, at))
}

/// A surface body with the picked faces turned over ([`adapter::reverse_faces`]).
///
/// # Errors
/// The kernel's refusal (a solid, whose faces face out).
pub fn reverse_faces(body: &Body, at: &[Vec3]) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    let check = || checks::reverse_faces(body.is_surface());
    if let Some(made) = held_one(body, "reverse normal", check, |k, h| k.reverse_faces(h, at)) {
        return made;
    }
    crate::held_kernel::reran("reverse normal", || adapter::reverse_faces(body, at))
}

/// A body with the faces `faces` (indices in its face order) taken away and the gap left open
/// ([`adapter::remove_faces`]).
///
/// # Errors
/// The kernel's refusal (no faces given, or every face).
pub fn remove_faces(body: &Body, faces: &[usize]) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::OffsetFaces);
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.remove_faces(h, &adopt::face_ids(body, k.backend().0, faces)?);
    if let Some(made) = held_one(body, "delete face", || checks::remove_faces(faces), ask) {
        return made;
    }
    crate::held_kernel::reran("delete face", || adapter::remove_faces(body, faces))
}

/// Surface bodies sewn along edges that coincide within `tol` ([`adapter::stitch`]).
///
/// # Errors
/// The kernel's refusal (no bodies, or ones it cannot sew).
pub fn stitch(bodies: &[&Body], tol: f64) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    checks::stitch(bodies.len())?;
    if let Some(made) = held_as(bodies, "stitch", || Ok(()), |k, held| k.stitch(held, tol), |made| adopt::made_of(made, bodies)) {
        return made;
    }
    crate::held_kernel::reran("stitch", || adapter::stitch(bodies, tol))
}

/// [`stitch`] for sheets a user sees each side of ([`adapter::surfaces::stitch_sheets`]).
///
/// # Errors
/// Those of [`stitch`].
pub fn stitch_sheets(bodies: &[&Body], tol: f64) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    checks::stitch(bodies.len())?;
    crate::held_kernel::reran("stitch", || adapter::surfaces::stitch_sheets(bodies, tol))
}

/// [`stitch`], the faces numbered by the `rank` of the body each came from
/// ([`adapter::surfaces::stitch_ranked`]).
///
/// # Errors
/// [`stitch`]'s.
pub fn stitch_ranked(bodies: &[&Body], tol: f64, rank: &[usize]) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    checks::stitch(bodies.len())?;
    crate::held_kernel::reran("stitch", || adapter::surfaces::stitch_ranked(bodies, tol, rank))
}

/// The body each face of `bodies` sewn as [`stitch`] sews them comes from, in face order
/// ([`adapter::surfaces::stitch_order`]).
///
/// # Errors
/// The kernel's refusal (no bodies, or ones it cannot sew).
pub fn stitch_order(bodies: &[&Body], tol: f64) -> Result<Option<Vec<usize>>> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    checks::stitch(bodies.len())?;
    crate::held_kernel::reran("stitch", || adapter::surfaces::stitch_order(bodies, tol))
}

/// Sew for the explicit Sew command at its requested gap limit.
///
/// # Errors
/// The kernel's refusal when the bodies cannot be sewn.
pub fn stitch_at_requested_tolerance(bodies: &[&Body], tol: f64) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    checks::stitch(bodies.len())?;
    crate::held_kernel::reran("stitch", || adapter::surfaces::stitch_at_requested_tolerance(bodies, tol))
}

/// [`stitch_at_requested_tolerance`], joining sheets at a seam as [`stitch_sheets`] does.
///
/// # Errors
/// The kernel's refusal when the bodies cannot be sewn.
pub fn stitch_sheets_at_requested_tolerance(bodies: &[&Body], tol: f64) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    checks::stitch(bodies.len())?;
    crate::held_kernel::reran("stitch", || adapter::surfaces::stitch_sheets_at_requested_tolerance(bodies, tol))
}

/// Surface bodies sewn as [`stitch`] sews them (with `requested`, as
/// [`stitch_at_requested_tolerance`]), a result whose shells close staying a surface with nothing
/// inside ([`adapter::surfaces::stitch_as_surface`]). With `one_way`, sheets are joined at a seam as
/// [`stitch_sheets`] does.
///
/// # Errors
/// The kernel's refusal when the bodies cannot be sewn.
pub fn stitch_as_surface(bodies: &[&Body], tol: f64, requested: bool, one_way: bool) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    checks::stitch(bodies.len())?;
    crate::held_kernel::reran("stitch", || adapter::surfaces::stitch_as_surface(bodies, tol, requested, one_way))
}

/// Bodies sewn as [`stitch_at_requested_tolerance`] sews them, except that two solids meeting over
/// whole flat faces become one, without those faces ([`adapter::stitch_joining_solids`]).
///
/// # Errors
/// The kernel's refusal: solids that meet over a part of a face or not at all, or bodies that
/// cannot be sewn.
pub fn stitch_joining_solids(bodies: &[&Body], tol: f64, stays_surface: bool, one_way: bool) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    checks::stitch(bodies.len())?;
    crate::held_kernel::reran("stitch", || adapter::stitch_joining_solids(bodies, tol, stays_surface, one_way))
}

/// A planar surface's picked straight edges moved outward by `distance` ([`adapter::extend`]).
///
/// # Errors
/// The kernel's refusal (a distance not positive, a surface it cannot extend).
pub fn extend(body: &Body, at: &[Vec3], distance: f64) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Extrude);
    if let Some(made) = held_one(body, "extend", || checks::extend(distance), |k, h| k.extend_edges(h, at, distance)) {
        return made;
    }
    crate::held_kernel::reran("extend", || adapter::extend(body, at, distance))
}

/// The boundary edges of `body` picked by points on them, extended as `opts` says
/// ([`adapter::extend_surface`]). Its results are numbered with the offset family
/// ([`crate::result_versions::Family::Offset`]): a saved result keeps that family's number in its
/// tag, so a change to what it makes (one `offset-` file in `result_versions/pending/`) rebuilds
/// saved Surface Extend and Midsurface features once.
///
/// # Errors
/// The kernel's refusal (no edge at a point, an extension it cannot make).
pub fn extend_surface(body: &Body, at: &[Vec3], opts: &adapter::ExtendOptions<'_>) -> Result<Body> {
    crate::result_versions::mark_family(crate::result_versions::Family::Offset);
    adapter::extend_surface(body, at, opts)
}

/// [`extend_surface`] up to a body whose faces it stops on grow to meet it where it would miss
/// them ([`adapter::extend_surface_growing_target`]), with the target grown, when it was. Of the
/// offset family as [`extend_surface`] is: the crate root's re-export of the adapter's function
/// marked no family, so a saved Surface Extend that grew its target named no offset number.
///
/// # Errors
/// The kernel's refusal, as [`extend_surface`]'s.
pub fn extend_surface_growing_target(body: &Body, at: &[Vec3], opts: &adapter::ExtendOptions<'_>) -> Result<(Body, Option<Body>)> {
    crate::result_versions::mark_family(crate::result_versions::Family::Offset);
    adapter::extend_surface_growing_target(body, at, opts)
}

/// [`extend_surface`], with what the caller may want to say about the extension
/// ([`adapter::extend_surface_noted`]: an extension by a distance met at the side's middle only,
/// where it could not be met all along the edge; a tangent extension that follows the surface,
/// bending, where it could not run off flat; one that could not be checked for running back
/// through the face it extends; a face back on its bounds left apart from the faces beside it; one
/// up to a whole body that ends past it).
///
/// # Errors
/// Those of [`extend_surface`].
pub fn extend_surface_noted(body: &Body, at: &[Vec3], opts: &adapter::ExtendOptions<'_>) -> Result<(Body, Vec<crate::ExtendNote>)> {
    crate::result_versions::mark_family(crate::result_versions::Family::Offset);
    adapter::extend_surface_noted(body, at, opts)
}

/// Where the sheet `out`, extended from `body`, now runs through another of its own faces
/// ([`adapter::extension_crossings`]): a point for each pair of faces that did not cross before.
///
/// # Errors
/// The work was stopped.
pub fn extension_crossings(body: &Body, out: &Body) -> Result<Vec<Vec3>> {
    adapter::extension_crossings(body, out)
}

/// A blend surface between edge chains of two bodies, sewn to them when `stitch` says, with the
/// largest gap left at its boundaries ([`adapter::blend_between`]).
///
/// # Errors
/// The kernel's refusal (stations or points out of range, chains it cannot blend).
#[allow(clippy::too_many_arguments)]
pub fn blend_between(
    a: &Body,
    picks_a: &[Vec3],
    b: &Body,
    picks_b: &[Vec3],
    orders: [Continuity; 2],
    crown: [f64; 2],
    align: Option<[Vec3; 2]>,
    seam: Option<[Vec3; 2]>,
    samples: usize,
    stitch: bool,
) -> Result<(Body, f64)> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    let bodies = [a, b];
    let orders_held = orders.map(|o| u8::try_from(o.order()).unwrap_or(u8::MAX));
    let ask = |k: &dyn HeldKernel, held: &[&dyn HeldBody]| {
        let [ha, hb] = held else { return None };
        k.blend_between(*ha, picks_a, *hb, picks_b, orders_held, crown, align, seam, samples)
    };
    let adopt = |(made, gap): (Arc<dyn HeldBody>, f64)| adopt::made_of(made, &bodies).map(|blend| (blend, gap));
    let check = || checks::blend_between(samples, align, seam);
    if let Some(made) = held_as(&bodies, "blend", check, ask, adopt) {
        let (blend, gap) = made?;
        if !stitch {
            return Ok((blend, gap));
        }
        // Sewn as solidcore's blend is, by the same kernel; the plain fit is solidcore's.
        let plain = || adapter::plain_blend(a, picks_a, b, picks_b, orders, crown, align, seam, samples);
        return adapter::sew_blend((a, picks_a), (b, picks_b), (blend, gap), plain, self::stitch);
    }
    crate::held_kernel::reran("blend", || adapter::blend_between(a, picks_a, b, picks_b, orders, crown, align, seam, samples, stitch))
}

#[cfg(all(test, feature = "backend-loopback"))]
mod tests {
    use super::*;

    /// A 40 mm square sheet on z = 0 with a 10 mm square hole in its middle, and the hole's rim: the
    /// middle of each side.
    fn holed_sheet() -> (Body, [Vec3; 4]) {
        let plate = crate::box_solid(Vec3::new(-20.0, -20.0, -5.0), Vec3::new(20.0, 20.0, 0.0)).unwrap();
        let cutter = crate::box_solid(Vec3::new(-5.0, -5.0, -10.0), Vec3::new(5.0, 5.0, 10.0)).unwrap();
        let sheet = copy_faces(&crate::boolean(&plate, &cutter, crate::BoolOp::Cut).unwrap().unwrap(), &[Vec3::new(15.0, 0.0, 0.0)]).unwrap();
        (sheet, [Vec3::new(0.0, -5.0, 0.0), Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 5.0, 0.0), Vec3::new(-5.0, 0.0, 0.0)])
    }

    /// The round side of a cylinder of radius 20 along x with a hole of radius 5 drilled down into it
    /// from above, and four points of the hole's rim, which isn't flat.
    fn holed_cylinder() -> (Body, [Vec3; 4]) {
        let round = crate::cylinder(Vec3::new(-30.0, 0.0, 0.0), Vec3::X, 20.0, 60.0).unwrap();
        let drill = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 30.0).unwrap();
        let drilled = crate::boolean(&round, &drill, crate::BoolOp::Cut).unwrap().unwrap();
        let low = (400.0f64 - 25.0).sqrt();
        let rim = [Vec3::new(5.0, 0.0, 20.0), Vec3::new(0.0, 5.0, low), Vec3::new(-5.0, 0.0, 20.0), Vec3::new(0.0, -5.0, low)];
        (copy_faces(&drilled, &[Vec3::new(20.0, 0.0, 20.0)]).unwrap(), rim)
    }

    /// Two L-shaped walls 5 high whose top edges close the square 0..10 at z = 5, and the middle of
    /// each top edge: two on the first wall, two on the second.
    fn two_walls() -> ([Body; 2], [Vec3; 4]) {
        use solidcraft_kernel_api::record::{Plane, Seg2, Vec2};
        let wall = |c: [[f64; 2]; 3]| {
            let at = |k: usize| Vec2::new(c[k][0], c[k][1]);
            crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: at(0), b: at(1) }, Seg2::Line { a: at(1), b: at(2) }]], 0.0, 5.0).unwrap()
        };
        let walls = [wall([[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]), wall([[10.0, 10.0], [0.0, 10.0], [0.0, 0.0]])];
        (walls, [Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0), Vec3::new(5.0, 10.0, 5.0), Vec3::new(0.0, 5.0, 5.0)])
    }

    /// Patches of the holes of [`holed_sheet`] (`sheet`) and [`holed_cylinder`] (`round`) and across [`two_walls`] (`walls`), each with
    /// its area where that is known by hand: the hole's 100 mm² where nothing lifts the patch out of
    /// the sheet's plane, and the square between the walls.
    #[allow(clippy::type_complexity)]
    fn patches(sheet: &Body, round: &Body, walls: &[Body; 2]) -> Vec<(&'static str, Option<f64>, Result<(Body, PatchReport)>)> {
        let ((_, rim), (_, saddle), (_, tops)) = (holed_sheet(), holed_cylinder(), two_walls());
        let g1 = PatchSpec { continuity: Continuity::G1, ..Default::default() };
        let hole = |spec: &PatchSpec| patch_edges_report(sheet, &rim, spec);
        vec![
            ("plain", Some(100.0), hole(&PatchSpec::default())),
            ("tangent", Some(100.0), hole(&g1)),
            ("tangent but for one edge", Some(100.0), hole(&PatchSpec { edges: vec![(rim[0], Continuity::G0)], ..g1.clone() })),
            ("through a point 1 above", None, hole(&PatchSpec { points: vec![Vec3::new(0.0, 0.0, 1.0)], ..g1.clone() })),
            ("crowned", None, patch_edges_report(round, &saddle, &PatchSpec { crown: 0.2, ..Default::default() })),
            ("across two walls", Some(100.0), patch_edges_across(&[&walls[0], &walls[1]], &tops, &PatchSpec::default())),
            ("the hole, beside a wall", Some(100.0), patch_edges_across(&[sheet, &walls[0]], &rim, &PatchSpec::default())),
        ]
    }

    /// The patches come out as asked: flat ones with the area by hand, the others higher than their
    /// loops are (0 for the flat hole, 20 - √(20² - 5²) = 0.635 for the one in the cylinder).
    fn patched_as_asked(made: &[(&'static str, Option<f64>, Result<(Body, PatchReport)>)]) {
        for (what, area, made) in made {
            let (patch, report) = made.as_ref().unwrap_or_else(|e| panic!("{what}: {e}"));
            let m = crate::measure(patch).unwrap();
            assert!(patch.is_surface(), "{what}: the patch alone");
            match area {
                Some(area) => assert!((m.area / area - 1.0).abs() < 1e-6, "{what}: {} for {area}", m.area),
                None => assert!(m.bbox.max.z - m.bbox.min.z > 0.99, "{what}: {m:?}"),
            }
            assert!(report.farthest().is_some_and(|d| d < 1e-3), "{what}: {report:?}");
        }
    }

    /// A report that doesn't know one of its two distances has no farthest one: what isn't known
    /// can't pass for 0.
    #[test]
    fn a_patch_report_that_does_not_know_a_distance_has_no_farthest() {
        let known = PatchReport { gap: Some(0.25), point_gap: Some(0.5), ..Default::default() };
        assert_eq!(known.farthest(), Some(0.5));
        for unknown in [PatchReport { gap: None, ..known }, PatchReport { point_gap: None, ..known }, PatchReport::default()] {
            assert_eq!(unknown.farthest(), None, "{unknown:?}");
        }
    }

    #[test]
    fn a_patch_on_edges_is_filled_as_asked() {
        patched_as_asked(&patches(&holed_sheet().0, &holed_cylinder().0, &two_walls().0));
    }

    /// In work on the kernel that holds the surfaces, that kernel makes each patch and the sewing
    /// before it, with solidcore's faces, history and report. No solidcore body steps in.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_patch_on_edges_runs_on_the_kernel_that_holds_the_surfaces() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let (sheet, round, walls) = (holed_sheet().0, holed_cylinder().0, two_walls().0);
        let want = patches(&sheet, &round, &walls);
        let (held, held_round, held_walls) = (hold(sheet), hold(round), walls.map(hold));
        let got = crate::held_kernel::WorkKernel::only(Arc::new(LoopbackKernel)).run(|| patches(&held, &held_round, &held_walls));
        patched_as_asked(&got);
        for ((what, _, got), (.., want)) in got.iter().zip(&want) {
            let ((got, report), (want, want_report)) = (got.as_ref().unwrap(), want.as_ref().unwrap());
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the kernel of the work holds it");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert!(want.history().is_some(), "{what}: solidcore names its edges");
            assert_eq!(got.history(), want.history(), "{what}");
            assert_eq!(report, want_report, "{what}");
        }
        for body in [&held, &held_round, &held_walls[0], &held_walls[1]] {
            assert!(!body.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
        }
    }

    /// A surface the loop doesn't run over may be another kernel's: it isn't asked about. One the loop
    /// runs over may not.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_patch_on_edges_needs_one_kernel_for_the_surfaces_it_runs_over_only() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, hold};
        let ((sheet, rim), ([first, second], tops)) = (holed_sheet(), two_walls());
        let (sheet, held_first) = (hold(sheet), hold(first));
        let spec = PatchSpec::default();
        crate::held_kernel::WorkKernel::only(Arc::new(LoopbackKernel)).run(|| {
            let (patch, _) = patch_edges_across(&[&sheet, &second], &rim, &spec).unwrap();
            assert!(patch.held_body().is_some());
            let mixed = patch_edges_across(&[&held_first, &second], &tops, &spec);
            assert!(matches!(mixed, Err(crate::KernelError::Refused { .. })), "{mixed:?}");
        });
    }

    /// Values out of range are refused in the same words whoever runs the patch, and a kernel that has
    /// no patch with choices is refused it in its work.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_patch_on_edges_is_refused_for_bad_values_and_by_a_kernel_without_it() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, hold};
        #[derive(Debug)]
        struct Takes;
        impl HeldKernel for Takes {
            fn backend(&self) -> solidcraft_kernel_api::BackendId {
                solidcraft_kernel_api::BackendId(solidcraft_kernel_solidcore::loopback::NAME)
            }
        }
        let (sheet, rim) = holed_sheet();
        let held = hold(sheet.clone());
        let bad = [
            (&rim[..0], PatchSpec::default()),
            (&rim[..], PatchSpec { crown: f64::NAN, ..Default::default() }),
            (&rim[..], PatchSpec { crown: 3.5, ..Default::default() }),
            (&rim[..], PatchSpec { edges: vec![(Vec3::new(f64::NAN, 0.0, 0.0), Continuity::G1)], ..Default::default() }),
            (&rim[..], PatchSpec { points: vec![Vec3::new(0.0, f64::INFINITY, 0.0)], ..Default::default() }),
        ];
        for (at, spec) in &bad {
            let own = patch_edges_report(&sheet, at, spec).unwrap_err();
            let theirs = crate::held_kernel::WorkKernel::only(Arc::new(LoopbackKernel)).run(|| patch_edges_report(&held, at, spec)).unwrap_err();
            assert!(matches!(own, crate::KernelError::Invalid(_)), "{own:?}");
            assert_eq!(own.to_string(), theirs.to_string());
        }
        let refused = crate::held_kernel::WorkKernel::only(Arc::new(Takes)).run(|| patch_edges_report(&held, &rim, &PatchSpec::default()));
        assert!(matches!(refused, Err(crate::KernelError::Refused { .. })), "{refused:?}");
    }

    /// A surface operation the loopback fails and solidcore's rerun refuses too (extending a
    /// body of six faces) is counted as a refusal both make, not as a fallback to solidcore, as
    /// for the modelling operations.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_surface_operation_solidcore_refuses_too_is_a_refusal_not_a_fallback() {
        use solidcraft_kernel_api::asked::{counts, fallbacks};
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let refused = || counts().into_iter().find(|((op, by), _)| op == "extend" && by == NAME).map_or(0, |(_, c)| c.refused_too);
        let fell = || fallbacks().into_iter().find(|(what, _)| what == "extend: loopback failed").map_or(0, |(_, n)| n);
        let solid = hold(crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap());
        let (refused_before, fell_before) = (refused(), fell());
        crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || {
            assert!(extend(&solid, &[Vec3::new(5.0, 0.0, 30.0)], 1.0).is_err(), "neither makes it");
        });
        assert!(refused() > refused_before, "counted as refused by solidcore too");
        assert_eq!(fell(), fell_before, "and not as a fallback");
    }

    /// With the loopback registered as the kernel the router asks first, the surface operations
    /// on bodies it holds (faces copied out, taken apart, deleted, turned over, an edge extended,
    /// a hole patched, pieces sewn back) are made by it, held by it, and carry the faces and
    /// history solidcore gives the same operation, renumbered through its topology.
    #[test]
    fn a_registered_kernel_works_the_surfaces_it_holds() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let held = hold(solid.clone());
        let top = [Vec3::new(5.0, 10.0, 30.0)];
        // The top face's edge at y = 0, and the edges around the top once it is deleted.
        let top_edge = [Vec3::new(5.0, 0.0, 30.0)];
        let rim = [Vec3::new(5.0, 0.0, 30.0), Vec3::new(10.0, 10.0, 30.0), Vec3::new(5.0, 20.0, 30.0), Vec3::new(0.0, 10.0, 30.0)];
        let make = |b: &Body| {
            let sheet = copy_faces(b, &top).unwrap();
            let (pieces, rest) = unstitch(b, &top).unwrap();
            let rest = rest.unwrap();
            let opened = remove_faces(b, &[b.face_at(top[0], 1e-6).unwrap()]).unwrap();
            let patched = patch_edges(&opened, &rim).unwrap();
            let turned = reverse_faces(&sheet, &[]).unwrap();
            let wider = extend(&sheet, &top_edge, 2.0).unwrap();
            let sewn = stitch(&[&pieces[0], &rest], 0.0).unwrap();
            vec![
                ("copy_faces", sheet),
                ("unstitch piece", pieces.into_iter().next().unwrap()),
                ("unstitch rest", rest),
                ("patch_edges", patched),
                ("remove_faces", opened),
                ("reverse_faces", turned),
                ("extend", wider),
                ("stitch", sewn),
            ]
        };
        let want = make(&solid);
        let got = crate::held_kernel::with(Arc::new(LoopbackKernel), || make(&held));
        assert_eq!(got.len(), want.len());
        for ((what, got), (_, want)) in got.iter().zip(&want) {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }

    /// With the loopback registered, a blend between edge chains of two bodies it holds, a cap
    /// closing a rim on a face of another body it holds and a morph from one sheet it holds onto
    /// another are made by it, held by it, with solidcore's faces, history and boundary gap.
    #[test]
    fn a_registered_kernel_blends_caps_on_a_face_and_morphs() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let held = hold(solid.clone());
        // Two 40-long boxes 10 apart in y, the second 5 higher: the blend from the first's top
        // rim to the second's.
        let a = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 10.0, 10.0)).unwrap();
        let b = crate::box_solid(Vec3::new(0.0, 20.0, 5.0), Vec3::new(40.0, 30.0, 15.0)).unwrap();
        let (held_a, held_b) = (hold(a.clone()), hold(b.clone()));
        let blend = |a: &Body, b: &Body, stitch: bool| {
            blend_between(
                a,
                &[Vec3::new(20.0, 10.0, 10.0)],
                b,
                &[Vec3::new(20.0, 20.0, 15.0)],
                [Continuity::G1, Continuity::G2],
                [0.0, 0.0],
                None,
                None,
                9,
                stitch,
            )
            .unwrap()
        };
        // The box with its top deleted, capped again on the box's own top face.
        let top_at = Vec3::new(5.0, 10.0, 30.0);
        let rim = [Vec3::new(5.0, 0.0, 30.0), Vec3::new(10.0, 10.0, 30.0), Vec3::new(5.0, 20.0, 30.0), Vec3::new(0.0, 10.0, 30.0)];
        let top = solid.face_at(top_at, 1e-6).unwrap();
        let cap = |opened: &Body, support: &Body| patch_edges_on_face(opened, &rim, support, top, 1e-6).unwrap();
        let opened = remove_faces(&solid, &[top]).unwrap();
        // A 10 x 10 x 2 block morphed from a square sheet on z = 0 onto the same square at z = 5.
        let sheet_at = |z: f64| {
            use solidcraft_kernel_api::record::{Loop2, Plane, Region2, Vec2};
            let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]);
            crate::patch_region(&Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY }, &Region2 { outer: square, holes: vec![] }).unwrap()
        };
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0)).unwrap();
        let (low, high) = (sheet_at(0.0), sheet_at(5.0));
        let morph_options = MorphOptions { tolerance: 0.05, ..Default::default() };
        let morph = |block: &Body, low: &Body, high: &Body| morph_surface(block, low, 0, high, 0, &morph_options).unwrap();
        let want_morph = morph(&block, &low, &high);
        let (held_block, held_low, held_high) = (hold(block.clone()), hold(low.clone()), hold(high.clone()));
        let want_blend = [blend(&a, &b, false), blend(&a, &b, true)];
        let want_cap = cap(&opened, &solid);
        let (got_blend, got_cap, got_morph) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            let opened = remove_faces(&held, &[top]).unwrap();
            ([blend(&held_a, &held_b, false), blend(&held_a, &held_b, true)], cap(&opened, &held), morph(&held_block, &held_low, &held_high))
        });
        let ours = |b: &Body| b.held_body().is_some_and(|b| b.backend().0 == NAME);
        for (what, (got, got_gap), (want, want_gap)) in [("blend", &got_blend[0], &want_blend[0]), ("blend stitched", &got_blend[1], &want_blend[1])]
        {
            assert!(ours(got), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
            assert_eq!(got_gap, want_gap, "{what}: the boundary gap");
        }
        assert!(ours(&got_cap), "cap on a face: the loopback holds the result");
        assert_eq!((got_cap.face_count(), got_cap.edge_count()), (want_cap.face_count(), want_cap.edge_count()));
        assert_eq!(got_cap.history(), want_cap.history(), "cap on a face: solidcore's history, renumbered");
        assert!(ours(&got_morph), "morph: the loopback holds the result");
        assert_eq!((got_morph.face_count(), got_morph.edge_count()), (want_morph.face_count(), want_morph.edge_count()));
        let bounds = |b: &Body| crate::measure(b).unwrap().bbox;
        let (got_box, want_box) = (bounds(&got_morph), bounds(&want_morph));
        assert!((got_box.min.z - want_box.min.z).abs() < 1e-9 && (want_box.min.z - 5.0).abs() < 0.1, "morph: the block raised 5: {got_box:?}");
        for body in [&held, &held_a, &held_b, &held_block, &held_low, &held_high] {
            assert!(!body.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
        }
    }

    /// Slots 5 above one another whose blend SMLib's check refuses sewn within its gap: 80 x 2 and
    /// 80 x 3, left apart from it, and 40 x 20 and 40 x 2 across it, one solid of the plain fit. A
    /// registered kernel sews them as solidcore does, with the same gap.
    #[test]
    fn a_registered_kernel_sews_a_blend_that_strays_from_its_edges_as_solidcore_does() {
        use solidcraft_kernel_api::record::{Loop2, Plane, Region2, Seg2, Vec2};
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        use std::f64::consts::{FRAC_PI_2, PI};
        let slot = |r: f64, h: f64, quarter: f64, z: f64, rim: f64| {
            let turned = |x: f64, y: f64| if quarter == 0.0 { Vec2::new(x, y) } else { Vec2::new(-y, x) };
            let segs = vec![
                Seg2::Line { a: turned(-h, -r), b: turned(h, -r) },
                Seg2::Arc { center: turned(h, 0.0), radius: r, start: quarter - FRAC_PI_2, sweep: PI },
                Seg2::Line { a: turned(h, r), b: turned(-h, r) },
                Seg2::Arc { center: turned(-h, 0.0), radius: r, start: quarter + FRAC_PI_2, sweep: PI },
            ];
            let body = crate::extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], z, z + 10.0).unwrap().remove(0);
            let picks = [(0.0, -r), (h + r, 0.0), (0.0, r), (-h - r, 0.0)].map(|(x, y)| turned(x, y));
            (body, picks.map(|p| Vec3::new(p.x, p.y, rim)))
        };
        for (low, high, shells, faces, solid) in [
            (slot(1.0, 39.0, 0.0, 0.0, 10.0), slot(1.5, 38.5, 0.0, 15.0, 15.0), 3, 13, false),
            (slot(10.0, 10.0, 0.0, 0.0, 10.0), slot(1.0, 19.0, FRAC_PI_2, 15.0, 15.0), 1, 11, true),
        ] {
            let ((low, rim_low), (high, rim_high)) = (low, high);
            let blend = |a: &Body, b: &Body| blend_between(a, &rim_low, b, &rim_high, [Continuity::G0; 2], [0.0; 2], None, None, 41, true).unwrap();
            let (want, want_gap) = blend(&low, &high);
            let (held_low, held_high) = (hold(low.clone()), hold(high.clone()));
            let (got, got_gap) = crate::held_kernel::with(Arc::new(LoopbackKernel), || blend(&held_low, &held_high));
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "the loopback holds the result");
            assert_eq!(got_gap, want_gap);
            let counts = |b: &Body| (b.shell_count(), b.face_count(), b.edge_count());
            assert_eq!((want.shell_count(), want.face_count(), !want.is_surface()), (shells, faces, solid));
            assert_eq!((counts(&got), got.is_surface()), (counts(&want), want.is_surface()));
        }
    }
}

#[cfg(test)]
mod requested_tolerance_tests {
    use super::*;

    /// A lid lifted by `gap` leaves four pairs of rim edges unless the requested
    /// tolerance spans that gap: closed topology is [6, 12, 8], open is [6, 16, 12].
    #[test]
    fn a_lifted_cube_lid_sews_only_within_the_requested_tolerance() {
        for gap in [1e-5, 2e-5, 5e-5] {
            let cube = crate::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
            let points = [
                Vec3::new(0.5, 0.5, 0.0),
                Vec3::new(0.5, 0.5, 1.0),
                Vec3::new(0.5, 0.0, 0.5),
                Vec3::new(0.5, 1.0, 0.5),
                Vec3::new(0.0, 0.5, 0.5),
                Vec3::new(1.0, 0.5, 0.5),
            ];
            let faces: Vec<Body> = points
                .iter()
                .enumerate()
                .map(|(i, point)| {
                    let face = copy_faces(&cube, &[*point]).unwrap();
                    if i == 1 { crate::transform(&face, Vec3::new(0.0, 0.0, gap), Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0.0).unwrap() } else { face }
                })
                .collect();
            let refs: Vec<&Body> = faces.iter().collect();
            for tolerance in [1e-4, 1e-6, 1e-9] {
                let sewn = stitch_at_requested_tolerance(&refs, tolerance).unwrap();
                let joins = gap < tolerance;
                assert_eq!(!sewn.is_surface(), joins, "gap {gap}, tolerance {tolerance}");
                assert_eq!(
                    [sewn.face_count(), sewn.edge_count(), sewn.vertex_count()],
                    if joins { [6, 12, 8] } else { [6, 16, 12] },
                    "gap {gap}, tolerance {tolerance}"
                );
            }
        }
    }

    /// Two boxes, one standing on the other with their fronts flush, taken apart and stitched into
    /// one body: rounding the lower box's whole front edge takes only the round away. It counted
    /// the upper box as a hollow of the lower one, twice its volume short, with no warning (#43775).
    #[test]
    fn a_round_keeps_a_stitched_on_box_solid() {
        for (lower, from, to, radius) in [
            ([100.0, 57.1, 38.0], [25.8, 0.0, 38.0], [74.3, 22.1, 72.9], 1.14),
            ([100.0, 56.5, 21.0], [10.2, 0.0, 21.0], [89.8, 44.8, 41.7], 0.63),
            ([40.0, 29.0, 17.8], [0.0, 0.0, 17.8], [22.7, 10.8, 24.2], 0.53),
        ] {
            let at = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
            let mut faces = Vec::new();
            for (a, b) in [([0.0; 3], lower), (from, to)] {
                faces.extend(unstitch(&crate::box_solid(at(a), at(b)).unwrap(), &[]).unwrap().0);
            }
            let sewn = stitch_at_requested_tolerance(&faces.iter().collect::<Vec<_>>(), 0.0).unwrap();
            let edge = crate::tangent_chain(&sewn, &[Vec3::new(lower[0] - 1.0, 0.0, lower[2])]).unwrap();
            let (rounded, _) = crate::fillet_removing(&sewn, &edge, radius, crate::FilletTurn::Mitre).unwrap();
            let volume = |b: &Body| crate::measure(b).unwrap().volume;
            let round = radius * radius * (1.0 - std::f64::consts::FRAC_PI_4) * lower[0];
            let taken = volume(&sewn) - volume(&rounded);
            assert!((taken - round).abs() < 1e-6, "{lower:?}: took {taken}, the round is {round}");
        }
    }
}
