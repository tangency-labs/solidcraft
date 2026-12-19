//! Whether one extension parameter means one distance all along a side
//! ([`Surface::distance_is_uniform`]).
//!
//! [`Surface::extended_by_distance`] solves one extension parameter so that the length across
//! the side at its middle is the distance. Every point of the new edge then lies the distance
//! from the old one, across the surface, exactly when two things hold: the same parameter makes
//! the same length on every row across the side (every row is one row moved by a motion the
//! construction commutes with), and those rows are the surface's shortest paths from the side,
//! square to it, so a row's length is the distance across the surface.
//!
//! - **Natural** continues each row's homogeneous polynomial, which is linear in the net: the
//!   extension's row at any point of the side is the continuation of the surface's own row
//!   there. Rows that are one row moved (turned, translated, weighted as one) are continued
//!   as that row moved.
//! - **Tangent, Curvature and Ruled** are built from each control row's own Euclidean shape
//!   (the mirror normal to its last leg, its end tangent, its end weight ratio). They commute
//!   with a translation of rows and with a row's homogeneous points scaled as one, and with
//!   nothing that stretches a row: a surface of revolution's control rows between its sections
//!   are its generator stretched away from the axis, so their mirrors are not one mirror
//!   turned.
//! - **Square rows.** A surface `R(r) + T(s)`, its rows `R` translated along `T`, has the
//!   distance `|R'|^2 dr^2 + |T'|^2 ds^2` across it where every leg of `R` is square to every
//!   leg of `T`: its rows are then its shortest paths from the side, and one length on each is
//!   one distance from the side. Every construction keeps the extended row in the affine span
//!   of the source row (a continued polynomial's points are affine combinations of its last
//!   span's; a mirror's plane is normal to a leg of the row; a ruled line runs along its end
//!   tangent), so squareness proved on the source's net holds on the extension. A surface
//!   swept at a slant (rows translated along a direction not square to them) is not uniform:
//!   its rows meet the side at a slant, and the distance across is shorter than their length.
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion.

use super::{round_the_axis, Continuity, Local, H};
use crate::blend::fillet_section::station::as_b_spline;
use crate::error::Result;
use crate::geom::expansion::{add_mul_into, product, scale, sign, sub};
use crate::kernel::Kernel;
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};

impl Surface {
    /// Whether the distance [`Surface::extended_by_distance`] meets at the middle of side
    /// `side` (continued as `how` says) is met all along it: every point of the new edge the
    /// distance from the old one across the surface (module docs).
    ///
    /// - a cone or cylinder: along its lines (its generators, each the shortest path from the
    ///   circle it leaves, widened as itself); a cylinder round its axis too (its circles, one
    ///   translated along the axis, square to it);
    /// - a sphere, torus or surface of revolution whose generator lies on a meridian plane:
    ///   along its generator, continued Natural (its rows one generator turned, each square to
    ///   the parallels); not for a generator off that plane, whose rows cross the parallels at
    ///   a slant, nor for another continuation, whose rows between sections are the generator
    ///   stretched, nor round the axis, whose circles differ in radius;
    /// - a plane: always (its parameter axes square, widened as itself);
    /// - a surface of extrusion: both ways where its generator is square to its extrusion,
    ///   proved exactly on the generator's own net (its rows are that generator translated by
    ///   construction; the made net's translated points round, so it is not read there);
    /// - a B-spline: where the rows across the side are translates of one another, square to
    ///   the direction they are translated in, proved on the net exactly (the module's
    ///   `rows_are_square_translates`); a net that differs from that by any rounding is not
    ///   uniform;
    /// - any other kind (an offset surface, a blend, a ball patch, a STEP or in-volume
    ///   surface): not uniform.
    ///
    /// It errs only towards "not uniform": a caller then takes a route that measures the
    /// distance all along the side.
    ///
    /// # Errors
    ///
    /// Those of reading the surface's B-spline form ([`as_b_spline`]).
    pub fn distance_is_uniform(&self, k: &Kernel, side: BoxSide, how: Continuity) -> Result<bool> {
        let along_generator = round_the_axis(self, side) == Some(false);
        Ok(match self.kind() {
            // its parameter axes square (an orthonormal placement), widened as itself
            SurfaceKind::Plane(_) => true,
            SurfaceKind::Cone(c) => along_generator || c.is_cylinder(),
            SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) => {
                along_generator && how == Continuity::Natural
            }
            // its rows are square to the parallels only where its generator lies on a meridian
            // plane (as the surface itself decides it on construction)
            SurfaceKind::SurfOfRevolution(r) => {
                r.planar_generator && along_generator && how == Continuity::Natural
            }
            // its rows one generator translated by construction: square where the generator's
            // own net is square to the extrusion (its translated net's sums round, so a
            // rational generator's would not prove even a right cylinder)
            SurfaceKind::SurfOfExtrusion(e) => {
                let along = e.extrusion_vec;
                e.generator_net().is_some_and(|net| {
                    legs_square_to(&net, &[vec![along.x], vec![along.y], vec![along.z]])
                })
            }
            SurfaceKind::BSpline(_) => {
                // the form the extension continues, as `extended_by_distance` reads it
                match as_b_spline(k, self)? {
                    Some(form) => form
                        .gw_nurb()
                        .and_then(|net| Local::of(net, side).ok())
                        .is_some_and(|l| rows_are_square_translates(&l.rows)),
                    None => false,
                }
            }
            _ => false,
        })
    }
}

