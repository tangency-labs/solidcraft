//! How far a smooth surface over a closed loop leaves the loop's heights: what the loop's corners
//! alone let expect before anything is fitted ([`corner_lift`]), and what a surface does
//! ([`past_sheet`], [`past_patches`]).
//!
//! A smooth sheet has one tangent plane at a corner of its loop, and both sides lie in it. Where
//! the two sides run nearly straight on seen from above and bend in height, that plane is steep,
//! and the sheet of least bending energy ([`crate::fill::fill_loop`]) carries the slope far into
//! the loop. Patches about a centre have the corner as a corner of their own, and turn right
//! beside it.
//!
//! Heights are over the loop's mean plane ([`loop_frame`]).

use cad_geom::det::DetMath as _;
use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

use crate::fill::{inside_loop, loop_frame, LoopFill};
use crate::find_span;
use crate::spline::NurbsSurface;

/// How far a sheet rises for a slope of one forced at a corner, as a share of the loop's size.
///
/// The fit is linear in the loop's heights and has no length of its own, so over one plan the rise
/// is a constant times slope times size. The constant depends on the plan and the grid, and no
/// useful bound is known for it: this one is measured. Of 294 loops fitted to 1e-5 of their size (264 of
/// 4 to 12 random corners, 18 squares and 12 triangles with the middle of a side pulled out by 1 %
/// to 20 % of the size and up by 2 % to 10 %) none rose by more than 0.0698.
const RISE: f64 = 0.07;
/// A surface that leaves its loop's heights by less than this share of them isn't reported: a soap
/// film never leaves them, and the fills without a steep corner came to 0.03 at most.
const WORTH_TELLING: f64 = 0.1;
/// How closely the distance is found, as a share of the loop's height.
const CLOSE: f64 = 1e-3;
/// Most Bezier cells looked at; past it the distance found so far is given, which the surface does
/// reach.
const MAX_CELLS: usize = 200_000;
/// Most halvings of a cell.
const MAX_HALVINGS: u32 = 24;

/// A surface that leaves the heights of its loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PastLoop {
    /// How far it runs above the loop's highest point or below its lowest, the larger of the two.
    pub distance: f64,
    /// The loop's own height.
    pub height: f64,
}

/// How high the steepest corner of a closed loop may lift a smooth sheet over it, as a share of the
/// loop's own height: over one, the corner alone can take the sheet farther out than the loop is
/// high. `points` are points along the loop in order, `corners` the directions the loop arrives and
/// leaves in at each joint of its sides; a joint that turns by no more than `corner_turn` (radians) is no
/// corner. `None` for a loop with fewer than three corners, a flat one, or one with no plane.
///
/// The slope a corner forces is taken along its bisector. With `s` the slopes of the two sides
/// there and `u` their unit directions in plan, a plane holding both has the slope
/// `(s1 - s0) / |u1 - u0|` along `u1 - u0`, which is the bisector.
#[must_use]
pub fn corner_lift(points: &[Vec3], corners: &[[Vec3; 2]], corner_turn: f64) -> Option<f64> {
    let frame = loop_frame(points).ok()?;
    let [low, high] = heights(points, frame.n)?;
    let mut size = 0.0f64;
    for (k, p) in points.iter().enumerate() {
        size = points
            .iter()
            .skip(k + 1)
            .fold(size, |s, q| s.max(p.dist(*q)));
    }
    let (mut count, mut steepest) = (0usize, 0.0f64);
    for [arrives, leaves] in corners {
        let (a, b) = (arrives.normalized()?, leaves.normalized()?);
        if a.dot(b) >= corner_turn.det_cos() {
            continue;
        }
        count += 1;
        steepest = steepest.max(forced_slope(a, b, frame.n));
    }
    (count >= 3 && high > low).then(|| RISE * steepest * size / (high - low))
}

/// The slope along its bisector of the plane through the directions `a` and `b`, over the plane of
/// normal `n` ([`corner_lift`]); infinite where one runs along the normal, or where they run
/// straight on in plan.
fn forced_slope(a: Vec3, b: Vec3, n: Vec3) -> f64 {
    let plan = |d: Vec3| {
        let flat = d - n * d.dot(n);
        Some((flat.normalized()?, d.dot(n) / flat.len()))
    };
    let (Some((ua, sa)), Some((ub, sb))) = (plan(a), plan(b)) else {
        return f64::INFINITY;
    };
    let bend = (sb - sa).abs();
    if bend == 0.0 {
        0.0
    } else {
        bend / ub.dist(ua)
    }
}

/// The lowest and highest of `points` along `n`.
fn heights(points: &[Vec3], n: Vec3) -> Option<[f64; 2]> {
    let mut all = points.iter().map(|p| p.dot(n));
    let first = all.next()?;
    let [low, high] = all.fold([first; 2], |[l, h], x| [l.min(x), h.max(x)]);
    (low.is_finite() && high.is_finite()).then_some([low, high])
}

