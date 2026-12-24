//! Ordered Cholesky and Schur-complement solves for bounded spline fitting.
//!
//! Migrated from SolidCraft's original fill solver. Both Cholesky variants and
//! the ordered-map Schur reduction retain their existing arithmetic order.
//! Deviations: malformed public dimensions are refused before allocation or
//! reduction; allocation failure uses the standard kernel failure path.
//!
//! Moved from solidcore's `geom::ordered_solve` into the neutral `solidcore-nurbs` with its refusal
//! ([`LinearSolveFailure`]); the kernel re-exports both and turns the refusal into its
//! `SolidError` (`NurbsFailure::LinearSolve`) where it propagates one.
//!
//! **Several right-hand sides** ([`Normal::solve_columns`],
//! where x, y and z share one matrix): each solve is split into its factorisation, which does not
//! read the right-hand side, and its substitution; the factorisation is made once and the
//! substitution per column, each with the operations of the one-column solve in their order, so
//! every column is that solve's bit for bit.

/// A bounded ordered linear solve refusal, preserving its numerical stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinearSolveFailure {
    /// The bounded storage allocation failed.
    Allocation,
    /// The block reconstruction does not produce finite values.
    BlocksNonFinite,
    /// The banded fit does not produce finite values.
    FitNonFinite,
    /// The banded fit has no positive Cholesky pivot.
    FitSingular,
    /// Buffer or ownership dimensions disagree.
    InvalidShape,
    /// The dense patch does not produce finite values.
    PatchNonFinite,
    /// The dense patch has no positive finite Cholesky pivot.
    PatchSingular,
    /// More coordinates are shared than the bounded Schur solve permits.
    SharedLimit {
        /// Shared coordinate count.
        given: usize,
    },
    /// A declared dimension exceeds the solver bound.
    TooLarge,
}

impl core::fmt::Display for LinearSolveFailure {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Allocation => f.write_str("the ordered solve storage cannot be allocated"),
            Self::BlocksNonFinite => f.write_str("the patches' equations have no finite solution"),
            Self::FitNonFinite => f.write_str("the fit is not finite"),
            Self::FitSingular => f.write_str("the fit's equations are singular"),
            Self::InvalidShape => f.write_str("the fit's equations are out of shape"),
            Self::PatchNonFinite => f.write_str("the patch's equations have no finite solution"),
            Self::PatchSingular => f.write_str("the patch's equations are singular"),
            Self::SharedLimit { given } => write!(
                f,
                "{given} unknowns shared by the patches about the centre (at most 4000)"
            ),
            Self::TooLarge => f.write_str("the ordered solve dimension exceeds its limit"),
        }
    }
}

impl std::error::Error for LinearSolveFailure {}

