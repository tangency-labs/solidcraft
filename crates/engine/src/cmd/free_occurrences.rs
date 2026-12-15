//! Free occurrences (`inspect.free_occurrences`, #24111): the top-level occurrences that are not
//! grounded and that the joints leave free (`dof > 0`, or no joint at all), each with its nearest
//! neighbour and whether it is a library fastener that no joint seats. The degrees of freedom
//! are the joint solve's ([`solidcraft_doc::joints::solve`], as `joint.list` reports them), the
//! neighbours are `inspect.clearance`'s nearest bodies (boxes first, then the exact distance), so
//! nothing here measures geometry itself. An occurrence another one places (a mirror image that
//! follows its source, a component-pattern copy) moves only with it: it is listed apart, under
//! `driven`, not as free. It changes nothing.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};
use solidcraft_doc::Document;

use super::CommandSpec;
use crate::params::{MAX_STRING_LIST, bad};
use crate::schema::free_occurrences::{
    DrivenOccurrence, FreeOccurrence, FreeOccurrencesParams, FreeOccurrencesResult, FreeOccurrencesSummary, NearestNeighbor,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CONTRACT: TypedContract<FreeOccurrencesParams> = TypedContract::new();

/// A distance at or below this (mm) is contact, as `inspect.clearance` reads its default tolerance.
const TOUCHING_MM: f64 = 1e-6;

/// How many nearest bodies of each free body are asked for: a fastener touching a washer and a
/// plate is seated by a joint to either.
const NEIGHBOURS: usize = 8;

/// The standard-part families that are not hardware: a bearing, a hinge cup or a drawer slide is
/// a part, not a fastener.
const NOT_A_FASTENER: &[&str] = &["bearing", "concealed_hinge", "drawer_slide"];

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("inspect.free_occurrences", "Free Occurrences", crate::checked!("inspect.free_occurrences", free_occurrences))
    .icon("interference")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<FreeOccurrencesResult>)
    .params(
    "occurrences?: [id|name] (only these top-level occurrences; default: every one) → occurrences: [{occurrence, name, dof, joints (not suppressed, to \
     other occurrences), nearest_neighbor: {occurrence (0: a body of the design itself), name, distance_mm, touching} | null, is_fastener (a standard part \
     of parts.library other than a bearing, a hinge cup or a drawer slide), unseated_fastener (a fastener with no joint to a part it touches or to its nearest neighbour, or with no joint at all and no neighbour)}] \
     (top-level occurrences that are not grounded and have dof > 0, which includes those with no joint; a group nothing fixed reaches holds one of its own parts (dof 0), which is then not listed, as in joint.list); summary: {free, unseated_fasteners}; unchecked_count \
     (mesh bodies, which are not measured, plus pairs the distance check could not measure; 0 when nothing is free; non-zero means a neighbour may be missing); \
     driven (only when there are some): [{occurrence, name, follows, follows_name, by: mirror|pattern}], the occurrences the joints leave free but another \
     places (a mirror image that follows its source, a component-pattern copy), not listed in occurrences nor counted as free. Degrees of freedom are those of joint.list; neighbours are the \
     nearest bodies of inspect.clearance, measured on the exact faces and edges (reads only: nothing changes)",
)];

/// The top-level occurrence an occurrence sits in (itself when it is one; 0 is the design).
fn top_level(doc: &Document, id: u64) -> u64 {
    let mut current = id;
    for _ in 0..1000 {
        let Some(o) = doc.occurrences.iter().find(|o| o.id == current) else { return current };
        if o.parent == 0 {
            return current;
        }
        match doc.occurrence_of(o.parent) {
            Some(parent) => current = parent.id,
            None => return current,
        }
    }
    current
}

/// Runs another registered command on the session.
fn run_command(s: &mut Session, id: &str, p: &Value) -> Result<Value> {
    let spec = super::find_command(id).ok_or_else(|| EngineError::Other(format!("`{id}` is missing")))?;
    (spec.run)(s, p)
}

