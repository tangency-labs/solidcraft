//! A spline face bounded by parameter lines of its surface, as the whole of a surface of its own.
//!
//! A face is a surface and a loop on it. Where the loop runs round a box `[a, b] × [c, d]` of the
//! surface's parameters, the surface over that box is itself a tensor product spline of the same
//! degrees: knots inserted at a, b, c and d (Boehm) give its net, the same surface at every
//! parameter, on the same knots between them. [`own_surface`] proves that a loop is such a box and
//! makes that surface; everything that reads a face as a net of four sides then reads this one.
//!
//! The proof is on the pcurves' control points, so it holds along the whole of each curve (convex
//! hull): every use holds one parameter within `SIDE_BAND`, the held values are one low and one
//! high value each way, the uses go once round the box, and putting them exactly on its sides moves
//! no point of the surface under them by more than `SIDE_GAP` or half their edge's tolerance. A
//! loop without that proof keeps its trim. How far each edge then lies from the new surface is the
//! caller's to prove: an edge may have been off the old one already.
//!
//! [`parameter_line`] is the same cut's other half: the line a face is split along to make two such
//! faces, as the row of the net it is.
use super::pcurve::{segment_guide, Error, SIDE_BAND, SIDE_GAP};
use super::vec::VecExt;
use super::{Curve2, Surface};
use crate::math::Vec3;
use crate::nurbs::math::gamma;

/// How close to a knot of the surface a side is taken to be on it, as a share of 1 + the
/// surface's range, where every edge that moves with it allows that ([`Run::allowed`]): a cut there
/// would leave a span their tolerance does not tell from none.
const ON_KNOT: f64 = 1e-8;

/// One use of an edge in a face's loop.
#[derive(Clone, Copy, Debug)]
pub struct LoopUse<'a> {
    /// The edge's curve in the surface's parameters.
    pub pcurve: &'a Curve2,
    /// Whether the loop runs along it from its start to its end.
    pub forward: bool,
    /// The edge's tolerance (mm).
    pub tolerance: f64,
}

/// The piece of a surface a face bounded by parameter lines covers.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnSurface {
    /// The surface over the face's box: the same points at the same parameters.
    pub surface: Surface,
    /// The box, `[[u0, u1], [v0, v1]]`: the whole of the surface's natural domain.
    pub domain: [[f64; 2]; 2],
    /// The loop's pcurves, in its order, each exactly on its side of the box.
    pub pcurves: Vec<Curve2>,
    /// The most the surface under a pcurve moved when it was put on its side (mm), a bound that
    /// includes the rounding of computing it.
    pub moved: f64,
}

/// A spline surface's knots, degrees and homogeneous net (weight 1 when it is polynomial).
struct Grid<'a> {
    degree: [usize; 2],
    knots: [&'a [f64]; 2],
    rows: Vec<Vec<[f64; 4]>>,
    rational: bool,
}

/// What a use, or the gap a pole leaves between two, covers of the parameters: its box, and its
/// two ends as the loop runs.
#[derive(Clone, Copy)]
struct Run {
    lo: [f64; 2],
    hi: [f64; 2],
    from: [f64; 2],
    to: [f64; 2],
    tolerance: f64,
    gap: bool,
}

/// A side of the face's box: the parameter it holds (0 u, 1 v), and whether at the high end.
type Side = (usize, bool);

/// Control points `(wx, wy, wz, w)`, row by row.
type Rows = Vec<Vec<[f64; 4]>>;

/// `pair[axis]`, for an axis that is 0 or 1.
fn at<T: Copy>(pair: [T; 2], axis: usize) -> T {
    let [u, v] = pair;
    if axis == 0 {
        u
    } else {
        v
    }
}

