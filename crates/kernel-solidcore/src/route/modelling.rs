//! The router's body-making operations ([`solidcraft_kernel_api::Modelling`]).

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel_api::{
    Axis2, BoolOp, ChamferSide, DraftCorner, ExtrudeSides, FilletTurn, Helix, Modelling, OpKind, Primitive, RailFit, RevolveSides, Taper, TrimKeep,
};

use crate::{PathSeg, PointPath, SplitTool, SweepControl};

use super::{Which, which};
use crate::Result;
use crate::backend::Solidcore;
use crate::body::Body;

/// The axis-aligned box between two opposite corners.
pub fn box_solid(a: Vec3, b: Vec3) -> Result<Body> {
    primitive(&Primitive::Box { a, b })
}

/// A cylinder standing on `base`, along `axis`, `height` long.
pub fn cylinder(base: Vec3, axis: Vec3, radius: f64, height: f64) -> Result<Body> {
    primitive(&Primitive::Cylinder { base, axis, radius, height })
}

/// A sphere.
pub fn sphere(center: Vec3, radius: f64) -> Result<Body> {
    primitive(&Primitive::Sphere { center, radius })
}

/// A ring torus about the z axis through `center`; needs `major > minor > 0`.
pub fn torus(center: Vec3, major: f64, minor: f64) -> Result<Body> {
    primitive(&Primitive::Torus { center, major, minor })
}

/// The wedge of the axis-aligned box `size` from `corner`. Its face at y = `size.y` spans x in
/// `top_x` and z in `top_z`, each `[low, high]` measured from `corner`; a span past the box flares
/// that face outward, and a collapsed span makes it an edge ([`Primitive::Wedge`]).
pub fn wedge(corner: Vec3, size: Vec3, top_x: [f64; 2], top_z: [f64; 2]) -> Result<Body> {
    primitive(&Primitive::Wedge { corner, size, top_x, top_z })
}

fn primitive(p: &Primitive) -> Result<Body> {
    if let Some(held) = super::held_kernel::ask(OpKind::of_primitive(p).name(), |k| k.primitive(p)) {
        // With the history the kernel gives, renumbered and checked over no operands as any body
        // it makes from nothing, and named as solidcore names its own, as another kernel's
        // primitive is.
        let body = made_from_nothing(held?)?;
        return match *p {
            Primitive::Box { a, b } => Ok(with_box_sources(body, a, b)),
            _ => named_primitive(p, body),
        };
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::of_primitive(p), &[], |k, _| k.primitive(p).map(Some)) {
        let named =
            made.and_then(|b| b.ok_or_else(|| crate::KernelError::Failed("the primitive is empty".into()))).and_then(|b| named_primitive(p, b));
        match named {
            Ok(b) => return Ok(b),
            Err(e) => log::warn!("{}: Open CASCADE's faces don't name as solidcore's do ({e}); solidcore runs it", OpKind::of_primitive(p).name()),
        }
    }
    match which(OpKind::of_primitive(p)) {
        Which::Solidcore => super::held_kernel::reran(OpKind::of_primitive(p).name(), || Solidcore.primitive(p)),
    }
}

/// A registered kernel's box from `a` to `b` with the construction sources solidcore gives its
/// own box's faces, each found by the plane the kernel gives it: square to an axis, at the box's
/// low or high end of it within the body's tolerance (a kernel puts a face at the end it reaches:
/// the top of a box from z 2.4 asked 4.0 tall is at 6.3999999999999995, where its corner says
/// 6.4). A box whose faces are not six such planes, one at each end of each axis, keeps none.
fn with_box_sources(body: Body, a: Vec3, b: Vec3) -> Body {
    use solidcraft_geom::prelude::*;
    let (lo, hi) = (a.min(b), a.max(b));
    let tolerance = body.tolerance();
    let along = |v: Vec3| [v.x, v.y, v.z];
    // A box face lies square to the axis its plane does not run along, at the box's low or high
    // end of it.
    let role = |f: usize| {
        let p = body.planar_face(f)?;
        let (x, y, at) = (along(p.x), along(p.y), along(p.origin));
        let axis = (0..3).find(|&k| x[k] == 0.0 && y[k] == 0.0)?;
        let near = |end: Vec3| (at[axis] - along(end)[axis]).abs() <= tolerance;
        let high = match (near(hi), near(lo)) {
            (true, false) => true,
            (false, true) => false,
            _ => return None,
        };
        Some((u8::try_from(axis).ok()?, high))
    };
    let roles: Option<Vec<(u8, bool)>> = (0..body.face_count()).map(role).collect();
    match roles {
        Some(roles) if roles.len() == 6 && roles.iter().collect::<std::collections::HashSet<_>>().len() == 6 => {
            let sources = roles.into_iter().map(|(axis, high)| Some(crate::build::box_face_source(axis, high, lo, hi))).collect();
            body.with_face_sources(Some(std::sync::Arc::new(sources)))
        }
        _ => {
            log::warn!("box: the registered kernel's faces are not a box's six planes; they have no construction sources");
            body
        }
    }
}

/// Another kernel's primitive with the history and construction sources solidcore gives its own:
/// a cylinder's wall and caps, a sphere's or torus's faces swept from its one profile segment. A
/// box or a wedge keeps what came back.
fn named_primitive(p: &Primitive, body: Body) -> Result<Body> {
    match *p {
        Primitive::Cylinder { base, axis, radius, height } => {
            let c = crate::build::cylinder_plan(base, axis, radius, height)?;
            crate::smlib_sweeps::name_cylinder(body, &c.plane, c.lo, c.hi, &c.region)
        }
        Primitive::Sphere { .. } | Primitive::Torus { .. } => crate::smlib_sweeps::name_revolved_primitive(body),
        Primitive::Box { .. } | Primitive::Wedge { .. } => Ok(body),
    }
}

