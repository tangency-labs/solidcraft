//! Not upstream: a round refused because its edge ends on a wall of two faces that run into
//! one another smoothly (a rail's flat face and the round along its top edge), across an
//! inside corner's hollow cylinder. The executive's End holds one end face; here the wall is
//! moved back, the round built up to the edge's old vertex, and the part's own material behind
//! the two faces given back.
//!
//! The kernel measures the solids ([`solidcore::blend::end_across_wall`]); the booleans here
//! make the steps its module docs list. Any step that gives nothing keeps the refusal.

use solidcore::blend::end_across_wall::{
    direction, loses, open_ends, plan, runs_on, EndAcrossWall, LOST,
};
use solidcore::blend::past_opening::edges_through;
use solidcore::Vec3;

use super::round_into_wall::{
    blend_through, curve, swept, take_marked, Pieces, Set, Steps, Through,
};
use super::{blend_expect, edge_point, Blend, BlendOptions, InTurn, SplitEnds};
use crate::boolean::boolean;
use crate::session::with_body;
use crate::{Body, BooleanOp, Error, Result};

/// The rounds of `each` (one size) on the convex edges at `edges` of `body` (through `order`),
/// refused, built as the module says. `body` takes the result; the faces the rounds made, by
/// index in its face list. `None`, `body` untouched, where the kernel plans no such end or a
/// step gives nothing.
///
/// # Errors
/// The blend's cancellation, the session running out of fuel, and [`Error::ChangedMeanwhile`]
/// where `body` changed while this was built.
pub(super) fn blend_ending_across_wall(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
    split: SplitEnds,
) -> Result<Option<Vec<usize>>> {
    let Some(&size) = each.first() else {
        return Ok(None);
    };
    if each.iter().any(|&r| r != size) {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("blend_ending_across_wall", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::with_capacity(edges.len());
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        for &e in &picked {
            if solidcore::blend::fillet_solver::p5::is_concave_edge(k, b, e)? {
                return Ok(Ok(None));
            }
        }
        let ends = plan(k, b, &picked, size)?;
        if ends.is_empty() {
            return Ok(Ok(None));
        }
        let open = open_ends(b, &picked)?.len();
        let mut mids = Vec::with_capacity(picked.len());
        for &e in &picked {
            match edge_point(k, b, e)? {
                Some(p) => mids.push(p),
                None => return Ok(Ok(None)),
            }
        }
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((ends, mids, open, expect))))
    })??;
    let Some((ends, mut mids, open, expect)) = planned else {
        return Ok(None);
    };
    let Some((moved, kept)) = moved_back(&snapshot, &ends)? else {
        return Ok(None);
    };
    mids.extend(ends.iter().flat_map(|e| &e.run).map(|p| [p.x, p.y, p.z]));
    let to_build = Rounds {
        ends: &ends,
        mids: &mids,
        open,
        steps: Steps {
            ends: None,
            expect,
            kind: Blend::Round,
            size,
            // the caller's judge is asked of the body it keeps ([`take_marked`] below)
            options: BlendOptions {
                judge: None,
                ..options
            },
            in_turn: InTurn::No,
            split,
            square_only: false,
            pieces: Pieces::Either,
        },
    };
    // the block only where the edge has no vertex to end the round at
    let block = !to_build.runs_on(&moved, false)?;
    let out = match to_build.build(&moved, &kept, block) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(Some(out)) => out,
        Ok(None) | Err(_) => return Ok(None),
    };
    let Some(made) = take_marked(&out, expect, options)? else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// The rounds to build on the part with its walls moved back.
struct Rounds<'a> {
    ends: &'a [EndAcrossWall],
    /// Points on every picked edge, up to each end's vertex.
    mids: &'a [[f64; 3]],
    /// How many vertices the picked edges leave off at.
    open: usize,
    /// How they are blended.
    steps: Steps<'a>,
}

