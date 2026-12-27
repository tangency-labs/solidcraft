//! Not upstream: whether the wall of a closed skin ([`crate::sweep::skin_closed`]) runs through
//! itself (tangency-labs/solidcraft#34056).
//!
//! [`crate::sweep::skin_through_stack`] looks at an open skin on contours at heights between its
//! first and last planes. A ring turns, so its sections have no common height, and a sound ring can
//! pass one plane more than once. What tells here is how often the closed wall winds round a
//! point: a wall that does not cross itself winds once, one way, round everything inside it and not
//! at all round the rest. Where two pieces of a closed wall cross, the four regions beside the
//! crossing are wound round `k`, `k + 1`, `k + 1` and `k + 2` times. So a wall crosses itself where
//! two of its winding numbers differ by more than one, wherever they are found.
//!
//! A section drawn across itself (a limaçon's inner loop) is wound so by its own outline, and a wall
//! through such sections is as they are: its numbers may differ by as much as theirs do.
//!
//! The wall is sampled, and cut by a plane between each two neighbouring rows of samples, square
//! to the section there. Lines in that plane, through the section and on past it, meet all of the wall,
//! and the winding number along each is the sum of the crossings so far. Three things show no
//! two such numbers and are asked for beside: a wall that lies on itself, which encloses nothing
//! there; one that comes to a point all along, as where all sections reach across the ring's own
//! axis; and one that shrinks to a point and opens again on the far side of it.

use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::srf_basic::Surface;
use crate::sweep::skin_through_stack::{
    points_on, stations, Flat, Grid, COLUMNS, GRIDS, MARGIN, MOST_POINTS,
};

const OP: &str = "sweep::ring_walls::ring_walls";

/// The lines sent each way through a section, at most, and about as many where it has few points.
const LINES: usize = 32;
/// The least two neighbouring levels of a section's points lie apart, over its size, for a line
/// to be sent between them.
const LEVELS_APART: f64 = 1e-6;

/// A point in the coordinates of a plane, and its height over it.
type Placed = (Flat, f64);
/// A directed piece of the cut of the wall: the inside of a wall that faces out is on one side.
type Piece = (Flat, Flat);

/// Each of `items` with the one after it, the last with the first.
fn round<T>(items: &[T]) -> impl Iterator<Item = (&T, &T)> + Clone {
    items.iter().zip(items.iter().cycle().skip(1))
}

/// What is found of the wall of a closed skin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RingWalls {
    /// Not shown to run through itself. That proves nothing: the wall is sampled, and one through
    /// open sections encloses nothing and is not looked at.
    NotWrong,
    /// Shown to run through itself or to lie on itself.
    Wrong,
    /// It seems to on the coarser grid, and the finer one would take more than [`MOST_POINTS`].
    Unconfirmed,
    /// The coarser grid would already take more than [`MOST_POINTS`].
    Unchecked,
}

/// A closed wall sampled: rows along the sections, columns across them, each closed (its last point
/// is followed by its first).
struct Ring {
    rows: Vec<Vec<Point3>>,
    /// The rows from each section to the next.
    step: usize,
    /// The columns from each corner of the sections to the next.
    side: usize,
}

impl Ring {
    /// `None` where the grid takes more than [`MOST_POINTS`].
    fn of(k: &Kernel, surface: &BSplineSurface, grid: Grid) -> Result<Option<Self>> {
        let net = net_of(surface)?;
        let (across, along) = net.knot_vectors()?;
        let across_at = stations(across.knots(), net.p(), grid.rows.saturating_sub(1));
        let sides = stations(along.knots(), net.q(), 0).len().saturating_sub(1);
        let wanted = COLUMNS
            .checked_div(sides)
            .map_or(1, |each| each.max(1))
            .saturating_mul(grid.columns_between.saturating_add(1));
        // (a side of a polygon is straight between its corners: columns inside it only make the
        // wall's twist finer, and are left out where they do not fit)
        let side = if net.q() == 1 {
            MOST_POINTS
                .checked_div(sides.saturating_mul(across_at.len()))
                .map_or(1, |most| most.min(wanted).max(1))
        } else {
            wanted
        };
        let columns = sides.saturating_mul(side);
        if columns.saturating_mul(across_at.len()) > MOST_POINTS {
            return Ok(None);
        }
        let along_at = stations(along.knots(), net.q(), side.saturating_sub(1));
        let mut rows = points_on(k, surface, across_at, along_at)?;
        // (the last row is the first, and each row's last point its first)
        rows.pop();
        for row in &mut rows {
            row.pop();
        }
        Ok(Some(Self {
            rows,
            step: grid.rows,
            side,
        }))
    }

