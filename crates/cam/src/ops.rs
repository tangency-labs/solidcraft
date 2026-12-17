//! 2.5D operations: facing, contours, pockets and drilling. Each one turns planar geometry
//! and cutting data into a [`Toolpath`] and checks it with [`verify`] before returning it.

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use cad_values::{Region2, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

use crate::check::verify;
use crate::offset::{Shape, reversed};
use crate::path::{MAX_MOVES, Move, Toolpath};
use crate::piece::Piece;
use crate::tool::{Tool, ToolKind};
use crate::{CamError, Result, invalid};

/// Most depth passes of one operation.
pub(crate) const MAX_LEVELS: usize = 10_000;
/// Most offset rings of one pocket.
pub(crate) const MAX_RINGS: usize = 2_000;
/// Most passes across a faced area.
const MAX_ROWS: usize = 100_000;
/// Most holes of one drilling operation.
const MAX_HOLES: usize = 100_000;
/// Most times a ramp goes round its loop; a loop too short for that is plunged into instead.
const MAX_RAMP_LAPS: f64 = 2000.0;
/// Largest coordinate or height (mm).
const MAX_COORD: f64 = 1.0e6;

/// The Z levels of an operation (work coordinates, mm).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Heights {
    /// Where the tool travels between cuts.
    pub clearance: f64,
    /// Where rapid motion towards the material stops and feed begins.
    pub retract: f64,
    /// Top of the material to cut.
    pub top: f64,
    /// Final depth.
    pub bottom: f64,
}

impl Heights {
    pub fn validate(&self) -> Result<()> {
        let all = [self.clearance, self.retract, self.top, self.bottom];
        if !all.iter().all(|z| z.is_finite() && z.abs() <= MAX_COORD) {
            return invalid("the heights must be finite numbers");
        }
        if self.clearance < self.retract || self.retract < self.top || self.top < self.bottom {
            return invalid(format!(
                "the heights must be ordered: clearance ({:.3} mm) ≥ retract ({:.3} mm) ≥ top ({:.3} mm) ≥ bottom ({:.3} mm)",
                self.clearance, self.retract, self.top, self.bottom
            ));
        }
        Ok(())
    }
}

/// Feed rates (mm/min).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Feeds {
    pub cut: f64,
    pub plunge: f64,
}

impl Feeds {
    pub fn validate(&self) -> Result<()> {
        if [self.cut, self.plunge].iter().all(|f| *f > 0.0 && *f <= 1.0e6) { Ok(()) } else { invalid("the feed rates must be above 0") }
    }
}

/// What every operation needs to cut.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cut {
    pub heights: Heights,
    pub feeds: Feeds,
    /// Most material taken per depth pass (mm).
    pub stepdown: f64,
}

impl Cut {
    pub(crate) fn validate(&self) -> Result<()> {
        self.heights.validate()?;
        self.feeds.validate()?;
        if !(self.stepdown > 0.0) || !self.stepdown.is_finite() {
            return invalid("the stepdown must be above 0");
        }
        Ok(())
    }

    /// Depth passes from the top down to the bottom, evenly spaced and at most a stepdown apart.
    pub(crate) fn levels(&self) -> Result<Vec<f64>> {
        let (top, bottom) = (self.heights.top, self.heights.bottom);
        let n = ((top - bottom) / self.stepdown - 1e-9).ceil().max(1.0);
        if !(n <= MAX_LEVELS as f64) {
            return Err(CamError::TooLarge(format!("more than {MAX_LEVELS} depth passes")));
        }
        let n = n as usize;
        Ok((1..=n).map(|k| if k == n { bottom } else { top - (top - bottom) * k as f64 / n as f64 }).collect())
    }
}

