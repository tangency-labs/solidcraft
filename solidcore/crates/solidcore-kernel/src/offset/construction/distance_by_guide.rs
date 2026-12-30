//! A distance that runs along a curved edge from one value to others (solidcraft#40206): the
//! edge's curve as a [`Guide`], and the [`Stations`] placed along it ([`DistanceByGuide`]).
//!
//! Upstream: none (not in SMLib).
//!
//! The position of a point of space is that of the nearest point of the curve, its foot, as a
//! share of the curve's arc length: 0 at the start, 1 at the end. Where the foot is one point the
//! position is smooth: with `k` the curve's curvature vector at the foot `c`, its gradient is the
//! curve's tangent over `L (1 - k . (x - c))`, `L` the curve's length. Where two points of the
//! curve are nearest the position jumps, and where `k . (x - c)` reaches 1 (the centre of
//! curvature) its gradient has no bound. [`Guide::feet`] says of a ball of space that neither is
//! in it, or which is.
//!
//! The distance is one analytic function of the point only between two of the planes square to the
//! curve at its ends, at the stations and at the joints where the curve's own curvature jumps
//! ([`DistanceByGuide::planes`]). A face is cut there first, and each part takes the [`Run`]
//! between its two planes, whose curve goes on past both ends, so the function is smooth across
//! the part's own boundary.
//!
//! Lengths are Gauss-Legendre sums, and the sizes [`Guide::feet`] weighs a stretch of the curve
//! with (how far it goes from its middle, how much its curvature changes) are measured on it and
//! widened, not proved.
//!
//! Deviations: no upstream counterpart.

use super::distance_along::Stations;
use crate::error::{Result, SolidError};
use crate::math::Vec3;

const OP: &str = "offset::construction::distance_by_guide";

/// The highest degree of a guide's span.
pub const MOST_DEGREE: usize = 25;
/// The most Bezier spans of a guide.
pub const MOST_SPANS: usize = 4096;
/// The most runs a distance has along a guide.
pub const MOST_RUNS: usize = 512;

/// The parts of a span its lengths are summed over, and its cells for [`Guide::feet`].
const PANELS: usize = 8;
/// How often the cells of a guide are halved in [`Guide::feet`].
const HALVINGS: usize = 9;
/// `1 - k . (x - c)` below which a foot is too near the curve's centre of curvature.
const LEAST_SPREAD: f64 = 1.0 / 16.0;
/// The sine of the angle between two spans' tangents at their joint above which it is a corner.
const CORNER: f64 = 1e-6;
/// How far past a run's end its span goes on, in the span's parameter.
const PAST_END: f64 = 1.0;

/// The positive nodes and the weights of the eight-point Gauss-Legendre rule on `[-1, 1]`.
const GAUSS: [[f64; 2]; 4] = [
    [0.183_434_642_495_649_8, 0.362_683_783_378_362],
    [0.525_532_409_916_329, 0.313_706_645_877_887_3],
    [0.796_666_477_413_626_7, 0.222_381_034_453_374_48],
    [0.960_289_856_497_536_3, 0.101_228_536_290_376_26],
];

/// Why a curve is no guide ([`Guide::new`]), or its distances no course ([`DistanceByGuide::new`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GuideRefusal {
    /// No spans, too many, one of too high a degree, or a curve that does not evaluate.
    NoCurve,
    /// The curve turns sharply at the point.
    Corner {
        /// The corner.
        at: [f64; 3],
    },
    /// The curve is closed, so its start is its end, and the distances there differ.
    ClosedEnds,
    /// More runs than [`MOST_RUNS`].
    TooManyRuns,
}

/// Why the nearest point of a guide is not a smooth function of the point ([`Guide::feet`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unclear {
    /// Two parts of the guide are nearest, or as good as.
    Jumps,
    /// The guide's centre of curvature is there, or as good as.
    Bends,
}

/// The value, first, second and third derivatives of a curve at a parameter.
type Jet = [Vec3; 4];

/// One Bezier span on `[0, 1]`: its homogeneous net and those of its derivatives.
#[derive(Debug, Clone)]
struct Span {
    nets: [Vec<[f64; 4]>; 4],
    /// The arc length from the span's start to the start of each panel, and to its end.
    lengths: [f64; PANELS + 1],
}

/// The Bernstein polynomial with coefficients `net` at `t` (outside `[0, 1]` too).
fn casteljau(net: &[[f64; 4]], t: f64) -> [f64; 4] {
    let mut work = [[0.0; 4]; MOST_DEGREE + 1];
    for (w, c) in work.iter_mut().zip(net) {
        *w = *c;
    }
    let count = net.len().min(work.len());
    for level in (1..count).rev() {
        for i in 0..level {
            if let (Some(&a), Some(&b)) = (work.get(i), work.get(i + 1)) {
                if let Some(w) = work.get_mut(i) {
                    *w = core::array::from_fn(|k| {
                        let (a, b) = (at4(&a, k), at4(&b, k));
                        (b - a).mul_add(t, a)
                    });
                }
            }
        }
    }
    work.first().copied().unwrap_or([0.0; 4])
}

