//! How far a smooth surface over a closed loop leaves the loop's heights ([`past_sheet`],
//! [`past_patches`]), and when that is worth telling.
//!
//! A smooth sheet has one tangent plane at a corner of its loop, and both sides lie in it. Where
//! the two sides run nearly straight on seen from above and bend in height, that plane is steep,
//! and the sheet of least bending energy ([`crate::fill::fill_loop`]) carries the slope far into
//! the loop; several such corners add up, for the fit is linear in the loop's heights. Patches
//! about a centre have the corner as a corner of their own, and turn right beside it.
//!
//! Heights are over the loop's mean plane ([`crate::fill::loop_frame`]).

use cad_geom::det::DetMath as _;
use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

use crate::fill::{inside_loop, loop_frame, LoopFill};
use crate::spline::NurbsSurface;

/// A surface that leaves its loop's heights by less than this share of them isn't reported. A soap
/// film never leaves them. Of 255 least-bending sheets over random loops of 4 to 12 straight sides,
/// fitted to 1e-6 of their size, 241 left by under 0.07 of them, none by 0.07 to 0.1, and 14 by more.
/// Fitted to 1e-5 there is no such gap, and the tenth is a choice.
const WORTH_TELLING: f64 = 0.1;
/// How closely the distance is found, as a share of itself.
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

/// The lowest and highest of `points` along `n`.
fn heights(points: &[Vec3], n: Vec3) -> Option<[f64; 2]> {
    let mut all = points.iter().map(|p| p.dot(n));
    let first = all.next()?;
    let [low, high] = all.fold([first; 2], |[l, h], x| [l.min(x), h.max(x)]);
    (low.is_finite() && high.is_finite()).then_some([low, high])
}

/// How far the height field `fill` over the loop leaves the heights of the loop's points `points`
/// (in order), inside the loop: `None` where that isn't worth telling ([`least_told`]), over what
/// the fill's crown was asked to add on its side.
#[must_use]
pub fn past_sheet(points: &[Vec3], fill: &LoopFill, angle: f64) -> Option<PastLoop> {
    let [x, y] = fill.axes;
    let seen: Vec<[f64; 2]> = points
        .iter()
        .map(|p| *p - fill.origin)
        .map(|d| [d.dot(x), d.dot(y)])
        .collect();
    let [[u0, u1], [v0, v1]] = fill.surface.domain();
    let crown = fill.crown * Vec3::new(u1 - u0, v1 - v0, 0.0).len();
    let asked = [(-crown).max(0.0), crown.max(0.0)];
    past(
        points,
        fill.normal,
        &[&fill.surface],
        Some(&seen),
        asked,
        angle,
    )
}

/// How far the patches `patches`, which together fill the loop of points `points` (in order), leave
/// its heights: `None` where that isn't worth telling ([`least_told`]).
#[must_use]
pub fn past_patches(points: &[Vec3], patches: &[&NurbsSurface], angle: f64) -> Option<PastLoop> {
    past(
        points,
        loop_frame(points).ok()?.n,
        patches,
        None,
        [0.0; 2],
        angle,
    )
}

/// At how many joints a closed loop of sides turns by more than `angle` (radians). `ends` are the
/// unit directions each side runs in at its start and at its end, in order. A joint beside a side
/// with no direction there counts as one that turns.
#[must_use]
pub fn turning_joints(ends: &[[Option<Vec3>; 2]], angle: f64) -> usize {
    let straight = angle.det_cos();
    let arriving = ends.iter().cycle().skip(ends.len().saturating_sub(1));
    ends.iter()
        .zip(arriving)
        .filter(|([leave, _], [_, arrive])| match (arrive, leave) {
            (Some(arrive), Some(leave)) => arrive.dot(*leave) < straight,
            _ => true,
        })
        .count()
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

/// The least distance past a loop of points `points` and height `height` worth telling: a tenth of
/// the height, and at least what tilts the surface by `angle` (radians), the angle under which its
/// maker takes two surfaces to be one smooth one. Seen along the loop's normal no point inside the
/// loop is farther from it than the loop's farthest point is from their middle, `r`; so a surface a
/// distance `d` past the loop's heights tilts by `d / r` or more somewhere, and one that nowhere
/// tilts by `angle` leaves them by under `r tan(angle)`. Without that a loop flat but for
/// rounding or its edges' own tolerance would be told of its microns.
fn least_told(points: &[Vec3], height: f64, angle: f64) -> f64 {
    let middle =
        points.iter().fold(Vec3::ZERO, |sum, p| sum + *p) * (1.0 / points.len().max(1) as f64);
    let r = points.iter().fold(0.0f64, |r, p| r.max(p.dist(middle)));
    (WORTH_TELLING * height).max(r * angle.det_tan())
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
    angle: f64,
) -> Option<PastLoop> {
    let [low, high] = heights(points, n)?;
    let height = high - low;
    if !(height > 0.0) {
        return None;
    }
    let least = least_told(points, height, angle);
    let mut farthest: Option<f64> = None;
    for (sign, edge, asked) in [(-1.0, -low, asked[0]), (1.0, high, asked[1])] {
        let floor = edge + asked + least;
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
            if cell.top <= best + CLOSE * (best - edge) {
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
