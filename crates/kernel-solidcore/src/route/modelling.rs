//! The router's body-making operations ([`solidcraft_kernel_api::Modelling`]).

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec3};
use solidcraft_kernel_api::{ExtrudeSides, Helix, Modelling, OpKind, RailFit};

use crate::{PathSeg, PointPath, SweepControl};

use crate::Result;
use crate::backend::Solidcore;
use crate::body::Body;

/// A body the registered kernel ([`super::held_kernel`]) makes from profiles alone (a sweep, a
/// loft), held by it, with its history renumbered and checked over no operands. `None` when no
/// kernel is registered or it does not take the operation: solidcore runs it.
fn held_make(
    op: OpKind,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
    ) -> Option<std::result::Result<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Body>> {
    super::held_kernel::ask(op.name(), ask).map(|made| made.and_then(crate::adopt::made_from_nothing))
}

/// `op` on a body the registered kernel holds ([`super::held_kernel`]), made by that kernel and
/// held by it, with its history renumbered and checked over `[body]`. `None` when no kernel is
/// registered, it does not hold the body, or it does not take the operation: solidcore runs it.
pub(crate) fn held_one(
    body: &Body,
    op: OpKind,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &dyn solidcraft_kernel_api::HeldBody,
    ) -> Option<std::result::Result<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Body>> {
    held_one_with(body, op, |k, h| ask(k, h).map(|r| r.map(|made| (made, ())))).map(|r| r.map(|(b, ())| b))
}

/// Whether the kernel the route asks for `op` holds every body of `bodies`, so [`held_one`] may
/// ask it for the operation on them (a caller checks its inputs first then, as solidcore's
/// would): `None` when no kernel is asked for `op`, or one is and an operand is not its body
/// (solidcore runs it then, counted as a fallback); `Some(Err(..))` in that case when the run
/// refuses solidcore's answer ([`crate::KernelError::Refused`]).
pub(crate) fn asked_holds(bodies: &[&Body], op: &str) -> Option<Result<()>> {
    super::held_kernel::holds_all(bodies, op).map(|held| held.map(|_| ()))
}

/// A body the registered kernel makes from profiles alone, `what` naming the operation (a
/// surface body), held by it with its history renumbered and checked over no operands. `None`
/// when no kernel is registered or it does not take the operation: solidcore runs it.
pub(crate) fn held_make_named(
    what: &str,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
    ) -> Option<std::result::Result<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Body>> {
    super::held_kernel::ask(what, ask).map(|made| made.and_then(crate::adopt::made_from_nothing))
}

/// [`held_one`] for an operation `what` names that has no [`OpKind`] of its own (a surface
/// operation).
pub(crate) fn held_one_named(
    body: &Body,
    what: &str,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &dyn solidcraft_kernel_api::HeldBody,
    ) -> Option<std::result::Result<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Body>> {
    let held = match super::held_kernel::holds(body, what)? {
        Ok(held) => held,
        Err(e) => return Some(Err(e)),
    };
    Some(super::held_kernel::ask(what, |k| ask(k, held))?.and_then(|made| crate::adopt::made_from(made, body)))
}

/// The pieces the registered kernel made of `body` (`what` naming the operation), each held by
/// it with its history renumbered and checked over `[body]`, and an optional last piece likewise.
#[allow(clippy::type_complexity)]
pub(crate) fn held_pieces_named(
    body: &Body,
    what: &str,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &dyn solidcraft_kernel_api::HeldBody,
    ) -> Option<
        std::result::Result<
            (Vec<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>>, Option<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>>),
            solidcraft_kernel_api::BackendError,
        >,
    >,
) -> Option<Result<(Vec<Body>, Option<Body>)>> {
    let held = match super::held_kernel::holds(body, what)? {
        Ok(held) => held,
        Err(e) => return Some(Err(e)),
    };
    let (pieces, rest) = match super::held_kernel::ask(what, |k| ask(k, held))? {
        Ok(made) => made,
        Err(e) => return Some(Err(e)),
    };
    let pieces = pieces.into_iter().map(|m| crate::adopt::made_from(m, body)).collect::<Result<Vec<_>>>();
    Some(pieces.and_then(|p| Ok((p, rest.map(|m| crate::adopt::made_from(m, body)).transpose()?))))
}