impl<'a> Grid<'a> {
    /// The grid of a spline surface; `None` for any other surface.
    ///
    /// # Errors
    /// [`Error::Invalid`] for knots that do not fit the net, or a weight that is not positive.
    fn of(surface: &'a Surface) -> Result<Option<Self>, Error> {
        let (u, v, rows, rational) = match surface {
            Surface::Spline {
                u_knots,
                v_knots,
                points,
            } => {
                let rows = points
                    .iter()
                    .map(|r| r.iter().map(|&[x, y, z]| [x, y, z, 1.0]).collect())
                    .collect();
                (u_knots, v_knots, rows, false)
            }
            Surface::RationalSpline {
                u_knots,
                v_knots,
                homogeneous,
            } => (u_knots, v_knots, homogeneous.clone(), true),
            _ => return Ok(None),
        };
        let rows: Vec<Vec<[f64; 4]>> = rows;
        let cols = rows.first().map_or(0, Vec::len);
        let degree = |knots: &[f64], count: usize| {
            knots
                .len()
                .checked_sub(count + 1)
                .filter(|&p| p > 0 && p < count)
                .ok_or_else(|| Error::Invalid("a surface's knots do not fit its net".into()))
        };
        let (p, q) = (degree(u, rows.len())?, degree(v, cols)?);
        if rows.iter().any(|r| r.len() != cols) {
            return Err(Error::Invalid("a surface's rows differ in length".into()));
        }
        if rows
            .iter()
            .flatten()
            .any(|&[x, y, z, w]| !(w > 0.0 && [x, y, z, w].iter().all(|c| c.is_finite())))
        {
            return Err(Error::Invalid(
                "a surface's net is not finite with positive weights".into(),
            ));
        }
        Ok(Some(Grid {
            degree: [p, q],
            knots: [u, v],
            rows,
            rational,
        }))
    }

    fn count(&self, axis: usize) -> usize {
        if axis == 0 {
            self.rows.len()
        } else {
            self.rows.first().map_or(0, Vec::len)
        }
    }

    /// The surface's natural range along `axis`; `None` when the knots span none.
    fn range(&self, axis: usize) -> Option<(f64, f64)> {
        let knots = at(self.knots, axis);
        let (&lo, &hi) = (
            knots.get(at(self.degree, axis))?,
            knots.get(self.count(axis))?,
        );
        (lo < hi && (hi - lo).is_finite()).then_some((lo, hi))
    }

    /// The knot of the surface's range along `axis` that `from` and `to` are within `near` of; of
    /// several, the one nearest their middle.
    fn knot_near(&self, axis: usize, [from, to]: [f64; 2], near: f64) -> Option<f64> {
        let (lo, hi) = self.range(axis)?;
        let middle = (from + to) / 2.0;
        at(self.knots, axis)
            .iter()
            .copied()
            .filter(|k| (lo..=hi).contains(k) && (from - near..=to + near).contains(k))
            .min_by(|a, b| (a - middle).abs().total_cmp(&(b - middle).abs()))
    }

    /// The net's lines along `axis`: the rows' columns for u, the rows for v.
    fn lines(&self, axis: usize) -> Vec<Vec<[f64; 4]>> {
        if axis == 0 {
            (0..self.count(1))
                .map(|j| self.rows.iter().filter_map(|r| r.get(j).copied()).collect())
                .collect()
        } else {
            self.rows.clone()
        }
    }

    /// A bound (mm) of how fast the surface moves along `axis`. A polynomial derivative is a
    /// convex combination of its control vectors `p (P₁ − P₀) / (k₁ − k₀)`. A rational one is
    /// `p (w₁ (P₁ − S) − w₀ (P₀ − S)) / (k₁ − k₀)` combined the same way and divided by the
    /// weight, and no net point is farther from the surface than the net is across. Infinite
    /// where a knot repeats past the degree (the surface may break there).
    ///
    /// Rounded up: a net point's quotients `x / w` are each off by at most γ₁ of the largest
    /// coordinate, so the net is at most `2 √3 γ₁` of it farther across than computed; what is left
    /// is a chain of fewer than 16 operations on values of one sign, or on one difference of two
    /// given numbers.
    fn speed(&self, axis: usize) -> f64 {
        let place = |&[x, y, z, w]: &[f64; 4]| Vec3::new(x / w, y / w, z / w);
        let (mut across, mut least, mut largest) = (0.0_f64, f64::INFINITY, 0.0_f64);
        if self.rational {
            let mut lo = [f64::INFINITY; 3];
            let mut hi = [f64::NEG_INFINITY; 3];
            for c in self.rows.iter().flatten() {
                let p = place(c);
                least = least.min(c[3]);
                for ((lo, hi), x) in lo.iter_mut().zip(&mut hi).zip([p.x, p.y, p.z]) {
                    *lo = lo.min(x);
                    *hi = hi.max(x);
                    largest = largest.max(x.abs());
                }
            }
            across = Vec3::new(lo[0], lo[1], lo[2]).dist(Vec3::new(hi[0], hi[1], hi[2]))
                + 4.0 * gamma(2) * largest;
        }
        let (p, knots) = (at(self.degree, axis), at(self.knots, axis));
        let order = p as f64;
        let mut most = 0.0_f64;
        for line in self.lines(axis) {
            for (j, pair) in line.windows(2).enumerate() {
                let [a, b] = pair else { continue };
                let width = match (knots.get(j + 1), knots.get(j + 1 + p)) {
                    (Some(k0), Some(k1)) => k1 - k0,
                    _ => 0.0,
                };
                let legs = if self.rational {
                    (a[3] + b[3]) * across / least
                } else {
                    place(a).dist(place(b))
                };
                if legs > 0.0 {
                    most = most.max(if width > 0.0 {
                        order * legs / width
                    } else {
                        f64::INFINITY
                    });
                }
            }
        }
        most * (1.0 + gamma(16))
    }

