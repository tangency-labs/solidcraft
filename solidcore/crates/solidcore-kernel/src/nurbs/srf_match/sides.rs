//! One to four sides of a surface matched at once ([`match_sides`]): each side is put on its own
//! target and continues it in position (order 0), tangent plane (1), curvature (2) or change of
//! curvature (3), and all of them hold together, the corners two of them share included.
//!
//! Not upstream. The surface is a non-rational, clamped B-spline surface; a side is a side of its
//! parameter box, a target a chain of curves on another surface ([`SideAsk`]), which may be of any
//! kind: only its points and partial derivatives are read.
//!
//! **Rows.** Counted from a side, the clamped knots `u_i` of its direction across give the
//! surface's k-th derivative across the side as `C_k P_k` and terms of the rows before `P_k`, with
//! `C_k = prod_(j=1..k) (p - k + j) / (u_(p+j) - u_k)` ([`Axis::lead`]). Position therefore fixes
//! row 0, tangency the part of row 1 along the target's normal, curvature that of row 2 and its
//! change that of row 3. Two sides that meet, of orders a and b, share the (a+1) x (b+1) control
//! points at their corner.
//!
//! **Stages.** The orders are taken one after another (Salvi and Várady, *Hierarchical Surface
//! Fairing with Constraints*): stage k moves row k of every side of order k or more and no row
//! before it, so what an earlier stage reached stays.
//! 1. At the Greville abscissae of a side, what is missing: for k = 0 the way to the target's
//!    point; for k > 0 a length along the target's normal n. With c the surface's section inwards
//!    from the side and T the target, `T(s(t))` the curve on the target that c should continue, the
//!    parts of `T(s) = c` along n are ([`normal_miss`]), s' and s'' being the coordinates, in the
//!    target's first partials, of `c'` and of `c'' - T2[s', s']`:
//!
//! ```text
//! k = 1:  n . c'   = 0
//! k = 2:  n . c''  = n . T2[s', s']
//! k = 3:  n . c''' = n . (T3[s', s', s'] + 3 T2[s', s''])
//! ```
//! 2. Row k moves by a spline on the surface's own knots that makes this up at those places. Its
//!    control points move along one direction for the whole surface where every target normal is
//!    within 60 degrees of it, so a target that is a polynomial graph gives a polynomial face, and
//!    each along the target's normal beside it otherwise. Control points that a stage before, on a
//!    side that meets this one, has set are held. The one both sides set in this stage, `(k, k)`,
//!    moves along one direction for both and takes the mean of their answers, which are equal where
//!    the targets agree at the corner.
//! 3. The rest of the net follows by a Boolean sum of the two directions, the rows behind row k
//!    too (held still, they would leave the surface's pace across the side to grow as its spans are
//!    halved, wherever row 0 moves along the target and not only off it): the moved rows spread
//!    along u, and along v, each with the least bending over that direction's abscissae
//!    ([`Axis::spread`]), less the product of both. It repeats every moved row exactly, because the
//!    rows agree in the corner blocks. The side opposite a matched one keeps its place and as many
//!    rows as the matched side's order fixes, unless it is matched too; only a corner that a matched
//!    side takes along moves, the kept side bending evenly to its other end.
//! 4. The seams are measured, between those places too. Where one misses, the spans along it are
//!    halved and everything starts again from the surface as it was.
//!
//! **Corners.** Before anything is built the targets are compared where two sides meet: chains that
//! end apart, and tangent planes that differ, can be met by no surface and are refused with the
//! size of the difference ([`SidesRefused`]). Targets that only curve differently there (in the
//! twist `II(a, b)` or in the curvature along one of the two edges) leave a miss that halving the
//! spans only squeezes against the corner, bending the surface hard; so such a corner is named
//! ([`SidesMatched::conflicts`]), and for the tangent planes and curvatures of its two sides alone
//! the spans are halved only while a step lowers the worst miss [`GAIN`] times. The positions of
//! those sides, and everything about the others, agree with what is asked at that corner and are
//! brought within the limits as without it. Only these second derivatives are compared: targets that
//! first differ in a higher one are not named, and the seams say what is left.
//!
//! **The way a side leaves.** A stage takes from a section only what stands off the target's tangent
//! plane, so a surface that starts back over its target would be laid flat on it, a cusp at the
//! seam. A side of order 1 or more whose surface, put in position, leaves towards the target's own
//! face, or square to its tangent plane, is refused ([`SidesRefused::Back`]).
//!
//! Bounded: [`HALVINGS`] halvings, [`MAX_COUNT`] control points each way; no recursion.

use std::iter::repeat_n;

use super::{at2, point as surface_point, side_at};
use crate::error::{Result, SolidError};
use crate::eval::Partials;
use crate::math::det;
use crate::math::{Vec3, EFF_ZERO};
use crate::nurbs::basis_basic::basis_derivs;
use crate::nurbs::crv_basic::Boundary;
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::CPoint;
use crate::nurbs::srf_attach::strip::clamped;
use crate::nurbs::srf_basic::{Direction, Surface};
use crate::nurbs::srf_tool::p1::insert_knots;
use crate::nurbs::srf_tool::p2::elevate_degree;

mod chain;
use chain::Chain;

const OP: &str = "nurbs::srf_match::match_sides";

/// The highest order a side can be matched with.
pub const MAX_ORDER: usize = 3;

/// The most times the spans along a side that misses are halved.
const HALVINGS: usize = 5;

/// The most control points each way.
const MAX_COUNT: usize = 260;

/// The most control points each way of a surface that is matched: a row's equations grow with the
/// third power of their number.
const MAX_GIVEN: usize = 1000;

/// The most knots carried over from a target's edge, and the most at which each keeps the
/// multiplicity that holds the edge exactly.
const MAX_CARRIED: usize = 32;
const MAX_EXACT: usize = 24;

/// How many times a halving has to lower the worst miss of the sides whose targets disagree at a
/// corner to go on for their sake: such a miss halves with the spans, that of a smooth target falls
/// at least 4 times once the spans are short against its features.
const GAIN: f64 = 3.0;

/// The least part of the way a side leaves that must lie in the target's tangent plane, square to the
/// edge and away from the target's face: a little over 1 degree from square.
const ONWARD: f64 = 0.02;

/// The share of the caller's limits aimed at, so that what is reported as held is held well.
const AIM: f64 = 0.2;

/// The largest angle (radians) the tangent planes of two targets may make at a corner: 0.05 degrees.
const PLANES: f64 = 8.726_646_259_971_648e-4;

/// The least cosine between every target normal and the one direction of all moves: 60 degrees.
const ONE_WAY: f64 = 0.5;

/// The degree along a side whose target's edge gives none (an arc, a chain of several curves).
const ALONG: usize = 5;

/// The places measured inside each knot span of a side, as parts of the span.
const BETWEEN: [f64; 7] = [0.02, 0.1, 0.3, 0.5, 0.7, 0.9, 0.98];

/// One curve of a target's chain, run the chain's way: its point and its derivative by `f`, the
/// share of its own parameter range, 0 to 1. `None` where it cannot be evaluated.
pub type ChainCurve<'a> = &'a dyn Fn(f64) -> Option<(Vec3, Vec3)>;

/// The target surface's partial derivatives at a point of the chain, given the point, the way the
/// chain runs there and the way the matched surface leaves. `None` off the target.
pub type TargetPartials<'a> = &'a dyn Fn(Vec3, Vec3, Vec3) -> Option<Partials>;

