//! The uncut area at each depth level of one operation, and how far along the path each level has
//! been swept.
//!
//! The remaining area is exact: the target of the operation minus the union of the tool's sweeps
//! over the cutting moves that reach the level, in lines and arcs. Nothing here tessellates; a
//! spline boundary is followed by lines within the tolerance the caller gives, as everywhere else
//! in the crate, and that is the only approximation.
//!
//! Each level keeps its own remaining region and its own cursor into the path, so `cut_to` sweeps
//! only the moves past that cursor and takes their union away: advancing along a path costs one
//! sweep and one difference per call instead of a sweep of the whole path, and earlier work is
//! never redone. The depth rule is the sweep's own — a move reaches a level when its *end* is at
//! the level's depth within the sweep's tolerance — so the crate has one rule and not two.
//!
//! Every bound is a typed error: an out-of-range level, a cursor that would go backwards, an
//! increment longer than `MAX_INCREMENT_MOVES`, a path that does not have the moves already
//! swept, non-finite input, a tool that cannot enter the target, and an empty target. A level's
//! region that would grow past the region arithmetic's own constant is a [`CamError::TooLarge`]
//! from the boolean that has to carry it.

#![allow(dead_code)] // nothing outside this module calls it yet: the tests and the adaptive
// clearing that follows are its only users.

use solidcore_record::{Region2, Vec3};

use crate::offset::Shape;
use crate::ops::MAX_LEVELS;
use crate::path::{MAX_MOVES, Move, Toolpath};
use crate::piece::Piece;
use crate::region::{MIN_AREA, Region, sweep};
use crate::tool::Tool;
use crate::{CamError, Result, invalid};

/// Most moves one `cut_to` call may sweep at once. A longer increment is [`CamError::TooLarge`],
/// so the work per call stays bounded and a caller advances a long path in chunks.
pub(crate) const MAX_INCREMENT_MOVES: usize = 10_000;

/// The uncut area at each depth level of one operation, and how far along the path it has been
/// swept.
pub(crate) struct Stock {
    /// What the operation cuts, in the plane; every level starts from it.
    target: Region,
    /// What is left at each level.
    remaining: Vec<Region>,
    /// The level depths (work coordinates, mm).
    levels: Vec<f64>,
    /// How many moves of the path each level has been swept over.
    cursor: Vec<usize>,
    /// Where the tool is at each level's cursor, for the start of the move after it.
    from: Vec<Option<Vec3>>,
    tool: Tool,
    tol: f64,
}

impl Stock {
    /// Start from the target region at each level (`levels` as `Cut::levels` gives them,
    /// top to bottom in work coordinates).
    ///
    /// The target must be the operation's own area: its regions and their loops must not overlap
    /// one another. [`Region::from_regions`] turns their boundaries into loops and does not union
    /// them, so overlapping input is not refused here and would give a wrong remaining region;
    /// the operations pass the target in that form.
    ///
    /// `tol`: chord error allowed where a spline boundary is followed by lines. The target must
    /// enclose an area, and the tool must be able to enter it: a tool whose radius leaves nothing
    /// of the target is the pocket operation's "the tool does not fit", reported here the same way.
    pub fn new(target: &[Region2], tool: &Tool, levels: &[f64], tol: f64) -> Result<Stock> {
        tool.validate()?;
        if !(tol > 0.0) || !tol.is_finite() {
            return invalid("the tolerance must be above 0");
        }
        if levels.is_empty() {
            return invalid("an operation with no depth level has no stock");
        }
        if levels.len() > MAX_LEVELS {
            return Err(CamError::TooLarge(format!("the stock has more than {MAX_LEVELS} depth levels")));
        }
        if levels.iter().any(|z| !z.is_finite()) {
            return invalid("every depth level must be a finite number");
        }
        let rest = Region::from_regions(target, tol)?;
        if rest.is_empty() {
            return invalid("the stock has no target region to cut");
        }
        if Shape::from_regions(target, tol)?.offset(tool.radius())?.is_empty() {
            return invalid("the tool does not fit the target");
        }
        Ok(Stock {
            remaining: vec![rest.clone(); levels.len()],
            target: rest,
            levels: levels.to_vec(),
            cursor: vec![0; levels.len()],
            from: vec![None; levels.len()],
            tool: tool.clone(),
            tol,
        })
    }

