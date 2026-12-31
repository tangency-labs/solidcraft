//! Linkages: laid out from the points of a sketch before the parts exist, then fitted with real
//! parts whose motion is compared first (#44939).
//!
//! A link of a layout is a component with a sketch and no body, counted in no bill of materials;
//! its pins are ordinary joints. So the drive, the limits, the motion studies and the traces are
//! the ones an assembly has, and a part that takes a link's place takes over its joints: nothing
//! is made again.

use std::collections::BTreeSet;

use cad_geom::circle_points::off_chord;
use cad_geom::linkage::{self, Tie};
use cad_values::{Vec2, Vec3};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use solidcraft_doc::joints::{self, JointOrigin, Snap, XRef};
use solidcraft_doc::{Mat, apply_point, mat_inverse, mat_mul};
use solidcraft_geom::prelude::*;

use super::{SampledPath, associative, drive_with_contact, sample_path, traced_point, typed_reply};
use crate::cmd::CommandSpec;
use crate::cmd::joints::{apply_solution, occurrence_id, origin_param, resolve};
use crate::params::bad;
use crate::schema::linkage::{
    CompareParams, CompareResult, ComparedPath, DeadPoint, DriveInput, DrivenInput, FitKeys, FitParams, FitReport, FitResult, FittedPin, LaidJoint,
    LaidLink, LayoutLink, LayoutParams, LayoutPin, LayoutPinKeys, LayoutResult, MAX_LINKS, MotionStop, NotJoined, PoseValue,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

/// Pins this near each other (mm) are one place, and axes this near each other (radians) point one
/// way: what the joint solver takes for a closed loop.
const SAME_PLACE: f64 = 1e-4;
const SAME_WAY: f64 = 1e-6;
/// Two points of a sketch nearer than this (mm) are at one place.
const SAME_POINT: f64 = 1e-6;
/// The name the ground goes by among the links.
const GROUND: &str = "ground";

const LAYOUT_NOTE: &str = "A layout has points and no bodies: its motion says nothing about clearance between the parts.";
const COMPARE_NOTE: &str = "The paths say nothing about clearance: run Motion Interference on the study once the parts are in place.";

macro_rules! fit_doc {
    () => {
        "link: the occurrence to replace, id|name; part?: the occurrence that takes its place, id|name (a component's name when it is placed once; \
         default: the one the frames are on); frames: [joint origin, …], one for each of the link's joints in order, as joint.create takes them; \
         joints?: [id|name, …] that order (default: as they were made); swap?: true, the frames the other way round; reverse?: [bool, …], \
         a frame's axis taken the other way (all: the part turned over); accept_length?: true, also a part whose pins are another distance \
         apart; copy?: true, place and fit another instance of the part"
    };
}

pub(in crate::cmd) static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("linkage.layout", "Linkage Layout", crate::checked!("linkage.layout", layout))
        .icon("joint")
        .contract(&TypedContract::<LayoutParams>::new())
        .output(output_schema_for::<LayoutResult>)
        .params(
            "sketch: id|name; ground?: [point id, …]; links: [{name?, points: [point id, …] (two or more), length?: an expression for the \
             distance of the first two}]; pins?: [point id | {point, links?: [name, name], name?}]; guides?: [{line, point, on?: link \
             (default ground), link?, name?}] → links: [{name, component, occurrence, sketch, length_parameter, length_mm, points}], joints: \
             [{joint, name, kind: pin|guide, links, point}], not_joined: [{point, links}] (points several links have and no pin joins), \
             inputs (how many independent inputs are left), drive: [{joint, name, index}] (joints that take them up), note. Each link \
             becomes a component with a sketch and no body, a reference in the bill of materials; its joints start at 0 where the sketch \
             has them. Links that cross or touch are joined only by a pin given here",
        ),
    CommandSpec::new("linkage.fit_part", "Fit Part to Link", crate::checked!("linkage.fit_part", fit_part))
        .icon("joint")
        .contract(&TypedContract::<FitParams>::new())
        .output(output_schema_for::<FitResult>)
        .params(concat!(
            fit_doc!(),
            "; keep_link?: true, keep the link, joined to nothing (default: it is deleted) → link, part, part_occurrence, link_spacing_mm, \
             part_spacing_mm, difference_mm, pins: [{joint, name, at, axis, off_mm, reversed, follows}], fits, removed_link, released, traces. \
             The link's joints, limits, drive, studies and kept traces run on the part. Refused, with nothing changed, when an axis \
             points another way or the pins are another distance apart"
        )),
    CommandSpec::new("linkage.compare", "Compare Fitted Motion", crate::checked!("linkage.compare", compare))
        .icon("trace")
        .noundo()
        .contract(&TypedContract::<CompareParams>::new())
        .output(output_schema_for::<CompareResult>)
        .params(concat!(
            fit_doc!(),
            "; trace?: a kept motion trace's sketch, id|name, whose point and motion are run; or occurrence and point: [x,y,z] world, and \
             study or joint with from and to, index?, samples?, as motion.trace takes them → the fit as linkage.fit_part gives it, input: \
             {joint, name, index, unit, values}, before and after: {points, stop: null | {sample, input, why: limit|loop|contact, joint, \
             parts?, pose: [{joint, name, index, value, unit}]}, dead_point: null | {sample, input} (links in line: the motion can go on either \
             way from there), dead_points_checked}, max_displacement_mm, max_at (the sample), note (the design is not changed)"
        )),
];

fn read<T: DeserializeOwned>(p: &Value, cmd: &str) -> Result<T> {
    serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))
}

/// Run a command of a recipe, as one step of it.
fn step(s: &mut Session, cmd: &str, id: &str, p: Value) -> Result<Value> {
    crate::cmd::find_command(id).ok_or_else(|| bad(cmd, id.to_string()))?.run_nested_continuing(s, &p)
}

fn id_in(reply: &Value, key: &str, cmd: &str) -> Result<u64> {
    reply.get(key).and_then(Value::as_u64).ok_or_else(|| bad(cmd, format!("`{key}` is missing")))
}

fn text_in(reply: &Value, key: &str) -> String {
    reply.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

// ---- Layout ----

/// The layout sketch's points: where each is in the sketch, and the sketch's frame in the world.
struct Source {
    sketch: u64,
    solved: solidcraft_doc::sketch::Sketch,
    /// The sketch plane's origin, x and normal in the world.
    plane: Mat,
}

impl Source {
    fn of(s: &Session, key: &str, cmd: &str) -> Result<Source> {
        let feature = key.parse().ok().and_then(|id| s.doc.feature(id)).or_else(|| s.doc.find_feature(key));
        let feature =
            feature.filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).ok_or_else(|| bad(cmd, format!("no sketch `{key}`")))?;
        let st = s.model.state();
        let ss = st.sketch(feature.id).ok_or_else(|| bad(cmd, format!("sketch `{}` has no solved geometry", feature.name)))?;
        let at = match feature.component {
            0 => solidcraft_doc::IDENTITY,
            c => {
                let on = s.doc.occurrence_of(c).ok_or_else(|| bad(cmd, format!("sketch `{}` is in a component nothing places", feature.name)))?;
                joints::occurrence_world(&s.doc, on.id)
            }
        };
        let (o, x, y, z) = (ss.plane.origin, ss.plane.x, ss.plane.y, ss.plane.normal());
        let own = [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [z.x, z.y, z.z, 0.0], [o.x, o.y, o.z, 1.0]];
        Ok(Source { sketch: feature.id, solved: ss.sketch.clone(), plane: mat_mul(&at, &own) })
    }

    fn at(&self, point: &str, cmd: &str) -> Result<Vec2> {
        let at = self.solved.resolve_point(point).and_then(|i| self.solved.point(i));
        at.filter(|p| p.x.is_finite() && p.y.is_finite()).ok_or_else(|| bad(cmd, format!("the sketch has no point `{point}`")))
    }

    fn world(&self, p: Vec2) -> Vec3 {
        apply_point(&self.plane, Vec3::new(p.x, p.y, 0.0))
    }

    /// The sketch plane's normal and x in the world.
    fn axes(&self) -> [[f64; 3]; 2] {
        let [x, _, z, _] = self.plane;
        [z, x].map(|[a, b, c, _]| [a, b, c])
    }
}

