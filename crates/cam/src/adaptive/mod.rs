//! Engagement-driven clearing.
//!
//! The path stops following fixed offsets. From the area still uncut at a depth, each pass is
//! cut at a step into material chosen from the **measured** engaged arc: the closed-form advance
//! of a straight wall is only the starting candidate, a candidate pass is measured along its whole
//! length with [`crate::engagement`], and the largest step whose measurement stays under the
//! limit is the one taken. Where no step can hold the limit a circular loop is cut instead;
//! between passes the tool links through cleared ground or retracts and rapids in air; and what
//! is left when the stepping stops is reported as rest, per depth, with a warning.
//!
//! # What each depth level does
//!
//! 1. The region the tool centre may occupy — the area inset by the tool radius and the wall
//!    allowance, islands grown the same way — is found with [`Shape::offset`]; empty, the tool
//!    does not fit.
//! 2. The level is entered at the centre of the largest circle that fits in that region, and
//!    among equally large circles at the one nearest the region's centroid, so the entry turns
//!    and moves with the input.
//! 3. The **wall ring** is cut: the region's own boundary, the one pass whose material cannot be
//!    reached in any other order because nothing is cleared yet. Its moves, and the descent into
//!    the level, are this operation's entry set; the acceptance exempts them, and nothing else.
//! 4. Then, while the stock is wider than the shortest useful cut, a pass follows the boundary of
//!    the remaining stock at the chosen step: the remaining region is grown by the step, clipped
//!    to the region the centre may occupy, and its boundary is cut. The pass is measured and its
//!    step halved while it is refused; at the shortest step a loop clears the blocked place.
//! 5. Whatever is left per level is [`RestLevel`], with a [`Warning`] saying whether it is
//!    material no cutter reaches or a step that gave up. The whole level is then judged once at
//!    the acceptance's own sampling, with the whole level as context; that judgement sets the
//!    feeds, is what [`Stats::max_arc`] reports, and refuses a cut over the limit with a typed
//!    error rather than handing the path out.
//!
//! # Guards
//!
//! Every parameter is validated ([`AdaptiveParams`]). Degenerate geometry is refused with a
//! message: an empty area, no usable width, a boundary loop that crosses itself, an island
//! touching the area's wall, non-finite coordinates, a tool that does not fit. Every loop of the
//! generator is bounded — attempts per pass, passes per level, moves per path — and every bound
//! is an error, never a hang. No `unwrap`, `expect`, `panic` or `unsafe`: the crate denies them.

use cad_geom::det::DetMath;
use std::f64::consts::{PI, TAU};

use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::check::verify;
use crate::engagement::{EngagementParams, MAX_SAMPLES, engagement, radial_depth};
use crate::limited::ANGLE_SLACK;
use crate::offset::{Shape, reversed};
use crate::path::{MAX_MOVES, Move, Toolpath};
use crate::piece::Piece;
use crate::region::{MIN_AREA, Region, sweep};
use crate::stock::Stock;
use crate::tool::Tool;
use crate::{CamError, Result, invalid};

mod entry;
mod feed;
mod link;
mod loops;
mod params;
mod stepper;

#[cfg(test)]
pub(crate) use feed::chip_thinning;
#[cfg(test)]
pub(crate) use loops::{far_point, full_turn};
pub use params::{AdaptiveParams, MAX_STEPS};
#[cfg(test)]
pub(crate) use stepper::measure as measure_candidate;

/// Most attempts at one pass before its blocked place is given to a loop (or to rest).
const MAX_ATTEMPTS: usize = 8;
/// Remaining area below which a level counts as cleared (mm²).
const CLEARED_AREA: f64 = 1e-6;
/// Most moves one exact stock sweep takes at once.
const STOCK_CHUNK: usize = 4;
/// Most moves one run of the measurement's context holds: short runs keep the box a measurement
/// filters them by tight, so a cut on one side of a part does not drag the other side in.
const RUN_MOVES: usize = 4;
/// How far from a candidate a run of the path may lie and still be in the measurement's context,
/// in tool radii. A swept piece only changes what the cutter engages within a radius of its rim,
/// so twice the tool radius would do; a wider margin costs a little time and reads a few passes
/// on the far side of a corner that the narrower one missed.
const CONTEXT_MARGIN: f64 = 4.0;
/// Most boundary pieces the input may have.
const MAX_INPUT_PIECES: usize = 20_000;
/// A move shorter than this does not travel in XY (mm).
const STILL: f64 = 1e-9;

/// What a move is for. Only [`Tag::Cut`] moves are held to the engaged-arc limit; the entry set
/// is the descent and the wall ring of each level, and the links are the moves between cuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tag {
    Entry,
    Cut,
    Link,
}

/// What a pass is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassKind {
    /// The wall ring and the descent into a level.
    Entry,
    /// A pass that follows the boundary of the remaining stock.
    Cut,
    /// A circular loop where no step could hold the limit.
    Loop,
}

/// One pass of the generated path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pass {
    /// The depth it is cut at (work coordinates, mm).
    pub z: f64,
    pub kind: PassKind,
    /// The step into material it aimed for (mm); 0 for the wall ring.
    pub step: f64,
    /// Its first move in [`AdaptiveResult::path`].
    pub first_move: usize,
    /// How many moves it is.
    pub moves: usize,
}

/// What is left at one depth level.
#[derive(Clone, Debug, PartialEq)]
pub struct RestLevel {
    pub z: f64,
    /// The uncut region, as exact loops.
    pub region: Vec<Region2>,
    /// Its area (mm²).
    pub area: f64,
}

/// Something the caller should know about a plan that still finished.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Warning {
    /// Material the cutter cannot reach at this level (mm²): the sharpest corners, where no
    /// cutter centre puts the tool into the material. It is in the rest, and no path could take it.
    UnreachableLeft { z: f64, area: f64 },
    /// Material left standing because a wall allowance was asked for (mm²). It is reachable: the
    /// caller asked for it to be left, and [`AdaptiveParams::wall_allowance`] is where to lower it.
    AllowanceLeft { z: f64, area: f64, allowance: f64 },
    /// The stepping stopped with reachable material left (mm²), because no step or loop could
    /// hold the limit there.
    LevelStopped { z: f64, area: f64 },
    /// The reachable material left is narrower than the shortest useful cut.
    NarrowLeft { z: f64, area: f64 },
}

impl Warning {
    /// What the caller is told, as one line: the depth and the area first, then the cause. The
    /// commands return this text, so a reader never has to know which warning it came from.
    pub fn message(&self) -> String {
        match self {
            Warning::UnreachableLeft { z, area } => format!("at Z {z:.2} mm: {area:.2} mm² in corners the cutter cannot reach"),
            Warning::AllowanceLeft { z, area, allowance } => {
                format!("at Z {z:.2} mm: {area:.2} mm² left standing for the {allowance:.2} mm wall allowance")
            }
            Warning::LevelStopped { z, area } => format!("at Z {z:.2} mm: {area:.2} mm² reachable and left, as no step or loop held the limit"),
            Warning::NarrowLeft { z, area } => format!("at Z {z:.2} mm: {area:.2} mm² left, narrower than the shortest cut"),
        }
    }
}

/// What a plan did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Passes that follow the remaining stock (the wall rings are entries, not steps).
    pub steps: usize,
    /// Circular loops cut where a step could not hold the limit.
    pub loops: usize,
    /// Link moves: rapids in air and feeds through cleared ground.
    pub links: usize,
    /// Distance travelled at feed (mm).
    pub cut_length: f64,
    /// The largest engaged arc over the held moves (radians), from the one judgement of every
    /// level at the acceptance's own sampling — the same number the acceptance measures.
    pub max_arc: f64,
}

