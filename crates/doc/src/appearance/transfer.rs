//! Copy appearances once, from exact feature history. The copies are ordinary face
//! assignments, so repainting or clearing one later works like any other face edit.

use std::collections::HashMap;

use solidcraft_kernel::history::FaceOrigin;

use super::Look;
use crate::lineage::{Lineage, Operand};
use crate::naming::NamingOrigin;
use crate::{Document, FeatureKind, ModelBody, ModelState, ProfileSel};

/// No colour is preferable to picking the first of several incompatible sources.
fn agreed<'a>(mut looks: impl Iterator<Item = &'a Look>) -> Option<&'a Look> {
    let first = looks.next()?;
    looks.all(|look| look == first).then_some(first)
}

struct Source<'a> {
    body: &'a ModelBody,
    faces: HashMap<usize, Look>,
    whole: Option<Look>,
    picked: Vec<usize>,
}

impl<'a> Source<'a> {
    fn new(doc: &Document, body: &'a ModelBody, target: &str) -> Self {
        // The target already follows its body appearance. Freezing that fallback into a
        // face assignment would stop a later repaint of the body reaching these faces.
        // Leave physical material defaults out of the copied paint as well.
        let whole = if body.definition_name() == target {
            None
        } else {
            let look = doc.appearances.bodies.get(body.definition_name()).or_else(|| doc.appearances.components.get(&doc.model_body_component(body)));
            Document::display_look_with_look(body, look.cloned())
        };
        Self { body, faces: doc.face_colors(body).into_iter().collect(), whole, picked: Vec::new() }
    }

    fn face(&self, face: usize) -> Option<&Look> {
        self.faces.get(&face).or(self.whole.as_ref())
    }

    /// The one painted side of an edge wins over the body's general appearance.
    fn edge(&self, edge: usize) -> Option<&Look> {
        let topology = self.body.body.topology();
        let uses = topology.edge_uses(edge)?;
        let adjacent = uses.map(|u| u.face as usize).collect::<Vec<_>>();
        let by_face = adjacent.iter().any(|i| self.picked.contains(i));
        agreed(adjacent.iter().filter(|i| !by_face || self.picked.contains(i)).filter_map(|i| self.faces.get(i)))
    }
}

/// A face used as a profile is projected into a sketch. Extrude stores its link
/// IDs, while Revolve, Sweep and Loft store a point in the projected region.
/// Accept a point only when every curve comes from one automatic face link.
fn profile_look(doc: &Document, origin: &NamingOrigin, target: &str) -> Option<Look> {
    let mut result = None;
    for (id, sel) in origin.feature.kind.profile_sels() {
        let sketch = &origin.before.sketch(id)?.sketch;
        let links = match sel {
            ProfileSel::LinkedFaces { links } => links.as_slice(),
            ProfileSel::Points { .. } => {
                let id = sketch.curves.first()?.link.as_ref()?;
                if !sketch.curves.iter().all(|c| c.link.as_ref() == Some(id)) {
                    return None;
                }
                std::slice::from_ref(id)
            }
            _ => return None,
        };
        for id in links {
            let link = sketch.links.iter().find(|l| &l.id == id && l.auto_face && !l.lost)?;
            let solidcraft_sketch::LinkSource::Face { body, .. } = &link.source else { return None };
            let source = origin.before.body(body)?;
            let names = crate::naming::names(source);
            let lookup = crate::name_lookup::FaceNameLookup::new(&names);
            let faces = lookup.matching_faces(link.face_name.as_deref()?, source.body.face_count());
            let &[face] = faces.as_slice() else { return None };
            if !names.verified(face) {
                return None;
            }
            let look = Source::new(doc, source, target).face(face)?.clone();
            if result.as_ref().is_some_and(|previous| previous != &look) {
                return None;
            }
            result = Some(look);
        }
    }
    result
}

struct Transfer<'a> {
    doc: &'a Document,
    origin: &'a NamingOrigin,
    target: &'a str,
    output: &'a str,
    profile: Option<Look>,
}