/// The degree and inner knots (each with its multiplicity) of a chain of one spline curve, the
/// knots as shares of its parameter range.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Carried {
    /// The curve's degree.
    pub degree: usize,
    /// Its inner knots and their multiplicities, rising.
    pub knots: Vec<(f64, usize)>,
}

impl Carried {
    /// What the spline curve of `degree` on `knots` carries, run from its parameter `from` to `to`
    /// (either way round).
    #[must_use]
    pub fn of(degree: usize, knots: &[f64], [from, to]: [f64; 2]) -> Self {
        let near = (to - from).abs() * 1e-9;
        let (lo, hi) = (from.min(to) + near, from.max(to) - near);
        let mut inner: Vec<(f64, usize)> = Vec::new();
        for &knot in knots.iter().filter(|k| **k > lo && **k < hi) {
            let share = (knot - from) / (to - from);
            match inner.last_mut() {
                Some((last, times)) if (share - *last).abs() <= 1e-9 => *times += 1,
                _ => inner.push((share, 1)),
            }
        }
        inner.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self {
            degree,
            knots: inner,
        }
    }
}

/// What one side of a surface is matched to.
pub struct SideAsk<'a> {
    /// The side of the surface's parameter box.
    pub side: Boundary,
    /// The order of contact, 0 to [`MAX_ORDER`].
    pub order: usize,
    /// The target's chain, curve after curve; whichever way it runs against the side.
    pub chain: Vec<ChainCurve<'a>>,
    /// The surface the chain lies on.
    pub partials: TargetPartials<'a>,
    /// The chain's knots, where it is one polynomial spline.
    pub carried: Option<Carried>,
    /// Whether the boundary of the target's face, which runs counter-clockwise about the normal
    /// `S_u x S_v`, runs the chain's way: it tells the side of the chain the face lies on. `None`
    /// where that does not matter (another face goes on smoothly there) or is not known.
    pub runs_along: Option<bool>,
}

/// What counts as holding an order, and as one point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidesLimits {
    /// The gap between a side and its target.
    pub gap: f64,
    /// The angle between the normals, radians.
    pub angle: f64,
    /// The difference of the normal curvatures across the seam, as a share of the larger of them
    /// (at least of one over the surface's size).
    pub curvature: f64,
    /// The difference of their changes, as a share of the larger, at least of that curvature over
    /// the surface's size.
    pub change: f64,
    /// How far apart two targets' chains may end at a corner.
    pub corner: f64,
}

/// A matched side, measured along all of it: the worst of each measure its order asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SideSeam {
    /// The gap to the target's chain, parameter for parameter.
    pub gap: f64,
    /// The angle between the two surfaces' normals, radians, and where it is worst.
    pub angle: f64,
    /// The difference of the normal curvatures across the seam.
    pub curvature: f64,
    /// That as [`SidesLimits::curvature`] counts it.
    pub curvature_share: f64,
    /// The difference of the changes of that curvature along the surface's section.
    pub change: f64,
    /// That as [`SidesLimits::change`] counts it.
    pub change_share: f64,
    /// Where the angle is worst.
    pub worst: Option<Vec3>,
}

impl SideSeam {
    /// The highest order up to `order` that holds within `limits`; `None` where not even the
    /// position does.
    #[must_use]
    pub fn held(&self, order: usize, limits: &SidesLimits) -> Option<usize> {
        let holds = [
            self.gap <= limits.gap,
            self.angle <= limits.angle,
            self.curvature_share <= limits.curvature,
            self.change_share <= limits.change,
        ];
        let reached = holds.iter().take_while(|h| **h).count();
        reached.min(order.saturating_add(1)).checked_sub(1)
    }

    /// The worst measure an order asks for, as a share of its limit.
    fn worst_share(&self, order: usize, limits: &SidesLimits) -> f64 {
        [
            self.gap / limits.gap,
            self.angle / limits.angle,
            self.curvature_share / limits.curvature,
            self.change_share / limits.change,
        ]
        .into_iter()
        .take(order.saturating_add(1))
        .fold(0.0, f64::max)
    }
}

/// Two targets that curve differently where their sides meet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerConflict {
    /// The two sides, as numbers in the list asked for.
    pub sides: [usize; 2],
    /// The corner.
    pub at: Vec3,
}

/// A surface matched on several sides.
#[derive(Clone, Debug, PartialEq)]
pub struct SidesMatched {
    /// The surface.
    pub surface: Surface,
    /// Each side asked for, in the order asked.
    pub seams: Vec<SideSeam>,
    /// The corners where no surface can hold both sides' orders.
    pub conflicts: Vec<CornerConflict>,
    /// Whether the surface's normal turns over somewhere on a grid of it.
    pub folds: bool,
}

/// Why no surface meets the sides together; the sides are numbers in the list asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SidesRefused {
    /// Two entries are for one side.
    OneSide {
        /// The two entries.
        sides: [usize; 2],
    },
    /// The chains of two sides that meet end apart.
    Apart {
        /// The two entries.
        sides: [usize; 2],
        /// The end of the first one's chain.
        at: Vec3,
        /// How far the other's is from it.
        distance: f64,
    },
    /// The tangent planes of two sides' targets differ where they meet, or the chain of a side held
    /// in position only leaves the other's tangent plane.
    Planes {
        /// The two entries.
        sides: [usize; 2],
        /// The corner.
        at: Vec3,
        /// The angle between them, radians.
        angle: f64,
    },
    /// A side to be smooth with its target leaves it back over the target's own face, or square to
    /// it.
    Back {
        /// The entry.
        side: usize,
        /// Where on the side.
        at: Vec3,
    },
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

// ---- sides and rows ------------------------------------------------------------------------------

/// Whether the rows of `side` run along v (it pins u).
const fn pins_u(side: Boundary) -> bool {
    matches!(side, Boundary::Left | Boundary::Right)
}

/// Whether `side` is at the end of the parameter it pins.
const fn at_end(side: Boundary) -> bool {
    matches!(side, Boundary::Right | Boundary::Top)
}

const fn opposite(side: Boundary) -> Boundary {
    match side {
        Boundary::Left => Boundary::Right,
        Boundary::Right => Boundary::Left,
        Boundary::Bottom => Boundary::Top,
        Boundary::Top => Boundary::Bottom,
    }
}

/// The sides at the start and at the end of `side`.
const fn beside(side: Boundary) -> [Boundary; 2] {
    if pins_u(side) {
        [Boundary::Bottom, Boundary::Top]
    } else {
        [Boundary::Left, Boundary::Right]
    }
}

/// `count` values, the `i`-th `f(i)`.
fn tabulate<T>(count: usize, f: impl FnMut(usize) -> T) -> Vec<T> {
    (0..count).map(f).collect()
}

/// The `i`-th of `count` from the start, or from the end.
fn counted(i: usize, count: usize, from_end: bool) -> Option<usize> {
    if i >= count {
        None
    } else if from_end {
        (count - 1).checked_sub(i)
    } else {
        Some(i)
    }
}

/// A rectangle of vectors, one per control point.
#[derive(Clone)]
struct Grid {
    cols: usize,
    cells: Vec<Vec3>,
}

impl Grid {
    fn zero(rows: usize, cols: usize) -> Self {
        Self {
            cols,
            cells: repeat_n(Vec3::ZERO, rows.saturating_mul(cols)).collect(),
        }
    }

    fn at(&self, i: usize, j: usize) -> Result<Vec3> {
        let cell = self
            .cells
            .get(i.saturating_mul(self.cols).saturating_add(j));
        cell.copied()
            .ok_or_else(|| invalid("a control point past the net"))
    }

