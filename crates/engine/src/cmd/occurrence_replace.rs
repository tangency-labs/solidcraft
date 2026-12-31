//! Place another component where an occurrence is (`occurrence.replace`), and what that would do
//! (`occurrence.replace_check`), #44937.
//!
//! The occurrence keeps its id, its place and its joints. A joint is carried over only where it is
//! on a reference the old component publishes and the caller says which reference of the new
//! component takes its place: a matching name is shown as a hint and never decides. Whatever can't
//! be carried over is named, and nothing changes.
//!
//! Both commands make the same change in the same way, the check on a scratch copy of the session.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_doc::Mat;
use solidcraft_doc::joints::JointOrigin;
use solidcraft_doc::joints::published::{PublishedKind, PublishedRef, PublishedSource};

use super::published::{component_name, find, frame_change, frame_on, reply, reversed, reversed_message, world_frame};
use super::{CommandSpec, component};
use crate::params::{bad, bool_};
use crate::schema::published::{
    ReferenceCandidate, ReplaceOccurrenceParams, ReplaceProblem, ReplaceProblemKind, ReplaceReport, ReplacedConsumer, ReplacedReference,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<ReplaceOccurrenceParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("occurrence.replace_check", "Check Replacement", crate::checked!("occurrence.replace_check", check))
        .icon("inspect")
        .noundo()
        .read_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<ReplaceReport>)
        .doc_only()
        .params(
            "as occurrence.replace → what it would do: references: [{from, name, kind, used, to?, to_name?, old_frame?, new_frame?, shift_mm?, \
             z_turn_deg?, x_turn_deg?, old_value_mm?, new_value_mm?, candidates}], consumers: [{label, reference}], problems: [{kind, reference?, \
             message}] (empty when it can be made), removes_component, removes_parts?: [name] (linked parts placed only inside it)}. Read-only",
        ),
    CommandSpec::new("occurrence.replace", "Replace Component", crate::checked!("occurrence.replace", replace))
        .icon("component")
        .contract(&CONTRACT)
        .output(output_schema_for::<ReplaceReport>)
        .params(
            "occurrence: id|name; with: the component to place there; map?: [{from, to, accept_reversed?}], by id or name: for each published \
             reference that something uses, the one of the new component that replaces it (names are never matched). Joints keep their values, \
             limits and expressions. Refused, with the references named, while a problem is left → as occurrence.replace_check",
        ),
];

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let mut trial = s.scratch();
    reply("occurrence.replace_check", change(&mut trial, p, "occurrence.replace_check")?)
}

fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "occurrence.replace";
    let report = change(s, p, cmd)?;
    if !report.problems.is_empty() {
        const NAMED: usize = 5;
        let mut why: Vec<String> = report.problems.iter().take(NAMED).map(|x| x.message.clone()).collect();
        if report.problems.len() > NAMED {
            why.push(format!("and {} more", report.problems.len() - NAMED));
        }
        return Err(bad(cmd, format!("{} can't be replaced by {}: {}", report.from_name, report.to_name, why.join("; "))));
    }
    reply(cmd, report)
}

/// One entry of `map`: the reference that takes a place, and whether it may be reversed.
struct Mapped {
    to: std::result::Result<PublishedRef, String>,
    accept_reversed: bool,
}

/// What a reference of the old component gives, before the change.
struct Before {
    frame: Option<Mat>,
    value: Option<f64>,
}