fn at4(a: &[f64; 4], k: usize) -> f64 {
    a.get(k).copied().unwrap_or(0.0)
}

impl Span {
    fn new(net: &[[f64; 4]]) -> Option<Self> {
        let good = (2..=MOST_DEGREE + 1).contains(&net.len())
            && net
                .iter()
                .all(|c| c.iter().all(|x| x.is_finite()) && at4(c, 3) > 0.0);
        if !good {
            return None;
        }
        let derived = |net: &[[f64; 4]]| -> Vec<[f64; 4]> {
            let p = net.len().saturating_sub(1) as f64;
            net.windows(2)
                .map(|w| match w {
                    [a, b] => core::array::from_fn(|k| p * (at4(b, k) - at4(a, k))),
                    _ => [0.0; 4],
                })
                .collect()
        };
        let one = derived(net);
        let two = derived(&one);
        let three = derived(&two);
        let mut span = Self {
            nets: [net.to_vec(), one, two, three],
            lengths: [0.0; PANELS + 1],
        };
        let mut sum = 0.0;
        for i in 0..PANELS {
            let (a, b) = (panel(i), panel(i + 1));
            // each panel in two halves: the rule is exact enough on a quarter circle's sixteenth
            let m = 0.5 * (a + b);
            sum += span.gauss(a, m) + span.gauss(m, b);
            *span.lengths.get_mut(i + 1)? = sum;
        }
        (sum.is_finite() && sum > 0.0).then_some(span)
    }

    fn jet(&self, t: f64) -> Jet {
        let [a, a1, a2, a3] = self.nets.each_ref().map(|net| casteljau(net, t));
        let v = |c: [f64; 4]| {
            let [x, y, z, _] = c;
            Vec3::new(x, y, z)
        };
        let (w, w1, w2, w3) = (at4(&a, 3), at4(&a1, 3), at4(&a2, 3), at4(&a3, 3));
        let r = 1.0 / w;
        let c = v(a) * r;
        let c1 = (v(a1) - c * w1) * r;
        let c2 = (v(a2) - c1 * (2.0 * w1) - c * w2) * r;
        let c3 = (v(a3) - c2 * (3.0 * w1) - c1 * (3.0 * w2) - c * w3) * r;
        [c, c1, c2, c3]
    }

    fn speed(&self, t: f64) -> f64 {
        let [_, c1, ..] = self.jet(t);
        c1.length()
    }

    /// The signed arc length from `a` to `b` by one rule.
    fn gauss(&self, a: f64, b: f64) -> f64 {
        let (m, h) = (0.5 * (a + b), 0.5 * (b - a));
        GAUSS.iter().fold(0.0, |sum, &[x, w]| {
            (self.speed(m - h * x) + self.speed(m + h * x)).mul_add(w, sum)
        }) * h
    }

    /// The signed arc length from the span's start to `t`, also outside `[0, 1]`.
    fn length_to(&self, t: f64) -> f64 {
        let nearest = (0..=PANELS)
            .min_by(|&i, &j| (panel(i) - t).abs().total_cmp(&(panel(j) - t).abs()))
            .unwrap_or(0);
        let start = panel(nearest);
        let steps = ((t - start).abs() * PANELS as f64).ceil().clamp(1.0, 64.0);
        let h = (t - start) / steps;
        let mut sum = self.lengths.get(nearest).copied().unwrap_or(0.0);
        let mut i = 0.0;
        while i < steps {
            sum += self.gauss(start + h * i, start + h * (i + 1.0));
            i += 1.0;
        }
        sum
    }

    fn length(&self) -> f64 {
        self.lengths.last().copied().unwrap_or(0.0)
    }

    /// The parameter in `[0, 1]` at the arc length `s` from the span's start.
    fn at_length(&self, s: f64) -> f64 {
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        let mut t = (s / self.length()).clamp(0.0, 1.0);
        for _ in 0..64 {
            let off = self.length_to(t) - s;
            if off > 0.0 {
                hi = t;
            } else {
                lo = t;
            }
            let next = t - off / self.speed(t);
            let next = if next > lo && next < hi {
                next
            } else {
                0.5 * (lo + hi)
            };
            if (next - t).abs() <= 4.0 * f64::EPSILON || hi - lo <= 4.0 * f64::EPSILON {
                return next;
            }
            t = next;
        }
        t
    }
}

