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

use super::{CarriedFace, FillPastRim, RimBound};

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
    /// Whether the work the recipe runs in was cancelled: a step that failed then failed for
    /// that, and its failure comes back as it is rather than an earlier one. `false` where the
    /// application cannot cancel.
    fn cancelled(&self) -> bool {
        false
    }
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

fn polygon(outline: &[[f64; 2]; 4]) -> Loop2 {
    Loop2::polygon(&outline.map(|p| Vec2::new(p[0], p[1])))
}

fn v(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// `rounded` (the blend of `body` with `slab` joined to it) less what lies outside `body`, `slab`
/// and `keep` within `block` (the added material's box, the room larger each way):
/// `body` joined to the added material within `keep`, without taking that material on its own.
/// `Ok(None)` where a step gives no body.
///
/// # Errors
/// The failed step's.
fn blended_within<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    slab: &O::Body,
    rounded: &O::Body,
    keep: &O::Body,
    block: [[f64; 3]; 2],
) -> Result<Option<O::Body>, StepFailure<O::Error>> {
    let what = "keeping the blended body within the face's outline";
    let block = ops
        .box_solid(v(block[0]), v(block[1]))
        .map_err(failed(what))?;
    let Some(outside) = ops
        .boolean(&block, keep, CarryOnBool::Cut)
        .map_err(failed(what))?
    else {
        return Ok(None);
    };
    let Some(waste) = ops
        .boolean(&outside, slab, CarryOnBool::Union)
        .map_err(failed(what))?
    else {
        return Ok(None);
    };
    let Some(waste) = ops
        .boolean(&waste, body, CarryOnBool::Cut)
        .map_err(failed(what))?
    else {
        return Ok(None);
    };
    ops.boolean(rounded, &waste, CarryOnBool::Cut)
        .map_err(failed(what))
}

