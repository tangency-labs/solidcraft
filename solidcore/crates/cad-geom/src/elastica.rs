//! Discrete elastica on unit tangents. The Newton system has a chain of 2×2
//! blocks bordered by three closure rows per span. Eliminating each border
//! immediately after its span keeps the front bounded even across free eyes.

use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;

/// Midpoint integration of -g·r / ell³. A change of tangent i moves
/// everything downstream plus half its own segment. The objective used here
/// is twice the physical energy divided by EI, since bending is Σ|Δt|²/h.
/// Multiplying by L and using fractions of L gives 2 (L/ell)³ for the load.
pub fn gravity_gradient(steps: &[f64], load: Vec3) -> Vec<Vec3> {
    let mut gradient = Vec::new();
    fill_gradient(&mut gradient, steps, load);
    gradient
}

/// Refill a retained load buffer for the current material grid.
pub fn fill_gradient(gradient: &mut Vec<Vec3>, steps: &[f64], load: Vec3) {
    let mut tail = 0.0;
    gradient.clear();
    for &h in steps.iter().rev() {
        gradient.push(load * (-2.0 * h * (tail + 0.5 * h)));
        tail += h;
    }
    gradient.reverse();
}

/// Variable part of the potential for a fixed span.
pub fn potential(gradient: &[Vec3], t: &[Vec3]) -> f64 {
    gradient.iter().zip(t).map(|(g, &v)| g.dot(v)).sum()
}

/// Distance tolerance for a held length, independent of origin.
pub fn taut_tol(length: f64) -> f64 {
    32.0 * f64::EPSILON * length
}

/// Normalize independently of the units used for gravity.
pub fn direction(v: Vec3) -> Option<Vec3> {
    let scale = v.x.abs().max(v.y.abs()).max(v.z.abs());
    (v / scale).normalized()
}

/// Circumradius through three vertices. Scale both chords before forming
/// the third side. With unit directions the area factor is just sin(turn).
pub fn radius(a: Vec3, b: Vec3) -> Option<f64> {
    let scale = a.len().max(b.len());
    let (x, y) = (a / scale, b / scale);
    let sine = direction(x)?.cross(direction(y)?).len();
    let r = 0.5 * (x + y).len() / sine * scale;
    (r.is_finite() && r > 0.0).then_some(r)
}

/// Same integral from reconstructed points, measured relative to a common
/// datum so comparisons of sliding splits are translation invariant.
pub fn polyline_potential(points: &[Vec3], datum: Vec3, load: Vec3) -> f64 {
    points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(&a, &b)| -(b - a).len() * load.dot((a - datum) + (b - datum)))
        .sum()
}

/// Symmetric geometric progression from each clamp. Each fixed cell
/// consumes at most twice its length in slack. Add pairs of cells if
/// the prescribed end length cannot reach the middle at ratio 2.5.
pub fn spacing(n: usize, length: f64, slack: f64) -> Vec<f64> {
    let mut out = Vec::new();
    fill_spacing(&mut out, n, length, slack);
    out
}

/// Fill the caller's graded step buffer. Empty if the budget cannot
/// represent this span at the requested ratio.
pub fn fill_spacing(steps: &mut Vec<f64>, mut n: usize, length: f64, slack: f64) {
    steps.clear();
    if !(4..=1024).contains(&n) || !length.is_finite() || slack <= 0.0 {
        return;
    }
    let end = (length / (n * n) as f64).min(slack / 8.0);
    let sum = |count: usize, r: f64| {
        let mut h = end;
        let mut total = 0.0;
        for _ in 0..count / 2 {
            total += 2.0 * h;
            h *= r;
        }
        if count % 2 == 1 {
            total += h;
        }
        total
    };
    while sum(n, 2.5) < length && n <= 1024 {
        n += 2;
    }
    if n > 1024 {
        return;
    }
    let (mut lo, mut hi) = (1.0, 2.5);
    for _ in 0..54 {
        let r = (lo + hi) * 0.5;
        if sum(n, r) < length {
            lo = r;
        } else {
            hi = r;
        }
    }
    let mut h = end * length / sum(n, hi);
    steps.resize(n, 0.0);
    for cell in steps.iter_mut().take(n.div_ceil(2)) {
        *cell = h;
        h *= hi;
    }
    for i in 0..n / 2 {
        if let Some(&value) = steps.get(i)
            && let Some(left) = steps.get_mut(n - 1 - i)
        {
            *left = value;
        }
    }
}

