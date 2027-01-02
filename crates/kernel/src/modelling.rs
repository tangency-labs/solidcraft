//! The router's body-making operations ([`solidcraft_kernel_api::Modelling`]) whose dispatch
//! moved up from solidcore's adapter, family by family (docs/design/kernel-layer.md §1): for each,
//! the router asks a registered kernel first ([`crate::held_kernel`]) and has the adapter adopt
//! what it made (`solidcraft_kernel_solidcore::adopt`), else runs the kernel [`which`] names.
//!
//! The primitives: [`box_solid`], [`cylinder`], [`sphere`], [`torus`], [`wedge`]. Extrusions:
//! [`extrude`], [`extrude_whole_sides`], [`extrude_planar_regions`], [`extrude_tapered`],
//! [`extrude_tapered_between`]. Revolutions: [`revolve`], [`revolve_whole`],
//! [`revolve_joining_arcs`], [`revolve_whole_sides`]. The [`boolean`]. Fillets and chamfers:
//! [`fillet`], [`fillet_removing`], [`fillet_each`], [`fillet_setback`], [`chamfer`],
//! [`chamfer_sides`], [`chamfer_carrying_face`], [`chamfer_sides_carrying_face`]. Shells and
//! face moves: [`shell`], [`thicken`], [`offset_faces`], [`transform_face`], [`draft`]. Splits
//! and trims: [`split_faces_with_map`], [`split_faces_where_crossed`], [`split_faces`],
//! [`split_body`], [`split_body_by_faces`], [`split_body_by_sheet_where_it_cuts`], [`trim_keep`],
//! [`mutual_trim`].
//! Sweeps and lofts: [`sweep`], [`sweep_with`], [`sweep_whole_sides`], [`sweep_point_path_with`],
//! [`sweep_helix`], [`sweep_helix_radial`], [`swept_volume`], [`loft`], [`loft_with_rails`],
//! [`loft_regions`], [`loft_to_point`], [`loft_to_point_tangent`], [`loft_to_point_with_rails`].

use solidcraft_kernel_api::record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel_api::{
    Axis2, BoolOp, ChamferSide, DraftCorner, EndChamfer, ExtrudeSides, FilletTurn, FirstFace, FurtherSide, HeldBody, HeldKernel, Helix, Modelling,
    OpKind, Primitive, RailFit, RevolveSides, ShellNotes, ShortSides, Taper, ThickWall, TrimKeep,
};

use crate::{Body, FaceSetRefusal, FaceSetTool, PathSeg, PointPath, Result, SplitTool, SweepOptions, Which, which};
use solidcraft_kernel_solidcore::adopt;
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The axis-aligned box between two opposite corners.
///
/// # Errors
/// The kernel's refusal (a box with no volume).
pub fn box_solid(a: Vec3, b: Vec3) -> Result<Body> {
    primitive(&Primitive::Box { a, b })
}

/// A cylinder standing on `base`, along `axis`, `height` long.
///
/// # Errors
/// The kernel's refusal (a zero radius or height, a zero axis).
pub fn cylinder(base: Vec3, axis: Vec3, radius: f64, height: f64) -> Result<Body> {
    primitive(&Primitive::Cylinder { base, axis, radius, height })
}

/// A sphere.
///
/// # Errors
/// The kernel's refusal (a radius not finite and positive).
pub fn sphere(center: Vec3, radius: f64) -> Result<Body> {
    primitive(&Primitive::Sphere { center, radius })
}

/// A ring torus about the z axis through `center`; needs `major > minor > 0`.
///
/// # Errors
/// The kernel's refusal (radii out of that order).
pub fn torus(center: Vec3, major: f64, minor: f64) -> Result<Body> {
    primitive(&Primitive::Torus { center, major, minor })
}

/// The wedge of the axis-aligned box `size` from `corner`. Its face at y = `size.y` spans x in
/// `top_x` and z in `top_z`, each `[low, high]` measured from `corner`; a span past the box flares
/// that face outward, and a collapsed span makes it an edge ([`Primitive::Wedge`]).
///
/// # Errors
/// The kernel's refusal (a box with no volume, spans out of order).
pub fn wedge(corner: Vec3, size: Vec3, top_x: [f64; 2], top_z: [f64; 2]) -> Result<Body> {
    primitive(&Primitive::Wedge { corner, size, top_x, top_z })
}

/// Primitive `p`: made by the registered kernel the route asks first for it and adopted as
/// solidcore names its own primitives, else by the kernel [`which`] names.
fn primitive(p: &Primitive) -> Result<Body> {
    let op = OpKind::of_primitive(p);
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.primitive(p)) {
        return made.and_then(|made| adopt::primitive(p, made));
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::primitive(p)) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.primitive(p)),
    }
}

/// `regions` on `plane`, extruded from `start` to `end` along the plane's normal: one body per
/// region that stays apart.
///
/// # Errors
/// The kernel's refusal (a profile that does not close, a zero distance).
pub fn extrude(plane: &Plane, regions: &[Region2], start: f64, end: f64) -> Result<Vec<Body>> {
    extruded(plane, regions, start, end, ExtrudeSides::AsDrawn)
}

/// [`extrude`] with each run of profile lines that continue one another in a straight line swept
/// into one side face, and each run of free-form segments that `one_curve` says are pieces of one
/// curve swept as that curve into one wall ([`ExtrudeSides::Whole`]). For the Extrude feature;
/// other builders keep a face per segment.
///
/// # Errors
/// As [`extrude`].
pub fn extrude_whole_sides(plane: &Plane, regions: &[Region2], start: f64, end: f64, one_curve: &dyn Fn(&Seg2, &Seg2) -> bool) -> Result<Vec<Body>> {
    extruded(plane, regions, start, end, ExtrudeSides::Whole(one_curve))
}

/// An extrusion made by the registered kernel the route asks first for it and adopted with the
/// construction sources solidcore gives its own, else by the kernel [`which`] names.
fn extruded(plane: &Plane, regions: &[Region2], start: f64, end: f64, sides: ExtrudeSides<'_>) -> Result<Vec<Body>> {
    let op = OpKind::Extrude;
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.extrude(plane, regions, start, end, sides)) {
        return made.and_then(|made| adopt::extrusion(plane, regions, start, end, sides, made));
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::extrude(plane, regions, start, end, sides)) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.extrude(plane, regions, start, end, sides)),
    }
}

/// The material of `regions` on `plane` (overlapping ones merged) extruded from `start` to `end`
/// along its normal, as one body.
///
/// # Errors
/// As [`extrude`].
pub fn extrude_planar_regions(plane: &Plane, regions: &[Region2], start: f64, end: f64) -> Result<Body> {
    let op = OpKind::Extrude;
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.extrude_material(plane, regions, start, end)) {
        return made.and_then(adopt::made_from_nothing);
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.extrude_material(plane, regions, start, end)),
    }
}

/// `region` extruded `length` along `dir_sign` × the plane's normal with its sides sloping by
/// `taper` (radians), sharp corners closed as `corner` says.
///
/// # Errors
/// As [`extrude_tapered_between`].
pub fn extrude_tapered(plane: &Plane, region: &Region2, length: f64, dir_sign: f64, taper: f64, corner: DraftCorner) -> Result<Body> {
    extrude_tapered_between(plane, region, 0.0, length, 0.0, dir_sign, taper, corner)
}

/// [`extrude_tapered`] from `from` to `to`, the region being the section at 0, standing straight
/// for `foot` above `from` before the sides slope ([`Taper`]).
///
/// # Errors
/// The kernel's refusal (a zero distance, a foot out of range, a taper that closes the profile).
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
    let op = OpKind::Extrude;
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.extrude_tapered(plane, region, &taper)) {
        return made.and_then(adopt::made_from_nothing);
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.extrude_tapered(plane, region, &taper)),
    }
}

/// `regions` on `plane`, turned by `angle` (radians) about the axis through `axis_origin` along
/// `axis_dir` (plane coordinates).
///
/// # Errors
/// The kernel's refusal (a profile crossing the axis, a zero angle).
pub fn revolve(plane: &Plane, regions: &[Region2], axis_origin: Vec2, axis_dir: Vec2, angle: f64) -> Result<Vec<Body>> {
    revolved(plane, regions, Axis2 { origin: axis_origin, dir: axis_dir }, angle, false, RevolveSides::AsDrawn)
}

/// [`revolve`], as the whole revolution's form where the angle is a full turn.
///
/// # Errors
/// As [`revolve`].
pub fn revolve_whole(plane: &Plane, regions: &[Region2], axis_origin: Vec2, axis_dir: Vec2, angle: f64) -> Result<Vec<Body>> {
    revolved(plane, regions, Axis2 { origin: axis_origin, dir: axis_dir }, angle, true, RevolveSides::AsDrawn)
}

/// [`revolve`] with contiguous pieces of the same circle joined before turning each profile.
///
/// # Errors
/// As [`revolve`].
pub fn revolve_joining_arcs(plane: &Plane, regions: &[Region2], axis_origin: Vec2, axis_dir: Vec2, angle: f64) -> Result<Vec<Body>> {
    revolved(plane, regions, Axis2 { origin: axis_origin, dir: axis_dir }, angle, false, RevolveSides::JoinArcs)
}

/// [`revolve`] with each run of free-form segments that `one_curve` says are pieces of one curve
/// turned as that curve into one face ([`RevolveSides::JoinFreeForm`]).
///
/// # Errors
/// As [`revolve`].
pub fn revolve_whole_sides(
    plane: &Plane,
    regions: &[Region2],
    axis_origin: Vec2,
    axis_dir: Vec2,
    angle: f64,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Vec<Body>> {
    revolved(plane, regions, Axis2 { origin: axis_origin, dir: axis_dir }, angle, false, RevolveSides::JoinFreeForm(one_curve))
}

/// [`revolve_joining_arcs`] and [`revolve_whole_sides`] at once: contiguous pieces of one circle
/// joined, and each run of free-form segments that `one_curve` says are pieces of one curve turned
/// as that curve into one face ([`RevolveSides::JoinArcsAndFreeForm`]). For the Revolve feature.
///
/// # Errors
/// As [`revolve`].
pub fn revolve_joining_arcs_and_curves(
    plane: &Plane,
    regions: &[Region2],
    axis_origin: Vec2,
    axis_dir: Vec2,
    angle: f64,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Vec<Body>> {
    revolved(plane, regions, Axis2 { origin: axis_origin, dir: axis_dir }, angle, false, RevolveSides::JoinArcsAndFreeForm(one_curve))
}

/// A revolution made by the registered kernel the route asks first for it and adopted, else by
/// the kernel [`which`] names.
fn revolved(plane: &Plane, regions: &[Region2], axis: Axis2, angle: f64, whole: bool, sides: RevolveSides<'_>) -> Result<Vec<Body>> {
    let op = OpKind::Revolve;
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.revolve(plane, regions, axis, angle, whole, sides)) {
        return made.and_then(adopt::made_each_from_nothing);
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::revolve(plane, regions, axis, angle, whole, sides)) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.revolve(plane, regions, axis, angle, whole, sides)),
    }
}

/// Whether the material of the solids `parts`, placed in one frame, is its own mirror image in
/// the plane through `origin` square to `normal` ([`Modelling::mirror_symmetric`]): `None` where
/// the kernel does not decide it.
///
/// # Errors
/// The kernel's refusal (a mesh body, or a join or difference it cannot make).
pub fn mirror_symmetric(parts: &[&Body], origin: Vec3, normal: Vec3) -> Result<Option<bool>> {
    if let Some(decided) = held_mirror_symmetric(parts, origin, normal) {
        return decided.map(Some);
    }
    crate::held_kernel::reran(OpKind::Boolean.name(), || Solidcore.mirror_symmetric(parts, origin, normal))
}

/// [`mirror_symmetric`] decided by the kernel the route asks for booleans (solidcore decides it
/// with a join and a difference) when it holds every part or imports the others: `None` when no
/// kernel is asked, a part is a mesh, or the kernel does not decide it (solidcore does then).
fn held_mirror_symmetric(parts: &[&Body], origin: Vec3, normal: Vec3) -> Option<Result<bool>> {
    if parts.is_empty() || parts.iter().any(|b| b.is_mesh()) {
        return None;
    }
    let what = OpKind::Boolean.name();
    let operands = match crate::held_kernel::holds_all(parts, what)? {
        Ok(operands) => operands,
        Err(e) => return Some(Err(e)),
    };
    let held: Vec<&dyn solidcraft_kernel_api::HeldBody> = operands.iter().map(crate::held_kernel::Operand::held).collect();
    crate::held_kernel::ask(what, |k| k.mirror_symmetric(&held, origin, normal))
}

/// Boolean of two bodies. The result may be empty (`Ok(None)`) for a cut that removes
/// everything or an intersection of disjoint bodies. The result carries its exact history
/// ([`Body::history`]) over the operands `[a, b]` where the kernel reports it.
///
/// # Errors
/// The kernel's refusal (a result its check refuses).
pub fn boolean(a: &Body, b: &Body, op: BoolOp) -> Result<Option<Body>> {
    if let Some(made) = held_boolean(a, b, op) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::boolean(a, b, op)) {
        return made;
    }
    match which(OpKind::Boolean) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Boolean.name(), || Solidcore.boolean(a, b, op)),
    }
}

/// `body` cut by `tools` one after the other: what each left, up to the first that left nothing
/// (`None`). The answers are those of a [`boolean`] for each tool on what the one before left.
///
/// # Errors
/// The first cut the kernel refuses.
pub fn cut_in_turn(body: &Body, tools: &[&Body]) -> Result<Vec<Option<Body>>> {
    solidcraft_kernel_solidcore::cut_in_turn(body, tools, &|a, b| boolean(a, b, BoolOp::Cut))
}

/// The union of `bodies` in one operation, its history over `bodies` in order; at least one
/// body. Made by the registered kernel the route asks first for booleans when it holds (or
/// imports) every body and takes it, adopted (`adopt::union_all`); else solidcore's
/// ([`solidcraft_kernel_solidcore::union_all`]).
///
/// # Errors
/// The run was cancelled, no bodies, or the kernel's refusal (too many bodies, a result its
/// check refuses).
pub fn union_all(bodies: &[&Body]) -> Result<Body> {
    if bodies.len() >= 2 && !solidcraft_kernel_solidcore::watch::cancelled() && !bodies.iter().any(|b| b.is_mesh()) {
        let what = OpKind::Boolean.name();
        let operands = match crate::held_kernel::holds_all(bodies, what) {
            Some(Ok(operands)) => Some(operands),
            Some(Err(e)) => return Err(e),
            None => None,
        };
        if let Some(operands) = operands {
            let held: Vec<&dyn solidcraft_kernel_api::HeldBody> = operands.iter().map(crate::held_kernel::Operand::held).collect();
            if let Some(made) = crate::held_kernel::ask(what, |k| k.union_all(&held)) {
                return made.and_then(|made| adopt::union_all(made, bodies));
            }
        }
    }
    crate::held_kernel::reran(OpKind::Boolean.name(), || solidcraft_kernel_solidcore::union_all(bodies))
}

/// The boolean of two bodies the registered kernel the route asks first holds, made by that
/// kernel and adopted (`adopt::boolean`). A tool apart from the body is no kernel's work
/// (`adopt::boolean_apart`). `None` when no kernel is asked, it does not hold both bodies, or it
/// does not take the boolean: solidcore runs it then.
fn held_boolean(a: &Body, b: &Body, op: BoolOp) -> Option<Result<Option<Body>>> {
    // Marked whoever makes it: a held kernel's result is of the family too.
    crate::result_versions::mark(OpKind::Boolean);
    let what = OpKind::Boolean.name();
    // An operand another kernel's (or solidcore's): solidcore runs it, counted as a fallback.
    let operands = match crate::held_kernel::holds_all(&[a, b], what)? {
        Ok(operands) => operands,
        Err(e) => return Some(Err(e)),
    };
    if let Some(apart) = adopt::boolean_apart(a, b, op) {
        return Some(apart);
    }
    let [oa, ob] = &operands[..] else { return None };
    let made = crate::held_kernel::ask(what, |k| k.boolean(oa.held(), ob.held(), op))?;
    Some(made.and_then(|made| adopt::boolean(a, b, op, made)))
}

/// `op` on `body` made by the registered kernel the route asks first for it, when that kernel
/// holds the body, and adopted (`adopt::made_from`), with what the operation also gives back
/// (`T`: the picks a fillet left out, say). `None` when no kernel is asked, it does not hold the
/// body (counted), or it does not take the operation: solidcore runs it then.
#[allow(clippy::type_complexity)]
fn held_one<T>(
    body: &Body,
    op: OpKind,
    ask: impl FnOnce(
        &dyn HeldKernel,
        &dyn HeldBody,
    ) -> Option<std::result::Result<(std::sync::Arc<dyn HeldBody>, T), solidcraft_kernel_api::BackendError>>,
) -> Option<Result<(Body, T)>> {
    crate::result_versions::mark(op);
    let held = match crate::held_kernel::holds(body, op.name())? {
        Ok(held) => held,
        Err(e) => return Some(Err(e)),
    };
    Some(crate::held_kernel::ask(op.name(), |k| ask(k, held.held()))?.and_then(|(made, extra)| adopt::made_from(made, body).map(|b| (b, extra))))
}

/// [`held_one`] for an operation that gives back the body alone, adopted by `adopt` (for what
/// solidcore's own operation keeps beside the shape) instead of `adopt::made_from`.
#[allow(clippy::type_complexity)]
fn held_body_as(
    body: &Body,
    op: OpKind,
    ask: impl FnOnce(&dyn HeldKernel, &dyn HeldBody) -> Option<std::result::Result<std::sync::Arc<dyn HeldBody>, solidcraft_kernel_api::BackendError>>,
    adopt: impl FnOnce(std::sync::Arc<dyn HeldBody>) -> Result<Body>,
) -> Option<Result<Body>> {
    crate::result_versions::mark(op);
    let held = match crate::held_kernel::holds(body, op.name())? {
        Ok(held) => held,
        Err(e) => return Some(Err(e)),
    };
    Some(crate::held_kernel::ask(op.name(), |k| ask(k, held.held()))?.and_then(adopt))
}

/// [`held_one`] for an operation that gives back the body alone.
fn held_body(
    body: &Body,
    op: OpKind,
    ask: impl FnOnce(&dyn HeldKernel, &dyn HeldBody) -> Option<std::result::Result<std::sync::Arc<dyn HeldBody>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Body>> {
    held_one(body, op, |k, h| ask(k, h).map(|r| r.map(|made| (made, ())))).map(|r| r.map(|(b, ())| b))
}

/// Constant-radius fillet of the edges nearest to the given points. A radius too large for the
/// faces around the edges is refused with [`crate::KernelError::TooLarge`] ([`crate::fillet_max`]
/// finds the largest that works).
///
/// # Errors
/// The kernel's refusal (a radius too large, an edge it cannot round).
pub fn fillet(body: &Body, edges: &[Vec3], radius: f64) -> Result<Body> {
    if let Some(made) = held_body(body, OpKind::Fillet, |k, h| k.fillet(h, edges, radius, FilletTurn::Mitre)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::fillet(body, edges, radius)) {
        return made;
    }
    match which(OpKind::Fillet) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Fillet.name(), || Solidcore.fillet(body, edges, radius, FilletTurn::Mitre)),
    }
}

/// [`fillet`], its rounds turning at side edges as `turn` says, with the picks whose edges are
/// gone: where some rounds overflow their faces those are built first, and a picked edge one of
/// them removes whole is not rounded; a single concave round running off the flat face it rolls
/// on carries that face on.
///
/// # Errors
/// As [`fillet`].
pub fn fillet_removing(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    if let Some(made) = held_one(body, OpKind::Fillet, |k, h| k.fillet_removing(h, edges, radius, turn)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::fillet_removing(body, edges, radius, turn)) {
        return made;
    }
    match which(OpKind::Fillet) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Fillet.name(), || Solidcore.fillet_removing(body, edges, radius, turn)),
    }
}