/// Maximum scalar unknowns: three coordinates for 6000 free control points.
pub const MAX_COORDINATES: usize = 18_000;
/// Maximum shared scalar unknowns, retaining the existing dense Schur bound.
pub const MAX_SHARED_UNKNOWNS: usize = 4000;
type Result<T> = core::result::Result<T, LinearSolveFailure>;
fn error(reason: LinearSolveFailure) -> LinearSolveFailure {
    reason
}
fn refuse<T>(reason: LinearSolveFailure) -> Result<T> {
    Err(error(reason))
}
fn dimension(n: usize) -> Result<()> {
    if n > MAX_COORDINATES {
        return refuse(LinearSolveFailure::TooLarge);
    }
    Ok(())
}
fn filled<T: Clone>(n: usize, value: T) -> Result<Vec<T>> {
    if n > MAX_COORDINATES * (MAX_COORDINATES + 1) {
        return refuse(LinearSolveFailure::TooLarge);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(n)
        .map_err(|_| error(LinearSolveFailure::Allocation))?;
    out.resize(n, value);
    Ok(out)
}

/// A symmetric banded matrix: the upper band, row `r` holding columns `r ..= r + bw`.
#[derive(Clone)]
pub struct Band {
    n: usize,
    bw: usize,
    a: Vec<f64>,
}

impl Band {
    /// Allocate a bounded symmetric matrix with the supplied upper half-bandwidth.
    pub fn new(n: usize, bw: usize) -> Result<Band> {
        dimension(n)?;
        if bw > MAX_COORDINATES {
            return refuse(LinearSolveFailure::InvalidShape);
        }
        let width = bw
            .checked_add(1)
            .ok_or_else(|| error(LinearSolveFailure::InvalidShape))?;
        let count = n
            .checked_mul(width)
            .ok_or_else(|| error(LinearSolveFailure::TooLarge))?;
        Ok(Band {
            n,
            bw,
            a: filled(count, 0.0)?,
        })
    }
    fn index(&self, r: usize, s: usize) -> Option<usize> {
        let (r, s) = if r <= s { (r, s) } else { (s, r) };
        if s >= self.n || s - r > self.bw {
            return None;
        }
        r.checked_mul(self.bw + 1)?.checked_add(s - r)
    }
    /// Add `v` at `(r, s)` with `r ≤ s` (the lower half is the same by symmetry: callers adding
    /// a full outer product reach each stored entry once through `r ≤ s`).
    pub fn add(&mut self, r: usize, s: usize, v: f64) {
        if r <= s {
            if let Some(x) = self.index(r, s).and_then(|i| self.a.get_mut(i)) {
                *x += v;
            }
        }
    }
    /// Solve `A·x = b` by banded Cholesky factorisation `A = Uᵀ·U`; an error when `A` is not
    /// positive definite.
    pub fn solve(self, b: Vec<f64>) -> Result<Vec<f64>> {
        self.factor_rows()?.substitute(b)
    }

    /// Factor the band in place by rows. Each update visits contiguous entries
    /// and subtracts the preceding rows in their original order.
    ///
    /// A band with [`SHARED_WORK`] or more work is factored over threads
    /// ([`Band::factor_shared`]), to the same bits.
    pub fn factor_rows(self) -> Result<Band> {
        let copies = solidcore_par::threads().min(MAX_SHARED_COPIES);
        let work = self.n.saturating_mul(self.bw).saturating_mul(self.bw);
        if copies > 1 && work >= SHARED_WORK {
            return self.factor_shared(copies);
        }
        self.factor_alone()
    }

    /// [`Band::factor_rows`] on the calling thread: each row's square root
    /// taken, then the row subtracted from every later row it reaches.
    fn factor_alone(mut self) -> Result<Band> {
        let (n, bw) = (self.n, self.bw);
        let w = bw + 1;
        let mut row = filled(w, 0.0)?;
        for r in 0..n {
            let Some(here) = self.a.get_mut(r * w..r * w + w) else {
                return refuse(LinearSolveFailure::InvalidShape);
            };
            let d = here.first().copied().unwrap_or(0.0);
            if d.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                return refuse(LinearSolveFailure::FitSingular);
            }
            let d = d.sqrt();
            for (k, x) in here.iter_mut().enumerate() {
                *x = if k == 0 { d } else { *x / d };
            }
            row.copy_from_slice(here);
            let end = (r + bw + 1).min(n);
            for s in r + 1..end {
                let us = row.get(s - r).copied().unwrap_or(0.0);
                if us == 0.0 {
                    continue;
                }
                let len = end - s;
                let (Some(dst), Some(src)) = (
                    self.a.get_mut(s * w..s * w + len),
                    row.get(s - r..s - r + len),
                ) else {
                    return refuse(LinearSolveFailure::InvalidShape);
                };
                for (x, y) in dst.iter_mut().zip(src) {
                    *x -= us * y;
                }
            }
        }
        Ok(self)
    }

    /// [`Band::factor_alone`] over up to `copies` threads ([`solidcore_par::run`]), to the
    /// same bits: the rows are taken in blocks of [`BLOCK`], and each block, once every
    /// earlier block is factored and subtracted from it, is factored as
    /// [`Band::factor_alone`] factors its rows. An entry is changed by the same
    /// subtractions in the same order (the earlier rows' in row order, then its row's
    /// division), whichever thread makes them; threads only change different blocks at
    /// once. Each thread takes whatever block can go on next, the lowest first, so the
    /// factor is made however many of the copies run at once (one copy makes it all).
    fn factor_shared(mut self, copies: usize) -> Result<Band> {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::{PoisonError, RwLock};
        let (n, bw) = (self.n, self.bw);
        let w = bw + 1;
        let blocks = n.div_ceil(BLOCK);
        // (a block's rows reach at most this many blocks past it)
        let reach = bw.div_ceil(BLOCK);
        let cells: Vec<RwLock<Cell<'_>>> = self
            .a
            .chunks_mut(BLOCK * w)
            .map(|rows| RwLock::new(Cell { rows, applied: 0 }))
            .collect();
        if cells.len() != blocks || n == 0 {
            return refuse(LinearSolveFailure::InvalidShape);
        }
        let factored: Vec<AtomicBool> = (0..blocks).map(|_| AtomicBool::new(false)).collect();
        let front = AtomicUsize::new(0);
        let singular = AtomicBool::new(false);
        let done = |b: usize| factored.get(b).is_some_and(|f| f.load(Ordering::Acquire));
        let take = |_copy: usize| {
            let mut idle = 0u32;
            loop {
                let first = front.load(Ordering::Acquire);
                if first >= blocks || singular.load(Ordering::Relaxed) {
                    return;
                }
                let mut moved = false;
                for b in first..(first + reach + 1).min(blocks) {
                    if done(b) {
                        continue;
                    }
                    let Some(Ok(mut cell)) = cells.get(b).map(RwLock::try_write) else {
                        continue;
                    };
                    let cell = &mut *cell;
                    // Every factored block not yet subtracted, in order.
                    while cell.applied < b && done(cell.applied) {
                        let p = cell.applied;
                        if p + reach >= b {
                            let Some(panel) = cells.get(p) else { return };
                            let panel = panel.read().unwrap_or_else(PoisonError::into_inner);
                            subtract_block(panel.rows, p * BLOCK, cell.rows, b * BLOCK, n, bw);
                        }
                        cell.applied += 1;
                        moved = true;
                    }
                    if cell.applied == b {
                        if factor_block(cell.rows, b * BLOCK, n, bw).is_err() {
                            singular.store(true, Ordering::Relaxed);
                            return;
                        }
                        // (and never again: a thread that saw it not yet factored may take
                        // it next)
                        cell.applied = b + 1;
                        if let Some(f) = factored.get(b) {
                            f.store(true, Ordering::Release);
                        }
                        // (blocks are factored in order: this one was the first not yet)
                        front.store(b + 1, Ordering::Release);
                        moved = true;
                    }
                }
                if moved {
                    idle = 0;
                } else if idle < 64 {
                    idle += 1;
                    std::hint::spin_loop();
                } else {
                    std::thread::yield_now();
                }
            }
        };
        let finished = solidcore_par::run("solidcore-band", copies.min(blocks), &take);
        drop(cells);
        if singular.load(Ordering::Relaxed) {
            return refuse(LinearSolveFailure::FitSingular);
        }
        if finished.iter().any(|f| !f) || front.load(Ordering::Acquire) < blocks {
            return refuse(LinearSolveFailure::InvalidShape);
        }
        Ok(self)
    }

    /// Solve `Uᵀ·U·x = b` with a factor from [`Band::factor_rows`].
    pub fn substitute(&self, mut b: Vec<f64>) -> Result<Vec<f64>> {
        let (n, bw) = (self.n, self.bw);
        if b.len() != n {
            return refuse(LinearSolveFailure::InvalidShape);
        }
        // Uᵀ·y = b, then U·x = y. (The first by rows of U: an entry of b is changed by the
        // same subtractions in the same order as by its column, on contiguous entries.)
        for (r, urow) in self.a.chunks_exact(bw + 1).enumerate() {
            let Some(([x], after)) = b.get_mut(r..).and_then(|b| b.split_first_chunk_mut()) else {
                break;
            };
            let Some((d, urow)) = urow.split_first() else {
                break;
            };
            *x /= *d;
            for (v, u) in after.iter_mut().zip(urow) {
                *v -= u * *x;
            }
        }
        for (r, urow) in self.a.chunks_exact(bw + 1).enumerate().rev() {
            let Some(([x], after)) = b.get_mut(r..).and_then(|b| b.split_first_chunk_mut()) else {
                continue;
            };
            let Some((d, urow)) = urow.split_first() else {
                continue;
            };
            let mut v = *x;
            for (s, u) in after.iter().zip(urow) {
                v -= u * s;
            }
            *x = v / *d;
        }
        if b.iter().any(|x| !x.is_finite()) {
            return refuse(LinearSolveFailure::FitNonFinite);
        }
        Ok(b)
    }
}

