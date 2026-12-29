//! Small dense linear algebra for the solver: row-major matrices, Gaussian elimination with
//! partial pivoting, and reduced row echelon form for rank and null-space analysis.

/// Row-major dense matrix.
#[derive(Clone, Debug)]
pub struct Mat {
    pub rows: usize,
    pub cols: usize,
    pub data: Vec<f64>,
}

impl Mat {
    pub fn zeros(rows: usize, cols: usize) -> Mat {
        Mat { rows, cols, data: vec![0.0; rows.saturating_mul(cols)] }
    }
    pub fn get(&self, r: usize, c: usize) -> f64 {
        self.data.get(r * self.cols + c).copied().unwrap_or(0.0)
    }
    pub fn set(&mut self, r: usize, c: usize, v: f64) {
        if let Some(x) = self.data.get_mut(r * self.cols + c) {
            *x = v;
        }
    }
    pub fn add(&mut self, r: usize, c: usize, v: f64) {
        if let Some(x) = self.data.get_mut(r * self.cols + c) {
            *x += v;
        }
    }
    fn swap_rows(&mut self, a: usize, b: usize) {
        if a == b {
            return;
        }
        for c in 0..self.cols {
            self.data.swap(a * self.cols + c, b * self.cols + c);
        }
    }
}

/// Solve `A x = b` (A square). Returns `None` when singular.
pub fn solve(a: Mat, b: Vec<f64>) -> Option<Vec<f64>> {
    solve_counted(a, b, &mut 0.0)
}

/// [`solve`], adding to `ops` the multiply-adds it does (rows it skips cost nothing), for
/// callers that hold a work budget. The same arithmetic, so the same solution.
pub fn solve_counted(a: Mat, b: Vec<f64>, ops: &mut f64) -> Option<Vec<f64>> {
    solve_unless(a, b, ops, &|| false)
}

