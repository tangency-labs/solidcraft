//! One Krawczyk step for a system of `N` equations in `N` unknowns, in rounded intervals, and
//! the Newton root it is centred on (not upstream; moved from
//! `offset::offset_executive::reach::net`, #15009, so that the blend code's copies can share
//! it, tangency-labs/solidcraft#15140).
//!
//! Krawczyk's operator (definitions-and-certificates.md §4.3): a box `Y` about a point `ỹ`
//! with `K(Y) = ỹ − C F(ỹ) + (I − C F′(Y)) (Y − ỹ)` strictly inside it holds a root of `F`,
//! for any matrix `C` [Krawczyk 1969; Moore 1977], where `F′(Y)` encloses `F`'s partials over
//! `Y` (or, for an `F` continuous and smooth piecewise across lines inside `Y`, their hull:
//! the mean-value form holds along every segment [Neumaier 1990, §2.1]). [`krawczyk`] takes
//! `C` (an approximate inverse of `F′` at `ỹ`, [`newton`]'s or a caller's), `F` at a point
//! box and `F′` over a box as closures, starts from a box of twice Newton's step about `ỹ`
//! and widens it (epsilon-inflation) for at most [`KRAWCZYK_STEPS`] steps, first every side
//! together, then, where that proves nothing, each side by what its own `K` needs. The small
//! inverses take their matrices by columns, as the callers' `F′` closures give them.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`krawczyk`], [`newton`], [`KRAWCZYK_STEPS`], [`NEWTON_STEPS`] | (not upstream: #15009's, moved) |
//! | [`inverse3`], [`inverse_of_columns2`], [`inverse_of_columns3`], [`inverse_of_columns4`] | (not upstream: #15009's, moved) |
//! | [`contraction`], [`k_operator`] | `sm_GnEncloseOver`'s `C`, `q` and `K` (the fork's order), extracted (#15140) |
//! | [`KNumber`], [`start_minus_y`], [`plus_c_times`] | `K`'s two sums, in the same order, for the feet's Taylor-model tube (not upstream: #14405's, #15140) |
//!
//! Deviations: [`krawczyk`]'s centre, first box, widening and step count are #15009's as they
//! were in `reach/net.rs`; its operator is the crate's one ([`contraction`], [`k_operator`],
//! the fork's `sm_GnEncloseOver` order, #15140), so its boxes differ from #15009's by
//! roundings only (each operation rounds outward; the order of the terms changed, not the
//! maths). [`contraction`], [`start_minus_y`] and [`plus_c_times`] take any [`KNumber`]:
//! [`Ivl`] for the certificate, `net.rs`, the ball and [`krawczyk`], a Taylor model
//! ([`TmN`]) for the feet's tube (`feet_tm.rs`, Rump's form about its polynomial), each in
//! the operations and order it had in its own copy, so every caller's bits are unchanged.

use crate::blend::fillet_section::certificate::inverse4;
use crate::blend::fillet_section::interval::{cmax, round_up, Ivl};
use crate::blend::fillet_section::tay::Ring;
use crate::blend::fillet_section::taylor_model::TmN;
use crate::error::Result;
use crate::geom::vector3d::Vec3;

/// The point interval 0 (a missing entry's value, as `IZ` in the certificate).
const ZERO: Ivl = Ivl::new(0.0, 0.0);

/// A number Krawczyk's operator is formed in: an interval, or a Taylor model in one
/// variable over intervals (`feet_tm.rs`'s tube), every operation rounding outward.
pub trait KNumber: Ring {
    /// `self` times the number `y`, as each caller's copy formed it: [`Ivl`]'s product
    /// `y · self`, [`TmN::scale`].
    #[must_use]
    fn scaled(self, y: f64) -> Self;
    /// The range of values `self` encloses: an [`Ivl`] itself, a [`TmN`]'s
    /// [`TmN::range`] over `[-1, 1]`.
    fn hull(self) -> Ivl;
}

impl KNumber for Ivl {
    fn scaled(self, y: f64) -> Self {
        Ivl::from(y) * self
    }
    fn hull(self) -> Ivl {
        self
    }
}

impl<const M: usize> KNumber for TmN<M> {
    fn scaled(self, y: f64) -> Self {
        self.scale(Ivl::from(y))
    }
    fn hull(self) -> Ivl {
        self.range()
    }
}

