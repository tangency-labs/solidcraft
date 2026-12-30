//! Hole Access (`inspect.hole_access`, #44143): whether a hole can be drilled with the parts
//! about it in place, or has to be drilled before one of them goes in. An early look at the
//! geometry, before any toolpath: the tool goes straight down the hole's axis and back.
//!
//! The hole is read from the exact faces of the bodies as [`super::holes`] reads them, so one of
//! a linked part is found too, and no feature is rebuilt. With a tool, the space each of its
//! sections passes is intersected with every body in place: a body being drilled as it is
//! finished, since its hole is what the cutter may take, any other body whole. Without one, the
//! free space about the axis is measured, which says nothing about a real tool. The levels and
//! depths come from [`cad_geom::straight_tool`]. Nothing is added to the design.

use std::collections::{BTreeSet, HashMap, HashSet};

use cad_geom::Aabb3;
use cad_geom::straight_tool::{Phase, Section, Travel, bands, narrower_point, point_length};
use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use solidcraft_doc::{FeatureKind, ModelBody, ModelState};
use solidcraft_geom::mesh_distance::box_gap;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::sweep::SolidMotion;
use solidcraft_kernel::{Body, BoolOp, affine};

use super::CommandSpec;
use super::holes::{Laid, holes_in};
use crate::params::bad;
use crate::schema::hole_access::{
    AccessHole, AccessPhase, Collision, DEFAULT_MAX_RADIUS, FreeBand, FreeSpace, HoleAccess, HoleAccessParams, MAX_SIZE, StepResult, ToolBodiesParam,
    ToolParam, ToolPart, ToolSection, Unchecked,
};
use crate::schema::holes::Hole;
use crate::schema::types::StringList;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "inspect.hole_access";
const CONTRACT: TypedContract<HoleAccessParams> = TypedContract::new();

/// Most bodies one call looks at.
const MAX_BODIES: usize = 20_000;
/// Most bands the free space is measured in.
const MAX_BANDS: usize = 400;
/// A smaller shared volume is contact, not a collision (mm³), as Socket Reach's.
const CONTACT_VOLUME: f64 = 0.01;
/// A part of the tool that does not cut touches what is this near ahead of it (mm).
const TOUCH_MM: f64 = 0.01;
/// The volume (mm³) that shows it does.
const TOUCH_VOLUME: f64 = 1e-9;
/// A tool is taken this much slimmer and shorter (mm) against the bodies it drills, so that it
/// does not graze the walls it has just cut.
const WALL_MM: f64 = 1e-3;
/// Two holes are on one axis when they lie this near each other's (mm).
const COAXIAL_MM: f64 = 1e-3;
/// The most a setup direction leans from the hole's axis (degrees).
const ALIGNED_DEG: f64 = 0.01;
/// How near the hole `at` has to be (mm): a pick on a drawn rim is off by its facets.
const PICK_MM: f64 = 0.05;
/// Halvings that find where a pointed or a free-form end first touches.
const HALVINGS: usize = 24;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Hole Access", crate::checked!("inspect.hole_access", hole_access))
    .icon("interference")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<HoleAccess>)
    .params(
        "feature?: id|name (the feature that makes the hole); at?: [x,y,z] (a point on the hole: which one of several, or a hole of a linked or imported part; give feature, at or both); \
         setup?: [x,y,z] (the way out of the work towards the spindle, along the hole's axis; default: out of its entry); \
         targets?: [bodies or occurrences] (what is drilled; default: every body the feature drills on this axis; one it drills but this leaves out stands in the way undrilled); \
         installed?: [bodies or occurrences] (what else is in place; default: all of it, hidden or not) or not_installed?: [bodies or occurrences] (what is not in place yet); \
         sequence?: [body, occurrence or list of them, …] (the order parts are installed in: the reply says after each step whether the hole can still be drilled); \
         tool?: {cutter: {diameter? (default the hole's), length, point_angle_deg? (default the point the blind hole's floor has; flat for a flat floor and for a through hole)}, shank_diameter? (default the cutter's), stickout (tip to the holder's nose), holder?: [{diameter, length}] (from the nose up)} in mm, \
         or tool_bodies?: {cutter: [bodies], shank?, holder?} (bodies of the design standing where the tool is at its deepest); \
         depth?: mm (how deep the tip goes; default: a blind hole's floor, and through a through hole until the full diameter is out); approach?: mm (how far above the hole the tip comes from; default: from above everything in place); \
         max_radius?: mm (default 50: how far out the free space is measured without a tool); basis?: text (an earlier reply's: basis_current says whether that reply still holds) \
         → hole: {feature?, start, towards_spindle, diameter_mm, depth_mm, through, targets}; clear?: bool (only with a tool), tip_depth_mm?, approach_mm; \
         tool?: [{section, section_index?, from_mm, to_mm (up from the tip), diameter_mm, point_mm?}] (the tool as checked, with the sizes left out filled in); \
         collisions?: [{body, occurrence?, target, hidden, section: cutter|shank|holder, section_index?, tool_body?, phase: approach|feed (where it is first hit), phases, depth_mm (the tip's depth then, negative above the hole), at_full_depth, volume_mm3, touching?, uncut?}] (the first hit first: that one limits the tool); \
         free?: {clear_length_mm, blocked_by?, max_radius_mm, bands: [{from_mm, to_mm, radius_mm, body?}]} (only without a tool; it does not say that a real tool fits); \
         sequence?: [{step, installs, clear?, clear_length_mm?, blocked_by}]; hidden: [bodies in place but hidden]; not_installed: [bodies left out]; unchecked: [{body, reason}]; \
         basis (what the answer rests on: another tool, another stickout or another fixture gives another one), basis_current?. \
         The cutter may take only the hole of the targets; a shank or holder that touches a target, and any part that hits another body, is a collision. \
         An overlap of up to 0.01 mm³ is taken for contact and not reported as a collision. A shank or holder touches a body where it stands on it, ahead of its way in: one that only lies against its side is clear. Checked on the exact faces along one straight line in and out; no feeds, no toolpath, no machine. The design and linked files are not changed",
    )];

/// The hole's axis: levels are measured from `start` along `up`, towards the spindle.
#[derive(Clone, Copy)]
struct Axis {
    start: Vec3,
    up: Vec3,
}

impl Axis {
    fn level(self, p: Vec3) -> f64 {
        affine::distance_along(self.start.into(), self.up.into(), p.into())
    }

    fn at(self, level: f64) -> Vec3 {
        self.start + self.up * level
    }

    fn plane(self) -> Option<Plane> {
        Plane::from_normal(self.start, self.up)
    }