/// The fillet of each edge at its own radius (`radii` in `edges`' order), in one blend.
///
/// # Errors
/// As [`fillet`].
pub fn fillet_each(body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<Body> {
    if let Some(made) = held_body(body, OpKind::Fillet, |k, h| k.fillet_each(h, edges, radii, turn)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::fillet_each(body, edges, radii, turn)) {
        return made;
    }
    match which(OpKind::Fillet) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Fillet.name(), || Solidcore.fillet_each(body, edges, radii, turn)),
    }
}

/// Constant-radius rounds set back from the corners at the vertices nearest each point by its
/// distance, with a patch between the rounds there.
///
/// # Errors
/// As [`fillet`].
pub fn fillet_setback(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    if let Some(made) = held_body(body, OpKind::Fillet, |k, h| k.fillet_setback(h, edges, radius, setbacks)) {
        return made;
    }
    match which(OpKind::Fillet) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Fillet.name(), || Solidcore.fillet_setback(body, edges, radius, setbacks)),
    }
}

/// [`chamfer`], and where a single concave chamfer runs off the flat face it rolls on, that face
/// carried on.
///
/// # Errors
/// As [`chamfer`].
pub fn chamfer_carrying_face(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    if let Some(made) = held_body(body, OpKind::Chamfer, |k, h| k.chamfer_carrying_face(h, edges, distance)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::chamfer_carrying_face(body, edges, distance)) {
        return made;
    }
    match which(OpKind::Chamfer) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Chamfer.name(), || Solidcore.chamfer_carrying_face(body, edges, distance)),
    }
}

/// [`chamfer_sides`], carrying a flat face on as [`chamfer_carrying_face`], its first face the
/// one `first` says.
///
/// # Errors
/// As [`chamfer`].
pub fn chamfer_sides_carrying_face(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, first: impl Into<FirstFace>) -> Result<Body> {
    let first = first.into();
    // Which surface a face was sewn from is in `body`'s history, which a held body need not have.
    if let Some(made) =
        held_body(
            body,
            OpKind::Chamfer,
            |k, h| if first.sewn_from.is_some() { None } else { k.chamfer_sides_carrying_face(h, edges, d1, side, first) },
        )
    {
        return made;
    }
    match which(OpKind::Chamfer) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Chamfer.name(), || Solidcore.chamfer_sides_carrying_face(body, edges, d1, side, first)),
    }
}

/// An equal chamfer of the edges nearest to the given points.
///
/// # Errors
/// The kernel's refusal (a distance too large, an edge it cannot cut).
pub fn chamfer(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    if let Some(made) = held_body(body, OpKind::Chamfer, |k, h| k.chamfer(h, edges, distance)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::chamfer(body, edges, distance)) {
        return made;
    }
    match which(OpKind::Chamfer) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Chamfer.name(), || Solidcore.chamfer(body, edges, distance)),
    }
}

/// A chamfer with different setbacks on the two faces of each edge: `d1` along the first face
/// (the one facing up most, the other with `flip`), the second side by distance or angle.
///
/// # Errors
/// As [`chamfer`].
pub fn chamfer_sides(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, flip: bool) -> Result<Body> {
    if let Some(made) = held_body(body, OpKind::Chamfer, |k, h| k.chamfer_sides(h, edges, d1, side, flip)) {
        return made;
    }
    match which(OpKind::Chamfer) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Chamfer.name(), || Solidcore.chamfer_sides(body, edges, d1, side, flip)),
    }
}

/// A thread's end chamfered ([`EndChamfer`]): the cut by its cone, the construction a chamfer of
/// a rim a modelled thread's groove crosses takes, so a thread's chamfered end and a chamfer of
/// its rim after it are one result.
///
/// The end is laid out from the thread itself, so what lies within its cone is the thread's own
/// and is not read for material the chamfer would run into.
///
/// # Errors
/// The kernel's refusal of numbers that make no section (a radius, distance or depth not positive
/// and finite, a centre or axis not finite, a section that reaches a shaft's axis), of a cut that
/// leaves none of the part, and the kernel's own errors from the revolve, the boolean and the
/// result's checks.
pub fn chamfer_end(body: &Body, end: &EndChamfer) -> Result<Body> {
    if let Some(made) = held_body(body, OpKind::Chamfer, |k, h| k.chamfer_end(h, end)) {
        return made;
    }
    match which(OpKind::Chamfer) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Chamfer.name(), || Solidcore.chamfer_end(body, end)),
    }
}

/// The body hollowed to `thickness`, open at the faces nearest `open`.
///
/// # Errors
/// The kernel's refusal (walls that cannot be offset that far).
pub fn shell(b: &Body, open: &[Vec3], thickness: f64) -> Result<Body> {
    shell_noted(b, open, thickness).map(|(made, _)| made)
}

/// [`shell`], with what it made otherwise than asked: walls thicker than that, inside corners left
/// sharp (solidcore's shell says so; another kernel's gives none).
///
/// # Errors
/// Those of [`shell`].
pub fn shell_noted(b: &Body, open: &[Vec3], thickness: f64) -> Result<(Body, ShellNotes)> {
    if let Some(made) = held_body_as(b, OpKind::Shell, |k, h| k.shell(h, open, thickness), |made| adopt::shell(b, open, thickness, made)) {
        return made.map(|made| (made, ShellNotes::default()));
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::shell(b, open, thickness)) {
        return made.map(|made| (made, ShellNotes::default()));
    }
    match which(OpKind::Shell) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Shell.name(), || Solidcore.shell_noted(b, open, thickness)),
    }
}

/// The body hollowed with walls of `thickness` grown out of its faces, open at the faces nearest
/// `open`. Its history is over the body twice: the walls' outside and what is left of the opened
/// faces come from the first, the walls' inside from the second. With each place where a feature of
/// a hollow it left solid leaves the wall thicker than asked. `None` from a kernel without such a shell.
///
/// # Errors
/// The kernel's refusal (walls that cannot be offset that far).
pub fn shell_outward(b: &Body, open: &[Vec3], thickness: f64) -> Result<Option<(Body, Vec<ThickWall>)>> {
    crate::held_kernel::only_solidcore(&[b], OpKind::Shell.name())?;
    match which(OpKind::Shell) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Shell.name(), || Solidcore.shell_outward(b, open, thickness)),
    }
}

/// A sheet thickened to `thickness`, to both sides when `symmetric`.
///
/// # Errors
/// The kernel's refusal (a sheet that cannot be offset that far).
pub fn thicken(body: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
    if let Some(made) = held_body(body, OpKind::Thicken, |k, h| k.thicken(h, thickness, symmetric)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::thicken(body, thickness, symmetric)) {
        return made;
    }
    match which(OpKind::Thicken) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Thicken.name(), || Solidcore.thicken(body, thickness, symmetric)),
    }
}

/// The faces `faces` (indices in the body's face order) deleted and the gap healed by extending
/// their neighbours: solidcore's adapter's Delete Face, which the router does not hold. A result
/// of the offset family, marked so here ([`crate::result_versions::mark_family`]): the adapter's
/// function runs no routed operation that would mark it, so a saved Delete Face carried no offset
/// number and an offset change never rebuilt it.
///
/// # Errors
/// The kernel's refusal (a gap the neighbours cannot close, a check of the heal that fails or
/// cannot run).
pub fn delete_faces(body: &Body, faces: &[usize]) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[body], OpKind::OffsetFaces.name())?;
    crate::result_versions::mark_family(crate::result_versions::Family::Offset);
    solidcraft_kernel_solidcore::delete_faces(body, faces)
}

/// [`delete_faces`], growing the pick where it refuses (solidcore's adapter's
/// `delete_faces_grown`): of the offset family too.
///
/// # Errors
/// The plain pick's refusal, where no grown pick heals either.
pub fn delete_faces_grown(body: &Body, faces: &[usize]) -> Result<solidcraft_kernel_solidcore::Grown> {
    crate::held_kernel::only_solidcore(&[body], OpKind::OffsetFaces.name())?;
    crate::result_versions::mark_family(crate::result_versions::Family::Offset);
    solidcraft_kernel_solidcore::delete_faces_grown(body, faces)
}

/// The solid that the faces `faces` of `body` (indices in its face order) stand for: what differs
/// between the body and the body with those faces deleted and healed ([`delete_faces_grown`]).
///
/// # Errors
/// A [`FaceSetRefusal`].
pub fn face_set_tool(body: &Body, faces: &[usize]) -> std::result::Result<FaceSetTool, FaceSetRefusal> {
    let healed = delete_faces_grown(body, faces).map_err(FaceSetRefusal::Open)?;
    // Smaller than this is the noise of measuring, not material.
    let least = crate::measure::measure_mass(body)?.volume.abs() * 1e-9;
    let difference = |a: &Body, b: &Body| -> Result<Option<Body>> {
        let Some(rest) = boolean(a, b, BoolOp::Cut)? else { return Ok(None) };
        let holds = rest.face_count() > 0 && crate::measure::measure_mass(&rest)?.volume.abs() > least;
        Ok(holds.then_some(rest))
    };
    let (space, material) = (difference(&healed.body, body)?, difference(body, &healed.body)?);
    let (tool, joins) = match (space, material) {
        (Some(space), None) => (space, false),
        (None, Some(material)) => (material, true),
        (None, None) => return Err(FaceSetRefusal::Empty),
        (Some(_), Some(_)) => return Err(FaceSetRefusal::Mixed),
    };
    Ok(FaceSetTool { tool, joins, added: healed.added })
}

/// The faces nearest `at` moved `distance` along their normals.
///
/// # Errors
/// The kernel's refusal (neighbours that cannot follow).
pub fn offset_faces(b: &Body, at: &[Vec3], distance: f64) -> Result<Body> {
    if let Some(made) = held_body(b, OpKind::OffsetFaces, |k, h| k.offset_faces(h, at, distance)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::offset_faces(b, at, distance)) {
        return made;
    }
    match which(OpKind::OffsetFaces) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::OffsetFaces.name(), || Solidcore.offset_faces(b, at, distance)),
    }
}

/// [`offset_faces`] of the faces given by their numbers in `b`'s face order, for a body of several
/// solids that touch (#41893): where two of its faces lie on each other, a point names either. As
/// with [`draft_faces`], a body another kernel holds is solidcore's here too. `None` where
/// solidcore's order of the body's faces is not known.
///
/// # Errors
/// A face number past the body's faces; the kernel's refusal (neighbours that cannot follow).
pub fn offset_faces_numbered(b: &Body, faces: &[usize], distance: f64) -> Result<Option<Body>> {
    crate::held_kernel::only_solidcore(&[b], OpKind::OffsetFaces.name())?;
    match which(OpKind::OffsetFaces) {
        Which::Solidcore => {
            crate::held_kernel::reran(OpKind::OffsetFaces.name(), || solidcraft_kernel_solidcore::offset_faces_numbered(b, faces, distance))
        }
    }
}

/// The faces of `b` that look like a round resting on a sharp edge and that a move of the faces at
/// `at` leaves behind (#42589); `motion` is [`transform_face`]'s translation, origin, axis and
/// angle, none for [`offset_faces`]. An arc somebody drew can look the same. A body another
/// kernel holds has none. With each the moved face that holds the edge, none where the wall the
/// round is tangent to moves: a round that a later cut ended at that face looks the same.
///
/// # Errors
/// A point on no face; the kernel's failure.
pub fn rounds_left_on_edges(b: &Body, at: &[Vec3], motion: Option<(Vec3, Vec3, Vec3, f64)>) -> Result<Vec<(usize, Option<usize>)>> {
    solidcraft_kernel_solidcore::rounds_left_on_edges(b, at, motion)
}

/// Rotate one face's support about `axis` through `origin` by `angle` radians, then translate
/// it. The neighbouring faces extend or trim to meet it.
///
/// # Errors
/// The kernel's refusal (neighbours that cannot follow).
pub fn transform_face(b: &Body, at: Vec3, translate: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Result<Body> {
    if let Some(made) = held_body(b, OpKind::TransformFace, |k, h| k.transform_face(h, at, translate, origin, axis, angle)) {
        return made;
    }
    match which(OpKind::TransformFace) {
        Which::Solidcore => {
            crate::held_kernel::reran(OpKind::TransformFace.name(), || Solidcore.transform_face(b, at, translate, origin, axis, angle))
        }
    }
}

/// Tilt the faces near `faces` by `angle` about their line on the neutral plane, so that they
/// lean in (positive angle) going along `pull`.
///
/// # Errors
/// The kernel's refusal (a face it cannot tilt).
pub fn draft(b: &Body, faces: &[Vec3], neutral: &Plane, pull: Vec3, angle: f64) -> Result<Body> {
    if let Some(made) = held_body(b, OpKind::Draft, |k, h| k.draft(h, faces, neutral, pull, angle)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::draft(b, faces, neutral, pull, angle)) {
        return made;
    }
    match which(OpKind::Draft) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Draft.name(), || Solidcore.draft(b, faces, neutral, pull, angle)),
    }
}

/// [`draft`] of the faces given by their numbers in `b`'s face order, as a feature that sorts
/// the faces itself has them (Parting Draft): solidcore hands them to SMLib by index, as
/// [`draft`] hands the faces it picks, so the faces drafted are exactly these. A body another
/// kernel holds is drafted by solidcore too: the route's other kernels take faces by point.
///
/// # Errors
/// A face number past the body's faces; the kernel's refusal (a face it cannot tilt).
pub fn draft_faces(b: &Body, faces: &[usize], neutral: &Plane, pull: Vec3, angle: f64) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[b], OpKind::Draft.name())?;
    match which(OpKind::Draft) {
        Which::Solidcore => {
            crate::held_kernel::reran(OpKind::Draft.name(), || solidcraft_kernel_solidcore::draft_faces(b, faces, neutral, pull, angle))
        }
    }
}

/// `op` on `body` made by the registered kernel the route asks first for it, when that kernel
/// holds the body, and adopted by `adopt` (`M`: what the kernel gives back). `None` when no kernel
/// is asked, it does not hold the body (counted), or it does not take the operation: solidcore
/// runs it then.
pub(crate) fn held_as<M, T>(
    body: &Body,
    op: OpKind,
    ask: impl FnOnce(&dyn HeldKernel, &dyn HeldBody) -> Option<std::result::Result<M, solidcraft_kernel_api::BackendError>>,
    adopt: impl FnOnce(M) -> Result<T>,
) -> Option<Result<T>> {
    crate::result_versions::mark(op);
    let held = match crate::held_kernel::holds(body, op.name())? {
        Ok(held) => held,
        Err(e) => return Some(Err(e)),
    };
    Some(crate::held_kernel::ask(op.name(), |k| ask(k, held.held()))?.and_then(adopt))
}

/// `sheet` as kernel `k` holds it for a split: its own body, or imported (solidcore's, or
/// another kernel's) as an operand is (`held_kernel::operand`); `None` when it imports nothing
/// or failed to (logged): the kernel is not asked then, and solidcore splits, counted.
pub(crate) fn held_sheet<'a>(sheet: &'a Body, k: &dyn HeldKernel) -> Option<crate::held_kernel::Operand<'a>> {
    crate::held_kernel::operand(sheet, k, OpKind::Split.name()).ok().flatten()
}

/// The bodies a split of `body` by `tool` reads: `body`, and a face tool's own.
fn with_tool<'a>(body: &'a Body, tool: &'a SplitTool) -> Vec<&'a Body> {
    match tool {
        SplitTool::Face { body: sheet, .. } => vec![body, sheet],
        _ => vec![body],
    }
}

/// The body of a face tool as kernel `k` holds it for a split ([`held_sheet`]); `None` for any
/// other tool, or a sheet it does not hold and does not import.
fn tool_sheet<'a>(tool: &'a SplitTool, k: &dyn HeldKernel) -> Option<crate::held_kernel::Operand<'a>> {
    match tool {
        SplitTool::Face { body, .. } => held_sheet(body, k),
        _ => None,
    }
}

/// `tool` as kernel `k` names it (`adopt::split_tool`), a face tool's body as `sheet`
/// ([`tool_sheet`]).
fn held_tool<'a>(
    tool: &'a SplitTool,
    sheet: Option<&'a crate::held_kernel::Operand<'_>>,
    k: &dyn HeldKernel,
) -> Option<solidcraft_kernel_api::HeldSplitTool<'a>> {
    adopt::split_tool(tool, sheet.map(crate::held_kernel::Operand::held), k.backend().0)
}

/// Split the given faces (indices in `body`'s face order) where the tool meets them, with the
/// body face each face of the result came from (in face order). The solid is unchanged; the
/// result's history is over `[body]`.
///
/// # Errors
/// The kernel's refusal (a listed face the tool misses, a tool that ends inside the faces).
pub fn split_faces_with_map(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>)> {
    crate::held_kernel::one_kernel(&with_tool(body, tool), OpKind::Split.name())?;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| {
        let sheet = tool_sheet(tool, k);
        k.split_faces(h, &adopt::face_ids(body, k.backend().0, faces)?, &held_tool(tool, sheet.as_ref(), k)?)
    };
    if let Some(made) = held_as(body, OpKind::Split, ask, |made| adopt::split_faces(made, body)) {
        return made;
    }
    match which(OpKind::Split) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Split.name(), || Solidcore.split_faces(body, faces, tool)),
    }
}

/// [`split_faces_with_map`], except that a listed face the tool misses is left whole and named
/// in the third value instead of refusing the split; a tool that misses them all is refused. A
/// body a held kernel keeps is split by that kernel the same way; a kernel that does not leave
/// missed faces whole splits every listed face or refuses.
///
/// # Errors
/// As [`split_faces_with_map`], or a tool that misses every face.
pub fn split_faces_where_crossed(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>, Vec<usize>)> {
    crate::held_kernel::one_kernel(&with_tool(body, tool), OpKind::Split.name())?;
    // The ids of `faces` are the asked kernel's, known once it is asked.
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| {
        let ids = adopt::face_ids(body, k.backend().0, faces)?;
        let sheet = tool_sheet(tool, k);
        let tool = held_tool(tool, sheet.as_ref(), k)?;
        let made = k.split_faces_where_crossed(h, &ids, &tool).or_else(|| k.split_faces(h, &ids, &tool).map(|r| r.map(|b| (b, Vec::new()))));
        made.map(|r| r.map(|(b, missed)| (b, (missed, ids))))
    };
    let adopt = |(made, (missed, ids)): (std::sync::Arc<dyn HeldBody>, (Vec<u64>, Vec<u64>))| {
        adopt::split_faces_where_crossed(made, &missed, body, faces, &ids)
    };
    if let Some(made) = held_as(body, OpKind::Split, ask, adopt) {
        return made;
    }
    match which(OpKind::Split) {
        Which::Solidcore => {
            crate::held_kernel::reran(OpKind::Split.name(), || solidcraft_kernel_solidcore::split_faces_where_crossed(body, faces, tool))
        }
    }
}

/// [`split_faces_with_map`] without the map.
///
/// # Errors
/// As [`split_faces_with_map`].
pub fn split_faces(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<Body> {
    split_faces_with_map(body, faces, tool).map(|(b, _)| b)
}

/// Split a body into the closed parts on either side of a tool, those on its back first; a body
/// the tool misses or only nicks comes back whole. Each part's history is over `[body]`.
///
/// # Errors
/// The kernel's refusal (a tool it cannot split by).
pub fn split_body(body: &Body, tool: &SplitTool) -> Result<Vec<Body>> {
    crate::held_kernel::one_kernel(&with_tool(body, tool), OpKind::Split.name())?;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| {
        let sheet = tool_sheet(tool, k);
        k.split_body(h, &held_tool(tool, sheet.as_ref(), k)?)
    };
    if let Some(made) = held_as(body, OpKind::Split, ask, |made| adopt::pieces(made, body)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::split_body(body, tool)) {
        return made;
    }
    match which(OpKind::Split) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Split.name(), || Solidcore.split_body(body, tool)),
    }
}

