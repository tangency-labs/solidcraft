//! Lattices: strut lattices and network gyroids that fill a box, as a closed triangle mesh with a
//! proved distance bound and a proved volume, for printing.
//!
//! STL and 3MF preserve the certificate for an unchanged lattice exported in its own frame,
//! at the root or in a component at identity placement. For text exports the bound applies to the
//! vertex coordinates recovered by parsing the file as 32-bit or 64-bit floats.
//! A lattice in a component at non-identity placement exports as an ordinary mesh, even if the
//! component was already placed when the lattice was created. Body transfers, native links and
//! geometry edits also export as ordinary meshes.
//!
//! The two bounds describe the exact solid represented by the original mesh:
//!
//! - [`LatticeMesh::deviation()`]: every point of the mesh is within this distance of the solid's
//!   surface, and every point of the surface within it of the mesh.
//! - [`LatticeMesh::volume()`]: the solid's volume lies in this range, so its mass is the range
//!   times the material's density.
//!
//! # What fills the box
//! - [`Fill::Struts`]: a strut lattice of one of the [`CellKind`]s, cell size `a`, with a strut
//!   radius that is constant or graded ([`Grade`]). See [`cell`] for the cells.
//! - [`Fill::Gyroid`]: a network gyroid of period `a`, the side `g <= c` of the level `c`, which is
//!   constant or graded.
//!
//! Both are anchored at the box's lower corner, so a box a whole number of cells wide holds whole
//! cells. The method is in [`mesh`]; the two fields and their bounds in [`field`].
//!
//! Inputs are hostile: every number is checked, and each build has a fixed work budget. A grid that
//! would need more is refused, never returned without its proof.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod cell;
mod error;
mod exact;
mod field;
mod grade;
mod mesh;
mod trig;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

/// The plain point a lattice's corners and grades are given in.
pub use cad_values::Vec3;
pub use cell::CellKind;
pub use error::LatticeError;
pub use grade::Grade;

use field::{Field, Gyroid, Lattice, Region, Solid};

/// The largest coordinate, size or value, in millimetres.
const MAX_COORD: f64 = 1e5;
/// The smallest cell size or gyroid period, in millimetres.
const MIN_SIZE: f64 = 0.01;
/// The finest tolerance, in millimetres.
const MIN_TOLERANCE: f64 = 1e-4;
/// The largest gyroid level: `g` lies in `[-3/2, 3/2]`, so a level past it fills the box or
/// leaves it empty.
const MAX_LEVEL: f64 = 1.5;

/// What fills the box.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Fill {
    /// A strut lattice.
    Struts {
        /// The cell repeated.
        cell: CellKind,
        /// The cell's edge, in millimetres.
        size: f64,
        /// The strut radius, in millimetres.
        radius: Grade,
    },
    /// A network gyroid.
    Gyroid {
        /// The period, in millimetres.
        period: f64,
        /// The level `c`: the solid is where `g <= c`.
        level: Grade,
    },
}

/// A lattice body: what fills it, the box, and the tolerance of its mesh.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LatticeSpec {
    /// What fills the box.
    pub fill: Fill,
    /// The box's lower corner, in millimetres; the lattice is anchored here.
    pub min: Vec3,
    /// The box's upper corner, in millimetres.
    pub max: Vec3,
    /// The largest distance allowed between the mesh and the exact surface, in millimetres.
    pub tolerance: f64,
}

/// Caps on the work of one build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Limits {
    /// The most grid boxes classified, over every pass.
    max_cells: usize,
    /// The most mesh vertices.
    max_vertices: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_cells: 8_000_000, max_vertices: 4_000_000 }
    }
}

/// A closed, outward-wound triangle mesh of a lattice body, and what is proved about it.
#[derive(Clone, Debug, PartialEq)]
pub struct LatticeMesh {
    /// Vertex positions in millimetres. Each is exactly a float in the definition frame.
    positions: Vec<[f32; 3]>,
    /// Triangles, wound counter-clockwise seen from outside.
    triangles: Vec<[u32; 3]>,
    /// The proved two-sided distance between the mesh and the exact surface, in millimetres, at
    /// most the tolerance asked for.
    deviation: f64,
    /// The proved lower and upper bounds of the exact solid's volume, in cubic millimetres.
    volume: [f64; 2],
}

impl LatticeMesh {
    /// The stored vertex coordinates, in millimetres.
    #[must_use]
    pub fn positions(&self) -> &[[f32; 3]] {
        &self.positions
    }

    /// The proved two-sided distance bound in millimetres.
    #[must_use]
    pub fn deviation(&self) -> f64 {
        self.deviation
    }

