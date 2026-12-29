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
use solidcore::blend::carried_face::{gained_as_its_parts, BehindOther};
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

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
    /// `join`, which joins parts of the asked body, stopped once it has made `most` evaluations of
    /// blend faces, or `each_pair` of them on one pair of faces
    /// ([`solidcore::kernel::CancelToken::after_evaluations_or_pair`]). `None`: it was.
    fn within_evaluations(
        &self,
        most: u64,
        each_pair: u64,
        join: impl FnOnce() -> Result<Option<Self::Body>, Self::Error>,
    ) -> Option<Result<Option<Self::Body>, Self::Error>>;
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
    let faces = found
        .iter()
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
            let leaning = ops.extrude(plane, one, room.below, room.room);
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
/// too, the first route's failure.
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
/// the end than a hair, so that the cut leaves no ledge ([`CarriedFace::ledge_at_turn`]). `Ok(None)`
/// where no face builds and none failed at a later step.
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
        let (sheet, raised) = ops
            .face_sheet(c)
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
                let kept = without_plugs(ops, kept, &plane, &raised.feet, [room.below, room.room])?;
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
        if !ops
            .keeps_features(&joined)
            .map_err(failed("checking the holes in the bosses beside the edge"))?
        {
            return Err(None);
        }
        if let Some(added) = added.filter(|added| fills_behind_other(ops, c, added, room.room)) {
            filled.borrow_mut().get_or_insert(FilledBehind {
                face: *c,
                added,
                room: room.room,
            });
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

/// The evaluations of blend faces the joins of [`blend_by_part`] may take
/// ([`solidcore::kernel::CancelToken::after_evaluations`]), about ten seconds of them. Of 108 drawn
/// feet that join (40 plates at a tenth, one and ten times their size), 95 stay below it and the
/// others took 13 to 225 seconds.
pub const FOOT_JOIN_EVALUATIONS: u64 = 14_000_000;

/// The evaluations of blend faces one pair of faces may take in the joins of [`blend_by_part`]
/// ([`solidcore::kernel::CancelToken::after_evaluations_or_pair`]), about four seconds of them. Of
/// 312 drawn feet (104 plates at a tenth, one and ten times their size) 254 join within
/// [`FOOT_JOIN_EVALUATIONS`], and all but two of those stay below 3,700,000 on each pair. Each of
/// the 35 that would run to that limit passes this one on one pair of faces that touch along a
/// curve, most of them in half the time.
pub const FOOT_PAIR_EVALUATIONS: u64 = 5_000_000;

/// A round of a closed loop of concave edges round a boss's foot, where the boss is as wide as the
/// flat face it stands on and parts it into pieces that meet only at the points it touches
/// (`groups`: the loop's edges by piece, as [`crate::record_check::edges_by_touching_part`] gives
/// them): `blend` of each group on `body`, each on its own, and the results joined. A round of the
/// whole loop has no face to roll on where the pieces meet; one group's round ends there square to
/// its edge, and so does the next one's on the other side, in the same section
/// (tangency-labs/solidcraft#42380).
///
/// The groups' rounds meet end to end, where they touch along whole curves, and intersecting such a
/// pair takes minutes on some parts. All the joins together have [`FOOT_JOIN_EVALUATIONS`] to spend
/// ([`CarryOnOps::within_evaluations`]): a count of work, so every machine builds the same parts.
///
/// `Ok(None)` where a group's round fails or the joins are stopped at that limit, and where the
/// joined body is not one piece with just what the groups' rounds add. The volumes tell a round that takes material away too: another part's
/// round has what it took, so the joined body has more than the sum.
///
/// # Errors
/// The step that failed after the rounds built.
pub fn blend_by_part<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    groups: &[Vec<usize>],
    blend: impl Fn(&[usize]) -> Result<O::Body, O::Error>,
) -> Result<Option<O::Body>, StepFailure<O::Error>> {
    let what = "measuring the rounds of the foot's parts";
    let volume = |b: &O::Body| ops.volume(b).map_err(failed(what));
    let before = volume(body)?;
    let (mut parts, mut volumes) = (Vec::new(), Vec::new());
    for group in groups {
        let Ok(part) = blend(group) else {
            return Ok(None);
        };
        volumes.push(volume(&part)?);
        parts.push(part);
    }
    let what = "joining the rounds of the foot's parts";
    let join = || {
        let mut parts = parts.into_iter();
        let mut joined = parts.next();
        for part in parts {
            let Some(b) = joined else { return Ok(None) };
            joined = ops.boolean(&b, &part, CarryOnBool::Union)?;
        }
        Ok(joined)
    };
    let Some(made) = ops.within_evaluations(FOOT_JOIN_EVALUATIONS, FOOT_PAIR_EVALUATIONS, join)
    else {
        return Ok(None);
    };
    let joined = made.map_err(failed(what))?.ok_or_else(nothing(what))?;
    let joined = ops
        .closed(joined)
        .map_err(failed("checking that the result is closed"))?;
    let one = ops.pieces(&joined).map_err(failed(what))?.len() == 1;
    let whole = gained_as_its_parts(before, &volumes, volume(&joined)?);
    Ok((one && whole).then_some(joined))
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
    use super::*;
    use std::collections::BTreeSet;

    /// Bodies along a line, a cell of volume 1 at each whole number.
    #[derive(Default)]
    struct Cells {
        /// Joins are stopped at their limit.
        stops: bool,
    }
    type Cell = BTreeSet<i32>;
    type Answer<T> = Result<T, &'static str>;

    fn cells(from: i32, to: i32) -> Cell {
        (from..to).collect()
    }

    impl CarryOnOps for Cells {
        type Body = Cell;
        type Error = &'static str;
        fn boolean(&self, a: &Cell, b: &Cell, op: CarryOnBool) -> Answer<Option<Cell>> {
            let made: Cell = match op {
                CarryOnBool::Union => a | b,
                CarryOnBool::Cut => a - b,
                CarryOnBool::Intersect => a & b,
            };
            Ok((!made.is_empty()).then_some(made))
        }
        fn pieces(&self, b: &Cell) -> Answer<Vec<Cell>> {
            let starts = b.iter().filter(|&&c| !b.contains(&(c - 1)));
            Ok(starts.map(|&c| Cell::from([c])).collect())
        }
        fn volume(&self, b: &Cell) -> Answer<f64> {
            Ok(b.len() as f64)
        }
        fn closed(&self, b: Cell) -> Answer<Cell> {
            Ok(b)
        }
        fn extrude(&self, _: &Plane, _: &[Region2], _: f64, _: f64) -> Answer<Vec<Cell>> {
            Err("not a step of this recipe")
        }
        fn cylinder(&self, _: Vec3, _: Vec3, _: f64, _: f64) -> Answer<Cell> {
            Err("not a step of this recipe")
        }
        fn box_solid(&self, _: Vec3, _: Vec3) -> Answer<Cell> {
            Err("not a step of this recipe")
        }
        fn closing(
            &self,
            _: &[Lids],
            _: impl FnOnce() -> Answer<Option<Cell>>,
        ) -> Answer<Option<Cell>> {
            Err("not a step of this recipe")
        }
        fn within_evaluations(
            &self,
            most: u64,
            each_pair: u64,
            join: impl FnOnce() -> Answer<Option<Cell>>,
        ) -> Option<Answer<Option<Cell>>> {
            assert_eq!(
                (most, each_pair),
                (FOOT_JOIN_EVALUATIONS, FOOT_PAIR_EVALUATIONS)
            );
            (!self.stops).then(join)
        }
        fn raised(&self, _: &CarriedFace) -> Answer<Raised> {
            Err("not a step of this recipe")
        }
        fn face_sheet(&self, _: &CarriedFace) -> Answer<(Cell, Raised)> {
            Err("not a step of this recipe")
        }
        fn faces_sheet(&self, _: &[usize]) -> Answer<Cell> {
            Err("not a step of this recipe")
        }
        fn thicken_both_sides(&self, _: &Cell, _: f64) -> Answer<Cell> {
            Err("not a step of this recipe")
        }
        fn exact_bounds(&self, _: &Cell) -> Answer<Aabb3> {
            Err("not a step of this recipe")
        }
        fn keeps_features(&self, _: &Cell) -> Answer<bool> {
            Err("not a step of this recipe")
        }
        fn rolled_off_other_face(&self, _: &CarriedFace, _: &Cell, _: &Cell) -> Answer<bool> {
            Err("not a step of this recipe")
        }
        fn carried_face_survives(&self, _: &CarriedFace, _: &Cell, _: bool) -> Answer<bool> {
            Err("not a step of this recipe")
        }
    }

    /// The rounds of the parts of a foot are joined where each only adds material and the sum is
    /// one piece with all of it (#42380): not where one takes some away, fails, adds none beside
    /// another that adds none, shares some with another, leaves a piece apart or takes too long to
    /// join.
    #[test]
    fn rounds_of_a_foots_parts_are_joined_only_where_they_add_up() {
        let body = cells(0, 10);
        let made = |parts: [Option<Cell>; 2]| {
            let round = |group: &[usize]| parts[group[0]].clone().ok_or("the round failed");
            blend_by_part(&Cells::default(), &body, &[vec![0], vec![1]], round).unwrap()
        };
        let low = Some(cells(-2, 10));
        assert_eq!(made([low.clone(), Some(cells(0, 13))]), Some(cells(-2, 13)));
        assert_eq!(made([low.clone(), Some(cells(1, 13))]), None, "cuts");
        assert_eq!(made([low.clone(), None]), None, "fails");
        assert_eq!(made([Some(body.clone()), Some(body.clone())]), None, "none");
        assert_eq!(made([low.clone(), Some(cells(-1, 13))]), None, "shared");
        let apart = &body | &cells(12, 13);
        assert_eq!(made([low.clone(), Some(apart)]), None, "a piece apart");
        let stopped = blend_by_part(
            &Cells { stops: true },
            &body,
            &[vec![0], vec![1]],
            |group| Ok([cells(-2, 10), cells(0, 13)][group[0]].clone()),
        );
        assert_eq!(stopped.unwrap(), None, "stopped at the limit");
    }
}
