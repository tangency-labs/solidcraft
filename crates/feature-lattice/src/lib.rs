//! Lattices: strut lattices and network gyroids that fill a box, as a closed triangle mesh with a
//! proved distance bound and a proved volume, for printing.
//!
//! The lattice is a mesh body with a certificate for its as-built geometry. A modelling operation
//! that changes the geometry produces an ordinary uncertified mesh. The two bounds describe the
//! exact solid represented by the original mesh:
//!
//! - [`LatticeMesh::deviation`]: every point of the mesh is within this distance of the solid's
//!   surface, and every point of the surface within it of the mesh.
//! - [`LatticeMesh::volume`]: the solid's volume lies in this range, so its mass is the range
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
//! Inputs are hostile: every number is checked, and the work is capped by [`Limits`]. A grid that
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
pub const MAX_COORD: f64 = 1e5;
/// The smallest cell size or gyroid period, in millimetres.
pub const MIN_SIZE: f64 = 0.01;
/// The finest tolerance, in millimetres.
pub const MIN_TOLERANCE: f64 = 1e-4;
/// The largest gyroid level: `g` lies in `[-3/2, 3/2]`, so a level past it fills the box or
/// leaves it empty.
pub const MAX_LEVEL: f64 = 1.5;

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
pub struct Limits {
    /// The most grid boxes classified, over every pass.
    pub max_cells: usize,
    /// The most mesh vertices.
    pub max_vertices: usize,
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
    pub positions: Vec<[f32; 3]>,
    /// Triangles, wound counter-clockwise seen from outside.
    pub triangles: Vec<[u32; 3]>,
    /// The proved two-sided distance between the mesh and the exact surface, in millimetres, at
    /// most the tolerance asked for.
    pub deviation: f64,
    /// The proved lower and upper bounds of the exact solid's volume, in cubic millimetres.
    pub volume: [f64; 2],
    tolerance: f64,
}

impl LatticeMesh {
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

    /// Vertices at file precision, if the placed and encoded facets stay within tolerance.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn export_points(&self, m: &[[f64; 4]; 4], single_precision: bool) -> Option<Vec<Vec3>> {
        use solidcraft_math::interval::Ivl;

        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        if *m == identity {
            return Some(self.points());
        }
        if m.iter().flatten().any(|x| !x.is_finite()) {
            return None;
        }
        let linear = &m[..3];
        let stretch = if linear == &identity[..3] {
            Ivl::from(1.0)
        } else {
            let row_bound = |a: &[f64; 4]| {
                let dot = |b: &[f64; 4]| (0..3).fold(Ivl::from(0.0), |sum, i| sum + Ivl::from(a[i]) * Ivl::from(b[i]));
                linear.iter().fold(Ivl::from(0.0), |sum, b| sum + Ivl::from(dot(b).mag())).hi
            };
            Ivl::from(linear.iter().map(row_bound).fold(0.0, f64::max)).sqrt()
        };
        let placed_bound = stretch * Ivl::from(self.deviation);
        let points: Vec<_> = self
            .positions
            .iter()
            .map(|point| {
                let mut encoded = [0.0; 3];
                let mut error_squared = Ivl::from(0.0);
                for (i, coordinate) in encoded.iter_mut().enumerate() {
                    let linear_part = (0..3).fold(Ivl::from(0.0), |sum, j| sum + Ivl::from(m[j][i]) * Ivl::from(f64::from(point[j])));
                    let placed = linear_part.mid() + m[3][i];
                    *coordinate = if single_precision { f64::from(placed as f32) } else { placed };
                    if !coordinate.is_finite() {
                        return None;
                    }
                    let error = Ivl::from((linear_part + (Ivl::from(m[3][i]) - Ivl::from(*coordinate))).mag());
                    error_squared = error_squared + error * error;
                }
                ((placed_bound + error_squared.sqrt()).hi <= self.tolerance).then(|| Vec3::from(encoded))
            })
            .collect::<Option<_>>()?;
        let mut seen = std::collections::HashSet::with_capacity(points.len());
        if points.iter().any(|p| !seen.insert(<[f64; 3]>::from(*p).map(|x| (x + 0.0).to_bits()))) {
            return None;
        }
        let origin = <[f64; 3]>::from(*points.first()?);
        let mut volume = Ivl::from(0.0);
        for &[a, b, c] in &self.triangles {
            let [a, b, c] = [a, b, c].map(|i| points.get(i as usize).copied().map(<[f64; 3]>::from));
            let (Some(a), Some(b), Some(c)) = (a, b, c) else { return None };
            let u: [Ivl; 3] = std::array::from_fn(|i| Ivl::from(b[i]) - Ivl::from(a[i]));
            let v: [Ivl; 3] = std::array::from_fn(|i| Ivl::from(c[i]) - Ivl::from(a[i]));
            let normal: [Ivl; 3] = std::array::from_fn(|i| {
                let (j, k) = ((i + 1) % 3, (i + 2) % 3);
                u[j] * v[k] - u[k] * v[j]
            });
            if !normal.iter().any(|area| area.lo > 0.0 || area.hi < 0.0) {
                return None;
            }
            for i in 0..3 {
                volume = volume + normal[i] * (Ivl::from(a[i]) - Ivl::from(origin[i]));
            }
        }
        (volume.lo > 0.0 || volume.hi < 0.0).then_some(points)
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
                        "the strut radius must be less than half the cell size ({} mm), not {high}: thicker struts merge into a solid block",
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
/// A refused parameter, a build past `limits`, a region too far out for the grid, a gyroid grid
/// point that cannot be decided, or a box that holds no material ([`LatticeError`]).
pub fn build(spec: &LatticeSpec, limits: &Limits) -> Result<LatticeMesh, LatticeError> {
    build_with_cancel(spec, limits, || false)
}

/// Builds a lattice, stopping with [`LatticeError::Cancelled`] when the caller cancels.
///
/// # Errors
///
/// As [`build`], or cancellation.
pub fn build_with_cancel(spec: &LatticeSpec, limits: &Limits, cancelled: impl Fn() -> bool) -> Result<LatticeMesh, LatticeError> {
    check_cancel(&cancelled)?;
    spec.validate()?;
    if limits.max_cells == 0 || limits.max_vertices < 4 {
        return Err(LatticeError::Parameter("the limits must allow at least one cell and four vertices".into()));
    }
    mesh::mesh(&spec.solid(), spec.tolerance, limits, &cancelled)
}

fn check_cancel(cancelled: &dyn Fn() -> bool) -> Result<(), LatticeError> {
    if cancelled() { Err(LatticeError::Cancelled) } else { Ok(()) }
}
