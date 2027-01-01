//! How a side's rows lean along the edge beside a free end: with the free row, so the sheet's own side
//! runs on the way its cage does.
//!
//! Not upstream.
//!
//! **The direction.** `T_1 = -α N_u + β E'` may lean along the edge by any `β`: G1 and G2 hold
//! ([`super::targets`]). At a free end the first row of the side's own edge runs along `T_1`, so `β` is
//! the way the sheet's side leaves. Seen from above the neighbour, the cage's side runs along the part of
//! the free row `D` in the tangent plane. Left square to the edge instead, the side of a sheet at a
//! slant, or beside an arc that turns at the edge's end, swung in and back over its first cells: a
//! dent. So the row is turned down into the tangent plane in the upright plane it stands in, at its own
//! length: `|D| (cos ψ s + sin ψ t)`, `s` square to the edge, `t` along it, `ψ` the angle of `D` from
//! `s` seen from above ([`lean_of`]). Three things limit `ψ`:
//! - A row within [`UPRIGHT`] of standing straight up has no direction to speak of from above. Its part
//!   square to the edge counts as that much, so `ψ` does not spin as such a row is dragged. The one runs
//!   into the other smoothly: `β` followed a kink there in cells so small that a wall folded at them.
//! - A short row has little direction either. Where the edge turns towards the sheet it may reach the
//!   sheet's own first row. What is left of the row there is a remnant that points any way. It leaned the
//!   strip back over itself. So a row shorter than [`SHORT`] of the longer row at the side's free ends
//!   leans by less, down to 0 in a cubic step.
//! - `tan ψ` is at most [`MOST_ASIDE`], eased in. A row along the edge would leave no sheet beside it.
//!
//! **At the free end itself** only the first of the three holds. The sheet's own side leaves there. With
//! `ψ` or its share cut down it left beside the way its cage has: a flat sheet at an edge that ends
//! steeper than 60° bulged out of its outline by up to a tenth of its area. So the end's row takes its
//! own direction, and what limits the rows comes in over [`OWN_WAY`] times the longer row's reach, `ψ`
//! turning in a cubic step, or up to the first joint that limits the share where that is nearer. Where
//! the edge turns towards the sheet on that way the rows run together already, and with the end's own
//! direction the strip's net doubled back on itself. So less of it counts there, down to none from a
//! turn of [`SLIGHT`] on, the least that shortens a row.
//!
//! On a coarse grid beside a steep end the leaning strip may still leave the sheet's outline. A flat sheet, whose
//! outline is known, is then built with square rows too ([`super::targets::SidePlan::stand_square`]) and
//! the caller takes the better one.
//!
//! **All along the side.** With a lean at the end alone and square rows beside it, the rows run together
//! where the lean runs out. So every row leans as the free row there does. Then the second row is the
//! edge moved over by about one vector: rows that are parallel do not cross however the edge turns, and
//! a flat sheet at a slant stays a parallelogram. Nothing depends on whether the side has a cut. How
//! much of the lean a place takes is its share ([`Share`]): 1, but
//! - it falls to 0 at an end that is not free (a corner has its own lean) and where the edge has a corner
//!   of its own, in one cubic step over the whole way from the free end.
//! - At a joint where the neighbour's bend along the edge jumps by `Δκ`, as on a wall that runs from flat
//!   into round, a row that leans by `b` turns out of one tangent plane and not out of the other:
//!   `T_1' · n = -T_1 · n'` jumps by `b Δκ`, a crease no function takes away. At G2 the second row takes the
//!   neighbour's bend along the leaning row with it, so a jump `Δκ'` of how fast that bend changes along
//!   the edge leaves one of `b² Δκ' / 2` further in. The share there is limited to what keeps the two
//!   within [`CREASE`] together, and to no more beyond it. Where a stretch at G1 meets one at G2, the
//!   sheet's second row at G2 is eased to what the G1 strip's own is ([`super::strip::exact_side_orders`]):
//!   `Δκ'` leaves nothing there, but the eased row carries the crease of `T_1` as far out as at G2. So such
//!   a joint counts the first part at the reach of G2 and not the second. On a flat neighbour nothing jumps,
//!   nor inside an edge on one analytic face, whatever an edge traced to a tolerance says: read from
//!   such an edge the limit came and went with the part's size.
//! - It falls from the end by no more than the way there has room for: the rows keep [`KEPT`] of the
//!   edge's spacing where the cubic step is steepest, 3/2 of its mean. Where the orders differ the rows
//!   that stand out farthest decide, wherever the step is steepest.
//!
//! **Where the orders differ.** A G1 edge reads the first inner row of the cage and a G2 edge the second.
//! These are two rows, and they lean differently. At a joint of the two the G2 row is read, by both
//! sides. So on the G1 side the lean is read from a row that turns from the one into the other as it
//! nears the joint, in a cubic step over one cage span ([`RowOrders`]). With the G1 row read right up to the
//! joint the lean jumped there. `β` followed the jump in cells of a four thousandth of a span, and `T_1`
//! left the joint with their slope. The eased second row at G2 carried that on over a whole span, and the
//! sheet ran out to thousands of times its size.
//!
//! The pull of a leaning row is its length times `cos ψ`. The length changes slowly and is read at the
//! grid's lines, but `ψ` turns with the edge, so `cos ψ` is read wherever the pull is: held to the lines,
//! the rows inside a small arc between two of them came out too short and ran back over each other.
//!
//! **The second row.** `-2 α β N_us + β² E''` bends a leaning row along the edge's own turn and jumps at
//! every joint where that turn does. `γ`, `δ` and `κ` take its part in the tangent plane away. What is
//! left is the neighbour's bend along the row, which does not jump beside one face.
//!
//! **The functions.** `β, ρ, γ, δ, κ` are each a cubic spline between two cuts, through what is wanted at
//! the pull's knots, a cell halved where it is off by more than [`OFF`] of the pull or [`SLIP`] of the cell. They are added to
//! the functions the side has without a lean, and a vertex's values and its common `T_1` and `T_2` take
//! what they add there. `ρ` and `κ` keep the weights of `T_1` and `T_2` at 0. A slope left at a joint is
//! taken up by [`super::slopes`].
//!
//! Every length is a part of another, so a scaled copy leans the same.
//!
//! Deviations: none (no upstream counterpart).

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use crate::error::Result;
use crate::math::{det, Vec3};
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_fit::p1::interp_knots_and_derivs;
use crate::nurbs::funcs_basic::CurveFunction;
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::CPoint;