    /// Whether the net's boundary line on `side` is one point within `gap` (mm).
    fn collapsed(&self, (axis, high): Side, gap: f64) -> bool {
        let line: Vec<Vec3> = self
            .lines(1 - axis)
            .get(if high { self.count(axis) - 1 } else { 0 })
            .into_iter()
            .flatten()
            .map(|&[x, y, z, w]| Vec3::new(x / w, y / w, z / w))
            .collect();
        let clamped = {
            let (knots, p) = (at(self.knots, axis), at(self.degree, axis));
            let mut ends: Vec<&f64> = if high {
                knots.iter().rev().take(p + 1).collect()
            } else {
                knots.iter().take(p + 1).collect()
            };
            ends.dedup();
            ends.len() == 1
        };
        clamped
            && line
                .first()
                .is_some_and(|&first| line.iter().all(|q| q.dist(first) <= gap))
    }

    /// This grid over `[a, b]` along `axis`, the other way untouched.
    fn cut(&self, axis: usize, a: f64, b: f64) -> Result<(Vec<f64>, Rows), Error> {
        let mut knots = Vec::new();
        let mut lines = Vec::new();
        for line in self.lines(axis) {
            let (k, c) = segment_guide(at(self.degree, axis), at(self.knots, axis), &line, a, b)
                .map_err(|e| Error::Failed(format!("the surface over the face's box: {e}")))?;
            knots = k;
            lines.push(c);
        }
        if axis == 0 {
            // the cut columns back as rows
            let count = lines.first().map_or(0, Vec::len);
            lines = (0..count)
                .map(|i| lines.iter().filter_map(|c| c.get(i).copied()).collect())
                .collect();
        }
        Ok((knots, lines))
    }
}

impl Run {
    /// The run of a use; `None` for a rational pcurve or one that is not clamped (its first and
    /// last points are then not its ends).
    fn of(u: &LoopUse<'_>) -> Option<Run> {
        let Curve2::Spline { knots, points } = u.pcurve else {
            return None;
        };
        let p = knots.len().checked_sub(points.len() + 1)?;
        let clamped = knots.get(..=p)?.windows(2).all(|w| w.first() == w.last())
            && knots
                .get(points.len()..)?
                .windows(2)
                .all(|w| w.first() == w.last());
        if !clamped || !points.iter().flatten().all(|x| x.is_finite()) {
            return None;
        }
        let (mut lo, mut hi) = (*points.first()?, *points.first()?);
        for q in points {
            for ((lo, hi), &x) in lo.iter_mut().zip(&mut hi).zip(q) {
                *lo = lo.min(x);
                *hi = hi.max(x);
            }
        }
        let (start, end) = (*points.first()?, *points.last()?);
        let (from, to) = if u.forward {
            (start, end)
        } else {
            (end, start)
        };
        Some(Run {
            lo,
            hi,
            from,
            to,
            tolerance: u.tolerance,
            gap: false,
        })
    }

    /// How far (mm) the surface under this run may move when it is put on its side.
    fn allowed(&self) -> f64 {
        SIDE_GAP.min(self.tolerance / 2.0)
    }

    /// A bound (mm) of how far the surface under this run moves when it is put on its side of
    /// `domain`: onto the side's value, and its ends inside the sides beside it. `speed` is the
    /// surface's along u and v ([`Grid::speed`]).
    fn moved(&self, (axis, high): Side, domain: [[f64; 2]; 2], speed: [f64; 2]) -> f64 {
        let along = 1 - axis;
        let ([low, top], [start, end]) = (at(domain, axis), at(domain, along));
        let side = if high { top } else { low };
        let (lo, hi) = (at(self.lo, axis), at(self.hi, axis));
        let across = (lo - side).abs().max((hi - side).abs());
        let past = (start - at(self.lo, along))
            .max(at(self.hi, along) - end)
            .max(0.0);
        shift(across, at(speed, axis)) + shift(past, at(speed, along))
    }