    /// The most two winding numbers of one section's own outline differ by: 1 where no section
    /// crosses itself. Every level between two of an outline's points is asked, so that no loop of
    /// it is passed over.
    fn own_windings(&self, k: &Kernel) -> Result<i32> {
        let mut most = 1;
        for (i, row) in self.rows.iter().enumerate() {
            if i.checked_rem(self.step) != Some(0) {
                continue;
            }
            let (middle, _) = middle_and_area(row);
            // (not by its area, which a figure of eight has none of)
            let farthest = |of: &dyn Fn(Vec3) -> Vec3| {
                row.iter()
                    .map(|p| of(*p - middle))
                    .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
                    .unwrap_or(Vec3::ZERO)
            };
            let spoke = farthest(&|d| d);
            let Some((_, normal)) = farthest(&|d| spoke.cross(d)).length_and_unit() else {
                continue;
            };
            let plane = Plane::new(middle, normal)?;
            let own: Vec<Flat> = row.iter().map(|p| plane.place(*p)).collect();
            let pieces: Vec<Piece> = round(&own).map(|(p, q)| (*p, *q)).collect();
            let (levels, size) = levels_of(own, usize::MAX);
            let mut found = Windings::default();
            for at in levels {
                k.check_cancelled(OP)?;
                found.add(&hits_along(&pieces, at), LEVELS_APART * size);
            }
            most = most.max(found.differ());
        }
        Ok(most)
    }

    /// How far the flat pieces between the samples can lie from the wall: the bow of each three
    /// neighbours on one smooth piece, and the twist of each four.
    fn slack(&self) -> f64 {
        let bow = |a: Point3, b: Point3, c: Point3| (a - b * 2.0 + c).length() / 8.0;
        let ends = |i: usize, every: usize| (i + 1).checked_rem(every) == Some(0);
        let mut most = 0.0_f64;
        for (i, ((a, b), (_, c))) in round(&self.rows)
            .zip(round(&self.rows).cycle().skip(1))
            .enumerate()
        {
            if !ends(i, self.step) {
                for ((p, q), r) in a.iter().zip(b).zip(c) {
                    most = most.max(bow(*p, *q, *r));
                }
            }
            for ((p, q), (s, t)) in round(a).zip(round(b)) {
                most = most.max((*p + *t - *q - *s).length() / 4.0);
            }
            for (j, ((p, q), (_, r))) in round(a).zip(round(a).cycle().skip(1)).enumerate() {
                if !ends(j, self.side) {
                    most = most.max(bow(*p, *q, *r));
                }
            }
        }
        most
    }

    /// Whether two neighbouring columns run opposite ways all the way from one section to the next:
    /// the wall between them stands still at a point.
    fn stands_on_a_point(&self) -> bool {
        let mut runs = vec![0_usize; self.rows.first().map_or(0, Vec::len)];
        for (a, b) in round(&self.rows)
            .cycle()
            .take(self.rows.len().saturating_add(self.step))
        {
            let moves: Vec<Vec3> = a.iter().zip(b).map(|(p, q)| *q - *p).collect();
            for (run, (one, next)) in runs.iter_mut().zip(round(&moves)) {
                *run = if one.dot(*next) < 0.0 { *run + 1 } else { 0 };
                if *run >= self.step {
                    return true;
                }
            }
        }
        false
    }

