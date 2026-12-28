//! A blend's definition evaluated exactly (opt-in, not upstream): one station solve at s
//! (the feet by Newton from the definition's seeds, then their series in s and in tau),
//! then the section exact in t, all as truncated Taylor series in `(sigma, dt)`, so the
//! partials are exact to rounding. The stations solved last are kept in the kernel's
//! station memo, so a row of points at one s (a grid's row, quadrature, an isocurve)
//! solves once.
//!
//! Not in the pinned upstream: the SolidCraft fork's `source/SMLib/src/SmFilletSection.cpp`
//! (`SmProceduralBlend::EvaluateDefinition` and its helpers, tangency-labs/smlib@014f66f,
//! c6d9b9a and 0136260, smlib#79 step 7, merged at 5e8c9c1).
//!
//! | Rust                                  | Fork (`SmFilletSection.cpp`)                     |
//! |---------------------------------------|--------------------------------------------------|
//! | [`T2Of`], [`T2`] and their operators  | `sm_T2Of`, `sm_T2`, `operator+ - *`, `sm_T2Scale` (c5b6bb7: over `double` or `sm_Ivl`) |
//! | [`T2Scalar`]                          | `sm_PositiveFinite`, `sm_PowOf` (c5b6bb7)        |
//! | [`t2_pow`]                            | `sm_T2Pow`                                       |
//! | [`TvOf`], [`Tv`] and their operators, [`tv_dot`], [`tv_of`] | `sm_TVT`, `sm_TV`, `sm_TVZeroOf`, `operator+ - *`, `sm_TVScale`, `sm_TVDot`, `sm_TVOf` |
//! | [`bern_taylor`]                       | `sm_BernTaylor`                                  |
//! | [`StationMemo`], [`STATION_MEMO`]     | `sm_StationMemo`, `t_asMemo`, `t_lMemoNext`, `SM_STATION_MEMO` |
//! | [`evaluate_definition`]               | `SmProceduralBlend::EvaluateDefinition` (its `bBefore`, c5b6bb7) |
//!
//! Deviations:
//! - **The memo.** The fork's `thread_local` 4-slot memo (64 slots here, [`STATION_MEMO`])
//!   is a field of [`crate::kernel::Kernel`] (`blend_station_memo`), a `RefCell`: the definition is
//!   evaluated through `&Kernel`, as every surface is. It is borrowed only to look a
//!   station up and to store one, never across a solve, so a nested support's own
//!   evaluations use it meanwhile, as in the fork. A hit returns what a fresh solve from
//!   the same seeds gives (the key is the definition's identity, s and the truncation).
//!   The identity is the definition's own allocation, not a kernel's count, so a kernel
//!   evaluating a definition another kernel made never takes a station of its own
//!   definitions for it (#2388).
//! - **The memo's thumbweight.** The fork keeps a pointer to the slot it hit or filled
//!   and writes the equal area thumbweight's series there; here the slot's index. Nothing
//!   evaluates a surface between the two, so it is the same slot. The slot keeps the
//!   section's form at that series, which the fork builds again at every point of the row
//!   (a pure function of the order and the series: the same form), and the area integral's
//!   series at the root is summed once per root ([`super::section::gn_area_series`]).
//! - **Out-params.** `sm_T2Pow` and `EvaluateDefinition` return theirs; the partials are
//!   `d[i][j]`, not one flat array.
//! - **Bounds.** `T2` reads 0 past its orders (the fork's operands always share them).

use crate::math::det;
use core::cmp::Ordering;

use super::form::{gn_form, gn_form_t, Bern, GnSectionFormT};
use super::interval::Ivl;
use super::section::gn_equal_area_w;
use super::series::{Ser, Trunc, VSer, MAX_E, MAX_K, MAX_S};
use super::shared_profile::StationRule;
use super::station::{
    feet_on_knots, foot_pieces, gn_solve_station_with, may_kink, FootPiece, StationOptions,
};
use super::station_memo::{self, Feet};
use super::tay::{gn_half_angle, gn_invert, gn_target, gn_wedge_cos, Ring, Tay, TAY};
use crate::error::blend::{BlendFailure, SectionDegeneracy};
use crate::error::{Result, SolidError};
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::surface::procedural_blend::{
    count_evaluation, count_solve, BlendDefinition, DefinitionIdentity, ProceduralBlend,
};
use crate::surface::surface::Surface;
use std::sync::Arc;

const OP: &str = "blend::fillet_section::definition::evaluate_definition";

/// The number type of `sm_T2Of`'s template (c5b6bb7): `double`, or `sm_Ivl` for a
/// definition enclosed over a box.
pub trait T2Scalar: Ring {
    /// `sm_PositiveFinite`: positive and finite (every number in it, for an interval).
    fn positive_finite(self) -> bool;
    /// `sm_PowOf`: `x^p` (`smos_Pow`); for an interval, p one of -1, -1/2 and 1/2 (the
    /// whole line for any other).
    #[must_use]
    fn pow_of(self, p: f64) -> Self;
}

impl T2Scalar for f64 {
    fn positive_finite(self) -> bool {
        self > 0.0 && self.is_finite()
    }
    fn pow_of(self, p: f64) -> Self {
        det::powf(self, p)
    }
}

impl T2Scalar for Ivl {
    fn positive_finite(self) -> bool {
        self.lo > 0.0 && self.hi.is_finite()
    }
    fn pow_of(self, p: f64) -> Self {
        if p == -1.0 {
            return Ivl::from(1.0) / self;
        }
        if p == 0.5 {
            return self.sqrt();
        }
        if p == -0.5 {
            return Ivl::from(1.0) / self.sqrt();
        }
        Ivl::whole()
    }
}

