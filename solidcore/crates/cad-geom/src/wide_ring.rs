//! What a closed line of some width covers ([`wide_ring`]), however wide it is.
//!
//! A line narrower than what it goes round has two edges, half its width to either side, and
//! covers the ring between them. A wider one has edges that cross themselves, or lose sides
//! altogether: a dot drawn as a small circle with a thick line, or a thick line round a curvy
//! shape. There the region is traced instead. Every piece of either edge that nothing else of the
//! line covers is on the region's boundary, and those pieces, joined end to end, are its loops.
//!
//! The line is its sides, each a rectangle, and the outside of its corners, each mitred, or
//! bevelled where the miter would run away. Together these hold every point nearer to the centre
//! line than half the width, so inside a corner nothing of a side's square end is ever on the
//! boundary, and only the two edges have to be looked at.

use std::collections::{BTreeMap, BTreeSet};

use cad_values::{Loop2, Region2, Vec2};

use crate::Aabb2;
use crate::prelude::*;
use crate::ring::{Ring, around};

/// Places nearer to each other than this (mm) are one place of the boundary.
const NEAR: f64 = 1e-7;
/// How far outside an edge (mm) it is asked whether something else covers the place.
const BESIDE: f64 = 1e-9;
/// What rounding may add to a distance (mm).
const ROUNDING: f64 = 1e-12;
/// A miter's tip may lie this many half widths from its corner: up to a turn of 157 degrees.
const LONGEST_MITER: f64 = 5.0;
/// The most pairs of edges and pieces looked at; a line that needs more is not traced.
const MOST_WORK: usize = 100_000_000;

/// A straight piece of the line's edge, with the line on its left.
#[derive(Clone, Copy)]
struct Edge {
    a: Vec2,
    b: Vec2,
}

impl Edge {
    /// Its direction and its length.
    fn run(&self) -> Option<(Vec2, f64)> {
        let along = self.b - self.a;
        Some((along.normalized()?, along.len()))
    }
}

/// A corner of the line.
struct Corner {
    at: Vec2,
    /// The directions of the sides into it and out of it.
    into: Vec2,
    out: Vec2,
    /// The length of the side out of it, and of the shorter of the two.
    length: f64,
    shorter: f64,
}

/// How the edge on one side of the line passes a corner.
struct Passing {
    /// Where the edge of the side into the corner ends, and where that of the side out of it starts.
    end: Vec2,
    start: Vec2,
    /// How far past the corner both are, negative before it, when they are the one point where
    /// the edges meet. `None` when each ends square to its own side.
    meet: Option<f64>,
}

/// What a closed line of `width` along `points` covers: one region, whose holes are what stays
/// open inside it, with every corner mitred (bevelled past a turn of 157 degrees).
///
/// `None` when the points are no closed line (fewer than two places, or two neighbours at one
/// place), when a number is not finite, and when the boundary could not be followed all the way
/// round, which a caller has to expect of lines that touch themselves within rounding.
#[must_use]
pub fn wide_ring(points: &[Vec2], width: f64) -> Option<Region2> {
    let half = 0.5 * width;
    let finite = half.is_finite() && points.iter().all(|p| p.is_finite());
    if !(finite && half > NEAR && points.len() >= 2) {
        return None;
    }
    let mut work = 0;
    let (edges, pieces) = outline(&corners(points)?, half, &mut work)?;
    let cuts = crossings(&edges, &mut work)?;
    let kept = uncovered(&edges, cuts, &pieces, &mut work)?;
    region(&trace(&kept)?)
}

/// Count more work, `None` once it is too much.
fn spend(work: &mut usize, more: usize) -> Option<()> {
    *work = work.checked_add(more)?;
    (*work <= MOST_WORK).then_some(())
}