use super::chain::SETTLE;
use super::field::{fsum, lin4};
use super::targets::{
    base2, eased, invalid, parallel, pull_from, reading, span, End, EndValues, Frame, Functions,
    PullAt, Rows, SidePlan, CELL_READS, KEPT, SLIGHT,
};

/// The least part of a row's length its part square to the edge counts as, seen from above (module
/// notes, The direction).
const UPRIGHT: f64 = 0.125;

/// The length below which a row leans less, as a part of the longer row at the side's free ends (module
/// notes, The direction).
const SHORT: f64 = 0.5;

/// The most a row leans along the edge for each step square to it.
const MOST_ASIDE: f64 = 2.0;

/// Over how many times the longer row's reach the end's own direction runs out (module notes, At the
/// free end itself).
const OWN_WAY: f64 = 3.0;

/// The largest crease in radians a lean may leave at a joint where the neighbour's bend jumps, well under
/// the hundredth of a degree a joint may show.
const CREASE: f64 = 1e-4;

/// How far a lean's spline may be off, in parts of the pull.
const OFF: f64 = 0.01;

/// How far `β` and `γ` may move a row's points along the edge by being off inside a cell, as a part of the
/// cell: the error's slope is at most 3.1 times it over the cell, so the points keep nine tenths of
/// their spacing. In a sliver beside a joint [`OFF`] alone lets them pass each other.
const SLIP: f64 = 1.0 / 32.0;

/// What the lean adds to `β, ρ, γ, δ, κ` over a stretch.
pub(super) type Lean = [CurveFunction; 5];

/// How far the free row `d` leans along the edge for each step square to it, seen from above the
/// neighbour (module notes, The direction), with no limit but that of a row that stands up.
fn own_lean(f: &Frame, d: Vec3) -> f64 {
    let (Some((_, along)), Some((_, square))) =
        (f.t.length_and_unit(), f.leave().length_and_unit())
    else {
        return 0.0;
    };
    let size = d.length();
    if !(size > 0.0) {
        return 0.0;
    }
    // the greater of the two, one running into the other smoothly
    let (own, least) = (d.dot(square).abs(), UPRIGHT * size);
    d.dot(along) / (own + least - eased(own, least)[0])
}

/// What the free row `d` leans at a place that takes `share` of its limited lean and `own` of its own
/// direction, `longest` the longer of the side's rows at its free ends (module notes, The direction and
/// At the free end itself).
pub(super) fn lean_of(f: &Frame, d: Vec3, longest: f64, [share, own]: [f64; 2]) -> f64 {
    if !(longest > 0.0) {
        return 0.0;
    }
    let lean = own_lean(f, d);
    let most = lean.signum() * eased(lean.abs(), MOST_ASIDE)[0];
    let limited = share * most * step(d.length() / (SHORT * longest));
    if own == 0.0 {
        return limited;
    }
    // the angle runs out, not its tangent: that turns the rows most of the way over a small part of it
    let [from, to] = [limited, lean].map(|x| det::atan2(x, 1.0));
    let (sin, cos) = det::sin_cos(from + own * (to - from));
    sin / cos
}

/// How much of the free row's lean the places of a reach take (module notes, All along the side): what
/// it is limited to at some places (`[u, share]`, increasing), a cubic step between two of them, times
/// the run from 1 at a free end to 0 at one that is not. No places: no lean.
#[derive(Clone, Debug, Default)]
pub(super) struct Share {
    held: Vec<[f64; 2]>,
    free: [bool; 2],
    /// Per end, how far into the side the end's own direction runs, in the side's parameter, and how
    /// much of it counts (module notes, At the free end itself).
    own: [[f64; 2]; 2],
}