impl Transfer<'_> {
    fn colors(&self, lineage: &Lineage, depth: usize) -> Vec<Option<Look>> {
        // Intermediate bodies (for example a cut before separation into lumps)
        // have a history of their own. Never follow unbounded chains.
        if depth > 32 {
            return Vec::new();
        }
        let mut sources = HashMap::new();
        let mut stages = HashMap::new();
        for (i, operand) in lineage.operands.iter().enumerate() {
            let body = match operand.as_ref() {
                Operand::Body(body) | Operand::Copy { body, .. } | Operand::Inner(body) | Operand::Grown { body: Some(body), .. } => {
                    self.origin.before.body(body)
                }
                Operand::Historical(body) => Some(body.as_ref()),
                Operand::Stage(stage) => {
                    stages.insert(i, self.colors(&stage.lineage, depth + 1));
                    None
                }
                _ => None,
            };
            if let Some(body) = body {
                let mut source = Source::new(self.doc, body, self.target);
                if let FeatureKind::Fillet { faces, .. } = &self.origin.feature.kind
                    && !source.faces.is_empty()
                {
                    source.picked = faces.iter().filter_map(|p| super::one_face_at(body, p.0).ok()).collect();
                }
                sources.insert(i, source);
            }
        }
        let color = |from: &FaceOrigin| match *from {
            FaceOrigin::Face { operand, face } => match lineage.operands.get(operand)?.as_ref() {
                Operand::Stage(_) => stages.get(&operand)?.get(face)?.as_ref(),
                Operand::Made(_) => self.profile.as_ref(),
                Operand::Grown { faces, .. } => {
                    let grown = faces.get(face)?.as_ref()?;
                    let source = sources.get(&operand)?;
                    agreed(grown.on.iter().chain(&grown.across).filter_map(|i| source.faces.get(i)))
                }
                op => {
                    let source = sources.get(&operand)?;
                    // A face on the same body keeps its assignment. A new split piece
                    // needs a copy of explicit face paint, but follows its own body look.
                    if matches!(op, Operand::Body(_) | Operand::Historical(_)) && source.body.definition_name() == self.output {
                        return None;
                    }
                    source.face(face)
                }
            },
            FaceOrigin::Offset { operand, face } => sources.get(&operand)?.face(face),
            FaceOrigin::Edge { operand, edge } => sources.get(&operand)?.edge(edge),
            FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. } => self.profile.as_ref(),
        };
        lineage
            .history
            .faces
            .iter()
            .map(|face| {
                let mut origins = face.origins.iter();
                let first = color(origins.next()?)?;
                origins.all(|o| color(o) == Some(first)).then(|| first.clone())
            })
            .collect()
    }
}

impl Document {
    /// Whether a command can carry a design appearance or imported colour.
    pub fn has_transferable_appearance(&self, state: &ModelState) -> bool {
        !self.appearances.is_empty() || state.bodies.iter().any(|b| b.imported.is_some() || b.body.paint().is_some() || b.body.color().is_some())
    }

    /// New faces with a single source appearance, excluding existing face assignments.
    pub fn transferred_face_colors(&self, body: &ModelBody, feature: u64) -> Vec<(usize, Look)> {
        let Some(origin) = body.names.origin.as_deref().filter(|o| o.feature.id == feature) else { return Vec::new() };
        let Some(lineage) = body.names.lineage.as_deref() else { return Vec::new() };
        if body.body.is_mesh() || lineage.history.faces.len() != body.body.face_count() {
            return Vec::new();
        }
        if !self.has_transferable_appearance(&origin.before) {
            return Vec::new();
        }
        let output = body.definition_name();
        let target = match &origin.feature.kind {
            FeatureKind::Combine { target, .. } => target.0.as_str(),
            _ => body.split_from.as_deref().unwrap_or(output),
        };
        let transfer = Transfer { doc: self, origin, target, output, profile: profile_look(self, origin, target) };
        let mut colors = transfer.colors(lineage, 0);
        if colors.iter().all(Option::is_none) {
            return Vec::new();
        }
        for (index, _) in self.authored_face_colors(body) {
            if let Some(slot) = colors.get_mut(index) {
                *slot = None;
            }
        }
        colors.into_iter().enumerate().filter_map(|(i, look)| Some((i, look?))).collect()
    }
}
