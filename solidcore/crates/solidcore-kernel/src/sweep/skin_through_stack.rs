//! Not upstream: skins through sections stacked on parallel planes that neither fold back
//! nor turn inside out between sections of very different size (tangency-labs/solidcraft#38194).
//!
//! The interpolating skin spaces its sections by how far their points move. Where a large
//! section lies close above a small one, most of that motion is sideways: the height's
//! interpolant overshoots and the wall runs up, down and up again, through itself or past a
//! section's plane. Spaced by the planes' distances instead, the height is exact but the
//! sections' sizes overshoot, past zero too: the wall pinches to a point and goes on inside out.
//!
//! [`stack_skin_is_wrong`] finds both on contours of the skin at heights of the stack.
//! [`skinned_surfaces_through_stack`] makes the skin that has neither: cubic Hermite pieces
//! between neighbouring sections, whose derivative at a section is the harmonic mean of the steps
//! to its neighbours, with one pair of weights for the whole section. A contour of it is
//! then the same combination of whole sections at every point (circles stay circles where the
//! weights agree), its height rises all the way, and no size passes those of the two sections it lies
//! between. It is smooth to the first derivative across a section, not the second.

use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, EFF_ZERO_PARAM};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p1::create_nlib_curve;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_tool::p2::KnotMap;
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::nurbs_crv::{basis_eval, to_euclid};
use crate::nurbs::srf_basic::Surface;
use crate::sweep::skin_ends::prepared;
use std::ops::Range;

const OP: &str = "sweep::skin_through_stack";

/// Why a loft is refused whose wall runs through itself however it is made, and what to do.
pub const WALLS_CROSS: &str = "loft walls cross between sections: widen the narrow section or add an intermediate section to keep the walls apart";

/// Why a loft asked for with [`LoftWalls::BetweenSections`] is refused: its sections are no stack.
pub const NOT_STACKED: &str =
    "loft walls kept between the sections need every section on a parallel plane, in order";

/// How the walls of a loft through three or more sections are made, and what becomes of one that is
/// shown to run through itself or back past a section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoftWalls {
    /// The wall is made again as one that does neither; where that fails too the loft is refused
    /// ([`WALLS_CROSS`]).
    #[default]
    MadeAgain,
    /// The loft is refused ([`WALLS_CROSS`]).
    Refused,
    /// The wall stays as it is, and is not looked at.
    AsTheyAre,
    /// Every wall is made as one that is made again is, a cubic between each two sections that is
    /// smooth to the first derivative only where it passes one. It leans the less at a section the less
    /// the section's points go on there in the direction they came from ([`agreement`]), so
    /// that it hardly swings out past the two sections beside it. The loft is
    /// refused where its sections are not on parallel planes in order ([`NOT_STACKED`]) and where
    /// that wall crosses itself ([`WALLS_CROSS`]). One through two sections has no other wall.
    BetweenSections,
}

/// How finely a wall is sampled.
#[derive(Debug, Clone, Copy)]
struct Grid {
    /// Rows in each knot span across the sections.
    rows: usize,
    /// Columns inside each curved span along them, at least.
    columns_between: usize,
}

/// The grids a wall is looked at on, first and, where that shows it wrong, to confirm it: a
/// contour is joined up straight between two columns and two rows, so what only the coarser grid
/// shows is the grid's and not the wall's.
const GRIDS: [Grid; 2] = [
    Grid {
        rows: 24,
        columns_between: 0,
    },
    Grid {
        rows: 96,
        columns_between: 3,
    },
];
/// Columns along the sections, where their spans are fewer.
const COLUMNS: usize = 96;
/// The heights contours are made at together.
const HEIGHTS_AT_ONCE: usize = 64;
/// The most points a wall is looked at on. A wall of more keeps the skin it has: 50 sections of
/// 440 corners, or 8 of 3000, are within it.
const MOST_POINTS: usize = 1 << 21;
/// What a contour must be wrong by to count, over its own size: above what sampling can invent.
const MARGIN: f64 = 1e-3;
/// What a wall must pass the first or last plane by to count, over the gap to the next plane.
const PAST: f64 = 1e-2;
/// What a fold must reach either side of an inner section's plane by to count, over the
/// narrower gap beside it: any such fold cuts the section itself, so only rounding is let off.
const FOLD: f64 = 1e-4;
/// The longest derivative at a section over that of a wall rising evenly: at 3 the height would
/// stand still between two such sections.
const MOST_ROUNDING: f64 = 2.4;

/// Sections on parallel planes, strictly in order.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stack<'a> {
    /// A point of the first section's plane.
    pub origin: Point3,
    /// The unit normal of the planes.
    pub unit: Vec3,
    /// The last plane's signed height along `unit` (not 0).
    pub last: f64,
    /// Each plane's height over `last`: 0 at the first section, 1 at the last.
    pub heights: &'a [f64],
}

type Flat = (f64, f64);
/// Samples of the wall across its sections: each point and its height.
type Column = Vec<(Flat, f64)>;

/// A sampled wall, with how high and how low its rows reach: its contours at a height are looked
/// for between the rows that can pass it, not through the whole wall for every height.
struct Samples {
    columns: Vec<Column>,
    /// The greatest height in each row and those before it.
    highest: Vec<f64>,
    /// The least height in each row and those after it.
    lowest: Vec<f64>,
}

impl Samples {
    fn new(columns: Vec<Column>) -> Self {
        let rows = columns.first().map_or(0, Vec::len);
        let mut highest = vec![f64::NEG_INFINITY; rows];
        let mut lowest = vec![f64::INFINITY; rows];
        for column in &columns {
            for ((_, height), (up, down)) in column.iter().zip(highest.iter_mut().zip(&mut lowest))
            {
                *up = up.max(*height);
                *down = down.min(*height);
            }
        }
        let mut most = f64::NEG_INFINITY;
        for up in &mut highest {
            most = most.max(*up);
            *up = most;
        }
        let mut least = f64::INFINITY;
        for down in lowest.iter_mut().rev() {
            least = least.min(*down);
            *down = least;
        }
        Self {
            columns,
            highest,
            lowest,
        }
    }

