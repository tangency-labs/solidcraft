//! One slope along the side at every joint: what a side's functions take so that its rows leave each
//! joint of the edge as they reach it, and the strip has no crease there.
//!
//! Not upstream.
//!
//! **The crease.** `T_1 = -α N_u + β E' + ...` and `T_2` hold the edge's derivatives, because the
//! neighbour's field does: a plane's `N_u` is `n × E'` and a sphere's `E' × r`. Where the edge's
//! curvature jumps (a line running into an arc, two splines of one tangent), `N_us` jumps by
//! `n × ΔE''`, so `T_1` keeps its value and changes its slope along the side, `ΔT_1' = -α ΔN_us`.
//! The strip is `S(u, t) = Σ_j B_j(t) T_j(u) + (the rows behind)`, and the rows behind, the cage's,
//! change no slope there. So `S_u` jumps by `B_1(t) ΔT_1' + B_2(t) ΔT_2'`: 0 at the edge and at the
//! strip's far side, and along the neighbour's tangent plane between them, out of which the sheet has
//! turned by then. The normal breaks. A cylinder's `N^h_u` is its axis whatever the edge's weight, so
//! there `T_1` over the weight changes its slope where the weight does (two arcs). The other fields (a
//! cone's rulings, a rotation, the neighbour's own rows) hold the weight and not `E'`: without a lean
//! they have no such jump.
//!
//! **It is only the parametrization.** `σ_t = β` and `μ_t = -α` ([`super::targets`]) are free
//! functions along the side, so their slopes are free on each side of a joint. One neighbour's
//! `S(u, t)` is `N(x(u, t))` to the order asked, `x = x_0 + t x_1 + t² x_2 / 2` a path in the
//! neighbour's own smooth parameters. With `x_0` of one speed, `T_1 = N' x_1` has one slope when `x_1`
//! has, and then `T_2 = N''(x_1, x_1) + N' x_2` has one when `x_2` has:
//! `ΔT_2' = N' Δx_2'`, along the tangent plane again. So `ΔT_1'` is a combination of `N_u` and `E'`,
//! which `α'` and `β'` take up, and `ΔT_2'` one that `δ'` and `γ'` take up. G1 and G2 hold as they
//! did, as they do for any `α, β, γ, δ`: exact order and no crease do not conflict beside one face.
//! They do where two faces meet at the joint and `n'` differs across it: `T_1 · n = 0` gives
//! `T_1' · n = -T_1 · n'`, which no choice changes. That part of the jump stays.
//!
//! **One slope, measured in space.** A rational row is `T^h = w Ť`, and the whole face carries `w`
//! ([`super::strip`], One homogeneous factor), so what must be one is `Ť' = (T^h' - T^h w' / w) / w`.
//! Where the edge's speed along the side changes by a factor `c` at the joint, `S_u` at the edge does
//! too, and the rows follow it: `Ť'` after the joint is `c` times `Ť'` before it. Then `S_u` keeps
//! its direction as far as the exact rows reach. The rows behind them do not follow, so a joint
//! where the speed jumps keeps a crease of its own: where a joint is put on the side decides that.
//!
//! **Where the change is made.** Each side takes a part of the jump. A function that changes its
//! slope by `s` at the joint `v` adds `s b(u)`, with `b(v) = 0`, `b'(v) = 1`, and `b` run out a length
//! `ℓ` away. `ℓ` is the least of
//! - the way to the next joint, vertex, cut or end of the side. A break that is none of these (a face's
//!   end) is passed, as a run passes it;
//! - the fade length there, one cage span;
//! - `|T_1| / |ΔT_1'|` and `α_min / |Δα'|`, `α_min` the least coefficient of `α` on the way: the change
//!   is then a part of the pull itself, and `α` stays positive (`b`'s coefficients are at most `ℓ / 3`
//!   and at most two changes overlap, so `α` keeps a third of `α_min`).
//!
//! The two sides share the jump in proportion to their lengths, `ℓ_l : ℓ_r`, so both bend the row
//! alike, by about `ΔT_1' / (ℓ_l + ℓ_r)`: a short piece is not bent sharply to spare a long one. All of
//! it scales with the part.
//!
//! `b` is cubic. Run out where the way ends, it is the Hermite function, with no knot of its own;
//! run out before that, or at a corner of two attached sides, whose jets to second order are solved
//! already, it is the B-spline of the knots `v, v, v, m, v ± ℓ` (`m` the middle), which leaves flat to
//! second order. Its two knots go onto a place of the side they lie beside, as a fade's end does. A
//! length so short that they would leave a span thinner than [`SETTLE`] of the cage's is not used:
//! the other side of the joint takes the whole jump. Where both are that short (an arc of a radius
//! below a thirtieth of a cage span) the slope stays as it was.
//!
//! A jump within the rounding of its terms (`γ_n` over their sizes, each derivative of a spline
//! lifting its coefficients' rounding by the degree over the span) is none, and adds nothing.
//!
//! Deviations: none (no upstream counterpart). Every loop runs over the stretches, their joints and
//! their knots.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use crate::error::{Result, SolidError};
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::funcs_basic::CurveFunction;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{gamma, CPoint, NOW};

