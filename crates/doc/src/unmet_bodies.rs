//! The bodies a copied rib leaves alone (#45002).

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::{Document, Feature, FeatureKind, ModelBody, ModelState};

/// Bodies that neither support nor stop a rib's or web's walls, by the feature that made each: who
/// owns a body, and its name, can change after the rib was copied. A piece split off a body goes
/// with it. Empty on any rib that wasn't copied, which meets every body.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct UnmetBodies {
    /// Those made by a feature of these components, but never of the rib's own: the original's, also
    /// where a feature is added to it later.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<u64>,
    /// Those made by these features: what else was there that the original was built without.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<u64>,
}

impl UnmetBodies {
    pub fn is_empty(&self) -> bool {
        self.components.is_empty() && self.features.is_empty()
    }

    /// Whether a rib of component `own` leaves each body of `state` alone, in its order.
    pub fn left_alone(&self, doc: &Document, state: &ModelState, own: u64) -> Vec<bool> {
        if self.is_empty() {
            return vec![false; state.bodies.len()];
        }
        let makers = Makers::of(doc);
        let unmet = |b: &ModelBody| {
            let whole = makers.whole(state, b);
            let component = makers.0.get(&whole.feature).map_or_else(|| doc.model_body_component(whole), |f| f.component);
            self.features.contains(&whole.feature) || component != own && self.components.contains(&component)
        };
        state.bodies.iter().map(unmet).collect()
    }
}

/// The features that made the bodies of `state` for which `take` holds, by their place in it. A piece
/// split off a body was made by that body's.
pub fn body_makers(doc: &Document, state: &ModelState, take: impl Fn(usize) -> bool) -> BTreeSet<u64> {
    let makers = Makers::of(doc);
    state.bodies.iter().enumerate().filter(|(i, _)| take(*i)).map(|(_, b)| makers.whole(state, b).feature).collect()
}

/// The features of a design by id.
struct Makers<'a>(HashMap<u64, &'a Feature>);

impl<'a> Makers<'a> {
    fn of(doc: &'a Document) -> Self {
        Self(doc.features.iter().map(|f| (f.id, f)).collect())
    }

    /// The body of `state` that `b` was split off, by however many steps; else `b` itself.
    fn whole<'s>(&'s self, state: &'s ModelState, b: &'s ModelBody) -> &'s ModelBody {
        let mut whole = b;
        for _ in 0..state.bodies.len() {
            let split = || match &self.0.get(&whole.feature)?.kind {
                FeatureKind::Split { body, .. } => Some(body.0.as_str()),
                _ => None,
            };
            let cut = whole.split_from.as_deref().or_else(|| whole.separated_from.as_ref().map(|(from, _)| from.as_str()));
            match cut.or_else(split).filter(|from| *from != whole.name).and_then(|from| state.body(from)) {
                Some(from) => whole = from,
                None => break,
            }
        }
        whole
    }
}