/// The line's corners, `None` when two neighbours are at one place.
fn corners(points: &[Vec2]) -> Option<Vec<Corner>> {
    let sides: Vec<(Vec2, f64)> = around(points)
        .map(|(&a, &b)| Edge { a, b }.run())
        .collect::<Option<_>>()?;
    let before = sides.iter().cycle().skip(sides.len().saturating_sub(1));
    let corner = |((&at, &(into, before)), &(out, length)): ((&Vec2, &(Vec2, f64)), _)| Corner {
        at,
        into,
        out,
        length,
        shorter: length.min(before),
    };
    Some(points.iter().zip(before).zip(&sides).map(corner).collect())
}

/// Both edges of the line, and the convex pieces it is made of, counter-clockwise.
fn outline(corners: &[Corner], half: f64, work: &mut usize) -> Option<(Vec<Edge>, Vec<Vec<Vec2>>)> {
    // The tangent of half the turn, positive to the left (NaN where the line turns straight back).
    let turn = |c: &Corner| c.into.cross(c.out) / (1.0 + c.into.dot(c.out));
    // A miter's tip is 1/cos of half the turn away.
    let mitred = |turn: f64| 1.0 + turn * turn < LONGEST_MITER * LONGEST_MITER;
    // A bevel leaves out some of what is near the line, so what is said at the top of the inside
    // of corners does not hold for the corners round it: there every end is looked at.
    let bevelled: Vec<Vec2> = corners
        .iter()
        .filter(|c| !mitred(turn(c)))
        .map(|c| c.at)
        .collect();
    spend(work, corners.len().checked_mul(bevelled.len())?)?;
    let reach = (LONGEST_MITER + 1.0) * half;
    let by_a_bevel: Vec<bool> = corners
        .iter()
        .map(|c| bevelled.iter().any(|at| at.dist(c.at) < reach))
        .collect();

    let mut edges = Vec::new();
    let mut pieces = Vec::new();
    for (a, b) in around(corners) {
        let across = a.out.perp() * half;
        pieces.push(vec![
            a.at - across,
            b.at - across,
            b.at + across,
            a.at + across,
        ]);
    }
    // The line's right edge, which runs its way, and its left one, which runs back.
    for side in [1.0, -1.0] {
        let mut add = |a: Vec2, b: Vec2| {
            edges.push(if side > 0.0 {
                Edge { a, b }
            } else {
                Edge { a: b, b: a }
            });
        };
        let beside = |at: Vec2, along: Vec2| at - along.perp() * (side * half);
        let passed: Vec<Passing> = corners
            .iter()
            .zip(&by_a_bevel)
            .map(|(c, &by_a_bevel)| {
                // Past the corner on its outside, before it on its inside.
                let past = side * half * turn(c);
                let end = beside(c.at, c.into);
                if mitred(turn(c)) && -past < c.shorter && !(past < 0.0 && by_a_bevel) {
                    let tip = end + c.into * past;
                    Passing {
                        end: tip,
                        start: tip,
                        meet: Some(past),
                    }
                } else {
                    Passing {
                        end,
                        start: beside(c.at, c.out),
                        meet: None,
                    }
                }
            })
            .collect();
        let passed: Vec<(&Corner, &Passing)> = corners.iter().zip(&passed).collect();
        for ((c, from), (_, to)) in around(&passed) {
            // A side too short for its two corners has no edge left on their inside.
            if c.length + from.meet.unwrap_or(0.0) + to.meet.unwrap_or(0.0) > NEAR {
                add(from.start, to.end);
            }
        }
        for ((c, pass), &by_a_bevel) in passed.iter().zip(&by_a_bevel) {
            let outside = side * c.into.cross(c.out);
            if outside < 0.0 && by_a_bevel {
                add(pass.end, c.at);
                add(c.at, pass.start);
            }
            // The outside of a corner is open between its sides, as is the end of a line that
            // turns straight back.
            let mut piece = if outside < 0.0 || (outside == 0.0 && c.into.dot(c.out) > 0.0) {
                continue;
            } else if pass.meet.is_some() {
                vec![c.at, beside(c.at, c.into), pass.end, beside(c.at, c.out)]
            } else {
                add(pass.end, pass.start);
                vec![c.at, pass.end, pass.start]
            };
            if side < 0.0 {
                piece.reverse();
            }
            pieces.push(piece);
        }
    }
    Some((edges, pieces))
}