/// Makes the change in `s`, and says what came of it. With problems left, `s` is not to be used:
/// the check drops its copy, and the command fails, which puts the design back.
fn change(s: &mut Session, p: &Value, cmd: &str) -> Result<ReplaceReport> {
    let id = component::occurrence(s, p, cmd)?;
    let old = s.doc.occurrences.iter().find(|o| o.id == id).cloned().ok_or_else(|| bad(cmd, "no such occurrence"))?;
    let new = component::component(s, p, "with", cmd)?;
    allowed(s, &old, new, cmd)?;
    let (from_name, to_name) = (component_name(&s.doc, old.component), component_name(&s.doc, new));
    let mut problems = Vec::new();

    // What goes through this placement, and which reference of the old component each uses.
    let mut consumers = Vec::new();
    let mut used = BTreeSet::new();
    for user in s.doc.all_published_users() {
        match user.through(id) {
            None => {}
            Some(Some(item)) => {
                used.insert(item);
                let consumer = ReplacedConsumer { label: user.label(), reference: item };
                if !consumers.iter().any(|c: &ReplacedConsumer| c.label == consumer.label && c.reference == item) {
                    consumers.push(consumer);
                }
            }
            Some(None) => problems.push(not_published(&user.label(), &from_name)),
        }
    }
    direct_users(s, id, &from_name, &mut problems);

    let map = mapping(s, p, old.component, new, cmd)?;
    let was: Vec<(PublishedRef, Before)> = {
        let st = s.model.state();
        let of_old = s.doc.assembly.published.iter().filter(|r| r.component == old.component);
        of_old
            .map(|r| {
                let value = (r.kind == PublishedKind::Diameter).then(|| s.doc.published_diameter(&st, id, r.id).ok()).flatten();
                (r.clone(), Before { frame: frame_on(&s.doc, &st, id, r.id).ok(), value })
            })
            .collect()
    };

    let worked = super::working_features(s);
    let joints_before = super::failing_joint_ids(s);
    let conflicts_before: BTreeSet<u64> = solidcraft_doc::joints::solve(&s.doc, &s.model.state()).conflicts.into_iter().map(|c| c.0).collect();
    let tree = s.doc.components_within(&BTreeSet::from([old.component]));
    let stood = frames(&s.doc, &tree);
    let name = place(s, &old, new, &from_name, &to_name);
    let displaced = stood != frames(&s.doc, &tree);
    move_references(s, id, &map);
    s.refresh();

    let mut references = Vec::new();
    for (r, before) in &was {
        references.push(compare(s, id, new, r, before, map.get(&r.id), used.contains(&r.id), &to_name, &mut problems));
    }
    let removes_component = old.component != 0 && !s.doc.occurrences.iter().any(|o| o.component == old.component);
    let mut removes_parts = Vec::new();
    if displaced {
        let needs = needed_outside(s, old.component, &tree, cmd);
        for what in needs.built_on {
            let message = format!("{what} is built on {from_name} in this place: it would be lost or move");
            problems.push(ReplaceProblem { kind: ReplaceProblemKind::Broken, reference: None, message });
        }
        if removes_component {
            removes_parts = needs.parts;
        }
    }
    if problems.is_empty() {
        if removes_component {
            component::delete_components(s, &[old.component], cmd)?;
        }
        super::joints::resolve(s);
        broken(s, &worked, &joints_before, &conflicts_before, &mut problems);
    }
    Ok(ReplaceReport {
        occurrence: id,
        name,
        from_component: old.component,
        from_name,
        to_component: new,
        to_name,
        references,
        consumers,
        problems,
        removes_component,
        removes_parts,
        param_warnings: Vec::new(),
    })
}