/// A concave blend on one straight edge whose contact line runs off the flat face it rolls on,
/// built with that face carried on, for each of `found` (the edge's carried faces, as
/// [`super::carried_faces`] gives them) in turn until one builds: `blend` of the edge on `body`
/// with the face carried on as a slab, and of the material that adds, what stands over the
/// face's outline (its sheet thickened along its normal) and what stands past the edge's line (a
/// box on the other face's side of it), joined to `body`. The prism and the box reach as far from
/// the plane, and the box from the edge's line, as the added material's exact box is across, and
/// a margin more (`size`, the body's size, sets it): that material touches the edge, so none of
/// it stands further off. Where cutting the added material at the outline fails (the contact line
/// runs only just past it, thinner than the boolean's tolerance), or joining it to the body fails,
/// the blended body less what lies outside the body, the slab and the kept region, with no
/// composed history; where that fails too, the first route's failure, or the second route's
/// where the work was cancelled ([`CarryOnOps::cancelled`]). The join meets the body
/// along the blend's contact line on the edge's other face, where a curvature-continuous (G2)
/// round parts from that face only at third order, so near the line the two stay within the
/// contact tolerance of each other, and a union of the added material can trace a crossing
/// inside that band and keep both faces there, an edge of three faces (#15417). The second
/// route cuts only where the outline ends, away from the contact line, and keeps the blend's own
/// edge on that face.
///
/// A face whose blend fails with the face carried on, or that rolls off the other face and
/// loses the carried face, gives way to the next. `Ok(None)` where no face builds and none
/// failed at a later step.
///
/// # Errors
/// The first face's failed step, where every face failed and one did so at a later step; a
/// step that fails once the work is cancelled, at once.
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
        let what = "keeping the added material within the face's outline";
        let kept = ops
            .boolean(&fill, &keep, CarryOnBool::Intersect)
            .map_err(failed(what))
            .and_then(|k| k.ok_or_else(nothing(what)));
        let joined = kept.and_then(|kept| {
            let what = "joining the added material to the body";
            ops.boolean(body, &kept, CarryOnBool::Union)
                .map_err(failed(what))
                .and_then(|j| j.ok_or_else(nothing(what)))
        });
        let (joined, history) = match joined {
            Ok(joined) => (joined, true),
            Err(first) => match blended_within(ops, body, &slab, &rounded, &keep, room.block) {
                Ok(Some(within)) => (within, false),
                // a cancel during the second route is the cancel, not the join's failure
                Err(second) if ops.cancelled() => return Err(Some(second)),
                Ok(None) | Err(_) => return Err(Some(first)),
            },
        };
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
            // cancelled: no later face builds, and the cancel is what comes back
            Err(Some(f)) if ops.cancelled() => return Err(f),
            Err(Some(f)) => {
                first.get_or_insert(f);
            }
        }
    }
    first.map_or(Ok(None), Err)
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// What the cut at the outline keeps of the added material.
    const KEPT: &str = "((rounded - (body + slab)) & (prism + beyond))";
    /// The first route's result: the body joined to [`KEPT`].
    const JOINED: &str = "(body + ((rounded - (body + slab)) & (prism + beyond)))";
    /// The second route's result: the blended body less what lies outside the body, the slab
    /// and the kept region within the box.
    const SECOND: &str = "(rounded - (((block - (prism + beyond)) + slab) - body))";

    /// Bodies as the words of how each was made; a boolean whose result is named in `fails`
    /// fails, one named in `empty` gives nothing. The asked body has volume 1, any other 2. From
    /// the boolean numbered `cancel_at` (from 0) on, the work is cancelled and every boolean
    /// fails with "cancelled".
    struct Script {
        fails: &'static [&'static str],
        empty: &'static [&'static str],
        cancel_at: Option<u32>,
        booleans: Cell<u32>,
        extrusions: Cell<u32>,
        boxes: Cell<u32>,
    }

    impl Script {
        fn new(
            fails: &'static [&'static str],
            empty: &'static [&'static str],
            cancel_at: Option<u32>,
        ) -> Script {
            Script {
                fails,
                empty,
                cancel_at,
                booleans: Cell::new(0),
                extrusions: Cell::new(0),
                boxes: Cell::new(0),
            }
        }
    }

    impl CarryOnOps for Script {
        type Body = String;
        type Error = String;

        fn extrude(&self, _: &Plane, _: &[Region2], _: f64, _: f64) -> Result<Vec<String>, String> {
            // the slab first, then the box past the edge's line
            let n = self.extrusions.get();
            self.extrusions.set(n + 1);
            Ok(vec![if n == 0 { "slab" } else { "beyond" }.to_owned()])
        }

        fn cylinder(&self, _: Vec3, _: Vec3, _: f64, _: f64) -> Result<String, String> {
            Err("no cylinder in this recipe".to_owned())
        }

        fn box_solid(&self, _: Vec3, _: Vec3) -> Result<String, String> {
            self.boxes.set(self.boxes.get() + 1);
            Ok("block".to_owned())
        }

        fn boolean(
            &self,
            a: &String,
            b: &String,
            op: CarryOnBool,
        ) -> Result<Option<String>, String> {
            let n = self.booleans.get();
            self.booleans.set(n + 1);
            if self.cancel_at.is_some_and(|at| n >= at) {
                return Err("cancelled".to_owned());
            }
            let sign = match op {
                CarryOnBool::Union => "+",
                CarryOnBool::Cut => "-",
                CarryOnBool::Intersect => "&",
            };
            let made = format!("({a} {sign} {b})");
            if self.fails.contains(&made.as_str()) {
                Err(format!("{made} failed"))
            } else if self.empty.contains(&made.as_str()) {
                Ok(None)
            } else {
                Ok(Some(made))
            }
        }

        fn face_sheet(&self, _: usize) -> Result<String, String> {
            Ok("sheet".to_owned())
        }

        fn thicken_both_sides(&self, _: &String, _: f64) -> Result<String, String> {
            Ok("prism".to_owned())
        }

        fn exact_bounds(&self, _: &String) -> Result<Aabb3, String> {
            Ok(Aabb3 {
                min: Vec3::new(0.0, 0.0, 0.0),
                max: Vec3::new(1.0, 1.0, 1.0),
            })
        }

        fn volume(&self, b: &String) -> Result<f64, String> {
            Ok(if b == "body" { 1.0 } else { 2.0 })
        }

        fn closed(&self, b: String) -> Result<String, String> {
            Ok(b)
        }

        fn rolled_off_other_face(
            &self,
            _: &CarriedFace,
            _: &String,
            _: &String,
        ) -> Result<bool, String> {
            Ok(false)
        }

        fn carried_face_survives(
            &self,
            _: &CarriedFace,
            _: &String,
            _: bool,
        ) -> Result<bool, String> {
            Ok(true)
        }

        fn cancelled(&self) -> bool {
            self.cancel_at.is_some_and(|at| self.booleans.get() > at)
        }
    }

    /// A face 10 long and 2 across, its slab 2 deep.
    const FACE: CarriedFace = CarriedFace {
        face: 0,
        origin: [0.0, 0.0, 0.0],
        along: [1.0, 0.0, 0.0],
        across: [0.0, 1.0, 0.0],
        outline: [[0.0, -1.0], [10.0, -1.0], [10.0, 1.0], [0.0, 1.0]],
        length: 10.0,
        ends: [0.0, 0.0],
        depth: [-2.0, 0.0],
        reach: 1.0,
        other_side: 1.0,
    };

    /// [`carry_on`] of [`FACE`] on the scripted body, and how many boxes it built (the second
    /// route builds one).
    fn run(
        fails: &'static [&'static str],
        empty: &'static [&'static str],
    ) -> (Result<Option<Carried<String>>, StepFailure<String>>, u32) {
        let ops = Script::new(fails, empty, None);
        let out = carry_on(&ops, &"body".to_owned(), &[FACE], 100.0, |_| {
            Ok("rounded".to_owned())
        });
        (out, ops.boxes.get())
    }

    /// [`carry_on`] of `faces` copies of [`FACE`] on the scripted body, cancelled from the
    /// boolean numbered `cancel_at` on: the failure, and how many booleans ran.
    fn run_cancelled(
        faces: usize,
        fails: &'static [&'static str],
        cancel_at: u32,
    ) -> (StepFailure<String>, u32) {
        let ops = Script::new(fails, &[], Some(cancel_at));
        let found = [FACE; 2];
        let out = carry_on(
            &ops,
            &"body".to_owned(),
            found.get(..faces).unwrap_or(&found),
            100.0,
            |_| Ok("rounded".to_owned()),
        );
        let Err(f) = out else {
            unreachable!("cancelled at {cancel_at}: refused, not {out:?}")
        };
        (f, ops.booleans.get())
    }

    fn built(out: Result<Option<Carried<String>>, StepFailure<String>>) -> Carried<String> {
        let built = out.ok().flatten();
        assert!(built.is_some(), "the recipe builds");
        built.unwrap_or(Carried {
            body: String::new(),
            history: false,
        })
    }

    #[test]
    fn every_step_building_joins_by_the_union_with_its_history() {
        let (out, boxes) = run(&[], &[]);
        let c = built(out);
        assert_eq!((c.body.as_str(), c.history, boxes), (JOINED, true, 0));
    }

    /// #15417: a join that fails or gives nothing takes the second route, without history, as a
    /// failed cut at the outline does.
    #[test]
    fn a_failed_or_empty_join_or_outline_cut_takes_the_second_route_without_history() {
        for (fails, empty) in [
            (&[JOINED][..], &[][..]),
            (&[], &[JOINED]),
            (&[KEPT], &[]),
            (&[], &[KEPT]),
        ] {
            let (out, boxes) = run(fails, empty);
            let c = built(out);
            assert_eq!(
                (c.body.as_str(), c.history, boxes),
                (SECOND, false, 1),
                "{fails:?} {empty:?}"
            );
        }
    }

    /// Where the second route fails too, the first route's failure comes back: the join's, or the
    /// outline cut's.
    #[test]
    fn where_both_routes_fail_the_first_routes_failure_comes_back() {
        let join = "joining the added material to the body";
        let outline = "keeping the added material within the face's outline";
        for (fails, empty, what, failed) in [
            (&[JOINED, SECOND][..], &[][..], join, Some(JOINED)),
            (&[SECOND], &[JOINED], join, None),
            (&[KEPT, SECOND], &[], outline, Some(KEPT)),
        ] {
            let (out, boxes) = run(fails, empty);
            let Err(f) = out else {
                unreachable!("{fails:?} {empty:?}: refused, not {out:?}")
            };
            assert_eq!((f.what, boxes), (what, 1), "{fails:?} {empty:?}");
            match (f.cause, failed) {
                (StepCause::Failed(e), Some(made)) => assert_eq!(e, format!("{made} failed")),
                (StepCause::Nothing, None) => {}
                (cause, _) => unreachable!("{fails:?} {empty:?}: {cause:?}"),
            }
        }
    }

    /// A cancel during the second route comes back as the second route's failure, not as the
    /// join's failure before it. Booleans 0 to 4 are the first route's (the join is 4), 5 the
    /// second route's first.
    #[test]
    fn a_cancel_during_the_second_route_is_the_cancel() {
        let (f, booleans) = run_cancelled(1, &[JOINED], 5);
        assert_eq!(
            (f.what, booleans),
            ("keeping the blended body within the face's outline", 6)
        );
        assert!(
            matches!(&f.cause, StepCause::Failed(e) if e == "cancelled"),
            "{:?}",
            f.cause
        );
    }

    /// A cancel while a later face is tried comes back, not the first face's failure: the first
    /// face runs booleans 0 to 8 and fails both routes, the second face's first boolean (9) is
    /// cancelled.
    #[test]
    fn a_cancel_at_a_later_face_is_the_cancel_not_the_first_faces_failure() {
        let (f, booleans) = run_cancelled(2, &[JOINED, SECOND], 9);
        assert_eq!((f.what, booleans), ("joining the slab to the body", 10));
        assert!(
            matches!(&f.cause, StepCause::Failed(e) if e == "cancelled"),
            "{:?}",
            f.cause
        );
    }
}