/// `regions` on `plane`, extruded from `start` to `end` along the plane's normal: one body per
/// region that stays apart.
pub fn extrude(plane: &Plane, regions: &[Region2], start: f64, end: f64) -> Result<Vec<Body>> {
    extruded(plane, regions, start, end, ExtrudeSides::AsDrawn)
}

/// [`extrude`] with each run of profile lines that continue one another in a straight line swept
/// into one side face, and each run of free-form segments that `one_curve` says are pieces of one
/// curve swept as that curve into one wall ([`ExtrudeSides::Whole`]). For the Extrude feature;
/// other builders keep a face per segment.
pub fn extrude_whole_sides(plane: &Plane, regions: &[Region2], start: f64, end: f64, one_curve: &dyn Fn(&Seg2, &Seg2) -> bool) -> Result<Vec<Body>> {
    extruded(plane, regions, start, end, ExtrudeSides::Whole(one_curve))
}

fn extruded(plane: &Plane, regions: &[Region2], start: f64, end: f64, sides: ExtrudeSides<'_>) -> Result<Vec<Body>> {
    if let Some(made) = held_make_each(OpKind::Extrude, |k| k.extrude(plane, regions, start, end, sides)) {
        return made.map(|bodies| with_extrusion_sources(plane, regions, start, end, sides, bodies));
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run_each(
        &crate::backend::Occt,
        OpKind::Extrude,
        |k| k.extrude(plane, regions, start, end, sides),
        |bodies| {
            let one_curve = match sides {
                ExtrudeSides::AsDrawn => None,
                ExtrudeSides::Whole(f) => Some(f),
            };
            let mut bodies = bodies.into_iter();
            crate::build::extrusion_plans(plane, regions, start, end, one_curve, |x| {
                let body = bodies.next().ok_or_else(|| crate::KernelError::Failed("fewer solids than regions".into()))?;
                crate::smlib_sweeps::name_extrusion(body, plane, &x.pieces, Some(x.region), x.from, x.distance)
            })
        },
    ) {
        return made;
    }
    match which(OpKind::Extrude) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Extrude.name(), || Solidcore.extrude(plane, regions, start, end, sides)),
    }
}

/// A registered kernel's extrusion of `regions` (one body per region, in their order), each body
/// with the construction sources solidcore gives its own extrusion's faces, read from the
/// history the kernel gave ([`crate::smlib_sweeps::extrusion_sources`]). A body with no history,
/// or bodies that are not one per region, keep none (logged): sources are never guessed.
fn with_extrusion_sources(plane: &Plane, regions: &[Region2], start: f64, end: f64, sides: ExtrudeSides<'_>, bodies: Vec<Body>) -> Vec<Body> {
    let one_curve = match sides {
        ExtrudeSides::AsDrawn => None,
        ExtrudeSides::Whole(f) => Some(f),
    };
    let plans = match crate::build::extrusion_plans(plane, regions, start, end, one_curve, Ok) {
        Ok(plans) if plans.len() == bodies.len() => plans,
        Ok(plans) => {
            log::warn!("extrude: {} bodies for {} regions from the registered kernel; they have no construction sources", bodies.len(), plans.len());
            return bodies;
        }
        Err(e) => {
            log::warn!("extrude: the registered kernel's profiles do not plan ({e}); its bodies have no construction sources");
            return bodies;
        }
    };
    bodies
        .into_iter()
        .zip(plans)
        .map(|(body, x)| {
            let Some(history) = body.history() else { return body };
            match crate::smlib_sweeps::extrusion_sources(history, plane, &x.pieces, x.region, x.from, x.distance) {
                Ok(sources) => body.with_face_sources(Some(std::sync::Arc::new(sources))),
                Err(e) => {
                    log::warn!("extrude: the registered kernel's faces have no construction sources ({e})");
                    body
                }
            }
        })
        .collect()
}

/// The material of `regions` on `plane` (overlapping ones merged) extruded from `start` to `end`
/// along its normal, as one body.
pub fn extrude_planar_regions(plane: &Plane, regions: &[Region2], start: f64, end: f64) -> Result<Body> {
    if let Some(made) = held_make(OpKind::Extrude, |k| k.extrude_material(plane, regions, start, end)) {
        return made;
    }
    match which(OpKind::Extrude) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Extrude.name(), || Solidcore.extrude_material(plane, regions, start, end)),
    }
}

/// `region` extruded `length` along `dir_sign` × the plane's normal with its sides sloping by
/// `taper` (radians), sharp corners closed as `corner` says.
pub fn extrude_tapered(plane: &Plane, region: &Region2, length: f64, dir_sign: f64, taper: f64, corner: DraftCorner) -> Result<Body> {
    extrude_tapered_between(plane, region, 0.0, length, 0.0, dir_sign, taper, corner)
}