/// The cubic step from 0 to 1 as `t` runs from 0 to 1.
fn step(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Share {
    pub(super) fn none(&self) -> bool {
        self.held.is_empty()
    }

    pub(super) fn at(&self, u: f64) -> f64 {
        let (Some([lo, _]), Some([hi, last])) = (self.held.first(), self.held.last()) else {
            return 0.0;
        };
        let way = step((u - lo) / (hi - lo));
        let run = match self.free {
            [true, true] => 1.0,
            [true, false] => 1.0 - way,
            [false, true] => way,
            [false, false] => 0.0,
        };
        for w in self.held.windows(2) {
            let &[[a, x], [b, y]] = w else { continue };
            if u <= b {
                return run * (x + (y - x) * step((u - a) / (b - a)));
            }
        }
        run * last
    }

    /// How much of the end's own direction the place `u` takes (module notes, At the free end itself).
    pub(super) fn own_at(&self, u: f64) -> f64 {
        let (Some([lo, _]), Some([hi, _])) = (self.held.first(), self.held.last()) else {
            return 0.0;
        };
        let part = |from: f64, [way, counts]: [f64; 2]| {
            if way > 0.0 {
                counts * step(1.0 - from / way)
            } else {
                0.0
            }
        };
        let [start, end] = self.own;
        part(u - lo, start).max(part(hi - u, end))
    }

    /// The limits at a free end, at the joints from there on (each how far along the edge it is and the
    /// most it takes) and at the other end, `far` along: `fall` is what a share may fall by over a length.
    fn from_end(joints: &[[f64; 2]], far: f64, other_free: bool, fall: f64) -> Vec<f64> {
        let mut own = if other_free {
            1.0
        } else {
            (fall * far).min(1.0)
        };
        if let Some([at, most]) = joints.first() {
            own = own.min(most + fall * at);
        }
        let mut least = 1.0_f64;
        let mut out = vec![own];
        for [_, most] in joints {
            least = least.min(*most);
            out.push(least);
        }
        out.push(least);
        out
    }
}

/// Which free row a place of a side reads: the row of the order there, the higher at a joint of two.
#[derive(Clone, Debug)]
pub(super) struct RowOrders {
    /// Per stretch, its interval of the side's parameter and its order.
    stretches: Vec<([f64; 2], usize)>,
    /// The joints of two orders above G0: the place, how far into the side of the lower order the row
    /// turns (negative before the joint), and the higher order.
    turns: Vec<(f64, f64, usize)>,
}

impl RowOrders {
    pub(super) fn of(plan: &SidePlan) -> Result<Self> {
        let mut stretches = Vec::new();
        for (i, r) in plan.rows.iter().enumerate() {
            let (lo, hi) = r.bounds();
            stretches.push(([lo, hi], plan.stretch_order(i)?));
        }
        // how far the stretches of one order run on from a joint
        let same = |of: usize, along: &mut dyn Iterator<Item = &([f64; 2], usize)>| -> f64 {
            let run = along.take_while(|(_, order)| *order == of);
            run.map(|([lo, hi], _)| hi - lo).sum()
        };
        let mut turns = Vec::new();
        for (k, w) in stretches.windows(2).enumerate() {
            let &[([_, u], a), (_, b)] = w else { continue };
            if a == b || a.min(b) == 0 {
                continue;
            }
            let span = |i: usize, end: usize| {
                let fades = plan.fades.get(i).and_then(|f| f.get(end));
                fades.copied().unwrap_or(0.0)
            };
            let way = if a < b {
                -span(k, 1).min(same(a, &mut stretches.iter().take(k + 1).rev()))
            } else {
                span(k + 1, 0).min(same(b, &mut stretches.iter().skip(k + 1)))
            };
            turns.push((u, way, a.max(b)));
        }
        Ok(Self { stretches, turns })
    }

    /// The order of the row read at `u`.
    pub(super) fn at(&self, u: f64) -> usize {
        let there = self
            .stretches
            .iter()
            .filter(|([lo, hi], _)| *lo <= u && u <= *hi);
        there.map(|(_, order)| *order).max().unwrap_or(0)
    }

    /// The row whose lean is read at `u` (module notes, Where the orders differ), `row` the cage's of
    /// an order there.
    pub(super) fn leaning(&self, u: f64, row: &dyn Fn(f64, usize) -> Result<Vec3>) -> Result<Vec3> {
        let mut d = row(u, self.at(u))?;
        for &(joint, way, order) in &self.turns {
            let t = (u - joint) / way;
            if t > 0.0 && t < 1.0 {
                d = d + (row(u, order)? - d) * step(1.0 - t);
            }
        }
        Ok(d)
    }
}

/// The value and slope of each function at the stretch's start or its end (`at_end`), the slope measured
/// into the stretch.
fn ends_of(lean: &Lean, at_end: bool) -> Result<[[f64; 2]; 5]> {
    let mut out = [[0.0; 2]; 5];
    for (slot, f) in out.iter_mut().zip(lean) {
        let (u, value, sign) = if at_end {
            (f.knots().last(), f.values().last(), -1.0)
        } else {
            (f.knots().first(), f.values().first(), 1.0)
        };
        let (Some(&u), Some(&value)) = (u, value) else {
            return Err(invalid("an empty function"));
        };
        let slope = f
            .derivs(u, reading(at_end), 1)?
            .get(1)
            .copied()
            .unwrap_or(0.0);
        *slot = [value, sign * slope];
    }
    Ok(out)
}

/// `v` with `by` times what the lean adds at that end.
fn with_lean(v: &EndValues, [b, r, g, d, k]: &[[f64; 2]; 5], by: f64) -> EndValues {
    let mut x = *v;
    x.beta += by * b[0];
    x.rho += by * r[0];
    x.gamma += by * g[0];
    x.delta += by * d[0];
    x.kappa += by * k[0];
    for (slope, add) in x.slopes.iter_mut().zip([b, r, g, d, k]) {
        *slope += by * add[1];
    }
    x
}

/// The functions of a stretch that leans: those of its values `s` and `t` without the lean, and the lean.
pub(super) fn functions(
    range: (f64, f64),
    [s, t]: [&EndValues; 2],
    pull: Option<CurveFunction>,
    lean: Option<&Lean>,
    order: usize,
) -> Result<Functions> {
    let Some(lean) = lean else {
        return Functions::of(range, s, t, pull, order);
    };
    let s = with_lean(s, &ends_of(lean, false)?, -1.0);
    let t = with_lean(t, &ends_of(lean, true)?, -1.0);
    let mut f = Functions::of(range, &s, &t, pull, order)?;
    let [beta, rho, rest @ ..] = lean;
    let own = f.first.iter_mut().skip(1).zip([beta, rho]);
    for (own, add) in own.chain(f.second.iter_mut().flatten().zip(rest)) {
        *own = fsum(&[(1.0, &*own), (1.0, add)])?;
    }
    Ok(f)
}

/// What a lean's spline is wanted to be at a place, and the size its error is a part of; `None` where the
/// side has no tangent plane to read.
type Wanted<'a> = &'a dyn Fn(f64) -> Result<Option<[f64; 2]>>;

/// The cubic spline through what is `wanted` at `sites` (increasing, the first and last its ends), each
/// cell halved where it is off by more than [`OFF`] or than `slip` of the cell, down to cells of `least`. A new knot that lies beside
/// one of `places` goes on it.
fn through(
    sites: &[f64],
    slip: f64,
    least: f64,
    places: &[f64],
    wanted: Wanted<'_>,
) -> Result<Curve> {
    let number = |x: f64| Vec3::new(x, 0.0, 0.0);
    let read = |u: f64| -> Result<Option<f64>> { Ok(wanted(u)?.map(|[x, _]| x)) };
    let mut at: Vec<[f64; 2]> = Vec::new();
    for (i, &u) in sites.iter().enumerate() {
        match read(u)? {
            Some(x) => at.push([u, x]),
            None if i == 0 || i + 1 == sites.len() => at.push([u, 0.0]),
            None => {}
        }
    }
    loop {
        let ([[lo, first], .., [hi, last]], [_, [next, _], ..], [.., [before, _], _]) =
            (at.as_slice(), at.as_slice(), at.as_slice())
        else {
            return Err(invalid("a lean with no values"));
        };
        // an end's slope: the parabola's through it and two places beside it
        let slope = |end: f64, value: f64, h: f64| -> Result<f64> {
            let one = read(end + h)?.unwrap_or(value);
            let two = read(end + 2.0 * h)?.unwrap_or(value);
            Ok((4.0 * one - two - 3.0 * value) / (2.0 * h))
        };
        let part = 0.5 / CELL_READS as f64;
        let ends = [
            slope(*lo, *first, part * (next - lo))?,
            slope(*hi, *last, part * (before - hi))?,
        ];
        let us: Vec<f64> = at.iter().map(|[u, _]| *u).collect();
        let values: Vec<Vec3> = at.iter().map(|[_, x]| number(*x)).collect();
        let knots: Vec<f64> = [*lo; 3]
            .into_iter()
            .chain(us.iter().copied())
            .chain([*hi; 3])
            .collect();
        let mut c = interp_knots_and_derivs(
            &values,
            &us,
            &KnotVector::from_slice(&knots)?,
            3,
            number(ends[0]),
            number(ends[1]),
        )?;
        let mut more = Vec::new();
        for w in us.windows(2) {
            let &[a, b] = w else { continue };
            if !(b - a >= 2.0 * least) {
                continue;
            }
            let mut off = false;
            for j in 1..CELL_READS {
                let u = a + (b - a) * j as f64 / CELL_READS as f64;
                if let Some([x, size]) = wanted(u)? {
                    off |= !((pull_from(&c, u, Side::Right)?[0] - x).abs()
                        <= (OFF * size).min(slip * (b - a)));
                }
            }
            if off {
                let mid = 0.5 * (a + b);
                let mid = places
                    .iter()
                    .copied()
                    .filter(|p| (p - mid).abs() <= SETTLE * (b - a))
                    .min_by(|p, q| (p - mid).abs().total_cmp(&(q - mid).abs()))
                    .unwrap_or(mid);
                if let Some(x) = read(mid)? {
                    more.push([mid, x]);
                }
            }
        }
        if more.is_empty() {
            // the ends are the values given, to the last bit
            let (first, last) = (*first, *last);
            if let Some(p) = c.cpts_mut().first_mut() {
                p.x = first;
            }
            if let Some(p) = c.cpts_mut().last_mut() {
                p.x = last;
            }
            return Ok(c);
        }
        at.extend(more);
        at.sort_by(|p, q| p[0].total_cmp(&q[0]));
    }
}

/// The part of `c` on `[lo, hi]` as a function.
fn part(c: &Curve, (lo, hi): (f64, f64)) -> Result<CurveFunction> {
    let c = if (lo, hi) == c.param_bounds() {
        c.clone()
    } else {
        c.extract_seg(lo, hi)?
    };
    let values = c.cpts().iter().map(|p| p.x).collect();
    CurveFunction::new(values, c.degree(), c.knots().to_vec())
}

/// Stretches joined at breaks that are not cuts: one curve, one field.
struct Joined<'a> {
    rows: &'a [Rows],
    lo: f64,
    hi: f64,
}