    /// The cylinder of `radius` between two levels.
    fn cylinder(self, radius: f64, [low, high]: [f64; 2]) -> solidcraft_kernel::Result<Body> {
        solidcraft_kernel::cylinder(self.at(low), self.up, radius, high - low)
    }

    /// The solid of revolution about the axis whose half section runs through `(radius, level)`,
    /// closed along the axis. Turned upright at the origin, where a point on the axis comes out
    /// exact, and then placed.
    fn turned(self, section: &[(f64, f64)]) -> solidcraft_kernel::Result<Body> {
        let refused = || solidcraft_kernel::KernelError::Failed("the tool's section could not be turned".into());
        let outline: Vec<Vec2> = section.iter().map(|&(radius, level)| Vec2::new(radius, level)).collect();
        let upright = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let region = Region2 { outer: Loop2::polygon(&outline), holes: Vec::new() };
        let body = solidcraft_kernel::revolve(&upright, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU)?.pop().ok_or_else(refused)?;
        let frame = self.plane().ok_or_else(refused)?;
        let row = |v: Vec3, w: f64| [v.x, v.y, v.z, w];
        solidcraft_kernel::transform_matrix(&body, [row(frame.x, 0.0), row(frame.y, 0.0), row(self.up, 0.0), row(self.start, 1.0)])
    }
}

/// The space a round part of a tool takes between two levels above `start` along `up`, `radius`
/// about that axis, with a drill point `point` long at its lower end (0: flat): one body for the
/// check and for what a dialog shows of it.
pub fn tool_part_body(start: Vec3, up: Vec3, radius: f64, [low, high]: [f64; 2], point: f64) -> solidcraft_kernel::Result<Body> {
    let axis = Axis { start, up };
    if point > 0.0 && high - low > point {
        return axis.turned(&[(0.0, low), (radius, low + point), (radius, high), (0.0, high)]);
    }
    axis.cylinder(radius, [low, high])
}

/// A hole of one body on the axis: the levels it runs between, and what makes it.
struct Bore {
    hole: Hole,
    laid: Laid,
    low: f64,
    high: f64,
}

/// What one part of the tool is.
enum Shape {
    /// Round, with a drill point this long at its lower end (0: flat).
    Round { section: Section, point: f64 },
    /// A body of the design where it stands with the tool at its deepest.
    Placed(Box<Body>),
}

struct Part {
    role: ToolSection,
    index: Option<usize>,
    body: Option<String>,
    shape: Shape,
}

impl Part {
    /// The space the part passes over `travel`, taken `slim` slimmer and shorter. `end` is the
    /// tip's depth at which a placed body stands where it is.
    fn space(&self, axis: Axis, travel: Travel, end: f64, slim: f64) -> solidcraft_kernel::Result<Body> {
        match &self.shape {
            Shape::Round { section, point } => {
                let [low, high] = section.passes(travel);
                let radius = if section.radius > 2.0 * slim { section.radius - slim } else { section.radius };
                let low = if high - low > 2.0 * slim { low + slim } else { low };
                tool_part_body(axis.start, axis.up, radius, [low, high], *point)
            }
            Shape::Placed(body) => {
                let raised = |body: &Body, by: f64| solidcraft_kernel::transform(body, axis.up * by, Vec3::ZERO, Vec3::Z, 0.0);
                let at = if (end - travel.end).abs() > 0.0 { raised(body, end - travel.end)? } else { Body::clone(body) };
                if travel.end - travel.start <= 0.0 {
                    return Ok(at);
                }
                solidcraft_kernel::swept_volume(&at, &SolidMotion::Slide { by: axis.up * (travel.end - travel.start) })
            }
        }
    }

    fn cuts(&self) -> bool {
        self.role == ToolSection::Cutter
    }

    /// Its sizes, for a round one.
    fn sizes(&self) -> Option<ToolPart> {
        let Shape::Round { section, point } = &self.shape else { return None };
        Some(ToolPart {
            section: self.role,
            section_index: self.index,
            from_mm: section.from,
            to_mm: section.to,
            diameter_mm: round9(2.0 * section.radius),
            point_mm: (*point > 0.0).then_some(round9(*point)),
        })
    }

    fn radius(&self) -> Option<f64> {
        match &self.shape {
            Shape::Round { section, .. } => Some(section.radius),
            Shape::Placed(_) => None,
        }
    }
}

/// What two bodies share: its volume, and the levels it lies between.
struct Shared {
    volume: f64,
    low: f64,
    high: f64,
}

/// What `a` and `b` share above `least` mm³.
fn shared(a: &Body, b: &Body, axis: Axis, least: f64) -> solidcraft_kernel::Result<Option<Shared>> {
    let Some(both) = solidcraft_kernel::boolean(a, b, BoolOp::Intersect)? else { return Ok(None) };
    let volume = solidcraft_kernel::measure(&both)?.volume;
    if volume <= least {
        return Ok(None);
    }
    let [low, high] = solidcraft_kernel::levels_along_direction(&both, axis.start, axis.up)?;
    Ok(Some(Shared { volume, low, high }))
}

/// A body in place: as it is finished, and with `undrilled` the material of the hole that is
/// still in it.
struct Placed<'a> {
    body: &'a ModelBody,
    target: bool,
    /// The step of `sequence` that installs it (0: there from the start).
    step: usize,
    /// The material of the hole in it, or why that could not be made.
    hole: std::result::Result<Vec<Body>, String>,
}

/// Whether `body`, a mesh or a surface that no exact overlap can be worked out for, may reach
/// into `space`: its box does. Counted as reaching when that can't be told.
fn may_reach(body: &Body, space: &Body, axis: Axis) -> bool {
    let within = || -> solidcraft_kernel::Result<bool> {
        let b = body.exact_bounds()?.inflated(TOUCH_MM);
        Ok(shared(&solidcraft_kernel::box_solid(b.min, b.max)?, space, axis, 0.0)?.is_some())
    };
    within().unwrap_or(true)
}

/// Why `body` can only be left unchecked, for one that is no solid.
fn no_solid(body: &ModelBody) -> Option<&'static str> {
    if body.body.is_mesh() { Some("mesh body: not checked") } else { body.is_surface().then_some("surface body: not checked") }
}

/// The bodies of the world state with the occurrences they are in.
struct Scene<'a> {
    world: &'a ModelState,
    paths: HashMap<String, Vec<u64>>,
}