/// Split a body with faces of another body exactly as they are, never extended: `faces` (in
/// `sheet`'s face order) and `face` are the tool, `face` gives the sides. Refused unless they cut
/// it into closed solids.
///
/// # Errors
/// The kernel's refusal (faces that do not cut it into closed solids).
pub fn split_body_by_faces(body: &Body, sheet: &Body, face: usize, faces: &[usize]) -> Result<Vec<Body>> {
    crate::held_kernel::one_kernel(&[body, sheet], OpKind::Split.name())?;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| {
        let held = held_sheet(sheet, k)?;
        let ids = adopt::face_ids(sheet, k.backend().0, faces)?;
        k.split_body_by_faces(h, held.held(), adopt::face_ids(sheet, k.backend().0, &[face])?.first().copied()?, &ids)
    };
    if let Some(made) = held_as(body, OpKind::Split, ask, |made| adopt::pieces(made, body)) {
        return made;
    }
    match which(OpKind::Split) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Split.name(), || Solidcore.split_body_by_faces(body, sheet, face, faces)),
    }
}

/// Split a body with every face of the surface body `sheet` as it is, where that cuts it into
/// closed solids (`None` where it doesn't); `face` gives the sides.
///
/// # Errors
/// The kernel's refusal.
pub fn split_body_by_sheet_where_it_cuts(body: &Body, sheet: &Body, face: usize) -> Result<Option<Vec<Body>>> {
    crate::held_kernel::one_kernel(&[body, sheet], OpKind::Split.name())?;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| {
        let tool = held_sheet(sheet, k)?;
        k.split_body_by_sheet_where_it_cuts(h, tool.held(), adopt::face_ids(sheet, k.backend().0, &[face])?.first().copied()?)
    };
    let adopt = |made: Option<Vec<std::sync::Arc<dyn HeldBody>>>| made.map(|parts| adopt::pieces(parts, body)).transpose();
    if let Some(made) = held_as(body, OpKind::Split, ask, adopt) {
        return made;
    }
    match which(OpKind::Split) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Split.name(), || Solidcore.split_body_by_sheet_where_it_cuts(body, sheet, face)),
    }
}

/// A surface body trimmed by a tool, keeping what `keep` says. Each kept face is the face it is
/// a piece of (its history is over `[body]`).
///
/// # Errors
/// The kernel's refusal (a tool that misses the sheet).
pub fn trim_keep(body: &Body, tool: &SplitTool, keep: TrimKeep) -> Result<Body> {
    crate::held_kernel::one_kernel(&with_tool(body, tool), OpKind::Split.name())?;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| {
        let sheet = tool_sheet(tool, k);
        k.trim_keep(h, &held_tool(tool, sheet.as_ref(), k)?, keep)
    };
    if let Some(made) = held_as(body, OpKind::Split, ask, |made| adopt::made_from(made, body)) {
        return made;
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::trim_keep(body, tool, keep)) {
        return made;
    }
    match which(OpKind::Split) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Split.name(), || Solidcore.trim_keep(body, tool, keep)),
    }
}

/// Two surface bodies trimmed by each other, `a` keeping what `keep_a` says and `b` what `keep_b`
/// says, one that stops short of the other extended to meet it first when `extend` is set
/// (`solidcraft_kernel_solidcore::mutual_trim`). Routed here so that it is marked a split
/// ([`crate::result_versions`]): a saved result names the split family's number. The results'
/// histories are over `[a]` and `[b]`.
///
/// # Errors
/// The kernel's refusal (a solid, surfaces that don't meet, a point to keep on the cut).
pub fn mutual_trim(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep, extend: bool) -> Result<(Body, Body)> {
    mutual_trim_noted(a, b, keep_a, keep_b, extend, ShortSides::Every).map(|(ta, tb, _)| (ta, tb))
}

/// [`mutual_trim`] with a surface that stops short extended at `sides`, and what solidcore made of
/// its sides besides the one nearest the other
/// (`solidcraft_kernel_solidcore::mutual_trim_noted`): a side it left short the feature shows as
/// its warning.
///
/// # Errors
/// As [`mutual_trim`].
pub fn mutual_trim_noted(
    a: &Body,
    b: &Body,
    keep_a: TrimKeep,
    keep_b: TrimKeep,
    extend: bool,
    sides: ShortSides,
) -> Result<(Body, Body, Vec<FurtherSide>)> {
    if let Some(made) = held_mutual_trim(a, b, keep_a, keep_b, extend) {
        return made.map(|(ta, tb)| (ta, tb, Vec::new()));
    }
    match which(OpKind::Split) {
        Which::Solidcore => {
            crate::held_kernel::reran(OpKind::Split.name(), || solidcraft_kernel_solidcore::mutual_trim_noted(a, b, keep_a, keep_b, extend, sides))
        }
    }
}

/// `part`, what an earlier cut left of the surface `sheet` (or `sheet` itself), cut by `tool` as
/// [`mutual_trim_noted`] cuts it: one step of a trim of several surfaces
/// (`solidcraft_kernel_solidcore::mutual_trim_part`). A part the tool passes by stays as it is where
/// `sheet` reaches the tool; where it does not, the two are trimmed as two surfaces, and the
/// `bool` says so. Last, what solidcore made of the further sides of `part` (the first) and of `tool`,
/// extended at `sides`. The result's history is over `[part]`. A held kernel trims `part` and `tool`
/// as two surfaces.
///
/// # Errors
/// As [`mutual_trim`].
pub fn mutual_trim_part(
    part: &Body,
    sheet: &Body,
    tool: &Body,
    keep: TrimKeep,
    keep_tool: TrimKeep,
    extend: bool,
    sides: ShortSides,
) -> Result<(Body, bool, Vec<FurtherSide>)> {
    crate::held_kernel::one_kernel(&[part, sheet, tool], OpKind::Split.name())?;
    if let Some(made) = held_mutual_trim(part, tool, keep, keep_tool, extend) {
        return made.map(|(cut, _)| (cut, true, Vec::new()));
    }
    match which(OpKind::Split) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Split.name(), || {
            solidcraft_kernel_solidcore::mutual_trim_part(part, sheet, tool, keep, keep_tool, extend, sides)
        }),
    }
}

/// The surfaces `a` and `b`, the one that stops short of the other extended to meet it and neither
/// cut (`solidcraft_kernel_solidcore::extended_to_meet`): `None` for one that needs no extending, or
/// can't be extended. Last, what solidcore made of the further sides, extended at `sides`. The
/// histories are over `[a]` and `[b]`. Solidcore's also where another kernel is asked for splits, as
/// every trim that may extend a surface is.
///
/// # Errors
/// The kernel's, where it can't tell how the surfaces meet.
pub fn extended_to_meet(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep, sides: ShortSides) -> Result<([Option<Body>; 2], Vec<FurtherSide>)> {
    crate::held_kernel::only_solidcore(&[a, b], OpKind::Split.name())?;
    crate::result_versions::mark(OpKind::Split);
    match which(OpKind::Split) {
        Which::Solidcore => {
            crate::held_kernel::reran(OpKind::Split.name(), || solidcraft_kernel_solidcore::extended_to_meet(a, b, keep_a, keep_b, sides))
        }
    }
}

/// `sheet` (`drawn` before it was first extended) extended to `other` at each further end by which it
/// would come down on it, one at a time, for a sheet of several faces, which cuts only where it
/// reaches (`solidcraft_kernel_solidcore::further_ends`): one step of a trim of several surfaces.
/// Solidcore's always, as [`extended_to_meet`]'s.
///
/// # Errors
/// The kernel's, where it can't tell how the surfaces meet.
pub fn further_ends(sheet: &Body, drawn: &Body, other: &Body) -> Result<Vec<Body>> {
    crate::held_kernel::only_solidcore(&[sheet, drawn, other], OpKind::Split.name())?;
    crate::result_versions::mark(OpKind::Split);
    match which(OpKind::Split) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Split.name(), || solidcraft_kernel_solidcore::further_ends(sheet, drawn, other)),
    }
}

/// Two surfaces of a trim of several, each given as what the cuts kept of it, the surface that was
/// cut and the surface as drawn; each part extended at an end of its own by which it stops short of
/// the other (`solidcraft_kernel_solidcore::kept_ends_to_meet`): `None` for one that needs no
/// extending, or can't be extended, which is told with why. Where the `bool` is set, the surface as
/// drawn is extended there instead, for all the cuts to be made in it. The histories are over the
/// part, or the surface as drawn. Solidcore's always, as [`extended_to_meet`]'s.
///
/// # Errors
/// The kernel's, where it can't tell how the surfaces meet.
pub fn kept_ends_to_meet(a: [&Body; 3], b: [&Body; 3]) -> Result<([Option<(Body, bool)>; 2], Vec<FurtherSide>)> {
    crate::held_kernel::only_solidcore(&[a, b].concat(), OpKind::Split.name())?;
    crate::result_versions::mark(OpKind::Split);
    match which(OpKind::Split) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Split.name(), || solidcraft_kernel_solidcore::kept_ends_to_meet(a, b)),
    }
}

/// [`mutual_trim`] made by the kernel the route asks for splits, when it holds both surfaces or
/// imports the other, each result adopted over its own surface; `None` when no kernel is asked,
/// or it does not take it (solidcore trims them then). One that may extend a surface is solidcore's,
/// counted as one the kernel does not take: the interface has no way to say which sides to extend it
/// at, nor what came of them ([`mutual_trim_noted`]).
fn held_mutual_trim(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep, extend: bool) -> Option<Result<(Body, Body)>> {
    // Marked whoever makes it: a held kernel's trim is of the family too.
    crate::result_versions::mark(OpKind::Split);
    let what = OpKind::Split.name();
    let operands = match crate::held_kernel::holds_all(&[a, b], what)? {
        Ok(operands) => operands,
        Err(e) => return Some(Err(e)),
    };
    let [oa, ob] = &operands[..] else { return None };
    let made = crate::held_kernel::ask(what, |k| if extend { None } else { k.mutual_trim(oa.held(), ob.held(), keep_a, keep_b, false) })?;
    Some(made.and_then(|(ta, tb)| Ok((adopt::made_from(ta, a)?, adopt::made_from(tb, b)?))))
}

/// As [`mutual_trim_noted`], except `b` is extended only when its gap all along its nearest boundary
/// edge(s) is at most `max_second_gap` mm (`0.0` never extends `b`). Returns
/// [`crate::SecondTrim::Short`] with the measured gap when `b` stops short past `max_second_gap`.
/// Routed here so that it is marked a split ([`crate::result_versions`]).
///
/// # Errors
/// The kernel's refusal (a solid, surfaces that don't meet, a point to keep on the cut).
pub fn mutual_trim_extending_first(
    a: &Body,
    b: &Body,
    keep_a: TrimKeep,
    keep_b: TrimKeep,
    extend_a: bool,
    max_second_gap: f64,
    sides: ShortSides,
) -> Result<crate::SecondTrim> {
    if let Some(made) = held_mutual_trim_extending_first(a, b, keep_a, keep_b, extend_a, max_second_gap) {
        return made;
    }
    match which(OpKind::Split) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Split.name(), || {
            solidcraft_kernel_solidcore::mutual_trim_extending_first(a, b, keep_a, keep_b, extend_a, max_second_gap, sides)
        }),
    }
}

/// [`mutual_trim_extending_first`] made by the kernel the route asks for splits, when it holds
/// both surfaces or imports the other; `None` when no kernel is asked or it does not take it. One
/// that may extend a surface is solidcore's, as in [`held_mutual_trim`].
fn held_mutual_trim_extending_first(
    a: &Body,
    b: &Body,
    keep_a: TrimKeep,
    keep_b: TrimKeep,
    extend_a: bool,
    max_second_gap: f64,
) -> Option<Result<crate::SecondTrim>> {
    crate::result_versions::mark(OpKind::Split);
    let what = OpKind::Split.name();
    let operands = match crate::held_kernel::holds_all(&[a, b], what)? {
        Ok(operands) => operands,
        Err(e) => return Some(Err(e)),
    };
    let [oa, ob] = &operands[..] else { return None };
    let made = crate::held_kernel::ask(what, |k| {
        if extend_a || max_second_gap > 0.0 {
            None
        } else {
            k.mutual_trim_extending_first(oa.held(), ob.held(), keep_a, keep_b, extend_a, max_second_gap)
        }
    })?;
    Some(made.and_then(|trim| match trim {
        solidcraft_kernel_api::op_values::SecondTrim::Trimmed { a: ta, b: tb, further, extended_second } => {
            Ok(crate::SecondTrim::Trimmed { a: adopt::made_from(ta, a)?, b: adopt::made_from(tb, b)?, further, extended_second })
        }
        solidcraft_kernel_api::op_values::SecondTrim::Short { gap } => Ok(crate::SecondTrim::Short { gap }),
    }))
}

/// Sweep a planar region along a chain of path segments, keeping the profile perpendicular to
/// the path; at sharp corners the walls meet in mitres.
///
/// # Errors
/// The kernel's refusal (a path it cannot sweep along, a profile that meets itself).
pub fn sweep(plane: &Plane, region: &Region2, path: &[PathSeg]) -> Result<Body> {
    sweep_with(plane, region, path, &SweepOptions::default())
}

/// [`sweep`] with sweep options. The default options are exactly [`sweep`]; a twist, an end
/// scale, guide rails or an orientation direction place the profile at stations along the path.
///
/// # Errors
/// As [`sweep`].
pub fn sweep_with(plane: &Plane, region: &Region2, path: &[PathSeg], ctl: &SweepOptions) -> Result<Body> {
    swept(plane, region, path, ctl, ExtrudeSides::AsDrawn)
}

/// [`sweep_with`] with each run of lines that carry on one another in a straight line one wall,
/// and each run of free-form segments that `one_curve` says are pieces of one curve (the spans of
/// one spline or ellipse) swept as that curve into one wall, as [`extrude_whole_sides`] makes an
/// extrusion's sides. A profile placed at stations (a twist, an end scale, rails, a direction) is
/// swept as [`sweep_with`] sweeps it.
///
/// # Errors
/// As [`sweep`].
pub fn sweep_whole_sides(
    plane: &Plane,
    region: &Region2,
    path: &[PathSeg],
    ctl: &SweepOptions,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    swept(plane, region, path, ctl, ExtrudeSides::Whole(one_curve))
}

/// A sweep made by the registered kernel the route asks first for it and adopted with the
/// history solidcore gives its own, else by the kernel [`which`] names.
fn swept(plane: &Plane, region: &Region2, path: &[PathSeg], ctl: &SweepOptions, sides: ExtrudeSides<'_>) -> Result<Body> {
    let op = OpKind::Sweep;
    // Marked whoever makes it: a held kernel's sweep is of the family too.
    crate::result_versions::mark(op);
    let path = adopt::sweep_path(path);
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.sweep(plane, region, &path, ctl)) {
        return made.and_then(adopt::made_from_nothing);
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.sweep(plane, region, &path, ctl, sides)),
    }
}

/// Sweep a planar region along a path through 3D sketch curves: its splines exactly, its
/// polylines as lines. Made by the registered kernel the route asks first for sweeps and adopted
/// as [`sweep`]'s are, else by the kernel [`which`] names.
///
/// # Errors
/// As [`sweep`].
pub fn sweep_point_path_with(plane: &Plane, region: &Region2, path: &PointPath, ctl: &SweepOptions) -> Result<Body> {
    let op = OpKind::Sweep;
    // Marked whoever makes it: a held kernel's sweep is of the family too.
    crate::result_versions::mark(op);
    let path = adopt::point_path(path);
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.sweep_points(plane, region, &path, ctl)) {
        return made.and_then(adopt::made_from_nothing);
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.sweep_points(plane, region, &path, ctl)),
    }
}

/// Sweep a planar region's outer loop along a helix about `axis` through `axis_origin`: `turns`
/// revolutions (right-handed about `axis`), rising `pitch` per turn, the profile keeping its
/// attitude to the axis as a screw motion does.
///
/// # Errors
/// The kernel's refusal (a zero pitch or axis, too many turns, a profile crossing the axis).
pub fn sweep_helix(plane: &Plane, region: &Region2, axis_origin: Vec3, axis: Vec3, pitch: f64, turns: f64) -> Result<Body> {
    helical(plane, region, &Helix { origin: axis_origin, axis, pitch, turns, law: None, continuous_flanks: false })
}

/// [`sweep_helix`] with the profile moved off the axis as it turns, `offset` piecewise linear
/// through `law`'s (turn, offset) pairs; `continuous_flanks` joins the spline walls across
/// cylinder seams.
///
/// # Errors
/// As [`sweep_helix`].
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

/// A helical sweep made by the registered kernel the route asks first for it, else by the
/// kernel [`which`] names.
fn helical(plane: &Plane, region: &Region2, helix: &Helix<'_>) -> Result<Body> {
    let op = OpKind::Sweep;
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.sweep_helix(plane, region, helix)) {
        return made.and_then(adopt::made_from_nothing);
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.sweep_helix(plane, region, helix)),
    }
}

/// Everything `b` passes through as `motion` carries it (its swept volume).
///
/// # Errors
/// The kernel's refusal (a motion it cannot follow).
pub fn swept_volume(b: &Body, motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[b], OpKind::Sweep.name())?;
    match which(OpKind::Sweep) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Sweep.name(), || Solidcore.swept_volume(b, motion)),
    }
}

/// [`swept_volume`] where the kernel joins it directly, refused where only a slower way round
/// would: for asking what the motion meets, with [`swept_parts`] where it is refused.
///
/// # Errors
/// The kernel's refusal (a motion it cannot follow, parts that do not join directly).
pub fn swept_volume_direct(b: &Body, motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[b], OpKind::Sweep.name())?;
    match which(OpKind::Sweep) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Sweep.name(), || Solidcore.swept_volume_direct(b, motion)),
    }
}

/// Bodies that together are [`swept_volume`], not joined: for asking what the motion meets where
/// they do not join into one solid.
///
/// # Errors
/// The kernel's refusal (a motion it cannot follow).
pub fn swept_parts(b: &Body, motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Vec<Body>> {
    crate::held_kernel::only_solidcore(&[b], OpKind::Sweep.name())?;
    match which(OpKind::Sweep) {
        Which::Solidcore => Solidcore.swept_parts(b, motion),
    }
}

/// Everything `b` passes through as it is carried along `path` without turning (its swept
/// volume): a ball's canal, a solid of revolution upright along a planar path.
///
/// # Errors
/// The kernel's refusal (a body or a path it cannot sweep, a path that comes back on itself).
pub fn swept_volume_along(b: &Body, path: &[PathSeg]) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[b], OpKind::Sweep.name())?;
    match which(OpKind::Sweep) {
        Which::Solidcore => crate::held_kernel::reran(OpKind::Sweep.name(), || Solidcore.swept_volume_along(b, path)),
    }
}

/// A solid through closed planar sections in order.
///
/// # Errors
/// The kernel's refusal (sections it cannot pair, fewer than two).
pub fn loft(sections: &[(Plane, Loop2)]) -> Result<Body> {
    loft_with_rails(sections, &[], RailFit::Scale)
}

/// [`loft`] following 1…16 guide rails (polylines from the first section to the last, through
/// every section's curve), `fit` saying how they reshape the sections between. Without rails,
/// the plain loft.
///
/// # Errors
/// As [`loft`], and rails that miss a section.
pub fn loft_with_rails(sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    let op = OpKind::Loft;
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.loft(sections, rails, fit)) {
        return made.and_then(adopt::made_from_nothing);
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::loft_with_rails(sections, rails, fit)) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.loft(sections, rails, fit)),
    }
}

/// A loft through regions with matching hole counts: hole walls are built alongside the outline
/// and share the end caps.
///
/// # Errors
/// As [`loft`], and sections whose hole counts differ.
pub fn loft_regions(sections: &[(Plane, Region2)]) -> Result<Body> {
    let op = OpKind::Loft;
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.loft_regions(sections)) {
        return made.and_then(adopt::made_from_nothing);
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.loft_regions(sections)),
    }
}

/// A solid from a planar loop of straight segments to an apex point off its plane (a pyramid).
///
/// # Errors
/// The kernel's refusal (an apex on the loop's plane).
pub fn loft_to_point(plane: &Plane, lp: &Loop2, apex: Vec3) -> Result<Body> {
    loft_to_point_with_rails(plane, lp, apex, &[], RailFit::Scale)
}

