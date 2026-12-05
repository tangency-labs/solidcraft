//! The setback chamfer's station certified over a span of its edge (not upstream): the feet
//! of [`super::setback_station`] enclosed for every s of a span by Krawczyk's operator over
//! Taylor models in s, the crossing condition decided on those enclosures, the exclusion that
//! makes the root the first crossing from the edge, and the chord's coupled system. Nothing
//! calls these yet; the setback tracer and certificate will.
//!
//! **The tube.** Over the span `[m − δ, m + δ]`, `s = m + δ t`, `t ∈ [−1, 1]`, a foot is the
//! root x of `F(x; s) = [(|S(x) − C(s)|² − d²)/2, (S(x) − C(s)) · C′(s)]`. Its tube is the
//! Rump-form Krawczyk proof of [`super::feet_tm::gn_enclose_tm`] in these unknowns: `p0(t)`
//! a polynomial close to the root (any polynomial is sound; here the cubic through point
//! roots at four Chebyshev nodes), `Y` the inverse of the Jacobian at the middle, and a box R
//! about `p0(t)` whose operator `D + C R` (`D` the range of `−Y F(p0(t), t)`, `C` that of
//! `I − Y F′(p0(t) + R, t)`) lies strictly inside R with `q = |C| < 1`: for every t, F has
//! exactly one root in `p0(t) + R`, and it lies in `p0(t) + D + C R`. The pieces are the
//! crate's one Krawczyk operator's ([`crate::geom::krawczyk`]'s `contraction`,
//! `start_minus_y`, `plus_c_times`) over `feet_tm`'s models (`Ft`), with the faces' partials
//! and the edge's derivatives from [`super::feet_tm::nurbs_partials_tm`] and
//! [`super::feet_tm::curve_derivs_tm`]. Those continue one polynomial piece, so a proof
//! stands only where the whole box the root is unique in lies in the face's piece (past a
//! knot line or domain end on the side its piece is continued to: below) and the span in the
//! edge's: elsewhere nothing is proved. Unlike `gn_enclose_tm`, no interval
//! enclosure of the root at the middle is checked against the tube: which root the tube holds
//! is the exclusion's to prove ([`first_crossing`]), not the tube's. The same tube serves the
//! edge's projection on a support ([`enclose_projection`]) and the chord's five unknowns
//! ([`enclose_chord`]).
//!
//! **The crossing condition** ([`crossing`]) is `(S − C) · C″ − |C′|²` enclosed over the tube:
//! below 0 for every s, the stations' planes do not cross before the tube's root; at or above 0
//! for every s, they cross at every station of the span. It is a statement about the tube's
//! root: it is about the foot where [`first_crossing`] holds for that tube.
//!
//! **The chord leaves its supports** ([`chord_leaves`], the gouge condition): the chord from
//! foot i to foot j leaves support i at its foot on the wedge's side,
//! `σ_i (P_j − P_i) · (S_u × S_v)(u_i, v_i) > 0`, enclosed over both feet's tubes, `σ_i` the
//! wedge's side along the B-spline's `S_u × S_v` (the definition's side along the support's
//! normal, times that normal's sign along `S_u × S_v`). Above 0 for every s it holds over the
//! span; at or below 0 for every s the chord enters the support at every station (the
//! chamfer would gouge it). The setback solver checks it at its stations
//! (`check_chord_leaves_supports`); this proves it between them, where a chord can dip into
//! its support and come back out within one interval.
//!
//! **The first crossing** ([`first_crossing`]). "From the edge" is read as from the edge's
//! projection P(s) on the support, the nearest point near the edge, enclosed by its own tube
//! (the edge lies on the support only within the model's tolerance, so the edge point itself
//! need not be a point of the support). In the support's (u, v), with `a` the parameter along
//! the edge (`S_a · C′` the larger at P) and `b` the one across, a box K runs in b from a
//! strip N holding P to past the foot's tube, on the side the foot lies; the side is proved to
//! be the face's (`S_b · into` of one sign over N). The section of the station's plane is the
//! zero set of `F_2 = (S − C) · C′`. Over K and the span, proved by interval enclosure on
//! cells of K and the span (each cell a box in u, v and s):
//! - **the section is one arc across K:** `∂F_2/∂a` has one sign on every cell, and `F_2` has
//!   opposite signs on K's two a-sides, so for each b exactly one a is on the section, a
//!   continuous function of b (one-sided partials of one sign keep it so across a crease);
//! - **every cell is one of:** holding no point of the section (`0 ∉ F_2`); inside the ball
//!   (`max |S − C|² < d²`, d's least value for an interval d); or, outside N, monotone (the
//!   foot system's `det J` of the one sign it has at the foot's tube). Along the section's
//!   tangent `τ = (−∂F_2/∂v, ∂F_2/∂u)`, `d/dλ (|S − C|²/2) = −det J`, so the distance is
//!   strictly monotone in monotone cells, and `τ`'s b component is `±∂F_2/∂a`, of one sign:
//!   one orientation along the arc.
//!
//! Then along the arc from N (inside the ball) the first point at distance d lies in a
//! monotone cell where the distance grows; past it the distance can only be in monotone cells
//! while it is at least d, where it keeps growing, so it never comes back to d. The foot's
//! tube lies in K on the section, so its root is that first point. This proves more than "no
//! nearer root" (monotone or inside, from N to the foot): it is sufficient, not necessary, and
//! `NotProved` is not "does not fit". The cells are split from a 4 × 8 grid in (a, b), the
//! longest side relative to K's (s included) first. A sub-span of the span that is not proved
//! is halved, each half with its own K built from the tubes' models over it, down to
//! `2^-`[`SUBSPAN_HALVINGS`] of the span; cells and sub-spans share one budget of
//! [`CELL_BUDGET`] cells.
//!
//! **One side of a knot line.** An edge often lies on a knot line of its face or on a domain
//! end (a hemisphere's rim on the ball's equator, a cylinder's end rim). The face is on one
//! side of that line; the support the station reads is the face on that side and, past the
//! line, the face-side polynomial piece continued (as the faces' partials continue the end
//! span past the knots' range). The projection's tube is taken on that piece
//! ([`enclose_projection`]'s `sides`), its root allowed on the line or just past it, and the
//! first-crossing proof reads the continued piece on the line's far side from the foot. The
//! continued piece agrees with the face on the line, so the support is continuous there.
//!
//! Deviations: not the fork's (no counterpart). Every loop has a fixed count (8 tube steps,
//! 200 steps of the radii's iteration as `gn_enclose_tm`, `NEWTON_STEPS` per point root, the
//! cells' budget), no recursion: the cells are a work list.

use super::certificate::{
    curve_derivs_over, knot_cuts, nurbs_partials_over_box, nurbs_partials_over_piece, NurbsCurve,
};
use super::feet_tm::{curve_derivs_tm, nurbs_partials_tm, Ft, FEET_TM_N};
use super::interval::{cmax, round_down, round_up, Ivl};
use super::series::{v_sub, V3};
use super::station::{knot, nurbs_partials, sided_span, solve4, span, Nurbs, Partials};
use crate::error::{Result, SolidError};
use crate::geom::krawczyk::{
    contraction, inverse_of_columns2, inverse_of_columns5, newton, plus_c_times, start_minus_y,
    Linearised,
};
use crate::kernel::Kernel;
use crate::math::det;

const OP: &str = "blend::fillet_section::setback_enclose";

const IZ: Ivl = Ivl::new(0.0, 0.0);

/// The most steps of the tube's Krawczyk test (as `gn_enclose_tm`'s).
const TUBE_STEPS: usize = 8;

/// The most cells the first-crossing proof classifies over one span.
pub const CELL_BUDGET: usize = 1 << 16;

/// A system's Jacobian (rows) over a tube, or `None` where an evaluation proves nothing.
type Jacobian<const N: usize> = Result<Option<[[Ft; N]; N]>>;

/// A two-unknown system's value and columns at a point.
type Point2System = ([f64; 2], [[f64; 2]; 2]);

/// A two-unknown system's value and Jacobian (rows) over models.
type Model2System = ([Ft; 2], [[Ft; 2]; 2]);

/// A system's value and Jacobian over a tube.
type System<const N: usize> = Result<Option<([Ft; N], [[Ft; N]; N])>>;

/// What an enclosure decided about a condition over a span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proof {
    /// Proved to hold at every station of the span.
    Holds,
    /// Proved to fail at every station of the span.
    Fails,
    /// Neither proved: the enclosure decides nothing (a shorter span may).
    NotProved,
}

/// A span of the edge: `s = m + δ t`, `t ∈ [−1, 1]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    /// Its middle m.
    pub m: f64,
    /// Its half length δ, at least 0.
    pub delta: f64,
}

impl Span {
    /// `[m − δ, m + δ]`, rounded outward: it holds every `m + δ t`.
    fn interval(self) -> Ivl {
        Ivl::new(
            round_down(self.m - self.delta),
            round_up(self.m + self.delta),
        )
    }

    fn valid(self) -> bool {
        self.m.is_finite() && self.delta.is_finite() && self.delta >= 0.0
    }
}

/// A point of a support enclosed over a span (a foot, or the edge's projection): its (u, v)
/// and its point as Taylor models in t, the root's box, and the box it is the only root in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootTube {
    /// The (u, v) for every t: `p0(t)` with the operator's remainder.
    pub uv: [Ft; 2],
    /// The point `S(u(t), v(t))`.
    pub point: V3<Ft>,
    /// The (u, v) box holding the root for every t.
    pub uv_box: [Ivl; 2],
    /// The hull over t of the boxes `p0(t) + R`: for each t the root is the only one in its
    /// own box `p0(t) + R` (not in this hull).
    pub unique_box: [Ivl; 2],
    /// The face's polynomial piece `(ku, kv)` the proof stands on.
    pub piece: [usize; 2],
    /// The span the tube was proved over.
    pub span: Span,
    /// The setback it was proved at (a foot's), or `None` (the edge's projection).
    pub setback: Option<Ivl>,
    /// The side of a knot line or domain end the piece was taken on, per parameter: +1 the
    /// piece after it, −1 the piece before it, 0 the one the root's middle lies in. Past that
    /// line, on the other side, the piece is continued polynomially (the support's
    /// continuation there, as the face's own past its domain).
    pub sides: [i32; 2],
}

/// The chord's feet and setback enclosed over a span.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChordTube {
    /// The equal setback d for every t.
    pub d: Ft,
    /// The feet on supports 1 and 2.
    pub feet: [FootTube; 2],
}

// ---- small algebra ----------------------------------------------------------------------

fn dot(a: V3<Ft>, b: V3<Ft>) -> Ft {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn sub(a: V3<Ft>, b: V3<Ft>) -> V3<Ft> {
    V3 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
    }
}

fn cross(a: V3<Ft>, b: V3<Ft>) -> V3<Ft> {
    V3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

fn dot_i(a: V3<Ivl>, b: V3<Ivl>) -> Ivl {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn f64_v(v: V3<f64>) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// `x.hi − x.lo` (not rounded: a cell's size only, never a bound).
fn width(x: Ivl) -> f64 {
    x.hi - x.lo
}

/// A model's range over the t interval `t` (inside `[−1, 1]`): `Σ c_j t^j + rem` in
/// intervals.
fn model_over(m: &Ft, t: Ivl) -> Ivl {
    let mut r = IZ;
    let mut pow = Ivl::from(1.0);
    for (j, &cj) in m.c.iter().enumerate() {
        if j > 0 {
            pow = pow * t;
        }
        r = r + cj * pow;
    }
    r + m.rem
}

fn lift(x: f64) -> Ft {
    Ft::constant(Ivl::from(x))
}

/// The piece a tube is taken on: with `side` 0 the one `x` lies in; with `side` ±1 the piece
/// after (+1) or before (−1) the knot nearest `x` (a domain end included), so the piece and the
/// side recorded agree however far within tolerance `x` lies from that knot.
fn face_side_piece(knots: &[f64], p: usize, n: usize, x: f64, side: i32) -> usize {
    if side == 0 {
        return span(knots, p, n, x);
    }
    let range = p..=n;
    let mut nearest = x;
    let mut best = f64::INFINITY;
    for i in range {
        let kn = knot(knots, i as isize);
        let gap = (kn - x).abs();
        if gap < best {
            best = gap;
            nearest = kn;
        }
    }
    sided_span(knots, p, n, nearest, side)
}

/// Whether `x` lies in the closed knot span `[u_k, u_{k+1}]`, except on the side the piece is
/// continued past (`side` +1: below `u_k`; −1: above `u_{k+1}`).
fn inside_piece(u: &[f64], k: usize, x: Ivl, side: i32) -> bool {
    let (a, b) = (knot(u, k as isize), knot(u, k as isize + 1));
    (side > 0 || a <= x.lo) && (side < 0 || x.hi <= b)
}

/// How far (3D) a definition's stations may lie past its leader's end where the leader's cut
/// (`BSplineCurve::trim`) took off a short end span collapsing to a pole: a rational curve's
/// end within such a span of an interior knot is moved onto the knot when the span's control
/// points all lie within `ZONE_TOL_3D / 10` of its first (`end_span_is_pole`, check test
/// #15), and the span lies in their convex hull, so within that of the end point.
const PAST_LEADER_END: f64 = crate::geom::tol::ZONE_TOL_3D / 10.0;

/// How far (in the leader's parameter) a definition's stations may lie past its leader's end
/// `t` where the leader's cut snapped the end onto a knot: `trim` moves an end onto a knot
/// within `100 · scaled_zero(t)` of it, `100 · EFF_ZERO · (1 + |t|)` (`ScaledZero for f64`).
/// In 3D that is about `1e-10 (1 + |t|) |C′|`, past [`PAST_LEADER_END`] on a long edge (10 m on
/// [0, 1]), so it is measured in the parameter, as the cut measures it.
fn past_leader_knot(t: f64) -> f64 {
    100.0 * crate::math::EFF_ZERO * (1.0 + t.abs())
}

/// Whether `[lo, hi]` lies in the closed knot span `[u_k, u_{k+1}]` of `edge`, to its
/// rounding; the first piece continued below the domain's start and the last above its
/// end as far as the leader's cut can have shortened it: within [`past_leader_knot`] of the
/// end in the parameter, or within [`PAST_LEADER_END`] of the end point.
///
/// # Errors
///
/// A cancel.
fn inside_span(edge: &NurbsCurve, k: usize, lo: f64, hi: f64) -> Result<bool> {
    let u = &edge.u;
    let (a, b) = (knot(u, k as isize), knot(u, k as isize + 1));
    // a span between two of the piece's knots is held by an interval rounded outward, a few
    // ulps past them: on those the piece's polynomial is the edge's continuation (at a knot
    // the edge is continuous), so the proof stands for the piece's own s. Anything more
    // crosses into another piece, except past a domain end, where no piece lies: the
    // certificate's evaluator (`span`, `derivs_over`) continues the end piece there, and a
    // definition's stations lie past its leader's end only as far as the leader's cut
    // shortened it (either snap), so the proof is taken that far and no farther
    let slack = |x: f64| 8.0 * f64::EPSILON * x.abs().max(1.0);
    let reaches = |end: f64, past: f64| -> Result<bool> {
        if (past - end).abs() <= past_leader_knot(end) {
            return Ok(true);
        }
        let (Some(e), Some(q)) = (edge_at(edge, end)?, edge_at(edge, past)?) else {
            return Ok(false);
        };
        Ok(dot3(sub3(q[0], e[0]), sub3(q[0], e[0])).sqrt() <= PAST_LEADER_END)
    };
    let below = a - slack(a) <= lo || (k == edge.p && reaches(a, lo)?);
    let above = hi <= b + slack(b) || (k + 1 >= edge.n && reaches(b, hi)?);
    Ok(below && above)
}

/// A failed evaluation proves nothing (`Ok(None)`); a cancel ends the operation.
fn proved<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e @ SolidError::Cancelled { .. }) => Err(e),
        Err(_) => Ok(None),
    }
}

// ---- point evaluations (the polynomial p0 only: they prove nothing) ---------------------

/// The edge's `C, C′, C″` at s, as numbers.
fn edge_at(edge: &NurbsCurve, s: f64) -> Result<Option<[[f64; 3]; 3]>> {
    let Some(d) = proved(curve_derivs_over(edge, Ivl::from(s), 2, None))? else {
        return Ok(None);
    };
    let mid = |v: Option<&V3<Ivl>>| v.map(|v| [v.x.mid(), v.y.mid(), v.z.mid()]);
    let (Some(c0), Some(c1), Some(c2)) = (mid(d.first()), mid(d.get(1)), mid(d.get(2))) else {
        return Ok(None);
    };
    let all = [c0, c1, c2];
    Ok(all.iter().flatten().all(|x| x.is_finite()).then_some(all))
}

/// The face's partials at `x`, on the piece it lies in.
fn face_at(face: &Nurbs, x: [f64; 2], lk: usize) -> Partials<f64> {
    let ku = span(&face.u, face.p, face.nu, x[0]);
    let kv = span(&face.v, face.q, face.nv, x[1]);
    nurbs_partials::<f64>(face, ku, kv, x[0], x[1], lk)
}

