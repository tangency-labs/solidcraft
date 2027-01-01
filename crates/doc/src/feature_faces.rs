//! The faces of a body that a feature made, for what is given to the feature and shows on them: its
//! identification colour and its appearance. Both read this one mapping, so they always agree.

use std::collections::{BTreeMap, HashSet};

use crate::appearance::Look;
use crate::history_names::Names;
use crate::persistent_name::{FaceName, Suffix, made_by};
use crate::{Document, ModelBody, ModelState};

/// The faces of one body that take a value from the feature that made them.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureFaces<T> {
    /// (B-rep face index, value), in face order.
    pub faces: Vec<(usize, T)>,
    /// Faces that may be the feature's too, but that the history does not tell for certain: one
    /// without a verified name, or one merged from faces of several features. They take nothing. A
    /// face that may take one of several values is here once for each.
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
        let (own, others) = of_face(&names, index, &value);
        let sure = others.is_empty() && is_told(&names, index);
        let of = if sure { &mut out.faces } else { &mut out.unsure };
        of.extend(own.into_iter().chain(others.into_iter().flatten()).map(|value| (index, value)));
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
    let names = crate::naming::names(body);
    let (own, others) = of_face(&names, face, &Some);
    own.filter(|_| others.is_empty() && is_told(&names, face))
}

/// Whether the history tells for certain where the face `index` is from.
fn is_told(names: &Names, index: usize) -> bool {
    names.verified(index) && names.info.get(index).is_some()
}

/// The value the face `index` takes by its name, and what the faces merged into it take that is
/// not the same, each once. A merged face may span several machining steps: one step's value must
/// never be applied across another step's unmarked or differently marked area.
fn of_face<T: PartialEq>(names: &Names, index: usize, value: &impl Fn(u64) -> Option<T>) -> (Option<T>, Vec<Option<T>>) {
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
    let own = names.faces.get(index).and_then(|name| of(name));
    let mut others = Vec::new();
    for alias in names.info.get(index).into_iter().flat_map(|info| &info.aliases) {
        let other = of(alias);
        if other != own && !others.contains(&other) {
            others.push(other);
        }
    }
    (own, others)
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

/// What a feature gives the faces it made.
#[derive(Clone, Copy, PartialEq)]
enum Gives<'a> {
    Nothing,
    /// The look that is about to be given to it.
    New,
    Look(&'a Look),
}

impl Document {
    /// The faces of `state` each of `features` made, by whether they show an appearance given to it.
    pub fn faces_made_by(&self, state: &ModelState, features: &[u64]) -> BTreeMap<u64, MadeFaces> {
        self.faces_by_what_they_take(state, features, Gives::Nothing)
    }

    /// [`Self::faces_made_by`] as it is once `features` are given one look: a face that two of them
    /// made shows it then. Features that have one look already are told of as they are.
    pub fn faces_taking_one_look(&self, state: &ModelState, features: &[u64]) -> BTreeMap<u64, MadeFaces> {
        let mut looks = features.iter().map(|id| self.appearances.features.get(id));
        let first = looks.next().flatten();
        let have_it = first.is_some() && looks.all(|look| look == first);
        self.faces_by_what_they_take(state, features, if have_it { Gives::Nothing } else { Gives::New })
    }

    /// The faces `features` made, by the rule [`Self::feature_look_faces`] draws them by: a face
    /// several features made takes a look only when they all give it the same. `given`: the look
    /// `features` are about to get, or [`Gives::Nothing`] to tell of them as they are.
    fn faces_by_what_they_take(&self, state: &ModelState, features: &[u64], given: Gives<'_>) -> BTreeMap<u64, MadeFaces> {
        let mut made: BTreeMap<u64, MadeFaces> = features.iter().map(|id| (*id, MadeFaces::default())).collect();
        if made.is_empty() {
            return made;
        }
        let gives: BTreeMap<u64, Gives<'_>> = {
            let saved = self.appearances.features.iter().map(|(id, look)| (*id, Gives::Look(look)));
            let mut all: BTreeMap<_, _> = features.iter().map(|id| (*id, Gives::Nothing)).chain(saved).collect();
            if given != Gives::Nothing {
                all.extend(features.iter().map(|id| (*id, given)));
            }
            all
        };
        for body in &state.bodies {
            if body.body.is_mesh() {
                continue;
            }
            let names = crate::naming::names(body);
            let mut by_hand: Option<HashSet<usize>> = None;
            for face in 0..names.faces.len() {
                // A pattern with a look of its own has the copies, not the feature it copies.
                let (own, others) = of_face(&names, face, &|id| gives.contains_key(&id).then_some(id));
                let what = |id: Option<u64>| id.and_then(|id| gives.get(&id)).copied().unwrap_or(Gives::Nothing);
                let one = others.iter().all(|other| what(*other) != Gives::Nothing && what(*other) == what(own));
                let sure = one && is_told(&names, face);
                for id in own.into_iter().chain(others.into_iter().flatten()) {
                    let Some(made) = made.get_mut(&id) else { continue };
                    let of = if !sure {
                        &mut made.unsure
                    } else if by_hand.get_or_insert_with(|| self.hand_face_colors(body).into_iter().map(|(face, _)| face).collect()).contains(&face) {
                        &mut made.covered
                    } else {
                        &mut made.faces
                    };
                    of.push((body.name.clone(), face));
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