/// A generated path, what it did, and what it left.
#[derive(Clone, Debug, PartialEq)]
pub struct AdaptiveResult {
    /// The moves, in order.
    pub path: Toolpath,
    /// Its passes, in order.
    pub passes: Vec<Pass>,
    /// What is left at each depth that has any, with the region it is.
    pub rest: Vec<RestLevel>,
    /// Anything the caller should know.
    pub warnings: Vec<Warning>,
    pub stats: Stats,
    /// Move indices the limit may be exceeded at: the descents and wall rings of every level.
    pub entry_moves: Vec<usize>,
    /// Move indices of the links.
    pub link_moves: Vec<usize>,
}

/// One pass already cut, kept as context for the measurements that follow it.
struct Run {
    /// Where its first move is in the path.
    at: usize,
    moves: Vec<Move>,
    /// Where the tool was before its first move.
    from: Vec3,
    bounds: (Vec2, Vec2),
}

/// What a solver keeps while it generates one level.
struct Planner<'a> {
    tool: &'a Tool,
    params: &'a AdaptiveParams,
    r: f64,
    wall: f64,
    limit: f64,
    bound: f64,
    tol: f64,
    shape: Shape,
    allowed: Vec<Vec<Piece>>,
    allowed_shape: Shape,
    material: Vec<Region2>,
    moves: Vec<Move>,
    froms: Vec<Vec3>,
    tags: Vec<Tag>,
    /// The largest measured engaged arc of each move, from the acceptance-sampled judgement.
    arcs: Vec<f64>,
    runs: Vec<Run>,
    pos: Option<Vec3>,
    remaining: Region,
    remaining_shape: Option<Shape>,
    machinable: Region,
    stock: Stock,
    /// Whether the exact stock has given up on this level and the bounded model is carrying it.
    stock_lost: bool,
    levels: Vec<f64>,
    unreachable: Region,
    /// What the wall allowance leaves standing: reachable, and left on purpose.
    allowance: Region,
    /// Where the level's moves have already been swept into the remaining region.
    swept_from: usize,
    /// Where the current level's moves start.
    level_from: usize,
    spans: Vec<(usize, usize)>,
    passes: Vec<Pass>,
    rest: Vec<RestLevel>,
    warnings: Vec<Warning>,
    steps: usize,
    last_step: f64,
    /// The target's own lowest corner; positions are compared relative to it.
    origin: Vec2,
    loops: usize,
}

/// Where a pass stopped.
enum Outcome {
    Accepted,
    Done,
    Blocked { at: Vec3 },
}

/// A point to come back to when a pass is refused.
#[derive(Clone, Copy)]
struct Snap {
    moves: usize,
    arcs: usize,
    froms: usize,
    tags: usize,
    runs: usize,
    pos: Option<Vec3>,
    passes: usize,
}

/// Clears `area` (with `islands` cut away) so the measured engaged arc stays under
/// `params.max_arc` wherever it can, and reports what is left.
pub fn plan(area: &[Region2], islands: &[Region2], tool: &Tool, params: &AdaptiveParams) -> Result<AdaptiveResult> {
    params.validate(tool)?;
    let tol = params.tolerance;
    if area.is_empty() {
        return invalid("there is no area to clear");
    }
    check_loops(area, "area", tol)?;
    check_loops(islands, "island", tol)?;
    let area_region = union_all(area, tol)?;
    if area_region.is_empty() {
        return invalid("there is no area to clear");
    }
    let area_shape = Shape::from_regions(&area_region.to_regions(), tol)?;
    let islands_region = union_all(islands, tol)?;
    let target = if islands_region.is_empty() {
        area_region
    } else {
        // An island that touches the area's wall is a hole open to the boundary, which the
        // remaining-region arithmetic cannot carry and no cutter can clear round.
        let inset = tol.max(1e-6);
        for lp in region_loops(&islands_region, tol)? {
            for p in loop_samples(&lp) {
                if !area_region.contains(p) || area_shape.dist(p) <= inset {
                    return invalid("an island touches the area's wall");
                }
            }
        }
        let cut = context("cutting the islands away", area_region.difference(&islands_region))?;
        if cut.is_empty() {
            return invalid("the islands leave no area to clear");
        }
        cut
    };
    let r = tool.radius();
    let wall = r + params.wall_allowance;
    let material = target.to_regions();
    let shape = Shape::from_regions(&material, tol)?;
    let allowed = shape.offset(wall)?;
    if allowed.is_empty() {
        return invalid("the tool does not fit the area");
    }
    let allowed_region = Region::from_loops(allowed.clone())?;
    let allowed_shape = Shape::from_regions(&allowed_region.to_regions(), tol)?;
    // The stock the remaining region tracks is what the tool can actually reach: the area within
    // a tool radius of where its centre may go. A sharp pocket corner is outside it — no cutter
    // reaches there — and growing that corner would make a 270-degree arc the exact booleans
    // cannot carry. The rest report puts it back as unreachable material.
    let reach = Shape::from_regions(&allowed_region.to_regions(), tol)?.offset(-r)?;
    let machinable = reachable_with(&target, &reach)?;
    if machinable.is_empty() {
        return invalid("the tool does not fit the area");
    }
    // What a wall allowance leaves is not the same as what no cutter reaches: the first is
    // reachable and deliberately left, the second no path can take. They are measured apart so the
    // report can say which it is.
    let (unreachable, allowance) = if params.wall_allowance > 0.0 {
        // The same arithmetic with no allowance: the material the tool reaches when its centre may
        // come a tool radius from the wall. What is reachable there and is not reachable with the
        // allowance is what the allowance leaves standing.
        let plain_allowed = shape.offset(r)?;
        let plain = if plain_allowed.is_empty() {
            Region::default()
        } else {
            let plain_region = Region::from_loops(plain_allowed)?;
            let plain_reach = Shape::from_regions(&plain_region.to_regions(), tol)?.offset(-r)?;
            reachable_with(&target, &plain_reach)?
        };
        let left = context("finding what the wall allowance leaves", plain.difference(&machinable))?;
        (context("finding what no cutter reaches", target.difference(&plain))?, left)
    } else {
        (context("finding what no cutter reaches", target.difference(&machinable))?, Region::default())
    };
    let levels = params::levels(params)?;
    let stock = Stock::new(&machinable.to_regions(), tool, &levels, tol)?;
    let entry = entry::pole(&allowed_region, &shape, wall, r)?;
    let mut planner = Planner {
        tool,
        params,
        r,
        wall,
        limit: params.max_arc,
        bound: params.max_arc + ANGLE_SLACK,
        tol,
        shape,
        allowed,
        allowed_shape,
        material,
        moves: Vec::new(),
        froms: Vec::new(),
        tags: Vec::new(),
        arcs: Vec::new(),
        runs: Vec::new(),
        pos: None,
        remaining: machinable.clone(),
        remaining_shape: None,
        machinable: machinable.clone(),
        stock,
        stock_lost: false,
        levels: levels.clone(),
        unreachable,
        allowance,
        swept_from: 0,
        level_from: 0,
        spans: Vec::new(),
        passes: Vec::new(),
        rest: Vec::new(),
        warnings: Vec::new(),
        steps: 0,
        last_step: 0.0,
        origin: entry::origin(&target),
        loops: 0,
    };
    for (level, &z) in levels.iter().enumerate() {
        planner.level(level, z, entry)?;
    }
    planner.finish()
}

impl<'a> Planner<'a> {
    fn clearance(&self) -> f64 {
        self.params.cut.heights.clearance
    }

