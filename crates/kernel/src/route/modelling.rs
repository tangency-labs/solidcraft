//! The router's body-making operations ([`solidcraft_kernel_api::Modelling`]).

use solidcraft_kernel_api::{
    Axis2, BoolOp, ChamferSide, DraftCorner, ExtrudeSides, FilletTurn, FirstFace, Helix, OpKind, Primitive, RailFit, RevolveSides, Taper, TrimKeep,
};
use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::{PathSeg, PointPath, SplitTool, SweepControl};

use crate::Result;
use crate::body::Body;

/// The axis-aligned box between two opposite corners.
pub fn box_solid(a: Vec3, b: Vec3) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "box_solid");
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

/// The wedge of the axis-aligned box `size` from `corner`: its face at y = `size.y` spans x in
/// `top_x` and z in `top_z` (`[low, high]`, from `corner`; a span past the box flares the face),
/// of exact planes; checked as every step is.
pub fn wedge(corner: Vec3, size: Vec3, top_x: [f64; 2], top_z: [f64; 2]) -> Result<Body> {
    crate::validation::check_step("wedge", crate::build::wedge(corner, size, top_x, top_z)?)
}

fn primitive(p: &Primitive) -> Result<Body> {
    let what = OpKind::of_primitive(p).name();
    // A cylinder, sphere or torus is SolidCraft's own build: its checks (finite, within the
    // model's size, a ring torus), its history and the cylinder's construction sources, on scx.
    let body = match *p {
        Primitive::Box { a, b } => {
            crate::build::box_size_ok(a, b)?;
            with_box_sources(Body::held(super::held_kernel::run(what, |k| k.primitive(p))?), a, b)
        }
        Primitive::Cylinder { base, axis, radius, height } => crate::build::cylinder(base, axis, radius, height)?,
        Primitive::Sphere { center, radius } => crate::build::sphere(center, radius)?,
        Primitive::Torus { center, major, minor } => crate::build::torus(center, major, minor)?,
    };
    // Checked as every step is, as the evaluation's validation mode says.
    crate::validation::check_step(what, body)
}