    /// The box round the wall from each section to the next: its middle and half its size.
    fn boxes(&self) -> Vec<(Point3, Vec3)> {
        let mut boxes = Vec::new();
        let mut from = 0;
        while from < self.rows.len() {
            let rows = self.rows.iter().cycle().skip(from).take(self.step + 1);
            let (mut low, mut high) = (Vec3::ZERO, Vec3::ZERO);
            for (i, p) in rows.flatten().enumerate() {
                if i == 0 {
                    (low, high) = (*p, *p);
                }
                low = Vec3::new(low.x.min(p.x), low.y.min(p.y), low.z.min(p.z));
                high = Vec3::new(high.x.max(p.x), high.y.max(p.y), high.z.max(p.z));
            }
            boxes.push(((low + high) * 0.5, (high - low) * 0.5));
            from += self.step.max(1);
        }
        boxes
    }

    /// The cut of the wall by `plane`.
    fn cut(&self, plane: &Plane, boxes: &[(Point3, Vec3)]) -> Vec<Piece> {
        let mut pieces = Vec::new();
        for (i, (middle, half)) in boxes.iter().enumerate() {
            let n = plane.normal;
            let reach = n.x.abs() * half.x + n.y.abs() * half.y + n.z.abs() * half.z;
            if n.dot(*middle - plane.origin).abs() > reach {
                continue;
            }
            let rows = self.rows.iter().cycle().skip(i * self.step);
            let mut below: Option<(&Vec<Point3>, Vec<f64>)> = None;
            for row in rows.take(self.step + 1) {
                let heights: Vec<f64> = row.iter().map(|p| plane.height(*p)).collect();
                if let Some((under, lower)) = below {
                    let above = |h: &f64| *h >= 0.0;
                    let all = lower.iter().chain(&heights);
                    if all.clone().any(above) && !all.clone().all(above) {
                        band(plane, (under, &lower), (row, &heights), &mut pieces);
                    }
                }
                below = Some((row, heights));
            }
        }
        pieces
    }
}

/// Adds to `pieces` the cut by `plane` of the wall between two neighbouring rows, each with its
/// heights over the plane.
fn band(
    plane: &Plane,
    (under, lower): (&[Point3], &[f64]),
    (over, upper): (&[Point3], &[f64]),
    pieces: &mut Vec<Piece>,
) {
    let place = |points: &[Point3], heights: &[f64]| -> Vec<Placed> {
        points
            .iter()
            .zip(heights)
            .map(|(p, h)| (plane.place(*p), *h))
            .collect()
    };
    let (under, over) = (place(under, lower), place(over, upper));
    for ((a, b), (d, c)) in round(&under).zip(round(&over)) {
        pieces.extend(cut_triangle([*a, *b, *c]));
        pieces.extend(cut_triangle([*a, *c, *d]));
    }
}

/// Where the plane cuts a triangle: from the side that goes down through it to the one that comes
/// up. Two triangles with a common side have there the same point, to the bit.
fn cut_triangle([a, b, c]: [Placed; 3]) -> Option<Piece> {
    let at = |(p, low): Placed, (q, high): Placed| {
        let t = low / (low - high);
        (p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1))
    };
    let (mut down, mut up) = (None, None);
    for (p, q) in [(a, b), (b, c), (c, a)] {
        match (p.1 >= 0.0, q.1 >= 0.0) {
            (true, false) => down = Some(at(q, p)),
            (false, true) => up = Some(at(p, q)),
            _ => {}
        }
    }
    down.zip(up)
}

/// The least and the most a wall or an outline winds round the points asked, 0 far away.
#[derive(Debug, Clone, Copy, Default)]
struct Windings {
    least: i32,
    most: i32,
}

impl Windings {
    /// Takes in the numbers along a line that meets the wall at `hits`, where it stays longer than
    /// `longer` between two of them.
    fn add(&mut self, hits: &[(f64, i32)], longer: f64) {
        let mut winds = 0;
        for (p, q) in hits.iter().zip(hits.iter().skip(1)) {
            winds += p.1;
            if q.0 - p.0 > longer {
                self.least = self.least.min(winds);
                self.most = self.most.max(winds);
            }
        }
    }

    fn differ(self) -> i32 {
        self.most - self.least
    }
}

/// A plane with coordinates in it.
struct Plane {
    origin: Point3,
    normal: Vec3,
    x: Vec3,
    y: Vec3,
}