impl Scene<'_> {
    /// The bodies `tokens` name: each a body's name, or an occurrence's id or name.
    fn named(&self, s: &Session, tokens: &StringList) -> Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        for token in &tokens.0 {
            if self.world.body(token).is_some() {
                names.insert(token.clone());
                continue;
            }
            let id = super::joints::occurrence_id(s, Some(&Value::String(token.clone())), CMD)
                .map_err(|_| bad(CMD, format!("no body or occurrence `{token}`")))?;
            let under = |b: &&ModelBody| self.paths.get(&b.name).is_some_and(|path| path.contains(&id));
            let mut held = self.world.bodies.iter().filter(under).map(|b| b.name.clone()).peekable();
            if id == 0 || held.peek().is_none() {
                return Err(bad(CMD, format!("`{token}` holds no body")));
            }
            names.extend(held);
        }
        Ok(names)
    }

    fn occurrence(&self, s: &Session, body: &str) -> Option<String> {
        let id = *self.paths.get(body)?.last()?;
        s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone())
    }
}

fn stopped() -> Result<()> {
    let cancelled = solidcraft_kernel::stop_token().is_some_and(|t| t.is_cancelled()) || solidcraft_kernel::watch::cancelled();
    if cancelled { Err(crate::EngineError::Cancelled(CMD.into())) } else { Ok(()) }
}

fn kernel(what: &str, e: &solidcraft_kernel::KernelError) -> crate::EngineError {
    bad(CMD, format!("{what}: {e}"))
}

/// Whether the hole `laid` lies along the line through `p` with the unit direction `dir`.
fn on_line(laid: &Laid, p: Vec3, dir: Vec3) -> bool {
    let off = |q: Vec3| solidcraft_kernel::distance_to_line(p.into(), dir.into(), q.into());
    off(laid.entry) <= COAXIAL_MM && off(laid.entry + laid.into * laid.depth) <= COAXIAL_MM
}

/// How far `p` lies from the axis of `hole`, when it is on the hole.
fn on_hole(hole: &Hole, laid: &Laid, p: Vec3) -> Option<f64> {
    let widest = [Some(laid.diameter), hole.counterbore.as_ref().map(|c| c.diameter), hole.countersink.as_ref().map(|c| c.diameter)]
        .into_iter()
        .flatten()
        .fold(0.0, f64::max);
    let off = solidcraft_kernel::distance_to_line(laid.entry.into(), laid.into.into(), p.into());
    let along = affine::distance_along(laid.entry.into(), laid.into.into(), p.into());
    (off <= widest / 2.0 + PICK_MM && along >= -PICK_MM && along <= laid.depth + PICK_MM).then_some(off)
}

/// The hole asked for, and the others the same feature drills on its axis.
struct Found {
    /// The hole's own axis, pointing out of its entry.
    up: Vec3,
    /// Whether it is open at both ends in every body to drill.
    through: bool,
    planned: Vec<(Hole, Laid)>,
}

fn find_hole(s: &Session, scene: &Scene<'_>, p: &HoleAccessParams, targets: Option<&BTreeSet<String>>) -> Result<Found> {
    let feature = match &p.feature {
        None => None,
        Some(key) => {
            let id = key.0.parse::<u64>().ok().filter(|id| s.doc.feature(*id).is_some());
            Some(match id {
                Some(id) => id,
                None => super::edit::feature_id(s, Some(&Value::String(key.0.clone())), CMD)?,
            })
        }
    };
    let at = p.at.map(|at| at.0);
    if feature.is_none() && at.is_none() {
        return Err(bad(CMD, "give `feature` (what makes the hole) or `at` (a point on it)"));
    }
    let near = |b: &ModelBody| match at {
        Some(q) => b.body.exact_bounds().map_or(true, |x| x.inflated(PICK_MM).contains(q)),
        None => targets.is_none_or(|t| t.contains(&b.name)),
    };
    let mut rows = holes_in(s, scene.world, &near);
    if let Some(id) = feature {
        rows.retain(|(h, _)| h.source_feature.as_ref().is_some_and(|f| f.id == id));
    }
    if let Some(q) = at {
        rows.retain(|(h, laid)| on_hole(h, laid, q).is_some());
    }
    let Some((hole, laid)) = rows.first() else {
        return Err(bad(
            CMD,
            match (feature, at) {
                (_, Some(_)) => "`at` is on no round hole".to_string(),
                _ => "the feature leaves no round hole in the bodies".to_string(),
            },
        ));
    };
    let apart: Vec<&(Hole, Laid)> = rows.iter().filter(|(_, other)| !on_line(other, laid.entry, laid.into)).collect();
    if !apart.is_empty() {
        let listed: Vec<String> = std::iter::once(hole)
            .chain(apart.iter().map(|(h, _)| h))
            .take(8)
            .map(|h| format!("[{}, {}, {}]", h.center[0], h.center[1], h.center[2]))
            .collect();
        return Err(bad(CMD, format!("there are {} holes: say which one with `at`, a point on it, such as {}", apart.len() + 1, listed.join(", "))));
    }
    let (entry, into) = (laid.entry, laid.into);
    let (body, source) = (hole.body.clone(), hole.source_feature.as_ref().map(|f| f.id));
    // Every body a Hole drills on this axis is part of the one hole; anything else that lines up
    // (an insert's holes, a cut) is its own unless the feature was named or the body is.
    let one = source.filter(|id| feature.is_some() || s.doc.feature(*id).is_some_and(|f| matches!(f.kind, FeatureKind::Hole { .. })));
    let along = |b: &ModelBody| b.body.ray_meets_exact_bounds(entry, into) || b.body.ray_meets_exact_bounds(entry, -into);
    let mut planned = holes_in(s, scene.world, &along);
    planned.retain(|(h, other)| {
        on_line(other, entry, into)
            && match one {
                Some(id) => h.source_feature.as_ref().is_some_and(|f| f.id == id),
                None => h.body == body || targets.is_some_and(|t| t.contains(&h.body)),
            }
    });
    let drilled = |h: &Hole| targets.is_none_or(|t| t.contains(&h.body));
    let through = planned.iter().all(|(h, _)| h.through || !drilled(h));
    // A blind hole is entered from its open end; of several bodies, the blind one says which.
    let blind = |asked: bool| planned.iter().find(|(h, _)| !h.through && (drilled(h) || !asked));
    let up = blind(true).or_else(|| blind(false)).map_or(-into, |(_, l)| -l.into);
    Ok(Found { up, through, planned })
}

/// The level of the floor of `bore`: its walls' end, or where the axis meets a drill point.
fn floor(bore: &Bore, axis: Axis, world: &ModelState) -> f64 {
    if bore.hole.through {
        return bore.low;
    }
    let middle = (bore.low + bore.high) / 2.0;
    // A hair beside the axis: a ray down it can slip through the tip of a drill point's cone,
    // which lies inside no face. A 118° point reads less than 0.00001 of its diameter short.
    let Some(plane) = axis.plane() else { return bore.low };
    let from = axis.at(middle) + plane.x * (bore.laid.diameter * 1e-5);
    let hit = world.body(&bore.hole.body).and_then(|b| b.body.fire_ray(from, -axis.up).ok().flatten());
    hit.map_or(bore.low, |h| (middle - h.depth).min(bore.low))
}