/// [`solve_counted`] that gives up (`None`) once `stop` answers true: it asks before each pivot
/// column, so a large system stops part way through its elimination. Until then the same
/// arithmetic, so the same solution.
pub fn solve_unless(mut a: Mat, mut b: Vec<f64>, ops: &mut f64, stop: &dyn Fn() -> bool) -> Option<Vec<f64>> {
    let n = a.rows;
    if a.cols != n || b.len() != n || n.checked_mul(n) != Some(a.data.len()) {
        return None;
    }
    for k in 0..n {
        if stop() {
            return None;
        }
        let mut piv = k;
        let mut best = a.get(k, k).abs();
        for r in k + 1..n {
            let v = a.get(r, k).abs();
            if v > best {
                best = v;
                piv = r;
            }
        }
        if !(best > 1e-300) || !best.is_finite() {
            return None;
        }
        a.swap_rows(k, piv);
        b.swap(k, piv);
        // Row by row on slices, so the update vectorises: the same operations in the same
        // order as element by element (the solution is bit for bit the same).
        let (above, below) = a.data.split_at_mut_checked((k + 1) * n)?;
        let pivot = above.get(k * n + k..)?;
        let d = *pivot.first()?;
        let (b_above, b_below) = b.split_at_mut_checked(k + 1)?;
        let bk = *b_above.last()?;
        for (row, br) in below.chunks_exact_mut(n).zip(b_below.iter_mut()) {
            let row = row.get_mut(k..)?;
            let f = *row.first()? / d;
            if f == 0.0 {
                continue;
            }
            *ops += (n - k) as f64;
            for (x, v) in row.iter_mut().zip(pivot) {
                *x += -f * v;
            }
            *br -= f * bk;
        }
    }
    let mut x = vec![0.0; n];
    for k in (0..n).rev() {
        let mut s = *b.get(k)?;
        for c in k + 1..n {
            s -= a.get(k, c) * x.get(c)?;
        }
        *x.get_mut(k)? = s / a.get(k, k);
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// Reduce to row echelon form in place; returns the pivot column of each pivot row.
pub fn rref(a: &mut Mat, tol: f64) -> Vec<usize> {
    rref_counted(a, tol, &mut 0.0, f64::INFINITY).unwrap_or_default()
}

/// [`rref`], adding its multiply-adds to `ops`; `None` (the matrix part reduced) once `ops`
/// passes `budget`.
pub fn rref_counted(a: &mut Mat, tol: f64, ops: &mut f64, budget: f64) -> Option<Vec<usize>> {
    reduce(a, tol, ops, budget, false)
}

/// Reduce using the strongest remaining pivot for 2D sketch diagnostics. Taking a small
/// pivot solely because its column comes first can amplify finite-difference noise and make
/// a dependent constraint look independent. Keep the original column indices so the result
/// still describes the same sketch variables.
fn reduce_for_analysis(a: &mut Mat, tol: f64) -> Vec<usize> {
    reduce(a, tol, &mut 0.0, f64::INFINITY, true).unwrap_or_default()
}

fn reduce(a: &mut Mat, tol: f64, ops: &mut f64, budget: f64, strongest: bool) -> Option<Vec<usize>> {
    let mut pivots = Vec::new();
    let mut row = 0;
    let mut support = Support::of(a);
    // The columns not pivoted on yet, where the strongest pivot is looked for.
    let mut open = vec![0; support.words];
    (0..a.cols).for_each(|c| set_bit(&mut open, c));
    for next in 0..a.cols {
        if row >= a.rows {
            break;
        }
        let mut piv = row;
        let mut col = if strongest { 0 } else { next };
        let mut best = if strongest { 0.0 } else { a.get(row, next).abs() };
        for r in row..a.rows {
            if strongest {
                // Neither a row's zero nor an earlier pivot column, all zeros or NaN below its
                // pivot row (f - f·1 there, then multiples of those), beats `best` (≥ 0).
                for c in support.ones(r, &open) {
                    #[cfg(test)]
                    touched(1);
                    let v = a.get(r, c).abs();
                    if v > best {
                        best = v;
                        piv = r;
                        col = c;
                    }
                }
            } else {
                #[cfg(test)]
                touched(1);
                let v = a.get(r, next).abs();
                if v > best {
                    best = v;
                    piv = r;
                    col = next;
                }
            }
        }
        if !(best > tol) {
            if strongest {
                break;
            }
            continue;
        }
        a.swap_rows(row, piv);
        support.swap(row, piv);
        let d = a.get(row, col);
        for c in 0..a.cols {
            let v = a.get(row, c) / d;
            a.set(row, c, v);
        }
        let zero = support.zero_of(row) / d;
        support.reset(row, (0..a.cols).map(|c| a.get(row, c)), zero);
        for r in 0..a.rows {
            if r == row {
                continue;
            }
            let f = a.get(r, col);
            if f == 0.0 {
                continue;
            }
            *ops += a.cols as f64;
            if *ops > budget {
                return None;
            }
            // Row by row on slices: the same operations in the same order as element by element.
            let cols = a.cols;
            let (lo, hi) = (row.min(r), row.max(r));
            let (head, tail) = a.data.split_at_mut(hi * cols);
            let (pivot, target) = if row < r {
                (head.get(lo * cols..lo * cols + cols)?, tail.get_mut(..cols)?)
            } else {
                let (p, t) = (tail.get(..cols)?, head.get_mut(lo * cols..lo * cols + cols)?);
                (p, t)
            };
            // Outside both rows' supports the update adds -f times the pivot row's zero to the
            // target's zero. When that leaves the target's zero bit for bit, only the supports
            // need the update; otherwise (a -0.0 turned +0.0, a NaN) every column gets it.
            let zero = support.zero_of(r) + -f * support.zero_of(row);
            if zero == 0.0 && zero.to_bits() == support.zero_of(r).to_bits() {
                for w in 0..support.words {
                    let (bits, mut left) = (support.word(r, w) | support.word(row, w), 0);
                    let span = w * 64..w * 64 + 64;
                    if bits == u64::MAX
                        && let (Some(xs), Some(vs)) = (target.get_mut(span.clone()), pivot.get(span))
                    {
                        #[cfg(test)]
                        touched(64);
                        for (i, (x, v)) in xs.iter_mut().zip(vs).enumerate() {
                            *x += -f * v;
                            left |= u64::from(x.to_bits() != zero.to_bits()) << i;
                        }
                    } else {
                        for c in ones(bits, w) {
                            #[cfg(test)]
                            touched(1);
                            if let (Some(x), Some(v)) = (target.get_mut(c), pivot.get(c)) {
                                *x += -f * v;
                                left |= u64::from(x.to_bits() != zero.to_bits()) << (c % 64);
                            }
                        }
                    }
                    support.set_word(r, w, left);
                }
            } else {
                #[cfg(test)]
                touched(cols);
                for (x, v) in target.iter_mut().zip(pivot) {
                    *x += -f * v;
                }
                support.reset(r, target.iter().copied(), zero);
            }
        }
        if let Some(w) = open.get_mut(col / 64) {
            *w &= !(1 << (col % 64));
        }
        pivots.push(col);
        row += 1;
    }
    Some(pivots)
}

/// Which entries of each row [`reduce`] reads and updates: a bit per column whose entry may
/// differ from the row's zero (+0.0 or -0.0); every other entry is that zero, bit for bit.
struct Support {
    words: usize,
    bits: Vec<u64>,
    zero: Vec<f64>,
}

impl Support {
    /// Every entry of `a` but +0.0, each row's zero being +0.0.
    fn of(a: &Mat) -> Support {
        let words = a.cols.div_ceil(64);
        let mut s = Support { words, bits: vec![0; a.rows.saturating_mul(words)], zero: vec![0.0; a.rows] };
        for r in 0..a.rows {
            s.reset(r, (0..a.cols).map(|c| a.get(r, c)), 0.0);
        }
        s
    }

    /// Row `r` now holds `entries`, in column order: its bits are where they differ from `zero`,
    /// or every column when `zero` is not a zero.
    fn reset(&mut self, r: usize, entries: impl Iterator<Item = f64>, zero: f64) {
        if let Some(z) = self.zero.get_mut(r) {
            *z = zero;
        }
        if let Some(row) = self.bits.get_mut(r * self.words..(r + 1) * self.words) {
            row.fill(0);
            for (c, x) in entries.enumerate() {
                if zero != 0.0 || x.to_bits() != zero.to_bits() {
                    set_bit(row, c);
                }
            }
        }
    }

    fn word(&self, r: usize, w: usize) -> u64 {
        self.bits.get(r * self.words + w).copied().unwrap_or(0)
    }

    fn set_word(&mut self, r: usize, w: usize, bits: u64) {
        if let Some(b) = self.bits.get_mut(r * self.words + w) {
            *b = bits;
        }
    }

    /// The columns of row `r` set in `mask` too, in order.
    fn ones<'a>(&'a self, r: usize, mask: &'a [u64]) -> impl Iterator<Item = usize> + 'a {
        let row = self.bits.get(r * self.words..(r + 1) * self.words).unwrap_or_default();
        row.iter().zip(mask).enumerate().flat_map(|(w, (b, m))| ones(b & m, w))
    }

    fn zero_of(&self, r: usize) -> f64 {
        self.zero.get(r).copied().unwrap_or(0.0)
    }

    fn swap(&mut self, a: usize, b: usize) {
        if a == b {
            return;
        }
        for w in 0..self.words {
            self.bits.swap(a * self.words + w, b * self.words + w);
        }
        self.zero.swap(a, b);
    }
}

fn set_bit(bits: &mut [u64], c: usize) {
    if let Some(w) = bits.get_mut(c / 64) {
        *w |= 1 << (c % 64);
    }
}

/// The columns of the set bits of word `w`, in order.
fn ones(mut bits: u64, w: usize) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let c = w * 64 + bits.trailing_zeros() as usize;
        (bits != 0).then(|| {
            bits &= bits - 1;
            c
        })
    })
}