/// The foot system at `x` for the edge `c` at setback d: its value and columns.
fn foot_point(face: &Nurbs, c: &[[f64; 3]; 3], d: f64, x: [f64; 2]) -> Point2System {
    let p = face_at(face, x, 1);
    let (s, su, sv) = (f64_v(p.at(0, 0)), f64_v(p.at(1, 0)), f64_v(p.at(0, 1)));
    let g = sub3(s, c[0]);
    let f = [0.5 * (dot3(g, g) - d * d), dot3(g, c[1])];
    let columns = [[dot3(g, su), dot3(su, c[1])], [dot3(g, sv), dot3(sv, c[1])]];
    (f, columns)
}

/// The projection system at `x` (`(S − C) · S_u = (S − C) · S_v = 0`): value and columns.
fn projection_point(face: &Nurbs, c: &[[f64; 3]; 3], x: [f64; 2]) -> Point2System {
    let p = face_at(face, x, 2);
    let (s, su, sv) = (f64_v(p.at(0, 0)), f64_v(p.at(1, 0)), f64_v(p.at(0, 1)));
    let (suu, suv, svv) = (f64_v(p.at(2, 0)), f64_v(p.at(1, 1)), f64_v(p.at(0, 2)));
    let g = sub3(s, c[0]);
    let f = [dot3(g, su), dot3(g, sv)];
    let a = dot3(su, su) + dot3(g, suu);
    let b = dot3(su, sv) + dot3(g, suv);
    let e = dot3(sv, sv) + dot3(g, svv);
    (f, [[a, b], [b, e]])
}

/// The four Chebyshev nodes in t.
fn nodes() -> [f64; FEET_TM_N] {
    core::array::from_fn(|i| {
        det::cos((2 * i + 1) as f64 * crate::math::PI / (2 * FEET_TM_N) as f64)
    })
}

/// `p0(t)`: the cubic in t through the roots `root(s_i, start)` at the Chebyshev nodes, each
/// continued from the last; constant where δ is 0. `None` where a root is not found.
fn chebyshev<const N: usize>(
    at: Span,
    start: [f64; N],
    root: &dyn Fn(f64, [f64; N]) -> Result<Option<[f64; N]>>,
) -> Result<Option<[Ft; N]>> {
    if at.delta == 0.0 {
        let Some(x) = root(at.m, start)? else {
            return Ok(None);
        };
        return Ok(Some(x.map(lift)));
    }
    let ts = nodes();
    let mut values = [[0.0_f64; FEET_TM_N]; N];
    let mut last = start;
    for (i, &t) in ts.iter().enumerate() {
        let Some(x) = root(at.m + at.delta * t, last)? else {
            return Ok(None);
        };
        for (vj, &xj) in values.iter_mut().zip(&x) {
            if let Some(v) = vj.get_mut(i) {
                *v = xj;
            }
        }
        last = x;
    }
    // the monomial coefficients: V c = x, V[i][j] = t_i^j
    let vander: [[f64; FEET_TM_N]; FEET_TM_N] = core::array::from_fn(|i| {
        core::array::from_fn(|j| ts.get(i).map_or(f64::NAN, |t| det::powi(*t, j as i32)))
    });
    let mut out = [lift(0.0); N];
    for (o, v) in out.iter_mut().zip(&values) {
        let Some(c) = proved(solve4(&vander, v))? else {
            return Ok(None);
        };
        if !c.iter().all(|x| x.is_finite()) {
            return Ok(None);
        }
        *o = Ft::from_points(&c);
    }
    Ok(Some(out))
}

// ---- models -------------------------------------------------------------------------------

/// The edge's derivatives over the span as models, with its piece; `None` where the span is
/// not inside one piece of the edge or an evaluation proves nothing.
fn edge_models(edge: &NurbsCurve, at: Span) -> Result<Option<[V3<Ft>; 3]>> {
    let piece = span(&edge.u, edge.p, edge.n, at.m);
    let s = at.interval();
    if !inside_span(edge, piece, s.lo, s.hi)? {
        return Ok(None);
    }
    let Some(d) = proved(curve_derivs_tm(edge, at.m, at.delta, 2, piece))? else {
        return Ok(None);
    };
    let (Some(&c0), Some(&c1), Some(&c2)) = (d.first(), d.get(1), d.get(2)) else {
        return Ok(None);
    };
    Ok(Some([c0, c1, c2]))
}

/// The face's partials to order `lk` at the models `(u, v)` on the piece `(ku, kv)`.
fn face_models(
    face: &Nurbs,
    piece: [usize; 2],
    uv: [Ft; 2],
    lk: usize,
) -> Result<Option<Partials<Ft>>> {
    let [ku, kv] = piece;
    let [u, v] = uv;
    proved(nurbs_partials_tm(face, ku, kv, u, v, lk))
}

/// The foot system's value and Jacobian (rows) at the partials `p` and the edge `c`, the
/// setback `dd` a model.
fn foot_system(p: &Partials<Ft>, c: &[V3<Ft>; 3], dd: Ft) -> ([Ft; 2], [[Ft; 2]; 2]) {
    let [c0, c1, _] = *c;
    let g = sub(p.at(0, 0), c0);
    let (su, sv) = (p.at(1, 0), p.at(0, 1));
    let f = [(dot(g, g) - dd * dd).scale(Ivl::from(0.5)), dot(g, c1)];
    let j = [[dot(g, su), dot(g, sv)], [dot(su, c1), dot(sv, c1)]];
    (f, j)
}

/// The projection system's value and Jacobian (rows).
fn projection_system(p: &Partials<Ft>, c: &[V3<Ft>; 3]) -> ([Ft; 2], [[Ft; 2]; 2]) {
    let g = sub(p.at(0, 0), c[0]);
    let (su, sv) = (p.at(1, 0), p.at(0, 1));
    let f = [dot(g, su), dot(g, sv)];
    let a = dot(su, su) + dot(g, p.at(2, 0));
    let b = dot(su, sv) + dot(g, p.at(1, 1));
    let e = dot(sv, sv) + dot(g, p.at(0, 2));
    (f, [[a, b], [b, e]])
}

/// The Rump-form tube of `N` unknowns about the polynomial `p0` with the preconditioner `y`
/// (module docs): `g0` the system at `p0` (models in t), `jac` its Jacobian over a tube.
/// The root's models (`p0` with the operator's remainder) and the radii R of the box it is
/// the only root in, or `None` where nothing is proved.
fn tube<const N: usize>(
    p0: [Ft; N],
    y: &[[f64; N]; N],
    g0: &[Ft; N],
    jac: &mut dyn FnMut(&[Ft; N]) -> Jacobian<N>,
) -> Result<Option<([Ft; N], [f64; N])>> {
    let dr = start_minus_y([Ft::constant(IZ); N], y, g0).map(|d| d.range());
    let next_radii = |cr: &[[Ivl; N]; N], q: f64| -> Option<[f64; N]> {
        let contracts = q < 1.0;
        if !contracts {
            return None;
        }
        // K's radii are at most d + |C| w: w = (I - |C|)^-1 d holds them; a half more
        let d = dr.map(Ivl::mag);
        let mut w = d;
        for _ in 0..200 {
            let mut wn = [0.0_f64; N];
            for ((wni, &di), ci) in wn.iter_mut().zip(&d).zip(cr) {
                *wni = di;
                for (cij, &wj) in ci.iter().zip(&w) {
                    *wni += cij.mag() * wj;
                }
            }
            w = wn;
        }
        let mut rr = [0.0_f64; N];
        for ((ri, &wi), pc) in rr.iter_mut().zip(&w).zip(&p0) {
            let m0 = pc.c.first().map_or(f64::NAN, |c| c.mid());
            *ri = 1.5 * wi + 1.0e-13 * (1.0 + m0.abs());
        }
        rr.iter().all(|x| x.is_finite()).then_some(rr)
    };
    let Some(j0) = jac(&p0)? else {
        return Ok(None);
    };
    let (c0, q0) = contraction(y, &j0);
    let Some(mut rr) = next_radii(&c0.map(|row| row.map(|c| c.range())), q0) else {
        return Ok(None);
    };
    for _ in 0..TUBE_STEPS {
        let mut box_t = p0;
        for (tc, &ri) in box_t.iter_mut().zip(&rr) {
            *tc = tc.with_rem(Ivl::new(-ri, ri));
        }
        let Some(j) = jac(&box_t)? else {
            return Ok(None);
        };
        let (cm, q) = contraction(y, &j);
        let contracts = q < 1.0;
        if !contracts {
            return Ok(None);
        }
        let cr = cm.map(|row| row.map(|c| c.range()));
        let kk = plus_c_times(dr, &cr, &rr.map(|r| Ivl::new(-r, r)));
        let inside = kk.iter().zip(&rr).all(|(v, &ri)| v.lo > -ri && v.hi < ri);
        if inside {
            let mut x = p0;
            for ((xc, &ki), &ri) in x.iter_mut().zip(&kk).zip(&rr) {
                let lo = cmax(ki.lo, -ri);
                let hi = if ki.hi < ri { ki.hi } else { ri };
                *xc = xc.with_rem(Ivl::new(lo, hi));
            }
            return Ok(Some((x, rr)));
        }
        let Some(next) = next_radii(&cr, q) else {
            return Ok(None);
        };
        for (ri, &ni) in rr.iter_mut().zip(&next) {
            *ri = cmax(*ri, ni);
        }
    }
    Ok(None)
}

/// The tube's result as a [`FootTube`], refused (`None`) unless the box the root is unique in
/// lies in the face's piece.
fn foot_tube(
    face: &Nurbs,
    piece: [usize; 2],
    x: [Ft; 2],
    rr: [f64; 2],
    p0: [Ft; 2],
    proved_at: (Span, Option<Ivl>),
    sides: [i32; 2],
) -> Result<Option<FootTube>> {
    let unique_box: [Ivl; 2] = core::array::from_fn(|i| {
        let p = p0.get(i).map_or_else(Ivl::whole, Ft::range);
        let r = rr.get(i).copied().unwrap_or(f64::INFINITY);
        p + Ivl::new(-r, r)
    });
    // inside the piece, or past its boundary only on the side it is continued to
    let [bu, bv] = unique_box;
    let [su, sv] = sides;
    if !(inside_piece(&face.u, piece[0], bu, su) && inside_piece(&face.v, piece[1], bv, sv)) {
        return Ok(None);
    }
    let Some(p) = face_models(face, piece, x, 0)? else {
        return Ok(None);
    };
    Ok(Some(FootTube {
        uv: x,
        point: p.at(0, 0),
        uv_box: x.map(|m| m.range()),
        unique_box,
        piece,
        span: proved_at.0,
        setback: proved_at.1,
        sides,
    }))
}

/// A two-unknown tube on `face` from the point roots `root` (from `x_m` at the middle), the
/// system `system` over models: its preconditioner from `columns` at the middle's root.
fn tube2(
    face: &Nurbs,
    at: Span,
    x_m: [f64; 2],
    root: &dyn Fn(f64, [f64; 2]) -> Result<Option<[f64; 2]>>,
    columns: &dyn Fn([f64; 2]) -> Result<Option<[[f64; 2]; 2]>>,
    system: &dyn Fn(&Partials<Ft>) -> Model2System,
    lk: usize,
    setback: Option<Ivl>,
    sides: [i32; 2],
) -> Result<Option<FootTube>> {
    let Some(mid) = root(at.m, x_m)? else {
        return Ok(None);
    };
    let Some(cols) = columns(mid)? else {
        return Ok(None);
    };
    let Some(y) = inverse_of_columns2(&cols) else {
        return Ok(None);
    };
    let Some(p0) = chebyshev(at, mid, root)? else {
        return Ok(None);
    };
    let piece = [
        face_side_piece(&face.u, face.p, face.nu, mid[0], sides[0]),
        face_side_piece(&face.v, face.q, face.nv, mid[1], sides[1]),
    ];
    let Some(pz) = face_models(face, piece, p0, lk)? else {
        return Ok(None);
    };
    let (g0, _) = system(&pz);
    let mut jac = |x: &[Ft; 2]| -> Jacobian<2> {
        Ok(face_models(face, piece, *x, lk)?.map(|p| system(&p).1))
    };
    let Some((x, rr)) = tube(p0, &y, &g0, &mut jac)? else {
        return Ok(None);
    };
    foot_tube(face, piece, x, rr, p0, (at, setback), sides)
}

/// The foot at setback `d` on `face` over the span `at`, enclosed (module docs), its point
/// roots continued from `x_m` (near the foot at the middle, as
/// [`super::setback_station::setback_foot`] finds it). `None` where nothing is proved: a
/// point root is not found, the tube does not contract, or it or the span leaves the pieces
/// its models continue.
///
/// # Errors
///
/// A cancel.
pub fn enclose_foot(
    k: &Kernel,
    face: &Nurbs,
    edge: &NurbsCurve,
    d: f64,
    at: Span,
    x_m: [f64; 2],
) -> Result<Option<FootTube>> {
    enclose_foot_sided(k, face, edge, d, at, x_m, [0, 0])
}

/// [`enclose_foot`] with the side of a knot line or domain end of `face` its piece is taken
/// on, per parameter ([`FootTube::sides`]): a foot that runs onto a line at a span's end
/// (a station where it crosses one, or the face's edge) on the piece it comes from,
/// continued past it.
///
/// # Errors
///
/// A cancel.
pub fn enclose_foot_sided(
    k: &Kernel,
    face: &Nurbs,
    edge: &NurbsCurve,
    d: f64,
    at: Span,
    x_m: [f64; 2],
    sides: [i32; 2],
) -> Result<Option<FootTube>> {
    k.check_cancelled(OP)?;
    if !(d.is_finite() && d > 0.0 && at.valid()) {
        return Ok(None);
    }
    let Some(cm) = edge_models(edge, at)? else {
        return Ok(None);
    };
    let root = |s: f64, start: [f64; 2]| -> Result<Option<[f64; 2]>> {
        let Some(c) = edge_at(edge, s)? else {
            return Ok(None);
        };
        newton(
            start,
            &|x| Ok(Some(foot_point(face, &c, d, x))),
            &inverse_of_columns2,
        )
    };
    let columns = |x: [f64; 2]| -> Result<Option<[[f64; 2]; 2]>> {
        let Some(c) = edge_at(edge, at.m)? else {
            return Ok(None);
        };
        Ok(Some(foot_point(face, &c, d, x).1))
    };
    let dd = lift(d);
    let system = |p: &Partials<Ft>| foot_system(p, &cm, dd);
    tube2(
        face,
        at,
        x_m,
        &root,
        &columns,
        &system,
        1,
        Some(Ivl::from(d)),
        sides,
    )
}

/// The edge's projection P(s) on `face` over the span `at` (`(S − C) · S_u = (S − C) · S_v =
/// 0`), enclosed as a foot is, from `x_m` near it at the middle (the edge's (u, v) on the
/// support). `sides` names, per parameter, the side of a knot line or domain end the edge
/// lies on that the face is on (+1 after it, −1 before it, 0 none): the piece is taken on that
/// side and continued polynomially past the line, so the root may lie on the line or just
/// past it. `None` where nothing is proved.
///
/// # Errors
///
/// A cancel.
pub fn enclose_projection(
    k: &Kernel,
    face: &Nurbs,
    edge: &NurbsCurve,
    at: Span,
    x_m: [f64; 2],
    sides: [i32; 2],
) -> Result<Option<FootTube>> {
    k.check_cancelled(OP)?;
    if !at.valid() {
        return Ok(None);
    }
    let Some(cm) = edge_models(edge, at)? else {
        return Ok(None);
    };
    let root = |s: f64, start: [f64; 2]| -> Result<Option<[f64; 2]>> {
        let Some(c) = edge_at(edge, s)? else {
            return Ok(None);
        };
        newton(
            start,
            &|x| Ok(Some(projection_point(face, &c, x))),
            &inverse_of_columns2,
        )
    };
    let columns = |x: [f64; 2]| -> Result<Option<[[f64; 2]; 2]>> {
        let Some(c) = edge_at(edge, at.m)? else {
            return Ok(None);
        };
        Ok(Some(projection_point(face, &c, x).1))
    };
    let system = |p: &Partials<Ft>| projection_system(p, &cm);
    tube2(face, at, x_m, &root, &columns, &system, 2, None, sides)
}

/// Whether the stations' planes stay clear of the tube's root over the span (module docs):
/// the range of `(S − C) · C″ − |C′|²` over the tube. It is about the foot where
/// [`first_crossing`] holds for the same tube.
///
/// # Errors
///
/// A cancel.
pub fn crossing(k: &Kernel, edge: &NurbsCurve, foot: &FootTube, at: Span) -> Result<Proof> {
    k.check_cancelled(OP)?;
    if !(at.valid() && foot.span == at) {
        return Ok(Proof::NotProved);
    }
    let Some([c0, c1, c2]) = edge_models(edge, at)? else {
        return Ok(Proof::NotProved);
    };
    let g = sub(foot.point, c0);
    let e = (dot(g, c2) - dot(c1, c1)).range();
    Ok(if e.hi < 0.0 {
        Proof::Holds
    } else if e.lo >= 0.0 {
        Proof::Fails
    } else {
        Proof::NotProved
    })
}

