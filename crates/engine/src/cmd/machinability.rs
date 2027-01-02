//! Machinability (`inspect.machinability`, #24119): whether bodies can be milled from a set of
//! setups, and which cutters their inside corners ask for. Every direction, radius and extent
//! comes from the kernel through [`solidcraft_feature_fabrication::machinability_body::analyse`], read from the
//! exact faces and edges of each body; this is the command layer: the parameters, the limits the
//! findings are held to, the grouping of the inside radii by size and the matching of each
//! radius to the shop's cutters. Read-only: the design is not touched.
//!
//! The rules, for the setups given (default: `[0, 0, 1]` for a 3-axis machine, the six cardinal
//! directions for 3+2 and 5-axis):
//! - a straight inside edge between two planar faces along a setup, in a corner of any angle,
//!   is a `sharp_internal_corner` (error): radius 0, no round cutter cuts it. Not so when a
//!   setup not along the edge reaches both faces: a flat cutter from that side cuts it, so
//!   adding setups never adds a finding;
//! - a concave round along a setup (an inside fillet, a pocket's rounded corner, a slot's end;
//!   not a drilled hole, and not one another setup reaches) under `min_internal_radius_mm` is a
//!   `small_internal_radius` (warning), and one deeper than `max_ld_ratio` times its diameter a
//!   `high_ld_ratio` (warning). A round kept as a blend definition is not seen;
//! - a face no setup reaches is an `undercut` (error): a face reaches a setup when no part of it
//!   faces away from the cutter and, for planes and cylinders, nothing shades it along the
//!   setup. A plane square to a setup at the body's lowest level along it, the stock's
//!   underside, is not one;
//! - two opposite parallel planar faces closer than `min_wall_mm` make a `thin_wall` (warning),
//!   and so does the tip of a pointed hole nearer than that, along the hole's axis, to the next
//!   boundary of the body (#44835). The reply tells the two apart; a drill point whose wall the
//!   kernel could not establish is listed in `unchecked_walls`, not passed over;
//! - two opposite parallel planar walls facing each other along a reachable setup with clear air
//!   between them narrower than the smallest shop cutter (`tool_diameters_mm`, error) — or twice
//!   `min_internal_radius_mm` when no cutters were given (warning) — make a `narrow_gap`, and
//!   machinable gaps also ask for the largest shop cutter that fits their width in
//!   `required_tools_mm` (#25862);
//! - with `tool_diameters_mm`, a radius R takes the largest cutter of at most 2 R, and one under
//!   the smallest cutter is a `no_matching_tool` (error). Rounds of one radius (to a thousandth
//!   of a millimetre) are one group; the smallest cutter is *orphan* when two or more cutters
//!   are asked for and the smallest is asked for by at most two rounds and by fewer rounds than
//!   each other: its radii are listed with the next larger cutter in the list and the radius
//!   (half its diameter) that would let that cutter in.

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_feature_fabrication::machinability_body as kernel;
use solidcraft_kernel::KernelError;
use solidcraft_kernel::api::TipWall;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::machinability::{
    FaceRef, Issue, IssueKind, Machinability, MachinabilityParams, Machine, OrphanRadius, RadiusGroup, Severity, Summary, ToolRationalization,
    UncheckedWall, UnjudgedFace, WallCheck,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CONTRACT: TypedContract<MachinabilityParams> = TypedContract::new();

/// Most bodies one call looks at when none is named.
const MAX_BODIES: usize = 64;
/// Most shop cutters one call takes.
const MAX_TOOLS: usize = 256;
/// Largest limit or diameter accepted (mm, or a ratio): far past any real part.
const MAX_LIMIT: f64 = 1.0e6;
/// Radii are grouped to this many to the millimetre: a thousandth.
const RADIUS_SCALE: f64 = 1000.0;
/// Slack (mm) on comparing a radius with a limit or a cutter: a nanometre allows for rounding.
const FIT: f64 = 1e-6;
/// The most rounds that may ask for the smallest cutter for it to be an orphan.
const ORPHAN_MOST: usize = 2;
/// The default smallest inside radius (mm).
const MIN_RADIUS: f64 = 1.5;
/// The default largest depth over diameter.
const MAX_LD: f64 = 5.0;
/// The default thinnest wall (mm).
const MIN_WALL: f64 = 1.5;
/// The directions of the cardinal setups: +X, -X, +Y, -Y, +Z, -Z.
const CARDINAL: &[[f64; 3]] = &[[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("inspect.machinability", "Check Machinability", crate::checked!("inspect.machinability", machinability))
    .icon("measure")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<Machinability>)
    .params(
        "body?: name; bodies?: [names] (default: every visible solid body); machine?: 3axis | 3plus2 | 5axis (default 3axis; only chooses the default setups); \
         setups?: [[dx,dy,dz]] directions the cutter comes from, 1…64 (default [[0,0,1]] for 3axis; the six cardinal directions ±X ±Y ±Z for 3plus2 and 5axis, \
         which stage 1 uses to approximate a five-axis machine's reach); min_internal_radius_mm?: smallest inside radius, default 1.5 (only corners whose axis runs \
         along a setup count; a sharp inside corner is radius 0); max_ld_ratio?: largest depth / (2 × radius), default 5; min_wall_mm?: thinnest wall, default 1.5 \
         (judged between opposite parallel planar faces, and behind the point of a pointed hole along the hole's axis: not the least wall in every direction); tool_diameters_mm?: [mm] the shop's cutters, each inside radius R takes the largest of at most 2 R \
         → machine, setups_used, bodies_checked, issues: [{kind: sharp_internal_corner | small_internal_radius | high_ld_ratio | undercut | thin_wall | narrow_gap | no_matching_tool, \
         severity: error | warning, body, face?, faces?, edge?, location: [x,y,z], locations?: [[x,y,z], [x,y,z]], wall_check?, measured_mm?, ratio?, limit?, setup_index?, message}] \
         (a thin_wall has both its faces, a point of each in locations, and wall_check: parallel_faces | axial, axial from the tip of a pointed hole along its axis to the next boundary), \
         internal_radii: [{radius_mm, count, max_depth_mm, max_ld_ratio, min_tool_diameter_mm (2 × radius), matched_tool_mm?, faces: [{body, face}]}], \
         tool_rationalization: {required_tools_mm, orphan_radii: [{radius_mm, count, forced_tool_mm, next_larger_tool_mm, suggested_radius_mm, faces}]} (the smallest \
         cutter, asked for by at most two rounds and fewer than each other cutter), summary: {total_issues, errors, warnings, sharp_internal_corners, small_radii, \
         high_ld, undercuts, thin_walls, narrow_gaps, no_matching_tools, machinable_in_setups (no undercut among the judged faces), unjudged_faces}, shadows_checked, thin_walls_checked, drill_point_walls_checked, \
         unchecked_walls: [{body, face?, location?}] (drill points whose wall could not be established, not findings), narrow_gaps_checked. An inside corner or radius is reported only when no other \
         setup is proven to reach it: clearing by an extra setup needs the shadow test (shadows_checked true; it is false when a face is a blend round, torus or spline, \
         or the body has very many faces, and then every inside corner along a setup is reported). Only planes and cylinders are judged for undercuts: a face is an undercut when no setup reaches it (facing the \
         cutter, and not shaded). Faces on any other surface (cone, sphere, torus, spline, revolution, blend, sweep) are never judged: they are listed \
         in unjudged_faces: [{body, face, surface, location?}] (summary.unjudged_faces counts them) with a line in warnings, and machinable_in_setups says nothing about them. Rounds kept as blend definitions (curved-edge rounds) are not seen",
    )];

/// A limit in `0..=`[`MAX_LIMIT`], or its default.
fn limit(cmd: &str, name: &str, given: Option<f64>, default: f64, above_zero: bool) -> Result<f64> {
    match given {
        None => Ok(default),
        Some(x) if x.is_finite() && x <= MAX_LIMIT && (if above_zero { x > 0.0 } else { x >= 0.0 }) => Ok(x),
        Some(_) => Err(bad(cmd, format!("`{name}` must be a number {} 0 and at most {MAX_LIMIT}", if above_zero { "above" } else { "from" }))),
    }
}

/// A number in millimetres as short text: to a thousandth, without trailing zeros.
fn mm(x: f64) -> String {
    format!("{}", (x * RADIUS_SCALE).round() / RADIUS_SCALE)
}

/// The caution for faces the undercut test left unjudged, naming how many there are of each
/// surface kind; none when every face was judged.
fn unjudged_warning(faces: &[UnjudgedFace]) -> Option<String> {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for f in faces {
        *kinds.entry(f.surface.as_str()).or_default() += 1;
    }
    if kinds.is_empty() {
        return None;
    }
    let list: Vec<String> = kinds.iter().map(|(kind, n)| format!("{n} {kind}")).collect();
    Some(format!(
        "{} {} not judged for undercuts ({}): only planes and cylinders are, so `machinable_in_setups` says nothing about them; they are listed in `unjudged_faces`",
        faces.len(),
        if faces.len() == 1 { "face was" } else { "faces were" },
        list.join(", ")
    ))
}

/// The drill points of `body` whose wall the kernel did not establish: one row for the whole body
/// where it read none (`None`).
fn unestablished(body: &str, points: Option<&[TipWall]>) -> Vec<UncheckedWall> {
    let row = |face, location| UncheckedWall { body: body.to_owned(), face, location };
    match points {
        None => vec![row(None, None)],
        Some(points) => points.iter().filter(|p| p.behind.is_none()).map(|p| row(Some(p.face), Some(p.tip))).collect(),
    }
}

/// The caution for the drill points whose wall was not established; none when every one was.
fn unchecked_walls_warning(walls: &[UncheckedWall]) -> Option<String> {
    let points = walls.iter().filter(|w| w.face.is_some()).count();
    let bodies: Vec<String> = walls.iter().filter(|w| w.face.is_none()).map(|w| format!("`{}`", w.body)).collect();
    let mut left = Vec::new();
    if points > 0 {
        left.push(format!("{points} drill point{}", if points == 1 { "" } else { "s" }));
    }
    if !bodies.is_empty() {
        left.push(format!("the drill points of {}", bodies.join(", ")));
    }
    (!left.is_empty())
        .then(|| format!("the wall behind {} could not be established and may be under the limit: see `unchecked_walls`", left.join(" and ")))
}

/// The caution for shown bodies the call did not check, not being solids; none when there are none.
fn unchecked_warning(left_out: &[&solidcraft_doc::ModelBody]) -> Option<String> {
    const NAMED: usize = 10;
    if left_out.is_empty() {
        return None;
    }
    let kind = |b: &solidcraft_doc::ModelBody| if b.body.is_mesh() { "mesh" } else { "surface" };
    let mut list: Vec<String> = left_out.iter().take(NAMED).map(|b| format!("`{}` ({})", b.name, kind(b))).collect();
    if left_out.len() > NAMED {
        list.push(format!("{} more", left_out.len() - NAMED));
    }
    Some(format!("not checked, as only solid bodies are: {}", list.join(", ")))
}

/// The inside radii of one size, as they are gathered.
struct Group {
    radius: f64,
    count: usize,
    max_depth: f64,
    faces: Vec<FaceRef>,
}

/// The check's error as the command's: what the kernel finds wrong with the request (a setup with no
/// direction, a mesh body) is a wrong parameter. A stop, a failure or an internal error is not.
fn refused(cmd: &str, e: KernelError) -> EngineError {
    match e {
        KernelError::Invalid(_) => bad(cmd, e.to_string()),
        e => e.into(),
    }
}

fn machinability(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.machinability";
    let raw = if p.is_null() { serde_json::json!({}) } else { p.clone() };
    let params: MachinabilityParams = serde_json::from_value(raw).map_err(|e| bad(cmd, e.to_string()))?;
    let machine = params.machine.unwrap_or_default();
    let min_radius = limit(cmd, "min_internal_radius_mm", params.min_internal_radius_mm, MIN_RADIUS, false)?;
    let max_ld = limit(cmd, "max_ld_ratio", params.max_ld_ratio, MAX_LD, true)?;
    let min_wall = limit(cmd, "min_wall_mm", params.min_wall_mm, MIN_WALL, false)?;
    let mut tools: Vec<f64> = Vec::new();
    match params.tool_diameters_mm {
        None => {}
        Some(list) if list.len() <= MAX_TOOLS => {
            for d in list {
                tools.push(limit(cmd, "tool_diameters_mm", Some(d), 0.0, true)?);
            }
            tools.sort_by(f64::total_cmp);
            tools.dedup_by(|a, b| (*a - *b).abs() <= FIT);
        }
        Some(_) => return Err(bad(cmd, format!("`tool_diameters_mm` takes at most {MAX_TOOLS} diameters"))),
    }
    let setups: Vec<[f64; 3]> = match params.setups {
        Some(list) if list.is_empty() || list.len() > kernel::MAX_SETUPS => {
            return Err(bad(cmd, format!("`setups` takes one to {} directions", kernel::MAX_SETUPS)));
        }
        Some(list) => list.iter().map(|d| [d.0.x, d.0.y, d.0.z]).collect(),
        None if machine == Machine::ThreeAxis => vec![[0.0, 0.0, 1.0]],
        None => CARDINAL.to_vec(),
    };

    let st = s.world_state()?;
    let mut names: Vec<String> = Vec::new();
    for n in params.body.into_iter().chain(params.bodies.into_iter().flat_map(|l| l.0)) {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    let mut picked: Vec<&solidcraft_doc::ModelBody> = Vec::new();
    // Shown bodies that are not solids, when none is named: the reply says they are not checked.
    let mut left_out: Vec<&solidcraft_doc::ModelBody> = Vec::new();
    if names.is_empty() {
        let shown = st.bodies.iter().filter(|b| s.body_visible(&b.name));
        let (solids, others): (Vec<_>, Vec<_>) = shown.partition(|b| !b.body.is_mesh() && !b.is_surface());
        picked = solids;
        left_out = others;
        if picked.len() > MAX_BODIES {
            return Err(bad(cmd, format!("more than {MAX_BODIES} solid bodies are shown: name the `bodies` to check")));
        }
    } else {
        if names.len() > MAX_BODIES {
            return Err(bad(cmd, format!("at most {MAX_BODIES} bodies in one call")));
        }
        for n in &names {
            picked.push(st.body(n).ok_or_else(|| bad(cmd, format!("no body `{n}`")))?);
        }
    }
    if picked.is_empty() {
        return Err(bad(cmd, "there are no visible solid bodies to check: name a `body`"));
    }

    let mut issues: Vec<Issue> = Vec::new();
    let mut unjudged_faces: Vec<UnjudgedFace> = Vec::new();
    let mut unchecked_walls: Vec<UncheckedWall> = Vec::new();
    let mut groups: BTreeMap<i64, Group> = BTreeMap::new();
    let mut gap_tools: Vec<f64> = Vec::new();
    let mut used: Vec<[f64; 3]> = Vec::new();
    let mut checked: Vec<String> = Vec::new();
    let mut shadows_checked = true;
    let mut thin_walls_checked = true;
    let mut narrow_gaps_checked = true;
    let smallest_tool = tools.first().copied();
    let max_gap = if smallest_tool.is_some() { 2.0 * MAX_LIMIT } else { 2.0 * min_radius };
    for b in picked {
        let found = kernel::analyse(&b.body, &setups, min_wall, max_gap).map_err(|e| refused(cmd, e))?;
        let drill_points = kernel::drill_point_walls(&b.body)?;
        if used.is_empty() {
            used = found.setups.clone();
        }
        checked.push(b.name.clone());
        shadows_checked &= found.shadows;
        thin_walls_checked &= found.thin_walls_checked;
        narrow_gaps_checked &= found.gaps_checked;
        let issue = |kind, severity, at: [f64; 3], message: String| Issue {
            kind,
            severity,
            body: b.name.clone(),
            face: None,
            faces: None,
            edge: None,
            location: at,
            locations: None,
            wall_check: None,
            measured_mm: None,
            ratio: None,
            limit: None,
            setup_index: None,
            message,
        };
        for c in &found.corners {
            issues.push(Issue {
                edge: Some(c.edge),
                face: c.faces.first().copied(),
                measured_mm: Some(0.0),
                limit: Some(min_radius),
                setup_index: Some(c.setup),
                ..issue(
                    IssueKind::SharpInternalCorner,
                    Severity::Error,
                    c.at,
                    format!(
                        "a sharp inside corner (radius 0, {} mm long) between faces {} and {} along setup {}: a round cutter leaves a radius there",
                        mm(c.length),
                        c.faces[0],
                        c.faces[1],
                        c.setup
                    ),
                )
            });
        }
        for r in &found.rounds {
            let ratio = r.depth / (2.0 * r.radius);
            // A radius under half a thousandth is grouped as one thousandth: no group is of radius 0.
            let key = ((r.radius * RADIUS_SCALE).round() as i64).max(1);
            let group = groups.entry(key).or_insert_with(|| Group { radius: key as f64 / RADIUS_SCALE, count: 0, max_depth: 0.0, faces: Vec::new() });
            group.count += 1;
            group.max_depth = group.max_depth.max(r.depth);
            group.faces.push(FaceRef { body: b.name.clone(), face: r.face });
            let at_face = |kind, severity, message: String| Issue {
                face: Some(r.face),
                measured_mm: Some(r.radius),
                setup_index: Some(r.setup),
                ..issue(kind, severity, r.at, message)
            };
            if r.radius + FIT < min_radius {
                issues.push(Issue {
                    limit: Some(min_radius),
                    ..at_face(
                        IssueKind::SmallInternalRadius,
                        Severity::Warning,
                        format!(
                            "inside radius {} mm on face {} is under the {} mm limit: it needs a cutter of {} mm or smaller",
                            mm(r.radius),
                            r.face,
                            mm(min_radius),
                            mm(2.0 * r.radius)
                        ),
                    )
                });
            }
            if ratio > max_ld + 1e-9 {
                issues.push(Issue {
                    measured_mm: Some(r.depth),
                    ratio: Some(ratio),
                    limit: Some(max_ld),
                    ..at_face(
                        IssueKind::HighLdRatio,
                        Severity::Warning,
                        format!(
                            "inside radius {} mm on face {} is {} mm deep: {} times its diameter, over the limit of {}",
                            mm(r.radius),
                            r.face,
                            mm(r.depth),
                            mm(ratio),
                            mm(max_ld)
                        ),
                    )
                });
            }
            if let Some(smallest) = smallest_tool.filter(|t| *t > 2.0 * r.radius + FIT) {
                issues.push(Issue {
                    measured_mm: Some(2.0 * r.radius),
                    limit: Some(smallest),
                    ..at_face(
                        IssueKind::NoMatchingTool,
                        Severity::Error,
                        format!(
                            "inside radius {} mm on face {} needs a cutter of {} mm or smaller: the smallest in the shop is {} mm",
                            mm(r.radius),
                            r.face,
                            mm(2.0 * r.radius),
                            mm(smallest)
                        ),
                    )
                });
            }
        }
        for u in &found.undercuts {
            issues.push(Issue {
                face: Some(u.face),
                ..issue(
                    IssueKind::Undercut,
                    Severity::Error,
                    u.at,
                    format!("face {} is reached from none of the {} setups", u.face, found.setups.len()),
                )
            });
        }
        for u in &found.unjudged {
            unjudged_faces.push(UnjudgedFace { body: b.name.clone(), face: u.face, surface: u.surface.to_string(), location: u.at });
        }
        for w in &found.thin_walls {
            issues.push(Issue {
                face: w.faces.first().copied(),
                faces: Some(w.faces),
                locations: Some(w.ends),
                wall_check: Some(WallCheck::ParallelFaces),
                measured_mm: Some(w.thickness),
                limit: Some(min_wall),
                ..issue(
                    IssueKind::ThinWall,
                    Severity::Warning,
                    w.at,
                    format!(
                        "the wall between faces {} and {} is {} mm thick, under the {} mm limit",
                        w.faces[0],
                        w.faces[1],
                        mm(w.thickness),
                        mm(min_wall)
                    ),
                )
            });
        }
        unchecked_walls.extend(unestablished(&b.name, drill_points.as_deref()));
        for point in drill_points.iter().flatten() {
            let Some(wall) = point.behind else { continue };
            if wall.thickness + FIT < min_wall {
                issues.push(Issue {
                    face: Some(point.face),
                    faces: Some([point.face, wall.face]),
                    locations: Some([point.tip, wall.point]),
                    wall_check: Some(WallCheck::Axial),
                    measured_mm: Some(wall.thickness),
                    limit: Some(min_wall),
                    ..issue(
                        IssueKind::ThinWall,
                        Severity::Warning,
                        wall.middle,
                        format!(
                            "the wall between the drill point on face {} and face {} is {} mm thick along the hole's axis, under the {} mm limit; other directions are not measured",
                            point.face,
                            wall.face,
                            mm(wall.thickness),
                            mm(min_wall)
                        ),
                    )
                });
            }
        }
        for g in &found.gaps {
            if let Some(smallest) = smallest_tool {
                if g.width + FIT < smallest {
                    issues.push(Issue {
                        face: g.faces.first().copied(),
                        faces: Some(g.faces),
                        measured_mm: Some(g.width),
                        limit: Some(smallest),
                        setup_index: Some(g.setup),
                        ..issue(
                            IssueKind::NarrowGap,
                            Severity::Error,
                            g.at,
                            format!(
                                "the gap between faces {} and {} along setup {} is {} mm wide: it needs a cutter of {} mm or smaller, and the smallest in the shop is {} mm",
                                g.faces[0],
                                g.faces[1],
                                g.setup,
                                mm(g.width),
                                mm(g.width),
                                mm(smallest)
                            ),
                        )
                    });
                } else if let Some(matched) = tools.iter().copied().rfind(|t| *t <= g.width + FIT) {
                    gap_tools.push(matched);
                }
            } else {
                let gap_limit = 2.0 * min_radius;
                if g.width + FIT < gap_limit {
                    issues.push(Issue {
                        face: g.faces.first().copied(),
                        faces: Some(g.faces),
                        measured_mm: Some(g.width),
                        limit: Some(gap_limit),
                        setup_index: Some(g.setup),
                        ..issue(
                            IssueKind::NarrowGap,
                            Severity::Warning,
                            g.at,
                            format!(
                                "the gap between faces {} and {} along setup {} is {} mm wide, under the {} mm limit (twice the minimum inside radius): it needs a cutter of {} mm or smaller",
                                g.faces[0],
                                g.faces[1],
                                g.setup,
                                mm(g.width),
                                mm(gap_limit),
                                mm(g.width)
                            ),
                        )
                    });
                }
            }
        }
    }

    // The inside radii by size, each with the largest cutter that fits.
    let internal_radii: Vec<RadiusGroup> = groups
        .into_values()
        .map(|g| {
            let diameter = 2.0 * g.radius;
            RadiusGroup {
                radius_mm: g.radius,
                count: g.count,
                max_depth_mm: g.max_depth,
                max_ld_ratio: g.max_depth / diameter,
                min_tool_diameter_mm: diameter,
                matched_tool_mm: tools.iter().copied().rfind(|t| *t <= diameter + FIT),
                faces: g.faces,
            }
        })
        .collect();
    let rounds_of = |tool: f64| -> usize { internal_radii.iter().filter(|g| g.matched_tool_mm == Some(tool)).map(|g| g.count).sum() };
    let gaps_of = |tool: f64| -> usize { gap_tools.iter().filter(|t| **t == tool).count() };
    let mut required: Vec<f64> = internal_radii.iter().filter_map(|g| g.matched_tool_mm).chain(gap_tools.iter().copied()).collect();
    required.sort_by(f64::total_cmp);
    required.dedup();
    let mut orphan_radii: Vec<OrphanRadius> = Vec::new();
    if let [smallest, others @ ..] = required.as_slice() {
        let asked = rounds_of(*smallest);
        let next = tools.iter().copied().find(|t| *t > *smallest + FIT);
        let orphaned = !others.is_empty()
            && gaps_of(*smallest) == 0
            && asked > 0
            && asked <= ORPHAN_MOST
            && others.iter().all(|t| asked < rounds_of(*t) + gaps_of(*t));
        if let (true, Some(next)) = (orphaned, next) {
            for g in internal_radii.iter().filter(|g| g.matched_tool_mm == Some(*smallest)) {
                orphan_radii.push(OrphanRadius {
                    radius_mm: g.radius_mm,
                    count: g.count,
                    forced_tool_mm: *smallest,
                    next_larger_tool_mm: next,
                    suggested_radius_mm: next / 2.0,
                    faces: g.faces.clone(),
                });
            }
        }
    }

    let count = |kind: IssueKind| issues.iter().filter(|i| i.kind == kind).count();
    let errors = issues.iter().filter(|i| i.severity == Severity::Error).count();
    let summary = Summary {
        total_issues: issues.len(),
        errors,
        warnings: issues.len() - errors,
        sharp_internal_corners: count(IssueKind::SharpInternalCorner),
        small_radii: count(IssueKind::SmallInternalRadius),
        high_ld: count(IssueKind::HighLdRatio),
        undercuts: count(IssueKind::Undercut),
        thin_walls: count(IssueKind::ThinWall),
        narrow_gaps: count(IssueKind::NarrowGap),
        no_matching_tools: count(IssueKind::NoMatchingTool),
        machinable_in_setups: count(IssueKind::Undercut) == 0,
        unjudged_faces: unjudged_faces.len(),
    };
    let warnings =
        unchecked_warning(&left_out).into_iter().chain(unjudged_warning(&unjudged_faces)).chain(unchecked_walls_warning(&unchecked_walls)).collect();
    serde_json::to_value(Machinability {
        machine,
        setups_used: used,
        bodies_checked: checked,
        shadows_checked,
        thin_walls_checked,
        drill_point_walls_checked: unchecked_walls.is_empty(),
        unchecked_walls,
        narrow_gaps_checked,
        issues,
        unjudged_faces,
        warnings,
        internal_radii,
        tool_rationalization: ToolRationalization { required_tools_mm: required, orphan_radii },
        summary,
    })
    .map_err(|e| bad(cmd, e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Only a request the kernel refuses is a wrong parameter: a panic it caught stays internal, a stop
    /// or a failure stays one.
    #[test]
    fn only_a_refused_request_is_a_wrong_parameter() {
        let cmd = "inspect.machinability";
        let why = || "why".to_owned();
        assert!(matches!(refused(cmd, KernelError::Invalid(why())), EngineError::BadParams { cmd: c, .. } if c == cmd));
        assert!(matches!(refused(cmd, KernelError::Internal(why())), EngineError::Internal(_, m) if m == "why"));
        for e in [KernelError::Stopped(why()), KernelError::Failed(why())] {
            let words = e.to_string();
            assert!(matches!(refused(cmd, e), EngineError::Other(m) if m == words));
        }
    }

    /// A drill point whose wall the kernel could not establish is a row of its own and a caution, not a
    /// part that passed.
    #[test]
    fn an_unestablished_wall_is_listed_and_never_passed_over() {
        let read = TipWall { face: 3, tip: [1.0, 2.0, 3.0], behind: None };
        let rows = unestablished("Plate", Some(&[read]));
        assert_eq!(serde_json::to_value(&rows).unwrap(), json!([{"body": "Plate", "face": 3, "location": [1.0, 2.0, 3.0]}]));
        let warning = unchecked_walls_warning(&rows).unwrap();
        assert!(warning.contains("1 drill point could not"), "{warning}");
        let rows = unestablished("Plate", None);
        assert_eq!(serde_json::to_value(&rows).unwrap(), json!([{"body": "Plate"}]));
        let warning = unchecked_walls_warning(&rows).unwrap();
        assert!(warning.contains("the drill points of `Plate`"), "{warning}");
        assert_eq!((unestablished("Plate", Some(&[])).len(), unchecked_walls_warning(&[])), (0, None));
    }
}