/// One body the registered kernel made of `bodies` (all held by it; `what` naming the
/// operation), held by it, with its history renumbered and checked over `bodies`. `None` when a
/// body is not the active kernel's: solidcore runs it.
pub(crate) fn held_of_many(
    bodies: &[&Body],
    what: &str,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &[&dyn solidcraft_kernel_api::HeldBody],
    ) -> Option<std::result::Result<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Body>> {
    held_of_many_with(bodies, what, |k, held| ask(k, held).map(|r| r.map(|made| (made, ())))).map(|r| r.map(|(b, ())| b))
}

/// [`held_of_many`] for an operation that also gives back a value of its own (`T`: the gap a
/// blend leaves at its boundaries, say).
pub(crate) fn held_of_many_with<T>(
    bodies: &[&Body],
    what: &str,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &[&dyn solidcraft_kernel_api::HeldBody],
    ) -> Option<std::result::Result<(std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, T), solidcraft_kernel_api::BackendError>>,
) -> Option<Result<(Body, T)>> {
    if bodies.is_empty() {
        return None;
    }
    if let Err(e) = super::held_kernel::holds_all(bodies, what)? {
        return Some(Err(e));
    }
    let held: Vec<&dyn solidcraft_kernel_api::HeldBody> = bodies.iter().map(|b| b.held_body()).collect::<Option<_>>()?;
    let (made, extra) = match super::held_kernel::ask(what, |k| ask(k, &held))? {
        Ok(made) => made,
        Err(e) => return Some(Err(e)),
    };
    let result = Body::held(made);
    let result = match result.kernel_history(Some(bodies)) {
        Some(Ok(history)) => result.with_history(history, bodies),
        Some(Err(e)) => Err(e),
        None => Ok(result),
    };
    Some(result.map(|b| (b, extra)))
}

/// [`held_one`] for an operation that also gives back what it says of its inputs (`T`: the
/// picks a fillet left out, say).
pub(crate) fn held_one_with<T>(
    body: &Body,
    op: OpKind,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &dyn solidcraft_kernel_api::HeldBody,
    ) -> Option<std::result::Result<(std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, T), solidcraft_kernel_api::BackendError>>,
) -> Option<Result<(Body, T)>> {
    // Only the asked kernel's own bodies are its to operate on.
    let held = match super::held_kernel::holds(body, op.name())? {
        Ok(held) => held,
        Err(e) => return Some(Err(e)),
    };
    Some(super::held_kernel::ask(op.name(), |k| ask(k, held))?.and_then(|(made, extra)| crate::adopt::made_from(made, body).map(|b| (b, extra))))
}

/// Sweep a planar region along a chain of path segments, keeping the profile perpendicular to
/// the path; at sharp corners the walls meet in mitres.
pub fn sweep(plane: &Plane, region: &Region2, path: &[PathSeg]) -> Result<Body> {
    sweep_with(plane, region, path, &SweepControl::default())
}

/// [`sweep`] with sweep options. The default options are exactly [`sweep`]; a twist, an end
/// scale, guide rails or an orientation direction place the profile at stations along the path.
pub fn sweep_with(plane: &Plane, region: &Region2, path: &[PathSeg], ctl: &SweepControl) -> Result<Body> {
    swept(plane, region, path, ctl, ExtrudeSides::AsDrawn)
}

/// [`sweep_with`] with each run of lines that carry on one another in a straight line one wall,
/// and each run of free-form segments that `one_curve` says are pieces of one curve (the spans of
/// one spline or ellipse) swept as that curve into one wall, as [`extrude_whole_sides`] makes an
/// extrusion's sides. A profile placed at stations (a twist, an end scale, rails, a direction) is
/// swept as [`sweep_with`] sweeps it.
pub fn sweep_whole_sides(
    plane: &Plane,
    region: &Region2,
    path: &[PathSeg],
    ctl: &SweepControl,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    swept(plane, region, path, ctl, ExtrudeSides::Whole(one_curve))
}

fn swept(plane: &Plane, region: &Region2, path: &[PathSeg], ctl: &SweepControl, sides: ExtrudeSides<'_>) -> Result<Body> {
    let (path, options) = (crate::sweep_api::spans(path), crate::sweep_api::options(ctl));
    if let Some(made) = held_make(OpKind::Sweep, |k| k.sweep(plane, region, &path, &options)) {
        return made;
    }
    Solidcore.sweep(plane, region, &path, &options, sides)
}

