//! The steps of a concave blend carried on past the face it rolls on, for an application whose
//! blend refuses it there: the slab that carries a flat face on ([`carry_on`], measured by
//! [`super::carried_faces`]) or the walls carried on past their rims ([`fill_past_rim`], measured
//! by [`super::fill_past_rim_ordered`]), the blend on that body, and what it adds kept within the
//! face's outline (or inside the outside surface) and joined to the body.
//!
//! The application supplies the operations on its own bodies ([`CarryOnOps`]: its booleans,
//! prisms, thickening, measures and checks, each recording its history as it does) and the blend
//! itself; this module holds the order of the steps and what each keeps. It computes no
//! geometry of its own.

use cad_geom::Aabb3;
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

use super::{CarriedFace, FillPastRim, RimBound, WallTop};

/// A boolean of [`CarryOnOps::boolean`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarryOnBool {
    /// The union of the two bodies.
    Union,
    /// The first body less the second.
    Cut,
    /// What lies in both bodies.
    Intersect,
}

/// The operations [`carry_on`] and [`fill_past_rim`] run on an application's bodies. `body` in
/// each step is the body the blend was asked on.
pub trait CarryOnOps {
    /// The application's body.
    type Body;
    /// The application's error.
    type Error;
    /// The solids `regions` in `plane` sweep from `from` to `to` along its normal.
    ///
    /// # Errors
    /// The application's.
    fn extrude(
        &self,
        plane: &Plane,
        regions: &[Region2],
        from: f64,
        to: f64,
    ) -> Result<Vec<Self::Body>, Self::Error>;
    /// The cylinder of `radius` on the circle at `base` square to `axis`, `height` along it.
    ///
    /// # Errors
    /// The application's.
    fn cylinder(
        &self,
        base: Vec3,
        axis: Vec3,
        radius: f64,
        height: f64,
    ) -> Result<Self::Body, Self::Error>;
    /// The box with corners `min` and `max`.
    ///
    /// # Errors
    /// The application's.
    fn box_solid(&self, min: Vec3, max: Vec3) -> Result<Self::Body, Self::Error>;
    /// The boolean `op` of `a` and `b`: `None` where it leaves nothing.
    ///
    /// # Errors
    /// The application's.
    fn boolean(
        &self,
        a: &Self::Body,
        b: &Self::Body,
        op: CarryOnBool,
    ) -> Result<Option<Self::Body>, Self::Error>;
    /// The sheet of the asked body's face `face`.
    ///
    /// # Errors
    /// The application's.
    fn face_sheet(&self, face: usize) -> Result<Self::Body, Self::Error>;
    /// One sheet of the asked body's faces `faces`.
    ///
    /// # Errors
    /// The application's.
    fn faces_sheet(&self, faces: &[usize]) -> Result<Self::Body, Self::Error>;
    /// `sheet` thickened by `thickness` to both sides.
    ///
    /// # Errors
    /// The application's.
    fn thicken_both_sides(
        &self,
        sheet: &Self::Body,
        thickness: f64,
    ) -> Result<Self::Body, Self::Error>;
    /// `b`'s exact box.
    ///
    /// # Errors
    /// The application's.
    fn exact_bounds(&self, b: &Self::Body) -> Result<Aabb3, Self::Error>;
    /// `b`'s volume.
    ///
    /// # Errors
    /// The application's.
    fn volume(&self, b: &Self::Body) -> Result<f64, Self::Error>;
    /// `b` where the blend leaves the solid closed, else the application's refusal.
    ///
    /// # Errors
    /// The application's.
    fn closed(&self, b: Self::Body) -> Result<Self::Body, Self::Error>;
    /// Whether `rounded` (the blend of `carried`, the asked body with `face` carried on) rolled
    /// off the edge's other face onto a sharp edge of it.
    ///
    /// # Errors
    /// The application's.
    fn rolled_off_other_face(
        &self,
        face: &CarriedFace,
        carried: &Self::Body,
        rounded: &Self::Body,
    ) -> Result<bool, Self::Error>;
    /// Whether `face` survives in `joined`, by its history where `history` holds, else by where
    /// it lies.
    ///
    /// # Errors
    /// The application's.
    fn carried_face_survives(
        &self,
        face: &CarriedFace,
        joined: &Self::Body,
        history: bool,
    ) -> Result<bool, Self::Error>;
}