impl Plane {
    fn new(origin: Point3, normal: Vec3) -> Result<Self> {
        let x = if normal.x.abs() < 0.6 {
            Vec3::X
        } else {
            Vec3::Y
        };
        let x = (x - normal * normal.dot(x)).unitize()?;
        Ok(Self {
            origin,
            normal,
            x,
            y: normal.cross(x),
        })
    }

    fn height(&self, p: Point3) -> f64 {
        self.normal.dot(p - self.origin)
    }

    fn place(&self, p: Point3) -> Flat {
        let d = p - self.origin;
        (self.x.dot(d), self.y.dot(d))
    }
}

/// A row's middle, and its area times twice its normal.
fn middle_and_area(row: &[Point3]) -> (Point3, Vec3) {
    let sum = row.iter().fold(Vec3::ZERO, |sum, p| sum + *p);
    let middle = sum * (1.0 / row.len() as f64);
    let area = round(row).fold(Vec3::ZERO, |sum, (a, b)| {
        sum + (*a - middle).cross(*b - middle)
    });
    (middle, area)
}

/// The control net of a skin just made.
fn net_of(surface: &BSplineSurface) -> Result<&Surface> {
    surface
        .gw_nurb()
        .ok_or_else(|| SolidError::invalid_input(OP, "a skin without its net"))
}

/// Whether the sections of the closed skin `surface` are closed, their ends within `tolerance`. Asked
/// at the sections alone, where the skin has their own points: between two of them the ends of
/// one that closes just within the tolerance may come a little further apart.
fn sections_close(k: &Kernel, surface: &BSplineSurface, tolerance: f64) -> Result<bool> {
    let net = net_of(surface)?;
    let (across, along) = net.knot_vectors()?;
    let sections = stations(across.knots(), net.p(), 0);
    let ends = stations(along.knots(), net.q(), 0);
    let ends: Vec<f64> = ends
        .first()
        .into_iter()
        .chain(ends.last())
        .copied()
        .collect();
    Ok(points_on(k, surface, sections, ends)?
        .iter()
        .all(|row| matches!(row.as_slice(), [a, b] if a.distance(*b) <= tolerance)))
}

/// What the wall `surface` of a closed skin (its sections U isoparameters) is found to be: wrong
/// where it runs through itself by more than [`MARGIN`] of a section's size, or lies on itself
/// within `tolerance` (the module's documentation).
///
/// # Errors
///
/// A cancellation; those of evaluating the surface.
pub(crate) fn ring_walls(
    k: &Kernel,
    surface: &BSplineSurface,
    tolerance: f64,
) -> Result<RingWalls> {
    if !sections_close(k, surface, tolerance)? {
        return Ok(RingWalls::NotWrong);
    }
    // The coarser grid finds, the finer one confirms, with its own error let off.
    let [coarse, fine] = GRIDS;
    let Some(ring) = Ring::of(k, surface, coarse)? else {
        return Ok(RingWalls::Unchecked);
    };
    if !is_wrong(k, &ring, tolerance, 0.0)? {
        return Ok(RingWalls::NotWrong);
    }
    drop(ring);
    let Some(ring) = Ring::of(k, surface, fine)? else {
        return Ok(RingWalls::Unconfirmed);
    };
    Ok(if is_wrong(k, &ring, tolerance, ring.slack())? {
        RingWalls::Wrong
    } else {
        RingWalls::NotWrong
    })
}