/// Sweep a planar region along a path through 3D sketch curves: its splines exactly, its
/// polylines as lines.
pub fn sweep_point_path_with(plane: &Plane, region: &Region2, path: &PointPath, ctl: &SweepControl) -> Result<Body> {
    let (path, options) = (crate::sweep_api::point_path(path), crate::sweep_api::options(ctl));
    Solidcore.sweep_points(plane, region, &path, &options)
}

/// Sweep a planar region's outer loop along a helix about `axis` through `axis_origin`: `turns`
/// revolutions (right-handed about `axis`), rising `pitch` per turn, the profile keeping its
/// attitude to the axis as a screw motion does.
pub fn sweep_helix(plane: &Plane, region: &Region2, axis_origin: Vec3, axis: Vec3, pitch: f64, turns: f64) -> Result<Body> {
    helical(plane, region, &Helix { origin: axis_origin, axis, pitch, turns, law: None, continuous_flanks: false })
}

/// [`sweep_helix`] with the profile moved off the axis as it turns, `offset` piecewise linear
/// through `law`'s (turn, offset) pairs; `continuous_flanks` joins the spline walls across
/// cylinder seams.
#[allow(clippy::too_many_arguments)]
pub fn sweep_helix_radial(
    plane: &Plane,
    region: &Region2,
    axis_origin: Vec3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    law: &[(f64, f64)],
    continuous_flanks: bool,
) -> Result<Body> {
    helical(plane, region, &Helix { origin: axis_origin, axis, pitch, turns, law: Some(law), continuous_flanks })
}

fn helical(plane: &Plane, region: &Region2, helix: &Helix<'_>) -> Result<Body> {
    if let Some(made) = held_make(OpKind::Sweep, |k| k.sweep_helix(plane, region, helix)) {
        return made;
    }
    Solidcore.sweep_helix(plane, region, helix)
}

/// A solid through closed planar sections in order.
pub fn loft(sections: &[(Plane, Loop2)]) -> Result<Body> {
    loft_with_rails(sections, &[], RailFit::Scale)
}

