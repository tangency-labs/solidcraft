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

use std::cell::RefCell;

use cad_geom::Aabb3;
use solidcore::blend::carried_face::{BehindOther, EndRound};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use super::band_features::{Loss, LostBoss, LostBosses, with_lost_bosses};
use super::{CarriedFace, FillPastRim, Raised, RimBound};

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

/// What becomes of a blend's section where its contact passes the end of a flat face that turns back
/// smoothly there ([`CarriedFace::turn`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PastTurn {
    /// It stays as it is over the slab, but for what lies past that end: a round of one radius, a
    /// chamfer. Cut off there it lacks no more than the ledge.
    SameSection,
    /// It is another one right from the wall: a curvature round takes the curvature of the face it
    /// touches, which jumps there, and a chord round needs another radius for its width.
    OtherSection,
}

/// The thin lids that close the holes in one flat face ([`CarryOnOps::closing`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Lids {
    /// The face.
    pub face: usize,
    /// How far along its normal they go, from and to.
    pub depth: [f64; 2],
    /// Their outlines, in the frame of the face's slab.
    pub outlines: Vec<Region2>,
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
    /// `close`: the asked body with thin `lids` under its faces, those of each face with a hole in
    /// it. Lids that failed once fail again however the blend is made, and only after the
    /// boolean has tried every way it has, so an application whose callers try a refused blend
    /// more than once may keep that failure and give it again instead.
    ///
    /// # Errors
    /// The application's.
    fn closing(
        &self,
        lids: &[Lids],
        close: impl FnOnce() -> Result<Option<Self::Body>, Self::Error>,
    ) -> Result<Option<Self::Body>, Self::Error>;
    /// What stands on the asked body's face `c`, and its holes ([`super::raised_ordered`]).
    ///
    /// # Errors
    /// The application's.
    fn raised(&self, c: &CarriedFace) -> Result<Raised, Self::Error>;
    /// The sheet of the asked body's face `c` and the faces it runs on into in its own plane
    /// ([`Raised::faces`]), whole over the feet of the pins and bosses that stand on them, as a
    /// round that covers one fills the space above it, and what stands there
    /// ([`super::raised_ordered`]).
    ///
    /// # Errors
    /// The application's.
    fn face_sheet(&self, c: &CarriedFace) -> Result<(Self::Body, Raised), Self::Error>;
    /// `b`'s separate pieces.
    ///
    /// # Errors
    /// The application's.
    fn pieces(&self, b: &Self::Body) -> Result<Vec<Self::Body>, Self::Error>;
    /// One sheet of the asked body's faces `faces`.
    ///
    /// # Errors
    /// The application's.
    fn faces_sheet(&self, faces: &[usize]) -> Result<Self::Body, Self::Error>;
    /// Whether any of `points` lies on one of the asked body's faces `faces`, its edges included
    /// ([`crate::Body::any_on_faces`]).
    ///
    /// # Errors
    /// The application's.
    fn stands_on(&self, faces: &[usize], points: &[[f64; 3]]) -> Result<bool, Self::Error>;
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
    /// Whether `joined` (`body` with its blend) keeps the holes in the bosses beside the edge
    /// ([`super::lost_beside`]): the round on the carried-on body is not asked, since the slab
    /// closes holes that are open again in `joined`.
    ///
    /// # Errors
    /// The application's.
    fn keeps_features(&self, joined: &Self::Body) -> Result<bool, Self::Error>;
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

/// `blend` of `carried`, the asked body (of size `size`) with its flat faces `faces` (in the plane
/// through `origin` along `x` and `y`) carried on, and whether it lacks a boss or a piece of one.
/// `None` where it does not build.
///
/// Of what the blend adds, only what the caller keeps is joined to the asked body, which has every
/// boss whole. So a blend that cuts a piece off a boss stands (a pin on the faces that the round
/// covers in part): the piece is no loss, but nothing may be built from the blended body itself.
///
/// The slab closes the openings in the faces, so a pin standing in one (in a counterbore) stands on
/// the slab as a boss there, and a round can be refused as losing it (solidcraft#38036). Nothing is
/// kept over an opening: so where every boss lost stands on the slab over one (its rim in the
/// faces' plane, and no point of it on a face), the blend is made again without them. A boss on
/// the faces themselves, whose rim is an edge of theirs, is refused as before. So is one out of the
/// plane, a piece of it too: it stands on the edge's other face, where the slab closes nothing, and
/// what is lost as a boss there can be a counterbore with its pin, which the round without them
/// would fill.
///
/// `over_bosses`: whether the caller keeps what the blend adds over a boss on the faces
/// ([`CarryOnOps::face_sheet`]). Where it does not, the blend without the lost bosses is refused
/// for one it covers, over which it would have a hollow.
fn blend_carried<O: CarryOnOps>(
    ops: &O,
    faces: &[usize],
    [origin, x, y]: [[f64; 3]; 3],
    size: f64,
    carried: &O::Body,
    over_bosses: bool,
    blend: impl Fn(&O::Body) -> Result<O::Body, O::Error>,
) -> Option<(O::Body, bool)> {
    // Keep main's round and its feature-preserving retries first.
    if let Ok(rounded) = blend(carried) {
        return Some((rounded, false));
    }
    let clear = |lost: &[LostBoss]| {
        lost.iter().all(|boss| {
            let level = || solidcore::blend::carried_face::in_plane(origin, x, y, &boss.rim, size);
            let open = || ops.stands_on(faces, &boss.rim).is_ok_and(|on| !on);
            match boss.loss {
                Loss::Whole => level() && open(),
                Loss::Piece => level(),
                Loss::Covered => over_bosses || level() && open(),
            }
        })
    };
    let (made, lost) = with_lost_bosses(LostBosses::Refuse, || blend(carried));
    if let Ok(rounded) = made {
        return Some((rounded, !lost.is_empty()));
    }
    if !lost.iter().any(|boss| boss.loss == Loss::Whole) || !clear(&lost) {
        return None;
    }
    let (made, lost) = with_lost_bosses(LostBosses::LetGo, || blend(carried));
    made.ok()
        .filter(|_| clear(&lost))
        .map(|rounded| (rounded, true))
}