use super::chain::SETTLE;
use super::field::{coord, fsum, join, knots_of_multiplicity, lin4, ops};
use super::targets::{base2, l1, l4, parallel, span, End, EndValues, Frame, Functions, Rows};

const OP: &str = "nurbs::srf_attach::slopes";

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// One stretch as its rows are about to be built: its field, its end values, its functions, and what
/// is added to `T_1` and `T_2` beside them (the fades).
pub(super) struct Stretch {
    pub(super) rows: Rows,
    pub(super) start: EndValues,
    pub(super) end: EndValues,
    pub(super) f: Functions,
    pub(super) fixed: [Vec<Curve>; 2],
    pub(super) fades: [f64; 2],
    pub(super) order: usize,
}

/// What lies at the vertex between two stretches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Between {
    /// A break of the faces inside one curve and field: passed.
    Face,
    /// A cut or a vertex.
    Joint,
}

/// The slopes a joint's functions change by, in the order of [`Functions`].
pub(super) type Slopes = [f64; 6];

/// One change: `slopes` times `b`, from the joint `v` to `end`.
struct Change {
    v: f64,
    /// The way's end.
    room: f64,
    /// Where `b` is 0 again and its middle knot; `None` for the Hermite function over the way.
    knots: Option<[f64; 2]>,
    slopes: Slopes,
}

/// A joint: the stretches before and after it (one stretch twice for a joint inside it), and where it
/// is on each of them (one place, but for a closed run's anchor, the side's end and its start).
#[derive(Clone, Copy)]
struct Joint {
    u: [f64; 2],
    before: usize,
    after: usize,
}

/// A stretch at one side of a joint: the rows and their derivatives there, the functions' values and
/// slopes, and the values and slopes of what is added.
struct Jet {
    at: End,
    d: End,
    f: Slopes,
    df: Slopes,
    fixed: [[CPoint; 2]; 2],
    /// What a derivative lifts the rounding of the edge's coefficients by.
    lift: f64,
    ops: usize,
}

