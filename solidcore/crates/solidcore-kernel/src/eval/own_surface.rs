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
//! loop without that proof keeps its trim.
//!
//! [`parameter_line`] is the same cut's other half: the line a face is split along to make two such
//! faces, as the row of the net it is.
use super::pcurve::{segment_guide, Error, SIDE_BAND, SIDE_GAP};
use super::vec::VecExt;
use super::{Curve2, Surface};
use crate::math::Vec3;

/// How close to a knot of the surface a side is taken to be on it, as a share of 1 + the
/// surface's range: a cut there would leave a span of rounding only.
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
    /// The most the surface under a pcurve moved when it was put on its side (mm), a bound.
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
    fn speed(&self, axis: usize) -> f64 {
        let place = |&[x, y, z, w]: &[f64; 4]| Vec3::new(x / w, y / w, z / w);
        let (mut across, mut least) = (0.0_f64, f64::INFINITY);
        if self.rational {
            let mut lo = [f64::INFINITY; 3];
            let mut hi = [f64::NEG_INFINITY; 3];
            for c in self.rows.iter().flatten() {
                let p = place(c);
                least = least.min(c[3]);
                for ((lo, hi), x) in lo.iter_mut().zip(&mut hi).zip([p.x, p.y, p.z]) {
                    *lo = lo.min(x);
                    *hi = hi.max(x);
                }
            }
            across = Vec3::new(lo[0], lo[1], lo[2]).dist(Vec3::new(hi[0], hi[1], hi[2]));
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
        most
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
/// do not go once round one.
fn box_of(grid: &Grid<'_>, runs: &[Run], band: [f64; 2]) -> Option<([[f64; 2]; 2], Vec<Side>)> {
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
        let range = grid.range(axis)?;
        let snap = ON_KNOT * (1.0 + (range.1 - range.0));
        let place = |from: f64, to: f64| {
            let middle = (from + to) / 2.0;
            let knot = at(grid.knots, axis)
                .iter()
                .copied()
                .filter(|&k| range.0 <= k && k <= range.1 && from - snap <= k && k <= to + snap)
                .min_by(|a, b| (a - middle).abs().total_cmp(&(b - middle).abs()));
            let value = knot.unwrap_or(middle);
            (range.0 <= value && value <= range.1).then_some(value)
        };
        *out = [place(least, low)?, place(high, most)?];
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
    let Some((domain, sides)) = box_of(&grid, &runs, band) else {
        return Ok(None);
    };
    let speed = [grid.speed(0), grid.speed(1)];
    let mut moved = 0.0_f64;
    for (r, &(axis, high)) in runs.iter().zip(&sides) {
        let allowed = SIDE_GAP.min(r.tolerance / 2.0);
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
        let along = 1 - axis;
        let [start, end] = at(domain, along);
        let off = [
            (
                (at(r.lo, axis) - side)
                    .abs()
                    .max((at(r.hi, axis) - side).abs()),
                at(speed, axis),
            ),
            (
                (start - at(r.lo, along))
                    .max(at(r.hi, along) - end)
                    .max(0.0),
                at(speed, along),
            ),
        ];
        let shift: f64 = off
            .into_iter()
            .filter(|&(by, _)| by > 0.0)
            .map(|(by, speed)| by * speed)
            .sum();
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
        if !(shift <= allowed) {
            return Ok(None);
        }
        moved = moved.max(shift);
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

/// `surface` with u and v exchanged: the same points, each at `(v, u)`, the net transposed value
/// for value. A sheet's face that its shell uses backward comes back from the kernel turned over
/// so (`SmFace::SwapUV`). `None` for one that is no spline, or whose rows are not of one length.
#[must_use]
pub fn exchanged(surface: &Surface) -> Option<Surface> {
    match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => Some(Surface::Spline {
            u_knots: v_knots.clone(),
            v_knots: u_knots.clone(),
            points: transposed(points)?,
        }),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => Some(Surface::RationalSpline {
            u_knots: v_knots.clone(),
            v_knots: u_knots.clone(),
            homogeneous: transposed(homogeneous)?,
        }),
        _ => None,
    }
}

/// `pcurve` on the surface [`exchanged`] makes: the same points of it, at the same parameters.
#[must_use]
pub fn exchanged_pcurve(pcurve: &Curve2) -> Curve2 {
    match pcurve {
        Curve2::Spline { knots, points } => Curve2::Spline {
            knots: knots.clone(),
            points: points.iter().map(|&[u, v]| [v, u]).collect(),
        },
        Curve2::RationalSpline { knots, homogeneous } => Curve2::RationalSpline {
            knots: knots.clone(),
            homogeneous: homogeneous.iter().map(|&[u, v, w]| [v, u, w]).collect(),
        },
    }
}

fn transposed<T: Copy>(rows: &[Vec<T>]) -> Option<Vec<Vec<T>>> {
    let count = rows.first()?.len();
    if rows.iter().any(|row| row.len() != count) {
        return None;
    }
    (0..count)
        .map(|j| rows.iter().map(|row| row.get(j).copied()).collect())
        .collect()
}

/// Whether a face with the loops `now` on `surface` is the face with the loops `then` on it, not
/// cut since: as many loops, each lying on one of the others, within `SIDE_BAND`.
///
/// A face's loop is a simple closed curve of the parameters, and one that lies on another is the
/// whole of it: so the two sets are the same, whatever edge each starts at, and where a vertex was
/// put on an edge since. A cut's own edge lies on none of the face's old ones, however far the
/// face still reaches. A use lies on an old one by [`lies_on`]; one whose curve does not show it
/// (a rational one that is not the same) makes the answer `false`.
///
/// # Errors
/// [`Error::Invalid`] for a surface whose knots and net do not fit.
pub fn the_same_loops(
    surface: &Surface,
    now: &[Vec<LoopUse<'_>>],
    then: &[Vec<LoopUse<'_>>],
) -> Result<bool, Error> {
    let Some(grid) = Grid::of(surface)? else {
        return Ok(false);
    };
    let (Some(u), Some(v)) = (grid.range(0), grid.range(1)) else {
        return Ok(false);
    };
    let band = [u, v].map(|(lo, hi)| SIDE_BAND * (1.0 + (hi - lo)));
    Ok(now.len() == then.len()
        && now.iter().all(|now| {
            !now.is_empty()
                && then
                    .iter()
                    .any(|then| now.iter().all(|a| then.iter().any(|b| lies_on(a, b, band))))
        }))
}

/// Whether the curve of `now` lies on the curve of `then`, within `band`. It does where the two are
/// one curve, or a part of it on the same knots: the part's control points, by knot insertion,
/// within the band of `now`'s (the difference of the two is a convex combination of theirs). Two
/// that hold the same parameter are on one line of the parameters, whatever their knots, and there
/// the one lies on the other where it reaches no further.
fn lies_on(now: &LoopUse<'_>, then: &LoopUse<'_>, band: [f64; 2]) -> bool {
    if now.pcurve == then.pcurve {
        return true;
    }
    if let (Some(a), Some(b)) = (Run::of(now), Run::of(then)) {
        if let (Some(axis), Some(other)) = (a.held(band), b.held(band)) {
            let along = 1 - axis;
            let (near, slack) = (at(band, axis), at(band, along));
            return axis == other
                && (at(a.lo, axis) - at(b.lo, axis)).abs() <= near
                && (at(a.hi, axis) - at(b.hi, axis)).abs() <= near
                && at(a.lo, along) >= at(b.lo, along) - slack
                && at(a.hi, along) <= at(b.hi, along) + slack;
        }
    }
    part_of(now.pcurve, then.pcurve, band)
}

/// Whether `now` is `then` over a part of its own knots' range, each control point within `band`.
fn part_of(now: &Curve2, then: &Curve2, band: [f64; 2]) -> bool {
    let (
        Curve2::Spline { knots, points },
        Curve2::Spline {
            knots: whole,
            points: net,
        },
    ) = (now, then)
    else {
        return false;
    };
    let degree = |knots: &[f64], count: usize| knots.len().checked_sub(count + 1);
    let Some(p) = degree(knots, points.len()).filter(|&p| p > 0) else {
        return false;
    };
    if degree(whole, net.len()) != Some(p) {
        return false;
    }
    let (Some(&a), Some(&b)) = (knots.get(p), knots.get(points.len())) else {
        return false;
    };
    let (Some(&lo), Some(&hi)) = (whole.get(p), whole.get(net.len())) else {
        return false;
    };
    let near = ON_KNOT * (hi - lo);
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
    if !(a >= lo - near && b <= hi + near && b - a > near) {
        return false;
    }
    let net: Vec<[f64; 4]> = net.iter().map(|&[u, v]| [u, v, 0.0, 1.0]).collect();
    // a range the kernel does not cut there is not shown to be the same
    let Ok((cut, part)) = segment_guide(p, whole, &net, a.max(lo), b.min(hi)) else {
        return false;
    };
    let [du, dv] = band;
    cut.len() == knots.len()
        && part.len() == points.len()
        && cut.iter().zip(knots).all(|(x, y)| (x - y).abs() <= near)
        && part
            .iter()
            .zip(points)
            .all(|(a, b)| (a[0] - b[0]).abs() <= du && (a[1] - b[1]).abs() <= dv)
}

/// How far a loop reaches in its surface's parameters, `[[u0, u1], [v0, v1]]`, by its pcurves'
/// control points; `None` for a loop with a pcurve whose reach they do not give.
fn reach(uses: &[LoopUse<'_>]) -> Option<[[f64; 2]; 2]> {
    let runs: Vec<Run> = uses.iter().map(Run::of).collect::<Option<_>>()?;
    let first = runs.first()?;
    let (mut lo, mut hi) = (first.lo, first.hi);
    for r in &runs {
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
    /// The parameter it holds: the one asked for, or the knot within rounding of it.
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
    let reach = reach(uses);
    // `x` of `axis`, the knot within rounding of it if there is one: a cut beside a knot would
    // leave a span of rounding only.
    let on_knot = |axis: usize, (lo, hi): (f64, f64), x: f64| {
        let near = ON_KNOT * (1.0 + (hi - lo));
        at(grid.knots, axis)
            .iter()
            .copied()
            .filter(|k| (k - x).abs() <= near)
            .min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs()))
            .unwrap_or(x)
    };
    let ends = |axis: usize, (lo, hi): (f64, f64)| {
        reach.map_or([lo, hi], |r| {
            let [a, b] = at(r, axis);
            [a, b].map(|x| on_knot(axis, (lo, hi), x).clamp(lo, hi))
        })
    };
    let [low, high] = ends(axis, across);
    let [from, to] = ends(along, length);
    let value = on_knot(axis, across, value);
    let near = ON_KNOT * (1.0 + (across.1 - across.0));
    if !(value - low > near && high - value > near) {
        return Ok(Err(NoLine::Outside([low, high])));
    }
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

/// Whether a piece of a face cut along the line that holds `held` at `value`, its loops'
/// uses `uses`, lies past the line (its parameter there the larger); `None` where its pcurves do not
/// give its reach.
#[must_use]
pub fn past_line(uses: &[LoopUse<'_>], held: Held, value: f64) -> Option<bool> {
    let [lo, hi] = at(reach(uses)?, held.axis());
    Some((lo + hi) / 2.0 > value)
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