/// Rows in a block of [`Band::factor_shared`]: small, so that the next block is
/// factored soon after the one before it (the threads wait on that chain).
const BLOCK: usize = 8;

/// Work (rows times the half-bandwidth squared) from which [`Band::factor_rows`]
/// shares a band over threads: a fill's grid of 64 spans (about 4500 rows, half-bandwidth
/// 200) and up; below it, starting the threads costs about what they save.
const SHARED_WORK: usize = 1 << 27;

/// Most threads [`Band::factor_shared`] takes: past this many, they mostly wait for the
/// chain of blocks.
const MAX_SHARED_COPIES: usize = 16;

/// A block of [`Band::factor_shared`]: its rows, and how many blocks before it have been
/// subtracted from them.
struct Cell<'a> {
    rows: &'a mut [f64],
    applied: usize,
}

/// Subtract the factored rows `panel` (rows from `p0`) from the rows `rows` (from `b0`,
/// after the panel's), each panel row in order as [`Band::factor_alone`] subtracts it.
fn subtract_block(panel: &[f64], p0: usize, rows: &mut [f64], b0: usize, n: usize, bw: usize) {
    let w = bw + 1;
    for (s, dst) in (b0..n).zip(rows.chunks_exact_mut(w)) {
        // The panel's rows that reach row s, each from its entry in column s, that entry with it.
        let mut reaching = [(0.0, [].as_slice()); BLOCK];
        let mut held = 0;
        for (r, urow) in (p0..s).zip(panel.chunks_exact(w)) {
            let end = (r + bw + 1).min(n);
            let Some(src) = (s < end).then(|| urow.get(s - r..end - r)).flatten() else {
                continue;
            };
            let us = src.first().copied().unwrap_or(0.0);
            if us == 0.0 {
                continue;
            }
            if let Some(slot) = reaching.get_mut(held) {
                *slot = (us, src);
                held += 1;
            }
        }
        let mut fours = reaching.get(..held).unwrap_or(&[]).chunks_exact(4);
        for four in fours.by_ref() {
            if let &[a, b, c, d] = four {
                subtract_four(dst, [a, b, c, d]);
            }
        }
        for (us, src) in fours.remainder() {
            for (x, y) in dst.iter_mut().zip(*src) {
                *x -= us * y;
            }
        }
    }
}

