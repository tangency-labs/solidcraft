//! Geometry queries for a quad cage swept along a sampled path. The modelling feature owns
//! source identities, graph traversal, cage assembly and edit settings.
use crate::Vec3;

/// Cleaned paths in input order and their shared endpoint indices.
pub struct PreparedPaths {
    pub paths: Vec<Vec<Vec3>>,
    pub nodes: Vec<Vec3>,
    pub ends: Vec<[usize; 2]>,
}

/// A piece of a polygon cage. Junction faces may refer back to the existing cage.
pub struct CagePiece {
    pub points: Vec<Vec3>,
    pub faces: Vec<Vec<usize>>,
}

/// How an end of an open swept path is finished. Every closed end is one grid of quads on the
/// end ring whose middle point has four edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipeEnd {
    /// No cap: the end ring stays open, for a junction or an open tube.
    Open,
    /// A flat grid whose rim the surface rounds off.
    Soft,
    /// The flat grid behind a sharp rim, so the surface ends in a flat face.
    Flat,
    /// The grid on a half sphere of the pipe's radius.
    Round,
    /// The grid drawn into a cone one radius long, to a tip.
    Point,
}

/// A swept cage with the two ordered end rings and their forward path tangents.
pub struct SweptCage {
    pub cage: CagePiece,
    pub ends: [Vec<usize>; 2],
    pub tangents: [Vec3; 2],
    /// Cage edges that stay sharp: the rims of flat ends.
    pub sharp_edges: Vec<[usize; 2]>,
    /// Cage points to crease: the tips of pointed ends. How sharp is the caller's choice.
    pub sharp_points: Vec<usize>,
}

/// A swept branch's ring and direction at a multi-way junction.
pub struct JunctionPort {
    pub direction: Vec3,
    pub ring: Vec<usize>,
    pub radius: f64,
    pub reverse: bool,
}

/// Why the kernel could not perform the requested construction.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct PipeRefused(pub String);

/// Path sampling, sweep and junction geometry for the kernel's sweep operation.
pub trait PipeGeometry {
    /// Clean the paths and cluster coincident endpoints.
    fn prepare_network(&self, paths: &[&[Vec3]]) -> Result<PreparedPaths, PipeRefused>;
    /// Sample the ordered, oriented paths by arc length.
    fn sample(&self, paths: &[(&[Vec3], bool)], average: usize, minimum: usize) -> Result<Vec<Vec3>, PipeRefused>;
    /// Determine the clearance where branch chords meet, using their diameters.
    fn clearance(&self, chords: &[([Vec3; 2], f64)]) -> Result<f64, PipeRefused>;
    /// Trim the path by the specified distances from each end.
    fn trim(&self, points: &[Vec3], start: f64, end: f64) -> Result<Vec<Vec3>, PipeRefused>;
    /// Sweep the path and finish each end of an open one as `ends` says. An end with one of
    /// `directions`, the curve's own direction there (either way round, any length), sits square
    /// to it. One without sits square to the path's end piece, and so does one more than 60
    /// degrees off that piece or that, turned, would cross the ring beside it.
    fn sweep(
        &self,
        points: &[Vec3],
        radius: f64,
        density: usize,
        closed: bool,
        ends: [PipeEnd; 2],
        directions: [Option<Vec3>; 2],
    ) -> Result<SweptCage, PipeRefused>;
    /// Orient a terminal tangent away from its junction.
    fn outward_port(&self, tangent: Vec3, end: usize) -> Result<Vec3, PipeRefused>;
    /// Build the additional controls and faces joining a set of existing branch rings.
    fn junction(&self, points: &[Vec3], faces: usize, center: Vec3, ports: Vec<JunctionPort>, density: usize) -> Result<CagePiece, PipeRefused>;
}