fn panel(i: usize) -> f64 {
    i as f64 / PANELS as f64
}

/// The unit tangent of a jet, and the first and second derivative of the tangent by arc length:
/// the curvature vector and its change.
fn bends([_, c1, c2, c3]: Jet) -> [Vec3; 3] {
    let v2 = c1.length_squared();
    let v = v2.sqrt();
    let a = c1.dot(c2);
    let da = c2.length_squared() + c1.dot(c3);
    // the parameter's derivatives by arc length
    let t1 = 1.0 / v;
    let t2 = -a / (v2 * v2);
    let t3 = (4.0 * a * a / (v2 * v2 * v2) - da / (v2 * v2)) / v;
    [
        c1 * t1,
        c2 * (t1 * t1) + c1 * t2,
        c3 * (t1 * t1 * t1) + c2 * (3.0 * t1 * t2) + c1 * t3,
    ]
}

/// A stretch of a guide, with what bounds it: how far it goes from its middle, and the curvature
/// vectors on it.
#[derive(Debug, Clone, Copy)]
pub struct Cell {
    span: usize,
    from: f64,
    to: f64,
    middle: Vec3,
    /// The largest distance from `middle` to the stretch.
    radius: f64,
    /// The unit tangent at the middle, and how far one is from it.
    along: Vec3,
    turn: f64,
    /// The curvature vector at the middle, the largest there is, and how far one is from it.
    bend: Vec3,
    largest_bend: f64,
    bend_change: f64,
}

/// A point of a guide: the span it is on, and the parameter there.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    span: usize,
    t: f64,
}

/// A curve a distance runs along: Bezier spans end to end.
#[derive(Debug, Clone)]
pub struct Guide {
    spans: Vec<Span>,
    /// The arc length up to each span's start, and the whole.
    starts: Vec<f64>,
    closed: bool,
    cells: Vec<Cell>,
}

impl Guide {
    /// The curve of the rational Bezier spans `spans`, each its homogeneous control points
    /// `(x w, y w, z w, w)`, each starting where the one before it ends; closed where the last
    /// ends within `tol` of where the first starts, in the same direction.
    ///
    /// # Errors
    ///
    /// [`GuideRefusal::NoCurve`] and [`GuideRefusal::Corner`].
    pub fn new(spans: &[Vec<[f64; 4]>], tol: f64) -> core::result::Result<Self, GuideRefusal> {
        if spans.is_empty() || spans.len() > MOST_SPANS {
            return Err(GuideRefusal::NoCurve);
        }
        let spans = spans
            .iter()
            .map(|net| Span::new(net))
            .collect::<Option<Vec<_>>>()
            .ok_or(GuideRefusal::NoCurve)?;
        let corner = |a: &Span, b: &Span| {
            let ([ta, ..], [tb, ..]) = (bends(a.jet(1.0)), bends(b.jet(0.0)));
            // a tangent that is not finite is one too
            let runs_on = ta.dot(tb) > 0.0 && ta.cross(tb).length() <= CORNER;
            !runs_on
        };
        for pair in spans.windows(2) {
            if let [a, b] = pair {
                if corner(a, b) {
                    let [p, ..] = b.jet(0.0);
                    return Err(GuideRefusal::Corner {
                        at: [p.x, p.y, p.z],
                    });
                }
            }
        }
        let closed = match (spans.first(), spans.last()) {
            (Some(first), Some(last)) => {
                let ([p, ..], [q, ..]) = (first.jet(0.0), last.jet(1.0));
                (p - q).length() <= tol && !corner(last, first)
            }
            _ => false,
        };
        let mut starts = vec![0.0];
        let mut sum = 0.0;
        for span in &spans {
            sum += span.length();
            starts.push(sum);
        }
        if !(sum.is_finite() && sum > tol) {
            return Err(GuideRefusal::NoCurve);
        }
        let mut guide = Self {
            spans,
            starts,
            closed,
            cells: Vec::new(),
        };
        let cells: Option<Vec<Cell>> = (0..guide.spans.len())
            .flat_map(|span| (0..PANELS).map(move |i| (span, i)))
            .map(|(span, i)| guide.cell(span, panel(i), panel(i + 1)))
            .collect();
        guide.cells = cells.ok_or(GuideRefusal::NoCurve)?;
        Ok(guide)
    }

    /// The curve's Bezier spans, as [`Guide::new`] took them.
    pub fn nets(&self) -> impl Iterator<Item = &[[f64; 4]]> {
        self.spans.iter().map(|span| {
            let [net, ..] = &span.nets;
            net.as_slice()
        })
    }