/// `a b c d` as an expansion, or none out of range.
fn product4(a: f64, b: f64, c: f64, d: f64) -> Option<Vec<f64>> {
    scale(&scale(&product(a, b)?, c)?, d)
}

/// `a b - c d` as an expansion, or none out of range.
fn cross_diff(a: f64, b: f64, c: f64, d: f64) -> Option<Vec<f64>> {
    Some(sub(&product(a, b)?, &product(c, d)?))
}

/// [`translates`] and [`square_to_their_translation`]: the surface `R(r) + T(s)` with every
/// leg of `R` square to every leg of `T` (module docs).
pub(super) fn rows_are_square_translates(rows: &[Vec<H>]) -> bool {
    translates(rows) && square_to_their_translation(rows)
}

/// Whether `rows` (homogeneous, each along the extended direction) are one row moved in 3D and
/// weighted as one, proved exactly: every row as long as the first; every weight positive and
/// each row's weights the first row's times one factor, `w_ij w_00 = w_i0 w_0j`; and each
/// point `P_ij = H_ij / w_ij` the first row's moved by the vector its first point is,
/// `P_ij - P_0j = P_i0 - P_00`, decided as that equation times `w_ij w_0j w_i0 w_00`, a sum of
/// products of four, in exact expansions (a product out of their range is not proved, so not a
/// translate). Then the surface is `R(r) + T(s)`: its rows translates of the first, continued
/// by every construction as the first is, moved.
pub(super) fn translates(rows: &[Vec<H>]) -> bool {
    let Some((first, rest)) = rows.split_first() else {
        return false;
    };
    let Some(&h00) = first.first() else {
        return false;
    };
    let positive = |h: &H| h[3] > 0.0 && h[3].is_finite();
    if !first.iter().all(positive) {
        return false;
    }
    let w00 = h00[3];
    rest.iter().all(|row| {
        let Some(&hi0) = row.first() else {
            return false;
        };
        let wi0 = hi0[3];
        row.len() == first.len()
            && row.iter().all(positive)
            && row.iter().zip(first).all(|(&hij, &h0j)| {
                let (wij, w0j) = (hij[3], h0j[3]);
                let weighted = cross_diff(wij, w00, wi0, w0j).is_some_and(|e| sign(&e) == 0);
                weighted
                    && hij
                        .iter()
                        .zip(h00)
                        .zip(hi0)
                        .zip(h0j)
                        .take(3)
                        .all(|(((&a, b), x), y)| {
                            let terms = (
                                product4(a, w0j, wi0, w00),
                                product4(y, wij, wi0, w00),
                                product4(x, wij, w0j, w00),
                                product4(b, wij, w0j, wi0),
                            );
                            match terms {
                                (Some(p), Some(q), Some(r), Some(t)) => {
                                    sign(&sub(&sub(&p, &q), &sub(&r, &t))) == 0
                                }
                                _ => false,
                            }
                        })
            })
    })
}

