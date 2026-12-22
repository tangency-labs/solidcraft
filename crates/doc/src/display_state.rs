use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::appearance::Look;
use crate::display_opacity::OPAQUE;
use crate::{BodyId, Document, FeatureBodyReference, ModelState, Visibility};

/// A saved view of the design, independent of geometry, locks and the camera.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DisplayState {
    visibility: Visibility,
    hidden: Vec<FeatureBodyReference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    opacity: Vec<(FeatureBodyReference, u8)>,
    looks: Vec<(BodyId, Option<Look>)>,
}

impl DisplayState {
    pub fn capture(doc: &Document, state: &ModelState, visibility: &Visibility) -> Self {
        let body_ids: BTreeMap<_, _> = state.bodies.iter().filter(|body| body.id.feature != 0).map(|body| (body.name.as_str(), body.id)).collect();
        let mut saved = visibility.clone();
        let frames = doc.body_frames_with_source(state);
        let placed: BTreeMap<_, _> = frames.iter().map(|(name, source, _, path, _)| (name.as_str(), (source.as_str(), path))).collect();
        let reference = |name: &str| {
            if let Some((source, path)) = placed.get(name)
                && let Some(&id) = body_ids.get(source)
            {
                return Some(FeatureBodyReference { id, occurrence: (*path).clone() });
            }
            body_ids.get(name).map(|&id| FeatureBodyReference { id, occurrence: Vec::new() })
        };
        let hidden = std::mem::take(&mut saved.hidden_bodies).iter().filter_map(|name| reference(name)).collect();
        let opacity = visibility.opacity.bodies().iter().filter_map(|(name, &percent)| Some((reference(name)?, percent))).collect();
        if !visibility.opacity.bodies().is_empty() {
            let saved_opacity = Arc::make_mut(&mut saved.opacity);
            for name in visibility.opacity.bodies().keys() {
                saved_opacity.set_body(name, OPAQUE);
            }
        }
        saved.locked_bodies.clear();
        saved.before_isolate = None;
        let looks = body_ids.into_iter().map(|(name, id)| (id, doc.appearances.bodies.get(name).cloned())).collect();
        Self { visibility: saved, hidden, opacity, looks }
    }

    pub fn resolve(&self, doc: &Document, state: &ModelState, current: &Visibility) -> (Visibility, BTreeMap<String, Look>) {
        let mut visibility = self.visibility.clone();
        visibility.locked_bodies.clone_from(&current.locked_bodies);
        let frames = doc.body_frames_with_source(state);
        let placed: BTreeMap<_, _> = frames.iter().map(|(name, source, _, path, _)| ((source.as_str(), path.as_slice()), name.as_str())).collect();
        let resolve = |reference: &FeatureBodyReference| {
            let body = state.body_by_id(reference.id)?;
            if reference.occurrence.is_empty() {
                Some(body.name.as_str())
            } else {
                placed.get(&(body.name.as_str(), reference.occurrence.as_slice())).copied()
            }
        };
        visibility.hidden_bodies = self.hidden.iter().filter_map(resolve).collect::<BTreeSet<_>>().into_iter().map(str::to_owned).collect();
        if !self.opacity.is_empty() {
            let opacity = Arc::make_mut(&mut visibility.opacity);
            for (reference, percent) in &self.opacity {
                if let Some(name) = resolve(reference) {
                    opacity.set_body(name, *percent);
                }
            }
        }
        let mut looks = doc.appearances.bodies.clone();
        for (id, look) in &self.looks {
            let Some(body) = state.body_by_id(*id) else { continue };
            if let Some(look) = look {
                looks.insert(body.name.clone(), look.clone());
            } else {
                looks.remove(&body.name);
            }
        }
        (visibility, looks)
    }
}