/// A loft through two or more closed planar `sections`, in order, closing at `apex` past the
/// last (#15860): the sections matched as [`loft`] matches them, each wall through its piece of
/// every section on to the apex; `joins` (empty for none) say which segments go on with the drawn
/// curve of the one before, as a joined loft's, so each drawn curve is one wall. With guide
/// `rails` (polylines through every section on to the apex) the walls follow them, `fit` as
/// [`loft_to_point_with_rails`] takes it. `point_first`: the point was picked first and the
/// sections run last picked first, so that a rail that misses a section names it by its number as
/// picked (#36713).
///
/// # Errors
/// As [`loft`] and [`loft_to_point`]: sections it cannot pair, an apex on the first section's
/// plane, sections and the apex not apart from one another, and rails that miss a section.
pub fn loft_sections_to_point(
    sections: &[(Plane, Loop2)],
    joins: &[bool],
    apex: Vec3,
    rails: &[Vec<Vec3>],
    fit: RailFit,
    point_first: bool,
) -> Result<Body> {
    let op = OpKind::Loft;
    // Marked whoever makes it: a held kernel's loft is of the family too, so a saved design
    // records it and a later change of the family's results reaches it (#34991 review).
    crate::result_versions::mark(op);
    // the route's kernel is asked first, as for every loft, so a strict route refuses solidcore's
    // answer and a fallback is counted (#34991 review)
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.loft_sections_to_point(sections, joins, apex, rails, fit)) {
        return made.and_then(adopt::made_from_nothing);
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || {
            solidcraft_kernel_solidcore::loft_sections_to_point(sections, joins, apex, rails, fit, point_first)
        }),
    }
}

/// [`loft_to_point`] with a tangent tip: the solid closes in a dome instead of a point, its walls
/// reaching the apex tangent to the plane through it parallel to `plane`.
///
/// # Errors
/// As [`loft_to_point`].
pub fn loft_to_point_tangent(plane: &Plane, lp: &Loop2, apex: Vec3) -> Result<Body> {
    let op = OpKind::Loft;
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.loft_to_point_tangent(plane, lp, apex)) {
        return made.and_then(adopt::made_from_nothing);
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.loft_to_point_tangent(plane, lp, apex)),
    }
}