/// Whether the chord from `foot` (on `face`) to `other`, the other support's foot, leaves
/// `face` on the wedge's side over the span (module docs): the range over the tubes of
/// `side (P_j − P_i) · (S_u × S_v)(u_i, v_i)`, `side` (±1) the wedge's side along the
/// B-spline's `S_u × S_v`. Above 0 for every s, the chord leaves the support at its foot into
/// the wedge: `Holds`. `Fails` where it enters the support at some station of the span (the
/// chamfer would gouge it there): at or below 0 for every s, or, where the range holds 0, at
/// the span's middle or either end, each enclosed at its one t. A chord that dips into the
/// support between two stations that pass changes sign twice, and a span holding a sign
/// change is never decided by its range; its middle is, once the halving lands a span's middle
/// in the dip. `S_u × S_v` is not normalised: only its sign along the chord matters, and where
/// it vanishes (a pole) the range holds 0 and nothing is proved.
///
/// # Errors
///
/// A cancel.
pub fn chord_leaves(
    k: &Kernel,
    face: &Nurbs,
    foot: &FootTube,
    other: &FootTube,
    side: f64,
    at: Span,
) -> Result<Proof> {
    k.check_cancelled(OP)?;
    let sided = side == 1.0 || side == -1.0;
    if !(at.valid() && sided && foot.span == at && other.span == at) {
        return Ok(Proof::NotProved);
    }
    let Some(p) = face_models(face, foot.piece, foot.uv, 1)? else {
        return Ok(Proof::NotProved);
    };
    let normal = cross(p.at(1, 0), p.at(0, 1));
    let model = dot(sub(other.point, foot.point), normal).scale(Ivl::from(side));
    let g = model.range();
    Ok(if g.lo > 0.0 {
        Proof::Holds
    } else if g.hi <= 0.0 || [-1.0, 0.0, 1.0].iter().any(|&t| model.at(t).hi <= 0.0) {
        Proof::Fails
    } else {
        Proof::NotProved
    })
}

/// The wedge's side of `face` along its B-spline's `S_u × S_v` at `x`: `side`, the side
/// along `support`'s own normal (the definition's), times the sign that normal makes with
/// `S_u × S_v` there. `None` where either is not defined or they are not within 60 degrees of
/// parallel or antiparallel (near a pole: nothing is read there).
///
/// # Errors
///
/// A cancel.
fn wedge_side(
    k: &Kernel,
    support: &crate::surface::surface::Surface,
    face: &Nurbs,
    x: [f64; 2],
    side: f64,
) -> Result<Option<f64>> {
    use crate::nurbs::knots::Side;
    let Some(n) = proved(support.evaluate_normal(
        k,
        crate::math::Point2::new(x[0], x[1]),
        Side::Left,
        Side::Left,
    ))?
    else {
        return Ok(None);
    };
    let n = [n.x, n.y, n.z];
    let p = face_at(face, x, 1);
    let nn = cross3(f64_v(p.at(1, 0)), f64_v(p.at(0, 1)));
    let lengths = dot3(n, n).sqrt() * dot3(nn, nn).sqrt();
    let c = dot3(n, nn);
    let regular = lengths.is_finite() && lengths > 0.0 && c.abs() > 0.5 * lengths;
    let sided = side == 1.0 || side == -1.0;
    Ok((regular && sided).then(|| side * c.signum()))
}

// ---- the first crossing ------------------------------------------------------------------

/// A cell of the first-crossing proof: `[u, v, s]` intervals.
type Cell = [Ivl; 3];

/// What the first-crossing proof reads over a cell.
struct CellValues {
    /// `F_2 = (S − C) · C′`.
    f2: Ivl,
    /// `∂F_2/∂a`.
    f2a: Ivl,
    /// `|S − C|²`.
    dist2: Ivl,
    /// The foot system's `det J`.
    det: Ivl,
    /// `S_b`.
    sb: V3<Ivl>,
}

/// The support past the edge's knot line or domain end, as the proof reads it: on the far
/// side of the line `b = kappa` (away from the face), the face-side piece `piece` continued
/// polynomially; on the face side, the face itself.
#[derive(Debug, Clone, Copy)]
struct Continued {
    /// The face-side piece `(ku, kv)`.
    piece: [usize; 2],
    /// The line's b.
    kappa: f64,
    /// Whether the far side is below the line (the face above it).
    far_below: bool,
}

/// A face closed along a parameter (#13710): that parameter's range `[lo, hi]`, its first and
/// last control rows one ([`crate::eval::uv::closed`]), so past one end the face is its other
/// end's piece, a period on.
#[derive(Debug, Clone, Copy)]
struct Seam {
    lo: f64,
    hi: f64,
}

/// The face's seams along u and v (`None` where it does not close on itself there).
fn seams(face: &Nurbs) -> [Option<Seam>; 2] {
    // the net's (u, v) point at `i nv + j`: as `uv::closed` reads it, v first
    let ctrl: Vec<[f64; 4]> = face
        .pw
        .chunks_exact(4)
        .map(|c| match c {
            [x, y, z, w] => [*x, *y, *z, *w],
            _ => [f64::NAN; 4],
        })
        .collect();
    let [closed_v, closed_u] = crate::eval::uv::closed(
        [face.q, face.p],
        &[face.v.clone(), face.u.clone()],
        [face.nv, face.nu],
        &ctrl,
    );
    let seam = |closed: bool, u: &[f64], p: usize, n: usize| {
        closed.then(|| Seam {
            lo: knot(u, p as isize),
            hi: knot(u, n as isize),
        })
    };
    [
        seam(closed_u, &face.u, face.p, face.nu),
        seam(closed_v, &face.v, face.q, face.nv),
    ]
}

/// The parts of `x` on the face's range along a closed parameter: the part inside as it is,
/// the parts past either end a period on (outward-rounded, cut back to the range); `None`
/// for a range past more than one period.
fn round_the_seam(x: Ivl, seam: Seam) -> Option<Vec<Ivl>> {
    let Seam { lo, hi } = seam;
    let period = Ivl::from(hi) - Ivl::from(lo);
    if !(x.lo >= lo - period.lo && x.hi <= hi + period.lo && period.lo > 0.0) {
        return None;
    }
    let mut parts = Vec::new();
    if x.lo < lo {
        let shifted = Ivl::new(x.lo, x.hi.min(lo)) + period;
        parts.push(Ivl::new(shifted.lo.max(lo), shifted.hi.min(hi)));
    }
    if x.hi >= lo && x.lo <= hi {
        parts.push(Ivl::new(x.lo.max(lo), x.hi.min(hi)));
    }
    if x.hi > hi {
        let shifted = Ivl::new(x.lo.max(hi), x.hi) - period;
        parts.push(Ivl::new(shifted.lo.max(lo), shifted.hi.min(hi)));
    }
    Some(parts.into_iter().filter(|p| p.lo <= p.hi).collect())
}

/// `x` read on the face's range along a closed parameter (#13710): a period on past either
/// end of `seam`, as [`round_the_seam`] reads a box; as it is where the face does not close
/// there (`None`) or `x` is on the range.
/// With it, which period `x` was read from: +1 past the range's end, -1 before its start, 0 on
/// it.
fn on_the_seam_range(x: f64, seam: Option<Seam>) -> (f64, i32) {
    let Some(sm) = seam else {
        return (x, 0);
    };
    let period = if x > sm.hi {
        1
    } else if x < sm.lo {
        -1
    } else {
        0
    };
    // (round_the_seam's own reading, of the point)
    let read = round_the_seam(Ivl::from(x), sm)
        .and_then(|parts| parts.first().map(|p| p.mid()))
        .unwrap_or(x);
    (read, period)
}

/// `tube` moved by the period of `seam` in parameter `i` (`sign` +1 up, -1 down), rounded
/// outward: the same roots read a period on, where the face closes on itself.
fn shifted_a_period(tube: &FootTube, i: usize, seam: Seam, sign: f64) -> FootTube {
    let period = (Ivl::from(seam.hi) - Ivl::from(seam.lo)) * Ivl::from(sign);
    let mut out = *tube;
    if let Some(x) = out.uv.get_mut(i) {
        *x = *x + Ft::constant(period);
    }
    for b in [&mut out.uv_box, &mut out.unique_box] {
        if let Some(x) = b.get_mut(i) {
            *x = *x + period;
        }
    }
    out
}

/// The partials over a cell's (u, v) box, on the support the proof reads (`cont`); along a
/// closed a (`seam`, a face closed round the edge's direction: a whole rim's), the box's
/// parts past the face's range read the face round its seam.
fn support_partials(
    face: &Nurbs,
    box_uv: [Ivl; 2],
    ib: usize,
    cont: Option<Continued>,
    seam: Option<Seam>,
) -> Result<Option<Vec<Partials<Ivl>>>> {
    let Some(seam) = seam else {
        return support_partials_on(face, box_uv, ib, cont);
    };
    let ia = 1 - ib;
    let a = box_uv.get(ia).copied().unwrap_or_else(Ivl::whole);
    let Some(parts) = round_the_seam(a, seam) else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for part in parts {
        let mut b = box_uv;
        if let Some(x) = b.get_mut(ia) {
            *x = part;
        }
        let Some(p) = support_partials_on(face, b, ib, cont)? else {
            return Ok(None);
        };
        out.extend(p);
    }
    Ok((!out.is_empty()).then_some(out))
}

/// [`support_partials`] on a box within the face's range along a.
fn support_partials_on(
    face: &Nurbs,
    box_uv: [Ivl; 2],
    ib: usize,
    cont: Option<Continued>,
) -> Result<Option<Vec<Partials<Ivl>>>> {
    let [u, v] = box_uv;
    let whole = |b: [Ivl; 2]| -> Result<Option<Partials<Ivl>>> {
        let [u, v] = b;
        proved(nurbs_partials_over_box(face, u.lo, u.hi, v.lo, v.hi, 1, 0))
    };
    let Some(c) = cont else {
        return Ok(whole([u, v])?.map(|p| vec![p]));
    };
    let b = if ib == 0 { u } else { v };
    let with_b = |nb: Ivl| if ib == 0 { [nb, v] } else { [u, nb] };
    let (far, near) = if c.far_below {
        (
            (b.lo < c.kappa).then(|| Ivl::new(b.lo, b.hi.min(c.kappa))),
            (b.hi > c.kappa).then(|| Ivl::new(b.lo.max(c.kappa), b.hi)),
        )
    } else {
        (
            (b.hi > c.kappa).then(|| Ivl::new(b.lo.max(c.kappa), b.hi)),
            (b.lo < c.kappa).then(|| Ivl::new(b.lo, b.hi.min(c.kappa))),
        )
    };
    let mut out = Vec::new();
    if let Some(fb) = far {
        // each of the face's pieces in a, its face-side piece in b continued: the support is
        // continuous along the line, as the face is
        let a = if ib == 0 { v } else { u };
        let (knots, deg, count) = if ib == 0 {
            (&face.v, face.q, face.nv)
        } else {
            (&face.u, face.p, face.nu)
        };
        let Some(parts) = proved(knot_cuts(knots, deg, count, a.lo, a.hi, 0))? else {
            return Ok(None);
        };
        for (lo, hi, ka) in parts {
            let (piece, [fu, fv]) = if ib == 0 {
                ([c.piece[0], ka], [fb, Ivl::new(lo, hi)])
            } else {
                ([ka, c.piece[1]], [Ivl::new(lo, hi), fb])
            };
            let [ku, kv] = piece;
            let Some(p) = proved(nurbs_partials_over_piece(
                face, ku, kv, fu.lo, fu.hi, fv.lo, fv.hi, 1,
            ))?
            else {
                return Ok(None);
            };
            out.push(p);
        }
    }
    if let Some(nb) = near {
        let Some(p) = whole(with_b(nb))? else {
            return Ok(None);
        };
        out.push(p);
    }
    Ok((!out.is_empty()).then_some(out))
}

/// The cell's values on the support the proof reads; `None` where the face or the edge
/// cannot be enclosed there (past its knots).
fn cell_values(
    face: &Nurbs,
    edge: &NurbsCurve,
    cell: &Cell,
    a_is_u: bool,
    cont: Option<Continued>,
    seam: Option<Seam>,
) -> Result<Option<CellValues>> {
    let [u, v, s] = *cell;
    let Some(cd) = proved(curve_derivs_over(edge, s, 1, None))? else {
        return Ok(None);
    };
    let (Some(&c0), Some(&c1)) = (cd.first(), cd.get(1)) else {
        return Ok(None);
    };
    let ib = usize::from(a_is_u);
    let Some(parts) = support_partials(face, [u, v], ib, cont, seam)? else {
        return Ok(None);
    };
    let mut out: Option<CellValues> = None;
    for p in &parts {
        let g = v_sub(p.at(0, 0), c0);
        let (su, sv) = (p.at(1, 0), p.at(0, 1));
        let (sa, sb) = if a_is_u { (su, sv) } else { (sv, su) };
        let (gu, gv, uc, vc) = (dot_i(g, su), dot_i(g, sv), dot_i(su, c1), dot_i(sv, c1));
        let here = CellValues {
            f2: dot_i(g, c1),
            f2a: dot_i(sa, c1),
            dist2: dot_i(g, g),
            det: gu * vc - gv * uc,
            sb,
        };
        out = Some(match out {
            None => here,
            Some(o) => CellValues {
                f2: o.f2.hull(here.f2),
                f2a: o.f2a.hull(here.f2a),
                dist2: o.dist2.hull(here.dist2),
                det: o.det.hull(here.det),
                sb: V3 {
                    x: o.sb.x.hull(here.sb.x),
                    y: o.sb.y.hull(here.sb.y),
                    z: o.sb.z.hull(here.sb.z),
                },
            },
        });
    }
    Ok(out)
}

/// Whether `x` is of the strict sign `sign`.
fn of_sign(x: Ivl, sign: f64) -> bool {
    if sign > 0.0 {
        x.lo > 0.0
    } else {
        x.hi < 0.0
    }
}

/// The strict sign of `x`, or `None` where it holds 0 (or is not a number).
fn sign_of(x: Ivl) -> Option<f64> {
    if x.lo > 0.0 {
        Some(1.0)
    } else if x.hi < 0.0 {
        Some(-1.0)
    } else {
        None
    }
}

/// A cell split in two along its longest side relative to `scale` (the whole box's widths),
/// or `None` where every side is below `1e-9` of its scale.
fn halves(cell: &Cell, scale: &[f64; 3]) -> Option<[Cell; 2]> {
    let mut best = (0.0_f64, 0usize);
    for (i, (c, &sc)) in cell.iter().zip(scale).enumerate() {
        let rel = width(*c) / sc;
        if rel > best.0 {
            best = (rel, i);
        }
    }
    let (rel, i) = best;
    let splittable = rel >= 1e-9;
    if !splittable {
        return None;
    }
    let side = *cell.get(i)?;
    let m = 0.5 * (side.lo + side.hi);
    let (mut a, mut b) = (*cell, *cell);
    *a.get_mut(i)? = Ivl::new(side.lo, m);
    *b.get_mut(i)? = Ivl::new(m, side.hi);
    Some([a, b])
}

/// Proves `holds` on every cell of `start`'s grid, splitting a cell that fails, within the
/// budget `spent` counts against. `false` where a cell fails at the smallest size or the
/// budget is spent.
fn every_cell(
    k: &Kernel,
    start: Vec<Cell>,
    scale: &[f64; 3],
    spent: &mut usize,
    holds: &mut dyn FnMut(&Cell) -> Result<bool>,
) -> Result<bool> {
    let mut work = start;
    while let Some(cell) = work.pop() {
        *spent += 1;
        if *spent > CELL_BUDGET {
            return Ok(false);
        }
        if *spent % 64 == 0 {
            k.check_cancelled(OP)?;
        }
        if holds(&cell)? {
            continue;
        }
        let Some([a, b]) = halves(&cell, scale) else {
            return Ok(false);
        };
        work.push(a);
        work.push(b);
    }
    Ok(true)
}

/// The least sub-span the first-crossing proof splits a span into: `2^-SUBSPAN_HALVINGS` of
/// it (module docs).
pub const SUBSPAN_HALVINGS: u32 = 8;

/// What the first-crossing proof of one sub-span reads, fixed for the whole span.
struct Crossing<'a> {
    face: &'a Nurbs,
    edge: &'a NurbsCurve,
    at: Span,
    foot: &'a FootTube,
    edge_proj: &'a FootTube,
    a_is_u: bool,
    b_in_a: f64,
    sb_dir: f64,
    d2: f64,
    into: V3<Ivl>,
    cont: Option<Continued>,
    seam: Option<Seam>,
}

/// How [`first_crossing`] reads a foot `foot` against the edge's projection `edge_proj`: a
/// along the edge (the face's parameter whose partial at the projection's middle has the
/// larger component along the edge's tangent at the span's middle), and the sign `sb_dir` b
/// runs in from the projection's middle to the foot's (the boxes' midpoints). The first-
/// crossing proof and the choice of the projection's side (`prove_setback_feet`) both read it
/// here, so they cannot disagree.
struct FootSide {
    a_is_u: bool,
    sb_dir: f64,
    partials: Partials<f64>,
}