/// `sm_T2Of`: a truncated Taylor series in `(sigma, dt)` of orders `(s, e)`:
/// `c[i (e + 1) + j]` the coefficient of `sigma^i dt^j`, kept to total order `n` (`s + e`
/// unless truncated; the coefficients past it are zero, c5b6bb7).
#[derive(Clone, Debug, PartialEq)]
pub struct T2Of<Z> {
    s: usize,
    e: usize,
    n: usize,
    c: Coefficients<Z>,
}

/// How many coefficients a [`T2Of`] holds without allocating: orders (2, 2), what a
/// surface's partials to second order take.
const INLINE: usize = 9;

/// A [`T2Of`]'s coefficients: in place up to [`INLINE`] of them, else on the heap. Not the
/// fork's: its series are arrays on the stack; here a series of small orders, the ones a
/// point evaluation makes thousands of, allocates nothing. Read as a slice either way.
#[derive(Clone)]
enum Coefficients<Z> {
    Inline { len: usize, c: [Z; INLINE] },
    Heap(Vec<Z>),
}

impl<Z: Copy> Coefficients<Z> {
    /// `len` copies of `zero`.
    fn filled(len: usize, zero: Z) -> Self {
        if len <= INLINE {
            Self::Inline {
                len,
                c: [zero; INLINE],
            }
        } else {
            Self::Heap(vec![zero; len])
        }
    }
}

impl<Z> core::ops::Deref for Coefficients<Z> {
    type Target = [Z];
    fn deref(&self) -> &[Z] {
        match self {
            Self::Inline { len, c } => c.get(..*len).unwrap_or(&[]),
            Self::Heap(v) => v,
        }
    }
}

impl<Z> core::ops::DerefMut for Coefficients<Z> {
    fn deref_mut(&mut self) -> &mut [Z] {
        match self {
            Self::Inline { len, c } => c.get_mut(..*len).unwrap_or(&mut []),
            Self::Heap(v) => v,
        }
    }
}

/// Written as the list of coefficients, as the `Vec` it replaced writes them.
impl<Z: core::fmt::Debug> core::fmt::Debug for Coefficients<Z> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(&**self, f)
    }
}

impl<Z: PartialEq> PartialEq for Coefficients<Z> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

/// `sm_T2`: [`T2Of`] in doubles.
pub type T2 = T2Of<f64>;

impl<Z: Ring> T2Of<Z> {
    /// `sm_T2Of(lS, lE, d)`: the constant d, kept to total order `s + e`.
    #[must_use]
    pub fn new(s: usize, e: usize, d: Z) -> Self {
        Self::with_order(s, e, d, s + e)
    }

    /// `sm_T2Of(lS, lE, d, lN)`: the constant d, kept to total order `n`.
    #[must_use]
    pub fn with_order(s: usize, e: usize, d: Z, n: usize) -> Self {
        let mut c = Coefficients::filled((s + 1) * (e + 1), Z::lift(0.0));
        if let Some(c0) = c.first_mut() {
            *c0 = d;
        }
        Self { s, e, n, c }
    }

    /// `at(i, j)`: the coefficient of `sigma^i dt^j` (0 past the orders).
    #[must_use]
    pub fn at(&self, i: usize, j: usize) -> Z {
        if i > self.s || j > self.e {
            return Z::lift(0.0);
        }
        self.c
            .get(i * (self.e + 1) + j)
            .copied()
            .unwrap_or_else(|| Z::lift(0.0))
    }

    /// Sets the coefficient of `sigma^i dt^j` (ignored past the orders).
    pub fn set(&mut self, i: usize, j: usize, v: Z) {
        if i > self.s || j > self.e {
            return;
        }
        if let Some(x) = self.c.get_mut(i * (self.e + 1) + j) {
            *x = v;
        }
    }

    /// The constant term `c[0]`.
    #[must_use]
    pub fn constant(&self) -> Z {
        self.c.first().copied().unwrap_or_else(|| Z::lift(0.0))
    }

    /// `a + b` (a's orders).
    #[must_use]
    pub fn add(&self, b: &Self) -> Self {
        let mut r = Self::with_order(self.s, self.e, Z::lift(0.0), self.n);
        for ((x, &p), &q) in r.c.iter_mut().zip(self.c.iter()).zip(b.c.iter()) {
            *x = p + q;
        }
        r
    }

    /// `a - b` (a's orders).
    #[must_use]
    pub fn sub(&self, b: &Self) -> Self {
        let mut r = Self::with_order(self.s, self.e, Z::lift(0.0), self.n);
        for ((x, &p), &q) in r.c.iter_mut().zip(self.c.iter()).zip(b.c.iter()) {
            *x = p - q;
        }
        r
    }

    /// `sm_T2Scale`: `a * d`.
    #[must_use]
    pub fn scale(&self, d: Z) -> Self {
        let mut r = Self::with_order(self.s, self.e, Z::lift(0.0), self.n);
        for (x, &p) in r.c.iter_mut().zip(self.c.iter()) {
            *x = p * d;
        }
        r
    }

