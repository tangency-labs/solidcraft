//! Shared direction normalisation.

use solidcore_record::Vec3;
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;

pub(crate) fn unit(v: Vec3) -> Option<Vec3> {
    let scale = v.x.abs().max(v.y.abs()).max(v.z.abs());
    if !scale.is_finite() || scale == 0.0 {
        return None;
    }
    (v / scale).normalized()
}

pub(crate) fn boxes_separate(a: Aabb3, b: Aabb3, gap: f64) -> bool {
    a.max.x < b.min.x - gap
        || b.max.x < a.min.x - gap
        || a.max.y < b.min.y - gap
        || b.max.y < a.min.y - gap
        || a.max.z < b.min.z - gap
        || b.max.z < a.min.z - gap
}
