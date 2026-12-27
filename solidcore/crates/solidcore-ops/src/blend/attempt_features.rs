//! (not upstream) The geometry a blend is asked of, noted on its record in the log of the paths
//! blends try ([`crate::attempts`]): which surfaces meet at each edge, which edges are concave,
//! the edges' curves and lengths against the size, how the picked edges chain and what their
//! ends' vertices are. Read only when the log is on (feature `attempts`); never decides
//! anything.

use solidcore::sort::SliceSort as _;
use std::collections::BTreeMap;

use solidcore::blend::definition_check::surface_kind_name;
use solidcore::blend::fillet_solver::p5::is_concave_edge;
use solidcore::query::api_queries::curve_arc_length;
use solidcore::topology::{edge, vertex, EdgeId, VertexId};
use solidcore::{Brep, EntityRef, Kernel};

use super::{Blend, Corners, EdgeTurn, SetBack};
use crate::body::Body;
use crate::session::{measure_body_mapped, read_body};

/// `key=count` pairs of `counts`, by key.
fn tally(counts: &BTreeMap<String, usize>) -> String {
    counts
        .iter()
        .map(|(k, n)| format!("{k}:{n}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// The kind of edge `e`'s curve, as its debug form names it (`Line`, `Conic`, `BSpline`, ...).
fn curve_kind(b: &Brep, e: EdgeId) -> String {
    match edge::curve(b, e) {
        Ok(Some(c)) => {
            let d = format!("{:?}", c.kind());
            d.split(|ch: char| !ch.is_alphanumeric())
                .next()
                .unwrap_or("?")
                .to_owned()
        }
        _ => "none".to_owned(),
    }
}

/// The root of `i` in the union-find `p`.
fn root(p: &[usize], mut i: usize) -> usize {
    while let Some(&up) = p.get(i) {
        if up == i {
            break;
        }
        i = up;
    }
    i
}

/// The non-mutating features of the picked edges of `b`.
fn read_features(k: &mut Kernel, b: &Brep, picked: &[EdgeId]) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let mut pairs = BTreeMap::new();
    let mut curves = BTreeMap::new();
    let mut closed = 0usize;
    let mut min_len = f64::INFINITY;
    let mut max_len: f64 = 0.0;
    let mut ends: BTreeMap<VertexId, usize> = BTreeMap::new();
    for &e in picked {
        let mut kinds: Vec<&'static str> = edge::faces(b, e, None)
            .unwrap_or_default()
            .iter()
            .map(|&f| {
                b.face(f)
                    .ok()
                    .and_then(|face| face.surface.as_ref())
                    .map_or("none", surface_kind_name)
            })
            .collect();
        kinds.sort_erased();
        *pairs.entry(kinds.join("+")).or_insert(0) += 1;
        *curves.entry(curve_kind(b, e)).or_insert(0) += 1;
        if edge::is_closed(b, e).unwrap_or(false) {
            closed += 1;
        }
        if let (Ok(Some(c)), Ok(ivl)) = (edge::curve(b, e), edge::interval(b, e)) {
            if let Ok(len) = curve_arc_length(k, c, &ivl) {
                min_len = min_len.min(len);
                max_len = max_len.max(len);
            }
        }
        if let Ok((s, t)) = edge::start_end_vertices(b, e) {
            for v in [s, t].into_iter().flatten() {
                *ends.entry(v).or_insert(0) += 1;
            }
        }
    }
    out.push(("faces", tally(&pairs)));
    out.push(("curves", tally(&curves)));
    if closed > 0 {
        out.push(("closed_edges", closed.to_string()));
    }
    if min_len.is_finite() {
        out.push(("min_edge_len", format!("{min_len:.4}")));
        out.push(("max_edge_len", format!("{max_len:.4}")));
    }
    // each end vertex: its valence and how many picked edges end there
    let mut verts = BTreeMap::new();
    for (&v, &picked_here) in &ends {
        let valence = vertex::edges(b, v, None).map_or(0, |es| es.len());
        *verts
            .entry(format!("v{valence}p{picked_here}"))
            .or_insert(0) += 1;
    }
    out.push(("vertices", tally(&verts)));
    // chains: the picked edges joined through shared end vertices
    let mut parent: Vec<usize> = (0..picked.len()).collect();
    let vs: Vec<Vec<VertexId>> = picked
        .iter()
        .map(|&e| {
            edge::start_end_vertices(b, e)
                .map(|(s, t)| [s, t].into_iter().flatten().collect())
                .unwrap_or_default()
        })
        .collect();
    for i in 0..picked.len() {
        for j in 0..i {
            let meet = vs
                .get(i)
                .zip(vs.get(j))
                .is_some_and(|(a, c)| a.iter().any(|v| c.contains(v)));
            if meet {
                let (ri, rj) = (root(&parent, i), root(&parent, j));
                if let Some(slot) = parent.get_mut(ri) {
                    *slot = rj;
                }
            }
        }
    }
    let chains = (0..picked.len()).filter(|&i| root(&parent, i) == i).count();
    out.push(("chains", chains.to_string()));
    out.push(("body_faces", b.face_list().len().to_string()));
    out
}

/// Notes the features of the blend asked on `op`.
#[allow(clippy::too_many_arguments)]
pub(super) fn note_blend_features(
    op: &mut crate::attempts::Attempt,
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    sizes: &[f64],
    edge_turns: &[EdgeTurn],
    setbacks: &[SetBack],
    corners: Corners,
) {
    let size = sizes.iter().copied().fold(0.0_f64, f64::max);
    op.note("kind", &format_args!("{kind:?}"));
    op.note("edges", &edges.len());
    op.note("size", &size);
    if sizes.iter().any(|s| *s != size) {
        op.note("sizes_vary", &true);
    }
    if !edge_turns.is_empty() {
        let mut turns = BTreeMap::new();
        for t in edge_turns {
            *turns.entry(format!("{:?}", t.turn)).or_insert(0) += 1;
        }
        op.note("edge_turns", &tally(&turns));
    }
    if !setbacks.is_empty() {
        op.note("setbacks", &setbacks.len());
    }
    if corners != Corners::Filled {
        op.note("corners", &format_args!("{corners:?}"));
    }
    let picked: Option<Vec<EdgeId>> = read_body("attempt_features", body, |k, b| {
        let list: Vec<EdgeId> = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let picked: Option<Vec<EdgeId>> = edges.iter().map(|&i| list.get(i).copied()).collect();
        if let Some(p) = &picked {
            for (key, value) in read_features(k, b, p) {
                op.note(key, &value);
            }
        }
        Ok(picked)
    })
    .ok()
    .flatten();
    let Some(picked) = picked else { return };
    // concave or convex: the sector test takes the kernel's `&mut Brep`, so on a copy
    let concave: Option<(usize, usize)> =
        measure_body_mapped("attempt_features", body, |k, copy, map| {
            let mut back: BTreeMap<EdgeId, EdgeId> = BTreeMap::new();
            for &c in copy.edge_list() {
                if let Ok(Some(EntityRef::Edge(o))) = map.get_at(Some(EntityRef::Edge(c))) {
                    back.insert(o, c);
                }
            }
            let (mut cave, mut vex) = (0, 0);
            for e in &picked {
                match back.get(e).map(|&c| is_concave_edge(k, copy, c)) {
                    Some(Ok(true)) => cave += 1,
                    Some(Ok(false)) => vex += 1,
                    _ => {}
                }
            }
            Ok(Some((cave, vex)))
        })
        .ok()
        .flatten();
    if let Some((cave, vex)) = concave {
        op.note("concave", &cave);
        op.note("convex", &vex);
    }
}