    fn set(&mut self, i: usize, j: usize, to: Vec3) -> Result<()> {
        let at = i.saturating_mul(self.cols).saturating_add(j);
        let cell = self.cells.get_mut(at);
        *cell.ok_or_else(|| invalid("a control point past the net"))? = to;
        Ok(())
    }
}

/// One parameter direction of a surface.
struct Axis {
    degree: usize,
    knots: Vec<f64>,
    count: usize,
    /// The Greville abscissa of each control point.
    places: Vec<f64>,
}

impl Axis {
    fn of(s: &Surface, u: bool) -> Self {
        let (p, q) = s.degrees();
        let (degree, knots, count) = if u {
            (p, s.u_knots(), s.n() + 1)
        } else {
            (q, s.v_knots(), s.m() + 1)
        };
        Self {
            degree,
            knots: knots.to_vec(),
            count,
            places: tabulate(count, |i| {
                knots.iter().skip(i + 1).take(degree).sum::<f64>() / degree as f64
            }),
        }
    }

    fn range(&self) -> (f64, f64) {
        let first = self.knots.first().copied().unwrap_or(0.0);
        (first, self.knots.last().copied().unwrap_or(1.0))
    }

    /// The share of the range `t` is at.
    fn share(&self, t: f64) -> f64 {
        let (lo, hi) = self.range();
        ((t - lo) / (hi - lo)).clamp(0.0, 1.0)
    }

    /// Every control point's basis function at `t`.
    fn basis(&self, t: f64) -> Result<Vec<f64>> {
        let kv = KnotVector::from_slice(&self.knots)?;
        let b = basis_derivs(&kv, self.degree, t, side_at(t, self.range().1), 0)?;
        let first = b
            .span
            .checked_sub(self.degree)
            .ok_or_else(|| invalid("a knot span before the first"))?;
        let values = b
            .derivs
            .first()
            .ok_or_else(|| invalid("no basis functions"))?;
        Ok(tabulate(self.count, |i| {
            i.checked_sub(first)
                .and_then(|r| values.get(r))
                .copied()
                .unwrap_or(0.0)
        }))
    }

    /// `C_k`: what the k-th derivative inwards at an end is by row k (see the module notes).
    fn lead(&self, k: usize, from_end: bool) -> Result<f64> {
        let (lo, hi) = self.range();
        let knot = |i: usize| {
            let k = counted(i, self.knots.len(), from_end).and_then(|i| self.knots.get(i));
            k.map(|k| if from_end { lo + hi - k } else { *k })
                .ok_or_else(|| invalid("a knot past the vector"))
        };
        let p = self.degree;
        if k > p {
            return Err(invalid("a degree below the order"));
        }
        let mut lead = 1.0;
        for j in 1..=k {
            let span = knot(p + j)? - knot(k)?;
            if !(span > 0.0) {
                return Err(invalid("an empty first span across a side"));
            }
            lead *= (p - k + j) as f64 / span;
        }
        Ok(lead)
    }

    /// How a move of the control points `given` (numbers along this direction) spreads to each
    /// control point: `[i][a]` the share of the `a`-th one's move the `i`-th takes. The spread is
    /// the one that bends least, its second divided differences over the abscissae squared and
    /// summed, each by the length it stands for.
    fn spread(&self, given: &[usize]) -> Result<Vec<Vec<f64>>> {
        let free: Vec<usize> = (0..self.count).filter(|i| !given.contains(i)).collect();
        let mut bends: Vec<[(usize, f64); 3]> = Vec::new();
        for (i, w) in self.places.windows(3).enumerate() {
            let &[a, b, c] = w else { continue };
            let (h0, h1) = (b - a, c - b);
            if !(h0 > 0.0 && h1 > 0.0) {
                return Err(invalid("two control points at one place along a side"));
            }
            let by = 2.0 * ((h0 + h1) / 2.0).sqrt();
            bends.push([
                (i, by / (h0 * (h0 + h1))),
                (i + 1, -by / (h0 * h1)),
                (i + 2, by / (h1 * (h0 + h1))),
            ]);
        }
        let column = |k: usize, sign: f64| -> Vec<f64> {
            let of = |b: &[(usize, f64); 3]| b.iter().find(|(i, _)| *i == k).map_or(0.0, |x| x.1);
            bends.iter().map(|b| sign * of(b)).collect()
        };
        let columns: Vec<Vec<f64>> = free.iter().map(|k| column(*k, 1.0)).collect();
        let sides: Vec<Vec<f64>> = given.iter().map(|k| column(*k, -1.0)).collect();
        let solved = least_squares(&columns, &sides)?;
        Ok(tabulate(self.count, |i| {
            let at = free.iter().position(|f| *f == i);
            given
                .iter()
                .zip(&solved)
                .map(|(g, x)| match at {
                    Some(at) => x.get(at).copied().unwrap_or(0.0),
                    None => f64::from(u8::from(*g == i)),
                })
                .collect()
        }))
    }
}

/// For each of `sides` the `x` with the least `|sum x_k columns_k - side|`, by orthogonal columns
/// (Gram and Schmidt's, each taken twice, which keeps them square to rounding).
fn least_squares(columns: &[Vec<f64>], sides: &[Vec<f64>]) -> Result<Vec<Vec<f64>>> {
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let take = |from: &mut [f64], by: f64, what: &[f64]| {
        for (f, w) in from.iter_mut().zip(what) {
            *f -= by * w;
        }
    };
    let mut square: Vec<Vec<f64>> = Vec::new();
    // Each column's shares of the square ones before it, and what is left of it.
    let mut shares: Vec<(Vec<f64>, f64)> = Vec::new();
    for c in columns {
        let mut w = c.clone();
        let mut own: Vec<f64> = repeat_n(0.0, square.len()).collect();
        for _ in 0..2 {
            for (s, q) in own.iter_mut().zip(&square) {
                let d = dot(&w, q);
                take(&mut w, d, q);
                *s += d;
            }
        }
        let left = dot(&w, &w).sqrt();
        if !(left > 1e-13 * dot(c, c).sqrt()) {
            return Err(invalid("rows that do not fix the surface"));
        }
        square.push(w.iter().map(|x| x / left).collect());
        shares.push((own, left));
    }
    let solve = |side: &Vec<f64>| {
        let mut rest = side.clone();
        let mut b: Vec<f64> = Vec::new();
        for q in &square {
            let d = dot(&rest, q);
            take(&mut rest, d, q);
            b.push(d);
        }
        // From the last unknown to the first: each, once known, leaves the equations before it.
        let mut x = Vec::new();
        while let (Some(v), Some((own, left))) = (b.pop(), shares.get(b.len())) {
            let v = v / left;
            take(&mut b, v, own);
            x.push(v);
        }
        x.reverse();
        x
    };
    Ok(sides.iter().map(solve).collect())
}

// ---- the target at a place --------------------------------------------------------------------

/// The target's surface at a place: its partials and unit normal.
struct Jet {
    t: Partials,
    n: Vec3,
}

impl Jet {
    fn of(t: &Partials) -> Result<Self> {
        let n = partial(t, 1, 0)
            .cross(partial(t, 0, 1))
            .unitize()
            .map_err(|_| invalid("the target has no tangent plane at a place of its edge"))?;
        Ok(Self { t: *t, n })
    }