/// Subtract four rows, each times its number, from `dst`, one after another at every entry
/// (the same bits as a pass over `dst` for each): in one pass where all four reach, so an
/// entry is read and written once, then each row's entries past the shortest.
fn subtract_four(dst: &mut [f64], rows: [(f64, &[f64]); 4]) {
    let [(a, ra), (b, rb), (c, rc), (d, rd)] = rows;
    let common = [ra, rb, rc, rd]
        .iter()
        .fold(dst.len(), |least, row| least.min(row.len()));
    let (all, past) = dst.split_at_mut(common);
    for ((((x, ya), yb), yc), yd) in all.iter_mut().zip(ra).zip(rb).zip(rc).zip(rd) {
        *x = *x - a * ya - b * yb - c * yc - d * yd;
    }
    for (u, row) in rows {
        for (x, y) in past.iter_mut().zip(row.iter().skip(common)) {
            *x -= u * y;
        }
    }
}

/// Factor the block `rows` (rows from `r0`), every earlier block already subtracted from
/// it, as [`Band::factor_alone`] factors those rows: each row's square root taken, then the
/// row subtracted from the later rows of the block it reaches.
fn factor_block(rows: &mut [f64], r0: usize, n: usize, bw: usize) -> Result<()> {
    let w = bw + 1;
    let held = rows.len() / w;
    let mut row = filled(w, 0.0)?;
    for i in 0..held {
        let r = r0 + i;
        let Some(here) = rows.get_mut(i * w..i * w + w) else {
            return refuse(LinearSolveFailure::InvalidShape);
        };
        let d = here.first().copied().unwrap_or(0.0);
        if d.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return refuse(LinearSolveFailure::FitSingular);
        }
        let d = d.sqrt();
        for (k, x) in here.iter_mut().enumerate() {
            *x = if k == 0 { d } else { *x / d };
        }
        row.copy_from_slice(here);
        let end = (r + bw + 1).min(n);
        for s in r + 1..end.min(r0 + held) {
            let us = row.get(s - r).copied().unwrap_or(0.0);
            if us == 0.0 {
                continue;
            }
            let len = end - s;
            let at = (s - r0) * w;
            let (Some(dst), Some(src)) = (rows.get_mut(at..at + len), row.get(s - r..s - r + len))
            else {
                return refuse(LinearSolveFailure::InvalidShape);
            };
            for (x, y) in dst.iter_mut().zip(src) {
                *x -= us * y;
            }
        }
    }
    Ok(())
}

/// The normal equations' matrix: banded where the band is narrow against the size, else dense.
#[derive(Clone)]
pub struct Normal(Storage);

#[derive(Clone)]
enum Storage {
    Band(Band),
    Dense(Vec<f64>, usize),
    Blocks(BlockNormal),
}

impl Normal {
    /// Choose banded or dense storage using the existing bandwidth threshold.
    pub fn new(n: usize, bw: usize) -> Result<Normal> {
        dimension(n)?;
        if bw > MAX_COORDINATES {
            return refuse(LinearSolveFailure::InvalidShape);
        }
        Ok(Normal(if 4 * bw < n {
            Storage::Band(Band::new(n, bw)?)
        } else {
            Storage::Dense(filled(n * n, 0.0)?, n)
        }))
    }

    /// Coordinate owners, with shared coordinates represented by `None`.
    pub fn blocks(owner: Vec<Option<usize>>) -> Result<Normal> {
        BlockNormal::new(owner).map(|m| Normal(Storage::Blocks(m)))
    }

    /// Add `v` at `(r, s)` (callers add both halves of a symmetric matrix).
    pub fn add(&mut self, r: usize, s: usize, v: f64) {
        match &mut self.0 {
            Storage::Band(b) => b.add(r, s, v),
            Storage::Dense(a, n) => {
                if let Some(x) = (r < *n && s < *n)
                    .then(|| r * *n + s)
                    .and_then(|i| a.get_mut(i))
                {
                    *x += v;
                }
            }
            Storage::Blocks(m) => m.add(r, s, v),
        }
    }

    /// Solve using the retained representation and deterministic reduction order.
    pub fn solve(self, b: Vec<f64>) -> Result<Vec<f64>> {
        match self.0 {
            Storage::Band(m) => m.factor_rows()?.substitute(b),
            Storage::Dense(a, n) => cholesky(a, b, n),
            Storage::Blocks(m) => m.solve(&b),
        }
    }