/// The material a feature takes for `bore`: its bore, counterbore and countersink.
fn material(bore: &Bore, axis: Axis) -> solidcraft_kernel::Result<Vec<Body>> {
    // Down from the hole's own entry, which is the lower end of one entered from the far side.
    let entry = axis.level(bore.laid.entry);
    let down = if entry > (bore.low + bore.high) / 2.0 { -1.0 } else { 1.0 };
    let run = |from: f64, to: f64| {
        let (a, b) = (entry + down * from, entry + down * to);
        [a.min(b), a.max(b)]
    };
    let radius = bore.laid.diameter / 2.0;
    let mut out = vec![axis.cylinder(radius, [bore.low, bore.high])?];
    let pocket = bore.hole.counterbore.as_ref().map_or(0.0, |c| c.depth);
    if let Some(c) = bore.hole.counterbore.as_ref().filter(|c| c.depth > 0.0 && c.diameter > 0.0) {
        out.push(axis.cylinder(c.diameter / 2.0, run(0.0, c.depth))?);
    }
    if let Some(c) = &bore.hole.countersink
        && let Some((wide, narrow)) = point_length(c.diameter, c.angle_deg).zip(point_length(bore.laid.diameter, c.angle_deg))
        && wide > narrow
    {
        let (top, bottom) = (entry + down * pocket, entry + down * (pocket + wide - narrow));
        out.push(axis.turned(&[(0.0, bottom), (radius, bottom), (c.diameter / 2.0, top), (0.0, top)])?);
    }
    Ok(out)
}

/// The parts of a tool given by its sizes, and how long its point is. Without an angle that is
/// the point the hole's `floor` has, given as its width and how much deeper than the walls its tip
/// is: a flat end sent down to that tip would cut the target beside it.
fn round_tool(t: &ToolParam, hole_diameter: f64, floor: (f64, f64)) -> Result<(Vec<Part>, f64)> {
    let diameter = t.cutter.diameter.unwrap_or(hole_diameter);
    let point = match t.cutter.point_angle_deg {
        None => narrower_point(floor.0, floor.1, diameter),
        Some(angle) => point_length(diameter, angle).ok_or_else(|| bad(CMD, "`point_angle_deg` makes no point"))?,
    };
    if t.cutter.length <= point {
        return Err(bad(CMD, format!("the cutter's `length` must be more than its point, which is {point:.3} mm long")));
    }
    if t.stickout < t.cutter.length {
        return Err(bad(CMD, "`stickout` must be at least the cutter's `length`: the holder would stand on the cutting part"));
    }
    let round = |role, index, from: f64, to: f64, diameter: f64, point| Part {
        role,
        index,
        body: None,
        shape: Shape::Round { section: Section { from, to, radius: diameter / 2.0 }, point },
    };
    let mut parts = vec![round(ToolSection::Cutter, None, 0.0, t.cutter.length, diameter, point)];
    if t.stickout > t.cutter.length {
        parts.push(round(ToolSection::Shank, None, t.cutter.length, t.stickout, t.shank_diameter.unwrap_or(diameter), 0.0));
    }
    let mut from = t.stickout;
    for (i, h) in t.holder.iter().enumerate() {
        parts.push(round(ToolSection::Holder, Some(i), from, from + h.length, h.diameter, 0.0));
        from += h.length;
    }
    Ok((parts, point))
}

/// The tool's bodies as parts, their names, and how deep the cutter's tip is.
fn placed_tool(s: &Session, scene: &Scene<'_>, t: &ToolBodiesParam, axis: Axis) -> Result<(Vec<Part>, f64)> {
    let mut parts: Vec<Part> = Vec::new();
    let mut seen = HashSet::new();
    let mut tip = f64::INFINITY;
    for (role, tokens) in [(ToolSection::Cutter, Some(&t.cutter)), (ToolSection::Shank, t.shank.as_ref()), (ToolSection::Holder, t.holder.as_ref())] {
        let Some(tokens) = tokens else { continue };
        for name in scene.named(s, tokens)? {
            let Some(b) = scene.world.body(&name) else { continue };
            if no_solid(b).is_some() {
                return Err(bad(CMD, format!("`{name}` is no solid: a tool's bodies must be solids")));
            }
            if !seen.insert(name.clone()) {
                return Err(bad(CMD, format!("`{name}` is named for two parts of the tool")));
            }
            if role == ToolSection::Cutter {
                let [low, _] = solidcraft_kernel::levels_along_direction(&b.body, axis.start, axis.up).map_err(|e| kernel("the cutter's tip", &e))?;
                tip = tip.min(low);
            }
            parts.push(Part { role, index: None, body: Some(name), shape: Shape::Placed(Box::new(b.body.clone())) });
        }
    }
    if !tip.is_finite() {
        return Err(bad(CMD, "`tool_bodies` needs a cutter"));
    }
    if tip >= 0.0 {
        return Err(bad(CMD, "the cutter of `tool_bodies` stands above the hole: place the tool where it is at its deepest"));
    }
    Ok((parts, -tip))
}

/// How the tool goes: from where, how deep, and the bodies it is checked against.
struct Run<'a> {
    axis: Axis,
    travel: Travel,
    parts: &'a [Part],
}