/// Why a step of [`carry_on`] or [`fill_past_rim`] failed.
#[derive(Debug)]
pub enum StepCause<E> {
    /// The application's operation failed.
    Failed(E),
    /// The application's operation gave no body.
    Nothing,
    /// The kernel refused the step's measure.
    Kernel(crate::Error),
    /// The result has no more material than the asked body.
    AddsNone,
}

/// A step of [`carry_on`] or [`fill_past_rim`] that failed: what the step does, and why.
#[derive(Debug)]
pub struct StepFailure<E> {
    /// What the step does, as words that follow "failed".
    pub what: &'static str,
    /// Why it failed.
    pub cause: StepCause<E>,
}

fn failed<E>(what: &'static str) -> impl FnOnce(E) -> StepFailure<E> {
    move |e| StepFailure {
        what,
        cause: StepCause::Failed(e),
    }
}

fn nothing<E>(what: &'static str) -> impl FnOnce() -> StepFailure<E> {
    move || StepFailure {
        what,
        cause: StepCause::Nothing,
    }
}

/// A blend carried on past its flat face: the body, and whether its history runs through the
/// steps (`false` where the fallback route built it, whose history is not composed).
#[derive(Debug)]
pub struct Carried<B> {
    /// The asked body with what the blend adds joined to it.
    pub body: B,
    /// Whether `body`'s history is the steps' own.
    pub history: bool,
}

fn polygon(outline: &[[f64; 2]]) -> Loop2 {
    let points: Vec<Vec2> = outline.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    Loop2::polygon(&points)
}

fn v(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// `rounded` (the blend of `body` with `slab` joined to it) less what lies outside `body`, `slab`
/// and `keep` within `block` (the added material's box, the room larger each way):
/// `body` joined to the added material within `keep`, without taking that material on its own.
/// `None` where a step fails.
fn blended_within<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    slab: &O::Body,
    rounded: &O::Body,
    keep: &O::Body,
    block: [[f64; 3]; 2],
) -> Option<O::Body> {
    let block = ops.box_solid(v(block[0]), v(block[1])).ok()?;
    let outside = ops.boolean(&block, keep, CarryOnBool::Cut).ok()??;
    let waste = ops.boolean(&outside, slab, CarryOnBool::Union).ok()??;
    let waste = ops.boolean(&waste, body, CarryOnBool::Cut).ok()??;
    ops.boolean(rounded, &waste, CarryOnBool::Cut).ok()?
}

/// Whether the material `added` to the body reaches behind `c`'s other face, where a blend adds none
/// ([`CarriedFace::behind_other`]): the slab cut a bore through that face in two, and the blend
/// filled the end past the slab as a pocket. `false` where the other face is no plane, or where a
/// step fails.
fn fills_behind_other<O: CarryOnOps>(ops: &O, c: &CarriedFace, added: &O::Body, room: f64) -> bool {
    let Some(behind) = c.behind_other(room) else {
        return false;
    };
    let plane = Plane {
        origin: v(c.origin),
        x: Vec3::new(behind.x.x, behind.x.y, behind.x.z),
        y: Vec3::new(behind.y.x, behind.y.y, behind.y.z),
    };
    let region = Region2 {
        outer: polygon(&behind.outline),
        holes: vec![],
    };
    let [from, to] = behind.along;
    let Ok(space) = ops.extrude(&plane, &[region], from, to) else {
        return false;
    };
    space
        .iter()
        .any(|s| matches!(ops.boolean(added, s, CarryOnBool::Intersect), Ok(Some(_))))
}