    /// [`Normal::solve`] for several right-hand sides with one factorisation (x, y and z share one
    /// matrix). The matrix, and for the blocks every
    /// interior block, its couplings and the dense Schur complement, is factored once; each column
    /// is then substituted with the same operations in the same order as [`Normal::solve`] makes
    /// them, so each column of the result equals the one-column solve bit for bit (the factor does
    /// not read the right-hand side, and every entry a substitution changes receives the same
    /// subtractions in the same order).
    pub fn solve_columns(self, b: &[Vec<f64>]) -> Result<Vec<Vec<f64>>> {
        let factor = self.factor()?;
        b.iter().map(|col| factor.substitute(col)).collect()
    }

    /// [`Normal::solve`]'s solution, and how far rounding moved it, against its greatest entry:
    /// what the solution leaves of `b` is solved for in turn, and that moves it so far (infinite
    /// where that has no solution).
    pub fn solve_measured(self, b: Vec<f64>) -> Result<(Vec<f64>, f64)> {
        let matrix = self.clone();
        let factor = self.factor()?;
        let x = factor.substitute(&b)?;
        let moved = factor
            .correction(&matrix, &b, &x)
            .map_or(f64::INFINITY, |(_, moved)| moved);
        Ok((x, moved))
    }

    /// [`Normal::solve`] for equations that rounding may decide. What the solution leaves of `b`
    /// is solved for in turn: how far that moves it, against its greatest entry, is how far
    /// rounding moved it. Up to [`ACCURATE`] the solution is [`Normal::solve`]'s, bit for bit;
    /// past it the corrections are added until one is that small. Where they don't get within
    /// [`SETTLED`], rounding decides the solution and the equations count as singular.
    pub fn solve_refined(self, b: Vec<f64>) -> Result<Vec<f64>> {
        let matrix = self.clone();
        let factor = self.factor()?;
        let mut x = factor.substitute(&b)?;
        let mut moved = f64::INFINITY;
        for step in 0..MAX_CORRECTIONS {
            let (change, next) = factor.correction(&matrix, &b, &x)?;
            if step == 0 && next <= ACCURATE {
                return Ok(x);
            }
            if next >= moved {
                break;
            }
            moved = next;
            for (x, d) in x.iter_mut().zip(&change) {
                *x += d;
            }
            if moved <= ACCURATE {
                break;
            }
        }
        if moved <= SETTLED {
            Ok(x)
        } else {
            refuse(LinearSolveFailure::PatchSingular)
        }
    }

    /// The matrix times `x`.
    fn times(&self, x: &[f64]) -> Vec<f64> {
        let at = |i: usize| x.get(i).copied().unwrap_or(0.0);
        let mut y = vec![0.0; x.len()];
        let mut add = |r: usize, v: f64| {
            if let Some(y) = y.get_mut(r) {
                *y += v;
            }
        };
        match &self.0 {
            Storage::Band(m) => {
                for (r, row) in m.a.chunks_exact(m.bw + 1).enumerate() {
                    for (k, v) in row.iter().enumerate().filter(|(_, v)| **v != 0.0) {
                        add(r, v * at(r + k));
                        if k > 0 {
                            add(r + k, v * at(r));
                        }
                    }
                }
            }
            Storage::Dense(a, n) => {
                for (r, row) in a.chunks_exact((*n).max(1)).enumerate() {
                    add(r, row.iter().zip(x).map(|(v, x)| v * x).sum());
                }
            }
            Storage::Blocks(m) => {
                for ((r, s), v) in &m.entries {
                    add(*r, v * at(*s));
                }
            }
        }
        y
    }

    /// The factor every right-hand side is substituted into.
    fn factor(self) -> Result<Factor> {
        Ok(match self.0 {
            Storage::Band(m) => Factor::Band(m.factor_rows()?),
            Storage::Dense(a, n) => {
                dimension(n)?;
                Factor::Dense(cholesky_factor(a, n)?, n)
            }
            Storage::Blocks(m) => Factor::Blocks(m.factor()?),
        })
    }
}

/// How far rounding may have moved a solution, against its greatest entry, for
/// [`Normal::solve_refined`] to leave it alone.
const ACCURATE: f64 = 1e-4;

/// The last correction [`Normal::solve_refined`] accepts, against the solution's greatest entry.
const SETTLED: f64 = 1e-3;

/// Most corrections [`Normal::solve_refined`] makes: one that settles shrinks several times over
/// at each.
const MAX_CORRECTIONS: usize = 8;

/// A factored [`Normal`].
enum Factor {
    Band(Band),
    Dense(Vec<f64>, usize),
    Blocks(BlockFactor),
}

impl Factor {
    /// The solution for one right-hand side.
    fn substitute(&self, b: &[f64]) -> Result<Vec<f64>> {
        match self {
            Factor::Band(m) => m.substitute(b.to_vec()),
            Factor::Dense(a, n) => cholesky_substitute(a, b.to_vec(), *n),
            Factor::Blocks(m) => m.substitute(b),
        }
    }