    /// `a * b`, truncated at a's orders and its total order.
    #[must_use]
    pub fn mul(&self, b: &Self) -> Self {
        let mut r = Self::with_order(self.s, self.e, Z::lift(0.0), self.n);
        if b.s >= self.s && b.e >= self.e {
            // b holds every coefficient the product reads: the same sums, term by term in the
            // same order, read straight from the two arrays
            let (wa, wb) = (self.e + 1, b.e + 1);
            let zero = Z::lift(0.0);
            let a_at = |i: usize, j: usize| self.c.get(i * wa + j).copied().unwrap_or(zero);
            let b_at = |i: usize, j: usize| b.c.get(i * wb + j).copied().unwrap_or(zero);
            for i in 0..=self.s {
                let mut j = 0;
                while j <= self.e && i + j <= self.n {
                    let mut d = zero;
                    for i1 in 0..=i {
                        for j1 in 0..=j {
                            d = d + a_at(i1, j1) * b_at(i - i1, j - j1);
                        }
                    }
                    if let Some(x) = r.c.get_mut(i * wa + j) {
                        *x = d;
                    }
                    j += 1;
                }
            }
            return r;
        }
        for i in 0..=self.s {
            let mut j = 0;
            while j <= self.e && i + j <= self.n {
                let mut d = Z::lift(0.0);
                for i1 in 0..=i {
                    for j1 in 0..=j {
                        d = d + self.at(i1, j1) * b.at(i - i1, j - j1);
                    }
                }
                r.set(i, j, d);
                j += 1;
            }
        }
        r
    }
}

/// `sm_T2Pow`: `x^p` for a series whose constant term is positive: `x0^p (1 + z)^p`,
/// `z = x / x0 - 1`, summed as the binomial series in z, which has no constant term (so
/// its total order's terms are all there are).
///
/// # Errors
///
/// `SM_ERR` where the constant term is not positive and finite ("its section
/// degenerates at this point (a weight or a length is zero)").
pub fn t2_pow<Z: T2Scalar>(x: &T2Of<Z>, p: f64) -> Result<T2Of<Z>> {
    let x0 = x.constant();
    if !x0.positive_finite() {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionDegenerate(SectionDegeneracy::WeightOrLengthZero),
        ));
    }
    let mut z = x.scale(Z::lift(1.0) / x0);
    z.set(0, 0, Z::lift(0.0));
    let mut pow = T2Of::with_order(x.s, x.e, Z::lift(1.0), x.n);
    let mut sum = T2Of::with_order(x.s, x.e, Z::lift(1.0), x.n);
    let mut binom = Z::lift(1.0);
    for m in 1..=x.n {
        binom = binom * (Z::lift(p - (m - 1) as f64) / Z::lift(m as f64));
        pow = pow.mul(&z);
        sum = sum.add(&pow.scale(binom));
    }
    Ok(sum.scale(x0.pow_of(p)))
}

/// `sm_TVT`: a vector of three [`T2Of`]s.
#[derive(Clone, Debug, PartialEq)]
pub struct TvOf<Z> {
    /// The x, y and z series.
    pub a: [T2Of<Z>; 3],
}

/// `sm_TV`: [`TvOf`] in doubles.
pub type Tv = TvOf<f64>;

impl<Z: Ring> TvOf<Z> {
    /// `sm_TVZeroOf`: zero, of orders `(s, e)`.
    #[must_use]
    pub fn zero(s: usize, e: usize) -> Self {
        Self::zero_with_order(s, e, s + e)
    }

    /// Zero, of orders `(s, e)` kept to total order `n`.
    #[must_use]
    pub fn zero_with_order(s: usize, e: usize, n: usize) -> Self {
        let z = || T2Of::with_order(s, e, Z::lift(0.0), n);
        Self { a: [z(), z(), z()] }
    }

    /// `p + q`.
    #[must_use]
    pub fn add(&self, q: &Self) -> Self {
        let [a0, a1, a2] = &self.a;
        let [b0, b1, b2] = &q.a;
        Self {
            a: [a0.add(b0), a1.add(b1), a2.add(b2)],
        }
    }

    /// `p - q`.
    #[must_use]
    pub fn sub(&self, q: &Self) -> Self {
        let [a0, a1, a2] = &self.a;
        let [b0, b1, b2] = &q.a;
        Self {
            a: [a0.sub(b0), a1.sub(b1), a2.sub(b2)],
        }
    }

    /// `p * s`, s a series.
    #[must_use]
    pub fn times(&self, s: &T2Of<Z>) -> Self {
        let [a0, a1, a2] = &self.a;
        Self {
            a: [a0.mul(s), a1.mul(s), a2.mul(s)],
        }
    }

    /// `p * d` (`sm_TVScale`).
    #[must_use]
    pub fn scale(&self, d: Z) -> Self {
        let [a0, a1, a2] = &self.a;
        Self {
            a: [a0.scale(d), a1.scale(d), a2.scale(d)],
        }
    }
}

/// `sm_TVDot`: `p.a[0] q.a[0] + p.a[1] q.a[1] + p.a[2] q.a[2]`.
#[must_use]
pub fn tv_dot<Z: Ring>(p: &TvOf<Z>, q: &TvOf<Z>) -> T2Of<Z> {
    let [a0, a1, a2] = &p.a;
    let [b0, b1, b2] = &q.a;
    a0.mul(b0).add(&a1.mul(b1)).add(&a2.mul(b2))
}

/// `sm_TVOf`: a station's series in sigma (its `eps^k` coefficients), up to `s`, as a
/// [`Tv`] of orders `(s, e)`.
#[must_use]
pub fn tv_of(v: &VSer<f64>, k: usize, s: usize, e: usize) -> Tv {
    let mut r = Tv::zero(s, e);
    for (rc, vc) in r.a.iter_mut().zip(&v.a) {
        let mut i = 0;
        while i <= s && i <= MAX_S {
            rc.set(i, 0, vc.at(i, k));
            i += 1;
        }
    }
    r
}