/// A concave blend on one straight edge whose contact line runs off the flat face it rolls on,
/// built with that face carried on, for each of `found` (the edge's carried faces, as
/// [`super::carried_faces`] gives them) in turn until one builds: `blend` of the edge on `body`
/// with the face carried on as a slab, and of the material that adds, what stands over the
/// face's outline (its sheet thickened along its normal) and what stands past the edge's line (a
/// box on the other face's side of it), joined to `body`. The prism and the box reach as far from
/// the plane, and the box from the edge's line, as the added material's exact box is across, and
/// a margin more (`size`, the body's size, sets it): that material touches the edge, so none of
/// it stands further off. Where cutting the added material at the outline or joining it back to
/// `body` fails (the contact line runs only just past it, thinner than the boolean's tolerance,
/// or the clipped wedge meets `body` along a grazing seam), the blended body less what lies
/// outside the body, the slab and the kept region, with no composed history; where that fails
/// too, the first route's failure.
///
/// A face whose blend fails with the face carried on, that rolls off the other face and
/// loses the carried face, or whose blend adds material behind the other face
/// ([`fills_behind_other`]), gives way to the next. `Ok(None)` where no face builds and none
/// failed at a later step.
///
/// # Errors
/// The first face's failed step, where every face failed and one did so at a later step.
pub fn carry_on<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    found: &[CarriedFace],
    size: f64,
    blend: impl Fn(&O::Body) -> Result<O::Body, O::Error>,
) -> Result<Option<Carried<O::Body>>, StepFailure<O::Error>> {
    // `Err(None)`: the face does not apply.
    let carry = |c: &CarriedFace| -> Result<Carried<O::Body>, Option<StepFailure<O::Error>>> {
        let plane = Plane {
            origin: v(c.origin),
            x: v(c.along),
            y: v(c.across),
        };
        let what = "building the slab that carries the face on";
        let slab = ops
            .extrude(
                &plane,
                &[Region2 {
                    outer: polygon(&c.outline),
                    holes: vec![],
                }],
                c.depth[0],
                c.depth[1],
            )
            .map_err(failed(what))?;
        let slab = slab.into_iter().next().ok_or_else(nothing(what))?;
        let what = "joining the slab to the body";
        let carried = ops
            .boolean(body, &slab, CarryOnBool::Union)
            .map_err(failed(what))?
            .ok_or_else(nothing(what))?;
        let rounded = blend(&carried).map_err(|_| None)?;
        let rolled_onto_other = ops
            .rolled_off_other_face(c, &carried, &rounded)
            .map_err(failed("checking the rolled face"))?;
        let what = "cutting the carried-on body from the blended one";
        let fill = ops
            .boolean(&rounded, &carried, CarryOnBool::Cut)
            .map_err(failed(what))?
            .ok_or_else(nothing(what))?;
        let sheet = ops
            .face_sheet(c.face)
            .map_err(failed("taking the flat face's sheet"))?;
        // The fill touches the edge, so it stands no further off the face's plane or the edge's
        // line than its own box is across.
        let bounds = ops
            .exact_bounds(&fill)
            .map_err(failed("measuring the added material's box"))?;
        let room = solidcore::blend::carried_face::keep_room(
            [bounds.min.x, bounds.min.y, bounds.min.z],
            [bounds.max.x, bounds.max.y, bounds.max.z],
            size,
        );
        let prism = ops
            .thicken_both_sides(&sheet, room.thickness)
            .map_err(failed("thickening the flat face's sheet"))?;
        // Past the edge's line the fill stands over the other face, not over the flat face's
        // outline, and is kept whole: between the slab's two ends, as far as the slab reaches.
        let what = "building the box past the edge's line";
        let beyond = c.past_edge(room.room).map_err(|e| StepFailure {
            what,
            cause: StepCause::Kernel(e),
        })?;
        let beyond = ops
            .extrude(
                &plane,
                &[Region2 {
                    outer: polygon(&beyond),
                    holes: vec![],
                }],
                room.below,
                room.room,
            )
            .map_err(failed(what))?;
        let beyond = beyond.into_iter().next().ok_or_else(nothing(what))?;
        let what = "joining the face's prism and the box past the edge's line";
        let keep = ops
            .boolean(&prism, &beyond, CarryOnBool::Union)
            .map_err(failed(what))?
            .ok_or_else(nothing(what))?;
        let joined_direct = ops
            .boolean(&fill, &keep, CarryOnBool::Intersect)
            .map_err(failed(
                "keeping the added material within the face's outline",
            ))
            .and_then(|k| {
                k.ok_or_else(nothing(
                    "keeping the added material within the face's outline",
                ))
            })
            .and_then(|kept| {
                let what = "joining the added material to the body";
                let joined = ops
                    .boolean(body, &kept, CarryOnBool::Union)
                    .map_err(failed(what))?
                    .ok_or_else(nothing(what))?;
                Ok((joined, kept))
            });
        let (joined, added, history) = match joined_direct {
            Ok((joined, kept)) => (joined, Some(kept), true),
            Err(first) => {
                let joined =
                    blended_within(ops, body, &slab, &rounded, &keep, room.block).ok_or(first)?;
                let added = ops.boolean(&joined, body, CarryOnBool::Cut).ok().flatten();
                (joined, added, false)
            }
        };
        if added.is_some_and(|added| fills_behind_other(ops, c, &added, room.room)) {
            return Err(None);
        }
        let joined = ops
            .closed(joined)
            .map_err(failed("checking that the result is closed"))?;
        if rolled_onto_other
            && !ops
                .carried_face_survives(c, &joined, history)
                .map_err(failed("checking the carried face"))?
        {
            return Err(None);
        }
        let what = "measuring the result";
        if ops.volume(&joined).map_err(failed(what))? > ops.volume(body).map_err(failed(what))? {
            Ok(Carried {
                body: joined,
                history,
            })
        } else {
            Err(Some(StepFailure {
                what: "checking that the result adds material",
                cause: StepCause::AddsNone,
            }))
        }
    };
    let mut first = None;
    for c in found {
        match carry(c) {
            Ok(b) => return Ok(Some(b)),
            Err(None) => {}
            Err(Some(f)) => {
                first.get_or_insert(f);
            }
        }
    }
    first.map_or(Ok(None), Err)
}

