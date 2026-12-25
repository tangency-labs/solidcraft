//! Star points: one bicubic spline face per square of a quad cage round its extraordinary
//! vertices, by Fan and Peters' construction,
//! built standalone from the cage points each face reads. Fitting it into the atlas (rule (Z),
//! ring splits, the n-gon start) belongs to the atlas: this module takes points and gives faces.
//!
//! References: J. Fan, J. Peters, "Smooth bi-3 spline surfaces with fewest knots", *Computer-Aided
//! Design* 43(2), 2011 (**FP**; the formula numbers (1)–(18) and Lemmas 1–4 below are FP's);
//! J. Peters, J. Fan, "On the complexity of smooth spline surfaces from quad meshes", *CAGD* 27,
//! 2010 (**PF09**); N. Higham, *Accuracy and Stability of Numerical Algorithms*, §3.1 (`γ_n`).
//!
//! # What goes in and what comes out
//!
//! A [`StarNet`] lists the cage points (homogeneous, so rational cages work), a 1-ring per vertex
//! (its centre, its `n` spoke points and `n` face points, anticlockwise: valence-4 vertices too,
//! whose ring is their 3 × 3 block) and the squares to build, each by its four corners (a vertex
//! and the sector of that vertex the square is). [`build`] gives a [`StarSurface`]: per square a
//! [`StarFace`], bicubic with knots `(0,0,0,0,3,3,6,6,9,9,9,9)` both ways ([`STAR_KNOTS`], FP (3)),
//! its 8 × 8 homogeneous net at the Greville abscissae [`GREVILLE`] of its own `[0, 9]²`, the size
//! of every coefficient's rounding, its corners and its sides' edges; per vertex its tangent
//! frame; per edge its kind, its α and its two faces. A square whose four corners have valence 4
//! is built too (FP's `q` with the double knots inserted, the same surface): it is the check that
//! the code path reproduces the uniform bicubic B-spline.
//!
//! # Frames and orientation
//!
//! - **A ring.** Spokes `p^0 … p^(n−1)` anticlockwise round the centre `p`, face point `p^(n+l)`
//!   between spokes `l` and `l + 1` (FP Fig. 3, numbered from 0 here). *Sector* `l` is the square
//!   between spokes `l` and `l + 1`: FP's patch `k` at the vertex is sector `k`, its local `u`
//!   along spoke `k` and its `v` along spoke `k + 1`. So `b^k(0, u) = b^(k+1)(u, 0)`, which is
//!   FP (1) (`b^k(u, 0) = b^(k−1)(0, u)`), and every local frame turns anticlockwise.
//! - **A square.** Corners 0–3 anticlockwise at `(0,0)`, `(9,0)`, `(9,9)`, `(0,9)` of its own
//!   `(u, v)`; corner `c`'s local frame is the square's turned by `c` quarter turns, local `(i, j)`
//!   being the square's `(i, j)`, `(9−j, i)`, `(9−i, 9−j)` or `(j, 9−i)`. Side `c` runs from corner
//!   `c` to corner `c + 1` (0: `v = 0`, 1: `u = 9`, 2: `v = 9`, 3: `u = 0`): it is corner `c`'s local
//!   `u` axis and corner `c + 1`'s local `v` axis. A corner `(V, s)` says the square is `V`'s sector
//!   `s`: `V`'s spoke `s` runs to corner `c + 1`, its spoke `s + 1` to corner `c − 1`, its face point
//!   `s` is corner `c + 2` ([`build`] checks all three).
//! - **An edge** is `(V, i)–(W, j)`: `V`'s spoke `i` is `W` and `W`'s spoke `j` is `V`. Its patch
//!   `k` is `V`'s sector `i` (= `W`'s sector `j − 1`), its patch `k − 1` is `V`'s sector `i − 1`
//!   (= `W`'s sector `j`). An edge's values are computed once, in its own frame: from its
//!   extraordinary end when it has one (FP 3c needs that end), else from its lower vertex.
//!
//! # I(Q): the cage points a face reads
//!
//! **The union of the 1-rings of its four corners, nothing else.** Step 1 reads each corner's ring
//! ((4)–(7)); Step 2 each corner's own; Steps 3 and 4 on side `c` read the Step 2 values of corners
//! `c` and `c + 1`, among them those in the square across the side (`b^(k−1)_10`, `b^(k−1)_11` at
//! `V`, `b^(k−1)_18`, `b^(k−1)_19` at `W`), which those two rings hold; Step 5 reads the face. For a
//! square `Q = [0, 1]²` in the sector coordinates of a star point `p` of valence `n` whose other
//! three corners have valence 4, that is **2n + 8 points**: `p`, its `n` spoke and `n` face
//! points, and `(2,−1)`, `(2,0)`, `(2,1)`, `(2,2)`, `(1,2)`, `(0,2)`, `(−1,2)` (16 at `n = 4`, the
//! 4 × 4 block). The corners' blocks hold four more positions, `(0,−1)`, `(1,−1)`, `(−1,0)`,
//! `(−1,1)`, but those are `p`'s spoke points `k − 1` and `k + 2` and face points `k − 1` and
//! `k + 1`, already in `p`'s ring. A count of `2n + 12` counts those four twice. A square with two
//! or more star corners reads the same union of rings.
//!
//! # The stages (FP §2.4–§2.8), by cage entity
//!
//! - **Per vertex** (FP §2.4, §2.5). `q00` by (5) `(n² p + 4Σ p^l + Σ p^(n+l)) / (n(n+5))`, `q10` per
//!   spoke by (6), `q11` per sector by (7) (at `n = 4` all three are (4)); `b00 = q00`. `b10` per
//!   spoke: at valence 4 `(2 q00 + q10)/3`; else `b00 + (e1 c^l + e2 s^l)/3`, `c^l = cos 2πl/n`,
//!   `s^l = sin 2πl/n`, `e_i = σ_n / (3(2 + ω_n)) Σ_l (δ_i p^l + β_i p^(n+l))`, `δ1 = ω_n c^l`,
//!   `β1 = c^l + c^(l+1)`, `δ2 = ω_n s^l`, `β2 = s^l + s^(l+1)`, `ω_n = 16 λ_n − 4`,
//!   `λ_n = (c_n + 5 + √((c_n + 9)(c_n + 1)))/16`, `σ_3 = 0.53` (FP's choice), `σ_n = 1/(4λ_n)`
//!   above. `b11` per sector `(6(b10 + b01) − 4 b00 + q11)/9`, `b01` the next spoke's
//!   `b10`.
//! - **Per edge** (FP §2.6, §2.7): the boundary `b0 … b9` (Greville labels) and, when an end is
//!   extraordinary, both faces' first inner rows. `b0`, `b1`, `b8`, `b9` are the ends' `b00`,
//!   `b10`. **3a** (both ends 4): knot insertion of `q0 … q3` (below). **3b** (both ends not 4),
//!   (8): `λ0 = 2 cos(2π/n0)`, `λ3 = −2 cos(2π/nk)`, `λ1 = (2λ0 + λ3)/3`, `λ2 = (λ0 + 2λ3)/3`;
//!   `b20 = b10 + (3(b^k_11 + b^(k−1)_11 − 2 b10) − λ1 (b10 − b00)) / (2λ0)`, `b70` the same at the
//!   far end, `b40 = 4/3 b20 − 1/3 b80 + 2/3 b70 − 2/3 b10`, `b50` its mirror. **3c** (far end 4),
//!   (9): `λ1 = λ0/2`, `λ2 = λ3 = 0`, `b20` as in 3b, `b70` from knot insertion,
//!   `b40 = 41/25 b20 + 4/25 b70 − 4/5 b10`, `b50 = 36/25 b20 + 9/25 b70 − 4/5 b10`. Then 4a:
//!   `b̃21 = −4/9 b01 + 4/3 b11 + 1/3 b81 − 2/9 b91`, `b̃41 = −20/27 b01 + 4/3 b11 + b81 −
//!   16/27 b91`, `b̃51`, `b̃71` their flips across the middle, the same in patch `k − 1` (`b̃12`,
//!   `b̃14`, `b̃15`, `b̃17` from `b10`, `b11`, `b18`, `b19`). 4b (3b): `h1 = b20 + (λ0 (b40 − b20)/2 +
//!   2λ1 (b20 − b10))/6`, `h2 = b40 + (2λ1 (b50 − b40) + λ2 (b40 − b20)/2)/6`, `b21 = h1 + ½(b̃21 −
//!   b̃12)`, `b41 = h2 + ½(b̃41 − b̃14)`. 4c (3c): `h1 = b20 + (λ0 (b40 − b20)/2 + λ0 (b20 − b10))/6`,
//!   `h2 = b40 + λ0 ((b70 − b50)/2)/12`, `b21`, `b41` as in 4b, `b51 = b50 + ½(b̃51 − b̃15)`, `b71`
//!   stays. **Each pair's other member** takes the same `h` with the difference reversed
//!   (`b^(k−1)_12 = h1 + ½(b̃12 − b̃21)`), so the pair sums to `2h`, as Lemmas 3 and 4 use.
//! - **Per square** (FP §2.4, §2.8). FP's `q` from the corners' vertex values, two double knots
//!   inserted per direction by blossoming: `b0 = q0`, `b1 = (2q0 + q1)/3`, `b2 = (4q0 + 4q1 +
//!   q2)/9`, `b4 = (4q0 + 12q1 + 9q2 + 2q3)/27`, `b5 = (2q0 + 9q1 + 12q2 + 4q3)/27`, `b7 = (q1 + 4q2 +
//!   4q3)/9`, `b8 = (q2 + 2q3)/3`, `b9 = q3` (the blossom at the knot triples `(0,0,0)`, `(0,0,1/3)`,
//!   `(0,1/3,1/3)`, `(1/3,1/3,2/3)`, …; FP gives `b0`, `b2`, `b4`). Then the corners' vertex values,
//!   the sides' edge values, and Step 5: the four centre coefficients by FP's `b44` rule, the eight
//!   beside them by `b42 = ½ b41 + b44 − ½ b45` and its mirror across the side's middle,
//!   `b52 = ½ b51 + b54 − ½ b55`, where that side's edge has an end not 4, the four `b22` where that
//!   corner is not 4. Each is the C2 condition at the double knot 3 along one column: on
//!   `(0,0,0,0,3,3,6,…)` the column's Bézier points are `b0, b1, b2, (b2 + b4)/2` and
//!   `(b2 + b4)/2, b4, b5, …`, and equal second derivatives at 3 are `b1 − 2b2 = b5 − 2b4`. `b22`
//!   averages the two directions' conditions. (The mirror flips the column, not the row: flipping
//!   both, `½ b51 + b55 − ½ b54`, breaks C2 there by `3/2 (b55 − b54)` and puts a sharp curvature
//!   ripple round `(3, 3)` of every star face.)
//!
//! # The far end, written out
//!
//! In the edge's frame, with `λ̂0 = −λ3`, `λ̂1 = −λ2`, `λ̂2 = −λ1` (the far end's own (8): its
//! `λ̂0 = 2 cos(2π/nk)`, and `λ̂1 = (2λ̂0 + λ̂3)/3` with `λ̂3 = −λ0` is `−λ2` bit for bit, rounding to
//! nearest being symmetric): 3b's `b70 = b80 + (3(b^k_81 + b^(k−1)_18 − 2 b80) − λ̂1 (b80 − b90)) /
//! (2λ̂0)`, `b50 = 4/3 b70 − 1/3 b10 + 2/3 b20 − 2/3 b80`, `h1' = b70 + (λ̂0 (b50 − b70)/2 + 2λ̂1 (b70
//! − b80))/6`, `h2' = b50 + (2λ̂1 (b40 − b50) + λ̂2 (b50 − b70)/2)/6`, `b71 = h1' + ½(b̃71 − b̃17)`,
//! `b51 = h2' + ½(b̃51 − b̃15)`, and their partners `b^(k−1)_17`, `b^(k−1)_15` reversed. At the far
//! end `b^k_81` is `W`'s `b11` in our face (`W`'s sector `j − 1`), `b^k_91` `W`'s `b10` along spoke
//! `j − 1`, `b^(k−1)_18` `W`'s `b11` in sector `j`, `b^(k−1)_19` `W`'s `b10` along spoke `j + 1`.
//! In 3c the far end has valence 4 and `b70`, `b71`, `b^(k−1)_17` stay from knot insertion, which
//! keeps the three rows along the far end's regular edges as the uniform spline's (C2, Lemma 1).
//!
//! # Where this differs from the paper's text
//!
//! - FP (12) and (13) list `µ(ℓ) = 1, 4, 8` and `2, 5, 7`. The Bernstein product of a linear
//!   `α_ℓ` and the quadratic `∂1 b` on piece `ℓ` gives `3(v_µ + w_µ) = 2λ_ℓ u_µ + λ_(ℓ+1) u_(µ−1)` at
//!   `µ = 3ℓ + 1` (1, 4, **7**) and `λ_ℓ u_µ + 2λ_(ℓ+1) u_(µ−1)` at `µ = 3ℓ + 2` (2, 5, **8**): 7 and
//!   8 are swapped in the paper. The far-end `h1'` above satisfies the corrected form. No formula of
//!   the construction uses (12) or (13), and [`g1_residual`] measures the product directly.
//! - FP states the `b44` rule without a condition; it is applied to the four centre coefficients of
//!   every face. Where both lines through a centre coefficient are single cubics (a square with four
//!   valence-4 corners) it gives the knot-insertion value in exact arithmetic.
//! - Otherwise the formulas are the paper's, checked against its rendered pages:
//!   (5)'s numerator is the sum over `l` of `n p + 4 p^l + p^(n+l)`, that is `n² p + …`.
//!
//! # Rational cages
//!
//! Every stage is a linear map of the homogeneous cage points `B = (w x, w)`. If the homogeneous
//! patches satisfy (2), `∂2 B^k + ∂1 B^(k−1) = α ∂1 B^k` along a spoke, the weight row satisfies it
//! too, and the projection `X = B_xyz / W` gives `∂X = (∂B_xyz W − B_xyz ∂W)/W²`, both patches having
//! the same `B` and `W` on the spoke: `∂2 X^k + ∂1 X^(k−1) = (α ∂1 B^k_xyz W − B_xyz α ∂1 W^k)/W² =
//! α ∂1 X^k`. So (2) lifts with the same α. Equal homogeneous derivatives up to order 2 across an
//! edge give equal derivatives of the quotient (the quotient rule), so C2 lifts too. FP's map has
//! negative factors, so positive cage weights do not make the weight function positive: every
//! face's weight coefficients are compared with 0 as they are (they are the face's own numbers, so
//! the comparison is exact), and a face with one `≤ 0` is refused, naming its star point: "not
//! provably positive", since coefficients only bound the function.
//!
//! # Rounding
//!
//! The *exact construction* is the same formulas in exact arithmetic on the same cage points, with
//! the computed `cos`, `sin` ([`det`]), `σ_n`, `ω_n` and `λ0 = 2 cos(2π/n0)`, `λ3` taken as exact
//! numbers and every other constant exact. Every computed value is a linear combination `Σ a_t x_t`
//! of `m` terms, summed left to right, whose constant factors `a_t` are each within `γ_5` of their
//! exact values: a quotient of small integers (1 rounding), `3/(2λ0)` (1), `λ1 = (2λ0 + λ3)/3` (2)
//! and `λ1/(2λ0)`, `λ1/3`, `2λ1/3` (3), `f = σ/(3(2+ω))` (3) and `f ω c^l`, `f (c^l + c^(l+1))` (5);
//! the most is **C = 5**. By Higham (3.4) and Lemma 3.3 the computed combination is `Σ a_t x_t (1 +
//! θ_t)` with `|θ_t| ≤ γ_(m+C)`, and through the stages each value is the sum over paths from the
//! cage points of the products of the factors, perturbed by at most `γ_K`, `K` the largest sum of
//! `m + C` along a path. The code counts it: a [`Size`] carries `ops = max(ops of its terms) + m +
//! C` and `mag = Σ |a_t| mag_t`, which in exact arithmetic is the sum over paths of `|Π a| |p|`. So
//! `|computed − exact| ≤ γ_K mag_exact ≤ γ_K mag (1 + γ_(2K+3))` ([`Size::bound`]: `mag` is itself
//! rounded by at most `γ_K`, `1/(1 − γ_K) ≤ 1 + 2γ_K`, and the bound takes three roundings). With
//! `N` the largest valence of an edge's two ends (`n` for a vertex), the counts reach at most:
//!
//! | value | `K` at most |
//! |---|---|
//! | `q00`, `e1`, `e2` | `2n + 6`, `2n + 5` |
//! | `b10`, `b11` (star; valence 4: 21, 30) | `2n + 14`, `2n + 23` |
//! | `b20`, `b70`; `b40`, `b50` | `2N + 39`; `2N + 48` |
//! | `h1`, `h2`; the first inner rows | `2N + 63`; `2N + 71` |
//! | the centre, `b42`, `b22` | `2N + 84`, `2N + 92`, `2N + 103` |
//! | a G1 residual coefficient ([`g1_residual`]) | `2N + 106` |
//! | a C2 jump coefficient ([`c2_jumps`]) | `2N + 118` |
//!
//! so `K ≤ 150` up to [`MAX_VALENCE`] = 16. (Gradual underflow, at most 2⁻¹⁰⁷⁴ an operation, is
//! not counted: cage coordinates are model-space lengths far above it.)
//!
//! **The G1 residual floor.** In the exact construction every spoke's residual is zero but one term
//! per extraordinary end: Lemma 2 rests on `c^(l+1) + c^(l−1) = 2 c_n c^l` (and the same for `s`),
//! which the computed cosines meet only to rounding. Its defect at `u = 0` is `(e1 τ_c + e2 τ_s)/3`
//! with `τ_c = c^(l+1) + c^(l−1) − λ0 c^l` of the floats used, bounded by its own computed value
//! plus `γ_3` of its three terms; this term is added to every coefficient of the piece at that end.
//! No other identity depends on the constants: 3b's joins at `u = 3, 6` need `λ0 + λ2 = 2λ1` and
//! `λ1 + λ3 = 2λ2`, which the exact construction's `λ1`, `λ2` meet (their rounding is counted in
//! `C`), together with `u1 + u4 = 2u3`, which 3b's `b40` and `b50` give; 3c's joins need only its
//! `b40`, `b50` and `λ1 = λ0/2` (exact).
//!
//! **The tangent plane.** A star point has one where `e1 × e2 ≠ 0`. With the cage's
//! weights the plane's directions are `t_i = e_i,xyz W − X e_i,w`, `(X, W) = b00`; `t1 × t2` is
//! computed with a running bound on each value (each product and difference adding its operands'
//! bounds and one rounding), and the plane is certified only where a component exceeds its bound.
//! Otherwise the star point is reported as having no tangent plane: it builds, G1 holds as a
//! parametric identity, and geometric G1 there is not claimed.
//!
//! # Linear cages
//!
//! Degree `[1, 1]` cages are bilinear and C0 everywhere; FP does not apply and neither does (Z).
//! [`build_linear`] gives each square its bilinear face, on `[0, 9]²` like the
//! cubic faces, from the same [`StarNet`].
//!
//! Not upstream (SMLib has no star-point faces). Deviations: none. No recursion.