    /// Whether the curve ends where it starts.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The curve's arc length.
    #[must_use]
    pub fn length(&self) -> f64 {
        self.starts.last().copied().unwrap_or(0.0)
    }

    /// A distance no point of the box `[[x0, x1], [y0, y1], [z0, z1]]` is farther than from the
    /// curve: the diagonal of the box round both.
    #[must_use]
    pub fn farthest_in(&self, reach: [[f64; 2]; 3]) -> f64 {
        let mut round = reach;
        for span in &self.spans {
            let [net, ..] = &span.nets;
            for c in net {
                let w = at4(c, 3);
                for (k, [lo, hi]) in round.iter_mut().enumerate() {
                    let x = at4(c, k) / w;
                    (*lo, *hi) = (lo.min(x), hi.max(x));
                }
            }
        }
        let [x, y, z] = round.map(|[lo, hi]| hi - lo);
        Vec3::new(x, y, z).length()
    }

    /// The whole curve as cells, for [`Guide::feet`].
    #[must_use]
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    fn jet(&self, at: Place) -> Option<Jet> {
        self.spans.get(at.span).map(|s| s.jet(at.t))
    }

    fn cell(&self, span: usize, from: f64, to: f64) -> Option<Cell> {
        let s = self.spans.get(span)?;
        let at = |i: f64| s.jet((to - from).mul_add(0.25 * i, from));
        let mid = at(2.0);
        let ([middle, ..], [along, bend, _]) = (mid, bends(mid));
        let mut radius = 0.0_f64;
        let mut turn = 0.0_f64;
        let mut change = 0.0_f64;
        for i in [0.0, 1.0, 3.0, 4.0] {
            let j = at(i);
            let ([p, ..], [t, k, _]) = (j, bends(j));
            radius = radius.max((p - middle).length());
            turn = turn.max((t - along).length());
            change = change.max((k - bend).length());
        }
        // measured at five points: widened for what lies between them
        let (radius, turn, bend_change) = (1.0625 * radius, 1.5 * turn, 1.5 * change);
        let largest_bend = bend.length() + bend_change;
        (radius.is_finite() && largest_bend.is_finite()).then_some(Cell {
            span,
            from,
            to,
            middle,
            radius,
            along,
            turn,
            bend,
            largest_bend,
            bend_change,
        })
    }

    /// The point of the curve at the position `p` (0 to 1) and its unit tangent.
    #[must_use]
    pub fn at_position(&self, p: f64) -> Option<(Vec3, Vec3)> {
        let j = self.jet(self.place_at(p))?;
        let ([x, ..], [t, ..]) = (j, bends(j));
        Some((x, t))
    }

    fn place_at(&self, p: f64) -> Place {
        let s = p.clamp(0.0, 1.0) * self.length();
        let last = self.spans.len().saturating_sub(1);
        let span = self
            .starts
            .iter()
            .skip(1)
            .take(last)
            .filter(|&&end| end <= s)
            .count();
        let start = self.starts.get(span).copied().unwrap_or(0.0);
        let t = self
            .spans
            .get(span)
            .map_or(0.0, |span| span.at_length(s - start));
        Place { span, t }
    }

    fn position_of(&self, at: Place) -> f64 {
        let start = self.starts.get(at.span).copied().unwrap_or(0.0);
        let on = self.spans.get(at.span).map_or(0.0, |s| s.length_to(at.t));
        (start + on) / self.length()
    }

    /// The nearest point to `x` of `span` between `lo` and `hi`, from `t` downhill.
    fn descend(span: &Span, [lo, hi]: [f64; 2], t: f64, x: Vec3) -> (f64, f64) {
        let (mut lo, mut hi) = (lo, hi);
        let mut t = t.clamp(lo, hi);
        for _ in 0..64 {
            let [c, c1, c2, _] = span.jet(t);
            let slope = (c - x).dot(c1);
            if slope > 0.0 {
                hi = t;
            } else {
                lo = t;
            }
            let curve = c1.length_squared() + (c - x).dot(c2);
            let newton = t - slope / curve;
            let next = if curve > 0.0 && newton > lo && newton < hi {
                newton
            } else if curve > 0.0 && newton >= hi {
                // the foot is past the end, or the step went too far: the end decides
                let [e, e1, ..] = span.jet(hi);
                if (e - x).dot(e1) <= 0.0 {
                    hi
                } else {
                    0.5 * (t + hi)
                }
            } else if curve > 0.0 && newton <= lo {
                let [e, e1, ..] = span.jet(lo);
                if (e - x).dot(e1) >= 0.0 {
                    lo
                } else {
                    0.5 * (lo + t)
                }
            } else {
                // no least place near: the end it falls to, where it still falls there
                let (end, sense) = if slope > 0.0 { (lo, 1.0) } else { (hi, -1.0) };
                let [e, e1, ..] = span.jet(end);
                if sense * (e - x).dot(e1) >= 0.0 {
                    end
                } else {
                    0.5 * (lo + hi)
                }
            };
            let done = (next - t).abs() <= 2.0 * f64::EPSILON;
            t = next;
            if done || hi <= lo {
                break;
            }
        }
        let [c, ..] = span.jet(t);
        (t, (c - x).length())
    }