    /// The rows between which the wall can pass a height from `low` to `high`: all before them
    /// lie at `low` or below, all after them above `high`.
    fn rows_about(&self, low: f64, high: f64) -> Range<usize> {
        let first = self.highest.partition_point(|h| *h <= low);
        let after = self.lowest.partition_point(|h| *h <= high);
        first.saturating_sub(1)..after.saturating_add(1).min(self.lowest.len())
    }
}

/// Twice the signed area of the triangle `a`, `b`, `c`.
fn turn(a: Flat, b: Flat, c: Flat) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// The sides of a closed polygon.
fn sides(polygon: &[Flat]) -> impl Iterator<Item = (Flat, Flat)> + Clone + '_ {
    polygon
        .iter()
        .copied()
        .zip(polygon.iter().copied().cycle().skip(1))
}

fn cross((a, b): (Flat, Flat), (c, d): (Flat, Flat)) -> bool {
    turn(a, b, c) * turn(a, b, d) < 0.0 && turn(c, d, a) * turn(c, d, b) < 0.0
}

fn area(polygon: &[Flat]) -> f64 {
    let Some(&o) = polygon.first() else {
        return 0.0;
    };
    0.5 * sides(polygon).map(|(a, b)| turn(o, a, b)).sum::<f64>()
}