impl Run<'_> {
    /// A box about all that `part` passes in `space`, or, without it, about where a placed body
    /// goes. `None` when neither can be told.
    fn reach(&self, part: &Part, space: Option<&Body>) -> Option<Aabb3> {
        if let Some(b) = space.and_then(|space| space.exact_bounds().ok()) {
            return Some(b.inflated(TOUCH_MM));
        }
        let Shape::Placed(body) = &part.shape else { return None };
        let b = body.exact_bounds().ok()?;
        let by = self.axis.up * (self.travel.end - self.travel.start);
        Some(b.union(&Aabb3 { min: b.min + by, max: b.max + by }).inflated(TOUCH_MM))
    }

    /// How deep the tip is when `part` first meets `solid`, which it does within the travel, and
    /// whose highest level in the part's way is `top`.
    fn first_met(&self, part: &Part, solid: &Body, top: f64, slim: f64) -> solidcraft_kernel::Result<f64> {
        let Travel { start, end } = self.travel;
        // A flat end meets the top where its level does; a pointed one meets it as much deeper as
        // the point is long at most; a placed body can be met anywhere on the way.
        let (mut before, mut after) = match &part.shape {
            Shape::Round { section, point } => {
                let flat = section.meets_at(self.travel, top);
                if *point <= 0.0 {
                    return Ok(flat);
                }
                (flat, (flat + point).min(end))
            }
            Shape::Placed(_) => (start, end),
        };
        let met = |depth: f64| -> solidcraft_kernel::Result<bool> {
            let space = part.space(self.axis, Travel { start, end: depth }, end, slim)?;
            Ok(shared(solid, &space, self.axis, TOUCH_VOLUME)?.is_some())
        };
        if met(before)? {
            return Ok(before);
        }
        for _ in 0..HALVINGS {
            if after - before <= 1e-4 {
                break;
            }
            let middle = (before + after) / 2.0;
            if met(middle)? {
                after = middle;
            } else {
                before = middle;
            }
        }
        Ok(after)
    }

    /// What `part` does to `solid`, a body in place or, with `uncut`, the material of the hole in
    /// it.
    fn hit(&self, part: &Part, solid: &Body, target: bool, uncut: bool) -> solidcraft_kernel::Result<Option<Hit>> {
        let slim = if target { WALL_MM } else { 0.0 };
        let end = self.travel.end;
        let mut space = part.space(self.axis, self.travel, end, slim)?;
        if uncut {
            // Only what no cutter has taken on the way down.
            for cutter in self.parts.iter().filter(|c| c.cuts()) {
                let taken = cutter.space(self.axis, self.travel, end, 0.0)?;
                match solidcraft_kernel::boolean(&space, &taken, BoolOp::Cut)? {
                    Some(left) => space = left,
                    None => return Ok(None),
                }
            }
        }
        let still = Travel { start: end, end };
        if let Some(both) = shared(solid, &space, self.axis, CONTACT_VOLUME)? {
            let depth = self.first_met(part, solid, both.high, slim)?;
            let mut phases = Vec::new();
            if Travel::phase_at(depth) == Phase::Approach {
                phases.push(AccessPhase::Approach);
            }
            let fed = match (Travel::phase_at(depth), self.travel.from_depth(0.0)) {
                (Phase::Feed, _) => true,
                (Phase::Approach, Some(feed)) => shared(solid, &part.space(self.axis, feed, end, slim)?, self.axis, CONTACT_VOLUME)?.is_some(),
                (Phase::Approach, None) => false,
            };
            if fed {
                phases.push(AccessPhase::Feed);
            }
            // The way out is the way in: what stood in it still does, except what was cut away.
            if !(target && (uncut || part.cuts())) {
                phases.push(AccessPhase::Retract);
            }
            let deepest = part.space(self.axis, still, end, slim)?;
            let at_full_depth = shared(solid, &deepest, self.axis, CONTACT_VOLUME)?.is_some();
            return Ok(Some(Hit { depth, phases, volume: both.volume, at_full_depth, touching: false }));
        }
        if part.cuts() || uncut {
            return Ok(None);
        }
        // Not in it, but against it: a hair further down it would be.
        let further = Travel { start: end + TOUCH_MM, end: end + TOUCH_MM };
        let touched = shared(solid, &part.space(self.axis, further, end, slim)?, self.axis, TOUCH_VOLUME)?;
        Ok(touched.map(|_| {
            let phase = if Travel::phase_at(end) == Phase::Approach { AccessPhase::Approach } else { AccessPhase::Feed };
            Hit { depth: end, phases: vec![phase], volume: 0.0, at_full_depth: true, touching: true }
        }))
    }
}

struct Hit {
    depth: f64,
    phases: Vec<AccessPhase>,
    volume: f64,
    at_full_depth: bool,
    touching: bool,
}

/// Everything the tool hits, the first met first, and what could not be checked.
fn collisions(s: &Session, scene: &Scene<'_>, run: &Run<'_>, placed: &[Placed<'_>]) -> Result<(Vec<Collision>, Vec<Unchecked>)> {
    let mut out = Vec::new();
    let mut unchecked: Vec<Unchecked> = Vec::new();
    let cutter = run.parts.iter().filter(|p| p.cuts()).filter_map(Part::radius).fold(0.0, f64::max);
    for part in run.parts {
        // One pair that can't be worked out is named with its reason, and the others go on.
        let mut missed = |body: &str, reason: String| {
            let of = |u: &Unchecked| u.body == body && u.section == Some(part.role) && u.section_index == part.index && u.tool_body == part.body;
            if !unchecked.iter().any(of) {
                unchecked.push(Unchecked {
                    body: body.to_string(),
                    section: Some(part.role),
                    section_index: part.index,
                    tool_body: part.body.clone(),
                    reason,
                });
            }
        };
        let space = part.space(run.axis, run.travel, run.travel.end, 0.0);
        let bounds = run.reach(part, space.as_ref().ok());
        for p in placed {
            stopped()?;
            let name = p.body.name.as_str();
            if let (Ok(b), Some(bounds)) = (p.body.body.exact_bounds(), &bounds)
                && box_gap(&b, bounds) > 0.0
            {
                continue;
            }
            let space = match &space {
                Ok(space) => space,
                Err(e) => {
                    missed(name, format!("the space this part of the tool passes could not be worked out: {e}"));
                    continue;
                }
            };
            if let Some(why) = no_solid(p.body) {
                if may_reach(&p.body.body, space, run.axis) {
                    missed(name, why.into());
                }
                continue;
            }
            // The hole's own material stands in the way of what does not cut, unless the cutter
            // clears it: a section no wider than the cutter comes down a hole already cut. In a
            // body the tool is not to drill, it stands in the way of all of it.
            let past = part.radius().is_some_and(|r| r <= cutter + WALL_MM);
            let uncut = p.target && !part.cuts() && !past;
            let mut solids: Vec<(&Body, bool)> = vec![(&p.body.body, false)];
            if uncut || !p.target {
                match &p.hole {
                    Ok(hole) => solids.extend(hole.iter().map(|b| (b, p.target))),
                    Err(why) => missed(name, why.clone()),
                }
            }
            let mut worst: Option<(Hit, bool)> = None;
            for (solid, uncut) in solids {
                match run.hit(part, solid, p.target, uncut) {
                    Ok(None) => {}
                    Ok(Some(hit)) => {
                        worst = Some(match worst {
                            None => (hit, uncut),
                            Some((other, was)) => {
                                let mut phases = other.phases.clone();
                                phases.extend(hit.phases.iter().filter(|x| !other.phases.contains(x)));
                                phases.sort_by_key(|x| *x as u8);
                                let first = if hit.depth < other.depth { hit.depth } else { other.depth };
                                let joined = Hit {
                                    depth: first,
                                    phases,
                                    volume: hit.volume + other.volume,
                                    at_full_depth: hit.at_full_depth || other.at_full_depth,
                                    touching: hit.touching && other.touching,
                                };
                                (joined, was && uncut)
                            }
                        });
                    }
                    Err(e) => missed(name, format!("the overlap could not be worked out: {e}")),
                }
            }
            let Some((hit, uncut)) = worst else { continue };
            out.push(Collision {
                body: name.to_string(),
                occurrence: scene.occurrence(s, name),
                target: p.target,
                hidden: !s.body_visible(name),
                section: part.role,
                section_index: part.index,
                tool_body: part.body.clone(),
                phase: hit.phases.first().copied().unwrap_or(AccessPhase::Feed),
                phases: hit.phases,
                depth_mm: hit.depth,
                at_full_depth: hit.at_full_depth,
                volume_mm3: hit.volume,
                touching: hit.touching,
                uncut,
            });
        }
    }
    // A call stopped on the way fails its last overlaps: that is no answer.
    stopped()?;
    out.sort_by(|a, b| a.depth_mm.total_cmp(&b.depth_mm).then(b.volume_mm3.total_cmp(&a.volume_mm3)).then(a.body.cmp(&b.body)));
    Ok((out, unchecked))
}

/// The least distance from the axis between two levels to `solid`, which lies between them.
fn off_axis(solid: &Body, axis: Axis, [low, high]: [f64; 2]) -> solidcraft_kernel::Result<Option<f64>> {
    let depth = high - low;
    if solid.fire_ray(axis.at(low - depth), axis.up)?.is_some_and(|hit| hit.depth <= 3.0 * depth) {
        return Ok(Some(0.0));
    }
    // The axis itself, as an edge of a slip of a block standing on it.
    let Some(plane) = axis.plane() else { return Ok(None) };
    let corner = [Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)];
    let region = Region2 { outer: Loop2::polygon(&corner), holes: Vec::new() };
    let Some(slip) = solidcraft_kernel::extrude(&plane, &[region], low, high)?.pop() else { return Ok(None) };
    let on = |p: Vec3| solidcraft_kernel::distance_to_line(axis.start.into(), axis.up.into(), p.into()) < 1e-6;
    let Some(edge) = slip.edge_ends(1e-3)?.iter().position(|[a, b]| on(*a) && on(*b)) else { return Ok(None) };
    let (faces, edges): (Vec<usize>, Vec<usize>) = ((0..solid.face_count()).collect(), (0..solid.edge_count()).collect());
    Ok(solid.closest_to_edge_of(&faces, &edges, &slip, edge)?.map(|c| c.distance))
}