/// A link being laid out: its name, the sketch points it groups and where they are.
struct Group {
    name: String,
    points: Vec<(String, Vec2)>,
}

impl Group {
    fn has(&self, at: Vec2) -> Option<&str> {
        self.points.iter().find(|(_, p)| p.dist(at) <= SAME_POINT).map(|(id, _)| id.as_str())
    }
}

/// A joint of the layout: which groups (0 is the ground), where, and the way a guide runs.
struct Join {
    name: String,
    groups: [usize; 2],
    point: String,
    at: Vec2,
    along: Option<Vec2>,
}

fn grouped(source: &Source, ground: &[String], links: &[LayoutLink], cmd: &str) -> Result<Vec<Group>> {
    if links.is_empty() || links.len() > MAX_LINKS {
        return Err(bad(cmd, format!("`links` must list 1 to {MAX_LINKS} links")));
    }
    let placed = |points: &[String]| -> Result<Vec<(String, Vec2)>> { points.iter().map(|id| Ok((id.clone(), source.at(id, cmd)?))).collect() };
    let mut groups = vec![Group { name: GROUND.into(), points: placed(ground)? }];
    for (k, link) in links.iter().enumerate() {
        let name = link.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map_or_else(|| format!("Link {}", k + 1), str::to_string);
        if groups.iter().any(|g| g.name.eq_ignore_ascii_case(&name)) {
            return Err(bad(cmd, format!("two links are called `{name}`")));
        }
        let points = placed(&link.points)?;
        if points.len() < 2 || points.len() > MAX_LINKS {
            return Err(bad(cmd, format!("`{name}` needs 2 to {MAX_LINKS} points")));
        }
        for (n, (id, at)) in points.iter().enumerate() {
            if let Some((other, _)) = points.iter().take(n).find(|(_, p)| p.dist(*at) <= SAME_POINT) {
                return Err(bad(cmd, format!("`{name}` has `{other}` and `{id}` at one place")));
            }
        }
        groups.push(Group { name, points });
    }
    Ok(groups)
}

fn group_named(groups: &[Group], name: &str, cmd: &str) -> Result<usize> {
    groups.iter().position(|g| g.name.eq_ignore_ascii_case(name.trim())).ok_or_else(|| bad(cmd, format!("no link `{name}` in the layout")))
}

/// The pins and guides asked for, and nothing else: links that touch elsewhere stay apart.
fn joined(source: &Source, groups: &[Group], q: &LayoutParams, taken: &[String], cmd: &str) -> Result<Vec<Join>> {
    let mut names: Vec<String> = taken.to_vec();
    let mut named = |given: Option<&str>, kind: &str| match given.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => {
            let free = (1..).map(|k| format!("{kind} {k}")).find(|n| !names.contains(n)).unwrap_or_default();
            names.push(free.clone());
            free
        }
    };
    if q.pins.len() > MAX_LINKS || q.guides.len() > MAX_LINKS {
        return Err(bad(cmd, format!("a layout has at most {MAX_LINKS} pins and {MAX_LINKS} guides")));
    }
    let mut joins: Vec<Join> = Vec::new();
    for pin in &q.pins {
        let (point, links, name) = match pin {
            LayoutPin::Point(point) => (point, None, None),
            LayoutPin::Named(LayoutPinKeys { point, links, name }) => (point, links.as_ref(), name.as_deref()),
        };
        let at = source.at(point, cmd)?;
        let there = match links {
            Some(links) => {
                let two = links.iter().map(|n| group_named(groups, n, cmd)).collect::<Result<BTreeSet<_>>>()?;
                if let Some(g) = two.iter().filter_map(|k| groups.get(*k)).find(|g| g.has(at).is_none()) {
                    return Err(bad(cmd, format!("`{}` has no point at `{point}`", g.name)));
                }
                two.into_iter().collect()
            }
            None => groups.iter().enumerate().filter(|(_, g)| g.has(at).is_some()).map(|(k, _)| k).collect::<Vec<_>>(),
        };
        if there.len() < 2 {
            let one = there.first().and_then(|k| groups.get(*k)).map_or_else(|| "no link".to_string(), |g| format!("only `{}`", g.name));
            return Err(bad(cmd, format!("a pin joins two links, and {one} has a point at `{point}`")));
        }
        for pair in there.windows(2) {
            let &[a, b] = pair else { continue };
            if joins.iter().any(|j| j.groups == [a, b] && j.at.dist(at) <= SAME_POINT) {
                return Err(bad(cmd, format!("`{point}` is pinned twice")));
            }
            joins.push(Join { name: named(name, "Pin"), groups: [a, b], point: point.clone(), at, along: None });
        }
    }
    for guide in &q.guides {
        let ends = guide_line(source, &guide.line, cmd)?;
        let at = source.at(&guide.point, cmd)?;
        if !on_guide(ends, at) {
            return Err(bad(cmd, format!("`{}` is not on the line `{}`", guide.point, guide.line)));
        }
        let [start, end] = ends;
        let along = end - start;
        let on = guide.on.as_deref().map_or(Ok(0), |n| group_named(groups, n, cmd))?;
        let slides = match &guide.link {
            Some(name) => group_named(groups, name, cmd)?,
            None => {
                let mut with = groups.iter().enumerate().filter(|(k, g)| *k != on && g.has(at).is_some());
                match (with.next(), with.next()) {
                    (Some((k, _)), None) => k,
                    (None, _) => return Err(bad(cmd, format!("no link has a point at `{}` to slide", guide.point))),
                    (Some(_), Some(_)) => {
                        return Err(bad(cmd, format!("several links have a point at `{}`: name the one that slides in `link`", guide.point)));
                    }
                }
            }
        };
        if slides == on || slides == 0 || groups.get(slides).is_none_or(|g| g.has(at).is_none()) {
            return Err(bad(cmd, format!("a guide needs a moving link with a point at `{}` that is not the link with the line", guide.point)));
        }
        joins.push(Join { name: named(guide.name.as_deref(), "Guide"), groups: [on, slides], point: guide.point.clone(), at, along: Some(along) });
    }
    Ok(joins)
}