    /// The nearest point to `x` of the curve from `from` to `to`.
    fn nearest(&self, x: Vec3, [from, to]: [Place; 2]) -> Place {
        let clipped = |cell: &Cell| {
            let lo = if cell.span == from.span {
                cell.from.max(from.t)
            } else {
                cell.from
            };
            let hi = if cell.span == to.span {
                cell.to.min(to.t)
            } else {
                cell.to
            };
            (cell.span >= from.span && cell.span <= to.span && lo <= hi).then_some([lo, hi])
        };
        let mut best = (from, f64::INFINITY);
        let mut order: Vec<(f64, &Cell)> = self
            .cells
            .iter()
            .filter(|cell| cell.span >= from.span && cell.span <= to.span)
            .map(|cell| ((cell.middle - x).length() - cell.radius, cell))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (least, cell) in order {
            if least > best.1 {
                break;
            }
            let (Some([lo, hi]), Some(span)) = (clipped(cell), self.spans.get(cell.span)) else {
                continue;
            };
            let (t, away) = Self::descend(span, [lo, hi], 0.5 * (lo + hi), x);
            if away < best.1 {
                best = (Place { span: cell.span, t }, away);
            }
        }
        best.0
    }

    fn ends(&self) -> [Place; 2] {
        let last = self.spans.len().saturating_sub(1);
        [Place { span: 0, t: 0.0 }, Place { span: last, t: 1.0 }]
    }

    /// The position of `x`: that of the nearest point of the curve.
    #[must_use]
    pub fn position(&self, x: Vec3) -> f64 {
        self.position_of(self.nearest(x, self.ends()))
    }

    /// The cells of `among` that can hold a foot of a point within `reach` of `x`, where they are
    /// one stretch of the curve on which every such point has one foot, and not near the curve's
    /// centre of curvature ([`LEAST_SPREAD`]).
    ///
    /// The distance to a point is within `reach` of that to `x`, so a cell farther from `x` than
    /// the nearest by more than twice that holds no foot. On what is left the squared distance's
    /// second derivative by arc length, `2 (1 - k . (x - c))`, is positive everywhere, so it has
    /// one least place. Past an open curve's end it falls all the way to that end, which then is
    /// the foot whatever the curve's bends.
    ///
    /// # Errors
    ///
    /// What is in the way, as far as `reach` and [`HALVINGS`] halvings of the cells tell it.
    pub fn feet(
        &self,
        x: Vec3,
        reach: f64,
        among: &[Cell],
    ) -> core::result::Result<Vec<Cell>, Unclear> {
        let mut cells = among.to_vec();
        let mut halved = 0;
        loop {
            let away = |cell: &Cell| (cell.middle - x).length();
            let farthest = cells.iter().map(away).fold(f64::INFINITY, f64::min) + reach;
            cells.retain(|cell| away(cell) - cell.radius - reach <= farthest);
            let one = self.is_one_stretch(&cells);
            let spread = |cell: &Cell| {
                let to = x - cell.middle;
                1.0 - (to.dot(cell.bend)
                    + (reach + cell.radius) * cell.largest_bend
                    + to.length() * cell.bend_change)
            };
            // (a spread that is not a number fails)
            let single = cells.iter().all(|cell| spread(cell) >= LEAST_SPREAD);
            if one && (single || self.is_past_end(x, reach, &cells)) {
                return Ok(cells);
            }
            let widest = cells.iter().map(|cell| cell.radius).fold(0.0, f64::max);
            if halved == HALVINGS || widest < 0.125 * reach {
                return Err(if one { Unclear::Bends } else { Unclear::Jumps });
            }
            halved += 1;
            let halves: Option<Vec<Cell>> = cells
                .iter()
                .flat_map(|c| {
                    let middle = 0.5 * (c.from + c.to);
                    [(c.span, c.from, middle), (c.span, middle, c.to)]
                })
                .map(|(span, from, to)| self.cell(span, from, to))
                .collect();
            cells = halves.ok_or(Unclear::Bends)?;
        }
    }

