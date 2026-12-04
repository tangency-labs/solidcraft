//! solidcore's foot blend as a body ([`FootBlends`]): [`crate::foot_blend_body`].

use solidcore_record::Vec3;
use solidcraft_kernel_api::FootBlends;

use super::Solidcore;
use crate::Result;
use crate::body::Body;

impl FootBlends for Solidcore {
    fn foot_blend_body(&self, body: &Body, edge: Vec3, legs: [f64; 2], sagitta: f64) -> Result<Body> {
        crate::foot_blend_body(body, edge, legs, sagitta)
    }
}