/// Where two or more groups of a sketch's points meet: what a layout can pin. `groups[0]` is the
/// ground's points. Each place once, by the first point there, with the groups that meet.
#[must_use]
pub fn meeting_points(s: &Session, sketch: u64, groups: &[Vec<String>]) -> Vec<(String, Vec<usize>)> {
    let Some(groups) = placed_groups(s, sketch, groups) else { return Vec::new() };
    let mut places: Vec<(Vec2, String, Vec<usize>)> = Vec::new();
    for (id, at) in groups.iter().flat_map(|g| &g.points) {
        if !places.iter().any(|(p, ..)| p.dist(*at) <= SAME_POINT) {
            let there: Vec<usize> = groups.iter().enumerate().filter(|(_, g)| g.has(*at).is_some()).map(|(k, _)| k).collect();
            places.push((*at, id.clone(), there));
        }
    }
    places.into_iter().filter(|(_, _, there)| there.len() > 1).map(|(_, id, there)| (id, there)).collect()
}

/// The points of the moving groups that are on a line of the sketch, with their group: what a
/// guide along it can carry.
#[must_use]
pub fn points_on_guide(s: &Session, sketch: u64, line: &str, groups: &[Vec<String>]) -> Vec<(String, usize)> {
    let cmd = "linkage.layout";
    let Ok(source) = Source::of(s, &sketch.to_string(), cmd) else { return Vec::new() };
    let Some(groups) = placed_groups(s, sketch, groups) else { return Vec::new() };
    let Ok(guide) = guide_line(&source, line, cmd) else { return Vec::new() };
    let on = |(k, g): (usize, &Group)| g.points.iter().filter(|(_, at)| on_guide(guide, *at)).map(|(id, _)| (id.clone(), k)).collect::<Vec<_>>();
    groups.iter().enumerate().skip(1).flat_map(on).collect()
}

fn placed_groups(s: &Session, sketch: u64, groups: &[Vec<String>]) -> Option<Vec<Group>> {
    let cmd = "linkage.layout";
    let source = Source::of(s, &sketch.to_string(), cmd).ok()?;
    let placed = |points: &Vec<String>| {
        let at = |id: &String| Some((id.clone(), source.at(id, cmd).ok()?));
        Some(Group { name: String::new(), points: points.iter().map(at).collect::<Option<_>>()? })
    };
    groups.iter().map(placed).collect()
}

/// The two ends of a line of the layout sketch.
fn guide_line(source: &Source, line: &str, cmd: &str) -> Result<[Vec2; 2]> {
    let kind = source.solved.curve_index(line).and_then(|i| source.solved.curves.get(i)).map(|c| &c.kind);
    if !matches!(kind, Some(solidcraft_doc::sketch::CurveKind::Line { .. })) {
        return Err(bad(cmd, format!("the sketch has no line `{line}` to guide on")));
    }
    Ok([source.at(&format!("{line}.start"), cmd)?, source.at(&format!("{line}.end"), cmd)?])
}

fn on_guide([start, end]: [Vec2; 2], at: Vec2) -> bool {
    off_chord(start, end, at).is_some_and(|off| off.abs() <= SAME_POINT)
}

/// A link's component and sketch, made where the layout has its points.
struct Laid {
    link: LaidLink,
}

impl Laid {
    /// The joint origin at `at`, x along `x` in the world.
    fn origin(&self, group: &Group, at: Vec2, x: [f64; 3]) -> Option<Value> {
        let id = group.has(at)?;
        let own = self.link.points.iter().find(|[from, _]| from == id).map(|[_, own]| own)?;
        Some(json!({"occurrence": self.link.occurrence, "sketch": self.link.sketch, "point": own, "x": x}))
    }
}

fn lay_link(s: &mut Session, source: &Source, group: &Group, joined_at: &[Vec2], length: Option<&str>, cmd: &str) -> Result<Laid> {
    let [normal, _] = source.axes();
    let world: Vec<Vec3> = group.points.iter().map(|(_, p)| source.world(*p)).collect();
    let (Some(first), Some(second)) = (world.first(), world.get(1)) else { return Err(bad(cmd, format!("`{}` needs two points", group.name))) };
    let same = || bad(cmd, format!("`{}` has its first two points at one place", group.name));
    let (frame, distance) = linkage::link_frame([first.x, first.y, first.z], [second.x, second.y, second.z], normal).ok_or_else(same)?;
    let inverse = mat_inverse(&frame).ok_or_else(same)?;
    if let Some(e) = length {
        let now = joints::Params::new(&s.doc).eval(e, solidcraft_doc::expr::Kind::Length).map_err(|e| bad(cmd, e.to_string()))?;
        if (now - distance).abs() > SAME_PLACE {
            return Err(bad(cmd, format!("`{e}` is {now} mm, and the sketch has {distance} mm between the first two points of `{}`", group.name)));
        }
    }

    let made = step(s, cmd, "component.create", json!({"name": group.name, "parent": 0, "activate": true, "grounded": false}))?;
    let (component, occurrence) = (id_in(&made, "component", cmd)?, id_in(&made, "occurrence", cmd)?);
    let made = step(s, cmd, "sketch.create", json!({"plane": "XY", "project_edges": false, "name": format!("{} layout", group.name)}))?;
    let sketch = id_in(&made, "sketch", cmd)?;
    step(s, cmd, "sketch.line", json!({"points": [[0.0, 0.0], [distance, 0.0]], "infer": false}))?;
    step(s, cmd, "sketch.constraint.fix", json!({"entities": ["l1.start"]}))?;
    step(s, cmd, "sketch.constraint.horizontal", json!({"line": "l1"}))?;
    let sized =
        step(s, cmd, "sketch.dimension", json!({"entities": ["l1"], "value": length.map_or_else(|| format!("{distance} mm"), str::to_string)}))?;
    let mut points = Vec::new();
    let mut outline = vec![json!("l1.end")];
    for (k, ((id, at), world)) in group.points.iter().zip(&world).enumerate() {
        let own = match k {
            0 => "l1.start".to_string(),
            1 => "l1.end".to_string(),
            _ => {
                let p = apply_point(&inverse, *world);
                let made = step(s, cmd, "sketch.point", json!({"point": [p.x, p.y]}))?;
                let own = text_in(&made, "point");
                step(s, cmd, "sketch.constraint.fix", json!({"entities": [own]}))?;
                if joined_at.iter().any(|j| j.dist(*at) <= SAME_POINT) {
                    outline.push(json!(own));
                }
                own
            }
        };
        points.push([id.clone(), own]);
    }
    // A link with more pins shows its outline through them; a point to trace stays a point.
    if outline.len() > 1 {
        outline.push(json!("l1.start"));
        step(s, cmd, "sketch.line", json!({"points": outline, "infer": false}))?;
    }
    step(s, cmd, "sketch.finish", json!({}))?;
    step(s, cmd, "component.activate", json!({"component": 0}))?;
    step(s, cmd, "occurrence.bom_type", json!({"occurrence": occurrence, "bom_type": "reference"}))?;
    let placed = joints::Solution { world: [(occurrence, frame)].into(), ..Default::default() };
    apply_solution(s, &placed, true);
    let link = LaidLink {
        name: occurrence_name(s, occurrence),
        component,
        occurrence,
        sketch,
        length_parameter: text_in(&sized, "param"),
        length_mm: distance,
        points,
    };
    Ok(Laid { link })
}

fn occurrence_name(s: &Session, id: u64) -> String {
    s.doc.occurrences.iter().find(|o| o.id == id).map_or_else(|| "root".to_string(), |o| o.name.clone())
}

