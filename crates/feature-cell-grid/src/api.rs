//! Cell grids over a profile: the cells of one shape that fill a sketch area (an
//! outer loop is the field, a loop inside it a keep-out), each cell's opening as regions to cut
//! or raise. The spec, the plan and the cells are the record's (`crate::data`).

/// The ranges a cell grid's spec is taken in (`crate::route::CELL_GRID_LIMITS`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellGridLimits {
    /// The smallest cell size and web, in millimetres.
    pub min_size: f64,
    /// The most sides a polygon cell has.
    pub max_sides: u32,
    /// The most lattice lines a snapped field edge may be moved in.
    pub max_snap_inset: u32,
}