/// Refuses an occurrence that something else places, and a component that can't be placed there.
fn allowed(s: &Session, old: &solidcraft_doc::Occurrence, new: u64, cmd: &str) -> Result<()> {
    if new == 0 {
        return Err(bad(cmd, "the design itself can't be placed in itself"));
    }
    if new == old.component {
        return Err(bad(cmd, format!("{} already places that component", old.name)));
    }
    if let Some(why) =
        super::component_link::kept_occurrence_refusal(s, old.id).or_else(|| super::component_link::kept_component_refusal(s, old.parent))
    {
        return Err(bad(cmd, why));
    }
    component::mirror::placed_by_mirror(s, old.id, cmd)?;
    if s.doc.inside_component(old.parent, new) {
        return Err(bad(cmd, format!("{} can't be placed inside itself or a component within it", component_name(&s.doc, new))));
    }
    if s.doc.links.values().filter_map(|link| link.tree.as_ref()).any(|tree| tree.flexible.contains_key(&old.id)) {
        return Err(bad(cmd, format!("{} is a flexible subassembly: make it rigid first (component.link_mode)", old.name)));
    }
    // A pattern or a mirror placed it, or copies from it.
    use solidcraft_doc::FeatureKind as K;
    let by = s.doc.features.iter().find(|f| match &f.kind {
        K::Pattern { occurrences, seeds, placements, components, .. } => {
            occurrences.contains(&old.id)
                || seeds.contains(&old.id)
                || placements.iter().any(|path| path.contains(&old.id))
                || components.contains(&old.component)
        }
        K::Mirror { placements, .. } => placements.iter().any(|path| path.contains(&old.id)),
        _ => false,
    });
    match by {
        Some(f) => Err(bad(cmd, format!("{} is part of {}: change or delete that feature first", old.name, f.name))),
        None => Ok(()),
    }
}

fn not_published(label: &str, component: &str) -> ReplaceProblem {
    ReplaceProblem {
        kind: ReplaceProblemKind::NotPublished,
        reference: None,
        message: format!("{label} is on geometry of {component}, not on a reference it publishes: publish one and put {label} on it first"),
    }
}

/// The joints, joint origins and motion records on the occurrence's own geometry, or on something
/// inside it, which no reference carries over.
fn direct_users(s: &Session, id: u64, component: &str, problems: &mut Vec<ReplaceProblem>) {
    let on_it = |o: &JointOrigin| o.published.is_none() && o.occurrences().any(|x| x == id);
    let a = &s.doc.assembly;
    let mut labels: Vec<String> = a.joints.iter().filter(|j| on_it(&j.a) || on_it(&j.b)).map(|j| format!("joint {}", j.name)).collect();
    labels.extend(a.origins.iter().filter(|o| on_it(&o.origin)).map(|o| format!("joint origin {}", o.name)));
    if a.traces.iter().any(|t| on_it(&t.point)) {
        labels.push("a motion trace".into());
    }
    let on_link = |l: &solidcraft_doc::joints::MotionLink| {
        use solidcraft_doc::joints::{Coupling, Size};
        l.coupling.as_ref().is_some_and(|c| {
            c.sizes().into_iter().any(|size| matches!(size, Size::Circle(o) if on_it(o)))
                || matches!(c, Coupling::Cam(cam) if cam.tip.as_ref().is_some_and(on_it))
        })
    };
    if a.links.iter().any(on_link) {
        labels.push("a motion link".into());
    }
    problems.extend(labels.iter().map(|label| not_published(label, component)));
}

/// `map`, by the old component's reference. A reference of the old component that it doesn't have,
/// or one given twice, is the caller's mistake; one the new component lacks is a problem to show.
fn mapping(s: &Session, p: &Value, old: u64, new: u64, cmd: &str) -> Result<BTreeMap<u64, Mapped>> {
    let mut map = BTreeMap::new();
    for entry in p.get("map").and_then(Value::as_array).into_iter().flatten() {
        let from = find(&s.doc, entry.get("from"), Some(old), cmd)?;
        let to = find(&s.doc, entry.get("to"), Some(new), cmd).map_err(|e| e.to_string());
        let mapped = Mapped { to, accept_reversed: bool_(entry, "accept_reversed") == Some(true) };
        if map.insert(from.id, mapped).is_some() {
            return Err(bad(cmd, format!("`map` gives published reference `{}` more than once", from.name)));
        }
    }
    Ok(map)
}