/// Which side of a profile the tool runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Around the regions: the regions are the part that stays.
    Outside,
    /// Inside the regions' boundary: the regions are the opening.
    Inside,
    /// Tool centre on the boundary.
    On,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContourParams {
    pub side: Side,
    /// Climb milling (with a clockwise spindle the wall is on the right of the tool's travel);
    /// otherwise conventional.
    pub climb: bool,
    /// Material left on the wall (mm).
    pub stock_to_leave: f64,
    /// Chord error allowed on spline boundaries (mm).
    pub tolerance: f64,
    /// Steepest descent into each depth pass, along the profile (radians); 0 plunges straight down.
    pub ramp_angle: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PocketParams {
    /// Distance between passes (mm), at most the tool diameter.
    pub stepover: f64,
    pub climb: bool,
    /// Material left on the walls (mm).
    pub stock_to_leave: f64,
    /// Chord error allowed on spline boundaries (mm).
    pub tolerance: f64,
    /// Steepest descent into uncut material, along the first pass (radians); 0 plunges straight down.
    pub ramp_angle: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrillParams {
    /// Depth per peck (mm); `None` drills in one pass.
    pub peck: Option<f64>,
    /// Pause at the bottom (seconds).
    pub dwell: f64,
}

/// Collects moves, keeping the tool's position.
pub(crate) struct Builder {
    moves: Vec<Move>,
    pos: Option<Vec3>,
    h: Heights,
    feeds: Feeds,
}

impl Builder {
    pub(crate) fn new(cut: &Cut) -> Builder {
        Builder { moves: Vec::new(), pos: None, h: cut.heights, feeds: cut.feeds }
    }

    pub(crate) fn push(&mut self, m: Move) -> Result<()> {
        if self.moves.len() >= MAX_MOVES {
            return Err(CamError::TooLarge(format!("the toolpath has more than {MAX_MOVES} moves")));
        }
        if let Some(to) = m.target() {
            self.pos = Some(to);
        }
        self.moves.push(m);
        Ok(())
    }

    /// How many moves have been collected so far.
    pub(crate) fn len(&self) -> usize {
        self.moves.len()
    }

    pub(crate) fn at(&self, p: Vec2) -> bool {
        self.pos.is_some_and(|q| Vec2::new(q.x, q.y).dist(p) <= 1e-9)
    }

    /// Up to the clearance height (if below it), then across to `p`.
    pub(crate) fn travel_to(&mut self, p: Vec2) -> Result<()> {
        if let Some(q) = self.pos {
            if self.at(p) && q.z >= self.h.clearance {
                return Ok(());
            }
            if q.z < self.h.clearance {
                self.push(Move::Rapid { to: Vec3::new(q.x, q.y, self.h.clearance) })?;
            }
        }
        self.push(Move::Rapid { to: p.extend(self.h.clearance) })
    }

    /// Straight down to `z`: rapid to the retract height, then at the plunge feed.
    pub(crate) fn plunge_to(&mut self, z: f64) -> Result<()> {
        let Some(q) = self.pos else { return Err(CamError::Unsafe("a plunge before the first positioning move".into())) };
        if q.z > self.h.retract {
            self.push(Move::Rapid { to: Vec3::new(q.x, q.y, self.h.retract) })?;
        }
        if z < self.pos.map_or(z, |p| p.z) {
            self.push(Move::Feed { to: Vec3::new(q.x, q.y, z), feed: self.feeds.plunge })?;
        }
        Ok(())
    }

    pub(crate) fn cut_to(&mut self, p: Vec2, z: f64) -> Result<()> {
        if self.at(p) && self.pos.is_some_and(|q| (q.z - z).abs() <= 1e-9) {
            return Ok(());
        }
        self.push(Move::Feed { to: p.extend(z), feed: self.feeds.cut })
    }

    /// Cuts along `piece` from wherever the tool is (within the offsetting's joining tolerance
    /// of the piece's start), going evenly from depth `z0` to `z1`.
    pub(crate) fn cut_piece(&mut self, piece: &Piece, z0: f64, z1: f64) -> Result<()> {
        match *piece {
            Piece::Line { b, .. } => self.cut_to(b, z1),
            Piece::Arc { c, sweep, .. } => {
                // Halves, so that no arc move comes near a full turn.
                let parts = if sweep.abs() > PI { 2 } else { 1 };
                for k in 1..=parts {
                    let t = k as f64 / parts as f64;
                    let to = piece.point_at(t).extend(z0 + (z1 - z0) * t);
                    self.push(Move::Arc { to, center: c, ccw: sweep > 0.0, feed: self.feeds.cut })?;
                }
                Ok(())
            }
        }
    }

    pub(crate) fn cut_loop(&mut self, lp: &[Piece], z: f64) -> Result<()> {
        lp.iter().try_for_each(|piece| self.cut_piece(piece, z, z))
    }

    /// Goes down to `z` along `lp`, no steeper than `angle`, round as often as that takes; the
    /// tool ends where the loop starts. Straight down when there is no angle or the loop is too
    /// short to ramp along.
    pub(crate) fn ramp_loop(&mut self, lp: &[Piece], z: f64, angle: f64) -> Result<()> {
        let Some(from) = self.pos.map(|p| p.z) else { return Err(CamError::Unsafe("a ramp before the first positioning move".into())) };
        let drop = from - z;
        if !(drop > 1e-9) {
            return Ok(());
        }
        let length: f64 = lp.iter().map(Piece::length).sum();
        let laps = (drop / angle.det_tan() / length - 1e-9).ceil().max(1.0);
        if !(angle > 0.0) || !(length > 1e-3) || !(laps <= MAX_RAMP_LAPS) {
            return self.plunge_to(z);
        }
        let total = laps * length;
        let mut done = 0.0;
        for _ in 0..laps as usize {
            for piece in lp {
                let z0 = from - drop * done / total;
                done += piece.length();
                self.cut_piece(piece, z0, from - drop * (done / total).min(1.0))?;
            }
        }
        // Exactly at depth, whatever the rounding of the last step.
        match self.pos {
            Some(p) => self.cut_to(Vec2::new(p.x, p.y), z),
            None => Ok(()),
        }
    }

    pub(crate) fn retract(&mut self) -> Result<()> {
        match self.pos {
            Some(q) if q.z < self.h.clearance => self.push(Move::Rapid { to: Vec3::new(q.x, q.y, self.h.clearance) }),
            _ => Ok(()),
        }
    }

    pub(crate) fn finish(mut self) -> Result<Toolpath> {
        self.retract()?;
        let path = Toolpath { moves: self.moves };
        verify(&path, &self.h)?;
        Ok(path)
    }
}

fn check_point(p: Vec2) -> Result<()> {
    if p.is_finite() && p.x.abs() <= MAX_COORD && p.y.abs() <= MAX_COORD { Ok(()) } else { invalid("a coordinate is not a usable number") }
}

fn check_ramp(angle: f64) -> Result<()> {
    if (0.0..=1.5).contains(&angle) { Ok(()) } else { invalid("the ramp angle must be between 0 and 85 degrees") }
}

fn check_leave(leave: f64) -> Result<()> {
    if leave.is_finite() && (0.0..=MAX_COORD).contains(&leave) { Ok(()) } else { invalid("the stock to leave must be 0 or more") }
}

/// The loop turned to start at its corner nearest to `p`.
pub(crate) fn start_near(lp: &[Piece], p: Vec2) -> Vec<Piece> {
    let first = lp.iter().enumerate().min_by(|a, b| a.1.start().dist(p).total_cmp(&b.1.start().dist(p))).map_or(0, |(i, _)| i);
    lp.iter().cycle().skip(first).take(lp.len()).copied().collect()
}

/// How a facing operation treats its boundary.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaceParams {
    /// Distance between passes (mm), at most the tool diameter.
    pub stepover: f64,
    /// `true`: the tool stays inside the boundary, `margin` away from it (the corners keep the
    /// tool's radius). `false`: everything up to `margin` beyond the boundary is cut.
    pub inside: bool,
    /// How far inside or beyond the boundary (mm, 0 or more).
    pub margin: f64,
}

/// Faces the rectangle `min`–`max` with passes along X. Over the boundary, the area out to the
/// margin is cut whole: passes run from one end of it to the other (the tool's nose a radius
/// past) and the outer passes have the tool's edge on the area's edge. Inside it, the tool
/// never leaves the area.
pub fn face(min: Vec2, max: Vec2, tool: &Tool, params: &FaceParams, cut: &Cut) -> Result<Toolpath> {
    tool.validate()?;
    cut.validate()?;
    check_point(min)?;
    check_point(max)?;
    if !(max.x > min.x) || !(max.y > min.y) {
        return invalid("the area to face is empty");
    }
    if !(params.stepover > 0.0) || !(params.stepover <= tool.diameter) {
        return invalid("the stepover must be above 0 and at most the tool diameter");
    }
    if !(0.0..=MAX_COORD).contains(&params.margin) {
        return invalid("the distance inside or beyond the boundary must be 0 or more");
    }
    let r = tool.radius();
    let grow = if params.inside { -params.margin } else { params.margin };
    let (lo, hi) = (Vec2::new(min.x - grow, min.y - grow), Vec2::new(max.x + grow, max.y + grow));
    // Where the tool's centre goes: along the passes, and from the first pass to the last.
    let (x0, x1) = if params.inside { (lo.x + r, hi.x - r) } else { (lo.x, hi.x) };
    let (mut y0, mut y1) = (lo.y + r, hi.y - r);
    if params.inside && (x0 > x1 || y0 > y1) {
        return invalid("the tool does not fit inside the boundary");
    }
    if y0 > y1 {
        // An area narrower than the tool: one pass down its middle.
        (y0, y1) = ((lo.y + hi.y) * 0.5, (lo.y + hi.y) * 0.5);
    }
    let height = y1 - y0;
    let rows = if height > 1e-9 { (height / params.stepover - 1e-9).ceil().max(1.0) + 1.0 } else { 1.0 };
    if !(rows <= MAX_ROWS as f64) {
        return Err(CamError::TooLarge(format!("more than {MAX_ROWS} passes")));
    }
    let rows = rows as usize;
    let mut b = Builder::new(cut);
    for z in cut.levels()? {
        b.travel_to(Vec2::new(x0, y0))?;
        b.plunge_to(z)?;
        for k in 0..rows {
            let y = y0 + height * k as f64 / (rows - 1).max(1) as f64;
            let (from, to) = if k % 2 == 0 { (x0, x1) } else { (x1, x0) };
            b.cut_to(Vec2::new(from, y), z)?;
            b.cut_to(Vec2::new(to, y), z)?;
        }
        b.retract()?;
    }
    b.finish()
}

/// Follows the boundaries of `regions` on the chosen side, one loop after the other, each
/// down through every depth pass before the next.
pub fn contour(regions: &[Region2], tool: &Tool, params: &ContourParams, cut: &Cut) -> Result<Toolpath> {
    tool.validate()?;
    cut.validate()?;
    check_leave(params.stock_to_leave)?;
    check_ramp(params.ramp_angle)?;
    let shape = Shape::from_regions(regions, params.tolerance)?;
    let away = tool.radius() + params.stock_to_leave;
    let loops = match params.side {
        Side::Outside => shape.offset(-away)?,
        Side::Inside => shape.offset(away)?,
        Side::On => shape.loops().to_vec(),
    };
    if loops.is_empty() {
        return invalid("the tool does not fit the profile");
    }
    // Loops come with the regions on their left. Around a part that puts the wall on the left
    // (conventional), inside an opening on the right (climb).
    let natural_is_climb = params.side != Side::Outside;
    let levels = cut.levels()?;
    let mut b = Builder::new(cut);
    for lp in &loops {
        let lp = if params.climb == natural_is_climb { lp.clone() } else { reversed(lp) };
        let Some(first) = lp.first() else { continue };
        b.travel_to(first.start())?;
        // Down to the last pass (through what it cut), then into the material along the loop.
        b.plunge_to(cut.heights.top)?;
        for &z in &levels {
            b.ramp_loop(&lp, z, params.ramp_angle)?;
            b.cut_loop(&lp, z)?;
            b.cut_to(first.start(), z)?;
        }
        b.retract()?;
    }
    b.finish()
}

/// The offset rings of a pocket, outermost first: `rings[k]` is the boundary moved
/// `wall + stepover * k` into the region, and where the rings are more than a radius apart the
/// extra pass that clears what they leave behind follows its ring. Shared with
/// [`crate::limited`], which keeps this layout for a fixed stepover.
pub(crate) fn ring_layout(shape: &Shape, wall: f64, stepover: f64, r: f64) -> Result<Vec<Vec<Vec<Piece>>>> {
    let mut rings: Vec<Vec<Vec<Piece>>> = Vec::new();
    loop {
        let ring = shape.offset(wall + stepover * rings.len() as f64)?;
        if ring.is_empty() {
            break;
        }
        rings.push(ring);
        if rings.len() > MAX_RINGS {
            return Err(CamError::TooLarge(format!("the pocket needs more than {MAX_RINGS} passes; use a larger stepover")));
        }
    }
    if rings.is_empty() {
        return invalid("the tool does not fit the pocket");
    }
    // Rings more than a radius apart leave material wherever the next ring in does not run
    // within a radius: the middle of a part of the pocket it no longer fits in, a passage that
    // narrows. A ring a radius further in clears it; it is cut where some stretch of it is out
    // of the next ring's reach (corners between rings are cleared by the spurs below).
    if stepover > r + 1e-9 {
        let mut passes = Vec::new();
        for (k, ring) in rings.iter().enumerate() {
            passes.push(ring.clone());
            let next: Vec<&Piece> = rings.get(k + 1).into_iter().flatten().flatten().collect();
            let reached = |p: Vec2| next.iter().any(|piece| piece.dist(p) <= r + 1e-6);
            let extra: Vec<Vec<Piece>> = shape
                .offset(wall + stepover * k as f64 + r)?
                .into_iter()
                .filter(|lp| lp.iter().any(|piece| [0.25, 0.5, 0.75].iter().any(|t| !reached(piece.point_at(*t)))))
                .collect();
            if !extra.is_empty() {
                passes.push(extra);
            }
        }
        rings = passes;
    }
    Ok(rings)
}

/// Clears `regions` (holes are islands) with rings parallel to the boundary, from the inside out.
pub fn pocket(regions: &[Region2], tool: &Tool, params: &PocketParams, cut: &Cut) -> Result<Toolpath> {
    tool.validate()?;
    cut.validate()?;
    check_leave(params.stock_to_leave)?;
    check_ramp(params.ramp_angle)?;
    let r = tool.radius();
    if !(params.stepover > 0.0) || !(params.stepover <= tool.diameter) {
        return invalid("the stepover must be above 0 and at most the tool diameter");
    }
    let shape = Shape::from_regions(regions, params.tolerance)?;
    let wall = r + params.stock_to_leave;
    let rings = ring_layout(&shape, wall, params.stepover, r)?;
    let mut b = Builder::new(cut);
    // The depth already cut wherever this pass's rings run.
    let mut cleared = cut.heights.top;
    for z in cut.levels()? {
        // Whether the tool is down in this level's cut.
        let mut down: Option<Vec2> = None;
        for lp in rings.iter().rev().flatten() {
            // Offset loops keep the pocket on their left, so the wall is on the right: climb.
            let lp = if params.climb { lp.clone() } else { reversed(lp) };
            let lp = start_near(&lp, down.unwrap_or_default());
            let Some(first) = lp.first() else { continue };
            let start = first.start();
            match down {
                Some(from) if link_is_clear(&shape, from, start, wall, r) => b.cut_to(start, z)?,
                _ => {
                    b.travel_to(start)?;
                    b.plunge_to(cleared)?;
                    b.ramp_loop(&lp, z, params.ramp_angle)?;
                }
            }
            // Rings far apart do not reach into a sharp corner between them: there the tool
            // steps towards the next ring's corner and back.
            let inward = if params.climb { 1.0 } else { -1.0 };
            for (piece, next) in lp.iter().zip(lp.iter().cycle().skip(1)) {
                b.cut_piece(piece, z, z)?;
                if let Some(to) = corner_spur(piece, next, inward, params.stepover, r).filter(|to| link_is_clear(&shape, piece.end(), *to, wall, r)) {
                    b.cut_to(to, z)?;
                    b.cut_to(piece.end(), z)?;
                }
            }
            b.cut_to(start, z)?;
            down = Some(start);
        }
        cleared = z;
        b.retract()?;
    }
    b.finish()
}

/// Where to step to from the corner between `piece` and `next` so that the corner between
/// this ring and the next one in (`gap` away) is cleared: along the corner's bisector, to within
/// a radius of the next ring's corner. `inward`: 1 with the pocket on the loop's left, −1 on
/// its right. `None` where the rings' own passes already clear the corner.
pub(crate) fn corner_spur(piece: &Piece, next: &Piece, inward: f64, gap: f64, r: f64) -> Option<Vec2> {
    let (t_in, t_out) = (piece.tangent_at(1.0), next.tangent_at(0.0));
    let bend = crate::piece::turn(t_in, t_out);
    // Half the corner's inside angle has this sine.
    let sharp = (bend.abs() * 0.5).det_cos();
    if bend * inward <= 1e-6 || sharp < 0.05 || gap <= r * (1.0 + sharp) + 1e-9 {
        return None;
    }
    let dir = (t_out - t_in).normalized()?;
    Some(piece.end() + dir * (gap / sharp - r))
}

/// Whether the tool can feed straight from `a` to `b` without touching a wall.
pub(crate) fn link_is_clear(shape: &Shape, a: Vec2, b: Vec2, wall: f64, r: f64) -> bool {
    let n = ((a.dist(b) / (r * 0.25).max(1e-3)).ceil()).clamp(1.0, 2000.0) as usize;
    (0..=n).all(|i| shape.clear(a.lerp(b, i as f64 / n as f64), wall))
}

/// Drills at each point from the top to the bottom height, optionally in pecks that lift the
/// drill to the retract height to clear chips.
pub fn drill(points: &[Vec2], tool: &Tool, params: &DrillParams, cut: &Cut) -> Result<Toolpath> {
    tool.validate()?;
    cut.heights.validate()?;
    cut.feeds.validate()?;
    if points.is_empty() {
        return invalid("there is no point to drill");
    }
    if points.len() > MAX_HOLES {
        return Err(CamError::TooLarge(format!("more than {MAX_HOLES} holes")));
    }
    if !(params.dwell >= 0.0) || !(params.dwell <= 3600.0) {
        return invalid("the dwell must be between 0 and 3600 seconds");
    }
    let h = cut.heights;
    if !(h.top > h.bottom) {
        return invalid("the hole has no depth");
    }
    let pecks = match params.peck {
        None => vec![h.bottom],
        Some(peck) => {
            if !(peck > 0.0) || !peck.is_finite() {
                return invalid("the peck depth must be above 0");
            }
            Cut { stepdown: peck, ..*cut }.levels()?
        }
    };
    // How far above the last peck's depth the rapid back into the hole stops.
    let back_off = params.peck.map_or(0.0, |p| (p * 0.5).min(0.5));
    let mut b = Builder::new(cut);
    for &p in points {
        check_point(p)?;
        b.travel_to(p)?;
        b.push(Move::Rapid { to: p.extend(h.retract) })?;
        let mut last: Option<f64> = None;
        for &z in &pecks {
            if let Some(prev) = last {
                b.push(Move::Rapid { to: p.extend(h.retract) })?;
                b.push(Move::Rapid { to: p.extend(prev + back_off) })?;
            }
            b.push(Move::Feed { to: p.extend(z), feed: cut.feeds.plunge })?;
            last = Some(z);
        }
        if params.dwell > 0.0 {
            b.push(Move::Dwell { seconds: params.dwell })?;
        }
        b.retract()?;
    }
    b.finish()
}

/// The inputs of a V-carve operation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VCarveParams {
    /// The flat floor depth (mm); required and at most the tool's flute length.
    pub depth_limit: f64,
    /// Distance between the V rings (mm).
    pub step: f64,
    /// Chord error allowed on spline boundaries (mm).
    pub tolerance: f64,
    /// Steepest descent into each ring (radians); 0 plunges straight down.
    pub ramp_angle: f64,
}