/// The functions of every stretch with the changes that give the rows one slope at each joint, and what
/// `T_1` and `T_2` take with them at each break they pass (`None` at any other): `between[k]` is what
/// lies between stretch `k` and the next, the last one the anchor of a closed run (`closed`).
/// `corners` are the side's; `places` where a knot goes that lies beside one.
pub(super) fn one_slope(
    stretches: &mut [Stretch],
    between: &[Between],
    closed: bool,
    corners: [bool; 2],
    places: &[f64],
) -> Result<Vec<Option<[CPoint; 2]>>> {
    let count = stretches.len();
    let mut out = vec![None; count];
    let joints = joints_of(stretches, between, closed);
    // the jumps, with what each side of a joint would change by to take all of it
    let mut found = Vec::new();
    for j in joints {
        if let Some(jump) = Jump::at(stretches, j)? {
            found.push(jump);
        }
    }
    if found.is_empty() {
        return Ok(out);
    }
    let missing = || invalid("a side without its stretches");
    let first = stretches.first().ok_or_else(missing)?.rows.bounds().0;
    let last = stretches.last().ok_or_else(missing)?.rows.bounds().1;
    // where a way ends: the vertices and cuts, the jumps inside a stretch, the side's ends
    let mut stops = vec![first, last];
    for (s, b) in stretches.iter().zip(between) {
        if *b == Between::Joint {
            stops.push(s.rows.bounds().1);
        }
    }
    stops.extend(found.iter().flat_map(|j| j.joint.u));
    let mut places = places.to_vec();
    let mut changes: Vec<Change> = Vec::new();
    for jump in &found {
        let [ub, ua] = jump.joint.u;
        let left = stops
            .iter()
            .copied()
            .filter(|&x| x < ub)
            .fold(first, f64::max);
        let right = stops
            .iter()
            .copied()
            .filter(|&x| x > ua)
            .fold(last, f64::min);
        let ways = [
            jump.way(
                0,
                stretches,
                (ub, left),
                corners[0] && left == first,
                &places,
            )?,
            jump.way(
                1,
                stretches,
                (ua, right),
                corners[1] && right == last,
                &places,
            )?,
        ];
        let lengths = ways.map(|w| w.map_or(0.0, |w| w.length));
        let whole = lengths[0] + lengths[1];
        if !(whole > 0.0) {
            continue;
        }
        let shares = lengths.map(|l| l / whole);
        let slopes = jump.slopes(shares)?;
        for ((way, slopes), (v, room)) in ways.iter().zip(slopes).zip([(ub, left), (ua, right)]) {
            let Some(way) = way else { continue };
            places.extend(way.knots.iter().flatten());
            changes.push(Change {
                v,
                room,
                knots: way.knots,
                slopes,
            });
        }
    }
    for s in stretches.iter_mut() {
        s.f = changed(&s.f, s.rows.bounds(), &changes, s.order)?;
    }
    // at a break a change passes, both stretches take the values the first one's functions give
    for (k, (slot, b)) in out.iter_mut().zip(between).enumerate() {
        let Some(s) = stretches.get(k) else { continue };
        let u = s.rows.bounds().1;
        let passed = |c: &Change| {
            let end = c.knots.map_or(c.room, |[end, _]| end);
            c.v.min(end) < u && u < c.v.max(end)
        };
        if *b == Between::Face && k + 1 < count && changes.iter().any(passed) {
            let mut v = values(&s.rows.end(true)?, &s.f.at_end(true)?, s.order);
            for (x, fixed) in v.iter_mut().zip(&s.fixed) {
                for c in fixed {
                    let p = c.cpts().last().copied().unwrap_or(CPoint::ZERO);
                    *x = lin4(1.0, *x, 1.0, p);
                }
            }
            *slot = Some(v);
        }
    }
    Ok(out)
}

/// The places whose two sides are compared: each inner knot of a stretch's field, and each break
/// between two stretches (a closed run's anchor between the last and the first).
fn joints_of(stretches: &[Stretch], between: &[Between], closed: bool) -> Vec<Joint> {
    let count = stretches.len();
    let mut out = Vec::new();
    for (i, s) in stretches.iter().enumerate() {
        if s.order == 0 {
            continue;
        }
        let (lo, hi) = s.rows.bounds();
        let mut inner: Vec<f64> = s
            .rows
            .curves()
            .flat_map(|c| knots_of_multiplicity(c, 1))
            .collect();
        inner.sort_by(f64::total_cmp);
        inner.dedup();
        out.extend(
            inner
                .into_iter()
                .filter(|&u| lo < u && u < hi)
                .map(|u| Joint {
                    u: [u; 2],
                    before: i,
                    after: i,
                }),
        );
        let next = if i + 1 < count { i + 1 } else { 0 };
        let meets = i + 1 < count || (closed && between.get(i) == Some(&Between::Joint));
        match stretches.get(next) {
            Some(n) if meets && n.order > 0 => out.push(Joint {
                u: [hi, n.rows.bounds().0],
                before: i,
                after: next,
            }),
            _ => {}
        }
    }
    out
}

