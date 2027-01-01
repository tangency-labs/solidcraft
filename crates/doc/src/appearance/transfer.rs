//! Copy appearances once, from exact feature history. The copies are ordinary face
//! assignments, so repainting or clearing one later works like any other face edit.
//!
//! What a feature gives the faces it made ([`super::Appearances::features`]) is not copied: it
//! follows those faces by itself, into pieces, copies and other bodies, and the new faces of a
//! later feature are that feature's.

use std::collections::{HashMap, HashSet};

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
    fn new(doc: &Document, body: &'a ModelBody, target: Option<&str>) -> Self {
        // The target already follows its body appearance. Freezing that fallback into a
        // face assignment would stop a later repaint of the body reaching these faces.
        // Leave physical material defaults out of the copied paint as well.
        let whole = if Some(body.definition_name()) == target {
            None
        } else {
            let look = doc.appearances.bodies.get(body.definition_name()).or_else(|| doc.appearances.components.get(&doc.model_body_component(body)));
            Document::display_look_with_look(body, look.cloned())
        };
        Self { body, faces: doc.face_colors_besides_features(body).into_iter().collect(), whole, picked: Vec::new() }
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
            let look = Source::new(doc, source, Some(target)).face(face)?.clone();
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
    fn surface_blend(&self) -> bool {
        matches!(self.origin.feature.kind, FeatureKind::SurfaceFillet { .. } | FeatureKind::SurfaceChamfer { .. })
    }

    fn colors(&self, lineage: &Lineage, depth: usize, compare_seam: bool) -> Vec<Option<Look>> {
        // Intermediate bodies (for example a cut before separation into lumps)
        // have a history of their own. Never follow unbounded chains.
        if depth > 32 {
            return Vec::new();
        }
        let mut sources = HashMap::new();
        let mut stages = HashMap::new();
        let mut finishes = HashMap::new();
        for (i, operand) in lineage.operands.iter().enumerate() {
            let body = match operand.as_ref() {
                Operand::Body(body) | Operand::Copy { body, .. } | Operand::Inner(body) | Operand::Grown { body: Some(body), .. } => {
                    self.origin.before.body(body)
                }
                Operand::Historical(body) => Some(body.as_ref()),
                Operand::Stage(stage) => {
                    stages.insert(i, self.colors(&stage.lineage, depth + 1, compare_seam));
                    // Compare the actual finishes, including the target body fallback.
                    // Never bake that fallback into the two surviving faces.
                    if depth == 0 && self.surface_blend() {
                        finishes.insert(i, self.colors(&stage.lineage, depth + 1, true));
                    }
                    None
                }
                _ => None,
            };
            if let Some(body) = body {
                let mut source = Source::new(self.doc, body, (!compare_seam).then_some(self.target));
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
                    // Separate copies inherit their body look independently. Baking
                    // that fallback into every face would prevent a later repaint.
                    if matches!(op, Operand::Copy { .. })
                        && matches!(self.origin.feature.kind, FeatureKind::Pattern { .. } | FeatureKind::Move { .. })
                    {
                        return source.faces.get(&face);
                    }
                    // A face on the same body keeps its assignment. A new split piece
                    // needs a copy of explicit face paint, but follows its own body look.
                    let seam = depth > 0 && self.surface_blend();
                    if !seam && matches!(op, Operand::Body(_) | Operand::Historical(_)) && source.body.definition_name() == self.output {
                        return None;
                    }
                    source.face(face)
                }
            },
            FaceOrigin::Offset { operand, face } => sources.get(&operand)?.face(face),
            FaceOrigin::Edge { operand, edge } => {
                // A surface round or bevel replaces the seam of an intermediate
                // sewn sheet. Its adjacent faces already refer to the two inputs.
                if self.surface_blend()
                    && let Some(colors) = finishes.get(&operand)
                {
                    let Operand::Stage(stage) = lineage.operands.get(operand)?.as_ref() else { return None };
                    let topology = stage.body.body.topology();
                    let uses = topology.edge_uses(edge)?;
                    let mut sides = uses.map(|u| colors.get(u.face as usize)?.as_ref());
                    let first = sides.next()??;
                    let second = sides.next()??;
                    return (first == second && sides.all(|side| side == Some(first))).then_some(first);
                }
                sources.get(&operand)?.edge(edge)
            }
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

/// A flange is named after the rim it stands on. Its finish comes from the
/// two panel caps instead. Bend direction determines which side is outside.
fn flange_colors(doc: &Document, origin: &NamingOrigin, result: &ModelState, body: &ModelBody) -> Option<Vec<Option<Look>>> {
    use crate::sheet_surface_convert::{PanelMade, SheetPart};
    let before = origin.before.surface_sheets.iter().find(|s| s.body == body.name)?;
    let sheet = result.surface_sheets.iter().find(|s| s.body == body.name)?;
    let source = origin.before.body(&body.name)?;
    let paint: HashMap<_, _> = doc.face_colors_besides_features(source).into_iter().collect();
    if paint.is_empty() || sheet.parts.len() != body.body.face_count() || before.parts.len() != source.body.face_count() {
        return None;
    }
    // A divided cap only supplies a finish if all its pieces agree.
    let mut caps = HashMap::new();
    for (i, part) in before.parts.iter().enumerate() {
        if let Some(SheetPart::Cap { panel, surface }) = part.as_ref().map(|p| &p.part) {
            let look = paint.get(&i);
            caps.entry((panel.as_str(), *surface))
                .and_modify(|old| {
                    if *old != look {
                        *old = None;
                    }
                })
                .or_insert(look);
        }
    }
    let parents: HashMap<_, _> = sheet
        .sheet
        .joints
        .iter()
        .filter_map(|joint| {
            let solidcraft_feature_sheet_metal::JointKind::Bend(bend) = &joint.kind else { return None };
            let parent = sheet.sheet.panels.get(joint.a.panel)?.name.as_str();
            let child = sheet.sheet.panels.get(joint.b.panel)?.name.as_str();
            Some((child, (parent, bend.toward_material)))
        })
        .collect();
    let made: HashSet<_> = sheet
        .recipes
        .iter()
        .filter_map(|(name, recipe)| matches!(recipe, PanelMade::Bend { feature, .. } if *feature == origin.feature.id).then_some(name.as_str()))
        .collect();
    Some(
        sheet
            .parts
            .iter()
            .map(|part| {
                let (panel, side) = match &part.as_ref()?.part {
                    SheetPart::Cap { panel, surface } => (panel.as_str(), *surface),
                    SheetPart::Bend { panel, outer } => (panel.as_str(), *outer == parents.get(panel.as_str())?.1),
                    _ => return None,
                };
                if !made.contains(panel) {
                    return None;
                }
                // A chain of bends made by this one command can share the same parent cap.
                let mut at = panel;
                for _ in 0..made.len() {
                    at = parents.get(at)?.0;
                    if !made.contains(at) {
                        return caps.get(&(at, side))?.cloned();
                    }
                }
                None
            })
            .collect(),
    )
}

/// The looks given to faces by hand in a model, by face name. A feature that copies such a face, or
/// moves it to another body, takes the look along as one given by hand: the look of the feature
/// that made the face then covers neither or both.
pub struct HandLooks(HashMap<String, Option<Look>>);

impl HandLooks {
    pub fn of(doc: &Document, state: &ModelState) -> Self {
        let painted: HashSet<&str> = doc.appearances.faces.iter().filter(|f| !f.name_only).map(|f| f.body.as_str()).collect();
        let mut looks = HashMap::new();
        for body in state.bodies.iter().filter(|b| painted.contains(b.definition_name())) {
            let by_hand: HashMap<_, _> = doc.hand_face_colors(body).into_iter().collect();
            let names = crate::naming::names(body);
            for (i, name) in names.faces.iter().enumerate().filter(|(i, _)| names.verified(*i)) {
                let look = by_hand.get(&i);
                for key in Self::keys(name) {
                    // A name stands for a look only where every face that has it shows that look.
                    let agree = |held: &mut Option<Look>| {
                        if held.as_ref() != look {
                            *held = None;
                        }
                    };
                    looks.entry(key.to_string()).and_modify(agree).or_insert_with(|| look.cloned());
                }
            }
        }
        Self(looks)
    }

    /// A face by its own name, then, unless Split Face made it a face of its own, as part of the
    /// face it was cut from.
    fn keys(name: &str) -> impl Iterator<Item = &str> {
        let whole = crate::naming::strip_piece(name);
        std::iter::once(name).chain((whole != name && !crate::naming::names_split_piece(name)).then_some(whole))
    }

    /// Whether the face now named `name` had `look` by hand, or is a copy of one that had.
    pub fn gave(&self, name: &str, look: &Look) -> bool {
        fn seed(name: &str) -> Option<&str> {
            crate::history_names::newest_instance(name).map(|(seed, _)| seed)
        }
        let held = || Self::keys(name).flat_map(|key| [Some(key), seed(key)]).flatten().find_map(|key| self.0.get(key));
        !self.0.is_empty() && held().is_some_and(|held| held.as_ref() == Some(look))
    }
}

impl Document {
    /// A pattern rebuilt by Edit Feature can come from the evaluation cache.
    /// The cache keeps exact names but drops the live lineage. Strip just this
    /// instance's suffix so a painted copy can itself serve as the seed.
    pub fn pattern_face_colors(&self, seed: &ModelBody, copy: &ModelBody, feature: u64) -> Vec<(usize, Look)> {
        let paint: HashMap<_, _> = self.face_colors_besides_features(seed).into_iter().collect();
        if paint.is_empty() || copy.feature != feature {
            return Vec::new();
        }
        let names = crate::naming::names(seed);
        let lookup = crate::name_lookup::FaceNameLookup::new(&names);
        let copied = crate::naming::names(copy);
        let prefix = format!("@F{feature}.");
        let existing: HashSet<_> = self.own_face_colors(copy).into_iter().map(|(i, _)| i).collect();
        copied
            .faces
            .iter()
            .enumerate()
            .filter_map(|(i, name)| {
                if existing.contains(&i) || !copied.verified(i) {
                    return None;
                }
                let (base, instance) = name.rsplit_once(&prefix)?;
                instance.parse::<usize>().ok()?;
                let matches = lookup.matching_faces(base, seed.body.face_count());
                let &[source] = matches.as_slice() else { return None };
                names.verified(source).then_some((i, paint.get(&source)?.clone()))
            })
            .collect()
    }

    /// An unstitched face can return to its old body under its original name.
    /// Drop only dormant paint on these exact faces before copying their current
    /// finish. This also honours a deliberate clear while the face was detached.
    pub fn forget_returned_face_paint(&mut self, state: &ModelState, feature: u64) {
        for body in &state.bodies {
            let Some(origin) = body.names.origin.as_deref().filter(|o| o.feature.id == feature) else { continue };
            let Some(previous) = origin.before.body(&body.name) else { continue };
            let Some(lineage) = body.names.lineage.as_deref() else { continue };
            let old = crate::naming::face_names(previous);
            let kept: HashSet<_> = old.iter().collect();
            let names = crate::naming::names(body);
            let mut returned = HashSet::new();
            for (i, face) in lineage.history.faces.iter().enumerate() {
                let [FaceOrigin::Face { operand, .. }] = face.origins.as_slice() else { continue };
                if matches!(lineage.operands.get(*operand).map(|op| op.as_ref()), Some(Operand::Body(from)) if *from != body.name)
                    && names.verified(i)
                    && let Some(name) = names.faces.get(i)
                    && !kept.contains(name)
                {
                    returned.insert(name);
                }
            }
            self.appearances
                .faces
                .retain(|f| f.strict_name || f.body != body.definition_name() || !f.name.as_ref().is_some_and(|name| returned.contains(name)));
        }
    }

    /// Whether a command can carry a design appearance or imported colour.
    pub fn has_transferable_appearance(&self, state: &ModelState) -> bool {
        !self.appearances.is_empty() || state.bodies.iter().any(|b| b.imported.is_some() || b.body.paint().is_some() || b.body.color().is_some())
    }

    /// New faces with a single source appearance, excluding existing face assignments.
    pub fn transferred_face_colors(&self, body: &ModelBody, feature: u64, result: &ModelState) -> Vec<(usize, Look)> {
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
        let mut colors = if matches!(origin.feature.kind, FeatureKind::SheetFlange { .. }) {
            flange_colors(self, origin, result, body).unwrap_or_default()
        } else {
            transfer.colors(lineage, 0, false)
        };
        if colors.iter().all(Option::is_none) {
            return Vec::new();
        }
        for (index, _) in self.own_face_colors(body) {
            if let Some(slot) = colors.get_mut(index) {
                *slot = None;
            }
        }
        colors.into_iter().enumerate().filter_map(|(i, look)| Some((i, look?))).collect()
    }
}