    fn retract_z(&self) -> f64 {
        self.params.cut.heights.retract
    }

    fn link_feed(&self) -> f64 {
        self.params.cut.feeds.cut.min(self.params.max_feed)
    }

    fn emit(&mut self, m: Move, tag: Tag) -> Result<()> {
        if self.moves.len() >= MAX_MOVES {
            return Err(CamError::TooLarge(format!("the toolpath has more than {MAX_MOVES} moves")));
        }
        let from = match (self.pos, m.target()) {
            (Some(q), _) => q,
            (None, Some(to)) => to,
            (None, None) => Vec3::new(0.0, 0.0, self.clearance()),
        };
        self.moves.push(m);
        self.froms.push(from);
        self.tags.push(tag);
        self.arcs.push(0.0);
        if let Some(to) = m.target() {
            self.pos = Some(to);
        }
        Ok(())
    }

    /// Whether a cutter centre at `p` stays inside the region the centre may occupy.
    fn clear(&self, p: Vec2) -> Result<()> {
        if !p.is_finite() {
            return invalid("a cutter centre is not a finite point");
        }
        if !self.shape.clear(p, (self.wall - 1e-4).max(0.0)) {
            return Err(CamError::Unsafe(format!("a cutter centre at ({:.3}, {:.3}) leaves the allowed area", p.x, p.y)));
        }
        Ok(())
    }

    fn cut_to(&mut self, p: Vec2, z: f64, tag: Tag) -> Result<()> {
        self.clear(p)?;
        if self.pos.is_some_and(|q| Vec2::new(q.x, q.y).dist(p) <= STILL && (q.z - z).abs() <= 1e-9) {
            return Ok(());
        }
        let feed = self.link_feed();
        self.emit(Move::Feed { to: p.extend(z), feed }, tag)
    }

    /// Cuts along `piece` from depth `z0` to `z1`.
    ///
    /// An arc wider than the tool is a circular move, split so none comes near a full turn. An
    /// arc no wider than the tool is followed in chords within the chord tolerance instead: the
    /// disc passes through that arc's centre, and the area it sweeps has cusps that lines and
    /// arcs cannot express, which the stock's own sweep refuses. The chords are the same path the
    /// measurement sees, and each is a straight stadium the sweep can carry.
    fn cut_piece(&mut self, piece: &Piece, z0: f64, z1: f64, tag: Tag) -> Result<()> {
        self.clear(piece.point_at(0.5))?;
        match *piece {
            Piece::Line { b, .. } => self.cut_to(b, z1, tag),
            Piece::Arc { c, r: rho, sweep, .. } => {
                if rho > self.r + 1e-9 {
                    // Halves, so no arc move comes near a full turn.
                    let parts = if sweep.abs() > PI { 2 } else { 1 };
                    for k in 1..=parts {
                        let t = k as f64 / parts as f64;
                        let to = piece.point_at(t).extend(z0 + (z1 - z0) * t);
                        self.clear(Vec2::new(to.x, to.y))?;
                        let feed = self.link_feed();
                        self.emit(Move::Arc { to, center: c, ccw: sweep > 0.0, feed }, tag)?;
                    }
                    Ok(())
                } else {
                    // A chord of a circular boundary is off it by its sagitta, and which way that
                    // falls decides the whole thing. Where the region is inside the arc's circle —
                    // a convex wall, a rounded corner of the part, a round pocket — the centre has
                    // to stay inside the circle, so the chords are inscribed in it and are off by
                    // the sagitta inwards, towards the material, which the tolerance allows and
                    // nothing else would. Where the region is outside the circle — a reflex corner
                    // of the part, a star tip, the inner wall of a slot — inwards is a gouge, so
                    // the chords there are tangent to the circle, their vertices on the radius that
                    // puts every edge against the arc, and the path is off outwards where it costs
                    // nothing.
                    let step = stepper::chord_step(rho, self.tol);
                    let by_length = ((sweep.abs() * rho) / step).ceil();
                    let by_angle = (sweep.abs() / (PI * 0.5)).ceil();
                    let n = by_length.max(by_angle).clamp(1.0, 4096.0) as usize;
                    let delta = sweep / n as f64;
                    let Some(a0) = piece_angle0(piece) else {
                        return self.cut_to(piece.end(), z1, tag);
                    };
                    if self.arc_is_concave(piece) {
                        let reach = rho / (delta * 0.5).det_cos();
                        for k in 0..=n {
                            let t = k as f64 / n as f64;
                            let to = c + Vec2::from_angle(a0 + sweep * t) * reach;
                            self.cut_to(to, z0 + (z1 - z0) * t, tag)?;
                        }
                        // Back onto the boundary at the arc's true end: the next piece starts
                        // there, and a chord that ended at the enlarged vertex would not.
                        self.cut_to(piece.end(), z1, tag)
                    } else {
                        for k in 1..=n {
                            let t = k as f64 / n as f64;
                            let to = c + Vec2::from_angle(a0 + sweep * t) * rho;
                            self.cut_to(to, z0 + (z1 - z0) * t, tag)?;
                        }
                        Ok(())
                    }
                }
            }
        }
    }

    /// Whether the allowed region lies outside `piece`'s circle, which makes the arc a reflex
    /// (concave) corner whose chords must be circumscribed rather than inscribed.
    ///
    /// The two sides are tested just off the arc's midpoint, far enough to be clear of the chord
    /// tolerance and near enough to still be the same corner: a convex wall has the region on the
    /// inside only, a reflex corner on the outside only. Anything else — a sliver so thin that both
    /// sides or neither are inside — is treated as convex, which keeps the centre on the circle and
    /// lets the final check refuse it rather than gouging.
    fn arc_is_concave(&self, piece: &Piece) -> bool {
        let Piece::Arc { c, r: rho, .. } = *piece else { return false };
        if !(rho > 0.0) || !rho.is_finite() {
            return false;
        }
        let mid = piece.point_at(0.5);
        let offset = mid - c;
        let len = offset.len();
        if !(len > 0.0) || !len.is_finite() {
            return false;
        }
        let dir = offset / len;
        let eps = (rho * 0.05).clamp(1e-4, 0.2);
        let inside_side = self.allowed_shape.inside(c + dir * (rho - eps), eps);
        let outside_side = self.allowed_shape.inside(c + dir * (rho + eps), eps);
        outside_side && !inside_side
    }

    /// Up to the clearance height, if the tool is below it.
    fn retract(&mut self) -> Result<()> {
        match self.pos {
            Some(q) if q.z < self.clearance() - 1e-9 => {
                let to = Vec3::new(q.x, q.y, self.clearance());
                self.emit(Move::Rapid { to }, Tag::Link)
            }
            _ => Ok(()),
        }
    }

    /// Straight up to the clearance height and across to `p` in air.
    fn rapid_to(&mut self, p: Vec2) -> Result<()> {
        self.retract()?;
        if self.pos.is_some_and(|q| Vec2::new(q.x, q.y).dist(p) <= STILL) {
            return Ok(());
        }
        let to = p.extend(self.clearance());
        self.emit(Move::Rapid { to }, Tag::Link)
    }

    /// Straight down to `z` at the current position, as an entry.
    fn plunge_to(&mut self, z: f64) -> Result<()> {
        let Some(q) = self.pos else {
            return Err(CamError::Unsafe("a plunge before the first positioning move".into()));
        };
        if q.z > self.retract_z() + 1e-9 {
            let to = Vec3::new(q.x, q.y, self.retract_z());
            self.emit(Move::Rapid { to }, Tag::Link)?;
        }
        if self.pos.is_some_and(|p| p.z > z + 1e-9) {
            let to = Vec3::new(q.x, q.y, z);
            let feed = self.params.cut.feeds.plunge.min(self.params.max_feed);
            self.emit(Move::Feed { to, feed }, Tag::Entry)?;
        }
        Ok(())
    }