/// Where each edge has to be cut, as distances along it: where another edge crosses it, and where
/// another one ends on it.
fn crossings(edges: &[Edge], work: &mut usize) -> Option<Vec<Vec<f64>>> {
    let runs: Vec<(Vec2, f64)> = edges.iter().map(Edge::run).collect::<Option<_>>()?;
    let boxes: Vec<Aabb2> = edges
        .iter()
        .map(|e| [e.a, e.b].into_iter().collect::<Aabb2>().inflated(NEAR))
        .collect();
    let grid = Grid::new(&boxes, work)?;
    let mut cuts: Vec<Vec<f64>> = runs.iter().map(|&(_, length)| vec![0.0, length]).collect();
    let mut cut = |edge: usize, place: Vec2| {
        if let (Some(e), Some(&(d, length)), Some(at)) =
            (edges.get(edge), runs.get(edge), cuts.get_mut(edge))
        {
            let along = (place - e.a).dot(d);
            if along > 0.0 && along < length && (place - e.a).cross(d).abs() <= NEAR {
                at.push(along);
            }
        }
    };
    for cell in &grid.cells {
        spend(work, cell.len().checked_mul(cell.len())?)?;
        for (k, &i) in cell.iter().enumerate() {
            for &j in cell.iter().skip(k + 1) {
                let (e, f) = (edges.get(i)?, edges.get(j)?);
                if !boxes.get(i)?.overlaps(boxes.get(j)?) {
                    continue;
                }
                let (&(d, length), &(g, _)) = (runs.get(i)?, runs.get(j)?);
                for (edge, place) in [(i, f.a), (i, f.b), (j, e.a), (j, e.b)] {
                    cut(edge, place);
                }
                let across = d.cross(g);
                let along = (f.a - e.a).cross(g) / across;
                if along > -NEAR && along < length + NEAR {
                    let place = e.a + d * along;
                    let there = (place - f.a).dot(g);
                    if there > -NEAR && there < (f.b - f.a).len() + NEAR {
                        cut(i, place);
                        cut(j, place);
                    }
                }
            }
        }
    }
    Some(cuts)
}

/// The parts of the edges, between their cuts, that no piece of the line covers.
fn uncovered(
    edges: &[Edge],
    cuts: Vec<Vec<f64>>,
    pieces: &[Vec<Vec2>],
    work: &mut usize,
) -> Option<Vec<Edge>> {
    let boxes: Vec<Aabb2> = pieces
        .iter()
        .map(|p| p.iter().copied().collect::<Aabb2>().inflated(ROUNDING))
        .collect();
    let grid = Grid::new(&boxes, work)?;
    // (The box tells apart what lies in line with a corner's piece too thin to have an inside.)
    let covers = |piece: usize, at: Vec2| {
        boxes.get(piece).is_some_and(|b| b.contains(at))
            && pieces.get(piece).is_some_and(|piece| {
                around(piece).all(|(&a, &b)| (b - a).cross(at - a) >= -ROUNDING * (b - a).len())
            })
    };
    let mut kept = Vec::new();
    for (edge, mut cuts) in edges.iter().zip(cuts) {
        let (d, length) = edge.run()?;
        cuts.sort_by(f64::total_cmp);
        let place = |along: f64| {
            if along >= length {
                edge.b
            } else {
                edge.a + d * along
            }
        };
        for (&from, &to) in cuts.iter().zip(cuts.iter().skip(1)) {
            if to <= from {
                continue;
            }
            let at = edge.a + d * (0.5 * (from + to)) - d.perp() * BESIDE;
            let mut covered = false;
            for &piece in grid.at(at) {
                spend(work, 1)?;
                if covers(piece, at) {
                    covered = true;
                    break;
                }
            }
            if !covered {
                kept.push(Edge {
                    a: place(from),
                    b: place(to),
                });
            }
        }
    }
    Some(kept)
}