/// [`FootSide`] of `foot` and `edge_proj` over the span `at`; `None` where the edge has no
/// derivatives there or the two midpoints do not tell a side.
fn foot_side(
    face: &Nurbs,
    edge: &NurbsCurve,
    at: Span,
    foot: &FootTube,
    edge_proj: &FootTube,
) -> Result<Option<FootSide>> {
    let pm = [edge_proj.uv_box[0].mid(), edge_proj.uv_box[1].mid()];
    let fm = [foot.uv_box[0].mid(), foot.uv_box[1].mid()];
    let Some([_, c1m, _]) = edge_at(edge, at.m)? else {
        return Ok(None);
    };
    // (a projection read a period on past a closed face's seam is evaluated on the range)
    let [su, sv] = seams(face);
    let p = face_at(
        face,
        [
            on_the_seam_range(pm[0], su).0,
            on_the_seam_range(pm[1], sv).0,
        ],
        1,
    );
    let (uc, vc) = (dot3(f64_v(p.at(1, 0)), c1m), dot3(f64_v(p.at(0, 1)), c1m));
    let a_is_u = uc.abs() >= vc.abs();
    let ib = usize::from(a_is_u);
    let (pbm, fbm) = (
        pm.get(ib).copied().unwrap_or(f64::NAN),
        fm.get(ib).copied().unwrap_or(f64::NAN),
    );
    Ok(sign_of(Ivl::from(fbm - pbm)).map(|sb_dir| FootSide {
        a_is_u,
        sb_dir,
        partials: p,
    }))
}

/// The first-crossing proof (module docs) for the foot `foot` at the setback `d` (an
/// interval: the chord's d over its span) on `face`, from the edge's projection `edge_proj`
/// on the same face, the face on the side of `into` (a vector from the edge into it).
/// [`Proof::Holds`] where it is proved for every s of the span; [`Proof::NotProved`]
/// otherwise (never `Fails`: no proof of a nearer root is attempted). A sub-span the proof
/// does not hold on is halved, down to `2^-`[`SUBSPAN_HALVINGS`] of the span, within the one
/// budget of [`CELL_BUDGET`] cells, so a span is proved wherever its sub-spans of that length
/// are.
///
/// # Errors
///
/// A cancel.
#[allow(clippy::too_many_arguments)]
pub fn first_crossing(
    k: &Kernel,
    face: &Nurbs,
    edge: &NurbsCurve,
    d: Ivl,
    at: Span,
    foot: &FootTube,
    edge_proj: &FootTube,
    into: [f64; 3],
) -> Result<Proof> {
    k.check_cancelled(OP)?;
    let not = Ok(Proof::NotProved);
    let matches = foot.span == at
        && edge_proj.span == at
        && foot.setback == Some(d)
        && edge_proj.setback.is_none();
    if !(matches
        && at.valid()
        && d.lo > 0.0
        && d.hi.is_finite()
        && into.iter().all(|x| x.is_finite()))
    {
        return not;
    }
    // d's least square, rounded down
    let d2 = (Ivl::from(d.lo) * Ivl::from(d.lo)).lo;
    // the projection is near the edge: inside the ball for every s
    let Some([e0, _, _]) = edge_models(edge, at)? else {
        return not;
    };
    let gp = sub(edge_proj.point, e0);
    let near = dot(gp, gp).range().hi < d2;
    if !near {
        return not;
    }
    // the axes: a along the edge (the larger |S_a . C'| at the projection's middle), and
    // the side b runs toward the foot (`foot_side`)
    let Some(FootSide {
        a_is_u,
        sb_dir,
        partials: p,
    }) = foot_side(face, edge, at, foot, edge_proj)?
    else {
        return not;
    };
    // b's lengths in a's units, for K's margin in a
    let (nu, nv) = (
        dot3(f64_v(p.at(1, 0)), f64_v(p.at(1, 0))).sqrt(),
        dot3(f64_v(p.at(0, 1)), f64_v(p.at(0, 1))).sqrt(),
    );
    let b_in_a = if a_is_u { nv / nu } else { nu / nv };
    if !(b_in_a.is_finite() && b_in_a > 0.0) {
        return not;
    }
    let ib = usize::from(a_is_u);
    // past the projection's knot line or domain end, the face-side piece continued across b
    // (`Continued`). A projection continued along a, the edge, is its tube's root only: the
    // cells read the face's own pieces along a (`support_partials`, `knot_cuts` over a), and
    // its tube is taken on a span at whose end it meets the line, inside its closed piece
    // over the span (as `prove_setback_feet` proves it), so it is the face's projection
    let side_b = edge_proj.sides.get(ib).copied().unwrap_or(0);
    let cont = if side_b == 0 {
        None
    } else {
        let (knots, kb) = if ib == 0 {
            (&face.u, edge_proj.piece[0])
        } else {
            (&face.v, edge_proj.piece[1])
        };
        // the line the piece starts (+1) or ends (-1) at, on the far side from the foot
        let far_below = side_b > 0;
        if (sb_dir > 0.0) != far_below {
            return not;
        }
        let kappa = if far_below {
            knot(knots, kb as isize)
        } else {
            knot(knots, kb as isize + 1)
        };
        Some(Continued {
            piece: edge_proj.piece,
            kappa,
            far_below,
        })
    };
    let c = Crossing {
        face,
        edge,
        at,
        foot,
        edge_proj,
        a_is_u,
        b_in_a,
        sb_dir,
        d2,
        into: V3 {
            x: Ivl::from(into[0]),
            y: Ivl::from(into[1]),
            z: Ivl::from(into[2]),
        },
        cont,
        // a face closed along the edge (a whole rim's support): the corridor round its seam
        seam: seams(face).get(usize::from(!a_is_u)).copied().flatten(),
    };
    let mut spent = 0usize;
    let least = 2.0 / f64::from(1u32 << SUBSPAN_HALVINGS);
    let mut work = vec![Ivl::new(-1.0, 1.0)];
    while let Some(t) = work.pop() {
        if crossing_on(k, &c, t, &mut spent)? {
            continue;
        }
        if spent > CELL_BUDGET || width(t) <= least {
            return not;
        }
        let m = 0.5 * (t.lo + t.hi);
        work.push(Ivl::new(t.lo, m));
        work.push(Ivl::new(m, t.hi));
    }
    Ok(Proof::Holds)
}

/// The first-crossing proof over the sub-span `t` of `c.at` (in t, inside `[−1, 1]`): its own
/// corridor K from the tubes' models over `t` (module docs). `false` where it is not proved.
#[allow(clippy::too_many_lines)]
fn crossing_on(k: &Kernel, c: &Crossing<'_>, t: Ivl, spent: &mut usize) -> Result<bool> {
    let (a_is_u, sb_dir) = (c.a_is_u, c.sb_dir);
    let (ia, ib) = if a_is_u { (0, 1) } else { (1, 0) };
    // the sub-span's s, rounded outward
    let span_s = Ivl::from(c.at.m) + Ivl::from(c.at.delta) * t;
    let span_s = Ivl::new(
        span_s.lo.max(c.at.interval().lo),
        span_s.hi.min(c.at.interval().hi),
    );
    let over = |m: &[Ft; 2], i: usize| m.get(i).map_or_else(Ivl::whole, |x| model_over(x, t));
    let (pa, pb) = (over(&c.edge_proj.uv, ia), over(&c.edge_proj.uv, ib));
    let (fa, fb) = (over(&c.foot.uv, ia), over(&c.foot.uv, ib));
    let length = (fb.mid() - pb.mid()).abs();
    if !(length.is_finite() && length > 0.0) {
        return Ok(false);
    }
    // the strip N: the projection's b range, widened a little away from the foot
    let eta = 0.02 * length + width(pb);
    let (n_lo, n_hi, b_lo, b_hi) = if sb_dir > 0.0 {
        (pb.lo - eta, pb.hi, pb.lo - eta, fb.hi)
    } else {
        (pb.lo, pb.hi + eta, fb.lo, pb.hi + eta)
    };
    // the foot past N, on the far side
    let beyond = if sb_dir > 0.0 {
        fb.lo > n_hi
    } else {
        fb.hi < n_lo
    };
    if !(beyond && b_lo < b_hi) {
        return Ok(false);
    }
    // the foot on the face's side of the line, where the support is the face its tube solved
    if let Some(cn) = c.cont {
        let face_side = if cn.far_below {
            fb.lo >= cn.kappa
        } else {
            fb.hi <= cn.kappa
        };
        if !face_side {
            return Ok(false);
        }
    }
    let n = Ivl::new(n_lo, n_hi);
    // the strip at a cell's s: the projection's b there, widened away from the foot by eta
    let proj_b = c.edge_proj.uv.get(ib).copied();
    let at = c.at;
    let strip_at = |sc: Ivl| -> Option<Ivl> {
        // the cell's t, rounded outward, within the models' [-1, 1]
        let tc = if at.delta > 0.0 {
            (sc - Ivl::from(at.m)) / Ivl::from(at.delta)
        } else {
            Ivl::from(0.0)
        };
        let tc = Ivl::new(tc.lo.max(-1.0), tc.hi.min(1.0));
        let ordered = tc.lo <= tc.hi;
        if !ordered {
            return None;
        }
        let b = model_over(&proj_b?, tc);
        let strip = if sb_dir > 0.0 {
            Ivl::new(b.lo - eta, b.hi)
        } else {
            Ivl::new(b.lo, b.hi + eta)
        };
        // the sub-span's strip holds every s's; within it, the per-cell one is narrower
        Some(Ivl::new(strip.lo.max(n_lo), strip.hi.min(n_hi)))
    };
    let cell_of = |a: Ivl, b: Ivl, s: Ivl| -> Cell {
        if a_is_u {
            [a, b, s]
        } else {
            [b, a, s]
        }
    };
    let values = |cell: &Cell| cell_values(c.face, c.edge, cell, a_is_u, c.cont, c.seam);
    // the signs: F_2's along a and det J's, at the foot's box
    let Some(at_foot) = values(&cell_of(fa, fb, span_s))? else {
        return Ok(false);
    };
    let (Some(sa), Some(sj)) = (sign_of(at_foot.f2a), sign_of(at_foot.det)) else {
        return Ok(false);
    };
    let within = |x: Ivl, y: Ivl| y.lo <= x.lo && x.hi <= y.hi;
    // K's a range: both boxes and a margin; wider tries where a side does not hold
    for widen in [0.25, 1.0, 4.0] {
        // (the boxes already hull the sub-span's motion; the margin is the section's wander)
        let w = widen * length * c.b_in_a;
        let ka = Ivl::new(pa.lo.min(fa.lo) - w, pa.hi.max(fa.hi) + w);
        let kb = Ivl::new(b_lo, b_hi);
        if !(within(fa, ka) && within(fb, kb) && within(pa, ka) && within(pb, n)) {
            return Ok(false);
        }
        let whole = cell_of(ka, kb, span_s);
        let scale = whole.map(width);
        if !scale.iter().all(|x| x.is_finite() && *x >= 0.0) {
            return Ok(false);
        }
        let scale = scale.map(|x| if x > 0.0 { x } else { 1.0 });
        // the face's side over N: S_b . into of the sign b runs toward the foot
        let mut side = |cell: &Cell| -> Result<bool> {
            Ok(values(cell)?.is_some_and(|v| of_sign(dot_i(v.sb, c.into), sb_dir)))
        };
        if !every_cell(k, vec![cell_of(ka, n, span_s)], &scale, spent, &mut side)? {
            // (a wider K does not change the strip: nothing more to try)
            return Ok(false);
        }
        // the a-sides: F_2 of sign -sa at K's low a and sa at its high a, for every b and s
        let mut sides_hold = true;
        for (a_side, want) in [(ka.lo, -sa), (ka.hi, sa)] {
            let mut edge_side = |cell: &Cell| -> Result<bool> {
                Ok(values(cell)?.is_some_and(|v| of_sign(v.f2, want)))
            };
            let start = vec![cell_of(Ivl::from(a_side), kb, span_s)];
            if !every_cell(k, start, &scale, spent, &mut edge_side)? {
                sides_hold = false;
                break;
            }
        }
        if !sides_hold {
            continue;
        }
        // the cells
        let mut start = Vec::new();
        for i in 0..4 {
            for j in 0..8 {
                // the grid's ends exactly K's, so the cells cover it
                let part = |x: Ivl, i: i32, n: i32| {
                    let at = |j: i32| {
                        if j == 0 {
                            x.lo
                        } else if j == n {
                            x.hi
                        } else {
                            x.lo + width(x) * f64::from(j) / f64::from(n)
                        }
                    };
                    Ivl::new(at(i), at(i + 1))
                };
                start.push(cell_of(part(ka, i, 4), part(kb, j, 8), span_s));
            }
        }
        let d2 = c.d2;
        let mut classified = |cell: &Cell| -> Result<bool> {
            let b = cell.get(ib).copied().unwrap_or_else(Ivl::whole);
            let sc = cell.get(2).copied().unwrap_or_else(Ivl::whole);
            let Some(strip) = strip_at(sc) else {
                return Ok(false);
            };
            let in_n = b.lo < strip.hi && b.hi > strip.lo;
            // wholly past the strip, away from the foot: before the arc's start, only the
            // graph matters there
            let before = if sb_dir > 0.0 {
                b.hi <= strip.lo
            } else {
                b.lo >= strip.hi
            };
            Ok(values(cell)?.is_some_and(|v| {
                let graph = of_sign(v.f2a, sa);
                let no_section = v.f2.lo > 0.0 || v.f2.hi < 0.0;
                let inside = v.dist2.hi < d2;
                let monotone = !in_n && of_sign(v.det, sj);
                graph && (before || no_section || inside || monotone)
            }))
        };
        return every_cell(k, start, &scale, spent, &mut classified);
    }
    Ok(false)
}

/// The chord `chord` over the span `at` (module docs, five unknowns: both feet's (u, v) and
/// the equal setback d), its point roots continued from `x_m` (the feet's (u, v)) and `d_m`
/// at the middle (as [`super::setback_station::chord_setback`] finds them). `None` where
/// nothing is proved.
///
/// # Errors
///
/// A cancel.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn enclose_chord(
    k: &Kernel,
    faces: [&Nurbs; 2],
    edge: &NurbsCurve,
    chord: f64,
    at: Span,
    x_m: [[f64; 2]; 2],
    d_m: f64,
) -> Result<Option<ChordTube>> {
    k.check_cancelled(OP)?;
    if !(chord.is_finite() && chord > 0.0 && d_m.is_finite() && d_m > 0.0 && at.valid()) {
        return Ok(None);
    }
    let Some(cm) = edge_models(edge, at)? else {
        return Ok(None);
    };
    let [f1, f2] = faces;
    // the point system: value and columns
    let point = |c: &[[f64; 3]; 3], x: [f64; 5]| -> Linearised<5> {
        let [u1, v1, u2, v2, d] = x;
        let p1 = face_at(f1, [u1, v1], 1);
        let p2 = face_at(f2, [u2, v2], 1);
        let (s1, s1u, s1v) = (f64_v(p1.at(0, 0)), f64_v(p1.at(1, 0)), f64_v(p1.at(0, 1)));
        let (s2, s2u, s2v) = (f64_v(p2.at(0, 0)), f64_v(p2.at(1, 0)), f64_v(p2.at(0, 1)));
        let (g1, g2, e) = (sub3(s1, c[0]), sub3(s2, c[0]), sub3(s1, s2));
        let f = [
            0.5 * (dot3(g1, g1) - d * d),
            dot3(g1, c[1]),
            0.5 * (dot3(g2, g2) - d * d),
            dot3(g2, c[1]),
            dot3(e, e) - chord * chord,
        ];
        let rows = [
            [dot3(g1, s1u), dot3(g1, s1v), 0.0, 0.0, -d],
            [dot3(s1u, c[1]), dot3(s1v, c[1]), 0.0, 0.0, 0.0],
            [0.0, 0.0, dot3(g2, s2u), dot3(g2, s2v), -d],
            [0.0, 0.0, dot3(s2u, c[1]), dot3(s2v, c[1]), 0.0],
            [
                2.0 * dot3(e, s1u),
                2.0 * dot3(e, s1v),
                -2.0 * dot3(e, s2u),
                -2.0 * dot3(e, s2v),
                0.0,
            ],
        ];
        let columns: [[f64; 5]; 5] = core::array::from_fn(|j| {
            core::array::from_fn(|i| rows.get(i).and_then(|r| r.get(j)).copied().unwrap_or(0.0))
        });
        Some((f, columns))
    };
    let root = |s: f64, start: [f64; 5]| -> Result<Option<[f64; 5]>> {
        let Some(c) = edge_at(edge, s)? else {
            return Ok(None);
        };
        newton(start, &|x| Ok(point(&c, x)), &inverse_of_columns5)
    };
    let start = [x_m[0][0], x_m[0][1], x_m[1][0], x_m[1][1], d_m];
    let Some(mid) = root(at.m, start)? else {
        return Ok(None);
    };
    let Some(cmid) = edge_at(edge, at.m)? else {
        return Ok(None);
    };
    let Some((_, cols)) = point(&cmid, mid) else {
        return Ok(None);
    };
    let Some(y) = inverse_of_columns5(&cols) else {
        return Ok(None);
    };
    let Some(p0) = chebyshev(at, mid, &root)? else {
        return Ok(None);
    };
    let [m1u, m1v, m2u, m2v, _] = mid;
    let piece = [
        [span(&f1.u, f1.p, f1.nu, m1u), span(&f1.v, f1.q, f1.nv, m1v)],
        [span(&f2.u, f2.p, f2.nu, m2u), span(&f2.v, f2.q, f2.nv, m2v)],
    ];
    let system = |x: &[Ft; 5]| -> System<5> {
        let [u1, v1, u2, v2, dd] = *x;
        let (Some(p1), Some(p2)) = (
            face_models(f1, piece[0], [u1, v1], 1)?,
            face_models(f2, piece[1], [u2, v2], 1)?,
        ) else {
            return Ok(None);
        };
        let (a, ja) = foot_system(&p1, &cm, dd);
        let (b, jb) = foot_system(&p2, &cm, dd);
        let e = sub(p1.at(0, 0), p2.at(0, 0));
        let two = Ivl::from(2.0);
        let z = lift(0.0);
        let minus_d = z - dd;
        let [[a00, a01], [a10, a11]] = ja;
        let [[b00, b01], [b10, b11]] = jb;
        let f = [
            a[0],
            a[1],
            b[0],
            b[1],
            dot(e, e) - lift(chord) * lift(chord),
        ];
        let j = [
            [a00, a01, z, z, minus_d],
            [a10, a11, z, z, z],
            [z, z, b00, b01, minus_d],
            [z, z, b10, b11, z],
            [
                dot(e, p1.at(1, 0)).scale(two),
                dot(e, p1.at(0, 1)).scale(two),
                (z - dot(e, p2.at(1, 0))).scale(two),
                (z - dot(e, p2.at(0, 1))).scale(two),
                z,
            ],
        ];
        Ok(Some((f, j)))
    };
    let Some((g0, _)) = system(&p0)? else {
        return Ok(None);
    };
    let mut jac = |x: &[Ft; 5]| -> Jacobian<5> { Ok(system(x)?.map(|s| s.1)) };
    let Some((x, rr)) = tube(p0, &y, &g0, &mut jac)? else {
        return Ok(None);
    };
    let [u1, v1, u2, v2, d] = x;
    let [r1, r2, r3, r4, _] = rr;
    let [q1, q2, q3, q4, _] = p0;
    let proved_at = (at, Some(d.range()));
    let (Some(t1), Some(t2)) = (
        foot_tube(
            f1,
            piece[0],
            [u1, v1],
            [r1, r2],
            [q1, q2],
            proved_at,
            [0, 0],
        )?,
        foot_tube(
            f2,
            piece[1],
            [u2, v2],
            [r3, r4],
            [q3, q4],
            proved_at,
            [0, 0],
        )?,
    ) else {
        return Ok(None);
    };
    Ok(Some(ChordTube { d, feet: [t1, t2] }))
}