#[cfg(test)]
thread_local! {
    /// Entries [`reduce`] read in its pivot searches and updated in its eliminations, on this thread.
    static TOUCHED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn touched(n: usize) {
    TOUCHED.with(|t| t.set(t.get() + n as u64));
}

/// For each column of `j`: is that variable fixed by the constraints (zero in every null-space
/// vector)? Also returns the rank.
pub fn determined_vars(j: &Mat, tol: f64) -> (Vec<bool>, usize) {
    Reduced::of(j, tol).determined()
}

/// A matrix reduced once for analysis (strongest pivot first, as [`determined_vars`] reduces
/// it), read for what its null space fixes and moves.
pub struct Reduced {
    a: Mat,
    pivots: Vec<usize>,
    tol: f64,
}

impl Reduced {
    /// `j` reduced with pivot tolerance `tol`.
    pub fn of(j: &Mat, tol: f64) -> Reduced {
        let mut a = j.clone();
        let pivots = reduce_for_analysis(&mut a, tol);
        Reduced { a, pivots, tol }
    }

    /// [`determined_vars`] of the matrix.
    pub fn determined(&self) -> (Vec<bool>, usize) {
        determined_from(&self.a, self.pivots.clone(), self.tol)
    }

    /// Does every remaining motion leave this linear combination of the columns unchanged?
    /// `None` is a held coordinate that contributes no motion.
    pub(crate) fn determines(&self, axes: [(Option<usize>, f64); 2]) -> bool {
        cad_geom::constraint::linear_combination_is_determined(self.a.cols, &self.pivots, self.tol, axes, |row, column| self.a.get(row, column))
    }

    /// The null space read on the columns `cols`: per free column, the entries on `cols` of the
    /// null vector that is 1 there (as [`Reduced::determined`] reads them), leaving out those
    /// that are zero on all of `cols`.
    pub fn null_on(&self, cols: &[usize]) -> Vec<Vec<f64>> {
        let mut row_of = vec![None; self.a.cols];
        for (r, c) in self.pivots.iter().enumerate() {
            if let Some(slot) = row_of.get_mut(*c) {
                *slot = Some(r);
            }
        }
        let mut out = Vec::new();
        for f in (0..self.a.cols).filter(|c| row_of.get(*c).is_some_and(Option::is_none)) {
            let v: Vec<f64> = cols
                .iter()
                .map(|&c| match row_of.get(c).copied().flatten() {
                    _ if c == f => 1.0,
                    Some(r) => -self.a.get(r, f),
                    None => 0.0,
                })
                .collect();
            if v.iter().any(|e| *e != 0.0) {
                out.push(v);
            }
        }
        out
    }

    /// One basis vector (length `cols`) per free column of the reduced matrix.
    pub fn null_basis(&self) -> Vec<Vec<f64>> {
        let mut row_of = vec![None; self.a.cols];
        for (r, c) in self.pivots.iter().enumerate() {
            if let Some(slot) = row_of.get_mut(*c) {
                *slot = Some(r);
            }
        }
        let mut out = Vec::new();
        for f in (0..self.a.cols).filter(|c| row_of.get(*c).is_some_and(Option::is_none)) {
            let mut v = vec![0.0; self.a.cols];
            if let Some(slot) = v.get_mut(f) {
                *slot = 1.0;
            }
            for (r, pc) in self.pivots.iter().enumerate() {
                if let Some(slot) = v.get_mut(*pc) {
                    *slot = -self.a.get(r, f);
                }
            }
            out.push(v);
        }
        out
    }
}

/// Cyclic Jacobi eigendecomposition of a small symmetric `n × n` matrix (`n <= 32`).
/// Returns `(eigenvalues, eigenvectors)` with column `j` of `eigenvectors` matching
/// `eigenvalues[j]`, or `None` when the matrix is non-square, larger than 32, or non-finite.
pub fn symmetric_eigen(a: &Mat) -> Option<(Vec<f64>, Mat)> {
    let n = a.rows;
    if a.cols != n || n > 32 || a.data.len() != n * n || a.data.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mut m = a.clone();
    for i in 0..n {
        for j in i + 1..n {
            let avg = 0.5 * (m.get(i, j) + m.get(j, i));
            m.set(i, j, avg);
            m.set(j, i, avg);
        }
    }
    let mut v = Mat::zeros(n, n);
    for i in 0..n {
        v.set(i, i, 1.0);
    }
    if n <= 1 {
        let evals = if n == 1 { vec![m.get(0, 0)] } else { Vec::new() };
        return Some((evals, v));
    }
    for _sweep in 0..64 {
        let mut max_diag = 0.0_f64;
        let mut max_off = 0.0_f64;
        for i in 0..n {
            max_diag = max_diag.max(m.get(i, i).abs());
            for j in i + 1..n {
                max_off = max_off.max(m.get(i, j).abs());
            }
        }
        if max_off <= 1e-15 * max_diag.max(1e-30) {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                let apq = m.get(p, q);
                if apq.abs() <= 1e-15 * max_diag.max(1e-30) {
                    continue;
                }
                let app = m.get(p, p);
                let aqq = m.get(q, q);
                let tau = (aqq - app) / (2.0 * apq);
                let t = if tau >= 0.0 { 1.0 / (tau + (1.0 + tau * tau).sqrt()) } else { -1.0 / (-tau + (1.0 + tau * tau).sqrt()) };
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = t * c;
                let h = s / (1.0 + c);

                m.set(p, q, 0.0);
                m.set(q, p, 0.0);
                m.set(p, p, app - t * apq);
                m.set(q, q, aqq + t * apq);
                for r in 0..n {
                    if r == p || r == q {
                        continue;
                    }
                    let arp = m.get(r, p);
                    let arq = m.get(r, q);
                    let nrp = arp - s * (arq + h * arp);
                    let nrq = arq + s * (arp - h * arq);
                    m.set(r, p, nrp);
                    m.set(p, r, nrp);
                    m.set(r, q, nrq);
                    m.set(q, r, nrq);
                }
                for r in 0..n {
                    let vrp = v.get(r, p);
                    let vrq = v.get(r, q);
                    v.set(r, p, vrp - s * (vrq + h * vrp));
                    v.set(r, q, vrq + s * (vrp - h * vrq));
                }
            }
        }
    }
    let evals: Vec<f64> = (0..n).map(|i| m.get(i, i)).collect();
    if !evals.iter().all(|x| x.is_finite()) || !v.data.iter().all(|x| x.is_finite()) {
        return None;
    }
    Some((evals, v))
}

