//! Shared direction normalisation.

use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;

pub(crate) fn unit(v: Vec3) -> Option<Vec3> {
    let scale = v.x.abs().max(v.y.abs()).max(v.z.abs());
    if !scale.is_finite() || scale == 0.0 {
        return None;
    }
    (v / scale).normalized()
}