    /// Down to `z` along `lp`, no steeper than `angle`, round as often as that takes; the tool
    /// ends where the loop starts. Straight down when there is no angle or the loop is too short.
    fn ramp_along(&mut self, lp: &[Piece], z: f64, angle: f64) -> Result<()> {
        let Some(from) = self.pos.map(|p| p.z) else {
            return Err(CamError::Unsafe("a ramp before the first positioning move".into()));
        };
        let drop = from - z;
        if !(drop > 1e-9) {
            return Ok(());
        }
        let length: f64 = lp.iter().map(Piece::length).sum();
        let laps = (drop / angle.det_tan() / length - 1e-9).ceil().max(1.0);
        if !(angle > 0.0) || !(length > 1e-3) || !(laps <= 2000.0) {
            return self.plunge_to(z);
        }
        let total = laps * length;
        let mut done = 0.0;
        for _ in 0..laps as usize {
            for piece in lp {
                let z0 = from - drop * done / total;
                done += piece.length();
                let z1 = from - drop * (done / total).min(1.0);
                self.cut_piece(piece, z0, z1, Tag::Entry)?;
            }
        }
        match self.pos {
            Some(p) => {
                let at = Vec2::new(p.x, p.y);
                self.cut_to(at, z, Tag::Entry)
            }
            None => Ok(()),
        }
    }

    /// The arc a plunge at `at`, down to `z`, engages with the loops already cut at that depth in
    /// the path before it — the descent itself is the last move, so that is what is measured.
    fn plunge_arc(&self, at: Vec2, z: f64) -> Result<f64> {
        let point = (at, at);
        let mut context: Vec<(&[Move], Vec3)> = Vec::new();
        for run in &self.runs {
            if stepper::near(run.bounds, point, CONTEXT_MARGIN * self.r) {
                context.push((run.moves.as_slice(), run.from));
            }
        }
        let start = Vec3::new(at.x, at.y, self.clearance());
        let cand = vec![Move::Feed { to: at.extend(z), feed: self.params.cut.feeds.plunge }];
        let found = stepper::measure(&self.material, self.tool, &context, start, &cand, self.bound, stepper::gate_step(self.r))?;
        Ok(found.iter().map(|(_, arc, _)| *arc).fold(0.0, f64::max))
    }

    fn snapshot(&self) -> Snap {
        Snap {
            moves: self.moves.len(),
            froms: self.froms.len(),
            tags: self.tags.len(),
            runs: self.runs.len(),
            arcs: self.arcs.len(),
            pos: self.pos,
            passes: self.passes.len(),
        }
    }

    fn rollback(&mut self, s: Snap) {
        self.moves.truncate(s.moves);
        self.froms.truncate(s.froms);
        self.tags.truncate(s.tags);
        self.runs.truncate(s.runs);
        self.arcs.truncate(s.arcs);
        self.passes.truncate(s.passes);
        self.pos = s.pos;
    }

    /// Measures the moves from `from` against the earlier passes near them.
    ///
    /// The context is every earlier pass whose box is within a diameter of the candidate's: an
    /// earlier cut further away cannot sweep any rim point the candidate sees, and leaving one out
    /// could only make the measurement read *more* material, never less. Whole passes, not a fixed
    /// window of moves: a window shorter than the distance to the last cut that matters refuses
    /// steps that are in fact valid, and the L's thin arms are exactly that case.
    fn measure_new(&self, from: usize, step: f64) -> Result<Vec<stepper::Found>> {
        let Some(cand) = self.moves.get(from..) else {
            return invalid("the measurement asks for moves the path does not have");
        };
        let bounds = stepper::box_of_moves(cand);
        let mut context: Vec<(&[Move], Vec3)> = Vec::new();
        for run in &self.runs {
            if run.at < from && stepper::near(run.bounds, bounds, CONTEXT_MARGIN * self.r) {
                context.push((run.moves.as_slice(), run.from));
            }
        }
        let start = self.froms.get(from).copied().unwrap_or_else(|| Vec3::new(0.0, 0.0, self.clearance()));
        stepper::measure(&self.material, self.tool, &context, start, cand, self.bound, step)
    }

    /// Keeps the moves from `from` as a run of the context for the measurements that follow.
    fn record_run(&mut self, from: usize) {
        let mut k = from;
        while k < self.moves.len() {
            let to = (k + RUN_MOVES).min(self.moves.len());
            let Some(moves) = self.moves.get(k..to) else { break };
            let bounds = stepper::box_of_moves(moves);
            let start = self.froms.get(k).copied().unwrap_or_else(|| Vec3::new(0.0, 0.0, self.clearance()));
            self.runs.push(Run { at: k, moves: moves.to_vec(), from: start, bounds });
            k = to;
        }
    }

    /// Cuts one closed loop at `z`, entering it and linking to it as the current position and the
    /// cleared ground allow.
    fn traverse(&mut self, lp: &[Piece], z: f64, tag: Tag) -> Result<()> {
        let Some(first) = lp.first() else { return Ok(()) };
        let start = first.start();
        let at_start = self.pos.is_some_and(|q| Vec2::new(q.x, q.y).dist(start) <= 1e-6 && (q.z - z).abs() <= 1e-6);
        if !at_start {
            let clear = match (self.pos, self.remaining_shape.as_ref()) {
                (Some(q), Some(rs)) => {
                    let here = Vec2::new(q.x, q.y);
                    (q.z - z).abs() <= 1e-6
                        && here.dist(start) > STILL
                        && link::straight_is_clear(&self.remaining, rs, &self.shape, here, start, self.wall, self.r)
                }
                _ => false,
            };
            if clear {
                let feed = self.link_feed();
                self.emit(Move::Feed { to: start.extend(z), feed }, Tag::Link)?;
            } else {
                self.rapid_to(start)?;
                let plunge = self.plunge_arc(start, z)?;
                match entry::descent(plunge, self.bound, self.params.ramp_angle) {
                    entry::Descent::Plunge => self.plunge_to(z)?,
                    entry::Descent::Ramp(angle) => {
                        // Down to the retract height in air first: a ramp from the clearance
                        // height would be a drop of the whole height at the ramp angle.
                        if self.pos.is_some_and(|q| q.z > self.retract_z() + 1e-9) {
                            let to = Vec3::new(start.x, start.y, self.retract_z());
                            self.emit(Move::Rapid { to }, Tag::Link)?;
                        }
                        self.ramp_along(lp, z, angle)?
                    }
                }
            }
        }
        let closed = lp.last().is_some_and(|p| p.end().dist(start) <= 1e-6);
        for piece in lp {
            self.cut_piece(piece, z, z, tag)?;
        }
        if closed {
            self.cut_to(start, z, tag)?;
        }
        Ok(())
    }