    /// The coordinates, in the two first partials, of the part of `w` in the tangent plane.
    fn coordinates(&self, w: Vec3) -> Result<[f64; 2]> {
        let (a, b) = (partial(&self.t, 1, 0), partial(&self.t, 0, 1));
        let (e, f, g) = (a.dot(a), a.dot(b), b.dot(b));
        let det = e * g - f * f;
        if !(det > 0.0) {
            return Err(invalid(
                "the target has no tangent plane at a place of its edge",
            ));
        }
        let (x, y) = (w.dot(a), w.dot(b));
        Ok([(g * x - f * y) / det, (e * y - f * x) / det])
    }

    /// `T2[a, b]`.
    fn second(&self, a: [f64; 2], b: [f64; 2]) -> Vec3 {
        let ([a0, a1], [b0, b1]) = (a, b);
        partial(&self.t, 2, 0) * (a0 * b0)
            + partial(&self.t, 1, 1) * (a0 * b1 + a1 * b0)
            + partial(&self.t, 0, 2) * (a1 * b1)
    }

    /// The second fundamental form on two unit directions of the tangent plane, by the normal `n`.
    fn form(&self, a: Vec3, b: Vec3, n: Vec3) -> Result<f64> {
        let second = self.second(self.coordinates(a)?, self.coordinates(b)?);
        Ok(second.dot(self.n) * if self.n.dot(n) < 0.0 { -1.0 } else { 1.0 })
    }
}

/// `t[i][j]`, 0 past the table.
fn partial(t: &Partials, i: usize, j: usize) -> Vec3 {
    t.get(i)
        .and_then(|r| r.get(j))
        .copied()
        .unwrap_or(Vec3::ZERO)
}

/// What the k-th derivative inwards `c[k]` of a section lacks along the target's normal to
/// continue the target, those before it continuing it (the module notes' equations), and the
/// target's own part: what `n . c[k]` should be.
fn normal_miss(jet: &Jet, c: &[Vec3; 4], k: usize) -> Result<(f64, f64)> {
    let [_, c1, c2, c3] = *c;
    let first = jet.coordinates(c1)?;
    let (want, now) = match k {
        1 => (Vec3::ZERO, c1),
        2 => (jet.second(first, first), c2),
        _ => {
            let bent = jet.second(first, first);
            let second = jet.coordinates(c2 - bent)?;
            let [a, b] = first;
            let third = partial(&jet.t, 3, 0) * (a * a * a)
                + partial(&jet.t, 2, 1) * (3.0 * a * a * b)
                + partial(&jet.t, 1, 2) * (3.0 * a * b * b)
                + partial(&jet.t, 0, 3) * (b * b * b);
            (third + jet.second(first, second) * 3.0, c3)
        }
    };
    let want = jet.n.dot(want);
    Ok((want - jet.n.dot(now), want))
}

/// One side asked for, its chain run the side's way.
struct Target<'a> {
    ask: &'a SideAsk<'a>,
    chain: Chain<'a>,
}

impl Target<'_> {
    /// The target's point at the share `f` of the side, and the chain's derivative by it.
    fn place(&self, f: f64) -> Result<(Vec3, Vec3)> {
        self.chain.at(f)
    }

    /// The target's surface there, for a surface leaving along `leave`.
    fn jet(&self, (point, run): (Vec3, Vec3), leave: Vec3) -> Result<Jet> {
        let run = if self.chain.reversed { run * -1.0 } else { run };
        let partials = (self.ask.partials)(point, run, leave);
        let off = || invalid("a picked edge is not on its target's surface");
        Jet::of(&partials.ok_or_else(off)?)
    }
}

/// The surface's section inwards from `side` at the share `f` of it: the point and three
/// derivatives by the parameter across, and the derivative along the side.
fn section(s: &Surface, side: Boundary, f: f64) -> Result<([Vec3; 4], Vec3)> {
    let r = s.parameter_bounds();
    let (lo, hi) = if pins_u(side) {
        (r.vb, r.vt)
    } else {
        (r.ul, r.ur)
    };
    let along = lo + (hi - lo) * f;
    let (u, v) = match side {
        Boundary::Left => (r.ul, along),
        Boundary::Right => (r.ur, along),
        Boundary::Bottom => (along, r.vb),
        Boundary::Top => (along, r.vt),
    };
    let d = s.derivs(u, v, side_at(u, r.ur), side_at(v, r.vt), false, 3, 3)?;
    let across = |k: usize| {
        let d = if pins_u(side) {
            at2(&d, k, 0)?
        } else {
            at2(&d, 0, k)?
        };
        let turned = at_end(side) && k % 2 == 1;
        Ok::<_, SolidError>(if turned { d * -1.0 } else { d })
    };
    let along = if pins_u(side) {
        at2(&d, 0, 1)?
    } else {
        at2(&d, 1, 0)?
    };
    Ok(([across(0)?, across(1)?, across(2)?, across(3)?], along))
}

// ---- the match -----------------------------------------------------------------------------------