/// `sm_BernTaylor`: `p^(j)(t0) / j!`, `j <= lj`, of the polynomial of Bernstein
/// coefficients `b`.
#[must_use]
pub fn bern_taylor(b: &[f64], t0: f64, lj: usize) -> Vec<f64> {
    let mut out = vec![0.0; lj + 1];
    let mut d: Bern = b.to_vec();
    let mut fact = 1.0_f64;
    let mut j_fact = 1.0_f64;
    let mut j = 0;
    while j <= lj && !d.is_empty() {
        if j > 0 {
            j_fact *= j as f64;
        }
        // de Casteljau at t0
        let mut w = d.clone();
        for r in 1..w.len() {
            for q in 0..(w.len() - r) {
                let (Some(&a), Some(&c)) = (w.get(q), w.get(q + 1)) else {
                    continue;
                };
                if let Some(x) = w.get_mut(q) {
                    *x = (1.0 - t0) * a + t0 * c;
                }
            }
        }
        if let (Some(o), Some(&w0)) = (out.get_mut(j), w.first()) {
            *o = fact * w0 / j_fact;
        }
        // the derivative's coefficients: deg (b_{q+1} - b_q)
        let deg = (d.len() - 1) as f64;
        let next: Bern = d
            .windows(2)
            .map(|p| match p {
                [a, b] => b - a,
                _ => 0.0,
            })
            .collect();
        fact *= deg;
        d = next;
        j += 1;
    }
    out
}

/// `SM_STATION_MEMO`: the stations the memo keeps, 64 where SMLib keeps 4. The points a
/// boolean traces, a quadrature integrates and a box searches along a G2 round come back to a
/// station after more than four others, and a miss costs a solve (about 50 us). A hit is what
/// a fresh solve gives (the key is the definition's identity, s and the truncation), so the
/// size changes no result; a station is kilobytes, and the lookup's scan is small beside a
/// solve.
pub const STATION_MEMO: usize = 64;

/// `sm_StationMemo`: one kept station.
#[derive(Clone, Debug, Default)]
struct MemoSlot {
    /// `lSerial`: the definition's identity (held while the station is kept).
    identity: Option<Arc<DefinitionIdentity>>,
    /// `dS`.
    s: f64,
    /// `ts`, `te`: the truncation it was solved to.
    ts: usize,
    te: usize,
    /// `bBefore` (c5b6bb7): the station's partials on the side before s.
    before: bool,
    /// `bSided`: and they differ from the side after it (s is one of the definition's
    /// stations).
    sided: bool,
    /// `sStation`, as far as an evaluation reads it, shared with the evaluations that take it (not
    /// copied: it is kilobytes).
    station: Option<Arc<Feet>>,
    /// `bW`, `sW`: the station's equal area thumbweight series, once resolved, kept as the
    /// section's form at it (the fork keeps the series and builds the form again at every
    /// point of a row; the form is a pure function of the order and the series, so a kept
    /// form is the form a new build gives).
    form: Option<Arc<GnSectionFormT<Tay<f64>>>>,
}

/// The stations the definitions on a kernel solved last (`t_asMemo`, `t_lMemoNext`): an
/// evaluation at the same s (another t) takes its station from here. Keyed by the
/// definition's identity, held while the station is kept, so a station is never another
/// definition's.
#[derive(Clone, Debug, Default)]
pub struct StationMemo {
    /// The slots filled so far, at most [`STATION_MEMO`] (the fork's empty slots never
    /// match: they hold no identity). On the heap: a station is kilobytes.
    slots: Vec<MemoSlot>,
    next: usize,
}

/// Keeps `station` among the kernel's last ones, in place of the oldest: the slot it is in.
fn remember(
    k: &Kernel,
    identity: &Arc<DefinitionIdentity>,
    s: f64,
    (ts, te): (usize, usize),
    before: bool,
    sided: bool,
    station: &Arc<Feet>,
) -> usize {
    let mut memo = k.blend_station_memo.borrow_mut();
    let m = memo.next;
    memo.next = (memo.next + 1) % STATION_MEMO;
    let entry = MemoSlot {
        identity: Some(Arc::clone(identity)),
        s,
        ts,
        te,
        before,
        sided,
        station: Some(Arc::clone(station)),
        form: None,
    };
    if let Some(e) = memo.slots.get_mut(m) {
        *e = entry;
    } else {
        memo.slots.push(entry);
    }
    m
}

