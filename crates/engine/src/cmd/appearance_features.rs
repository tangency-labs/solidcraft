//! Features as targets of the appearance commands: a look given to a feature shows on the faces
//! that feature made ([`solidcraft_doc::feature_faces`]), under one given to a face itself.

use std::collections::{BTreeSet, HashMap, HashSet};

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::appearance::FaceLook;

use crate::params::bad;
use crate::schema::appearance::FeatureFacesReply;
use crate::{Result, Session};

const MAX_FEATURES: usize = 10_000;

/// The features `features` names, each once.
pub(super) fn targets(s: &Session, cmd: &str, p: &Value) -> Result<Vec<u64>> {
    let list = match p.get("features") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) if list.len() > MAX_FEATURES => return Err(bad(cmd, format!("at most {MAX_FEATURES} `features`"))),
        Some(Value::Array(list)) => list.as_slice(),
        Some(one) => std::slice::from_ref(one),
    };
    let mut ids = Vec::with_capacity(list.len());
    let mut seen = HashSet::new();
    for target in list {
        if !(target.is_u64() || target.is_string()) {
            return Err(bad(cmd, "`features` must list feature ids or names"));
        }
        let id = crate::cmd::edit::feature_id(s, Some(target), cmd)?;
        let feature = s.doc.feature(id).ok_or_else(|| bad(cmd, format!("no feature {id}")))?;
        if !feature.kind.can_supply_bodies() {
            return Err(bad(cmd, format!("{} makes no faces: choose a feature that creates or changes a body", feature.name)));
        }
        if seen.insert(id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// The faces each of `features` made that are in the model.
pub(super) fn reply(s: &Session, features: &[u64]) -> Vec<FeatureFacesReply> {
    if features.is_empty() {
        return Vec::new();
    }
    let state = s.model.state();
    let made = s.doc.faces_made_by(&state, features);
    features
        .iter()
        .filter_map(|id| {
            let (feature, made) = (s.doc.feature(*id)?, made.get(id)?);
            Some(FeatureFacesReply {
                feature: *id,
                name: feature.name.clone(),
                bodies: made.faces.iter().chain(&made.covered).map(|(body, _)| body).collect::<BTreeSet<_>>().into_iter().cloned().collect(),
                faces: made.faces.len().saturating_add(made.covered.len()),
                covered: made.covered.len(),
                unsure: made.unsure.len(),
            })
        })
        .collect()
}

/// Says which of the features' looks do not show, or not everywhere they may be meant to.
pub(super) fn note_unseen(s: &Session, features: &[FeatureFacesReply], notes: &mut Vec<String>) {
    for on in features {
        if !s.doc.feature_in_effect(on.feature) {
            notes.push(format!("{} is suppressed or rolled back: its appearance shows when it is back in effect", on.name));
        } else if on.faces == 0 && on.unsure == 0 {
            notes.push(format!("{} has no face of its own in the model, so its appearance does not show", on.name));
        }
        if on.unsure > 0 {
            notes.push(format!(
                "{} face{} may be {}'s but are merged with another feature's or not certain to be its own: they keep the appearance they have",
                on.unsure,
                if on.unsure == 1 { "" } else { "s" },
                on.name
            ));
        }
    }
}

/// Which of the looks saved for a picked face a clear takes away: only the one that shows, so the
/// next one comes out.
#[derive(Clone, Copy, Default)]
pub(super) enum Clears {
    #[default]
    All,
    ByHand,
    Nothing,
}

impl Clears {
    pub(super) fn takes(self, look: &FaceLook) -> bool {
        match self {
            Clears::All => true,
            Clears::ByHand => !look.name_only,
            Clears::Nothing => false,
        }
    }
}

/// [`Clears`] for each of `faces` (body, point). A face that shows the look of the feature that
/// made it has none of its own to clear: `notes` says whose it is.
pub(super) fn faces_to_clear(s: &Session, faces: &[(String, Vec3)], notes: &mut Vec<String>) -> Vec<Clears> {
    let state = s.model.state();
    let mut held: HashMap<&str, (HashSet<usize>, HashSet<usize>)> = HashMap::new();
    let mut made = 0usize;
    let clears = faces
        .iter()
        .map(|(name, point)| {
            let Some(body) = state.body(name) else { return Clears::All };
            // The look of a face that is gone goes whole: nothing shows under it (#29206).
            let Some(face) = solidcraft_doc::appearance::face_index_at(body, *point) else { return Clears::All };
            let only = |looks: Vec<(usize, _)>| looks.into_iter().map(|(face, _)| face).collect();
            let (by_hand, by_feature) =
                held.entry(name).or_insert_with(|| (only(s.doc.hand_face_colors(body)), only(s.doc.feature_face_colors(body))));
            if by_hand.contains(&face) {
                Clears::ByHand
            } else if by_feature.contains(&face) {
                made = made.saturating_add(1);
                Clears::Nothing
            } else {
                Clears::All
            }
        })
        .collect();
    if made > 0 {
        let faces = if made == 1 { "1 face shows".to_string() } else { format!("{made} faces show") };
        notes.push(format!("{faces} the appearance of the feature that made it: clear it on the feature (`features`)"));
    }
    clears
}