/// The most Krawczyk steps one root gets ([`krawczyk`]).
pub(crate) const KRAWCZYK_STEPS: usize = 8;

/// The most Newton steps for the root a Krawczyk box is centred on.
pub const NEWTON_STEPS: usize = 40;

/// The inverse of the 3 × 3 matrix of columns `c`, as rows; `None` where it is singular in
/// floating point.
pub(crate) fn inverse3(c: [Vec3; 3]) -> Option<[[f64; 3]; 3]> {
    let [a, b, d] = c;
    let det = a.dot(b.cross(d));
    if !(det.is_finite() && det != 0.0) {
        return None;
    }
    let rows = [b.cross(d), d.cross(a), a.cross(b)].map(|r| [r.x / det, r.y / det, r.z / det]);
    rows.iter().flatten().all(|x| x.is_finite()).then_some(rows)
}

/// Krawczyk's test about `mid` with the approximate inverse `c` (rows), `F` enclosed at a
/// point box by `value` and `F′` over a box by `jacobian` (columns): the box proved to hold
/// a root (module docs), or `None` where none is within [`KRAWCZYK_STEPS`] steps.
///
/// # Errors
///
/// Those of `value` and `jacobian` (a cancel).
pub fn krawczyk<const N: usize>(
    mid: [f64; N],
    c: [[f64; N]; N],
    value: &dyn Fn([Ivl; N]) -> Result<Option<[Ivl; N]>>,
    jacobian: &dyn Fn([Ivl; N]) -> Result<Option<[[Ivl; N]; N]>>,
) -> Result<Option<[Ivl; N]>> {
    Ok(krawczyk_region(mid, c, value, jacobian)?.map(|(root, _)| root))
}

/// [`krawczyk`]'s box and the box its test ran on, `Y`, in which the root it holds is the
/// only one (Krawczyk's strict inclusion `K(Y) ⊂ int Y` proves it unique there).
///
/// # Errors
///
/// As [`krawczyk`].
pub fn krawczyk_region<const N: usize>(
    mid: [f64; N],
    c: [[f64; N]; N],
    value: &dyn Fn([Ivl; N]) -> Result<Option<[Ivl; N]>>,
    jacobian: &dyn Fn([Ivl; N]) -> Result<Option<[[Ivl; N]; N]>>,
) -> Result<Option<([Ivl; N], [Ivl; N])>> {
    let Some(f) = value(mid.map(Ivl::from))? else {
        return Ok(None);
    };
    let times = |row: &[f64; N], x: &[Ivl; N]| {
        row.iter()
            .zip(x)
            .fold(Ivl::from(0.0), |s, (&r, &v)| s + Ivl::from(r) * v)
    };
    let cf: [Ivl; N] = c.map(|row| times(&row, &f));
    // the first box: twice Newton's step from the middle, and a little more
    let mut first = cf.map(|x| 2.0 * x.mag());
    for (r, m) in first.iter_mut().zip(&mid) {
        *r = round_up(*r + 1e-12 * (1.0 + m.abs()));
    }
    for widening in [Widening::Together, Widening::Each] {
        // whether a side was wider than its `K` needed: where none was, both widenings make
        // the same boxes
        let mut spare = false;
        let mut radius = first;
        for _ in 0..KRAWCZYK_STEPS {
            let mut y = mid.map(Ivl::from);
            for ((yi, &m), &r) in y.iter_mut().zip(&mid).zip(&radius) {
                if !r.is_finite() {
                    return Ok(None);
                }
                *yi = Ivl::new(m - r, m + r);
            }
            let Some(j) = jacobian(y)? else {
                return Ok(None);
            };
            // the crate's one operator (#15140), in its order: `F′` by rows from the columns
            // given
            let rows: [[Ivl; N]; N] = core::array::from_fn(|r| {
                core::array::from_fn(|col| {
                    j.get(col).and_then(|cl| cl.get(r)).copied().unwrap_or(ZERO)
                })
            });
            let (cm, _) = contraction(&c, &rows);
            let k = k_operator(&mid, &c, &f, &cm, &y);
            let inside = k.iter().zip(&y).all(|(a, b)| a.lo > b.lo && a.hi < b.hi);
            if inside {
                let mut out = k;
                for (o, b) in out.iter_mut().zip(&y) {
                    *o = Ivl::new(o.lo.max(b.lo), o.hi.min(b.hi));
                }
                return Ok(Some((out, y)));
            }
            for ((r, ki), &m) in radius.iter_mut().zip(&k).zip(&mid) {
                let reach = (ki.lo - m).abs().max((ki.hi - m).abs());
                spare |= reach < *r;
                let from = match widening {
                    Widening::Together => reach.max(*r),
                    Widening::Each => reach,
                };
                *r = round_up(1.5 * from + 1e-12 * (1.0 + m.abs()));
            }
        }
        if !spare {
            break;
        }
    }
    Ok(None)
}