/// A round of one straight concave edge whose contact line runs past the far edge of `wall`, a
/// flat face of the edge lower than that line, with a flat face, the wall's top, past that edge:
/// the round tangent to both faces, as if the wall went on. `top` is the plane the wall's top
/// grows in to meet the round. `blend` of the edge on `body` with
/// the wall carried on past its `top` as a slab (between the slab's ends, above the top's plane
/// from half way up the wall to `reach` past the far edge, and `reach` deep behind the wall's
/// plane), and of that, what lies between the slab's ends, within `reach` of the edge's line and
/// of the wall's plane and below the top's plane: `body` there and what the round adds. The slab
/// lies above the top's plane, so none of it is kept. `reach` is past the round's contact lines,
/// so what the round adds lies within it; `body` is any part of the body the application asked
/// for that holds all the round reaches (or all of it): joined to that body, this adds the round,
/// as far as the wall's top. `Ok(None)` where the blend fails on the body with the wall carried
/// on, or rolls off the other face.
///
/// # Errors
/// A `top` whose far edge is not finite or not on the wall's side of the edge's line, a `reach`
/// not finite and positive; the step that failed after the blend built.
#[allow(
    clippy::float_arithmetic,
    reason = "region bounds `reach` past the top and the edge: bounds ops chooses, not geometry"
)]
pub fn carried_wall_fill<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    wall: &CarriedFace,
    top: &WallTop,
    reach: f64,
    blend: impl Fn(&O::Body) -> Result<O::Body, O::Error>,
) -> Result<Option<O::Body>, StepFailure<O::Error>> {
    let far_edge = top.across;
    let on_the_wall =
        (far_edge < 0.0 && wall.other_side > 0.0) || (far_edge > 0.0 && wall.other_side < 0.0);
    if !(far_edge.is_finite() && on_the_wall && reach.is_finite() && reach > 0.0) {
        return Err(StepFailure {
            what: "measuring the wall's top",
            cause: StepCause::Kernel(crate::Error::Argument),
        });
    }
    let plane = Plane {
        origin: v(wall.origin),
        x: v(wall.along),
        y: v(wall.across),
    };
    let prism = |what: &'static str,
                 plane: &Plane,
                 outline: &[[f64; 2]; 4],
                 [from, to]: [f64; 2]|
     -> Result<O::Body, StepFailure<O::Error>> {
        let region = Region2 {
            outer: polygon(outline),
            holes: vec![],
        };
        ops.extrude(plane, &[region], from, to)
            .map_err(failed(what))?
            .into_iter()
            .next()
            .ok_or_else(nothing(what))
    };
    let top_frame = Plane {
        origin: plane.origin + plane.y * far_edge,
        x: v(top.x),
        y: v(top.y),
    };
    let far = 4.0 * reach;
    let below = [[-far, -far], [far, -far], [far, 0.0], [-far, 0.0]];
    let what = "building the region below the wall's top";
    let below_top = prism(what, &top_frame, &below, [-far, wall.length + far])?;
    let what = "building the slab that carries the wall on";
    let half_way = 0.5 * far_edge;
    let past_top = far_edge - wall.other_side * reach;
    let outline = wall.band(half_way.min(past_top), half_way.max(past_top));
    let slab = ops
        .boolean(
            &prism(what, &plane, &outline, [-reach, 0.0])?,
            &below_top,
            CarryOnBool::Cut,
        )
        .map_err(failed(what))?
        .ok_or_else(nothing(what))?;
    let what = "joining the slab to the body";
    let carried = ops
        .boolean(body, &slab, CarryOnBool::Union)
        .map_err(failed(what))?
        .ok_or_else(nothing(what))?;
    let Ok(rounded) = blend(&carried) else {
        return Ok(None);
    };
    if ops
        .rolled_off_other_face(wall, &carried, &rounded)
        .map_err(failed("checking the rolled face"))?
    {
        return Ok(None);
    }
    let what = "building the region below the wall's top";
    let outline = wall.band(-reach, reach);
    let keep = ops
        .boolean(
            &prism(what, &plane, &outline, [-reach, reach])?,
            &below_top,
            CarryOnBool::Intersect,
        )
        .map_err(failed(what))?
        .ok_or_else(nothing(what))?;
    let what = "keeping the blended body below the wall's top";
    ops.boolean(&rounded, &keep, CarryOnBool::Intersect)
        .map_err(failed(what))?
        .ok_or_else(nothing(what))
        .map(Some)
}