    /// Sweeps what the level has cut since the last sweep into the remaining region.
    ///
    /// The exact stock is the first attempt: [`Stock`]'s own sweep of the increment and its
    /// difference, which on the L agrees with the target less the swept path to the micrometre
    /// (391.769, 298.884, 212.504, 132.631 mm² after the ring and three passes). The stock can
    /// only carry a difference that closes, though, and the pass contour is an exact offset of the
    /// remaining boundary: at a pocket's sharp corners the swept region's vertices land on the
    /// remaining's own edges, and the exact winding test then has to decide a piece by a ray that
    /// runs through them. So when the stock's difference is refused, the same sweep is tried
    /// again moved a few microns — far below the tool's own tolerance — which makes every
    /// crossing transverse again; and only if that is refused too is the advance modelled by
    /// eroding the boundary by the step. What the path actually cuts is judged by the measurement
    /// either way.
    fn sweep_into_remaining(&mut self, level: usize) -> Result<()> {
        let up_to = self.moves.len();
        if up_to <= self.swept_from {
            return Ok(());
        }
        if !self.stock_lost {
            // Small increments: the exact union of a whole pass at once costs the square of its
            // pieces, and a cutter's pass is hundreds of them.
            let mut done = self.swept_from;
            while done < up_to {
                let next = (done + STOCK_CHUNK).min(up_to);
                let path = Toolpath { moves: std::mem::take(&mut self.moves) };
                let cut = self.stock.cut_to(level, &path, next);
                self.moves = path.moves;
                if cut.is_err() {
                    self.stock_lost = true;
                    break;
                }
                done = next;
            }
            if !self.stock_lost {
                self.swept_from = up_to;
                self.remaining = self.stock.remaining(level)?.clone();
                return Ok(());
            }
        }
        let start = self.froms.get(self.swept_from).copied().unwrap_or_else(|| Vec3::new(0.0, 0.0, self.levels[level]));
        let mut moves = Vec::with_capacity(up_to - self.swept_from + 1);
        moves.push(Move::Rapid { to: start });
        moves.extend_from_slice(&self.moves[self.swept_from..up_to]);
        for d in [Vec2::ZERO, Vec2::new(1.3e-3, 2.7e-3), Vec2::new(-1.9e-3, -0.7e-3)] {
            let shifted_moves: Vec<Move> = moves.iter().map(|m| shifted(m, d)).collect();
            let Ok(swept) = sweep(&Toolpath { moves: shifted_moves }, self.tool, self.levels[level]) else {
                continue;
            };
            if swept.is_empty() {
                continue;
            }
            if let Ok(rest) = self.remaining.difference(&swept) {
                self.remaining = rest;
                self.swept_from = up_to;
                return Ok(());
            }
        }
        // Both differences refused: the advance is the boundary moved in by what the pass left.
        self.remaining = self.eroded(self.advance(level));
        self.swept_from = up_to;
        Ok(())
    }

    /// The advance into material the level's last pass aimed for, for the bounded model: the wall
    /// ring leaves a band a radius wide, every pass its own step.
    fn advance(&self, level: usize) -> f64 {
        let _ = level;
        self.last_step.max(self.params.min_cut)
    }

    /// The remaining region with its boundary moved in by `d`, or the region itself if that
    /// cannot be carried either.
    fn eroded(&self, d: f64) -> Region {
        Shape::from_regions(&self.remaining.to_regions(), self.tol)
            .and_then(|s| s.offset(d))
            .and_then(Region::from_loops)
            .unwrap_or_else(|_| self.remaining.clone())
    }

    fn commit_pass(&mut self, z: f64, step: f64, first: usize, kind: PassKind) {
        self.last_step = step;
        let moves = self.moves.len().saturating_sub(first);
        self.passes.push(Pass { z, kind, step, first_move: first, moves });
    }

    /// Cuts one depth level: the wall ring, then the passes that follow the remaining stock, then
    /// whatever is left is rest.
    fn level(&mut self, level: usize, z: f64, pole: Vec2) -> Result<()> {
        let start = self.moves.len();
        self.remaining = self.machinable.clone();
        self.remaining_shape = None;
        self.swept_from = start;
        self.level_from = start;
        // A positioning move first, so every level starts in air at the entry.
        self.rapid_to(pole)?;
        // The wall ring: the region's own boundary, the one pass with nothing cleared before it.
        // Its moves and the descent are this level's entry set.
        let rings = self.allowed.clone();
        let mut done = vec![false; rings.len()];
        let mut anchor = pole;
        for _ in 0..rings.len() {
            let mut pick: Option<usize> = None;
            let mut best = f64::INFINITY;
            for (k, ring) in rings.iter().enumerate() {
                if done.get(k).copied().unwrap_or(true) {
                    continue;
                }
                let d = ring.iter().map(|p| p.start().dist(anchor)).fold(f64::INFINITY, f64::min);
                if d < best - 1e-12 {
                    best = d;
                    pick = Some(k);
                }
            }
            let Some(k) = pick else { break };
            if let Some(flag) = done.get_mut(k) {
                *flag = true;
            }
            let Some(raw) = rings.get(k) else { continue };
            let lp = if self.params.climb { raw.clone() } else { reversed(raw) };
            let lp = start_near_stable(&lp, anchor, self.origin);
            self.traverse(&lp, z, Tag::Entry)?;
            anchor = lp.last().map(|p| p.end()).unwrap_or(anchor);
        }
        self.commit_pass(z, 2.0 * self.r, start, PassKind::Entry);
        self.sweep_into_remaining(level)?;
        self.record_run(start);
        // Then the passes that follow the remaining stock.
        let mut down: Option<Vec2> = Some(anchor);
        loop {
            if self.remaining.is_empty() || self.remaining.area() <= CLEARED_AREA {
                break;
            }
            if !has_width(&self.remaining, self.params.min_cut, self.tol)? {
                break;
            }
            if self.steps >= self.params.max_steps {
                return Err(CamError::TooLarge(format!("the plan needs more than {} steps", self.params.max_steps)));
            }
            self.remaining_shape = Some(Shape::from_regions(&self.remaining.to_regions(), self.tol)?);
            let outcome = self.adaptive_pass(level, z, &mut down, pole)?;
            match outcome {
                Outcome::Accepted => self.steps += 1,
                Outcome::Done => break,
                Outcome::Blocked { at } => {
                    if self.loop_at(level, z, at)? {
                        continue;
                    }
                    break;
                }
            }
        }
        self.retract()?;
        let span = (start, self.moves.len());
        self.spans.push(span);
        // What is left: the reachable stock no pass could take, and the material no cutter reaches
        // at all. With a warning saying which of the two it is.
        let reachable = self.remaining.area();
        let unreachable = self.unreachable.area();
        let allowance = self.allowance.area();
        let mut region = self.remaining.to_regions();
        if !self.unreachable.is_empty() {
            region.extend(self.unreachable.to_regions());
        }
        if !self.allowance.is_empty() {
            region.extend(self.allowance.to_regions());
        }
        if reachable + unreachable + allowance > CLEARED_AREA {
            self.rest.push(RestLevel { z, region, area: reachable + unreachable + allowance });
        }
        // What no cutter reaches is a warning of its own: it is not a step that gave up.
        if unreachable > CLEARED_AREA {
            self.warnings.push(Warning::UnreachableLeft { z, area: unreachable });
        }
        // Nor is what a wall allowance leaves: that material is reachable, and the caller asked
        // for it to stand.
        if allowance > CLEARED_AREA {
            self.warnings.push(Warning::AllowanceLeft { z, area: allowance, allowance: self.params.wall_allowance });
        }
        if reachable > CLEARED_AREA {
            let narrow = !has_width(&self.remaining, self.params.min_cut, self.tol)?;
            self.warnings.push(if narrow { Warning::NarrowLeft { z, area: reachable } } else { Warning::LevelStopped { z, area: reachable } });
        }
        Ok(())
    }

