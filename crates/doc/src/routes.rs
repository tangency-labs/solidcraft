//! Saved cable routes: ordered anchors on parts, kept as the parts see them, with the bends
//! the cable may round past. The engine resolves them against the assembly's placements and
//! checks them along a motion; this crate holds only what a design saves.

use serde::{Deserialize, Serialize};
use solidcore_record::Vec3;

use crate::Document;

/// One anchor of a saved cable route: a point on a part, in that part's own frame.
///
/// The anchor keeps the exact placement it sits on — the occurrence path, one instance of
/// each, so two placed copies of one subassembly never stand for each other — and the
/// component that path's leaf is expected to place. A part deleted, suppressed, reparented
/// or replaced leaves the anchor broken, named by its index, until it is re-attached; the
/// route is never silently shortened or re-bound to another copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteAnchor {
    /// The occurrence path the point sits on, root to leaf, one instance of each. Empty: a
    /// point of the root itself.
    pub occurrence: Vec<u64>,
    /// The component the path's leaf is expected to place. A relink or a replacement that
    /// changes it breaks the anchor rather than moving the point.
    pub component: u64,
    /// The point in that component's own frame, in mm.
    pub point: Vec3,
    /// The bend radius this anchor's corner allows, in mm. `None`: the route's own, or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Whether the cable may round past this corner at its radius, instead of passing
    /// through it. Only a corner between two anchors can be true; the ends never are.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub round: bool,
    /// The linked sources the anchor was made against: for every link that keeps a
    /// component the occurrence path places, the link's component and the source
    /// fingerprint as the document last read it. A link gone, a fingerprint changed, or a
    /// link that did not keep the path then and does now breaks the anchor — the part under
    /// the point has been re-sourced, and re-attaching it accepts the new source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<RouteSource>,
}

/// One linked source an anchor was made against: the link's component and the fingerprint of
/// what it read. Equal content hashes equal, whatever file it came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteSource {
    /// The component the link belongs to (the linked subassembly, not the parts inside it).
    pub link: u64,
    /// The source fingerprint the link last read (`DesignLink::file_sha256`), `None` for a
    /// link whose source carried none.
    pub fingerprint: Option<String>,
}

/// A saved cable route: an ordered list of anchors on parts, with the bends the cable may
/// round past. `route.check` walks it along a motion and reports what the motion asks of it;
/// the viewport draws its centreline at the pose the world shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CableRoute {
    pub id: u64,
    pub name: String,
    pub anchors: Vec<RouteAnchor>,
    /// The cable's outside diameter, in mm. `None`: not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub od: Option<f64>,
}

impl Document {
    /// The linked sources an occurrence path is made against: for every link that keeps a
    /// component the path places — a linked component itself, or a part inside one — the
    /// link's component and the source fingerprint as this document last read it. An anchor
    /// made against these breaks when the document's set differs: a link gone, a source
    /// re-read, or a link that kept none of the path then and keeps some of it now.
    pub fn route_sources(&self, path: &[u64]) -> Vec<RouteSource> {
        let mut out: Vec<RouteSource> = Vec::new();
        for &occurrence in path {
            let Some(component) = self.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.component) else {
                continue; // A path that no longer resolves is the anchor's own break.
            };
            // The path may place the linked component itself, whose own link keeps it (its
            // tree lists only the parts inside it), or a part a link keeps.
            let link = if self.links.contains_key(&component) {
                component
            } else {
                let Some(link) = self.link_keeping_component(component) else { continue };
                link
            };
            if out.iter().any(|source| source.link == link) {
                continue;
            }
            let fingerprint = self.links.get(&link).and_then(|l| l.file_sha256.clone());
            out.push(RouteSource { link, fingerprint });
        }
        out
    }
}