/// One vector of `j`'s null space that mixes all of it: the sum of the null-space basis vectors
/// of the free columns (one per free column, the pivot columns following from it), each scaled
/// to a largest entry of `weight(k)` for the k-th free column in column order, so that no
/// freedom is drowned by another's larger entries. Also the rank. All zero when `j` has full
/// column rank.
pub fn null_mix(j: &Mat, tol: f64, weight: impl Fn(usize) -> f64) -> (Vec<f64>, usize) {
    let mut a = j.clone();
    let pivots = reduce_for_analysis(&mut a, tol);
    let mut n = vec![0.0; a.cols];
    let free = (0..a.cols).filter(|c| !pivots.contains(c));
    for (k, f) in free.enumerate() {
        // A pivot row reads x_pivot + a[r][f]·x_f = 0 for this basis vector.
        let peak = (0..pivots.len()).map(|r| a.get(r, f).abs()).fold(1.0_f64, f64::max);
        let w = weight(k) / peak;
        if let Some(x) = n.get_mut(f) {
            *x += w;
        }
        for (r, pc) in pivots.iter().enumerate() {
            if let Some(x) = n.get_mut(*pc) {
                *x -= a.get(r, f) * w;
            }
        }
    }
    (n, pivots.len())
}

/// The rank of `j`, its row reduction's multiply-adds added to `ops`; `None` once they pass
/// `budget`.
pub fn rank_counted(j: &Mat, tol: f64, ops: &mut f64, budget: f64) -> Option<usize> {
    let mut a = j.clone();
    rref_counted(&mut a, tol, ops, budget).map(|p| p.len())
}