/// [`extrude_tapered`] from `from` to `to`, the region being the section at 0, standing straight
/// for `foot` above `from` before the sides slope ([`Taper`]).
#[allow(clippy::too_many_arguments)]
pub fn extrude_tapered_between(
    plane: &Plane,
    region: &Region2,
    from: f64,
    to: f64,
    foot: f64,
    dir_sign: f64,
    taper: f64,
    corner: DraftCorner,
) -> Result<Body> {
    let taper = Taper { from, to, foot, dir_sign, angle: taper, corner };
    if let Some(made) = held_make(OpKind::Extrude, |k| k.extrude_tapered(plane, region, &taper)) {
        return made;
    }
    match which(OpKind::Extrude) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Extrude.name(), || Solidcore.extrude_tapered(plane, region, &taper)),
    }
}

/// `regions` on `plane`, turned by `angle` (radians) about the axis through `axis_origin` along
/// `axis_dir` (plane coordinates).
pub fn revolve(plane: &Plane, regions: &[Region2], axis_origin: Vec2, axis_dir: Vec2, angle: f64) -> Result<Vec<Body>> {
    revolved(plane, regions, axis_origin, axis_dir, angle, false, RevolveSides::AsDrawn)
}

/// [`revolve`], as the whole revolution's form where the angle is a full turn.
pub fn revolve_whole(plane: &Plane, regions: &[Region2], axis_origin: Vec2, axis_dir: Vec2, angle: f64) -> Result<Vec<Body>> {
    revolved(plane, regions, axis_origin, axis_dir, angle, true, RevolveSides::AsDrawn)
}

/// [`revolve`] with contiguous pieces of the same circle joined before turning each profile.
pub fn revolve_joining_arcs(plane: &Plane, regions: &[Region2], axis_origin: Vec2, axis_dir: Vec2, angle: f64) -> Result<Vec<Body>> {
    revolved(plane, regions, axis_origin, axis_dir, angle, false, RevolveSides::JoinArcs)
}

/// [`revolve`] with each run of free-form segments that `one_curve` says are pieces of one curve
/// turned as that curve into one face ([`RevolveSides::JoinFreeForm`]).
pub fn revolve_whole_sides(
    plane: &Plane,
    regions: &[Region2],
    axis_origin: Vec2,
    axis_dir: Vec2,
    angle: f64,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Vec<Body>> {
    revolved(plane, regions, axis_origin, axis_dir, angle, false, RevolveSides::JoinFreeForm(one_curve))
}

fn revolved(plane: &Plane, regions: &[Region2], origin: Vec2, dir: Vec2, angle: f64, whole: bool, sides: RevolveSides<'_>) -> Result<Vec<Body>> {
    if let Some(made) = held_make_each(OpKind::Revolve, |k| k.revolve(plane, regions, Axis2 { origin, dir }, angle, whole, sides)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run_each(
        &crate::backend::Occt,
        OpKind::Revolve,
        |k| k.revolve(plane, regions, Axis2 { origin, dir }, angle, whole, sides),
        |bodies| {
            let one_curve = match sides {
                RevolveSides::JoinFreeForm(f) => Some(f),
                _ => None,
            };
            let plans = crate::build::revolution_plans_of(plane, regions, origin, dir, angle, one_curve)?;
            if plans.len() != bodies.len() {
                return Err(crate::KernelError::Failed("not one solid per region".into()));
            }
            plans
                .iter()
                .zip(bodies)
                .map(|(x, body)| {
                    let (_, o, k, turn) = crate::smlib_sweeps::revolution_curves(plane, &x.pieces, x.origin, x.axis, x.angle)?;
                    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
                    crate::smlib_sweeps::name_revolution(body, plane, &x.pieces, v(o), v(k), turn)
                })
                .collect()
        },
    ) {
        return made;
    }
    match which(OpKind::Revolve) {
        Which::Solidcore => {
            super::held_kernel::reran(OpKind::Revolve.name(), || Solidcore.revolve(plane, regions, Axis2 { origin, dir }, angle, whole, sides))
        }
    }
}

/// Boolean of two bodies. The result may be empty (`Ok(None)`) for a cut that removes
/// everything or an intersection of disjoint bodies. The result carries its exact history
/// ([`Body::history`]) over the operands `[a, b]` where the kernel reports it.
pub fn boolean(a: &Body, b: &Body, op: BoolOp) -> Result<Option<Body>> {
    if let Some(made) = held_boolean(a, b, op) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::Boolean, &[a, b], |k, f| match f {
        [fa, fb] => k.boolean(fa, fb, op),
        _ => Err(solidcraft_kernel_api::BackendError::Invalid("a boolean takes two bodies".into())),
    }) {
        return made;
    }
    match which(OpKind::Boolean) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Boolean.name(), || Solidcore.boolean(a, b, op)),
    }
}

/// A body the registered kernel ([`super::held_kernel`]) makes from profiles alone (a sweep, a
/// loft), held by it, with its history renumbered and checked over no operands. `None` when no
/// kernel is registered or it does not take the operation: solidcore runs it.
fn held_make(
    op: OpKind,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
    ) -> Option<std::result::Result<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Body>> {
    super::held_kernel::ask(op.name(), ask).map(|made| made.and_then(made_from_nothing))
}

/// A body the registered kernel made from no operands, held, with its history renumbered and
/// checked over none.
fn made_from_nothing(made: std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>) -> Result<Body> {
    let result = Body::held(made);
    match result.kernel_history(Some(&[])) {
        Some(Ok(history)) => result.with_history(history, &[]),
        Some(Err(e)) => Err(e),
        None => Ok(result),
    }
}