/// How [`krawczyk_region`] makes its next box from one `K` was not inside. Either only
/// chooses the box to try: the root is proved by the strict inclusion alone.
#[derive(Clone, Copy)]
enum Widening {
    /// Every side by at least half again. Where one unknown moves much faster than another
    /// (`F′` far steeper in the other), its `K` grows with the other's side by the same
    /// factor and may never come inside.
    Together,
    /// Each side to half again what its own `K` needs, so that a side already wide enough
    /// stops growing and the others catch up (Rump's epsilon-inflation, which ends inside
    /// where `|I − C F′|` contracts, whatever the unknowns' scales).
    Each,
}

/// The contraction of Krawczyk's operator for the preconditioner `y` (rows) and `F′` over a
/// box `jac` (rows: `jac[k][j]` the `k`th equation's partial in the `j`th unknown):
/// `C = I − Y F′`, each `C_ij` formed from `δ_ij` by subtracting `y_ik F′_kj` in `k`'s
/// order, and `q = max_i Σ_j |C_ij|`, each row's sum rounded up as it grows. The fork's
/// order (`sm_GnEncloseOver`), shared with [`k_operator`] (tangency-labs/solidcraft#15140).
/// Over Taylor models, `q` is taken over their ranges ([`KNumber::hull`]).
pub fn contraction<T: KNumber, const N: usize>(
    y: &[[f64; N]; N],
    jac: &[[T; N]; N],
) -> ([[T; N]; N], f64) {
    contraction_matrix(
        |i, j| {
            let mut c = T::lift(if i == j { 1.0 } else { 0.0 });
            // Both indices come from arrays of length N.
            for (&yik, jk) in y.get(i).into_iter().flatten().zip(jac) {
                let jkj = jk.get(j).copied().unwrap_or_else(|| T::lift(0.0));
                c = c - jkj.scaled(yik);
            }
            c
        },
        |c: T| c.hull().mag(),
        |a, b| round_up(a + b),
    )
}

/// Assemble an operator matrix and its outward upper infinity norm.
/// `entry(i, j)` encloses `(I − Y J)[i,j]` in the caller's directed arithmetic;
/// `mag` bounds its magnitude and `sum_up` rounds an addition up. This lets
/// interval clients requiring tightly preserved zeros use the same proof
/// structure without changing the legacy interval or Taylor-model bits.
#[must_use]
pub fn contraction_matrix<T: Copy, const N: usize>(
    mut entry: impl FnMut(usize, usize) -> T,
    mut mag: impl FnMut(T) -> f64,
    mut sum_up: impl FnMut(f64, f64) -> f64,
) -> ([[T; N]; N], f64) {
    let mut q = 0.0_f64;
    let cm = std::array::from_fn(|i| {
        let mut norm = 0.0;
        let row = std::array::from_fn(|j| {
            let c = entry(i, j);
            norm = sum_up(norm, mag(c));
            c
        });
        q = if norm.is_nan() || q.is_nan() {
            f64::INFINITY
        } else {
            cmax(q, norm)
        };
        row
    });
    (cm, q)
}

/// The column scales of a Jacobian `jm` (rows: equations, columns: unknowns): `d_j = 1 /
/// max_k |jm_kj|`, the step in unknown `j` that moves the system by about one unit
/// (tangency-labs/solidcraft#13692). `None` where an entry is not finite, or a scale is not
/// a positive normal number (a zero column).
pub(crate) fn column_scales<const N: usize>(jm: &[[f64; N]; N]) -> Option<[f64; N]> {
    let mut d = [0.0_f64; N];
    for (j, dj) in d.iter_mut().enumerate() {
        let mut big = 0.0_f64;
        for row in jm {
            let v = row.get(j).copied().unwrap_or(f64::NAN).abs();
            if !v.is_finite() {
                return None;
            }
            big = cmax(big, v);
        }
        let scale = 1.0 / big;
        if !(scale.is_normal() && scale > 0.0) {
            return None;
        }
        *dj = scale;
    }
    Some(d)
}