impl<'a> Joined<'a> {
    fn of(rows: &'a [Rows]) -> Result<Self> {
        let (Some(a), Some(b)) = (rows.first(), rows.last()) else {
            return Err(invalid("a stretch without its rows"));
        };
        let (lo, hi) = (a.bounds().0, b.bounds().1);
        Ok(Self { rows, lo, hi })
    }

    fn at(&self, u: f64) -> Result<End> {
        let r = self
            .rows
            .iter()
            .find(|r| u <= r.bounds().1)
            .or_else(|| self.rows.last())
            .ok_or_else(|| invalid("a stretch without its rows"))?;
        if u <= self.lo {
            r.end_and_second(false)
        } else if u >= self.hi {
            r.end_and_second(true)
        } else {
            r.at(u, false)
        }
    }
}

/// The neighbour's bend along the edge at the end `u` of the cell from there to `to`, and how fast it
/// changes along the edge, both along its normal; `None` where the side has no tangent plane.
pub(super) fn bend_at(r: &Rows, [u, to]: [f64; 2]) -> Result<Option<[Vec3; 2]>> {
    let before = to < u;
    let read = |u: f64| -> Result<Option<(Vec3, f64, Vec3)>> {
        let Ok(f) = Frame::of(&r.at(u, before)?) else {
            return Ok(None);
        };
        let second = r.e.derivs(u, reading(before), 2)?.get(2).copied();
        let bend = second.unwrap_or(Vec3::ZERO).dot(f.n) / (f.nn * f.t.length_squared());
        Ok(Some((f.n * bend, f.t.length(), f.n / f.nn.sqrt())))
    };
    // the slope of the parabola through the end and two places close beside it
    let h = (to - u) / 256.0;
    let (Some((here, speed, n)), Some((one, ..)), Some((two, ..))) =
        (read(u)?, read(u + h)?, read(u + 2.0 * h)?)
    else {
        return Ok(None);
    };
    let slope = (one * 4.0 - two - here * 3.0) / (2.0 * h * speed);
    Ok(Some([here, n * slope.dot(n)]))
}