/// [`held_make`] for an operation that makes several bodies (an extrusion of regions that stay
/// apart): each held by the registered kernel, with its history renumbered and checked over no
/// operands.
fn held_make_each(
    op: OpKind,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
    ) -> Option<std::result::Result<Vec<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Vec<Body>>> {
    super::held_kernel::ask(op.name(), ask).map(|made| made.and_then(|made| made.into_iter().map(made_from_nothing).collect()))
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
    super::held_kernel::ask(what, ask).map(|made| made.and_then(made_from_nothing))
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
    let operand = match super::held_kernel::holds(body, what)? {
        Ok(operand) => operand,
        Err(e) => return Some(Err(e)),
    };
    Some(super::held_kernel::ask(what, |k| ask(k, operand.held()))?.and_then(|made| made_from(made, body, &operand)))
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
    let operand = match super::held_kernel::holds(body, what)? {
        Ok(operand) => operand,
        Err(e) => return Some(Err(e)),
    };
    let (pieces, rest) = match super::held_kernel::ask(what, |k| ask(k, operand.held()))? {
        Ok(made) => made,
        Err(e) => return Some(Err(e)),
    };
    let pieces = pieces.into_iter().map(|m| made_from(m, body, &operand)).collect::<Result<Vec<_>>>();
    Some(pieces.and_then(|p| Ok((p, rest.map(|m| made_from(m, body, &operand)).transpose()?))))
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
    let operands = match super::held_kernel::holds_all(bodies, what)? {
        Ok(operands) => operands,
        Err(e) => return Some(Err(e)),
    };
    let held: Vec<&dyn solidcraft_kernel_api::HeldBody> = operands.iter().map(super::held_kernel::Operand::held).collect();
    let (made, extra) = match super::held_kernel::ask(what, |k| ask(k, &held))? {
        Ok(made) => made,
        Err(e) => return Some(Err(e)),
    };
    let result = Body::held(made);
    let result = match result.kernel_history_over(Some(bodies), &super::held_kernel::exchanged(&operands)) {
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
    let operand = match super::held_kernel::holds(body, op.name())? {
        Ok(operand) => operand,
        Err(e) => return Some(Err(e)),
    };
    Some(
        super::held_kernel::ask(op.name(), |k| ask(k, operand.held()))?.and_then(|(made, extra)| made_from(made, body, &operand).map(|b| (b, extra))),
    )
}

/// A body the registered kernel made from `body` (`operand`, as it holds it), held, with its
/// history renumbered (through its import's ids, when it imported `body`) and checked over
/// `[body]`.
fn made_from(made: std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, body: &Body, operand: &super::held_kernel::Operand<'_>) -> Result<Body> {
    let result = Body::held(made);
    match result.kernel_history_over(Some(&[body]), &[operand.exchanged()]) {
        Some(Ok(history)) => result.with_history(history, &[body]),
        Some(Err(e)) => Err(e),
        None => Ok(result),
    }
}

/// [`held_one`] for an operation that makes several bodies of one (a split): each held by the
/// registered kernel, with its history renumbered and checked over `[body]`.
fn held_parts(
    body: &Body,
    op: OpKind,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &dyn solidcraft_kernel_api::HeldBody,
    ) -> Option<std::result::Result<Vec<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Vec<Body>>> {
    let operand = match super::held_kernel::holds(body, op.name())? {
        Ok(operand) => operand,
        Err(e) => return Some(Err(e)),
    };
    Some(
        super::held_kernel::ask(op.name(), |k| ask(k, operand.held()))?
            .and_then(|made| made.into_iter().map(|m| made_from(m, body, &operand)).collect()),
    )
}

/// The body of a face tool as kernel `k` holds it for a split ([`held_sheet`]); `None` for
/// any other tool, or a sheet it does not hold and does not import.
fn tool_sheet<'a>(tool: &'a SplitTool, k: &dyn solidcraft_kernel_api::HeldKernel) -> Option<super::held_kernel::Operand<'a>> {
    match tool {
        SplitTool::Face { body, .. } => held_sheet(body, k),
        _ => None,
    }
}

/// `tool` as kernel `k` names it ([`solidcraft_kernel_api::HeldSplitTool`]), a face tool's body
/// as `sheet` ([`tool_sheet`]): `None` when it is a face of a body that kernel neither holds nor
/// imported, or whose ids do not give the face (the kernel cannot take it then: solidcore
/// splits, counted).
fn held_tool<'a>(
    tool: &'a SplitTool,
    sheet: Option<&'a super::held_kernel::Operand<'_>>,
    k: &dyn solidcraft_kernel_api::HeldKernel,
) -> Option<solidcraft_kernel_api::HeldSplitTool<'a>> {
    use solidcraft_kernel_api::HeldSplitTool;
    Some(match tool {
        SplitTool::Plane(p) => HeldSplitTool::Plane(*p),
        SplitTool::Face { body, face } => {
            HeldSplitTool::Face { body: sheet?.held(), face: body.held_face_ids(k.backend().0, &[*face])?.first().copied()? }
        }
        SplitTool::Curves { plane, curves, along } => HeldSplitTool::Curves { plane: *plane, curves, along: *along },
        SplitTool::Curves3d { wires } => HeldSplitTool::Curves3d { wires },
    })
}

/// `sheet` as kernel `k` holds it for a split: its own body, or imported (solidcore's, or
/// another kernel's) as an operand is ([`super::held_kernel::operand`]); `None` when it imports
/// nothing or failed to (logged): the kernel is not asked then, and solidcore splits, counted.
fn held_sheet<'a>(sheet: &'a Body, k: &dyn solidcraft_kernel_api::HeldKernel) -> Option<super::held_kernel::Operand<'a>> {
    super::held_kernel::operand(sheet, k, OpKind::Split.name()).ok().flatten()
}