fn layout(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "linkage.layout";
    let q: LayoutParams = read(p, cmd)?;
    if s.active_sketch.is_some() {
        return Err(bad(cmd, "finish the sketch first"));
    }
    let source = Source::of(s, &q.sketch.0, cmd)?;
    let groups = grouped(&source, &q.ground, &q.links, cmd)?;
    let taken: Vec<String> = s.doc.assembly.joints.iter().map(|j| j.name.clone()).collect();
    let joins = joined(&source, &groups, &q, &taken, cmd)?;
    let ties: Vec<Tie> = joins
        .iter()
        .map(|j| {
            let [a, b] = j.groups.map(|k| k.checked_sub(1));
            Tie { a, b, at: j.at, along: j.along }
        })
        .collect();
    let free = linkage::freedoms(groups.len() - 1, &ties).ok_or_else(|| bad(cmd, "the layout has too many links or a value that is not finite"))?;

    // Made in the design itself, whatever is being edited, which is then as it was (also on an
    // error).
    let before = (s.active_sketch, s.sketching_view, s.active_component, s.active_occurrence_path.take());
    s.active_component = 0;
    let made = lay(s, &source, &groups, &joins, &q, cmd);
    (s.active_sketch, s.sketching_view, s.active_component, s.active_occurrence_path) = before;
    s.revision += 1;
    let (links, joints) = made?;

    let mut not_joined: Vec<(Vec2, NotJoined)> = Vec::new();
    for (id, at) in groups.iter().flat_map(|g| &g.points) {
        let there: Vec<usize> = groups.iter().enumerate().filter(|(_, g)| g.has(*at).is_some()).map(|(k, _)| k).collect();
        let tied = |k: &usize| joins.iter().any(|j| j.at.dist(*at) <= SAME_POINT && j.groups.contains(k));
        if there.len() > 1 && !there.iter().all(tied) && !not_joined.iter().any(|(p, _)| p.dist(*at) <= SAME_POINT) {
            let links = there.iter().filter_map(|k| groups.get(*k)).map(|g| g.name.clone()).collect();
            not_joined.push((*at, NotJoined { point: id.clone(), links }));
        }
    }
    let drive = free
        .inputs
        .iter()
        .filter_map(|(k, slides)| joints.get(*k).map(|j| DriveInput { joint: j.joint, name: j.name.clone(), index: usize::from(*slides) }))
        .collect();
    let reply = LayoutResult {
        links,
        joints,
        not_joined: not_joined.into_iter().map(|(_, n)| n).collect(),
        inputs: free.count,
        drive,
        note: LAYOUT_NOTE.into(),
        param_warnings: Vec::new(),
    };
    typed_reply(cmd, reply)
}

fn lay(s: &mut Session, source: &Source, groups: &[Group], joins: &[Join], q: &LayoutParams, cmd: &str) -> Result<(Vec<LaidLink>, Vec<LaidJoint>)> {
    let mut laid = Vec::new();
    for (k, group) in groups.iter().enumerate().skip(1) {
        let joined_at: Vec<Vec2> = joins.iter().filter(|j| j.groups.contains(&k)).map(|j| j.at).collect();
        // A guide's line stays with its link: the point it starts from is one of the link's.
        let mut own = Group { name: group.name.clone(), points: group.points.clone() };
        for j in joins.iter().filter(|j| j.along.is_some() && j.groups.first() == Some(&k)) {
            if own.has(j.at).is_none() {
                own.points.push((j.point.clone(), j.at));
            }
        }
        let length = k.checked_sub(1).and_then(|k| q.links.get(k)).and_then(|l| l.length.as_deref());
        laid.push((lay_link(s, source, &own, &joined_at, length, cmd)?, own));
    }
    // The joints take their origins from the sketches just made.
    s.refresh();
    let [_, x] = source.axes();
    let mut made = Vec::new();
    for j in joins {
        // Along the guide, or as the sketch: both sides the same way, so the joint starts at 0.
        let x = match j.along {
            Some(d) => {
                let [from, to] = [Vec2::new(0.0, 0.0), d].map(|p| source.world(p));
                let d = to - from;
                [d.x, d.y, d.z]
            }
            None => x,
        };
        let side = |k: usize| -> Result<Value> {
            match k.checked_sub(1) {
                None => Ok(json!({"sketch": source.sketch, "point": j.point, "x": x})),
                Some(k) => {
                    let missing = || bad(cmd, format!("no point at `{}`", j.point));
                    laid.get(k).and_then(|(laid, own)| laid.origin(own, j.at, x)).ok_or_else(missing)
                }
            }
        };
        let [a, b] = j.groups;
        let kind = if j.along.is_some() { "pin_slot" } else { "revolute" };
        let p = json!({"type": kind, "name": j.name, "a": side(a)?, "b": side(b)?, "flip": true, "angle": 0.0});
        let reply = step(s, cmd, "joint.create", p)?;
        let name = |k: usize| groups.get(k).map(|g| g.name.clone()).unwrap_or_default();
        made.push(LaidJoint {
            joint: id_in(&reply, "joint", cmd)?,
            name: text_in(&reply, "name"),
            kind: if j.along.is_some() { "guide" } else { "pin" }.into(),
            links: [name(a), name(b)],
            point: j.point.clone(),
        });
    }
    Ok((laid.into_iter().map(|(laid, _)| laid.link).collect(), made))
}

// ---- Fit ----

/// A part matched to a link's pins, nothing changed yet.
struct Matched {
    link: u64,
    part: u64,
    /// For each of the link's joints: its id, whether the link is on its A side, and the part's
    /// origin with whether its axis is taken the other way.
    pins: Vec<(u64, bool, JointOrigin, bool)>,
    fit: linkage::Fit,
    report: FitReport,
}

/// The occurrence `v` names, one instance only: a component placed several times is asked for by
/// instance, not read as its first one.
fn one_instance(s: &Session, v: &str, cmd: &str) -> Result<u64> {
    let exact = s.doc.active_occurrences().any(|o| o.id.to_string() == v || o.name == v);
    if !exact && let Some(c) = s.doc.resolve_component(v).map_err(|e| bad(cmd, e.to_string()))? {
        let placed: Vec<&str> = s.doc.active_occurrences().filter(|o| o.component == c).map(|o| o.name.as_str()).collect();
        if placed.len() > 1 {
            return Err(bad(cmd, format!("`{v}` is placed {} times: name one of {}", placed.len(), placed.join(", "))));
        }
    }
    occurrence_id(s, Some(&json!(v)), cmd)
}

/// A joint origin in the world.
fn world_of(s: &Session, o: &JointOrigin, cmd: &str) -> Result<Mat> {
    s.doc.origin_world(&s.model.state(), o).map_err(|e| bad(cmd, e.to_string()))
}