/// How far the edge of `rows` turns towards the sheet between two places, in radians: only the parts
/// that turn that way count.
fn turned_towards(rows: &[Rows], [from, to]: [f64; 2]) -> Result<f64> {
    let mut turned = 0.0;
    for r in rows {
        for w in r.e.knots().windows(2) {
            let &[a, b] = w else { continue };
            let (a, b) = (a.max(from), b.min(to));
            if !(b > a) {
                continue;
            }
            let cell = (b - a) / CELL_READS as f64;
            for j in 0..CELL_READS {
                let u = a + (j as f64 + 0.5) * cell;
                let Ok(f) = Frame::of(&r.at(u, false)?) else {
                    continue;
                };
                let bend = r.e.derivs(u, reading(false), 2)?.get(2).copied();
                if let (Some(bend), Some((_, leave))) = (bend, f.leave().length_and_unit()) {
                    turned += (bend.dot(leave) / f.t.length()).max(0.0) * cell;
                }
            }
        }
    }
    Ok(turned)
}

impl SidePlan {
    /// How much of the free row's lean each of the `reaches` takes along it (module notes, All along the
    /// side). A closed run has no free end and takes none.
    pub(super) fn shares(&self, reaches: &[(usize, usize)]) -> Result<Vec<Share>> {
        let missing = || invalid("a stretch without its rows");
        let mut out = vec![Share::default(); reaches.len()];
        if self.wrap.is_some() {
            return Ok(out);
        }
        // the reaches that run on into each other smoothly share one lean
        let mut from = 0;
        for (i, &(_, end)) in reaches.iter().enumerate() {
            let runs_on = match reaches.get(i + 1) {
                Some(&(first, _)) if first == end => {
                    let before = self.rows.get(end - 1).ok_or_else(missing)?.end(true)?;
                    let after = self.rows.get(end).ok_or_else(missing)?.end(false)?;
                    parallel(Frame::of(&before)?.t, Frame::of(&after)?.t)
                }
                _ => false,
            };
            if runs_on {
                continue;
            }
            let first = reaches.get(from).ok_or_else(missing)?.0;
            let share = self.share_over(first, end)?;
            for slot in out.iter_mut().take(i + 1).skip(from) {
                *slot = share.clone();
            }
            from = i + 1;
        }
        Ok(out)
    }