/// The width and height of a polygon's box.
fn extent(polygon: &[Flat]) -> Flat {
    let (mut lo, mut hi) = (
        (f64::INFINITY, f64::INFINITY),
        (f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for p in polygon {
        lo = (lo.0.min(p.0), lo.1.min(p.1));
        hi = (hi.0.max(p.0), hi.1.max(p.1));
    }
    (hi.0 - lo.0, hi.1 - lo.1)
}

/// Whether `p` is inside the polygon, and its distance from it.
fn place(polygon: &[Flat], p: Flat) -> (bool, f64) {
    let (mut inside, mut nearest) = (false, f64::INFINITY);
    for (a, b) in sides(polygon) {
        if (a.1 > p.1) != (b.1 > p.1) && (turn(a, b, p) > 0.0) == (b.1 > a.1) {
            inside = !inside;
        }
        let d = (b.0 - a.0, b.1 - a.1);
        let length = d.0 * d.0 + d.1 * d.1;
        let t = if length > 0.0 {
            (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        nearest = nearest.min(det::hypot(a.0 + t * d.0 - p.0, a.1 + t * d.1 - p.1));
    }
    (inside, nearest)
}

/// Whether the polygon crosses itself with more than [`MARGIN`] of its box on either side of the
/// crossing.
fn crosses_itself(polygon: &[Flat]) -> bool {
    // (all turns one way, once round: convex)
    let corners = sides(polygon).zip(polygon.iter().copied().cycle().skip(2));
    let (mut left, mut right) = (false, false);
    for ((a, b), c) in corners {
        let t = turn(a, b, c);
        left |= t > 0.0;
        right |= t < 0.0;
    }
    let turns_across = sides(polygon)
        .map(|(a, b)| b.1 > a.1)
        .zip(sides(polygon).skip(1).map(|(a, b)| b.1 > a.1))
        .filter(|(p, q)| p != q)
        .count();
    if !(left && right) && turns_across <= 2 {
        return false;
    }
    let (w, h) = extent(polygon);
    let least = MARGIN * w * h;
    let whole = area(polygon);
    // Each side with its place, in order of where it starts along the longer way: only the sides
    // that start before one ends can cross it.
    let span = |a: f64, b: f64| (a.min(b), a.max(b));
    let mut in_order: Vec<(usize, Flat, Flat, (Flat, Flat))> = sides(polygon)
        .enumerate()
        .map(|(i, (a, b))| {
            let (x, y) = (span(a.0, b.0), span(a.1, b.1));
            if w >= h {
                (i, x, y, (a, b))
            } else {
                (i, y, x, (a, b))
            }
        })
        .collect();
    in_order.sort_by(|p, q| p.1 .0.total_cmp(&q.1 .0));
    let mut rest = in_order.iter();
    while let Some(&(i, reach, across, one)) = rest.next() {
        for &(j, _, other_across, other) in rest.clone().take_while(|other| other.1 .0 <= reach.1) {
            if other_across.0 > across.1 || other_across.1 < across.0 || !cross(one, other) {
                continue;
            }
            let ((i, first), (j, second)) = if i < j {
                ((i, one), (j, other))
            } else {
                ((j, other), (i, one))
            };
            let (c, d) = second;
            let (p, q) = (turn(first.0, first.1, c), turn(first.0, first.1, d));
            let t = p / (p - q);
            let mut lobe = vec![(c.0 + t * (d.0 - c.0), c.1 + t * (d.1 - c.1))];
            lobe.extend(polygon.iter().skip(i + 1).take(j - i));
            let one = area(&lobe);
            if one.abs() > least && (whole - one).abs() > least {
                return true;
            }
        }
    }
    false
}

/// Whether two contours at one height run through each other by more than `least`.
fn run_through(a: &[Flat], b: &[Flat], least: f64) -> bool {
    if !sides(a).any(|s| sides(b).any(|t| cross(s, t))) {
        return false;
    }
    let both_sides = |a: &[Flat], b: &[Flat]| {
        let (mut within, mut without) = (false, false);
        for &p in a {
            let (inside, far) = place(b, p);
            if far > least {
                within |= inside;
                without |= !inside;
            }
        }
        within && without
    };
    both_sides(a, b) || both_sides(b, a)
}

/// Whether the contours at one height bound no solid: one crosses itself or another, or goes
/// round the inside the wrong way. Each comes with whether the wall rises through it.
/// `outward` is the sign of a section's own area.
fn contours_are_wrong(contours: &[(Vec<Flat>, bool)], outward: f64) -> bool {
    if contours.iter().any(|(c, _)| crosses_itself(c)) {
        return true;
    }
    let least = |c: &[Flat]| {
        let (w, h) = extent(c);
        MARGIN * det::hypot(w, h)
    };
    for (i, (a, _)) in contours.iter().enumerate() {
        for (b, _) in contours.iter().skip(i + 1) {
            if run_through(a, b, least(a).max(least(b))) {
                return true;
            }
        }
    }
    // The solid lies once inside what goes round it once, and nowhere else.
    let sense = |c: &[Flat], rises: bool| -> Option<i32> {
        let (w, h) = extent(c);
        let a = area(c) * outward;
        (a.abs() > MARGIN * w * h).then_some(if (a > 0.0) == rises { 1 } else { -1 })
    };
    contours.iter().enumerate().any(|(i, (c, rises))| {
        let (Some(own), Some(&p)) = (sense(c, *rises), c.first()) else {
            return false;
        };
        let mut round = 0;
        for (j, (other, up)) in contours.iter().enumerate() {
            if i == j {
                continue;
            }
            let (inside, far) = place(other, p);
            if far <= least(other) {
                return false;
            }
            if inside {
                let Some(s) = sense(other, *up) else {
                    return false;
                };
                round += s;
            }
        }
        !(0..=1).contains(&round) || !(0..=1).contains(&(round + own))
    })
}

/// The first control point that counts at `u` and the basis functions from it on.
fn basis_at(knots: &[f64], degree: usize, u: f64) -> Result<(usize, Vec<f64>)> {
    let last = knots.len().saturating_sub(degree + 2);
    let (start, end) = (knots.get(degree), knots.get(last + 1));
    if start.is_some_and(|s| u <= *s) {
        return Ok((0, vec![1.0]));
    }
    if end.is_some_and(|e| u >= *e) {
        return Ok((last, vec![1.0]));
    }
    let basis = basis_eval(&KnotVector::from_slice(knots)?, degree, u, Side::Right)?;
    Ok((basis.span.saturating_sub(degree), basis.values))
}

fn combined(points: &[CPoint], from: usize, basis: &[f64]) -> CPoint {
    points
        .iter()
        .skip(from)
        .zip(basis)
        .fold(CPoint::new(0.0, 0.0, 0.0, 0.0), |sum, (p, b)| {
            let w = if p.w == NOW { 1.0 } else { p.w };
            CPoint::new(
                sum.x + p.x * b,
                sum.y + p.y * b,
                sum.z + p.z * b,
                sum.w + w * b,
            )
        })
}

/// The distinct knots of the domain with `between` more parameters in every span.
fn stations(knots: &[f64], degree: usize, between: usize) -> Vec<f64> {
    let domain = knots
        .get(degree..knots.len().saturating_sub(degree))
        .unwrap_or(&[]);
    let mut at: Vec<f64> = domain.first().copied().into_iter().collect();
    for (a, b) in domain.iter().zip(domain.iter().skip(1)) {
        if b > a {
            at.extend((1..=between).map(|i| a + (b - a) * i as f64 / (between + 1) as f64));
            at.push(*b);
        }
    }
    at
}

/// The wall sampled on a grid, column by column (a column runs across the sections): each point
/// in the planes' own coordinates and its height over the last plane's. Every span along the
/// sections has a column at both ends: a contour without one of a section's corners can cross
/// itself where the wall does not. `None` where that takes more than [`MOST_POINTS`].
fn columns_of(
    k: &Kernel,
    surface: &BSplineSurface,
    stack: &Stack<'_>,
    grid: Grid,
) -> Result<Option<Samples>> {
    let (_, _, points) = surface.control_points()?;
    let Some(net) = surface.gw_nurb() else {
        return Err(SolidError::invalid_input(OP, "a skin without its net"));
    };
    let (across, along) = net.knot_vectors()?;
    let (across, along) = (across.knots().to_vec(), along.knots().to_vec());
    let across_at = stations(&across, net.p(), grid.rows.saturating_sub(1));
    let spans = stations(&along, net.q(), 0).len().saturating_sub(1).max(1);
    // (straight between two of them where the sections are polygons)
    let between = if net.q() == 1 {
        0
    } else {
        COLUMNS
            .checked_div(spans)
            .map_or(0, |each| each.saturating_sub(1))
            .min(7)
            .max(grid.columns_between)
    };
    let columns = spans.saturating_mul(between.saturating_add(1));
    if columns.saturating_mul(across_at.len()) > MOST_POINTS {
        return Ok(None);
    }
    let mut along_at = stations(&along, net.q(), between);
    // (the wall is closed: its last column is its first)
    along_at.pop();
    let along_basis = along_at
        .into_iter()
        .map(|v| basis_at(&along, net.q(), v))
        .collect::<Result<Vec<_>>>()?;

    let x = if stack.unit.x.abs() < 0.6 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let x = (x - stack.unit * stack.unit.dot(x)).unitize()?;
    let y = stack.unit.cross(x);
    let mut columns: Vec<Column> = vec![Vec::new(); along_basis.len()];
    let count = net.m() + 1;
    let mut lines: Vec<Vec<CPoint>> = vec![Vec::new(); net.n() + 1];
    for (i, p) in points.iter().enumerate() {
        if let Some(line) = i.checked_div(count).and_then(|i| lines.get_mut(i)) {
            line.push(*p);
        }
    }
    for u in across_at {
        k.check_cancelled(OP)?;
        let (from, basis) = basis_at(&across, net.p(), u)?;
        let row: Vec<CPoint> = (0..count)
            .map(|j| {
                let line: Vec<CPoint> = lines
                    .iter()
                    .skip(from)
                    .take(basis.len())
                    .filter_map(|line| line.get(j).copied())
                    .collect();
                combined(&line, 0, &basis)
            })
            .collect();
        for (column, (from, basis)) in columns.iter_mut().zip(&along_basis) {
            let d = to_euclid(combined(&row, *from, basis)) - stack.origin;
            column.push(((x.dot(d), y.dot(d)), stack.unit.dot(d) / stack.last));
        }
    }
    Ok(Some(Samples::new(columns)))
}

/// Whether the wall shrinks to a point and opens again on the far side of it between two
/// neighbouring rows of samples: about their own middles, the rows' points lie opposite each
/// other.
fn pinches(columns: &[Column]) -> bool {
    let rows = columns.first().map_or(0, Vec::len);
    let centred = |i: usize| -> Vec<Flat> {
        let row: Vec<Flat> = columns
            .iter()
            .filter_map(|c| c.get(i))
            .map(|p| p.0)
            .collect();
        let n = row.len() as f64;
        let sum = row.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
        row.iter()
            .map(|p| (p.0 - sum.0 / n, p.1 - sum.1 / n))
            .collect()
    };
    let mut before = centred(0);
    (1..rows).any(|i| {
        let row = centred(i);
        let along: f64 = row
            .iter()
            .zip(&before)
            .map(|(p, q)| p.0 * q.0 + p.1 * q.1)
            .sum();
        before = row;
        along < 0.0
    })
}

/// The contours at one height, in order across the sections, each with whether the wall rises
/// through it; `None` where some columns pass that height more often than others.
type Contours = Option<Vec<(Vec<Flat>, bool)>>;

/// The wall's contours at each of `heights`.
fn contours_at_each(wall: &Samples, heights: &[f64]) -> Vec<Contours> {
    let mut found: Vec<Contours> = vec![Some(Vec::new()); heights.len()];
    // The heights in order, each with its place in `heights`.
    let mut order: Vec<(f64, usize)> = heights.iter().copied().zip(0..).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (Some((low, _)), Some((high, _))) = (order.first(), order.last()) else {
        return found;
    };
    let rows = wall.rows_about(*low, *high);
    for (i, column) in wall.columns.iter().enumerate() {
        let column = column.get(rows.clone()).unwrap_or(&[]);
        let mut counts = vec![0_usize; heights.len()];
        for (&(p, a), &(q, b)) in column.iter().zip(column.iter().skip(1)) {
            // (from the lower end, not itself crossed, to the upper, crossed)
            let first = order.partition_point(|(h, _)| *h < a.min(b));
            for &(height, at) in order.iter().skip(first).take_while(|(h, _)| *h < a.max(b)) {
                let (Some(slot), Some(count)) = (found.get_mut(at), counts.get_mut(at)) else {
                    continue;
                };
                let t = (height - a) / (b - a);
                let point = (p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1));
                if let Some(contours) = slot {
                    if i == 0 {
                        contours.push((vec![point], b > a));
                    } else if let Some((contour, _)) = contours.get_mut(*count) {
                        contour.push(point);
                    } else {
                        *slot = None;
                    }
                }
                *count += 1;
            }
        }
        for (slot, count) in found.iter_mut().zip(counts) {
            if slot.as_ref().is_some_and(|c| c.len() != count) {
                *slot = None;
            }
        }
    }
    found
}

/// Whether the closed wall `surface` (its sections U isoparameters) through the sections of
/// `stack` is shown to be no wall of a solid through them: it passes the first or last plane by
/// more than [`PAST`] of the gap beside it, folds through another section's plane ([`FOLD`]),
/// shrinks to a point between sections, or its contour at some height crosses itself or bounds
/// an inside turned out ([`MARGIN`]). `false` proves nothing: a wall of more than
/// [`MOST_POINTS`] is not looked at.
pub(crate) fn stack_skin_is_wrong(
    k: &Kernel,
    surface: &BSplineSurface,
    stack: &Stack<'_>,
) -> Result<bool> {
    for grid in GRIDS {
        if !is_wrong_on(k, surface, stack, grid)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// [`stack_skin_is_wrong`] on one grid.
fn is_wrong_on(
    k: &Kernel,
    surface: &BSplineSurface,
    stack: &Stack<'_>,
    grid: Grid,
) -> Result<bool> {
    let Some(wall) = columns_of(k, surface, stack, grid)? else {
        return Ok(false);
    };
    let columns = &wall.columns;
    let heights = || columns.iter().flatten().map(|(_, h)| *h);
    if columns.len() < 3 || !heights().all(f64::is_finite) {
        return Ok(false);
    }
    if pinches(columns) {
        return Ok(true);
    }
    let gaps: Vec<f64> = stack
        .heights
        .iter()
        .zip(stack.heights.iter().skip(1))
        .map(|(a, b)| b - a)
        .collect();
    let (Some(first), Some(last)) = (gaps.first(), gaps.last()) else {
        return Ok(false);
    };
    if heights().any(|h| h < -PAST * first || h > 1.0 + PAST * last) {
        return Ok(true);
    }
    for ((below, above), at) in gaps
        .iter()
        .zip(gaps.iter().skip(1))
        .zip(stack.heights.iter().skip(1))
    {
        k.check_cancelled(OP)?;
        let margin = FOLD * below.min(*above);
        let folds = |h: f64| {
            contours_at_each(&wall, &[h])
                .into_iter()
                .flatten()
                .any(|c| c.len() > 1)
        };
        if folds(at - margin) && folds(at + margin) {
            return Ok(true);
        }
    }
    let ends: Vec<f64> = [0, columns.first().map_or(0, |c| c.len().saturating_sub(1))]
        .into_iter()
        .map(|i| {
            let end: Vec<Flat> = columns
                .iter()
                .filter_map(|c| c.get(i))
                .map(|p| p.0)
                .collect();
            area(&end)
        })
        .collect();
    let outward = ends.first().map_or(0.0, |a| a.signum());
    if ends.iter().any(|a| a * outward <= 0.0) {
        return Ok(false);
    }
    let Some(line) = columns.first() else {
        return Ok(false);
    };
    let middles: Vec<f64> = line
        .iter()
        .zip(line.iter().skip(1))
        .map(|(a, b)| a.1.midpoint(b.1))
        .collect();
    for some in at_once(&middles) {
        k.check_cancelled(OP)?;
        for contours in contours_at_each(&wall, some).into_iter().flatten() {
            if contours_are_wrong(&contours, outward) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `heights`, [`HEIGHTS_AT_ONCE`] at a time, so that the contours of a tall stack are never all
/// held at once.
fn at_once(heights: &[f64]) -> impl Iterator<Item = &[f64]> {
    let mut rest = heights;
    std::iter::from_fn(move || {
        let (some, after) = rest
            .split_at_checked(HEIGHTS_AT_ONCE)
            .unwrap_or((rest, &[]));
        rest = after;
        (!some.is_empty()).then_some(some)
    })
}

/// Whether two of the walls `surfaces` through the sections of one `stack` (a hollow loft's outer
/// and inner ones) are shown to run through each other between the sections, by more than
/// [`MARGIN`] of their size: their contours at one height cross, or the one that is inside the
/// other at one height is not at another (a round bore comes out of its round block all at once,
/// and no contour of the one crosses one of the other). `false` proves nothing, as [`stack_skin_is_wrong`]'s.
pub(crate) fn stack_skins_cross(
    k: &Kernel,
    surfaces: &[&BSplineSurface],
    stack: &Stack<'_>,
) -> Result<bool> {
    if surfaces.len() < 2 {
        return Ok(false);
    }
    for grid in GRIDS {
        if !cross_on(k, surfaces, stack, grid)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// How one contour lies to another that it does not cross.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nesting {
    Within,
    Around,
    Beside,
}

/// How `a` lies to `b`; `None` where they are nowhere farther than `least` apart.
fn nesting(a: &[Flat], b: &[Flat], least: f64) -> Option<Nesting> {
    // (they do not cross: any point clear of the other tells)
    let clear = |a: &[Flat], b: &[Flat]| {
        a.iter()
            .map(|p| place(b, *p))
            .find(|(_, far)| *far > least)
            .map(|(inside, _)| inside)
    };
    if clear(a, b)? {
        return Some(Nesting::Within);
    }
    clear(b, a).map(|inside| {
        if inside {
            Nesting::Around
        } else {
            Nesting::Beside
        }
    })
}

/// [`stack_skins_cross`] on one grid.
fn cross_on(
    k: &Kernel,
    surfaces: &[&BSplineSurface],
    stack: &Stack<'_>,
    grid: Grid,
) -> Result<bool> {
    let mut walls: Vec<Samples> = Vec::new();
    for surface in surfaces {
        let Some(wall) = columns_of(k, surface, stack, grid)? else {
            return Ok(false);
        };
        if !wall.columns.iter().flatten().all(|(_, h)| h.is_finite()) {
            return Ok(false);
        }
        walls.push(wall);
    }
    let Some(line) = walls.first().and_then(|w| w.columns.first()) else {
        return Ok(false);
    };
    let middles: Vec<f64> = line
        .iter()
        .zip(line.iter().skip(1))
        .map(|(a, b)| a.1.midpoint(b.1))
        .collect();
    let least = |c: &[Flat]| {
        let (w, h) = extent(c);
        MARGIN * det::hypot(w, h)
    };
    // How each two walls lie to each other at the first height that shows it.
    let mut nested: Vec<((usize, usize), Nesting)> = Vec::new();
    for some in at_once(&middles) {
        // Each wall's contours at these heights.
        let mut each: Vec<Vec<Contours>> = Vec::new();
        for wall in &walls {
            k.check_cancelled(OP)?;
            each.push(contours_at_each(wall, some));
        }
        for (i, one) in each.iter().enumerate() {
            for (j, other) in each.iter().enumerate().skip(i + 1) {
                for (a, b) in one.iter().zip(other) {
                    let (Some(a), Some(b)) = (a, b) else {
                        continue;
                    };
                    if a.iter().any(|(a, _)| {
                        b.iter()
                            .any(|(b, _)| run_through(a, b, least(a).max(least(b))))
                    }) {
                        return Ok(true);
                    }
                    // (a wall that folds back has several contours at a height, and is wrong itself)
                    let ([(a, _)], [(b, _)]) = (a.as_slice(), b.as_slice()) else {
                        continue;
                    };
                    let Some(now) = nesting(a, b, least(a).max(least(b))) else {
                        continue;
                    };
                    match nested.iter().find(|(pair, _)| *pair == (i, j)) {
                        Some((_, before)) if *before != now => return Ok(true),
                        Some(_) => {}
                        None => nested.push(((i, j), now)),
                    }
                }
            }
        }
    }
    Ok(false)
}

/// The harmonic mean of two steps of one sign, 0 where they differ in sign.
fn eased(a: f64, b: f64) -> f64 {
    if a * b > 0.0 {
        2.0 * a * b / (a + b)
    } else {
        0.0
    }
}

/// A layer's skin and where each section's knots went in it.
pub(crate) type MappedSkin = (BSplineSurface, Option<Vec<Option<KnotMap>>>);

/// Sections made compatible for [`skinned_surfaces_through_stack`]: one wall of the loft.
struct Layer {
    /// The parameter of each section, and the gaps between them.
    ts: Vec<f64>,
    gaps: Vec<f64>,
    /// Along the sections.
    degree: usize,
    knots: Vec<f64>,
    rational: bool,
    /// Every section's control points and weights.
    rows: Vec<Vec<(Vec3, f64)>>,
    /// The steps between sections over their gaps.
    steps: Vec<Vec<(Vec3, f64)>>,
    maps: Option<Vec<Option<KnotMap>>>,
}

/// The part of `d` within the planes of `stack`.
fn within_plane(stack: &Stack<'_>, d: Vec3) -> Vec3 {
    d - stack.unit * stack.unit.dot(d)
}

/// How far the points of a section go on in the direction they came from, given each point's steps
/// `before` and `after` it: 1 where every point does, 0 where one turns square or back, and in
/// between one less the largest `|a| |b| - a . b` of a point over the largest `|a| |b|`. (A point that
/// stands still on one side does not count: a steady taper with one upright wall stays straight.)
fn agreement<'a>(
    stack: &Stack<'_>,
    steps: impl Iterator<Item = (&'a (Vec3, f64), &'a (Vec3, f64))>,
) -> f64 {
    let (mut most, mut turned) = (0.0_f64, 0.0_f64);
    for ((a, _), (b, _)) in steps {
        let (a, b) = (within_plane(stack, *a), within_plane(stack, *b));
        let both = a.length() * b.length();
        most = most.max(both);
        turned = turned.max(both - a.dot(b));
    }
    if most > 0.0 {
        (1.0 - turned / most).max(0.0)
    } else {
        1.0
    }
}

/// How far a whole section moves within its plane: its farthest control point.
fn sideways(stack: &Stack<'_>, d: &[(Vec3, f64)]) -> f64 {
    d.iter()
        .map(|(d, _)| within_plane(stack, *d).length())
        .fold(0.0, f64::max)
}

/// The skins through the closed sections of `stack`, one for each of `layers` (the outer wall's
/// sections, and those of each inner one), spaced by their planes' distances (this module's
/// documentation): U-cubics with every inner section's parameter a double knot. All the walls
/// lean and are spaced alike, by the farthest any of them moves: a slice of the loft is then one
/// mix of its whole sections, so a bore that is a smaller copy of its block stays inside it.
/// `ease` from 1 down to 0 scales the wall's lean at the sections; at 0 it meets every
/// section square to its plane. With `between` it leans less at an inner section whose points
/// turn off there ([`agreement`]), all walls by the one that turns most. The maps say where each section's knots went, as
/// `skinned_surface_with_chord_ends` gives them.
///
/// # Errors
///
/// `InvalidInput` for other heights than one per section, in order, and those of making the
/// sections compatible and of the surface.
pub(crate) fn skinned_surfaces_through_stack(
    layers: &[Vec<BSplineCurve>],
    stack: &Stack<'_>,
    ease: f64,
    between: bool,
    want_maps: bool,
) -> Result<Vec<MappedSkin>> {
    let layers = layers
        .iter()
        .map(|sections| layer_of(sections, stack, want_maps))
        .collect::<Result<Vec<_>>>()?;
    let mut moves = vec![0.0_f64; stack.heights.len().saturating_sub(1)];
    for layer in &layers {
        for (most, step) in moves.iter_mut().zip(&layer.steps) {
            *most = most.max(sideways(stack, step));
        }
    }
    // How each inner section's derivative leans over the steps on either side, and by how much
    // it is the longer.
    let shares: Vec<f64> = moves
        .iter()
        .zip(moves.iter().skip(1))
        .map(|(g, h)| if g + h > 0.0 { h / (g + h) } else { 0.5 })
        .collect();
    let mut inner: Vec<Vec<Vec<(Vec3, f64)>>> = layers
        .iter()
        .map(|layer| inner_slopes(&layer.steps, &shares))
        .collect();
    if between {
        for i in 0..shares.len() {
            let agreed = agreement(
                stack,
                layers
                    .iter()
                    .filter_map(|l| l.steps.get(i).zip(l.steps.get(i + 1)))
                    .flat_map(|(before, after)| before.iter().zip(after)),
            );
            for slope in inner.iter_mut().filter_map(|slopes| slopes.get_mut(i)) {
                for (d, _) in slope {
                    *d = *d - within_plane(stack, *d) * (1.0 - agreed);
                }
            }
        }
    }
    let longer: Vec<f64> = moves
        .iter()
        .zip(moves.iter().skip(1))
        .enumerate()
        .map(|(i, (g, h))| {
            // Where the wall runs far sideways in a small gap and turns back at the section, it
            // turns on a radius of the derivative squared over that run: a longer one rounds the
            // rim. Up to 3 times a step's own derivative, a cubic between two values stays
            // between them.
            let steep = (g.max(*h) / stack.last.abs()).sqrt();
            let slope = inner
                .iter()
                .filter_map(|slopes| slopes.get(i))
                .map(|slope| sideways(stack, slope))
                .fold(0.0, f64::max);
            let lean = ease * slope / g.min(*h);
            let most = if lean > 0.0 { 3.0 / lean } else { 3.0 };
            let by = steep.min(most).min(MOST_ROUNDING);
            if by > 1.0 {
                by
            } else {
                1.0
            }
        })
        .collect();
    layers
        .into_iter()
        .zip(&inner)
        .map(|(layer, inner)| skin_of(layer, inner, &longer, stack, ease))
        .collect()
}

/// The sections of one wall, made compatible.
fn layer_of(cross_sections: &[BSplineCurve], stack: &Stack<'_>, want_maps: bool) -> Result<Layer> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let mut curves: Vec<Curve> = cross_sections
        .iter()
        .map(create_nlib_curve)
        .collect::<Result<_>>()?;
    let mut maps: Option<Vec<Option<KnotMap>>> = want_maps.then(|| {
        curves
            .iter()
            .map(|c| Some(KnotMap::identity(c.knots())))
            .collect()
    });
    let ts = prepared(
        &mut curves,
        Some(stack.heights),
        maps.as_deref_mut(),
        &mut Vec::new(),
        true,
        false,
    )?;
    let gaps: Vec<f64> = ts
        .iter()
        .zip(ts.iter().skip(1))
        .map(|(a, b)| b - a)
        .collect();
    // (a surface spreads knots closer than this apart, which its net then does not fit)
    if gaps.is_empty()
        || !gaps
            .iter()
            .all(|g| *g > 2.0 * EFF_ZERO_PARAM && g.is_finite())
    {
        return Err(bad("sections of a stack in order"));
    }
    let first = curves.first().ok_or_else(|| bad("an end section"))?;
    let (count, degree, knots) = (first.cpts().len(), first.degree(), first.knots().to_vec());
    if curves.iter().any(|c| c.cpts().len() != count) {
        return Err(bad("the sections are not compatible"));
    }
    let rational = first.is_rational();
    // Every section's control points and weights, and the steps between sections over their gaps.
    let rows: Vec<Vec<(Vec3, f64)>> = curves
        .iter()
        .map(|c| {
            c.cpts()
                .iter()
                .map(|p| (to_euclid(*p), if p.w == NOW { 1.0 } else { p.w }))
                .collect()
        })
        .collect();
    let steps: Vec<Vec<(Vec3, f64)>> = rows
        .iter()
        .zip(rows.iter().skip(1))
        .zip(&gaps)
        .map(|((a, b), gap)| {
            a.iter()
                .zip(b)
                .map(|((p, v), (q, w))| ((*q - *p) * (1.0 / gap), (w - v) / gap))
                .collect()
        })
        .collect();
    Ok(Layer {
        ts,
        gaps,
        degree,
        knots,
        rational,
        rows,
        steps,
        maps,
    })
}

/// The derivatives at the inner sections, `shares` of the step before each and the rest of the
/// one after.
fn inner_slopes(steps: &[Vec<(Vec3, f64)>], shares: &[f64]) -> Vec<Vec<(Vec3, f64)>> {
    steps
        .iter()
        .zip(steps.iter().skip(1))
        .zip(shares)
        .map(|((before, after), share)| {
            before
                .iter()
                .zip(after)
                .map(|((d, v), (e, w))| (*d * *share + *e * (1.0 - share), eased(*v, *w)))
                .collect()
        })
        .collect()
}

/// The skin of one wall: `inner` its derivatives at the inner sections, each taken `longer`
/// times as long.
fn skin_of(
    layer: Layer,
    inner: &[Vec<(Vec3, f64)>],
    longer: &[f64],
    stack: &Stack<'_>,
    ease: f64,
) -> Result<MappedSkin> {
    let Layer {
        ts,
        gaps,
        degree,
        knots,
        rational,
        rows,
        steps,
        maps,
    } = layer;
    let up = stack.unit * stack.last;
    // An end's derivative: its piece bends one way, from the inner section's on.
    let end = |step: Option<&Vec<(Vec3, f64)>>, next: Option<&Vec<(Vec3, f64)>>| {
        let step = step.map_or(&[][..], Vec::as_slice);
        let next = next.map_or(step, Vec::as_slice);
        step.iter()
            .zip(next)
            .map(|((d, v), (e, w))| (*d * 1.5 - *e * 0.5, v * 1.5 - w * 0.5))
            .collect::<Vec<_>>()
    };
    // The derivatives leaning `ease` as much, `by` times as long.
    let leaning = |slope: &[(Vec3, f64)], by: f64| -> Vec<(Vec3, f64)> {
        slope
            .iter()
            .map(|(d, v)| ((up + (*d - up) * ease) * by, *v))
            .collect()
    };
    let mut slopes = vec![leaning(&end(steps.first(), inner.first()), 1.0)];
    for (slope, by) in inner.iter().zip(longer) {
        slopes.push(leaning(slope, *by));
    }
    slopes.push(leaning(&end(steps.last(), inner.last()), 1.0));

    let made = |p: Vec3, w: f64| {
        if rational {
            CPoint::weighted(p, w)
        } else {
            let mut c = CPoint::from_point(p);
            c.w = NOW;
            c
        }
    };
    let mut net: Vec<Vec<CPoint>> = Vec::new();
    for (i, (row, slope)) in rows.iter().zip(&slopes).enumerate() {
        // The control row a third of the way into the gap on one side (`toward` its sign).
        let beside = |gap: f64, toward: f64| -> Vec<CPoint> {
            let t = toward * gap / 3.0;
            row.iter()
                .zip(slope)
                .map(|((p, w), (d, v))| {
                    // (w p)' = w' p + w p' over the weight there
                    let weight = w + v * t;
                    made(*p + *d * (w * t / weight), weight)
                })
                .collect()
        };
        let own = || row.iter().map(|(p, w)| made(*p, *w)).collect::<Vec<_>>();
        match i.checked_sub(1).and_then(|j| gaps.get(j)) {
            Some(gap) => net.push(beside(*gap, -1.0)),
            None => net.push(own()),
        }
        match gaps.get(i) {
            Some(gap) => net.push(beside(*gap, 1.0)),
            None => net.push(own()),
        }
    }
    let (t0, t1) = (
        ts.first().copied().unwrap_or(0.0),
        ts.last().copied().unwrap_or(1.0),
    );
    let mut across = vec![t0; 4];
    for t in ts.iter().skip(1).take(gaps.len() - 1) {
        across.extend([*t, *t]);
    }
    across.extend([t1; 4]);
    let skin = Surface::new(net, 3, degree, across, knots)?;
    skin.weights_are_valid()?;
    // (on its own knots: moved apart, two close ones along the sections would leave the end
    // sections' edges off the caps')
    Ok((BSplineSurface::keeping_knots(&skin), maps))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::KernelOptions;

    /// The closed square of half side `half` about `(x, 0)` at height `z`.
    fn square(x: f64, half: f64, z: f64) -> BSplineCurve {
        let corners = [
            (-1.0, -1.0),
            (1.0, -1.0),
            (1.0, 1.0),
            (-1.0, 1.0),
            (-1.0, -1.0),
        ];
        let points = corners
            .iter()
            .map(|(a, b)| CPoint::new(x + a * half, b * half, z, NOW))
            .collect();
        let knots = vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0];
        BSplineCurve::from_gw_nurb(3, &Curve::new(points, 1, knots).unwrap())
    }

    /// The walls of a block of half side 10 on the planes z = 0, 5 and 10, and of a bore of half
    /// side 4 whose middle lies at `x` on the middle plane: past 6 the bore runs out through the
    /// block's side there, though each wall alone is a wall of a solid.
    fn cross(x: f64) -> [bool; 3] {
        let k = Kernel::new(&KernelOptions::default());
        let stack = Stack {
            origin: Point3::new(0.0, 0.0, 0.0),
            unit: Vec3::new(0.0, 0.0, 1.0),
            last: 10.0,
            heights: &[0.0, 0.5, 1.0],
        };
        let block = [0.0, 5.0, 10.0].map(|z| square(0.0, 10.0, z)).to_vec();
        let bore = vec![
            square(0.0, 4.0, 0.0),
            square(x, 4.0, 5.0),
            square(0.0, 4.0, 10.0),
        ];
        let skins =
            skinned_surfaces_through_stack(&[block, bore], &stack, 1.0, false, false).unwrap();
        let walls: Vec<&BSplineSurface> = skins.iter().map(|(s, _)| s).collect();
        let [a, b] = walls.as_slice() else {
            panic!("two walls");
        };
        [
            stack_skin_is_wrong(&k, a, &stack).unwrap(),
            stack_skin_is_wrong(&k, b, &stack).unwrap(),
            stack_skins_cross(&k, &walls, &stack).unwrap(),
        ]
    }

    /// The contours at one height, looked for between the rows that can pass it, are those found
    /// with all heights looked for at once, which takes every row: on a wall of sixty rows that
    /// rises evenly, and on one that falls after most rows and passes a height three times.
    #[test]
    fn contours_at_one_height_are_those_of_the_whole_wall_from_few_rows() {
        let wall = |shuffle: usize| {
            let sample = |i: usize, j: usize| {
                let height = i as f64 + 2.5 * ((i * 7 + j * 5) % shuffle) as f64;
                ((i as f64 * 0.3, j as f64), height)
            };
            Samples::new(
                (0..5)
                    .map(|j| (0..60).map(|i| sample(i, j)).collect())
                    .collect(),
            )
        };
        let heights: Vec<f64> = (0..250).map(|i| f64::from(i) * 0.25).collect();
        for (shuffle, most, passes) in [(1, 2, 1), (4, 10, 3)] {
            let wall = wall(shuffle);
            let together = contours_at_each(&wall, &heights);
            assert!(together.iter().flatten().any(|c| c.len() == passes));
            for (height, at_once) in heights.iter().zip(&together) {
                let alone = contours_at_each(&wall, &[*height]);
                assert_eq!(alone.first(), Some(at_once), "{height}");
                let rows = wall.rows_about(*height, *height);
                assert!(rows.len() <= most, "{height}: {rows:?}");
            }
        }
    }

    #[test]
    fn a_bore_that_runs_out_of_its_block_between_two_sections_crosses_it() {
        assert_eq!(cross(5.0), [false, false, false]);
        assert_eq!(cross(8.0), [false, false, true]);
    }

    /// A bore about its block's own middle comes out through all of its sides at once, so no
    /// contour of the one crosses one of the other: the wall between them, thin at two sections
    /// and thinning fast towards the first, thins on past nothing where the walls lean.
    #[test]
    fn a_bore_that_comes_out_of_its_block_on_every_side_crosses_it() {
        let k = Kernel::new(&KernelOptions::default());
        let stack = Stack {
            origin: Point3::new(0.0, 0.0, 0.0),
            unit: Vec3::new(0.0, 0.0, 1.0),
            last: 17.0,
            heights: &[0.0, 2.3 / 17.0, 15.7 / 17.0, 1.0],
        };
        let sections = |half: [f64; 4]| -> Vec<BSplineCurve> {
            [(0.0, 0.0), (37.5, 2.3), (5.5, 15.7), (35.0, 17.0)]
                .iter()
                .zip(half)
                .map(|((x, z), half)| square(*x, half, *z))
                .collect()
        };
        let layers = [
            sections([6.8, 9.6, 11.3, 11.0]),
            sections([4.0, 9.2, 10.85, 10.55]),
        ];
        for (ease, crossing) in [(1.0, true), (0.0, false)] {
            let skins =
                skinned_surfaces_through_stack(&layers, &stack, ease, false, false).unwrap();
            let walls: Vec<&BSplineSurface> = skins.iter().map(|(s, _)| s).collect();
            assert_eq!(
                stack_skins_cross(&k, &walls, &stack).unwrap(),
                crossing,
                "{ease}"
            );
        }
    }
}