/// Which face of `body` each face of `split` (a split of its faces) came from, read from the
/// history the router renumbered: a piece of a face is Split from it, any other face Kept.
fn split_map(split: &Body) -> Result<Vec<usize>> {
    use crate::history::FaceOrigin;
    let history = split.history().ok_or_else(|| crate::KernelError::Failed("a held split gives no history to map its faces by".into()))?;
    history
        .faces
        .iter()
        .map(|f| match f.origins[..] {
            [FaceOrigin::Face { operand: 0, face }] => Ok(face),
            _ => Err(crate::KernelError::Failed("a held split gives a face that is not one face of the body".into())),
        })
        .collect()
}

/// The boolean of two bodies the registered kernel holds ([`super::held_kernel`]), made by that
/// kernel and held by it, with its history renumbered and checked over `[a, b]`. `None` when no
/// kernel is registered, it does not hold both bodies, or it does not take the boolean: solidcore
/// runs it then.
fn held_boolean(a: &Body, b: &Body, op: BoolOp) -> Option<Result<Option<Body>>> {
    // An operand another kernel's (or solidcore's): solidcore runs it, counted as a fallback.
    let operands = match super::held_kernel::holds_all(&[a, b], OpKind::Boolean.name())? {
        Ok(operands) => operands,
        Err(e) => return Some(Err(e)),
    };
    let [oa, ob] = &operands[..] else { return None };
    let made = match super::held_kernel::ask(OpKind::Boolean.name(), |k| k.boolean(oa.held(), ob.held(), op))? {
        Ok(made) => made,
        Err(e) => return Some(Err(e)),
    };
    let Some(made) = made else { return Some(Ok(None)) };
    let body = Body::held(made);
    Some(match body.kernel_history_over(Some(&[a, b]), &super::held_kernel::exchanged(&operands)) {
        Some(Ok(history)) => body.with_history(history, &[a, b]).map(Some),
        Some(Err(e)) => Err(e),
        None => Ok(Some(body)),
    })
}

/// Constant-radius fillet of the edges nearest to the given points. A radius too large for the
/// faces around the edges is refused with [`crate::KernelError::TooLarge`] ([`crate::fillet_max`]
/// finds the largest that works).
pub fn fillet(body: &Body, edges: &[Vec3], radius: f64) -> Result<Body> {
    if let Some(made) = held_one(body, OpKind::Fillet, |k, h| k.fillet(h, edges, radius, FilletTurn::Mitre)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::Fillet, &[body], |k, f| match f {
        [fb] => k.fillet(fb, edges, radius, FilletTurn::Mitre).map(Some),
        _ => Err(solidcraft_kernel_api::BackendError::Invalid("a fillet takes one body".into())),
    }) {
        return made.and_then(|b| b.ok_or_else(|| crate::KernelError::Failed("the fillet is empty".into())));
    }
    match which(OpKind::Fillet) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Fillet.name(), || Solidcore.fillet(body, edges, radius, FilletTurn::Mitre)),
    }
}

/// [`fillet`], its rounds turning at side edges as `turn` says, with the picks whose edges are
/// gone: where some rounds overflow their faces those are built first, and a picked edge one of
/// them removes whole is not rounded; a single concave round running off the flat face it rolls
/// on carries that face on.
pub fn fillet_removing(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    if let Some(made) = held_one_with(body, OpKind::Fillet, |k, h| k.fillet_removing(h, edges, radius, turn)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    {
        let mut gone = Vec::new();
        if let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::Fillet, &[body], |k, f| match f {
            [fb] => k.fillet_removing(fb, edges, radius, turn).map(|(s, g)| {
                gone = g;
                Some(s)
            }),
            _ => Err(solidcraft_kernel_api::BackendError::Invalid("a fillet takes one body".into())),
        }) {
            return made.and_then(|b| b.ok_or_else(|| crate::KernelError::Failed("the fillet is empty".into()))).map(|b| (b, gone));
        }
    }
    match which(OpKind::Fillet) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Fillet.name(), || Solidcore.fillet_removing(body, edges, radius, turn)),
    }
}

/// The fillet of each edge at its own radius (`radii` in `edges`' order), in one blend.
pub fn fillet_each(body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<Body> {
    if let Some(made) = held_one(body, OpKind::Fillet, |k, h| k.fillet_each(h, edges, radii, turn)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::Fillet, &[body], |k, f| match f {
        [fb] => k.fillet_each(fb, edges, radii, turn).map(Some),
        _ => Err(solidcraft_kernel_api::BackendError::Invalid("a fillet takes one body".into())),
    }) {
        return made.and_then(|b| b.ok_or_else(|| crate::KernelError::Failed("the fillet is empty".into())));
    }
    match which(OpKind::Fillet) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Fillet.name(), || Solidcore.fillet_each(body, edges, radii, turn)),
    }
}

/// Constant-radius rounds set back from the corners at the vertices nearest each point by its
/// distance, with a patch between the rounds there.
pub fn fillet_setback(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    if let Some(made) = held_one(body, OpKind::Fillet, |k, h| k.fillet_setback(h, edges, radius, setbacks)) {
        return made;
    }
    match which(OpKind::Fillet) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Fillet.name(), || Solidcore.fillet_setback(body, edges, radius, setbacks)),
    }
}

