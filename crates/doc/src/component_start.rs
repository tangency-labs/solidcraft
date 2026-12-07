//! Which feature started a component: the Extrude, Revolve, Sweep or Loft whose Operation reads New Component.
//!
//! The feature records it (`Feature::started_component`), so a component made by hand is never
//! taken for one, and steps added before the Extrude don't change the answer.

use crate::{Document, FeatureKind, Operation};

impl Document {
    /// The component that the New Body extrude `feature` was made with by New Component, while
    /// the feature still belongs to it. `None` for any other feature.
    pub fn component_started_by(&self, feature: u64) -> Option<u64> {
        let made = self.feature(feature)?;
        let component = made.component;
        (component != 0
            && made.started_component == component
            && matches!(
                made.kind,
                FeatureKind::Extrude { operation: Operation::NewBody, .. }
                    | FeatureKind::Revolve { operation: Operation::NewBody, .. }
                    | FeatureKind::Sweep { operation: Operation::NewBody, .. }
                    | FeatureKind::Loft { operation: Operation::NewBody, .. }
            )
            && !self.links.contains_key(&component)
            && self.components.iter().any(|c| c.id == component))
        .then_some(component)
    }
}