/// Puts the new component at the occurrence, which keeps a name of its own. Returns its name.
fn place(s: &mut Session, old: &solidcraft_doc::Occurrence, new: u64, from_name: &str, to_name: &str) -> String {
    let numbered = old.name.strip_prefix(from_name).and_then(|n| n.strip_prefix(':')).is_some_and(|n| n.parse::<u64>().is_ok());
    let name = if numbered {
        let taken: BTreeSet<&str> = s.doc.occurrences.iter().filter(|o| o.id != old.id).map(|o| o.name.as_str()).collect();
        let first = s.doc.occurrences.iter().filter(|o| o.component == new).count() + 1;
        std::iter::once(first).chain(1..).map(|k| format!("{to_name}:{k}")).find(|n| !taken.contains(n.as_str())).unwrap_or_default()
    } else {
        old.name.clone()
    };
    if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == old.id) {
        o.component = new;
        o.name.clone_from(&name);
    }
    name
}

/// Puts everything on a mapped reference of the occurrence on the one that replaces it.
fn move_references(s: &mut Session, id: u64, map: &BTreeMap<u64, Mapped>) {
    let to = |from: u64| map.get(&from).and_then(|m| m.to.as_ref().ok()).map(|r| r.id);
    let assembly = &mut s.doc_mut().assembly;
    for side in assembly.every_side_mut() {
        if side.part() == id
            && let Some(now) = side.published.and_then(to)
        {
            side.published = Some(now);
        }
    }
    for r in &mut assembly.published {
        if let PublishedSource::Placement { occurrence, item } = &mut r.source
            && *occurrence == id
            && let Some(now) = to(*item)
        {
            *item = now;
        }
    }
}

/// What becomes of reference `r` of the old component, read after the change, and what is wrong
/// with it.
#[allow(clippy::too_many_arguments)]
fn compare(
    s: &Session,
    id: u64,
    new: u64,
    r: &PublishedRef,
    before: &Before,
    mapped: Option<&Mapped>,
    used: bool,
    to_name: &str,
    problems: &mut Vec<ReplaceProblem>,
) -> ReplacedReference {
    let mut problem = |kind, message| problems.push(ReplaceProblem { kind, reference: Some(r.id), message });
    let of_new = s.doc.assembly.published.iter().filter(|x| x.component == new && x.kind == r.kind);
    let candidates: Vec<ReferenceCandidate> =
        of_new.map(|x| ReferenceCandidate { id: x.id, name: x.name.clone(), same_name: x.name == r.name }).collect();
    let mut row = ReplacedReference {
        from: r.id,
        name: r.name.clone(),
        kind: r.kind.into(),
        used,
        to: None,
        to_name: None,
        old_frame: before.frame.as_ref().map(world_frame),
        new_frame: None,
        shift_mm: None,
        z_turn_deg: None,
        x_turn_deg: None,
        old_value_mm: before.value,
        new_value_mm: None,
        candidates,
    };
    let Some(mapped) = mapped else {
        if used {
            let choose = if row.candidates.is_empty() {
                format!("{to_name} publishes no {} to take its place", r.kind.word())
            } else {
                format!("say which {} of {to_name} takes its place", r.kind.word())
            };
            problem(ReplaceProblemKind::Unmapped, format!("published reference `{}` is in use: {choose}", r.name));
        }
        return row;
    };
    let to = match &mapped.to {
        Ok(to) => to,
        Err(why) => {
            problem(ReplaceProblemKind::Gone, format!("published reference `{}` has no replacement: {why}", r.name));
            return row;
        }
    };
    row.to = Some(to.id);
    row.to_name = Some(to.name.clone());
    if to.kind != r.kind {
        let turn = match (r.kind, to.kind) {
            (PublishedKind::Frame, PublishedKind::Axis | PublishedKind::Plane) => ", which does not say how the part is turned",
            _ => "",
        };
        problem(
            ReplaceProblemKind::Kind,
            format!("published reference `{}` is {}, and `{}` is {}{turn}", r.name, r.kind.with_article(), to.name, to.kind.with_article()),
        );
        return row;
    }
    let st = s.model.state();
    let now = match frame_on(&s.doc, &st, id, to.id) {
        Ok(now) => now,
        Err(why) => {
            problem(ReplaceProblemKind::Gone, format!("published reference `{}` can't go on `{}`: {why}", r.name, to.name));
            return row;
        }
    };
    row.new_frame = Some(world_frame(&now));
    if to.kind == PublishedKind::Diameter {
        row.new_value_mm = s.doc.published_diameter(&st, id, to.id).ok();
    }
    if let Some(was) = &before.frame {
        let (shift, z, x) = frame_change(was, &now);
        (row.shift_mm, row.z_turn_deg) = (Some(shift), Some(z));
        row.x_turn_deg = (r.kind == PublishedKind::Frame).then_some(x);
        if !mapped.accept_reversed
            && let Some(axis) = reversed(r.kind, was, &now)
        {
            problem(ReplaceProblemKind::Reversed, reversed_message(&r.name, axis));
        }
    }
    row
}

