//! The curves a projected model edge was held in before. A curve holds at most
//! [`crate::MAX_SPLINE_POINTS`] points, so a long edge is held in pieces, cut where the
//! points run out and not at any corner of the model. When the edge moves, its pieces are laid out
//! anew ([`Sketch::update_link`]): others, or as many cut elsewhere, with ids of their own. What a
//! feature made from the old pieces it made from that edge, and it is named after their ids; so the
//! link says which curves took their place ([`crate::Link::earlier_curves`]).

use std::collections::{BTreeMap, BTreeSet};

use super::LinkKind;
use crate::model::Sketch;

/// Most earlier ids kept for one curve. A design gains some only where a sketch is edited after its
/// projection was laid out anew; past this the oldest are left out.
const MAX_EARLIER: usize = 1024;

impl Sketch {
    /// The ids of the curves that the model edge of projected curve `id` was held in before (see
    /// [`crate::Link::earlier_curves`]).
    pub fn earlier_curves(&self, id: &str) -> &[String] {
        self.links.iter().find_map(|l| l.earlier_curves.get(id)).map(Vec::as_slice).unwrap_or_default()
    }

    /// Whether `id` is the id of a curve another took the place of ([`Sketch::earlier_curves`]),
    /// and of no curve the sketch has.
    pub fn is_earlier_curve(&self, id: &str) -> bool {
        self.links.iter().flat_map(|l| l.earlier_curves.values()).flatten().any(|earlier| earlier == id) && self.curve_index(id).is_none()
    }

    /// The curves of link `id`, and the earlier ones they took the place of, each with the name of the
    /// model edge it was projected from, where the link knows them. None for a section: its names are those of faces, and two curves with
    /// one name are not pieces of one curve there.
    pub fn curves_by_edge(&self, id: &str) -> Vec<(String, String)> {
        let Some(link) = self.link(id).filter(|l| l.kind == LinkKind::Project) else { return Vec::new() };
        let curves = self.link_curves(id);
        if link.curve_edges.len() != curves.len() {
            return Vec::new();
        }
        let mut by_edge = Vec::with_capacity(curves.len());
        for (curve, edge) in curves.iter().filter_map(|c| self.curves.get(*c)).zip(&link.curve_edges) {
            let earlier = link.earlier_curves.get(&curve.id).into_iter().flatten();
            by_edge.extend(std::iter::once(&curve.id).chain(earlier).map(|c| (c.clone(), edge.clone())));
        }
        by_edge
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
        let Some(link) = self.link(id) else { return };
        let gone = before.iter().filter(|(curve, edge)| !edge.is_empty() && !here.contains(curve.as_str()));
        if link.earlier_curves.is_empty() && gone.clone().next().is_none() {
            return;
        }
        let mut gone_from: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (curve, edge) in gone {
            gone_from.entry(edge).or_default().push(curve);
        }
        let had: BTreeSet<&str> = before.iter().map(|(curve, _)| curve.as_str()).collect();
        let now = self.curves_by_edge(id);
        let mut new_from: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, edge) in now.iter().filter(|(curve, _)| !had.contains(curve.as_str())) {
            *new_from.entry(edge).or_default() += 1;
        }
        let edge_of: BTreeMap<&str, &str> = now.iter().map(|(curve, edge)| (curve.as_str(), edge.as_str())).collect();
        let mut earlier: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for curve in self.link_curves(id).into_iter().filter_map(|c| self.curves.get(c)).map(|c| c.id.as_str()) {
            let mut ids: Vec<&str> = Vec::new();
            let edge = edge_of.get(curve).copied().unwrap_or_default();
            if let Some(gone) = gone_from.get(edge).filter(|_| !had.contains(curve) || !new_from.contains_key(edge)) {
                ids.extend(gone);
            }
            ids.extend(link.earlier_curves.get(curve).into_iter().flatten().map(String::as_str));
            let mut seen = BTreeSet::new();
            ids.retain(|e| !here.contains(e) && seen.insert(*e));
            ids.truncate(MAX_EARLIER);
            if !ids.is_empty() {
                earlier.insert(curve.to_string(), ids.into_iter().map(str::to_string).collect());
            }
        }
        if let Some(link) = self.links.iter_mut().find(|l| l.id == id) {
            link.earlier_curves = earlier;
        }
    }
}