/// An upper bound on the norm of `C` induced by the scaled maximum norm `|x|_d = max_i
/// |x_i| / d_i` (every `d_i` positive): `max_i sum_j |C_ij| d_j / d_i`, each ratio, product
/// and sum rounded up (tangency-labs/solidcraft#13692). Krawczyk's theorem holds in any
/// norm [Moore 1977; Neumaier 1990]: with this bound below 1, `I - C` is invertible,
/// the root in a box that `K` maps inside itself is unique, and `x = b + C x` has `|x|_d
/// <= |b|_d / (1 - q)`.
pub(crate) fn scaled_contraction<T: KNumber, const N: usize>(c: &[[T; N]; N], d: &[f64; N]) -> f64 {
    let mut q = 0.0_f64;
    for (ci, &di) in c.iter().zip(d) {
        let mut row = 0.0_f64;
        for (cij, &dj) in ci.iter().zip(d) {
            row = round_up(row + round_up(cij.hull().mag() * round_up(dj / di)));
        }
        q = cmax(q, row);
    }
    q
}

/// [`contraction`], with the norm its `q` is taken in (tangency-labs/solidcraft#13692):
/// the maximum norm (`None`, bit for bit [`contraction`]'s) where that is below 1; else
/// the maximum norm scaled by the columns of `jm` (the Jacobian the preconditioner `y`
/// inverts; [`column_scales`], `Some(d)`) where that is smaller. The unknowns of one system
/// can be on very different scales (a torus's parameter normalised to a whole turn of a
/// 1100 mm circle beside a plane's in millimetres): the plain row sums of `C` then add an
/// entry in millimetres per turn to one in turns per turn, and come out over 1 however
/// narrow the box, while `C` contracts by far less than 1 in the norm that weighs each
/// unknown by its own scale. Both are norms, so either proves the theorem; a caller bounds
/// `x = b + C x` in the norm `q` was taken in ([`radii_in`]).
pub fn contraction_in<T: KNumber, const N: usize>(
    y: &[[f64; N]; N],
    jac: &[[T; N]; N],
    jm: &[[f64; N]; N],
) -> ([[T; N]; N], f64, Option<[f64; N]>) {
    let (cm, q) = contraction(y, jac);
    if q < 1.0 {
        return (cm, q, None);
    }
    let Some(d) = column_scales(jm) else {
        return (cm, q, None);
    };
    let qd = scaled_contraction(&cm, &d);
    if qd < q {
        (cm, qd, Some(d))
    } else {
        (cm, q, None)
    }
}

/// Radii `r_j >= |x_j|` for the solution of `x = b + C x`, from `b_mag[i] >= |b_i|` and
/// `gap <= 1 - q`, `q` the norm of `C` in the norm [`contraction_in`] gave (`scales`): in
/// the maximum norm (`None`) every radius is `max_i |b_i| / gap`, the certificate's and the
/// tube's bound as before; in the scaled one `r_j = d_j max_i (|b_i| / d_i) / gap`. Every
/// operation is rounded up. Infinite radii (no bound) where `gap` is not positive or a
/// magnitude or scale is NaN.
pub fn radii_in<const N: usize>(b_mag: &[f64; N], gap: f64, scales: Option<&[f64; N]>) -> [f64; N] {
    let nan = |x: &[f64; N]| x.iter().any(|v| v.is_nan());
    if gap.is_nan() || gap <= 0.0 || nan(b_mag) || scales.is_some_and(nan) {
        return [f64::INFINITY; N];
    }
    match scales {
        None => {
            let mut rho = 0.0_f64;
            for &b in b_mag {
                rho = cmax(rho, b);
            }
            [round_up(rho / gap); N]
        }
        Some(d) => {
            let mut rho = 0.0_f64;
            for (&b, &di) in b_mag.iter().zip(d) {
                rho = cmax(rho, round_up(b / di));
            }
            let rho = round_up(rho / gap);
            d.map(|dj| round_up(rho * dj))
        }
    }
}

