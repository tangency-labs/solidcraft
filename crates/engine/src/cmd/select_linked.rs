//! Select Linked (`select.linked`, #18099): everything connected to the selected faces and edges
//! of a body, over shared edges and corners, or only as far as a limit on the angle allows.
//!
//! What touches what is the body's exact topology. The angle between two faces is the continuity
//! analysis's, on their exact surfaces along the edge they share; the one between two edges is
//! read from their exact curves at the corner. Never the mesh.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::vector::{EFF_ZERO_SQ, angle_between, scaled};
use serde_json::{Value, json};
use solidcraft_doc::ModelBody;
use solidcraft_kernel::query::Query;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::select::{LinkedParams, LinkedResult, UnclassifiedEdge};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Sel, Session};

const CMD: &str = "select.linked";

const CONTRACT: TypedContract<LinkedParams> = TypedContract::new();

/// An angle this little over the limit (degrees) is still within it: a box's own 90° corner is
/// read back with rounding in its last digits.
const ROUNDING_DEG: f64 = 1e-6;

/// Edges measured in one go: the kernel reads a limited number of points for each request.
const EDGES_AT_ONCE: usize = 4096;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Select Linked", crate::checked!("select.linked", select_linked))
    .icon("select")
    .noundo()
    .doc_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<LinkedResult>)
    .params(
        "angle_deg?: 0…180 (no limit when absent) → adds every face connected to a selected face over shared edges, and every edge connected to a selected edge at corners, within its body. \
         With angle_deg, faces only over edges where their normals turn by no more than that all along (exact surfaces; 0 for faces that run on smoothly, 90 at a box's edge), \
         and edges only where they turn by no more than that at the corner (exact curves). Other items stay selected. `undecided` lists the edges whose angle could not be read; it stops there",
    )];

/// What one step may go over: the items it joins, and an edge to name when its angle is unknown.
struct Links {
    /// Pairs of neighbours.
    pairs: Vec<[usize; 2]>,
    /// Neighbours whose angle could not be read, each pair with the edges to name.
    unknown: Vec<([usize; 2], Vec<usize>)>,
}