    /// Whether every point within `reach` of `x` is past the end of the open curve that `cells`,
    /// one stretch of it in order, go to: nearer the farther along them a point of the curve is.
    fn is_past_end(&self, x: Vec3, reach: f64, cells: &[Cell]) -> bool {
        let last = self.spans.len().saturating_sub(1);
        let to_start = matches!(cells.first(), Some(a) if a.span == 0 && a.from == 0.0);
        let to_end = matches!(cells.last(), Some(b) if b.span == last && b.to == 1.0);
        let nearer = |sense: f64| {
            cells.iter().all(|cell| {
                let (to, off) = (x - cell.middle, reach + cell.radius);
                sense * to.dot(cell.along) - off - (to.length() + off) * cell.turn > 0.0
            })
        };
        !self.closed && ((to_end && nearer(1.0)) || (to_start && nearer(-1.0)))
    }

    /// Whether `cells`, in order along the curve, leave no gap between them (over the closed
    /// curve's start, one).
    fn is_one_stretch(&self, cells: &[Cell]) -> bool {
        let joined = |a: &Cell, b: &Cell| {
            (a.span == b.span && a.to == b.from)
                || (a.span + 1 == b.span && a.to == 1.0 && b.from == 0.0)
        };
        let gaps = cells
            .windows(2)
            .filter(|pair| !matches!(pair, [a, b] if joined(a, b)))
            .count();
        let last = self.spans.len().saturating_sub(1);
        let over_start = self.closed
            && matches!((cells.first(), cells.last()), (Some(a), Some(b))
                if a.span == 0 && a.from == 0.0 && b.span == last && b.to == 1.0);
        gaps == 0 || (gaps == 1 && over_start)
    }
}

/// How far apart two positions are one, a position's rounding.
const SAME_POSITION: f64 = 1e-12;

/// One stretch of the distance along a guide on which it is one analytic function of the point.
#[derive(Debug, Clone)]
pub struct Run {
    /// The positions it reaches from and to: both 0 before an open guide's start, both 1 past
    /// its end.
    positions: [f64; 2],
    ends: [Place; 2],
    /// The distance's polynomial, of `s`, 0 at `from` and 1 at `from + 1 / rate`.
    coefficients: [f64; 4],
    from: f64,
    rate: f64,
}

impl Run {
    /// The one distance of a run on which it does not change.
    #[must_use]
    pub fn constant(&self) -> Option<f64> {
        let [d, rest @ ..] = self.coefficients;
        rest.iter().all(|c| *c == 0.0).then_some(d)
    }
}

/// A plane square to a guide, by a point and its unit normal, where the distance goes from one
/// run to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Square {
    /// The guide's point.
    pub at: Vec3,
    /// Its unit tangent there.
    pub normal: Vec3,
}

impl Square {
    /// The point of the plane nearest `x`, and how far `x` is from it.
    #[must_use]
    pub fn nearest(&self, x: Vec3) -> (Vec3, f64) {
        let off = (x - self.at).dot(self.normal);
        (x - self.normal * off, off.abs())
    }

    /// Whether what reaches from `lo` to `hi` along the plane's normal
    /// ([`super::distance_along::faces_reach_along`]) has points on both sides of the plane,
    /// farther than `tol` from it.
    #[must_use]
    pub fn parts(&self, [lo, hi]: [f64; 2], tol: f64) -> bool {
        let at = self.at.dot(self.normal);
        lo < at - tol && hi > at + tol
    }
}

/// [`Stations`] along a [`Guide`]. Before an open guide's start and past its end the distance
/// keeps the value it has there.
#[derive(Debug, Clone)]
pub struct DistanceByGuide {
    stations: Stations,
    guide: Guide,
    runs: Vec<Run>,
}