/// Whether one sampled wall, whose samples join up within `slack` of it, is wrong ([`ring_walls`]).
fn is_wrong(k: &Kernel, ring: &Ring, tolerance: f64, slack: f64) -> Result<bool> {
    if ring.stands_on_a_point() {
        return Ok(true);
    }
    let boxes = ring.boxes();
    let shapes: Vec<(Point3, Vec3)> = ring.rows.iter().map(|r| middle_and_area(r)).collect();
    let mut found = Windings::default();
    // (what the sections' own outlines allow, asked once the wall is wound otherwise than most are)
    let mut own_windings = None;
    for ((a, b), ((m, s), (n, t))) in round(&ring.rows).zip(round(&shapes)) {
        k.check_cancelled(OP)?;
        let along: f64 = a.iter().zip(b).map(|(p, q)| (*p - *m).dot(*q - *n)).sum();
        if along < 0.0 {
            return Ok(true);
        }
        let area = if s.dot(*t) < 0.0 { *s - *t } else { *s + *t };
        let Some((_, normal)) = area.length_and_unit() else {
            continue;
        };
        let plane = Plane::new((*m + *n) * 0.5, normal)?;
        let own: Vec<Flat> = a
            .iter()
            .zip(b)
            .map(|(p, q)| plane.place((*p + *q) * 0.5))
            .collect();
        let pieces = ring.cut(&plane, &boxes);
        // The lines along x, then those along y: the same after a quarter turn.
        let turned = |(x, y): Flat| (-y, x);
        let other_own = own.iter().map(|p| turned(*p)).collect();
        let other = pieces.iter().map(|(p, q)| (turned(*p), turned(*q)));
        for (own, pieces) in [(own, pieces.clone()), (other_own, other.collect())] {
            let (levels, size) = levels_of(own, LINES);
            for at in levels {
                let hits = hits_along(&pieces, at);
                found.add(&hits, MARGIN * size + 2.0 * slack);
                if found.differ() > 1 {
                    let allowed = match own_windings {
                        Some(allowed) => allowed,
                        None => {
                            let own = ring.own_windings(k)?;
                            own_windings = Some(own);
                            own
                        }
                    };
                    if found.differ() > allowed {
                        return Ok(true);
                    }
                }
                let lies = |hits: &[(f64, i32)]| {
                    hits.iter()
                        .zip(hits.iter().skip(1))
                        .any(|(p, q)| p.1 != q.1 && q.0 - p.0 <= tolerance)
                };
                // (at one line alone two walls may meet in an edge)
                if lies(&hits)
                    && [-MARGIN, MARGIN]
                        .into_iter()
                        .all(|by| lies(&hits_along(&pieces, at + by * size)))
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The levels to send a line at through the points `own` of a section: one between each two
/// neighbours of theirs, evenly picked down to about `lines`, or evenly added up to about [`LINES`];
/// and the section's size.
fn levels_of(own: Vec<Flat>, lines: usize) -> (Vec<f64>, f64) {
    let bounds = |values: &mut dyn Iterator<Item = f64>| {
        values.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| {
            (low.min(v), high.max(v))
        })
    };
    let (left, right) = bounds(&mut own.iter().map(|p| p.0));
    let (low, high) = bounds(&mut own.iter().map(|p| p.1));
    let size = det::hypot(right - left, high - low);
    let mut at: Vec<f64> = own.into_iter().map(|p| p.1).collect();
    at.sort_by(f64::total_cmp);
    let gaps: Vec<(f64, f64)> = at
        .iter()
        .zip(at.iter().skip(1))
        .filter(|(a, b)| *b - *a > LEVELS_APART * size)
        .map(|(a, b)| (*a, *b))
        .collect();
    let every = gaps.len().checked_div(lines).unwrap_or(0) + 1;
    let each = LINES.checked_div(gaps.len()).unwrap_or(0).max(1);
    let levels = gaps
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i.checked_rem(every) == Some(0))
        .flat_map(|(_, (a, b))| {
            (0..each).map(move |i| a + (b - a) * (i as f64 + 0.5) / each as f64)
        })
        .collect();
    (levels, size)
}

/// Where the line at the height `at` meets `pieces`, in order, each with what the winding number
/// changes by there.
fn hits_along(pieces: &[Piece], at: f64) -> Vec<(f64, i32)> {
    let mut hits: Vec<(f64, i32)> = pieces
        .iter()
        .filter_map(|(p, q)| {
            let (above, after) = (p.1 >= at, q.1 >= at);
            if above == after {
                return None;
            }
            let t = (at - p.1) / (q.1 - p.1);
            Some((p.0 + t * (q.0 - p.0), if above { 1 } else { -1 }))
        })
        .collect();
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::KernelOptions;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::crv_basic::Curve;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::sweep::skin_closed::{skinned_surface_closed, skinned_surface_closed_again};

    /// The outline through `corners`, closed.
    fn outline(corners: &[[f64; 3]]) -> BSplineCurve {
        let points: Vec<CPoint> = corners
            .iter()
            .chain(corners.first())
            .map(|p| CPoint::new(p[0], p[1], p[2], NOW))
            .collect();
        let last = corners.len() as f64;
        let mut knots = vec![0.0];
        knots.extend((0..=corners.len()).map(|i| i as f64));
        knots.push(last);
        BSplineCurve::from_gw_nurb(3, &Curve::new(points, 1, knots).unwrap())
    }

    /// The rectangle `wide` out and `high` up, its middle 50 from the axis at quarter `k` of a turn.
    fn upright(k: usize, wide: f64, high: f64) -> BSplineCurve {
        let (c, s) = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][k];
        let corners = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
            .map(|(x, z)| [(50.0 + x * wide) * c, (50.0 + x * wide) * s, z * high]);
        outline(&corners)
    }

    /// The level square of half side `half` about (`x`, 0, `z`).
    fn level(x: f64, z: f64, half: f64) -> BSplineCurve {
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(a, b)| [x + a * half, b * half, z]);
        outline(&corners)
    }

    /// Whether the closed skin through `sections` is wrong, then that made again leaning and square.
    fn wrong(sections: &[BSplineCurve]) -> [bool; 3] {
        let k = Kernel::new(&KernelOptions::default());
        let asked = |s: &BSplineSurface| match ring_walls(&k, s, 1e-6).unwrap() {
            RingWalls::Wrong => true,
            RingWalls::NotWrong => false,
            unsure => panic!("{unsure:?}"),
        };
        let again = |ease| {
            let made = skinned_surface_closed_again(sections, ease, false).unwrap();
            asked(&made.0)
        };
        let first = skinned_surface_closed(sections, false).unwrap();
        [asked(&first.0), again(1.0), again(0.0)]
    }

    /// Squares of one size, and of sizes that change gently, make a ring that is as it should be.
    #[test]
    fn a_ring_that_does_not_cross_itself_is_not_wrong() {
        for sizes in [[10.0; 4], [12.0, 6.0, 12.0, 6.0]] {
            let sections: Vec<_> = (0..4).map(|k| upright(k, sizes[k], sizes[k])).collect();
            assert_eq!(wrong(&sections), [false; 3], "{sizes:?}");
        }
    }

    /// Squares of 20 and three of 1: the periodic spline through 20, 1, 1, 1 at even steps falls to
    /// `1 − 19/9`, below 0, so the wall turns inside out. Made again every side stays above 0.
    #[test]
    fn a_ring_through_squares_of_very_different_size_is_wrong_until_made_again() {
        let sections: Vec<_> = [20.0, 1.0, 1.0, 1.0]
            .into_iter()
            .enumerate()
            .map(|(k, size)| upright(k, size, size))
            .collect();
        assert_eq!(wrong(&sections), [true, false, false]);
    }

    /// Level sections all the way: up on one side and down on the other. The height, along
    /// a closed way, turns at a top; there the wall turns inside out, so one side of the ring is
    /// wound round one way and the other the other way, however the sections are spaced.
    #[test]
    fn a_ring_through_level_sections_beside_each_other_is_wrong_however_it_is_made() {
        let sections =
            [(0.0, 0.0), (0.0, 10.0), (40.0, 10.0), (40.0, 0.0)].map(|(x, z)| level(x, z, 5.0));
        assert_eq!(wrong(&sections), [true; 3]);
    }

    /// One square at three heights: the wall comes back down on itself and encloses nothing. With
    /// the middle one larger it comes back outside itself: a hollow ring, which is sound.
    #[test]
    fn a_wall_that_comes_back_on_itself_is_wrong() {
        let stack =
            |middle: f64| [(0.0, 5.0), (10.0, middle), (20.0, 5.0)].map(|(z, h)| level(0.0, z, h));
        assert_eq!(wrong(&stack(5.0)), [true; 3]);
        assert!(!wrong(&stack(8.0))[0]);
    }

    /// Strips 120 wide, 50 from the axis, reach 10 past it: every section crosses every other.
    #[test]
    fn a_ring_whose_sections_reach_past_its_axis_is_wrong() {
        let sections: Vec<_> = (0..4).map(|k| upright(k, 120.0, 10.0)).collect();
        assert_eq!(wrong(&sections), [true; 3]);
        let sections: Vec<_> = (0..4).map(|k| upright(k, 90.0, 10.0)).collect();
        // (standing still about their middles, sections this wide meet inside)
        assert_eq!(wrong(&sections)[..2], [false; 2]);
    }

    /// A wall through open sections encloses nothing and is not looked at.
    #[test]
    fn a_wall_through_open_sections_is_not_looked_at() {
        let k = Kernel::new(&KernelOptions::default());
        let line = |z: f64, x: f64| {
            let points = vec![CPoint::new(x, 0.0, z, NOW), CPoint::new(x, 9.0, z, NOW)];
            let curve = Curve::new(points, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
            BSplineCurve::from_gw_nurb(3, &curve)
        };
        let sections = [line(0.0, 0.0), line(5.0, 0.0), line(10.0, 0.0)];
        let (skin, _) = skinned_surface_closed(&sections, false).unwrap();
        assert_eq!(ring_walls(&k, &skin, 1e-6).unwrap(), RingWalls::NotWrong);
    }

    /// The limaçon `r = 1 + 2 cos t` about 50 from the axis at quarter `k`, `size` times as large:
    /// its inner loop is wound twice, `sides` corners round it all.
    fn limacon(k: usize, size: f64, sides: usize) -> BSplineCurve {
        let (c, s) = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][k];
        let corners: Vec<[f64; 3]> = (0..sides)
            .map(|i| {
                let t = std::f64::consts::TAU * (i as f64 + 0.5) / sides as f64;
                let r = size * (1.0 + 2.0 * det::cos(t));
                let out = 50.0 + r * det::cos(t);
                [out * c, out * s, r * det::sin(t)]
            })
            .collect();
        outline(&corners)
    }

    /// Sections drawn across themselves are wound twice by their own outline, however the wall runs
    /// between them: that is not the wall's doing. The same ring with one section 40 times the
    /// others is turned inside out between two of them, wound the other way too, and that is.
    #[test]
    fn a_ring_through_sections_that_cross_themselves_is_as_they_are() {
        let even: Vec<_> = (0..4).map(|k| limacon(k, 5.0, 40)).collect();
        assert_eq!(wrong(&even), [false; 3]);
        let uneven: Vec<_> = [10.0, 0.25, 0.25, 0.25]
            .into_iter()
            .enumerate()
            .map(|(k, size)| limacon(k, size, 40))
            .collect();
        assert_eq!(wrong(&uneven), [true, false, false]);
    }

    /// A polygon's wall is confirmed on its corners alone where more columns do not fit: eight
    /// sections of 1000 corners take `8 · 96 · 1000` samples, not four times that. With 3000 corners
    /// they no longer fit, and what the coarser grid shows is said to be unconfirmed.
    #[test]
    fn a_wall_too_large_to_confirm_is_not_called_sound() {
        let k = Kernel::new(&KernelOptions::default());
        let asked = |sides: usize| {
            let sections: Vec<BSplineCurve> = (0..8)
                .map(|i| {
                    let turn = std::f64::consts::TAU * f64::from(i) / 8.0;
                    let (c, s) = (det::cos(turn), det::sin(turn));
                    let size = if i == 0 { 20.0 } else { 0.5 };
                    let corners: Vec<[f64; 3]> = (0..sides)
                        .map(|j| {
                            let t = std::f64::consts::TAU * j as f64 / sides as f64;
                            let out = 50.0 + size * det::cos(t);
                            [out * c, out * s, size * det::sin(t)]
                        })
                        .collect();
                    outline(&corners)
                })
                .collect();
            let (skin, _) = skinned_surface_closed(&sections, false).unwrap();
            ring_walls(&k, &skin, 1e-6).unwrap()
        };
        assert_eq!(asked(1000), RingWalls::Wrong);
        assert_eq!(asked(3000), RingWalls::Unconfirmed);
    }
}
