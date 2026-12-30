//! Eigenvalues and eigenvectors of a small symmetric matrix by cyclic Jacobi rotations
//! (Numerical Recipes `jacobi`, SMLib's `EigenSystemJacobiSolver`). The arithmetic is solidcore's
//! `geom::matrix::Matrix::eigen_system_jacobi` on a 3×3 matrix, operation for operation, so the
//! two give the same bits; a test in `solidcore-kernel` pins them together.

use crate::vector::non_negative_sqrt;

/// The sweeps the solver makes before it gives up.
pub const JACOBI_MAX_SWEEPS: usize = 50;

/// An off-diagonal sum below this has converged, and two entries within it are equal.
const EFF_ZERO: f64 = 1.0e-12;

fn is_zero(a: f64) -> bool {
    a.abs() <= EFF_ZERO
}

/// Why [`symmetric`] gives no answer. Its words are the kernel's for the same failure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EigenRefused {
    /// A pair of entries across the diagonal differs by more than `1e-12` (or is not a number).
    NotSymmetric,
    /// The off-diagonal sum was not below `1e-12` after every sweep.
    NotConverged {
        /// The sweeps made.
        sweeps: usize,
        /// The off-diagonal sum the last sweep began with.
        off_diagonal: f64,
    },
}

impl std::fmt::Display for EigenRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotSymmetric => f.write_str("the matrix is not symmetric"),
            Self::NotConverged {
                sweeps,
                off_diagonal,
            } => write!(
                f,
                "the Jacobi sweeps did not converge after {sweeps} sweeps (off-diagonal sum {off_diagonal:e})"
            ),
        }
    }
}

impl std::error::Error for EigenRefused {}

/// A symmetric N×N matrix's eigen system.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eigen<const N: usize> {
    /// The eigenvalues, ascending.
    pub values: [f64; N],
    /// `vectors[row][column]`: column `c` is the eigenvector of `values[c]`.
    pub vectors: [[f64; N]; N],
    /// The Jacobi rotations made.
    pub rotations: u64,
}

/// A symmetric 3×3 matrix's eigen system.
pub type Eigen3 = Eigen<3>;

/// `ROTATE(a, i, j, k, l)`.
#[allow(clippy::indexing_slicing)] // callers pass indices below N
fn rotate<const N: usize>(
    a: &mut [[f64; N]; N],
    s: f64,
    tau: f64,
    (i, j): (usize, usize),
    (k, l): (usize, usize),
) {
    let g = a[i][j];
    let h = a[k][l];
    a[i][j] = g - s * (h + g * tau);
    a[k][l] = h + s * (g - h * tau);
}

/// Sorts the eigenvalues ascending (a selection sort), swapping the matching eigenvector columns.
#[allow(clippy::indexing_slicing)] // every index is below N
fn sort<const N: usize>(d: &mut [f64; N], v: &mut [[f64; N]; N]) {
    for i in 0..N.saturating_sub(1) {
        let d_i = d[i];
        let mut d_min = d_i;
        let mut j_min = i;
        for (j, &d_j) in d.iter().enumerate().skip(i + 1) {
            if d_j < d_min {
                d_min = d_j;
                j_min = j;
            }
        }
        if d_min != d_i {
            d.swap(i, j_min);
            for row in v.iter_mut() {
                row.swap(i, j_min);
            }
        }
    }
}

/// The eigenvalues (ascending) and eigenvectors of the symmetric 3×3 matrix `a`
/// (`a[row][column]`).
///
/// # Errors
///
/// As [`symmetric`].
pub fn symmetric3(a: [[f64; 3]; 3]) -> Result<Eigen3, EigenRefused> {
    symmetric(a)
}