use std::collections::BTreeMap;

use super::{SplineError, SplineResult, Tensor, MAX_VALENCE};
use cad_geom::bezier::HPoint;
use cad_geom::det;
use cad_geom::interval::gamma;
use cad_values::Vec3;

/// The Greville abscissae of a star face's coefficients along each direction, on its `[0, 9]`
/// (FP (3)): coefficient `a` of a row sits at `GREVILLE[a]`.
pub const GREVILLE: [usize; 8] = [0, 1, 2, 4, 5, 7, 8, 9];

/// A star face's knot vector in each direction (FP (3)): two interior double knots.
pub const STAR_KNOTS: [f64; 12] = [0.0, 0.0, 0.0, 0.0, 3.0, 3.0, 6.0, 6.0, 9.0, 9.0, 9.0, 9.0];

/// The most roundings a combination's constant factor carries (module notes, Rounding).
const FACTOR_OPS: usize = 5;

/// The array positions of Greville labels 2, 4, 5 and 7: an edge's first inner row.
const INNER: [usize; 4] = [2, 3, 4, 5];

/// Knot insertion of a cubic's Bézier points `q0 … q3` into `(0,0,0,0,3,3,6,6,9,9,9,9)`: row `a` gives
/// coefficient `a` (module notes).
const INSERT: [[f64; 4]; 8] = [
    [1.0, 0.0, 0.0, 0.0],
    [2.0 / 3.0, 1.0 / 3.0, 0.0, 0.0],
    [4.0 / 9.0, 4.0 / 9.0, 1.0 / 9.0, 0.0],
    [4.0 / 27.0, 12.0 / 27.0, 9.0 / 27.0, 2.0 / 27.0],
    [2.0 / 27.0, 9.0 / 27.0, 12.0 / 27.0, 4.0 / 27.0],
    [0.0, 1.0 / 9.0, 4.0 / 9.0, 4.0 / 9.0],
    [0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0],
    [0.0, 0.0, 0.0, 1.0],
];

