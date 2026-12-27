//! Small 3-vector and dense linear algebra helpers (js/meshCore.js, js/gaussMap.js).

use solidcraft_math::sort::SliceSort as _;
pub type V3 = [f64; 3];

#[inline]
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline]
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
pub fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline]
pub fn neg(a: V3) -> V3 {
    [-a[0], -a[1], -a[2]]
}
#[inline]
pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
#[inline]
pub fn hypot3(x: f64, y: f64, z: f64) -> f64 {
    (x * x + y * y + z * z).sqrt()
}
pub fn finite3(a: V3) -> bool {
    a.iter().all(|v| v.is_finite())
}

/// Unit vector; [0, 0, 1] for a vector of next to no length.
pub fn normalize(v: V3) -> V3 {
    let n = norm(v);
    if n > 1e-14 { [v[0] / n, v[1] / n, v[2] / n] } else { [0.0, 0.0, 1.0] }
}

/// A unit vector perpendicular to `v` (crossed with the axis `v` is smallest along).
pub fn perp(v: V3) -> V3 {
    let a = [v[0].abs(), v[1].abs(), v[2].abs()];
    let mut i = 0;
    for k in 1..3 {
        if a[k] < a[i] {
            i = k;
        }
    }
    let mut e = [0.0; 3];
    e[i] = 1.0;
    normalize(cross(v, e))
}

/// Eigen-decomposition of a symmetric 3x3 matrix given as [m00, m01, m02, m11, m12, m22] (Jacobi), values ascending.
#[allow(clippy::needless_range_loop)] // rows and columns of one matrix, indexed together
pub fn eigen3(m: [f64; 6]) -> ([f64; 3], [V3; 3]) {
    let mut a = [[m[0], m[1], m[2]], [m[1], m[3], m[4]], [m[2], m[4], m[5]]];
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..100 {
        let (mut off, mut p, mut q) = (0.0f64, 0usize, 1usize);
        for i in 0..3 {
            for j in (i + 1)..3 {
                if a[i][j].abs() > off {
                    off = a[i][j].abs();
                    p = i;
                    q = j;
                }
            }
        }
        if off < 1e-15 {
            break;
        }
        let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
        let t = (if theta >= 0.0 { 1.0 } else { -1.0 }) / (theta.abs() + (1.0 + theta * theta).sqrt());
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;
        let apq = a[p][q];
        a[p][p] -= t * apq;
        a[q][q] += t * apq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;
        for r in 0..3 {
            if r == p || r == q {
                continue;
            }
            let (apr, aqr) = (a[p][r], a[q][r]);
            a[p][r] = c * apr - s * aqr;
            a[r][p] = a[p][r];
            a[q][r] = s * apr + c * aqr;
            a[r][q] = a[q][r];
        }
        for r in 0..3 {
            let (vp, vq) = (v[r][p], v[r][q]);
            v[r][p] = c * vp - s * vq;
            v[r][q] = s * vp + c * vq;
        }
    }
    let mut order = [0usize, 1, 2];
    order.sort_by_erased(|&i, &j| a[i][i].partial_cmp(&a[j][j]).unwrap_or(std::cmp::Ordering::Equal));
    let values = [a[order[0]][order[0]], a[order[1]][order[1]], a[order[2]][order[2]]];
    let vectors = [
        [v[0][order[0]], v[1][order[0]], v[2][order[0]]],
        [v[0][order[1]], v[1][order[1]], v[2][order[1]]],
        [v[0][order[2]], v[1][order[2]], v[2][order[2]]],
    ];
    (values, vectors)
}

/// 3x3 solve by Gaussian elimination with partial pivoting (meshCore.solve3); None when singular.
#[allow(clippy::needless_range_loop)] // rows and columns of one matrix, indexed together
pub fn solve3(a: [[f64; 3]; 3], b: V3) -> Option<V3> {
    let mut m = [[a[0][0], a[0][1], a[0][2], b[0]], [a[1][0], a[1][1], a[1][2], b[1]], [a[2][0], a[2][1], a[2][2], b[2]]];
    for col in 0..3 {
        let mut piv = col;
        for r in (col + 1)..3 {
            if m[r][col].abs() > m[piv][col].abs() {
                piv = r;
            }
        }
        m.swap(col, piv);
        if m[col][col].abs() < 1e-13 {
            return None;
        }
        for r in (col + 1)..3 {
            let f = m[r][col] / m[col][col];
            for c in col..4 {
                m[r][c] -= f * m[col][c];
            }
        }
    }
    let mut x = [0.0; 3];
    for i in (0..3).rev() {
        x[i] = m[i][3];
        for j in (i + 1)..3 {
            x[i] -= m[i][j] * x[j];
        }
        x[i] /= m[i][i];
    }
    Some(x)
}

