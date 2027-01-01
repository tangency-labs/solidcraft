//! Not upstream (tangency-labs/solidcraft#40639, #43452): what stands on a flat wall that rounds
//! take away goes on down to the rounds.
//!
//! A round of a step's top edge wider than the wall below it takes the whole wall away, and runs on
//! behind it. A boss on that wall stays, as it is not the round's to cut, but its end stays at the
//! old wall with it: a gap is left between that end and the round's own face, as wide as the boss
//! (a body in two pieces, or one that hangs together at a corner of the boss only). The part as it
//! is drawn has the boss on the round: the same round with the boss joined after it. So what the
//! part had under the boss's end is given back, inside the boss's own sides carried straight on
//! ([`Hanging::under`]): the sides of a pin or a bar as they run, those of a tapered or a leaning
//! boss on their own surfaces.
//!
//! This is read off the finished blend, whichever way it was built: rounds of one selection made one
//! after the other can leave such a gap that a later one fills. For an application that makes them
//! so, [`leaving_bosses`] gives what is left hanging, to be read off the last one's body
//! ([`carry_bosses_down`]).
//!
//! Where the boss cannot be carried on and has come loose as a piece of its own, the body stays as
//! the blend made it: its pieces can be counted. Where it still hangs together somewhere, the
//! rounds are refused ([`Error::GapUnderBoss`]): the gap is never left without a word.

use std::cell::RefCell;

use solidcore::blend::bosses::{
    depths, flat_walls, flats_on_walls, height_over, is_missing, over_all, size_beside, under_wall,
    walls_may_go, Gaps, Looks, OnWall, WallEnd,
};
use solidcore::blend::fillet_solver::p5::is_concave_edge;
use solidcore::prism::profile::Region2;

use super::{band_features, blend_expect, done, marked_pieces, Blend, BlendOptions, Blended};
use crate::measure::PointClass;
use crate::session::with_body;
use crate::{Body, BooleanOp, Contract, Error, Order, Result};

const CALL: &str = "blend_bosses";

impl crate::session::Answer for Vec<WallEnd> {}
impl crate::session::Answer for Gaps {}

/// The end of something on a wall that a blend took away.
#[derive(Debug)]
struct Hanging {
    /// The body before that blend.
    before: Body,
    /// The end.
    on: OnWall,
    /// The largest size of that blend's edges beside the wall.
    reach: f64,
}

/// What blends made under [`leaving_bosses`] left hanging where a wall was.
#[derive(Debug, Default)]
pub struct LeftBosses(Vec<Hanging>);

impl LeftBosses {
    /// Whether nothing was left.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

thread_local! {
    /// What the blends have left so far while [`leaving_bosses`] runs on this thread.
    static LEFT: RefCell<Option<LeftBosses>> = const { RefCell::new(None) };
}

/// `steps`, blends of one selection made one after the other on this thread, with the bosses they
/// leave hanging noted, neither carried on nor refused after each: a later step can fill the gap.
/// The caller gives the last step's body to [`carry_bosses_down`].
pub fn leaving_bosses<T>(steps: impl FnOnce() -> T) -> (T, LeftBosses) {
    struct Restore(Option<LeftBosses>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            LEFT.with(|left| *left.borrow_mut() = before);
        }
    }
    let _restore = Restore(LEFT.with(|left| left.borrow_mut().replace(LeftBosses::default())));
    let out = steps();
    let left = LEFT.with(|left| left.borrow_mut().take());
    (out, left.unwrap_or_default())
}