fn span_along(plane: &Plane, bounds: &Aabb3, margin: f64) -> [f64; 2] {
    solidcore::blend::carried_face::span_along(
        [plane.origin.x, plane.origin.y, plane.origin.z],
        [plane.x.x, plane.x.y, plane.x.z],
        [plane.y.x, plane.y.y, plane.y.z],
        [bounds.min.x, bounds.min.y, bounds.min.z],
        [bounds.max.x, bounds.max.y, bounds.max.z],
        margin,
    )
}

/// Conservative 2D bounding box of `region.outer` in the carried face's `(along, across)` frame.
fn region_bounds_2d(region: &Region2) -> Option<([f64; 2], [f64; 2])> {
    let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    let mut include = |p: Vec2| {
        min[0] = min[0].min(p.x);
        min[1] = min[1].min(p.y);
        max[0] = max[0].max(p.x);
        max[1] = max[1].max(p.y);
    };
    let mut any = false;
    for seg in &region.outer.segs {
        any = true;
        match *seg {
            Seg2::Line { a, b } => {
                include(a);
                include(b);
            }
            Seg2::Arc { center, radius, .. } => {
                let (lo, hi) =
                    solidcore::blend::carried_face::arc_bounds_2d([center.x, center.y], radius);
                include(Vec2::new(lo[0], lo[1]));
                include(Vec2::new(hi[0], hi[1]));
            }
            Seg2::Cubic { p0, p1, p2, p3 } => {
                include(p0);
                include(p1);
                include(p2);
                include(p3);
            }
            Seg2::Conic { a, apex, b, w } => {
                if !(w.is_finite() && w > 0.0) {
                    return None;
                }
                include(a);
                include(apex);
                include(b);
            }
            Seg2::Bezier { n, p } => {
                let count = usize::from(n) + 1;
                for &pt in p.get(..count)? {
                    include(pt);
                }
            }
        }
    }
    any.then_some((min, max))
}

/// Whether `region` in `c`'s `(along, across)` frame overlaps `fill_bounds`.
fn region_overlaps_fill(c: &CarriedFace, fill_bounds: &Aabb3, region: &Region2) -> bool {
    let Some((reg_min, reg_max)) = region_bounds_2d(region) else {
        return true;
    };
    solidcore::blend::carried_face::bounds_overlap_2d_frame(
        solidcore::Point3::new(c.origin[0], c.origin[1], c.origin[2]),
        solidcore::Vec3::new(c.along[0], c.along[1], c.along[2]),
        solidcore::Vec3::new(c.across[0], c.across[1], c.across[2]),
        [fill_bounds.min.x, fill_bounds.min.y, fill_bounds.min.z],
        [fill_bounds.max.x, fill_bounds.max.y, fill_bounds.max.z],
        reg_min,
        reg_max,
    )
}

/// A body with a blend's material joined to it, that material where it was taken on its own, and
/// whether the body's history runs through the steps.
type Joined<B, E> = Result<(B, Option<B>, bool), StepFailure<E>>;

/// The `round` whose ball rolls on the sharp edge a face ends in, joined to `body`
/// ([`super::past_sharp_ends_ordered`]). The kernel gives it only where its section and both its ends
/// are certain, so it is swept as it is and nothing is cut from it. What it adds is then held to its
/// own volume: less means that part of it was filled already, by a pin or a block that stands in its
/// way, and it is not the round. `None` there, and where it can't be swept as one solid.
///
/// # Errors
/// The step that failed.
pub fn roll_on_end<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    round: &EndRound,
) -> Result<Option<Carried<O::Body>>, StepFailure<O::Error>> {
    let plane = Plane {
        origin: v(round.origin.to_array()),
        x: v(round.x.to_array()),
        y: v(round.y.to_array()),
    };
    let edge = Vec2::new(0.0, 0.0);
    let contact = Vec2::new(round.contact, 0.0);
    let end = Vec2::new(round.end[0], round.end[1]);
    let [start, sweep] = round.arc();
    let ball = Seg2::Arc {
        center: Vec2::new(round.contact, round.radius),
        radius: round.radius,
        start,
        sweep,
    };
    let section = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line {
                    a: edge,
                    b: contact,
                },
                ball,
                Seg2::Line { a: end, b: edge },
            ],
        },
        holes: vec![],
    };
    let [from, to] = round.run;
    let swept = ops
        .extrude(&plane, &[section], from, to)
        .map_err(failed("sweeping the round on the face's end"))?;
    let [fill] = swept.as_slice() else {
        return Ok(None);
    };
    let what = "joining the round on the face's end";
    let joined = ops
        .boolean(body, fill, CarryOnBool::Union)
        .map_err(failed(what))?
        .ok_or_else(nothing(what))?;
    let joined = ops
        .closed(joined)
        .map_err(failed("checking the round on the face's end"))?;
    let what = "measuring the round on the face's end";
    let before = ops.volume(body).map_err(failed(what))?;
    let after = ops.volume(&joined).map_err(failed(what))?;
    Ok(round.is_added(before, after).then_some(Carried {
        body: joined,
        history: true,
    }))
}