/// The kernel's box from `a` to `b` with the construction sources SolidCraft gives a box's
/// faces, each found by the plane the kernel gives it (square to an axis, at one end
/// of the box); a box whose faces are not six such planes, one at each end of each axis, keeps none.
fn with_box_sources(body: Body, a: Vec3, b: Vec3) -> Body {
    use solidcraft_geom::prelude::*;
    let (lo, hi) = (a.min(b), a.max(b));
    // A box face lies square to the axis its plane does not run along, at the box's low or high
    // end of it.
    let role = |f: usize| {
        let p = body.planar_face(f)?;
        let along = |v: Vec3| [v.x, v.y, v.z];
        let (x, y, at) = (along(p.x), along(p.y), along(p.origin));
        let axis = (0..3).find(|&k| x[k] == 0.0 && y[k] == 0.0)?;
        let high = if at[axis] == along(hi)[axis] {
            true
        } else if at[axis] == along(lo)[axis] {
            false
        } else {
            return None;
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
            log::warn!("box: the kernel's faces are not a box's six planes; they have no construction sources");
            body
        }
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
    let made = held_make_each(OpKind::Extrude, |k| k.extrude(plane, regions, start, end, sides));
    made.map(|bodies| with_extrusion_sources(plane, regions, start, end, sides, bodies))
}

/// The kernel's extrusion of `regions` (one body per region, in their order), each body
/// with the construction sources SolidCraft gives an extrusion's faces, read from the
/// history the kernel gave ([`crate::sweeps::extrusion_sources`]). A body with no history,
/// or bodies that are not one per region, keep none (logged): sources are never guessed.
fn with_extrusion_sources(plane: &Plane, regions: &[Region2], start: f64, end: f64, sides: ExtrudeSides<'_>, bodies: Vec<Body>) -> Vec<Body> {
    let one_curve = match sides {
        ExtrudeSides::AsDrawn => None,
        ExtrudeSides::Whole(f) => Some(f),
    };
    let plans = match crate::build::extrusion_plans(plane, regions, start, end, one_curve, Ok) {
        Ok(plans) if plans.len() == bodies.len() => plans,
        Ok(plans) => {
            log::warn!("extrude: {} bodies for {} regions from the kernel; they have no construction sources", bodies.len(), plans.len());
            return bodies;
        }
        Err(e) => {
            log::warn!("extrude: the kernel's profiles do not plan ({e}); its bodies have no construction sources");
            return bodies;
        }
    };
    bodies
        .into_iter()
        .zip(plans)
        .map(|(body, x)| {
            let Some(history) = body.history() else { return body };
            match crate::sweeps::extrusion_sources(history, plane, &x.pieces, x.region, x.from, x.distance) {
                Ok(sources) => body.with_face_sources(Some(std::sync::Arc::new(sources))),
                Err(e) => {
                    log::warn!("extrude: the kernel's faces have no construction sources ({e})");
                    body
                }
            }
        })
        .collect()
}

/// The material of `regions` on `plane` (overlapping ones merged) extruded from `start` to `end`
/// along its normal, as one body.
pub fn extrude_planar_regions(plane: &Plane, regions: &[Region2], start: f64, end: f64) -> Result<Body> {
    // On scx, SolidCraft's own planar union and extrusion, which keeps the pieces' face sources.
    if super::held_kernel::active_backend().0 == crate::scx::NAME {
        return crate::prism::extrude_planar_regions(plane, regions, start, end);
    }
    held_make(OpKind::Extrude, |k| k.extrude_material(plane, regions, start, end))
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
    if scx_runs() {
        return crate::build::extrude_tapered_between(plane, region, from, to, foot, dir_sign, taper, corner);
    }
    let taper = Taper { from, to, foot, dir_sign, angle: taper, corner };
    held_make(OpKind::Extrude, |k| k.extrude_tapered(plane, region, &taper))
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

/// [`revolve_joining_arcs`] and [`revolve_whole_sides`] at once: contiguous pieces of one circle
/// joined, and each run of free-form segments that `one_curve` says are pieces of one curve turned
/// as that curve into one face. For the Revolve feature.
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
    crate::build::revolve_joining_arcs_and_curves(plane, regions, axis_origin, axis_dir, angle, one_curve)
}

fn revolved(plane: &Plane, regions: &[Region2], origin: Vec2, dir: Vec2, angle: f64, whole: bool, sides: RevolveSides<'_>) -> Result<Vec<Body>> {
    if scx_runs() {
        // SolidCraft's own revolution: it snaps profile corners within a hair of the axis onto it
        // (#17528) and names the faces after the drawn segments.
        return match sides {
            RevolveSides::AsDrawn if whole => crate::build::revolve_whole(plane, regions, origin, dir, angle),
            RevolveSides::AsDrawn => crate::build::revolve(plane, regions, origin, dir, angle),
            RevolveSides::JoinArcs => crate::build::revolve_joining_arcs(plane, regions, origin, dir, angle),
            RevolveSides::JoinFreeForm(one_curve) => crate::build::revolve_whole_sides(plane, regions, origin, dir, angle, one_curve),
            RevolveSides::JoinArcsAndFreeForm(one_curve) => {
                crate::build::revolve_joining_arcs_and_curves(plane, regions, origin, dir, angle, one_curve)
            }
        };
    }
    held_make_each(OpKind::Revolve, |k| k.revolve(plane, regions, Axis2 { origin, dir }, angle, whole, sides))
}

/// Boolean of two bodies. The result may be empty (`Ok(None)`) for a cut that removes
/// everything or an intersection of disjoint bodies. The result carries its exact history
/// ([`Body::history`]) over the operands `[a, b]` where the kernel reports it.
pub fn boolean(a: &Body, b: &Body, op: BoolOp) -> Result<Option<Body>> {
    or_cancelled("boolean", held_boolean(a, b, op))?.map(|made| crate::validation::check_step("boolean", made)).transpose()
}

/// `body` cut by `tools` one after the other: what each left, up to the first that left nothing
/// (`None`). Each cut is [`crate::boolean`]'s, so the answers are those of calling it for one tool at
/// a time.
///
/// # Errors
/// The first cut that fails.
pub fn cut_in_turn(body: &Body, tools: &[&Body]) -> Result<Vec<Option<Body>>> {
    let mut steps: Vec<Option<Body>> = Vec::with_capacity(tools.len());
    for tool in tools {
        let made = crate::boolean(steps.last().and_then(Option::as_ref).unwrap_or(body), tool, BoolOp::Cut)?;
        let emptied = made.is_none();
        steps.push(made);
        if emptied {
            break;
        }
    }
    Ok(steps)
}

/// `made`, checked as the evaluation's validation mode says ([`crate::validation::check_step`]).
fn checked(what: &str, made: Result<Body>) -> Result<Body> {
    or_cancelled(what, made).and_then(|b| crate::validation::check_step(what, b))
}

/// [`checked`] for a step that also says something of its inputs.
fn checked_with<T>(what: &str, made: Result<(Body, T)>) -> Result<(Body, T)> {
    let (b, extra) = or_cancelled(what, made)?;
    Ok((crate::validation::check_step(what, b)?, extra))
}

/// `made`, its failure said as a cancel where the work over this thread was stopped: whichever limit
/// of the step scx met then, it is no refusal of the shape.
fn or_cancelled<T>(what: &str, made: Result<T>) -> Result<T> {
    made.map_err(|e| if crate::watch::stopped() { crate::KernelError::Stopped(format!("{what} cancelled")) } else { e })
}

type Held = std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>;

/// The ids the kernel holding `body` gives its faces `faces` (SolidCraft's indices): for a body
/// scx holds, the indices themselves. `None` for a face it does not have, or a body of another
/// kernel (its ids are not known here).
fn held_face_ids(body: &Body, faces: &[usize]) -> Option<Vec<u64>> {
    scx_face_ids(body.held_body()?.as_any().downcast_ref::<crate::scx::ScxBody>()?, faces)
}

/// The scx ids of faces `faces` (indices) of `scx`; `None` when one is past its faces.
fn scx_face_ids(scx: &crate::scx::ScxBody, faces: &[usize]) -> Option<Vec<u64>> {
    let count = scx.ids().faces.len();
    faces.iter().map(|&f| (f < count).then_some(f as u64)).collect()
}
type Asked<T> = Option<std::result::Result<T, solidcraft_kernel_api::BackendError>>;

/// A body the active kernel ([`super::held_kernel`]) makes from profiles alone (a sweep, a
/// loft), held, with its history renumbered and checked over no operands.
fn held_make(op: OpKind, ask: impl FnOnce(&dyn solidcraft_kernel_api::HeldKernel) -> Asked<Held>) -> Result<Body> {
    super::held_kernel::run(op.name(), ask).and_then(made_from_nothing)
}

/// A body the active kernel made from no operands, held, with its history renumbered and
/// checked over none.
fn made_from_nothing(made: Held) -> Result<Body> {
    let result = Body::held(made);
    match result.kernel_history(Some(&[])) {
        Some(Ok(history)) => result.with_history(history, &[]),
        Some(Err(e)) => Err(e),
        None => Ok(result),
    }
}

/// [`held_make`] for an operation that makes several bodies (an extrusion of regions that stay
/// apart): each held, with its history renumbered and checked over no operands.
fn held_make_each(op: OpKind, ask: impl FnOnce(&dyn solidcraft_kernel_api::HeldKernel) -> Asked<Vec<Held>>) -> Result<Vec<Body>> {
    super::held_kernel::run(op.name(), ask).and_then(|made| made.into_iter().map(made_from_nothing).collect())
}

/// One operand as the kernel running an operation holds it: `h` is the held body to pass, and
/// [`On::ids`] names the operand's faces as that kernel does.
pub(crate) struct On<'a> {
    pub(crate) h: &'a dyn solidcraft_kernel_api::HeldBody,
    body: &'a Body,
    /// The scx form scx took the operand over to, when another kernel holds it.
    taken: Option<&'a crate::scx::ScxBody>,
}