/// Compare material partitions, ignoring overall changes in length.
pub fn same_grid(points: &[Vec3], steps: &[f64]) -> bool {
    if points.len() != steps.len() + 1 {
        return false;
    }
    let lengths = points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(&a, &b)| (b - a).len());
    let total = lengths.clone().sum::<f64>();
    let scale = total / steps.iter().sum::<f64>();
    lengths
        .zip(steps)
        .all(|(h, &want)| (h - scale * want).abs() <= 1e-10 * total)
}

/// Interpolate unit directions at material midpoints with one monotone
/// walk. Source spacing comes from the polyline, including refined ends.
pub fn resample(points: &[Vec3], tangents: &[Vec3], steps: &[f64]) -> Option<Vec<Vec3>> {
    let lengths = points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(&a, &b)| (b - a).len());
    if points.len() != tangents.len() + 1
        || lengths.clone().any(|h| h <= 0.0 || !h.is_finite())
        || steps.iter().any(|&h| h <= 0.0 || !h.is_finite())
        || tangents
            .iter()
            .zip(tangents.iter().skip(1))
            .any(|(&a, &b)| (a + b).len() < 1e-9)
    {
        return None;
    }
    let total = lengths.clone().sum::<f64>();
    let scale = total / steps.iter().sum::<f64>();
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let mut s = 0.0;
    let mut knots = lengths.zip(tangents).map(|(h, &t)| {
        s += h;
        (s - 0.5 * h, t)
    });
    let mut a = knots.next()?;
    let mut b = knots.next();
    let mut at = 0.0;
    steps
        .iter()
        .map(|&h| {
            at += h;
            let x = (at - 0.5 * h) * scale;
            while let Some(next) = b {
                if x <= next.0 {
                    let f = ((x - a.0) / (next.0 - a.0)).max(0.0);
                    return a.1.lerp(next.1, f).normalized();
                }
                a = next;
                b = knots.next();
            }
            Some(a.1)
        })
        .collect()
}

/// Basis shared by the energy, constraints and retraction.
pub fn tangent_basis(v: Vec3) -> (Vec3, Vec3) {
    let u = v.any_perp().normalized().unwrap_or(Vec3::X);
    (u, v.cross(u))
}

/// Apply a tangent-plane displacement and return to the unit sphere.
pub fn retract(v: Vec3, dx: &[f64], col: usize, alpha: f64) -> Option<Vec3> {
    let (u, w) = tangent_basis(v);
    (v + u * (alpha * dx.get(col)?) + w * (alpha * dx.get(col + 1)?)).normalized()
}

/// End minus the target anchor.
pub fn closure(t: &[Vec3], steps: &[f64], chord: Vec3) -> Vec3 {
    t.iter()
        .zip(steps)
        .fold(Vec3::ZERO, |p, (&v, &h)| p + v * h)
        - chord
}

/// Closure work in the line search.
pub fn work(t: &[Vec3], steps: &[f64], chord: Vec3, force: Vec3) -> f64 {
    closure(t, steps, chord).dot(force)
}

/// Least-change Gauss-Newton correction with Gram matrix Σ h²(I−ttᵀ).
pub fn project_span(
    t: &mut [Vec3],
    steps: &[f64],
    cols: &[Option<usize>],
    chord: Vec3,
    tol: f64,
) -> Option<()> {
    if t.len() != steps.len() || t.len() != cols.len() {
        return None;
    }
    for _ in 0..30 {
        let miss = closure(t, steps, chord);
        if miss.len() <= tol {
            return Some(());
        }
        let mut gram = Mat3::default();
        for ((&v, &h), col) in t.iter().zip(steps).zip(cols) {
            if col.is_none() {
                continue;
            }
            let a = [v.x, v.y, v.z];
            for ((i, row), x) in gram.iter_mut().enumerate().zip(a) {
                for ((j, cell), y) in row.iter_mut().enumerate().zip(a) {
                    *cell += h * h * (f64::from(i == j) - x * y);
                }
            }
        }
        let inv = inverse3(gram, &mut 0)?;
        let y = Vec3::from(inv.map(|row| Vec3::from(row).dot(miss)));
        for ((v, &h), col) in t.iter_mut().zip(steps).zip(cols) {
            if col.is_some() {
                *v = (*v - (y - *v * v.dot(y)) * h).normalized()?;
            }
        }
    }
    None
}