fn select_linked(s: &mut Session, p: &Value) -> Result<Value> {
    let request: LinkedParams = crate::schema::read(CMD, p)?;
    if request.angle_deg.is_some_and(|a| !(0.0..=180.0).contains(&a)) {
        return Err(bad(CMD, "`angle_deg` must be 0…180 degrees"));
    }
    let limit = request.angle_deg.map(|a| a + ROUNDING_DEG);
    let state = s.world_state()?;
    let mut picked: BTreeMap<(&str, bool), BTreeSet<usize>> = BTreeMap::new();
    for sel in &s.selection {
        match sel {
            Sel::Face { body, index, .. } => picked.entry((body.as_str(), true)).or_default().insert(*index),
            Sel::Edge { body, index, .. } => picked.entry((body.as_str(), false)).or_default().insert(*index),
            _ => continue,
        };
    }
    let mut any = false;
    let mut new: Vec<Value> = Vec::new();
    let mut undecided: BTreeSet<(String, usize)> = BTreeSet::new();
    for ((name, faces), start) in picked {
        let Some(body) = state.body(name) else { continue };
        // A mesh body has no exact faces to go over.
        if body.body.topology().face_count() == 0 {
            continue;
        }
        any = true;
        let links = if faces { face_links(body, limit)? } else { edge_links(body, limit) };
        let reached = reach(&links.pairs, &start);
        for (_, edges) in links.unknown.iter().filter(|([a, b], _)| reached.contains(a) != reached.contains(b)) {
            undecided.extend(edges.iter().map(|e| (name.to_string(), *e)));
        }
        let kind = if faces { "face" } else { "edge" };
        for index in reached.difference(&start) {
            if s.selection.len() + new.len() >= super::edit::MAX_SELECTION {
                return Err(bad(CMD, "too many items"));
            }
            new.push(json!({"type": kind, "body": name, "index": index}));
        }
    }
    if !any {
        return Err(bad(CMD, "select faces or edges of a solid or surface body"));
    }
    drop(state);
    // An item with no point to stand for it (a degenerate face or edge) is left out.
    let new: Vec<Sel> = new.into_iter().filter_map(|item| super::edit::selection_item(s, item).ok()).collect();
    s.selection.extend(new);
    s.selection_all_bodies = false;
    s.refresh_display();
    let result = LinkedResult {
        selected: s.selection.len(),
        undecided: undecided.into_iter().map(|(body, edge)| UnclassifiedEdge { body, edge }).collect(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(result).map_err(|e| bad(CMD, e.to_string()))
}

/// Everything the pairs lead to from `start`, `start` with it.
fn reach(pairs: &[[usize; 2]], start: &BTreeSet<usize>) -> BTreeSet<usize> {
    let mut beside: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for [a, b] in pairs {
        beside.entry(*a).or_default().push(*b);
        beside.entry(*b).or_default().push(*a);
    }
    let mut reached = start.clone();
    let mut left: Vec<usize> = start.iter().copied().collect();
    while let Some(at) = left.pop() {
        for next in beside.get(&at).into_iter().flatten() {
            if reached.insert(*next) {
                left.push(*next);
            }
        }
    }
    reached
}

/// The faces that share an edge. With a limit, only those whose normals turn by no more than it
/// all along that edge.
fn face_links(body: &ModelBody, limit: Option<f64>) -> Result<Links> {
    let topology = body.body.topology();
    let mut links = Links { pairs: Vec::new(), unknown: Vec::new() };
    let mut two_sided: Vec<(usize, [usize; 2])> = Vec::new();
    for edge in 0..topology.edge_count() {
        let faces = topology.edge_faces(edge);
        match (faces.as_slice(), limit) {
            (&[a, b], Some(_)) => two_sided.push((edge, [a, b])),
            // Three or more faces along one edge have no one angle; the first stands for them all.
            (&[first, ref rest @ ..], None) => links.pairs.extend(rest.iter().map(|f| [first, *f])),
            (&[first, ref rest @ ..], Some(_)) => links.unknown.extend(rest.iter().map(|f| ([first, *f], vec![edge]))),
            ([], _) => {}
        }
    }
    let Some(limit) = limit else { return Ok(links) };
    for some in two_sided.chunks(EDGES_AT_ONCE) {
        let edges: Vec<usize> = some.iter().map(|(edge, _)| *edge).collect();
        let report = crate::kernel::seam_diagnostics(&body.body, &edges, crate::kernel::DEFAULT_SAMPLES, Default::default())?;
        let angles: BTreeMap<usize, f64> = report.seams.iter().map(|seam| (seam.edge, seam.normal_angle_deg.value)).collect();
        for (edge, pair) in some {
            match angles.get(edge) {
                Some(angle) if *angle <= limit => links.pairs.push(*pair),
                Some(angle) if angle.is_finite() => {}
                _ => links.unknown.push((*pair, vec![*edge])),
            }
        }
    }
    Ok(links)
}

/// The edges that meet at a corner. With a limit, only those that turn by no more than it there.
/// A seam, the line where a round face closes on itself, is no edge anyone sees and is left out.
fn edge_links(body: &ModelBody, limit: Option<f64>) -> Links {
    let topology = body.body.topology();
    let mut links = Links { pairs: Vec::new(), unknown: Vec::new() };
    // Each corner's edges, with whether the corner is the edge's end.
    let mut corners: BTreeMap<u32, Vec<(usize, bool)>> = BTreeMap::new();
    for edge in 0..topology.edge_count() {
        if topology.edge_face_pair(edge).is_some_and(|[a, b]| a == b) {
            continue;
        }
        if let Some([start, end]) = topology.edge_vertices(edge) {
            corners.entry(start).or_default().push((edge, false));
            corners.entry(end).or_default().push((edge, true));
        }
    }
    let query = Query::of(&body.body);
    for edges in corners.values() {
        // The way each edge leaves the corner; only a limit needs it.
        let ways: Vec<(usize, Option<[f64; 3]>)> =
            edges.iter().map(|(edge, at_end)| (*edge, limit.and_then(|_| leaves(&query, *edge, *at_end)))).collect();
        for (i, (a, from)) in ways.iter().enumerate() {
            for (b, to) in ways.iter().skip(i + 1).filter(|(b, _)| b != a) {
                let Some(limit) = limit else {
                    links.pairs.push([*a, *b]);
                    continue;
                };
                // Coming along one edge, how far to turn to go on along the other.
                let turn = from.zip(*to).and_then(|(from, to)| angle_between(scaled(from, -1.0), to, EFF_ZERO_SQ));
                match turn.map(f64::to_degrees) {
                    Some(turn) if turn <= limit => links.pairs.push([*a, *b]),
                    Some(turn) if turn.is_finite() => {}
                    _ => links.unknown.push(([*a, *b], vec![*a, *b])),
                }
            }
        }
    }
    links
}

/// The direction edge `edge` leaves its start, or its end, along its exact curve.
fn leaves(query: &Query<'_>, edge: usize, at_end: bool) -> Option<[f64; 3]> {
    let [t0, t1] = query.edge_interval(edge)?;
    let (_, along) = query.edge_at(edge, if at_end { t1 } else { t0 })?;
    let along: [f64; 3] = along.into();
    Some(if at_end { scaled(along, -1.0) } else { along })
}