    /// One pass over the remaining stock at the largest step that measures under the limit.
    /// One pass over the remaining stock at the largest step that measures under the limit.
    fn adaptive_pass(&mut self, _level: usize, z: f64, down: &mut Option<Vec2>, pole: Vec2) -> Result<Outcome> {
        let remaining = self.remaining.clone();
        let cap = stepper::max_advance(self.limit, self.r).clamp(1e-9, self.r);
        let floor = self.params.min_cut.min(cap);
        let mut s = cap;
        let mut attempt = 0usize;
        loop {
            attempt += 1;
            if attempt > MAX_ATTEMPTS {
                return Ok(Outcome::Done);
            }
            let b = (self.r - s).clamp(1e-9, self.r);
            let contours = self.contours(&remaining, b)?;
            if contours.is_empty() {
                return Ok(Outcome::Done);
            }
            let down_before = *down;
            let snap = self.snapshot();
            let mut refused = false;
            let mut worst = (0.0f64, Vec3::ZERO);
            for raw in &contours {
                // A contour shorter than the shortest useful cut is not worth a pass of its own.
                if raw.iter().map(Piece::length).sum::<f64>() < self.params.min_cut {
                    continue;
                }
                let lp = if self.params.climb { raw.clone() } else { reversed(raw) };
                let lp = match self.remaining_shape.as_ref() {
                    Some(shape) => start_chain(&lp, *down, shape),
                    None => start_near_stable(&lp, down.unwrap_or(pole), self.origin),
                };
                let before = self.moves.len();
                self.traverse(&lp, z, Tag::Cut)?;
                *down = lp.last().map(|p| p.end());
                let found = self.measure_new(before, stepper::gate_step(self.r))?;
                for (i, arc, at) in &found {
                    if self.tags.get(before + i) == Some(&Tag::Cut) && *arc > self.bound {
                        refused = true;
                        if *arc > worst.0 {
                            worst = (*arc, *at);
                        }
                    }
                }
                if !refused {
                    // The gate samples coarsely; the path handed out is judged at the
                    // acceptance's own step, and the arcs the feeds come from are this
                    // judgement's.
                    let fine = self.measure_new(before, stepper::judge_step())?;
                    for (i, arc, at) in &fine {
                        if let Some(slot) = self.arcs.get_mut(before + i) {
                            *slot = *arc;
                        }
                        if self.tags.get(before + i) == Some(&Tag::Cut) && *arc > self.bound {
                            refused = true;
                            if *arc > worst.0 {
                                worst = (*arc, *at);
                            }
                        }
                    }
                }
                if refused {
                    break;
                }
                // The next contour of this pass is measured against this one: a pass that
                // doubles back leaves its first loop's cut beside its second.
                self.record_run(before);
            }
            if !refused {
                self.commit_pass(z, s, snap.moves, PassKind::Cut);
                self.sweep_into_remaining(_level)?;
                return Ok(Outcome::Accepted);
            }
            self.rollback(snap);
            *down = down_before;
            if s <= floor + 1e-12 {
                return Ok(Outcome::Blocked { at: worst.1 });
            }
            s = (s * 0.5).max(floor);
        }
    }

    /// Clears the blocked place `at` with a circular loop entered from cleared ground, sized from
    /// the measurement. `false` when no loop holds the limit there.
    fn loop_at(&mut self, _level: usize, z: f64, at: Vec3) -> Result<bool> {
        let remaining = self.remaining.clone();
        if remaining.is_empty() {
            return Ok(false);
        }
        let remaining_shape = Shape::from_regions(&remaining.to_regions(), self.tol)?;
        let a = Vec2::new(at.x, at.y);
        let Some(q) = nearest_on(&remaining_shape, a) else { return Ok(false) };
        let Some(dir) = (a - q).normalized() else { return Ok(false) };
        let bite = stepper::max_advance(self.limit, self.r);
        for &multiple in &loops::RADII {
            let rho = self.r * multiple;
            // `k` is how much of the bite is given up: 0 bites the whole step at the near point,
            // 1 passes a step clear of the material.
            for k in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let c = a + dir * (rho + bite * k);
                let far = loops::far_point(c, rho, dir);
                if !circle_is_clear(&self.shape, c, rho, self.wall) || !self.shape.clear(far, (self.wall - 1e-4).max(0.0)) {
                    continue;
                }
                let Some(turn) = loops::full_turn(far, c, z, !self.params.climb, self.link_feed()) else {
                    continue;
                };
                let snap = self.snapshot();
                let before = self.moves.len();
                self.rapid_to(far)?;
                self.plunge_to(z)?;
                for m in turn {
                    self.emit(m, Tag::Cut)?;
                }
                let found = self.measure_new(before, stepper::judge_step())?;
                let mut ok = true;
                for (i, arc, _) in &found {
                    if let Some(slot) = self.arcs.get_mut(before + i) {
                        *slot = *arc;
                    }
                    if self.tags.get(before + i) == Some(&Tag::Cut) && *arc > self.bound {
                        ok = false;
                    }
                }
                if ok {
                    let step = bite * (1.0 - k);
                    self.commit_pass(z, step, before, PassKind::Loop);
                    self.sweep_into_remaining(_level)?;
                    self.record_run(before);
                    self.loops += 1;
                    self.steps += 1;
                    return Ok(true);
                }
                self.rollback(snap);
            }
        }
        Ok(false)
    }

    fn contours(&self, remaining: &Region, b: f64) -> Result<Vec<Vec<Piece>>> {
        if remaining.is_empty() {
            return Ok(Vec::new());
        }
        let shape = Shape::from_regions(&remaining.to_regions(), self.tol)?;
        // The boundary of the stock grown by the step. A component narrower than twice the step
        // makes the crate's own offsetting cross its two sides and lose the loop; a smaller
        // growth, down to the stock's own boundary, still gives a path to measure and cut.
        for scale in [1.0, 0.75, 0.5, 0.25, 0.05] {
            let grown = match shape.offset(-b * scale) {
                Ok(grown) => grown,
                Err(_) => continue,
            };
            if grown.is_empty() {
                continue;
            }
            let clipped = clip_path(grown, &self.allowed_shape, self.tol);
            if !clipped.is_empty() {
                return Ok(clipped);
            }
        }
        // Nothing grew: run along the stock's own boundary and let the measurement decide.
        Ok(clip_path(region_loops(remaining, self.tol)?, &self.allowed_shape, self.tol))
    }

    fn finish(mut self) -> Result<AdaptiveResult> {
        self.retract()?;
        let clearance = self.clearance();
        let mut path = Toolpath { moves: std::mem::take(&mut self.moves) };
        // One judgement of each level at the acceptance's own sampling, over the whole level and
        // with the whole level as context. The per-pass judgement that accepted each pass is
        // conservative — it sees the passes near it, and a piece it leaves out can only make an
        // arc read larger — so this is the measurement the feeds come from, the one the report
        // states, and the one a path over the limit is refused on: the acceptance's own.
        for &(a, b) in &self.spans {
            let Some(span) = path.moves.get(a..b) else { continue };
            if span.is_empty() {
                continue;
            }
            let mut moves = Vec::with_capacity(span.len() + 1);
            moves.push(Move::Rapid { to: Vec3::new(0.0, 0.0, clearance) });
            moves.extend_from_slice(span);
            let params = EngagementParams { limit: self.bound, step: stepper::judge_step(), max_samples: MAX_SAMPLES, rpm: None };
            let report = engagement(&self.material, self.tool, &Toolpath { moves }, &params)?;
            for m in &report.moves {
                if m.index == 0 {
                    continue;
                }
                if let Some(slot) = self.arcs.get_mut(a + m.index - 1) {
                    *slot = m.max_arc;
                }
            }
        }
        let mut max_arc = 0.0f64;
        let mut over: Option<(usize, f64)> = None;
        for i in 0..path.moves.len() {
            let tag = self.tags.get(i).copied().unwrap_or(Tag::Link);
            let arc = self.arcs.get(i).copied().unwrap_or(0.0);
            if tag == Tag::Cut {
                max_arc = max_arc.max(arc);
                if arc > self.bound && over.is_none() {
                    over = Some((i, arc));
                }
            }
            let feed = match tag {
                Tag::Cut => feed::chip_thinning(self.params.cut.feeds.cut, radial_depth(arc, self.r), self.tool.diameter, self.params.max_feed),
                Tag::Entry => self.params.cut.feeds.plunge.min(self.params.max_feed),
                Tag::Link => self.params.cut.feeds.cut.min(self.params.max_feed),
            };
            if let Some(Move::Feed { feed: f, .. } | Move::Arc { feed: f, .. }) = path.moves.get_mut(i) {
                *f = feed;
            }
        }
        if let Some((i, arc)) = over {
            return Err(CamError::Invalid(format!(
                "the engaged arc at move {i} measures {:.1} degrees, over the {:.1} degree limit",
                arc.to_degrees(),
                self.params.max_arc.to_degrees()
            )));
        }
        verify(&path, &self.params.cut.heights)?;
        let entry_moves: Vec<usize> = self.tags.iter().enumerate().filter(|(_, t)| **t == Tag::Entry).map(|(i, _)| i).collect();
        let link_moves: Vec<usize> = self.tags.iter().enumerate().filter(|(_, t)| **t == Tag::Link).map(|(i, _)| i).collect();
        let stats = Stats { steps: self.steps, loops: self.loops, links: link_moves.len(), cut_length: path.stats().cut_length, max_arc };
        Ok(AdaptiveResult { path, passes: self.passes, rest: self.rest, warnings: self.warnings, stats, entry_moves, link_moves })
    }
}

