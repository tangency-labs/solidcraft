//! Which feature started a component: the Extrude whose Operation reads New Component.
//!
//! Nothing extra is saved. A New Component extrude is a New Body extrude that belongs to a
//! component of its own, so the answer is read from the timeline, in old designs too.

use crate::{Document, FeatureKind, Operation};

impl Document {
    /// The component that the New Body extrude `feature` started: the component it belongs to,
    /// when no earlier feature built anything there and no earlier step moved a body into it.
    /// Sketches and construction geometry build nothing. `None` for the design itself, for a
    /// linked design's component and for any other feature.
    pub fn component_started_by(&self, feature: u64) -> Option<u64> {
        let index = self.feature_index(feature)?;
        let made = self.features.get(index)?;
        let component = made.component;
        if component == 0
            || !matches!(made.kind, FeatureKind::Extrude { operation: Operation::NewBody, .. })
            || self.links.contains_key(&component)
            || !self.components.iter().any(|c| c.id == component)
        {
            return None;
        }
        let built_before = self.features.iter().take(index).any(|f| match &f.kind {
            FeatureKind::BodyTransfer { to, .. } => *to == component,
            FeatureKind::Sketch { .. }
            | FeatureKind::ConstructionPlane { .. }
            | FeatureKind::ConstructionAxis { .. }
            | FeatureKind::ConstructionPoint { .. } => false,
            _ => f.component == component,
        });
        (!built_before).then_some(component)
    }
}
