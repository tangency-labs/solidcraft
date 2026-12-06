//! The cells a strut lattice repeats.
//!
//! A lattice of cell size `a` is the set of struts from `a (k + n_i)` to `a (k + n_j)` over
//! every integer vector `k`, where each pair `(n_i, n_j)` is a strut of the cell's template, in
//! cell units. The templates below are reduced: a strut that lies in a cell's upper face is the
//! same segment as a strut of the neighbouring cell's lower face, so it is listed once. The reduced
//! template makes exactly the same infinite set of struts as the full one (`tests.rs` expands both).
//!
//! Every strut of a template lies in the closed unit cube, and every cell corner is the end of a
//! strut. A point is at most `a sqrt(3) / 2` from the nearest corner of its cell, so it is less
//! than one cell from a strut. A strut in a cell that is not the point's own or one of its 26
//! neighbours is at least one cell away, so the strut nearest a point lies in those 27 cells.

use serde::{Deserialize, Serialize};

/// Which cell a strut lattice repeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellKind {
    /// Struts along the cube's 12 edges.
    Cubic,
    /// Struts from the cube's centre to its 8 corners.
    BodyCentred,
    /// Struts from each face's centre to the face's 4 corners.
    FaceCentred,
    /// The face-centred struts, and struts joining the centres of neighbouring faces.
    Octet,
}

/// A strut of a template: its two ends in half cell units, so `[1, 1, 1]` is the cell's centre.
pub(crate) type HalfStrut = [[i32; 3]; 2];

fn corner(bits: usize) -> [i32; 3] {
    std::array::from_fn(|axis| if (bits >> axis) & 1 == 1 { 2 } else { 0 })
}

fn face_centre(axis: usize, upper: bool) -> [i32; 3] {
    std::array::from_fn(|i| if i == axis { if upper { 2 } else { 0 } } else { 1 })
}

impl CellKind {
    /// Every kind, in a fixed order.
    #[cfg(test)]
    pub(crate) const ALL: &[CellKind] = &[CellKind::Cubic, CellKind::BodyCentred, CellKind::FaceCentred, CellKind::Octet];

    /// The reduced template's struts, in half cell units.
    pub(crate) fn struts(self) -> Vec<HalfStrut> {
        let mut struts = Vec::new();
        match self {
            CellKind::Cubic => {
                for axis in 0..3 {
                    struts.push([corner(0), corner(1 << axis)]);
                }
            }
            CellKind::BodyCentred => {
                for bits in 0..8 {
                    struts.push([[1, 1, 1], corner(bits)]);
                }
            }
            CellKind::FaceCentred | CellKind::Octet => {
                for axis in 0..3 {
                    for bits in 0..8 {
                        if (bits >> axis) & 1 == 0 {
                            struts.push([face_centre(axis, false), corner(bits)]);
                        }
                    }
                }
                if self == CellKind::Octet {
                    for a in 0..3 {
                        for b in (a + 1)..3 {
                            for upper_a in [false, true] {
                                for upper_b in [false, true] {
                                    struts.push([face_centre(a, upper_a), face_centre(b, upper_b)]);
                                }
                            }
                        }
                    }
                }
            }
        }
        struts
    }
}