/// The union of `regions`, each taken as its own [`Region`] first.
fn union_all(regions: &[Region2], tol: f64) -> Result<Region> {
    let mut out = Region::default();
    for r in regions {
        let one = Region::from_regions(std::slice::from_ref(r), tol)?;
        out = if out.is_empty() { one } else { context("joining the given regions", out.union(&one))? };
    }
    Ok(out)
}

/// Every boundary loop of `regions` as lines and arcs, with the checks hostile input needs: a
/// finite coordinate, and no loop crossing itself.
fn check_loops(regions: &[Region2], what: &str, tol: f64) -> Result<()> {
    let mut count = 0usize;
    for r in regions {
        for lp in std::iter::once(&r.outer).chain(r.holes.iter()) {
            let pieces = pieces_of(lp, tol)?;
            count += pieces.len();
            if count > MAX_INPUT_PIECES {
                return Err(CamError::TooLarge(format!("the regions have more than {MAX_INPUT_PIECES} pieces")));
            }
            if !pieces.iter().all(Piece::is_finite) {
                return invalid(format!("a boundary loop of the {what} has a coordinate that is not a finite number"));
            }
            if pieces.is_empty() {
                return invalid(format!("a boundary loop of the {what} has no area"));
            }
            for i in 0..pieces.len() {
                for j in (i + 1)..pieces.len() {
                    // Neighbouring pieces meet at their shared end; that is not a crossing.
                    if j == i + 1 || (i == 0 && j == pieces.len() - 1) {
                        continue;
                    }
                    let mut hits = Vec::new();
                    if let Some(p) = pieces.get(i) {
                        p.intersections(&pieces[j], &mut hits);
                    }
                    if !hits.is_empty() {
                        return invalid(format!("a boundary loop of the {what} crosses itself"));
                    }
                }
            }
        }
        // A hole has to be inside its own outer loop, clear of its wall: a hole that crosses the
        // wall is a channel open to the boundary, which no cutter can clear round.
        if !r.holes.is_empty() {
            let outer = Region::from_regions(&[Region2 { outer: r.outer.clone(), holes: Vec::new() }], tol)?;
            let outer_shape = Shape::from_regions(&outer.to_regions(), tol)?;
            let inset = tol.max(1e-6);
            for hole in &r.holes {
                for p in loop_samples(&pieces_of(hole, tol)?) {
                    if !outer.contains(p) || outer_shape.dist(p) <= inset {
                        return invalid(format!("a hole of the {what} touches its wall"));
                    }
                }
            }
        }
    }
    Ok(())
}

/// A profile loop as lines and arcs; other curves are followed by lines within `tol`.
fn pieces_of(lp: &Loop2, tol: f64) -> Result<Vec<Piece>> {
    let mut out = Vec::new();
    for seg in &lp.segs {
        match *seg {
            Seg2::Line { a, b } => {
                if a.dist(b) > 1e-9 {
                    out.push(Piece::Line { a, b });
                }
            }
            Seg2::Arc { center, radius, start, sweep } => {
                if radius > 1e-9 && sweep.abs() > 1e-12 {
                    out.push(Piece::Arc { c: center, r: radius, a0: start, sweep });
                }
            }
            _ => {
                for w in seg.polyline(tol).windows(2) {
                    if let [a, b] = *w
                        && a.dist(b) > 1e-9
                    {
                        out.push(Piece::Line { a, b });
                    }
                }
            }
        }
    }
    if out.len() > MAX_INPUT_PIECES {
        return Err(CamError::TooLarge(format!("a profile has more than {MAX_INPUT_PIECES} pieces")));
    }
    Ok(out)
}

/// The loops of a region as lines and arcs, outer and holes alike.
fn region_loops(region: &Region, tol: f64) -> Result<Vec<Vec<Piece>>> {
    let mut out = Vec::new();
    for r in region.to_regions() {
        for lp in std::iter::once(&r.outer).chain(r.holes.iter()) {
            let pieces = pieces_of(lp, tol)?;
            if !pieces.is_empty() {
                out.push(pieces);
            }
        }
    }
    Ok(out)
}

/// A few points along a loop, for the island-versus-wall check.
fn loop_samples(lp: &[Piece]) -> Vec<Vec2> {
    let mut out = Vec::with_capacity(lp.len() * 3);
    for piece in lp {
        for t in (0..16).map(|k| (k as f64 + 0.5) / 16.0) {
            out.push(piece.point_at(t));
        }
    }
    out
}

/// The point of `shape`'s boundary nearest `p`, by a fine sampling.
fn nearest_on(shape: &Shape, p: Vec2) -> Option<Vec2> {
    const SAMPLES: usize = 64;
    let mut best: Option<(f64, Vec2)> = None;
    for lp in shape.loops() {
        for piece in lp {
            for k in 0..=SAMPLES {
                let q = piece.point_at(k as f64 / SAMPLES as f64);
                let d = q.dist(p);
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, q));
                }
            }
        }
    }
    best.map(|(_, q)| q)
}

/// Whether every point of the circle about `c` of radius `rho` is a legal cutter centre.
fn circle_is_clear(shape: &Shape, c: Vec2, rho: f64, wall: f64) -> bool {
    const SAMPLES: usize = 32;
    (0..SAMPLES).all(|k| {
        let angle = TAU * k as f64 / SAMPLES as f64;
        shape.clear(c + Vec2::from_angle(angle) * rho, (wall - 1e-4).max(0.0))
    })
}

