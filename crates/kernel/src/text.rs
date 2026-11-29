//! Numbers and points as the kernel's messages write them, shared by the features that name a
//! place in a refusal.

use solidcore_record::Vec3;

/// A point for a message, each coordinate to a thousandth of a millimetre.
pub(crate) fn point_text(p: Vec3) -> String {
    let c = |x: f64| (x * 1000.0).round() / 1000.0 + 0.0;
    format!("({}, {}, {})", c(p.x), c(p.y), c(p.z))
}