/// [`chamfer`], and where a single concave chamfer runs off the flat face it rolls on, that face
/// carried on.
pub fn chamfer_carrying_face(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    if let Some(made) = held_one(body, OpKind::Chamfer, |k, h| k.chamfer_carrying_face(h, edges, distance)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::Chamfer, &[body], |k, f| match f {
        [fb] => k.chamfer_carrying_face(fb, edges, distance).map(Some),
        _ => Err(solidcraft_kernel_api::BackendError::Invalid("a chamfer takes one body".into())),
    }) {
        return made.and_then(|b| b.ok_or_else(|| crate::KernelError::Failed("the chamfer is empty".into())));
    }
    match which(OpKind::Chamfer) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Chamfer.name(), || Solidcore.chamfer_carrying_face(body, edges, distance)),
    }
}

/// [`chamfer_sides`], carrying a flat face on as [`chamfer_carrying_face`].
pub fn chamfer_sides_carrying_face(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, flip: bool) -> Result<Body> {
    if let Some(made) = held_one(body, OpKind::Chamfer, |k, h| k.chamfer_sides_carrying_face(h, edges, d1, side, flip)) {
        return made;
    }
    match which(OpKind::Chamfer) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Chamfer.name(), || Solidcore.chamfer_sides_carrying_face(body, edges, d1, side, flip)),
    }
}

/// An equal chamfer of the edges nearest to the given points.
pub fn chamfer(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    if let Some(made) = held_one(body, OpKind::Chamfer, |k, h| k.chamfer(h, edges, distance)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::Chamfer, &[body], |k, f| match f {
        [fb] => k.chamfer(fb, edges, distance).map(Some),
        _ => Err(solidcraft_kernel_api::BackendError::Invalid("it takes one body".into())),
    }) {
        return made.and_then(|b| b.ok_or_else(|| crate::KernelError::Failed("the result is empty".into())));
    }
    match which(OpKind::Chamfer) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Chamfer.name(), || Solidcore.chamfer(body, edges, distance)),
    }
}

/// A chamfer with different setbacks on the two faces of each edge: `d1` along the first face
/// (the one facing up most, the other with `flip`), the second side by distance or angle.
pub fn chamfer_sides(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, flip: bool) -> Result<Body> {
    if let Some(made) = held_one(body, OpKind::Chamfer, |k, h| k.chamfer_sides(h, edges, d1, side, flip)) {
        return made;
    }
    match which(OpKind::Chamfer) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Chamfer.name(), || Solidcore.chamfer_sides(body, edges, d1, side, flip)),
    }
}

/// The body hollowed to `thickness`, open at the faces nearest `open`.
pub fn shell(b: &Body, open: &[Vec3], thickness: f64) -> Result<Body> {
    if let Some(made) = held_one(b, OpKind::Shell, |k, h| k.shell(h, open, thickness)) {
        // What solidcore's shell keeps on its result beside the shape (`polyhedron::shell`),
        // read from the body and the result's faces: the lines its faces were split along on
        // purpose, and the outer and inner shell roles of its planar walls.
        return made.and_then(|s| s.inherit_split_lines(&[b]).with_shell_planar_sources(b, thickness, open));
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::Shell, &[b], |k, f| match f {
        [fb] => k.shell(fb, open, thickness).map(Some),
        _ => Err(solidcraft_kernel_api::BackendError::Invalid("it takes one body".into())),
    }) {
        return made.and_then(|b| b.ok_or_else(|| crate::KernelError::Failed("the result is empty".into())));
    }
    match which(OpKind::Shell) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Shell.name(), || Solidcore.shell(b, open, thickness)),
    }
}

/// A sheet thickened to `thickness`, to both sides when `symmetric`.
pub fn thicken(body: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
    if let Some(made) = held_one(body, OpKind::Thicken, |k, h| k.thicken(h, thickness, symmetric)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::Thicken, &[body], |k, f| match f {
        [fb] => k.thicken(fb, thickness, symmetric).map(Some),
        _ => Err(solidcraft_kernel_api::BackendError::Invalid("it takes one body".into())),
    }) {
        return made.and_then(|b| b.ok_or_else(|| crate::KernelError::Failed("the result is empty".into())));
    }
    match which(OpKind::Thicken) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Thicken.name(), || Solidcore.thicken(body, thickness, symmetric)),
    }
}

/// The faces nearest `at` moved `distance` along their normals.
pub fn offset_faces(b: &Body, at: &[Vec3], distance: f64) -> Result<Body> {
    if let Some(made) = held_one(b, OpKind::OffsetFaces, |k, h| k.offset_faces(h, at, distance)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::OffsetFaces, &[b], |k, f| match f {
        [fb] => k.offset_faces(fb, at, distance).map(Some),
        _ => Err(solidcraft_kernel_api::BackendError::Invalid("it takes one body".into())),
    }) {
        return made.and_then(|b| b.ok_or_else(|| crate::KernelError::Failed("the result is empty".into())));
    }
    match which(OpKind::OffsetFaces) {
        Which::Solidcore => super::held_kernel::reran(OpKind::OffsetFaces.name(), || Solidcore.offset_faces(b, at, distance)),
    }
}