/// `SmProceduralBlend::EvaluateDefinition`: the blend's definition at `(s, t)` and its
/// partials to `ls` in s and `lt` in t: `d[i][j] = d^(i+j) S / ds^i dt^j`.
///
/// Where s is one of its stations (a support's knot line under a foot, a knot of the
/// leader or the law) the definition is only as smooth as they are there: its partials on
/// the side after s, or with `before` on the side before it (c5b6bb7). A foot on a knot
/// line takes its support's partials on the piece it moves into along s (comes from, with
/// `before`), the way the seed moves; the station is solved again with those sides where
/// that is not the piece a solve without sides takes.
///
/// One station solve: the feet by Newton from the seeds, then their series in s (and in
/// tau for the G^n jets) order by order, as the G^n section's stations are built. The
/// section is then exact in t: n = 0 (a chamfer, #2486), the chord `(1 - t) rho_1 + t
/// rho_2` between the feet; n >= 2, `sum_ik c_ik(s) phi_ik(t)`, `phi_ik` the
/// section's rational functions over its common weight (the equal area thumbweight
/// resolved as a series in s at this station, c6d9b9a); n = 1, the rational quadratic arc
/// from the first rail to the second on the circle the balls' envelope touches the ball
/// along: about `m + ((rho - m) . m' / m' . m') m'`, in the plane square to the spine's
/// tangent `m'`, weights 1, `cos(theta / 2)`, 1; for a round square to its edge (not the
/// fork's, [`BlendDefinition::square_to_edge`]) about `m` itself, in the plane square to the
/// leader that holds `m` and both feet.
///
/// # Errors
///
/// `SM_ERR_INVALID_INPUT` for partials past what the series hold; `SM_ERR` where the
/// radius law is not positive, the station does not solve, or the section degenerates;
/// those of the seeds', the law's and the leader's evaluations.
#[allow(clippy::too_many_lines)]
pub fn evaluate_definition(
    k: &Kernel,
    pb: &ProceduralBlend,
    s: f64,
    t: f64,
    ls: usize,
    lt: usize,
    before: bool,
) -> Result<Vec<Vec<Vec3>>> {
    let def = pb.definition();
    count_evaluation(k);
    let n = def.order as usize;
    // the station: the jets to order n in tau (G^n), or the rails and the centre one
    // order more in s (the circle's m')
    // (n = 0, the chord: the rails to order s, #2486)
    let (ts, te) = match n {
        0 => (ls, 0),
        1 => (ls + 1, 0),
        _ => (ls, n),
    };
    if ls > 64 || lt > 64 || ts > MAX_S || te > MAX_E || ts + te + 1 > MAX_K {
        return Err(SolidError::invalid_input(
            OP,
            "partials of this order are past what its definition's series hold",
        ));
    }
    let tr = Trunc::new(ts, te)?;
    let mut seed = [0.0_f64; 4];
    for (f, sd) in def.seeds.iter().enumerate() {
        let w = sd.evaluate_point(s)?;
        if let Some(x) = seed.get_mut(2 * f) {
            *x = w.x;
        }
        if let Some(x) = seed.get_mut(2 * f + 1) {
            *x = w.y;
        }
    }
    let mut r = def.offsets;
    let rule = def
        .chamfer
        .and_then(crate::surface::procedural_blend::chamfer::ChamferDefinition::station_size)
        .map(StationRule::from)
        .or_else(|| def.shared.map(StationRule::SharedProfile));
    let mut law_ser = Ser::constant(0.0_f64);
    let mut law: Option<&Ser<f64>> = None;
    if let Some(curve) = &def.law {
        let d = curve.evaluate(s, ts, !before, false)?;
        let mut fact = 1.0_f64;
        for i in 0..=ts {
            if i > 0 {
                fact *= i as f64;
            }
            let di = d.get(i).ok_or_else(|| {
                SolidError::blend(
                    OP,
                    BlendFailure::Defect {
                        why: "the radius law's evaluation returned fewer derivatives than \
                              asked: a B-spline curve's evaluation returns every order up to \
                              the one asked",
                    },
                )
            })?;
            law_ser.set(i, 0, di.x / fact);
        }
        // the law's value: its series' constant term, the value divided by 0! = 1 (exact)
        let d0 = law_ser.at(0, 0);
        if d0.partial_cmp(&0.0) != Some(Ordering::Greater) {
            // "its radius law is not positive here"
            return Err(SolidError::blend(
                OP,
                BlendFailure::RadiusLawNotPositive { s, radius: d0 },
            ));
        }
        r = [d0, d0];
        law = Some(&law_ser);
    }

    // the memo: a station solved at this s, to this truncation, for this definition
    let identity = &def.identity;
    let mut slot: Option<usize> = None;
    let mut at: Option<Arc<Feet>> = None;
    let mut memo_form: Option<Arc<GnSectionFormT<Tay<f64>>>> = None;
    {
        let memo = k.blend_station_memo.borrow();
        for (m, e) in memo.slots.iter().enumerate() {
            let same = e
                .identity
                .as_ref()
                .is_some_and(|i| Arc::ptr_eq(i, identity));
            if same && e.s == s && e.ts == ts && e.te == te && (!e.sided || e.before == before) {
                at.clone_from(&e.station);
                memo_form.clone_from(&e.form);
                slot = Some(m);
                break;
            }
        }
    }
    // (kept by content too: a copy of the definition, which has another identity, comes to the
    // same stations)
    let content = if at.is_none() {
        station_memo::key(k, def, s, (ts, te), before)
    } else {
        None
    };
    let at = if let Some(st) = at {
        st
    } else if let Some((st, sided)) = content.and_then(|key| station_memo::lookup(k, key, (ts, te)))
    {
        let st = Arc::new(st);
        slot = Some(remember(k, identity, s, (ts, te), before, sided, &st));
        st
    } else {
        let l = def.leader.evaluate_point(s)?;
        let [s0, s1] = &def.supports;
        let faces = [s0.as_ref(), s1.as_ref()];
        // (a nested support's own evaluations use the memo meanwhile: the station is
        // kept only once solved)
        let tol = 1.0e-9 * smax(1.0, l.length());
        // (its jets of order n and up the face curves' normal parts for n >= 2, 3bc54a4)
        let top = if def.order >= 2 {
            def.order as usize
        } else {
            0
        };
        // a foot on a knot line of its support: the support's partials there on the
        // piece the foot moves into along s (comes from, `before`), as the stations'
        // series were taken; the way it moves is the seed's (the stations' feet and
        // their s-derivatives, interpolated)
        let mut dir = [0.0_f64; 4];
        for (f, sd) in def.seeds.iter().enumerate() {
            let w = sd.evaluate(s, 1, !before, false)?;
            let w1 = w.get(1).copied().ok_or_else(|| {
                SolidError::blend(
                    OP,
                    BlendFailure::Defect {
                        why: "the seed's evaluation to first order returned no derivative: \
                                  a B-spline curve's evaluation returns every order up to the \
                                  one asked",
                    },
                )
            })?;
            if let Some(x) = dir.get_mut(2 * f) {
                *x = w1.x;
            }
            if let Some(x) = dir.get_mut(2 * f + 1) {
                *x = w1.y;
            }
        }
        // a seed that stands on such a line (at one of the definition's stations, placed
        // where a foot crosses the line) names its pieces before the solve: a support is
        // only as smooth across the line as its knot allows, and where its normal differs
        // on the two sides a solve that takes the piece each iterate's value is in has
        // no fixed point on the line (each piece's foot lies on the other's side)
        let (mut seeded, _) = feet_on_knots(k, faces, seed, dir, before, tr.s() + tr.e() + 1)?;
        // the same at a C0 line the seed is off: the foot keeps its span's piece (Build's),
        // named on that line (the pin) while the solve starts from the seed
        let (pieces, kink_station) = span_pieces(k, def, faces, s, before)?;
        let mut pin = seed;
        let mut kept = [false; 4];
        for (q, piece) in pieces.iter().enumerate() {
            let (Some(pc), Some(&x), Some(p), Some(side), Some(keep)) = (
                piece,
                seed.get(q),
                pin.get_mut(q),
                seeded.get_mut(q),
                kept.get_mut(q),
            ) else {
                continue;
            };
            if *side != 0 {
                continue;
            }
            let end = match (pc.lo_kink, pc.hi_kink) {
                (true, true) if x - pc.lo <= pc.hi - x => Some((pc.lo, 1)),
                (_, true) => Some((pc.hi, -1)),
                (true, false) => Some((pc.lo, 1)),
                (false, false) => None,
            };
            if let Some((line, into)) = end {
                (*p, *side, *keep) = (line, into, true);
            }
        }
        let pinned = seeded.iter().any(|&q| q != 0);
        let opts = StationOptions {
            law,
            rule,
            top,
            sides: pinned.then_some(seeded),
            pin: Some(pin),
            before,
        };
        let (solved, steps) =
            gn_solve_station_with(k, faces, &def.leader, s, seed, r, def.sides, tr, tol, opts);
        count_solve(k, steps);
        let mut st = solved?.0;
        let on = st.x.map(|x| x.at(0, 0));
        let (mut sides, other) = feet_on_knots(k, faces, on, dir, before, tr.s() + tr.e() + 1)?;
        // the side matters only at one of the definition's stations: a foot on a knot
        // line, s a station where a foot's pieces on its two sides differ, or s a knot of
        // the leader or the law; elsewhere the station is the same from either side
        let mut sided = kink_station || sides.iter().any(|&q| q != 0);
        // (a foot kept on its span's piece keeps it)
        let mut again = on;
        for (q, &keep) in kept.iter().enumerate() {
            if let (true, Some(x), Some(side), Some(&line), Some(&was)) = (
                keep,
                again.get_mut(q),
                sides.get_mut(q),
                pin.get(q),
                seeded.get(q),
            ) {
                (*x, *side) = (line, was);
            }
        }
        // (solved again where the feet's pieces are not the ones the solve took: the
        // spans of their values without sides, the seed's with them)
        if if pinned { sides != seeded } else { other } {
            let opts = StationOptions {
                law,
                rule,
                top,
                sides: Some(sides),
                pin: Some(again),
                before,
            };
            let (solved, steps) =
                gn_solve_station_with(k, faces, &def.leader, s, on, r, def.sides, tr, tol, opts);
            count_solve(k, steps);
            st = solved?.0;
        }
        // (the leader's derivatives to order s + 1 enter, its unit tangent's; the law's
        // to order s; a curve is C^(p - multiplicity) at a knot, its derivatives to
        // that order the same either side)
        let along = [
            (Some(&def.leader), ts + 1, false),
            (def.law.as_ref(), ts, true),
        ];
        for (curve, used, is_law) in along {
            if sided {
                break;
            }
            let Some(curve) = curve else {
                continue;
            };
            // (the same at every station: kept with the definition's identity)
            let (knots, mult, deg) = identity.knots(curve, is_law)?;
            let deg = *deg;
            let mut m = 1;
            while m + 1 < knots.len() && m < mult.len() {
                let (Some(&km), Some(&mm)) = (knots.get(m), mult.get(m)) else {
                    break;
                };
                let on_knot = (s - km).abs() <= 1.0e-9 * (1.0 + km.abs());
                // used > p - multiplicity, in signed arithmetic
                if on_knot && used + mm > deg {
                    sided = true;
                }
                m += 1;
            }
        }
        let st = Arc::new(Feet::of(&st));
        if let Some(key) = content {
            station_memo::insert(k, key, &st, (ts, te), sided);
        }
        slot = Some(remember(k, identity, s, (ts, te), before, sided, &st));
        st
    };

    let mut sum = Tv::zero(ls, lt);
    if n >= 2 && def.thumbweight == super::section::GN_THUMBWEIGHT_EQUAL_AREA {
        // the equal area thumbweight of this station's own wedge, as a series in s (the
        // builder's rule, sm_GnStationThumbweight, to every order asked): w(s) solves
        // I(w) = target(u(s)), u half the angle between the ball's radii to its contacts
        if ls > TAY {
            return Err(SolidError::invalid_input(
                OP,
                "partials of this order are past what its thumbweight's series holds",
            ));
        }
        // (kept with the station: the root is the costly part, and a row of points
        // shares it)
        let [r0, r1] = def.offsets;
        let form = if let Some(form) = memo_form {
            form
        } else {
            let u = gn_half_angle(&gn_wedge_cos::<f64>(&at.f, &at.v, r0 * r1, ls));
            let w0 = gn_equal_area_w(k, n, u.at(0))?;
            let d = super::section::gn_area_series(k, n, w0);
            if d.at(1).partial_cmp(&0.0) != Some(Ordering::Less) {
                // "the section's area does not fall with its thumbweight"
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::SectionDegenerate(SectionDegeneracy::AreaDoesNotFall),
                ));
            }
            let ws = gn_invert(&gn_target(&u), &d, w0);
            let form = Arc::new(gn_form_t::<Tay<f64>>(n, ws));
            if let Some(m) = slot {
                let mut memo = k.blend_station_memo.borrow_mut();
                if let Some(e) = memo.slots.get_mut(m) {
                    e.form = Some(Arc::clone(&form));
                }
            }
            form
        };
        // a row of the form in (sigma, dt): sum_j g_j(sigma) B_j(t0 + dt)
        let deg = form.w.len();
        let basis: Vec<Vec<f64>> = (0..deg)
            .map(|j| {
                let mut unit = vec![0.0; deg];
                if let Some(x) = unit.get_mut(j) {
                    *x = 1.0;
                }
                bern_taylor(&unit, t, lt)
            })
            .collect();
        let row = |g: &[Tay<f64>]| -> T2 {
            let mut sr = T2::new(ls, lt, 0.0);
            for (gj, bj) in g.iter().zip(&basis) {
                for i in 0..=ls {
                    for (q, &bq) in bj.iter().enumerate().take(lt + 1) {
                        sr.set(i, q, sr.at(i, q) + gj.at(i) * bq);
                    }
                }
            }
            sr
        };
        let inv_w = t2_pow(&row(&form.w), -1.0)?;
        for (ff, gf) in at.f.iter().zip(&form.g) {
            for (kk, gk) in gf.iter().enumerate().take(n + 1) {
                sum = sum.add(&tv_of(ff, kk, ls, lt).times(&row(gk).mul(&inv_w)));
            }
        }
    } else if n >= 2 {
        let form = gn_form(n, def.thumbweight);
        let mut w = T2::new(0, lt, 0.0);
        for (j, &x) in bern_taylor(&form.w, t, lt).iter().enumerate() {
            w.set(0, j, x);
        }
        let inv_w = t2_pow(&w, -1.0)?;
        for (ff, gf) in at.f.iter().zip(&form.g) {
            for (kk, gk) in gf.iter().enumerate().take(n + 1) {
                let mut sn = T2::new(0, lt, 0.0);
                for (j, &x) in bern_taylor(gk, t, lt).iter().enumerate() {
                    sn.set(0, j, x);
                }
                let phi1 = sn.mul(&inv_w);
                let mut phi = T2::new(ls, lt, 0.0);
                for j in 0..=lt {
                    phi.set(0, j, phi1.at(0, j));
                }
                sum = sum.add(&tv_of(ff, kk, ls, lt).times(&phi));
            }
        }
    } else if n == 0 {
        // the chord (#2486): (1 - t) rho_1 + t rho_2, exact in t
        let [f0, f1] = &at.f;
        let rho1 = tv_of(f0, 0, ls, lt);
        let rho2 = tv_of(f1, 0, ls, lt);
        let mut a = T2::new(ls, lt, 1.0 - t);
        let mut b = T2::new(ls, lt, t);
        if lt >= 1 {
            a.set(0, 1, -1.0);
            b.set(0, 1, 1.0);
        }
        sum = rho1.times(&a).add(&rho2.times(&b));
    } else {
        // the centre to one order more, for its tangent m'
        let m1 = tv_of(&at.v, 0, ls + 1, lt);
        let mut sd = Tv::zero(ls, lt);
        let mut sm = Tv::zero(ls, lt);
        for ((dc, mc), m1c) in sd.a.iter_mut().zip(sm.a.iter_mut()).zip(&m1.a) {
            for i in 0..=ls {
                dc.set(i, 0, (i + 1) as f64 * m1c.at(i + 1, 0));
                mc.set(i, 0, m1c.at(i, 0));
            }
        }
        let [f0, f1] = &at.f;
        let rho1 = tv_of(f0, 0, ls, lt);
        let rho2 = tv_of(f1, 0, ls, lt);
        let inv_dd = t2_pow(&tv_dot(&sd, &sd), -1.0)?;
        // the touch circle's centre: the ball's moved along m' by
        // (rho - m) . m' / m' . m' (zero where r is constant); a round square to its edge
        // (not the fork's): the ball's centre, the circle in the plane square to the leader
        let mc = if def.square_to_edge {
            sm
        } else {
            sm.add(&sd.times(&tv_dot(&rho1.sub(&sm), &sd).mul(&inv_dd)))
        };
        let b1 = rho1.sub(&mc);
        let b2 = rho2.sub(&mc);
        let i1 = t2_pow(&tv_dot(&b1, &b1), -0.5)?;
        let i2 = t2_pow(&tv_dot(&b2, &b2), -0.5)?;
        // cos^2(theta / 2)
        let half = tv_dot(&b1, &b2)
            .mul(&i1)
            .mul(&i2)
            .add(&T2::new(ls, lt, 1.0))
            .scale(0.5);
        let w = t2_pow(&half, 0.5)?;
        let inv_w2 = t2_pow(&half, -1.0)?;
        // the middle control point, where the tangents at the rails meet
        let p1 = mc.add(&rho1.add(&rho2).scale(0.5).sub(&mc).times(&inv_w2));
        let t0 = t;
        let table = [
            [(1.0 - t0) * (1.0 - t0), -2.0 * (1.0 - t0), 1.0],
            [2.0 * t0 * (1.0 - t0), 2.0 - 4.0 * t0, -2.0],
            [t0 * t0, 2.0 * t0, 1.0],
        ];
        let mut bs = [
            T2::new(ls, lt, 0.0),
            T2::new(ls, lt, 0.0),
            T2::new(ls, lt, 0.0),
        ];
        for (b, row) in bs.iter_mut().zip(&table) {
            for (j, &x) in row.iter().enumerate().take(lt + 1) {
                b.set(0, j, x);
            }
        }
        let [b0, bm, b2s] = &bs;
        let wb1 = w.mul(bm);
        let inv_den = t2_pow(&b0.add(&wb1).add(b2s), -1.0)?;
        sum = rho1
            .times(b0)
            .add(&p1.times(&wb1))
            .add(&rho2.times(b2s))
            .times(&inv_den);
    }
    let mut out = vec![vec![Vec3::ZERO; lt + 1]; ls + 1];
    let mut fi = 1.0_f64;
    for (i, row) in out.iter_mut().enumerate() {
        if i > 0 {
            fi *= i as f64;
        }
        let mut fj = 1.0_f64;
        for (j, slot) in row.iter_mut().enumerate() {
            if j > 0 {
                fj *= j as f64;
            }
            let [x, y, z] = &sum.a;
            *slot = Vec3::new(x.at(i, j), y.at(i, j), z.at(i, j)) * (fi * fj);
        }
    }
    Ok(out)
}