/// `srf` with the sides of `asks` put on their targets, all at once; see the module notes.
///
/// # Errors
/// `InvalidInput` for no side or more than four, an order past [`MAX_ORDER`], limits not positive,
/// a rational or unclamped surface, a target with no tangent plane at its edge or whose edge is off
/// it; those of `poll`, which is asked before every stage whether to go on, of the refinement and of
/// the evaluations. What keeps the sides from meeting is not an error but the inner
/// [`SidesRefused`].
pub fn match_sides(
    srf: &Surface,
    asks: &[SideAsk<'_>],
    limits: &SidesLimits,
    poll: &dyn Fn() -> Result<()>,
) -> Result<std::result::Result<SidesMatched, SidesRefused>> {
    if asks.is_empty() || asks.len() > 4 || asks.iter().any(|a| a.order > MAX_ORDER) {
        return Err(invalid("one to four sides, each of order 0 to 3"));
    }
    let limited = [
        limits.gap,
        limits.angle,
        limits.curvature,
        limits.change,
        limits.corner,
    ];
    if !limited.iter().all(|l| l.is_finite() && *l > 0.0) {
        return Err(invalid("a limit that is not positive"));
    }
    if srf.is_rational() || !clamped(srf) {
        return Err(invalid("a rational or unclamped surface"));
    }
    if srf.n().max(srf.m()) >= MAX_GIVEN {
        return Err(invalid(
            "a surface of more than 1000 control points along a side",
        ));
    }
    for (i, a) in asks.iter().enumerate() {
        if let Some(j) = asks.iter().take(i).position(|b| b.side == a.side) {
            return Ok(Err(SidesRefused::OneSide { sides: [j, i] }));
        }
    }
    let targets = asks
        .iter()
        .map(|ask| {
            let ends = [
                section(srf, ask.side, 0.0)?.0,
                section(srf, ask.side, 1.0)?.0,
            ];
            let ends = ends.map(|[p, ..]| p);
            Ok(Target {
                ask,
                chain: Chain::of(&ask.chain, ends)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let conflicts = match corners(srf, &targets, limits)? {
        Ok(conflicts) => conflicts,
        Err(refused) => return Ok(Err(refused)),
    };
    let size = size(srf)?;
    let mut base = prepared(srf, &targets)?;
    let at_conflict = |i: usize| conflicts.iter().any(|c| c.sides.contains(&i));
    let mut best: Option<(Misses, Surface, Vec<SideSeam>)> = None;
    for halving in 0..=HALVINGS {
        let made = match built(&base, &targets, poll)? {
            Ok(made) => made,
            Err(refused) => return Ok(Err(refused)),
        };
        let seams = targets
            .iter()
            .map(|t| measured(&made, t, size))
            .collect::<Result<Vec<_>>>()?;
        // What each side misses, and how much of that no corner stands in the way of.
        let each: Vec<Misses> = targets
            .iter()
            .zip(&seams)
            .enumerate()
            .map(|(i, (t, s))| {
                let all = s.worst_share(t.ask.order, limits) / AIM;
                let clear = if at_conflict(i) {
                    s.worst_share(0, limits) / AIM
                } else {
                    all
                };
                Misses { all, clear }
            })
            .collect();
        let worst = each.iter().fold(Misses::default(), |a, m| Misses {
            all: a.all.max(m.all),
            clear: a.clear.max(m.clear),
        });
        // Whether this step helps the sides at such a corner enough to go on for them.
        let before = best.as_ref().map(|(w, ..)| *w);
        let gained = before.is_none_or(|b| worst.all < b.all / GAIN);
        let better = before.is_none_or(|b| {
            let cleared = b.clear > 1.0 && worst.clear < b.clear;
            cleared || (gained && worst.clear <= b.clear.max(1.0))
        });
        if better {
            best = Some((worst, made, seams));
        }
        if !(worst.all > 1.0) || halving == HALVINGS {
            break;
        }
        // The spans along each side that misses.
        let missing = |u: bool| {
            let mut along = targets
                .iter()
                .zip(&each)
                .filter(|(t, _)| pins_u(t.ask.side) != u);
            along.any(|(_, m)| if gained { m.all > 1.0 } else { m.clear > 1.0 })
        };
        let (along_u, along_v) = (missing(true), missing(false));
        if !(along_u || along_v) {
            break;
        }
        let Some(finer) = halved(&base, [along_u, along_v])? else {
            break;
        };
        base = finer;
    }
    let (_, surface, seams) = best.ok_or_else(|| invalid("no surface was built"))?;
    let folds = folds(&surface)?;
    Ok(Ok(SidesMatched {
        surface,
        seams,
        conflicts,
        folds,
    }))
}

/// How far sides are from holding, as multiples of the limits aimed at: in all, and in what no
/// disagreement at a corner keeps them from reaching.
#[derive(Clone, Copy, Debug, Default)]
struct Misses {
    all: f64,
    clear: f64,
}

/// The diagonal of the surface's four corners' box.
fn size(s: &Surface) -> Result<f64> {
    let r = s.parameter_bounds();
    let a = surface_point(s, r.ul, r.vb)?;
    let (mut lo, mut hi) = (a, a);
    for (u, v) in [(r.ur, r.vb), (r.ul, r.vt), (r.ur, r.vt)] {
        let p = surface_point(s, u, v)?;
        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    let size = (hi - lo).length();
    if !(size > EFF_ZERO) {
        return Err(invalid("a surface of no size"));
    }
    Ok(size)
}

/// The corners two sides share: refused where no surface meets both, otherwise those where the
/// targets curve differently.
fn corners(
    srf: &Surface,
    targets: &[Target<'_>],
    limits: &SidesLimits,
) -> Result<std::result::Result<Vec<CornerConflict>, SidesRefused>> {
    let mut conflicts = Vec::new();
    for (i, a) in targets
        .iter()
        .enumerate()
        .filter(|(_, t)| pins_u(t.ask.side))
    {
        for (j, b) in targets
            .iter()
            .enumerate()
            .filter(|(_, t)| !pins_u(t.ask.side))
        {
            let sides = [i.min(j), i.max(j)];
            // Where along each side the other meets it.
            let (fa, fb) = (end(b.ask.side), end(a.ask.side));
            let (pa, pb) = (a.place(fa)?, b.place(fb)?);
            let distance = (pb.0 - pa.0).length();
            let at = if i < j { pa.0 } else { pb.0 };
            if !(distance <= limits.corner) {
                return Ok(Err(SidesRefused::Apart {
                    sides,
                    at,
                    distance,
                }));
            }
            // A side held in position only is not asked for a tangent plane, which its target may
            // not have there (the apex of a cone).
            let jet = |t: &Target<'_>, place, f| -> Result<Option<Jet>> {
                if t.ask.order == 0 {
                    return Ok(None);
                }
                let ([_, leave, ..], _) = section(srf, t.ask.side, f)?;
                t.jet(place, leave).map(Some)
            };
            let (ja, jb) = (jet(a, pa, fa)?, jet(b, pb, fb)?);
            let way = |w: Vec3| {
                w.unitize()
                    .map_err(|_| invalid("a picked edge that stands still at its end"))
            };
            // The edges' directions: a's runs along v, b's along u.
            let (ev, eu) = (way(pa.1)?, way(pb.1)?);
            // The angle between two planes of normals n and m, and of a direction out of a plane.
            let planes = |n: Vec3, m: Vec3| det::atan2(n.cross(m).length(), n.dot(m).abs());
            let out = |n: Vec3, w: Vec3| det::atan2(n.dot(w).abs(), n.cross(w).length());
            let angle = match (&ja, &jb) {
                (None, None) => 0.0,
                (Some(ja), None) => out(ja.n, eu),
                (None, Some(jb)) => out(jb.n, ev),
                (Some(ja), Some(jb)) => planes(ja.n, jb.n),
            };
            if !(angle <= PLANES) {
                return Ok(Err(SidesRefused::Planes { sides, at, angle }));
            }
            // How much the two would have the surface turn along the edges: a difference of
            // curvature times a length.
            let (la, lb) = (a.chain.length(), b.chain.length());
            let mut differ = 0.0f64;
            if let (Some(ja), Some(jb)) = (&ja, &jb) {
                let twist = ja.form(eu, ev, ja.n)? - jb.form(eu, ev, ja.n)?;
                differ = differ.max(twist.abs() * la.max(lb));
            }
            if let Some(ja) = ja.as_ref().filter(|_| a.ask.order >= 2) {
                let edge = b.chain.curvature(fb, ja.n)?;
                differ = differ.max((ja.form(eu, eu, ja.n)? - edge).abs() * lb);
            }
            if let Some(jb) = jb.as_ref().filter(|_| b.ask.order >= 2) {
                let edge = a.chain.curvature(fa, jb.n)?;
                differ = differ.max((jb.form(ev, ev, jb.n)? - edge).abs() * la);
            }
            if !(differ <= PLANES) {
                conflicts.push(CornerConflict { sides, at });
            }
        }
    }
    Ok(Ok(conflicts))
}

/// The share of a side at which `other`, a side beside it, meets it.
const fn end(other: Boundary) -> f64 {
    if at_end(other) {
        1.0
    } else {
        0.0
    }
}

/// The order of the side `side`, when asked for.
fn order_of(targets: &[Target<'_>], side: Boundary) -> Option<usize> {
    targets
        .iter()
        .find(|t| t.ask.side == side)
        .map(|t| t.ask.order)
}

/// The rows held or moved at `side` in stage `k`: a matched side's up to row `k` and its own order
/// (the rows behind them follow, so that the surface keeps its pace across the side), and on a side
/// kept because the one opposite is matched as many as that one's order fixes. 0 where neither is
/// matched.
fn rows_at(targets: &[Target<'_>], side: Boundary, k: usize) -> usize {
    let own = order_of(targets, side).map(|order| order.min(k));
    let order = own.or_else(|| order_of(targets, opposite(side)));
    order.map_or(0, |k| k.saturating_add(1))
}

/// `srf` with degrees, knots and rows enough for the sides; its shape is the same.
fn prepared(srf: &Surface, targets: &[Target<'_>]) -> Result<Surface> {
    let mut s = srf.clone();
    for (dir, sides) in [
        (Direction::U, [Boundary::Left, Boundary::Right]),
        (Direction::V, [Boundary::Bottom, Boundary::Top]),
    ] {
        let u = dir == Direction::U;
        let of = |s: &Surface| Axis::of(s, u);
        let axis = of(&s);
        let needed: usize = sides.iter().map(|x| rows_at(targets, *x, MAX_ORDER)).sum();
        let highest = sides.iter().filter_map(|x| order_of(targets, *x)).max();
        // The sides that run along this direction carry their targets' degree and knots.
        let along: Vec<&Target<'_>> = targets.iter().filter(|t| pins_u(t.ask.side) != u).collect();
        let carried = |t: &&Target<'_>| t.ask.carried.as_ref().map_or(ALONG, |c| c.degree);
        let mut degree = along.iter().map(carried).fold(axis.degree, usize::max);
        degree = degree.max(highest.map_or(0, |k| k + 1));
        if axis.count == axis.degree + 1 {
            degree = degree.max(needed.saturating_sub(1));
        }
        if degree > axis.degree {
            s = elevate_degree(&s, degree - axis.degree, dir)?;
        }
        let add = knots_to_carry(&of(&s), &along);
        if !add.is_empty() {
            s = insert_knots(&s, &add, dir)?;
        }
        while of(&s).count < needed {
            s = halved(&s, [u, !u])?.ok_or_else(|| invalid("a surface that cannot be refined"))?;
        }
    }
    Ok(s)
}

/// The knots `axis` lacks to hold the edges of the targets along it: each with the multiplicity
/// that keeps the edge's own continuity there at the raised degree, or once each where that is too
/// many, or none.
fn knots_to_carry(axis: &Axis, along: &[&Target<'_>]) -> Vec<f64> {
    let (lo, hi) = axis.range();
    let near = (hi - lo) * 1e-9;
    let mut wanted: Vec<(f64, usize)> = Vec::new();
    for t in along {
        let Some(c) = &t.ask.carried else { continue };
        let raised = axis.degree.saturating_sub(c.degree);
        for &(f, times) in &c.knots {
            let f = if t.chain.reversed { 1.0 - f } else { f };
            let at = lo + (hi - lo) * f;
            if !(at > lo + near && at < hi - near) {
                continue;
            }
            let times = (times + raised).min(axis.degree.saturating_sub(1));
            match wanted.iter_mut().find(|(x, _)| (*x - at).abs() <= near) {
                Some((_, most)) => *most = times.max(*most),
                None => wanted.push((at, times)),
            }
        }
    }
    let lacking = |most: usize| -> Vec<f64> {
        let mut out: Vec<f64> = Vec::new();
        for &(at, times) in &wanted {
            let own: Vec<f64> = axis
                .knots
                .iter()
                .copied()
                .filter(|k| (k - at).abs() <= near)
                .collect();
            let place = own.first().copied().unwrap_or(at);
            out.extend(repeat_n(place, times.min(most).saturating_sub(own.len())));
        }
        out.sort_by(f64::total_cmp);
        out
    };
    let exact = lacking(usize::MAX);
    if exact.len() <= MAX_EXACT {
        return exact;
    }
    let once = lacking(1);
    if once.len() <= MAX_CARRIED {
        once
    } else {
        Vec::new()
    }
}

/// `s` with every span halved along u, along v or both; `None` where that would be more than
/// [`MAX_COUNT`] control points.
fn halved(s: &Surface, [u, v]: [bool; 2]) -> Result<Option<Surface>> {
    let mut s = s.clone();
    for (dir, on) in [(Direction::U, u), (Direction::V, v)] {
        if !on {
            continue;
        }
        let axis = Axis::of(&s, dir == Direction::U);
        let middles: Vec<f64> = axis
            .knots
            .windows(2)
            .filter_map(|w| match w {
                [a, b] if b > a => Some((a + b) / 2.0),
                _ => None,
            })
            .collect();
        if middles.is_empty() || axis.count + middles.len() > MAX_COUNT {
            return Ok(None);
        }
        s = insert_knots(&s, &middles, dir)?;
    }
    Ok(Some(s))
}

/// The one direction every control point of row k moves along, or each its own.
enum Ways {
    One(Vec3),
    Own,
}

/// What a side's row solve knows of the side: its rows' places and the target's normals there.
struct Places {
    /// The places, the Greville abscissae along the side, as shares of it.
    shares: Vec<f64>,
    /// The target's point at each place along the side, and the chain's derivative there.
    points: Vec<(Vec3, Vec3)>,
    /// The basis functions at each place.
    basis: Vec<Vec<f64>>,
}

/// The first side of order 1 or more that `s`, in position, leaves back over its target's face or
/// square to it, and where ([`ONWARD`]).
fn back(s: &Surface, targets: &[Target<'_>], places: &[Places]) -> Result<Option<SidesRefused>> {
    for (side, (t, at)) in targets.iter().zip(places).enumerate() {
        if t.ask.order == 0 {
            continue;
        }
        for (place, f) in at.points.iter().zip(&at.shares) {
            let ([p, leave, ..], _) = section(s, t.ask.side, *f)?;
            let n = t.jet(*place, leave)?.n;
            let edge = if t.chain.reversed {
                place.1 * -1.0
            } else {
                place.1
            };
            // Where the edge stands still, the places beside it tell.
            let Ok(past) = edge.cross(n).unitize() else {
                continue;
            };
            let onward = match t.ask.runs_along {
                Some(true) => leave.dot(past),
                Some(false) => -leave.dot(past),
                None => leave.dot(past).abs(),
            };
            if !(onward > ONWARD * leave.length()) {
                return Ok(Some(SidesRefused::Back { side, at: p }));
            }
        }
    }
    Ok(None)
}

/// `base` with every stage built (the module notes' 1 to 3).
fn built(
    base: &Surface,
    targets: &[Target<'_>],
    poll: &dyn Fn() -> Result<()>,
) -> Result<std::result::Result<Surface, SidesRefused>> {
    let axes = [Axis::of(base, true), Axis::of(base, false)];
    let [au, av] = &axes;
    let places = targets
        .iter()
        .map(|t| {
            let along = if pins_u(t.ask.side) { av } else { au };
            let shares: Vec<f64> = along.places.iter().map(|p| along.share(*p)).collect();
            Ok(Places {
                points: shares.iter().map(|f| t.place(*f)).collect::<Result<_>>()?,
                basis: along
                    .places
                    .iter()
                    .map(|p| along.basis(*p))
                    .collect::<Result<_>>()?,
                shares,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let given = |axis: &Axis, sides: [Boundary; 2], k: usize| -> Result<Given> {
        let mut rows = Vec::new();
        let mut moved = Vec::new();
        for side in sides {
            for row in 0..rows_at(targets, side, k) {
                rows.push(
                    counted(row, axis.count, at_end(side))
                        .filter(|i| !rows.contains(i))
                        .ok_or_else(|| invalid("rows that run into each other"))?,
                );
                moved.push(order_of(targets, side).is_some());
            }
        }
        let weights = if rows.is_empty() {
            None
        } else {
            Some(axis.spread(&rows)?)
        };
        Ok((rows, moved, weights))
    };
    let mut s = base.clone();
    let stages = targets.iter().map(|t| t.ask.order).max().unwrap_or(0);
    let mut ways = Ways::Own;
    for k in 0..=stages {
        poll()?;
        if k == 1 {
            if let Some(refused) = back(&s, targets, &places)? {
                return Ok(Err(refused));
            }
            ways = one_way(base, &s, targets, &places)?;
        }
        let mut moves = Grid::zero(au.count, av.count);
        for (t, row) in targets
            .iter()
            .zip(rows(&s, targets, &places, &axes, k, &ways)?)
        {
            for (j, d) in row.into_iter().flatten().enumerate() {
                let (i, j) = cell(t.ask.side, k, j, au.count, av.count)?;
                moves.set(i, j, d)?;
            }
        }
        let over_u = given(au, [Boundary::Left, Boundary::Right], k)?;
        let over_v = given(av, [Boundary::Bottom, Boundary::Top], k)?;
        boolean_sum(&mut moves, &over_u, &over_v)?;
        for i in 0..au.count {
            for j in 0..av.count {
                let p = s.cpt_mut(i, j)?;
                *p = CPoint::from_point(p.to_euclid() + moves.at(i, j)?);
            }
        }
    }
    Ok(Ok(s))
}

/// The control point `j` of row `k` of `side`.
fn cell(side: Boundary, k: usize, j: usize, rows: usize, cols: usize) -> Result<(usize, usize)> {
    let across = counted(k, if pins_u(side) { rows } else { cols }, at_end(side));
    let across = across.ok_or_else(|| invalid("a row past the net"))?;
    Ok(if pins_u(side) {
        (across, j)
    } else {
        (j, across)
    })
}

/// Whether all the moves along normals can go one way: the normal of the plane the four corners of
/// the surface as it was (`base`) lie nearest to, or else the mean of the targets' normals, each
/// turned to the surface's own side; the first that every one of them is within 60 degrees of.
/// That of the corners comes first because a face is mostly drawn over a plane, and a neighbour that
/// is a polynomial graph over the same plane is then met by a polynomial.
fn one_way(base: &Surface, s: &Surface, targets: &[Target<'_>], places: &[Places]) -> Result<Ways> {
    let mut normals = Vec::new();
    for (t, at) in targets.iter().zip(places).filter(|(t, _)| t.ask.order > 0) {
        for (place, f) in at.points.iter().zip(&at.shares) {
            let ([_, across, ..], along) = section(s, t.ask.side, *f)?;
            let n = t.jet(*place, across)?.n;
            // The surface's normal, u before v.
            let inwards = if at_end(t.ask.side) {
                across * -1.0
            } else {
                across
            };
            let own = if pins_u(t.ask.side) {
                inwards.cross(along)
            } else {
                along.cross(inwards)
            };
            normals.push(if n.dot(own) < 0.0 { n * -1.0 } else { n });
        }
    }
    let r = base.parameter_bounds();
    let corner = |u, v| surface_point(base, u, v);
    let over = corner(r.ur, r.vt)? - corner(r.ul, r.vb)?;
    let plane = over.cross(corner(r.ul, r.vt)? - corner(r.ur, r.vb)?);
    let mean = normals.iter().fold(Vec3::ZERO, |a, n| a + *n);
    let way = [plane, mean]
        .into_iter()
        .filter_map(|w| w.unitize().ok())
        .find(|w| normals.iter().all(|n| n.dot(*w) >= ONE_WAY));
    Ok(way.map_or(Ways::Own, Ways::One))
}

/// How far each control point of row `k` of every side moves; `None` for a side of a lower order.
fn rows(
    s: &Surface,
    targets: &[Target<'_>],
    places: &[Places],
    [au, av]: &[Axis; 2],
    k: usize,
    ways: &Ways,
) -> Result<Vec<Option<Vec<Vec3>>>> {
    /// A side's equations: each place's basis functions and what is missing there, with the
    /// direction every control point moves along (`None` in stage 0: freely).
    struct Row<'r> {
        basis: &'r [Vec<f64>],
        /// The vector to the target's point (stage 0), or the target's normal and the length along it.
        miss: Vec<(Vec3, f64)>,
        ways: Option<Vec<Vec3>>,
        /// The control points held still, and the one each side beside it sets too.
        held: Vec<usize>,
        shared: [Option<usize>; 2],
    }
    let mut systems: Vec<Option<Row<'_>>> = Vec::new();
    for (t, at) in targets.iter().zip(places) {
        if t.ask.order < k {
            systems.push(None);
            continue;
        }
        let (across, along) = if pins_u(t.ask.side) {
            (au, av)
        } else {
            (av, au)
        };
        let lead = across.lead(k, at_end(t.ask.side))?;
        let (mut miss, mut normals) = (Vec::new(), Vec::new());
        for (place, f) in at.points.iter().zip(&at.shares) {
            let (c, _) = section(s, t.ask.side, *f)?;
            let [now, leave, ..] = c;
            if k == 0 {
                miss.push((place.0 - now, 0.0));
            } else {
                let jet = t.jet(*place, leave)?;
                let (w, _) = normal_miss(&jet, &c, k)?;
                miss.push((jet.n, w / lead));
                normals.push(jet.n);
            }
        }
        let mut held = Vec::new();
        let mut shared = [None; 2];
        for (shared, side) in shared.iter_mut().zip(beside(t.ask.side)) {
            let Some(other) = order_of(targets, side) else {
                continue;
            };
            let from = |j: usize| counted(j, along.count, at_end(side));
            held.extend((0..k.min(other + 1)).filter_map(from));
            if other >= k {
                *shared = from(k);
            }
        }
        let own = match ways {
            _ if k == 0 => None,
            Ways::One(way) => Some(repeat_n(*way, along.count).collect()),
            Ways::Own => {
                // Beside a corner two sides set, the corner's own normal: one for both.
                let first = normals.first().copied();
                let last = normals.last().copied();
                for (at, n) in shared.iter().zip([first, last]) {
                    if let (Some(at), Some(n)) = (at, n) {
                        if let Some(own) = normals.get_mut(*at) {
                            *own = n;
                        }
                    }
                }
                Some(normals)
            }
        };
        systems.push(Some(Row {
            basis: &at.basis,
            miss,
            ways: own,
            held,
            shared,
        }));
    }
    let solve = |r: &Row<'_>, set: &[(usize, Vec3)]| -> Result<Vec<Vec3>> {
        let count = r.miss.len();
        let free: Vec<usize> = (0..count)
            .filter(|j| !r.held.contains(j) && !set.iter().any(|(s, _)| s == j))
            .collect();
        let n = |i: usize, j: usize| {
            r.basis
                .get(i)
                .and_then(|b| b.get(j))
                .copied()
                .unwrap_or(0.0)
        };
        // What the control points already set do at place i.
        let done = |i: usize| set.iter().fold(Vec3::ZERO, |a, (j, d)| a + *d * n(i, *j));
        let way = |j: usize| r.ways.as_ref().and_then(|w| w.get(j)).copied();
        let mut out: Vec<Vec3> = repeat_n(Vec3::ZERO, count).collect();
        let mut put = |j: usize, d: Vec3| {
            if let Some(o) = out.get_mut(j) {
                *o = d;
            }
        };
        for (j, d) in set {
            put(*j, *d);
        }
        if r.ways.is_none() {
            let columns: Vec<Vec<f64>> =
                free.iter().map(|j| tabulate(count, |i| n(i, *j))).collect();
            let rest: Vec<Vec3> = r
                .miss
                .iter()
                .enumerate()
                .map(|(i, (d, _))| *d - done(i))
                .collect();
            let sides = [|v: &Vec3| v.x, |v: &Vec3| v.y, |v: &Vec3| v.z]
                .map(|c| rest.iter().map(c).collect());
            let solved = least_squares(&columns, &sides)?;
            if let [x, y, z] = solved.as_slice() {
                for (j, ((x, y), z)) in free.iter().zip(x.iter().zip(y).zip(z)) {
                    put(*j, Vec3::new(*x, *y, *z));
                }
            }
        } else {
            let along = |i: usize, j: usize| match (r.miss.get(i), way(j)) {
                (Some((normal, _)), Some(way)) => n(i, j) * normal.dot(way),
                _ => 0.0,
            };
            let columns: Vec<Vec<f64>> = free
                .iter()
                .map(|j| tabulate(count, |i| along(i, *j)))
                .collect();
            let rest = r
                .miss
                .iter()
                .enumerate()
                .map(|(i, (n, w))| *w - n.dot(done(i)))
                .collect();
            let solved = least_squares(&columns, &[rest])?;
            for (j, x) in free.iter().zip(solved.iter().flatten()) {
                put(*j, way(*j).unwrap_or(Vec3::ZERO) * *x);
            }
        }
        Ok(out)
    };
    // Each side alone, then again with the control points two sides set at the mean of both.
    let alone = systems
        .iter()
        .map(|r| r.as_ref().map(|r| solve(r, &[])).transpose())
        .collect::<Result<Vec<_>>>()?;
    let answer = |side: Boundary, other: Boundary| -> Option<Vec3> {
        let i = targets.iter().position(|t| t.ask.side == side)?;
        let at = systems.get(i)?.as_ref()?.shared;
        let [start, stop] = beside(side);
        let at = at.iter().zip([start, stop]).find(|(_, s)| *s == other)?.0;
        alone.get(i)?.as_ref()?.get((*at)?).copied()
    };
    targets
        .iter()
        .zip(&systems)
        .zip(&alone)
        .map(|((t, r), alone)| {
            let Some(r) = r else { return Ok(None) };
            let mut set = Vec::new();
            for (at, side) in r.shared.iter().zip(beside(t.ask.side)) {
                let (own, other) = (answer(t.ask.side, side), answer(side, t.ask.side));
                if let (Some(at), Some(own), Some(other)) = (at, own, other) {
                    set.push((*at, (own + other) * 0.5));
                }
            }
            if set.is_empty() {
                return Ok(alone.clone());
            }
            solve(r, &set).map(Some)
        })
        .collect()
}

/// The rows given along one direction, whether each is moved (or kept), and how they spread.
type Given = (Vec<usize>, Vec<bool>, Option<Vec<Vec<f64>>>);

/// Fills `moves` from its moved rows: along a kept row first, evenly between the rows that cross
/// it, then everywhere between by the Boolean sum of the two directions.
fn boolean_sum(moves: &mut Grid, over_u: &Given, over_v: &Given) -> Result<()> {
    let (rows, rows_moved, wu) = over_u;
    let (cols, cols_moved, wv) = over_v;
    let shares = |w: &[Vec<f64>], i: usize| w.get(i).cloned().unwrap_or_default();
    if let Some(wv) = wv {
        for (i, _) in rows.iter().zip(rows_moved).filter(|(_, moved)| !**moved) {
            for j in (0..wv.len()).filter(|j| !cols.contains(j)) {
                let mut d = Vec3::ZERO;
                for (b, w) in cols.iter().zip(shares(wv, j)) {
                    d += moves.at(*i, *b)? * w;
                }
                moves.set(*i, j, d)?;
            }
        }
    }
    if let Some(wu) = wu {
        for (j, _) in cols.iter().zip(cols_moved).filter(|(_, moved)| !**moved) {
            for i in (0..wu.len()).filter(|i| !rows.contains(i)) {
                let mut d = Vec3::ZERO;
                for (a, w) in rows.iter().zip(shares(wu, i)) {
                    d += moves.at(*a, *j)? * w;
                }
                moves.set(i, *j, d)?;
            }
        }
    }
    let count = moves.cells.len().checked_div(moves.cols).unwrap_or(0);
    for i in (0..count).filter(|i| !rows.contains(i)) {
        let su = wu.as_ref().map(|w| shares(w, i));
        for j in (0..moves.cols).filter(|j| !cols.contains(j)) {
            let sv = wv.as_ref().map(|w| shares(w, j));
            let mut d = Vec3::ZERO;
            for (a, x) in rows.iter().zip(su.iter().flatten()) {
                d += moves.at(*a, j)? * *x;
                for (b, y) in cols.iter().zip(sv.iter().flatten()) {
                    d -= moves.at(*a, *b)? * (x * y);
                }
            }
            for (b, y) in cols.iter().zip(sv.iter().flatten()) {
                d += moves.at(i, *b)? * *y;
            }
            moves.set(i, j, d)?;
        }
    }
    Ok(())
}

// ---- measures ------------------------------------------------------------------------------------

/// The seam of `s` with one target, at every knot along it and at [`BETWEEN`] inside every span.
fn measured(s: &Surface, t: &Target<'_>, size: f64) -> Result<SideSeam> {
    let axis = Axis::of(s, !pins_u(t.ask.side));
    let mut places = vec![0.0, 1.0];
    for w in axis.knots.windows(2) {
        let &[a, b] = w else { continue };
        if b > a {
            places.push(axis.share(b));
            places.extend(BETWEEN.iter().map(|x| axis.share(a + (b - a) * x)));
        }
    }
    let mut out = SideSeam::default();
    let none = || invalid("the surface has no tangent plane at a matched side");
    for f in places {
        let (c, along) = section(s, t.ask.side, f)?;
        let [p, c1, ..] = c;
        let place = t.place(f)?;
        out.gap = out.gap.max((p - place.0).length());
        if t.ask.order == 0 {
            continue;
        }
        let jet = t.jet(place, c1)?;
        let n = c1.cross(along).unitize().map_err(|_| none())?;
        let angle = det::atan2(n.cross(jet.n).length(), n.dot(jet.n).abs());
        if out.worst.is_none() || angle > out.angle {
            (out.angle, out.worst) = (angle, Some(p));
        }
        let speed = c1.length();
        if t.ask.order < 2 || !(speed > 0.0) {
            continue;
        }
        let (miss, want) = normal_miss(&jet, &c, 2)?;
        let (miss, want) = (miss / (speed * speed), want / (speed * speed));
        let bend = want.abs().max((want - miss).abs()).max(1.0 / size);
        out.curvature = out.curvature.max(miss.abs());
        out.curvature_share = out.curvature_share.max(miss.abs() / bend);
        if t.ask.order < 3 {
            continue;
        }
        let (miss, want) = normal_miss(&jet, &c, 3)?;
        let cube = speed * speed * speed;
        let (miss, want) = (miss.abs() / cube, want.abs() / cube);
        out.change = out.change.max(miss);
        out.change_share = out.change_share.max(miss / want.max(miss).max(bend / size));
    }
    Ok(out)
}

/// Whether the normal turns over between two neighbours of a grid of places on `s`.
fn folds(s: &Surface) -> Result<bool> {
    const STEPS: usize = 12;
    let r = s.parameter_bounds();
    let normal = |i: usize, j: usize| -> Result<Option<Vec3>> {
        // Inside the box: a side may close to a point.
        let f = |k: usize| (k as f64 + 0.5) / STEPS as f64;
        let (u, v) = (r.ul + (r.ur - r.ul) * f(i), r.vb + (r.vt - r.vb) * f(j));
        let d = s.derivs(u, v, Side::Left, Side::Left, false, 1, 1)?;
        Ok(at2(&d, 1, 0)?.cross(at2(&d, 0, 1)?).unitize().ok())
    };
    for i in 0..STEPS {
        for j in 0..STEPS {
            let Some(n) = normal(i, j)? else { continue };
            for (x, y) in [(i + 1, j), (i, j + 1)] {
                if x < STEPS && y < STEPS && normal(x, y)?.is_some_and(|m| m.dot(n) < 0.0) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