/// Rotate one face's support about `axis` through `origin` by `angle` radians, then translate
/// it. The neighbouring faces extend or trim to meet it.
pub fn transform_face(b: &Body, at: Vec3, translate: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Result<Body> {
    if let Some(made) = held_one(b, OpKind::TransformFace, |k, h| k.transform_face(h, at, translate, origin, axis, angle)) {
        return made;
    }
    match which(OpKind::TransformFace) {
        Which::Solidcore => {
            super::held_kernel::reran(OpKind::TransformFace.name(), || Solidcore.transform_face(b, at, translate, origin, axis, angle))
        }
    }
}

/// Tilt the faces near `faces` by `angle` about their line on the neutral plane, so that they
/// lean in (positive angle) going along `pull`.
pub fn draft(b: &Body, faces: &[Vec3], neutral: &Plane, pull: Vec3, angle: f64) -> Result<Body> {
    if let Some(made) = held_one(b, OpKind::Draft, |k, h| k.draft(h, faces, neutral, pull, angle)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::Draft, &[b], |k, f| match f {
        [fb] => k.draft(fb, faces, neutral, pull, angle).map(Some),
        _ => Err(solidcraft_kernel_api::BackendError::Invalid("it takes one body".into())),
    }) {
        return made.and_then(|b| b.ok_or_else(|| crate::KernelError::Failed("the result is empty".into())));
    }
    match which(OpKind::Draft) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Draft.name(), || Solidcore.draft(b, faces, neutral, pull, angle)),
    }
}

/// Split the given faces (indices in `body`'s face order) where the tool meets them, with the
/// body face each face of the result came from (in face order). The solid is unchanged; the
/// result's history is over `[body]`.
pub fn split_faces_with_map(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>)> {
    if let Some(made) = held_one(body, OpKind::Split, |k, h| {
        let sheet = tool_sheet(tool, k);
        k.split_faces(h, &body.held_face_ids(k.backend().0, faces)?, &held_tool(tool, sheet.as_ref(), k)?)
    }) {
        return made.and_then(|b| split_map(&b).map(|map| (b, map)));
    }
    match which(OpKind::Split) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Split.name(), || Solidcore.split_faces(body, faces, tool)),
    }
}

/// [`split_faces_with_map`], except that a listed face the tool misses is left whole and named
/// in the third value instead of refusing the split; a tool that misses them all is refused. A
/// body a held kernel keeps is split by that kernel the same way; a kernel that does not leave
/// missed faces whole splits every listed face or refuses.
pub fn split_faces_where_crossed(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>, Vec<usize>)> {
    let made = held_one_with(body, OpKind::Split, |k, h| {
        let ids = body.held_face_ids(k.backend().0, faces)?;
        let sheet = tool_sheet(tool, k);
        let tool = held_tool(tool, sheet.as_ref(), k)?;
        let made = k.split_faces_where_crossed(h, &ids, &tool).or_else(|| k.split_faces(h, &ids, &tool).map(|r| r.map(|b| (b, Vec::new()))));
        made.map(|r| r.map(|(b, missed)| (b, (missed, ids))))
    });
    if let Some(made) = made {
        let (b, (missed, ids)) = made?;
        let map = split_map(&b)?;
        // The kernel names the faces it left whole by its ids, each one of `ids`.
        let missed = missed
            .iter()
            .map(|m| {
                ids.iter()
                    .position(|id| id == m)
                    .and_then(|i| faces.get(i).copied())
                    .ok_or_else(|| crate::KernelError::Failed("a held split leaves whole a face it was not given".into()))
            })
            .collect::<Result<Vec<_>>>()?;
        return Ok((b, map, missed));
    }
    match which(OpKind::Split) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Split.name(), || crate::splitface::split_faces_where_crossed(body, faces, tool)),
    }
}

/// [`split_faces_with_map`] without the map.
pub fn split_faces(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<Body> {
    split_faces_with_map(body, faces, tool).map(|(b, _)| b)
}

/// Split a body into the closed parts on either side of a tool, those on its back first; a body
/// the tool misses or only nicks comes back whole. Each part's history is over `[body]`.
pub fn split_body(body: &Body, tool: &SplitTool) -> Result<Vec<Body>> {
    if let Some(made) = held_parts(body, OpKind::Split, |k, h| {
        let sheet = tool_sheet(tool, k);
        k.split_body(h, &held_tool(tool, sheet.as_ref(), k)?)
    }) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let SplitTool::Plane(plane) = tool
        && let Some(made) = super::foreign::run_parts(
            &crate::backend::Occt,
            OpKind::Split,
            &[body],
            |k, f| match f {
                [fb] => k.split_body(fb, &solidcraft_kernel_api::SplitTool::Plane(*plane)),
                _ => Err(solidcraft_kernel_api::BackendError::Invalid("a split takes one body".into())),
            },
            |parts| back_then_front(plane, parts),
        )
    {
        return made;
    }
    match which(OpKind::Split) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Split.name(), || Solidcore.split_body(body, tool)),
    }
}

/// Another kernel's pieces of a body split by `plane` in solidcore's order, the one on the
/// plane's back first: refused unless there is one piece on each side (solidcore's whole body
/// where the plane misses or nicks it, and its order of several pieces a side, are its own).
#[cfg(feature = "backend-occt")]
fn back_then_front(plane: &Plane, parts: Vec<Body>) -> std::result::Result<Vec<Body>, solidcraft_kernel_api::BackendError> {
    use solidcraft_geom::PlaneGeom as _;
    use solidcraft_kernel_api::BackendError;
    let mut sided = Vec::with_capacity(parts.len());
    for part in parts {
        let at = crate::measure(&part).map_err(|e| BackendError::Exchange(format!("a piece can't be measured ({e})")))?.centroid;
        sided.push((plane.height(at), part));
    }
    match <[_; 2]>::try_from(sided) {
        Ok([(a, back), (b, front)]) if a < 0.0 && b > 0.0 => Ok(vec![back, front]),
        Ok([(a, front), (b, back)]) if a > 0.0 && b < 0.0 => Ok(vec![back, front]),
        Ok(_) => Err(BackendError::Unsupported("a split that leaves both pieces on one side".into())),
        Err(sided) => Err(BackendError::Unsupported(format!("a split into {} pieces", sided.len()))),
    }
}