/// How far the height field `fill` over the loop leaves the heights of the loop's points `points`
/// (in order), inside the loop: `None` within a tenth of the loop's height, over what the fill's
/// crown was asked to add on its side.
#[must_use]
pub fn past_sheet(points: &[Vec3], fill: &LoopFill) -> Option<PastLoop> {
    let [x, y] = fill.axes;
    let seen: Vec<[f64; 2]> = points
        .iter()
        .map(|p| *p - fill.origin)
        .map(|d| [d.dot(x), d.dot(y)])
        .collect();
    let [[u0, u1], [v0, v1]] = fill.surface.domain();
    let crown = fill.crown * Vec3::new(u1 - u0, v1 - v0, 0.0).len();
    let asked = [(-crown).max(0.0), crown.max(0.0)];
    past(points, fill.normal, &[&fill.surface], Some(&seen), asked)
}

/// How far the patches `patches`, which together fill the loop of points `points` (in order), leave
/// its heights: `None` within a tenth of the loop's height.
#[must_use]
pub fn past_patches(points: &[Vec3], patches: &[&NurbsSurface]) -> Option<PastLoop> {
    past(points, loop_frame(points).ok()?.n, patches, None, [0.0; 2])
}

/// A Bezier cell of a surface's height: `net` its control values `(w * height, w)`, u fastest.
struct Cell {
    net: Vec<[f64; 2]>,
    count: [usize; 2],
    uv: [[f64; 2]; 2],
    /// The highest control value: the surface is nowhere higher on the cell.
    top: f64,
    /// Whether the cell is known to lie inside the loop.
    inside: bool,
    halvings: u32,
}

impl Cell {
    fn new(
        net: Vec<[f64; 2]>,
        count: [usize; 2],
        uv: [[f64; 2]; 2],
        inside: bool,
        halvings: u32,
    ) -> Cell {
        let top = net
            .iter()
            .map(|[h, w]| h / w)
            .fold(f64::NEG_INFINITY, f64::max);
        Cell {
            net,
            count,
            uv,
            top,
            inside,
            halvings,
        }
    }

    /// The cell's corners in (u, v), each with the surface's height there.
    fn corners(&self) -> impl Iterator<Item = ([f64; 2], f64)> + '_ {
        let [cu, cv] = self.count;
        let [[u0, u1], [v0, v1]] = self.uv;
        let last = cu.saturating_sub(1);
        let row = cu * cv.saturating_sub(1);
        [
            ([u0, v0], 0),
            ([u1, v0], last),
            ([u0, v1], row),
            ([u1, v1], row + last),
        ]
        .into_iter()
        .filter_map(|(q, k)| self.net.get(k).map(|[h, w]| (q, h / w)))
    }

    /// The two halves across direction `d` (de Casteljau).
    fn halves(&self, d: usize) -> [Cell; 2] {
        let [cu, cv] = self.count;
        let (along, lines, step, stride) = if d == 0 {
            (cu, cv, 1, cu)
        } else {
            (cv, cu, cu, 1)
        };
        let (mut low, mut high) = (self.net.clone(), self.net.clone());
        for line in 0..lines {
            let at = |i: usize| line * stride + i * step;
            let mut row: Vec<[f64; 2]> = (0..along)
                .filter_map(|i| self.net.get(at(i)).copied())
                .collect();
            for i in 0..along {
                if let (Some(slot), Some(first)) = (low.get_mut(at(i)), row.first()) {
                    *slot = *first;
                }
                if let (Some(slot), Some(last)) = (high.get_mut(at(along - 1 - i)), row.last()) {
                    *slot = *last;
                }
                let next = row.iter().zip(row.iter().skip(1));
                row = next
                    .map(|(a, b)| [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])])
                    .collect();
            }
        }
        let [u, v] = self.uv;
        let middle = |[a, z]: [f64; 2]| 0.5 * (a + z);
        let (lo, hi) = if d == 0 {
            ([[u[0], middle(u)], v], [[middle(u), u[1]], v])
        } else {
            ([u, [v[0], middle(v)]], [u, [middle(v), v[1]]])
        };
        let half = |net, uv| Cell::new(net, self.count, uv, self.inside, self.halvings + 1);
        [half(low, lo), half(high, hi)]
    }
}

/// The Bezier control values on the span `k` of a B-spline of degree `p` whose control values there
/// are `local` (`p + 1` of them): value `i` is the blossom at `p - i` times the span's start and `i`
/// times its end.
fn bezier_values(p: usize, knots: &[f64], k: usize, local: &[[f64; 2]]) -> Option<Vec<[f64; 2]>> {
    let (start, end) = (*knots.get(k)?, *knots.get(k + 1)?);
    (0..=p)
        .map(|ends| {
            let mut d = local.to_vec();
            for r in 1..=p {
                let x = if r <= p - ends { start } else { end };
                let mut next = Vec::new();
                for (i, (a, b)) in d.iter().zip(d.iter().skip(1)).enumerate() {
                    let (lo, hi) = (*knots.get(k + r + i - p)?, *knots.get(k + 1 + i)?);
                    let t = (x - lo) / (hi - lo);
                    next.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
                }
                d = next;
            }
            d.first().copied()
        })
        .collect()
}