// ---------------------------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------------------------

/// The cage round one or more star points, as FP reads it: points, the vertices' 1-rings and the
/// squares to build (module notes).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StarNet {
    /// The cage points, homogeneous `(w x, w y, w z, w)`, each finite with a positive weight.
    pub points: Vec<HPoint>,
    /// One ring per vertex a square has as a corner, valence 4 or not.
    pub vertices: Vec<StarVertex>,
    /// The squares to build, one face each.
    pub squares: Vec<StarSquare>,
}

/// A vertex and its 1-ring, as indices into [`StarNet::points`]: `spokes[l]` anticlockwise,
/// `faces[l]` the diagonal point of the square between spokes `l` and `l + 1` (FP Fig. 3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StarVertex {
    /// The vertex's own point.
    pub centre: usize,
    /// The other ends of its edges, anticlockwise.
    pub spokes: Vec<usize>,
    /// The face points, one per sector.
    pub faces: Vec<usize>,
}

impl StarVertex {
    /// The number of edges at the vertex.
    pub fn valence(&self) -> usize {
        self.spokes.len()
    }
}

/// A square's corner: the vertex (an index into [`StarNet::vertices`]) and which of its sectors
/// the square is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Corner {
    /// The vertex at the corner.
    pub vertex: usize,
    /// The sector of the vertex the square fills: its spoke `sector` runs to the next corner.
    pub sector: usize,
}

/// A square to build: its corners anticlockwise, corner 0 at its own `(0, 0)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StarSquare {
    /// Corners 0–3 at `(0,0)`, `(9,0)`, `(9,9)`, `(0,9)`.
    pub corners: [Corner; 4],
}

// ---------------------------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------------------------

/// The size of a computed value's rounding: `mag`, componentwise, the sum over its paths from the
/// cage points of `|Π factors| |point|`, and `ops` the most roundings along a path (module notes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// Componentwise magnitudes, each `≥ 0`.
    pub mag: HPoint,
    /// The counted roundings `K`.
    pub ops: usize,
}

impl Size {
    /// A cage point's own size: its magnitudes, no rounding.
    pub fn of(p: HPoint) -> Size {
        Size {
            mag: abs(p),
            ops: 0,
        }
    }

    /// The bound, componentwise, on the distance of the computed value from the exact
    /// construction's: `γ_K mag (1 + γ_(2K+3))`.
    pub fn bound(self) -> HPoint {
        let k = self.ops;
        self.mag * (gamma(k) * (1.0 + gamma(2 * k + 3)))
    }
}

/// How an edge is built (FP §2.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeKind {
    /// 3a: both ends have valence 4; knot insertion, C2 across (Lemma 1).
    Regular,
    /// 3b: neither end has valence 4; α linear, (8).
    BothStar,
    /// 3c: the edge's first end is a star point, its far end has valence 4; (9).
    OneStar,
}

/// An edge of the built squares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StarEdge {
    /// `(vertex, spoke)` at each end, the edge's own frame starting at the first.
    pub ends: [(usize, usize); 2],
    /// How it is built.
    pub kind: EdgeKind,
    /// `λ0 … λ3` of its α in its own frame ((8) or (9)); zeros for [`EdgeKind::Regular`].
    pub lambda: [f64; 4],
    /// The face (an index into [`StarSurface::faces`]) of patch `k` (the first end's sector
    /// `spoke`) and of patch `k − 1` (its sector `spoke − 1`), where built.
    pub faces: [Option<usize>; 2],
}

/// A star point's tangent frame (FP §2.5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StarFrame {
    /// `e1`, `e2`, homogeneous.
    pub e: [HPoint; 2],
    /// Their rounding sizes.
    pub size: [Size; 2],
    /// The tangent plane's normal `t1 × t2` (not unit), where certified non-zero; `None`: no
    /// tangent plane (module notes).
    pub normal: Option<Vec3>,
}

/// A vertex of the built squares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VertexFrame {
    /// Its point.
    pub centre: usize,
    /// Its valence.
    pub valence: usize,
    /// Its tangent frame, for a star point (valence not 4).
    pub star: Option<StarFrame>,
}

/// One square's face.
#[derive(Clone, Debug, PartialEq)]
pub struct StarFace {
    /// The square's index in [`StarNet::squares`].
    pub square: usize,
    /// Its corners as given.
    pub corners: [Corner; 4],
    /// The edge (an index into [`StarSurface::edges`]) on each side `c`, from corner `c` to `c+1`.
    pub sides: [usize; 4],
    /// The net: `net[a][b]` at `(GREVILLE[a], GREVILLE[b])` of `[0, 9]²`, `a` along `u`.
    pub net: [[HPoint; 8]; 8],
    /// Each coefficient's rounding size.
    pub size: [[Size; 8]; 8],
}

impl StarFace {
    /// The face as a tensor surface: degree 3 both ways, [`STAR_KNOTS`], `(a, b)` at `b·8 + a`.
    pub fn tensor(&self) -> Tensor {
        let ctrl = (0..8)
            .flat_map(|b| self.net.iter().filter_map(move |row| row.get(b).copied()))
            .collect();
        Tensor {
            degree: [3, 3],
            knots: [STAR_KNOTS.to_vec(), STAR_KNOTS.to_vec()],
            ctrl,
        }
    }

    /// The rounding bound of coefficient `(a, b)` ([`Size::bound`]).
    pub fn bound(&self, a: usize, b: usize) -> Option<HPoint> {
        self.size
            .get(a)
            .and_then(|r| r.get(b))
            .copied()
            .map(Size::bound)
    }

    /// Coefficient `(i, j)` of corner `c`'s local frame (array positions), with its size.
    fn local(&self, c: usize, i: usize, j: usize) -> SplineResult<(HPoint, Size)> {
        Ok((cell(&self.net, c, i, j)?, cell(&self.size, c, i, j)?))
    }
}

/// The faces round the star points of a [`StarNet`], with their vertices and edges.
#[derive(Clone, Debug, PartialEq)]
pub struct StarSurface {
    /// One face per square, in the order of [`StarNet::squares`].
    pub faces: Vec<StarFace>,
    /// One per vertex, in the order of [`StarNet::vertices`].
    pub vertices: Vec<VertexFrame>,
    /// The squares' sides, each once.
    pub edges: Vec<StarEdge>,
}