    /// The share over the stretches `first..end`, which run on smoothly.
    fn share_over(&self, first: usize, end: usize) -> Result<Share> {
        let missing = || invalid("a stretch without its rows");
        let free = [
            first == 0 && !self.corners[0],
            end == self.rows.len() && !self.corners[1],
        ];
        if !(free[0] || free[1]) {
            return Ok(Share::default());
        }
        let rows = self.rows.get(first..end).ok_or_else(missing)?;
        let Joined { lo, hi, .. } = Joined::of(rows)?;
        let longest = self.free.iter().map(|d| d.length()).fold(0.0, f64::max);
        // how far the longer free end's row stands out, at most over the stretches
        let mut widest = 0.0_f64;
        // the joints where the neighbour's bend jumps: the place, how far along the edge, the most
        let mut joints: Vec<[f64; 3]> = Vec::new();
        let mut far = 0.0;
        let mut last: Option<Vec3> = None;
        // the bend at the end of the cell before, the order there and how far the row stands out
        let mut before: Option<([Vec3; 2], usize, f64)> = None;
        for (k, r) in rows.iter().enumerate() {
            let order = self.stretch_order(first + k)?;
            let row = longest * self.stands_out(first + k)?;
            widest = widest.max(row);
            // whether the stretch goes on along the edge of the one before, on one analytic face
            let owner = |k: usize| self.owner.get(k).copied();
            let analytic = owner(first + k).and_then(|o| self.analytic.get(o)) == Some(&true);
            let goes_on = k > 0 && owner(first + k) == owner(first + k - 1);
            let mut inside = analytic && goes_on;
            for w in r.e.knots().windows(2) {
                let &[a, b] = w else { continue };
                if !(b > a) {
                    continue;
                }
                for j in 0..=CELL_READS {
                    let done = j == CELL_READS;
                    let u = if done {
                        b
                    } else {
                        a + (b - a) * j as f64 / CELL_READS as f64
                    };
                    if let Ok(f) = Frame::of(&r.at(u, done)?) {
                        far += last.map_or(0.0, |p| (f.p - p).length());
                        last = Some(f.p);
                    }
                    if j == 0 && !inside {
                        if let (Some(([k0, c0], order0, row0)), Some([k1, c1])) =
                            (before, bend_at(r, [a, b])?)
                        {
                            let row = row.max(row0);
                            let mut crease = (k1 - k0).length() * row;
                            if order.min(order0) > 1 {
                                crease += 0.5 * (c1 - c0).length() * row * row;
                            }
                            if crease > CREASE {
                                joints.push([u, far, CREASE / crease]);
                            }
                        }
                    }
                }
                before = bend_at(r, [b, a])?.map(|bend| (bend, order, row));
                inside = analytic;
            }
        }
        let fall = (1.0 - KEPT) / 1.5 / widest;
        let mut shares = vec![0.0_f64; joints.len() + 2];
        if free[0] {
            let on: Vec<[f64; 2]> = joints.iter().map(|[_, at, most]| [*at, *most]).collect();
            let from = Share::from_end(&on, far, free[1], fall);
            for (s, x) in shares.iter_mut().zip(from) {
                *s = s.max(x);
            }
        }
        if free[1] {
            let on: Vec<[f64; 2]> = joints
                .iter()
                .rev()
                .map(|[_, at, most]| [far - at, *most])
                .collect();
            let from = Share::from_end(&on, far, free[0], fall);
            for (s, x) in shares.iter_mut().rev().zip(from) {
                *s = s.max(x);
            }
        }
        let reach = OWN_WAY * widest * (hi - lo) / far;
        let near = [
            joints.first().map_or(hi, |[u, _, _]| *u) - lo,
            hi - joints.last().map_or(lo, |[u, _, _]| *u),
        ];
        let mut own = [[0.0; 2]; 2];
        for ((own, at_end), (free, near)) in
            own.iter_mut().zip([false, true]).zip(free.iter().zip(near))
        {
            if *free {
                let way = reach.min(near);
                let turn = turned_towards(
                    rows,
                    if at_end {
                        [hi - way, hi]
                    } else {
                        [lo, lo + way]
                    },
                )?;
                *own = [way, step(1.0 - turn / SLIGHT)];
            }
        }
        let places = std::iter::once(lo)
            .chain(joints.iter().map(|[u, _, _]| *u))
            .chain(std::iter::once(hi));
        Ok(Share {
            held: places.zip(shares).map(|(u, s)| [u, s]).collect(),
            free,
            own,
        })
    }