/// k x k solve with partial pivoting (gaussMap.solveN); None when singular or not finite.
#[allow(clippy::needless_range_loop)] // rows and columns of one matrix, indexed together
pub fn solve_n(a: &[Vec<f64>], b: &[f64]) -> Option<Vec<f64>> {
    let k = b.len();
    let mut m: Vec<Vec<f64>> = a
        .iter()
        .zip(b)
        .map(|(row, &bi)| {
            let mut r = row.clone();
            r.push(bi);
            r
        })
        .collect();
    for c in 0..k {
        let mut p = c;
        for r in (c + 1)..k {
            if m[r][c].abs() > m[p][c].abs() {
                p = r;
            }
        }
        if !(m[p][c].abs() > 1e-300) {
            return None;
        }
        m.swap(c, p);
        for r in (c + 1)..k {
            let f = m[r][c] / m[c][c];
            if f == 0.0 {
                continue;
            }
            for j in c..=k {
                m[r][j] -= f * m[c][j];
            }
        }
    }
    let mut x = vec![0.0; k];
    for i in (0..k).rev() {
        let mut s = m[i][k];
        for j in (i + 1)..k {
            s -= m[i][j] * x[j];
        }
        x[i] = s / m[i][i];
    }
    if x.iter().all(|v| v.is_finite()) { Some(x) } else { None }
}

/// n x n Gauss-Jordan with a pivot threshold relative to the matrix's scale (gaussMap.solve4, curvature.solve3sym).
#[allow(clippy::needless_range_loop)] // rows and columns of one matrix, indexed together
pub fn solve_scaled<const N: usize>(a: [[f64; N]; N], b: [f64; N]) -> Option<[f64; N]> {
    let mut m: Vec<Vec<f64>> = (0..N)
        .map(|i| {
            let mut r = a[i].to_vec();
            r.push(b[i]);
            r
        })
        .collect();
    let mut scale = 0.0f64;
    for i in 0..N {
        for j in 0..N {
            scale = scale.max(m[i][j].abs());
        }
    }
    if !(scale > 0.0) {
        return None;
    }
    for i in 0..N {
        let mut piv = i;
        for r in (i + 1)..N {
            if m[r][i].abs() > m[piv][i].abs() {
                piv = r;
            }
        }
        if m[piv][i].abs() < 1e-14 * scale {
            return None;
        }
        m.swap(i, piv);
        for r in 0..N {
            if r == i {
                continue;
            }
            let f = m[r][i] / m[i][i];
            for c in i..=N {
                m[r][c] -= f * m[i][c];
            }
        }
    }
    let mut x = [0.0; N];
    for i in 0..N {
        x[i] = m[i][N] / m[i][i];
    }
    Some(x)
}

/// Orders two numbers as partial_cmp does (-0 and +0 equal), and a NaN at an end instead of failing: for sorting
/// what may hold a NaN without a panic.
pub fn cmp_f64(a: f64, b: f64) -> std::cmp::Ordering {
    (a + 0.0).total_cmp(&(b + 0.0))
}

/// Weighted mean of points.
pub fn wmean(p: &[V3], w: &[f64], wsum: f64) -> V3 {
    wmean_by(|i| p[i], w, wsum)
}

/// wmean of the points q(0), q(1), ... (one per weight), never stored.
pub fn wmean_by(q: impl Fn(usize) -> V3, w: &[f64], wsum: f64) -> V3 {
    let mut s = [0.0; 3];
    for (i, &wi) in w.iter().enumerate() {
        let q = q(i);
        s[0] += wi * q[0];
        s[1] += wi * q[1];
        s[2] += wi * q[2];
    }
    [s[0] / wsum, s[1] / wsum, s[2] / wsum]
}

/// Weighted covariance about `mean`, as [c00, c01, c02, c11, c12, c22].
pub fn wcov(p: &[V3], w: &[f64], wsum: f64, mean: V3) -> [f64; 6] {
    wcov_by(|i| p[i], w, wsum, mean)
}

/// wcov of the points q(0), q(1), ... (one per weight), never stored.
pub fn wcov_by(q: impl Fn(usize) -> V3, w: &[f64], wsum: f64, mean: V3) -> [f64; 6] {
    let mut c = [0.0; 6];
    for (i, &wi) in w.iter().enumerate() {
        let q = q(i);
        let (x, y, z) = (q[0] - mean[0], q[1] - mean[1], q[2] - mean[2]);
        c[0] += wi * x * x;
        c[1] += wi * x * y;
        c[2] += wi * x * z;
        c[3] += wi * y * y;
        c[4] += wi * y * z;
        c[5] += wi * z * z;
    }
    let s = 1.0 / wsum;
    c.map(|v| v * s)
}