impl StarSurface {
    /// The points of the star points that have no tangent plane.
    pub fn without_tangent_plane(&self) -> Vec<usize> {
        self.vertices
            .iter()
            .filter(|v| v.star.is_some_and(|s| s.normal.is_none()))
            .map(|v| v.centre)
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Values and sizes
// ---------------------------------------------------------------------------------------------

/// What the stages compute with: homogeneous points, or the sizes of their rounding.
trait Lin: Copy + Default {
    /// `Σ a x` of the terms, left to right.
    fn comb(terms: &[(f64, Self)]) -> Self;
}

impl Lin for HPoint {
    fn comb(terms: &[(f64, HPoint)]) -> HPoint {
        terms.iter().fold(HPoint::ZERO, |acc, &(a, x)| acc + x * a)
    }
}

impl Lin for Size {
    fn comb(terms: &[(f64, Size)]) -> Size {
        let mut mag = HPoint::ZERO;
        let mut ops = 0;
        for &(a, x) in terms {
            mag += x.mag * a.abs();
            ops = ops.max(x.ops);
        }
        Size {
            mag,
            ops: ops + terms.len() + FACTOR_OPS,
        }
    }
}

/// A weight alone: the `w` coordinate of [`HPoint`]'s stages, in the same operations.
impl Lin for f64 {
    fn comb(terms: &[(f64, f64)]) -> f64 {
        terms.iter().fold(0.0, |acc, &(a, x)| acc + x * a)
    }
}

fn abs(p: HPoint) -> HPoint {
    HPoint {
        x: p.x.abs(),
        y: p.y.abs(),
        z: p.z.abs(),
        w: p.w.abs(),
    }
}

/// Whether `r` is within `floor`, componentwise.
fn within(r: HPoint, floor: HPoint) -> bool {
    r.x.abs() <= floor.x && r.y.abs() <= floor.y && r.z.abs() <= floor.z && r.w.abs() <= floor.w
}

fn invalid<T>(msg: impl Into<String>) -> SplineResult<T> {
    Err(SplineError::Invalid(msg.into()))
}

fn lost() -> SplineError {
    SplineError::Invalid("a star face's index left its net".into())
}

/// `i mod n` (0 for an empty ring).
fn wrap(i: usize, n: usize) -> usize {
    i.checked_rem(n).unwrap_or(0)
}

/// Element `i` of a ring, cyclically.
fn ring<T: Copy>(xs: &[T], i: usize) -> SplineResult<T> {
    xs.get(wrap(i, xs.len()))
        .copied()
        .ok_or_else(|| SplineError::Invalid("a vertex's ring is empty".into()))
}

/// Element `i − 1` of a ring, cyclically.
fn back<T: Copy>(xs: &[T], i: usize) -> SplineResult<T> {
    ring(xs, (i + xs.len()).saturating_sub(1))
}

/// `(cos 2πl/n, sin 2πl/n)`.
fn circle(n: usize, l: usize) -> (f64, f64) {
    let x = std::f64::consts::TAU * wrap(l, n) as f64 / n as f64;
    (det::cos(x), det::sin(x))
}

/// Array position `(i, j)` of corner `c`'s local frame in the face's (module notes).
fn slot(c: usize, i: usize, j: usize, last: usize) -> (usize, usize) {
    let f = |x: usize| last.saturating_sub(x);
    match c & 3 {
        0 => (i, j),
        1 => (f(j), i),
        2 => (f(i), f(j)),
        _ => (j, f(i)),
    }
}

fn cell<T: Copy, const N: usize>(m: &[[T; N]; N], c: usize, i: usize, j: usize) -> SplineResult<T> {
    let (a, b) = slot(c, i, j, N.saturating_sub(1));
    m.get(a).and_then(|r| r.get(b)).copied().ok_or_else(lost)
}

fn put<T: Copy, const N: usize>(
    m: &mut [[T; N]; N],
    c: usize,
    i: usize,
    j: usize,
    v: T,
) -> SplineResult<()> {
    let (a, b) = slot(c, i, j, N.saturating_sub(1));
    let at = m.get_mut(a).and_then(|r| r.get_mut(b)).ok_or_else(lost)?;
    *at = v;
    Ok(())
}

/// Knot insertion of one cubic ([`INSERT`]), zero factors left out.
fn insert4<T: Lin>(q: [T; 4]) -> [T; 8] {
    INSERT.map(|row| {
        let terms: Vec<(f64, T)> = row
            .iter()
            .zip(q)
            .filter(|(a, _)| **a != 0.0)
            .map(|(&a, x)| (a, x))
            .collect();
        T::comb(&terms)
    })
}

// ---------------------------------------------------------------------------------------------
// Topology
// ---------------------------------------------------------------------------------------------

/// The constants of a vertex's valence.
struct Consts {
    n: usize,
    cos: Vec<f64>,
    sin: Vec<f64>,
    /// `f ω` and `f` of the tangent formula (FP §2.5), for a star point.
    tangent: Option<(f64, f64)>,
}

impl Consts {
    fn of(n: usize) -> Consts {
        let (cos, sin) = (0..n).map(|l| circle(n, l)).unzip();
        let tangent = (n != 4).then(|| {
            let c = circle(n, 1).0;
            let lambda = (c + 5.0 + det::sqrt((c + 9.0) * (c + 1.0))) / 16.0;
            let omega = 16.0 * lambda - 4.0;
            let sigma = if n == 3 { 0.53 } else { 1.0 / (4.0 * lambda) };
            let f = sigma / (3.0 * (2.0 + omega));
            (f * omega, f)
        });
        Consts {
            n,
            cos,
            sin,
            tangent,
        }
    }
}

struct EdgeTopo {
    ends: [(usize, usize); 2],
    kind: EdgeKind,
    lambda: [f64; 4],
    faces: [Option<usize>; 2],
}

struct Topo {
    consts: Vec<Consts>,
    edges: Vec<EdgeTopo>,
    /// Per square and side: its edge, and whether the square is the edge's patch `k`.
    sides: Vec<[(usize, bool); 4]>,
}

/// The checked structure of a net: every index in range, every ring of a valence from 3 to
/// [`MAX_VALENCE`], every square's corners agreeing with their rings, every edge once with both
/// ends' rings agreeing on the two squares beside it.
fn topology(net: &StarNet) -> SplineResult<Topo> {
    let np = net.points.len();
    if let Some(i) = net
        .points
        .iter()
        .position(|p| !p.is_finite() || !(p.w > 0.0))
    {
        return invalid(format!(
            "the cage point {i} is not finite with a positive weight"
        ));
    }
    let mut centres = BTreeMap::new();
    for (vi, v) in net.vertices.iter().enumerate() {
        let n = v.valence();
        if !(3..=MAX_VALENCE).contains(&n) || v.faces.len() != n {
            return invalid(format!(
                "the point {} has {n} spokes and {} face points; a vertex needs 3 to {MAX_VALENCE} of each",
                v.centre,
                v.faces.len()
            ));
        }
        if std::iter::once(&v.centre)
            .chain(&v.spokes)
            .chain(&v.faces)
            .any(|&i| i >= np)
        {
            return invalid(format!(
                "the ring of the point {} names a point that is not in the cage",
                v.centre
            ));
        }
        if centres.insert(v.centre, vi).is_some() {
            return invalid(format!("the point {} has two rings", v.centre));
        }
    }
    let vertex = |i: usize| {
        net.vertices.get(i).ok_or_else(|| {
            SplineError::Invalid(format!(
                "a square names the vertex {i}, which is not listed"
            ))
        })
    };
    let consts: Vec<Consts> = net
        .vertices
        .iter()
        .map(|v| Consts::of(v.valence()))
        .collect();
    let mut edges: Vec<EdgeTopo> = Vec::new();
    let mut by_end: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut sides = Vec::new();
    for (s, sq) in net.squares.iter().enumerate() {
        let mut at = [0usize; 4];
        for (c, corner) in sq.corners.iter().enumerate() {
            let v = vertex(corner.vertex)?;
            if corner.sector >= v.valence() {
                return invalid(format!(
                    "square {s}: the point {} has no sector {}",
                    v.centre, corner.sector
                ));
            }
            if let Some(a) = at.get_mut(c) {
                *a = v.centre;
            }
        }
        let [p0, p1, p2, p3] = at;
        if p0 == p1 || p0 == p2 || p0 == p3 || p1 == p2 || p1 == p3 || p2 == p3 {
            return invalid(format!("square {s} names a point twice"));
        }
        for (c, corner) in sq.corners.iter().enumerate() {
            let v = vertex(corner.vertex)?;
            let next = ring(&at, c + 1)?;
            let diag = ring(&at, c + 2)?;
            let prev = ring(&at, c + 3)?;
            if ring(&v.spokes, corner.sector)? != next
                || ring(&v.spokes, corner.sector + 1)? != prev
                || ring(&v.faces, corner.sector)? != diag
            {
                return invalid(format!(
                    "square {s}: the ring of the point {} does not hold the square as its sector {}",
                    v.centre, corner.sector
                ));
            }
        }
        let mut own = [(0usize, false); 4];
        for (c, slot) in own.iter_mut().enumerate() {
            let here = ring(&sq.corners, c)?;
            let there = ring(&sq.corners, c + 1)?;
            let wv = vertex(there.vertex)?;
            let a = (here.vertex, here.sector);
            let b = (there.vertex, wrap(there.sector + 1, wv.valence()));
            let e = match (by_end.get(&a), by_end.get(&b)) {
                (Some(&e), Some(&f)) if e == f => e,
                (None, None) => {
                    let e = edges.len();
                    edges.push(edge_topo(net, &consts, a, b)?);
                    by_end.insert(a, e);
                    by_end.insert(b, e);
                    e
                }
                _ => {
                    return invalid(format!(
                        "square {s}: the rings of the points {} and {} disagree about the edge between them",
                        at.get(c).copied().unwrap_or(0),
                        wv.centre
                    ))
                }
            };
            let edge = edges.get_mut(e).ok_or_else(lost)?;
            let k_side = edge.ends[0] == a;
            let face = edge.faces.get_mut(usize::from(!k_side)).ok_or_else(lost)?;
            if face.is_some() {
                return invalid(format!(
                    "two squares lie on one side of the edge at the point {}",
                    wv.centre
                ));
            }
            *face = Some(s);
            *slot = (e, k_side);
        }
        sides.push(own);
    }
    Ok(Topo {
        consts,
        edges,
        sides,
    })
}

/// An edge between `(V, i)` and `(W, j)`, in its own frame, after checking that both rings agree
/// on the squares beside it.
fn edge_topo(
    net: &StarNet,
    consts: &[Consts],
    a: (usize, usize),
    b: (usize, usize),
) -> SplineResult<EdgeTopo> {
    let valence = |v: usize| consts.get(v).map_or(0, |k| k.n);
    let star = |v: usize| valence(v) != 4;
    let near_first = match (star(a.0), star(b.0)) {
        (true, false) => true,
        (false, true) => false,
        _ => a.0 <= b.0,
    };
    let ends = if near_first { [a, b] } else { [b, a] };
    let [(vi, i), (wi, j)] = ends;
    let (Some(v), Some(w)) = (net.vertices.get(vi), net.vertices.get(wi)) else {
        return Err(lost());
    };
    let agree = ring(&v.spokes, i)? == w.centre
        && ring(&w.spokes, j)? == v.centre
        && ring(&v.faces, i)? == back(&w.spokes, j)?
        && ring(&v.spokes, i + 1)? == back(&w.faces, j)?
        && back(&v.faces, i)? == ring(&w.spokes, j + 1)?
        && back(&v.spokes, i)? == ring(&w.faces, j)?;
    if !agree {
        return invalid(format!(
            "the rings of the points {} and {} disagree about the squares beside their edge",
            v.centre, w.centre
        ));
    }
    let (n0, nk) = (valence(vi), valence(wi));
    let l0 = 2.0 * circle(n0, 1).0;
    let (kind, lambda) = match (n0 != 4, nk != 4) {
        (false, false) => (EdgeKind::Regular, [0.0; 4]),
        (true, true) => {
            let l3 = -2.0 * circle(nk, 1).0;
            (
                EdgeKind::BothStar,
                [l0, (2.0 * l0 + l3) / 3.0, (l0 + 2.0 * l3) / 3.0, l3],
            )
        }
        _ => (EdgeKind::OneStar, [l0, l0 / 2.0, 0.0, 0.0]),
    };
    // λ0 = 2 cos(2π/n) and λ3 vanish only at n = 4, where the edge is not built by (8) or (9).
    if kind != EdgeKind::Regular
        && (lambda[0] == 0.0 || (lambda[3] == 0.0 && kind == EdgeKind::BothStar))
    {
        return invalid(format!("the edge at the point {} has no α", v.centre));
    }
    Ok(EdgeTopo {
        ends,
        kind,
        lambda,
        faces: [None, None],
    })
}

// ---------------------------------------------------------------------------------------------
// The stages
// ---------------------------------------------------------------------------------------------

/// A vertex's values (Steps 1 and 2).
struct Vert<T> {
    q00: T,
    q10: Vec<T>,
    q11: Vec<T>,
    b10: Vec<T>,
    b11: Vec<T>,
    e: Option<[T; 2]>,
}

fn vertex_values<T: Lin>(v: &StarVertex, k: &Consts, pts: &[T]) -> SplineResult<Vert<T>> {
    let at = |i: &usize| pts.get(*i).copied().ok_or_else(lost);
    let p = at(&v.centre)?;
    let sp: Vec<T> = v.spokes.iter().map(at).collect::<SplineResult<_>>()?;
    let fc: Vec<T> = v.faces.iter().map(at).collect::<SplineResult<_>>()?;
    let n = k.n;
    let nn = n as f64;
    let den = nn * (nn + 5.0);
    // (5)
    let mut terms = vec![(nn / (nn + 5.0), p)];
    terms.extend(sp.iter().map(|&x| (4.0 / den, x)));
    terms.extend(fc.iter().map(|&x| (1.0 / den, x)));
    let q00 = T::comb(&terms);
    let mut q10 = Vec::new();
    let mut q11 = Vec::new();
    for l in 0..n {
        // (6) and (7)
        q10.push(T::comb(&[
            (8.0 / 18.0, p),
            (4.0 / 18.0, ring(&sp, l)?),
            (2.0 / 18.0, ring(&sp, l + 1)?),
            (2.0 / 18.0, back(&sp, l)?),
            (1.0 / 18.0, ring(&fc, l)?),
            (1.0 / 18.0, back(&fc, l)?),
        ]));
        q11.push(T::comb(&[
            (4.0 / 9.0, p),
            (2.0 / 9.0, ring(&sp, l)?),
            (2.0 / 9.0, ring(&sp, l + 1)?),
            (1.0 / 9.0, ring(&fc, l)?),
        ]));
    }
    let (b10, e): (Vec<T>, Option<[T; 2]>) = match k.tangent {
        None => {
            let b10 = q10
                .iter()
                .map(|&q| T::comb(&[(2.0 / 3.0, q00), (1.0 / 3.0, q)]))
                .collect();
            (b10, None)
        }
        Some((f_omega, f)) => {
            let mut e = [T::default(); 2];
            for (ei, trig) in e.iter_mut().zip([&k.cos, &k.sin]) {
                let mut terms = Vec::new();
                for l in 0..n {
                    terms.push((f_omega * ring(trig, l)?, ring(&sp, l)?));
                    terms.push((f * (ring(trig, l)? + ring(trig, l + 1)?), ring(&fc, l)?));
                }
                *ei = T::comb(&terms);
            }
            let [e1, e2] = e;
            let b10 = k
                .cos
                .iter()
                .zip(&k.sin)
                .map(|(&c, &s)| T::comb(&[(1.0, q00), (c / 3.0, e1), (s / 3.0, e2)]))
                .collect();
            (b10, Some(e))
        }
    };
    let mut b11 = Vec::new();
    for l in 0..n {
        b11.push(T::comb(&[
            (2.0 / 3.0, ring(&b10, l)?),
            (2.0 / 3.0, ring(&b10, l + 1)?),
            (-4.0 / 9.0, q00),
            (1.0 / 9.0, ring(&q11, l)?),
        ]));
    }
    Ok(Vert {
        q00,
        q10,
        q11,
        b10,
        b11,
        e,
    })
}

/// An edge's values: its boundary in its own frame and, for an edge with a star end, the first
/// inner rows of patch `k` (`b_i1`) and of patch `k − 1` (`b_1i`) at Greville 2, 4, 5, 7.
struct EdgeVals<T> {
    boundary: [T; 8],
    inner: [[Option<T>; 4]; 2],
}

fn edge_values<T: Lin>(e: &EdgeTopo, verts: &[Vert<T>]) -> SplineResult<EdgeVals<T>> {
    let [(vi, i), (wi, j)] = e.ends;
    let (Some(v), Some(w)) = (verts.get(vi), verts.get(wi)) else {
        return Err(lost());
    };
    let (q0, q1, q2, q3) = (v.q00, ring(&v.q10, i)?, ring(&w.q10, j)?, w.q00);
    let (b0, b1, b8, b9) = (v.q00, ring(&v.b10, i)?, ring(&w.b10, j)?, w.q00);
    let inserted = insert4([q0, q1, q2, q3]);
    let [_, _, ins2, ins4, ins5, ins7, _, _] = inserted;
    let c = T::comb;
    if e.kind == EdgeKind::Regular {
        return Ok(EdgeVals {
            boundary: [b0, b1, ins2, ins4, ins5, ins7, b8, b9],
            inner: [[None; 4]; 2],
        });
    }
    let [l0, l1, l2, l3] = e.lambda;
    // Patch k (V's sector i, W's sector j − 1) and patch k − 1 (V's sector i − 1, W's sector j).
    let (b01, b11, b81, b91) = (
        ring(&v.b10, i + 1)?,
        ring(&v.b11, i)?,
        back(&w.b11, j)?,
        back(&w.b10, j)?,
    );
    let (c10, c11, c18, c19) = (
        back(&v.b10, i)?,
        back(&v.b11, i)?,
        ring(&w.b11, j)?,
        ring(&w.b10, j + 1)?,
    );
    // Step 3: b20 by (8)/(9) (the same formula in both).
    let t = c(&[(1.0, b11), (1.0, c11), (-2.0, b1)]);
    let d = c(&[(1.0, b1), (-1.0, b0)]);
    let b20 = c(&[(1.0, b1), (3.0 / (2.0 * l0), t), (-l1 / (2.0 * l0), d)]);
    let (m0, m1, m2) = (-l3, -l2, -l1);
    let (b40, b50, b70) = if e.kind == EdgeKind::BothStar {
        let t = c(&[(1.0, b81), (1.0, c18), (-2.0, b8)]);
        let d = c(&[(1.0, b8), (-1.0, b9)]);
        let b70 = c(&[(1.0, b8), (3.0 / (2.0 * m0), t), (-m1 / (2.0 * m0), d)]);
        let b40 = c(&[
            (4.0 / 3.0, b20),
            (-1.0 / 3.0, b8),
            (2.0 / 3.0, b70),
            (-2.0 / 3.0, b1),
        ]);
        let b50 = c(&[
            (4.0 / 3.0, b70),
            (-1.0 / 3.0, b1),
            (2.0 / 3.0, b20),
            (-2.0 / 3.0, b8),
        ]);
        (b40, b50, b70)
    } else {
        let b40 = c(&[(41.0 / 25.0, b20), (4.0 / 25.0, ins7), (-4.0 / 5.0, b1)]);
        let b50 = c(&[(36.0 / 25.0, b20), (9.0 / 25.0, ins7), (-4.0 / 5.0, b1)]);
        (b40, b50, ins7)
    };
    // Step 4a: preliminary first rows, each a single cubic through its end data.
    let pre = |x0: T, x1: T, x8: T, x9: T| {
        [
            c(&[
                (-4.0 / 9.0, x0),
                (4.0 / 3.0, x1),
                (1.0 / 3.0, x8),
                (-2.0 / 9.0, x9),
            ]),
            c(&[
                (-20.0 / 27.0, x0),
                (4.0 / 3.0, x1),
                (1.0, x8),
                (-16.0 / 27.0, x9),
            ]),
            c(&[
                (-20.0 / 27.0, x9),
                (4.0 / 3.0, x8),
                (1.0, x1),
                (-16.0 / 27.0, x0),
            ]),
            c(&[
                (-4.0 / 9.0, x9),
                (4.0 / 3.0, x8),
                (1.0 / 3.0, x1),
                (-2.0 / 9.0, x0),
            ]),
        ]
    };
    let [k21, k41, k51, k71] = pre(b01, b11, b81, b91);
    let [k12, k14, k15, k17] = pre(c10, c11, c18, c19);
    let d42 = c(&[(1.0, b40), (-1.0, b20)]);
    let d21 = c(&[(1.0, b20), (-1.0, b1)]);
    let pair = |h: T, a: T, b: T| {
        (
            c(&[(1.0, h), (0.5, a), (-0.5, b)]),
            c(&[(1.0, h), (0.5, b), (-0.5, a)]),
        )
    };
    let (inner_k, inner_m) = if e.kind == EdgeKind::BothStar {
        // 4b, and its mirror at the far end.
        let h1 = c(&[(1.0, b20), (l0 / 12.0, d42), (l1 / 3.0, d21)]);
        let d54 = c(&[(1.0, b50), (-1.0, b40)]);
        let h2 = c(&[(1.0, b40), (l1 / 3.0, d54), (l2 / 12.0, d42)]);
        let d57 = c(&[(1.0, b50), (-1.0, b70)]);
        let d78 = c(&[(1.0, b70), (-1.0, b8)]);
        let d45 = c(&[(1.0, b40), (-1.0, b50)]);
        let g1 = c(&[(1.0, b70), (m0 / 12.0, d57), (m1 / 3.0, d78)]);
        let g2 = c(&[(1.0, b50), (m1 / 3.0, d45), (m2 / 12.0, d57)]);
        let (a21, a12) = pair(h1, k21, k12);
        let (a41, a14) = pair(h2, k41, k14);
        let (a51, a15) = pair(g2, k51, k15);
        let (a71, a17) = pair(g1, k71, k17);
        (
            [Some(a21), Some(a41), Some(a51), Some(a71)],
            [Some(a12), Some(a14), Some(a15), Some(a17)],
        )
    } else {
        // 4c.
        let h1 = c(&[(1.0, b20), (l0 / 12.0, d42), (l0 / 6.0, d21)]);
        let d75 = c(&[(1.0, b70), (-1.0, b50)]);
        let h2 = c(&[(1.0, b40), (l0 / 24.0, d75)]);
        let (a21, a12) = pair(h1, k21, k12);
        let (a41, a14) = pair(h2, k41, k14);
        let (a51, a15) = pair(b50, k51, k15);
        (
            [Some(a21), Some(a41), Some(a51), None],
            [Some(a12), Some(a14), Some(a15), None],
        )
    };
    Ok(EdgeVals {
        boundary: [b0, b1, b20, b40, b50, b70, b8, b9],
        inner: [inner_k, inner_m],
    })
}

/// A square's net (Steps 1 to 5).
fn face_values<T: Lin>(
    sq: &StarSquare,
    sides: &[(usize, bool); 4],
    topo: &Topo,
    verts: &[Vert<T>],
    edges: &[EdgeVals<T>],
) -> SplineResult<[[T; 8]; 8]> {
    let star = |c: usize| -> SplineResult<bool> {
        let corner = ring(&sq.corners, c)?;
        Ok(topo.consts.get(corner.vertex).ok_or_else(lost)?.n != 4)
    };
    // Step 1: q from the corners, the double knots inserted (u, then v).
    let mut q = [[T::default(); 4]; 4];
    for (c, corner) in sq.corners.iter().enumerate() {
        let v = verts.get(corner.vertex).ok_or_else(lost)?;
        put(&mut q, c, 0, 0, v.q00)?;
        put(&mut q, c, 1, 0, ring(&v.q10, corner.sector)?)?;
        put(&mut q, c, 0, 1, ring(&v.q10, corner.sector + 1)?)?;
        put(&mut q, c, 1, 1, ring(&v.q11, corner.sector)?)?;
    }
    let mut half = [[T::default(); 4]; 8];
    for j in 0..4 {
        let row = [
            cell(&q, 0, 0, j)?,
            cell(&q, 0, 1, j)?,
            cell(&q, 0, 2, j)?,
            cell(&q, 0, 3, j)?,
        ];
        for (a, x) in insert4(row).into_iter().enumerate() {
            *half
                .get_mut(a)
                .and_then(|r| r.get_mut(j))
                .ok_or_else(lost)? = x;
        }
    }
    let mut net = [[T::default(); 8]; 8];
    for (row, h) in net.iter_mut().zip(half) {
        *row = insert4(h);
    }
    // Step 2: the corners' vertex values.
    for (c, corner) in sq.corners.iter().enumerate() {
        let v = verts.get(corner.vertex).ok_or_else(lost)?;
        put(&mut net, c, 0, 0, v.q00)?;
        put(&mut net, c, 1, 0, ring(&v.b10, corner.sector)?)?;
        put(&mut net, c, 0, 1, ring(&v.b10, corner.sector + 1)?)?;
        put(&mut net, c, 1, 1, ring(&v.b11, corner.sector)?)?;
    }
    // Steps 3 and 4: each side's edge values.
    for (c, &(e, k_side)) in sides.iter().enumerate() {
        let ev = edges.get(e).ok_or_else(lost)?;
        let [ink, inm] = &ev.inner;
        if k_side {
            for (a, &x) in ev.boundary.iter().enumerate() {
                put(&mut net, c, a, 0, x)?;
            }
            for (&a, x) in INNER.iter().zip(ink) {
                if let Some(x) = x {
                    put(&mut net, c, a, 1, *x)?;
                }
            }
        } else {
            let c1 = wrap(c + 1, 4);
            for (a, &x) in ev.boundary.iter().enumerate() {
                put(&mut net, c1, 0, a, x)?;
            }
            for (&a, x) in INNER.iter().zip(inm) {
                if let Some(x) = x {
                    put(&mut net, c1, 1, a, *x)?;
                }
            }
        }
    }
    // Step 5: the centre four by the b44 rule, read from the net before any of them changes.
    let mut centre = [T::default(); 4];
    for (c, out) in centre.iter_mut().enumerate() {
        let l = |i, j| cell(&net, c, i, j);
        *out = T::comb(&[
            (-10.0 / 27.0, l(0, 3)?),
            (2.0 / 3.0, l(1, 3)?),
            (0.5, l(6, 3)?),
            (-8.0 / 27.0, l(7, 3)?),
            (-10.0 / 27.0, l(3, 0)?),
            (2.0 / 3.0, l(3, 1)?),
            (0.5, l(3, 6)?),
            (-8.0 / 27.0, l(3, 7)?),
        ]);
    }
    for (c, &x) in centre.iter().enumerate() {
        put(&mut net, c, 3, 3, x)?;
    }
    // The eight beside them, on each side whose edge has an end not of valence 4: the C2 condition
    // at the double knot 3 from the side, along the columns through Greville 4 and 5 (module
    // notes). b52 is b42 mirrored across the side's middle, which flips the column only.
    let mut beside = Vec::new();
    for (c, &(e, _)) in sides.iter().enumerate() {
        if topo.edges.get(e).ok_or_else(lost)?.kind == EdgeKind::Regular {
            continue;
        }
        let l = |i, j| cell(&net, c, i, j);
        let b42 = T::comb(&[(0.5, l(3, 1)?), (1.0, l(3, 3)?), (-0.5, l(3, 4)?)]);
        let b52 = T::comb(&[(0.5, l(4, 1)?), (1.0, l(4, 3)?), (-0.5, l(4, 4)?)]);
        beside.push((c, b42, b52));
    }
    for (c, b42, b52) in beside {
        put(&mut net, c, 3, 2, b42)?;
        put(&mut net, c, 4, 2, b52)?;
    }
    // The corners not of valence 4.
    let mut corners = Vec::new();
    for c in 0..4 {
        if !star(c)? {
            continue;
        }
        let l = |i, j| cell(&net, c, i, j);
        corners.push((
            c,
            T::comb(&[
                (0.25, l(1, 2)?),
                (0.5, l(3, 2)?),
                (-0.25, l(4, 2)?),
                (0.25, l(2, 1)?),
                (0.5, l(2, 3)?),
                (-0.25, l(2, 4)?),
            ]),
        ));
    }
    for (c, x) in corners {
        put(&mut net, c, 2, 2, x)?;
    }
    Ok(net)
}

struct Run<T> {
    verts: Vec<Vert<T>>,
    faces: Vec<[[T; 8]; 8]>,
}

fn run<T: Lin>(net: &StarNet, topo: &Topo, pts: &[T]) -> SplineResult<Run<T>> {
    let verts = net
        .vertices
        .iter()
        .zip(&topo.consts)
        .map(|(v, k)| vertex_values(v, k, pts))
        .collect::<SplineResult<Vec<_>>>()?;
    let edges = topo
        .edges
        .iter()
        .map(|e| edge_values(e, &verts))
        .collect::<SplineResult<Vec<_>>>()?;
    let faces = net
        .squares
        .iter()
        .zip(&topo.sides)
        .map(|(sq, sides)| face_values(sq, sides, topo, &verts, &edges))
        .collect::<SplineResult<Vec<_>>>()?;
    Ok(Run { verts, faces })
}

// ---------------------------------------------------------------------------------------------
// Build
// ---------------------------------------------------------------------------------------------

/// FP's faces for every square of `net` (module notes). Refused: malformed nets (indices, rings
/// that disagree, valences outside 3 to [`MAX_VALENCE`], points not finite or not of positive
/// weight), coefficients that overflow, and a face with a weight coefficient `≤ 0`, naming its star
/// point. A star point whose tangent plane is degenerate builds; [`StarSurface`] reports it.
pub fn build(net: &StarNet) -> SplineResult<StarSurface> {
    let topo = topology(net)?;
    let values = run::<HPoint>(net, &topo, &net.points)?;
    let sizes: Vec<Size> = net.points.iter().map(|&p| Size::of(p)).collect();
    let rounding = run::<Size>(net, &topo, &sizes)?;
    let centre = |v: usize| net.vertices.get(v).map_or(0, |x| x.centre);
    let mut faces = Vec::new();
    for (s, ((sq, net_v), net_s)) in net
        .squares
        .iter()
        .zip(values.faces)
        .zip(rounding.faces)
        .enumerate()
    {
        let star = sq
            .corners
            .iter()
            .find(|c| topo.consts.get(c.vertex).is_some_and(|k| k.n != 4))
            .or_else(|| sq.corners.first())
            .map_or(0, |c| centre(c.vertex));
        if net_v.iter().flatten().any(|h| !h.is_finite())
            || net_s.iter().flatten().any(|s| !s.mag.is_finite())
        {
            return invalid(format!(
                "the cage round the point {star} is too large to build its faces"
            ));
        }
        if net_v.iter().flatten().any(|h| !(h.w > 0.0)) {
            return Err(SplineError::Unsupported(format!(
                "the weights round the star point {star} make the surface's denominator not provably positive"
            )));
        }
        let sides = topo.sides.get(s).ok_or_else(lost)?.map(|(e, _)| e);
        faces.push(StarFace {
            square: s,
            corners: sq.corners,
            sides,
            net: net_v,
            size: net_s,
        });
    }
    let mut vertices = Vec::new();
    for ((v, (val, siz)), k) in net
        .vertices
        .iter()
        .zip(values.verts.iter().zip(&rounding.verts))
        .zip(&topo.consts)
    {
        let star = match (val.e, siz.e) {
            (Some(e), Some(size)) => Some(StarFrame {
                e,
                size,
                normal: normal(e, size, (val.q00, siz.q00)),
            }),
            _ => None,
        };
        vertices.push(VertexFrame {
            centre: v.centre,
            valence: k.n,
            star,
        });
    }
    let edges = topo
        .edges
        .iter()
        .map(|e| StarEdge {
            ends: e.ends,
            kind: e.kind,
            lambda: e.lambda,
            faces: e.faces,
        })
        .collect();
    Ok(StarSurface {
        faces,
        vertices,
        edges,
    })
}

/// The weight coefficients of every face of `net`, as [`build`] computes them from cage points of
/// the weights `w` (one per point of [`StarNet::points`], of any sign): face by face in the order of
/// [`StarNet::squares`], each face's 64 coefficients `net[a][b]` row by row. Every stage is a
/// linear map of the homogeneous points, applied componentwise ([`Lin`]), so these are bit for bit
/// the `w` coordinates [`build`] makes from points of those weights (module notes, Rational cages).
/// Refused: a net [`build`] refuses for its structure, and a weight count other than the points'.
pub(super) fn weight_values(net: &StarNet, w: &[f64]) -> SplineResult<Vec<f64>> {
    let topo = topology(net)?;
    if w.len() != net.points.len() {
        return invalid("one weight per cage point");
    }
    let values = run::<f64>(net, &topo, w)?;
    Ok(values
        .faces
        .iter()
        .flat_map(|f| f.iter().flatten().copied())
        .collect())
}

/// The rounding sizes ([`Size`], in its `w`) of [`weight_values`]' coefficients for cage weights of
/// the magnitudes `m` (one per point), in the same order: `mag` the sum over paths of `|Π a| m`,
/// `ops` the counted roundings.
pub(super) fn weight_sizes(net: &StarNet, m: &[f64]) -> SplineResult<Vec<Size>> {
    let topo = topology(net)?;
    if m.len() != net.points.len() {
        return invalid("one magnitude per cage point");
    }
    let sizes: Vec<Size> = m
        .iter()
        .map(|&x| Size {
            mag: HPoint {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: x.abs(),
            },
            ops: 0,
        })
        .collect();
    let run = run::<Size>(net, &topo, &sizes)?;
    Ok(run
        .faces
        .iter()
        .flat_map(|f| f.iter().flatten().copied())
        .collect())
}

/// A value with a bound on its distance from the exact one.
#[derive(Clone, Copy)]
struct Est {
    v: f64,
    e: f64,
}

impl Est {
    fn times(self, o: Est) -> Est {
        let v = self.v * o.v;
        Est {
            v,
            e: self.v.abs() * o.e + o.v.abs() * self.e + self.e * o.e + gamma(1) * v.abs(),
        }
    }
    fn minus(self, o: Est) -> Est {
        let v = self.v - o.v;
        Est {
            v,
            e: self.e + o.e + gamma(1) * v.abs(),
        }
    }
}

/// The tangent plane's normal `t1 × t2` at a star point, where a component is certified non-zero
/// (module notes). The running bounds are themselves rounded: they are taken `× (1 + γ_16)`.
fn normal(e: [HPoint; 2], size: [Size; 2], b00: (HPoint, Size)) -> Option<Vec3> {
    let est = |h: HPoint, s: Size| {
        let b = s.bound();
        [
            Est { v: h.x, e: b.x },
            Est { v: h.y, e: b.y },
            Est { v: h.z, e: b.z },
            Est { v: h.w, e: b.w },
        ]
    };
    let [bx, by, bz, bw] = est(b00.0, b00.1);
    let t = |h: HPoint, s: Size| {
        let [x, y, z, w] = est(h, s);
        [
            x.times(bw).minus(bx.times(w)),
            y.times(bw).minus(by.times(w)),
            z.times(bw).minus(bz.times(w)),
        ]
    };
    let [e1, e2] = e;
    let [s1, s2] = size;
    let [ax, ay, az] = t(e1, s1);
    let [cx, cy, cz] = t(e2, s2);
    let n = [
        ay.times(cz).minus(az.times(cy)),
        az.times(cx).minus(ax.times(cz)),
        ax.times(cy).minus(ay.times(cx)),
    ];
    let [nx, ny, nz] = n;
    n.iter()
        .any(|c| c.v.abs() > c.e * (1.0 + gamma(16)))
        .then_some(Vec3::new(nx.v, ny.v, nz.v))
}

/// Bilinear faces for a linear (`[1, 1]`) cage: each square's four corner points, on `[0, 9]²`,
/// C0 and no FP. The net is checked as [`build`] checks it.
pub fn build_linear(net: &StarNet) -> SplineResult<Vec<Tensor>> {
    topology(net)?;
    let mut out = Vec::new();
    for sq in &net.squares {
        let point = |c: usize| -> SplineResult<HPoint> {
            let corner = ring(&sq.corners, c)?;
            let v = net.vertices.get(corner.vertex).ok_or_else(lost)?;
            net.points.get(v.centre).copied().ok_or_else(lost)
        };
        out.push(Tensor {
            degree: [1, 1],
            knots: [vec![0.0, 0.0, 9.0, 9.0], vec![0.0, 0.0, 9.0, 9.0]],
            ctrl: vec![point(0)?, point(1)?, point(3)?, point(2)?],
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------------------------

/// The G1 residual of one spoke: per piece `ℓ` of the edge (`u ∈ [3ℓ, 3ℓ + 3]`), the
/// degree-4 Bernstein coefficients of `∂2 b^k(u, 0) + ∂1 b^(k−1)(0, u) − α^k(u) ∂1 b^k(u, 0)`, in the
/// edge's frame and its `[0, 9]` parameter, with each coefficient's floor.
#[derive(Clone, Debug, PartialEq)]
pub struct SpokeResidual {
    /// The edge (an index into [`StarSurface::edges`]).
    pub edge: usize,
    /// The residual's coefficients, homogeneous.
    pub residual: [[HPoint; 5]; 3],
    /// Their floors: the rounding bound plus Lemma 2's trigonometric term (module notes).
    pub floor: [[HPoint; 5]; 3],
    /// Whether the two faces' copies of the spoke's boundary are the same bits.
    pub shared: bool,
}

impl SpokeResidual {
    /// Whether every coefficient is within its floor.
    pub fn within_floor(&self) -> bool {
        self.residual
            .iter()
            .flatten()
            .zip(self.floor.iter().flatten())
            .all(|(&r, &f)| within(r, f))
    }
}

/// The G1 residual of every edge with a star end whose two faces are both built.
pub fn g1_residual(surface: &StarSurface) -> SplineResult<Vec<SpokeResidual>> {
    let mut out = Vec::new();
    for (ei, e) in surface.edges.iter().enumerate() {
        let [Some(fa), Some(fb)] = e.faces else {
            continue;
        };
        if e.kind == EdgeKind::Regular {
            continue;
        }
        let (Some(a), Some(b)) = (surface.faces.get(fa), surface.faces.get(fb)) else {
            return Err(lost());
        };
        let (vi, i) = e.ends[0];
        let vertex = |v: usize| surface.vertices.get(v).ok_or_else(lost);
        let n = vertex(vi)?.valence;
        let ca = a
            .corners
            .iter()
            .position(|c| c.vertex == vi && c.sector == i)
            .ok_or_else(lost)?;
        let back_sector = wrap((i + n).saturating_sub(1), n);
        let cb = b
            .corners
            .iter()
            .position(|c| c.vertex == vi && c.sector == back_sector)
            .ok_or_else(lost)?;
        let residual = residual_of(&a.net, ca, &b.net, cb, e)?;
        let sizes = residual_of(&a.size, ca, &b.size, cb, e)?;
        let mut floor = sizes.map(|piece| piece.map(Size::bound));
        let trig = |v: usize, l: usize| -> SplineResult<HPoint> {
            let x = vertex(v)?;
            let s = x.star.ok_or_else(lost)?;
            Ok(trig_floor(x.valence, l, s.size))
        };
        let near = trig(vi, i)?;
        if let Some(piece) = floor.first_mut() {
            for f in piece {
                *f += near;
            }
        }
        if e.kind == EdgeKind::BothStar {
            let (wi, j) = e.ends[1];
            let far = trig(wi, j)?;
            if let Some(piece) = floor.last_mut() {
                for f in piece {
                    *f += far;
                }
            }
        }
        let mut shared = true;
        for k in 0..8 {
            let x = a.local(ca, k, 0)?.0;
            let y = b.local(cb, 0, k)?.0;
            shared &=
                [x.x, x.y, x.z, x.w].map(f64::to_bits) == [y.x, y.y, y.z, y.w].map(f64::to_bits);
        }
        out.push(SpokeResidual {
            edge: ei,
            residual,
            floor,
            shared,
        });
    }
    Ok(out)
}

/// Lemma 2's defect bound at spoke `l` of a star point of valence `n` (module notes).
fn trig_floor(n: usize, l: usize, e: [Size; 2]) -> HPoint {
    let lambda0 = 2.0 * circle(n, 1).0;
    let (c, s) = circle(n, l);
    let (cp, sp) = circle(n, l + 1);
    let (cm, sm) = circle(n, (l + n).saturating_sub(1));
    let tau = |a: f64, b: f64, x: f64| {
        let v = a + b - lambda0 * x;
        (v.abs() + gamma(3) * (a.abs() + b.abs() + (lambda0 * x).abs())) * (1.0 + gamma(4))
    };
    let [e1, e2] = e;
    let k = e1.ops.max(e2.ops);
    (e1.mag * tau(cp, cm, c) + e2.mag * tau(sp, sm, s)) * ((1.0 + gamma(2 * k + 6)) / 3.0)
}

/// The residual's coefficients for values or sizes: face `a`'s patch `k` at corner `ca`, face `b`'s
/// patch `k − 1` at corner `cb`.
fn residual_of<T: Lin>(
    a: &[[T; 8]; 8],
    ca: usize,
    b: &[[T; 8]; 8],
    cb: usize,
    e: &StarEdge,
) -> SplineResult<[[T; 5]; 3]> {
    let c = T::comb;
    let mut bnd = [T::default(); 8];
    let mut v = [T::default(); 8];
    let mut w = [T::default(); 8];
    for (k, ((bk, vk), wk)) in bnd
        .iter_mut()
        .zip(v.iter_mut())
        .zip(w.iter_mut())
        .enumerate()
    {
        let b0 = cell(a, ca, k, 0)?;
        *bk = b0;
        *vk = c(&[(1.0, cell(a, ca, k, 1)?), (-1.0, b0)]);
        *wk = c(&[(1.0, cell(b, cb, 1, k)?), (-1.0, cell(b, cb, 0, k)?)]);
    }
    // The 3 × 3 pieces in Bézier form: Greville 3 and 6 are the averages of their neighbours.
    let full = |x: [T; 8]| {
        let [x0, x1, x2, x4, x5, x7, x8, x9] = x;
        [
            x0,
            x1,
            x2,
            c(&[(0.5, x2), (0.5, x4)]),
            x4,
            x5,
            c(&[(0.5, x5), (0.5, x7)]),
            x7,
            x8,
            x9,
        ]
    };
    let (bf, vf, wf) = (full(bnd), full(v), full(w));
    let [l0, l1, l2, l3] = e.lambda;
    let mut out = [[T::default(); 5]; 3];
    for (piece, row) in out.iter_mut().enumerate() {
        let at = |xs: &[T; 10], m: usize| xs.get(3 * piece + m).copied().ok_or_else(lost);
        let s: [T; 4] = [
            c(&[(1.0, at(&vf, 0)?), (1.0, at(&wf, 0)?)]),
            c(&[(1.0, at(&vf, 1)?), (1.0, at(&wf, 1)?)]),
            c(&[(1.0, at(&vf, 2)?), (1.0, at(&wf, 2)?)]),
            c(&[(1.0, at(&vf, 3)?), (1.0, at(&wf, 3)?)]),
        ];
        let u: [T; 3] = [
            c(&[(1.0, at(&bf, 1)?), (-1.0, at(&bf, 0)?)]),
            c(&[(1.0, at(&bf, 2)?), (-1.0, at(&bf, 1)?)]),
            c(&[(1.0, at(&bf, 3)?), (-1.0, at(&bf, 2)?)]),
        ];
        let [u0, u1, u2] = u;
        // α on this piece, in its local parameter: (8) linear; (9) linear, quadratic, constant.
        let product = if e.kind == EdgeKind::OneStar && piece == 1 {
            // α1 = λ1 (1 − t)² + λ2 (1 − t) t + λ3 t², Bernstein (λ1, λ2/2, λ3).
            let (a0, a1, a2) = (l1, l2 / 2.0, l3);
            [
                c(&[(a0, u0)]),
                c(&[(a0 / 2.0, u1), (a1 / 2.0, u0)]),
                c(&[(a0 / 6.0, u2), (4.0 * a1 / 6.0, u1), (a2 / 6.0, u0)]),
                c(&[(a1 / 2.0, u2), (a2 / 2.0, u1)]),
                c(&[(a2, u2)]),
            ]
        } else {
            let (a0, a1) = match (e.kind, piece) {
                (_, 0) => (l0, l1),
                (EdgeKind::OneStar, _) => (l3, l3),
                (_, 1) => (l1, l2),
                _ => (l2, l3),
            };
            elevate([
                c(&[(a0, u0)]),
                c(&[(2.0 * a0 / 3.0, u1), (a1 / 3.0, u0)]),
                c(&[(a0 / 3.0, u2), (2.0 * a1 / 3.0, u1)]),
                c(&[(a1, u2)]),
            ])
        };
        for ((r, x), y) in row.iter_mut().zip(elevate(s)).zip(product) {
            *r = c(&[(1.0, x), (-1.0, y)]);
        }
    }
    Ok(out)
}

/// A cubic's Bernstein coefficients raised to degree 4.
fn elevate<T: Lin>(x: [T; 4]) -> [T; 5] {
    let [x0, x1, x2, x3] = x;
    [
        x0,
        T::comb(&[(0.25, x0), (0.75, x1)]),
        T::comb(&[(0.5, x1), (0.5, x2)]),
        T::comb(&[(0.75, x2), (0.25, x3)]),
        x3,
    ]
}

/// A face's cross derivatives of orders 0, 1, 2 at one side, as splines along the side on
/// [`STAR_KNOTS`] from corner `c` to `c + 1`, each derivative taken into the face per unit of the
/// square (`∂/∂(u/9)`), with sizes. A face of another construction can be compared with one by
/// giving its own jet (the same knots, the same parameter scale).
#[derive(Clone, Debug, PartialEq)]
pub struct Jet {
    /// `coef[r][a]`: order `r`, coefficient `a` along the side.
    pub coef: [[HPoint; 8]; 3],
    /// Their sizes.
    pub size: [[Size; 8]; 3],
}

/// The jet of `face` at its side `side` (0–3). From the end knots' multiplicity 4 and the first
/// interior knot at 3: `∂/∂u = b1 − b0`, `∂²/∂u² = (2/3)(b2 − 2b1 + b0)` on `[0, 9]`, so per unit
/// square `9(b1 − b0)` and `54(b2 − 2b1 + b0)`, the rows counted from the side inwards.
pub fn side_jet(face: &StarFace, side: usize) -> SplineResult<Jet> {
    Ok(Jet {
        coef: jet_of(&face.net, side)?,
        size: jet_of(&face.size, side)?,
    })
}

fn jet_of<T: Lin>(net: &[[T; 8]; 8], c: usize) -> SplineResult<[[T; 8]; 3]> {
    let mut out = [[T::default(); 8]; 3];
    let [o0, o1, o2] = &mut out;
    for (a, ((x0, x1), x2)) in o0
        .iter_mut()
        .zip(o1.iter_mut())
        .zip(o2.iter_mut())
        .enumerate()
    {
        let (r0, r1, r2) = (
            cell(net, c, a, 0)?,
            cell(net, c, a, 1)?,
            cell(net, c, a, 2)?,
        );
        *x0 = r0;
        *x1 = T::comb(&[(9.0, r1), (-9.0, r0)]);
        *x2 = T::comb(&[(54.0, r2), (-108.0, r1), (54.0, r0)]);
    }
    Ok(out)
}

/// The C2 jump between two faces across a shared side: order `r`,
/// `jump[r][a] = a_jet[r][a] − (−1)^r b_jet[r][7 − a]` (the second face runs the side the other
/// way and its inward direction is the first's outward one), with floors.
#[derive(Clone, Debug, PartialEq)]
pub struct C2Jump {
    /// The jumps, homogeneous.
    pub jump: [[HPoint; 8]; 3],
    /// Their rounding floors.
    pub floor: [[HPoint; 8]; 3],
}

impl C2Jump {
    /// Whether every jump is within its floor.
    pub fn within_floor(&self) -> bool {
        self.jump
            .iter()
            .flatten()
            .zip(self.floor.iter().flatten())
            .all(|(&r, &f)| within(r, f))
    }
}

/// The C2 jump between the jets of two faces on one side, each from its own face, the squares
/// being of one width across the side.
pub fn c2_jump(a: &Jet, b: &Jet) -> SplineResult<C2Jump> {
    let sizes = jump_of(&a.size, &b.size)?;
    Ok(C2Jump {
        jump: jump_of(&a.coef, &b.coef)?,
        floor: sizes.map(|row| row.map(Size::bound)),
    })
}

fn jump_of<T: Lin>(a: &[[T; 8]; 3], b: &[[T; 8]; 3]) -> SplineResult<[[T; 8]; 3]> {
    let mut out = [[T::default(); 8]; 3];
    for (r, ((o, x), y)) in out.iter_mut().zip(a).zip(b).enumerate() {
        let sign = if r == 1 { 1.0 } else { -1.0 };
        for (k, slot) in o.iter_mut().enumerate() {
            let p = x.get(k).copied().ok_or_else(lost)?;
            let q = y.get(7usize.saturating_sub(k)).copied().ok_or_else(lost)?;
            *slot = T::comb(&[(1.0, p), (sign, q)]);
        }
    }
    Ok(out)
}

/// The C2 jump across every 3a edge whose two faces are both built (Lemma 1: zero in exact
/// arithmetic), by edge index.
pub fn c2_jumps(surface: &StarSurface) -> SplineResult<Vec<(usize, C2Jump)>> {
    let mut out = Vec::new();
    for (ei, e) in surface.edges.iter().enumerate() {
        let [Some(fa), Some(fb)] = e.faces else {
            continue;
        };
        if e.kind != EdgeKind::Regular {
            continue;
        }
        let jet = |f: usize| -> SplineResult<Jet> {
            let face = surface.faces.get(f).ok_or_else(lost)?;
            let side = face.sides.iter().position(|&s| s == ei).ok_or_else(lost)?;
            side_jet(face, side)
        };
        out.push((ei, c2_jump(&jet(fa)?, &jet(fb)?)?));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
