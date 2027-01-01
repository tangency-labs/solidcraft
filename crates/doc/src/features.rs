//! A design's features, shared by the designs that have the same ones.
//!
//! A design is copied at every step that may change it, and most steps of a drag change where parts stand and
//! nothing of how they are made. The copy holds the features of the design it was copied from until
//! one of the two changes them; until then copying them, dropping them and finding them equal cost nothing.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Feature;

/// The features of a design in timeline order, as a `Vec<Feature>` reads and is changed.
#[derive(Clone, Debug, Default)]
pub struct Features(Arc<Vec<Feature>>);

impl Features {
    /// Whether these are the very features `other` holds, neither changed since one was copied from the
    /// other. `false` says nothing: they may be equal all the same.
    pub fn shared_with(&self, other: &Features) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl PartialEq for Features {
    fn eq(&self, other: &Features) -> bool {
        self.shared_with(other) || self.0 == other.0
    }
}

impl Deref for Features {
    type Target = Vec<Feature>;
    fn deref(&self) -> &Vec<Feature> {
        &self.0
    }
}

impl DerefMut for Features {
    /// Copies them first where another design holds them too.
    fn deref_mut(&mut self) -> &mut Vec<Feature> {
        Arc::make_mut(&mut self.0)
    }
}

impl From<Vec<Feature>> for Features {
    fn from(features: Vec<Feature>) -> Self {
        Features(Arc::new(features))
    }
}

impl FromIterator<Feature> for Features {
    fn from_iter<I: IntoIterator<Item = Feature>>(features: I) -> Self {
        Vec::from_iter(features).into()
    }
}

impl IntoIterator for Features {
    type Item = Feature;
    type IntoIter = std::vec::IntoIter<Feature>;
    fn into_iter(self) -> Self::IntoIter {
        Arc::unwrap_or_clone(self.0).into_iter()
    }
}

impl<'a> IntoIterator for &'a Features {
    type Item = &'a Feature;
    type IntoIter = std::slice::Iter<'a, Feature>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a mut Features {
    type Item = &'a mut Feature;
    type IntoIter = std::slice::IterMut<'a, Feature>;
    fn into_iter(self) -> Self::IntoIter {
        self.deref_mut().iter_mut()
    }
}

impl Serialize for Features {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Features {
    /// Reads the features of a saved design, saying of each what is wrong with it.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        crate::format::deserialize_features(deserializer).map(Features::from)
    }
}

#[cfg(test)]
mod tests {
    use super::Features;
    use crate::{Document, Param};

    fn param(name: &str) -> Param {
        Param { name: name.into(), expr: "20".into(), unit: "mm".into(), comment: String::new(), model: false }
    }

    fn design() -> Document {
        let mut doc = Document::default();
        doc.params.push(param("w"));
        for (name, size) in [("Plate", "w"), ("Block", "8")] {
            let kind =
                serde_json::json!({"type": "box", "corner": ["0", "0", "0"], "length": size, "width": "10", "height": "5", "operation": "new_body"});
            doc.add_feature(serde_json::from_value(kind).unwrap(), Some(name)).unwrap();
        }
        doc
    }

    /// `doc` with features of its own, equal to the ones it had.
    fn alone(doc: &Document) -> Document {
        let mut alone = doc.clone();
        alone.features = Features::from(doc.features.to_vec());
        assert!(!alone.features.shared_with(&doc.features));
        alone
    }

    /// A copy of a design holds the features of the one it was copied from until either changes them; the
    /// other keeps the ones it had.
    #[test]
    fn copies_of_a_design_share_their_features_until_one_changes_them() {
        let doc = design();
        let mut copy = doc.clone();
        copy.name = "Copy".into();
        copy.marker = Some(1);
        assert!(copy.features.shared_with(&doc.features));
        let changes: [fn(&mut Document); 5] = [
            |d| d.features[0].name = "Other".into(),
            |d| d.features.iter_mut().for_each(|f| f.suppressed = true),
            |d| drop(d.features.remove(1)),
            |d| (&mut d.features).into_iter().for_each(|f| f.id += 10),
            |d| d.features = Features::default(),
        ];
        let before = doc.to_json();
        for change in changes {
            let mut changed = doc.clone();
            change(&mut changed);
            assert!(!changed.features.shared_with(&doc.features));
            assert!(changed.features != doc.features);
            assert_eq!(doc.to_json(), before);
        }
    }

    /// Shared features are equal, equal ones need not be shared, and both write the same file, which reads back
    /// as them.
    #[test]
    fn features_are_equal_by_what_they_are_and_written_as_a_list() {
        let doc = design();
        let alone = alone(&doc);
        assert!(alone.features == doc.features && alone == doc);
        assert_eq!(alone.to_json(), doc.to_json());
        let written = serde_json::to_value(&doc.features).unwrap();
        assert_eq!(written, serde_json::to_value(doc.features.to_vec()).unwrap());
        assert!(serde_json::from_value::<Features>(written).unwrap() == doc.features);
        assert!(serde_json::from_value::<Features>(serde_json::json!([{"id": 1}])).is_err());
        assert_eq!(doc.features.iter().map(|f| f.id).collect::<Vec<_>>(), alone.features.into_iter().map(|f| f.id).collect::<Vec<_>>());
    }

    /// What a command renamed is told the same between designs that share their features as between ones that
    /// do not.
    #[test]
    fn a_renamed_parameter_is_told_whether_or_not_features_are_shared() {
        let doc = design();
        let (mut renamed, mut valued, mut added) = (doc.clone(), doc.clone(), doc.clone());
        renamed.rename_param("w", "wide").unwrap();
        valued.params[0].expr = "30".into();
        assert!(valued.features.shared_with(&doc.features));
        added.params.push(param("h"));
        // A parameter no feature reads: its name changes and the features do not.
        let mut other = added.clone();
        other.params[1].name = "tall".into();
        assert!(other.features.shared_with(&added.features));
        for (now, was, told) in [
            (&doc, &doc, None),
            (&renamed, &doc, Some(("w", "wide"))),
            (&valued, &doc, None),
            (&added, &doc, None),
            (&other, &added, Some(("h", "tall"))),
        ] {
            let told = told.map(|(a, b): (&str, &str)| (a.to_string(), b.to_string()));
            assert_eq!(now.param_rename_from(was), told);
            assert_eq!(alone(now).param_rename_from(was), told);
        }
    }
}