/// A turn between two segments identified by (span, local segment).
pub struct Pair {
    /// Earlier segment.
    pub a: (usize, usize),
    /// Later segment.
    pub b: (usize, usize),
    /// Reciprocal mean step length.
    pub inv_h: f64,
}

/// One linearization, including the previous closure force for the sphere's curvature.
#[derive(Clone, Copy)]
pub struct Span<'a> {
    /// Unit directions.
    pub t: &'a [Vec3],
    /// Segment lengths.
    pub h: &'a [f64],
    /// Gravity energy derivative in ambient coordinates.
    pub load: &'a [Vec3],
    /// First coordinate of each free tangent, absent for clamps.
    pub columns: &'a [Option<usize>],
    /// Closure multiplier.
    pub force: Vec3,
    /// Actual end minus prescribed end. None on a frozen span.
    pub miss: Option<Vec3>,
}

/// Newton solution in the same tangent basis as the retraction.
#[derive(Default)]
pub struct Step {
    /// Undamped tangent gradient including the input closure force.
    pub imbalance: f64,
    /// Two coordinates per free segment.
    pub turns: Vec<f64>,
    /// New force per span.
    pub forces: Vec<Vec3>,
    /// Largest tangent turn.
    pub largest: f64,
    /// True if the shifted Hessian is positive on the closure nullspace.
    pub stable: bool,
}

type Matrix<const R: usize, const C: usize> = [[f64; C]; R];
type Mat2 = Matrix<2, 2>;
type Mat3 = Matrix<3, 3>;

fn transpose<const R: usize, const C: usize>(a: Matrix<R, C>) -> Matrix<C, R> {
    let mut rows = a.map(IntoIterator::into_iter);
    std::array::from_fn(|_| rows.each_mut().map(|r| r.next().unwrap_or_default()))
}

fn mul<const R: usize, const K: usize, const C: usize>(
    a: Matrix<R, K>,
    b: Matrix<K, C>,
) -> Matrix<R, C> {
    a.map(|row| {
        let mut out = [0.0; C];
        for (x, r) in row.into_iter().zip(b) {
            for (y, z) in out.iter_mut().zip(r) {
                *y += x * z;
            }
        }
        out
    })
}

fn subtract<const R: usize, const C: usize>(a: &mut Matrix<R, C>, b: Matrix<R, C>) {
    for (x, y) in a.iter_mut().flatten().zip(b.into_iter().flatten()) {
        *x -= y;
    }
}

// Signed pivots are intentional. A buckled rod can be stable on the
// constraint surface even though the ambient tangent Hessian is indefinite.
fn inverse2([[a, b], [_, d]]: Mat2, negative: &mut usize) -> Option<Mat2> {
    let det = a * d - b * b;
    let size = a.abs().max(b.abs()).max(d.abs());
    if !det.is_finite() || det.abs() <= 64.0 * f64::EPSILON * size * size {
        return None;
    }
    *negative += if det < 0.0 {
        1
    } else {
        2 * usize::from(a < 0.0)
    };
    Some([[d / det, -b / det], [-b / det, a / det]])
}

fn inverse3(m: Mat3, negative: &mut usize) -> Option<Mat3> {
    let [a, b, c] = m.map(Vec3::from);
    let adj = [b.cross(c), c.cross(a), a.cross(b)];
    let det = a.dot(adj[0]);
    let size = m.iter().flatten().fold(0.0_f64, |x, y| x.max(y.abs()));
    if !det.is_finite() || det.abs() <= 64.0 * f64::EPSILON * size * size * size {
        return None;
    }
    // All eigenvalues are real. Their product fixes parity, and trace
    // and the sum of pair products distinguish a definite triple.
    let trace = a.x + b.y + c.z;
    let pairs = adj[0].x + adj[1].y + adj[2].z;
    *negative += if det < 0.0 {
        if trace < 0.0 && pairs > 0.0 { 3 } else { 1 }
    } else if trace > 0.0 && pairs > 0.0 {
        0
    } else {
        2
    };
    Some(transpose(adj.map(|row| (row / det).into())))
}

