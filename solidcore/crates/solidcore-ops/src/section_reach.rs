//! What a drawing's offset section measures of plain numbers: how far a box reaches along a
//! direction, and where the section's hatch lines are anchored. Solidcore measures
//! ([`solidcore::geom::section_reach`]); ops only forwards.

/// How far a box with half sizes `half`, its sides along the axes, reaches along the direction
/// `axis`.
#[must_use]
pub fn box_reach(half: [f64; 3], axis: [f64; 3]) -> f64 {
    solidcore::geom::section_reach::box_reach(half, axis)
}

/// The anchor of a section's hatch lines: the middle of the widest gap between the heights of
/// the outline's vertices `starts` along `normal`, modulo `spacing`.
#[must_use]
pub fn hatch_origin(
    normal: [f64; 2],
    starts: impl IntoIterator<Item = [f64; 2]>,
    spacing: f64,
) -> [f64; 2] {
    solidcore::geom::section_reach::hatch_origin(normal, starts, spacing)
}