/// The union or the intersection of `a` and `b`, asked the other way round where the kernel refuses
/// it this way: neither depends on which body is named first, but the order the kernel meets their
/// edges in does, and beside a corner a hair from another it can lose its way in one order alone.
///
/// # Errors
/// The application's, for `a` and `b` as they are given.
fn either_way<O: CarryOnOps>(
    ops: &O,
    a: &O::Body,
    b: &O::Body,
    op: CarryOnBool,
) -> Result<Option<O::Body>, O::Error> {
    ops.boolean(a, b, op)
        .or_else(|refused| ops.boolean(b, a, op).map_err(|_| refused))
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

/// `kept` (the added material over the face and its pins' `feet`, in `plane`) without the pieces
/// that lie over a foot alone: a round that covers a pin fills the space above it in one piece
/// with the rest, so a piece apart from the rest fills a pocket whose mouth stands clear of the
/// round, and that stays open. `along`: how far along the plane's normal the material can reach.
///
/// # Errors
/// The application's, at the step.
fn without_plugs<O: CarryOnOps>(
    ops: &O,
    kept: O::Body,
    plane: &Plane,
    feet: &[Region2],
    along: [f64; 2],
) -> Result<O::Body, StepFailure<O::Error>> {
    if feet.is_empty() {
        return Ok(kept);
    }
    let what = "keeping the pockets in the pins open";
    let pieces = ops.pieces(&kept).map_err(failed(what))?;
    if pieces.len() < 2 {
        return Ok(kept);
    }
    let feet = ops
        .extrude(plane, feet, along[0], along[1])
        .map_err(failed(what))?;
    let cut = |a: &O::Body, b: &O::Body| ops.boolean(a, b, CarryOnBool::Cut).map_err(failed(what));
    let over_feet_alone = |piece: &O::Body| -> Result<bool, StepFailure<O::Error>> {
        let mut rest: Option<O::Body> = None;
        for foot in &feet {
            rest = cut(rest.as_ref().unwrap_or(piece), foot)?;
            if rest.is_none() {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let mut whole = kept;
    for piece in &pieces {
        if over_feet_alone(piece)? {
            whole = cut(&whole, piece)?.ok_or_else(nothing(what))?;
        }
    }
    Ok(whole)
}

/// Whether the material `added` to the body reaches behind `c`'s other face, where a blend adds none
/// ([`CarriedFace::behind_other`]): the slab cut a bore through that face in two, and the blend
/// filled the end past the slab as a pocket. `false` where the other face is no plane, or where a
/// step fails.
fn fills_behind_other<O: CarryOnOps>(ops: &O, c: &CarriedFace, added: &O::Body, room: f64) -> bool {
    let Some(behind) = c.behind_other(room) else {
        return false;
    };
    let Ok(space) = beside_other(ops, c, &behind) else {
        return false;
    };
    space
        .iter()
        .any(|s| matches!(ops.boolean(added, s, CarryOnBool::Intersect), Ok(Some(_))))
}

/// Whether the material `fill` that a blend adds to the body with `c` carried on reaches into
/// `past`, a space past the face's own end, where it turns back smoothly
/// ([`CarriedFace::past_turn`], [`CarriedFace::ledge_at_turn`]): the blend touches the slab there, but
/// on the body it rolls on over the face that turns back, and what is kept over the face's outline
/// stops short of it. `false` without such an end, `true` where a step fails, as in
/// [`lacks_blend_of`].
fn runs_past_turn<O: CarryOnOps>(
    ops: &O,
    c: &CarriedFace,
    fill: &O::Body,
    past: Option<BehindOther>,
) -> bool {
    let Some(past) = past else {
        return false;
    };
    let Ok(space) = beside_other(ops, c, &past) else {
        return true;
    };
    space
        .iter()
        .any(|s| !matches!(ops.boolean(fill, s, CarryOnBool::Intersect), Ok(None)))
}

/// The blend of `body` built between the edge's two ends and joined to it: `blend` of what lies of
/// `body` between the planes that end `c`'s slab, and the material that adds. Where a wall runs on
/// past its floor's end, the blend rolls on over a smooth edge of the wall as on any other, but at
/// the end the kernel finds no corner for it on the round beyond that edge, and without the part
/// past the end there is no corner to find. `fill`: the material the blend adds with `c` carried on.
/// It is the floor's own blend, so where it reaches past the planes too, the blend doesn't end there.
/// Where the blend takes material away too (a curvature round just past the turn dips into the wall by
/// microns), or that material can't be joined to `body`, the whole blended part is joined to the parts
/// past the ends, with no composed history. `None` where the blend doesn't end at the planes, where
/// `body` does, where the blend takes away what stands in front of both faces (a chamfer deletes a pin
/// or a block taller than it on the floor; `room` as in [`CarriedFace::before_both`]), and where a step
/// fails or the result is not closed or has no more material than `body`.
fn between_ends<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    c: &CarriedFace,
    (fill, room): (&O::Body, f64),
    blend: impl Fn(&O::Body) -> Result<O::Body, O::Error>,
) -> Option<Carried<O::Body>> {
    let plane = Plane {
        origin: v(c.origin),
        x: v(c.along),
        y: v(c.across),
    };
    let region = Region2 {
        outer: polygon(&c.outline),
        holes: vec![],
    };
    let space = ops
        .extrude(&plane, &[region], c.depth[0], c.reach)
        .ok()?
        .into_iter()
        .next()?;
    let beyond = ops.boolean(body, &space, CarryOnBool::Cut).ok()??;
    if ops.boolean(fill, &space, CarryOnBool::Cut).ok()?.is_some() {
        return None;
    }
    let within = ops.boolean(body, &space, CarryOnBool::Intersect).ok()??;
    let rounded = blend(&within).ok()?;
    let before = ops.volume(body).ok()?;
    let checked = |joined: Option<O::Body>| {
        let joined = ops.closed(joined?).ok()?;
        (ops.volume(&joined).ok()? > before).then_some(joined)
    };
    let join = |a: &O::Body, b: &O::Body| ops.boolean(a, b, CarryOnBool::Union).ok()?;
    let onto_body = || {
        let added = ops.boolean(&rounded, &within, CarryOnBool::Cut).ok()??;
        checked(join(body, &added)).map(|body| Carried {
            body,
            history: true,
        })
    };
    let in_parts = || {
        checked(join(&beyond, &rounded)).map(|body| Carried {
            body,
            history: false,
        })
    };
    let lost = match ops.boolean(&within, &rounded, CarryOnBool::Cut) {
        Ok(Some(lost)) => lost,
        Ok(None) => return onto_body().or_else(in_parts),
        // what the blend takes away isn't known: nothing is taken away then
        Err(_) => return onto_body(),
    };
    let front = beside_other(ops, c, &c.before_both(room)).ok()?;
    let whole = front
        .iter()
        .all(|s| matches!(ops.boolean(&lost, s, CarryOnBool::Intersect), Ok(None)));
    whole.then(|| in_parts().or_else(onto_body)).flatten()
}

/// The solids of `space`, which lies beside `c`'s other face, or past `c`'s own end.
fn beside_other<O: CarryOnOps>(
    ops: &O,
    c: &CarriedFace,
    space: &BehindOther,
) -> Result<Vec<O::Body>, O::Error> {
    let plane = Plane {
        origin: v(c.origin),
        x: Vec3::new(space.x.x, space.x.y, space.x.z),
        y: Vec3::new(space.y.x, space.y.y, space.y.z),
    };
    let region = Region2 {
        outer: polygon(&space.outline),
        holes: vec![],
    };
    let [from, to] = space.along;
    ops.extrude(&plane, &[region], from, to)
}

/// A face that gave way because its blend filled a bore behind the other face
/// ([`fills_behind_other`]).
struct FilledBehind<B> {
    /// The face.
    face: CarriedFace,
    /// What its blend added to the body, the filled bore included.
    added: B,
    /// How far from the edge that material reaches at most.
    room: f64,
}

/// Whether `joined`, the body blended with the next face carried on, lacks material that `before`
/// added in front of its other face. There `before` is the blend itself, whatever it filled behind
/// that face, so the two differ in the blend: the next face, which is that other one, ends short
/// of the blend's contact line, where the blend rolls on over what the face turns into, and what
/// is kept over the face's outline stops there (solidcraft#38511). Not what `before` filled over
/// the `open` bores of the next face, each a solid straight over its mouth and a little wider than
/// it, since what is missing there ends on the bore's own wall (solidcraft#39492): the blend is open
/// there. `true` too where a step fails: a blend that can't be compared isn't known to be whole.
fn lacks_blend_of<O: CarryOnOps>(
    ops: &O,
    before: &FilledBehind<O::Body>,
    joined: &O::Body,
    open: &[O::Body],
) -> bool {
    let mut missing = match ops.boolean(&before.added, joined, CarryOnBool::Cut) {
        Ok(Some(missing)) => missing,
        Ok(None) => return false,
        Err(_) => return true,
    };
    for bore in open {
        missing = match ops.boolean(&missing, bore, CarryOnBool::Cut) {
            Ok(Some(rest)) => rest,
            Ok(None) => return false,
            Err(_) => return true,
        };
    }
    let Some(front) = before.face.before_other(before.room) else {
        return true;
    };
    let Ok(space) = beside_other(ops, &before.face, &front) else {
        return true;
    };
    space
        .iter()
        .any(|s| !matches!(ops.boolean(&missing, s, CarryOnBool::Intersect), Ok(None)))
}

/// What became of a blend made with the holes in its faces closed ([`blend_over_holes`]).
#[derive(Debug)]
pub enum OverHoles<B> {
    /// It does not apply, the blend fails without the holes too, or it fills a hole in a boss beside
    /// the edge ([`CarryOnOps::keeps_features`]).
    No,
    /// The blend builds without the holes, but they can't be cut out of it here: whatever else
    /// builds on the body with its holes is not that blend.
    Refused,
    /// The body with the blend and its holes.
    Built(Carried<B>),
}

/// A concave blend on one straight edge where a flat face beside it ends before the blend's contact
/// line (a wall lower than its round) and either of those faces has a hole. Without the hole the
/// blend rolls on over what the face ends at; the hole makes the kernel refuse that, and with the
/// face carried on instead ([`carry_on`]) the blend runs on past the face's end and is cut off
/// square there (solidcraft#39498). So the holes are closed with thin lids under their faces,
/// `blend` made on that body, and what it adds, less the holes' own columns straight out of their
/// faces, joined to `body`: the blend as it is without the holes, less the holes. The column of one
/// that leans a little runs along its axis. A hole at a greater angle, one no deeper than the kernel
/// reads it, or one wider at a mouth that is not made of lines and arcs, has no such column, and is
/// refused where the blend builds. Where a face ends so near the contact line that the blend is as good as
/// level with it there ([`Raised::ledge`]), what can't be built this way is left to [`carry_on`],
/// whose blend then has no ledge. Else only the faces that hold the whole contact line are carried
/// on for it: the blend then still rolls on over the end of the other. `found`: the edge's faces, as [`super::carried_faces`] gives them;
/// `size`: the body's size.
///
/// # Errors
/// The step that failed before or after the blend.
pub fn blend_over_holes<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    found: &[CarriedFace],
    size: f64,
    blend: impl Fn(&O::Body) -> Result<O::Body, O::Error>,
) -> Result<OverHoles<O::Body>, StepFailure<O::Error>> {
    // each face once: its holes are closed together
    let faces = found
        .iter()
        .filter(|c| !c.on_planes && !c.squared)
        .map(|c| ops.raised(c).map(|r| (c, r)))
        .collect::<Result<Vec<_>, _>>()
        .map_err(failed("reading the holes in the flat faces"))?;
    if !faces.iter().any(|(_, r)| r.short) || faces.iter().all(|(_, r)| r.lids.is_empty()) {
        return Ok(OverHoles::No);
    }
    let whole: Vec<CarriedFace> = faces
        .iter()
        .filter(|(_, r)| !r.ledge)
        .map(|&(c, _)| *c)
        .collect();
    match over_holes(ops, body, &faces, size, &blend) {
        out @ Ok(OverHoles::No | OverHoles::Built(_)) => out,
        // over a hole that leans, past what covers it in part: made with the hole open, the blend is
        // open over all of the hole
        Err(e) if faces.iter().any(|(_, r)| !r.aside_feet.is_empty()) => Err(e),
        _ if whole.len() == faces.len() => Ok(OverHoles::No),
        out => match carry_on(ops, body, &whole, size, PastTurn::SameSection, &blend) {
            Ok(Some(built)) => Ok(OverHoles::Built(built)),
            _ => out,
        },
    }
}

/// The steps of [`blend_over_holes`] on `faces`, each with what [`CarryOnOps::raised`] says of it.
fn over_holes<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    faces: &[(&CarriedFace, Raised)],
    size: f64,
    blend: impl Fn(&O::Body) -> Result<O::Body, O::Error>,
) -> Result<OverHoles<O::Body>, StepFailure<O::Error>> {
    let plane = |c: &CarriedFace| Plane {
        origin: v(c.origin),
        x: v(c.along),
        y: v(c.across),
    };
    let what = "closing the holes in the flat faces";
    let holed = || faces.iter().filter(|(_, r)| !r.lids.is_empty());
    let lids: Vec<Lids> = holed()
        .map(|(c, r)| Lids {
            face: c.face,
            depth: r.lid_depth,
            outlines: r.lids.clone(),
        })
        .collect();
    let closed = ops.closing(&lids, || {
        let mut closed: Option<O::Body> = None;
        for (c, raised) in holed() {
            let [from, to] = raised.lid_depth;
            for lid in &ops.extrude(&plane(c), &raised.lids, from, to)? {
                let so_far = closed.as_ref().unwrap_or(body);
                closed = ops.boolean(so_far, lid, CarryOnBool::Union)?;
                if closed.is_none() {
                    return Ok(None);
                }
            }
        }
        Ok(closed)
    });
    let closed = closed.map_err(failed(what))?.ok_or_else(nothing(what))?;
    let rounded = match blend(&closed) {
        Ok(rounded) => rounded,
        // final in `blend_over_holes`
        Err(e) if faces.iter().any(|(_, r)| !r.aside_feet.is_empty()) => {
            return Err(failed("blending the body with its holes closed")(e));
        }
        Err(_) => return Ok(OverHoles::No),
    };
    if faces.iter().any(|(_, r)| r.unopened) {
        return Ok(OverHoles::Refused);
    }
    let what = "taking the material the blend adds without the holes";
    let added = || {
        let whole = ops.boolean(&rounded, &closed, CarryOnBool::Cut);
        // beside what covers a leaning hole, once more without what lies far under the face, where a
        // bore may cross the hole
        let beside = |(_, r): &&(&CarriedFace, Raised)| !r.aside_feet.is_empty();
        let taken = match (whole, faces.iter().find(beside)) {
            (Err(first), Some((c, r))) => {
                over_face(ops, &rounded, &closed, c, r, size).or(Err(first))
            }
            (whole, _) => whole,
        };
        taken.map_err(failed(what))?.ok_or_else(nothing(what))
    };
    let open = |apart: bool| opened(ops, body, faces, size, added()?, apart);
    match open(false) {
        // past what covers a leaning hole in part, once more with the blend cut apart there
        Err(first) if faces.iter().any(|(_, r)| !r.aside_feet.is_empty()) => {
            open(true).map_err(|_| first)
        }
        out => out,
    }
}

/// `rounded` less `closed` over the flat face `c` and as far under it as its lids go.
fn over_face<O: CarryOnOps>(
    ops: &O,
    rounded: &O::Body,
    closed: &O::Body,
    c: &CarriedFace,
    raised: &Raised,
    size: f64,
) -> Result<Option<O::Body>, O::Error> {
    let plane = Plane {
        origin: v(c.origin),
        x: v(c.along),
        y: v(c.across),
    };
    let region = Region2 {
        outer: polygon(&solidcore::blend::carried_face::all_round(c.reach, size)),
        holes: Vec::new(),
    };
    let [under, _] = raised.lid_depth;
    let mut made = None;
    for space in &ops.extrude(&plane, &[region], under, size)? {
        if let Some(near) = ops.boolean(rounded, space, CarryOnBool::Intersect)? {
            made = ops.boolean(&near, closed, CarryOnBool::Cut)?;
        }
    }
    Ok(made)
}

/// The last steps of [`over_holes`]: `added`, what the blend adds to `body` with the holes in `faces`
/// closed, less the holes, joined to `body`. `apart`: what lies over the feet that cover a leaning hole
/// in part is taken off first, the hole's whole column cut out of the rest, and the two joined, where
/// otherwise the column less the feet is cut out of all of it.
fn opened<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    faces: &[(&CarriedFace, Raised)],
    size: f64,
    mut added: O::Body,
    apart: bool,
) -> Result<OverHoles<O::Body>, StepFailure<O::Error>> {
    let plane = |c: &CarriedFace| Plane {
        origin: v(c.origin),
        x: v(c.along),
        y: v(c.across),
    };
    let what = "cutting the holes out of the blend";
    let bounds = ops.exact_bounds(&added).map_err(failed(what))?;
    let room = solidcore::blend::carried_face::keep_room(
        [bounds.min.x, bounds.min.y, bounds.min.z],
        [bounds.max.x, bounds.max.y, bounds.max.z],
        size,
    );
    for (c, raised) in faces {
        // the blend may fill a closed hole, and what covers it stands over some of that: no column
        // takes it out there
        added = without_plugs(ops, added, &plane(c), &raised.covered, [room.below, 0.0])?;
        let mut over = Vec::new();
        let mut square = Vec::new();
        if !raised.open.is_empty() {
            let upright = ops.extrude(&plane(c), &raised.open, room.below, room.room);
            square = upright.map_err(failed(what))?;
        }
        let mut aside = Vec::new();
        // whole pins, bored or not: a bore in one is not the hole's
        let feet = if raised.aside_feet.is_empty() {
            Vec::new()
        } else {
            let whole: Vec<Region2> = raised
                .aside_feet
                .iter()
                .map(|foot| Region2 {
                    outer: foot.outer.clone(),
                    holes: Vec::new(),
                })
                .collect();
            let feet = ops.extrude(&plane(c), &whole, room.below, room.room);
            feet.map_err(failed(what))?
        };
        for (plane, outline) in &raised.open_aside {
            let one = std::slice::from_ref(outline);
            let [from, to] = span_along(plane, &bounds, room.room);
            let leaning = ops.extrude(plane, one, from, to);
            let mut leaning = leaning.map_err(failed(what))?;
            for foot in feet.iter().filter(|_| !apart) {
                let mut rest = Vec::new();
                for column in &leaning {
                    let less = ops.boolean(column, foot, CarryOnBool::Cut);
                    rest.extend(less.map_err(failed(what))?);
                }
                leaning = rest;
            }
            aside.extend(leaning);
        }
        if apart {
            // a bore in a foot is open in what lies over it too
            for column in std::mem::take(&mut square) {
                added = ops
                    .boolean(&added, &column, CarryOnBool::Cut)
                    .map_err(failed(what))?
                    .ok_or_else(nothing(what))?;
            }
        }
        for foot in feet.iter().filter(|_| apart) {
            let part = ops.boolean(&added, foot, CarryOnBool::Intersect);
            let Some(part) = part.map_err(failed(what))? else {
                continue;
            };
            over.push(part);
            added = ops
                .boolean(&added, foot, CarryOnBool::Cut)
                .map_err(failed(what))?
                .ok_or_else(nothing(what))?;
        }
        for column in square.iter().chain(&aside) {
            added = ops
                .boolean(&added, column, CarryOnBool::Cut)
                .map_err(failed(what))?
                .ok_or_else(nothing(what))?;
        }
        for part in &over {
            added = ops
                .boolean(&added, part, CarryOnBool::Union)
                .map_err(failed(what))?
                .ok_or_else(nothing(what))?;
        }
    }
    let what = "joining the blend to the body";
    let joined = ops
        .boolean(body, &added, CarryOnBool::Union)
        .map_err(failed(what))?
        .ok_or_else(nothing(what))?;
    let joined = ops
        .closed(joined)
        .map_err(failed("checking that the result is closed"))?;
    // a hole in a boss beside the edge that the blend filled: as where the holes can't be closed
    if !ops
        .keeps_features(&joined)
        .map_err(failed("checking the holes in the bosses beside the edge"))?
    {
        return Ok(OverHoles::No);
    }
    let what = "measuring the result";
    if ops.volume(&joined).map_err(failed(what))? > ops.volume(body).map_err(failed(what))? {
        Ok(OverHoles::Built(Carried {
            body: joined,
            history: true,
        }))
    } else {
        Err(StepFailure {
            what: "checking that the result adds material",
            cause: StepCause::AddsNone,
        })
    }
}