/// `start_i − Σ_j y_ij g_j`, each term subtracted from `start_i` in `j`'s order: the first
/// sum of Krawczyk's operator ([`k_operator`] from `mid`; the feet's tube from 0, `−Y G`).
pub(crate) fn start_minus_y<T: KNumber, const N: usize>(
    start: [T; N],
    y: &[[f64; N]; N],
    g: &[T; N],
) -> [T; N] {
    let mut out = start;
    for (o, yi) in out.iter_mut().zip(y) {
        for (&yij, &gj) in yi.iter().zip(g) {
            *o = *o - gj.scaled(yij);
        }
    }
    out
}

/// `start_i + Σ_j c_ij delta_j`, each term added to `start_i` in `j`'s order: the second
/// sum of Krawczyk's operator ([`k_operator`] with `delta = x − mid`; the feet's tube with
/// its radii `[−r_j, r_j]`, and its coefficients' iteration and defect).
pub fn plus_c_times<T: Ring, const N: usize>(
    start: [T; N],
    c: &[[T; N]; N],
    delta: &[T; N],
) -> [T; N] {
    let mut out = start;
    for (o, ci) in out.iter_mut().zip(c) {
        for (&cij, &dj) in ci.iter().zip(delta) {
            *o = *o + cij * dj;
        }
    }
    out
}

/// Krawczyk's operator over the box `x` about `mid`: `K_i = mid_i − Σ_j y_ij g_j + Σ_j
/// c_ij (x_j − mid_j)`, from `mid_i`, each term subtracted then added in `j`'s order (the
/// fork's `sm_GnEncloseOver`), `g` the system at the point `mid`, `c` the [`contraction`] for
/// `y`. A box `x` with `K` strictly inside it holds a root of the system (module docs); each
/// caller keeps its own centre, first box, preconditioner and widening, and a caller whose
/// proof needs `q < 1` tests it itself (tangency-labs/solidcraft#15140). It is
/// [`plus_c_times`] after [`start_minus_y`] from `mid`, with `delta = x − mid`.
pub fn k_operator<const N: usize>(
    mid: &[f64; N],
    y: &[[f64; N]; N],
    g: &[Ivl; N],
    c: &[[Ivl; N]; N],
    x: &[Ivl; N],
) -> [Ivl; N] {
    let mut delta = *x;
    for (dj, &mj) in delta.iter_mut().zip(mid) {
        *dj = *dj - Ivl::from(mj);
    }
    plus_c_times(start_minus_y(mid.map(Ivl::from), y, g), c, &delta)
}

/// `F` at a point and its columns there, as numbers ([`newton`]).
pub type Linearised<const N: usize> = Option<([f64; N], [[f64; N]; N])>;

/// A square matrix's inverse (rows) from its columns, `None` where it is singular.
pub(crate) type Inverse<const N: usize> = dyn Fn(&[[f64; N]; N]) -> Option<[[f64; N]; N]>;

/// Newton's root of `F` from `start` (`at` gives `F` and its columns there): the root, or
/// `None` where a step is not defined or the steps do not settle.
pub fn newton<const N: usize>(
    start: [f64; N],
    at: &dyn Fn([f64; N]) -> Result<Linearised<N>>,
    inverse: &Inverse<N>,
) -> Result<Option<[f64; N]>> {
    let mut y = start;
    let mut last = f64::INFINITY;
    for _ in 0..NEWTON_STEPS {
        let Some((f, j)) = at(y)? else {
            return Ok(None);
        };
        let Some(c) = inverse(&j) else {
            return Ok(None);
        };
        let mut size = 0.0_f64;
        let mut next = y;
        for (yi, row) in next.iter_mut().zip(&c) {
            let step: f64 = row.iter().zip(&f).map(|(r, x)| r * x).sum();
            if !step.is_finite() {
                return Ok(None);
            }
            size = size.max(step.abs());
            *yi -= step;
        }
        // settled: the step no longer shrinks, at the rounding of `F` wherever the part
        // lies (no stop relative to `y`, which a part far from the origin never meets)
        if size == 0.0 || size >= last {
            return Ok(Some(y));
        }
        y = next;
        last = size;
    }
    // a start only: Krawczyk's box decides whether a root is near
    Ok(y.iter().all(|x| x.is_finite()).then_some(y))
}