fn matched(s: &Session, q: &FitKeys, cmd: &str) -> Result<Matched> {
    let link = one_instance(s, &q.link.0, cmd)?;
    if link == 0 {
        return Err(bad(cmd, "the ground is not a link to replace"));
    }
    let own: Vec<(&joints::Joint, bool)> = s
        .doc
        .assembly
        .joints
        .iter()
        .filter_map(|j| match (j.a.occurrence == link, j.b.occurrence == link) {
            (true, false) => Some((j, true)),
            (false, true) => Some((j, false)),
            _ => None,
        })
        .collect();
    let link_name = occurrence_name(s, link);
    let named = || own.iter().map(|(j, _)| j.name.as_str()).collect::<Vec<_>>().join(", ");
    if own.len() < 2 {
        return Err(bad(cmd, format!("`{link_name}` is held by {} joint(s); a part takes the place of a link with two or more", own.len())));
    }
    if q.frames.len() != own.len() || q.joints.as_ref().is_some_and(|j| j.len() != own.len()) {
        return Err(bad(cmd, format!("`{link_name}` has {} joints ({}): give one frame for each", own.len(), named())));
    }
    let own = match &q.joints {
        None => own,
        Some(order) => {
            let mut left = own.clone();
            let mut take = |key: &str| {
                let at = left.iter().position(|(j, _)| j.id.to_string() == key || j.name == key);
                at.map(|k| left.remove(k)).ok_or_else(|| bad(cmd, format!("`{key}` is not a joint of `{link_name}` left to match ({})", named())))
            };
            order.iter().map(|key| take(&key.0)).collect::<Result<_>>()?
        }
    };

    let given = q.part.as_ref().map(|v| one_instance(s, &v.0, cmd)).transpose()?;
    let mut frames = Vec::new();
    for frame in &q.frames {
        let mut v = frame.0.clone();
        if let Some(m) = v.as_object_mut() {
            let on = match m.get("occurrence").and_then(Value::as_str) {
                Some(name) => Some(one_instance(s, name, cmd)?),
                None => given.filter(|_| !m.contains_key("occurrence") && !m.contains_key("path")),
            };
            if let Some(on) = on {
                m.insert("occurrence".into(), json!(on));
            }
        }
        frames.push(origin_param(s, Some(&v), cmd)?);
    }
    if q.swap {
        frames.reverse();
    }
    let part = given.or_else(|| frames.first().map(|f| f.occurrence)).unwrap_or(0);
    if let Some(other) = frames.iter().find(|f| f.occurrence != part) {
        let [one, two] = [part, other.occurrence].map(|o| occurrence_name(s, o));
        return Err(bad(cmd, format!("the frames are on different parts, `{one}` and `{two}`: pick them on one instance")));
    }
    if part == 0 || part == link {
        return Err(bad(cmd, "the frames must be on the part that takes the link's place, not on the design or the link itself"));
    }
    let part_name = occurrence_name(s, part);
    if !q.copy
        && let Some(j) = s.doc.assembly.joints.iter().find(|j| j.a.occurrence == part || j.b.occurrence == part)
    {
        return Err(bad(cmd, format!("`{part_name}` is held by `{}` already: give another instance, or `copy` to place one", j.name)));
    }

    let on_link = own.iter().map(|(j, a)| world_of(s, if *a { &j.a } else { &j.b }, cmd)).collect::<Result<Vec<_>>>()?;
    let st = s.model.state();
    let resolved = |o: &JointOrigin| joints::resolve_origin(&s.doc, &st, o).map_err(|e| bad(cmd, e.to_string()));
    let on_part = frames.iter().map(resolved).collect::<Result<Vec<_>>>()?;
    let reversed: Vec<bool> = (0..frames.len()).map(|k| q.reverse.get(k).copied().unwrap_or(false)).collect();
    let turned: Vec<Mat> = on_part.iter().zip(&reversed).map(|(m, r)| if *r { linkage::axis_reversed(m) } else { *m }).collect();
    let fit = linkage::fit_pins(&on_link, &turned)
        .ok_or_else(|| bad(cmd, format!("the first two pins of `{link_name}` and of `{part_name}` must each have an axis of their own")))?;

    let mut pins = Vec::new();
    let mut fitted = Vec::new();
    for ((((j, on_a), origin), pin), turned) in own.iter().zip(frames).zip(&fit.pins).zip(reversed) {
        let which = fitted.len() + 1;
        if pin.lean > SAME_WAY {
            let degrees = pin.lean.to_degrees();
            let why = if degrees > 179.9999 {
                "points the other way: reverse it (`reverse`) or pick the other end of the hole".to_string()
            } else {
                format!("leans {degrees:.4}° from the axis of `{}`: pick another frame", j.name)
            };
            return Err(bad(cmd, format!("the axis of frame {which} on `{part_name}` {why}")));
        }
        if pin.step.abs() > SAME_PLACE {
            let off = pin.step.abs();
            return Err(bad(
                cmd,
                format!("frame {which} on `{part_name}` is {off:.4} mm along the axis from `{}`: pick the hole's end on the same side", j.name),
            ));
        }
        let follows = snap_with_x(&origin.snap, pin.x, turned && *on_a).is_some();
        fitted.push(FittedPin { joint: j.id, name: j.name.clone(), at: pin.at, axis: pin.axis, off_mm: pin.gap, reversed: turned, follows });
        pins.push((j.id, *on_a, origin, turned));
    }
    let report = FitReport {
        link: link_name,
        part: part_name,
        part_occurrence: part,
        link_spacing_mm: fit.link_span,
        part_spacing_mm: fit.part_span,
        difference_mm: fit.part_span - fit.link_span,
        fits: fitted.iter().all(|p| p.off_mm <= SAME_PLACE),
        pins: fitted,
    };
    Ok(Matched { link, part, pins, fit, report })
}

/// How the part in `p` ([`FitKeys`]' parameters) stands against the link it is to replace, with
/// nothing changed; an error says why it cannot.
pub fn fit_report(s: &Session, p: &Value) -> Result<FitReport> {
    let cmd = "linkage.fit_part";
    matched(s, &read(p, cmd)?, cmd).map(|m| m.report)
}

/// The joints an occurrence has with other parts, in the order Fit Part to Link takes its frames:
/// id, name and the frame of the occurrence's side in the world.
#[must_use]
pub fn link_pins(s: &Session, link: u64) -> Vec<(u64, String, Mat)> {
    let st = s.model.state();
    let side = |j: &joints::Joint| {
        let own = match (j.a.occurrence == link, j.b.occurrence == link) {
            (true, false) => &j.a,
            (false, true) => &j.b,
            _ => return None,
        };
        Some((j.id, j.name.clone(), s.doc.origin_world(&st, own).ok()?))
    };
    s.doc.assembly.joints.iter().filter_map(side).collect()
}

/// The snap with its frame's x along `x` (in the part), where it keeps following what it is on;
/// `None` for one that has no x of its own, or whose axis is to be read `turned`.
fn snap_with_x(snap: &Snap, [x, y, z]: [f64; 3], turned: bool) -> Option<Snap> {
    let x = Vec3::new(x, y, z);
    let mut snap = snap.clone();
    match &mut snap {
        _ if turned => return None,
        Snap::FaceCenter { x: slot, .. }
        | Snap::CircleCenter { x: slot, .. }
        | Snap::Plane { x: slot, .. }
        | Snap::Axis { x: slot, .. }
        | Snap::SketchPoint { x: slot, .. } => *slot = Some(XRef::Dir(x)),
        _ => return None,
    }
    Some(snap)
}

