//! The curves a projected model edge was held in before. A curve holds at most
//! [`crate::MAX_SPLINE_POINTS`] points, so a long edge is held in pieces, cut where the
//! points run out and not at any corner of the model. When the edge moves, its pieces are laid out
//! anew ([`Sketch::update_link`]): others, or as many cut elsewhere, with ids of their own. What a
//! feature made from the old pieces it made from that edge, and it is named after their ids; so the
//! sketch says which curves took their place ([`Sketch::earlier_curves`]).

use std::collections::{BTreeMap, BTreeSet};

use super::{LinkKind, LinkSource};
use crate::model::Sketch;

/// Most earlier ids kept for one curve. A design gains some only where a sketch is edited after its
/// projection was laid out anew; past this the oldest are left out.
const MAX_EARLIER: usize = 1024;

impl Sketch {
    /// The curves of link `id`, then the earlier ones they took the place of, each with the name of
    /// the model edge it was projected from, where the link knows them. The curves of a link to one
    /// edge are all of that edge, whatever it is named. None for a section: its names are those of
    /// faces, and two curves with one name are not pieces of one curve there.
    pub fn curves_by_edge(&self, id: &str) -> Vec<(String, String)> {
        let Some(link) = self.link(id).filter(|l| l.kind != LinkKind::Intersect) else { return Vec::new() };
        let curves: Vec<&str> = self.link_curves(id).into_iter().filter_map(|c| self.curves.get(c)).map(|c| c.id.as_str()).collect();
        let edges: Vec<&str> = if matches!(link.source, LinkSource::Edge { .. }) {
            vec!["edge"; curves.len()]
        } else if link.kind == LinkKind::Project && link.curve_edges.len() == curves.len() {
            link.curve_edges.iter().map(String::as_str).collect()
        } else {
            return Vec::new();
        };
        let now = curves.iter().copied().zip(edges.iter().copied());
        let earlier = now.clone().flat_map(|(curve, edge)| self.earlier_curves.get(curve).into_iter().flatten().map(move |c| (c.as_str(), edge)));
        now.chain(earlier).map(|(curve, edge)| (curve.to_string(), edge.to_string())).collect()
    }

    /// Record which curves of link `id`, just read again, took the place of those it had `before`
    /// ([`Sketch::curves_by_edge`]). An exact edge name is that of one edge, so all the curves with
    /// it are pieces of that edge, before as now. The curves that are gone were cut from it at no
    /// place the model knows, so none of the new ones is one of them alone: each new one stands for
    /// all that are gone, or each that is left where there is no new one. The names `before` are
    /// those the edges have now: a caller that knows an edge was renamed gives its new names, one
    /// entry for each.
    pub fn note_earlier_curves(&mut self, id: &str, before: &[(String, String)]) {
        let here: BTreeSet<&str> = self.curves.iter().map(|c| c.id.as_str()).collect();
        let mut gone_from: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (curve, edge) in before.iter().filter(|(curve, edge)| !edge.is_empty() && !here.contains(curve.as_str())) {
            gone_from.entry(edge).or_default().push(curve);
        }
        if gone_from.is_empty() {
            return;
        }
        let had: BTreeSet<&str> = before.iter().map(|(curve, _)| curve.as_str()).collect();
        let mut now = self.curves_by_edge(id);
        now.retain(|(curve, _)| here.contains(curve.as_str()));
        let new_from: BTreeSet<&str> = now.iter().filter(|(curve, _)| !had.contains(curve.as_str())).map(|(_, edge)| edge.as_str()).collect();
        let mut earlier: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (curve, edge) in &now {
            let Some(gone) = gone_from.get(edge.as_str()) else { continue };
            if had.contains(curve.as_str()) && new_from.contains(edge.as_str()) {
                continue;
            }
            let known = self.earlier_curves.get(curve).into_iter().flatten().map(String::as_str);
            let mut seen = BTreeSet::new();
            let ids = gone.iter().copied().chain(known).filter(|e| !here.contains(e) && seen.insert(*e));
            earlier.insert(curve.clone(), ids.take(MAX_EARLIER).map(str::to_string).collect());
        }
        // Only the entries of the curves that are gone now. That of one deleted before stays: it says
        // that the curve left beside it is not the only one that took the place of theirs.
        for curve in gone_from.into_values().flatten() {
            self.earlier_curves.remove(curve);
        }
        self.earlier_curves.extend(earlier);
    }
}
