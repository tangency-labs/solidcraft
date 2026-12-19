//! Fastener Checks (`inspect.fastener_checks`, #24216): for each placed standard fastener, the
//! solid wall between its hole and the outside of the body it is seated in, and whether a tool
//! can reach it. Read-only: nothing is added to the design.
//!
//! The wall is measured on the exact B-rep by [`solidcraft_feature_holes::hole_ligament_body::hole_ligament`]: the shortest
//! distance from the hole's cylinders and cones (a bore, its countersink or counterbore) to the
//! host's nearest other face (the outer boundary or another hole), leaving out the planes square to
//! the axis: the wall around the hole, not the floor under a blind hole. The tool is a socket (about a
//! hex head or a nut) or a hex key (into a socket in the head): a cylinder about the fastener's
//! axis along the way its head points, checked as `inspect.socket_reach` checks a socket's space.
//! `parts.fastener` adds the same checks to its reply on request and never refuses a placement
//! because of them.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::CommandSpec;
use super::socket_reach::{Space, blockers};
use crate::params::{bad, bool_, num, string_list};
use crate::schema::fastener_checks::{FastenerCheck, FastenerChecks, FastenerChecksParams, MAX_EDGE_DISTANCE, NearestFace, ToolClearance};
use crate::schema::parts::InsertedPart;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session, Vec3};

const CONTRACT: TypedContract<FastenerChecksParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("inspect.fastener_checks", "Fastener Checks", crate::checked!("inspect.fastener_checks", fastener_checks))
        .icon("fastener")
        .noundo()
        .read_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<FastenerChecks>)
        .params(
            "fasteners?: [components or occurrences, by name or id] (default: every placed standard part); min_edge_distance_mm?: mm (a hole nearer the outside of its body is a violation); \
         check_tool_clearance?: bool (also check that a socket or hex key reaches the head along the axis) \
         → fasteners: [{fastener, component, occurrence, position, axis (the way the head points), host (the body whose hole it sits in), hole_diameter_mm, \
         edge_distance_mm (the thinnest solid wall: from the hole's bore, countersink or counterbore to the host's other faces, except planes square to the axis, exact), \
         nearest_face: {body, face, point, hole_point}, violation?, unchecked? (why no distance), tool?: {tool: socket | hex key, diameter_mm, length_mm, origin, direction, clear?, reason, blocked, unchecked}}], violations. \
         Nothing is added to the design",
        ),
];

/// A hole whose nearer end lies this far (mm) from the fastener's seat, along its axis, is the one
/// it sits in: a countersunk head seats a little above or below the rim it was picked on. The seat
/// is that of the part seated directly on the host, so a washer's thickness does not count.
const SEAT_REACH: f64 = 2.0;

/// The fastener's envelope (its head, or the widest standard part stacked under it) grown by this
/// many mm is the widest bore on the axis that counts as its hole.
const HOLE_MARGIN: f64 = 1.0;

/// Most bodies and occurrences one call goes through, as `inspect.socket_reach` limits bodies.
const MAX_BODIES: usize = 20_000;
const MAX_OCCURRENCES: usize = 20_000;

/// Parts are coaxial when their axes agree within this (unit vectors) and the line is off by less
/// than [`LINE_TOL`] mm.
const AXIS_TOL: f64 = 1e-6;
const LINE_TOL: f64 = 1e-3;

/// A socket's outside diameter over the hex's width across flats: a six-point socket's wall.
const SOCKET_FACTOR: f64 = 1.5;

/// A hex key's width over the socket's width across flats: its corners, a little clear.
const KEY_FACTOR: f64 = 1.2;

/// How far past the drive's top the tool's space runs (mm).
const TOOL_LENGTH: f64 = 30.0;

/// The tool's space starts this far (mm) off the plane it would otherwise start on, which the
/// host's face or the part's head lies in: faces that only touch are not an overlap to work out.
const TOOL_LIFT: f64 = 0.01;

/// One body of the world: its name, its definition's, its component, the occurrences it is placed
/// through and its placement, as `Document::body_frames_with_source` gives them.
type Frame = (String, String, u64, Vec<u64>, solidcraft_doc::Mat);

/// What to check besides what every fastener gets.
pub(crate) struct Options {
    /// A hole nearer the outside than this is a violation.
    pub min_edge: Option<f64>,
    /// Check that a tool reaches the fastener.
    pub tool: bool,
}