impl Jet {
    /// The stretch `s` at `u`: the end of what lies before it (`before`) or the start of what lies
    /// after it.
    fn of(s: &Stretch, u: f64, before: bool) -> Result<Self> {
        let (lo, hi) = s.rows.bounds();
        let slopes = s.rows.slopes()?;
        let at_end = if before { u == hi } else { u == lo };
        let (at, d) = if at_end {
            (s.rows.end(before)?, slopes.end(before)?)
        } else {
            (s.rows.at(u, before)?, slopes.at(u, before)?)
        };
        let (f, df) = if at_end {
            let v = if before { &s.end } else { &s.start };
            let sign = if before { -1.0 } else { 1.0 };
            let [b, r, g, de, k] = v.slopes;
            (
                s.f.at_end(before)?,
                [v.alpha_slope, b, r, g, de, k].map(|x| sign * x),
            )
        } else {
            s.f.at(u)?
        };
        let mut fixed = [[CPoint::ZERO; 2]; 2];
        for (sum, curves) in fixed.iter_mut().zip(&s.fixed) {
            for c in curves {
                let side = if before { Side::Right } else { Side::Left };
                for (k, slot) in sum.iter_mut().enumerate() {
                    let mut p = [0.0; 4];
                    for (i, x) in p.iter_mut().enumerate() {
                        let d = coord(c, i)?.derivs(u, side, 1)?;
                        *x = d.get(k).copied().unwrap_or(0.0);
                    }
                    let [x, y, z, w] = p;
                    *slot = lin4(1.0, *slot, 1.0, CPoint::new(x, y, z, w));
                }
            }
        }
        let e = &s.rows.e;
        let step = if before {
            e.knots().iter().rev().find(|&&k| k < u).map(|&k| u - k)
        } else {
            e.knots().iter().find(|&&k| k > u).map(|&k| k - u)
        };
        let lift = e.degree() as f64 / step.ok_or_else(|| invalid("a joint on no span"))?;
        let ops = ops(e.degree() + 2, e.knots().len(), 3);
        Ok(Self {
            at,
            d,
            f,
            df,
            fixed,
            lift,
            ops,
        })
    }

    /// `T_1` and `T_2` with their slopes along the side, the functions' slopes `df` given.
    fn rows(&self, df: &Slopes) -> [[CPoint; 2]; 2] {
        let (v, d) = (&self.at, &self.d);
        let [a, b, r, g, de, k] = self.f;
        let [a1, b1, r1, g1, de1, k1] = *df;
        let sum = |x: CPoint, y: CPoint| lin4(1.0, x, 1.0, y);
        let t1 = span(v, -a, b, r);
        let t1d = sum(span(v, -a1, b1, r1), span(d, -a, b, r));
        let t2 = sum(base2(v, a, b), span(v, de, g, k));
        // the products' slopes: `(α²)' N_uu - 2 (αβ)' N_us + (β²)' E''`, and the rows' own
        let turned = sum(
            lin4(2.0 * a * a1, v.nuu, -2.0 * (a1 * b + a * b1), v.nus),
            lin4(2.0 * b * b1, v.e2, 1.0, base2(d, a, b)),
        );
        let t2d = sum(turned, sum(span(v, de1, g1, k1), span(d, de, g, k)));
        let [[f1, f1d], [f2, f2d]] = self.fixed;
        [[sum(t1, f1), sum(t1d, f1d)], [sum(t2, f2), sum(t2d, f2d)]]
    }

    /// `Ť'` of the row `[T, T']` in this stretch's scale.
    fn slope(&self, [t, d]: [CPoint; 2]) -> CPoint {
        let w = self.at.e.w;
        lin4(1.0 / w, d, -self.d.e.w / (w * w), t)
    }