    /// The pulls `known` at the places of the reaches, and with them the values at their ends, as those
    /// of rows that lean: a row's own length times `cos ψ`, by its share (module notes, The direction).
    /// `row` gives the free row, `lean` its `tan ψ` times the share.
    pub(super) fn lean_lengths(
        &mut self,
        reaches: &[(usize, usize)],
        known: &mut [Vec<PullAt>],
        shares: &[Share],
        row: &dyn Fn(f64) -> Result<Vec3>,
        lean: &dyn Fn(usize, f64, &Frame) -> Result<f64>,
    ) -> Result<()> {
        let missing = || invalid("a stretch without its rows");
        for (i, ((&(first, end), places), share)) in
            reaches.iter().zip(known).zip(shares).enumerate()
        {
            let last = places.len().saturating_sub(1);
            for (j, p) in places.iter_mut().enumerate() {
                let (part, own) = (share.at(p.u), share.own_at(p.u));
                let part = part + own * (1.0 - part);
                if part == 0.0 {
                    continue;
                }
                let e = Joined::of(self.rows.get(first..end).ok_or_else(missing)?)?.at(p.u)?;
                let tan = lean(i, p.u, &Frame::of(&e)?)?;
                p.cos = 1.0 / (1.0 + tan * tan).sqrt();
                let m = (1.0 - part + part * row(p.u)?.length() / p.pull()) * p.cos;
                p.alpha *= m;
                let values = if j == 0 {
                    self.starts.get_mut(first)
                } else if j == last {
                    self.ends.get_mut(end - 1)
                } else {
                    continue;
                };
                values.ok_or_else(missing)?.shorten(m);
            }
        }
        Ok(())
    }

    /// The `slopes` of the rows' lengths at the reaches' ends made those of their pulls, `cos ψ` of them, and
    /// what the change of `cos ψ` along the edge adds. Where the edge starts to turn (a line into an arc)
    /// that differs on the two sides, and the row itself runs on as it did.
    pub(super) fn lean_slopes(
        &self,
        reaches: &[(usize, usize)],
        known: &[Vec<PullAt>],
        slopes: &mut [[f64; 2]],
        shares: &[Share],
        lean: &dyn Fn(usize, f64, &Frame) -> Result<f64>,
    ) -> Result<Vec<[f64; 2]>> {
        let missing = || invalid("a stretch without its rows");
        let mut turns = vec![[0.0; 2]; reaches.len()];
        for (i, &(first, end)) in reaches.iter().enumerate() {
            let (Some(places), Some(slopes), Some(turns), Some(share)) = (
                known.get(i),
                slopes.get_mut(i),
                turns.get_mut(i),
                shares.get(i),
            ) else {
                return Err(missing());
            };
            if share.none() {
                continue;
            }
            let ([a, p, ..], [.., q, b]) = (places.as_slice(), places.as_slice()) else {
                return Err(missing());
            };
            let rows = Joined::of(self.rows.get(first..end).ok_or_else(missing)?)?;
            let cos = |u: f64, or: f64| -> Result<f64> {
                let Ok(f) = Frame::of(&rows.at(u)?) else {
                    return Ok(or);
                };
                let tan = lean(i, u, &f)?;
                Ok(1.0 / (1.0 + tan * tan).sqrt())
            };
            for ((at, next), (slope, turn)) in [(a, p), (b, q)]
                .into_iter()
                .zip(slopes.iter_mut().zip(turns))
            {
                let h = (next.u - at.u) / 1024.0;
                let (one, two) = (cos(at.u + h, at.cos)?, cos(at.u + 2.0 * h, at.cos)?);
                *turn = at.pull() / at.cos * (4.0 * one - two - 3.0 * at.cos) / (2.0 * h);
                *slope *= at.cos;
            }
        }
        Ok(turns)
    }