/// The Bezier cells of `surface`'s height `sign * (n * S)` whose bound is over `floor`.
fn cells(
    surface: &NurbsSurface,
    n: Vec3,
    sign: f64,
    floor: f64,
    inside: bool,
) -> Option<Vec<Cell>> {
    let [pu, pv] = surface.degree();
    let [ku, kv] = surface.knots();
    let [cu, cv] = surface.count();
    let spans = |knots: &[f64], p: usize, c: usize| -> Vec<usize> {
        (p..c)
            .filter(|k| knots.get(*k) < knots.get(k + 1))
            .collect()
    };
    let us = spans(ku, pu, cu);
    let mut found = Vec::new();
    for l in spans(kv, pv, cv) {
        for &k in &us {
            let row = |j: usize| -> Vec<[f64; 2]> {
                let points = (k - pu..=k).map(|i| surface.point(i, j));
                points
                    .map(|h| [sign * (h.x * n.x + h.y * n.y + h.z * n.z), h.w])
                    .collect()
            };
            let rows: Vec<Vec<[f64; 2]>> = (l - pv..=l).map(row).collect();
            if rows.iter().flatten().all(|[h, w]| h / w <= floor) {
                continue;
            }
            let rows: Vec<Vec<[f64; 2]>> = rows
                .iter()
                .map(|r| bezier_values(pu, ku, k, r))
                .collect::<Option<_>>()?;
            let columns: Vec<Vec<[f64; 2]>> = (0..=pu)
                .map(|i| {
                    let column = rows
                        .iter()
                        .map(|r| r.get(i).copied())
                        .collect::<Option<Vec<_>>>()?;
                    bezier_values(pv, kv, l, &column)
                })
                .collect::<Option<_>>()?;
            let net = (0..=pv)
                .flat_map(|j| columns.iter().map(move |c| c.get(j).copied()))
                .collect::<Option<Vec<_>>>()?;
            let uv = [
                [*ku.get(k)?, *ku.get(k + 1)?],
                [*kv.get(l)?, *kv.get(l + 1)?],
            ];
            found.push(Cell::new(net, [pu + 1, pv + 1], uv, inside, 0));
        }
    }
    Some(found)
}

/// Whether the box `uv` keeps clear of the closed polyline `seen`: no step's own box meets it.
fn clear_of(uv: [[f64; 2]; 2], seen: &[[f64; 2]]) -> bool {
    let next = seen.iter().cycle().skip(1);
    let apart = |[lo, hi]: [f64; 2], a: f64, b: f64| a.max(b) < lo || a.min(b) > hi;
    seen.iter()
        .zip(next)
        .all(|(a, b)| apart(uv[0], a[0], b[0]) || apart(uv[1], a[1], b[1]))
}

/// How far `surfaces` leave the heights of `points` along `n`, over the parts of the (u, v) plane
/// inside the closed polyline `seen` (`None`: everywhere), where that is more than is worth telling
/// and `asked` below and above.
fn past(
    points: &[Vec3],
    n: Vec3,
    surfaces: &[&NurbsSurface],
    seen: Option<&[[f64; 2]]>,
    asked: [f64; 2],
) -> Option<PastLoop> {
    let [low, high] = heights(points, n)?;
    let height = high - low;
    if !(height > 0.0) {
        return None;
    }
    let mut farthest: Option<f64> = None;
    for (sign, edge, asked) in [(-1.0, -low, asked[0]), (1.0, high, asked[1])] {
        let floor = edge + asked + WORTH_TELLING * height;
        let mut stack = Vec::new();
        for s in surfaces {
            stack.extend(cells(s, n, sign, floor, seen.is_none())?);
        }
        // The highest bound last, so it is looked at first.
        stack.sort_by(|a, b| a.top.total_cmp(&b.top));
        let (mut best, mut looked) = (floor, 0usize);
        while let Some(mut cell) = stack.pop() {
            looked += 1;
            if looked > MAX_CELLS {
                break;
            }
            if cell.top <= best + CLOSE * height {
                continue;
            }
            if let Some(seen) = seen.filter(|_| !cell.inside) {
                if clear_of(cell.uv, seen) {
                    let [u, v] = cell.uv;
                    if !inside_loop([u[0], v[0]], seen) {
                        continue;
                    }
                    cell.inside = true;
                }
            }
            for (q, h) in cell.corners() {
                if h > best && (cell.inside || seen.is_none_or(|s| inside_loop(q, s))) {
                    best = h;
                }
            }
            if cell.halvings < MAX_HALVINGS {
                let mut halves: Vec<Cell> =
                    cell.halves(0).iter().flat_map(|c| c.halves(1)).collect();
                halves.sort_by(|a, b| a.top.total_cmp(&b.top));
                stack.extend(halves);
            }
        }
        if best > floor {
            farthest = Some(farthest.map_or(best - edge, |f| f.max(best - edge)));
        }
    }
    farthest.map(|distance| PastLoop { distance, height })
}

#[cfg(test)]
#[path = "loop_bulge_tests.rs"]
mod tests;