/// A concave blend of a closed loop of edges round a boss's foot whose contact line runs off the
/// flat face it rolls on, built with that face carried on (`plan`, as
/// [`super::carried_loop_ordered`] measures it): `blend` of the loop on `body` with the face
/// carried on as a slab behind its plane, and of the material that adds, what stands over the
/// plane's faces (their sheet thickened along the normal) joined to `body`. The prism reaches as
/// far from the plane as the added material's exact box is across, and a margin more (`size`,
/// the body's size, sets it): that material touches the loop, so none of it stands further off.
/// `Ok(None)` where the blend fails with the face carried on too, or where the result adds no
/// material.
///
/// # Errors
/// The step that failed after the blend built.
pub fn carry_on_loop<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    plan: &super::CarriedLoop,
    size: f64,
    blend: impl Fn(&O::Body) -> Result<O::Body, O::Error>,
) -> Result<Option<O::Body>, StepFailure<O::Error>> {
    let plane = Plane {
        origin: v(plan.origin),
        x: v(plan.x),
        y: v(plan.y),
    };
    let what = "building the slab that carries the face on";
    let slab = ops
        .extrude(
            &plane,
            &[Region2 {
                outer: polygon(&plan.outline),
                holes: vec![],
            }],
            plan.depth[0],
            plan.depth[1],
        )
        .map_err(failed(what))?;
    let slab = slab.into_iter().next().ok_or_else(nothing(what))?;
    let what = "joining the slab to the body";
    let carried = ops
        .boolean(body, &slab, CarryOnBool::Union)
        .map_err(failed(what))?
        .ok_or_else(nothing(what))?;
    let Ok(rounded) = blend(&carried) else {
        return Ok(None);
    };
    let what = "cutting the carried-on body from the blended one";
    let fill = ops
        .boolean(&rounded, &carried, CarryOnBool::Cut)
        .map_err(failed(what))?
        .ok_or_else(nothing(what))?;
    let sheet = ops
        .faces_sheet(&plan.faces)
        .map_err(failed("taking the flat faces' sheet"))?;
    let bounds = ops
        .exact_bounds(&fill)
        .map_err(failed("measuring the added material's box"))?;
    let room = solidcore::blend::carried_face::keep_room(
        [bounds.min.x, bounds.min.y, bounds.min.z],
        [bounds.max.x, bounds.max.y, bounds.max.z],
        size,
    );
    let prism = ops
        .thicken_both_sides(&sheet, room.thickness)
        .map_err(failed("thickening the flat faces' sheet"))?;
    let what = "keeping the added material over the flat faces";
    let kept = ops
        .boolean(&fill, &prism, CarryOnBool::Intersect)
        .map_err(failed(what))?
        .ok_or_else(nothing(what))?;
    let what = "joining the added material to the body";
    let joined = ops
        .boolean(body, &kept, CarryOnBool::Union)
        .map_err(failed(what))?
        .ok_or_else(nothing(what))?;
    let joined = ops
        .closed(joined)
        .map_err(failed("checking that the result is closed"))?;
    let what = "measuring the result";
    if ops.volume(&joined).map_err(failed(what))? > ops.volume(body).map_err(failed(what))? {
        Ok(Some(joined))
    } else {
        Ok(None)
    }
}