/// [`loft`] following 1…16 guide rails (polylines from the first section to the last, through
/// every section's curve), `fit` saying how they reshape the sections between. Without rails,
/// the plain loft.
pub fn loft_with_rails(sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    if let Some(made) = held_make(OpKind::Loft, |k| k.loft(sections, rails, fit)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run_each(
        &crate::backend::Occt,
        OpKind::Loft,
        |k| k.loft(sections, rails, fit).map(|s| vec![s]),
        |bodies| {
            let (pieces, first) = crate::build::loft_plan(sections)?;
            bodies.into_iter().map(|b| crate::smlib_sweeps::name_loft(b, &pieces, first)).collect()
        },
    ) {
        return made.and_then(|mut b| b.pop().ok_or_else(|| crate::KernelError::Failed("the loft is empty".into())));
    }
    Solidcore.loft(sections, rails, fit)
}

/// A loft through regions with matching hole counts: hole walls are built alongside the outline
/// and share the end caps.
pub fn loft_regions(sections: &[(Plane, Region2)]) -> Result<Body> {
    if let Some(made) = held_make(OpKind::Loft, |k| k.loft_regions(sections)) {
        return made;
    }
    Solidcore.loft_regions(sections)
}

/// [`loft_regions`] where the pieces of one drawn curve are one curve for the loft (#17014),
/// `joins` as [`crate::build::LoftJoins`] says: solidcore's runs of one curve, which another kernel
/// has no counterpart of.
pub fn loft_regions_joined(sections: &[(Plane, Region2)], joins: &[bool]) -> Result<Body> {
    crate::build::loft_regions_joined(sections, joins)
}

/// [`loft_with_rails`] where the pieces of one drawn curve are one curve for the loft (#17014), as
/// [`loft_regions_joined`].
pub fn loft_with_rails_joined(sections: &[(Plane, Loop2)], joins: &[bool], rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    crate::build::loft_with_rails_joined(sections, joins, rails, fit)
}

/// [`loft_regions_joined`] with its shape control (#16528): connectors on the outlines (refused
/// on sections with holes) and how it leaves its first section and arrives at its last. A plain
/// [`crate::LoftShape`] is [`loft_regions_joined`].
pub fn loft_regions_shaped(sections: &[(Plane, Region2)], joins: &[bool], shape: &crate::LoftShape) -> Result<Body> {
    crate::build::loft_regions_shaped(sections, joins, shape)
}

/// [`loft_with_rails_joined`] with its shape control, as [`loft_regions_shaped`]; with rails the
/// rails also turn the sections' pairing (each rail's point on a section pairs with its point on
/// the next), and an end angle or strength is refused.
pub fn loft_with_rails_shaped(
    sections: &[(Plane, Loop2)],
    joins: &[bool],
    rails: &[Vec<Vec3>],
    fit: RailFit,
    shape: &crate::LoftShape,
) -> Result<Body> {
    crate::build::loft_with_rails_shaped(sections, joins, rails, fit, shape)
}

/// What the solid loft [`loft_regions_shaped`] builds through the outlines `sections` (no holes,
/// no rails) does where it leaves its first section given and arrives at its last, with no end
/// condition (#16528): the frames at the middle of each end section's first curve as the loft's
/// skin takes it (after matching), from the same curves the loft is built through. `joins` and
/// `shape` as the loft takes them (its connectors change the curves).
pub fn loft_end_frames(sections: &[(Plane, Loop2)], joins: &[bool], shape: &crate::LoftShape) -> Result<[crate::LoftEndFrame; 2]> {
    crate::build::loft_end_frames(sections, joins, shape)
}

/// [`loft_end_frames`] for the surface loft [`crate::loft_sheet_shaped`] builds through
/// `sections` (`rails` and `fit` as it takes them).
pub fn loft_sheet_end_frames(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: RailFit,
    shape: &crate::LoftShape,
) -> Result<[crate::LoftEndFrame; 2]> {
    crate::surfaces::loft_sheet_end_frames(sections, joins, rails, fit, shape)
}

/// The connectors a loft through `sections` (all closed loops, or all open chains, in the order
/// given) shows with `shape`'s connectors and `rails`: every connector given and every pair of
/// vertices its matching finds by itself, each with its point on every section as given. What
/// the app draws as the loft's connector dots. `joins[s]` says which segments of section `s`
/// come from the drawn curve of the segment before them.
pub fn loft_shown(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    shape: &crate::LoftShape,
) -> Result<Vec<crate::LoftShown>> {
    crate::surfaces::loft_shown(sections, joins, rails, shape)
}

/// A solid from a planar loop of straight segments to an apex point off its plane (a pyramid).
pub fn loft_to_point(plane: &Plane, lp: &Loop2, apex: Vec3) -> Result<Body> {
    loft_to_point_with_rails(plane, lp, apex, &[], RailFit::Scale)
}

/// [`loft_to_point`] with a tangent tip: the solid closes in a dome instead of a point, its walls
/// reaching the apex tangent to the plane through it parallel to `plane`.
pub fn loft_to_point_tangent(plane: &Plane, lp: &Loop2, apex: Vec3) -> Result<Body> {
    if let Some(made) = held_make(OpKind::Loft, |k| k.loft_to_point_tangent(plane, lp, apex)) {
        return made;
    }
    Solidcore.loft_to_point_tangent(plane, lp, apex)
}

/// [`loft_to_point`] following one or two guide `rails` (polylines from the loop to the apex),
/// `fit` saying how they reshape the section on the way. Without rails, the plain loft to a point.
pub fn loft_to_point_with_rails(plane: &Plane, lp: &Loop2, apex: Vec3, rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    if let Some(made) = held_make(OpKind::Loft, |k| k.loft_to_point(plane, lp, apex, rails, fit)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if rails.is_empty()
        && let Some(made) = super::foreign::run_each(
            &crate::backend::Occt,
            OpKind::Loft,
            |k| k.loft_to_point(plane, lp, apex, rails, fit).map(|s| vec![s]),
            |bodies| {
                let pieces = crate::helix::loft_to_point_plan(plane, lp, apex)?;
                bodies.into_iter().map(|b| crate::smlib_sweeps::name_loft_to_point(b, plane, &pieces)).collect()
            },
        )
    {
        return made.and_then(|mut b| b.pop().ok_or_else(|| crate::KernelError::Failed("the loft is empty".into())));
    }
    Solidcore.loft_to_point(plane, lp, apex, rails, fit)
}

/// Everything `b` passes through as `motion` carries it (its swept volume): solidcore's, the only
/// kernel that builds it.
pub fn swept_volume(b: &Body, motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Body> {
    Solidcore.swept_volume(b, motion)
}