impl On<'_> {
    /// The ids, in the running kernel's terms, of the operand's faces `faces` (SolidCraft's
    /// indices). `None` when a face has none.
    pub(crate) fn ids(&self, faces: &[usize]) -> Option<Vec<u64>> {
        match self.taken {
            None => held_face_ids(self.body, faces),
            // A taken-over operand's indices are its scx form's ([`Body::scx_held`]).
            Some(t) => scx_face_ids(t, faces),
        }
    }
}

/// An operand in scx's form: an scx body, or one taken over from the kernel holding it.
enum ScxForm<'a> {
    Own(&'a crate::scx::ScxBody),
    Taken(&'a crate::scx::ScxBody),
}

impl ScxForm<'_> {
    fn held(&self) -> &crate::scx::ScxBody {
        match self {
            ScxForm::Own(b) => b,
            ScxForm::Taken(t) => t,
        }
    }

    fn taken(&self) -> Option<&crate::scx::ScxBody> {
        match self {
            ScxForm::Own(_) => None,
            ScxForm::Taken(t) => Some(t),
        }
    }
}

/// `body` in scx's form for an operation the kernel holding it does not take: its own scx body,
/// else the scx form that kernel gives (a takeover). A kernel that gives none refuses the
/// operation (`BackendError::Unsupported`). The one place the router takes a body over to scx.
fn take_over_or_unsupported<'a>(body: &'a Body, what: &str) -> Result<ScxForm<'a>> {
    let h = body.held_body().ok_or_else(|| crate::KernelError::Failed(format!("{what}: a mesh body is not an operand of a B-rep operation")))?;
    if let Some(own) = h.as_any().downcast_ref::<crate::scx::ScxBody>() {
        return Ok(ScxForm::Own(own));
    }
    match body.handed_over(h) {
        Ok(t) => Ok(ScxForm::Taken(&t.body)),
        Err(solidcraft_kernel_api::BackendError::Unsupported(why)) => {
            Err(solidcraft_kernel_api::BackendError::Unsupported(format!("{what} on {}: {why}", h.backend())).into())
        }
        Err(e) => Err(e.into()),
    }
}