    /// The parameter this run holds: the one it stays within `band` of, the other not.
    fn held(&self, band: [f64; 2]) -> Option<usize> {
        let still = |axis| at(self.hi, axis) - at(self.lo, axis) <= at(band, axis);
        match (still(0), still(1)) {
            (true, false) => Some(0),
            (false, true) => Some(1),
            _ => None,
        }
    }
}

/// A bound (mm), rounded up, of how far a surface no faster than `speed` moves when a parameter of
/// it moves by `by`: a difference, a product and a sum; the least normal number for one that
/// underflows.
fn shift(by: f64, speed: f64) -> f64 {
    if by > 0.0 {
        by * speed * (1.0 + gamma(8)) + f64::MIN_POSITIVE
    } else {
        0.0
    }
}

/// The uses' runs, with one more for every gap between two that a pole leaves.
fn runs(uses: &[LoopUse<'_>], band: [f64; 2]) -> Option<Vec<Run>> {
    let of: Vec<Run> = uses.iter().map(Run::of).collect::<Option<_>>()?;
    let mut all = Vec::new();
    for (a, b) in of.iter().zip(of.iter().cycle().skip(1)) {
        all.push(*a);
        let ([u0, v0], [u1, v1]) = (a.to, b.from);
        if (u1 - u0).abs() > at(band, 0) || (v1 - v0).abs() > at(band, 1) {
            all.push(Run {
                lo: [u0.min(u1), v0.min(v1)],
                hi: [u0.max(u1), v0.max(v1)],
                from: a.to,
                to: b.from,
                tolerance: a.tolerance.min(b.tolerance),
                gap: true,
            });
        }
    }
    Some(all)
}

/// The box the runs go round, `[[u0, u1], [v0, v1]]`, with each run's side of it; `None` when they
/// do not go once round one. `speed` is the surface's along u and v ([`Grid::speed`]).
fn box_of(
    grid: &Grid<'_>,
    runs: &[Run],
    band: [f64; 2],
    speed: [f64; 2],
) -> Option<([[f64; 2]; 2], Vec<Side>)> {
    let held: Vec<usize> = runs
        .iter()
        .map(|r| r.held(band))
        .collect::<Option<Vec<_>>>()?;
    let mut sides: Vec<Side> = held.iter().map(|&axis| (axis, false)).collect();
    let mut domain = [[0.0; 2]; 2];
    for (axis, out) in domain.iter_mut().enumerate() {
        let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
        for (r, _) in runs.iter().zip(&held).filter(|&(_, &h)| h == axis) {
            least = least.min(at(r.lo, axis));
            most = most.max(at(r.hi, axis));
        }
        let near = at(band, axis);
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing, and none held is refused
        if !(most - least > 4.0 * near) {
            return None;
        }
        // Every held value is by the low one or by the high one: a step in the outline is neither.
        let (mut low, mut high) = (least, most);
        for ((r, &h), side) in runs.iter().zip(&held).zip(&mut sides) {
            if h != axis {
                continue;
            }
            let (lo, hi) = (at(r.lo, axis), at(r.hi, axis));
            if hi - least <= near {
                low = low.max(hi);
            } else if most - lo <= near {
                high = high.min(lo);
                side.1 = true;
            } else {
                return None;
            }
        }
        *out = [(least + low) / 2.0, (high + most) / 2.0];
    }
    // A side near a knot goes onto it where every edge the box then moves allows it: those on the
    // side, and those beside it, whose ends go with it. One that is past what it allows as it is
    // must only not move farther: the middle of several edges can be too far for one that the knot
    // is not. The gap a pole leaves has no edge: the surface is one point there.
    for axis in [0, 1] {
        let (lo, hi) = grid.range(axis)?;
        let near = ON_KNOT * (1.0 + (hi - lo));
        for high in [false, true] {
            let [low, top] = at(domain, axis);
            let value = if high { top } else { low };
            let strayed = runs
                .iter()
                .zip(&sides)
                .filter(|&(_, &side)| side == (axis, high))
                .fold([value; 2], |[from, to], (r, _)| {
                    [from.min(at(r.lo, axis)), to.max(at(r.hi, axis))]
                });
            let Some(knot) = grid.knot_near(axis, strayed, near) else {
                continue;
            };
            let mut on_knot = domain;
            if let Some(ends) = on_knot.get_mut(axis) {
                *ends = if high { [low, knot] } else { [knot, top] };
            }
            let allowed = runs.iter().zip(&sides).all(|(r, &side)| {
                let by = r.moved(side, on_knot, speed);
                r.gap || by <= r.allowed() || by <= r.moved(side, domain, speed)
            });
            if allowed {
                domain = on_knot;
            }
        }
        if at(domain, axis).iter().any(|x| !(lo..=hi).contains(x)) {
            return None;
        }
    }
    // Once round: every run the same way about the box, and as far each way as its two sides.
    let mut travelled = [0.0_f64; 2];
    let mut turn = 0.0_f64;
    for (r, &(axis, high)) in runs.iter().zip(&sides) {
        let along = 1 - axis;
        let step = at(r.to, along) - at(r.from, along);
        // counter-clockwise: +u along v low, +v along u high, and back along the other two
        let way = if (axis == 0) == high { step } else { -step };
        if way * turn < 0.0 || way == 0.0 {
            return None;
        }
        turn = way;
        if let Some(t) = travelled.get_mut(along) {
            *t += step.abs();
        }
        let [from, to] = at(domain, along);
        let near = at(band, along);
        if at(r.lo, along) < from - near || at(r.hi, along) > to + near {
            return None;
        }
    }
    let ends = runs.len() as f64 + 4.0;
    for (axis, went) in travelled.into_iter().enumerate() {
        let [from, to] = at(domain, axis);
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
        if !((went - 2.0 * (to - from)).abs() <= ends * at(band, axis)) {
            return None;
        }
    }
    Some((domain, sides))
}

/// The face's part of `surface` as a surface of its own, when the loop `uses` (a face's one loop,
/// in its order) goes once round a box of the surface's parameters; `None` when that is not
/// proved, or the surface is not a spline.
///
/// # Errors
/// [`Error::Invalid`] for a surface whose knots and net do not fit; [`Error::Failed`] when the
/// kernel cannot cut the net.
pub fn own_surface(surface: &Surface, uses: &[LoopUse<'_>]) -> Result<Option<OwnSurface>, Error> {
    let Some(mut grid) = Grid::of(surface)? else {
        return Ok(None);
    };
    let (Some(u), Some(v)) = (grid.range(0), grid.range(1)) else {
        return Err(Error::Invalid(
            "a surface's knots span no parameters".into(),
        ));
    };
    let band = [u, v].map(|(lo, hi)| SIDE_BAND * (1.0 + (hi - lo)));
    let Some(runs) = runs(uses, band) else {
        return Ok(None);
    };
    let speed = [grid.speed(0), grid.speed(1)];
    let Some((domain, sides)) = box_of(&grid, &runs, band, speed) else {
        return Ok(None);
    };
    let mut moved = 0.0_f64;
    for (r, &(axis, high)) in runs.iter().zip(&sides) {
        let allowed = r.allowed();
        let [from, to] = at(domain, axis);
        let side = if high { to } else { from };
        if r.gap {
            // Only a pole joins two uses that end apart: a side of the whole surface at one point.
            let (lo, hi) = if axis == 0 { u } else { v };
            if side != (if high { hi } else { lo }) || !grid.collapsed((axis, high), allowed) {
                return Ok(None);
            }
            continue;
        }
        let by = r.moved((axis, high), domain, speed);
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
        if !(by <= allowed) {
            return Ok(None);
        }
        moved = moved.max(by);
    }
    let mut knots = [grid.knots[0].to_vec(), grid.knots[1].to_vec()];
    for (axis, whole) in [(1, v), (0, u)] {
        let [a, b] = at(domain, axis);
        if (a, b) != whole {
            let (cut, rows) = grid.cut(axis, a, b)?;
            grid.rows = rows;
            if let Some(k) = knots.get_mut(axis) {
                *k = cut;
            }
        }
    }
    let [u_knots, v_knots] = knots;
    let surface = if grid.rational {
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous: grid.rows,
        }
    } else {
        Surface::Spline {
            u_knots,
            v_knots,
            points: grid
                .rows
                .iter()
                .map(|r| r.iter().map(|&[x, y, z, _]| [x, y, z]).collect())
                .collect(),
        }
    };
    let on_sides = runs.iter().zip(&sides).filter(|(r, _)| !r.gap);
    let pcurves = uses
        .iter()
        .zip(on_sides)
        .filter_map(|(used, (_, &side))| on_side(used.pcurve, domain, side))
        .collect();
    Ok(Some(OwnSurface {
        surface,
        domain,
        pcurves,
        moved,
    }))
}

/// How far a loop's runs reach in its surface's parameters, `[[u0, u1], [v0, v1]]`; `None` for no
/// run.
fn reach(runs: &[Run]) -> Option<[[f64; 2]; 2]> {
    let first = runs.first()?;
    let (mut lo, mut hi) = (first.lo, first.hi);
    for r in runs {
        lo = [lo[0].min(r.lo[0]), lo[1].min(r.lo[1])];
        hi = [hi[0].max(r.hi[0]), hi[1].max(r.hi[1])];
    }
    Some([[lo[0], hi[0]], [lo[1], hi[1]]])
}

/// The parameter a parameter line holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// u: the line runs along v.
    U,
    /// v: the line runs along u.
    V,
}