/// The eigenvalues (ascending) and eigenvectors of the symmetric matrix `a` (`a[row][column]`).
/// It works to an absolute `1e-12`, so a caller scales its matrix to entries of about one.
///
/// # Errors
///
/// [`EigenRefused::NotSymmetric`] when an entry and its mirror differ by more than `1e-12`;
/// [`EigenRefused::NotConverged`] when the off-diagonal sum is not below `1e-12` after
/// [`JACOBI_MAX_SWEEPS`] sweeps.
// Every index is below N; the loops keep the solver's own index order.
#[allow(clippy::indexing_slicing, clippy::needless_range_loop)]
pub fn symmetric<const N: usize>(mut a: [[f64; N]; N]) -> Result<Eigen<N>, EigenRefused> {
    // row by row, stopping at the first pair that differs (NaN differs)
    if !(0..N).all(|ii| (ii + 1..N).all(|jj| is_zero(a[ii][jj] - a[jj][ii]))) {
        return Err(EigenRefused::NotSymmetric);
    }
    let mut v: [[f64; N]; N] =
        std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1.0 } else { 0.0 }));
    let mut rotations: u64 = 0;
    let mut d: [f64; N] = std::array::from_fn(|i| a[i][i]);
    let mut b = d;
    let mut z = [0.0; N];

    let mut off_diagonal = 0.0;
    for i in 0..JACOBI_MAX_SWEEPS {
        // sum of the upper off-diagonal magnitudes
        let mut sm = 0.0;
        for ip in 0..N.saturating_sub(1) {
            for iq in ip + 1..N {
                sm += a[ip][iq].abs();
            }
        }

        off_diagonal = sm;

        // normal exit relying on quadratic convergence
        if sm < EFF_ZERO {
            sort(&mut d, &mut v);
            return Ok(Eigen {
                values: d,
                vectors: v,
                rotations,
            });
        }

        let tresh = if i < 3 {
            0.2 * sm / ((N * N) as f64)
        } else {
            0.0
        };

        for ip in 0..N {
            for iq in ip + 1..N {
                let a_pq = a[ip][iq];
                let g = 100.0 * a_pq.abs();
                let d_p = d[ip];
                let d_q = d[iq];

                // after four sweeps, skip the rotation if the off-diagonal element is small
                if i >= 3
                    && is_zero((d_p.abs() + g) - d_p.abs())
                    && is_zero((d_q.abs() + g) - d_q.abs())
                {
                    a[ip][iq] = 0.0;
                } else if a_pq.abs() > tresh {
                    let mut h = d_q - d_p;
                    let mut t;
                    if is_zero((h.abs() + g) - h.abs()) {
                        t = a_pq / h;
                    } else {
                        let theta = h / 2.0 / a_pq;
                        t = 1.0 / (theta.abs() + non_negative_sqrt(1.0 + theta * theta));
                        if theta < 0.0 {
                            t = -t;
                        }
                    }
                    let c = 1.0 / non_negative_sqrt(1.0 + t * t);
                    let s = t * c;
                    let tau = s / (1.0 + c);
                    h = t * a_pq;
                    z[ip] -= h;
                    z[iq] += h;
                    d[ip] -= h;
                    d[iq] += h;
                    a[ip][iq] = 0.0;

                    for j in 0..ip {
                        rotate(&mut a, s, tau, (j, ip), (j, iq));
                    }
                    for j in ip + 1..iq {
                        rotate(&mut a, s, tau, (ip, j), (j, iq));
                    }
                    for j in iq + 1..N {
                        rotate(&mut a, s, tau, (ip, j), (iq, j));
                    }
                    for row in 0..N {
                        rotate(&mut v, s, tau, (row, ip), (row, iq));
                    }
                    rotations += 1;
                }
            }
        }

        // update d with the sum of t*a[p][q] and reinit z
        for ((bi, di), zi) in b.iter_mut().zip(d.iter_mut()).zip(z.iter_mut()) {
            *bi += *zi;
            *di = *bi;
            *zi = 0.0;
        }
    }

    Err(EigenRefused::NotConverged {
        sweeps: JACOBI_MAX_SWEEPS,
        off_diagonal,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_diagonal_matrix_sorts_its_values_and_columns() {
        let e = symmetric3([[3.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 2.0]]).unwrap();
        assert_eq!(e.values, [1.0, 2.0, 3.0]);
        assert_eq!(
            e.vectors,
            [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
        assert_eq!(e.rotations, 0);
    }

    #[test]
    fn a_rotation_diagonalises_and_an_asymmetric_matrix_is_refused() {
        let e = symmetric3([[2.0, 1.0, 0.0], [1.0, 2.0, 0.0], [0.0, 0.0, 5.0]]).unwrap();
        assert!((e.values[0] - 1.0).abs() < 1e-14 && (e.values[1] - 3.0).abs() < 1e-14);
        assert_eq!(e.values[2], 5.0);
        assert_eq!(
            symmetric3([[1.0, 2.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
            Err(EigenRefused::NotSymmetric)
        );
        assert_eq!(
            symmetric3([[1.0, f64::NAN, 0.0], [f64::NAN, 1.0, 0.0], [0.0, 0.0, 1.0]]),
            Err(EigenRefused::NotSymmetric)
        );
    }

    /// The 4×4 matrix with `a` on the diagonal and `b` everywhere else has the eigenvalue
    /// `a + 3b` along (1, 1, 1, 1) and `a - b` three times across it.
    #[test]
    fn a_larger_matrix_is_solved_too() {
        let e = symmetric::<4>(std::array::from_fn(|i| {
            std::array::from_fn(|j| if i == j { 2.0 } else { 0.5 })
        }))
        .unwrap();
        for (got, want) in e.values.into_iter().zip([1.5, 1.5, 1.5, 3.5]) {
            assert!((got - want).abs() < 1e-14, "{:?}", e.values);
        }
        let along = e.vectors.map(|row| row[3]);
        assert!(
            along
                .iter()
                .all(|x| (x.abs() - 0.5).abs() < 1e-14 && x * along[0] > 0.0)
        );
    }
}