    /// The rounding bounds of `Ť_1'` and `Ť_2'` (module notes).
    fn rounding(&self, f: &Frame) -> [f64; 2] {
        let (v, d, h) = (&self.at, &self.d, self.lift);
        let [a, b, r, g, de, k] = self.f.map(f64::abs);
        let [a1, b1, r1, g1, de1, k1] = self.df.map(f64::abs);
        // the sizes behind `E`, `E'`, `E''`, and the relative size behind a tangent
        let s0 = l4(v.e);
        let s1 = l4(v.e1) + h * s0;
        let s2 = l4(v.e2) + h * s1;
        let t = 1.0 + (s1 + l1(f.p) * v.e1.w.abs()) / (f.w * l1(f.t));
        let (nu, nuu) = (t * l4(v.nu), t * t * l4(v.nuu));
        let nus = l4(v.nus) + h * nu;
        let first = (a1 + a * h) * nu + a * l4(d.nu) + (b1 + b * h) * s1 + (r1 + r * h) * s0;
        let second = (2.0 * a * a1 + a * a * h) * nuu
            + a * a * l4(d.nuu)
            + 2.0 * (a1 * b + a * b1 + a * b * h) * nus
            + (2.0 * b * b1 + b * b * h) * s2
            + (de1 + de * h) * nu
            + de * l4(d.nu)
            + (g1 + g * h) * s1
            + (k1 + k * h) * s0;
        let own = |[x, y]: [CPoint; 2]| l4(x) * self.d.e.w.abs() / f.w + l4(y);
        let [x, y] = self.rows(&self.df);
        [
            gamma(self.ops) * (first + own(x)) / f.w,
            gamma(self.ops) * (second + own(y)) / f.w,
        ]
    }
}

/// The room one side of a joint has for its change ([`Change`]), and the change's length.
#[derive(Clone, Copy)]
struct Way {
    length: f64,
    knots: Option<[f64; 2]>,
}

/// A joint where a row's slope jumps.
struct Jump {
    joint: Joint,
    sides: [Jet; 2],
    frames: [Frame; 2],
    /// The edge's speed after the joint over its speed before it.
    speed: f64,
    order: usize,
}

impl Jump {
    /// The jump at `j`; `None` where there is none past its rounding, where the neighbour has no
    /// tangent plane, and where the two stretches have not one plane and one direction (a crease,
    /// which fades).
    fn at(stretches: &[Stretch], j: Joint) -> Result<Option<Self>> {
        let missing = || invalid("a joint without its stretches");
        let (l, r) = (
            stretches.get(j.before).ok_or_else(missing)?,
            stretches.get(j.after).ok_or_else(missing)?,
        );
        let sides = [Jet::of(l, j.u[0], true)?, Jet::of(r, j.u[1], false)?];
        let (Ok(fl), Ok(fr)) = (Frame::of(&sides[0].at), Frame::of(&sides[1].at)) else {
            return Ok(None);
        };
        let frames = [fl, fr];
        let [fl, fr] = &frames;
        if !(parallel(fl.t, fr.t) && parallel(fl.n, fr.n)) {
            return Ok(None);
        }
        let speed = fr.t.dot(fl.t) / fl.t.length_squared();
        let jump = Self {
            joint: j,
            sides,
            frames,
            speed,
            order: l.order.min(r.order),
        };
        let [a, b] = &jump.sides;
        let (na, nb) = (a.rounding(fl), b.rounding(fr));
        let there = jump
            .gap([&a.df, &b.df])
            .iter()
            .zip(na.iter().zip(nb))
            .take(jump.order)
            .any(|(g, (x, y))| l4(*g) > x + y / speed);
        Ok(there.then_some(jump))
    }

    /// `Ť_1'` and `Ť_2'` after the joint over the speeds' ratio, less those before it.
    fn gap(&self, [dl, dr]: [&Slopes; 2]) -> [CPoint; 2] {
        let [a, b] = &self.sides;
        let ([l1, l2], [r1, r2]) = (a.rows(dl), b.rows(dr));
        let gap = |l, r| lin4(1.0 / self.speed, b.slope(r), -1.0, a.slope(l));
        [gap(l1, r1), gap(l2, r2)]
    }