fn free_occurrences(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.free_occurrences";
    let only: Option<BTreeSet<u64>> = {
        let session: &Session = s;
        match p.get("occurrences") {
            None | Some(Value::Null) => None,
            Some(Value::Array(list)) => {
                Some(list.iter().map(|v| super::joints::occurrence_id(session, Some(v), cmd)).collect::<Result<BTreeSet<u64>>>()?)
            }
            Some(_) => return Err(bad(cmd, "`occurrences` must be a list of occurrence ids or names")),
        }
    };

    // The joint solve, as joint.list reports it: remaining degrees of freedom per occurrence.
    let model_state = s.model.state();
    let solution = solidcraft_doc::joints::solve(&s.doc, &model_state);

    // The occurrence each driven one follows, and how: a mirror image kept following its source
    // (`component.mirror`), whatever its own joints leave it, and an active component-pattern
    // copy, placed from its seed (as the joint solve places it). Neither moves on its own.
    // Only an active occurrence places one or is placed: a copy of a suppressed or rolled-back
    // pattern is not in the design as it stands.
    let present: HashSet<u64> = s.doc.active_occurrences().map(|o| o.id).collect();
    let mut follows: HashMap<u64, (u64, &'static str)> = HashMap::new();
    for m in &s.doc.assembly.mirrors {
        if m.occurrence != m.source && present.contains(&m.occurrence) && present.contains(&m.source) {
            follows.entry(m.occurrence).or_insert((m.source, "mirror"));
        }
    }
    for (copy, seed) in s.doc.pattern_occurrence_seeds() {
        follows.entry(copy).or_insert((seed, "pattern"));
    }

    // (id, name, component) of the top-level occurrences the joints leave free, in document order.
    let (driven, free): (Vec<(u64, String, u64)>, Vec<(u64, String, u64)>) = s
        .doc
        .active_occurrences()
        .filter(|o| o.parent == 0 && !o.grounded)
        .filter(|o| solution.dof.get(&o.id).copied().unwrap_or(6) > 0)
        .filter(|o| only.as_ref().is_none_or(|set| set.contains(&o.id)))
        .map(|o| (o.id, o.name.clone(), o.component))
        .partition(|(id, _, _)| follows.contains_key(id));
    let name_of = |id: u64| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap_or_default();
    let driven: Vec<DrivenOccurrence> = driven
        .into_iter()
        .filter_map(|(occurrence, name, _)| {
            let (source, by) = follows.get(&occurrence).copied()?;
            Some(DrivenOccurrence { occurrence, name, follows: source, follows_name: name_of(source), by: by.to_string() })
        })
        .collect();

    // The pairs of top-level occurrences each live joint joins, and how many joints each has.
    let mut joined: HashSet<(u64, u64)> = HashSet::new();
    let mut joint_count: HashMap<u64, usize> = HashMap::new();
    for j in s.doc.assembly.joints.iter().filter(|j| !j.suppressed) {
        let (a, b) = (top_level(&s.doc, j.a.occurrence), top_level(&s.doc, j.b.occurrence));
        if a == b {
            continue;
        }
        joined.insert((a, b));
        joined.insert((b, a));
        *joint_count.entry(a).or_default() += 1;
        *joint_count.entry(b).or_default() += 1;
    }

    // The solid bodies by world name, and the top-level occurrence each sits in.
    let world = s.world_state()?;
    let envelopes = super::envelopes::Envelopes::of(s, &world);
    let owner: HashMap<String, u64> =
        s.doc.body_frames(&model_state).into_iter().map(|(name, _, path, _)| (name, path.first().copied().unwrap_or(0))).collect();
    let names: Vec<String> =
        world.bodies.iter().filter(|b| !b.body.is_mesh() && envelopes.by_default(&b.name, false)).map(|b| b.name.clone()).collect();
    if names.len() > MAX_STRING_LIST {
        return Err(bad(cmd, format!("at most {MAX_STRING_LIST} bodies")));
    }
    // Mesh bodies are not measured: each counts as unchecked.
    let meshes = world.bodies.iter().filter(|b| b.body.is_mesh() && envelopes.by_default(&b.name, false)).count();
    let free_ids: HashSet<u64> = free.iter().map(|f| f.0).collect();
    let subjects: Vec<&String> = names.iter().filter(|n| owner.get(*n).is_some_and(|o| free_ids.contains(o))).collect();

    // The nearest body to each free body, from inspect.clearance (a part of the same occurrence
    // is not a neighbour).
    let mut nearest: HashMap<u64, Vec<(f64, String)>> = HashMap::new();
    let mut unchecked_count = 0;
    if !subjects.is_empty() {
        let found =
            run_command(s, "inspect.clearance", &json!({"bodies": subjects, "against": names, "nearest": NEIGHBOURS, "skip_within": "component"}))?;
        // Mesh bodies are not measured: with something to measure, each counts as unchecked.
        unchecked_count += meshes;
        unchecked_count += found.get("unchecked_count").and_then(Value::as_u64).unwrap_or(0) as usize;
        if let Some(rows) = found.get("nearest").and_then(Value::as_object) {
            for (body, list) in rows {
                let Some(from) = owner.get(body) else { continue };
                for entry in list.as_array().into_iter().flatten() {
                    let (Some(other), Some(distance)) = (entry.get("body").and_then(Value::as_str), entry.get("distance_mm").and_then(Value::as_f64))
                    else {
                        continue;
                    };
                    nearest.entry(*from).or_default().push((distance, other.to_string()));
                }
            }
        }
    }

    let mut occurrences = Vec::with_capacity(free.len());
    for (id, name, component) in free {
        let candidates = nearest.get(&id).map(Vec::as_slice).unwrap_or_default();
        let best = candidates.iter().min_by(|a, b| a.0.total_cmp(&b.0));
        let neighbor = best.map(|(gap, body)| {
            let occurrence = owner.get(body).copied().unwrap_or(0);
            let name = s.doc.occurrences.iter().find(|o| o.id == occurrence).map_or_else(|| body.clone(), |o| o.name.clone());
            NearestNeighbor { occurrence, name, distance_mm: *gap, touching: *gap <= TOUCHING_MM }
        });
        let joints = joint_count.get(&id).copied().unwrap_or(0);
        let is_fastener = s.doc.parts.get(&component).is_some_and(|part| !NOT_A_FASTENER.contains(&part.family.as_str()));
        // Seated by a joint to any occurrence it touches, or to its nearest one.
        let seated = match &neighbor {
            Some(n) => {
                joined.contains(&(id, n.occurrence))
                    || candidates
                        .iter()
                        .filter(|(gap, _)| *gap <= TOUCHING_MM)
                        .any(|(_, body)| joined.contains(&(id, owner.get(body).copied().unwrap_or(0))))
            }
            None => joints > 0,
        };
        occurrences.push(FreeOccurrence {
            occurrence: id,
            name,
            dof: solution.dof.get(&id).copied().unwrap_or(6),
            joints,
            nearest_neighbor: neighbor,
            is_fastener,
            unseated_fastener: is_fastener && !seated,
        });
    }
    let summary = FreeOccurrencesSummary { free: occurrences.len(), unseated_fasteners: occurrences.iter().filter(|o| o.unseated_fastener).count() };
    serde_json::to_value(FreeOccurrencesResult { occurrences, summary, unchecked_count, driven, param_warnings: Vec::new() })
        .map_err(|e| bad(cmd, e.to_string()))
}
