//! Why a lattice could not be built.

/// Why a lattice body could not be built. Each refusal names its cause.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum LatticeError {
    /// The caller stopped the build.
    #[error("lattice build cancelled")]
    Cancelled,
    /// A parameter is refused.
    #[error("lattice: {0}")]
    Parameter(String),
    /// The grid for the tolerance visits more cells than allowed.
    #[error("lattice: a tolerance of {tolerance} mm needs more than {max} grid cells: use a coarser tolerance, larger cells or a smaller region")]
    CellBudget {
        /// The tolerance asked for, in millimetres.
        tolerance: f64,
        /// The most cells allowed.
        max: usize,
    },
    /// The mesh for the tolerance has more vertices than allowed.
    #[error("lattice: a tolerance of {tolerance} mm needs more than {max} mesh vertices: use a coarser tolerance, larger cells or a smaller region")]
    VertexBudget {
        /// The tolerance asked for, in millimetres.
        tolerance: f64,
        /// The most vertices allowed.
        max: usize,
    },
    /// The region is too large, or too far from the origin, for a grid this fine.
    #[error(
        "lattice: the region is too large or too far from the origin for a grid of {edge} mm: use a coarser tolerance or move the region nearer the origin"
    )]
    GridRange {
        /// The grid edge, in millimetres.
        edge: f64,
    },
    /// A grid point lies so near the surface that neither rounded intervals nor exact arithmetic
    /// decide its side. Only a gyroid can do this, whose surface is not algebraic.
    #[error(
        "lattice: the grid point ({x}, {y}, {z}) lies too near the gyroid surface to decide its side: change the tolerance or move the region slightly"
    )]
    Undecided {
        /// The point's X, in millimetres.
        x: f64,
        /// The point's Y, in millimetres.
        y: f64,
        /// The point's Z, in millimetres.
        z: f64,
    },
    /// The region holds no material.
    #[error("lattice: the region holds no material")]
    Empty,
    /// The mesh failed its closure check. The construction makes a closed mesh, so this is an
    /// internal fault, reported rather than returned as a body.
    #[error("lattice: the mesh is not closed: {0}")]
    Topology(String),
}