    /// What `x` still has to change to solve `matrix·x = b` (this is the matrix's factor), and
    /// the greatest entry of that against the greatest of `x`.
    fn correction(&self, matrix: &Normal, b: &[f64], x: &[f64]) -> Result<(Vec<f64>, f64)> {
        let greatest = |v: &[f64]| v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        let left: Vec<f64> = b.iter().zip(matrix.times(x)).map(|(b, y)| b - y).collect();
        let change = self.substitute(&left)?;
        let size = greatest(x);
        let moved = if size > 0.0 {
            greatest(&change) / size
        } else {
            0.0
        };
        Ok((change, moved))
    }
}

/// The normal equations of patches about a centre, solved by blocks: each patch's interior
/// unknowns (coordinates of control points only that patch holds, coupled to no other patch's)
/// form a banded block, eliminated exactly onto the shared unknowns (the spokes', the centre's,
/// and any a row couples across patches) by their Schur complement, which is solved dense; the
/// interiors then follow by back substitution. Entries are kept sparse until the blocks are
/// known (callers add both halves of the symmetric matrix), in ordered maps: the eliminations
/// sum them in their order, so a hashed map's order (another each run) would make the fill
/// differ in its last bits from one run to the next, and a design read back another surface.
#[derive(Clone)]
struct BlockNormal {
    /// Each coordinate's patch when only one patch holds its point, else `None`.
    owner: Vec<Option<usize>>,
    entries: std::collections::BTreeMap<(usize, usize), f64>,
    invalid_shape: bool,
}

impl BlockNormal {
    fn new(owner: Vec<Option<usize>>) -> Result<BlockNormal> {
        dimension(owner.len())?;
        if owner.iter().flatten().any(|p| *p >= MAX_COORDINATES) {
            return refuse(LinearSolveFailure::InvalidShape);
        }
        Ok(BlockNormal {
            owner,
            entries: std::collections::BTreeMap::new(),
            invalid_shape: false,
        })
    }

    fn add(&mut self, r: usize, s: usize, v: f64) {
        if r >= self.owner.len() || s >= self.owner.len() {
            self.invalid_shape = true;
            return;
        }
        if v != 0.0 {
            *self.entries.entry((r, s)).or_insert(0.0) += v;
        }
    }

    fn solve(self, b: &[f64]) -> Result<Vec<f64>> {
        if b.len() != self.owner.len() {
            return refuse(LinearSolveFailure::InvalidShape);
        }
        self.factor()?.substitute(b)
    }