/// A V-carve toolpath and the warnings its cut leaves (see [`vcarve`]).
#[derive(Clone, Debug, PartialEq)]
pub struct VCarveReport {
    pub path: Toolpath,
    pub warnings: Vec<String>,
}

/// The largest offset distance at which `shape` still has a loop (its inradius), to a small
/// tolerance. `shape.offset(0)` is the boundary and is never empty.
fn inradius(shape: &Shape) -> Result<f64> {
    let mut hi = 1.0;
    for _ in 0..64 {
        if shape.offset(hi)?.is_empty() || hi > MAX_COORD {
            break;
        }
        hi *= 2.0;
    }
    if shape.offset(hi)?.is_empty() {
        let (mut lo, mut hi) = (0.0, hi);
        for _ in 0..64 {
            let mid = (lo + hi) * 0.5;
            if shape.offset(mid)?.is_empty() {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        return Ok(lo);
    }
    Ok(hi)
}

/// The point a ring stands for when its whole extent is under half a step: the centre of its
/// bounds. The last offset of a shrinking region is a loop smaller than the sampling step — cut
/// it as the apex, not as a tiny circle round it.
fn ring_point(lp: &[Piece], step: f64) -> Option<Vec2> {
    let (mut lo, mut hi) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
    for piece in lp {
        let (a, b) = piece.bounds();
        lo = Vec2::new(lo.x.min(a.x), lo.y.min(a.y));
        hi = Vec2::new(hi.x.max(b.x), hi.y.max(b.y));
    }
    ((hi - lo).len() < step * 0.5).then(|| (lo + hi) * 0.5)
}

/// The warning a V-carve carries when a stroke is narrower than the bit's tip.
const NARROW_STROKE: &str = "the narrowest stroke is smaller than the tip, so the bit cannot V-cut it";

/// V-carves the closed `regions` with a conical (V) bit.
///
/// The bit's cone touches the boundary at the surface when its centre is one tip radius inside,
/// and a ring offset `s` from the boundary is cut at depth `(s − tip radius) · cot(half angle)`
/// (right-cone geometry: the cone widens by `depth · tan(half angle)` past the tip). The ridge
/// between opposite walls is the medial axis, which the deepest (inradius) ring approximates.
/// Rings continue past the depth limit's reach at that depth, so a middle wider than the bit
/// reaches is cleared flat at the depth limit; a ring that shrinks to a dot is cut as one point.
pub fn vcarve(regions: &[Region2], tool: &Tool, params: &VCarveParams, cut: &Cut) -> Result<VCarveReport> {
    tool.validate()?;
    cut.validate()?;
    if tool.kind != ToolKind::VBit {
        return Err(CamError::Unsupported("v-carve needs a V bit".into()));
    }
    if !(params.depth_limit > 0.0) || !params.depth_limit.is_finite() {
        return invalid("the depth limit must be above 0");
    }
    if !(params.depth_limit <= tool.flute_length + 1e-9) {
        return invalid("the depth limit must be at most the tool's flute length");
    }
    let mut step = params.step;
    if !(step > 0.0) || !step.is_finite() {
        return invalid("the step must be above 0");
    }
    step = step.max(1e-3);
    check_ramp(params.ramp_angle)?;

    let angle = tool.included_angle.unwrap_or(90.0);
    let tip_r = tool.tip_diameter.unwrap_or(0.0) * 0.5;
    let half = (angle * 0.5).to_radians();
    let tan_half = half.det_tan();

    let shape = Shape::from_regions(regions, params.tolerance)?;
    let mut warnings = Vec::new();

    // The tip's radius is the least the cone reaches: a stroke narrower than the tip cannot be
    // V-cut. A component whose inradius is at or below the tip radius vanishes at the tip-radius
    // offset, and a neck narrower than the tip splits a loop; both are flagged, and the
    // components that fit are still cut.
    let boundary_loops = shape.loops().len();
    let mut narrow = false;
    let mut rings: Vec<(f64, Vec<Vec<Piece>>)> = Vec::new();
    let mut k = 0usize;
    loop {
        let s = tip_r + k as f64 * step;
        let ring = shape.offset(s)?;
        if ring.is_empty() {
            break;
        }
        if k == 0 && ring.len() > boundary_loops {
            narrow = true;
        }
        rings.push((s, ring));
        k += 1;
        if rings.len() > MAX_RINGS {
            return Err(CamError::TooLarge(format!("the v-carve needs more than {MAX_RINGS} rings; use a larger step")));
        }
    }
    if rings.is_empty() {
        // The whole region is narrower than the tip: nothing can be V-cut.
        warnings.push(NARROW_STROKE.into());
        return Ok(VCarveReport { path: Builder::new(cut).finish()?, warnings });
    }

    // One final ring per connected component reaches that component's inradius, so a smaller
    // disconnected part still gets its ridge cut (the global inradius is only the largest
    // component's). A component narrower than the tip is flagged here too.
    for region in regions {
        let one = Shape::from_regions(std::slice::from_ref(region), params.tolerance)?;
        let s_i = inradius(&one)?;
        if s_i <= tip_r {
            narrow = true;
            continue;
        }
        // The component's deepest stepped ring; the inradius itself when the step falls short.
        let last_stepped = tip_r + ((s_i - tip_r) / step).floor() * step;
        if s_i > last_stepped + 1e-9 {
            let ring = one.offset(s_i)?;
            if !ring.is_empty() {
                rings.push((s_i, ring));
            }
        }
    }
    rings.sort_by(|a, b| a.0.total_cmp(&b.0));
    if narrow {
        warnings.push(NARROW_STROKE.into());
    }

    let top = cut.heights.top;
    let mut b = Builder::new(cut);
    let mut down: Option<Vec2> = None;
    for (s, loops) in &rings {
        let z = top - ((s - tip_r) / tan_half).clamp(0.0, params.depth_limit);
        // The cone's radius at the surface: the ring's offset, or the depth limit's reach once
        // the rings pass it and clear the middle flat.
        let wall = tip_r + (top - z) * tan_half;
        for lp in loops {
            // A ring shrunk to a dot is the apex: plunge there, rather than cut a loop round it.
            if let Some(at) = ring_point(lp, step) {
                match down {
                    Some(from) if link_is_clear(&shape, from, at, wall, tip_r) => b.cut_to(at, z)?,
                    _ => {
                        b.travel_to(at)?;
                        b.plunge_to(z)?;
                    }
                }
                down = Some(at);
                continue;
            }
            let lp = start_near(lp, down.unwrap_or_default());
            let Some(first) = lp.first() else { continue };
            let start = first.start();
            match down {
                Some(from) if link_is_clear(&shape, from, start, wall, tip_r) => b.cut_to(start, z)?,
                _ => {
                    b.travel_to(start)?;
                    b.plunge_to(top)?;
                    b.ramp_loop(&lp, z, params.ramp_angle)?;
                }
            }
            b.cut_loop(&lp, z)?;
            b.cut_to(start, z)?;
            down = Some(start);
        }
    }
    let path = b.finish()?;

    // The cone must never cross the boundary: at every sample its widest point (at the surface)
    // stays inside the region.
    for (p, cutting) in path.points(params.tolerance) {
        if cutting && p.z < top - 1e-9 {
            let r = tip_r + (top - p.z) * tan_half;
            if !shape.clear(Vec2::new(p.x, p.y), r) {
                return Err(CamError::Unsafe("the V bit gouges the boundary".into()));
            }
        }
    }

    Ok(VCarveReport { path, warnings })
}