/// The closed loops the edges make, joined where their ends are one place. `None` when somewhere
/// as many do not start as end.
fn trace(edges: &[Edge]) -> Option<Vec<Vec<Vec2>>> {
    let ends: Vec<Vec2> = edges.iter().flat_map(|e| [e.a, e.b]).collect();
    let places = same_places(&ends);
    let runs: BTreeSet<(usize, usize)> = places
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[a, b]| (a, b))
        .collect();
    // An edge that another runs along the opposite way has the line on both sides.
    let runs = runs
        .iter()
        .filter(|&&(a, b)| a != b && !runs.contains(&(b, a)));
    let mut from: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut open: BTreeMap<usize, i64> = BTreeMap::new();
    for &(a, b) in runs {
        from.entry(a).or_default().push(b);
        *open.entry(a).or_default() += 1;
        *open.entry(b).or_default() -= 1;
    }
    if open.values().any(|&n| n != 0) {
        return None;
    }
    let mut loops = Vec::new();
    // Places the boundary passes more than once come last: a loop from one would end there early.
    let mut starts: Vec<(usize, usize)> = Vec::new();
    for (&place, next) in &from {
        starts.extend(next.iter().map(|_| (next.len(), place)));
    }
    starts.sort_unstable();
    for (_, start) in starts {
        if from.get(&start).is_none_or(Vec::is_empty) {
            continue;
        }
        let (mut last, mut here) = (start, start);
        let mut points = Vec::new();
        loop {
            let at = *ends.get(here)?;
            points.push(at);
            let next = from.get_mut(&here)?;
            // Where the boundary touches itself, on round what is open to the right of it.
            let back = *ends.get(last)? - at;
            let turn = |&to: &usize| {
                ends.get(to).map_or(0.0, |&to| {
                    let (x, y) = (back.dot(to - at), back.cross(to - at));
                    let angle = Vec2::new(x, y).angle();
                    if angle > 0.0 {
                        angle
                    } else {
                        angle + std::f64::consts::TAU
                    }
                })
            };
            let on = *next.iter().min_by(|a, b| turn(a).total_cmp(&turn(b)))?;
            next.retain(|&to| to != on);
            (last, here) = (here, on);
            if here == start {
                break;
            }
        }
        loops.push(points);
    }
    Some(loops)
}

/// For each point, the first of the points at its place.
fn same_places(points: &[Vec2]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..points.len()).collect();
    let at = |i: usize| points.get(i).copied().unwrap_or_default();
    order.sort_by(|&i, &j| at(i).x.total_cmp(&at(j).x).then(i.cmp(&j)));
    let mut first: Vec<usize> = (0..points.len()).collect();
    let root = |first: &[usize], mut i: usize| {
        while let Some(&up) = first.get(i).filter(|&&up| up != i) {
            i = up;
        }
        i
    };
    for (k, &i) in order.iter().enumerate() {
        for &j in order.iter().skip(k + 1) {
            if at(j).x - at(i).x > NEAR {
                break;
            }
            let (a, b) = (root(&first, i), root(&first, j));
            if a != b
                && at(i).dist(at(j)) <= NEAR
                && let Some(up) = first.get_mut(a.max(b))
            {
                *up = a.min(b);
            }
        }
    }
    (0..points.len()).map(|i| root(&first, i)).collect()
}

/// The region of the loops: a line is in one piece, so one of them goes round it, and the others
/// round what stays open inside.
fn region(loops: &[Vec<Vec2>]) -> Option<Region2> {
    let area = |points: &[Vec2]| Ring::from(points.to_vec()).signed_area();
    let (outer, holes): (Vec<_>, Vec<_>) = loops
        .iter()
        .filter(|points| points.len() >= 3)
        .partition(|points| area(points) > 0.0);
    let [outer] = outer.as_slice() else {
        return None;
    };
    Some(Region2 {
        outer: Loop2::polygon(outer),
        holes: holes.iter().map(|hole| Loop2::polygon(hole)).collect(),
    })
}