    /// Subtract the sweep of every cutting move before `up_to` (in path order) from `level`.
    ///
    /// Only the moves past the level's cursor are swept, so calling this with a growing `up_to`
    /// as a path is generated costs one sweep and one difference per call. A move counts at a
    /// level when its end is within the sweep's tolerance of that level's depth, so a move can
    /// count at more than one level when two levels are that close.
    ///
    /// `up_to` before the cursor is [`CamError::Invalid`]: the stock cannot un-cut, and a level
    /// that has been swept past a point is not swept back. An increment of more than
    /// `MAX_INCREMENT_MOVES` moves is [`CamError::TooLarge`]; call this again to advance the rest.
    pub fn cut_to(&mut self, level: usize, path: &Toolpath, up_to: usize) -> Result<()> {
        if path.moves.len() > MAX_MOVES {
            return Err(CamError::TooLarge(format!("the path has more than {MAX_MOVES} moves")));
        }
        let Some(&depth) = self.levels.get(level) else {
            return invalid(format!("level {level} is not one of the stock's {} levels", self.levels.len()));
        };
        let Some(&cursor) = self.cursor.get(level) else {
            return invalid(format!("level {level} has no cursor"));
        };
        if up_to > path.moves.len() {
            return invalid(format!("the path has {} moves, so it cannot be swept to move {up_to}", path.moves.len()));
        }
        if up_to < cursor {
            return invalid(format!("level {level} is already swept to move {cursor}, past move {up_to}"));
        }
        if up_to == cursor {
            return Ok(());
        }
        if up_to - cursor > MAX_INCREMENT_MOVES {
            return Err(CamError::TooLarge(format!(
                "the increment has {} moves, more than {MAX_INCREMENT_MOVES}; advance the path in chunks",
                up_to - cursor
            )));
        }
        let Some(increment) = path.moves.get(cursor..up_to) else {
            return invalid(format!("the path does not have moves {cursor} to {up_to}"));
        };
        // The moves alone do not say where the tool is when the increment starts: its first move
        // begins where the last move before the cursor ended.
        let mut moves = Vec::with_capacity(increment.len() + 1);
        if let Some(start) = self.from.get(level).copied().flatten() {
            moves.push(Move::Rapid { to: start });
        }
        moves.extend_from_slice(increment);
        let cut = sweep(&Toolpath { moves }, &self.tool, depth)?;
        if !cut.is_empty() {
            let Some(remaining) = self.remaining.get_mut(level) else {
                return invalid(format!("level {level} has no remaining region"));
            };
            *remaining = remaining.difference(&cut)?;
        }
        // Where the tool is now, for the next increment.
        let mut at = self.from.get(level).copied().flatten();
        for m in increment {
            if let Some(to) = m.target() {
                at = Some(to);
            }
        }
        if let Some(slot) = self.from.get_mut(level) {
            *slot = at;
        }
        if let Some(slot) = self.cursor.get_mut(level) {
            *slot = up_to;
        }
        Ok(())
    }

    /// What is left at a level.
    ///
    /// A level that is not one of the stock's is [`CamError::Invalid`]; an empty level is
    /// `Ok` of the empty region, which is what a fully cut level becomes.
    pub fn remaining(&self, level: usize) -> Result<&Region> {
        let Some(rest) = self.remaining.get(level) else {
            return invalid(format!("level {level} is not one of the stock's {} levels", self.remaining.len()));
        };
        Ok(rest)
    }

    /// The region every level started from.
    pub fn target(&self) -> &Region {
        &self.target
    }

    /// The level depths, top to bottom (work coordinates, mm).
    pub fn levels(&self) -> &[f64] {
        &self.levels
    }

    /// Total remaining area over all levels (mm²), for the rest report: each level counts, so a
    /// region left at three depths weighs three times. A fully cleared stock reports +0, never -0.
    pub fn remaining_area(&self) -> f64 {
        let total: f64 = self.remaining.iter().map(Region::area).sum();
        if total == 0.0 { 0.0 } else { total }
    }

    /// Whether a level has anything worth cutting: a place wider than `min_cut`.
    ///
    /// The remaining region is eroded by half of `min_cut` with the crate's own offsetting, and
    /// what survives is exactly where the stock is wider than `min_cut`. A level that is not one
    /// of the stock's, and a `min_cut` that is not a finite number above 0, are
    /// [`CamError::Invalid`]; the erosion itself may be [`CamError::TooLarge`].
    pub fn has_width(&self, level: usize, min_cut: f64) -> Result<bool> {
        let rest = self.remaining(level)?;
        if !(min_cut > 0.0) || !min_cut.is_finite() {
            return invalid("the minimum cut width must be above 0");
        }
        if rest.is_empty() {
            return Ok(false);
        }
        let eroded = Shape::from_regions(&rest.to_regions(), self.tol)?.offset(min_cut * 0.5)?;
        Ok(eroded.iter().any(|lp| lp.iter().map(Piece::area_term).sum::<f64>().abs() > MIN_AREA))
    }
}