impl Rounds<'_> {
    /// How near an edge must be to a point to be the edge through it.
    fn tolerance(&self) -> f64 {
        self.ends.iter().map(|e| e.tolerance).fold(0.0, f64::max)
    }

    /// The rounds on a copy of `moved`, ending at each end's vertex, or, with `block`, there or
    /// on a block behind it; then `kept`, the material behind the walls, given back. `None`
    /// where a step gives nothing.
    fn build(&self, moved: &Body, kept: &[Body], block: bool) -> Result<Option<Body>> {
        let mut out = moved.copy()?;
        if block {
            for end in self.ends {
                let blocked = boolean(out, solid(&end.block, end.sweep)?, BooleanOp::Union)?;
                let Some(blocked) = blocked else {
                    return Ok(None);
                };
                out = blocked;
            }
        }
        if block && !self.runs_on(&out, block)? {
            return Ok(None);
        }
        // the points are on every piece of the picked edges ([`Self::runs_on`]): none to look for
        let set = Set {
            mids: self.mids.to_vec(),
            picked: Vec::new(),
        };
        match blend_through(&out, moved, &set, 0, self.tolerance(), self.steps, None)? {
            Through::Made => {}
            Through::TooLarge { .. } | Through::Refused => return Ok(None),
        }
        for (end, behind) in self.ends.iter().zip(kept) {
            if block {
                let cut = boolean(out, solid(&end.block, end.sweep)?, BooleanOp::Subtract)?;
                let Some(cut) = cut else {
                    return Ok(None);
                };
                out = cut;
            }
            let Some(joined) = boolean(out, behind.copy()?, BooleanOp::Union)? else {
                return Ok(None);
            };
            out = joined;
        }
        Ok(Some(out))
    }

    /// Whether the edges of `body` through the points are the picked edges without a gap, up to
    /// the old vertex of each end, or, with `block`, there or on to its block: they leave off at
    /// as many vertices as the picked edges did, and those are among them.
    fn runs_on(&self, body: &Body, block: bool) -> Result<bool> {
        let tolerance = self.tolerance();
        with_body("blend_ending_across_wall", body, |k, b| {
            let mut picked = Vec::new();
            for p in self.mids {
                for e in edges_through(k, b, Vec3::new(p[0], p[1], p[2]), tolerance)? {
                    if !picked.contains(&e) {
                        picked.push(e);
                    }
                }
            }
            Ok(Ok::<_, Error>(runs_on(
                b, &picked, self.ends, self.open, block,
            )?))
        })?
    }
}

/// The solid of `outline` swept by `sweep`.
fn solid(outline: &[solidcore::blend::round_into_wall::WallPiece], sweep: Vec3) -> Result<Body> {
    let pieces: Vec<_> = outline.iter().map(curve).collect();
    let (along, length) = direction(sweep);
    swept(&pieces, along, length)
}

/// `snapshot` with the wall at each of `ends` moved back, and the part's material
/// behind each wall as it was; `None` where a step gives nothing, or the steps would
/// take material that is not behind the wall.
fn moved_back(snapshot: &Body, ends: &[EndAcrossWall]) -> Result<Option<(Body, Vec<Body>)>> {
    let mut out = snapshot.copy()?;
    let mut kept = Vec::with_capacity(ends.len());
    for end in ends {
        let Some(behind) = boolean(
            snapshot.copy()?,
            solid(&end.behind, end.sweep)?,
            BooleanOp::Intersect,
        )?
        else {
            return Ok(None);
        };
        let pocket = solid(&end.pocket, end.pocket_sweep)?;
        let Some(taken) = boolean(snapshot.copy()?, pocket.copy()?, BooleanOp::Intersect)? else {
            return Ok(None);
        };
        let whole = taken.volume(LOST)?;
        if let Some(lost) = boolean(taken, behind.copy()?, BooleanOp::Subtract)? {
            if loses(lost.volume(LOST)?, whole) {
                return Ok(None);
            }
        }
        let Some(cut) = boolean(out, pocket, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        out = cut;
        let over = solid(&end.over, end.sweep)?;
        if boolean(snapshot.copy()?, over.copy()?, BooleanOp::Intersect)?.is_some() {
            let Some(cut) = boolean(out, over, BooleanOp::Subtract)? else {
                return Ok(None);
            };
            out = cut;
        }
        kept.push(behind);
    }
    Ok(Some((out, kept)))
}