/// Which boxes reach into each cell of a plane divided evenly.
struct Grid {
    low: Vec2,
    cell: f64,
    columns: usize,
    cells: Vec<Vec<usize>>,
}

impl Grid {
    /// `None` when the boxes reach into too many cells.
    fn new(boxes: &[Aabb2], work: &mut usize) -> Option<Grid> {
        let all = boxes.iter().fold(Aabb2::EMPTY, |all, b| all.union(b));
        let count = boxes.len().max(1) as f64;
        // About as many cells as boxes, none smaller than the boxes are on the average.
        let mean = boxes.iter().map(|b| b.size().x + b.size().y).sum::<f64>() / (2.0 * count);
        let cell = mean.max(all.size().x.max(all.size().y) / count.sqrt());
        if !(cell.is_finite() && cell > 0.0) {
            return None;
        }
        let across = |size: f64| (size / cell) as usize + 1;
        let (columns, rows) = (across(all.size().x), across(all.size().y));
        let mut grid = Grid {
            low: all.min,
            cell,
            columns,
            cells: vec![Vec::new(); columns.checked_mul(rows)?],
        };
        for (index, b) in boxes.iter().enumerate() {
            let ((x0, y0), (x1, y1)) = (grid.place(b.min), grid.place(b.max));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    spend(work, 1)?;
                    if let Some(cell) = grid.cells.get_mut(y * columns + x) {
                        cell.push(index);
                    }
                }
            }
        }
        Some(grid)
    }

    fn place(&self, p: Vec2) -> (usize, usize) {
        let at = (p - self.low) * (1.0 / self.cell);
        (at.x as usize, at.y as usize)
    }

    fn at(&self, p: Vec2) -> &[usize] {
        let (x, y) = self.place(p);
        if x >= self.columns {
            return &[];
        }
        self.cells.get(y * self.columns + x).map_or(&[], |c| c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath as _;
    use crate::profile::Loop2Geom;
    use std::f64::consts::{PI, TAU};

    fn line(points: &[(f64, f64)]) -> Vec<Vec2> {
        points.iter().map(|&(x, y)| Vec2::new(x, y)).collect()
    }

    /// `count` points round (20, 20), `radius` of the angle away from it.
    fn round(count: usize, radius: impl Fn(f64) -> f64) -> Vec<Vec2> {
        (0..count)
            .map(|i| {
                let t = TAU * i as f64 / count as f64;
                Vec2::new(20.0, 20.0) + Vec2::from_angle(t) * radius(t)
            })
            .collect()
    }

    fn area(region: &Region2) -> f64 {
        let holes: f64 = region.holes.iter().map(Loop2Geom::signed_area).sum();
        region.outer.signed_area() + holes
    }

    /// Lines whose cover is worked out by hand: its area and its openings. The way the line runs
    /// round makes no difference, nor does where it starts.
    #[test]
    fn what_a_line_covers_by_hand() {
        let ell = [
            (0.0, 0.0),
            (2.0, 0.0),
            (2.0, 1.0),
            (1.0, 1.0),
            (1.0, 2.0),
            (0.0, 2.0),
        ];
        let square = |s: f64| vec![(0.0, 0.0), (s, 0.0), (s, s), (0.0, s)];
        let cases = vec![
            // A ring: 4 square less 2 square.
            (square(3.0), 1.0, 16.0 - 4.0, 1),
            // Its opening just closed, and long closed.
            (square(1.0), 1.0, 4.0, 0),
            (square(1.0), 5.0, 36.0, 0),
            // An L 1 wide: a square 3.2 wide without the 1 square its notch leaves.
            (ell.to_vec(), 1.2, 3.2 * 3.2 - 1.0, 0),
            // Two squares that meet in a point, as one line that crosses itself there: each is a
            // ring 3 square with a 1 square opening, and the two share a 1 square.
            (
                vec![
                    (0.0, 0.0),
                    (2.0, 0.0),
                    (2.0, 4.0),
                    (4.0, 4.0),
                    (4.0, 2.0),
                    (0.0, 2.0),
                ],
                1.0,
                2.0 * (9.0 - 1.0) - 1.0,
                2,
            ),
            // There and back: a bar with square ends.
            (vec![(0.0, 0.0), (4.0, 0.0)], 1.0, 4.0, 0),
            // A ring 9 x 5 with a 7 x 3 opening, and a stub 2.5 long on it, drawn there and back.
            (
                vec![
                    (0.0, 0.0),
                    (4.0, 0.0),
                    (4.0, 3.0),
                    (4.0, 0.0),
                    (8.0, 0.0),
                    (8.0, -4.0),
                    (0.0, -4.0),
                ],
                1.0,
                45.0 - 21.0 + 2.5,
                1,
            ),
        ];
        for (points, width, expected, openings) in cases {
            for reversed in [false, true] {
                for start in 0..points.len() {
                    let mut points = line(&points);
                    points.rotate_left(start);
                    if reversed {
                        points.reverse();
                    }
                    let region = wide_ring(&points, width).unwrap();
                    let found = area(&region);
                    assert!((found - expected).abs() < 1e-9, "{points:?}: {found}");
                    assert_eq!(region.holes.len(), openings, "{points:?}");
                }
            }
        }
    }

    /// Many points round shapes with bends tighter than the line is wide: a place is in the region
    /// exactly when it is within half the width of the line. Its corners turn so little that their
    /// miters reach less than 0.01 past that.
    #[test]
    fn a_line_covers_what_is_near_it() {
        let flower = |t: f64| 8.0 + 3.0 * (5.0 * t).det_cos();
        let ripple = |t: f64| 7.0 + 0.4 * (40.0 * t).det_cos();
        for (points, width, openings) in [
            (round(2000, flower), 0.3, 1),
            (round(2000, flower), 3.0, 1),
            (round(2000, flower), 4.0, 1),
            (round(2000, flower), 12.0, 0),
            (round(2000, ripple), 2.0, 1),
            (round(400, |_| 1.0), 1.9, 1),
            (round(400, |_| 1.0), 2.1, 0),
        ] {
            let region = wide_ring(&points, width).unwrap();
            assert_eq!(region.holes.len(), openings, "{width}");
            for i in 0..32 {
                for j in 0..32 {
                    let p = Vec2::new(4.01 + f64::from(i), 4.02 + f64::from(j));
                    let near = around(&points)
                        .map(|(&a, &b)| {
                            let t = ((p - a).dot(b - a) / (b - a).len2()).clamp(0.0, 1.0);
                            p.dist(a.lerp(b, t))
                        })
                        .fold(f64::INFINITY, f64::min);
                    if (near - 0.5 * width).abs() > 0.01 {
                        assert_eq!(region.contains(p), near < 0.5 * width, "{width} {p:?}");
                    }
                }
            }
        }
    }

    /// A circle's cover is a disc, whose area is known.
    #[test]
    fn a_dot_is_a_disc() {
        let region = wide_ring(&round(720, |_| 0.1), 0.3).unwrap();
        assert!(region.holes.is_empty());
        assert!((area(&region) - PI * 0.0625).abs() < 1e-5);
    }

    #[test]
    fn no_line_covers_nothing() {
        let square = line(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
        for width in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(wide_ring(&square, width).is_none(), "{width}");
        }
        assert!(wide_ring(&square[..1], 1.0).is_none());
        assert!(wide_ring(&line(&[(0.0, 0.0), (0.0, 0.0), (1.0, 0.0)]), 1.0).is_none());
        assert!(wide_ring(&line(&[(0.0, 0.0), (f64::NAN, 0.0), (1.0, 0.0)]), 1.0).is_none());
    }
}