/// The inverse (rows) of a 3 × 3 matrix given by columns.
pub fn inverse_of_columns3(j: &[[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    inverse3(j.map(|[x, y, z]| Vec3::new(x, y, z)))
}

/// The inverse (rows) of a 4 × 4 matrix given by columns.
pub fn inverse_of_columns4(j: &[[f64; 4]; 4]) -> Option<[[f64; 4]; 4]> {
    let mut rows = [[0.0_f64; 4]; 4];
    for (jj, col) in j.iter().enumerate() {
        for (row, &x) in rows.iter_mut().zip(col) {
            if let Some(r) = row.get_mut(jj) {
                *r = x;
            }
        }
    }
    let inv = inverse4(&rows).ok()?;
    inv.iter().flatten().all(|x| x.is_finite()).then_some(inv)
}

/// The inverse (rows) of an N × N matrix given by columns, by Gauss-Jordan elimination with
/// the largest pivot of each column: a preconditioner, whose rounding costs a proof nothing
/// but width ([`krawczyk`]). `None` where a column has no pivot.
pub fn inverse_of_columns<const N: usize>(j: &[[f64; N]; N]) -> Option<[[f64; N]; N]> {
    // each row of the matrix beside the same row of the inverse being made
    let mut rows: [([f64; N], [f64; N]); N] = core::array::from_fn(|r| {
        (
            core::array::from_fn(|c| j.get(c).and_then(|col| col.get(r)).copied().unwrap_or(0.0)),
            core::array::from_fn(|c| if c == r { 1.0 } else { 0.0 }),
        )
    });
    for at in 0..N {
        let size = |row: &([f64; N], [f64; N])| row.0.get(at).map_or(0.0, |x| x.abs());
        let (pivot, _) = rows
            .iter()
            .enumerate()
            .skip(at)
            .max_by(|(_, a), (_, b)| size(a).total_cmp(&size(b)))?;
        // the pivot's row changes places with the row `at` (which is written below)
        let (mut row, mut unit) = *rows.get(pivot)?;
        *rows.get_mut(pivot)? = *rows.get(at)?;
        let by = *row.get(at)?;
        if !(by.is_finite() && by != 0.0) {
            return None;
        }
        for x in row.iter_mut().chain(&mut unit) {
            *x /= by;
        }
        for (i, (other, made)) in rows.iter_mut().enumerate() {
            if i == at {
                (*other, *made) = (row, unit);
                continue;
            }
            let times = other.get(at).copied().unwrap_or(0.0);
            for (x, y) in other.iter_mut().zip(&row) {
                *x -= times * y;
            }
            for (x, y) in made.iter_mut().zip(&unit) {
                *x -= times * y;
            }
        }
    }
    let inv = rows.map(|(_, made)| made);
    inv.iter().flatten().all(|x| x.is_finite()).then_some(inv)
}

/// The inverse (rows) of a 2 × 2 matrix given by columns.
pub fn inverse_of_columns2(j: &[[f64; 2]; 2]) -> Option<[[f64; 2]; 2]> {
    let [[a, c], [b, d]] = *j;
    let det = a * d - b * c;
    if !(det.is_finite() && det != 0.0) {
        return None;
    }
    let inv = [[d / det, -b / det], [-c / det, a / det]];
    inv.iter().flatten().all(|x| x.is_finite()).then_some(inv)
}

#[cfg(test)]
mod tests {
    //! Closed forms of the one operator (#15140): `x² − 2` has its root √2 bracketed;
    //! over `[2, 3]` its operator lies wholly below the box, so the box holds no root; a
    //! singular Jacobian has no inverse, and Newton refuses it.
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test

    use super::*;
    use crate::blend::fillet_section::interval::round_down;

    /// `x² − 2` at a point box.
    fn value(x: [Ivl; 1]) -> [Ivl; 1] {
        [x[0] * x[0] - Ivl::from(2.0)]
    }

    /// Its derivative `2x` over a box, as columns.
    fn jacobian(x: [Ivl; 1]) -> [[Ivl; 1]; 1] {
        [[Ivl::from(2.0) * x[0]]]
    }

    #[test]
    fn the_root_of_x_squared_minus_two_is_proved_in_a_box_about_root_two() {
        let mid = core::f64::consts::SQRT_2;
        let c = [[1.0 / (2.0 * mid)]];
        let f = |x| -> Result<Option<[Ivl; 1]>> { Ok(Some(value(x))) };
        let j = |x| -> Result<Option<[[Ivl; 1]; 1]>> { Ok(Some(jacobian(x))) };
        let b = krawczyk([mid], c, &f, &j).unwrap().unwrap()[0];
        // the box holds √2 (its square brackets 2) and is no wider than the first box
        assert!(b.lo * b.lo < 2.0 && 2.0 < b.hi * b.hi, "{b:?}");
        assert!(b.hi - b.lo < 1e-10, "{b:?}");
    }

    #[test]
    fn a_root_is_proved_where_one_unknown_moves_much_faster_than_the_other() {
        // x² = 2 and t = 3, whose root is (√2, 3), with x's partial of the second equation
        // known only to ±13: t's side of the box must be over 13 times x's, which it never is
        // while both grow by one factor
        let mid = [core::f64::consts::SQRT_2, 3.0];
        let c = [[1.0 / (2.0 * mid[0]), 0.0], [0.0, 1.0]];
        let f = |y: [Ivl; 2]| -> Result<Option<[Ivl; 2]>> {
            let error = Ivl::new(-1e-9, 1e-9);
            Ok(Some([
                y[0] * y[0] - Ivl::from(2.0) + error,
                y[1] - Ivl::from(3.0),
            ]))
        };
        let j = |y: [Ivl; 2]| -> Result<Option<[[Ivl; 2]; 2]>> {
            Ok(Some([
                [Ivl::from(2.0) * y[0], Ivl::new(-13.0, 13.0)],
                [Ivl::from(0.0), Ivl::from(1.0)],
            ]))
        };
        let [x, t] = krawczyk(mid, c, &f, &j).unwrap().unwrap();
        assert!(x.lo * x.lo < 2.0 && 2.0 < x.hi * x.hi, "{x:?}");
        assert!(t.lo < 3.0 && 3.0 < t.hi, "{t:?}");
    }

    #[test]
    fn an_inverse_by_elimination_is_the_matrixs_own() {
        // [[0, 2, 0], [1, 0, 0], [3, 0, 4]] (its columns below) needs its rows swapped; its
        // inverse by hand: [[0, 1, 0], [1/2, 0, 0], [0, -3/4, 1/4]]
        let columns = [[0.0, 1.0, 3.0], [2.0, 0.0, 0.0], [0.0, 0.0, 4.0]];
        let inverse = [[0.0, 1.0, 0.0], [0.5, 0.0, 0.0], [0.0, -0.75, 0.25]];
        assert_eq!(inverse_of_columns(&columns), Some(inverse));
        // two equal columns
        assert_eq!(inverse_of_columns(&[[1.0, 2.0], [1.0, 2.0]]), None);
    }

    #[test]
    fn a_box_whose_operator_lies_outside_it_holds_no_root() {
        // over X = [2, 3] about 2.5, with y = 1 / (2 · 2.5): C = 1 − y [4, 6] = [−0.2, 0.2],
        // q = 0.2, and K = 2.5 − y · 4.25 + C · [−0.5, 0.5] = [1.55, 1.75], below X
        let (mid, y) = ([2.5], [[0.2]]);
        let x = [Ivl::new(2.0, 3.0)];
        let (c, q) = contraction(&y, &jacobian(x));
        // the closed forms, to the operations' outward rounding
        let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
        assert!(near(c[0][0].lo, -0.2) && near(c[0][0].hi, 0.2), "{c:?}");
        assert!(near(q, 0.2), "{q}");
        let g = value([Ivl::from(2.5)]);
        let k = k_operator(&mid, &y, &g, &c, &x)[0];
        assert!(near(k.lo, 1.55) && near(k.hi, 1.75), "{k:?}");
        // K misses X: by Krawczyk's theorem every root in X lies in K ∩ X, which is empty
        assert!(k.hi < x[0].lo);
    }

    #[test]
    fn a_singular_jacobian_has_no_inverse_and_newton_refuses_it() {
        assert_eq!(inverse_of_columns2(&[[1.0, 2.0], [2.0, 4.0]]), None);
        assert_eq!(
            inverse_of_columns3(&[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]]),
            None
        );
        // F(x, y) = (x + y − 1, 2x + 2y − 2): its Jacobian's columns are dependent everywhere
        let at = |p: [f64; 2]| -> Result<Linearised<2>> {
            Ok(Some((
                [p[0] + p[1] - 1.0, 2.0 * p[0] + 2.0 * p[1] - 2.0],
                [[1.0, 2.0], [1.0, 2.0]],
            )))
        };
        assert_eq!(newton([0.0, 0.0], &at, &inverse_of_columns2).unwrap(), None);
    }

    /// Two unknowns on scales 1000 apart (#13692): a turn's parameter `u`, moving the
    /// system 1000 per unit, beside a length `p`, moving it 1 per unit. Over a box whose
    /// Jacobian is `[[1000 ± 1.5, -1], [±1.5, -1]]` (`Y` its middle's inverse), `C = I - Y
    /// J` is `[[±0.003, 0], [±1.5, 0]]`: its plain row sums are 1.5, which proves nothing,
    /// while in the norm scaled by the columns (`d = (1/1000, 1)`) they are 0.003 and
    /// 0.0015. The radii of `x = b + C x` in that norm hold the exact solution for every
    /// `C` and `b` in their intervals (a grid of corners and middles).
    #[test]
    fn a_contraction_over_unknowns_of_different_scales_is_taken_in_their_own() {
        let jac = [
            [Ivl::new(998.5, 1001.5), Ivl::from(-1.0)],
            [Ivl::new(-1.5, 1.5), Ivl::from(-1.0)],
        ];
        let jm = jac.map(|row| row.map(Ivl::mid));
        let y = [[1.0e-3, -1.0e-3], [0.0, -1.0]];
        let (_, plain) = contraction(&y, &jac);
        assert!(plain >= 1.5, "{plain}");
        let (c, q, scales) = contraction_in(&y, &jac, &jm);
        let d = scales.unwrap();
        assert_eq!(d, [1.0e-3, 1.0]);
        assert!(q < 0.0031, "{q}");
        // where the plain row sums contract, they are kept, bit for bit
        let narrow = [
            [Ivl::new(999.9, 1000.1), Ivl::from(-1.0)],
            [Ivl::new(-0.1, 0.1), Ivl::from(-1.0)],
        ];
        let (c0, q0) = contraction(&y, &narrow);
        assert_eq!(contraction_in(&y, &narrow, &jm), (c0, q0, None));
        // x = b + C x: x0 = b0 / (1 - c00), x1 = b1 + c10 x0, within the radii
        let b_mag = [1.0e-4, 0.5];
        let gap = round_down(1.0 - q);
        let r = radii_in(&b_mag, gap, Some(&d));
        let plain_r = radii_in(&b_mag, round_down(1.0 - q0), None);
        assert_eq!(plain_r[0], plain_r[1]);
        let at = |iv: Ivl, t: f64| iv.lo + (iv.hi - iv.lo) * t;
        let ts = [0.0, 0.25, 0.5, 0.75, 1.0];
        for &t00 in &ts {
            for &t10 in &ts {
                for &tb0 in &ts {
                    for &tb1 in &ts {
                        let (c00, c10) = (at(c[0][0], t00), at(c[1][0], t10));
                        let b0 = b_mag[0] * (2.0 * tb0 - 1.0);
                        let b1 = b_mag[1] * (2.0 * tb1 - 1.0);
                        let x0 = b0 / (1.0 - c00);
                        let x1 = b1 + c10 * x0;
                        assert!(x0.abs() <= r[0] && x1.abs() <= r[1], "{x0} {x1} {r:?}");
                    }
                }
            }
        }
        // the scale-blind radius of the turn's unknown is a thousand times the scaled one
        assert!(r[0] < 1.0e-3 * plain_r[0] * 1.01, "{r:?} {plain_r:?}");
    }

    /// [`radii_in`] bounds nothing from a gap that is not positive or a NaN input: a
    /// negative gap would give negative radii, and the maximum drops a NaN magnitude.
    #[test]
    fn radii_from_a_gap_not_positive_or_a_nan_are_infinite() {
        let inf = [f64::INFINITY; 2];
        assert_eq!(radii_in(&[1.0, 1.0], -1.0, None), inf);
        assert_eq!(radii_in(&[1.0, 1.0], 0.0, None), inf);
        assert_eq!(radii_in(&[1.0, 1.0], f64::NAN, None), inf);
        assert_eq!(radii_in(&[1.0, f64::NAN], 1.0, None), inf);
        assert_eq!(radii_in(&[1.0, 1.0], 0.5, Some(&[1.0, f64::NAN])), inf);
        let r = radii_in(&[1.0, 1.0], 0.5, Some(&[1.0, 1.0]));
        assert!(
            r.iter().all(|&x| (2.0..2.0 + 1.0e-12).contains(&x)),
            "{r:?}"
        );
    }
}