/// The edge's projection on `face` at s, a point root from `start` (it proves nothing).
fn projection_at(
    face: &Nurbs,
    edge: &NurbsCurve,
    s: f64,
    start: [f64; 2],
) -> Result<Option<[f64; 2]>> {
    let Some(c) = edge_at(edge, s)? else {
        return Ok(None);
    };
    newton(
        start,
        &|x| Ok(Some(projection_point(face, &c, x))),
        &inverse_of_columns2,
    )
}

/// Which of the face's parameters runs along the edge at s, at the face's point `x`: the one
/// whose partial has the larger component along the edge's tangent (0 for u), as
/// [`first_crossing`] takes its a.
fn along_axis(face: &Nurbs, edge: &NurbsCurve, s: f64, x: [f64; 2]) -> Result<Option<usize>> {
    let Some([_, c1, _]) = edge_at(edge, s)? else {
        return Ok(None);
    };
    let p = face_at(face, x, 1);
    let (uc, vc) = (dot3(f64_v(p.at(1, 0)), c1), dot3(f64_v(p.at(0, 1)), c1));
    Ok(Some(usize::from(uc.abs() < vc.abs())))
}

/// The knot span of the face's parameter `ia` (0 for u) that `x` lies in.
fn piece_along(face: &Nurbs, ia: usize, x: f64) -> usize {
    if ia == 0 {
        span(&face.u, face.p, face.nu, x)
    } else {
        span(&face.v, face.q, face.nv, x)
    }
}

/// The most spans [`prove_setback_feet`] proves a definition over: its net's spans, each
/// halved where a proof does not hold on the whole of it.
pub const PROOF_SPANS: usize = 1 << 12;

/// The proofs a chamfer of setbacks held at every station stands on (module docs), over every
/// span of its net along the edge (`pb`'s stations: the edge's knots and wherever a foot
/// crosses a knot line of its support, which no tube proves across): each foot enclosed
/// ([`enclose_foot`], from the definition's seeds), its stations not crossing
/// ([`crossing`]) and the first crossing of its support's section ([`first_crossing`],
/// from the edge's projection on the support, [`enclose_projection`]); then, both feet
/// proved, the chord leaving each support on the wedge's side at its foot
/// ([`chord_leaves`], the definition's sides read along each B-spline's `S_u × S_v` at the
/// span's middle, where the support's normal is within 60 degrees of it). A span on which a
/// proof decides nothing is halved, within [`PROOF_SPANS`] spans in all. Each span is split
/// first where the edge's projection on a support crosses one of its knot lines along the
/// edge, so that the projection meets a line only at a span's end. A definition that is not
/// a chamfer of setbacks has nothing to prove.
///
/// On a support closed along the edge (a cylinder's or a revolved face's seam), the
/// projection's parameter along the edge is read on the face's range, a period on past either
/// end ([`Seam`]): the spans are split where it crosses the seam, as at a knot line, and its
/// tube is enclosed there and then read a period on wherever that puts it nearer the foot,
/// as the corridor reads the face round its seam (#13710: a rim whose vertex is on the seam,
/// its foot and its projection either side of it).
///
/// Not proved (refused, `SectionNotProved`): a support that ends, along the edge, exactly
/// where the edge does (the first-crossing proof's cells reach a little past the boxes along
/// the edge and are not continued past a face's domain there). A blend's supports run past
/// the edge's ends, as its rails do.
///
/// # Errors
///
/// `NoRoom(SetbacksCross)` where a foot is proved past the edge's polar line (the asked
/// chamfer does not fit there); `NoRoom(SetbacksChordIntoSupport)` where the chord is proved
/// to enter a support at its foot over a span; `SectionNotProved(SetbackFeet)` where the proofs do not hold
/// within the budget; `SectionUnsupported(FaceNotNurbs)` for a support without NURBS data;
/// a cancel; those of the evaluations.
pub fn prove_setback_feet(
    k: &Kernel,
    pb: &crate::surface::procedural_blend::ProceduralBlend,
) -> Result<()> {
    prove_setback_feet_reading(k, pb).map(|_| ())
}

/// How [`prove_setback_feet`] read its supports round their seams (#13710), for the tests
/// that show the seam's path was taken.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SeamReads {
    /// The spans split where a projection crosses its support's seam.
    pub seam_cuts: usize,
    /// The projections' tubes read a period on, nearer their feet.
    pub shifted: usize,
}

/// [`prove_setback_feet`], counting its reads round the seams ([`SeamReads`]).
///
/// # Errors
///
/// Those of [`prove_setback_feet`].
pub fn prove_setback_feet_reading(
    k: &Kernel,
    pb: &crate::surface::procedural_blend::ProceduralBlend,
) -> Result<SeamReads> {
    use crate::error::blend::NoRoomReason;
    use crate::error::blend::{BlendFailure, SectionLimit, SectionProof};
    use crate::math::Point2;
    use crate::surface::procedural_blend::chamfer::ChamferDefinition;
    let mut reads = SeamReads::default();
    let d = pb.definition();
    let Some(chamfer) = d.chamfer.filter(ChamferDefinition::is_setbacks) else {
        return Ok(reads);
    };
    let setbacks = chamfer.setbacks();
    let nurbs_of = |s: &crate::surface::surface::Surface| -> Result<Nurbs> {
        let b = super::station::as_b_spline(k, s)?.ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::SectionUnsupported(SectionLimit::FaceNotNurbs),
            )
        })?;
        Nurbs::of(&b)
    };
    let [s0, s1] = pb.supports();
    let faces = [nurbs_of(s0)?, nurbs_of(s1)?];
    let edge = NurbsCurve::of(&d.leader)?;
    // the net's stations along the edge, as the definition's s
    let net = Nurbs::of(pb.net())?;
    let along = if d.swapped { &net.v } else { &net.u };
    let mut ss: Vec<f64> = along
        .iter()
        .map(|&p| {
            let uv = if d.swapped {
                Point2::new(0.0, p)
            } else {
                Point2::new(p, 0.0)
            };
            pb.definition_parameters(uv).x
        })
        .collect();
    ss.sort_by(f64::total_cmp);
    ss.dedup();
    let not_proved = || {
        SolidError::blend(
            OP,
            BlendFailure::SectionNotProved(SectionProof::SetbackFeet),
        )
    };
    let stack: Vec<(f64, f64)> = ss
        .windows(2)
        .filter_map(|w| match w {
            [a, b] if b > a => Some((*a, *b)),
            _ => None,
        })
        .collect();
    // each span split where the edge's projection on a support crosses one of its knot lines
    // along the edge (across the section, a face-side piece is continued instead), so that the
    // projection meets a line only at a span's end; its pieces are compared just inside the
    // ends, so a span ending on a line is not split again: a net's end 1e-9 of the span in,
    // a cut's end at the bisection's last point on that side of the crossing (#25530: a cut
    // read 1e-9 of a span of 1.6e-8 in, below the rounding of s, read the crossing's own
    // piece again and cut the span once more, a rounding-size sliver no proof holds on)
    let mut split: Vec<(f64, f64)> = Vec::new();
    let mut work: Vec<(f64, f64, f64, f64)> = stack
        .into_iter()
        .map(|(lo, hi)| (lo, hi, 0.0, 0.0))
        .collect();
    let mut budget = PROOF_SPANS;
    while let Some((lo, hi, lo_in, hi_in)) = work.pop() {
        k.check_cancelled(OP)?;
        let inside = 1e-9 * (hi - lo);
        let (lo_at, hi_at) = (lo + inside.max(lo_in), hi - inside.max(hi_in));
        let mut cut = None;
        for (face, seed) in faces.iter().zip(&d.seeds) {
            let at = |s: f64| -> Result<Option<[f64; 2]>> {
                let w = seed.evaluate_point(s)?;
                projection_at(face, &edge, s, [w.x, w.y])
            };
            let (Some(pl), Some(ph)) = (at(lo_at)?, at(hi_at)?) else {
                continue;
            };
            let Some(ia) = along_axis(face, &edge, 0.5 * (lo + hi), pl)? else {
                continue;
            };
            // (a face closed along the edge: a projection past its seam is on the face's
            // other end, so a crossing of the seam is a crossing of a line)
            let seam = seams(face).get(ia).copied().flatten();
            // a piece and the period it is read from: a crossing of the seam is one even on a
            // face of one piece along the edge
            let key = |x: [f64; 2]| {
                let (a, period) = on_the_seam_range(x.get(ia).copied().unwrap_or(f64::NAN), seam);
                (piece_along(face, ia, a), period)
            };
            let (kl, kh) = (key(pl), key(ph));
            if kl == kh {
                continue;
            }
            // the crossing, by bisection on the projection's piece
            let (mut a, mut b) = (lo_at, hi_at);
            for _ in 0..64 {
                let m = 0.5 * (a + b);
                let Some(pm) = at(m)? else {
                    break;
                };
                if key(pm) == kl {
                    a = m;
                } else {
                    b = m;
                }
            }
            if kl.1 != kh.1 {
                reads.seam_cuts += 1;
            }
            cut = Some((a, b));
            break;
        }
        match cut.map(|(a, b)| (a, 0.5 * (a + b), b)) {
            Some((a, m, b)) if m > lo && m < hi && budget > 0 => {
                budget -= 1;
                work.push((lo, m, lo_in, m - a));
                work.push((m, hi, b - m, hi_in));
            }
            _ => split.push((lo, hi)),
        }
    }
    let mut stack = split;
    let mut spans = stack.len();
    while let Some((lo, hi)) = stack.pop() {
        k.check_cancelled(OP)?;
        let at = Span {
            m: 0.5 * (lo + hi),
            delta: 0.5 * (hi - lo),
        };
        let mut held = true;
        // each support's foot over the span, and the wedge's side along its `S_u × S_v`
        let mut feet: Vec<(FootTube, f64)> = Vec::new();
        let rows = faces
            .iter()
            .zip(&d.seeds)
            .zip(&setbacks)
            .zip(pb.supports())
            .zip(d.sides);
        for ((((face, seed), &setback), support), side) in rows {
            let w = seed.evaluate_point(at.m)?;
            let x_m = [w.x, w.y];
            // each parameter's piece continued towards the nearer of its ends: a foot that
            // reaches a knot line or the face's edge does so at a span's end (Build puts a
            // station where a foot crosses a line, recertify refuses a net that lacks one),
            // so it lies in the piece's closure and is that piece's root
            let toward = |x: f64, u: &[f64], deg: usize, n: usize| {
                let piece = span(u, deg, n, x);
                let (a, b) = (knot(u, piece as isize), knot(u, piece as isize + 1));
                if x - a > b - x {
                    -1
                } else {
                    1
                }
            };
            let sides = [
                toward(x_m[0], &face.u, face.p, face.nu),
                toward(x_m[1], &face.v, face.q, face.nv),
            ];
            let Some(foot) = enclose_foot_sided(k, face, &edge, setback, at, x_m, sides)? else {
                held = false;
                break;
            };
            match crossing(k, &edge, &foot, at)? {
                Proof::Fails => {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::NoRoom(NoRoomReason::SetbacksCross),
                    ))
                }
                Proof::NotProved => {
                    held = false;
                    break;
                }
                Proof::Holds => {}
            }
            // the edge's projection on the support (Newton from the foot), and the way into
            // the support from the edge
            let Some(c) = edge_at(&edge, at.m)? else {
                held = false;
                break;
            };
            // the edge's projection lies on the face within the edge's tolerance, often on its
            // boundary: its piece as it lies, or continued past whichever end it is at, in
            // one parameter (the first-crossing proof continues a piece across the section,
            // not along the edge)
            let seed_at = |s: f64| -> Result<[f64; 2]> {
                let w = seed.evaluate_point(s)?;
                Ok([w.x, w.y])
            };
            let (Some(mut p_lo), Some(mut p_hi)) = (
                projection_at(face, &edge, lo, seed_at(lo)?)?,
                projection_at(face, &edge, hi, seed_at(hi)?)?,
            ) else {
                held = false;
                break;
            };
            let Some(ia) = along_axis(face, &edge, at.m, p_lo)? else {
                held = false;
                break;
            };
            let ib = 1 - ia;
            // a face closed along the edge (#13710): a projection past its seam over the span
            // (an edge ending at a vertex on the seam, the span in its extension: the split
            // above cuts the span there) is enclosed a period on, on the face's other end
            let seam = seams(face).get(ia).copied().flatten();
            let a_mid = 0.5
                * (p_lo.get(ia).copied().unwrap_or(f64::NAN)
                    + p_hi.get(ia).copied().unwrap_or(f64::NAN));
            let past = -f64::from(on_the_seam_range(a_mid, seam).1);
            let period = seam.map_or(0.0, |sm| sm.hi - sm.lo);
            for p in [&mut p_lo, &mut p_hi] {
                if let Some(x) = p.get_mut(ia) {
                    *x += past * period;
                }
            }
            // the projection's own reading seeds it (the foot's may lie a period from it)
            let mut x_seed = x_m;
            if past != 0.0 {
                if let (Some(x), Some(&l), Some(&h)) =
                    (x_seed.get_mut(ia), p_lo.get(ia), p_hi.get(ia))
                {
                    *x = 0.5 * (l + h);
                }
            }
            let (knots, deg, count) = if ia == 0 {
                (&face.u, face.p, face.nu)
            } else {
                (&face.v, face.q, face.nv)
            };
            let a_of = |x: [f64; 2]| x.get(ia).copied().unwrap_or(f64::NAN);
            let piece = span(knots, deg, count, 0.5 * (a_of(p_lo) + a_of(p_hi)));
            let (ka, kb) = (knot(knots, piece as isize), knot(knots, piece as isize + 1));
            let eta = 1e-9 * (kb - ka).abs().max(f64::MIN_POSITIVE);
            let meets = |x: f64| (x - kb).abs() <= 1e3 * eta || (x - ka).abs() <= 1e3 * eta;
            // along a, the side of the line the projection meets at a span's end (the piece it
            // comes from, continued); across b, as it lies or else a piece continued past the
            // line away from the foot: `first_crossing` reads the continued piece on the far
            // side from the foot, so a projection continued from the far side toward the foot
            // is never proved, and taking it would hide the foot's side (a rim on an inner
            // knot line of its face, a hemisphere's on the ball's equator). Which side the
            // foot is on is `foot_side`'s, as `first_crossing` reads it
            let a_side = [a_of(p_lo), a_of(p_hi)]
                .into_iter()
                .find(|&x| meets(x))
                .map_or(0, |x| {
                    if (x - kb).abs() <= (x - ka).abs() {
                        -1
                    } else {
                        1
                    }
                });
            let mut proj = None;
            for b_side in [0, 1, -1] {
                let mut try_sides = [0, 0];
                if let Some(x) = try_sides.get_mut(ia) {
                    *x = a_side;
                }
                if let Some(x) = try_sides.get_mut(ib) {
                    *x = b_side;
                }
                let Some(p) = enclose_projection(k, face, &edge, at, x_seed, try_sides)? else {
                    continue;
                };
                // continued across b, only from the foot's side: the side first_crossing reads
                // (b continued from the piece above the line, +1, where the foot is above)
                let fits = b_side == 0
                    || foot_side(face, &edge, at, &foot, &p)?.is_some_and(|f| {
                        p.sides.get(usize::from(f.a_is_u)).copied() == Some(b_side)
                            && (f.sb_dir > 0.0) == (b_side > 0)
                    });
                if fits {
                    proj = Some(p);
                    break;
                }
            }
            let Some(proj) = proj else {
                held = false;
                break;
            };
            // continued along a, the projection stays in its closed piece over the span (to the
            // tube's slack): it meets the line at the span's end, not inside it
            if a_side != 0 {
                let Some(range) = proj.uv.get(ia).map(Ft::range) else {
                    held = false;
                    break;
                };
                if !(range.lo >= ka - eta && range.hi <= kb + eta) {
                    held = false;
                    break;
                }
            }
            // read a period on where that puts it nearer the foot (the foot and the
            // projection either side of the seam), as the corridor reads the face round it
            let toward = foot.uv_box.get(ia).map_or(0.0, |f| f.mid())
                - proj.uv_box.get(ia).map_or(0.0, |p| p.mid());
            let proj = match seam {
                Some(sm) if toward.abs() > 0.5 * (sm.hi - sm.lo) => {
                    reads.shifted += 1;
                    shifted_a_period(&proj, ia, sm, toward.signum())
                }
                _ => proj,
            };
            let foot_m = f64_v(face_at(face, x_m, 0).at(0, 0));
            let into = sub3(foot_m, c[0]);
            if first_crossing(k, face, &edge, Ivl::from(setback), at, &foot, &proj, into)?
                != Proof::Holds
            {
                held = false;
                break;
            }
            // (the sign read at the proved foot, the tube's middle, not at its seed)
            let at_foot = [foot.uv[0].c[0].mid(), foot.uv[1].c[0].mid()];
            let Some(sigma) = wedge_side(k, support, face, at_foot, side)? else {
                held = false;
                break;
            };
            feet.push((foot, sigma));
        }
        // the chord leaves each support on the wedge's side at its foot, once both feet are
        // proved theirs
        if let (true, [(f0, s0), (f1, s1)]) = (held, feet.as_slice()) {
            for (face, (foot, other, sigma)) in faces.iter().zip([(f0, f1, s0), (f1, f0, s1)]) {
                match chord_leaves(k, face, foot, other, *sigma, at)? {
                    Proof::Fails => {
                        return Err(SolidError::blend(
                            OP,
                            BlendFailure::NoRoom(NoRoomReason::SetbacksChordIntoSupport),
                        ))
                    }
                    Proof::NotProved => {
                        held = false;
                        break;
                    }
                    Proof::Holds => {}
                }
            }
        } else {
            held = false;
        }
        if held {
            continue;
        }
        spans += 1;
        if spans > PROOF_SPANS || at.delta <= f64::EPSILON * (1.0 + at.m.abs()) {
            return Err(not_proved());
        }
        stack.push((lo, at.m));
        stack.push((at.m, hi));
    }
    Ok(reads)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[allow(clippy::type_complexity, clippy::needless_range_loop)]