struct Block {
    paired: bool,
    diag: Mat2,
    next: Mat2,
    border: Matrix<2, 3>,
    rhs: Matrix<2, 1>,
}

#[derive(Default)]
struct Closure {
    before_last: bool,
    diag: Mat3,
    next: Matrix<3, 2>,
    rhs: Matrix<3, 1>,
}

impl Block {
    // At an inflection of an odd grid a leading principal minor can
    // vanish even for a regular KKT system. Eliminate two neighbours
    // together when a single pivot would lose half the significant bits.
    fn weak(&self) -> bool {
        let [[a, b], [_, d]] = self.diag;
        let scale = self
            .next
            .iter()
            .flatten()
            .fold(a.abs().max(d.abs()), |s, x| s.max(x.abs()));
        (a * d - b * b).abs() < f64::EPSILON.sqrt() * scale * scale
    }

    // Invert [D U; Uᵀ E] via the Schur complement of E. Both solved
    // rows now depend directly on the same following block.
    fn eliminate_pair(
        &mut self,
        right: &mut Self,
        after: &mut Self,
        border: &mut Closure,
        negative: &mut usize,
    ) -> Option<()> {
        fn solve<const C: usize>(
            [id, ie, u, v]: [Mat2; 4],
            mut a: Matrix<2, C>,
            b: Matrix<2, C>,
        ) -> (Matrix<2, C>, Matrix<2, C>) {
            let mut y = mul(ie, b);
            subtract(&mut a, mul(u, y));
            let x = mul(id, a);
            subtract(&mut y, mul(v, x));
            (x, y)
        }
        let ie = inverse2(right.diag, negative)?;
        let u = self.next;
        let v = mul(ie, transpose(u));
        subtract(&mut self.diag, mul(u, v));
        let id = inverse2(self.diag, negative)?;
        let left = transpose(self.border);
        let middle = transpose(right.border);
        let down = transpose(right.next);
        let factors = [id, ie, u, v];
        (self.rhs, right.rhs) = solve(factors, self.rhs, right.rhs);
        (self.border, right.border) = solve(factors, self.border, right.border);
        (self.next, right.next) = solve(factors, Mat2::default(), right.next);
        self.paired = true;
        for (a, b) in [(left, &*self), (middle, &*right)] {
            subtract(&mut border.diag, mul(a, b.border));
            subtract(&mut border.rhs, mul(a, b.rhs));
            subtract(&mut border.next, mul(a, b.next));
        }
        subtract(&mut after.diag, mul(down, right.next));
        subtract(&mut after.rhs, mul(down, right.rhs));
        Some(())
    }

    // At most two neighbours remain: the next tangent and this closure.
    fn eliminate(
        &mut self,
        next: Option<&mut Self>,
        border: &mut Closure,
        negative: &mut usize,
    ) -> Option<()> {
        let inv = inverse2(self.diag, negative)?;
        let down = transpose(self.next);
        let left = transpose(self.border);
        self.rhs = mul(inv, self.rhs);
        self.next = mul(inv, self.next);
        self.border = mul(inv, self.border);
        subtract(&mut border.diag, mul(left, self.border));
        subtract(&mut border.rhs, mul(left, self.rhs));
        if let Some(next) = next {
            subtract(&mut next.diag, mul(down, self.next));
            subtract(&mut next.rhs, mul(down, self.rhs));
            subtract(&mut border.next, mul(left, self.next));
        }
        Some(())
    }
}

impl Closure {
    fn eliminate(&mut self, next: Option<&mut Block>, negative: &mut usize) -> Option<()> {
        let inv = inverse3(self.diag, negative)?;
        let down = transpose(self.next);
        self.rhs = mul(inv, self.rhs);
        self.next = mul(inv, self.next);
        if let Some(next) = next {
            subtract(&mut next.diag, mul(down, self.next));
            subtract(&mut next.rhs, mul(down, self.rhs));
        }
        Some(())
    }
}