/// A concave blend on one straight edge whose contact line runs off the flat face it rolls on,
/// built with that face carried on, for each of `found` (the edge's carried faces, as
/// [`super::carried_faces`] gives them) in turn until one builds: `blend` of the edge on `body`
/// with the face carried on as a slab, and of the material that adds, what stands over the
/// face's outline (its sheet, whole under the pins that stand on it but for the bores through
/// them, thickened along its normal) and what stands past the edge's line (a box on the other
/// face's side of it), joined to `body`. The prism and the box reach as far from
/// the plane, and the box from the edge's line, as the added material's exact box is across, and
/// a margin more (`size`, the body's size, sets it): that material touches the edge, so none of
/// it stands further off. Where cutting the added material at the outline or joining it back to
/// `body` fails (the contact line runs only just past it, thinner than the boolean's tolerance,
/// or the clipped wedge meets `body` along a grazing seam), the blended body less what lies
/// outside the body, the slab and the kept region, with no composed history; where that fails
/// too, or where the blended body lacks a boss or a piece of one ([`blend_carried`]), the first
/// route's failure.
///
/// A face whose blend fails with the face carried on, that rolls off the other face and
/// loses the carried face, or whose blend adds material behind the other face
/// ([`fills_behind_other`]), gives way to the next. After that last kind, the next face's blend is
/// taken only where it has all of the blend that the one before it has in front of its other face,
/// but for what stands over the open bores of that face ([`lacks_blend_of`]). Where a face ends in a
/// smooth turn back and its blend runs past that ([`runs_past_turn`]), the body's own blend rolls on
/// over what the face turns into, and the one kept over the face stops short (solidcraft#38792). So
/// where the body runs on past the edge's ends, the blend is built between them ([`between_ends`]).
/// Where that one fills a hole in a boss beside the edge ([`CarryOnOps::keeps_features`]), the face
/// gives way.
/// Where none builds, something else is in the blend's way, a hole or a tall pin for one, and
/// the face gives way, unless the blend has the same section there (`past_turn`) and is thinner past
/// the end than a hair, so that the cut leaves no ledge ([`CarriedFace::ledge_at_turn`]). A contact
/// past a straight smooth boundary onto a nonplanar face is not carried on as a plane: that would
/// erase the support change, so that face also gives way to the next. `Ok(None)` where no face builds
/// and none failed at a later step.
///
/// # Errors
/// The first face's failed step, where every face failed and one did so at a later step.
pub fn carry_on<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    found: &[CarriedFace],
    size: f64,
    past_turn: PastTurn,
    blend: impl Fn(&O::Body) -> Result<O::Body, O::Error>,
) -> Result<Option<Carried<O::Body>>, StepFailure<O::Error>> {
    let filled = RefCell::new(None::<FilledBehind<O::Body>>);
    // `Err(None)`: the face does not apply.
    let carry = |c: &CarriedFace| -> Result<_, Option<StepFailure<O::Error>>> {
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
        let carried = either_way(ops, body, &slab, CarryOnBool::Union)
            .map_err(failed(what))?
            .ok_or_else(nothing(what))?;
        let frame = [c.origin, c.along, c.across];
        let Some((rounded, lacking)) =
            blend_carried(ops, &[c.face], frame, size, &carried, true, &blend)
        else {
            return Err(None);
        };
        let rolled_onto_other = ops
            .rolled_off_other_face(c, &carried, &rounded)
            .map_err(failed("checking the rolled face"))?;
        let what = "cutting the carried-on body from the blended one";
        let fill = ops
            .boolean(&rounded, &carried, CarryOnBool::Cut)
            .map_err(failed(what))?
            .ok_or_else(nothing(what))?;
        let (sheet, raised) = ops
            .face_sheet(c)
            .map_err(failed("taking the flat face's sheet"))?;
        // A smooth boundary changes the support the blend must touch. Extending the plane
        // across it and clipping back builds a different blend (a full-radius toe and a
        // strip on a low rounded wall), even when the result is a closed solid. Leave that
        // support in place for the other face's construction, or keep the caller's refusal.
        // Where that boundary runs along the edge, the blend rolls on past it below.
        if raised.crosses_smooth_boundary && c.turn.is_none() {
            return Err(None);
        }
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
        if runs_past_turn(ops, c, &fill, c.past_turn(room.room)) {
            if let Some(made) = between_ends(ops, body, c, (&fill, room.room), &blend) {
                // `blend` may leave a hole in a boss to the caller, which this returns without the
                // check below (solidcraft#43090)
                let keeps = ops
                    .keeps_features(&made.body)
                    .map_err(failed("checking the holes in the bosses beside the edge"))?;
                return if keeps { Ok(made) } else { Err(None) };
            }
            if past_turn == PastTurn::OtherSection
                || runs_past_turn(ops, c, &fill, c.ledge_at_turn(room.room))
            {
                return Err(None);
            }
        }
        let prism = ops
            .thicken_both_sides(&sheet, room.thickness)
            .map_err(failed("thickening the flat face's sheet"))?;
        // A bore through a pin is a hole in the face as any other: nothing is kept over it.
        let what = "keeping the bores through the pins open";
        let bores = if raised.bores.is_empty() {
            Vec::new()
        } else {
            ops.extrude(&plane, &raised.bores, room.below, room.room)
                .map_err(failed(what))?
        };
        let prism = bores.iter().try_fold(prism, |prism, bore| {
            ops.boolean(&prism, bore, CarryOnBool::Cut)
                .map_err(failed(what))?
                .ok_or_else(nothing(what))
        })?;
        // A hole leaning off the face's normal (as through a leaning wall,
        // tangency-labs/solidcraft#45474) was stripped from `sheet` so thickening does not bend
        // it; cut its true column along its own axis out of the kept region instead.
        let mut aside = Vec::new();
        if !raised.open_aside.is_empty() {
            let what = "keeping the leaning holes open";
            let feet = if raised.aside_feet.is_empty() {
                Vec::new()
            } else {
                let whole: Vec<Region2> = raised
                    .aside_feet
                    .iter()
                    .map(|foot| Region2 {
                        outer: foot.outer.clone(),
                        holes: Vec::new(),
                    })
                    .collect();
                ops.extrude(&plane, &whole, room.below, room.room)
                    .map_err(failed(what))?
            };
            for (aside_plane, outline) in &raised.open_aside {
                let [from, to] = span_along(aside_plane, &bounds, room.thickness);
                let mut leaning = ops
                    .extrude(aside_plane, std::slice::from_ref(outline), from, to)
                    .map_err(failed(what))?;
                for foot in &feet {
                    let mut rest = Vec::new();
                    for column in &leaning {
                        let less = ops
                            .boolean(column, foot, CarryOnBool::Cut)
                            .map_err(failed(what))?;
                        rest.extend(less);
                    }
                    leaning = rest;
                }
                aside.extend(leaning);
            }
        }
        let cut_aside = |mut target: O::Body| -> Result<O::Body, StepFailure<O::Error>> {
            let what = "keeping the leaning holes open";
            for column in &aside {
                target = ops
                    .boolean(&target, column, CarryOnBool::Cut)
                    .map_err(failed(what))?
                    .ok_or_else(nothing(what))?;
            }
            Ok(target)
        };
        // What the fill adds within `keep`, joined to the body, and that material.
        let within = |kept: Result<Option<O::Body>, O::Error>| -> Joined<O::Body, O::Error> {
            let what = "keeping the added material within the face's outline";
            let kept = kept.map_err(failed(what))?.ok_or_else(nothing(what))?;
            let kept = without_plugs(ops, kept, &plane, &raised.feet, [room.below, room.room])?;
            let what = "joining the added material to the body";
            let joined = ops
                .boolean(body, &kept, CarryOnBool::Union)
                .map_err(failed(what))?
                .ok_or_else(nothing(what))?;
            Ok((joined, Some(kept), true))
        };
        // Past the edge's line the fill stands over the other face, not over the flat face's
        // outline, and is kept whole: between the slab's two ends, as far as the slab reaches.
        let with_past_edge = || -> Joined<O::Body, O::Error> {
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
            let keep = cut_aside(keep)?;
            within(ops.boolean(&fill, &keep, CarryOnBool::Intersect)).or_else(|first| {
                // A missing boss is restored only by joining the kept fill to the original.
                if lacking {
                    return Err(first);
                }
                let joined =
                    blended_within(ops, body, &slab, &rounded, &keep, room.block).ok_or(first)?;
                let added = ops.boolean(&joined, body, CarryOnBool::Cut).ok().flatten();
                Ok((joined, added, false))
            })
        };
        // Beside a face square to the flat one, or one that hangs over it, nothing of the fill lies
        // past that line, and the prism alone keeps the same. The box brings in sides that run on
        // from the edge's line, and where an end of the edge is a corner merged with one a hair from
        // it, they pass that by a hair, which the kernel can read either way (solidcraft#41797).
        let (joined, added, history) = with_past_edge().or_else(|first| {
            if c.fills_past {
                return Err(first);
            }
            let prism = cut_aside(prism)?;
            within(either_way(ops, &fill, &prism, CarryOnBool::Intersect)).map_err(|_| first)
        })?;
        if !ops
            .keeps_features(&joined)
            .map_err(failed("checking the holes in the bosses beside the edge"))?
        {
            return Err(None);
        }
        if added
            .as_ref()
            .is_some_and(|added| fills_behind_other(ops, c, added, room.room))
        {
            if let Some(added) = added {
                filled.borrow_mut().get_or_insert(FilledBehind {
                    face: *c,
                    added,
                    room: room.room,
                });
            }
            return Err(None);
        }
        if let Some(before) = filled.borrow().as_ref() {
            let open = if raised.open_wider.is_empty() {
                Vec::new()
            } else {
                ops.extrude(&plane, &raised.open_wider, room.below, room.room)
                    .map_err(failed("comparing the blends of the two faces"))?
            };
            if lacks_blend_of(ops, before, &joined, &open) {
                return Err(None);
            }
        }
        let joined = ops
            .closed(joined)
            .map_err(failed("checking that the result is closed"))?;
        let check_straight_clip = if rolled_onto_other {
            if !ops
                .carried_face_survives(c, &joined, history)
                .map_err(failed("checking the carried face"))?
            {
                return Err(None);
            }
            raised.ledge
        } else {
            false
        };
        let has_overlapping_feature = raised
            .lids
            .iter()
            .chain(&raised.feet)
            .chain(&raised.bores)
            .any(|r| region_overlaps_fill(c, &bounds, r));
        // When the blend rolled off the other face onto its sharp edge yet still ran past this
        // face's ledge (`raised.ledge`), or when this face ends wholly past the round's level
        // along straight, sharp, falling edge(s) (`raised.straight_ledge_edge`, e.g. a slot rim
        // or flat rib top) with no holes/pins/bores overlapping the fill, reject any result where
        // clipping `fill` to `keep` actually chopped material off `fill` (leaving a vertical ridge
        // over the slot or past the rib's top). A low rib on a split floor whose rolled round ends
        // before the slot clips nothing and still builds (#41569).
        if check_straight_clip
            || (c.other_turns.is_none() && raised.straight_ledge_edge && !has_overlapping_feature)
        {
            let what = "measuring the kept material";
            let fill_vol = ops.volume(&fill).map_err(failed(what))?;
            let clipped = if let Some(kept_body) = added.as_ref() {
                let kept_vol = ops.volume(kept_body).map_err(failed(what))?;
                solidcore::blend::carried_face::fill_clipped_kept(fill_vol, kept_vol)
            } else if let Some(kept_body) = ops
                .boolean(&fill, &joined, CarryOnBool::Intersect)
                .map_err(failed(what))?
            {
                let kept_vol = ops.volume(&kept_body).map_err(failed(what))?;
                solidcore::blend::carried_face::fill_clipped_kept(fill_vol, kept_vol)
            } else {
                true
            };
            if clipped {
                return Err(None);
            }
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
    // (what the blended body lacks is not read: the added material alone is joined to the body, and
    // none of it over a boss, as the faces' sheet has their own outlines)
    let frame = [plan.origin, plan.x, plan.y];
    let Some((rounded, _)) = blend_carried(ops, &plan.faces, frame, size, &carried, false, &blend)
    else {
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
/// `body`. A hole touching the floor's boundary is closed while the walls are carried on;
/// its column less `body` is cut away only after joining the fill, with `plan.keeps`
/// preserving the picked spans. `Ok(None)` where the blend fails on the carried-on body.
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
    // Clipping only at the pinches preserves a pick of just one side of an edge.
    let mut limited = None;
    for limits in &plan.keeps {
        let mut piece = None;
        for limit in limits {
            let bound = solid("building the limit at an unpicked span", limit)?;
            piece = Some(bool_op(
                "keeping the fill on the picked side of a touching hole",
                piece.as_ref().unwrap_or(&kept),
                &bound,
                CarryOnBool::Intersect,
            )?);
        }
        if let Some(piece) = piece {
            limited = Some(match limited {
                Some(whole) => bool_op(
                    "joining the picked spans' fill",
                    &whole,
                    &piece,
                    CarryOnBool::Union,
                )?,
                None => piece,
            });
        }
    }
    let mut joined = bool_op(
        "joining what the chamfer adds to the body",
        body,
        limited.as_ref().unwrap_or(&kept),
        CarryOnBool::Union,
    )?;
    // Do not cut these holes from the added material alone: at a tangency that
    // would make separate lobes touching along a line. The original body supplies
    // the backing, and subtracting only column \ body preserves all its material,
    // including the wall above a blind hole.
    for opening in &plan.openings {
        let what = "building a touching hole's column";
        let columns = ops
            .extrude(
                &plan.plane,
                std::slice::from_ref(opening),
                plan.levels[0],
                plan.levels[1],
            )
            .map_err(failed(what))?;
        if columns.is_empty() {
            return Err(nothing(what)());
        }
        for column in columns {
            let what = "taking the original material out of the hole's column";
            if let Some(tool) = ops
                .boolean(&column, body, CarryOnBool::Cut)
                .map_err(failed(what))?
            {
                joined = bool_op(
                    "reopening the hole through the joined fill",
                    &joined,
                    &tool,
                    CarryOnBool::Cut,
                )?;
            }
        }
    }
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