mod tests {
    //! The enclosures against closed forms: the hemisphere rim (ball 1, flat 2), a hole of
    //! radius 5 chamfered 6 (on the plate and the wall: built), a boss of radius 5 chamfered
    //! inward 6 on its top (the stations cross: refused) and 4 (built), and a line on a
    //! cylinder at the cylinder's radius, whose far root is not the first crossing.
    use super::*;
    use crate::blend::fillet_section::station::as_b_spline;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::extent2d::Extent2d;
    use crate::math::{Point3, Vec3};
    use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::surface::cone::Cone;
    use crate::surface::plane::Plane;
    use crate::surface::sphere::{Sphere, SphereOptions};
    use crate::surface::surface::Surface;

    const R: f64 = 5.0;

    fn plane() -> Nurbs {
        let b = BSplineSurface::create_bilinear_surface(
            Point3::new(-20.0, -20.0, 0.0),
            Point3::new(20.0, -20.0, 0.0),
            Point3::new(-20.0, 20.0, 0.0),
            Point3::new(20.0, 20.0, 0.0),
        )
        .unwrap();
        Nurbs::of(&b).unwrap()
    }

    fn nurbs_of(k: &Kernel, s: &Surface) -> Nurbs {
        Nurbs::of(&as_b_spline(k, s).unwrap().unwrap()).unwrap()
    }

    fn ball(k: &Kernel) -> Nurbs {
        let mut sp = Sphere::new(
            k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(0.0, -30.0, 90.0, 40.0),
            R,
            SphereOptions::default(),
        )
        .unwrap();
        sp.make_nurb(k).unwrap();
        nurbs_of(k, &Surface::from(sp))
    }

    /// The cylinder of radius 5 about z, from `z0` up `height`, its angle from `from` round
    /// (its knot lines every 90 degrees from there).
    fn cylinder(k: &Kernel, z0: f64, height: f64, from: f64) -> Nurbs {
        let mut c = Cone::new_cylinder_bounded(
            Point3::new(0.0, 0.0, z0),
            Vec3::X,
            Vec3::Y,
            R,
            from,
            from + 360.0,
            height,
            false,
            false,
            false,
        );
        c.make_nurb(k).unwrap();
        nurbs_of(k, &Surface::from(c))
    }

    /// The rim circle of radius 5 at z = 0, from 0 to 90 degrees.
    fn rim(to: f64) -> NurbsCurve {
        let frame = Axis2Placement::new(Point3::ZERO, Vec3::X, Vec3::Y);
        let c =
            BSplineCurve::create_circle_segment(3, &frame, R, 0.0, to, NurbCircleParam::Quadratic)
                .unwrap();
        NurbsCurve::of(&c).unwrap()
    }

    /// A span in the middle of the edge's first piece, `frac` of it long.
    fn span_of(edge: &NurbsCurve, frac: f64) -> Span {
        let (a, b) = (
            knot(&edge.u, edge.p as isize),
            knot(&edge.u, edge.p as isize + 1),
        );
        Span {
            m: 0.5 * (a + b),
            delta: 0.5 * frac * (b - a),
        }
    }

    /// The (u, v) of the point of `face` nearest `p` (a test's inversion: a grid, then
    /// Gauss-Newton; a start only).
    fn uv_near(face: &Nurbs, p: [f64; 3]) -> [f64; 2] {
        let (u0, u1) = (
            knot(&face.u, face.p as isize),
            knot(&face.u, face.nu as isize),
        );
        let (v0, v1) = (
            knot(&face.v, face.q as isize),
            knot(&face.v, face.nv as isize),
        );
        let mut best = (f64::INFINITY, [u0, v0]);
        for i in 0..=60 {
            for j in 0..=60 {
                let x = [
                    u0 + (u1 - u0) * f64::from(i) / 60.0,
                    v0 + (v1 - v0) * f64::from(j) / 60.0,
                ];
                let q = f64_v(face_at(face, x, 0).at(0, 0));
                let e = dot3(sub3(q, p), sub3(q, p));
                if e < best.0 {
                    best = (e, x);
                }
            }
        }
        let mut x = best.1;
        for _ in 0..60 {
            let pf = face_at(face, x, 1);
            let (q, su, sv) = (f64_v(pf.at(0, 0)), f64_v(pf.at(1, 0)), f64_v(pf.at(0, 1)));
            let r = sub3(p, q);
            let g = [[dot3(su, su), dot3(su, sv)], [dot3(su, sv), dot3(sv, sv)]];
            let inv = inverse_of_columns2(&g).unwrap();
            let b = [dot3(su, r), dot3(sv, r)];
            x = [
                x[0] + inv[0][0] * b[0] + inv[0][1] * b[1],
                x[1] + inv[1][0] * b[0] + inv[1][1] * b[1],
            ];
        }
        x
    }

    /// The (u, v) of `p` on `face`, which `p` lies on.
    fn uv_of(face: &Nurbs, p: [f64; 3]) -> [f64; 2] {
        let x = uv_near(face, p);
        let q = f64_v(face_at(face, x, 0).at(0, 0));
        assert!(
            dot3(sub3(q, p), sub3(q, p)).sqrt() < 1e-10,
            "{p:?} not on the face"
        );
        x
    }

    fn holds(b: V3<Ivl>, p: [f64; 3]) -> bool {
        [b.x, b.y, b.z]
            .iter()
            .zip(p)
            .all(|(i, x)| i.lo <= x && x <= i.hi)
    }

    fn widest(b: V3<Ivl>) -> f64 {
        [b.x, b.y, b.z]
            .iter()
            .map(|i| width(*i))
            .fold(0.0, f64::max)
    }

    /// The point of a model vector at t.
    fn at_t(v: V3<Ft>, t: f64) -> V3<Ivl> {
        V3 {
            x: v.x.at(t),
            y: v.y.at(t),
            z: v.z.at(t),
        }
    }

    /// The edge's point at s, and its unit radial direction.
    fn radial(edge: &NurbsCurve, s: f64) -> ([f64; 3], [f64; 3]) {
        let c = edge_at(edge, s).unwrap().unwrap()[0];
        let l = dot3(c, c).sqrt();
        (c, [c[0] / l, c[1] / l, 0.0])
    }

    /// Everything a foot gets: the tube, the edge's projection, the crossing and the first
    /// crossing.
    struct Station {
        foot: FootTube,
        crossing: Proof,
        first: Proof,
    }

    fn station(
        k: &Kernel,
        face: &Nurbs,
        edge: &NurbsCurve,
        d: f64,
        at: Span,
        foot_guess: [f64; 3],
        into: [f64; 3],
    ) -> Station {
        let (c, _) = radial(edge, at.m);
        let foot = enclose_foot(k, face, edge, d, at, uv_of(face, foot_guess))
            .unwrap()
            .unwrap();
        let proj = enclose_projection(k, face, edge, at, uv_of(face, c), [0, 0])
            .unwrap()
            .unwrap();
        let crossing = crossing(k, edge, &foot, at).unwrap();
        let first = first_crossing(k, face, edge, Ivl::from(d), at, &foot, &proj, into).unwrap();
        Station {
            foot,
            crossing,
            first,
        }
    }

