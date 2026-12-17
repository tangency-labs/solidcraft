//! A parallel view break at the checked drawing scale and within the paper coordinate limit.
use crate::drawing_view::Scale;
use crate::paper::MAX_COORDINATE_MM;
use cad_values::Vec2;

pub use cad_geom::drawing_break::{Band, Invalid, MAX_BREAKS, placed};

type Result<T> = std::result::Result<T, Invalid>;

/// Geometry of the saved bands at this view's scale.
#[derive(Clone, Debug)]
pub struct BreakMap(cad_geom::drawing_break::BreakMap);

impl BreakMap {
    /// Construct a map from the cut angle, shortening axis and bands at this view's scale.
    pub fn new(line_angle: f64, shortening_axis: Vec2, scale: Scale, bands: &[Band]) -> Result<Self> {
        cad_geom::drawing_break::BreakMap::new(line_angle, shortening_axis, scale.factor(), bands, MAX_COORDINATE_MM).map(Self)
    }

    /// The kernel-neutral map for the paper placement operations.
    pub fn geometry(&self) -> &cad_geom::drawing_break::BreakMap {
        &self.0
    }

    /// The cut's unit normal in the model plane.
    pub fn normal(&self) -> Vec2 {
        self.0.normal()
    }

    /// Unit shortening axis. Its sign does not change the map.
    pub fn axis(&self) -> Vec2 {
        self.0.axis()
    }

    /// The checked bands in model-coordinate order.
    pub fn bands(&self) -> &[Band] {
        self.0.bands()
    }

    /// Total shortening along the selected axis, in paper millimetres.
    pub fn shortening_mm(&self) -> f64 {
        self.0.shortening_mm()
    }

    /// The two displayed break-line coordinates along the normal, in paper millimetres.
    pub fn paper_gaps(&self) -> Vec<[f64; 2]> {
        self.0.paper_gaps()
    }

    /// Map a model-plane point to paper, leaving removed interiors empty.
    pub fn to_paper(&self, point: Vec2) -> Result<Option<Vec2>> {
        self.0.to_paper(point)
    }

    /// Map a displayed point to the model plane, leaving paper gaps empty.
    pub fn to_model(&self, paper: Vec2) -> Result<Option<Vec2>> {
        self.0.to_model(paper)
    }

    /// Clip a model-plane line into its retained paper pieces.
    pub fn line(&self, a: Vec2, b: Vec2) -> Result<Vec<[Vec2; 2]>> {
        self.0.line(a, b)
    }
}

#[cfg(test)]
#[path = "drawing_break_tests.rs"]
mod tests;