/// [`determined_vars`] from the reduced matrix and its pivots.
fn determined_from(a: &Mat, pivots: Vec<usize>, tol: f64) -> (Vec<bool>, usize) {
    let rank = pivots.len();
    let free: Vec<usize> = (0..a.cols).filter(|c| !pivots.contains(c)).collect();
    let mut det = vec![true; a.cols];
    for f in &free {
        if let Some(d) = det.get_mut(*f) {
            *d = false;
        }
    }
    // Null vector for free column f: x_f = 1, x_pivot(r) = -a[r][f].
    for (r, pc) in pivots.iter().enumerate() {
        if free.iter().any(|f| a.get(r, *f).abs() > tol)
            && let Some(d) = det.get_mut(*pc)
        {
            *d = false;
        }
    }
    (det, rank)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solves_and_detects_singular() {
        let mut a = Mat::zeros(2, 2);
        a.set(0, 0, 2.0);
        a.set(0, 1, 1.0);
        a.set(1, 0, 1.0);
        a.set(1, 1, 3.0);
        let x = solve(a, vec![3.0, 5.0]).unwrap();
        assert!((x[0] - 0.8).abs() < 1e-12 && (x[1] - 1.4).abs() < 1e-12);
        let s = Mat::zeros(2, 2);
        assert!(solve(s, vec![1.0, 1.0]).is_none());
    }

    /// The elimination element by element, as `solve` did before it worked on row slices.
    fn solve_by_elements(mut a: Mat, mut b: Vec<f64>) -> Option<Vec<f64>> {
        let n = a.rows;
        for k in 0..n {
            let mut piv = k;
            let mut best = a.get(k, k).abs();
            for r in k + 1..n {
                if a.get(r, k).abs() > best {
                    best = a.get(r, k).abs();
                    piv = r;
                }
            }
            if !(best > 1e-300) || !best.is_finite() {
                return None;
            }
            a.swap_rows(k, piv);
            b.swap(k, piv);
            let d = a.get(k, k);
            for r in k + 1..n {
                let f = a.get(r, k) / d;
                if f == 0.0 {
                    continue;
                }
                for c in k..n {
                    let v = a.get(k, c);
                    a.add(r, c, -f * v);
                }
                let bk = b[k];
                b[r] -= f * bk;
            }
        }
        let mut x = vec![0.0; n];
        for k in (0..n).rev() {
            let mut s = b[k];
            for (c, xc) in x.iter().enumerate().skip(k + 1) {
                s -= a.get(k, c) * xc;
            }
            x[k] = s / a.get(k, k);
        }
        x.iter().all(|v| v.is_finite()).then_some(x)
    }

    #[test]
    fn row_slices_solve_bit_for_bit_as_elements_did() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        };
        for n in [1, 2, 3, 7, 16, 41, 120] {
            for sparse in [false, true] {
                let mut a = Mat::zeros(n, n);
                for r in 0..n {
                    for c in 0..n {
                        let v = next();
                        // Sparse rows (as a sketch's Jacobian has) skip most updates: f == 0.
                        if !sparse || r == c || v.abs() < 0.1 {
                            a.set(r, c, if r == c { v + 4.0 } else { v });
                        }
                    }
                }
                let b: Vec<f64> = (0..n).map(|_| next()).collect();
                let new = solve(a.clone(), b.clone()).unwrap();
                let old = solve_by_elements(a, b).unwrap();
                assert!(new.iter().zip(&old).all(|(x, y)| x.to_bits() == y.to_bits()), "n {n}, sparse {sparse}");
            }
        }
        // Wrong shapes are refused, not read past.
        assert!(solve(Mat { rows: 2, cols: 2, data: vec![1.0; 3] }, vec![1.0, 1.0]).is_none());
        assert!(solve(Mat::zeros(2, 3), vec![1.0, 1.0]).is_none());
    }

    #[test]
    fn rank_and_determined() {
        // x0 + x1 = .., x2 = .. ; x0 and x1 not individually determined.
        let mut j = Mat::zeros(2, 3);
        j.set(0, 0, 1.0);
        j.set(0, 1, 1.0);
        j.set(1, 2, 1.0);
        let (det, rank) = determined_vars(&j, 1e-9);
        assert_eq!(rank, 2);
        assert_eq!(det, vec![false, false, true]);
    }

    /// `reduce` as it was, reading and updating every column of every row; `seen` counts the
    /// entries its pivot searches read and its eliminations update, as `touched` does.
    fn reduce_dense(a: &mut Mat, tol: f64, ops: &mut f64, budget: f64, strongest: bool, seen: &mut u64) -> Option<Vec<usize>> {
        let (mut pivots, mut row) = (Vec::new(), 0);
        for next in 0..a.cols {
            if row >= a.rows {
                break;
            }
            let (first, end) = if strongest { (0, a.cols) } else { (next, next + 1) };
            let (mut piv, mut col, mut best) = (row, first, if strongest { 0.0 } else { a.get(row, first).abs() });
            for (r, c) in (row..a.rows).flat_map(|r| (first..end).map(move |c| (r, c))) {
                *seen += 1;
                if a.get(r, c).abs() > best {
                    (best, piv, col) = (a.get(r, c).abs(), r, c);
                }
            }
            if !(best > tol) {
                if strongest {
                    break;
                }
                continue;
            }
            a.swap_rows(row, piv);
            let d = a.get(row, col);
            for c in 0..a.cols {
                a.set(row, c, a.get(row, c) / d);
            }
            for r in (0..a.rows).filter(|r| *r != row) {
                let f = a.get(r, col);
                if f == 0.0 {
                    continue;
                }
                *ops += a.cols as f64;
                if *ops > budget {
                    return None;
                }
                *seen += a.cols as u64;
                for c in 0..a.cols {
                    a.add(r, c, -f * a.get(row, c));
                }
            }
            pivots.push(col);
            row += 1;
        }
        Some(pivots)
    }

    /// The new `reduce` and `reduce_dense` on copies of `a`: the same pivots (or `None`), the
    /// same matrix and `ops` to the bit. Returns the entries each touched.
    fn assert_reduces_as_dense(a: &Mat, tol: f64, budget: f64, strongest: bool) -> (u64, u64) {
        let (mut new, mut old) = (a.clone(), a.clone());
        let (mut new_ops, mut old_ops, mut seen) = (0.0, 0.0, 0);
        TOUCHED.with(|t| t.set(0));
        let got = reduce(&mut new, tol, &mut new_ops, budget, strongest);
        let want = reduce_dense(&mut old, tol, &mut old_ops, budget, strongest, &mut seen);
        let bits = |m: &Mat| m.data.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        let case = format!("{}x{}, tol {tol}, budget {budget}, strongest {strongest}", a.rows, a.cols);
        assert_eq!(got, want, "{case}");
        assert_eq!(new_ops.to_bits(), old_ops.to_bits(), "{case}");
        assert_eq!(bits(&new), bits(&old), "{case}");
        (TOUCHED.with(|t| t.get()), seen)
    }

    fn noise(mut seed: u64) -> impl FnMut() -> f64 {
        move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        }
    }

    /// A staircase of `n` segments, each horizontal or vertical: one row per segment reading the
    /// y (or x) of its two ends, as the Jacobian of a polyline drawn with inferred constraints.
    fn stairs(n: usize) -> Mat {
        let mut j = Mat::zeros(n, 2 * (n + 1));
        for i in 0..n {
            let axis = if i % 2 == 0 { 1 } else { 0 };
            j.set(i, 2 * i + axis, -1.0);
            j.set(i, 2 * (i + 1) + axis, 1.0);
        }
        j
    }

    #[test]
    fn sparse_reduce_matches_dense_bit_for_bit() {
        let mut next = noise(0x9e37_79b9_7f4a_7c15);
        let specials = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, -0.0, 5e-324];
        for (rows, cols) in [(1, 1), (3, 5), (7, 4), (12, 30), (20, 130), (33, 70)] {
            for kind in 0..6 {
                let mut a = Mat::zeros(rows, cols);
                for (r, c) in (0..rows).flat_map(|r| (0..cols).map(move |c| (r, c))) {
                    let u = next();
                    let v = match kind {
                        0 => u,
                        // Sparse, with -0.0 among the zeros and pivots of either sign.
                        1 => [u * 20.0, -0.0, 0.0][usize::from(u.abs() >= 0.05) + usize::from(u.abs() >= 0.2)],
                        // Ties everywhere, and entries exactly at the tolerances below.
                        2 => [1.0, -1.0, 0.5, 0.0, -0.0][((u + 0.5) * 5.0) as usize % 5],
                        // Non-finite, huge and subnormal entries in a sparse matrix.
                        3 if u.abs() < 0.02 => specials[((u + 0.02) * 175.0) as usize % specials.len()],
                        3 => [u, 0.0][usize::from(u.abs() >= 0.1)],
                        // Repeated rows: dependent constraints.
                        4 => a.get(r / 2, c) + [0.0, u][usize::from(r % 2 == 0 && u.abs() < 0.1)],
                        _ => [u, -0.0][usize::from((r + c) % 3 != 0)],
                    };
                    a.set(r, c, v);
                }
                for strongest in [true, false] {
                    for tol in [1e-9, 0.0, 0.5, 1.0, -1.0, f64::NAN] {
                        assert_reduces_as_dense(&a, tol, f64::INFINITY, strongest);
                    }
                    // The work budget runs out at the same update, with the matrix reduced as far.
                    let mut full = 0.0;
                    reduce_dense(&mut a.clone(), 1e-9, &mut full, f64::INFINITY, strongest, &mut 0);
                    for budget in [0.0, cols as f64, full / 2.0, full - 1.0, full] {
                        assert_reduces_as_dense(&a, 1e-9, budget, strongest);
                    }
                }
            }
        }
    }

    #[test]
    fn sparse_reduce_touches_a_fraction_of_the_entries() {
        let j = stairs(200);
        let (new, old) = assert_reduces_as_dense(&j, 1e-7, f64::INFINITY, true);
        assert!(new * 100 < old, "strongest: {new} entries touched, {old} before");
        // In column order the search reads one column, as before; the eliminations of a chain
        // (x_i - x_i+1) update the three entries of the pivot rows above, not every column.
        let mut chain = Mat::zeros(200, 201);
        for i in 0..200 {
            chain.set(i, i, 1.0);
            chain.set(i, i + 1, -1.0);
        }
        let (new, old) = assert_reduces_as_dense(&chain, 1e-8, f64::INFINITY, false);
        assert!(new * 2 < old, "in column order: {new} entries touched, {old} before");
        // A dense matrix touches no more than before.
        let mut next = noise(7);
        let mut d = Mat::zeros(40, 60);
        d.data.iter_mut().for_each(|v| *v = next());
        let (new, old) = assert_reduces_as_dense(&d, 1e-7, f64::INFINITY, true);
        assert!(new <= old, "dense: {new} entries touched, {old} before");
    }

    /// Prints the entries `reduce` touches against the dense reduction's (dev build is enough:
    /// these are counts). `cargo test -p solidcraft-sketch --lib bench_reduce_touched -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_reduce_touched() {
        println!("| Matrix | Before | After | Ratio |\n|---|---:|---:|---:|");
        let mut next = noise(7);
        let mut dense = Mat::zeros(200, 300);
        dense.data.iter_mut().for_each(|v| *v = next());
        let cases = [
            ("stairs(100), 100 x 202", stairs(100)),
            ("stairs(400), 400 x 802", stairs(400)),
            ("stairs(800), 800 x 1602", stairs(800)),
            ("random dense, 200 x 300", dense),
        ];
        for (name, a) in cases {
            let (new, old) = assert_reduces_as_dense(&a, 1e-7, f64::INFINITY, true);
            println!("| {name} | {old} | {new} | {:.1}x |", old as f64 / new.max(1) as f64);
        }
    }

    #[test]
    fn null_basis_spans_free_columns() {
        let mut j = Mat::zeros(2, 4);
        j.set(0, 0, 1.0);
        j.set(0, 1, 2.0);
        j.set(1, 2, 1.0);
        j.set(1, 3, -3.0);
        let basis = Reduced::of(&j, 1e-7).null_basis();
        assert_eq!(basis.len(), 2);
        for v in &basis {
            for r in 0..j.rows {
                let s: f64 = (0..j.cols).map(|c| j.get(r, c) * v[c]).sum();
                assert!(s.abs() < 1e-12, "not in null space: {v:?}");
            }
        }
    }

    #[test]
    fn symmetric_eigen_handles_small_and_hostile_matrices() {
        assert_eq!(symmetric_eigen(&Mat::zeros(0, 0)).unwrap().0, Vec::<f64>::new());
        let mut m1 = Mat::zeros(1, 1);
        m1.set(0, 0, -3.5);
        let (e1, v1) = symmetric_eigen(&m1).unwrap();
        assert_eq!(e1, vec![-3.5]);
        assert_eq!(v1.get(0, 0), 1.0);

        let mut m2 = Mat::zeros(2, 2);
        m2.set(0, 0, 2.0);
        m2.set(0, 1, 1.0);
        m2.set(1, 0, 1.0);
        m2.set(1, 1, 2.0);
        let (mut e2, v2) = symmetric_eigen(&m2).unwrap();
        e2.sort_by(f64::total_cmp);
        assert!((e2[0] - 1.0).abs() < 1e-12 && (e2[1] - 3.0).abs() < 1e-12);
        let (evals2, _) = symmetric_eigen(&m2).unwrap();
        for (col, &eval) in evals2.iter().enumerate() {
            for r in 0..2 {
                let prod = (0..2).map(|c| m2.get(r, c) * v2.get(c, col)).sum::<f64>();
                assert!((prod - eval * v2.get(r, col)).abs() < 1e-12);
            }
        }

        // 4x4 repeated eigenvalues and indefinite eigenvalues.
        let mut m4 = Mat::zeros(4, 4);
        for i in 0..4 {
            m4.set(i, i, if i < 2 { 5.0 } else { -2.0 });
        }
        m4.set(0, 1, 0.0);
        m4.set(2, 3, 1.0);
        m4.set(3, 2, 1.0);
        let (mut e4, _) = symmetric_eigen(&m4).unwrap();
        e4.sort_by(f64::total_cmp);
        assert!((e4[0] + 3.0).abs() < 1e-12);
        assert!((e4[1] + 1.0).abs() < 1e-12);
        assert!((e4[2] - 5.0).abs() < 1e-12);
        assert!((e4[3] - 5.0).abs() < 1e-12);

        assert!(symmetric_eigen(&Mat::zeros(2, 3)).is_none());
        assert!(symmetric_eigen(&Mat::zeros(33, 33)).is_none());
        let mut nan_m = Mat::zeros(2, 2);
        nan_m.set(0, 0, f64::NAN);
        assert!(symmetric_eigen(&nan_m).is_none());
    }
}
