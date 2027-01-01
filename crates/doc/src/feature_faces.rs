//! The faces of a body that a feature made, for what is given to the feature and shows on them: its
//! identification colour and its appearance. Both read this one mapping, so they always agree.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::history_names::Names;
use crate::persistent_name::{FaceName, Suffix, made_by};
use crate::{Document, ModelBody, ModelState};

/// The faces of one body that take a value from the feature that made them.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureFaces<T> {
    /// (B-rep face index, value), in face order.
    pub faces: Vec<(usize, T)>,
    /// Faces that may be the feature's too, but that the history does not tell for certain: one
    /// without a verified name, or one merged from faces of several features. They take nothing.
    pub unsure: Vec<(usize, T)>,
}

impl<T> Default for FeatureFaces<T> {
    fn default() -> Self {
        Self { faces: Vec::new(), unsure: Vec::new() }
    }
}

/// Follow the exact maker of each B-rep face through trims and splits. A pattern or
/// mirror can give its copies a value of its own, otherwise they keep their source's.
pub fn feature_faces<T: PartialEq>(body: &ModelBody, value: impl Fn(u64) -> Option<T>) -> FeatureFaces<T> {
    let mut out = FeatureFaces::default();
    if body.body.is_mesh() {
        return out;
    }
    let names = crate::naming::names(body);
    for index in 0..names.faces.len() {
        if let Some((certain, own)) = of_face(&names, index, &value) {
            if certain { &mut out.faces } else { &mut out.unsure }.push((index, own));
        }
    }
    out
}

/// The feature whose appearance shows on `face` of `body` as [`feature_faces`] tells: the pattern
/// or mirror that made the copy the face is on, else the one that made it. None for a face that
/// takes nothing: a mesh's, or one whose maker is not certain.
pub fn feature_of_face(body: &ModelBody, face: usize) -> Option<u64> {
    if body.body.is_mesh() {
        return None;
    }
    of_face(&crate::naming::names(body), face, &Some).filter(|(certain, _)| *certain).map(|(_, id)| id)
}

/// The value the face `index` takes, and whether its maker is certain.
fn of_face<T: PartialEq>(names: &Names, index: usize, value: &impl Fn(u64) -> Option<T>) -> Option<(bool, T)> {
    let of = |name: &str| {
        if name.contains("@F")
            && let Ok(parsed) = FaceName::parse(name)
        {
            // Walk from the outermost copy back to its seed. A split's
            // neighbouring faces are not part of this chain.
            for suffix in parsed.suffixes.iter().rev() {
                if let Suffix::Copy { feature, .. } = suffix
                    && let Some(own) = value(feature.0)
                {
                    return Some(own);
                }
            }
        }
        value(made_by(name)?)
    };
    let own = of(names.faces.get(index)?);
    // A merged face may span several machining steps. Never apply one
    // step's value across another step's unmarked or differently marked area.
    let mut merged = names.info.get(index).into_iter().flat_map(|info| &info.aliases).map(|alias| of(alias));
    match merged.find(|alias| *alias != own) {
        None => own.map(|own| (names.verified(index) && names.info.get(index).is_some(), own)),
        Some(other) => own.or(other).map(|value| (false, value)),
    }
}

/// The faces one feature made that are in a model, as (body, B-rep face index).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MadeFaces {
    /// Those that show the feature's appearance, or would if it had one.
    pub faces: Vec<(String, usize)>,
    /// Those that show an appearance given to the face itself instead.
    pub covered: Vec<(String, usize)>,
    /// Faces that may be its own too ([`FeatureFaces::unsure`]).
    pub unsure: Vec<(String, usize)>,
}

impl Document {
    /// The faces of `state` each of `features` made, by whether they show an appearance given to it.
    pub fn faces_made_by(&self, state: &ModelState, features: &[u64]) -> BTreeMap<u64, MadeFaces> {
        let mut made: BTreeMap<u64, MadeFaces> = features.iter().map(|id| (*id, MadeFaces::default())).collect();
        if made.is_empty() {
            return made;
        }
        let wanted: BTreeSet<u64> = features.iter().chain(self.appearances.features.keys()).copied().collect();
        for body in &state.bodies {
            // A pattern with a look of its own has the copies, not the feature it copies.
            let on = feature_faces(body, |id| wanted.contains(&id).then_some(id));
            if on.faces.is_empty() && on.unsure.is_empty() {
                continue;
            }
            let by_hand: HashSet<usize> = self.hand_face_colors(body).into_iter().map(|(face, _)| face).collect();
            for (face, id) in on.faces {
                let Some(made) = made.get_mut(&id) else { continue };
                if by_hand.contains(&face) { &mut made.covered } else { &mut made.faces }.push((body.name.clone(), face));
            }
            for (face, id) in on.unsure {
                if let Some(made) = made.get_mut(&id) {
                    made.unsure.push((body.name.clone(), face));
                }
            }
        }
        made
    }

    /// Whether feature `id` is in the design, not suppressed and before the rollback marker.
    pub fn feature_in_effect(&self, id: u64) -> bool {
        let limit = self.marker.unwrap_or(self.features.len()).min(self.features.len());
        self.features.iter().take(limit).any(|f| f.id == id && !f.suppressed)
    }
}