/// The pieces [`foot_pieces`] the feet take over the seed span holding `s`, by the seeds at
/// its middle (the span `before` names where s is one of the seeds' inner knots, the
/// definition's stations, within the margin a station is placed by); and whether s is such a
/// station whose two spans hold a foot on pieces a kink parts, so that the definition's two
/// sides differ there.
fn span_pieces(
    k: &Kernel,
    def: &BlendDefinition,
    faces: [&Surface; 2],
    s: f64,
    before: bool,
) -> Result<([Option<FootPiece>; 4], bool)> {
    let none = ([None; 4], false);
    if !faces.into_iter().any(may_kink) {
        return Ok(none);
    }
    let Some(seed) = def.seeds.first() else {
        return Ok(none);
    };
    let (knots, _, _) = def.identity.seed_knots(seed)?;
    let on = |kn: f64| (s - kn).abs() <= 1.0e-9 * (1.0 + kn.abs());
    let station = knots
        .iter()
        .enumerate()
        .skip(1)
        .take(knots.len().saturating_sub(2))
        .find(|&(_, &kn)| on(kn))
        .map(|(i, _)| i);
    let mid = |i: usize| -> Result<Option<[f64; 4]>> {
        let (Some(&a), Some(&b)) = (knots.get(i), knots.get(i + 1)) else {
            return Ok(None);
        };
        let m = 0.5 * (a + b);
        let mut x = [0.0_f64; 4];
        for (f, sd) in def.seeds.iter().enumerate() {
            let w = sd.evaluate_point(m)?;
            if let Some(u) = x.get_mut(2 * f) {
                *u = w.x;
            }
            if let Some(v) = x.get_mut(2 * f + 1) {
                *v = w.y;
            }
        }
        Ok(Some(x))
    };
    let span = match station {
        Some(i) if before => i.checked_sub(1),
        Some(i) => Some(i),
        None => knots
            .windows(2)
            .position(|w| matches!(w, [a, b] if s >= *a && s <= *b)),
    };
    let Some(span) = span else {
        return Ok(none);
    };
    let Some(x) = mid(span)? else {
        return Ok(none);
    };
    let pieces = foot_pieces(k, faces, x)?;
    let Some(i) = station else {
        return Ok((pieces, false));
    };
    // the span on the station's other side
    let other = if before { Some(i) } else { i.checked_sub(1) };
    let Some(y) = other.map(mid).transpose()?.flatten() else {
        return Ok((pieces, false));
    };
    let others = foot_pieces(k, faces, y)?;
    // (adjacent pieces: a crossing station parts the seeds' spans at every line a foot crosses)
    let parted = pieces.iter().zip(&others).any(|(a, b)| match (a, b) {
        (Some(a), Some(b)) => (a.hi == b.lo && a.hi_kink) || (b.hi == a.lo && a.lo_kink),
        _ => false,
    });
    Ok((pieces, parted))
}

/// `smos_Max(a, b)`: `(a > b) ? a : b`.
#[inline]
fn smax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_power_of_a_zero_constant_is_a_typed_failure() {
        let error = t2_pow(&T2::new(1, 1, 0.0), 0.5).unwrap_err();
        assert_eq!(
            error,
            SolidError::blend(
                OP,
                BlendFailure::SectionDegenerate(SectionDegeneracy::WeightOrLengthZero)
            )
        );
        assert_eq!(error.upstream_status(), Some(crate::error::SM_ERR));
    }
}