    /// Everything of the solve that does not read the right-hand side: the shared unknowns, each
    /// patch's factored interior block with its `z_j = A_kk⁻¹ A_k,j` and its coupling, and the
    /// factored Schur complement `S − Σ A_Bk Z`.
    fn factor(mut self) -> Result<BlockFactor> {
        let n = self.owner.len();
        if self.invalid_shape || self.entries.keys().any(|(r, c)| *r >= n || *c >= n) {
            return refuse(LinearSolveFailure::InvalidShape);
        }
        // A coordinate coupled to another patch's interior is shared too.
        let mut coupled = filled(n, false)?;
        for (r, c) in self.entries.keys() {
            if matches!((self.owner.get(*r).copied().flatten(), self.owner.get(*c).copied().flatten()), (Some(a), Some(b)) if a != b)
            {
                if let Some(mark) = coupled.get_mut(*r) {
                    *mark = true;
                }
                if let Some(mark) = coupled.get_mut(*c) {
                    *mark = true;
                }
            }
        }
        for (owner, coupled) in self.owner.iter_mut().zip(coupled) {
            if coupled {
                *owner = None;
            }
        }
        let shared: Vec<usize> = (0..n)
            .filter(|x| self.owner.get(*x).copied().flatten().is_none())
            .collect();
        if shared.len() > MAX_SHARED_UNKNOWNS {
            return refuse(LinearSolveFailure::SharedLimit {
                given: shared.len(),
            });
        }
        let mut place = filled(n, usize::MAX)?;
        for (i, x) in shared.iter().enumerate() {
            if let Some(slot) = place.get_mut(*x) {
                *slot = i;
            }
        }
        let patches = self
            .owner
            .iter()
            .flatten()
            .copied()
            .max()
            .map_or(0, |m| m + 1);
        let mut interior: Vec<Vec<usize>> = filled(patches, Vec::new())?;
        for (x, o) in self.owner.iter().enumerate() {
            if let Some(list) = o.and_then(|p| interior.get_mut(p)) {
                if let Some(slot) = place.get_mut(x) {
                    *slot = list.len();
                }
                list.push(x);
            }
        }
        let m = shared.len();
        // The shared block, and per patch its block, its coupling to the shared unknowns.
        let mut s_mat = filled(m * m, 0.0)?;
        let mut blocks: Vec<std::collections::BTreeMap<(usize, usize), f64>> =
            filled(patches, std::collections::BTreeMap::new())?;
        let mut couple: Vec<std::collections::BTreeMap<(usize, usize), f64>> =
            filled(patches, std::collections::BTreeMap::new())?;
        for ((r, c), v) in std::mem::take(&mut self.entries) {
            let (or, oc) = (
                self.owner.get(r).copied().flatten(),
                self.owner.get(c).copied().flatten(),
            );
            let (pr, pc) = (
                place.get(r).copied().unwrap_or(0),
                place.get(c).copied().unwrap_or(0),
            );
            match (or, oc) {
                (None, None) => {
                    if let Some(x) = s_mat.get_mut(pr * m + pc) {
                        *x += v;
                    }
                }
                (Some(p), Some(_)) => {
                    if let Some(blk) = blocks.get_mut(p) {
                        *blk.entry((pr, pc)).or_insert(0.0) += v;
                    }
                }
                // Interior row, shared column (the transposed entry is its mirror).
                (Some(p), None) => {
                    if let Some(cp) = couple.get_mut(p) {
                        *cp.entry((pr, pc)).or_insert(0.0) += v;
                    }
                }
                (None, Some(_)) => {}
            }
        }
        let mut parts: Vec<FactoredPart> = Vec::new();
        for p in 0..patches {
            let ids = interior.get(p).map_or(&[][..], Vec::as_slice);
            let k = ids.len();
            let blk = blocks.get(p).cloned().unwrap_or_default();
            let bw = blk.keys().map(|(r, c)| r.abs_diff(*c)).max().unwrap_or(0);
            let mut band = Band::new(k.max(1), bw)?;
            for (&(r, c), &v) in &blk {
                band.add(r, c, v);
            }
            if k == 0 {
                parts.push(FactoredPart {
                    band,
                    z: Vec::new(),
                    by_column: std::collections::BTreeMap::new(),
                });
                continue;
            }
            let band = band.factor_rows()?;
            // Per shared column j coupled to this patch, z_j = A_kk⁻¹ A_k,j.
            let mut columns: std::collections::BTreeMap<usize, Vec<f64>> =
                std::collections::BTreeMap::new();
            for (&(r, j), &v) in couple.get(p).into_iter().flatten() {
                if let std::collections::btree_map::Entry::Vacant(entry) = columns.entry(j) {
                    entry.insert(filled(k, 0.0)?);
                }
                if let Some(cell) = columns.get_mut(&j).and_then(|col| col.get_mut(r)) {
                    *cell += v;
                }
            }
            let mut z: Vec<(usize, Vec<f64>)> = Vec::new();
            for (j, col) in columns {
                z.push((j, band.substitute(col)?));
            }
            // S −= A_Bk·Z, A_Bk the transpose of the coupling (the right-hand side's part,
            // rhs −= A_Bk·g, is the substitution's).
            let coupling = couple.get(p).cloned().unwrap_or_default();
            let mut by_column: std::collections::BTreeMap<usize, Vec<(usize, f64)>> =
                std::collections::BTreeMap::new();
            for (&(r, j), &v) in &coupling {
                by_column.entry(j).or_default().push((r, v));
            }
            for (i, entries) in &by_column {
                for (j, zj) in &z {
                    if let Some(x) = s_mat.get_mut(i * m + j) {
                        *x -= dot(entries, zj);
                    }
                }
            }
            parts.push(FactoredPart { band, z, by_column });
        }
        let s_factor = if m > 0 {
            cholesky_factor(s_mat, m)?
        } else {
            Vec::new()
        };
        Ok(BlockFactor {
            n,
            shared,
            interior,
            parts,
            s_factor,
        })
    }
}

/// `Σ v · w[r]` over a coupling column's entries `(r, v)`, in their order.
fn dot(entries: &[(usize, f64)], w: &[f64]) -> f64 {
    entries
        .iter()
        .map(|(r, v)| v * w.get(*r).copied().unwrap_or(0.0))
        .sum::<f64>()
}

/// One patch of a factored [`BlockNormal`]: its factored interior block, `z_j` per shared column
/// coupled to it, and its coupling by shared column (`(interior row, value)` entries).
struct FactoredPart {
    band: Band,
    z: Vec<(usize, Vec<f64>)>,
    by_column: std::collections::BTreeMap<usize, Vec<(usize, f64)>>,
}

/// A [`BlockNormal`] factored ([`BlockNormal::factor`]): what [`BlockFactor::substitute`] needs
/// for each right-hand side.
struct BlockFactor {
    n: usize,
    shared: Vec<usize>,
    interior: Vec<Vec<usize>>,
    parts: Vec<FactoredPart>,
    /// The Schur complement's dense Cholesky factor.
    s_factor: Vec<f64>,
}