impl DistanceByGuide {
    /// `stations` along `guide`, for faces no farther than `far` from it, whose offsets are made
    /// to `tol`: a joint of the guide where its curvature, or the curvature's change, jumps
    /// parts two runs only where that shows in the distance at `far` ([`GuideRefusal`]).
    ///
    /// # Errors
    ///
    /// [`GuideRefusal::ClosedEnds`] and [`GuideRefusal::TooManyRuns`];
    /// [`GuideRefusal::NoCurve`] for a station the guide has no place for (none).
    pub fn new(
        stations: Stations,
        guide: Guide,
        far: f64,
        tol: f64,
    ) -> core::result::Result<Self, GuideRefusal> {
        let list = stations.list();
        let (Some(&[_, first]), Some(&[_, last])) = (list.first(), list.last()) else {
            return Err(GuideRefusal::NoCurve);
        };
        if guide.closed && first != last {
            return Err(GuideRefusal::ClosedEnds);
        }
        let steepest = list.windows(2).fold(0.0_f64, |m, pair| match pair {
            // a smooth course is up to three times as steep as its secants
            [[t0, d0], [t1, d1]] => m.max(3.0 * ((d1 - d0) / (t1 - t0)).abs()),
            _ => m,
        }) / guide.length();
        let mut positions: Vec<f64> = list.iter().map(|&[t, _]| t).collect();
        for (i, pair) in guide.spans.windows(2).enumerate() {
            let [a, b] = pair else { continue };
            let ([_, k0, j0], [_, k1, j1]) = (bends(a.jet(1.0)), bends(b.jet(0.0)));
            // the jumps' part of a cubic fit's error, its knots a sixteenth of a span apart
            let h = 0.0625 * a.length().min(b.length());
            let shows = steepest
                * far
                * (0.25 * h * (k1 - k0).length() + 0.0625 * h * h * (j1 - j0).length());
            let at = guide.starts.get(i + 1).map(|s| s / guide.length());
            if let Some(at) = at.filter(|_| shows.is_nan() || shows > 0.25 * tol) {
                if !positions.iter().any(|p| (p - at).abs() < 1e-9) {
                    positions.push(at);
                }
            }
        }
        positions.sort_by(f64::total_cmp);
        if positions.len() > MOST_RUNS {
            return Err(GuideRefusal::TooManyRuns);
        }
        let [start, end] = guide.ends();
        let held = |at: Place, position: f64, d: f64| Run {
            positions: [position; 2],
            ends: [at; 2],
            coefficients: [d, 0.0, 0.0, 0.0],
            from: 0.0,
            rate: 1.0,
        };
        let mut runs = Vec::with_capacity(positions.len() + 1);
        if !guide.closed {
            runs.push(held(start, 0.0, first));
        }
        for pair in positions.windows(2) {
            let &[p0, p1] = pair else { continue };
            let ([t0, t1], coefficients) = stations
                .piece_at(0.5 * (p0 + p1))
                .map_err(|_| GuideRefusal::NoCurve)?;
            let mut to = guide.place_at(p1);
            // a run that ends at a joint goes on along its own span, not the next one's
            if to.t <= 1e-9 && to.span > 0 {
                to = Place {
                    span: to.span - 1,
                    t: 1.0,
                };
            }
            runs.push(Run {
                positions: [p0, p1],
                ends: [guide.place_at(p0), to],
                coefficients,
                from: t0,
                rate: 1.0 / (t1 - t0),
            });
        }
        if !guide.closed {
            runs.push(held(end, 1.0, last));
        }
        Ok(Self {
            stations,
            guide,
            runs,
        })
    }

    /// The distances and their positions.
    #[must_use]
    pub fn stations(&self) -> &Stations {
        &self.stations
    }

    /// The curve.
    #[must_use]
    pub fn guide(&self) -> &Guide {
        &self.guide
    }

    /// The runs, along the guide.
    #[must_use]
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// The plane square to the guide at the position `p`.
    #[must_use]
    pub fn square(&self, p: f64) -> Option<Square> {
        let (at, normal) = self.guide.at_position(p)?;
        Some(Square { at, normal })
    }

    /// How far `x` is from the plane square to the guide at the position `p`, in positions, and
    /// the point of that plane nearest `x`.
    #[must_use]
    pub fn level(&self, x: Vec3, p: f64) -> Option<(Vec3, f64)> {
        let (to, off) = self.square(p)?.nearest(x);
        Some((to, off / self.guide.length()))
    }

    /// The planes square to the guide between its runs, along it.
    #[must_use]
    pub fn planes(&self) -> Vec<Square> {
        let between = |run: &Run| {
            let [_, end] = run.positions;
            self.square(end)
        };
        let all = self.runs.len();
        // an open guide's last run holds from the end on; a closed one's ends at the start
        let parting = if self.guide.closed {
            all
        } else {
            all.saturating_sub(1)
        };
        self.runs.iter().take(parting).filter_map(between).collect()
    }

    /// The distance at `x`.
    ///
    /// # Errors
    ///
    /// Those of [`Stations::at`].
    pub fn at(&self, x: Vec3) -> Result<f64> {
        self.stations.at(self.guide.position(x))
    }

    /// The run a face is on whose points have the positions `positions`: the one with the most of
    /// them strictly inside it, and where none has any, the one held at the end they are at.
    #[must_use]
    pub fn run_of(&self, positions: &[f64]) -> Option<&Run> {
        let inside = |run: &Run| {
            let [a, b] = run.positions;
            let within = |p: f64| p > a + SAME_POSITION && p < b - SAME_POSITION;
            positions.iter().filter(|&&p| within(p)).count()
        };
        let most = self.runs.iter().max_by_key(|run| inside(run))?;
        if inside(most) > 0 {
            return Some(most);
        }
        let first = *positions.first()?;
        let there = |p: f64| (p - first).abs() <= SAME_POSITION;
        self.runs
            .iter()
            .find(|run| run.positions.into_iter().all(there))
    }