    /// The part `share` of the gap `g` that the side `i` takes, on its own basis: the coefficients of
    /// `N_u`, `E'` and `E`.
    fn taken(&self, i: usize, share: f64, g: CPoint) -> Result<(f64, f64, f64)> {
        let missing = || invalid("a joint without its sides");
        let (s, f) = (
            self.sides.get(i).ok_or_else(missing)?,
            self.frames.get(i).ok_or_else(missing)?,
        );
        let k = if i == 0 { 1.0 } else { -self.speed };
        Ok(f.decompose(&s.at, lin4(k * share * f.w, g, 0.0, g)))
    }

    /// The slopes the two sides' functions change by, sharing the jump by `shares`: `α', β', ρ'`
    /// first, then `γ', δ', κ'`, which read them.
    fn slopes(&self, shares: [f64; 2]) -> Result<[Slopes; 2]> {
        let mut out = [[0.0; 6]; 2];
        let [g1, _] = self.gap([&self.sides[0].df, &self.sides[1].df]);
        for (i, (slot, share)) in out.iter_mut().zip(shares).enumerate() {
            let (a, b, c) = self.taken(i, share, g1)?;
            (slot[0], slot[1], slot[2]) = (-a, b, c);
        }
        if self.order < 2 {
            return Ok(out);
        }
        let with = |df: &Slopes, x: &Slopes| -> Slopes {
            std::array::from_fn(|k| df.get(k).unwrap_or(&0.0) + x.get(k).unwrap_or(&0.0))
        };
        let turned = [
            with(&self.sides[0].df, &out[0]),
            with(&self.sides[1].df, &out[1]),
        ];
        let [_, g2] = self.gap([&turned[0], &turned[1]]);
        for (i, (slot, share)) in out.iter_mut().zip(shares).enumerate() {
            let (a, b, c) = self.taken(i, share, g2)?;
            (slot[3], slot[4], slot[5]) = (b, a, c);
        }
        Ok(out)
    }

    /// The way of side `i` from the joint at `v` to its end at `room`, a corner's (`flat`) or not
    /// (module notes, Where the change is made); `None` where the change's knots would be too close.
    fn way(
        &self,
        i: usize,
        stretches: &[Stretch],
        (v, room): (f64, f64),
        flat: bool,
        places: &[f64],
    ) -> Result<Option<Way>> {
        let missing = || invalid("a joint without its sides");
        let (s, f) = (
            self.sides.get(i).ok_or_else(missing)?,
            self.frames.get(i).ok_or_else(missing)?,
        );
        let fade = [self.joint.before, self.joint.after]
            .iter()
            .filter_map(|&k| stretches.get(k))
            .flat_map(|s| s.fades)
            .fold(f64::INFINITY, f64::min);
        let least = stretches
            .iter()
            .filter(|s| {
                let (lo, hi) = s.rows.bounds();
                lo < v.max(room) && v.min(room) < hi
            })
            .flat_map(|s| s.f.first[0].values())
            .copied()
            .fold(f64::INFINITY, f64::min);
        let [g, _] = self.gap([&self.sides[0].df, &self.sides[1].df]);
        let (a, b, _) = self.taken(i, 1.0, g)?;
        let [[t1, _], _] = s.rows(&s.df);
        let over = |x: f64, y: f64| if y > 0.0 { x / y } else { f64::INFINITY };
        let whole = (room - v).abs();
        let length = whole
            .min(fade)
            .min(over(least, a.abs()))
            .min(over(f.euclid(t1).length(), (f.nu * a + f.t * b).length()));
        if !(length > 0.0) {
            return Ok(None);
        }
        let reach = SETTLE * fade;
        let sign = if room < v { -1.0 } else { 1.0 };
        let onto = |x: f64| {
            places
                .iter()
                .copied()
                .filter(|&k| (k - x).abs() <= reach)
                .min_by(|p, q| (p - x).abs().total_cmp(&(q - x).abs()))
                .unwrap_or(x)
        };
        let end = if whole - length <= reach {
            room
        } else {
            onto(v + sign * length)
        };
        if end == room && !flat {
            return Ok(Some(Way {
                length: whole,
                knots: None,
            }));
        }
        let mid = onto(0.5 * (v + end));
        let clear = (mid - v).abs() >= reach && (end - mid).abs() >= reach;
        Ok(clear.then_some(Way {
            length: (end - v).abs(),
            knots: Some([end, mid]),
        }))
    }
}