impl BlockFactor {
    /// The solution for one right-hand side: per patch `g = A_kk⁻¹ b_k` and `rhs −= A_Bk·g`, the
    /// shared unknowns from the factored complement, then the interiors by back substitution.
    fn substitute(&self, b: &[f64]) -> Result<Vec<f64>> {
        let n = self.n;
        if b.len() != n {
            return refuse(LinearSolveFailure::InvalidShape);
        }
        let m = self.shared.len();
        let mut rhs: Vec<f64> = self
            .shared
            .iter()
            .map(|x| b.get(*x).copied().unwrap_or(0.0))
            .collect();
        let mut gs: Vec<Vec<f64>> = Vec::new();
        for (p, part) in self.parts.iter().enumerate() {
            let ids = self.interior.get(p).map_or(&[][..], Vec::as_slice);
            if ids.is_empty() {
                gs.push(Vec::new());
                continue;
            }
            let bk: Vec<f64> = ids
                .iter()
                .map(|x| b.get(*x).copied().unwrap_or(0.0))
                .collect();
            let g = part.band.substitute(bk)?;
            for (i, entries) in &part.by_column {
                if let Some(x) = rhs.get_mut(*i) {
                    *x -= dot(entries, &g);
                }
            }
            gs.push(g);
        }
        let xs = if m > 0 {
            cholesky_substitute(&self.s_factor, rhs, m)?
        } else {
            Vec::new()
        };
        let mut x = filled(n, 0.0)?;
        for (i, id) in self.shared.iter().enumerate() {
            if let Some(slot) = x.get_mut(*id) {
                *slot = xs.get(i).copied().unwrap_or(0.0);
            }
        }
        for (p, (part, g)) in self.parts.iter().zip(&gs).enumerate() {
            let ids = self.interior.get(p).map_or(&[][..], Vec::as_slice);
            for (r, id) in ids.iter().enumerate() {
                let mut v = g.get(r).copied().unwrap_or(0.0);
                for (j, zj) in &part.z {
                    v -= zj.get(r).copied().unwrap_or(0.0) * xs.get(*j).copied().unwrap_or(0.0);
                }
                if let Some(slot) = x.get_mut(*id) {
                    *slot = v;
                }
            }
        }
        if x.iter().any(|v| !v.is_finite()) {
            return refuse(LinearSolveFailure::BlocksNonFinite);
        }
        Ok(x)
    }
}

/// Solve the symmetric positive definite `a·x = b` (dense, `n × n`).
fn cholesky(a: Vec<f64>, b: Vec<f64>, n: usize) -> Result<Vec<f64>> {
    dimension(n)?;
    if a.len() != n * n || b.len() != n {
        return refuse(LinearSolveFailure::InvalidShape);
    }
    let a = cholesky_factor(a, n)?;
    cholesky_substitute(&a, b, n)
}

/// The dense Cholesky factor of [`cholesky`]: the lower triangle of `a` overwritten by `L`
/// (`a = L·Lᵀ`), column by column.
fn cholesky_factor(mut a: Vec<f64>, n: usize) -> Result<Vec<f64>> {
    if a.len() != n * n {
        return refuse(LinearSolveFailure::InvalidShape);
    }
    let at = |a: &[f64], r: usize, c: usize| a.get(r * n + c).copied().unwrap_or(0.0);
    for c in 0..n {
        let mut d = at(&a, c, c);
        for k in 0..c {
            // `det::powi(x, 2)` in the kernel: `x * x` exactly (powi by 2 is one multiply).
            let x = at(&a, c, k);
            d -= x * x;
        }
        if d.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) || !d.is_finite() {
            return refuse(LinearSolveFailure::PatchSingular);
        }
        let d = d.sqrt();
        if let Some(x) = a.get_mut(c * n + c) {
            *x = d;
        }
        for r in c + 1..n {
            let mut v = at(&a, r, c);
            for k in 0..c {
                v -= at(&a, r, k) * at(&a, c, k);
            }
            if let Some(x) = a.get_mut(r * n + c) {
                *x = v / d;
            }
        }
    }
    Ok(a)
}

/// `L·Lᵀ·x = b` with a factor from [`cholesky_factor`].
fn cholesky_substitute(a: &[f64], mut b: Vec<f64>, n: usize) -> Result<Vec<f64>> {
    if a.len() != n * n || b.len() != n {
        return refuse(LinearSolveFailure::InvalidShape);
    }
    let at = |a: &[f64], r: usize, c: usize| a.get(r * n + c).copied().unwrap_or(0.0);
    for r in 0..n {
        let mut v = b.get(r).copied().unwrap_or(0.0);
        for k in 0..r {
            v -= at(a, r, k) * b.get(k).copied().unwrap_or(0.0);
        }
        if let Some(x) = b.get_mut(r) {
            *x = v / at(a, r, r);
        }
    }
    for r in (0..n).rev() {
        let mut v = b.get(r).copied().unwrap_or(0.0);
        for k in r + 1..n {
            v -= at(a, k, r) * b.get(k).copied().unwrap_or(0.0);
        }
        if let Some(x) = b.get_mut(r) {
            *x = v / at(a, r, r);
        }
    }
    if b.iter().any(|x| !x.is_finite()) {
        return refuse(LinearSolveFailure::PatchNonFinite);
    }
    Ok(b)
}

#[cfg(test)]
#[path = "ordered_solve_tests.rs"]
mod tests;