/// The options a call gives, `null` and a key left out being the same.
pub(crate) fn options(p: &Value, cmd: &str) -> Result<Options> {
    let min_edge = match p.get("min_edge_distance_mm") {
        None | Some(Value::Null) => None,
        Some(_) => Some(
            num(p, "min_edge_distance_mm")
                .filter(|x| *x >= 0.0 && *x <= MAX_EDGE_DISTANCE)
                .ok_or_else(|| bad(cmd, format!("`min_edge_distance_mm` must be a length in mm from 0 to {MAX_EDGE_DISTANCE}")))?,
        ),
    };
    let tool = match p.get("check_tool_clearance") {
        None | Some(Value::Null) => false,
        Some(_) => bool_(p, "check_tool_clearance").ok_or_else(|| bad(cmd, "`check_tool_clearance` must be true or false"))?,
    };
    Ok(Options { min_edge, tool })
}

fn fastener_checks(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.fastener_checks";
    let opts = options(p, cmd)?;
    let names = string_list(cmd, p, "fasteners")?;
    let only = if p.get("fasteners").is_none_or(Value::is_null) { None } else { Some(occurrences_named(s, &names, cmd)?) };
    let fasteners = check(s, only.as_deref(), &opts, cmd)?;
    let violations = fasteners.iter().filter(|c| c.violation == Some(true) || c.tool.as_ref().is_some_and(|t| t.clear == Some(false))).count();
    let reply = FastenerChecks { fasteners, violations, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// `parts.fastener`'s opt-in checks (#24216): with `min_edge_distance_mm` or `check_tool_clearance`
/// in `p`, the checks of the parts just placed go into the reply as `checks`, with a `warnings`
/// line for each violation. With neither, the reply is left as it is. A check that fails is a
/// warning, never a refused placement; only a parameter that is not a length or a flag is refused.
pub(crate) fn add_checks(s: &Session, opts: &Options, cmd: &str, out: &mut InsertedPart) {
    if opts.min_edge.is_none() && !opts.tool {
        return;
    }
    let placed = out.occurrences.clone().unwrap_or_else(|| vec![out.occurrence]);
    match check(s, Some(&placed), opts, cmd) {
        Ok(checks) => {
            out.warnings.extend(warnings(&checks, opts));
            out.checks = Some(checks);
        }
        Err(e) => out.warnings.push(format!("fastener checks not made: {e}")),
    }
}

/// A line for each violation in `checks`, and for each check asked for that could not be made.
fn warnings(checks: &[FastenerCheck], opts: &Options) -> Vec<String> {
    let mut lines = Vec::new();
    for c in checks {
        if opts.min_edge.is_some() && c.edge_distance_mm.is_none() {
            lines.push(format!("{}: edge distance not checked: {}", c.fastener, c.unchecked.as_deref().unwrap_or("no wall found")));
        }
        if let Some(tool) = &c.tool
            && tool.clear.is_none()
        {
            lines.push(format!("{}: tool clearance not checked: {}", c.fastener, tool.reason));
        }
        if c.violation == Some(true) {
            let (distance, host) = (c.edge_distance_mm.unwrap_or(0.0), c.host.as_deref().unwrap_or("its host"));
            let min = opts.min_edge.unwrap_or(0.0);
            lines.push(format!("{}: its hole is {distance:.2} mm from the outside of {host}, under the {min} mm asked", c.fastener));
        }
        if let Some(tool) = &c.tool
            && tool.clear == Some(false)
        {
            lines.push(format!("{}: {}", c.fastener, tool.reason));
        }
    }
    lines
}

/// The name of component `id`.
fn component_name(s: &Session, id: u64) -> Option<&str> {
    s.doc.components.iter().find(|c| c.id == id).map(|c| c.name.as_str())
}

/// The occurrences of standard parts that `names` name: each a component or an occurrence, by name
/// or id; a component stands for every placement of it.
fn occurrences_named(s: &Session, names: &[String], cmd: &str) -> Result<Vec<u64>> {
    let mut ids = Vec::new();
    for name in names {
        let found: Vec<u64> = s
            .doc
            .occurrences
            .iter()
            .filter(|o| s.doc.parts.contains_key(&o.component))
            .filter(|o| {
                o.name == *name
                    || o.id.to_string() == *name
                    || o.component.to_string() == *name
                    || component_name(s, o.component) == Some(name.as_str())
            })
            .map(|o| o.id)
            .collect();
        if found.is_empty() {
            return Err(bad(cmd, format!("no placed standard part `{name}`")));
        }
        ids.extend(found);
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

/// Where an occurrence's part is seated (the origin of its frame) and the unit direction of its
/// +z, in the world.
fn frame_of(placed: &solidcraft_doc::Document, occ: u64) -> (Vec3, Vec3) {
    let m = solidcraft_doc::joints::occurrence_world(placed, occ);
    let position = solidcraft_doc::apply_point(&m, Vec3::ZERO);
    let axis = solidcraft_doc::unit_direction(solidcraft_doc::apply_vector(&m, Vec3::Z)).unwrap_or(Vec3::Z);
    (position, axis)
}

/// What a check works from.
struct Ctx<'a> {
    s: &'a Session,
    placed: &'a solidcraft_doc::Document,
    world: &'a solidcraft_doc::ModelState,
    frames: &'a [Frame],
    /// Each placed standard part's occurrence, seat and axis.
    parts: HashMap<u64, (Vec3, Vec3)>,
    opts: &'a Options,
    cmd: &'a str,
}

/// The checks of the placed standard parts in `only` (occurrence ids; `None`: all of them), in the
/// order of their occurrences.
pub(crate) fn check(s: &Session, only: Option<&[u64]>, opts: &Options, cmd: &str) -> Result<Vec<FastenerCheck>> {
    let world = s.world_state()?;
    if world.bodies.len() > MAX_BODIES {
        return Err(bad(cmd, format!("at most {MAX_BODIES} bodies")));
    }
    if s.doc.occurrences.len() > MAX_OCCURRENCES {
        return Err(bad(cmd, format!("at most {MAX_OCCURRENCES} occurrences")));
    }
    let st = s.model.state();
    let placed = s.placed_document();
    let frames = placed.body_frames_with_source(&st);
    // The standard parts' frames, once, indexed by occurrence id.
    let parts: HashMap<u64, (Vec3, Vec3)> =
        s.doc.occurrences.iter().filter(|o| s.doc.parts.contains_key(&o.component)).map(|o| (o.id, frame_of(&placed, o.id))).collect();
    let ctx = Ctx { s, placed: &placed, world: &world, frames: &frames, parts, opts, cmd };
    let mut out = Vec::new();
    for occ in &s.doc.occurrences {
        if s.doc.parts.contains_key(&occ.component) && only.is_none_or(|ids| ids.contains(&occ.id)) {
            out.push(ctx.one(occ));
        }
    }
    Ok(out)
}

impl Ctx<'_> {
    /// The checks of one placed part.
    fn one(&self, occ: &solidcraft_doc::Occurrence) -> FastenerCheck {
        let (position, axis) = self.frame(occ.id);
        let fastener = if occ.name.is_empty() { component_name(self.s, occ.component).unwrap_or("").to_string() } else { occ.name.clone() };
        let mut check = FastenerCheck {
            fastener,
            component: occ.component,
            occurrence: occ.id,
            position: [position.x, position.y, position.z],
            axis: [axis.x, axis.y, axis.z],
            host: None,
            hole_diameter_mm: None,
            edge_distance_mm: None,
            nearest_face: None,
            violation: None,
            unchecked: None,
            tool: None,
        };
        self.edge(occ.id, position, axis, &mut check);
        if self.opts.tool {
            check.tool = Some(self.tool(occ, position, axis));
        }
        check
    }

    /// Where an occurrence's part is seated (the origin of its frame) and the unit direction of its
    /// +z, in the world.
    fn frame(&self, occ: u64) -> (Vec3, Vec3) {
        self.parts.get(&occ).copied().unwrap_or_else(|| frame_of(self.placed, occ))
    }

    /// Whether the occurrence's part lies on the line through `position` along `axis`: its axis
    /// agrees with it (either way) within [`AXIS_TOL`] and its seat is within [`LINE_TOL`] mm of it.
    fn coaxial(&self, occ: u64, position: Vec3, axis: Vec3) -> bool {
        let (there, direction) = self.frame(occ);
        solidcraft_feature_holes::hole_ligament::coaxial(position.into(), axis.into(), there.into(), direction.into(), AXIS_TOL, LINE_TOL)
    }

    /// Whether a joined part is seated at or behind `position` along `axis`, on the axis or not: a
    /// washer under a bolt stands aside, a part in front of the tool, such as a jam nut, does not.
    fn joined_behind(&self, occ: u64, position: Vec3, axis: Vec3) -> bool {
        let (there, _) = self.frame(occ);
        solidcraft_feature_holes::hole_ligament::behind(position.into(), axis.into(), there.into(), LINE_TOL)
    }

    /// Whether the occurrence's part is coaxial with the one at `position` and seated at or behind
    /// it along `axis`, the tool's way (a bolt through a nut), not in front of it (a jam nut on
    /// top of a nut stands in the tool's way).
    fn behind(&self, occ: u64, position: Vec3, axis: Vec3) -> bool {
        let (there, _) = self.frame(occ);
        self.coaxial(occ, position, axis) && solidcraft_feature_holes::hole_ligament::behind(position.into(), axis.into(), there.into(), LINE_TOL)
    }

    /// Whether the occurrence is a placed standard part.
    fn is_part(&self, occ: u64) -> bool {
        self.parts.contains_key(&occ)
    }

    /// The widest bore about its axis that counts as the hole an occurrence's part sits in: the
    /// radius of the smallest cylinder that holds the part, and a margin. A hex head or nut sits
    /// in a counterbore sized for its socket, 0.75 of its width across flats in all if that is
    /// more than 1 mm beyond it.
    fn envelope(&self, occ: u64) -> Option<f64> {
        let o = self.s.doc.occurrences.iter().find(|o| o.id == occ)?;
        let part = self.s.doc.parts.get(&o.component)?;
        let radius = super::parts::envelope_radius(&part.family, &part.size, part.length)?;
        let socket = super::parts::drive(&part.family, &part.size, part.length).filter(|d| !d.key).map_or(0.0, |d| 0.75 * d.across_flats);
        Some((radius + HOLE_MARGIN).max(socket))
    }

    /// Where the part is seated, from its joints: the occurrence whose bodies hold the hole (the
    /// one it is seated on, or, for a part seated on another standard part, a screw on a washer,
    /// the one that part is seated on), the part seated directly on it, and the standard parts
    /// from the one checked to that one. None when a joint does not say.
    fn seat_chain(&self, occ: u64) -> Option<(u64, u64, Vec<u64>)> {
        let mut at = occ;
        let mut chain = vec![occ];
        for _ in 0..8 {
            let joint = self.s.doc.assembly.joints.iter().find(|j| j.b.occurrence == at)?;
            let host = joint.a.occurrence;
            if !self.is_part(host) {
                return Some((host, at, chain));
            }
            chain.push(host);
            at = host;
        }
        None
    }

    /// The thinnest solid wall around the hole the part sits in. A part with no joint looks for a
    /// hole about its axis in every body that is not a standard part.
    fn edge(&self, occ: u64, position: Vec3, axis: Vec3, check: &mut FastenerCheck) {
        let seat = self.seat_chain(occ);
        let host = seat.as_ref().map(|(h, ..)| *h);
        // The hole is measured from the seat of the part on the host: a washer's thickness is no gap.
        let (from, chain) = match &seat {
            Some((_, on, chain)) => (self.frame(*on).0, chain.clone()),
            None => (position, vec![occ]),
        };
        let widest = chain.iter().filter_map(|id| self.envelope(*id)).fold(0.0, f64::max);
        let bodies = self.frames.iter().filter(|f| match host {
            Some(h) => f.3.last().copied().unwrap_or(0) == h,
            None => !self.s.doc.parts.contains_key(&f.2),
        });
        let mut best: Option<(&str, solidcraft_feature_holes::hole_ligament::HoleLigament)> = None;
        let mut failure = None;
        for f in bodies {
            let Some(model_body) = self.world.body(&f.0) else { continue };
            match solidcraft_feature_holes::hole_ligament_body::hole_ligament(&model_body.body, from, axis, SEAT_REACH, widest) {
                Ok(Some(hole)) => {
                    if best.as_ref().is_none_or(|(_, b)| hole.gap < b.gap) {
                        best = Some((f.0.as_str(), hole));
                    }
                }
                Ok(None) => {}
                Err(e) => failure = Some(e.to_string()),
            }
        }
        let Some((body, hole)) = best else {
            check.unchecked = Some(match failure {
                Some(e) => format!("the edge distance could not be worked out: {e}"),
                None if host.is_some() => "no round hole the check can read about its axis in the body it is seated on".to_string(),
                None => "no round hole the check can read about its axis".to_string(),
            });
            return;
        };
        check.host = Some(body.to_string());
        if hole.radius > 0.0 {
            check.hole_diameter_mm = Some(2.0 * hole.radius);
        }
        let Some(near) = hole.nearest else {
            check.unchecked = Some(if hole.dropped > 0 {
                format!("no wall with material behind it was found (faces set aside, open air behind them: {})", hole.dropped)
            } else {
                "the host has no other face to measure to".to_string()
            });
            return;
        };
        check.edge_distance_mm = Some(near.distance);
        check.nearest_face = Some(NearestFace { body: body.to_string(), face: near.face, point: near.to, hole_point: near.from });
        check.violation = self.opts.min_edge.map(|min| near.distance + 1e-9 < min);
    }

    /// Whether a tool reaches the part's head or drive along its axis.
    fn tool(&self, occ: &solidcraft_doc::Occurrence, position: Vec3, axis: Vec3) -> ToolClearance {
        let answer = |tool: &str, diameter: f64, length: f64, origin: Vec3, clear: Option<bool>, reason: String| ToolClearance {
            tool: tool.to_string(),
            diameter_mm: diameter,
            length_mm: length,
            origin: [origin.x, origin.y, origin.z],
            direction: [axis.x, axis.y, axis.z],
            clear,
            reason,
            blocked: Vec::new(),
            unchecked: Vec::new(),
        };
        let Some(part) = self.s.doc.parts.get(&occ.component) else {
            return answer("none", 0.0, 0.0, position, None, "not a standard part".to_string());
        };
        let Some(drive) = super::parts::drive(&part.family, &part.size, part.length) else {
            return answer("none", 0.0, 0.0, position, None, "no drive: a tool does not turn this part".to_string());
        };
        // A socket goes down over the head to the seating plane; a key only into the socket in its top.
        let (tool, factor, start) = if drive.key { ("hex key", KEY_FACTOR, drive.top) } else { ("socket", SOCKET_FACTOR, 0.0) };
        let start = start + TOOL_LIFT;
        let diameter = factor * drive.across_flats;
        let length = drive.top - start + TOOL_LENGTH;
        let origin = position + axis * start;
        let body = match solidcraft_kernel::cylinder(origin, axis, diameter / 2.0, length) {
            Ok(body) => body,
            Err(e) => return answer(tool, diameter, length, origin, None, format!("the tool's space could not be built: {e}")),
        };
        let space = Space { origin, direction: axis, body };
        // The part itself, the standard parts it is joined to and every standard part on its axis
        // (the bolt through a nut, whose tip is in the socket) are not in the way.
        let mut mine = HashSet::from([occ.id]);
        for j in &self.s.doc.assembly.joints {
            let other = if j.b.occurrence == occ.id {
                j.a.occurrence
            } else if j.a.occurrence == occ.id {
                j.b.occurrence
            } else {
                continue;
            };
            // A part joined in front of the tool (a jam nut placed on this nut) is in its way.
            if self.is_part(other) && self.joined_behind(other, position, axis) {
                mine.insert(other);
            }
        }
        for o in &self.s.doc.occurrences {
            if o.id != occ.id && self.is_part(o.id) && self.behind(o.id, position, axis) {
                mine.insert(o.id);
            }
        }
        let ignore: Vec<String> = self.frames.iter().filter(|f| mine.contains(&f.3.last().copied().unwrap_or(0))).map(|f| f.0.clone()).collect();
        match blockers(self.world, &space, length, &ignore, self.cmd) {
            Ok((blocked, unchecked)) => {
                let clear = match (blocked.is_empty(), unchecked.is_empty()) {
                    (true, true) => Some(true),
                    (true, false) => None,
                    (false, _) => Some(false),
                };
                let reason = if clear == Some(true) {
                    format!("nothing is in the {diameter:.1} mm {tool}'s way along the axis, over {length:.1} mm")
                } else if blocked.is_empty() {
                    let names: Vec<String> = unchecked.iter().map(|u| format!("{} ({})", u.body, u.reason)).collect();
                    format!("the {diameter:.1} mm {tool}'s way could not be fully checked: {}", names.join(", "))
                } else {
                    let names: Vec<String> =
                        blocked.iter().map(|b| format!("{} ({:.2} mm³, from {:.2} mm along the axis)", b.body, b.volume_mm3, b.from_mm)).collect();
                    format!("the {diameter:.1} mm {tool} is blocked by {}", names.join(", "))
                };
                let mut out = answer(tool, diameter, length, origin, clear, reason);
                out.blocked = blocked;
                out.unchecked = unchecked;
                out
            }
            Err(e) => answer(tool, diameter, length, origin, None, format!("the tool's space could not be checked: {e}")),
        }
    }
}

#[cfg(test)]
#[path = "fastener_checks_tests.rs"]
mod tests;