/// Where each of `components` stands: its first placement, which what is built on it outside it
/// follows. A component without a placement has none.
fn frames(doc: &solidcraft_doc::Document, components: &BTreeSet<u64>) -> Vec<Option<Mat>> {
    components.iter().map(|c| doc.occurrence_of(*c).map(|o| solidcraft_doc::joints::occurrence_world(doc, o.id))).collect()
}

/// What a component gives to the design outside it, by name.
struct Needed {
    /// The features made from one of its sketches, or on one of its planes or bodies.
    built_on: Vec<String>,
    /// The linked parts that are placed only inside it: they go when it is deleted.
    parts: Vec<String>,
}

/// What outside `component` (`tree`: with the components in it) needs it: a feature that deleting
/// it takes along, which a deletion does with what is made from its sketches, or that works no more
/// without it. Found by deleting it on a scratch copy.
fn needed_outside(s: &Session, component: u64, tree: &BTreeSet<u64>, cmd: &str) -> Needed {
    let worked = super::working_features(s);
    let mut trial = s.scratch();
    if let Err(why) = component::delete_components(&mut trial, &[component], cmd) {
        return Needed { built_on: vec![why.to_string()], parts: Vec::new() };
    }
    let left: BTreeSet<u64> = trial.doc.components.iter().map(|c| c.id).collect();
    // Each with what is in it, which is not named again.
    let goes = |c: u64| c != 0 && !tree.contains(&c) && !left.contains(&c);
    let parts = s.doc.components.iter().filter(|c| goes(c.id) && !goes(c.parent)).map(|c| c.name.clone()).collect();
    let features: BTreeSet<u64> = trial.doc.features.iter().map(|f| f.id).collect();
    let outside = |f: &&solidcraft_doc::Feature| !tree.contains(&f.component) && (f.component == 0 || left.contains(&f.component));
    let mut built_on: Vec<String> = s.doc.features.iter().filter(outside).filter(|f| !features.contains(&f.id)).map(|f| f.name.clone()).collect();
    // With the history rolled back, also what would fail once it is rolled forward.
    let failing = match s.doc.marker {
        Some(_) => super::newly_failing_in_history(&trial, &s.doc, &s.model),
        None => super::newly_failing_features(&trial, &worked),
    };
    built_on.extend(failing.into_iter().map(|f| f.feature));
    Needed { built_on, parts }
}

/// The features and joints that worked before the change and don't now.
fn broken(s: &Session, worked: &BTreeSet<u64>, failing: &BTreeSet<u64>, conflicts: &BTreeSet<u64>, problems: &mut Vec<ReplaceProblem>) {
    let mut add = |message| problems.push(ReplaceProblem { kind: ReplaceProblemKind::Broken, reference: None, message });
    for f in super::newly_failing_features(s, worked) {
        add(format!("{} would fail: {}", f.feature, f.error));
    }
    let sol = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
    for (_, name, why) in sol.errors.into_iter().filter(|(id, ..)| !failing.contains(id)) {
        add(format!("joint {name} could not be placed: {why}"));
    }
    for (_, name, why) in sol.conflicts.into_iter().filter(|(id, ..)| !conflicts.contains(id)) {
        add(format!("joint {name} could not be met: {why}"));
    }
}