/// Solve H dx + Aᵀ λ = -g, A dx = -miss. A free tangent contributes
/// h [u v] to A. The Hessian diagonal includes -t·(∇E+h μ) from retracting
/// onto the sphere. Returns None for deficient pivots or invalid data.
pub fn newton_step(spans: &[Span<'_>], pairs: &[Pair], damping: f64) -> Option<Step> {
    let mut work = Workspace::default();
    System {
        count: spans.len(),
        span: |i| spans.get(i).copied(),
        pairs,
        spin: None,
    }
    .factor(&mut work, damping, false)?;
    Some(work.step)
}

/// Reusable factorization storage.
#[derive(Default)]
pub struct Workspace {
    blocks: Vec<Block>,
    basis: Vec<[Vec3; 2]>,
    closures: Vec<(std::ops::Range<usize>, Closure)>,
    /// Solution, overwritten by each factorization.
    pub step: Step,
}

impl Workspace {
    /// Reserve outside the Newton loop, including probes.
    pub fn prepare(&mut self, n: usize, count: usize) {
        self.blocks.clear();
        self.blocks.reserve(n);
        self.basis.clear();
        self.basis.reserve(n);
        self.closures.clear();
        self.closures.reserve(count);
        self.step.turns.resize(2 * n, 0.0);
        self.step.forces.resize(count, Vec3::ZERO);
    }
}

/// Borrow spans on demand so no vector of temporary references is needed.
pub struct System<'a, F> {
    /// Span count.
    pub count: usize,
    /// Lookup by span index.
    pub span: F,
    /// Bending interactions.
    pub pairs: &'a [Pair],
    /// Axis of an exact rigid spin symmetry, if present.
    pub spin: Option<Vec3>,
}

/// A common chord axis leaves a free spin only if the load and all
/// prescribed directions are parallel to it.
pub fn spin_axis(chords: &[Vec3], clamps: impl Iterator<Item = Vec3>, load: Vec3) -> Option<Vec3> {
    let mut axes = chords
        .iter()
        .copied()
        .chain(clamps)
        .chain([load])
        .filter_map(direction);
    let first = axes.next()?;
    axes.all(|v| v.cross(first).len() < 1e-12).then_some(first)
}

