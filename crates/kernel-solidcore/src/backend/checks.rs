//! solidcore's validity checks ([`BodyChecks`]): the calls of this crate's validity module,
//! unchanged.

use solidcraft_kernel_api::validation::{BodyChecks, Crossing, Validity};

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
}
