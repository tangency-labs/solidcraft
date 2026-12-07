//! Endpoint incidence in portable record coordinates, delegated to the kernel.

use solidcore::geom::endpoint_incidence::EndpointIncidence2 as KernelIndex;
use solidcore_convert::vec2;
use solidcore_record::Vec2;

/// A tolerance-grid endpoint index for degree-two boundary walks.
pub struct EndpointIncidence2(KernelIndex);

impl EndpointIncidence2 {
    /// Index labelled endpoint pairs with a positive finite distance tolerance.
    pub fn new(edges: impl IntoIterator<Item = (usize, [Vec2; 2])>, tolerance: f64) -> Self {
        Self(KernelIndex::new(
            edges
                .into_iter()
                .map(|(edge, points)| (edge, points.map(vec2))),
            tolerance,
        ))
    }

    /// Return exactly two distinct incident edge labels, using the kernel's
    /// inclusive distance predicate; any other degree returns `None`.
    pub fn degree_two(&self, point: Vec2) -> Option<[usize; 2]> {
        self.0.degree_two(vec2(point))
    }
}