impl<'a, F: Fn(usize) -> Option<Span<'a>>> System<'_, F> {
    /// Extract negative curvature only if the unshifted system is unstable.
    pub fn downhill(&self, work: &mut Workspace, mut high: f64) -> Option<()> {
        self.factor(work, 0.0, true)?;
        if work.step.stable {
            return None;
        }
        let mut low = 0.0;
        for _ in 0..18 {
            let mid = (low + high) * 0.5;
            if self.factor(work, mid, true).is_some() && work.step.stable {
                high = mid;
            } else {
                low = mid;
            }
        }
        self.factor(work, high, true)?;
        (work.step.stable && work.step.largest > 0.0).then_some(())
    }

    /// Factor the bordered system and back-substitute in the same buffers.
    pub fn factor(&self, work: &mut Workspace, damping: f64, probe: bool) -> Option<()> {
        if !damping.is_finite() || damping < 0.0 {
            return None;
        }
        let Workspace {
            blocks,
            basis,
            closures,
            step,
        } = work;
        blocks.clear();
        basis.clear();
        closures.clear();
        let pairs = self.pairs;
        let mut pin = None;
        let mut best = 0.0;
        for s in 0..self.count {
            let span = (self.span)(s)?;
            if span.h.len() != span.t.len()
                || span.columns.len() != span.t.len()
                || span.load.len() != span.t.len()
            {
                return None;
            }

            if !span.force.is_finite() || span.miss.is_some_and(|v| !v.is_finite()) {
                return None;
            }
            let first = blocks.len();
            for (((&t, &h), &g), &col) in span.t.iter().zip(span.h).zip(span.load).zip(span.columns)
            {
                if !h.is_finite() || !t.is_finite() || !g.is_finite() || (col.is_some() && h <= 0.0)
                {
                    return None;
                }
                let Some(col) = col else { continue };
                if col != 2 * blocks.len() {
                    return None;
                }
                let (u, v) = tangent_basis(t);
                let axes = [u, v];
                if let Some(axis) = self.spin {
                    for (component, w) in axes.iter().enumerate() {
                        let spin = axis.cross(t).dot(*w).abs();
                        if spin > best {
                            best = spin;
                            pin = Some((blocks.len(), component));
                        }
                    }
                }
                let d = damping - t.dot(g + span.force * h);
                basis.push(axes);
                blocks.push(Block {
                    paired: false,
                    diag: [[d, 0.0], [0.0, d]],
                    next: Mat2::default(),
                    border: axes.map(|v| (v * h).into()),
                    rhs: axes.map(|v| [-v.dot(g)]),
                });
            }
            if span.miss.is_some() != (blocks.len() > first) {
                return None;
            }
            if let Some(miss) = span.miss {
                let rhs = if probe {
                    [[0.0]; 3]
                } else {
                    [[-miss.x], [-miss.y], [-miss.z]]
                };
                closures.push((
                    first..blocks.len(),
                    Closure {
                        rhs,
                        ..Closure::default()
                    },
                ));
            }
        }
        let segment = |(s, i): (usize, usize)| {
            let span = (self.span)(s)?;
            Some((*span.t.get(i)?, span.columns.get(i)?.map(|k| k / 2)))
        };
        for pair in pairs {
            let (a, i) = segment(pair.a)?;
            let (b, j) = segment(pair.b)?;
            if !pair.inv_h.is_finite() || pair.inv_h <= 0.0 || pair.a >= pair.b {
                return None;
            }
            let w = 2.0 * pair.inv_h;
            // w I - w t·(t-other) I = w t·other I.
            let diag = w * a.dot(b);
            for (k, other) in [(i, b), (j, a)] {
                if let Some(k) = k {
                    let block = blocks.get_mut(k)?;
                    block.diag[0][0] += diag;
                    block.diag[1][1] += diag;
                    for (r, axis) in block.rhs.iter_mut().zip(basis.get(k)?) {
                        r[0] += w * axis.dot(other);
                    }
                }
            }
            if let (Some(i), Some(j)) = (i, j) {
                if j != i + 1 {
                    return None;
                }
                let right = basis.get(j)?;
                blocks.get_mut(i)?.next = basis.get(i)?.map(|u| right.map(|v| -w * u.dot(v)));
            }
        }

        step.imbalance = 0.0;
        for s in 0..self.count {
            let span = (self.span)(s)?;
            for col in span.columns.iter().flatten() {
                let block = blocks.get_mut(col / 2)?;
                // Solve for the force increment. Near stationarity this
                // avoids cancellation of large reactions in back substitution.
                for (rhs, axis) in block.rhs.iter_mut().zip(block.border) {
                    rhs[0] -= span.force.dot(axis);
                    let error = rhs[0].abs();
                    if !error.is_finite() {
                        return None;
                    }
                    step.imbalance = step.imbalance.max(error);
                }
            }
        }
        if probe {
            // Break even/odd and in-plane symmetries with a deterministic probe.
            for (i, block) in blocks.iter_mut().enumerate() {
                block.rhs = [[1.0 + 0.1 * (i % 7) as f64], [1.0 + 0.1 * (i % 5) as f64]];
            }
        }
        // Remove one redundant coordinate transverse to a rigid spin.
        // The stationarity residual above still checks every coordinate.
        if let Some((i, k)) = pin {
            let b = blocks.get_mut(i)?;
            *b.rhs.get_mut(k)? = [0.0];
            *b.border.get_mut(k)? = [0.0; 3];
            *b.next.get_mut(k)? = [0.0; 2];
            *b.diag.get_mut(k)?.get_mut(k)? = 1.0;
            if let Some(prev) = i.checked_sub(1).and_then(|j| blocks.get_mut(j)) {
                for row in &mut prev.next {
                    *row.get_mut(k)? = 0.0;
                }
            }
        }
        let mut negative = 0;
        let mut chain = blocks.iter_mut().peekable();
        for (range, border) in closures.iter_mut() {
            let mut indices = range.clone();
            while let Some(k) = indices.next() {
                let block = chain.next()?;
                // Inside the span the previous tangent carries fill into Aᵀ.
                // Across an eye the old border is eliminated before the new one.
                if k > range.start {
                    for (x, y) in block
                        .border
                        .iter_mut()
                        .flatten()
                        .zip(transpose(border.next).into_iter().flatten())
                    {
                        *x += y;
                    }
                    border.next = Matrix::default();
                }
                if k + 2 < range.end && block.weak() {
                    indices.next()?;
                    let right = chain.next()?;
                    block.eliminate_pair(right, chain.peek_mut()?, border, &mut negative)?;
                    continue;
                }
                // A free terminal tangent can leave the unbordered
                // Hessian singular at equilibrium. Pivot the three closure
                // rows first once the partial Schur block has full rank.
                if k + 1 == range.end && inverse3(border.diag, &mut 0).is_some() {
                    border.before_last = true;
                    border.next = transpose(block.border);
                    border.eliminate(Some(block), &mut negative)?;
                    block.border = Matrix::default();
                }
                block.eliminate(chain.peek_mut().map(|b| &mut **b), border, &mut negative)?;
            }
            if !border.before_last {
                border.eliminate(chain.peek_mut().map(|b| &mut **b), &mut negative)?;
            }
        }
        // By congruence the constrained Hessian is positive precisely when
        // the only negative eigenvalues are the three per independent closure.
        let stable = negative == 3 * closures.len();
        step.turns.resize(2 * blocks.len(), 0.0);
        step.forces.resize(self.count, Vec3::ZERO);
        step.forces.fill(Vec3::ZERO);
        let mut next = [[0.0]; 2];
        let mut largest = 0.0_f64;
        for (s, force) in step.forces.iter_mut().enumerate().rev() {
            let span = (self.span)(s)?;
            if span.miss.is_none() {
                continue;
            }
            let (range, mut border) = closures.pop()?;
            if !border.before_last {
                subtract(&mut border.rhs, mul(border.next, next));
            }
            let mut second = next;
            for k in range.rev() {
                let block = blocks.get(k)?;
                let mut x = block.rhs;
                subtract(
                    &mut x,
                    mul(block.next, if block.paired { second } else { next }),
                );
                second = next;
                subtract(&mut x, mul(block.border, border.rhs));
                let [[a], [b]] = x;
                let norm = a * a + b * b;
                if !norm.is_finite() {
                    return None;
                }
                largest = largest.max(norm);
                step.turns
                    .get_mut(2 * k..2 * k + 2)?
                    .copy_from_slice(&[a, b]);
                next = x;
                if border.before_last {
                    subtract(&mut border.rhs, mul(border.next, x));
                    border.before_last = false;
                }
            }
            *force = Vec3::from(border.rhs.map(|r| r[0])) + span.force;
        }
        step.largest = largest.sqrt();
        step.stable = stable;
        Some(())
    }
}

