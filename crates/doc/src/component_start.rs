//! Which feature started a component: the one whose Operation reads New Component.
//!
//! The feature records it (`Feature::started_component`), so a component made by hand is never
//! taken for one, and steps added before the Extrude don't change the answer.

use crate::{Document, FeatureKind, Operation};

impl FeatureKind {
    /// Whether this is a New Body feature of a kind that offers New Component: Extrude, Revolve,
    /// Sweep, Loft, the primitives (Box, Cylinder, Sphere, Torus, Cone, Wedge, Prism), Pipe, Thicken,
    /// Boundary Fill, Coil and Form.
    pub fn can_start_component(&self) -> bool {
        matches!(
            self,
            FeatureKind::Extrude { operation: Operation::NewBody, .. }
                | FeatureKind::Revolve { operation: Operation::NewBody, .. }
                | FeatureKind::Sweep { operation: Operation::NewBody, .. }
                | FeatureKind::Loft { operation: Operation::NewBody, .. }
                | FeatureKind::Box { operation: Operation::NewBody, .. }
                | FeatureKind::Cylinder { operation: Operation::NewBody, .. }
                | FeatureKind::Sphere { operation: Operation::NewBody, .. }
                | FeatureKind::Torus { operation: Operation::NewBody, .. }
                | FeatureKind::Cone { operation: Operation::NewBody, .. }
                | FeatureKind::Wedge { operation: Operation::NewBody, .. }
                | FeatureKind::Prism { operation: Operation::NewBody, .. }
                | FeatureKind::Pipe { operation: Operation::NewBody, .. }
                | FeatureKind::SolidSweep { operation: Operation::NewBody, .. }
                | FeatureKind::BoundaryFill { operation: Operation::NewBody, .. }
                | FeatureKind::Thicken { operation: Operation::NewBody, .. }
                | FeatureKind::Coil { operation: Operation::NewBody, .. }
                | FeatureKind::Form { operation: Operation::NewBody, .. }
        )
    }
}

impl Document {
    /// The component that the New Body extrude `feature` was made with by New Component, while
    /// the feature still belongs to it. `None` for any other feature.
    pub fn component_started_by(&self, feature: u64) -> Option<u64> {
        let made = self.feature(feature)?;
        let component = made.component;
        (component != 0
            && made.started_component == component
            && made.kind.can_start_component()
            && !self.links.contains_key(&component)
            && self.components.iter().any(|c| c.id == component))
        .then_some(component)
    }
}