    /// The leans of the reach `i` of the plan's pulls, `tan` the lean for each step square to the edge at
    /// a place, in its frame. The values at its ends take them in [`SidePlan::lean_values`].
    pub(super) fn lean_over(
        &mut self,
        i: usize,
        tan: &dyn Fn(f64, &Frame) -> Result<f64>,
    ) -> Result<()> {
        let missing = || invalid("a stretch without its rows");
        let (first, end, pull) = self.pulls.get(i).ok_or_else(missing)?;
        let mut made = Vec::new();
        let mut from = *first;
        // from cut to cut: at a cut the edge's speed may jump, and `β`, `γ`, `δ` with it
        for k in (first + 1)..=*end {
            if k < *end && self.through.get(k).copied().unwrap_or(false) {
                continue;
            }
            let order = self.stretch_order(from)?;
            let joined = Joined::of(self.rows.get(from..k).ok_or_else(missing)?)?;
            let (lo, hi) = (joined.lo, joined.hi);
            // the frame, `α`, `β` and the size of `β`'s pull
            let lean = |u: f64| -> Result<Option<(End, Frame, [f64; 3])>> {
                let e = joined.at(u)?;
                let Ok(f) = Frame::of(&e) else {
                    return Ok(None);
                };
                let alpha = pull_from(pull, u, reading(u >= hi))?[0];
                let size = alpha * f.nn.sqrt() / f.t.length_squared();
                Ok(Some((e, f, [alpha, tan(u, &f)? * size, size])))
            };
            let mut sites = vec![lo];
            sites.extend(pull.knots().iter().copied().filter(|&u| lo < u && u < hi));
            sites.push(hi);
            sites.dedup();
            let fades = self.fades.get(from..k).unwrap_or(&[]).iter().flatten();
            let least = SETTLE * SETTLE * fades.copied().fold(f64::INFINITY, f64::min);
            let spline =
                |slip: f64, wanted: Wanted<'_>| through(&sites, slip, least, &self.places, wanted);
            let per = 1.0 / self.depth;
            let mut all = vec![
                spline(SLIP * per, &|u| {
                    Ok(lean(u)?.map(|(_, _, [_, b, size])| [b, size]))
                })?,
                spline(f64::INFINITY, &|u| {
                    Ok(lean(u)?.map(|(e, f, [_, b, _])| [-b * e.e1.w / f.w, per]))
                })?,
            ];
            for j in 0..if order < 2 { 0 } else { 3 } {
                let slip = if j == 0 {
                    SLIP * per * per
                } else {
                    f64::INFINITY
                };
                all.push(spline(slip, &|u| {
                    Ok(lean(u)?.map(|(e, f, [alpha, b, size])| {
                        let turned = lin4(-2.0 * alpha * b, e.nus, b * b, e.e2);
                        let (a, g, k) = f.decompose(&e, turned);
                        match j {
                            0 => [-g, size * per],
                            1 => [-a, alpha * per],
                            _ => [-k, per * per],
                        }
                    }))
                })?);
            }
            for (j, r) in joined.rows.iter().enumerate() {
                let (lo, hi) = r.bounds();
                let zero = || CurveFunction::new(vec![0.0; 2], 1, vec![lo, lo, hi, hi]);
                let mut lean = [zero()?, zero()?, zero()?, zero()?, zero()?];
                for (slot, c) in lean.iter_mut().zip(&all) {
                    *slot = part(c, (lo, hi))?;
                }
                made.push((from + j, lean));
            }
            from = k;
        }
        for (k, lean) in made {
            if let Some(slot) = self.leans.get_mut(k) {
                *slot = Some(lean);
            }
        }
        Ok(())
    }

    /// The values at every vertex with what the leans beside it add. The two sides of a vertex take the
    /// mean of the two as their common `T_1` and `T_2`, and what is over fades as its residual does.
    pub(super) fn lean_values(&mut self) -> Result<()> {
        let missing = || invalid("a stretch without its rows");
        for v in 0..=self.rows.len() {
            // before and after the vertex: the stretch, what its rows gain, its order
            let mut gains = [None, None];
            for (gain, at_end) in gains.iter_mut().zip([true, false]) {
                let Some(k) = (if at_end { v.checked_sub(1) } else { Some(v) }) else {
                    continue;
                };
                let Some(Some(lean)) = self.leans.get(k) else {
                    continue;
                };
                let order = self.stretch_order(k)?;
                let e = self
                    .rows
                    .get(k)
                    .ok_or_else(missing)?
                    .end_and_second(at_end)?;
                let adds = ends_of(lean, at_end)?;
                let values = if at_end {
                    self.ends.get_mut(k)
                } else {
                    self.starts.get_mut(k)
                };
                let x = values.ok_or_else(missing)?;
                let was = *x;
                *x = with_lean(&was, &adds, 1.0);
                let [b, r, g, d, kappa] = adds.map(|[value, _]| value);
                let mut rows = [span(&e, 0.0, b, r), CPoint::ZERO];
                if order > 1 {
                    let turned = lin4(
                        1.0,
                        base2(&e, x.alpha, x.beta),
                        -1.0,
                        base2(&e, was.alpha, was.beta),
                    );
                    rows[1] = lin4(1.0, turned, 1.0, span(&e, d, g, kappa));
                }
                *gain = Some((k, rows, order));
            }
            let joined = self.joined.get(v).copied().unwrap_or(false);
            for m in 0..2 {
                let there: Vec<CPoint> = gains
                    .iter()
                    .flatten()
                    .filter(|(_, _, order)| *order > m)
                    .filter_map(|(_, rows, _)| rows.get(m).copied())
                    .collect();
                let part = 1.0 / there.len().max(1) as f64;
                let mean = there
                    .iter()
                    .fold(CPoint::ZERO, |sum, p| lin4(1.0, sum, part, *p));
                for (gain, values) in gains.iter().zip([&mut self.ends, &mut self.starts]) {
                    let Some((k, rows, order)) = gain else {
                        continue;
                    };
                    let (Some(x), Some(own)) = (values.get_mut(*k), rows.get(m)) else {
                        continue;
                    };
                    if *order <= m {
                        continue;
                    }
                    let (common, left) = if m == 0 {
                        (&mut x.c1, &mut x.r1)
                    } else {
                        (&mut x.c2, &mut x.r2)
                    };
                    *common = lin4(1.0, *common, 1.0, mean);
                    if !joined {
                        *left = lin4(1.0, *left, 1.0, lin4(1.0, mean, -1.0, *own));
                    }
                }
            }
        }
        Ok(())
    }
}
