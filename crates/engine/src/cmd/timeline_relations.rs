//! Parents and Children (`timeline.relations`): what a feature is built on and what is built on
//! it, a given number of levels each way, read from the design's records
//! (`solidcraft_doc::relations`) without building it. The Parents and Children window draws the
//! answer as a graph; scripts and agents read it before they change or delete a feature.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_doc::relations::{RelationKind, Relations};

use super::CommandSpec;
use super::edit::feature_id;
use crate::params::bad;
use crate::schema::edit::{RelationEdge, RelationKindName, RelationNode, RelationOrigin, TimelineRelationsParams, TimelineRelationsResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const RELATIONS_CONTRACT: TypedContract<TimelineRelationsParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("timeline.relations", "Parents and Children", crate::checked!("timeline.relations", relations))
        .icon("graph")
        .noundo()
        .read_only()
        .contract(&RELATIONS_CONTRACT)
        .output(output_schema_for::<TimelineRelationsResult>)
        .params(
            "feature: id|name; parents?, children?: how many levels each way (1 to 1000, default 1); order?: bool (default false: also follow \
         order rules that are no reference) → centre, nodes: [{id, name, kind, type_name, component, level (negative: parents, 0: the \
         centre, positive: children), suppressed, rolled_back, error?}] in timeline order, origins?: [{name, level, children}] (the origin \
         planes, axes and point the centre and its parents use), edges: [{parent, child, kinds}] (sketch, face, edge, construction, \
         feature, body, projection, order). Read from the design without building it",
        )];

fn depth(p: &Value, key: &str, cmd: &str) -> Result<usize> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(1),
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=u64::from(crate::schema::edit::MAX_RELATION_DEPTH)).contains(n))
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| bad(cmd, format!("`{key}` must be a whole number from 1 to {}", crate::schema::edit::MAX_RELATION_DEPTH))),
    }
}

/// Levels from `centre` along `links` (its parents or its children), up to `depth`: each feature
/// at the nearest level it is reached at.
fn levels(centre: u64, depth: usize, links: impl Fn(u64) -> Vec<u64>) -> BTreeMap<u64, usize> {
    let mut found = BTreeMap::new();
    let mut ring = vec![centre];
    for level in 1..=depth {
        let mut next = Vec::new();
        for at in ring {
            for id in links(at) {
                if id != centre && !found.contains_key(&id) {
                    found.insert(id, level);
                    next.push(id);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        ring = next;
    }
    found
}

fn relations(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.relations";
    let centre = feature_id(s, p.get("feature"), cmd)?;
    let up = depth(p, "parents", cmd)?;
    let down = depth(p, "children", cmd)?;
    let order = match p.get("order") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(other) => return Err(bad(cmd, format!("`order` must be true or false, not {other}"))),
    };
    let r = Relations::of(&s.doc);
    let counts = |kinds: &BTreeSet<RelationKind>| order || kinds.iter().any(|k| *k != RelationKind::Order);
    let parents_of = |id: u64| r.parents(id).filter(|(_, k)| counts(k)).map(|(p, _)| p).collect::<Vec<_>>();
    let children_of = |id: u64| r.children(id).filter(|(_, k)| counts(k)).map(|(c, _)| c).collect::<Vec<_>>();
    let mut level: BTreeMap<u64, i64> = BTreeMap::from([(centre, 0)]);
    for (id, l) in levels(centre, up, parents_of) {
        level.insert(id, -i64::try_from(l).unwrap_or(i64::MAX));
    }
    for (id, l) in levels(centre, down, children_of) {
        // A design is built in order, so nothing is both above and below the centre; a parent keeps its place if it were.
        level.entry(id).or_insert_with(|| i64::try_from(l).unwrap_or(i64::MAX));
    }

    let marker = s.doc.marker.unwrap_or(usize::MAX);
    let mut nodes = Vec::with_capacity(level.len());
    for (index, f) in s.doc.features.iter().enumerate() {
        let Some(&l) = level.get(&f.id) else { continue };
        nodes.push(RelationNode {
            id: f.id,
            name: f.name.clone(),
            kind: f.kind.kind_key().to_string(),
            type_name: f.kind.type_name().to_string(),
            component: f.component,
            level: l,
            suppressed: f.suppressed,
            rolled_back: index >= marker,
            error: s.model.result(f.id).and_then(|r| r.error.clone()),
        });
    }

    let mut edges = Vec::new();
    for node in &nodes {
        for (parent, kinds) in r.parents(node.id) {
            if !level.contains_key(&parent) || !counts(kinds) {
                continue;
            }
            let kinds = kinds.iter().filter(|k| order || **k != RelationKind::Order).map(|k| RelationKindName::from(*k)).collect();
            edges.push(RelationEdge { parent, child: node.id, kinds });
        }
    }

    // The origin a feature is built on is one level above it; only the centre's and its parents'
    // count, and only within the levels asked for.
    let mut origins: BTreeMap<String, RelationOrigin> = BTreeMap::new();
    let limit = -i64::try_from(up).unwrap_or(i64::MAX);
    for node in nodes.iter().filter(|n| n.level <= 0 && n.level > limit) {
        for name in r.origin_parents(node.id) {
            let o = origins.entry(name.to_string()).or_insert_with(|| RelationOrigin {
                name: name.to_string(),
                level: node.level - 1,
                children: Vec::new(),
            });
            // Reached by several paths, it stays at the nearest.
            o.level = o.level.max(node.level - 1);
            o.children.push(node.id);
        }
    }

    serde_json::to_value(TimelineRelationsResult { centre, nodes, origins: origins.into_values().collect(), edges, param_warnings: Vec::new() })
        .map_err(|e| bad(cmd, e.to_string()))
}

#[cfg(test)]
#[path = "timeline_relations_tests.rs"]
mod tests;
