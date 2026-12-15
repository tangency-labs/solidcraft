//! Whether one extension parameter means one distance all along a side
//! ([`Surface::distance_is_uniform`]).
//!
//! [`Surface::extended_by_distance`] solves one extension parameter so that the length across
//! the side at its middle is the distance. That is the distance everywhere along the side
//! exactly when every row across the side is carried onto every other by a motion that the
//! construction commutes with: then the same parameter makes the same length on each.
//!
//! - **Natural** continues each row's homogeneous polynomial, which is linear in the net: the
//!   extension's row at any point of the side is the continuation of the surface's own row
//!   there. Rows that are one row moved (turned, translated, weighted as one) are continued
//!   as that row moved.
//! - **Tangent, Curvature and Ruled** are built from each control row's own Euclidean shape
//!   (the mirror normal to its last leg, its end tangent, its end weight ratio). They commute
//!   with a translation of rows that keeps their weights, and with nothing that stretches a
//!   row: a surface of revolution's control rows between its sections are its generator
//!   stretched away from the axis, so their mirrors are not one mirror turned.
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion.

use super::{round_the_axis, Continuity, Local, H};
use crate::error::Result;
use crate::geom::expansion::{two_product, two_sum};
use crate::kernel::Kernel;
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};

impl Surface {
    /// Whether the distance [`Surface::extended_by_distance`] meets at the middle of side
    /// `side` (continued as `how` says) is met all along it: every row across the side is one
    /// row moved by a motion the construction commutes with (module docs), so the one
    /// extension parameter it solves makes the same length on each.
    ///
    /// - a plane: always (widened as itself);
    /// - a cone or cylinder: along its generators (its lines, widened as itself); a cylinder
    ///   round its axis too (its circles, one translated along the axis);
    /// - a sphere, torus or surface of revolution: along its generator, continued Natural (its
    ///   rows one generator turned); not for another continuation, whose rows between sections
    ///   are the generator stretched, nor round the axis, whose circles differ in radius;
    /// - a surface of extrusion: both ways (its rows one generator translated, or one line);
    /// - a B-spline: where its rows across the side are translates of one another, proved on
    ///   its net exactly (the same weights, and every point of a row the first row's moved by
    ///   one vector, each difference and product checked free of rounding); a row that differs
    ///   from that by any rounding is not uniform.
    /// - any other kind (an offset surface, a blend, a ball patch, a STEP or in-volume
    ///   surface): not uniform.
    ///
    /// It errs only towards "not uniform": a caller then takes a route that measures the
    /// distance all along the side.
    ///
    /// # Errors
    ///
    /// Those of reading a B-spline's form.
    pub fn distance_is_uniform(&self, k: &Kernel, side: BoxSide, how: Continuity) -> Result<bool> {
        let along_generator = round_the_axis(self, side) == Some(false);
        Ok(match self.kind() {
            SurfaceKind::Plane(_) | SurfaceKind::SurfOfExtrusion(_) => true,
            SurfaceKind::Cone(c) => along_generator || c.is_cylinder(),
            SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) | SurfaceKind::SurfOfRevolution(_) => {
                along_generator && how == Continuity::Natural
            }
            SurfaceKind::BSpline(b) => match b.gw_nurb() {
                Some(net) => Local::of(net, side).is_ok_and(|l| translates(&l.rows)),
                None => false,
            },
            _ => false,
        })
    }
}

/// Whether `rows` (homogeneous, each along the extended direction) are translates of the first
/// in 3D, proved exactly: every row as long as the first, with its weights bit for bit, and each
/// point `P_ij = H_ij / w_j` moved from the first row's by the vector its first point is,
/// `P_ij - P_0j = P_i0 - P_00`, decided without rounding:
///
/// - where the point's weight is the first point's (every point of a polynomial net), as the
///   sums `H_ij + H_00` and `H_i0 + H_0j`, each an exact pair (sum and rounding error) that is
///   equal exactly when the sums are;
/// - otherwise as `(H_ij - H_0j) w_0 = (H_i0 - H_00) w_j`, each difference and product free of
///   rounding (a difference or product that rounds is not proved, so not uniform).
pub(super) fn translates(rows: &[Vec<H>]) -> bool {
    let Some((first, rest)) = rows.split_first() else {
        return false;
    };
    let Some(&h00) = first.first() else {
        return false;
    };
    let w0 = h00[3];
    // the exact difference a - b, or none where it rounds
    let diff = |a: f64, b: f64| {
        let (s, e) = two_sum(a, -b);
        (s.is_finite() && e == 0.0).then_some(s)
    };
    // the exact product a b, or none where it rounds
    let prod = |a: f64, b: f64| two_product(a, b).and_then(|(p, e)| (e == 0.0).then_some(p));
    rest.iter().all(|row| {
        let Some(&hi0) = row.first() else {
            return false;
        };
        row.len() == first.len()
            && row.iter().zip(first).all(|(&hij, &h0j)| {
                let wj = h0j[3];
                hij[3] == wj
                    && hij.iter().zip(h00).zip(hi0).zip(h0j).take(3).all(|(((&a, b), x), y)| {
                        if wj == w0 {
                            let (p, q) = (two_sum(a, b), two_sum(x, y));
                            p.0.is_finite() && q.0.is_finite() && p == q
                        } else {
                            match (diff(a, y), diff(x, b)) {
                                (Some(d), Some(t)) => {
                                    matches!((prod(d, w0), prod(t, wj)), (Some(l), Some(r)) if l == r)
                                }
                                _ => false,
                            }
                        }
                    })
            })
    })
}

