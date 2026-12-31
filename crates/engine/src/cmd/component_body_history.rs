//! The history of a body, for Create Components from Bodies with `history` (#37135): the features
//! that built it, moved into its component as Move Features to Component moves them.
//!
//! Only what the body has to itself goes along. A feature that also builds or changes a body that
//! stays outside keeps the whole history where it is. A sketch, or a construction plane, axis or
//! point, goes with the features that use it when nothing else does, and else stays.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;
use solidcraft_doc::{AxisRef, Document, Feature, FeatureKind, ModelState};
use solidcraft_sketch::LinkSource;

use super::super::component_link::touched;
use super::move_features::move_features;
use crate::{EngineError, Session};

/// What each feature of a design built and what it uses, read once for all the bodies asked about.
pub(super) struct Histories {
    /// In timeline order, the bodies each feature made, changed, moved or used up.
    steps: Vec<(u64, BTreeSet<String>)>,
    /// The sketches and features each feature is built from.
    uses: BTreeMap<u64, BTreeSet<u64>>,
    /// The bodies the design has at the end.
    bodies: BTreeSet<String>,
}

/// The sketches and features `f` is built from.
fn used_by(doc: &Document, f: &Feature) -> BTreeSet<u64> {
    let mut used: BTreeSet<u64> = f.kind.referenced_features().into_iter().collect();
    let names = f.kind.referenced_feature_names();
    if !names.is_empty() {
        used.extend(doc.features.iter().filter(|x| names.contains(&x.name)).map(|x| x.id));
    }
    // A revolve's axis can be a line of a sketch it is not built from.
    if let Some(AxisRef::SketchLine { sketch: Some(sketch), .. }) = f.kind.turning_axis() {
        used.insert(*sketch);
    }
    if let FeatureKind::Sketch { sketch, .. } = &f.kind {
        used.extend(sketch.links.iter().filter_map(|link| match &link.source {
            LinkSource::SketchCurve { sketch, .. } | LinkSource::SketchPoint { sketch, .. } => Some(*sketch),
            LinkSource::ConstructionPoint { feature } | LinkSource::ConstructionAxis { feature } | LinkSource::ConstructionPlane { feature } => {
                Some(*feature)
            }
            _ => None,
        }));
    }
    used.remove(&f.id);
    used
}

impl Histories {
    pub(super) fn of(s: &Session) -> Self {
        let empty = ModelState::default();
        let mut before: &ModelState = &empty;
        let mut steps = Vec::new();
        for f in &s.doc.features {
            let Some(r) = s.model.result(f.id) else { continue };
            steps.push((f.id, touched(&s.doc, before, &r.state)));
            before = &r.state;
        }
        let uses = s.doc.features.iter().map(|f| (f.id, used_by(&s.doc, f))).collect();
        let bodies = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        Histories { steps, uses, bodies }
    }

    /// The features that built `body`, with the sketches and construction geometry only they use,
    /// or why they can't go with it.
    fn history(&self, doc: &Document, body: &str) -> Result<BTreeSet<u64>, String> {
        let name = |id: u64| doc.feature(id).map_or("a feature", |f| f.name.as_str());
        let mut wanted = BTreeSet::from([body.to_string()]);
        let mut going = BTreeSet::new();
        for (id, bodies) in self.steps.iter().rev().filter(|(_, bodies)| !bodies.is_empty()) {
            if bodies.is_disjoint(&wanted) {
                continue;
            }
            if let Some(other) = bodies.iter().find(|b| *b != body && self.bodies.contains(*b)) {
                return Err(format!("{} also builds or changes {other}", name(*id)));
            }
            going.insert(*id);
            wanted.extend(bodies.iter().cloned());
        }
        let builds = going.clone();
        let mut next: Vec<u64> = going.iter().copied().collect();
        while let Some(id) = next.pop() {
            for used in self.uses.get(&id).into_iter().flatten() {
                let shapes = doc.feature(*used).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. }) || f.kind.is_construction());
                if shapes && going.insert(*used) {
                    next.push(*used);
                }
            }
        }
        // One that something left behind uses stays, and then so does what only it was built from.
        loop {
            let kept: BTreeSet<u64> = self
                .uses
                .iter()
                .filter(|(id, _)| !going.contains(id))
                .flat_map(|(_, used)| used)
                .filter(|id| !builds.contains(id))
                .copied()
                .collect();
            let was = going.len();
            going.retain(|id| !kept.contains(id));
            if going.len() == was {
                return Ok(going);
            }
        }
    }

    /// Moves the history of `body` into `component`, all of it or none: the names of what moved,
    /// in timeline order, or why nothing did.
    pub(super) fn move_along(&self, s: &mut Session, body: &str, component: u64) -> Result<Vec<String>, String> {
        let going = self.history(&s.doc, body)?;
        // What a link keeps up to date stays the linked file's.
        if let Some(f) = s.doc.features.iter().find(|f| going.contains(&f.id) && s.doc.links.contains_key(&f.component)) {
            return Err(format!("{} belongs to a linked component", f.name));
        }
        // A body without a look of its own keeps the one its component gave it.
        let look = s
            .model
            .state()
            .body(body)
            .filter(|_| !s.doc.appearances.bodies.contains_key(body))
            .and_then(|b| s.doc.appearances.components.get(&s.doc.model_body_component(b)).cloned());
        move_features(s, &json!({"features": going, "component": component})).map_err(|e| match e {
            EngineError::BadParams { msg, .. } => msg,
            other => other.to_string(),
        })?;
        if let Some(look) = look {
            s.doc_mut().appearances.bodies.insert(body.to_string(), look);
        }
        Ok(s.doc.features.iter().filter(|f| going.contains(&f.id)).map(|f| f.name.clone()).collect())
    }
}