/// What the axis alone tells: how far up a cylinder of `diameter` is free, for each body that
/// ends it, and the free radius from `low` up.
struct Free {
    ends: Vec<(String, usize, f64)>,
    bands: Vec<FreeBand>,
    unchecked: Vec<Unchecked>,
}

/// A body that could not be checked against the space about the axis.
fn unmeasured(body: &str, reason: String) -> Unchecked {
    Unchecked { body: body.to_string(), section: None, section_index: None, tool_body: None, reason }
}

fn free_space(axis: Axis, placed: &[Placed<'_>], diameter: f64, [low, high]: [f64; 2], steps: &[f64], reach: f64) -> Result<Free> {
    let mut free = Free { ends: Vec::new(), bands: Vec::new(), unchecked: Vec::new() };
    let what = "the space about the axis";
    let column = axis.cylinder((diameter / 2.0 - WALL_MM).max(diameter / 4.0), [0.0, high]).map_err(|e| kernel(what, &e))?;
    let about = axis.cylinder(reach, [low, high]).map_err(|e| kernel(what, &e))?;
    // What is looked at reaches over both: the hole's column is wider than a small `reach`.
    let wide = axis.cylinder(reach.max(diameter / 2.0), [low, high]).map_err(|e| kernel(what, &e))?;
    let bounds = wide.exact_bounds().map_err(|e| kernel(what, &e))?;
    // Each body's part about the axis, with the levels it lies between.
    let mut near: Vec<(&str, Body, [f64; 2])> = Vec::new();
    let mut cuts = steps.to_vec();
    for p in placed {
        stopped()?;
        let name = p.body.name.as_str();
        if p.body.body.exact_bounds().is_ok_and(|b| box_gap(&b, &bounds) > 0.0) {
            continue;
        }
        if let Some(why) = no_solid(p.body) {
            if may_reach(&p.body.body, &wide, axis) {
                free.unchecked.push(unmeasured(name, why.into()));
            }
            continue;
        }
        let drilled = match &p.hole {
            _ if p.target => &[][..],
            Ok(hole) => hole,
            Err(why) => {
                free.unchecked.push(unmeasured(name, why.clone()));
                &[]
            }
        };
        let whole = std::iter::once(&p.body.body).chain(drilled);
        let read = || -> solidcraft_kernel::Result<()> {
            for solid in whole {
                if let Some(both) = shared(solid, &column, axis, CONTACT_VOLUME)? {
                    free.ends.push((name.to_string(), p.step, both.low.max(0.0)));
                }
                if let Some(part) = solidcraft_kernel::boolean(solid, &about, BoolOp::Intersect)? {
                    let levels = solidcraft_kernel::levels_along_direction(&part, axis.start, axis.up)?;
                    cuts.extend(levels);
                    near.push((name, part, levels));
                }
            }
            Ok(())
        };
        if let Err(e) = read() {
            free.unchecked.push(unmeasured(name, format!("the space about it could not be worked out: {e}")));
        }
    }
    let levels = bands(low, high, &cuts, WALL_MM);
    if levels.len() > MAX_BANDS {
        return Err(bad(
            CMD,
            format!("too many bodies start and end about the axis (at most {MAX_BANDS} bands): give a smaller `max_radius` or `approach`"),
        ));
    }
    for band in levels {
        stopped()?;
        let [from, to] = band;
        let mut nearest: Option<(f64, &str)> = None;
        for (name, part, [bottom, top]) in &near {
            if *top <= from + WALL_MM / 2.0 || *bottom >= to - WALL_MM / 2.0 {
                continue;
            }
            let measured = axis.cylinder(reach * 2.0, band).and_then(|slab| match solidcraft_kernel::boolean(part, &slab, BoolOp::Intersect)? {
                Some(piece) => off_axis(&piece, axis, band),
                None => Ok(Some(f64::INFINITY)),
            });
            match measured {
                Ok(Some(off)) if off < reach && nearest.is_none_or(|(least, _)| off < least) => nearest = Some((off, name)),
                Ok(Some(_)) => {}
                Ok(None) => free.unchecked.push(unmeasured(name, "its distance from the axis could not be measured".into())),
                Err(e) => {
                    free.unchecked.push(unmeasured(name, format!("its distance from the axis could not be measured: {e}")));
                }
            }
        }
        let (radius, body) = nearest.map_or((reach, None), |(r, name)| (r, Some(name.to_string())));
        match free.bands.last_mut() {
            Some(last) if last.body == body && (last.radius_mm - radius).abs() < 1e-6 => last.to_mm = -to,
            _ => free.bands.push(FreeBand { from_mm: -from, to_mm: -to, radius_mm: radius, body }),
        }
    }
    // A call stopped on the way fails its last steps: that is no answer.
    stopped()?;
    let mut seen = HashSet::new();
    free.unchecked.retain(|u| seen.insert(u.body.clone()));
    free.ends.sort_by(|a, b| a.2.total_cmp(&b.2));
    for band in &mut free.bands {
        for v in [&mut band.from_mm, &mut band.to_mm, &mut band.radius_mm] {
            *v = round9(*v);
        }
    }
    Ok(free)
}

/// `v` without the last bits of a placement, so that a level hole reads as one.
fn round9(v: f64) -> f64 {
    let v = (v * 1e9).round() / 1e9;
    if v == 0.0 { 0.0 } else { v }
}

fn tidy(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z].map(round9)
}