#[cfg(test)]
mod tests {
    use super::translates;

    fn row(points: &[[f64; 3]], w: &[f64]) -> Vec<[f64; 4]> {
        points
            .iter()
            .zip(w)
            .map(|(p, &w)| [p[0] * w, p[1] * w, p[2] * w, w])
            .collect()
    }

    #[test]
    fn rows_moved_by_one_vector_are_translates() {
        let a = row(
            &[[0.0, 0.0, 0.0], [1.0, 0.5, 0.0], [2.0, 2.0, 0.25]],
            &[1.0, 1.0, 1.0],
        );
        let b = row(
            &[[0.0, 0.0, 3.0], [1.0, 0.5, 3.0], [2.0, 2.0, 3.25]],
            &[1.0, 1.0, 1.0],
        );
        let c = row(
            &[[0.5, -1.0, 6.0], [1.5, -0.5, 6.0], [2.5, 1.0, 6.25]],
            &[1.0, 1.0, 1.0],
        );
        assert!(translates(&[a, b, c]));
    }

    #[test]
    fn rows_whose_differences_round_are_still_translates() {
        // two lines up z, at (0.1, 0.7) and (0.3, 0.2): 0.3 - 0.1 and 0.2 - 0.7 round, but each
        // point of the second is the first's moved by the same vector
        let a = row(&[[0.1, 0.7, 0.0], [0.1, 0.7, 30.0]], &[1.0; 2]);
        let b = row(&[[0.3, 0.2, 0.0], [0.3, 0.2, 30.0]], &[1.0; 2]);
        assert!(translates(&[a, b]));
    }

    #[test]
    fn rational_rows_with_one_weight_row_moved_are_translates() {
        let w = [1.0, 0.5, 1.0];
        let a = row(&[[2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0]], &w);
        let b = row(&[[2.0, 0.0, 4.0], [2.0, 2.0, 4.0], [0.0, 2.0, 4.0]], &w);
        assert!(translates(&[a, b]));
    }

    #[test]
    fn rows_with_other_weights_are_not_translates() {
        let p = [[2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0]];
        let a = row(&p, &[1.0, 0.5, 1.0]);
        let b = row(&p.map(|q| [q[0], q[1], 4.0]), &[1.0, 0.75, 1.0]);
        assert!(!translates(&[a, b]));
    }

    #[test]
    fn a_point_one_ulp_off_is_not_a_translate() {
        let a = row(
            &[[0.0, 0.0, 0.0], [1.0, 0.5, 0.0], [2.0, 2.0, 0.25]],
            &[1.0; 3],
        );
        let mut b = row(
            &[[0.0, 0.0, 3.0], [1.0, 0.5, 3.0], [2.0, 2.0, 3.25]],
            &[1.0; 3],
        );
        b[1][1] = f64::from_bits(b[1][1].to_bits() + 1);
        assert!(!translates(&[a, b]));
    }

    #[test]
    fn rows_that_turn_are_not_translates() {
        let a = row(&[[1.0, 0.0, 0.0], [1.0, 0.0, 1.0]], &[1.0; 2]);
        let b = row(&[[0.0, 1.0, 0.0], [0.0, 1.0, 2.0]], &[1.0; 2]);
        assert!(!translates(&[a, b]));
    }

    #[test]
    fn rows_of_other_lengths_are_not_translates() {
        let a = row(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], &[1.0; 2]);
        let b = row(
            &[[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [2.0, 0.0, 1.0]],
            &[1.0; 3],
        );
        assert!(!translates(&[a, b]));
        assert!(!translates(&[]));
    }
}