/// The bosses that `left` names and that still hang in the air in `body`, the last step's, carried
/// on down to the rounds, and whether there were any: `body` is as it was where there are none.
///
/// # Errors
/// [`Error::GapUnderBoss`] where one cannot be, or a later step filled a hole in one; a cancellation; [`Error::ChangedMeanwhile`].
pub fn carry_bosses_down(body: &Body, left: &LeftBosses) -> Result<bool> {
    let (made, seen) = body.copy_counted()?;
    for one in &left.0 {
        match one.fills_a_hole(&made) {
            Ok(false) => {}
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(true) | Err(_) => return Err(one.gap()),
        }
    }
    let Some(joined) = settled(&made, &left.0, BlendOptions::default())? else {
        return Ok(false);
    };
    if !body.take_from_unchanged(&joined, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(true)
}

/// The blend `blend` of `edges` (through `order`, or the body's own edge order) with what it leaves
/// hanging where a wall was carried on down ([`self`]). `None` where the blend reaches nothing on a
/// wall beside an edge, for the caller to blend as before. `blend` is given a copy, which `body`
/// takes.
///
/// # Errors
/// Those of `blend`; [`Error::GapUnderBoss`]; a cancellation; [`Error::ChangedMeanwhile`].
pub(super) fn blended_down_to(
    body: &Body,
    order: Option<&Order>,
    kind: Blend,
    edges: &[usize],
    sizes: &[f64],
    options: BlendOptions,
    blend: impl FnOnce(&Body, &Order) -> Result<Blended>,
) -> Result<Option<Blended>> {
    if kind == Blend::Chamfer {
        return Ok(None);
    }
    let order = order.cloned().unwrap_or_else(|| body.own_order());
    let Ok(own) = super::each_once(&order.edges, edges) else {
        return Ok(None);
    };
    if !crate::session::read_locked(body, |b| walls_may_go(b, &own, sizes).unwrap_or(false)) {
        return Ok(None);
    }
    // the search may fail where the blend would not: then the blend is made as before
    let Ok((before, input, seen)) = body.copy_counted_with_order(&order) else {
        return Ok(None);
    };
    let Ok(picks) = super::each_once(&input.edges, edges) else {
        return Ok(None);
    };
    let walls = with_body(CALL, &before, |k, b| {
        // (a round that only adds material takes no wall away)
        let mut adds = true;
        for &e in &picks {
            adds &= is_concave_edge(k, b, e).unwrap_or(false);
        }
        Ok(Some(if adds {
            Vec::new()
        } else {
            flat_walls(k, b, &picks, sizes)?
        }))
    });
    let walls = match walls {
        Ok(Some(walls)) if !walls.is_empty() => walls,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        _ => return Ok(None),
    };
    let (made, made_order, copied) = body.copy_counted_with_order(&order)?;
    if copied != seen {
        return Err(Error::ChangedMeanwhile);
    }
    let mut blended = blend(&made, &made_order)?;
    let planes: Vec<OnWall> = walls.iter().map(|wall| wall.on).collect();
    let ends = match flats(&made, &planes, Looks::Behind) {
        Ok(ends) => ends,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => Vec::new(),
    };
    let mut hanging = Vec::new();
    for end in ends {
        hanging.push(Hanging {
            before: before.copy()?,
            reach: size_beside(&walls, &end),
            on: end.on,
        });
    }
    if LEFT.with(|left| left.borrow().is_some()) {
        // joined to a later step's body, whose faces have other sources than this one's
        for one in &hanging {
            with_body(CALL, &one.before, |_, b| crate::provenance::forget(b))?;
        }
    }
    let noted = LEFT.with(|left| match left.borrow_mut().as_mut() {
        Some(left) => {
            left.0.append(&mut hanging);
            true
        }
        None => false,
    });
    let mut result = made;
    if !noted && !hanging.is_empty() {
        band_features::mark_made(&result, &blended.made)?;
        let joined = settled(&result, &hanging, options)?;
        if let Some(joined) = joined {
            result = joined;
        }
        blended.made = band_features::marked_made(&result)?;
    }
    if !body.take_from_unchanged(&result, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(blended))
}

/// `made` with what still hangs of `hanging` carried on down; `None` where nothing does, or where
/// what can't be carried on has come loose whole: the body in more pieces than before says so
/// itself. One that still hangs together, at a corner of the boss, would not: that is refused.
fn settled(made: &Body, hanging: &[Hanging], options: BlendOptions) -> Result<Option<Body>> {
    let Some(first) = hanging.first() else {
        return Ok(None);
    };
    let (mut joined, mut carried): (Option<Body>, usize) = (None, 0);
    let (mut gap, mut stuck): (Option<Error>, usize) = (None, 0);
    for one in hanging {
        match one.carried_down(joined.as_ref().unwrap_or(made)) {
            Ok(Some(next)) => {
                joined = Some(next);
                carried += 1;
            }
            Ok(None) => {}
            Err(e @ Error::GapUnderBoss { .. }) => {
                gap.get_or_insert(e);
                stuck += 1;
            }
            Err(e) => return Err(e),
        }
    }
    if carried + stuck == 0 {
        return Ok(None);
    }
    let before = &first.before;
    let solids = before.solid_count()?;
    if let Some(out) = joined {
        // what a blend of the body before must be, in as many pieces but for those come loose
        let expect = with_body(CALL, before, |k, b| {
            Ok(Ok::<_, Error>(
                blend_expect(k, b, options.contract)?.judged_by(options.judge),
            ))
        })??;
        let kept = with_body(CALL, &out, |k, b| done(k, b, expect, options.contract))?;
        if kept.is_ok() && out.solid_count()? == solids + stuck {
            return Ok(Some(out));
        }
    }
    if made.solid_count()? >= solids + carried + stuck {
        return Ok(None);
    }
    Err(gap.unwrap_or_else(|| first.gap()))
}

impl Hanging {
    fn gap(&self) -> Error {
        Error::GapUnderBoss {
            at: Some(self.at()),
        }
    }

    fn at(&self) -> [f64; 3] {
        let at = self.on.at;
        [at.x, at.y, at.z]
    }

    /// `made` with this end carried on down to the rounds. `None` where it doesn't hang in the air:
    /// another round has filled the gap, or the part had nothing under it before either.
    fn carried_down(&self, made: &Body) -> Result<Option<Body>> {
        if flats(made, &[self.on], Looks::Behind)?.is_empty() {
            return Ok(None);
        }
        for depth in depths(self.reach) {
            match self.joined_to(made, depth) {
                Ok(Tried::Whole) => return Ok(None),
                Ok(Tried::Joined(joined)) => return Ok(Some(*joined)),
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                Ok(Tried::StillOpen) | Err(_) => {}
            }
        }
        // no way to carry it on: a gap is refused, an end that hung before is not one
        match self.before.classify_point(self.at())? {
            PointClass::Inside => Err(self.gap()),
            _ => Ok(None),
        }
    }

    /// [`Self::carried_down`] with the boss carried on `depth` deep.
    fn joined_to(&self, made: &Body, depth: f64) -> Result<Tried> {
        let mut joined: Option<Body> = None;
        for part in self.under(depth)? {
            let on = joined.as_ref().unwrap_or(made);
            let size = part.volume(1e-6)?;
            let missing =
                match crate::boolean::boolean(part.copy()?, on.copy()?, BooleanOp::Subtract) {
                    Ok(missing) => missing,
                    Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                    // under a boss a little past a round's edge nothing may be missing, or a gap thinner
                    // than the booleans can cut out
                    Err(_) if self.stands_on(on, size)? => continue,
                    Err(e) => return Err(e),
                };
            let Some(missing) = missing else {
                // (a boolean can lose a sliver whole: the end itself tells)
                if !self.stands_on(on, size)? {
                    return Ok(Tried::StillOpen);
                }
                continue;
            };
            if !is_missing(missing.volume(1e-6)?, size) {
                continue;
            }
            // too deep: it reaches what another round took away farther in, which stays away
            for (piece, _) in marked_pieces(&missing)? {
                if flats(&piece, &[self.on], Looks::AsWall)?.is_empty()
                    && is_missing(piece.volume(1e-6)?, size)
                {
                    return Ok(Tried::StillOpen);
                }
            }
            joined = crate::boolean::union_copies(on, &part)?;
            if joined.is_none() {
                return Ok(Tried::StillOpen);
            }
        }
        let Some(joined) = joined else {
            return Ok(Tried::Whole);
        };
        // not deep enough: the end hangs in the air as before, only lower
        let bottom = [self.on.lowered(depth)];
        let lower = flats(&joined, &bottom, Looks::Behind)?.len();
        if lower > flats(made, &bottom, Looks::Behind)?.len() {
            return Ok(Tried::StillOpen);
        }
        Ok(Tried::Joined(Box::new(joined)))
    }

    /// Whether `made` has the material right under this end that was there before: all but a gap too
    /// small to count of the boss's part under it, of volume `part`.
    fn stands_on(&self, made: &Body, part: f64) -> Result<bool> {
        let ends = flats(made, &[self.on], Looks::Behind)?;
        let Some(end) = ends.iter().find(|end| end.is_at(self.on.at)) else {
            return Ok(false);
        };
        let gaps = with_body(CALL, made, |k, b| end.gaps_under(k, b))?;
        if !gaps.count(part) {
            return Ok(true);
        }
        let under = gaps.points();
        let are = |body: &Body, class: PointClass| -> Result<Vec<bool>> {
            let classes = body.classify_points(&under)?.into_iter();
            classes.map(|is| Ok(is? == class)).collect()
        };
        let gaps = gaps.only_where(&are(made, PointClass::Outside)?);
        if !gaps.count(part) {
            return Ok(true);
        }
        // where the part had nothing before, nothing is missing
        let had = are(&self.before, PointClass::Inside)?;
        let gaps = with_body(CALL, &self.before, |k, b| gaps.where_there_was(k, b, &had))?;
        Ok(!gaps.count(part))
    }

    /// The boss alone, no further than `reach` out from its wall, with its end there. `None` where
    /// it can't be told from the rest of the body.
    fn boss(&self, reach: f64) -> Result<Option<(Body, WallEnd)>> {
        let slab = self.slab([0.0, reach])?;
        let above = crate::boolean::boolean(self.before.copy()?, slab, BooleanOp::Intersect)?;
        let mut foot = None;
        for (piece, _) in above
            .as_ref()
            .map_or_else(|| Ok(Vec::new()), marked_pieces)?
        {
            for end in flats(&piece, &[self.on], Looks::Behind)? {
                if end.holds(self.on.at) {
                    foot = Some((piece.copy()?, end));
                }
            }
        }
        Ok(foot)
    }

    /// Whether `made` has material in a hole of the boss: a round made while the boss was loose
    /// behind doesn't keep clear of one, nor does one that reaches a hole's part behind the wall. A
    /// tapered boss's hole counts whether filled or not, as its sides don't tell the hole from what
    /// is beside them.
    fn fills_a_hole(&self, made: &Body) -> Result<bool> {
        let Some((boss, end)) = self.boss(self.reach)? else {
            return Ok(false);
        };
        let height = with_body(CALL, &boss, |_, b| height_over(b, &self.on))?;
        if !end.straight {
            let mouth = [self.on.raised(height)];
            let ends = flats(&boss, &mouth, Looks::AsWall)?;
            return Ok(ends
                .iter()
                .any(|end| end.outline.iter().any(|region| !region.holes.is_empty())));
        }
        for region in &end.outline {
            let whole = Region2 {
                outer: region.outer.clone(),
                holes: Vec::new(),
            };
            let mut columns = vec![(whole, [0.0, height])];
            columns.extend(region.holes.iter().map(|hole| {
                let hole = Region2 {
                    outer: hole.reversed(),
                    holes: Vec::new(),
                };
                (hole, under_wall(self.reach))
            }));
            for (over, levels) in columns {
                let column = crate::prism::extrude_in_frame(&end.frame, &over, levels)?;
                let size = column.volume(1e-6)?;
                let holes =
                    crate::boolean::boolean(column, self.before.copy()?, BooleanOp::Subtract)?;
                let Some(holes) = holes else { continue };
                let filled = crate::boolean::boolean(holes, made.copy()?, BooleanOp::Intersect)?;
                if let Some(filled) = filled {
                    if is_missing(filled.volume(1e-6)?, size) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// What the body before had under the boss, `depth` deep, within the boss's sides carried on:
    /// its pieces that lie against the wall. Under a hole in the boss that ended at the wall it had
    /// material too; a hole that went on has none there.
    fn under(&self, depth: f64) -> Result<Vec<Body>> {
        let wall = [self.on];
        // (a slice of the boss, for its sides)
        let Some((piece, end)) = self.boss(depth)? else {
            return Err(self.gap());
        };
        let mut columns = Vec::new();
        if end.straight {
            for region in &end.outline {
                let whole = Region2 {
                    outer: region.outer.clone(),
                    holes: Vec::new(),
                };
                columns.push(crate::prism::extrude_in_frame(
                    &end.frame,
                    &whole,
                    under_wall(depth),
                )?);
            }
        } else {
            // (under a hole whose sides lean too there is no telling what is the hole's)
            if end.outline.iter().any(|region| !region.holes.is_empty()) {
                return Err(self.gap());
            }
            let order = piece.own_order();
            crate::offset::offset_faces_with(
                &piece,
                &order,
                &[end.place],
                depth,
                Contract::Closed,
            )?;
            let slab = self.slab(under_wall(depth))?;
            columns.extend(crate::boolean::boolean(piece, slab, BooleanOp::Intersect)?);
        }
        let mut parts = Vec::new();
        for column in columns {
            let had = crate::boolean::boolean(column, self.before.copy()?, BooleanOp::Intersect)?;
            for (part, _) in had.as_ref().map_or_else(|| Ok(Vec::new()), marked_pieces)? {
                if !flats(&part, &wall, Looks::AsWall)?.is_empty() {
                    parts.push(part);
                }
            }
        }
        Ok(parts)
    }

    /// A slab over the whole body between two levels over the wall.
    fn slab(&self, levels: [f64; 2]) -> Result<Body> {
        let over = with_body(CALL, &self.before, |k, b| Ok(Some(over_all(k, b)?)))?;
        let over = over.ok_or_else(|| self.gap())?;
        crate::prism::extrude_in_frame(&self.on.frame(), &over, levels)
    }
}

/// How [`Hanging::joined_to`] ended.
enum Tried {
    /// Nothing is missing under the end.
    Whole,
    /// The boss joined to the rounds.
    Joined(Box<Body>),
    /// It doesn't reach them.
    StillOpen,
}

/// [`flats_on_walls`] of `body`.
fn flats(body: &Body, walls: &[OnWall], looks: Looks) -> Result<Vec<WallEnd>> {
    with_body(CALL, body, |k, b| flats_on_walls(k, b, walls, looks))
}