    /// How far, along the guide, the position `p` is outside `run`; over a closed guide's start
    /// too.
    #[must_use]
    pub fn outside(&self, run: &Run, p: f64) -> f64 {
        let [a, b] = run.positions;
        let off = |p: f64| (a - p).max(p - b).max(0.0);
        let least = if self.guide.closed {
            off(p).min(off(p - 1.0)).min(off(p + 1.0))
        } else {
            off(p)
        };
        least * self.guide.length()
    }

    /// The distance `run` has at `x`: that of the foot on the run's part of the guide, which goes
    /// on along its end spans past its ends, and the run's own polynomial past its positions.
    #[must_use]
    pub fn on_run(&self, run: &Run, x: Vec3) -> f64 {
        if let Some(d) = run.constant() {
            return d;
        }
        let s = (self.guide.position_of(self.foot_on(run, x)) - run.from) * run.rate;
        run.coefficients
            .iter()
            .rev()
            .fold(0.0, |acc, &c| acc.mul_add(s, c))
    }

    /// Whether `x` is off the part of space the run is smooth on with room to spare: past the
    /// run's positions, or half the way to the guide's centre of curvature.
    #[must_use]
    pub fn strays(&self, run: &Run, x: Vec3) -> bool {
        let foot = self.foot_on(run, x);
        let spread = self.guide.jet(foot).map_or(0.0, |j| {
            let ([c, ..], [_, k, _]) = (j, bends(j));
            1.0 - (x - c).dot(k)
        });
        spread.is_nan() || spread < 0.5 || self.outside(run, self.guide.position(x)) > 0.0
    }

    /// The foot of `x` on the run's part of the guide, gone on along its end spans.
    fn foot_on(&self, run: &Run, x: Vec3) -> Place {
        let foot = self.guide.nearest(x, run.ends);
        let [from, to] = run.ends;
        let past = |end: Place, sense: f64| -> Option<Place> {
            let span = self.guide.spans.get(end.span)?;
            let [c, c1, ..] = span.jet(end.t);
            if sense * (c - x).dot(c1) >= 0.0 {
                return None;
            }
            let reach = if sense > 0.0 {
                [end.t, end.t + PAST_END]
            } else {
                [end.t - PAST_END, end.t]
            };
            let (t, _) = Guide::descend(span, reach, end.t, x);
            Some(Place { span: end.span, t })
        };
        if foot == to {
            past(to, 1.0).unwrap_or(foot)
        } else if foot == from {
            past(from, -1.0).unwrap_or(foot)
        } else {
            foot
        }
    }
}

/// The curve of a rational B-spline as [`Guide::new`] takes it, run the way that does not depend
/// on how the B-spline was made: from its end to its start where the line between the two, or
/// round a closed curve the axis it turns about, points against its own largest component
/// ([`Vec3::canonical_axis_direction`]).
///
/// # Errors
///
/// `InvalidInput` for a curve that is not one of positive weights.
pub fn spans_of(curve: &crate::nurbs::crv_basic::Curve) -> Result<Vec<Vec<[f64; 4]>>> {
    let rational = curve.is_rational();
    let points: Vec<[f64; 4]> = curve
        .cpts()
        .iter()
        .map(|c| [c.x, c.y, c.z, if rational { c.w } else { 1.0 }])
        .collect();
    let refused = || SolidError::invalid_input(OP, "an edge whose curve is no B-spline");
    let mut nets =
        crate::curve::spline_projection::bezier_spans(curve.degree(), curve.knots(), &points)
            .map_err(|_| refused())?;
    let spans = nets
        .iter()
        .map(|net| Span::new(net))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(refused)?;
    let through: Vec<Vec3> = spans
        .iter()
        .flat_map(|s| [0.0, 0.25, 0.5, 0.75, 1.0].map(|t| s.jet(t)))
        .map(|[c, ..]| c)
        .collect();
    let (Some(&start), Some(&end)) = (through.first(), through.last()) else {
        return Err(refused());
    };
    let size = through
        .iter()
        .fold(0.0_f64, |m, &x| m.max((x - start).length()));
    let chord = end - start;
    let runs = if chord.length() > 1e-6 * size {
        chord
    } else {
        through.windows(2).fold(Vec3::ZERO, |sum, pair| match pair {
            &[a, b] => sum + (a - start).cross(b - start),
            _ => sum,
        })
    };
    if runs.dot(runs.canonical_axis_direction()) < 0.0 {
        nets.reverse();
        for net in &mut nets {
            net.reverse();
        }
    }
    Ok(nets)
}

#[cfg(test)]
#[path = "distance_by_guide_tests.rs"]
mod tests;