/// For a span free to spin round its chord, minimise gravity over that
/// spin exactly. This also disambiguates the inverted stationary point
/// after a load reversal. Axial clamps are unchanged by the rotation.
pub fn align_sag(t: &mut [Vec3], h: &[f64], chord: Vec3, load: Vec3, clamps: [Option<Vec3>; 2]) {
    let Some(axis) = chord.normalized() else {
        return;
    };
    if clamps
        .into_iter()
        .flatten()
        .any(|v| v.cross(axis).len2() > 1e-24)
    {
        return;
    }
    let mut tail = 0.0;
    let mut moment = Vec3::ZERO;
    for (&v, &step) in t.iter().zip(h).rev() {
        moment += v * (step * (tail + 0.5 * step));
        tail += step;
    }
    let across = |v: Vec3| {
        let p = v - axis * axis.dot(v);
        let norm = p.len();
        (norm > 1e-12 * v.len()).then(|| p / norm)
    };
    if let (Some(from), Some(to)) = (across(moment), across(load)) {
        let cos = from.dot(to);
        let sin = axis.dot(from.cross(to));
        for v in t {
            *v = *v * cos + axis.cross(*v) * sin + axis * ((1.0 - cos) * axis.dot(*v));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distributed_weight_matches_direct_midpoint_quadrature() {
        let h = [1.0, 3.0, 2.0];
        let t = [Vec3::X, Vec3::Y, Vec3::Z];
        let load = Vec3::new(0.01, 0.03, -0.02);
        let origin = Vec3::new(4.0, -2.0, 1.0);
        let integrate = |t: [Vec3; 3]| {
            let mut p = origin;
            let mut sum = 0.0;
            for (v, ds) in t.into_iter().zip(h) {
                let end = p + v * ds;
                sum -= 2.0 * ds * load.dot((p + end) * 0.5);
                p = end;
            }
            sum
        };
        let g = gravity_gradient(&h, load);
        assert!((potential(&g, &t) - 12.0 * load.dot(origin) - integrate(t)).abs() < 1e-14);
        for i in 0..3 {
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                let mut plus = t;
                let mut minus = t;
                plus[i] += axis;
                minus[i] -= axis;
                // Linear in the ambient tangents, so a unit difference is exact.
                assert!(
                    (0.5 * (integrate(plus) - integrate(minus)) - g[i].dot(axis)).abs() < 1e-14
                );
            }
        }
    }

    #[test]
    fn invalid_chain_data_is_rejected() {
        let span = Span {
            t: &[Vec3::X, Vec3::Y, Vec3::Z],
            h: &[1.0; 3],
            load: &[Vec3::ZERO; 3],
            columns: &[Some(0), Some(2), Some(4)],
            force: Vec3::ZERO,
            miss: Some(Vec3::ZERO),
        };
        let skip = Pair {
            a: (0, 0),
            b: (0, 2),
            inv_h: 1.0,
        };
        assert!(newton_step(&[span], &[skip], 1.0).is_none());
        for invalid in [
            Span {
                h: &[1.0; 2],
                ..span
            },
            Span { miss: None, ..span },
            Span {
                columns: &[None; 3],
                ..span
            },
            Span { load: &[], ..span },
        ] {
            assert!(newton_step(&[invalid], &[], 1.0).is_none());
        }
        assert!(resample(&[Vec3::X, Vec3::X], &[Vec3::X], &[1.0]).is_none());
        assert!(
            resample(
                &[Vec3::ZERO, Vec3::X, Vec3::ZERO],
                &[Vec3::X, -Vec3::X],
                &[2.0]
            )
            .is_none()
        );
    }

    #[test]
    fn stable_chain_needs_no_mode_search() {
        let span = Span {
            t: &[Vec3::X, Vec3::Y, Vec3::Z],
            h: &[1.0; 3],
            load: &[-Vec3::X, -Vec3::Y, -Vec3::Z],
            columns: &[Some(0), Some(2), Some(4)],
            force: Vec3::ZERO,
            miss: Some(Vec3::ZERO),
        };
        let system = System {
            count: 1,
            span: |_| Some(span),
            pairs: &[],
            spin: None,
        };
        let mut ws = Workspace::default();
        ws.prepare(3, 1);
        let before = (
            ws.blocks.capacity(),
            ws.basis.capacity(),
            ws.closures.capacity(),
            ws.step.turns.capacity(),
            ws.step.forces.capacity(),
        );
        assert!(system.downhill(&mut ws, 1.0).is_none());
        assert!(ws.step.stable);
        system.factor(&mut ws, 0.0, false).unwrap();
        assert_eq!(
            before,
            (
                ws.blocks.capacity(),
                ws.basis.capacity(),
                ws.closures.capacity(),
                ws.step.turns.capacity(),
                ws.step.forces.capacity()
            )
        );
    }

    #[test]
    fn a_parallel_chain_has_no_axial_closure_rank() {
        let span = Span {
            t: &[Vec3::X; 3],
            h: &[1.0; 3],
            load: &[Vec3::ZERO; 3],
            columns: &[Some(0), Some(2), Some(4)],
            force: Vec3::ZERO,
            miss: Some(Vec3::ZERO),
        };
        assert!(newton_step(&[span], &[], 1.0).is_none());
    }
}