/// `op` on `bodies`: by the active kernel where it holds them all and takes the operation, else
/// on scx, any operand another kernel holds taken over by scx (its scx form, whose indices are
/// the operand's own, so the result's history needs no renaming). The result stays on scx.
fn run_on<T>(bodies: &[&Body], op: OpKind, ask: impl Fn(&dyn solidcraft_kernel_api::HeldKernel, &[On<'_>]) -> Asked<T>) -> Result<T> {
    let what = op.name();
    let kernel = super::held_kernel::active_kernel();
    let own: Option<Vec<On<'_>>> =
        bodies.iter().map(|b| b.held_body().filter(|h| h.backend() == kernel.backend()).map(|h| On { h, body: b, taken: None })).collect();
    if let Some(own) = &own
        && let Some(made) = super::held_kernel::run_with(&*kernel, what, |k| ask(k, own))
    {
        return made;
    }
    let forms = bodies.iter().map(|b| take_over_or_unsupported(b, what)).collect::<Result<Vec<_>>>()?;
    let ons: Vec<On<'_>> = forms.iter().zip(bodies).map(|(f, b)| On { h: f.held(), body: b, taken: f.taken() }).collect();
    super::held_kernel::run_with(&crate::scx::ScxKernel, what, |k| ask(k, &ons)).unwrap_or_else(|| {
        super::held_kernel::unported(&format!("{what}: scx does not take it"));
        Err(crate::KernelError::Failed(format!("unported (scx): {what}: scx does not take it")))
    })
}

/// `op` on `body` ([`run_on`]), held, with its history renumbered and checked over `[body]`.
fn held_one(body: &Body, op: OpKind, ask: impl Fn(&dyn solidcraft_kernel_api::HeldKernel, &On<'_>) -> Asked<Held>) -> Result<Body> {
    held_one_with(body, op, |k, h| ask(k, h).map(|r| r.map(|made| (made, ())))).map(|(b, ())| b)
}

/// [`held_one`] for an operation that also gives back what it says of its inputs (`T`: the
/// picks a fillet left out, say).
fn held_one_with<T>(body: &Body, op: OpKind, ask: impl Fn(&dyn solidcraft_kernel_api::HeldKernel, &On<'_>) -> Asked<(Held, T)>) -> Result<(Body, T)> {
    let (made, extra) = run_on(&[body], op, |k, on| match on {
        [o] => ask(k, o),
        _ => None,
    })?;
    made_from(made, body).map(|b| (b, extra))
}

/// A body the active kernel made from `body`, held, with its history renumbered and checked
/// over `[body]`, keeping the lines `body` was split along on purpose (main's #32572: a body
/// adopted from a held kernel's result keeps them, as the kernel's own operations do).
fn made_from(made: Held, body: &Body) -> Result<Body> {
    let result = Body::held(made);
    match result.kernel_history(Some(&[body])) {
        Some(Ok(history)) => result.with_history(history, &[body]),
        Some(Err(e)) => Err(e),
        None => Ok(result),
    }
    .map(|made| made.inherit_split_lines(&[body]))
}

/// [`held_one`] for an operation that makes several bodies of one (a split): each held, with its
/// history renumbered and checked over `[body]`.
fn held_parts(body: &Body, op: OpKind, ask: impl Fn(&dyn solidcraft_kernel_api::HeldKernel, &On<'_>) -> Asked<Vec<Held>>) -> Result<Vec<Body>> {
    let made = run_on(&[body], op, |k, on| match on {
        [o] => ask(k, o),
        _ => None,
    })?;
    made.into_iter().map(|m| made_from(m, body)).collect()
}

/// `tool` as the kernel holding `held` names it ([`solidcraft_kernel_api::HeldSplitTool`]):
/// `None` when it is a face of a body that kernel does not hold (the kernel cannot take it).
fn held_tool<'a>(tool: &'a SplitTool, held: &dyn solidcraft_kernel_api::HeldBody) -> Option<solidcraft_kernel_api::HeldSplitTool<'a>> {
    use solidcraft_kernel_api::HeldSplitTool;
    Some(match tool {
        SplitTool::Plane(p) => HeldSplitTool::Plane(*p),
        SplitTool::Face { body, face } => {
            let sheet = held_sheet(body, held)?;
            HeldSplitTool::Face { body: sheet, face: held_face_ids(body, &[*face])?.first().copied()? }
        }
        SplitTool::Curves { plane, curves, along, one_curve } => HeldSplitTool::Curves { plane: *plane, curves, along: *along, one_curve },
        SplitTool::Curves3d { wires } => HeldSplitTool::Curves3d { wires },
    })
}

/// `sheet` as the kernel holding `held` holds it; `None` when another kernel holds it.
fn held_sheet<'a>(sheet: &'a Body, held: &dyn solidcraft_kernel_api::HeldBody) -> Option<&'a dyn solidcraft_kernel_api::HeldBody> {
    sheet.held_body().filter(|s| s.backend() == held.backend())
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

/// The boolean of two bodies ([`run_on`]), held, with its history renumbered and checked over
/// `[a, b]`.
fn held_boolean(a: &Body, b: &Body, op: BoolOp) -> Result<Option<Body>> {
    let made = run_on(&[a, b], OpKind::Boolean, |k, on| match on {
        [x, y] => k.boolean(x.h, y.h, op),
        _ => None,
    })?;
    let Some(made) = made else { return Ok(None) };
    let body = Body::held(made);
    match body.kernel_history(Some(&[a, b])) {
        Some(Ok(history)) => body.with_history(history, &[a, b]),
        Some(Err(e)) => Err(e),
        None => Ok(body),
    }
    // #32572: the operands' split lines, as main's `made_of` keeps them.
    .map(|made| Some(made.inherit_split_lines(&[a, b])))
}

/// Constant-radius fillet of the edges nearest to the given points. A radius too large for the
/// faces around the edges is refused with [`crate::KernelError::TooLarge`] ([`crate::fillet_max`]
/// finds the largest that works).
pub fn fillet(body: &Body, edges: &[Vec3], radius: f64) -> Result<Body> {
    if held_by_scx(body) {
        return checked("fillet", crate::blend::fillet_turning(body, edges, radius, FilletTurn::Mitre));
    }
    checked("fillet", held_one(body, OpKind::Fillet, |k, o| k.fillet(o.h, edges, radius, FilletTurn::Mitre)))
}

/// [`fillet`], its rounds turning at side edges as `turn` says, with the picks whose edges are
/// gone: where some rounds overflow their faces those are built first, and a picked edge one of
/// them removes whole is not rounded; a single concave round running off the flat face it rolls
/// on carries that face on.
pub fn fillet_removing(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    if held_by_scx(body) {
        return checked_with("fillet", crate::blend::fillet_removing(body, edges, radius, turn));
    }
    checked_with("fillet", held_one_with(body, OpKind::Fillet, |k, o| k.fillet_removing(o.h, edges, radius, turn)))
}

/// The fillet of each edge at its own radius (`radii` in `edges`' order), in one blend.
pub fn fillet_each(body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<Body> {
    if held_by_scx(body) {
        return checked("fillet", crate::blend::fillet_each(body, edges, radii, turn));
    }
    checked("fillet", held_one(body, OpKind::Fillet, |k, o| k.fillet_each(o.h, edges, radii, turn)))
}

/// Constant-radius rounds set back from the corners at the vertices nearest each point by its
/// distance, with a patch between the rounds there.
pub fn fillet_setback(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    if held_by_scx(body) {
        return checked("fillet", crate::blend::fillet_setback(body, edges, radius, setbacks));
    }
    checked("fillet", held_one(body, OpKind::Fillet, |k, o| k.fillet_setback(o.h, edges, radius, setbacks)))
}

/// Constant-radius rounds whose corners take `corners`' styles, each corner at the vertex nearest
/// each of its points: set back with one smooth patch, the rolling ball's surface, or as each kind
/// of corner builds by default. `setbacks` set the corners at their vertices back by their
/// distances. A corner style is built by scx alone: a body another kernel holds takes
/// [`CornerStyle::Auto`](crate::CornerStyle::Auto) corners only.
pub fn fillet_cornered(
    body: &Body,
    edges: &[Vec3],
    radius: f64,
    setbacks: &[(Vec3, f64)],
    corners: &crate::CornerStyles,
    turn: crate::FilletTurn,
) -> Result<Body> {
    if held_by_scx(body) {
        return checked("fillet", crate::blend::fillet_cornered(body, edges, radius, setbacks, corners, turn));
    }
    if !corners.is_auto() {
        return Err(crate::KernelError::Invalid("fillet: a corner style other than Auto is built on an scx body only".into()));
    }
    if setbacks.is_empty() {
        return fillet_removing(body, edges, radius, turn).map(|(b, _)| b);
    }
    fillet_setback(body, edges, radius, setbacks)
}

/// [`chamfer`], and where a single concave chamfer runs off the flat face it rolls on, that face
/// carried on.
pub fn chamfer_carrying_face(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    if held_by_scx(body) {
        return checked("chamfer", crate::blend::chamfer_carrying_face(body, edges, distance));
    }
    checked("chamfer", held_one(body, OpKind::Chamfer, |k, o| k.chamfer_carrying_face(o.h, edges, distance)))
}

/// [`chamfer_sides`], carrying a flat face on as [`chamfer_carrying_face`], its first face the
/// one `first` says.
pub fn chamfer_sides_carrying_face(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, first: impl Into<FirstFace>) -> Result<Body> {
    let first = first.into();
    // Which surface a face was sewn from is in `body`'s history, which a body another kernel holds
    // need not have.
    if held_by_scx(body) || first.sewn_from.is_some() {
        return checked("chamfer", crate::blend::chamfer_sides_carrying_face(body, edges, d1, side, first));
    }
    checked("chamfer", held_one(body, OpKind::Chamfer, |k, o| k.chamfer_sides_carrying_face(o.h, edges, d1, side, first)))
}

/// An equal chamfer of the edges nearest to the given points.
pub fn chamfer(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    if held_by_scx(body) {
        return checked("chamfer", crate::blend::chamfer(body, edges, distance));
    }
    checked("chamfer", held_one(body, OpKind::Chamfer, |k, o| k.chamfer(o.h, edges, distance)))
}

/// A chamfer with different setbacks on the two faces of each edge: `d1` along the first face
/// (the one facing up most, the other with `flip`), the second side by distance or angle.
pub fn chamfer_sides(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, flip: bool) -> Result<Body> {
    if held_by_scx(body) {
        return checked("chamfer", crate::blend::chamfer_sides(body, edges, d1, side, flip));
    }
    checked("chamfer", held_one(body, OpKind::Chamfer, |k, o| k.chamfer_sides(o.h, edges, d1, side, flip)))
}

/// Whether scx holds `b` itself. Fillets, chamfers, face splits, trims, shell, thicken, offset
/// faces, transform face and draft on such a body run SolidCraft's own scx calls
/// (`crate::blend`, `crate::splitface`, `crate::surface_trim`, `crate::offset_backend` and
/// `crate::polyhedron`), which keep its carried-on rounds, refusal wording, faces a split
/// misses, split lines and shell sources. A body another kernel holds goes to that kernel
/// first, then is taken over by scx ([`run_on`]).
fn held_by_scx(b: &Body) -> bool {
    b.held_body().is_some_and(|h| h.as_any().downcast_ref::<crate::scx::ScxBody>().is_some())
}

/// Whether scx is the kernel on this thread. Revolves, tapered extrusions, sweeps, helical sweeps
/// and lofts to a point then run SolidCraft's own layer (`crate::build`, `crate::point_path`,
/// `crate::helix`), which checks the profile and names the faces after the drawn segments;
/// another kernel makes them itself.
fn scx_runs() -> bool {
    super::held_kernel::active_backend().0 == crate::scx::NAME
}

/// The body hollowed to `thickness`, open at the faces nearest `open`.
pub fn shell(b: &Body, open: &[Vec3], thickness: f64) -> Result<Body> {
    if held_by_scx(b) {
        return checked("shell", crate::polyhedron::shell(b, open, thickness));
    }
    checked("shell", held_one(b, OpKind::Shell, |k, o| k.shell(o.h, open, thickness)))
}

/// A sheet thickened to `thickness`, to both sides when `symmetric`: each sheet of the body on its
/// own, the walls joined, and none of it left out ([`crate::surfaces::thicken`]).
pub fn thicken(body: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
    if held_by_scx(body) {
        return checked("thicken", crate::surfaces::thicken(body, thickness, symmetric));
    }
    checked("thicken", held_one(body, OpKind::Thicken, |k, o| k.thicken(o.h, thickness, symmetric)))
}

/// [`thicken`] to the side `side` says, for a step saved before a closed sheet's thickness went by its
/// inside and outside (scx PF11450, behaviour decision 249).
pub fn thicken_to(body: &Body, thickness: f64, symmetric: bool, side: crate::ThickenSide) -> Result<Body> {
    checked("thicken", crate::surfaces::thicken_to(body, thickness, symmetric, side))
}

/// The faces nearest `at` moved `distance` along their normals.
pub fn offset_faces(b: &Body, at: &[Vec3], distance: f64) -> Result<Body> {
    if held_by_scx(b) {
        return checked("offset faces", crate::polyhedron::offset_faces(b, at, distance));
    }
    checked("offset faces", held_one(b, OpKind::OffsetFaces, |k, o| k.offset_faces(o.h, at, distance)))
}

/// [`offset_faces`] of the faces given by their numbers in `b`'s face order, for a body of several
/// solids that touch (main's #41893): where two of its faces lie on each other, a point names
/// either. `None` where the caller has to name them by points: a body another kernel holds, or
/// faces that can't be followed onto the healed body.
///
/// # Errors
/// A face number past the body's faces; scx's refusal (neighbours that cannot follow).
pub fn offset_faces_numbered(b: &Body, faces: &[usize], distance: f64) -> Result<Option<Body>> {
    if !scx_runs() {
        return Ok(None);
    }
    match crate::polyhedron::offset_faces_numbered(b, faces, distance)? {
        Some(moved) => checked("offset faces", Ok(moved)).map(Some),
        None => Ok(None),
    }
}

/// [`offset_faces`] for the Offset Face feature, which shows what the move used up as typed notes
/// ([`crate::take_feature_notes`]).
pub fn offset_faces_said(b: &Body, at: &[Vec3], distance: f64) -> Result<Body> {
    if held_by_scx(b) {
        return checked("offset faces", crate::polyhedron::offset_faces_said(b, at, distance));
    }
    offset_faces(b, at, distance)
}

/// Rotate one face's support about `axis` through `origin` by `angle` radians, then translate
/// it. The neighbouring faces extend or trim to meet it.
pub fn transform_face(b: &Body, at: Vec3, translate: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Result<Body> {
    if held_by_scx(b) {
        return transform_face_at(b, at, translate, origin, axis, angle, crate::AtPlate::UNSAID);
    }
    checked("transform face", held_one(b, OpKind::TransformFace, |k, o| k.transform_face(o.h, at, translate, origin, axis, angle)))
}

/// [`transform_face`] with what a block's top does where it is tilted below the face of the plate
/// the block stands on (scx PF11756, behaviour decision 248).
pub fn transform_face_at(b: &Body, at: Vec3, translate: Vec3, origin: Vec3, axis: Vec3, angle: f64, at_plate: crate::AtPlate) -> Result<Body> {
    let turn = crate::offset_backend::FaceTurn { translate, origin, axis, angle, at_plate };
    checked("transform face", crate::offset_backend::transform_face(b, at, turn))
}

/// Tilt the faces near `faces` by `angle` about their line on the neutral plane, so that they
/// lean in (positive angle) going along `pull`. The angle is measured from the pull direction.
pub fn draft(b: &Body, faces: &[Vec3], neutral: &Plane, pull: Vec3, angle: f64) -> Result<Body> {
    draft_from(b, faces, neutral, pull, angle, crate::DraftFrom::Pull)
}

/// [`draft`] with its angle measured from `from` (behaviour decision 262). Another kernel measures it
/// its own way.
pub fn draft_from(b: &Body, faces: &[Vec3], neutral: &Plane, pull: Vec3, angle: f64, from: crate::DraftFrom) -> Result<Body> {
    if held_by_scx(b) {
        return checked("draft", crate::polyhedron::draft(b, faces, neutral, pull, angle, from));
    }
    checked("draft", held_one(b, OpKind::Draft, |k, o| k.draft(o.h, faces, neutral, pull, angle)))
}

/// [`draft`] of the faces given by their numbers in `b`'s face order, as a feature that sorts
/// the faces itself has them (Parting Draft): the faces drafted are exactly these. Another
/// kernel takes faces by point only, so a body it holds is not drafted this way.
///
/// # Errors
/// A face number past the body's faces; the kernel's refusal (a face it cannot tilt); a body
/// another kernel holds (unported).
pub fn draft_faces(b: &Body, faces: &[usize], neutral: &Plane, pull: Vec3, angle: f64) -> Result<Body> {
    if held_by_scx(b) {
        return checked("draft", crate::polyhedron::draft_faces(b, faces, neutral, pull, angle));
    }
    Err(super::unported(crate::scx::gaps::Gap::Offsets, "a draft of faces by number on a body another kernel holds"))
}

/// Split the given faces (indices in `body`'s face order) where the tool meets them, with the
/// body face each face of the result came from (in face order). The solid is unchanged; the
/// result's history is over `[body]`.
pub fn split_faces_with_map(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>)> {
    if held_by_scx(body) {
        return crate::splitface::split_faces_with_map(body, faces, tool);
    }
    let made = held_one(body, OpKind::Split, |k, o| k.split_faces(o.h, &o.ids(faces)?, &held_tool(tool, o.h)?));
    made.and_then(|b| split_map(&b).map(|map| (b, map)))
}

/// [`split_faces_with_map`], except that a listed face the tool misses is left whole and named
/// in the third value instead of refusing the split; a tool that misses them all is refused. A
/// body a held kernel keeps is split as by [`split_faces_with_map`], every listed face or none.
pub fn split_faces_where_crossed(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>, Vec<usize>)> {
    if held_by_scx(body) {
        return crate::splitface::split_faces_where_crossed(body, faces, tool);
    }
    let made = held_one(body, OpKind::Split, |k, o| k.split_faces(o.h, &o.ids(faces)?, &held_tool(tool, o.h)?));
    made.and_then(|b| split_map(&b).map(|map| (b, map, Vec::new())))
}

/// [`split_faces_with_map`] without the map.
pub fn split_faces(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<Body> {
    split_faces_with_map(body, faces, tool).map(|(b, _)| b)
}

/// Split a body into the closed parts on either side of a tool, those on its back first; a body
/// the tool misses or only nicks comes back whole. Each part's history is over `[body]`.
pub fn split_body(body: &Body, tool: &SplitTool) -> Result<Vec<Body>> {
    held_parts(body, OpKind::Split, |k, o| k.split_body(o.h, &held_tool(tool, o.h)?))
}

/// Split a body with faces of another body exactly as they are, never extended: `faces` (in
/// `sheet`'s face order) and `face` are the tool, `face` gives the sides. Refused unless they cut
/// it into closed solids.
pub fn split_body_by_faces(body: &Body, sheet: &Body, face: usize, faces: &[usize]) -> Result<Vec<Body>> {
    held_parts(body, OpKind::Split, |k, o| {
        let ids = held_face_ids(sheet, faces)?;
        k.split_body_by_faces(o.h, held_sheet(sheet, o.h)?, held_face_ids(sheet, &[face])?.first().copied()?, &ids)
    })
}

/// Split a body with every face of the surface body `sheet` as it is, where that cuts it into
/// closed solids (`None` where it doesn't); `face` gives the sides.
pub fn split_body_by_sheet_where_it_cuts(body: &Body, sheet: &Body, face: usize) -> Result<Option<Vec<Body>>> {
    let made = run_on(&[body], OpKind::Split, |k, on| match on {
        [o] => k.split_body_by_sheet_where_it_cuts(o.h, held_sheet(sheet, o.h)?, held_face_ids(sheet, &[face])?.first().copied()?),
        _ => None,
    })?;
    made.map(|parts| parts.into_iter().map(|m| made_from(m, body)).collect()).transpose()
}

/// A surface body trimmed by a tool, keeping what `keep` says. Each kept face is the face it is
/// a piece of (its history is over `[body]`).
pub fn trim_keep(body: &Body, tool: &SplitTool, keep: TrimKeep) -> Result<Body> {
    if held_by_scx(body) {
        return crate::surface_trim::trim_keep(body, tool, keep);
    }
    held_one(body, OpKind::Split, |k, o| k.trim_keep(o.h, &held_tool(tool, o.h)?, keep))
}

/// Sweep a planar region along a chain of path segments, keeping the profile perpendicular to
/// the path; at sharp corners the walls meet in mitres.
pub fn sweep(plane: &Plane, region: &Region2, path: &[PathSeg]) -> Result<Body> {
    sweep_with(plane, region, path, &SweepControl::default())
}

/// [`sweep_with`] with each run of lines that carry on one another in a straight line one wall,
/// and each run of free-form segments that `one_curve` says are pieces of one curve swept as that
/// curve into one wall ([`crate::build::sweep_whole_sides`]).
///
/// # Errors
/// As [`sweep`]; unported for a run of one free-form curve.
pub fn sweep_whole_sides(
    plane: &Plane,
    region: &Region2,
    path: &[PathSeg],
    ctl: &SweepControl,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    crate::build::sweep_whole_sides(plane, region, path, ctl, one_curve)
}

/// [`sweep`] with sweep options. The default options are exactly [`sweep`]; a twist, an end
/// scale, guide rails or an orientation direction place the profile at stations along the path.
pub fn sweep_with(plane: &Plane, region: &Region2, path: &[PathSeg], ctl: &SweepControl) -> Result<Body> {
    if scx_runs() {
        return crate::build::sweep_with(plane, region, path, ctl);
    }
    let (path, options) = (crate::sweep_api::spans(path), crate::sweep_api::options(ctl));
    held_make(OpKind::Sweep, |k| k.sweep(plane, region, &path, &options))
}

/// Sweep a planar region along a path through 3D sketch curves: its splines exactly, its
/// polylines as lines.
pub fn sweep_point_path_with(plane: &Plane, region: &Region2, path: &PointPath, ctl: &SweepControl) -> Result<Body> {
    if scx_runs() {
        return crate::point_path::sweep_point_path_with(plane, region, path, ctl);
    }
    let (path, options) = (crate::sweep_api::point_path(path), crate::sweep_api::options(ctl));
    super::held_kernel::run(OpKind::Sweep.name(), |_| Some(crate::scx::ops::sweep::sweep_points(plane, region, &path, &options)))
        .and_then(made_from_nothing)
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
    if scx_runs() {
        let h = helix;
        return match h.law {
            None => crate::helix::sweep_helix(plane, region, h.origin, h.axis, h.pitch, h.turns),
            Some(law) => crate::helix::sweep_helix_radial(plane, region, h.origin, h.axis, h.pitch, h.turns, law, h.continuous_flanks),
        };
    }
    held_make(OpKind::Sweep, |k| k.sweep_helix(plane, region, helix))
}

/// A solid through closed planar sections in order.
pub fn loft(sections: &[(Plane, Loop2)]) -> Result<Body> {
    loft_with_rails(sections, &[], RailFit::Scale)
}

/// [`loft`] following 1…16 guide rails (polylines from the first section to the last, through
/// every section's curve), `fit` saying how they reshape the sections between. Without rails,
/// the plain loft.
pub fn loft_with_rails(sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    if scx_runs() {
        return crate::build::loft_with_rails(sections, rails, fit);
    }
    held_make(OpKind::Loft, |k| k.loft(sections, rails, fit))
}

/// A loft through regions with matching hole counts: hole walls are built alongside the outline
/// and share the end caps.
pub fn loft_regions(sections: &[(Plane, Region2)]) -> Result<Body> {
    if scx_runs() {
        return crate::build::loft_regions(sections);
    }
    held_make(OpKind::Loft, |k| k.loft_regions(sections))
}

/// [`loft_regions`] where the pieces of one drawn curve are one curve for the loft (#17014),
/// `joins` as [`crate::build::LoftJoins`] says (scx's `Section::with_joins`).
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
/// come from the drawn curve of the segment before them. `ring`: a surface loft with both ends g0,
/// which takes closed sections in one plane where the loft itself does.
pub fn loft_shown(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    shape: &crate::LoftShape,
    ring: bool,
) -> Result<Vec<crate::LoftShown>> {
    crate::surfaces::loft_shown(sections, joins, rails, shape, ring)
}

/// A solid from a planar loop of straight segments to an apex point off its plane (a pyramid).
pub fn loft_to_point(plane: &Plane, lp: &Loop2, apex: Vec3) -> Result<Body> {
    loft_to_point_with_rails(plane, lp, apex, &[], RailFit::Scale)
}

/// [`loft_to_point`] with a tangent tip: the solid closes in a dome instead of a point, its walls
/// reaching the apex tangent to the plane through it parallel to `plane`.
pub fn loft_to_point_tangent(plane: &Plane, lp: &Loop2, apex: Vec3) -> Result<Body> {
    if scx_runs() {
        return crate::helix::loft_to_point_tangent(plane, lp, apex);
    }
    held_make(OpKind::Loft, |k| k.loft_to_point_tangent(plane, lp, apex))
}

/// [`loft_to_point`] following one or two guide `rails` (polylines from the loop to the apex),
/// `fit` saying how they reshape the section on the way. Without rails, the plain loft to a point.
pub fn loft_to_point_with_rails(plane: &Plane, lp: &Loop2, apex: Vec3, rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    if scx_runs() {
        return crate::helix::loft_to_point_with_rails(plane, lp, apex, rails, fit);
    }
    held_make(OpKind::Loft, |k| k.loft_to_point(plane, lp, apex, rails, fit))
}

/// Everything `b` passes through as `motion` carries it (its swept volume): scx's
/// ([`crate::swept_volume::swept_volume`]).
pub fn swept_volume(b: &Body, motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Body> {
    crate::swept_volume::swept_volume(b, motion)
}
