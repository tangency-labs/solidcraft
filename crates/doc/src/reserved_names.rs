//! The body names a design must not use again, shared by the designs that have the same ones.
//!
//! As its components are ([`crate::Components`]): a design is copied at every step of a drag, which frees no
//! name. The copy holds the names of the design it was copied from until one of the two changes them.

use std::collections::BTreeSet;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Body names not to be used again, as a `BTreeSet<String>` reads and is changed.
#[derive(Clone, Debug, Default)]
pub struct ReservedBodyNames(Arc<BTreeSet<String>>);

impl ReservedBodyNames {
    /// Whether these are the very names `other` holds, neither changed since one was copied from the other.
    /// `false` says nothing: they may be equal all the same.
    pub fn shared_with(&self, other: &ReservedBodyNames) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl PartialEq for ReservedBodyNames {
    fn eq(&self, other: &ReservedBodyNames) -> bool {
        self.shared_with(other) || self.0 == other.0
    }
}

impl Deref for ReservedBodyNames {
    type Target = BTreeSet<String>;
    fn deref(&self) -> &BTreeSet<String> {
        &self.0
    }
}

impl DerefMut for ReservedBodyNames {
    /// Copies them first where another design holds them too.
    fn deref_mut(&mut self) -> &mut BTreeSet<String> {
        Arc::make_mut(&mut self.0)
    }
}

impl FromIterator<String> for ReservedBodyNames {
    fn from_iter<I: IntoIterator<Item = String>>(names: I) -> Self {
        ReservedBodyNames(Arc::new(names.into_iter().collect()))
    }
}

impl<'a> IntoIterator for &'a ReservedBodyNames {
    type Item = &'a String;
    type IntoIter = std::collections::btree_set::Iter<'a, String>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl Serialize for ReservedBodyNames {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ReservedBodyNames {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        BTreeSet::deserialize(deserializer).map(|names| ReservedBodyNames(Arc::new(names)))
    }
}

#[cfg(test)]
mod tests {
    use super::ReservedBodyNames;
    use crate::Document;

    fn design() -> Document {
        Document { reserved_body_names: ["Body2", "Body1"].map(String::from).into_iter().collect(), ..Document::default() }
    }

    /// A copy of a design holds the names of the one it was copied from until either changes them; the other
    /// keeps the ones it had.
    #[test]
    fn copies_of_a_design_share_their_reserved_names_until_one_changes_them() {
        let doc = design();
        let mut copy = doc.clone();
        copy.name = "Copy".into();
        assert!(copy.reserved_body_names.shared_with(&doc.reserved_body_names));
        let changes: [fn(&mut Document); 4] = [
            |d| assert!(d.reserved_body_names.insert("Body7".into())),
            |d| assert!(d.reserved_body_names.remove("Body1")),
            |d| d.reserved_body_names.extend(["Body8".to_string()]),
            |d| d.reserved_body_names.clear(),
        ];
        let before = doc.to_json();
        for change in changes {
            let mut changed = doc.clone();
            change(&mut changed);
            assert!(!changed.reserved_body_names.shared_with(&doc.reserved_body_names));
            assert!(changed.reserved_body_names != doc.reserved_body_names);
            assert_eq!(doc.to_json(), before);
        }
    }

    /// Shared names are equal, equal ones need not be shared, and both write the same file, which reads back as
    /// them; a design with none writes none.
    #[test]
    fn reserved_names_are_equal_by_what_they_are_and_written_as_a_list() {
        let doc = design();
        let mut alone = doc.clone();
        alone.reserved_body_names = doc.reserved_body_names.iter().cloned().collect();
        assert!(!alone.reserved_body_names.shared_with(&doc.reserved_body_names));
        assert!(alone.reserved_body_names == doc.reserved_body_names && alone == doc);
        assert_eq!(alone.to_json(), doc.to_json());
        let written = serde_json::to_value(&doc.reserved_body_names).unwrap();
        assert_eq!(written, serde_json::json!(["Body1", "Body2"]));
        assert!(serde_json::from_value::<ReservedBodyNames>(written).unwrap() == doc.reserved_body_names);
        let none = serde_json::to_value(Document { reserved_body_names: ReservedBodyNames::default(), ..doc }).unwrap();
        assert!(none.get("reserved_body_names").is_none() && none.get("name").is_some());
    }
}