/// The loop turned to start at the piece whose start is nearest `p`; where several are as near
/// (the four corners of a rectangle seen from its middle), the one whose start is lowest-and-
/// leftmost *relative to the region's own corner* wins, so moving the input does not move the cut.
fn start_near_stable(lp: &[Piece], p: Vec2, origin: Vec2) -> Vec<Piece> {
    let Some(first) = lp.first() else { return Vec::new() };
    let mut dmin = first.start().dist(p);
    for piece in lp {
        dmin = dmin.min(piece.start().dist(p));
    }
    let mut pick: Option<(f64, f64, usize)> = None;
    for (i, piece) in lp.iter().enumerate() {
        let s = piece.start();
        if s.dist(p) > dmin + 1e-9 {
            continue;
        }
        let rel = (s.x - origin.x, s.y - origin.y);
        if pick.is_none_or(|(bx, by, _)| rel.0 < bx || (rel.0 == bx && rel.1 < by)) {
            pick = Some((rel.0, rel.1, i));
        }
    }
    let i = pick.map_or(0, |(_, _, i)| i);
    lp.iter().cycle().skip(i).take(lp.len()).copied().collect()
}

/// The pass turned to start where it is entered: a closed contour at its point furthest from the
/// material (a plunge at a corner sees material on two sides, one beside a wall on one), an open
/// one at whichever end is nearer the tool.
fn start_chain(lp: &[Piece], down: Option<Vec2>, shape: &Shape) -> Vec<Piece> {
    let closed = match (lp.first(), lp.last()) {
        (Some(f), Some(l)) => f.start().dist(l.end()) <= 1e-6,
        _ => false,
    };
    if closed {
        return start_far(lp, shape);
    }
    if let (Some(d), Some(down)) = (lp.last(), down) {
        let reversed_first = match lp.first() {
            Some(f) => f.start().dist(down) > d.end().dist(down),
            None => false,
        };
        if reversed_first {
            return lp.iter().rev().map(Piece::reversed).collect();
        }
    }
    lp.to_vec()
}

/// The loop turned to start at the point furthest from `shape`'s boundary, splitting the piece
/// that point is on. A plunge there sees material on one side instead of at a corner.
fn start_far(lp: &[Piece], shape: &Shape) -> Vec<Piece> {
    let Some(n) = lp.len().checked_sub(1) else { return lp.to_vec() };
    if n == 0 {
        return lp.to_vec();
    }
    let mut best = (f64::NEG_INFINITY, 0usize, 0.5f64);
    for (i, piece) in lp.iter().enumerate() {
        for k in 1..10 {
            let t = k as f64 / 10.0;
            let d = shape.dist(piece.point_at(t));
            if d > best.0 + 1e-12 {
                best = (d, i, t);
            }
        }
    }
    let (_, i, t) = best;
    let Some(piece) = lp.get(i) else { return lp.to_vec() };
    let mut out = Vec::with_capacity(n + 2);
    out.push(piece.sub(t, 1.0));
    out.extend(lp.iter().cycle().skip(i + 1).take(n - i));
    out.extend(lp.iter().take(i).copied());
    out.push(piece.sub(0.0, t));
    out
}

/// The part of `loops` a cutter centre may occupy: each piece is cut where it crosses the
/// boundary of `allowed` and the stretches inside are kept, in order. A loop that leaves and
/// returns comes back as several open chains, which are cut one after another.
fn clip_path(loops: Vec<Vec<Piece>>, allowed: &Shape, tol: f64) -> Vec<Vec<Piece>> {
    let mut runs: Vec<Vec<Piece>> = Vec::new();
    let mut chain: Vec<Piece> = Vec::new();
    for lp in loops {
        for piece in lp {
            let mut cuts = vec![0.0f64, 1.0];
            let (lo, hi) = piece.bounds();
            for b in allowed.loops().iter().flatten() {
                let (blo, bhi) = b.bounds();
                if lo.x > bhi.x + tol || blo.x > hi.x + tol || lo.y > bhi.y + tol || blo.y > hi.y + tol {
                    continue;
                }
                let mut hits = Vec::new();
                piece.intersections(b, &mut hits);
                for (t, _) in hits {
                    cuts.push(t.clamp(0.0, 1.0));
                }
            }
            cuts.sort_by(f64::total_cmp);
            let mut prev = 0.0f64;
            for t in cuts {
                if !(t > prev + 1e-9) {
                    continue;
                }
                let sub = piece.sub(prev, t);
                prev = t;
                if sub.length() <= 1e-7 {
                    continue;
                }
                let mid = sub.point_at(0.5);
                if !allowed.clear(mid, 0.0) {
                    // Outside the region the centre may occupy: the chain breaks here.
                    if !chain.is_empty() {
                        runs.push(std::mem::take(&mut chain));
                    }
                    continue;
                }
                if let Some(last) = chain.last()
                    && last.end().dist(sub.start()) > 1e-6
                {
                    runs.push(std::mem::take(&mut chain));
                }
                chain.push(sub);
            }
        }
        if !chain.is_empty() {
            runs.push(std::mem::take(&mut chain));
        }
    }
    runs
}

/// Whether the remaining region has anything wider than `min_cut`: what survives eroding it by
/// half of it.
fn has_width(remaining: &Region, min_cut: f64, tol: f64) -> Result<bool> {
    if remaining.is_empty() {
        return Ok(false);
    }
    if !(min_cut > 0.0) || !min_cut.is_finite() {
        return invalid("the minimum cut width must be above 0");
    }
    let eroded = Shape::from_regions(&remaining.to_regions(), tol)?.offset(min_cut * 0.5)?;
    Ok(eroded.iter().any(|lp| lp.iter().map(Piece::area_term).sum::<f64>().abs() > MIN_AREA))
}

/// The start angle of an arc piece (zero for a line).
fn piece_angle0(piece: &Piece) -> Option<f64> {
    match *piece {
        Piece::Arc { a0, .. } => Some(a0),
        Piece::Line { .. } => None,
    }
}

/// The part of `target` a tool centred anywhere in `reach` reaches, with the clip shifted a few
/// microns when it has to be: `reach` is nearly the target itself, and a piece lying on a wall both
/// operands share is the case the exact winding test cannot decide without a crossing.
fn reachable_with(target: &Region, reach: &[Vec<Piece>]) -> Result<Region> {
    let mut machinable = Region::default();
    for d in [Vec2::ZERO, Vec2::new(1.3e-3, 2.7e-3), Vec2::new(-1.9e-3, -0.7e-3)] {
        let Ok(candidate) = Region::from_loops(moved(reach, d)) else { continue };
        if let Ok(clipped) = target.intersection(&candidate) {
            machinable = clipped;
            break;
        }
    }
    Ok(machinable)
}

/// `loops` with their XY moved by `d`.
fn moved(loops: &[Vec<Piece>], d: Vec2) -> Vec<Vec<Piece>> {
    loops
        .iter()
        .map(|lp| {
            lp.iter()
                .map(|piece| match *piece {
                    Piece::Line { a, b } => Piece::Line { a: a + d, b: b + d },
                    Piece::Arc { c, r, a0, sweep } => Piece::Arc { c: c + d, r, a0, sweep },
                })
                .collect()
        })
        .collect()
}

/// `m` with its XY moved by `d`.
fn shifted(m: &Move, d: Vec2) -> Move {
    let move_to = |p: Vec3| Vec3::new(p.x + d.x, p.y + d.y, p.z);
    match *m {
        Move::Rapid { to } => Move::Rapid { to: move_to(to) },
        Move::Feed { to, feed } => Move::Feed { to: move_to(to), feed },
        Move::Arc { to, center, ccw, feed } => Move::Arc { to: move_to(to), center: center + d, ccw, feed },
        Move::Dwell { seconds } => Move::Dwell { seconds },
    }
}

/// `r`, with `what` said first when it failed: the region arithmetic's own message does not say
/// which step of a plan it came from.
fn context<T>(what: &str, r: Result<T>) -> Result<T> {
    r.map_err(|e| CamError::Invalid(format!("{what}: {e}")))
}