impl Held {
    const fn axis(self) -> usize {
        match self {
            Held::U => 0,
            Held::V => 1,
        }
    }
}

/// A parameter line of a spline surface, exactly: a row of the surface's own net with the knot
/// inserted up to the degree there.
#[derive(Clone, Debug, PartialEq)]
pub struct ParameterLine {
    /// Its degree, the surface's along it.
    pub degree: usize,
    /// Its clamped knots, the surface's along it.
    pub knots: Vec<f64>,
    /// Its control points (x, y, z) and weights.
    pub points: Vec<[f64; 4]>,
    /// The parameter it holds: the one asked for, or the knot it is but for rounding.
    pub value: f64,
    /// Its ends in the surface's parameters: it runs straight between them, in even step with its
    /// own parameter.
    pub uv: [[f64; 2]; 2],
}

/// Why a face has no parameter line at a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoLine {
    /// Its surface is not a spline.
    NotSpline,
    /// The value is not strictly between the face's ends, which these are.
    Outside([f64; 2]),
}

/// The line of `surface` that holds `held` at `value`, as far as the face reaches whose loops'
/// uses are `uses` (the whole surface where the loop's pcurves do not give its reach).
///
/// The surface up to `value` is a net of its own (Boehm's insertion), and that net's last row is
/// the line: a tensor product spline is the curve of its boundary row there, so the curve lies on
/// the surface at every parameter, by rounding only.
///
/// # Errors
/// [`Error::Invalid`] for a surface whose knots and net do not fit, or a value that is not finite;
/// [`Error::Failed`] when the kernel cannot cut the net.
pub fn parameter_line(
    surface: &Surface,
    uses: &[LoopUse<'_>],
    held: Held,
    value: f64,
) -> Result<Result<ParameterLine, NoLine>, Error> {
    if !value.is_finite() {
        return Err(Error::Invalid("the parameter is not finite".into()));
    }
    let Some(mut grid) = Grid::of(surface)? else {
        return Ok(Err(NoLine::NotSpline));
    };
    let axis = held.axis();
    let along = 1 - axis;
    let (Some(across), Some(length)) = (grid.range(axis), grid.range(along)) else {
        return Err(Error::Invalid(
            "a surface's knots span no parameters".into(),
        ));
    };
    // A pcurve whose control points do not give its reach leaves the loop's unknown.
    let runs: Vec<Run> = uses
        .iter()
        .map(Run::of)
        .collect::<Option<_>>()
        .unwrap_or_default();
    // The face's ends, as its pcurves hold them.
    let reach = reach(&runs);
    let ends = |axis: usize, (lo, hi): (f64, f64)| {
        reach.map_or([lo, hi], |r| at(r, axis).map(|x| x.clamp(lo, hi)))
    };
    // The value asked for and the ends it lies between are kept, wherever a knot is. Only one that
    // a knot worked out in a few operations could be (the same knot, made again by an edit
    // upstream) is that knot.
    let rounding = gamma(16) * across.0.abs().max(across.1.abs());
    let on_knot = |x: f64| grid.knot_near(axis, [x, x], rounding).unwrap_or(x);
    let value = on_knot(value);
    let [held_low, held_high] = ends(axis, across);
    let [low, high] = [on_knot(held_low), on_knot(held_high)];
    if !(value - low.max(held_low) > rounding && high.min(held_high) - value > rounding) {
        return Ok(Err(NoLine::Outside([low, high])));
    }
    // The line ends where the face does, or on a knot near there where the edges that reach that
    // far allow the move, as a side of the face's own surface does ([`box_of`]).
    let (speed, near) = (grid.speed(along), ON_KNOT * (1.0 + (length.1 - length.0)));
    let [from, to] = ends(along, length).map(|end| {
        let reaches = |r: &&Run| {
            [r.lo, r.hi]
                .iter()
                .any(|&x| (at(x, along) - end).abs() <= near)
        };
        let allowed = |k: f64| {
            let by = shift((k - end).abs(), speed);
            runs.iter().filter(reaches).all(|r| by <= r.allowed())
        };
        grid.knot_near(along, [end, end], near)
            .filter(|&k| allowed(k))
            .unwrap_or(end)
    });
    let (_, rows) = grid.cut(axis, across.0, value)?;
    grid.rows = rows;
    let last = grid.lines(along).pop().unwrap_or_default();
    let degree = at(grid.degree, along);
    let (knots, row) = segment_guide(degree, at(grid.knots, along), &last, from, to)
        .map_err(|e| Error::Failed(format!("the surface's parameter line: {e}")))?;
    let points = row
        .into_iter()
        .map(|[x, y, z, w]| {
            if grid.rational {
                [x / w, y / w, z / w, w]
            } else {
                [x, y, z, 1.0]
            }
        })
        .collect();
    Ok(Ok(ParameterLine {
        degree,
        knots,
        points,
        value,
        uv: [from, to].map(|t| match held {
            Held::U => [value, t],
            Held::V => [t, value],
        }),
    }))
}

/// Whether a piece of a face cut along a parameter line lies past the line, at the larger values of
/// the parameter it holds. `line` is the line's two ends in the piece's surface's parameters, and
/// `uses` the uses of the piece's loops.
///
/// The side is that of the cut's own edges. A loop runs with its face on its left in the surface's
/// parameters ([`super::agreement`]: the outer loop counter-clockwise, a hole clockwise), so a use
/// up a line of constant u has the face at smaller u, one up a line of constant v at larger v, and
/// one the other way on the other side. How far the piece's other edges reach is not asked: the
/// control points of a curve reach farther than it does. `None` for a `line` that holds neither
/// parameter, or where no use runs along it, or two that do say different sides.
#[must_use]
pub fn past_line(uses: &[LoopUse<'_>], line: [[f64; 2]; 2]) -> Option<bool> {
    let [[u0, v0], [u1, v1]] = line;
    let (axis, value) = match (u0 == u1, v0 == v1) {
        (true, false) => (0, u0),
        (false, true) => (1, v0),
        _ => return None,
    };
    // The cut holds the value itself; a part of it on other knots is rounded convex combinations.
    let near = gamma(16) * (1.0 + value.abs());
    let along = 1 - axis;
    let mut sides = uses.iter().filter_map(|used| {
        let run = Run::of(used)?;
        let on_line = [run.lo, run.hi]
            .iter()
            .all(|&end| (at(end, axis) - value).abs() <= near);
        let up = at(run.to, along) - at(run.from, along);
        (on_line && up != 0.0).then_some((up > 0.0) == (axis == 1))
    });
    let first = sides.next()?;
    sides.all(|side| side == first).then_some(first)
}

/// `pcurve` with the parameter it holds exactly that of its side of `domain`, the other kept
/// inside the box.
fn on_side(pcurve: &Curve2, domain: [[f64; 2]; 2], (axis, high): Side) -> Option<Curve2> {
    let Curve2::Spline { knots, points } = pcurve else {
        return None;
    };
    let [from, to] = at(domain, axis);
    let side = if high { to } else { from };
    let points = points
        .iter()
        .map(|q| {
            let mut q = *q;
            for (k, (x, [lo, hi])) in q.iter_mut().zip(domain).enumerate() {
                *x = if k == axis { side } else { x.max(lo).min(hi) };
            }
            q
        })
        .collect();
    Some(Curve2::Spline {
        knots: knots.clone(),
        points,
    })
}

#[cfg(test)]
#[path = "own_surface_tests.rs"]
mod tests;