/// Why a part cannot take the link's place as it is.
fn check_spacing(m: &Matched, accept_length: bool, cmd: &str) -> Result<()> {
    let r = &m.report;
    if r.fits || accept_length {
        return Ok(());
    }
    if r.difference_mm.abs() <= SAME_PLACE {
        let off = r.pins.iter().find(|p| p.off_mm > SAME_PLACE);
        let (name, off) = off.map_or((String::new(), 0.0), |p| (p.name.clone(), p.off_mm));
        return Err(bad(
            cmd,
            format!("the frame for `{name}` on `{}` is {off:.4} mm from the link's; give `accept_length` to fit it all the same", r.part),
        ));
    }
    let (off, side) = (r.difference_mm.abs(), if r.difference_mm < 0.0 { "short" } else { "long" });
    Err(bad(
        cmd,
        format!(
            "the pins of `{}` are {:.4} mm apart, those of `{}` {:.4} mm: {off:.4} mm too {side}. Nothing was changed; pick other frames, or give `accept_length` to fit it all the same",
            r.part, r.part_spacing_mm, r.link, r.link_spacing_mm
        ),
    ))
}

/// Whether a joint's parts face each other (B's z against A's).
fn mated(j: &joints::Joint) -> bool {
    let [_, _, [_, _, z, _], _] = joints::flip_of(j);
    z < 0.0
}

/// Put the part in the link's place. Returns the part's occurrence, whether it was grounded, and
/// the sketches of the kept traces that follow it now.
fn take_place(s: &mut Session, m: &Matched, copy: bool, keep_link: bool, cmd: &str) -> Result<(u64, bool, Vec<u64>)> {
    let part = if copy { id_in(&step(s, cmd, "occurrence.copy", json!({"occurrence": m.part}))?, "occurrence", cmd)? } else { m.part };
    let old = joints::occurrence_world(&s.doc, m.link);
    let into_part = mat_inverse(&m.fit.placement).map(|inv| mat_mul(&inv, &old)).ok_or_else(|| bad(cmd, "the part's placement is not invertible"))?;
    let placed = joints::Solution { world: [(part, m.fit.placement)].into(), ..Default::default() };
    apply_solution(s, &placed, true);

    let st = s.model.state();
    // What else is on the link, as places on the part.
    let moved = |s: &Session, o: &JointOrigin| -> Result<JointOrigin> {
        let on_link = joints::resolve_origin(&s.doc, &st, o).map_err(|e| bad(cmd, e.to_string()))?;
        let [[xx, xy, xz, _], _, [zx, zy, zz, _], [px, py, pz, _]] = mat_mul(&into_part, &on_link);
        let snap = Snap::Point { slot_faces: None, point: Vec3::new(px, py, pz), z: Some(Vec3::new(zx, zy, zz)), x: Some(Vec3::new(xx, xy, xz)) };
        Ok(JointOrigin::new(part, snap))
    };
    let mut traces = Vec::new();
    for t in s.doc.assembly.traces.iter().filter(|t| t.occurrence.last() == Some(&m.link)) {
        traces.push((t.sketch, moved(s, &t.point)?));
    }
    let mut origins = Vec::new();
    for o in s.doc.assembly.origins.iter().filter(|o| o.origin.occurrence == m.link) {
        origins.push((o.name.clone(), moved(s, &o.origin)?));
    }

    let doc = s.doc_mut();
    let mut released = false;
    if let Some(o) = doc.occurrences.iter_mut().find(|o| o.id == part) {
        released = std::mem::take(&mut o.grounded);
    }
    for ((id, on_a, origin, turned), pin) in m.pins.iter().zip(&m.fit.pins) {
        let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == *id) else { continue };
        let faced = mated(j);
        let mut origin = origin.clone();
        origin.occurrence = part;
        // An A side read the other way would turn the sense of the joint's values, its limits and
        // the studies that drive it: it keeps the axis the link had, at a fixed place.
        let fixed = || -> Result<Snap> {
            let back = mat_inverse(&m.fit.placement).ok_or_else(|| bad(cmd, "the part's placement is not invertible"))?;
            let own = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
            let at = apply_point(&back, own(pin.at));
            let z = apply_point(&back, own(pin.at) + own(pin.axis)) - at;
            Ok(Snap::Point { slot_faces: None, point: at, z: Some(z), x: Some(own(pin.x)) })
        };
        let turned_a = *turned && *on_a;
        let kept = snap_with_x(&origin.snap, pin.x, turned_a);
        // Its own axis on a B side read the other way: the part is turned over on the pin.
        let over = *turned && kept.is_some();
        origin.snap = match kept {
            Some(snap) => snap,
            None => {
                origin.inside.clear();
                fixed()?
            }
        };
        if *on_a {
            j.a = origin;
        } else {
            j.b = origin;
        }
        if mated(j) != (faced != over) {
            j.flip = !j.flip;
        }
    }
    let path: Vec<u64> = doc.occurrences.iter().find(|o| o.id == part).map(|o| doc.first_path(o.parent)).unwrap_or_default();
    let assembly = &mut doc.assembly;
    for t in &mut assembly.traces {
        if let Some((_, point)) = traces.iter().find(|(sketch, _)| *sketch == t.sketch) {
            t.point = point.clone();
            t.occurrence = path.iter().copied().chain([part]).collect();
        }
    }
    for o in &mut assembly.origins {
        if let Some((_, origin)) = origins.iter().find(|(name, _)| *name == o.name) {
            o.origin = origin.clone();
        }
    }
    let swap = |id: &mut u64| {
        if *id == m.link {
            *id = part;
        }
    };
    assembly.contact_sets.iter_mut().flat_map(|c| &mut c.occurrences).for_each(swap);
    assembly.rigid_groups.iter_mut().flat_map(|g| &mut g.members).for_each(swap);
    assembly.exploded.iter_mut().flat_map(|v| &mut v.moves).for_each(|(id, _)| swap(id));

    let solved = resolve(s);
    let ours: BTreeSet<u64> = m.pins.iter().map(|(id, ..)| *id).collect();
    if let Some((_, name, why)) = solved.conflicts.iter().find(|(id, ..)| ours.contains(id)).or_else(|| solved.conflicts.first()) {
        return Err(EngineError::Other(format!("with `{}` in its place the linkage does not close at `{name}`: {why}", m.report.part)));
    }
    if !keep_link {
        step(s, cmd, "selection.delete", json!({"occurrences": [m.link]}))?;
    }
    Ok((part, released, traces.into_iter().map(|(sketch, _)| sketch).collect()))
}

fn fit_part(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "linkage.fit_part";
    let q: FitParams = read(p, cmd)?;
    let m = matched(s, &q.fit, cmd)?;
    check_spacing(&m, q.fit.accept_length, cmd)?;
    let (part, released, traces) = take_place(s, &m, q.fit.copy, q.keep_link, cmd)?;
    let mut fit = m.report;
    (fit.part, fit.part_occurrence) = (occurrence_name(s, part), part);
    typed_reply(cmd, FitResult { fit, removed_link: !q.keep_link, released, traces, param_warnings: Vec::new() })
}

// ---- Compare ----

/// Whether a driven value is short of what was asked for: its joint is at a limit.
pub(super) fn held_short(t: &Session, want: &[(u64, Vec<f64>)], given: &BTreeSet<(u64, usize)>) -> bool {
    want.iter().any(|(id, asked)| {
        let now = t.doc.assembly.joints.iter().find(|j| j.id == *id).map(|j| j.values.as_slice()).unwrap_or_default();
        asked.iter().zip(now).enumerate().any(|(k, (asked, now))| given.contains(&(*id, k)) && (asked - now).abs() > 1e-9)
    })
}