/// A concave chamfer whose leg along the walls would stand proud of the outside surface past
/// the walls' rims, built with the walls carried on (`plan`, as
/// [`super::fill_past_rim_ordered`] measures it): the groove filled, the box past the outside
/// surface (cut back to any plane the floor meets past the chain's ends) joined on and the groove
/// cut again as one column down to the floor, so each wall is one face from the floor up; then
/// `blend` on that body, and of what it adds, what lies inside the outside surface, joined to
/// `body`. `Ok(None)` where the blend fails on the body with the walls carried on.
///
/// # Errors
/// The step that failed after the blend built.
pub fn fill_past_rim<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    plan: &FillPastRim,
    blend: impl Fn(&O::Body) -> Result<O::Body, O::Error>,
) -> Result<Option<O::Body>, StepFailure<O::Error>> {
    let bool_op = |what: &'static str,
                   a: &O::Body,
                   b: &O::Body,
                   op: CarryOnBool|
     -> Result<O::Body, StepFailure<O::Error>> {
        ops.boolean(a, b, op)
            .map_err(failed(what))?
            .ok_or_else(nothing(what))
    };
    let solid = |what: &'static str, bound: &RimBound| -> Result<O::Body, StepFailure<O::Error>> {
        match *bound {
            RimBound::Prism {
                origin,
                x,
                y,
                outline,
                from,
                to,
            } => {
                let plane = Plane {
                    origin: v(origin),
                    x: v(x),
                    y: v(y),
                };
                let made = ops
                    .extrude(
                        &plane,
                        &[Region2 {
                            outer: polygon(&outline),
                            holes: vec![],
                        }],
                        from,
                        to,
                    )
                    .map_err(failed(what))?;
                made.into_iter().next().ok_or_else(nothing(what))
            }
            RimBound::Cylinder {
                base,
                axis,
                radius,
                height,
            } => ops
                .cylinder(v(base), v(axis), radius, height)
                .map_err(failed(what)),
        }
    };
    let what = "building the box the walls are carried on within";
    let mut block = ops
        .box_solid(v(plan.bounds[0]), v(plan.bounds[1]))
        .map_err(failed(what))?;
    for end in &plan.ends {
        let behind = solid("building the solid behind a face the chain ends on", end)?;
        block = bool_op(
            "cutting the box back to a face the chain ends on",
            &block,
            &behind,
            CarryOnBool::Intersect,
        )?;
    }
    let inside = solid(
        "building the solid inside the outside surface",
        &plan.inside,
    )?;
    let inside = bool_op(
        "taking the solid inside the outside surface within the box",
        &inside,
        &block,
        CarryOnBool::Intersect,
    )?;
    let outside = bool_op(
        "taking what lies outside the outside surface within the box",
        &block,
        &inside,
        CarryOnBool::Cut,
    )?;
    let what = "building the groove's column";
    let column = ops
        .extrude(
            &plan.plane,
            std::slice::from_ref(&plan.profile),
            plan.levels[0],
            plan.levels[1],
        )
        .map_err(failed(what))?;
    let column = column.into_iter().next().ok_or_else(nothing(what))?;
    // the groove filled and the box past the outside surface joined on, then the groove cut
    // again in one piece: each wall is then one face from the floor up (a wall joined on at its
    // rim need not merge with the wall it carries on, an edge of the part's own being looser
    // than its faces)
    let below = solid("building the solid below the floor", &plan.below)?;
    let groove = bool_op(
        "cutting what lies below the floor from the groove's column",
        &column,
        &below,
        CarryOnBool::Cut,
    )?;
    let filling = bool_op(
        "taking the groove's column inside the outside surface",
        &column,
        &inside,
        CarryOnBool::Intersect,
    )?;
    let filled = bool_op("filling the groove", body, &filling, CarryOnBool::Union)?;
    let collared = bool_op(
        "joining the box past the outside surface to the body",
        &filled,
        &outside,
        CarryOnBool::Union,
    )?;
    let carried = bool_op(
        "cutting the groove again, carried on past the rims",
        &collared,
        &groove,
        CarryOnBool::Cut,
    )?;
    // the chamfer failing with the walls carried on: carrying them on does not apply
    let Ok(chamfered) = blend(&carried) else {
        return Ok(None);
    };
    let fill = bool_op(
        "cutting the carried-on body from the chamfered one",
        &chamfered,
        &carried,
        CarryOnBool::Cut,
    )?;
    let kept = bool_op(
        "keeping what the chamfer adds inside the outside surface",
        &fill,
        &inside,
        CarryOnBool::Intersect,
    )?;
    let joined = bool_op(
        "joining what the chamfer adds to the body",
        body,
        &kept,
        CarryOnBool::Union,
    )?;
    let joined = ops
        .closed(joined)
        .map_err(failed("checking that the result is closed"))?;
    let what = "measuring the result";
    if ops.volume(&joined).map_err(failed(what))? > ops.volume(body).map_err(failed(what))? {
        Ok(Some(joined))
    } else {
        Err(StepFailure {
            what: "checking that the result adds material",
            cause: StepCause::AddsNone,
        })
    }
}