    /// The proved volume enclosure in cubic millimetres.
    #[must_use]
    pub fn volume(&self) -> [f64; 2] {
        self.volume
    }

    /// The vertex positions as points in millimetres, each the float it was exactly.
    #[must_use]
    pub fn points(&self) -> Vec<Vec3> {
        self.positions.iter().map(|p| Vec3 { x: f64::from(p[0]), y: f64::from(p[1]), z: f64::from(p[2]) }).collect()
    }

    /// The triangles' vertex indices, wound counter-clockwise seen from outside.
    #[must_use]
    pub fn indices(&self) -> &[[u32; 3]] {
        &self.triangles
    }
}

impl LatticeSpec {
    fn validate(&self) -> Result<(), LatticeError> {
        let corners = [self.min.x, self.min.y, self.min.z, self.max.x, self.max.y, self.max.z];
        if !corners.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD) {
            return Err(LatticeError::Parameter(format!("the box's corners must be finite and within {MAX_COORD} mm of the origin")));
        }
        if !(self.min.x < self.max.x && self.min.y < self.max.y && self.min.z < self.max.z) {
            return Err(LatticeError::Parameter("the box's upper corner must be above its lower corner on every axis".into()));
        }
        if !(self.tolerance.is_finite() && (MIN_TOLERANCE..=MAX_COORD).contains(&self.tolerance)) {
            return Err(LatticeError::Parameter(format!("the tolerance must be from {MIN_TOLERANCE} to {MAX_COORD} mm, not {}", self.tolerance)));
        }
        let size_ok = |v: f64| v.is_finite() && (MIN_SIZE..=MAX_COORD).contains(&v);
        match self.fill {
            Fill::Struts { size, radius, .. } => {
                if !size_ok(size) {
                    return Err(LatticeError::Parameter(format!("the cell size must be from {MIN_SIZE} to {MAX_COORD} mm, not {size}")));
                }
                radius.validate("strut radius")?;
                let (low, high) = radius.range();
                if !(low > 0.0) {
                    return Err(LatticeError::Parameter(format!("the strut radius must be positive everywhere, not {low}")));
                }
                if !(high < 0.5 * size) {
                    return Err(LatticeError::Parameter(format!(
                        "the strut radius must be less than half the cell size ({} mm), not {high}: the search checks only the current cell and its neighbours",
                        0.5 * size
                    )));
                }
            }
            Fill::Gyroid { period, level } => {
                if !size_ok(period) {
                    return Err(LatticeError::Parameter(format!("the gyroid period must be from {MIN_SIZE} to {MAX_COORD} mm, not {period}")));
                }
                level.validate("gyroid level")?;
                let (low, high) = level.range();
                if !(-MAX_LEVEL < low && high < MAX_LEVEL) {
                    return Err(LatticeError::Parameter(format!(
                        "the gyroid level must stay between -{MAX_LEVEL} and {MAX_LEVEL}: past them the gyroid fills the box or leaves it empty"
                    )));
                }
            }
        }
        Ok(())
    }

    fn solid(&self) -> Solid {
        let anchor = [self.min.x, self.min.y, self.min.z];
        let field = match self.fill {
            Fill::Struts { cell, size, radius } => Field::Struts(Lattice::new(cell, size, anchor, radius)),
            Fill::Gyroid { period, level } => Field::Gyroid(Box::new(Gyroid::new(period, anchor, level))),
        };
        Solid { field, region: Region { min: anchor, max: [self.max.x, self.max.y, self.max.z] } }
    }
}

/// Builds the mesh of a lattice body, with its proved deviation and volume.
///
/// # Errors
///
/// A refused parameter, a build past its work budget, a region too far out for the grid, a gyroid
/// grid point that cannot be decided, a box that holds no material, or caller cancellation.
pub fn build_with_cancel(spec: &LatticeSpec, cancelled: impl Fn() -> bool) -> Result<LatticeMesh, LatticeError> {
    build_with_limits(spec, &Limits::default(), cancelled)
}

fn build_with_limits(spec: &LatticeSpec, limits: &Limits, cancelled: impl Fn() -> bool) -> Result<LatticeMesh, LatticeError> {
    check_cancel(&cancelled)?;
    spec.validate()?;
    mesh::mesh(&spec.solid(), spec.tolerance, limits, &cancelled)
}

fn check_cancel(cancelled: &dyn Fn() -> bool) -> Result<(), LatticeError> {
    if cancelled() { Err(LatticeError::Cancelled) } else { Ok(()) }
}