    /// The hemisphere of radius 5 at 1 on the ball and 2 on the flat: the tubes hold the
    /// closed-form feet (radius 4.9 at height 3 sqrt(11) / 10; radius 3) at every t, tightly;
    /// the crossing and the first crossing hold on both.
    #[test]
    fn a_hemisphere_rim_s_tubes_hold_its_closed_form_feet() {
        let k = Kernel::default();
        let edge = rim(90.0);
        let (fl, bl) = (plane(), ball(&k));
        let at = span_of(&edge, 0.002);
        let h = 3.0 * 11.0_f64.sqrt() / 10.0;
        let (_, r_m) = radial(&edge, at.m);
        let cases: [(&Nurbs, f64, [f64; 3], fn([f64; 3], f64) -> [f64; 3]); 2] = [
            (&fl, 2.0, [-r_m[0], -r_m[1], 0.0], |r, _| {
                [3.0 * r[0], 3.0 * r[1], 0.0]
            }),
            (&bl, 1.0, [0.0, 0.0, 1.0], |r, h| {
                [4.9 * r[0], 4.9 * r[1], h]
            }),
        ];
        for (face, d, into, closed) in cases {
            let guess = closed(r_m, h);
            let st = station(&k, face, &edge, d, at, guess, into);
            for t in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                let (_, r) = radial(&edge, at.m + at.delta * t);
                let want = closed(r, h);
                let b = at_t(st.foot.point, t);
                assert!(holds(b, want), "d {d} t {t}: {b:?} {want:?}");
                assert!(widest(b) < 1e-9, "d {d} t {t}: {b:?}");
            }
            assert_eq!(st.crossing, Proof::Holds, "d {d}");
            assert_eq!(st.first, Proof::Holds, "d {d}");
            // a setback 1e-6 longer: its tube no longer holds the foot at d
            let longer = enclose_foot(&k, face, &edge, d + 1e-6, at, uv_of(face, guess))
                .unwrap()
                .unwrap();
            let (_, r) = radial(&edge, at.m);
            assert!(!holds(at_t(longer.point, 0.0), closed(r, h)), "d {d}");
        }
    }

    /// A span across a knot of the edge proves nothing: the models continue one piece.
    #[test]
    fn a_span_across_the_edge_s_knot_proves_nothing() {
        let k = Kernel::default();
        let edge = rim(180.0);
        let joint = knot(&edge.u, edge.p as isize + 1);
        assert!(
            joint < knot(&edge.u, edge.n as isize),
            "a circle of 180 degrees has two pieces"
        );
        let at = Span {
            m: joint,
            delta: 0.01,
        };
        let fl = plane();
        let (_, r) = radial(&edge, at.m);
        let x = uv_of(&fl, [3.0 * r[0], 3.0 * r[1], 0.0]);
        assert!(enclose_foot(&k, &fl, &edge, 2.0, at, x).unwrap().is_none());
        let inside = Span {
            m: joint - 0.02,
            delta: 0.01,
        };
        assert!(enclose_foot(&k, &fl, &edge, 2.0, inside, x)
            .unwrap()
            .is_some());
    }

    /// A long straight edge, 10 m along x on [0, 1] (|C′| = 1e4), on the plane z = 0: a span
    /// reaching 1.5e-10 past its end in the parameter, within the leader cut's knot snap
    /// (100 · 1e-12 · (1 + 1) = 2e-10), reaches 1.5e-6 past it in 3D, past the pole bound
    /// 1e-6, and still proves: the foot at setback 6 is (x, 6, 0) square to the edge. Twice
    /// the snap past it (4e-10, 4e-6 in 3D) proves nothing.
    #[test]
    fn a_long_edge_s_span_past_its_end_within_the_cut_s_knot_snap_proves() {
        let k = Kernel::default();
        let edge = NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![0.0, 0.0, 0.0, 1.0, 1.0e4, 0.0, 0.0, 1.0],
        };
        let face = Nurbs::of(
            &BSplineSurface::create_bilinear_surface(
                Point3::new(-2.0e4, -2.0e4, 0.0),
                Point3::new(2.0e4, -2.0e4, 0.0),
                Point3::new(-2.0e4, 2.0e4, 0.0),
                Point3::new(2.0e4, 2.0e4, 0.0),
            )
            .unwrap(),
        )
        .unwrap();
        let at_past = |past: f64| Span {
            m: 1.0 - 1e-4 + 0.5 * past,
            delta: 1e-4 + 0.5 * past,
        };
        let past = 1.5e-10;
        assert!(past < past_leader_knot(1.0) && past * 1.0e4 > PAST_LEADER_END);
        let at = at_past(past);
        let guess = uv_of(&face, [1.0e4 * at.m, 6.0, 0.0]);
        let foot = enclose_foot(&k, &face, &edge, 6.0, at, guess)
            .unwrap()
            .expect("proved within the knot snap");
        for t in [-1.0, 0.0, 1.0] {
            let x = 1.0e4 * (at.m + at.delta * t);
            assert!(holds(at_t(foot.point, t), [x, 6.0, 0.0]), "at {t}");
        }
        let past = 2.0 * past_leader_knot(1.0);
        let at = at_past(past);
        let guess = uv_of(&face, [1.0e4 * at.m, 6.0, 0.0]);
        assert!(enclose_foot(&k, &face, &edge, 6.0, at, guess)
            .unwrap()
            .is_none());
    }

    /// A span reaching past the edge's end runs on its end piece continued, as the
    /// certificate's evaluator continues it, as far as a definition's stations may lie past
    /// its leader's cut end ([`PAST_LEADER_END`], 1e-6): a rational quadratic's every
    /// parameter maps onto its conic, so past the quarter rim's end the edge is still the
    /// circle of radius 5, and the foot on the plate at setback 6 is at radius 11 along its
    /// radial, as inside. A station at an end vertex lies there: the vertex dropped on the
    /// extended edge lands some tens of ulps past the end (6.7e-15 at the side vertex of the
    /// enclosure front's chain with rounds of 6), past the rounding slack a knot inside the
    /// edge allows. A span reaching twice the bound past the end proves nothing.
    #[test]
    fn a_span_past_the_edge_s_end_is_the_end_piece_continued_that_far() {
        let k = Kernel::default();
        let edge = rim(90.0);
        let end = knot(&edge.u, edge.n as isize);
        let speed = {
            let c = edge_at(&edge, end).unwrap().unwrap();
            dot3(c[1], c[1]).sqrt()
        };
        let at_past = |past: f64| Span {
            m: end - 0.01 + 0.5 * past,
            delta: 0.01 + 0.5 * past,
        };
        let reach = |past: f64| {
            let (e, q) = (radial(&edge, end).0, radial(&edge, end + past).0);
            dot3(sub3(q, e), sub3(q, e)).sqrt()
        };
        for past in [1e-14, 0.5 * PAST_LEADER_END / speed] {
            assert!(reach(past) < PAST_LEADER_END, "{past}");
            let at = at_past(past);
            let (_, r) = radial(&edge, at.m);
            let plate = station(
                &k,
                &plane(),
                &edge,
                6.0,
                at,
                [11.0 * r[0], 11.0 * r[1], 0.0],
                r,
            );
            assert_eq!(
                (plate.crossing, plate.first),
                (Proof::Holds, Proof::Holds),
                "{past}"
            );
            for t in [-1.0, 0.0, 1.0] {
                let (_, rt) = radial(&edge, at.m + at.delta * t);
                assert!(
                    holds(at_t(plate.foot.point, t), [11.0 * rt[0], 11.0 * rt[1], 0.0]),
                    "{past} at {t}"
                );
            }
        }
        let past = 2.0 * PAST_LEADER_END / speed;
        assert!(reach(past) > PAST_LEADER_END);
        let at = at_past(past);
        let (_, r) = radial(&edge, at.m);
        let x = uv_of(&plane(), [11.0 * r[0], 11.0 * r[1], 0.0]);
        assert!(enclose_foot(&k, &plane(), &edge, 6.0, at, x)
            .unwrap()
            .is_none());
    }

    /// A hole of radius 5 in a plate z = 0, chamfered 6: on the plate the foot is at radius
    /// 11, on the hole's wall 6 below the rim. Neither crosses (the feet are on the convex
    /// side of the rim, or along its axis), and both are first crossings: it is built.
    #[test]
    fn a_chamfer_of_6_around_a_hole_of_radius_5_is_not_refused() {
        let k = Kernel::default();
        let edge = rim(90.0);
        let at = span_of(&edge, 0.2);
        let (_, r) = radial(&edge, at.m);
        let plate = station(
            &k,
            &plane(),
            &edge,
            6.0,
            at,
            [11.0 * r[0], 11.0 * r[1], 0.0],
            r,
        );
        assert_eq!((plate.crossing, plate.first), (Proof::Holds, Proof::Holds));
        let wall = cylinder(&k, -20.0, 25.0, 0.0);
        let on_wall = station(
            &k,
            &wall,
            &edge,
            6.0,
            at,
            [R * r[0], R * r[1], -6.0],
            [0.0, 0.0, -1.0],
        );
        assert_eq!(
            (on_wall.crossing, on_wall.first),
            (Proof::Holds, Proof::Holds)
        );
        for t in [-1.0, 0.0, 1.0] {
            let (_, rt) = radial(&edge, at.m + at.delta * t);
            assert!(holds(
                at_t(plate.foot.point, t),
                [11.0 * rt[0], 11.0 * rt[1], 0.0]
            ));
            assert!(holds(
                at_t(on_wall.foot.point, t),
                [R * rt[0], R * rt[1], -6.0]
            ));
        }
    }

    /// A boss of radius 5 chamfered inward on its top: at 6 the foot is past the axis, where
    /// the stations' planes cross ((S − C) · C″ / |C′|² = 6 · 5 / 25 = 1.2): refused. At 4 it
    /// is 0.8: built.
    #[test]
    fn a_chamfer_past_the_axis_of_a_boss_crosses() {
        let k = Kernel::default();
        let edge = rim(90.0);
        let at = span_of(&edge, 0.2);
        let (_, r) = radial(&edge, at.m);
        let inward = [-r[0], -r[1], 0.0];
        let past = station(&k, &plane(), &edge, 6.0, at, [-r[0], -r[1], 0.0], inward);
        assert_eq!(past.first, Proof::Holds);
        assert_eq!(past.crossing, Proof::Fails);
        let short = station(&k, &plane(), &edge, 4.0, at, [r[0], r[1], 0.0], inward);
        assert_eq!((short.crossing, short.first), (Proof::Holds, Proof::Holds));
    }

    /// A line on a cylinder of radius 5 along its axis, setback 5: the section is the circle,
    /// at distance `10 sin(θ/2)` from the edge, d at 60 and 300 degrees. The one at 60 is
    /// the first crossing; the one at 300 is not (the distance passes 10 at 180 and comes
    /// back), and its proof must not hold.
    #[test]
    fn only_the_first_root_on_a_cylinder_is_the_first_crossing() {
        let k = Kernel::default();
        let cyl = cylinder(&k, -10.0, 20.0, -45.0);
        let line = BSplineCurve::create_line_segment(
            3,
            Point3::new(R, 0.0, -2.0),
            Point3::new(R, 0.0, 2.0),
        )
        .unwrap();
        let edge = NurbsCurve::of(&line).unwrap();
        let at = span_of(&edge, 0.1);
        let c = edge_at(&edge, at.m).unwrap().unwrap()[0];
        let proj = enclose_projection(&k, &cyl, &edge, at, uv_of(&cyl, c), [0, 0])
            .unwrap()
            .unwrap();
        let into = [0.0, 1.0, 0.0];
        let backward = [0.0, -1.0, 0.0];
        for (deg, want) in [(60.0_f64, Proof::Holds), (300.0, Proof::NotProved)] {
            let a = deg.to_radians();
            let guess = [R * det::cos(a), R * det::sin(a), c[2]];
            let foot = enclose_foot(&k, &cyl, &edge, R, at, uv_of(&cyl, guess))
                .unwrap()
                .unwrap();
            assert!(
                holds(at_t(foot.point, 0.0), guess),
                "{deg}: {:?}",
                foot.point
            );
            let got =
                first_crossing(&k, &cyl, &edge, Ivl::from(R), at, &foot, &proj, into).unwrap();
            assert_eq!(got, want, "{deg}");
            // the face on the other side of the edge: not this root's
            let other =
                first_crossing(&k, &cyl, &edge, Ivl::from(R), at, &foot, &proj, backward).unwrap();
            assert_eq!(other, Proof::NotProved, "{deg} backward");
            // a tube of another span, or another setback, proves nothing here
            let shifted = Span {
                m: at.m + 0.1 * at.delta,
                ..at
            };
            assert_eq!(
                first_crossing(&k, &cyl, &edge, Ivl::from(R), shifted, &foot, &proj, into).unwrap(),
                Proof::NotProved
            );
            assert_eq!(
                first_crossing(&k, &cyl, &edge, Ivl::from(R + 0.1), at, &foot, &proj, into)
                    .unwrap(),
                Proof::NotProved
            );
            assert_eq!(
                crossing(&k, &edge, &foot, shifted).unwrap(),
                Proof::NotProved
            );
        }
    }

    /// The chord on the hemisphere rim: its tube holds the equal setback d with
    /// `c² = 2 d² − d³ / 5`, and both feet's closed forms.
    #[test]
    fn a_chord_s_tube_on_the_hemisphere_rim() {
        let k = Kernel::default();
        let edge = rim(90.0);
        let (fl, bl) = (plane(), ball(&k));
        let at = span_of(&edge, 0.002);
        let (_, r) = radial(&edge, at.m);
        let d = 1.5_f64;
        let c = (2.0 * d * d - d * d * d / R).sqrt();
        let beta = det::asin(0.5 * d / R);
        let ball_foot = |r: [f64; 3]| {
            let rad = R - d * det::sin(beta);
            [rad * r[0], rad * r[1], d * det::cos(beta)]
        };
        let x_m = [
            uv_of(&fl, [(R - d) * r[0], (R - d) * r[1], 0.0]),
            uv_of(&bl, ball_foot(r)),
        ];
        let tube = enclose_chord(&k, [&fl, &bl], &edge, c, at, x_m, d)
            .unwrap()
            .unwrap();
        for t in [-1.0, 0.0, 1.0] {
            let di = tube.d.at(t);
            assert!(di.lo <= d && d <= di.hi && width(di) < 1e-9, "{t}: {di:?}");
            let (_, rt) = radial(&edge, at.m + at.delta * t);
            assert!(holds(
                at_t(tube.feet[0].point, t),
                [(R - d) * rt[0], (R - d) * rt[1], 0.0]
            ));
            assert!(holds(at_t(tube.feet[1].point, t), ball_foot(rt)));
        }
        // the first crossing of each foot, its d the tube's
        let dr = tube.d.range();
        for (face, foot, into) in [
            (&fl, &tube.feet[0], [-r[0], -r[1], 0.0]),
            (&bl, &tube.feet[1], [0.0, 0.0, 1.0]),
        ] {
            let cm = edge_at(&edge, at.m).unwrap().unwrap()[0];
            let proj = enclose_projection(&k, face, &edge, at, uv_of(face, cm), [0, 0])
                .unwrap()
                .unwrap();
            assert_eq!(
                first_crossing(&k, face, &edge, dr, at, foot, &proj, into).unwrap(),
                Proof::Holds
            );
        }
    }

    /// The sides a face lies on of the knot lines or domain ends its edge's (u, v) is on: per
    /// parameter, the sign from the edge toward the foot where the edge is on a knot, else 0
    /// (what the setback tracer reads off the face's domain).
    fn sides_for(face: &Nurbs, edge_uv: [f64; 2], foot_uv: [f64; 2]) -> [i32; 2] {
        let on_knot = |knots: &[f64], x: f64| {
            knots
                .iter()
                .any(|&kn| (kn - x).abs() <= 1e-9 * (1.0 + x.abs()))
        };
        let side = |knots: &[f64], i: usize| {
            if on_knot(knots, edge_uv[i]) {
                if foot_uv[i] > edge_uv[i] {
                    1
                } else {
                    -1
                }
            } else {
                0
            }
        };
        [side(&face.u, 0), side(&face.v, 1)]
    }

    /// A body's edges `pick` names (by the edge's point at its first piece's middle), each on
    /// each of its faces: the foot at `guess`'s setback, from `guess`'s start, on the face's
    /// side `guess` gives, over a tenth of the edge's first piece. Every proof must hold, and
    /// the foot is at its setback from the edge in the station's plane.
    fn every_station_holds(
        k: &Kernel,
        body: &crate::topology::Brep,
        pick: fn([f64; 3]) -> bool,
        guess: fn([f64; 3], bool) -> ([f64; 3], [f64; 3], f64),
    ) -> (usize, usize) {
        let mut proved = 0;
        let mut on_a_knot = 0;
        for &e in body.edge_list() {
            let ed = body.edge(e).unwrap();
            let Some(bs) = ed.curve.as_ref().unwrap().b_spline_base() else {
                continue;
            };
            let edge = NurbsCurve::of(bs).unwrap();
            let (a0, a1) = (
                knot(&edge.u, edge.p as isize),
                knot(&edge.u, edge.p as isize + 1),
            );
            let at = Span {
                m: 0.5 * (a0 + a1),
                delta: 0.1 * (a1 - a0),
            };
            let [c, c1, _] = edge_at(&edge, at.m).unwrap().unwrap();
            if !pick(c) {
                continue;
            }
            for f in crate::topology::edge::faces(body, e, None).unwrap() {
                let surface = body.face(f).unwrap().surface.as_ref().unwrap();
                let face = Nurbs::of(&as_b_spline(k, surface).unwrap().unwrap()).unwrap();
                let plane = surface.is_kind_of(Plane::TYPE).unwrap();
                let (g, into, d) = guess(c, plane);
                let (xe, xf) = (uv_of(&face, c), uv_near(&face, g));
                let what = format!("edge {e:?} face {f:?} plane {plane}");
                let foot = enclose_foot(k, &face, &edge, d, at, xf)
                    .unwrap()
                    .expect(&what);
                let sides = sides_for(&face, xe, xf);
                let proj = enclose_projection(k, &face, &edge, at, xe, sides)
                    .unwrap()
                    .expect(&what);
                assert_eq!(
                    crossing(k, &edge, &foot, at).unwrap(),
                    Proof::Holds,
                    "{what}"
                );
                let first =
                    first_crossing(k, &face, &edge, Ivl::from(d), at, &foot, &proj, into).unwrap();
                assert_eq!(first, Proof::Holds, "{what} sides {sides:?}");
                // the foot's box holds a point at its setback in the station's plane: its
                // distance and its offset along C' enclose d and 0
                let p = at_t(foot.point, 0.0);
                let ci = |x: f64| Ivl::from(x);
                let g = V3 {
                    x: p.x - ci(c[0]),
                    y: p.y - ci(c[1]),
                    z: p.z - ci(c[2]),
                };
                let dist2 = dot_i(g, g);
                let along = dot_i(
                    g,
                    V3 {
                        x: ci(c1[0]),
                        y: ci(c1[1]),
                        z: ci(c1[2]),
                    },
                );
                assert!(dist2.lo <= d * d && d * d <= dist2.hi, "{what}: {dist2:?}");
                assert!(along.lo <= 0.0 && 0.0 <= along.hi, "{what}: {along:?}");
                proved += 1;
                // on a knot line or domain end: proved only one-sided; with no side, not proved
                if sides != [0, 0] {
                    on_a_knot += 1;
                    let blind = enclose_projection(k, &face, &edge, at, xe, [0, 0]).unwrap();
                    let holds = blind.is_some_and(|pj| {
                        first_crossing(k, &face, &edge, Ivl::from(d), at, &foot, &pj, into).unwrap()
                            == Proof::Holds
                    });
                    assert!(!holds, "{what}: proved with no side");
                }
            }
        }
        (proved, on_a_knot)
    }

    /// The hemisphere of radius 5 as a boolean builds it (a ball cut by a box at z = 0), its
    /// rim on the ball's knot line v = 1/2 and on the flat: 2 on the flat, 1 on the ball, every
    /// proof holds; the ball's foot is at radius 4.9, height 3 sqrt(11) / 10.
    #[test]
    fn a_boolean_hemisphere_s_rim_on_the_ball_s_knot_line_is_proved() {
        use crate::boolean::api_brep::boolean_intersection;
        use crate::primitive::api_primitives::{create_box, create_sphere};
        let mut k = Kernel::default();
        for z in [0.0, 1.0] {
            let ball = create_sphere(&mut k, Point3::ZERO, R).unwrap();
            let half = create_box(&mut k, Point3::new(-20.0, -20.0, z), 40.0, 40.0, 20.0).unwrap();
            let cap = boolean_intersection(&mut k, ball, half).unwrap();
            let rim: fn([f64; 3]) -> bool = if z == 0.0 {
                |c| c[2].abs() < 1e-9 && (dot3(c, c).sqrt() - R).abs() < 1e-9
            } else {
                |c| (c[2] - 1.0).abs() < 1e-9 && (dot3(c, c).sqrt() - R).abs() < 1e-9
            };
            let guess: fn([f64; 3], bool) -> ([f64; 3], [f64; 3], f64) = |c, plane| {
                let rho = (c[0] * c[0] + c[1] * c[1]).sqrt();
                let r = [c[0] / rho, c[1] / rho, 0.0];
                if plane {
                    (
                        [c[0] - 2.0 * r[0], c[1] - 2.0 * r[1], c[2]],
                        [-r[0], -r[1], 0.0],
                        2.0,
                    )
                } else {
                    // up the meridian from the rim: its unit tangent there
                    let t = [-c[2] / R * r[0], -c[2] / R * r[1], rho / R];
                    ([c[0] + t[0], c[1] + t[1], c[2] + t[2]], t, 1.0)
                }
            };
            let (n, knots) = every_station_holds(&k, &cap, rim, guess);
            // the rim's edges, each on the ball and on the flat; at z = 0 the ball's on its knot
            assert!(n >= 4, "z {z}: {n} stations");
            if z == 0.0 {
                assert!(knots >= 2, "z {z}: {knots} on the ball's knot line");
            }
        }
    }

    /// A cylinder of radius 5 and height 10: its end rims lie on the side's domain ends v = 0
    /// and v = 10. 1 on the caps and 1 along the side: every proof holds.
    #[test]
    fn a_cylinder_s_end_rims_on_its_domain_ends_are_proved() {
        use crate::primitive::api_primitives::create_cylinder;
        let mut k = Kernel::default();
        let cyl = create_cylinder(&mut k, Point3::ZERO, R, 10.0).unwrap();
        let n = every_station_holds(
            &k,
            &cyl,
            |c| {
                (c[2].abs() < 1e-9 || (c[2] - 10.0).abs() < 1e-9)
                    && (c[0] * c[0] + c[1] * c[1]).sqrt() > 1.0
            },
            |c, plane| {
                let rho = (c[0] * c[0] + c[1] * c[1]).sqrt();
                let r = [c[0] / rho, c[1] / rho, 0.0];
                if plane {
                    ([c[0] - r[0], c[1] - r[1], c[2]], [-r[0], -r[1], 0.0], 1.0)
                } else {
                    let up = if c[2] > 5.0 { -1.0 } else { 1.0 };
                    ([c[0], c[1], c[2] + up], [0.0, 0.0, up], 1.0)
                }
            },
        );
        let (n, knots) = n;
        assert!(n >= 4, "{n} stations");
        assert!(knots >= 2, "{knots} on the side's domain ends");
    }

    /// A D-bar: the cylinder of radius 5 cut through its axis by the plane x = 0. Its straight
    /// edges lie on the side's knot lines (at 90 and 270 degrees). 1 on the flat (toward the
    /// axis) and 1 round the side (the chord 1 of the circle, at 2 asin(1 / 10) from the edge):
    /// every proof holds.
    #[test]
    fn a_d_bar_s_straight_edge_on_a_knot_line_is_proved() {
        use crate::boolean::api_brep::boolean_intersection;
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        let mut k = Kernel::default();
        let cyl = create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), R, 10.0).unwrap();
        let half = create_box(&mut k, Point3::new(0.0, -20.0, -20.0), 20.0, 40.0, 40.0).unwrap();
        let bar = boolean_intersection(&mut k, cyl, half).unwrap();
        let n = every_station_holds(
            &k,
            &bar,
            |c| c[0].abs() < 1e-9 && (c[1].abs() - R).abs() < 1e-9,
            |c, plane| {
                let side = c[1].signum();
                if plane {
                    ([0.0, c[1] - side, c[2]], [0.0, -side, 0.0], 1.0)
                } else {
                    let th = 2.0 * det::asin(0.1_f64);
                    (
                        [R * det::sin(th), side * R * det::cos(th), c[2]],
                        [1.0, 0.0, 0.0],
                        1.0,
                    )
                }
            },
        );
        let (n, knots) = n;
        assert!(n >= 4, "{n} stations");
        assert!(knots >= 2, "{knots} on the side's knot lines");
    }

    /// The first crossing does not depend on the span's length: on the hemisphere's flat, at a
    /// tenth, a fifth and a third of the rim's piece, it holds (the proof halves the span into
    /// sub-spans with their own corridors).
    #[test]
    fn the_first_crossing_holds_whatever_the_span_s_length() {
        let k = Kernel::default();
        let edge = rim(90.0);
        let fl = plane();
        let mut proved = 0;
        for frac in [0.1, 0.2, 1.0 / 3.0] {
            let at = span_of(&edge, frac);
            let (c, r) = radial(&edge, at.m);
            let Some(foot) = enclose_foot(
                &k,
                &fl,
                &edge,
                2.0,
                at,
                uv_of(&fl, [3.0 * r[0], 3.0 * r[1], 0.0]),
            )
            .unwrap() else {
                continue;
            };
            let Some(proj) = enclose_projection(&k, &fl, &edge, at, uv_of(&fl, c), [0, 0]).unwrap()
            else {
                continue;
            };
            let first = first_crossing(
                &k,
                &fl,
                &edge,
                Ivl::from(2.0),
                at,
                &foot,
                &proj,
                [-r[0], -r[1], 0.0],
            )
            .unwrap();
            assert_eq!(first, Proof::Holds, "a span of {frac} of the piece");
            proved += 1;
        }
        assert_eq!(proved, 3, "every span's tubes proved");
    }

    /// The edge x = 5, y = 0 along z, where a fin (the plane y = 0, x from 0 to 20) stands on
    /// the cylinder of radius 5 about z, and the fin's `face` as a B-spline.
    fn fin_on_cylinder(k: &Kernel) -> (Nurbs, Nurbs, NurbsCurve) {
        let cyl = cylinder(k, -10.0, 20.0, -45.0);
        let fin = Nurbs::of(
            &BSplineSurface::create_bilinear_surface(
                Point3::new(0.0, 0.0, -3.0),
                Point3::new(20.0, 0.0, -3.0),
                Point3::new(0.0, 0.0, 3.0),
                Point3::new(20.0, 0.0, 3.0),
            )
            .unwrap(),
        )
        .unwrap();
        let line = BSplineCurve::create_line_segment(
            3,
            Point3::new(R, 0.0, -2.0),
            Point3::new(R, 0.0, 2.0),
        )
        .unwrap();
        (cyl, fin, NurbsCurve::of(&line).unwrap())
    }

    /// The sign of `face`'s `S_u × S_v` at the point `p` of it along `dir`: the wedge's side
    /// along the B-spline's normal where the wedge lies along `dir` (read off the
    /// parametrisation, not off the proof).
    fn side_along(face: &Nurbs, p: [f64; 3], dir: [f64; 3]) -> f64 {
        let pf = face_at(face, uv_of(face, p), 1);
        let n = cross3(f64_v(pf.at(1, 0)), f64_v(pf.at(0, 1)));
        let c = dot3(n, dir);
        assert!(c.abs() > 0.5 * dot3(n, n).sqrt() * dot3(dir, dir).sqrt());
        c.signum()
    }

    /// A chamfer of setbacks between a fin and the cylinder it stands on: the edge x = 5,
    /// y = 0 on the cylinder of radius 5 about z, the fin the plane y = 0 beyond it (x > 5),
    /// the wedge the air between the fin and the cylinder counter-clockwise from it. In the
    /// station's plane (z constant), the fin's foot at setback `d1` is `F_p = (5 + d1, 0, z)`
    /// and the cylinder's at `d2` is `F_c = 5 (cos θ, sin θ, z / 5)` with the chord from the
    /// edge `10 sin(θ / 2) = d2`. Along the cylinder's outward normal (the wedge's side),
    /// `(F_p − F_c) · (cos θ, sin θ, 0) = (5 + d1) cos θ − 5`: the chord leaves the cylinder
    /// iff `(5 + d1) cos θ > 5`. With `cos θ = 1 − 2 sin²(θ / 2) = 1 − d2² / 50` the threshold
    /// is `d2* = 10 sqrt(d1 / (2 (5 + d1)))`; at `d1 = 5`, `d2* = 5` (θ* = 60 degrees). At
    /// `d2 = 4.5`, `cos θ = 0.595` and the margin `10 · 0.595 − 5 = 0.95`: it holds; at
    /// `d2 = 5.5`, `cos θ = 0.395` and `10 · 0.395 − 5 = −1.05`: it fails at every station.
    /// On the fin, along +y (the wedge's side), `(F_c − F_p) · (0, 1, 0) = 5 sin θ > 0`: it
    /// holds at both.
    #[test]
    fn a_chord_into_the_cylinder_past_its_tangency_fails() {
        let k = Kernel::default();
        let (cyl, fin, edge) = fin_on_cylinder(&k);
        let at = span_of(&edge, 0.1);
        let c = edge_at(&edge, at.m).unwrap().unwrap()[0];
        let d1 = 5.0_f64;
        // the threshold, in closed form
        let star = 10.0 * (d1 / (2.0 * (5.0 + d1))).sqrt();
        assert!((star - 5.0).abs() < 1e-15);
        let sigma_c = side_along(&cyl, [R, 0.0, c[2]], [1.0, 0.0, 0.0]);
        let sigma_p = side_along(&fin, [R + 1.0, 0.0, c[2]], [0.0, 1.0, 0.0]);
        for (d2, want) in [(4.5_f64, Proof::Holds), (5.5, Proof::Fails)] {
            let theta = 2.0 * det::asin(d2 / 10.0);
            let cos_t = 1.0 - d2 * d2 / 50.0;
            assert!((det::cos(theta) - cos_t).abs() < 1e-14);
            let margin = (5.0 + d1) * cos_t - 5.0;
            assert_eq!(margin > 0.0, want == Proof::Holds, "{d2}: {margin}");
            let on_cyl = [R * det::cos(theta), R * det::sin(theta), c[2]];
            let foot_c = enclose_foot(&k, &cyl, &edge, d2, at, uv_of(&cyl, on_cyl))
                .unwrap()
                .unwrap();
            let foot_p = enclose_foot(&k, &fin, &edge, d1, at, uv_of(&fin, [R + d1, 0.0, c[2]]))
                .unwrap()
                .unwrap();
            for t in [-1.0, 0.0, 1.0] {
                let z = edge_at(&edge, at.m + at.delta * t).unwrap().unwrap()[0][2];
                assert!(holds(at_t(foot_c.point, t), [on_cyl[0], on_cyl[1], z]));
                assert!(holds(at_t(foot_p.point, t), [R + d1, 0.0, z]));
            }
            assert_eq!(
                chord_leaves(&k, &cyl, &foot_c, &foot_p, sigma_c, at).unwrap(),
                want,
                "{d2} on the cylinder"
            );
            assert_eq!(
                chord_leaves(&k, &fin, &foot_p, &foot_c, sigma_p, at).unwrap(),
                Proof::Holds,
                "{d2} on the fin"
            );
            // the wedge on the other side: the opposite
            let other = match want {
                Proof::Holds => Proof::Fails,
                _ => Proof::Holds,
            };
            assert_eq!(
                chord_leaves(&k, &cyl, &foot_c, &foot_p, -sigma_c, at).unwrap(),
                other,
                "{d2} reversed"
            );
            // feet of another span prove nothing here
            let shifted = Span {
                m: at.m + 0.1 * at.delta,
                ..at
            };
            assert_eq!(
                chord_leaves(&k, &cyl, &foot_c, &foot_p, sigma_c, shifted).unwrap(),
                Proof::NotProved
            );
        }
    }

    /// The gouge between stations: a twisted plate on the edge x = 5, y = 0 of the cylinder of
    /// radius 5 about z. The plate is the Bezier patch of degree (1, 2) whose u = 0 row is the
    /// edge, `(5, 0, z_k)`, and whose u = 1 row is `(5 + 10 cos φ_k, 10 sin φ_k, z_k)`,
    /// `z_k = −3, 0, 3` (z = 6 v − 3, linear in v), `φ_k = 30, −60, 30` degrees. At each v
    /// its u line is the ray from `(5, 0, z)` along
    /// `w(v) = (1 − v)² e(30°) + 2 v (1 − v) e(−60°) + v² e(30°)`,
    /// at the angle φ(v) of w, in the station's plane z: the plate's
    /// foot at setback 5 is `(5, 0, z) + 5 w / |w|` (|w| ≥ cos 45°, the ray is 7.07 long at
    /// least), and the cylinder's at 5 is at θ = 60 degrees (`10 sin(θ / 2) = 5`). Along the
    /// cylinder's outward normal, `g_c = 5 cos θ + 5 cos(φ − θ) − 5 = 5 cos(φ − 60°) − 2.5`,
    /// positive iff φ is in (0, 120) degrees. φ < 0 where
    /// `w_y = sin 30° (1 − 2q) + 2q sin(−60°) < 0`, `q = v (1 − v)`:
    /// `q > sin 30° / (2 (sin 30° + sin 60°)) = 0.183`, v in
    /// (0.2412, 0.7588). The span is z in [−2.4, 2.4], v in [0.1, 0.9]: at its ends
    /// `w = 0.82 e(30°) + 0.18 e(−60°)`, φ = 17.6 degrees, `g_c = 1.19 > 0`, so the point
    /// condition holds at both end stations; at its middle φ = −15 degrees (w bisects
    /// e(30°) and e(−60°)), `g_c = 5 cos 75° − 2.5 = −1.21`. On the end sub-spans v in
    /// [0.1, 0.15] (φ ≥ 11.1 degrees) and [0.85, 0.9] the chord leaves the cylinder; on the
    /// middle one, v in [0.45, 0.55] (φ ≤ −14.4 degrees), it enters it at every station; on
    /// v in [0.18, 0.3], across the sign change, its range holds 0 but its end v = 0.3 lies in
    /// the dip, proved there at its one t: it fails; over the whole span its middle fails. On
    /// the plate, along the side of the cylinder's foot,
    /// `(F_c − F_p) · (−sin φ, cos φ, 0) = 5 (sin(60° − φ) + sin φ) = 5 cos(30° − φ)`,
    /// above 0 for φ in (−60, 120) degrees: it holds on every sub-span.
    #[test]
    fn a_chord_that_dips_into_its_support_inside_a_span_fails_at_a_station_in_the_dip() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
        let k = Kernel::default();
        let cyl = cylinder(&k, -10.0, 20.0, -45.0);
        let (a, d) = (10.0, 5.0);
        let phis = [30.0_f64, -60.0, 30.0].map(f64::to_radians);
        let zs = [-3.0, 0.0, 3.0];
        let mut cps = Vec::new();
        for far in [false, true] {
            for (phi, z) in phis.iter().zip(zs) {
                cps.push(if far {
                    Point3::new(R + a * det::cos(*phi), a * det::sin(*phi), z)
                } else {
                    Point3::new(R, 0.0, z)
                });
            }
        }
        let plate = Nurbs::of(
            &BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 1,
                v_degree: 2,
                control_points: &cps,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[2, 2],
                v_multiplicities: &[3, 3],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        )
        .unwrap();
        let line = BSplineCurve::create_line_segment(
            3,
            Point3::new(R, 0.0, -3.0),
            Point3::new(R, 0.0, 3.0),
        )
        .unwrap();
        let edge = NurbsCurve::of(&line).unwrap();
        // the ruling's direction and angle at the edge's s, in closed form
        let w_at = |s: f64| {
            let z = edge_at(&edge, s).unwrap().unwrap()[0][2];
            let v = (z + 3.0) / 6.0;
            let b = [(1.0 - v) * (1.0 - v), 2.0 * v * (1.0 - v), v * v];
            let w = (0..3).fold([0.0, 0.0], |acc, i| {
                [
                    acc[0] + b[i] * det::cos(phis[i]),
                    acc[1] + b[i] * det::sin(phis[i]),
                ]
            });
            (z, v, w, det::atan2(w[1], w[0]))
        };
        let theta = 60.0_f64.to_radians();
        let g_c = |phi: f64| 5.0 * det::cos(phi - theta) - 2.5;
        let at = span_of(&edge, 0.8);
        // the span is v in [0.1, 0.9], its ends' point condition holds, its middle's fails
        for (t, v_want, holds_there) in [(-1.0, 0.1, true), (0.0, 0.5, false), (1.0, 0.9, true)] {
            let (_, v, _, phi) = w_at(at.m + at.delta * t);
            assert!((v - v_want).abs() < 1e-12, "{t}: {v}");
            assert_eq!(g_c(phi) > 0.0, holds_there, "{t}: {phi} {}", g_c(phi));
        }
        let q = 0.5 / (2.0 * (0.5 + 0.75_f64.sqrt()));
        let root = 0.5 * (1.0 - (1.0 - 4.0 * q).sqrt());
        assert!((root - 0.2412).abs() < 1e-4, "{root}");
        let sub = |t0: f64, t1: f64| Span {
            m: at.m + at.delta * 0.5 * (t0 + t1),
            delta: at.delta * 0.5 * (t1 - t0),
        };
        let sigma_c = side_along(&cyl, [R, 0.0, 0.0], [1.0, 0.0, 0.0]);
        let (_, _, _, phi_m) = w_at(at.m);
        let sigma_p = side_along(
            &plate,
            [R + det::cos(phi_m), det::sin(phi_m), 0.0],
            [-det::sin(phi_m), det::cos(phi_m), 0.0],
        );
        let try_feet = |span: Span| {
            let (z, _, w, _) = w_at(span.m);
            let l = (w[0] * w[0] + w[1] * w[1]).sqrt();
            let on_plate = [R + d * w[0] / l, d * w[1] / l, z];
            let on_cyl = [R * det::cos(theta), R * det::sin(theta), z];
            let fp = enclose_foot(&k, &plate, &edge, d, span, uv_of(&plate, on_plate)).unwrap()?;
            let fc = enclose_foot(&k, &cyl, &edge, d, span, uv_of(&cyl, on_cyl)).unwrap()?;
            assert!(holds(at_t(fp.point, 0.0), on_plate), "{span:?}");
            assert!(holds(at_t(fc.point, 0.0), on_cyl), "{span:?}");
            Some((fp, fc))
        };
        let feet = |span: Span| {
            try_feet(span).unwrap_or_else(|| panic!("the feet are enclosed over {span:?}"))
        };
        for (t0, t1, want) in [
            (-1.0, -0.875, Proof::Holds),
            (-0.125, 0.125, Proof::Fails),
            (0.875, 1.0, Proof::Holds),
        ] {
            let span = sub(t0, t1);
            let (fp, fc) = feet(span);
            assert_eq!(
                chord_leaves(&k, &cyl, &fc, &fp, sigma_c, span).unwrap(),
                want,
                "[{t0}, {t1}] on the cylinder"
            );
            assert_eq!(
                chord_leaves(&k, &plate, &fp, &fc, sigma_p, span).unwrap(),
                Proof::Holds,
                "[{t0}, {t1}] on the plate"
            );
        }
        // a sub-span across the sign change (v = 0.2412 is t = -0.647), v in [0.18, 0.30]: its
        // range holds 0, and its end at v = 0.30 lies in the dip (g_c = 5 cos(phi - 60°) - 2.5
        // < 0 there), proved at that one station: it fails
        let span = sub(-0.8, -0.5);
        let (_, _, _, phi_end) = w_at(span.m + span.delta);
        assert!(g_c(phi_end) < -0.1, "{}", g_c(phi_end));
        let (fp, fc) = feet(span);
        assert_eq!(
            chord_leaves(&k, &cyl, &fc, &fp, sigma_c, span).unwrap(),
            Proof::Fails
        );
        // the whole span: its ends hold and its middle (v = 0.5, g_c = -1.21) does not: proved
        // to fail at the middle station, where its tubes are enclosed over so long a span
        if let Some((fp, fc)) = try_feet(at) {
            assert_eq!(
                chord_leaves(&k, &cyl, &fc, &fp, sigma_c, at).unwrap(),
                Proof::Fails
            );
        }
    }

    /// The 5 x 5 preconditioner inverts.
    #[test]
    fn the_five_by_five_inverse_inverts() {
        let cols: [[f64; 5]; 5] = core::array::from_fn(|j| {
            core::array::from_fn(|i| {
                if i == j {
                    2.0
                } else {
                    0.1 * (i + 2 * j) as f64
                }
            })
        });
        let inv = inverse_of_columns5(&cols).unwrap();
        for i in 0..5 {
            for j in 0..5 {
                let s: f64 = (0..5).map(|m| inv[i][m] * cols[j][m]).sum();
                let want = if i == j { 1.0 } else { 0.0 };
                assert!((s - want).abs() < 1e-13, "{i} {j}: {s}");
            }
        }
        assert!(inverse_of_columns5(&[[0.0; 5]; 5]).is_none());
        // the anti-diagonal: every column needs a row swap
        let anti: [[f64; 5]; 5] = core::array::from_fn(|j| {
            core::array::from_fn(|i| if i + j == 4 { 1.0 + j as f64 } else { 0.0 })
        });
        let inv = inverse_of_columns5(&anti).unwrap();
        for i in 0..5 {
            for j in 0..5 {
                let s: f64 = (0..5).map(|m| inv[i][m] * anti[j][m]).sum();
                let want = if i == j { 1.0 } else { 0.0 };
                assert!((s - want).abs() < 1e-14, "{i} {j}: {s}");
            }
        }
    }
}