/// [`loft_to_point`] following 1…`MAX_LOFT_RAILS` guide `rails` (polylines from the loop
/// to the apex), `fit` saying how one or two reshape the section on the way. Without rails, the
/// plain loft to a point.
///
/// # Errors
/// As [`loft_to_point`], and rails that miss the loop or the apex.
pub fn loft_to_point_with_rails(plane: &Plane, lp: &Loop2, apex: Vec3, rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    let op = OpKind::Loft;
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.loft_to_point(plane, lp, apex, rails, fit)) {
        return made.and_then(adopt::made_from_nothing);
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = crate::foreign::asked(|| solidcraft_kernel_solidcore::occt_exchange::loft_to_point_with_rails(plane, lp, apex, rails, fit)) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || Solidcore.loft_to_point(plane, lp, apex, rails, fit)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pocket's faces stand for the space it takes (800), a boss's for its material (500).
    #[test]
    fn a_face_sets_tool_is_the_pocket_or_boss_its_faces_close_in() {
        let v = Vec3::new;
        let plate = box_solid(v(0.0, 0.0, 0.0), v(120.0, 120.0, 10.0)).unwrap();
        let cases = [
            (box_solid(v(30.0, 30.0, 6.0), v(50.0, 40.0, 10.0)).unwrap(), BoolOp::Cut, false, 800.0),
            (box_solid(v(30.0, 30.0, 10.0), v(40.0, 40.0, 15.0)).unwrap(), BoolOp::Union, true, 500.0),
        ];
        for (other, op, joins, volume) in cases {
            let body = boolean(&plate, &other, op).unwrap().unwrap();
            // The faces that lie on none of the plate's own planes: their centres tell.
            let inner = |face: &usize| {
                let (_, c) = body.face_centroid(*face).unwrap().unwrap();
                let side = [c.x, c.y].iter().any(|v| v.abs() < 1e-6 || (v - 120.0).abs() < 1e-6);
                !side && c.z.abs() > 1e-6 && (c.z - 10.0).abs() > 1e-6
            };
            let faces: Vec<usize> = (0..body.face_count()).filter(inner).collect();
            assert_eq!(faces.len(), 5);
            let set = face_set_tool(&body, &faces).unwrap();
            assert_eq!(set.joins, joins);
            assert!(set.added.is_empty(), "{:?}", set.added);
            let measured = crate::measure::measure_mass(&set.tool).unwrap().volume;
            assert!((measured - volume).abs() < 1e-6, "{measured} != {volume}");
        }
    }

    /// With no kernel registered, every routed primitive is solidcore's own.
    #[test]
    fn routed_primitives_are_solidcores() {
        let o = Vec3::new(1.0, 2.0, 3.0);
        let records = |b: Result<Body>| b.map(|b| b.record().clone());
        let same = |p: Primitive, routed: Result<Body>| assert_eq!(records(routed), records(Solidcore.primitive(&p)), "{p:?}");
        same(Primitive::Box { a: o, b: Vec3::new(4.0, 6.0, 8.0) }, box_solid(o, Vec3::new(4.0, 6.0, 8.0)));
        same(
            Primitive::Cylinder { base: o, axis: Vec3::new(0.0, 0.0, 1.0), radius: 2.0, height: 5.0 },
            cylinder(o, Vec3::new(0.0, 0.0, 1.0), 2.0, 5.0),
        );
        same(Primitive::Sphere { center: o, radius: 2.5 }, sphere(o, 2.5));
        same(Primitive::Torus { center: o, major: 5.0, minor: 1.0 }, torus(o, 5.0, 1.0));
        let (size, tx, tz) = (Vec3::new(4.0, 3.0, 2.0), [1.0, 3.0], [0.0, 2.0]);
        same(Primitive::Wedge { corner: o, size, top_x: tx, top_z: tz }, wedge(o, size, tx, tz));
        // a refusal is solidcore's, word for word
        same(Primitive::Sphere { center: o, radius: -1.0 }, sphere(o, -1.0));
    }

    /// A kernel the composition root hands the router makes the primitives it takes, adopted with
    /// the construction sources solidcore's own box gives; one it does not take is solidcore's,
    /// counted, or refused in a run that takes no fallback. Outside its scope the router is
    /// solidcore alone again.
    #[test]
    fn a_registered_kernel_makes_the_primitives_it_takes() {
        use solidcraft_kernel_api::asked::{Fallback, with_fallback};
        use solidcraft_kernel_probe::{NAME, ProbeKernel};
        let probe = || std::sync::Arc::new(ProbeKernel);
        let held_by_probe = |b: &Body| b.held_body().is_some_and(|h| h.backend().0 == NAME);
        let (o, far) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0));
        let (boxed, ball) = crate::held_kernel::with(probe(), || (box_solid(o, far).unwrap(), sphere(o, 4.0).unwrap()));
        assert!(held_by_probe(&boxed), "the probe kernel holds the box");
        let want = Solidcore.primitive(&Primitive::Box { a: o, b: far }).unwrap();
        let (got, want) = (boxed.face_sources().unwrap(), want.face_sources().unwrap());
        assert_eq!(got.len(), 6);
        assert!(got.iter().all(|s| s.is_some() && want.contains(s)), "{got:?}");
        assert!(!held_by_probe(&ball), "a sphere is solidcore's");
        let fallbacks = crate::held_kernel::fallbacks();
        assert!(fallbacks.iter().any(|(what, n)| what.contains("sphere: probe does not take it") && *n > 0), "{fallbacks:?}");
        let refused = with_fallback(Fallback::Refuse, || crate::held_kernel::with(probe(), || sphere(o, 4.0)));
        assert_eq!(refused.unwrap_err(), crate::KernelError::Refused { op: "sphere".into(), kernel: NAME.into(), why: "does not take it".into() });
        assert!(!held_by_probe(&box_solid(o, Vec3::new(1.0, 1.0, 1.0)).unwrap()));
    }

    /// Two pieces of work side by side, each on its own kernel, on their own threads and on the
    /// worker threads they start: every box is held by the kernel of its work.
    /// What the probe does not take is refused in its work and never solidcore's.
    #[test]
    fn two_pieces_of_work_run_side_by_side_each_on_its_own_kernel() {
        use crate::held_kernel::WorkKernel;
        use solidcraft_kernel_probe::{NAME, ProbeKernel};
        let o = Vec3::new(0.0, 0.0, 0.0);
        let sizes: Vec<f64> = (1..=24).map(f64::from).collect();
        let boxes = || -> Vec<Body> {
            let one = |s: &f64| {
                std::thread::sleep(std::time::Duration::from_millis(1));
                box_solid(o, Vec3::new(*s, 2.0, 3.0)).unwrap()
            };
            let mut made = vec![one(&1.0)];
            made.extend(crate::map_on_threads(&sizes, 4, one).into_iter().map(Option::unwrap));
            made
        };
        let holders = |made: &[Body]| made.iter().map(|b| b.held_body().map(|h| h.backend().0)).collect::<Vec<_>>();
        std::thread::scope(|threads| {
            threads.spawn(|| {
                WorkKernel::only(std::sync::Arc::new(ProbeKernel)).run(|| {
                    assert_eq!(holders(&boxes()), vec![Some(NAME); 25]);
                    let refused = crate::map_on_threads(&[4.0], 1, |r| sphere(o, *r).unwrap_err());
                    let want = crate::KernelError::Refused { op: "sphere".into(), kernel: NAME.into(), why: "does not take it".into() };
                    assert_eq!(refused, [Some(want)]);
                });
            });
            threads.spawn(|| {
                WorkKernel::solidcore().run(|| {
                    assert_eq!(holders(&boxes()), vec![None; 25]);
                    assert!(sphere(o, 4.0).is_ok(), "solidcore makes its own sphere");
                });
            });
        });
        assert!(box_solid(o, Vec3::new(1.0, 1.0, 1.0)).unwrap().held_body().is_none(), "outside both, the program's kernel");
    }

    /// In work on one kernel, bodies of two kernels never meet in an operation: a boolean, a join
    /// of many and a split by the other's face are refused, whichever kernel the work is on, and
    /// the refusal names whose the body is.
    #[test]
    fn work_on_one_kernel_refuses_bodies_of_two() {
        use crate::held_kernel::WorkKernel;
        use solidcraft_kernel_probe::{NAME, ProbeKernel};
        let v = Vec3::new;
        let probe = WorkKernel::only(std::sync::Arc::new(ProbeKernel));
        let boxed = probe.run(|| box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0)).unwrap());
        let ball = sphere(v(0.0, 0.0, 0.0), 4.0).unwrap();
        let sides = [(&probe, NAME, "solidcore's"), (&WorkKernel::solidcore(), "solidcore", "probe's")];
        for (work, on, whose) in sides {
            let tool = SplitTool::Face { body: if on == NAME { &ball } else { &boxed }, face: 0 };
            let own = if on == NAME { &boxed } else { &ball };
            let refused = work.run(|| {
                [
                    boolean(&boxed, &ball, BoolOp::Union).unwrap_err(),
                    boolean(&ball, &boxed, BoolOp::Cut).unwrap_err(),
                    union_all(&[&boxed, &boxed, &ball]).unwrap_err(),
                    split_body(own, &tool).unwrap_err(),
                    crate::boundary_join(&boxed, &ball).unwrap_err(),
                ]
            });
            for e in refused {
                assert!(matches!(&e, crate::KernelError::Refused { kernel, why, .. } if kernel == on && why.contains(whose)), "{on}: {e:?}");
            }
        }
    }

    /// In work on another kernel, a body solidcore holds stays with solidcore, also where no
    /// kernel is asked for the operation: its rounded edge takes `(1 - pi/4) r^2` along 10 of a
    /// block of 6000. What no kernel is asked for is refused where it would make a body from
    /// nothing, or from a body of the work's kernel.
    #[test]
    fn a_body_stays_with_the_kernel_that_holds_it() {
        use crate::held_kernel::WorkKernel;
        use solidcraft_kernel_probe::{NAME, ProbeKernel};
        let v = Vec3::new;
        let probe = WorkKernel::only(std::sync::Arc::new(ProbeKernel));
        let block = box_solid(v(0.0, 0.0, 0.0), v(10.0, 20.0, 30.0)).unwrap();
        let tetra = || {
            let corners = [v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)];
            crate::mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]])
        };
        let does_not_take = |e: crate::KernelError| {
            assert!(matches!(&e, crate::KernelError::Refused { kernel, why, .. } if kernel == NAME && why == "does not take it"), "{e:?}");
        };
        probe.run(|| {
            let round = fillet(&block, &[v(5.0, 0.0, 0.0)], 2.0).unwrap();
            assert!(round.held_body().is_none(), "solidcore's body, solidcore's round");
            let want = 6000.0 - 10.0 * 4.0 * (1.0 - std::f64::consts::FRAC_PI_4);
            let volume = crate::measure::measure_mass(&round).unwrap().volume;
            assert!((volume - want).abs() < 1e-6, "{volume} != {want}");
            assert_eq!(crate::offset_surface(&block, &[0], 1.0, 0.01).unwrap().face_count(), 1);
            assert!(tetra().unwrap().is_mesh(), "triangles are no kernel's");
            does_not_take(crate::tspline::sheet(&crate::tspline::flat_cage([10.0; 2], [2; 2], 3).unwrap(), false).unwrap_err());
            let boxed = box_solid(v(0.0, 0.0, 0.0), v(10.0, 20.0, 30.0)).unwrap();
            does_not_take(crate::offset_surface(&boxed, &[0], 1.0, 0.01).unwrap_err());
            does_not_take(fillet(&boxed, &[v(5.0, 0.0, 0.0)], 2.0).unwrap_err());
        });
    }

    /// Bodies an operation finds inside its arguments, and bodies cut at a plane, are held to the
    /// rule too: solidcore's are taken in the probe's work, the probe's are refused in
    /// solidcore's. A mirrored body does not change hands without a word.
    #[test]
    fn bodies_inside_the_arguments_are_held_to_the_rule_too() {
        use crate::held_kernel::WorkKernel;
        use crate::{BoundaryCurve, ClosedLoftSection};
        use solidcraft_kernel_api::op_values::CurveSource;
        use solidcraft_kernel_probe::ProbeKernel;
        let v = Vec3::new;
        let probe = WorkKernel::only(std::sync::Arc::new(ProbeKernel));
        let make = || box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0)).unwrap();
        let (own, probes) = (make(), probe.run(make));
        let refused = |e: &crate::KernelError| matches!(e, crate::KernelError::Refused { .. });
        let side = |body, y: f64| BoundaryCurve {
            label: String::new(),
            source: CurveSource::Edges { body, at: vec![v(5.0, y, 10.0)] },
            continuity: solidcraft_kernel_api::Continuity::G0,
            strength: 1.0,
        };
        let surface = |body| crate::boundary_surface(&[side(body, 0.0), side(body, 10.0)], &[]);
        // Its two edges each in the mirror plane they lie in themselves (#40202).
        let mirrored = |body, y: f64| {
            let edge = side(body, y);
            let plane = Plane { origin: v(0.0, y, 0.0), x: v(1.0, 0.0, 0.0), y: v(0.0, 0.0, 1.0) };
            BoundaryCurve { source: CurveSource::Mirrored { curve: Box::new(edge.source), plane: Some(plane) }, ..edge }
        };
        let square = |body| crate::boundary_surface(&[mirrored(body, 0.0), mirrored(body, 10.0)], &[]);
        let edge = [v(5.0, 0.0, 10.0)];
        let loft =
            |body| crate::closed_loft(&[ClosedLoftSection::Edges { body, edges: &edge }], [solidcraft_kernel_api::Continuity::G0; 2], [1.0; 2], 8);
        let middle = Plane { origin: v(0.0, 0.0, 5.0), ..Plane::XY };
        let mirror = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        probe.run(|| {
            assert!((crate::measure::measure_mass(&surface(&own).unwrap()).unwrap().area - 100.0).abs() < 1e-6);
            assert!((crate::measure::measure_mass(&square(&own).unwrap()).unwrap().area - 100.0).abs() < 1e-6);
            assert!(!loft(&own).is_err_and(|e| refused(&e)), "solidcore says itself what it thinks of one section");
            assert!(refused(&surface(&probes).unwrap_err()) && refused(&loft(&probes).unwrap_err()));
            assert!(refused(&square(&probes).unwrap_err()), "a mirrored edge's body is held to it too");
            assert!(refused(&crate::transform_matrix(&probes, mirror).unwrap_err()));
            // Why a cut failed: solidcore is asked about its own body only.
            assert_eq!(crate::touch_on_plane(&own, &middle).unwrap(), None);
            assert!(refused(&crate::touch_on_plane(&probes, &middle).unwrap_err()));
            assert_eq!(crate::split_body_not_continued(&probes, &probes, 0).unwrap(), None);
            let rim = crate::OffsetFrom::Edge(v(5.0, 0.0, 10.0));
            assert!(refused(&crate::offset_on_face(&probes, 0, rim, 1.0, v(5.0, 5.0, 5.0), 1e-3).unwrap_err()));
            let rim = crate::OffsetFrom::Edge(v(5.0, 0.0, 10.0));
            assert!(refused(&crate::offset_on_face_to(&probes, 0, rim, 1.0, v(5.0, 5.0, 5.0), 1e-3, false).unwrap_err()));
        });
        WorkKernel::solidcore().run(|| {
            assert!(refused(&surface(&probes).unwrap_err()) && refused(&loft(&probes).unwrap_err()));
            assert!(refused(&square(&probes).unwrap_err()), "a mirrored edge's body is held to it too");
            assert!(refused(&crate::half_space_part(&probes, &middle, true).unwrap_err()));
            assert!(refused(&delete_faces(&probes, &[0]).unwrap_err()));
        });
    }

    /// The makers that were called past the router are held to the rule as well: in the probe's work
    /// they refuse its own cube, or make nothing from nothing, and take solidcore's cube. A
    /// rectangle 1 by 2 turned about its side is a cylinder of 2 pi in solidcore's work; in the
    /// probe's the probe is asked, which cannot revolve, so there is none.
    #[test]
    fn makers_once_called_past_the_router_are_held_to_the_rule_too() {
        use crate::bead::{self, BeadFace, End, OutsideCorners};
        use crate::held_kernel::WorkKernel;
        use solidcraft_kernel_probe::{NAME, ProbeKernel};
        let v = Vec3::new;
        let probe = WorkKernel::only(std::sync::Arc::new(ProbeKernel));
        let make = || box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0)).unwrap();
        let (own, probes) = (make(), probe.run(make));
        let refused = |e: &crate::KernelError| matches!(e, crate::KernelError::Refused { kernel, .. } if kernel == NAME);
        let ends = [End::default(); 2];
        let corner = OutsideCorners::default();
        let weld = |b: &Body| bead::weld(b, &[], BeadFace::Arc(0.0), &[], &[], ends, &corner).map(drop);
        let among = |b: &Body| bead::weld_among(&[b], &[], BeadFace::Arc(0.0), &[], ends, &[], &[], &corner).map(drop);
        let shelled = |b: &Body| shell_outward(b, &[v(5.0, 5.0, 10.0)], 1.0).map(drop);
        let parts = |b: &Body| crate::rounded_parts(b, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)).map(drop);
        let seams = |b: &Body| crate::seam_ends_set_apart(b).map(drop);
        let largest = |b: &Body| crate::chamfer_max_why(b, &[v(5.0, 0.0, 10.0)], 20.0, None).map(drop);
        let largest_round = |b: &Body| crate::fillet_max_why(b, &[v(5.0, 0.0, 10.0)], 20.0, FilletTurn::Auto, None).map(drop);
        let largest_sides =
            |b: &Body| crate::chamfer_sides_max_why(b, &[v(5.0, 0.0, 10.0)], 20.0, crate::ChamferSide::Distance(20.0), true).map(drop);
        let rod = || crate::revolve_about_axis(Vec3::ZERO, v(0.0, 0.0, 1.0), &[[0.0, 0.0], [1.0, 0.0], [1.0, 2.0], [0.0, 2.0]]);
        let reduced = |b: &Body| crate::fillet_max_each_removing(b, &[v(5.0, 0.0, 10.0)], 20.0, FilletTurn::Auto, None).map(drop);
        let makers: [(&str, &dyn Fn(&Body) -> Result<()>); 9] = [
            ("fillet_max_each_removing", &reduced),
            ("weld", &weld),
            ("weld_among", &among),
            ("shell_outward", &shelled),
            ("rounded_parts", &parts),
            ("seam_ends_set_apart", &seams),
            ("chamfer_max_why", &largest),
            ("fillet_max_why", &largest_round),
            ("chamfer_sides_max_why", &largest_sides),
        ];
        probe.run(|| {
            for (name, maker) in makers {
                assert!(refused(&maker(&probes).unwrap_err()), "{name} takes the probe's cube");
                assert!(!maker(&own).is_err_and(|e| refused(&e)), "{name}: solidcore says itself what it thinks of its cube");
            }
            assert!(refused(&crate::sew(&[]).unwrap_err()));
            assert!(refused(&crate::bridge(&[], &[], [solidcraft_kernel_api::Continuity::G0; 2], [1.0; 2]).unwrap_err()));
            // The probe is asked to turn it, and it turns nothing.
            assert!(rod().is_empty());
        });
        let rod = rod();
        assert_eq!(rod.len(), 1);
        let volume = crate::measure::measure_mass(&rod[0]).unwrap().volume;
        assert!((volume - 2.0 * std::f64::consts::PI).abs() < 1e-6, "{volume}");
    }

    /// Where bodies cross by design the work's kernel takes the other's in: named by the caller,
    /// or the box a cut at a plane makes for itself. The loopback's work: a ball of radius 3
    /// inside a block of 1000 cut out of it, and the block halved.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_crossing_by_design_takes_the_other_kernels_body_in() {
        use crate::held_kernel::{WorkKernel, crossing};
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let v = Vec3::new;
        let ball = sphere(v(5.0, 5.0, 5.0), 3.0).unwrap();
        WorkKernel::only(std::sync::Arc::new(LoopbackKernel)).run(|| {
            let block = box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0)).unwrap();
            let is_its_own = |b: &Body, want: f64| {
                assert!(b.held_body().is_some_and(|h| h.backend().0 == NAME), "the loopback holds it");
                let volume = crate::measure::measure_mass(b).unwrap().volume;
                assert!((volume - want).abs() < 1e-6, "{volume} != {want}");
            };
            assert!(boolean(&block, &ball, BoolOp::Cut).is_err(), "not without saying so");
            let hollow = crossing(|| boolean(&block, &ball, BoolOp::Cut)).unwrap().unwrap();
            is_its_own(&hollow, 1000.0 - 4.0 / 3.0 * std::f64::consts::PI * 27.0);
            let at_the_middle = Plane { origin: v(0.0, 0.0, 5.0), ..Plane::XY };
            is_its_own(&crate::half_space_part(&block, &at_the_middle, true).unwrap().unwrap(), 500.0);
        });
    }

    /// With the loopback registered, its primitives carry the history and construction sources
    /// solidcore gives its own: a box whose far corner is a sum that does not come out exact
    /// (`2.4 + 4.0`, whose top face the kernel puts at 6.3999999999999995), a cylinder and a
    /// sphere. A box cut from a lid flush with its top then names its faces as solidcore's does.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_loopbacks_primitives_carry_construction_sources() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let v = Vec3::new;
        let make = || {
            let lid = box_solid(v(100.0, 0.0, 0.0), v(176.8, 89.3, 2.4)).unwrap();
            let window = box_solid(v(127.4, 84.0, 2.4), v(127.4 + 22.0, 84.0 + 6.0, 2.4 + 4.0)).unwrap();
            let cut = crate::boolean(&lid, &window, crate::BoolOp::Cut).unwrap().unwrap();
            let rod = cylinder(v(1.0, 2.0, 0.3), v(0.0, 0.6, 0.8), 1.7, 9.1).unwrap();
            let ball = sphere(v(0.1, 0.2, 0.3), 2.9).unwrap();
            [window, cut, rod, ball]
        };
        let want = make();
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), make);
        for (what, got, want) in ["box", "cut flush", "cylinder", "sphere"].into_iter().zip(&got).zip(&want).map(|((w, g), x)| (w, g, x)) {
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.face_sources(), want.face_sources(), "{what}: solidcore's construction sources");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history");
        }
        assert!(got[0].held_body().is_some_and(|b| b.backend().0 == NAME), "the loopback holds the box");
        assert!(want[0].face_sources().is_some_and(|s| s.iter().all(Option::is_some)), "solidcore names every face of its box");
        // The cylinder and the sphere are named from what the loopback gives of their faces and
        // topology: no record of either is made.
        for (what, held) in [("cylinder", &got[2]), ("sphere", &got[3])] {
            assert!(held.held_body().is_some_and(|b| b.backend().0 == NAME), "the loopback holds the {what}");
            assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{what}: {:?}", crate::record_reads().sites);
        }
    }

    /// With no kernel registered, every routed extrusion and revolution is solidcore's own: the
    /// same records as solidcore's builders.
    #[test]
    fn routed_extrusions_and_revolutions_are_solidcores() {
        use solidcraft_kernel_api::record::Loop2;
        let records = |b: Vec<Body>| b.iter().map(|b| b.record().clone()).collect::<Vec<_>>();
        let poly = |pts: &[(f64, f64)]| Loop2::polygon(&pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>());
        // A side drawn in two pieces, so whole sides join them; set off from the y axis to turn.
        let r = Region2 { outer: poly(&[(2.0, 0.0), (4.0, 0.0), (6.0, 0.0), (6.0, 3.0), (2.0, 3.0)]), holes: vec![] };
        let disc = Region2 { outer: Loop2::circle(Vec2::new(5.0, 8.0), 2.0), holes: vec![] };
        let pl = Plane::XY;
        let one: &dyn Fn(&Seg2, &Seg2) -> bool = &|_, _| true;
        let regions = [r.clone()];
        let sc = Solidcore;
        assert_eq!(records(extrude(&pl, &regions, 0.0, 5.0).unwrap()), records(sc.extrude(&pl, &regions, 0.0, 5.0, ExtrudeSides::AsDrawn).unwrap()));
        assert_eq!(
            records(extrude_whole_sides(&pl, &regions, -1.0, 5.0, one).unwrap()),
            records(sc.extrude(&pl, &regions, -1.0, 5.0, ExtrudeSides::Whole(one)).unwrap())
        );
        let both = [r.clone(), disc.clone()];
        assert_eq!(extrude_planar_regions(&pl, &both, 0.0, 2.0).unwrap().record(), sc.extrude_material(&pl, &both, 0.0, 2.0).unwrap().record());
        let corner = DraftCorner::Round;
        let taper = |from, to, foot, dir_sign, angle| Taper { from, to, foot, dir_sign, angle, corner };
        assert_eq!(
            extrude_tapered(&pl, &r, 4.0, 1.0, 0.1, corner).unwrap().record(),
            sc.extrude_tapered(&pl, &r, &taper(0.0, 4.0, 0.0, 1.0, 0.1)).unwrap().record()
        );
        assert_eq!(
            extrude_tapered_between(&pl, &disc, -1.0, 4.0, 1.0, -1.0, -0.2, corner).unwrap().record(),
            sc.extrude_tapered(&pl, &disc, &taper(-1.0, 4.0, 1.0, -1.0, -0.2)).unwrap().record()
        );
        let (o, d, a) = (Vec2::ZERO, Vec2::new(0.0, 1.0), 1.5);
        let axis = Axis2 { origin: o, dir: d };
        let tau = std::f64::consts::TAU;
        assert_eq!(
            records(revolve(&pl, &regions, o, d, a).unwrap()),
            records(sc.revolve(&pl, &regions, axis, a, false, RevolveSides::AsDrawn).unwrap())
        );
        assert_eq!(
            records(revolve_whole(&pl, &regions, o, d, tau).unwrap()),
            records(sc.revolve(&pl, &regions, axis, tau, true, RevolveSides::AsDrawn).unwrap())
        );
        assert_eq!(
            records(revolve_joining_arcs(&pl, &regions, o, d, a).unwrap()),
            records(sc.revolve(&pl, &regions, axis, a, false, RevolveSides::JoinArcs).unwrap())
        );
        assert_eq!(
            records(revolve_whole_sides(&pl, &regions, o, d, a, one).unwrap()),
            records(sc.revolve(&pl, &regions, axis, a, false, RevolveSides::JoinFreeForm(one)).unwrap())
        );
        assert_eq!(
            records(revolve_joining_arcs_and_curves(&pl, &regions, o, d, a, one).unwrap()),
            records(sc.revolve(&pl, &regions, axis, a, false, RevolveSides::JoinArcsAndFreeForm(one)).unwrap())
        );
    }

    /// A registered kernel extrudes the profiles it takes (the probe: rectangles square to the
    /// axes) into bodies it holds, asking no record; a profile it does not take is extruded by
    /// solidcore, every region of it.
    #[test]
    fn a_registered_kernel_extrudes_the_profiles_it_takes() {
        use solidcraft_kernel_api::record::{Loop2, Plane, Region2, Vec2};
        use solidcraft_kernel_probe::{ProbeBox, ProbeKernel};
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 2.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let rect =
            |pts: &[(f64, f64)]| Region2 { outer: Loop2::polygon(&pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>()), holes: Vec::new() };
        let a = rect(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)]);
        let b = rect(&[(10.0, 0.0), (12.0, 0.0), (12.0, 5.0), (10.0, 5.0)]);
        let tri = rect(&[(0.0, 0.0), (4.0, 0.0), (0.0, 3.0)]);
        let (boxes, others) = crate::held_kernel::with(std::sync::Arc::new(ProbeKernel), || {
            (extrude(&plane, &[a, b], 1.0, 6.0).unwrap(), extrude(&plane, &[tri], 0.0, 1.0).unwrap())
        });
        let probe = |x: &Body| x.held_body().and_then(|h| h.as_any().downcast_ref::<ProbeBox>()).map(ProbeBox::exports);
        assert_eq!(boxes.iter().map(probe).collect::<Vec<_>>(), [Some(0), Some(0)], "{:?}", crate::record_reads().sites);
        // The plane's normal is x; its sketch x is world y, its sketch y world z.
        let bounds: Vec<_> = boxes.iter().map(|x| x.outline_bounds()).map(|b| (b.min, b.max)).collect();
        assert_eq!(bounds, [(Vec3::new(1.0, 0.0, 2.0), Vec3::new(6.0, 4.0, 5.0)), (Vec3::new(1.0, 10.0, 2.0), Vec3::new(6.0, 12.0, 7.0))]);
        assert!(others.iter().all(|x| probe(x).is_none()), "a triangle is solidcore's");
        assert_eq!(others.iter().map(Body::face_count).collect::<Vec<_>>(), [5]);
    }

    /// With the loopback registered, an extrusion of two regions apart (two bodies), the merged
    /// material of two overlapping ones and a tapered extrusion are made by it and held by it,
    /// with the faces and the history solidcore gives the same operation.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_extrudes() {
        use solidcraft_kernel_api::record::{Loop2, Plane, Region2, Vec2};
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let plane = Plane::XY;
        let square = |x: f64, y: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x, y), Vec2::new(x + 4.0, y), Vec2::new(x + 4.0, y + 4.0), Vec2::new(x, y + 4.0)]),
            holes: Vec::new(),
        };
        let apart = [square(0.0, 0.0), square(10.0, 0.0)];
        let overlapping = [square(0.0, 0.0), square(2.0, 2.0)];
        let make = || {
            (
                extrude(&plane, &apart, 0.0, 5.0).unwrap(),
                extrude_planar_regions(&plane, &overlapping, 0.0, 5.0).unwrap(),
                extrude_tapered(&plane, &apart[0], 5.0, 1.0, 0.1, solidcraft_kernel_api::DraftCorner::default()).unwrap(),
            )
        };
        let (want_apart, want_material, want_tapered) = make();
        let (got_apart, got_material, got_tapered) = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), make);
        assert_eq!((got_apart.len(), want_apart.len()), (2, 2), "one body per region apart");
        let pairs = got_apart.iter().zip(&want_apart).map(|(g, w)| ("extrude", g, w));
        for (what, got, want) in pairs.chain([("extrude_material", &got_material, &want_material), ("extrude_tapered", &got_tapered, &want_tapered)])
        {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.exact_bounds().unwrap(), want.exact_bounds().unwrap(), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
    }

    /// With the loopback registered, its extrusions carry the construction sources solidcore
    /// gives its own (each wall's drawn segment, a line's wall plane, each cap's region), read
    /// from the history it gives: a square with a round hole, a circle, and sides of collinear
    /// lines swept whole.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernels_extrusions_carry_construction_sources() {
        use solidcraft_kernel_api::record::{Loop2, Plane, Region2, Vec2};
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 3.0), ..Plane::XY };
        let holed = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![Loop2::circle(Vec2::new(5.0, 5.0), 2.0)],
        };
        let disc = Region2 { outer: Loop2::circle(Vec2::new(30.0, 0.0), 3.0), holes: Vec::new() };
        // A bottom side drawn as two lines in a row.
        let split_side = Region2 {
            outer: Loop2::polygon(&[Vec2::new(50.0, 0.0), Vec2::new(53.0, 0.0), Vec2::new(56.0, 0.0), Vec2::new(56.0, 4.0), Vec2::new(50.0, 4.0)]),
            holes: Vec::new(),
        };
        let regions = [holed, disc, split_side];
        let make = || (extrude(&plane, &regions, 0.0, 5.0).unwrap(), extrude_whole_sides(&plane, &regions[2..], -1.0, 4.0, &|_, _| false).unwrap());
        let (want, want_whole) = make();
        let (got, got_whole) = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), make);
        assert_eq!(got.len(), 3);
        for (what, got, want) in got.iter().zip(&want).map(|(g, w)| ("extrude", g, w)).chain([("extrude whole sides", &got_whole[0], &want_whole[0])])
        {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert!(want.face_sources().is_some_and(|s| s.iter().all(Option::is_some)), "{what}: solidcore names every face");
            assert_eq!(got.face_sources(), want.face_sources(), "{what}: solidcore's construction sources");
        }
    }

    /// With the loopback registered, a revolution (a part turn and a full turn, as drawn and
    /// with arcs joined) is made by it and held by it, with the faces and the history solidcore
    /// gives the same operation.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_revolves() {
        use solidcraft_kernel_api::record::{Loop2, Plane, Region2, Vec2};
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let plane = Plane::XZ;
        let profile = Region2 {
            outer: Loop2::polygon(&[Vec2::new(2.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 3.0), Vec2::new(2.0, 3.0)]),
            holes: Vec::new(),
        };
        let (o, d) = (Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0));
        let make = || {
            vec![
                ("quarter", revolve(&plane, std::slice::from_ref(&profile), o, d, std::f64::consts::FRAC_PI_2).unwrap()),
                ("whole", revolve_whole(&plane, std::slice::from_ref(&profile), o, d, std::f64::consts::TAU).unwrap()),
                ("joining arcs", revolve_joining_arcs(&plane, std::slice::from_ref(&profile), o, d, 1.0).unwrap()),
            ]
        };
        let want = make();
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), make);
        for ((what, got), (_, want)) in got.iter().zip(&want) {
            assert_eq!(got.len(), want.len(), "{what}");
            for (got, want) in got.iter().zip(want) {
                assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
                assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
                assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
            }
        }
    }

    /// Two boxes the registered kernel holds are intersected by that kernel: the result is held
    /// by it and carries its history renumbered over both operands, and no record of any of the
    /// three is asked for. Boxes apart leave nothing. An operand it does not hold (solidcore's
    /// sphere) is refused in a run that takes no fallback, naming whose it is.
    #[test]
    fn a_registered_kernel_intersects_the_bodies_it_holds() {
        use solidcraft_kernel_api::asked::{Fallback, with_fallback};
        use solidcraft_kernel_probe::{ProbeBox, ProbeKernel};
        let probe = || std::sync::Arc::new(ProbeKernel);
        let v = Vec3::new;
        crate::held_kernel::with(probe(), || {
            let a = box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0)).unwrap();
            let b = box_solid(v(5.0, 0.0, 2.0), v(20.0, 10.0, 8.0)).unwrap();
            let both = boolean(&a, &b, BoolOp::Intersect).unwrap().unwrap();
            let probe = |x: &Body| x.held_body().and_then(|h| h.as_any().downcast_ref::<ProbeBox>()).map(ProbeBox::exports);
            assert_eq!(probe(&both), Some(0), "the probe holds the result: {:?}", crate::record_reads().sites);
            let bounds = both.outline_bounds();
            assert_eq!((bounds.min, bounds.max), (v(5.0, 0.0, 2.0), v(10.0, 10.0, 8.0)));
            let history = both.history().expect("the kernel's history, renumbered");
            assert_eq!((history.operands, history.faces.len(), history.edges.len()), (2, 6, 12));
            assert_eq!((probe(&a), probe(&b)), (Some(0), Some(0)), "{:?}", crate::record_reads().sites);
            let apart = box_solid(v(50.0, 0.0, 0.0), v(60.0, 1.0, 1.0)).unwrap();
            assert!(boolean(&a, &apart, BoolOp::Intersect).unwrap().is_none(), "boxes apart share nothing");
        });
        let ball = sphere(v(0.0, 0.0, 0.0), 4.0).unwrap();
        let boxed = crate::held_kernel::with(probe(), || box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0)).unwrap());
        let joined = with_fallback(Fallback::Refuse, || crate::held_kernel::with(probe(), || boolean(&boxed, &ball, BoolOp::Union)));
        assert!(matches!(&joined, Err(crate::KernelError::Refused { op, why, .. }) if op == "boolean" && why.contains("solidcore's")), "{joined:?}");
    }

    /// With the loopback registered, its booleans carry what solidcore's carry beside the shape,
    /// from the operands as the model holds them: the planar roles of certified boxes through a
    /// join and a cut, and a body cut by a tool apart from it kept whole, its construction sources
    /// and all. A cut that takes nothing more though its tool meets the body is the kernel's
    /// result, to the bit, as solidcore's is. (The adapter's loopback tests check the rest of what
    /// the adoption carries.)
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernels_booleans_carry_the_operands_roles() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let v = Vec3::new;
        let make = || {
            let a = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap().with_box_certificate(1).unwrap();
            let b = box_solid(v(10.0, 5.0, 0.0), v(30.0, 15.0, 15.0)).unwrap().with_box_certificate(2).unwrap();
            let far = box_solid(v(50.0, 0.0, 0.0), v(60.0, 10.0, 10.0)).unwrap();
            let flush = box_solid(v(5.0, 5.0, 10.0), v(5.0 + 2.2, 5.0 + 0.6, 10.0 + 0.4)).unwrap().with_box_certificate(3).unwrap();
            let join = |x: &Body, y: &Body, op| boolean(x, y, op).unwrap().unwrap();
            let cut = join(&a, &b, BoolOp::Cut);
            let again = join(&cut, &b, BoolOp::Cut);
            [join(&a, &b, BoolOp::Union), cut, join(&a, &far, BoolOp::Cut), join(&a, &flush, BoolOp::Union), again]
        };
        let want = make();
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), make);
        for (what, got, want) in ["join", "cut", "cut apart", "join flush", "cut again"].into_iter().zip(&got).zip(&want).map(|((w, g), x)| (w, g, x))
        {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert_eq!(got.record(), want.record(), "{what}: solidcore's shape, to the bit");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history");
            assert_eq!(got.face_sources(), want.face_sources(), "{what}: solidcore's construction sources");
        }
        assert!(want[0].face_sources().is_some_and(|s| s.iter().any(Option::is_some)), "the join keeps the boxes' roles");
        assert!(want[2].face_sources().is_some_and(|s| s.iter().all(Option::is_some)), "the body cut by a tool apart keeps its own");
    }

    /// With the loopback registered, a union of several bodies it holds in one operation is
    /// made by it, held by it, with solidcore's shape, history over every operand and the
    /// operands' construction roles; no operand's record is made.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_unites_the_bodies_it_holds_at_once() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let v = Vec3::new;
        let make = || {
            let bodies = [
                box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap().with_box_certificate(1).unwrap(),
                box_solid(v(10.0, 5.0, 0.0), v(30.0, 15.0, 15.0)).unwrap().with_box_certificate(2).unwrap(),
                cylinder(v(25.0, 10.0, 0.0), v(0.0, 0.0, 1.0), 4.0, 20.0).unwrap(),
            ];
            let refs: Vec<&Body> = bodies.iter().collect();
            (union_all(&refs).unwrap(), bodies)
        };
        let (want, _) = make();
        let (got, operands) = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), make);
        assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "the loopback holds the union");
        assert_eq!(got.record(), want.record(), "solidcore's shape, to the bit");
        assert!(want.history().is_some_and(|h| h.operands == 3), "solidcore's union has its history over all three");
        assert_eq!(got.history(), want.history(), "solidcore's history");
        assert!(want.face_sources().is_some_and(|s| s.iter().any(Option::is_some)), "the union keeps the boxes' roles");
        assert_eq!(got.face_sources(), want.face_sources(), "solidcore's construction sources");
        for operand in &operands {
            assert!(!operand.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
        }
    }

    /// With no kernel registered, every routed fillet and chamfer is solidcore's own: the same
    /// record (and, for [`fillet_removing`], the same picks left out).
    #[test]
    fn routed_fillets_and_chamfers_are_solidcores() {
        let sc = Solidcore;
        let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 20.0)).unwrap();
        let edges = [Vec3::new(30.0, 40.0, 20.0), Vec3::new(60.0, 20.0, 20.0), Vec3::new(60.0, 40.0, 10.0)];
        let (routed, gone) = fillet_removing(&b, &edges, 3.0, FilletTurn::Mitre).unwrap();
        let (direct, gone_direct) = sc.fillet_removing(&b, &edges, 3.0, FilletTurn::Mitre).unwrap();
        assert_eq!((routed.record(), gone), (direct.record(), gone_direct));
        assert_eq!(fillet(&b, &edges[..1], 3.0).unwrap().record(), sc.fillet(&b, &edges[..1], 3.0, FilletTurn::Mitre).unwrap().record());
        let radii = [2.0, 3.0, 4.0];
        assert_eq!(
            fillet_each(&b, &edges, &radii, FilletTurn::Mitre).unwrap().record(),
            sc.fillet_each(&b, &edges, &radii, FilletTurn::Mitre).unwrap().record()
        );
        let corner = [(Vec3::new(60.0, 40.0, 20.0), 8.0)];
        assert_eq!(fillet_setback(&b, &edges, 5.0, &corner).unwrap().record(), sc.fillet_setback(&b, &edges, 5.0, &corner).unwrap().record());
        assert_eq!(chamfer(&b, &edges[..1], 2.0).unwrap().record(), sc.chamfer(&b, &edges[..1], 2.0).unwrap().record());
        assert_eq!(chamfer_carrying_face(&b, &edges[..1], 2.0).unwrap().record(), sc.chamfer_carrying_face(&b, &edges[..1], 2.0).unwrap().record());
        let side = ChamferSide::Distance(3.0);
        assert_eq!(
            chamfer_sides(&b, &edges[..1], 2.0, side, true).unwrap().record(),
            sc.chamfer_sides(&b, &edges[..1], 2.0, side, true).unwrap().record()
        );
        assert_eq!(
            chamfer_sides_carrying_face(&b, &edges[..1], 2.0, side, true).unwrap().record(),
            sc.chamfer_sides_carrying_face(&b, &edges[..1], 2.0, side, true).unwrap().record()
        );
    }

    /// With another kernel registered, an operation it does not take falls back to solidcore
    /// visibly: counted by what it was, and solidcore's operation on that kernel's body is
    /// counted where it read the body's record. The probe gives no record, so such an operation
    /// is refused, never run on an empty body.
    #[test]
    fn an_operation_a_registered_kernel_does_not_take_falls_back_counted() {
        use solidcraft_kernel_probe::ProbeKernel;
        let probe = || std::sync::Arc::new(ProbeKernel);
        let boxed = crate::held_kernel::with(probe(), || box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap());
        let chamfered = crate::held_kernel::with(probe(), || chamfer(&boxed, &[Vec3::new(5.0, 0.0, 0.0)], 1.0));
        assert!(chamfered.is_err(), "solidcore cannot chamfer a body whose kernel gives no record");
        let fallbacks = crate::held_kernel::fallbacks();
        let has = |text: &str| fallbacks.iter().any(|(what, n)| what.contains(text) && *n > 0);
        assert!(has("chamfer: probe does not take it"), "{fallbacks:?}");
        assert!(has("a solidcore operation on a body of probe"), "{fallbacks:?}");
    }

    /// With the loopback registered as the kernel the router asks first, the fillets and chamfers
    /// of a body it holds are made by it (solidcore's on its own form), held by it, and carry the
    /// history solidcore gives the same operation, renumbered through its topology; no record of
    /// the operand is made.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_rounds_and_chamfers_the_bodies_it_holds() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let edge = [Vec3::new(5.0, 0.0, 0.0)];
        let solid = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let held = hold(solid.clone());
        let turn = FilletTurn::Mitre;
        let side = ChamferSide::Distance(1.0);
        // Three rounds meeting at a corner, set back from it.
        let corner_edges = [Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 0.0, 15.0)];
        let corner = [(Vec3::new(0.0, 0.0, 0.0), 3.0)];
        let make = |b: &Body| {
            [
                ("fillet", fillet(b, &edge, 2.0).unwrap()),
                ("chamfer", chamfer(b, &edge, 2.0).unwrap()),
                ("fillet_each", fillet_each(b, &edge, &[1.5], turn).unwrap()),
                ("fillet_removing", fillet_removing(b, &edge, 2.0, turn).unwrap().0),
                ("chamfer_sides", chamfer_sides(b, &edge, 2.0, side, false).unwrap()),
                ("fillet_setback", fillet_setback(b, &corner_edges, 2.0, &corner).unwrap()),
                ("chamfer_carrying_face", chamfer_carrying_face(b, &edge, 2.0).unwrap()),
                ("chamfer_sides_carrying_face", chamfer_sides_carrying_face(b, &edge, 2.0, side, false).unwrap()),
            ]
        };
        let want = make(&solid);
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || make(&held));
        for ((what, got), (_, want)) in got.iter().zip(&want) {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }

    /// A body solidcore made, which the loopback does not hold, sent to the loopback for a fillet,
    /// a chamfer and a shell, as a route of single operations does: imported once from its record
    /// and kept for all three (and the body's clones), and each result held by the loopback with
    /// the history solidcore gives the same operation, renumbered over the operand's record
    /// through the import's ids.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_routed_kernel_imports_a_solidcore_operand_once_and_its_results_name_as_solidcore() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let edge = [Vec3::new(5.0, 0.0, 0.0)];
        let top = [Vec3::new(5.0, 10.0, 30.0)];
        let solid = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        assert!(solid.held_body().is_none());
        let want = [fillet(&solid, &edge, 2.0).unwrap(), chamfer(&solid, &edge, 2.0).unwrap(), shell(&solid, &top, 1.0).unwrap()];
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || {
            let first = fillet(&solid, &edge, 2.0).unwrap();
            let kept = adopt::kept_import(&solid, NAME).expect("imported");
            let rest = [chamfer(&solid, &edge, 2.0).unwrap(), shell(&solid.clone(), &top, 1.0).unwrap()];
            let again = adopt::kept_import(&solid, NAME).expect("kept");
            assert!(std::ptr::addr_eq(kept.held(), again.held()), "one import serves every operation on the body and its clones");
            [first, rest[0].clone(), rest[1].clone()]
        });
        for (what, got, want) in [("fillet", &got[0], &want[0]), ("chamfer", &got[1], &want[1]), ("shell", &got[2], &want[2])] {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered through the import");
        }
        // An equal body with a record of its own (built again) finds none kept.
        let other = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        assert!(adopt::kept_import(&other, NAME).is_none());
    }

    /// A body another kernel holds, standing in for one: the loopback's body behind another
    /// name, giving only what any kernel gives (its record in canonical order, its topology).
    #[cfg(feature = "backend-loopback")]
    #[derive(Debug)]
    struct Elsewhere(Body);

    #[cfg(feature = "backend-loopback")]
    impl HeldBody for Elsewhere {
        fn backend(&self) -> solidcraft_kernel_api::BackendId {
            solidcraft_kernel_api::BackendId("elsewhere")
        }
        fn export(&self) -> std::result::Result<solidcraft_kernel_api::Exported, solidcraft_kernel_api::BackendError> {
            self.0.held_body().expect("held").export()
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<std::result::Result<solidcraft_kernel_api::HeldTopology, solidcraft_kernel_api::BackendError>> {
            self.0.held_body()?.topology()
        }
    }

    /// A body another kernel holds, sent to the loopback for a fillet and a chamfer, as a route of
    /// two kernels does: imported once from the record its kernel exports (in canonical order),
    /// and the results held by the loopback with the history solidcore gives the same fillet.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_routed_kernel_imports_a_body_another_kernel_holds_and_its_results_name_as_solidcore() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let edge = [Vec3::new(5.0, 0.0, 0.0)];
        let solid = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let elsewhere = Body::held(std::sync::Arc::new(Elsewhere(hold(solid.clone()))));
        let want = fillet(&solid, &edge, 2.0).unwrap();
        let (got, again) = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || {
            let got = fillet(&elsewhere, &edge, 2.0).unwrap();
            let kept = adopt::kept_import(&elsewhere, NAME).expect("imported");
            let again = chamfer(&elsewhere.clone(), &edge, 2.0).unwrap();
            assert!(std::ptr::addr_eq(kept.held(), adopt::kept_import(&elsewhere, NAME).expect("kept").held()), "imported once");
            (got, again)
        });
        assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "the loopback holds the result");
        assert!(again.held_body().is_some_and(|b| b.backend().0 == NAME), "and the chamfer's");
        assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()));
        assert_eq!(got.history(), want.history(), "solidcore's history, renumbered through the import");
        assert_eq!(elsewhere.held_record_reads().map(|(made, _)| made), Some(true), "its record was exported for the import");
    }

    /// A split by a face of a sheet the loopback does not hold (solidcore's) imports the sheet
    /// too, so the loopback makes the split: the same parts, with the same history, as
    /// solidcore's split.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_routed_split_imports_the_sheet_of_its_face_tool() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let solid = box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 30.0)).unwrap();
        let tube = cylinder(Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 40.0).unwrap();
        let side = tube
            .record()
            .faces
            .iter()
            .position(|f| matches!(f.surface, solidcraft_kernel_api::record::brep::Surface::Cylinder { .. }))
            .expect("a side");
        let tool = SplitTool::Face { body: &tube, face: side };
        let want = split_body(&solid, &tool).unwrap();
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || {
            let got = split_body(&solid, &tool).unwrap();
            assert!(adopt::kept_import(&tube, NAME).is_some(), "the tool's body was imported");
            got
        });
        assert_eq!(got.len(), want.len());
        for (got, want) in got.iter().zip(&want) {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "the loopback made the split");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()));
            assert_eq!(got.history(), want.history());
        }
    }

    /// A fillet the loopback fails and solidcore's rerun refuses too (at a point on no edge) is
    /// counted as a refusal both make, not as a fallback to solidcore.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_failure_solidcore_refuses_too_is_a_refusal_not_a_fallback() {
        use solidcraft_kernel_api::asked::{counts, fallbacks};
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let refused = || counts().into_iter().find(|((op, by), _)| op == "fillet" && by == NAME).map_or(0, |(_, c)| c.refused_too);
        let fell = || fallbacks().into_iter().find(|(what, _)| what == "fillet: loopback failed").map_or(0, |(_, n)| n);
        let solid = hold(box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap());
        let (refused_before, fell_before) = (refused(), fell());
        crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || {
            assert!(fillet(&solid, &[Vec3::new(100.0, 100.0, 100.0)], 2.0).is_err(), "neither makes it");
        });
        assert!(refused() > refused_before, "counted as refused by solidcore too");
        assert_eq!(fell(), fell_before, "and not as a fallback");
    }

    /// With no kernel registered, every routed shell and face move is solidcore's own.
    #[test]
    fn routed_shells_and_face_moves_are_solidcores() {
        let sc = Solidcore;
        let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 10.0)).unwrap();
        let (top, side) = ([Vec3::new(10.0, 5.0, 10.0)], [Vec3::new(20.0, 5.0, 5.0)]);
        let z = Vec3::new(0.0, 0.0, 1.0);
        assert_eq!(shell(&b, &top, 1.0).unwrap().record(), sc.shell(&b, &top, 1.0).unwrap().record());
        assert_eq!(offset_faces(&b, &top, 2.0).unwrap().record(), sc.offset_faces(&b, &top, 2.0).unwrap().record());
        let o = Vec3::new(0.0, 0.0, 0.0);
        assert_eq!(transform_face(&b, top[0], z, o, z, 0.0).unwrap().record(), sc.transform_face(&b, top[0], z, o, z, 0.0).unwrap().record());
        assert_eq!(draft(&b, &side, &Plane::XY, z, 0.1).unwrap().record(), sc.draft(&b, &side, &Plane::XY, z, 0.1).unwrap().record());
    }

    /// With the loopback registered, a shell and face operations on a body it holds (offset, move,
    /// draft) are made by it, held by it, with solidcore's faces and history renumbered; no record
    /// of the operand is made.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_shells_moves_and_drafts_the_bodies_it_holds() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let v = Vec3::new;
        let solid = box_solid(v(0.0, 0.0, 0.0), v(10.0, 20.0, 30.0)).unwrap();
        let held = hold(solid.clone());
        let top = [v(5.0, 10.0, 30.0)];
        let side = [v(10.0, 10.0, 15.0)];
        let make = |b: &Body| {
            [
                ("shell", shell(b, &top, 1.0).unwrap()),
                ("offset_faces", offset_faces(b, &top, 2.0).unwrap()),
                ("transform_face", transform_face(b, top[0], v(0.0, 0.0, 3.0), v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 0.0).unwrap()),
                ("draft", draft(b, &side, &Plane::XY, v(0.0, 0.0, 1.0), 0.05).unwrap()),
            ]
        };
        let want = make(&solid);
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || make(&held));
        for ((what, got), (_, want)) in got.iter().zip(&want) {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
        assert_eq!(got[0].1.face_sources(), want[0].1.face_sources(), "shell: solidcore's wall roles");
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }

    /// A body the registered kernel holds is cut at a plane, and by several planes at once, by
    /// that kernel ([`crate::half_space`], [`crate::behind_planes`]: the intersection with
    /// solidcore's box or region is the router's boolean): held by it, with solidcore's faces
    /// and history, renumbered. A plane the body lies wholly on one side of keeps all of it or
    /// none. No record of the body is made.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_cuts_the_bodies_it_holds_at_planes() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let v = Vec3::new;
        let solid = box_solid(v(0.0, 0.0, 0.0), v(10.0, 20.0, 30.0)).unwrap();
        let held = hold(solid.clone());
        // Normals +z, +z and (1, 1, 0) / sqrt 2 (x cross y).
        let across = Plane { origin: v(0.0, 0.0, 12.0), ..Plane::XY };
        let past = Plane { origin: v(0.0, 0.0, 40.0), ..Plane::XY };
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let slanted = Plane { origin: v(5.0, 10.0, 0.0), x: v(-h, h, 0.0), y: v(0.0, 0.0, 1.0) };
        let make = |b: &Body| {
            [
                ("half above", crate::half_space(b, &across, true).unwrap().0),
                ("half below", crate::half_space(b, &across, false).unwrap().0),
                ("half past the body", crate::half_space(b, &past, true).unwrap().0),
                ("half the whole body", crate::half_space(b, &past, false).unwrap().0),
                ("behind two planes", crate::behind_planes(b, &[across, slanted]).unwrap().0),
            ]
        };
        let want = make(&solid);
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || make(&held));
        for ((what, got), (_, want)) in got.iter().zip(&want) {
            let (Some(got), Some(want)) = (got, want) else {
                assert_eq!(got.is_none(), want.is_none(), "{what}: kept as solidcore keeps it");
                continue;
            };
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
        assert!(got[2].1.is_none() && got[3].1.is_some(), "nothing past the body, all of it on its side");
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }

    /// With no kernel registered, the routed splits are solidcore's own.
    #[test]
    fn routed_splits_are_solidcores() {
        let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 10.0)).unwrap();
        let tool = SplitTool::Plane(Plane { origin: Vec3::new(7.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) });
        let routed: Vec<_> = split_body(&b, &tool).unwrap();
        let direct: Vec<_> = Solidcore.split_body(&b, &tool).unwrap();
        assert_eq!(routed.len(), 2);
        assert_eq!(routed.iter().map(|p| p.record()).collect::<Vec<_>>(), direct.iter().map(|p| p.record()).collect::<Vec<_>>());
        let top = b.face_at(Vec3::new(10.0, 5.0, 10.0), 1e-6).unwrap();
        let (r, rm) = split_faces_with_map(&b, &[top], &tool).unwrap();
        let (d, dm) = Solidcore.split_faces(&b, &[top], &tool).unwrap();
        assert_eq!((r.record(), rm), (d.record(), dm));
    }
    /// A registered kernel splits a body it holds by a plane (the probe: a box by a plane square
    /// to an axis, into two boxes, the plane's back first), asking no record; its history,
    /// renumbered, keeps the far face, splits the four around and makes the one on the cut.
    #[test]
    fn a_registered_kernel_splits_the_boxes_it_holds() {
        use crate::history::Change;
        use solidcraft_kernel_api::record::Plane;
        use solidcraft_kernel_probe::{ProbeBox, ProbeKernel};
        crate::held_kernel::with(std::sync::Arc::new(ProbeKernel), || {
            let a = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
            let probe = |x: &Body| x.held_body().and_then(|h| h.as_any().downcast_ref::<ProbeBox>()).map(ProbeBox::exports);
            for (normal_up, want) in [(true, [(0.0, 4.0), (4.0, 10.0)]), (false, [(4.0, 10.0), (0.0, 4.0)])] {
                let at = Plane { origin: Vec3::new(0.0, 0.0, 4.0), ..Plane::XY };
                let at = if normal_up { at } else { Plane { y: Vec3::new(0.0, -1.0, 0.0), ..at } };
                let parts = split_body(&a, &crate::SplitTool::Plane(at)).unwrap();
                assert_eq!(parts.iter().map(probe).collect::<Vec<_>>(), [Some(0), Some(0)], "{:?}", crate::record_reads().sites);
                let heights: Vec<_> = parts.iter().map(|p| p.outline_bounds()).map(|b| (b.min.z, b.max.z)).collect();
                assert_eq!(heights, want, "the plane's back first");
                for part in &parts {
                    let history = part.history().expect("the kernel's history, renumbered");
                    let count = |c: Change| history.faces.iter().filter(|f| f.change == c).count();
                    assert_eq!((count(Change::Kept), count(Change::Split), count(Change::Generated)), (1, 4, 1));
                }
            }
            assert_eq!(probe(&a), Some(0), "{:?}", crate::record_reads().sites);
        });
    }

    /// With the loopback registered, splits of a body it holds (its faces, the body into parts,
    /// by a plane or by a face of another body it holds, its faces where the plane crosses them) are made by it, held by it, with
    /// solidcore's faces, parts and history renumbered, and the face map read from that history.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_splits_the_bodies_it_holds() {
        use solidcraft_kernel_api::record::Plane;
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let solid = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let held = hold(solid.clone());
        let at = Plane { origin: Vec3::new(0.0, 0.0, 12.0), ..Plane::XY };
        let plane = crate::SplitTool::Plane(at);
        // The faces the plane crosses: the four sides.
        let sides: Vec<usize> = (0..solid.face_count()).filter(|&f| split_faces(&solid, &[f], &plane).is_ok()).collect();
        assert_eq!(sides.len(), 4);
        let cutter = box_solid(Vec3::new(-5.0, -5.0, -5.0), Vec3::new(15.0, 25.0, 12.0)).unwrap();
        let top = (0..cutter.face_count())
            .find(|&f| split_body(&solid, &crate::SplitTool::Face { body: &cutter, face: f }).is_ok_and(|p| p.len() == 2))
            .expect("a face of the cutter cuts the box");
        let held_cutter = hold(cutter.clone());
        let want_faces = split_faces_with_map(&solid, &sides, &plane).unwrap();
        let want_parts = split_body(&solid, &plane).unwrap();
        let want_by_face = split_body(&solid, &crate::SplitTool::Face { body: &cutter, face: top }).unwrap();
        let (got_faces, got_parts, got_by_face) = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || {
            (
                split_faces_with_map(&held, &sides, &plane).unwrap(),
                split_body(&held, &plane).unwrap(),
                split_body(&held, &crate::SplitTool::Face { body: &held_cutter, face: top }).unwrap(),
            )
        });
        let ours = |b: &Body| b.held_body().is_some_and(|b| b.backend().0 == NAME);
        assert!(ours(&got_faces.0), "split_faces: the loopback holds the result");
        assert_eq!(got_faces.0.face_count(), want_faces.0.face_count());
        assert_eq!(got_faces.0.history(), want_faces.0.history(), "split_faces: solidcore's history, renumbered");
        assert_eq!(got_faces.1, want_faces.1, "split_faces: the face map, read from the history");
        assert!(want_faces.0.split_lines().is_some_and(|l| l.len() == 4), "a line across each side");
        assert_eq!(got_faces.0.split_lines(), want_faces.0.split_lines(), "split_faces: solidcore's split lines, so the pieces stay apart");
        for (what, got, want) in [("split_body by a plane", &got_parts, &want_parts), ("split_body by a face", &got_by_face, &want_by_face)] {
            assert_eq!(got.len(), want.len(), "{what}");
            for (g, w) in got.iter().zip(want) {
                assert!(ours(g), "{what}: the loopback holds each part");
                assert_eq!((g.face_count(), g.edge_count()), (w.face_count(), w.edge_count()), "{what}");
                assert_eq!(g.history(), w.history(), "{what}: solidcore's history, renumbered");
            }
        }
        let every: Vec<usize> = (0..solid.face_count()).collect();
        let want_split = split_faces_where_crossed(&solid, &every, &plane).unwrap();
        let got_split = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || split_faces_where_crossed(&held, &every, &plane).unwrap());
        assert!(ours(&got_split.0), "split where crossed: the loopback holds the result");
        assert_eq!(got_split.0.face_count(), want_split.0.face_count());
        assert_eq!(got_split.0.history(), want_split.0.history(), "split where crossed: solidcore's history, renumbered");
        assert_eq!((&got_split.1, &got_split.2), (&want_split.1, &want_split.2), "split where crossed: the face map and the faces missed");
        assert_eq!(want_split.2.len(), 2, "the plane misses the top and the bottom");
        assert_eq!(got_split.0.split_lines(), want_split.0.split_lines(), "split where crossed: solidcore's split lines");
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }

    /// With no kernel registered, every routed sweep and loft is solidcore's own builder, its path
    /// and options copied to the interface's plain data and back: the same records.
    #[test]
    fn routed_sweeps_and_lofts_are_solidcores() {
        use solidcraft_kernel_api::SweepOrientation;
        use solidcraft_kernel_solidcore as adapter;
        let sq = |h: f64| Loop2::polygon(&[Vec2::new(-h, -h), Vec2::new(h, -h), Vec2::new(h, h), Vec2::new(-h, h)]);
        let rec = |b: Result<Body>| b.map(|b| b.record().clone());
        let region = Region2 { outer: sq(1.0), holes: vec![] };
        let path = [
            PathSeg::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(0.0, 0.0, 10.0) },
            PathSeg::Arc { a: Vec3::new(0.0, 0.0, 10.0), center: Vec3::new(5.0, 0.0, 10.0), axis: Vec3::new(0.0, 1.0, 0.0), angle: 1.0 },
        ];
        let pl = Plane::XY;
        assert_eq!(rec(sweep(&pl, &region, &path)), rec(adapter::sweep(&pl, &region, &path)));
        let ctl = SweepOptions { twist: 0.5, scale: 1.5, orientation: SweepOrientation::Perpendicular, ..SweepOptions::default() };
        assert_eq!(rec(sweep_with(&pl, &region, &path, &ctl)), rec(adapter::sweep_with(&pl, &region, &path, &ctl)));
        let points = PointPath::polyline(vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 5.0), Vec3::new(3.0, 0.0, 9.0)]);
        let plain = SweepOptions::default();
        assert_eq!(rec(sweep_point_path_with(&pl, &region, &points, &plain)), rec(adapter::sweep_point_path_with(&pl, &region, &points, &plain)));
        let off =
            Region2 { outer: Loop2::polygon(&[Vec2::new(4.0, -0.5), Vec2::new(5.0, -0.5), Vec2::new(5.0, 0.5), Vec2::new(4.0, 0.5)]), holes: vec![] };
        let xz = Plane::XZ;
        let (o, z) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        assert_eq!(rec(sweep_helix(&xz, &off, o, z, 2.0, 1.5)), rec(adapter::sweep_helix(&xz, &off, o, z, 2.0, 1.5)));
        let law = [(0.0, 0.0), (1.5, -0.3)];
        assert_eq!(
            rec(sweep_helix_radial(&xz, &off, o, z, 2.0, 1.5, &law, true)),
            rec(adapter::sweep_helix_radial(&xz, &off, o, z, 2.0, 1.5, &law, true))
        );
        let sections = [(Plane::XY, sq(2.0)), (Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY }, sq(1.0))];
        assert_eq!(rec(loft(&sections)), rec(adapter::loft(&sections)));
        let rails = [vec![Vec3::new(2.0, 2.0, 0.0), Vec3::new(1.5, 1.5, 2.5), Vec3::new(1.0, 1.0, 5.0)]];
        assert_eq!(rec(loft_with_rails(&sections, &rails, RailFit::Stretch)), rec(adapter::loft_with_rails(&sections, &rails, RailFit::Stretch)));
        let regions =
            [(Plane::XY, region.clone()), (Plane { origin: Vec3::new(0.0, 0.0, 4.0), ..Plane::XY }, Region2 { outer: sq(2.0), holes: vec![] })];
        assert_eq!(rec(loft_regions(&regions)), rec(adapter::loft_regions(&regions)));
        let apex = Vec3::new(0.0, 0.0, 6.0);
        assert_eq!(rec(loft_to_point(&pl, &sq(2.0), apex)), rec(adapter::loft_to_point(&pl, &sq(2.0), apex)));
        assert_eq!(rec(loft_to_point_tangent(&pl, &sq(2.0), apex)), rec(adapter::loft_to_point_tangent(&pl, &sq(2.0), apex)));
    }

    /// With the loopback registered, sweeps (along a path, along a helix) and lofts (of loops, of
    /// regions, to a point, to a dome) are made by it and held by it, with the faces and the
    /// history solidcore gives the same operation.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_sweeps_and_lofts() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let plane = Plane::XY;
        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 4.0), Vec2::new(0.0, 4.0)]);
        let region = Region2 { outer: square.clone(), holes: Vec::new() };
        let path = [PathSeg::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(0.0, 0.0, 10.0) }];
        let top = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
        let sections =
            [(plane, square.clone()), (top, Loop2::polygon(&[Vec2::new(1.0, 1.0), Vec2::new(3.0, 1.0), Vec2::new(3.0, 3.0), Vec2::new(1.0, 3.0)]))];
        let apex = Vec3::new(2.0, 2.0, 8.0);
        let make = || {
            [
                sweep(&plane, &region, &path).unwrap(),
                loft(&sections).unwrap(),
                sweep_helix(
                    &plane,
                    &Region2 { outer: Loop2::circle(Vec2::new(10.0, 0.0), 1.0), holes: Vec::new() },
                    Vec3::new(0.0, 0.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                    4.0,
                    1.5,
                )
                .unwrap(),
                loft_regions(&[(plane, region.clone()), (top, region.clone())]).unwrap(),
                loft_to_point(&plane, &square, apex).unwrap(),
                loft_to_point_tangent(&plane, &square, apex).unwrap(),
            ]
        };
        let want = make();
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), make);
        let names = ["sweep", "loft", "sweep_helix", "loft_regions", "loft_to_point", "loft_to_point_tangent"];
        for ((what, got), want) in names.iter().zip(&got).zip(&want) {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
    }

    /// A body a stub kernel holds: solidcore's body behind it is only the stub's way to answer,
    /// never reached by the router (it is not the loopback, so the body has no solidcore form).
    /// It is drawn as solidcore draws the same body: what solidcore's own run on it asks (a trim
    /// picks the side to keep on the body's triangles).
    #[derive(Debug)]
    struct Stubbed(&'static str, Body);

    impl solidcraft_kernel_api::HeldBody for Stubbed {
        fn backend(&self) -> solidcraft_kernel_api::BackendId {
            solidcraft_kernel_api::BackendId(self.0)
        }
        fn export(&self) -> std::result::Result<solidcraft_kernel_api::Exported, solidcraft_kernel_api::BackendError> {
            Ok(solidcraft_kernel_api::Exported { record: self.1.record().clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn tessellate(
            &self,
            chord: f64,
            angle: Option<f64>,
        ) -> Option<std::result::Result<solidcraft_kernel_api::HeldMesh, solidcraft_kernel_api::BackendError>> {
            let m = match self.1.mesh(&solidcraft_kernel_solidcore::MeshTolerance { chord, angle }) {
                Ok(m) => m,
                Err(e) => return Some(Err(solidcraft_kernel_api::BackendError::Invalid(e.to_string()))),
            };
            let p = |v: Vec3| [v.x, v.y, v.z];
            Some(Ok(solidcraft_kernel_api::HeldMesh {
                positions: m.positions.iter().copied().map(p).collect(),
                normals: m.normals.iter().copied().map(p).collect(),
                triangles: m.triangles.clone(),
                tri_face: m.tri_face.iter().copied().map(u64::from).collect(),
                edges: m.edges.iter().map(|e| e.iter().copied().map(p).collect()).collect(),
                edge_faces: m.edge_faces.iter().map(|fs| fs.iter().copied().map(u64::from).collect()).collect(),
                edge_ids: Vec::new(),
                seams: m.seams.clone(),
                smooth: m.smooth_edges.clone(),
                sharp: m.sharp_edges.clone(),
            }))
        }
    }

    /// Parts a kernel holds (a stub with no solidcore form of them, not the loopback) are decided
    /// mirror-symmetric or not by that kernel, as solidcore decides them, asked once and with no
    /// record of any part made. A kernel that does not decide it has solidcore decide it from the
    /// parts' records: the same answers.
    #[test]
    fn a_registered_kernel_decides_whether_the_parts_it_holds_are_mirror_symmetric() {
        use solidcraft_kernel_api::{BackendError, BackendId, HeldBody, HeldKernel};
        use std::sync::{Arc, Mutex};
        #[derive(Debug)]
        struct Mirrors {
            decides: bool,
            asked: Mutex<usize>,
        }
        impl HeldKernel for Mirrors {
            fn backend(&self) -> BackendId {
                BackendId("mirrors")
            }
            fn mirror_symmetric(&self, parts: &[&dyn HeldBody], origin: Vec3, normal: Vec3) -> Option<std::result::Result<bool, BackendError>> {
                *self.asked.lock().unwrap() += 1;
                if !self.decides {
                    return None;
                }
                let own: Vec<&Body> = parts.iter().map(|p| &p.as_any().downcast_ref::<Stubbed>().expect("its own part").1).collect();
                Some(
                    Solidcore
                        .mirror_symmetric(&own, origin, normal)
                        .map(|d| d.expect("solidcore decides"))
                        .map_err(|e| BackendError::Invalid(e.to_string())),
                )
            }
        }
        let v = Vec3::new;
        let (origin, normal) = (v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let left = box_solid(v(-10.0, 0.0, 0.0), v(-2.0, 4.0, 3.0)).unwrap();
        let cases = [
            ("mirrored pair", box_solid(v(2.0, 0.0, 0.0), v(10.0, 4.0, 3.0)).unwrap(), true),
            ("longer right part", box_solid(v(2.0, 0.0, 0.0), v(12.0, 4.0, 3.0)).unwrap(), false),
        ];
        for decides in [true, false] {
            for (what, right, symmetric) in &cases {
                let want = Solidcore.mirror_symmetric(&[&left, right], origin, normal).unwrap();
                assert_eq!(want, Some(*symmetric), "{what}: solidcore's answer");
                let kernel = Arc::new(Mirrors { decides, asked: Mutex::new(0) });
                let held = |b: &Body| Body::held(Arc::new(Stubbed("mirrors", b.clone())));
                let (a, b) = (held(&left), held(right));
                let got = crate::held_kernel::with(kernel.clone(), || mirror_symmetric(&[&a, &b], origin, normal)).unwrap();
                assert_eq!(got, want, "{what}, decides: {decides}");
                assert_eq!(*kernel.asked.lock().unwrap(), 1, "{what}: the kernel holding the parts is asked");
                let made = |p: &Body| p.held_record_reads().is_some_and(|(made, _)| made);
                assert_eq!((made(&a), made(&b)), (!decides, !decides), "{what}: records made only when solidcore decides");
            }
        }
    }

    /// A sweep along a path through 3D sketch curves is made by the kernel the route asks for
    /// sweeps (a stub with no solidcore form, not the loopback), given the path and options as
    /// solidcore takes them, and held by it. A kernel that does not take it has solidcore's sweep:
    /// the same record either way.
    #[test]
    fn a_registered_kernel_sweeps_along_a_3d_sketch_path() {
        use solidcraft_kernel_api::{BackendError, BackendId, HeldBody, HeldKernel, SweepOptions};
        use std::sync::{Arc, Mutex};
        #[derive(Debug)]
        struct Sweeps {
            takes: bool,
            asked: Mutex<usize>,
        }
        impl HeldKernel for Sweeps {
            fn backend(&self) -> BackendId {
                BackendId("sweeps")
            }
            fn sweep_points(
                &self,
                plane: &Plane,
                region: &Region2,
                path: &solidcraft_kernel_api::PointPath,
                options: &SweepOptions,
            ) -> Option<std::result::Result<Arc<dyn HeldBody>, BackendError>> {
                *self.asked.lock().unwrap() += 1;
                if !self.takes {
                    return None;
                }
                let made = Solidcore.sweep_points(plane, region, path, options);
                Some(made.map(|b| Arc::new(Stubbed("sweeps", b)) as Arc<dyn HeldBody>).map_err(|e| BackendError::Invalid(e.to_string())))
            }
        }
        let sq = Loop2::polygon(&[Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)]);
        let region = Region2 { outer: sq, holes: vec![] };
        let points = PointPath::polyline(vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 5.0), Vec3::new(3.0, 0.0, 9.0)]);
        let ctl = SweepOptions { twist: 0.5, ..SweepOptions::default() };
        let want = sweep_point_path_with(&Plane::XY, &region, &points, &ctl).unwrap();
        assert!(want.held_body().is_none(), "solidcore's own with no kernel registered");
        for takes in [true, false] {
            let kernel = Arc::new(Sweeps { takes, asked: Mutex::new(0) });
            let _ = crate::result_versions::take_used();
            let got = crate::held_kernel::with(kernel.clone(), || sweep_point_path_with(&Plane::XY, &region, &points, &ctl)).unwrap();
            assert!(crate::result_versions::take_used().has(crate::result_versions::Family::Make), "a sweep is a make, whoever makes it");
            assert_eq!(*kernel.asked.lock().unwrap(), 1, "takes: {takes}");
            assert_eq!(got.held_body().map(|h| h.backend()), takes.then_some(BackendId("sweeps")), "held by the kernel that swept it");
            assert_eq!(got.record(), want.record(), "takes: {takes}");
        }
    }

    /// Two crossing sheets a kernel holds (a stub with no solidcore form, not the loopback) are
    /// trimmed by each other by that kernel: each result is held by it, is solidcore's piece, and
    /// no record of either sheet is made. A kernel that does not take it has solidcore trim them
    /// from their records: the same pieces.
    ///
    /// A trim that may extend a surface is solidcore's, since the interface carries neither the sides
    /// to extend it at nor what came of them (#36215). A half cylinder of radius 5 about z = 1, y 2…8,
    /// stops short of the floor z = 0 at both its ends, and each runs on to it through asin(1/5) more:
    /// at every side it keeps 30 (π + 2 asin(1/5)) and the further side is told, at the nearest alone
    /// 30 (π + asin(1/5)) and none is.
    #[test]
    fn a_registered_kernel_trims_the_surfaces_it_holds_by_each_other() {
        use cad_geom::det::DetMath;
        use solidcraft_kernel_api::{BackendError, BackendId, HeldBody, HeldKernel};
        use std::sync::{Arc, Mutex};
        type Pair = (Arc<dyn HeldBody>, Arc<dyn HeldBody>);
        #[derive(Debug)]
        struct Trims {
            takes: bool,
            asked: Mutex<usize>,
        }
        impl HeldKernel for Trims {
            fn backend(&self) -> BackendId {
                BackendId("trims")
            }
            fn mutual_trim(
                &self,
                a: &dyn HeldBody,
                b: &dyn HeldBody,
                keep_a: TrimKeep<'_>,
                keep_b: TrimKeep<'_>,
                extend: bool,
            ) -> Option<std::result::Result<Pair, BackendError>> {
                *self.asked.lock().unwrap() += 1;
                if !self.takes {
                    return None;
                }
                let own = |h: &dyn HeldBody| h.as_any().downcast_ref::<Stubbed>().expect("its own sheet").1.clone();
                let made = solidcraft_kernel_solidcore::mutual_trim(&own(a), &own(b), keep_a, keep_b, extend);
                let held = |b: Body| Arc::new(Stubbed("trims", b)) as Arc<dyn HeldBody>;
                Some(made.map(|(ta, tb)| (held(ta), held(tb))).map_err(|e| BackendError::Invalid(e.to_string())))
            }
        }
        let rect = |plane: &Plane, [u0, v0, u1, v1]: [f64; 4]| {
            let outer = Loop2::polygon(&[Vec2::new(u0, v0), Vec2::new(u1, v0), Vec2::new(u1, v1), Vec2::new(u0, v1)]);
            solidcraft_kernel_solidcore::patch_region(plane, &Region2 { outer, holes: vec![] }).unwrap()
        };
        let floor = rect(&Plane::XY, [-10.0, 0.0, 10.0, 10.0]);
        let wall = rect(&Plane::YZ, [0.0, -10.0, 10.0, 10.0]);
        let (keep_a, keep_b) = (TrimKeep::Side(Vec3::new(5.0, 5.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, 5.0)));
        let (want_a, want_b) = mutual_trim(&floor, &wall, keep_a, keep_b, false).unwrap();
        for takes in [true, false] {
            let kernel = Arc::new(Trims { takes, asked: Mutex::new(0) });
            let held = |b: &Body| Body::held(Arc::new(Stubbed("trims", b.clone())));
            let (a, b) = (held(&floor), held(&wall));
            let _ = crate::result_versions::take_used();
            let (ta, tb) = crate::held_kernel::with(kernel.clone(), || mutual_trim(&a, &b, keep_a, keep_b, false))
                .unwrap_or_else(|e| panic!("takes {takes}: {e}"));
            assert!(crate::result_versions::take_used().has(crate::result_versions::Family::Split), "a mutual trim is a split, whoever makes it");
            assert_eq!(*kernel.asked.lock().unwrap(), 1, "takes: {takes}");
            let by = |x: &Body| x.held_body().map(|h| h.backend());
            assert_eq!(
                (by(&ta), by(&tb)),
                (takes.then_some(BackendId("trims")), takes.then_some(BackendId("trims"))),
                "held by the kernel that trimmed them"
            );
            assert_eq!((ta.record(), tb.record()), (want_a.record(), want_b.record()), "takes: {takes}");
            let made = |p: &Body| p.held_record_reads().is_some_and(|(made, _)| made);
            assert_eq!((made(&a), made(&b)), (!takes, !takes), "sheets' records made only when solidcore trims them");
        }
        let half = Seg2::Arc { center: Vec2::new(0.0, 1.0), radius: 5.0, start: 0.0, sweep: std::f64::consts::PI };
        // The plane's normal is −y, so −8…−2 along it is y = 8…2.
        let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let arch = solidcraft_kernel_solidcore::extrude_sheet(&xz, &[vec![half]], -8.0, -2.0).unwrap();
        let (under, top) = (TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, 6.0)));
        for (sides, ends) in [(ShortSides::Every, 2.0), (ShortSides::Nearest, 1.0)] {
            let kernel = Arc::new(Trims { takes: true, asked: Mutex::new(0) });
            let held = |b: &Body| Body::held(Arc::new(Stubbed("trims", b.clone())));
            let (a, b) = (held(&floor), held(&arch));
            let made = crate::held_kernel::with(kernel.clone(), || mutual_trim_noted(&a, &b, under, top, true, sides));
            let (_, kept, further) = made.unwrap_or_else(|e| panic!("{sides:?}: {e}"));
            assert_eq!(*kernel.asked.lock().unwrap(), 0, "{sides:?}: a trim that extends is not the kernel's");
            let want = 30.0 * (std::f64::consts::PI + ends * 0.2_f64.det_asin());
            let area = solidcraft_kernel_solidcore::measure(&kept).unwrap().area;
            assert!((area - want).abs() < 1e-6 * want, "{sides:?}: {area} against {want}");
            let told: Vec<bool> = further.iter().map(|side| side.left_short.is_none()).collect();
            assert_eq!(told, if sides == ShortSides::Every { vec![true] } else { vec![] }, "{sides:?}: {further:?}");
        }
    }

    /// How far a [`Shifted`] body's ids are from its record's indices.
    const SHIFT: u64 = 1000;

    /// A body a stub kernel holds whose ids are its record's indices moved up by [`SHIFT`] in
    /// its topology (faces, edges, vertices, wires): a router that asks it by record index
    /// instead of by the kernel's own ids names the wrong entities. It has no solidcore form.
    #[derive(Debug)]
    struct Shifted(&'static str, Body);

    impl solidcraft_kernel_api::HeldBody for Shifted {
        fn backend(&self) -> solidcraft_kernel_api::BackendId {
            solidcraft_kernel_api::BackendId(self.0)
        }
        fn export(&self) -> std::result::Result<solidcraft_kernel_api::Exported, solidcraft_kernel_api::BackendError> {
            Ok(solidcraft_kernel_api::Exported { record: self.1.record().clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<std::result::Result<solidcraft_kernel_api::HeldTopology, solidcraft_kernel_api::BackendError>> {
            use solidcraft_kernel_api::{HeldLoop, HeldShell};
            let mut t = solidcraft_kernel_api::topology::of_record(self.1.record());
            let up = |i: &mut u64| *i += SHIFT;
            for shell in t.regions.iter_mut().flat_map(|r| &mut r.shells) {
                match shell {
                    HeldShell::Faces { faces, wires } => {
                        faces.iter_mut().for_each(|(f, _)| up(f));
                        wires.iter_mut().for_each(up);
                    }
                    HeldShell::Wire { edges } => edges.iter_mut().for_each(up),
                    HeldShell::Vertex { vertex } => up(vertex),
                }
            }
            for f in &mut t.faces {
                up(&mut f.id);
                for l in &mut f.loops {
                    match l {
                        HeldLoop::Edges(edges) => edges.iter_mut().for_each(|(e, _)| up(e)),
                        HeldLoop::Vertex(v) => up(v),
                    }
                }
            }
            for e in &mut t.edges {
                up(&mut e.id);
                e.vertices.iter_mut().for_each(up);
            }
            Some(Ok(t))
        }
    }

    /// Faces picked by index on a body a kernel holds (a stub with no solidcore form, not the
    /// loopback, whose ids are not the record's indices) are offset into a surface by that
    /// kernel, asked with its own ids of the picked faces: the surface is held by it, is
    /// solidcore's, and no record of the body is made. A kernel that does not take it has
    /// solidcore offset them from the record: the same surface.
    #[test]
    fn a_registered_kernel_offsets_the_faces_it_holds_into_a_surface() {
        use solidcraft_kernel_api::{BackendError, BackendId, HeldBody, HeldKernel};
        use std::sync::{Arc, Mutex};
        const K: u64 = SHIFT;
        #[derive(Debug)]
        struct Offsets {
            takes: bool,
            asked: Mutex<Vec<u64>>,
        }
        impl HeldKernel for Offsets {
            fn backend(&self) -> BackendId {
                BackendId("offsets")
            }
            fn offset_surface(
                &self,
                body: &dyn HeldBody,
                faces: &[u64],
                distance: f64,
                tolerance: f64,
            ) -> Option<std::result::Result<Arc<dyn HeldBody>, BackendError>> {
                self.asked.lock().unwrap().extend_from_slice(faces);
                if !self.takes {
                    return None;
                }
                let own = &body.as_any().downcast_ref::<Shifted>().expect("its own body").1;
                let picked: Vec<usize> = faces.iter().map(|&id| usize::try_from(id - K).unwrap()).collect();
                let made = solidcraft_kernel_solidcore::surfaces::offset_faces(own, &picked, distance, tolerance);
                Some(made.map(|b| Arc::new(Stubbed("offsets", b)) as Arc<dyn HeldBody>).map_err(|e| BackendError::Invalid(e.to_string())))
            }
        }
        let solid = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let picked = [1, 4];
        let want = crate::surfaces::offset_faces(&solid, &picked, 2.0, 1e-7).unwrap();
        assert!(want.held_body().is_none() && want.face_count() == 2, "solidcore's own two-face surface with no kernel registered");
        for takes in [true, false] {
            let kernel = Arc::new(Offsets { takes, asked: Mutex::new(Vec::new()) });
            let held = Body::held(Arc::new(Shifted("offsets", solid.clone())));
            let got = crate::held_kernel::with(kernel.clone(), || crate::surfaces::offset_faces(&held, &picked, 2.0, 1e-7))
                .unwrap_or_else(|e| panic!("takes {takes}: {e}"));
            assert_eq!(*kernel.asked.lock().unwrap(), [1 + K, 4 + K], "asked in the kernel's own ids");
            assert_eq!(got.held_body().map(|h| h.backend()), takes.then_some(BackendId("offsets")), "held by the kernel that offset them");
            assert_eq!(got.record(), want.record(), "takes: {takes}");
            assert_eq!(held.held_record_reads().is_some_and(|(made, _)| made), !takes, "the body's record made only when solidcore offsets");
        }
    }

    /// Surface Offset with joined corners and Fair ask the kernel with its own ids of the picked
    /// faces, which are not the record's indices ([`Shifted`]), and a note on faces kept apart comes
    /// back in the body's own face and edge order. A note naming an edge the body doesn't have is an
    /// error, never a wrong number.
    #[test]
    fn a_registered_kernel_joins_and_fairs_faces_by_its_own_ids() {
        use solidcraft_kernel_api::op_values::{FairOptions, FairReport};
        use solidcraft_kernel_api::{BackendError, BackendId, HeldBody, HeldKeptApart, HeldKernel, OffsetCorners, OffsetKeptApart};
        use std::sync::{Arc, Mutex};
        type Made<T> = Option<std::result::Result<(Arc<dyn HeldBody>, T), BackendError>>;
        /// Gives each body back as it is, and says of an offset that it kept the faces apart at `edge`.
        #[derive(Debug)]
        struct Names {
            edge: u64,
            asked: Mutex<Vec<u64>>,
        }
        impl Names {
            fn same(&self, body: &dyn HeldBody, faces: Vec<u64>) -> Arc<dyn HeldBody> {
                *self.asked.lock().unwrap() = faces;
                Arc::new(Stubbed("names", body.as_any().downcast_ref::<Shifted>().expect("its own body").1.clone()))
            }
        }
        impl HeldKernel for Names {
            fn backend(&self) -> BackendId {
                BackendId("names")
            }
            fn offset_surface_joined(&self, body: &dyn HeldBody, faces: &[(u64, f64)], _: f64) -> Made<Vec<HeldKeptApart>> {
                assert!(faces.iter().all(|(_, distance)| *distance == 2.0), "{faces:?}");
                let faces: Vec<u64> = faces.iter().map(|(id, _)| *id).collect();
                let note = OffsetKeptApart {
                    faces: faces.clone(),
                    defect: OffsetKeptApart::JOIN_FAILED.to_owned(),
                    stage: None,
                    cause: Some("its own words".to_owned()),
                    unextended: None,
                    face: faces.last().copied(),
                    edge: Some(self.edge),
                };
                Some(Ok((self.same(body, faces), vec![note])))
            }
            fn fair_faces(&self, body: &dyn HeldBody, faces: &[u64], _: &FairOptions) -> Made<FairReport> {
                let report = FairReport { held_faces: 0, energy_before: 2.0, energy_after: 1.0, steps: 1, movement: 0.5, energy_trace: vec![1.0] };
                Some(Ok((self.same(body, faces.to_vec()), report)))
            }
        }
        let solid = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let held = Body::held(Arc::new(Shifted("names", solid)));
        let run = |edge: u64| {
            let kernel = Arc::new(Names { edge, asked: Mutex::new(Vec::new()) });
            crate::held_kernel::with(kernel.clone(), || {
                let offset = crate::offset_surface_with(&held, &[4, 1, 4], 2.0, 1e-3, OffsetCorners::Extended);
                assert_eq!(*kernel.asked.lock().unwrap(), [4 + SHIFT, 1 + SHIFT], "each face once, in the kernel's own ids");
                let (_, report) = crate::fair_faces(&held, &[5, 0], &FairOptions::default()).unwrap();
                assert_eq!(*kernel.asked.lock().unwrap(), [5 + SHIFT, SHIFT]);
                assert_eq!(report.movement, 0.5, "the kernel's own report");
                offset
            })
        };
        let (_, notes) = run(7 + SHIFT).unwrap();
        assert_eq!((notes.len(), &notes[0].faces, notes[0].face, notes[0].edge), (1, &vec![4, 1], Some(1), Some(7)));
        assert_eq!(notes[0].to_string(), "faces 4, 1 kept apart: the joined offset could not be made (its own words)");
        let unknown = run(7).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(unknown.contains("the kernel names names a face or an edge of an offset that its body doesn't have"), "{unknown:?}");
    }

    /// A clearance tool grown from a body a kernel holds (a stub with no solidcore form, not the
    /// loopback) is that kernel's, asked with the picks and numbers as given: held by it, the
    /// same record as solidcore's, and no record of the body made. A kernel that does not take
    /// it has solidcore grow it from the record: the same tool.
    #[test]
    fn a_registered_kernel_grows_a_clearance_tool_from_the_body_it_holds() {
        use solidcraft_kernel_api::{BackendError, BackendId, HeldBody, HeldKernel};
        use std::sync::{Arc, Mutex};
        type Asked = (Option<Vec<Vec3>>, f64, Option<f64>);
        #[derive(Debug)]
        struct Tools {
            takes: bool,
            asked: Mutex<Vec<Asked>>,
        }
        impl HeldKernel for Tools {
            fn backend(&self) -> BackendId {
                BackendId("tools")
            }
            fn offset_tool(
                &self,
                body: &dyn HeldBody,
                faces: Option<&[Vec3]>,
                distance: f64,
                round: Option<f64>,
            ) -> Option<std::result::Result<Arc<dyn HeldBody>, BackendError>> {
                self.asked.lock().unwrap().push((faces.map(<[Vec3]>::to_vec), distance, round));
                if !self.takes {
                    return None;
                }
                let own = &body.as_any().downcast_ref::<Stubbed>().expect("its own body").1;
                let made = solidcraft_kernel_solidcore::offset_tool(own, faces, distance, round);
                Some(made.map(|b| Arc::new(Stubbed("tools", b)) as Arc<dyn HeldBody>).map_err(|e| BackendError::Invalid(e.to_string())))
            }
        }
        let bar = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 10.0, 10.0)).unwrap();
        let picks = [Vec3::new(40.0, 5.0, 5.0)];
        let want = crate::offset_tool(&bar, Some(&picks), 1.5, None).unwrap();
        for takes in [true, false] {
            let kernel = Arc::new(Tools { takes, asked: Mutex::new(Vec::new()) });
            let held = Body::held(Arc::new(Stubbed("tools", bar.clone())));
            let got = crate::held_kernel::with(kernel.clone(), || crate::offset_tool(&held, Some(&picks), 1.5, None))
                .unwrap_or_else(|e| panic!("takes {takes}: {e}"));
            assert_eq!(*kernel.asked.lock().unwrap(), [(Some(picks.to_vec()), 1.5, None)], "takes: {takes}");
            assert_eq!(got.held_body().map(|h| h.backend()), takes.then_some(BackendId("tools")), "held by the kernel that grew it");
            assert_eq!(got.record(), want.record(), "takes: {takes}");
            assert_eq!(held.held_record_reads().is_some_and(|(made, _)| made), !takes, "the body's record made only when solidcore grows it");
        }
    }

    /// A surface a kernel holds (a stub with no solidcore form, not the loopback) split where
    /// another sheet it holds cuts it is split by that kernel: its parts, solidcore's pieces, and
    /// no record of either sheet made. A kernel that does not take it has solidcore split them
    /// from their records: the same pieces.
    #[test]
    fn a_registered_kernel_splits_the_surface_it_holds_where_a_sheet_cuts_it() {
        use solidcraft_kernel_api::{BackendError, BackendId, HeldBody, HeldKernel};
        use std::sync::{Arc, Mutex};
        type Parts = Option<Vec<Arc<dyn HeldBody>>>;
        #[derive(Debug)]
        struct Splits {
            takes: bool,
            asked: Mutex<usize>,
        }
        impl HeldKernel for Splits {
            fn backend(&self) -> BackendId {
                BackendId("splits")
            }
            fn split_sheet_where_it_cuts(&self, body: &dyn HeldBody, sheet: &dyn HeldBody) -> Option<std::result::Result<Parts, BackendError>> {
                *self.asked.lock().unwrap() += 1;
                if !self.takes {
                    return None;
                }
                let own = |h: &dyn HeldBody| h.as_any().downcast_ref::<Stubbed>().expect("its own sheet").1.clone();
                let made = solidcraft_kernel_solidcore::split_sheet_where_it_cuts(&own(body), &own(sheet));
                let held = |b: Body| Arc::new(Stubbed("splits", b)) as Arc<dyn HeldBody>;
                Some(made.map(|parts| parts.map(|p| p.into_iter().map(held).collect())).map_err(|e| BackendError::Invalid(e.to_string())))
            }
        }
        let rect = |plane: &Plane, [u0, v0, u1, v1]: [f64; 4]| {
            let outer = Loop2::polygon(&[Vec2::new(u0, v0), Vec2::new(u1, v0), Vec2::new(u1, v1), Vec2::new(u0, v1)]);
            solidcraft_kernel_solidcore::patch_region(plane, &Region2 { outer, holes: vec![] }).unwrap()
        };
        let floor = rect(&Plane::XY, [-10.0, 0.0, 10.0, 10.0]);
        let wall = rect(&Plane::YZ, [0.0, -10.0, 10.0, 10.0]);
        let want = crate::split_sheet_where_it_cuts(&floor, &wall).unwrap().expect("the wall cuts the floor");
        assert_eq!(want.len(), 2, "two halves of the floor");
        for takes in [true, false] {
            let kernel = Arc::new(Splits { takes, asked: Mutex::new(0) });
            let held = |b: &Body| Body::held(Arc::new(Stubbed("splits", b.clone())));
            let (a, b) = (held(&floor), held(&wall));
            let got = crate::held_kernel::with(kernel.clone(), || crate::split_sheet_where_it_cuts(&a, &b))
                .unwrap_or_else(|e| panic!("takes {takes}: {e}"))
                .expect("the wall cuts the floor");
            assert_eq!(*kernel.asked.lock().unwrap(), 1, "takes: {takes}");
            assert_eq!(got.len(), want.len());
            for (g, w) in got.iter().zip(&want) {
                assert_eq!(g.held_body().map(|h| h.backend()), takes.then_some(BackendId("splits")), "held by the kernel that split it");
                assert_eq!(g.record(), w.record(), "takes: {takes}");
            }
            let made = |p: &Body| p.held_record_reads().is_some_and(|(made, _)| made);
            assert_eq!((made(&a), made(&b)), (!takes, !takes), "the sheets' records made only when solidcore splits them");
        }
    }

    /// A face of a body a kernel holds (a [`Shifted`] stub, not the loopback: its ids are not
    /// the record's indices) is untrimmed by that kernel, asked with its own id of the face and
    /// the hole picks as given: the surface is held by it, is solidcore's, and no record of the
    /// body is made. A kernel that does not take it has solidcore untrim the face from the
    /// record: the same surface.
    #[test]
    fn a_registered_kernel_untrims_a_face_of_the_body_it_holds() {
        use solidcraft_kernel_api::{BackendError, BackendId, HeldBody, HeldKernel, UntrimHoles};
        use std::sync::{Arc, Mutex};
        type Asked = (u64, Option<Vec<Vec3>>, bool, bool);
        #[derive(Debug)]
        struct Untrims {
            takes: bool,
            asked: Mutex<Vec<Asked>>,
        }
        impl HeldKernel for Untrims {
            fn backend(&self) -> BackendId {
                BackendId("untrims")
            }
            fn untrim(
                &self,
                body: &dyn HeldBody,
                face: u64,
                holes: UntrimHoles<'_>,
                outer: bool,
                in_place: bool,
            ) -> Option<std::result::Result<Arc<dyn HeldBody>, BackendError>> {
                let picks = match holes {
                    UntrimHoles::All => None,
                    UntrimHoles::At(points) => Some(points.to_vec()),
                };
                self.asked.lock().unwrap().push((face, picks, outer, in_place));
                if !self.takes {
                    return None;
                }
                let own = &body.as_any().downcast_ref::<Shifted>().expect("its own body").1;
                let index = usize::try_from(face - SHIFT).unwrap();
                let made = solidcraft_kernel_solidcore::untrim(own, index, holes, outer, in_place);
                Some(made.map(|b| Arc::new(Stubbed("untrims", b)) as Arc<dyn HeldBody>).map_err(|e| BackendError::Invalid(e.to_string())))
            }
        }
        use cad_geom::prelude::*;
        // A 40 x 20 x 2 plate with three holes of radius 2 at x = 10, 20, 30 on y = 10.
        let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 20.0), Vec2::new(0.0, 20.0)]);
        let holes = [10.0, 20.0, 30.0].iter().map(|x| Loop2::circle(Vec2::new(*x, 10.0), 2.0).reversed()).collect();
        let plate = crate::extrude(&Plane::XY, &[Region2 { outer, holes }], 0.0, 2.0).unwrap().pop().unwrap();
        let top = plate.nearest_face(Vec3::new(5.0, 5.0, 2.0)).expect("the top face").1;
        let pick = [Vec3::new(22.0, 10.0, 2.0)];
        let want = crate::untrim(&plate, top, UntrimHoles::At(&pick), false, false).unwrap();
        assert!(want.held_body().is_none() && want.is_surface() && want.face_count() == 1, "solidcore's top face with one hole taken away");
        for takes in [true, false] {
            let kernel = Arc::new(Untrims { takes, asked: Mutex::new(Vec::new()) });
            let held = Body::held(Arc::new(Shifted("untrims", plate.clone())));
            let got = crate::held_kernel::with(kernel.clone(), || crate::untrim(&held, top, UntrimHoles::At(&pick), false, false))
                .unwrap_or_else(|e| panic!("takes {takes}: {e}"));
            let face = u64::try_from(top).unwrap() + SHIFT;
            assert_eq!(*kernel.asked.lock().unwrap(), [(face, Some(pick.to_vec()), false, false)], "asked with the kernel's own id");
            assert_eq!(got.held_body().map(|h| h.backend()), takes.then_some(BackendId("untrims")), "held by the kernel that untrimmed it");
            assert_eq!(got.record(), want.record(), "takes: {takes}");
            assert_eq!(held.held_record_reads().is_some_and(|(made, _)| made), !takes, "the body's record made only when solidcore untrims");
        }
    }
}
