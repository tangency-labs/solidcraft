//! A design's components, shared by the designs that have the same ones.
//!
//! As its features are ([`crate::Features`]): a design is copied at every step of a drag, which changes where
//! occurrences stand and not one component. The copy holds the components of the design it was copied from until
//! one of the two changes them.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Component;

/// The components of a design below the root, as a `Vec<Component>` reads and is changed.
#[derive(Clone, Debug, Default)]
pub struct Components(Arc<Vec<Component>>);

impl Components {
    /// Whether these are the very components `other` holds, neither changed since one was copied from the
    /// other. `false` says nothing: they may be equal all the same.
    pub fn shared_with(&self, other: &Components) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl PartialEq for Components {
    fn eq(&self, other: &Components) -> bool {
        self.shared_with(other) || self.0 == other.0
    }
}

impl Deref for Components {
    type Target = Vec<Component>;
    fn deref(&self) -> &Vec<Component> {
        &self.0
    }
}

impl DerefMut for Components {
    /// Copies them first where another design holds them too.
    fn deref_mut(&mut self) -> &mut Vec<Component> {
        Arc::make_mut(&mut self.0)
    }
}

impl From<Vec<Component>> for Components {
    fn from(components: Vec<Component>) -> Self {
        Components(Arc::new(components))
    }
}

impl FromIterator<Component> for Components {
    fn from_iter<I: IntoIterator<Item = Component>>(components: I) -> Self {
        Vec::from_iter(components).into()
    }
}

impl IntoIterator for Components {
    type Item = Component;
    type IntoIter = std::vec::IntoIter<Component>;
    fn into_iter(self) -> Self::IntoIter {
        Arc::unwrap_or_clone(self.0).into_iter()
    }
}

impl<'a> IntoIterator for &'a Components {
    type Item = &'a Component;
    type IntoIter = std::slice::Iter<'a, Component>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a mut Components {
    type Item = &'a mut Component;
    type IntoIter = std::slice::IterMut<'a, Component>;
    fn into_iter(self) -> Self::IntoIter {
        self.deref_mut().iter_mut()
    }
}

impl Serialize for Components {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Components {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::deserialize(deserializer).map(Components::from)
    }
}

#[cfg(test)]
mod tests {
    use super::Components;
    use crate::{Component, Document};

    fn design() -> Document {
        let component = |(id, name): (u64, &str)| Component { id, name: name.into(), ..Component::default() };
        Document { components: [(1, "Plate"), (2, "Block")].map(component).into_iter().collect(), next_id: 3, ..Document::default() }
    }

    /// A copy of a design holds the components of the one it was copied from until either changes them; the
    /// other keeps the ones it had.
    #[test]
    fn copies_of_a_design_share_their_components_until_one_changes_them() {
        let doc = design();
        let mut copy = doc.clone();
        copy.name = "Copy".into();
        copy.next_id = 9;
        assert!(copy.components.shared_with(&doc.components));
        let changes: [fn(&mut Document); 6] = [
            |d| d.components[0].name = "Other".into(),
            |d| d.components.iter_mut().for_each(|c| c.history_hidden = true),
            |d| drop(d.components.remove(1)),
            |d| (&mut d.components).into_iter().for_each(|c| c.id += 10),
            |d| d.components.push(Component { id: 7, ..Component::default() }),
            |d| d.components = Components::default(),
        ];
        let before = doc.to_json();
        for change in changes {
            let mut changed = doc.clone();
            change(&mut changed);
            assert!(!changed.components.shared_with(&doc.components));
            assert!(changed.components != doc.components);
            assert_eq!(doc.to_json(), before);
        }
    }

    /// Shared components are equal, equal ones need not be shared, and both write the same file, which reads back
    /// as them; a design with none writes none.
    #[test]
    fn components_are_equal_by_what_they_are_and_written_as_a_list() {
        let doc = design();
        let mut alone = doc.clone();
        alone.components = doc.components.to_vec().into();
        assert!(!alone.components.shared_with(&doc.components));
        assert!(alone.components == doc.components && alone == doc);
        assert_eq!(alone.to_json(), doc.to_json());
        let written = serde_json::to_value(&doc.components).unwrap();
        assert_eq!(written, serde_json::to_value(doc.components.to_vec()).unwrap());
        assert!(serde_json::from_value::<Components>(written).unwrap() == doc.components);
        let none = serde_json::to_value(Document { components: Components::default(), ..doc }).unwrap();
        assert!(none.get("components").is_none() && none.get("name").is_some());
    }
}