/// The values a motion asks of its joints.
pub(super) type Want = Vec<(u64, Vec<f64>)>;

/// A linkage whose dead points cannot be told.
pub(super) struct NotJudged;

/// Looks for dead points as a motion is sampled: how steady the linkage is at each sample, and
/// where that falls, between the samples too.
pub(super) struct DeadPoints {
    /// One for each sample; `None` once the linkage cannot be judged.
    steady: Option<Vec<f64>>,
    found: Option<(usize, Want)>,
}

impl DeadPoints {
    /// Steady to less than this part of the most on the way: links in line, as near as the joint
    /// solver could tell the two ways on apart.
    const IN_LINE: f64 = 1e-2;
    /// Between two samples it is looked for in this many steps, each to 0.62 of the stretch.
    const STEPS: usize = 16;

    pub(super) fn new(judged: bool) -> DeadPoints {
        DeadPoints { steady: judged.then(Vec::new), found: None }
    }

    /// Take the sample `t` has just reached, the last of `asked`.
    pub(super) fn sampled(&mut self, t: &Session, asked: &[Want], given: &BTreeSet<(u64, usize)>) {
        let Some(steady) = self.steady.as_mut().filter(|_| self.found.is_none()) else { return };
        // One that is not steady where it starts has a condition too many, or starts in line.
        let Some(now) = steadiness(t, given).filter(|now| *now > 0.0 || !steady.is_empty()) else {
            self.steady = None;
            return;
        };
        steady.push(now);
        let most = steady.iter().copied().fold(0.0, f64::max);
        let (&[.., before, least, _], [.., from, mid, to]) = (steady.as_slice(), asked) else { return };
        let sample = steady.len() - 2;
        if least <= Self::IN_LINE * most {
            self.found = Some((sample, mid.clone()));
            return;
        }
        // It falls and rises again: down to nothing in between?
        if !(least <= before && least <= now && least < 0.5 * most) {
            return;
        }
        let mut u = t.scratch();
        let at = |x: f64| if x < 1.0 { between(from, mid, x) } else { between(mid, to, x - 1.0) };
        let mut steady_at = |x: f64| {
            // Where the loop stops short it is measured where it stands.
            drive_with_contact(&mut u, &at(x), given).ok().and_then(|_| steadiness(&u, given)).unwrap_or(f64::INFINITY)
        };
        let shorter = 0.618_033_988_749_894_9;
        let (mut lo, mut hi) = (0.0, 2.0);
        let (mut b, mut a) = (hi - shorter * (hi - lo), lo + shorter * (hi - lo));
        let (mut at_a, mut at_b) = (steady_at(a), steady_at(b));
        for _ in 0..Self::STEPS {
            if at_b < at_a {
                (hi, a, at_a) = (a, b, at_b);
                b = hi - shorter * (hi - lo);
                at_b = steady_at(b);
            } else {
                (lo, b, at_b) = (b, a, at_a);
                a = lo + shorter * (hi - lo);
                at_a = steady_at(a);
            }
        }
        if at_a.min(at_b) <= Self::IN_LINE * most {
            let x = if at_a < at_b { a } else { b };
            self.found = Some((if x <= 1.0 { sample } else { sample + 1 }, at(x)));
        }
    }

    pub(super) fn found(self) -> std::result::Result<Option<(usize, Want)>, NotJudged> {
        if self.steady.is_some() { Ok(self.found) } else { Err(NotJudged) }
    }
}

/// The values part of the way from one sample's to the next one's.
fn between(from: &Want, to: &Want, part: f64) -> Want {
    let value = |(a, b): (&f64, &f64)| a + (b - a) * part;
    from.iter().zip(to).map(|((id, a), (_, b))| (*id, a.iter().zip(b).map(value).collect())).collect()
}

/// How far the linkage the `given` joints drive is from a dead point ([`linkage::steadiness`]).
/// `None` when it is not one of pins and guides in one plane.
fn steadiness(t: &Session, given: &BTreeSet<(u64, usize)>) -> Option<f64> {
    let (st, asm) = (t.model.state(), &t.doc.assembly);
    let joint = |id: u64| asm.joints.iter().find(|j| j.id == id && !j.suppressed);
    let first = joint(given.first()?.0)?;
    let into_plane = mat_inverse(&t.doc.origin_world(&st, &first.a).ok()?)?;

    // What is held together moves as one: each occurrence stands for its group's lowest.
    let mut one: Vec<BTreeSet<u64>> = vec![t.doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id).chain([0]).collect()];
    let mut join = |group: BTreeSet<u64>| {
        let (with, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut one).into_iter().partition(|g| !g.is_disjoint(&group));
        one = rest;
        one.push(with.into_iter().flatten().chain(group).collect());
    };
    asm.rigid_groups.iter().for_each(|g| join(g.members.iter().copied().collect()));
    let rigid = |j: &&joints::Joint| j.kind == joints::JointKind::Rigid;
    asm.joints.iter().filter(|j| !j.suppressed).filter(rigid).for_each(|j| join([j.a.occurrence, j.b.occurrence].into()));
    let whole = |id: u64| one.iter().find(|g| g.contains(&id)).and_then(|g| g.first()).copied().unwrap_or(id);

    // The links reached from the first driven joint without crossing the ground.
    let moving = asm.joints.iter().filter(|j| !j.suppressed && !rigid(j)).map(|j| (j, [&j.a, &j.b].map(|o| whole(o.occurrence))));
    let moving: Vec<_> = moving.filter(|(_, [a, b])| a != b).collect();
    let mut links: Vec<u64> = [&first.a, &first.b].map(|o| whole(o.occurrence)).into_iter().filter(|id| *id != 0).collect();
    let next = |links: &[u64]| {
        moving
            .iter()
            .filter(|(_, pair)| pair.iter().any(|id| links.contains(id)))
            .flat_map(|(_, pair)| *pair)
            .find(|id| *id != 0 && !links.contains(id))
    };
    while let Some(id) = next(&links) {
        links.push(id);
    }

    let number = |id: u64| links.iter().position(|l| *l == id);
    let (mut ties, mut held) = (Vec::new(), Vec::new());
    for (j, pair) in moving.iter().filter(|(_, pair)| pair.iter().any(|id| links.contains(id))) {
        if asm.links.iter().any(|l| l.a == j.id || l.b == j.id) {
            return None;
        }
        let in_plane = |o: &JointOrigin| Some(mat_mul(&into_plane, &t.doc.origin_world(&st, o).ok()?));
        let ([x, _, z, _], [.., at]) = (in_plane(&j.a)?, in_plane(&j.b)?);
        let along = match j.kind {
            joints::JointKind::Revolute => None,
            joints::JointKind::PinSlot => Some(Vec2::new(x[0], x[1])),
            _ => return None,
        };
        if z[2].abs() < 1.0 - 1e-9 {
            return None;
        }
        held.extend([false, true].into_iter().filter(|slides| given.contains(&(j.id, usize::from(*slides)))).map(|slides| (ties.len(), slides)));
        let [a, b] = pair.map(number);
        ties.push(Tie { a, b, at: Vec2::new(at[0], at[1]), along });
    }
    if held.len() != given.len() {
        return None;
    }
    linkage::steadiness(links.len(), &ties, &held)
}

