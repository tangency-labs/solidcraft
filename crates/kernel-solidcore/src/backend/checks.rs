//! solidcore's validity checks ([`BodyChecks`]): the calls of this crate's validity module,
//! unchanged.

use solidcraft_kernel_api::validation::{BodyChecks, Crossing, LooseEdge, Measured, NarrowFace, Validity};

use super::Solidcore;
use crate::body::Body;

impl BodyChecks for Solidcore {
    fn validity(&self, body: &Body) -> Validity {
        crate::validity::validity(body)
    }

    fn largest_gap(&self, body: &Body) -> Result<Option<f64>, String> {
        crate::validity::largest_gap(body)
    }

    fn crossing(&self, body: &Body) -> Result<Option<Crossing>, String> {
        crate::validity::crossing(body)
    }

    fn narrow_faces(&self, body: &Body, limit: f64) -> Result<Measured<NarrowFace>, String> {
        crate::validity::narrow_faces(body, limit)
    }

    fn loose_edges(&self, body: &Body, limit: f64) -> Result<Measured<LooseEdge>, String> {
        crate::validity::loose_edges(body, limit)
    }
}
