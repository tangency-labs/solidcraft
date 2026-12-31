//! Which faces and edges a step works on. A saved point alone doesn't tell: the name saved with it can
//! find a face the point is no longer on. So these are the answers of the functions the build itself asks.

use super::{ModelBody, ModelState, evaluation_values_for_state, merged_pieces_resolved, named_faces, resolve_saved_picks};
use crate::{Document, Feature, FeatureKind, Result};

/// A face or an edge that one pick of a step finds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepPick {
    /// Which pick: its place among the step's face points ([`FeatureKind::face_points`]), or among
    /// its edges.
    pub pick: usize,
    pub body: String,
    /// The face's or the edge's number on the body.
    pub index: usize,
}

impl StepPick {
    pub(super) fn new(pick: usize, body: &ModelBody, index: usize) -> Self {
        Self { pick, body: body.name.clone(), index }
    }
}

impl Document {
    /// The faces on the bodies of `before`, the state before step `f`, that the step's face points
    /// find by their names. A pick that stands for every piece of a split face has them all. A pick has none
    /// where the step doesn't go by its name: it has no name, only its place counts, or the step
    /// finds its face in a way of its own (Emboss, a hole's start).
    ///
    /// # Errors
    /// A name finds no face: the step fails, asking for that face to be picked again.
    pub fn faces_used(&self, before: &ModelState, f: &Feature) -> Result<Vec<StepPick>> {
        if f.face_names.iter().all(String::is_empty) {
            return Ok(Vec::new());
        }
        let at = self.feature_index(f.id).unwrap_or(self.features.len());
        let values = evaluation_values_for_state(self, at, before, &self.param_defs(), &self.driven_params()).0;
        let merged = merged_pieces_resolved(self, before, f);
        Ok(named_faces(self, &values, before, merged.as_ref().unwrap_or(f))?.map(|found| found.faces).unwrap_or_default())
    }

    /// The edges on the bodies of `before`, the state before step `f`, that a Fillet, Chamfer or
    /// Dogbone rounds or cuts for each of its picks, without those it goes on to by tangency. A pick that finds
    /// several pieces has them all, and one that finds nothing has none. Empty for other steps.
    ///
    /// # Errors
    /// The step names a body that is gone.
    pub fn edges_used(&self, before: &ModelState, f: &Feature) -> Result<Vec<StepPick>> {
        let merged = merged_pieces_resolved(self, before, f);
        let f = merged.as_ref().unwrap_or(f);
        let (FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. } | FeatureKind::Dogbone { edges, body, .. }) = &f.kind
        else {
            return Ok(Vec::new());
        };
        let mut used = Vec::new();
        for (body, points) in resolve_saved_picks(self, before, f, edges, body)?.1 {
            let Some(body) = before.bodies.get(body) else { continue };
            let reach = (body.body.size() * 1e-3).max(1e-3);
            for (pick, p) in points {
                used.extend(body.body.nearest_edge(p, reach)?.map(|(edge, _)| StepPick::new(pick, body, edge)));
            }
        }
        used.sort_by_key(|found| found.pick);
        Ok(used)
    }
}