/// Split a body with faces of another body exactly as they are, never extended: `faces` (in
/// `sheet`'s face order) and `face` are the tool, `face` gives the sides. Refused unless they cut
/// it into closed solids.
pub fn split_body_by_faces(body: &Body, sheet: &Body, face: usize, faces: &[usize]) -> Result<Vec<Body>> {
    if let Some(made) = held_parts(body, OpKind::Split, |k, h| {
        let held = held_sheet(sheet, k)?;
        let ids = sheet.held_face_ids(k.backend().0, faces)?;
        k.split_body_by_faces(h, held.held(), sheet.held_face_ids(k.backend().0, &[face])?.first().copied()?, &ids)
    }) {
        return made;
    }
    match which(OpKind::Split) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Split.name(), || Solidcore.split_body_by_faces(body, sheet, face, faces)),
    }
}

/// Split a body with every face of the surface body `sheet` as it is, where that cuts it into
/// closed solids (`None` where it doesn't); `face` gives the sides.
pub fn split_body_by_sheet_where_it_cuts(body: &Body, sheet: &Body, face: usize) -> Result<Option<Vec<Body>>> {
    if let Some(operand) = super::held_kernel::holds(body, OpKind::Split.name()) {
        let operand = operand?;
        let held = operand.held();
        if let Some(made) = super::held_kernel::ask(OpKind::Split.name(), |k| {
            let tool = held_sheet(sheet, k)?;
            k.split_body_by_sheet_where_it_cuts(held, tool.held(), sheet.held_face_ids(k.backend().0, &[face])?.first().copied()?)
        }) {
            return made?.map(|parts| parts.into_iter().map(|m| made_from(m, body, &operand)).collect()).transpose();
        }
    }
    match which(OpKind::Split) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Split.name(), || Solidcore.split_body_by_sheet_where_it_cuts(body, sheet, face)),
    }
}

/// A surface body trimmed by a tool, keeping what `keep` says. Each kept face is the face it is
/// a piece of (its history is over `[body]`).
pub fn trim_keep(body: &Body, tool: &SplitTool, keep: TrimKeep) -> Result<Body> {
    if let Some(made) = held_one(body, OpKind::Split, |k, h| {
        let sheet = tool_sheet(tool, k);
        k.trim_keep(h, &held_tool(tool, sheet.as_ref(), k)?, keep)
    }) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let SplitTool::Plane(plane) = tool
        && body.is_surface()
        && let Some(made) = super::foreign::run(&crate::backend::Occt, OpKind::Split, &[body], |k, f| match f {
            [fb] => k.trim_keep(fb, &solidcraft_kernel_api::SplitTool::Plane(*plane), keep).map(Some),
            _ => Err(solidcraft_kernel_api::BackendError::Invalid("a trim takes one body".into())),
        })
    {
        return made.and_then(|b| b.ok_or_else(|| crate::KernelError::Failed("the trim is empty".into())));
    }
    match which(OpKind::Split) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Split.name(), || Solidcore.trim_keep(body, tool, keep)),
    }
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
    match which(OpKind::Sweep) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Sweep.name(), || Solidcore.sweep(plane, region, &path, &options, sides)),
    }
}

/// Sweep a planar region along a path through 3D sketch curves: its splines exactly, its
/// polylines as lines.
pub fn sweep_point_path_with(plane: &Plane, region: &Region2, path: &PointPath, ctl: &SweepControl) -> Result<Body> {
    let (path, options) = (crate::sweep_api::point_path(path), crate::sweep_api::options(ctl));
    match which(OpKind::Sweep) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Sweep.name(), || Solidcore.sweep_points(plane, region, &path, &options)),
    }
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
    match which(OpKind::Sweep) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Sweep.name(), || Solidcore.sweep_helix(plane, region, helix)),
    }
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
    match which(OpKind::Loft) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Loft.name(), || Solidcore.loft(sections, rails, fit)),
    }
}

/// A loft through regions with matching hole counts: hole walls are built alongside the outline
/// and share the end caps.
pub fn loft_regions(sections: &[(Plane, Region2)]) -> Result<Body> {
    if let Some(made) = held_make(OpKind::Loft, |k| k.loft_regions(sections)) {
        return made;
    }
    match which(OpKind::Loft) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Loft.name(), || Solidcore.loft_regions(sections)),
    }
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
    match which(OpKind::Loft) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Loft.name(), || Solidcore.loft_to_point_tangent(plane, lp, apex)),
    }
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
    match which(OpKind::Loft) {
        Which::Solidcore => super::held_kernel::reran(OpKind::Loft.name(), || Solidcore.loft_to_point(plane, lp, apex, rails, fit)),
    }
}

/// Everything `b` passes through as `motion` carries it (its swept volume): solidcore's, the only
/// kernel that builds it.
pub fn swept_volume(b: &Body, motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Body> {
    Solidcore.swept_volume(b, motion)
}