/// Whether every leg of the first of `rows` is square to the vector each other row is moved
/// by, proved exactly: `(P_0k - P_00) . (P_i0 - P_00) = 0` for every point `k` of the first row
/// and every row `i`, decided as that dot product times `w_00^2 w_0k w_i0`, in exact
/// expansions. With [`translates`], every leg of `R` is square to every leg of `T`.
pub(super) fn square_to_their_translation(rows: &[Vec<H>]) -> bool {
    let Some((first, rest)) = rows.split_first() else {
        return false;
    };
    rest.iter().all(|row| {
        row.first()
            .and_then(|&h| from_first(first, h))
            .is_some_and(|t| legs_square_to(first, &t))
    })
}

/// `w_00 H - w H_00`, coordinate by coordinate, of the homogeneous point `h` and the first of
/// `row`: the point less the first, times `w_00 w`, in exact expansions; none for an empty row
/// or a product out of their range.
fn from_first(row: &[H], h: H) -> Option<[Vec<f64>; 3]> {
    let &h00 = row.first()?;
    let w00 = h00[3];
    Some([
        cross_diff(w00, h[0], h[3], h00[0])?,
        cross_diff(w00, h[1], h[3], h00[1])?,
        cross_diff(w00, h[2], h[3], h00[2])?,
    ])
}

/// Whether every leg of `row` (homogeneous; from its first point to each other) is square to
/// the vector `t` (an exact expansion per coordinate), proved exactly: each dot product, times
/// the legs' positive weights, zero in exact expansions. A row of no legs is square to anything;
/// an empty row or a product out of range is not proved.
fn legs_square_to(row: &[H], t: &[Vec<f64>; 3]) -> bool {
    if row.is_empty() || !row.iter().all(|h| h[3] > 0.0 && h[3].is_finite()) {
        return false;
    }
    row.iter().skip(1).all(|&h| {
        let Some(leg) = from_first(row, h) else {
            return false;
        };
        let mut dot = Vec::new();
        for (a, b) in leg.iter().zip(t) {
            if add_mul_into(&mut dot, a, b).is_none() {
                return false;
            }
        }
        sign(&dot) == 0
    })
}

#[cfg(test)]
mod tests {
    use super::{square_to_their_translation, translates};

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
    fn rows_weighted_as_one_are_translates() {
        // the second row's homogeneous points are the moved first's times 2
        let p = [[2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0]];
        let a = row(&p, &[1.0, 0.5, 1.0]);
        let b = row(&p.map(|q| [q[0], q[1], 4.0]), &[2.0, 1.0, 2.0]);
        assert!(translates(&[a, b]));
    }

    #[test]
    fn rows_moved_square_to_their_legs_are_square() {
        // a quarter circle in z = 0, moved up z: square; moved up z and along x: at a slant
        let w = [1.0, 0.5, 1.0];
        let p = [[2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0]];
        let a = row(&p, &w);
        let up = row(&p.map(|q| [q[0], q[1], 4.0]), &w);
        assert!(square_to_their_translation(&[a.clone(), up]));
        let slant = row(&p.map(|q| [q[0] + 1.0, q[1], 4.0]), &w);
        assert!(translates(&[a.clone(), slant.clone()]));
        assert!(!square_to_their_translation(&[a, slant]));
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
