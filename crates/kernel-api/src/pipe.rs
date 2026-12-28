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

/// A swept cage with the two ordered end rings and their forward path tangents.
pub struct SweptCage {
    pub cage: CagePiece,
    pub ends: [Vec<usize>; 2],
    pub tangents: [Vec3; 2],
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
    /// Sweep the path and optionally cap each end.
    fn sweep(&self, points: &[Vec3], radius: f64, density: usize, closed: bool, caps: [bool; 2]) -> Result<SweptCage, PipeRefused>;
    /// Orient a terminal tangent away from its junction.
    fn outward_port(&self, tangent: Vec3, end: usize) -> Result<Vec3, PipeRefused>;
    /// Build the additional controls and faces joining a set of existing branch rings.
    fn junction(&self, points: &[Vec3], faces: usize, center: Vec3, ports: Vec<JunctionPort>, density: usize) -> Result<CagePiece, PipeRefused>;
}