/// `T_1` and `T_2` of the functions' values `f` at `e`.
fn values(e: &End, f: &Slopes, order: usize) -> [CPoint; 2] {
    let [a, b, r, g, de, k] = *f;
    let second = if order < 2 {
        CPoint::ZERO
    } else {
        lin4(1.0, base2(e, a, b), 1.0, span(e, de, g, k))
    };
    [span(e, -a, b, r), second]
}

impl Change {
    /// `b` on the stretch `[lo, hi]`; `None` where it is 0 there.
    fn on(&self, lo: f64, hi: f64) -> Result<Option<Curve>> {
        let (v, room) = (self.v, self.room);
        let (from, to) = (v.min(room), v.max(room));
        if !(from < hi && lo < to) {
            return Ok(None);
        }
        // the knots beyond the joint, the far one first where it is not the way's end
        let inner: Vec<f64> = match self.knots {
            Some([end, mid]) if end == room => vec![mid],
            Some([end, mid]) => vec![mid, end],
            None => Vec::new(),
        };
        let near = inner.first().copied().unwrap_or(room);
        let zero = |a: f64, b: f64| line_of(vec![0.0; 4], a, b, &[]);
        let mut values = vec![0.0; 4 + inner.len()];
        let whole = if room > v {
            if let Some(x) = values.get_mut(1) {
                *x = (near - v) / 3.0;
            }
            line_of(values, v, room, &inner)?
        } else {
            let at = values.len() - 2;
            if let Some(x) = values.get_mut(at) {
                *x = (near - v) / 3.0;
            }
            let turned: Vec<f64> = inner.iter().rev().copied().collect();
            line_of(values, room, v, &turned)?
        };
        let (a, b) = (from.max(lo), to.min(hi));
        let mine = if (a, b) == (from, to) {
            whole
        } else {
            whole.extract_seg(a, b)?
        };
        let mut parts = Vec::new();
        if lo < a {
            parts.push(zero(lo, a)?);
        }
        parts.push(mine);
        if b < hi {
            parts.push(zero(b, hi)?);
        }
        join(parts, false).map(Some)
    }
}

/// The cubic with the coefficients `values` on `[a, b]`, clamped, with the simple inner knots `inner`.
fn line_of(values: Vec<f64>, a: f64, b: f64, inner: &[f64]) -> Result<Curve> {
    let knots = [a; 4]
        .into_iter()
        .chain(inner.iter().copied())
        .chain([b; 4])
        .collect();
    let pts = values
        .into_iter()
        .map(|x| CPoint::new(x, 0.0, 0.0, NOW))
        .collect();
    Curve::new(pts, 3, knots)
}

/// The functions `f` of the stretch `[lo, hi]` with the changes that reach it.
fn changed(
    f: &Functions,
    (lo, hi): (f64, f64),
    changes: &[Change],
    order: usize,
) -> Result<Functions> {
    let mut shapes = Vec::new();
    for c in changes {
        if let Some(b) = c.on(lo, hi)? {
            shapes.push((coord(&b, 0)?, c.slopes));
        }
    }
    let mut f = f.clone();
    if shapes.is_empty() || order == 0 {
        return Ok(f);
    }
    let first = f.first.iter_mut();
    for (i, g) in first.chain(f.second.iter_mut().flatten()).enumerate() {
        let mut terms: Vec<(f64, &CurveFunction)> = vec![(1.0, &*g)];
        for (b, slopes) in &shapes {
            let s = slopes.get(i).copied().unwrap_or(0.0);
            if s != 0.0 {
                terms.push((s, b));
            }
        }
        if terms.len() > 1 {
            *g = fsum(&terms)?;
        }
    }
    Ok(f)
}