/// What an answer rests on, as text: the same for the same design, tool and way.
fn basis_of(placed: &[Placed<'_>], rest: &Value) -> String {
    let mut bodies: Vec<String> = placed
        .iter()
        .map(|p| {
            let shape = match p.body.geometry_key() {
                Some(key) => format!("{key:x}"),
                None => format!("{:?} {:?}", p.body.body.exact_bounds().ok(), p.body.measure().ok().map(|m| m.volume)),
            };
            format!("{}\u{1}{}\u{1}{}\u{1}{shape}", p.body.name, p.target, p.step)
        })
        .collect();
    bodies.sort();
    format!("{:x}", Sha256::digest(json!([1, rest, bodies]).to_string()))
}

fn hole_access(s: &mut Session, p: &Value) -> Result<Value> {
    let p: HoleAccessParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if p.tool.is_some() && p.tool_bodies.is_some() {
        return Err(bad(CMD, "give `tool` or `tool_bodies`, not both"));
    }
    if p.tool_bodies.is_some() && p.depth.is_some() {
        return Err(bad(CMD, "`depth` is not taken with `tool_bodies`: they stand at the tool's deepest"));
    }
    if p.installed.is_some() && p.not_installed.is_some() {
        return Err(bad(CMD, "give `installed` or `not_installed`, not both"));
    }
    let world = s.world_state()?;
    if world.bodies.len() > MAX_BODIES {
        return Err(bad(CMD, format!("at most {MAX_BODIES} bodies")));
    }
    let paths = s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
    let scene = Scene { world: &world, paths };
    let asked = p.targets.as_ref().map(|t| scene.named(s, t)).transpose()?;
    let found = find_hole(s, &scene, &p, asked.as_ref())?;

    // Which way the tool comes from.
    let up = match &p.setup {
        None => found.up,
        Some(way) => {
            let way = solidcraft_doc::unit_direction(way.0).ok_or_else(|| bad(CMD, "`setup` must not be zero"))?;
            let turn = solidcraft_kernel::angle_between_deg(way.into(), found.up.into());
            let off = turn.min(180.0 - turn);
            if off > ALIGNED_DEG {
                return Err(bad(CMD, format!("the setup leans {off:.2}° from the hole's axis: the hole cannot be drilled along it in this setup")));
            }
            if turn < 90.0 { found.up } else { -found.up }
        }
    };
    let turned = affine::distance_along([0.0; 3], up.into(), found.up.into()) < 0.0;
    if turned && !found.through {
        return Err(bad(CMD, "the hole is closed on the side this setup comes from"));
    }
    // Levels from the highest point the targets' holes start at.
    let is_target = |name: &str| asked.as_ref().is_none_or(|t| t.contains(name));
    let first = found.planned.first().map(|(_, laid)| laid.entry).ok_or_else(|| bad(CMD, "no hole"))?;
    let rough = Axis { start: first, up };
    let ends = |axis: Axis, laid: &Laid| {
        let (a, b) = (axis.level(laid.entry), axis.level(laid.entry + laid.into * laid.depth));
        [a.min(b), a.max(b)]
    };
    let top = found.planned.iter().filter(|(h, _)| is_target(&h.body)).map(|(_, laid)| ends(rough, laid)[1]).fold(f64::NEG_INFINITY, f64::max);
    if !top.is_finite() {
        return Err(bad(CMD, "none of `targets` has the hole"));
    }
    let axis = Axis { start: rough.at(top), up };
    let bores: Vec<Bore> = found
        .planned
        .into_iter()
        .map(|(hole, laid)| {
            let [low, high] = ends(axis, &laid);
            Bore { hole, laid, low, high }
        })
        .collect();
    let drilled: Vec<&Bore> = bores.iter().filter(|b| is_target(&b.hole.body)).collect();
    let targets: BTreeSet<String> = drilled.iter().map(|b| b.hole.body.clone()).collect();
    if let Some(name) = asked.iter().flatten().find(|name| !targets.contains(*name)) {
        return Err(bad(CMD, format!("`{name}` has no such hole on this axis")));
    }
    let Some(lowest) = drilled.iter().min_by(|a, b| a.low.total_cmp(&b.low)) else { return Err(bad(CMD, "none of `targets` has the hole")) };
    let depth = -floor(lowest, axis, &world);
    let through = lowest.hole.through;
    let diameter = drilled.iter().map(|b| b.laid.diameter).fold(f64::INFINITY, f64::min);

    // The tool, and how deep its tip goes.
    let (parts, tip, tool) = match (&p.tool, &p.tool_bodies) {
        (Some(t), _) => {
            let pointed = if through { 0.0 } else { lowest.low + depth };
            let (parts, point) = round_tool(t, diameter, (lowest.laid.diameter, pointed))?;
            let tip = p.depth.unwrap_or(if through { depth + point } else { depth });
            (parts, tip, serde_json::to_value(t).unwrap_or_default())
        }
        (None, Some(t)) => {
            let (parts, tip) = placed_tool(s, &scene, t, axis)?;
            let shapes: Vec<Value> = parts
                .iter()
                .filter_map(|part| {
                    let b = world.body(part.body.as_deref()?)?;
                    Some(json!([part.role, b.name, b.geometry_key(), b.measure().ok().map(|m| m.volume)]))
                })
                .collect();
            (parts, tip, json!(shapes))
        }
        (None, None) => (Vec::new(), p.depth.unwrap_or(depth), Value::Null),
    };
    if let Some(name) = parts.iter().filter_map(|part| part.body.as_ref()).find(|name| targets.contains(*name)) {
        return Err(bad(CMD, format!("`{name}` is drilled: it cannot be part of the tool")));
    }

    // What is in place, and from which step on.
    let of_tool: HashSet<&str> = parts.iter().filter_map(|part| part.body.as_deref()).collect();
    let only = p.installed.as_ref().map(|t| scene.named(s, t)).transpose()?;
    let left_out = p.not_installed.as_ref().map(|t| scene.named(s, t)).transpose()?.unwrap_or_default();
    if let Some(name) = left_out.iter().find(|name| targets.contains(*name)) {
        return Err(bad(CMD, format!("`{name}` is drilled: it has to be in place")));
    }
    let steps: Vec<BTreeSet<String>> = p.sequence.iter().map(|t| scene.named(s, t)).collect::<Result<_>>()?;
    let mut step_of: HashMap<&str, usize> = HashMap::new();
    for (i, names) in steps.iter().enumerate() {
        for name in names {
            if targets.contains(name) {
                return Err(bad(CMD, format!("`{name}` is drilled: it is in place from the start, not from a step of `sequence`")));
            }
            step_of.entry(name.as_str()).or_insert(i + 1);
        }
    }
    let envelopes = super::envelopes::Envelopes::of(s, &world);
    let mut placed: Vec<Placed<'_>> = Vec::new();
    let mut not_installed = Vec::new();
    for b in &world.bodies {
        let name = b.name.as_str();
        let target = targets.contains(name);
        let named = only.as_ref().is_some_and(|t| t.contains(name)) || step_of.contains_key(name);
        if of_tool.contains(name) || (!target && !named && !envelopes.by_default(name, false)) {
            continue;
        }
        if !target && (left_out.contains(name) || (only.is_some() && !named)) {
            not_installed.push(b.name.clone());
            continue;
        }
        let hole = bores
            .iter()
            .filter(|bore| bore.hole.body == name)
            .map(|bore| material(bore, axis))
            .collect::<solidcraft_kernel::Result<Vec<_>>>()
            .map(|solids| solids.into_iter().flatten().collect())
            .map_err(|e| format!("the material of the hole in it could not be made: {e}"));
        placed.push(Placed { body: b, target, step: step_of.get(name).copied().unwrap_or(0), hole });
    }
    let hidden: Vec<String> = placed.iter().filter(|p| !s.body_visible(&p.body.name)).map(|p| p.body.name.clone()).collect();

    // From above everything in place, unless told.
    let approach = p.approach.unwrap_or_else(|| {
        let frame = axis.plane();
        let tops = placed.iter().filter_map(|p| solidcraft_kernel::box_levels(&p.body.body, frame.as_ref()?).ok()).map(|[_, high]| high);
        tops.fold(0.0, f64::max) + 1.0
    });
    if !(approach.is_finite() && approach <= 100.0 * MAX_SIZE) {
        return Err(bad(CMD, "the bodies reach too far up the hole's axis: give `approach`"));
    }
    let reach = p.max_radius.unwrap_or(DEFAULT_MAX_RADIUS);
    let basis =
        basis_of(&placed, &json!([axis.start, axis.up, depth, diameter, through, tip, approach, tool, steps, parts.is_empty().then_some(reach)]));
    let basis_current = p.basis.as_ref().map(|earlier| *earlier == basis);

    let source = lowest.hole.source_feature.as_ref();
    let hole = AccessHole {
        feature: source.map(|f| crate::schema::holes::SourceFeature { id: f.id, name: f.name.clone() }),
        start: tidy(axis.start),
        towards_spindle: tidy(axis.up),
        diameter_mm: round9(diameter),
        depth_mm: round9(depth),
        through,
        targets: targets.iter().cloned().collect(),
    };
    let installs = |k: usize| k.checked_sub(1).and_then(|i| steps.get(i)).map(|names| names.iter().cloned().collect()).unwrap_or_default();
    let numbered = if steps.is_empty() { 0..0 } else { 0..steps.len() + 1 };
    let mut reply = HoleAccess {
        hole,
        clear: None,
        tip_depth_mm: None,
        approach_mm: approach,
        tool: parts.iter().filter_map(Part::sizes).collect(),
        collisions: None,
        free: None,
        sequence: Vec::new(),
        hidden,
        not_installed,
        unchecked: Vec::new(),
        basis,
        basis_current,
    };
    let step = |name: &str| step_of.get(name).copied().unwrap_or(0);
    if parts.is_empty() {
        let walls: Vec<f64> = drilled
            .iter()
            .flat_map(|b| {
                let pocket = b.hole.counterbore.as_ref().map_or(0.0, |c| c.depth);
                [b.low, b.high, b.low + pocket, b.high - pocket]
            })
            .collect();
        // From the end of the lowest hole's walls: a drill point below it leaves no radius.
        let free = free_space(axis, &placed, diameter, [lowest.low, approach], &walls, reach)?;
        let first = |k: usize| free.ends.iter().find(|(_, step, _)| *step <= k);
        reply.sequence = numbered
            .map(|k| StepResult {
                step: k,
                installs: installs(k),
                clear: None,
                clear_length_mm: Some(first(k).map_or(approach, |e| e.2)),
                blocked_by: first(k).map(|e| e.0.clone()).into_iter().collect(),
            })
            .collect();
        let end = free.ends.first();
        reply.free = Some(FreeSpace {
            clear_length_mm: end.map_or(approach, |e| e.2),
            blocked_by: end.map(|e| e.0.clone()),
            max_radius_mm: reach,
            bands: free.bands,
        });
        reply.unchecked = free.unchecked;
    } else {
        let run = Run { axis, travel: Travel { start: -approach, end: tip }, parts: &parts };
        let (hits, unchecked) = collisions(s, &scene, &run, &placed)?;
        reply.sequence = numbered
            .map(|k| {
                let mut blocked_by: Vec<String> = Vec::new();
                for hit in hits.iter().filter(|hit| step(&hit.body) <= k) {
                    if !blocked_by.contains(&hit.body) {
                        blocked_by.push(hit.body.clone());
                    }
                }
                let known = !unchecked.iter().any(|u| step(&u.body) <= k);
                StepResult { step: k, installs: installs(k), clear: Some(blocked_by.is_empty() && known), clear_length_mm: None, blocked_by }
            })
            .collect();
        reply.clear = Some(hits.is_empty() && unchecked.is_empty());
        reply.tip_depth_mm = Some(tip);
        reply.collisions = Some(hits);
        reply.unchecked = unchecked;
    }
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}