/// A joint value as a reply gives it: degrees for an angle.
fn shown(j: &joints::Joint, index: usize, v: f64) -> f64 {
    if j.kind.is_angle(index) { v.to_degrees() } else { v }
}

fn unit(j: &joints::Joint, index: usize) -> String {
    if j.kind.is_angle(index) { "deg" } else { "mm" }.into()
}

/// The joint whose limit ends the motion: the one that passes it once no joint has any. `None`
/// when the loop opens without limits too.
fn limit_met(end: &Session, want: &[(u64, Vec<f64>)], driven: (u64, usize)) -> Option<String> {
    let mut free = end.scratch();
    for j in &mut free.doc_mut().assembly.joints {
        j.limits.clear();
        j.exprs.limits.clear();
    }
    let (r, _) = drive_with_contact(&mut free, want, &BTreeSet::from([driven])).ok()?;
    if r["stopped_by_loop"].is_object() {
        return None;
    }
    let past = |j: &&joints::Joint| {
        let now = free.doc.assembly.joints.iter().find(|f| f.id == j.id).map(|f| f.values.as_slice()).unwrap_or_default();
        j.limits.iter().zip(now).any(|(limit, v)| limit.is_some_and(|(lo, hi)| *v < lo.min(hi) - 1e-9 || *v > lo.max(hi) + 1e-9))
    };
    end.doc.assembly.joints.iter().filter(|j| !j.suppressed).find(past).map(|j| j.name.clone())
}

fn stop_of(path: &SampledPath, driven: (u64, usize)) -> Option<MotionStop> {
    let sample = path.limited_at.or(path.run.stopped_at)?;
    let doc = &path.end.doc;
    let want = path.asked.last()?;
    let input = want.iter().find(|(id, _)| *id == driven.0).and_then(|(_, q)| q.get(driven.1)).copied()?;
    let joint = doc.assembly.joints.iter().find(|j| j.id == driven.0)?;
    let (why, name, parts) = match (&path.run.stopped_by_contact, &path.run.stopped_by_loop) {
        (Some(c), _) => ("contact", None, Some([c.a.clone(), c.b.clone()])),
        (None, Some(open)) => match limit_met(&path.end, want, driven) {
            Some(name) => ("limit", Some(name), None),
            None => ("loop", Some(open.joint.clone()), None),
        },
        (None, None) => ("limit", Some(joint.name.clone()), None),
    };
    let pose = doc
        .assembly
        .joints
        .iter()
        .filter(|j| !j.suppressed)
        .flat_map(|j| {
            j.values.iter().enumerate().map(|(index, v)| PoseValue {
                joint: j.id,
                name: j.name.clone(),
                index,
                value: shown(j, index, *v),
                unit: unit(j, index),
            })
        })
        .collect();
    Some(MotionStop { sample, input: shown(joint, driven.1, input), why: why.into(), joint: name, parts, pose })
}

fn compare(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "linkage.compare";
    let q: CompareParams = read(p, cmd)?;
    let m = matched(s, &q.fit, cmd)?;
    // The point and the motion: a kept trace's own, or those given.
    let (start, path, local, motion) = match &q.trace {
        Some(key) => {
            if q.occurrence.is_some() || q.point.is_some() {
                return Err(bad(cmd, "give `trace`, or `occurrence` and `point`, not both"));
            }
            let sketch = key.0.parse().ok().or_else(|| s.doc.find_feature(&key.0).map(|f| f.id));
            let t =
                s.doc.assembly.traces.iter().find(|t| Some(t.sketch) == sketch).ok_or_else(|| bad(cmd, format!("no motion trace `{}`", key.0)))?;
            let local = associative::local(s, t)?;
            let mut motion = associative::params(t, local);
            if let Some(n) = q.motion.samples {
                motion["samples"] = json!(n);
            }
            (associative::seeded(s, t), t.occurrence.clone(), local, motion)
        }
        None => {
            let (path, local) = traced_point(s, p, cmd)?;
            (s.scratch(), path, local, p.clone())
        }
    };
    let before = sample_path(&start, &path, local, &motion, true, cmd)?;
    let mut fitted = start.scratch();
    let (part, ..) = take_place(&mut fitted, &m, q.fit.copy, true, cmd)?;
    let (path, local) = if path.last() == Some(&m.link) {
        let world = apply_point(&joints::occurrence_world(&start.doc, m.link), local);
        let back = mat_inverse(&m.fit.placement).ok_or_else(|| bad(cmd, "the part's placement is not invertible"))?;
        let above = fitted.doc.occurrences.iter().find(|o| o.id == part).map(|o| fitted.doc.first_path(o.parent)).unwrap_or_default();
        (above.into_iter().chain([part]).collect(), apply_point(&back, world))
    } else {
        (path, local)
    };
    let after = sample_path(&fitted, &path, local, &motion, true, cmd)?;

    let (_, given, _) = super::motion_plan(s, &motion, cmd)?;
    let driven = given.iter().next().copied().ok_or_else(|| bad(cmd, "the motion drives no joint"))?;
    let joint = s.doc.assembly.joints.iter().find(|j| j.id == driven.0).ok_or_else(|| bad(cmd, "the driven joint is missing"))?;
    let values = |run: &SampledPath| -> Vec<f64> {
        let value = |want: &Vec<(u64, Vec<f64>)>| want.iter().find(|(id, _)| *id == driven.0).and_then(|(_, q)| q.get(driven.1)).copied();
        run.asked.iter().filter_map(value).map(|v| shown(joint, driven.1, v)).collect()
    };
    let longer = if before.asked.len() >= after.asked.len() { &before } else { &after };
    let input = DrivenInput { joint: joint.id, name: joint.name.clone(), index: driven.1, unit: unit(joint, driven.1), values: values(longer) };
    let reached = |run: SampledPath| {
        let stop = stop_of(&run, driven);
        let ends = stop.as_ref().map_or(run.points.len(), |stop| stop.sample);
        let points: Vec<[f64; 3]> = run.points.iter().take(ends).map(|v| [v.x, v.y, v.z]).collect();
        let dead_points_checked = run.dead.is_ok();
        let dead_point = run.dead.ok().flatten().and_then(|(sample, at)| {
            let v = at.iter().find(|(id, _)| *id == driven.0).and_then(|(_, q)| q.get(driven.1)).copied()?;
            Some(DeadPoint { sample, input: shown(joint, driven.1, v) })
        });
        ComparedPath { points, stop, dead_point, dead_points_checked }
    };
    let (before, after) = (reached(before), reached(after));
    let apart = before.points.iter().zip(&after.points).map(|([ax, ay, az], [bx, by, bz])| Vec3::new(*ax, *ay, *az).dist(Vec3::new(*bx, *by, *bz)));
    let most = apart.enumerate().fold(None, |most: Option<(usize, f64)>, (k, d)| if most.is_none_or(|(_, m)| d > m) { Some((k, d)) } else { most });
    let reply = CompareResult {
        fit: m.report,
        input,
        before,
        after,
        max_displacement_mm: most.map(|(_, d)| d),
        max_at: most.map(|(k, _)| k),
        note: COMPARE_NOTE.into(),
        param_warnings: Vec::new(),
    };
    typed_reply(cmd, reply)
}

#[cfg(test)]
#[path = "linkage_tests.rs"]
mod tests;
