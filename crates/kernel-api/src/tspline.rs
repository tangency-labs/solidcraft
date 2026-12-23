//! T-splines ([`TSplines`]): a sheet shaped by a cage of control points on a T-mesh, whose squares
//! split and merge one at a time. The interface owns the T-spline's plain form ([`TSplineDef`]: the
//! knot values of its grid lines, the runs of grid edges on them, one control point and weight per
//! grid vertex), so the application saves and edits a T-spline without naming a kernel's T-spline
//! type. The cage maths and the sheet are the kernel's. A kernel without T-splines refuses every
//! call with [`TSplineError::Unsupported`].

use cad_values::Vec3;

use crate::Backend;

/// A run of grid edges on one grid line, by line indices ([`TSplineDef::runs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TRun {
    /// Edges on column `i` (constant s) from row `j0` to row `j1`.
    Column {
        /// The column.
        i: usize,
        /// The first row.
        j0: usize,
        /// The last row.
        j1: usize,
    },
    /// Edges on row `j` (constant t) from column `i0` to column `i1`.
    Row {
        /// The row.
        j: usize,
        /// The first column.
        i0: usize,
        /// The last column.
        i1: usize,
    },
}

/// A T-spline in plain values: what a kernel builds one from, and what it gives back after an edit.
#[derive(Clone, Debug, PartialEq)]
pub struct TSplineDef {
    /// The degrees along s and t (odd).
    pub degree: [usize; 2],
    /// The knot values of the columns, ascending.
    pub s: Vec<f64>,
    /// The knot values of the rows, ascending.
    pub t: Vec<f64>,
    /// The grid edges present, as runs along lines (the outer rectangle among them). A kernel gives
    /// back the maximal runs, columns first (each column from s's first line, its runs in order),
    /// then rows.
    pub runs: Vec<TRun>,
    /// One control point per grid vertex, in the T-mesh's vertex order (row by row).
    pub points: Vec<Vec3>,
    /// One positive weight per control point.
    pub weights: Vec<f64>,
}

/// A square of a T-spline's cage ([`TSplines::tspline_cage_squares`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CageSquare {
    /// The parameter point at its middle: what [`TSplines::tspline_split`] and
    /// [`TSplines::tspline_merge`] take.
    pub at: [f64; 2],
    /// The surface's point there.
    pub point: Vec3,
    /// Its outline as vertex indices, in order round it (its corners and any T-junction points on
    /// its sides).
    pub outline: Vec<usize>,
}

/// Why a kernel does not answer a T-spline call.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TSplineError {
    /// A T-spline or an edit the kernel refuses, in the kernel's own words: a malformed mesh, a
    /// point or weight count that does not match it, squares that do not make a rectangle.
    #[error("{0}")]
    Invalid(Box<str>),
    /// The kernel has no T-splines (or the build has no kernel, `docs/design/kernel-layer.md` §3).
    #[error("T-splines are not supported: {0}")]
    Unsupported(Box<str>),
}

/// A kernel's T-splines ([`crate::OpKind::TSplines`]). Each call takes the T-spline whole and
/// checks it, as a saved one is untrusted.
pub trait TSplines: Backend {
    /// A flat cage over `size` (along x and y, its corner at the origin): `spans` squares each way,
    /// degree `degree` (odd) both ways, the cage's points even and the sheet exactly the rectangle.
    ///
    /// # Errors
    ///
    /// [`TSplineError`]: a size, span count or degree the kernel refuses.
    fn tspline_flat_cage(&self, size: [f64; 2], spans: [usize; 2], degree: usize) -> Result<TSplineDef, TSplineError>;
    /// `ts` checked, as the kernel holds it: its points and weights as the kernel reads them back
    /// (a rational kernel keeps weighted points, so a point can come back a rounding apart), its runs
    /// the maximal ones.
    ///
    /// # Errors
    ///
    /// [`TSplineError::Invalid`]: a malformed mesh, or points or weights that do not match it.
    fn tspline_check(&self, ts: &TSplineDef) -> Result<TSplineDef, TSplineError>;
    /// Whether each control point is a frame point: hidden, it follows the cage's edge.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`].
    fn tspline_frame_vertices(&self, ts: &TSplineDef) -> Result<Vec<bool>, TSplineError>;
    /// The cage's lines, as pairs of control point indices.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`].
    fn tspline_cage_lines(&self, ts: &TSplineDef) -> Result<Vec<[usize; 2]>, TSplineError>;
    /// The cage's squares, with the surface's point at each one's middle.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`].
    fn tspline_cage_squares(&self, ts: &TSplineDef) -> Result<Vec<CageSquare>, TSplineError>;
    /// `delta`, one move per control point, with the frame points' moves set so the edge follows
    /// the cage's edge points.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`].
    fn tspline_edge_shares(&self, ts: &TSplineDef, delta: &mut [Vec3]) -> Result<(), TSplineError>;
    /// `ts` with the squares that hold the parameter points `squares` split in four: a cross in
    /// each, the new points on the cage.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`]; a point in no square.
    fn tspline_split(&self, ts: &TSplineDef, squares: &[[f64; 2]]) -> Result<TSplineDef, TSplineError>;
    /// `ts` with the squares that hold the parameter points `squares` made one: two or more that
    /// make a rectangle.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`]; squares that do not make a rectangle.
    fn tspline_merge(&self, ts: &TSplineDef, squares: &[[f64; 2]]) -> Result<TSplineDef, TSplineError>;
    /// `ts` as a surface body: an open shell of faces whose normals follow `∂S/∂s × ∂S/∂t`. With
    /// `one_face`, the grid lines are first carried across so the sheet is one tensor face.
    ///
    /// # Errors
    ///
    /// The kernel's refusal of the T-spline or of the sheet it makes.
    fn tspline_sheet(&self, ts: &TSplineDef, one_face: bool) -> Result<Self::Form, Self::Error>;
}
