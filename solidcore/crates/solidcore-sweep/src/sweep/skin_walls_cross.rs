//! Not upstream: whether the walls of a loft's skin pass through each other between two parallel
//! end sections, proved on the skin's own surfaces (through any number of sections, with any
//! ends).
//!
//! | Rust            | Upstream |
//! |-----------------|----------|
//! | [`walls_cross`] | (none)   |
//! | [`take_loft_sliver`], [`Sliver`] | (none) |
//!
//! **The walls at a height.** The skin's surfaces run across the sections in their first parameter
//! `u` and along the profile in their second, `v`. At a height `c` between the first section's
//! plane and the last's, a piece of a wall over `[v0, v1]` is cut in a curve. Where the control
//! heights of the wall's lines at `v0` and at `v1` rise from section to section, each of the two
//! lines (weights positive) has the height `c` once, at one end of that curve. And where the
//! piece over `[ua, ub]` has every control point of its first row below `c` and of its last row
//! above, the points at `c` hold a path across that piece from the one end to the other: the
//! height goes from below to above along every way from the first row to the last. The path lies in
//! the hull of the piece's control points, so no further from the line through its ends than the
//! furthest of them ([`strip`]).
//!
//! **The proof.** Two such paths, of two different pieces, have a point in common where the ends of
//! each lie on both sides of the other's line, further from it than both paths may be from
//! theirs ([`chords_cross`]): each then goes across the strip the other goes along. The two walls
//! meet there at one height, away from any corner or edge they share (a shared end lies on both
//! lines). Nothing is judged by a sampled shape alone: samples only say where to look, and a
//! place looked at is refused if the proof holds there, else left. So a crossing between the
//! heights looked at can be missed, and is then built as before; a skin whose walls stay apart is
//! never refused.
//!
//! Every point and bound is taken from the surfaces as made, so nothing is assumed of how the skin
//! spaces its walls along the profile: beside a tangent joint, on a wide arc or on a run of several
//! pieces, where the judgement before the skin is made ([`crate::sweep::loft_sections`]) needs a
//! margin.

//!
//! **How large.** Two walls that pass through each other cut a loop off the outline at that height,
//! and the loop's width says how much of the part is wrong: four times its area over its
//! length round, which of a narrow wedge is its height at the wide end. It is measured on the
//! outline as sampled ([`loop_width`]): that they cross is proved, how far is not. Walls whose
//! widest loop is wider than [`SLIVER_SHARE`] of the skin's size spoil the part, and the loft is
//! refused. A narrower one is a sliver: the loft is made, and the sliver noted for the caller to say ([`take_loft_sliver`]).

use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Vec2, Vec3};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::prism::profile::cross2;
use crate::sweep::loft_sections::crossing::chords_cross;

const OP: &str = "sweep::skin_walls_cross::walls_cross";

/// How many heights the walls are looked at, evenly from the first section to the last.
const HEIGHTS: usize = 32;
/// Where in its step each height lies: off the middle, where sections evenly spaced lie.
const HEIGHT_OFFSET: f64 = 0.37;
/// The fewest and the most pieces a wall's span along the profile is looked at in, and how many
/// the walls of a skin have together, where that leaves each span between the two.
const FEWEST_PIECES: usize = 2;
const MOST_PIECES: usize = 8;
const PIECES: usize = 4096;
/// The most spans a skin is judged with.
const MOST_SPANS: usize = 8192;
/// How many times two pieces are cut shorter about the place where they seem to cross, and the
/// share of their length kept on either side of it.
const CUTS: usize = 14;
const KEPT: f64 = 0.2;
/// The most places looked at closely.
const MOST_PLACES: usize = 64;
/// The widest loop two walls that cross may cut off, as a share of the size of the skin (the diagonal
/// of its box), for the loft to be made: ten times how far a mesh of the standard export quality may
/// stand off a body of that size (`MeshQuality::Standard` of the app's export), 0.2 mm on 100 mm.
///
/// Measured on lofts 0.72.0 made with crossed walls, by what it could still do with them: up to
/// this width, of 467 a cut through or beside the place or a hole down it failed in 17; past it, of
/// 775, in 501. On lofts whose walls stay apart the same cuts failed in none of 295. All but three
/// had a closed mesh.
const SLIVER_SHARE: f64 = 2e-3;
/// Into how many each piece of a narrow loop is cut to measure it, and the most pieces of a loop
/// measured so. A loop past them, or [`CLEARLY_WIDER`] times the width that makes a sliver, is taken
/// as the outline's chords have it.
const LOOP_PARTS: usize = 6;
const MOST_LOOP_PIECES: usize = 64;
const CLEARLY_WIDER: f64 = 3.0;
/// How often the bracket/// How often the bracket of `u` about a piece's points at a height is widened, twice as wide each
/// time, and its least width as a share of the wall's.
const WIDENINGS: usize = 12;
const LEAST_BRACKET: f64 = 1e-7;
/// The halvings that find where a line has a height: past the last bit of its parameter.
const HALVINGS: usize = 60;

/// Two walls of a loft that pass through each other so slightly that it was made ([`SLIVER_SHARE`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sliver {
    /// Where, on both walls.
    pub at: Vec3,
    /// The width of the loop they cut off the outline, the widest found.
    pub width: f64,
}

thread_local! {
    /// The widest sliver noted ([`take_loft_sliver`]).
    static SLIVER: std::cell::Cell<Option<Sliver>> = const { std::cell::Cell::new(None) };
}

/// The widest sliver of the lofts this thread has made since it was last asked, forgetting it: a
/// loft's walls that cross each other so slightly that it was made all the same.
#[must_use]
pub fn take_loft_sliver() -> Option<Sliver> {
    SLIVER.with(std::cell::Cell::take)
}

/// Note `sliver`, keeping the widest.
pub fn note_loft_sliver(sliver: Sliver) {
    SLIVER.with(|c| {
        if c.get().is_none_or(|s| s.width < sliver.width) {
            c.set(Some(sliver));
        }
    });
}

/// What [`walls_cross`] finds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Crossing {
    /// No two walls are proved to cross.
    None,
    /// Two walls are, and none cut off more than a sliver: the widest found.
    Sliver(Sliver),
    /// Two walls are, and cut off more than that.
    Spoiled,
}

/// The width up to which walls of `walls` that cross make a sliver.
fn sliver_width(walls: &[BSplineSurface]) -> f64 {
    let (mut least, mut most) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for wall in walls {
        // (a wall without certain control points is not judged: `Level::of`)
        let Some((rows, _)) = wall.piece_points(&wall.natural_uv_domain()) else {
            continue;
        };
        for p in rows.iter().flatten() {
            for ((lo, hi), x) in least.iter_mut().zip(&mut most).zip([p.x, p.y, p.z]) {
                *lo = lo.min(x);
                *hi = hi.max(x);
            }
        }
    }
    let [x, y, z] = [0, 1, 2].map(|i: usize| {
        most.get(i)
            .zip(least.get(i))
            .map_or(0.0, |(hi, lo)| hi - lo)
    });
    let size = Vec3::new(x, y, z).length();
    if size.is_finite() {
        SLIVER_SHARE * size
    } else {
        0.0
    }
}

/// The planes the heights are measured from, with axes in them: the heights rise from the first
/// section.
struct Level {
    origin: Vec3,
    x: Vec3,
    y: Vec3,
    up: Vec3,
    /// The last section's height.
    top: f64,
}

impl Level {
    /// `None` unless the first rows of all `walls` lie within `near` of one plane and the last rows
    /// of one parallel to it.
    fn of(walls: &[BSplineSurface], near: f64) -> Option<Level> {
        let (mut first, mut last) = (Vec::new(), Vec::new());
        for wall in walls {
            let (rows, _) = wall.piece_points(&wall.natural_uv_domain())?;
            first.extend(rows.first()?.iter().copied());
            last.extend(rows.last()?.iter().copied());
        }
        let &origin = first.first()?;
        let far = |by: &dyn Fn(Vec3) -> f64| {
            first
                .iter()
                .copied()
                .max_by(|a, b| by(*a - origin).total_cmp(&by(*b - origin)))
        };
        let (_, x) = (far(&|d: Vec3| d.length())? - origin).length_and_unit()?;
        let (_, up) = x
            .cross(far(&|d: Vec3| x.cross(d).length())? - origin)
            .length_and_unit()?;
        let top = (*last.first()? - origin).dot(up);
        let (up, top) = if top < 0.0 {
            (up * -1.0, -top)
        } else {
            (up, top)
        };
        let flat = |points: &[Vec3], height: f64| {
            points
                .iter()
                .all(|p| ((*p - origin).dot(up) - height).abs() <= near)
        };
        (top > near && flat(&first, 0.0) && flat(&last, top)).then(|| Level {
            origin,
            x,
            y: up.cross(x),
            up,
            top,
        })
    }

    fn height(&self, p: Vec3) -> f64 {
        (p - self.origin).dot(self.up)
    }

    fn flat(&self, p: Vec3) -> Vec2 {
        let d = p - self.origin;
        Vec2::new(d.dot(self.x), d.dot(self.y))
    }

    /// The point [`Level::flat`] puts at `p`, at the height `c`.
    fn point(&self, p: Vec2, c: f64) -> Vec3 {
        self.origin + self.x * p.x + self.y * p.y + self.up * c
    }
}

/// A line of a wall from the first section to the last, as points: each its height and its place
/// in the plane of the heights.
type Line = Vec<(f64, Vec2)>;

/// A piece of a wall along the profile: its place in the walls, and its range of `v`.
#[derive(Clone, Copy)]
struct Piece {
    wall: usize,
    v: (f64, f64),
}

/// A piece at a height: the ends of its path there, and how far the path may be from the line
/// through them.
struct Strip {
    ends: [Vec2; 2],
    off: f64,
}

/// Where the line of `wall` at `v` has the height `c`: its `u` and its place, found by halving (the
/// line's heights rise).
fn at_height(wall: &BSplineSurface, v: f64, level: &Level, c: f64) -> Option<(f64, Vec2)> {
    let domain = wall.natural_uv_domain();
    let at = |u: f64| wall.evaluate_point(Vec2::new(u, v)).ok();
    let (mut below, mut above) = (domain.min().x, domain.max().x);
    for _ in 0..HALVINGS {
        let mid = 0.5 * (below + above);
        if level.height(at(mid)?) < c {
            below = mid;
        } else {
            above = mid;
        }
    }
    let u = 0.5 * (below + above);
    Some((u, level.flat(at(u)?)))
}

/// The path of the piece `v` of `wall` at the height `c` (see the module notes); `None` where it is
/// not proved to be one.
fn strip(wall: &BSplineSurface, v: (f64, f64), level: &Level, c: f64) -> Option<Strip> {
    let domain = wall.natural_uv_domain();
    let (lo, hi) = (domain.min().x, domain.max().x);
    let (rows, slack) = wall.piece_points(&Extent2d::from_bounds(lo, v.0, hi, v.1))?;
    // A coordinate is within `slack`, so a point is within twice that, and a height too.
    let slack = 2.0 * slack;
    let rises = |side: &dyn Fn(&[Vec3]) -> Option<Vec3>| {
        let heights: Option<Vec<f64>> = rows
            .iter()
            .map(|row| Some(level.height(side(row)?)))
            .collect();
        heights.is_some_and(|h| {
            h.iter()
                .zip(h.iter().skip(1))
                .all(|(a, b)| b - a > 2.0 * slack)
        })
    };
    if !rises(&|row: &[Vec3]| row.first().copied()) || !rises(&|row: &[Vec3]| row.last().copied()) {
        return None;
    }
    let end = |v: f64| at_height(wall, v, level, c);
    let ((u0, p), (u1, q)) = (end(v.0)?, end(v.1)?);
    let (_, way) = Vec3::from(q - p).length_and_unit()?;
    let way = Vec2::new(way.x, way.y);
    let mut wide = (0.6 * (u1 - u0).abs()).max(LEAST_BRACKET * (hi - lo));
    for _ in 0..WIDENINGS {
        let (ua, ub) = ((u0.min(u1) - wide).max(lo), (u0.max(u1) + wide).min(hi));
        let (rows, slack) = wall.piece_points(&Extent2d::from_bounds(ua, v.0, ub, v.1))?;
        let slack = 2.0 * slack;
        let under = rows.first()?.iter().all(|p| level.height(*p) < c - slack);
        let over = rows.last()?.iter().all(|p| level.height(*p) > c + slack);
        if under && over {
            let off = rows
                .iter()
                .flatten()
                .map(|r| cross2(way, level.flat(*r) - p).abs())
                .fold(0.0, f64::max);
            return Some(Strip {
                ends: [p, q],
                off: off + slack,
            });
        }
        wide *= 2.0;
    }
    None
}

/// How far along the chord `p` the line through `q` is met, as a share of it.
fn met(p: [Vec2; 2], q: [Vec2; 2]) -> f64 {
    let ([from, to], [a, b]) = (p, q);
    let side = |r: Vec2| cross2(b - a, r - a);
    let (s, t) = (side(from), side(to));
    let share = s / (s - t);
    if share.is_finite() {
        share.clamp(0.0, 1.0)
    } else {
        0.5
    }
}

/// Where the pieces `a` and `b`, whose chords seem to cross at the height `c`, are proved to by
/// more than `near`: on shorter and shorter pieces about that place.
fn proved(
    walls: &[BSplineSurface],
    (mut a, mut b): (Piece, Piece),
    level: &Level,
    c: f64,
    near: f64,
) -> Option<Vec2> {
    let path = |p: Piece| strip(walls.get(p.wall)?, p.v, level, c);
    let shorter = |p: Piece, t: f64| {
        let (v0, v1) = p.v;
        let (mid, half) = (v0 + (v1 - v0) * t, (v1 - v0) * KEPT);
        Piece {
            wall: p.wall,
            v: ((mid - half).max(v0), (mid + half).min(v1)),
        }
    };
    for _ in 0..CUTS {
        let (pa, pb) = path(a).zip(path(b))?;
        let (ta, tb) = (met(pa.ends, pb.ends), met(pb.ends, pa.ends));
        if chords_cross(pa.ends, pb.ends, pa.off + pb.off + near) {
            let [from, to] = pa.ends;
            return Some(from + (to - from) * ta);
        }
        (a, b) = (shorter(a, ta), shorter(b, tb));
    }
    None
}

/// The width of the closed loop through `points`: four times its area over its length round.
fn width_of(points: &[Vec2]) -> f64 {
    let next = points.iter().cycle().skip(1);
    let (mut area, mut round) = (0.0, 0.0);
    let Some(&base) = points.first() else {
        return 0.0;
    };
    for (p, q) in points.iter().zip(next) {
        area += 0.5 * cross2(*p - base, *q - base);
        round += Vec3::from(*q - *p).length();
    }
    if round > 0.0 {
        4.0 * area.abs() / round
    } else {
        0.0
    }
}

/// The width of the loop that the crossing of the pieces `i` and `j` (`i` before `j`) cuts off the
/// outline at the height `c`, the narrower of the two sides of it. `starts` are the pieces' starts
/// there, in order round the outline, and `at` where the two cross.
fn loop_width(
    walls: &[BSplineSurface],
    pieces: &[Piece],
    starts: &[Vec2],
    (i, j): (usize, usize),
    at: Vec2,
    (level, c): (&Level, f64),
    enough: f64,
) -> f64 {
    let n = pieces.len();
    // The pieces from the crossing on `from` round to it on `to`.
    let side = |from: usize, to: usize| -> (f64, Vec<usize>) {
        let count = (to + n - from) % n;
        let on: Vec<usize> = (0..=count).map(|k| (from + k) % n).collect();
        let mut points = vec![at];
        points.extend(on.iter().skip(1).filter_map(|k| starts.get(*k)));
        (width_of(&points), on)
    };
    let (one, other) = (side(i, j), side(j, i));
    let (width, on) = if one.0 <= other.0 { one } else { other };
    if width > CLEARLY_WIDER * enough || on.len() > MOST_LOOP_PIECES {
        return width;
    }
    // The same loop on finer chords, each point at the height itself.
    let fine = |k: usize| -> Option<Vec<Vec2>> {
        let p = pieces.get(k)?;
        let wall = walls.get(p.wall)?;
        (0..=LOOP_PARTS)
            .map(|q| {
                let v = p.v.0 + (p.v.1 - p.v.0) * (q as f64 / LOOP_PARTS as f64);
                Some(at_height(wall, v, level, c)?.1)
            })
            .collect()
    };
    let Some(lines) = on.iter().map(|k| fine(*k)).collect::<Option<Vec<_>>>() else {
        return width;
    };
    let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
        return width;
    };
    // Where the first piece and the last cross on these chords; between them the loop.
    let chords = |l: &[Vec2]| -> Vec<[Vec2; 2]> {
        l.iter()
            .zip(l.iter().skip(1))
            .map(|(a, b)| [*a, *b])
            .collect()
    };
    let (from, to) = (chords(first), chords(last));
    let crossing = from.iter().enumerate().find_map(|(a, p)| {
        let b = to.iter().position(|q| chords_cross(*p, *q, 0.0))?;
        Some((a, b, *p, *to.get(b)?))
    });
    let Some((a, b, p, q)) = crossing else {
        return width;
    };
    let mut points = vec![p[0] + (p[1] - p[0]) * met(p, q)];
    points.extend(first.iter().skip(a + 1));
    for l in lines.iter().skip(1).take(lines.len().saturating_sub(2)) {
        points.extend(l.iter().skip(1));
    }
    points.extend(last.iter().take(b + 1));
    width_of(&points)
}

/// The walls in order round the outline: each wall's last line is the next one's first, within a few
/// `near`. `None` where they do not go round once.
fn in_order(walls: &[BSplineSurface], near: f64) -> Option<Vec<usize>> {
    let mut ends = Vec::new();
    for wall in walls {
        let domain = wall.natural_uv_domain();
        let (lo, hi) = (domain.min(), domain.max());
        let line = |v: f64| -> Option<[Vec3; 2]> {
            Some([
                wall.evaluate_point(Vec2::new(lo.x, v)).ok()?,
                wall.evaluate_point(Vec2::new(hi.x, v)).ok()?,
            ])
        };
        ends.push((line(lo.y)?, line(hi.y)?));
    }
    let gap = |a: &[Vec3; 2], b: &[Vec3; 2]| (a[0] - b[0]).length().max((a[1] - b[1]).length());
    let mut order = vec![0];
    let mut left: Vec<usize> = (1..walls.len()).collect();
    let mut last = &ends.first()?.1;
    while !left.is_empty() {
        let (at, _) = left
            .iter()
            .enumerate()
            .filter_map(|(k, w)| Some((k, gap(last, &ends.get(*w)?.0))))
            .filter(|(_, d)| *d <= 4.0 * near)
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        let w = left.swap_remove(at);
        order.push(w);
        last = &ends.get(w)?.1;
    }
    (gap(last, &ends.first()?.0) <= 4.0 * near).then_some(order)
}

/// Whether two of the walls `walls` of a loft's skin, or two parts of one, are proved to pass
/// through each other (see the module notes) more than `near` deep, and whether that spoils the
/// part. [`Crossing::None`] where they are not, and where the end sections are not
/// parallel planes.
///
/// # Errors
/// A cancel.
pub(crate) fn walls_cross(k: &Kernel, walls: &[BSplineSurface], near: f64) -> Result<Crossing> {
    let Some(level) = Level::of(walls, near) else {
        return Ok(Crossing::None);
    };
    let Some(order) = in_order(walls, near) else {
        return Ok(Crossing::None);
    };
    // The spans, and so the pieces, in order round the outline.
    let mut spans = Vec::new();
    for wall in order {
        let Some(s) = walls.get(wall) else {
            continue;
        };
        let (knots, _) = s.knots(SurfParamType::V, None)?;
        for (a, b) in knots.iter().zip(knots.iter().skip(1)) {
            if a < b {
                spans.push((wall, *a, *b));
            }
        }
    }
    if spans.is_empty() || spans.len() > MOST_SPANS {
        return Ok(Crossing::None);
    }
    let parts = (PIECES / spans.len()).clamp(FEWEST_PIECES, MOST_PIECES);
    let mut pieces = Vec::new();
    for (wall, a, b) in spans {
        let at = |i: usize| {
            if i == parts {
                b
            } else {
                a + (b - a) * (i as f64 / parts as f64)
            }
        };
        pieces.extend((0..parts).map(|i| Piece {
            wall,
            v: (at(i), at(i + 1)),
        }));
    }
    // Each piece's line at its start, and at its end, as points from the first section to the last.
    let line = |p: &Piece, v: f64| -> Option<Line> {
        let wall = walls.get(p.wall)?;
        let domain = wall.natural_uv_domain();
        let (lo, hi) = (domain.min().x, domain.max().x);
        (0..=HEIGHTS)
            .map(|i| {
                let u = lo + (hi - lo) * (i as f64 / HEIGHTS as f64);
                let q = wall.evaluate_point(Vec2::new(u, v)).ok()?;
                Some((level.height(q), level.flat(q)))
            })
            .collect()
    };
    let mut lines: Vec<[Line; 2]> = Vec::new();
    let mut before: Option<Piece> = None;
    for p in &pieces {
        k.check_cancelled(OP)?;
        // The line two pieces share is made once.
        let same = before.is_some_and(|q| q.wall == p.wall && q.v.1 == p.v.0);
        let start = match lines.last() {
            Some([_, end]) if same => Some(end.clone()),
            _ => line(p, p.v.0),
        };
        let (Some(start), Some(end)) = (start, line(p, p.v.1)) else {
            return Ok(Crossing::None);
        };
        lines.push([start, end]);
        before = Some(*p);
    }
    let on = |l: &[(f64, Vec2)], c: f64| {
        l.iter()
            .zip(l.iter().skip(1))
            .find(|(a, b)| a.0 <= c && c < b.0)
            .map(|(a, b)| a.1 + (b.1 - a.1) * ((c - a.0) / (b.0 - a.0)))
    };
    let enough = sliver_width(walls).max(near);
    let mut widest: Option<Sliver> = None;
    let mut places = 0;
    for i in 0..HEIGHTS {
        k.check_cancelled(OP)?;
        let c = level.top * (i as f64 + HEIGHT_OFFSET) / HEIGHTS as f64;
        // The pieces' chords at this height, by where they start along the sections' long way.
        let Some(starts) = lines
            .iter()
            .map(|[start, _]| on(start, c))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let mut chords: Vec<(f64, f64, [Vec2; 2], usize, Piece)> = lines
            .iter()
            .zip(&pieces)
            .enumerate()
            .filter_map(|(i, ([start, end], piece))| {
                let (p, q) = (on(start, c)?, on(end, c)?);
                Some((p.x.min(q.x), p.x.max(q.x), [p, q], i, *piece))
            })
            .collect();
        chords.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (j, (_, reach, a, ia, pa)) in chords.iter().enumerate() {
            for (from, _, b, ib, pb) in chords.iter().skip(j + 1) {
                if from > reach {
                    break;
                }
                // Pieces one after the other share an end.
                let beside = pa.wall == pb.wall && (pa.v.1 == pb.v.0 || pb.v.1 == pa.v.0);
                if beside || !chords_cross(*a, *b, 0.0) {
                    continue;
                }
                if let Some(at) = proved(walls, (*pa, *pb), &level, c, near) {
                    let both = (*ia.min(ib), *ia.max(ib));
                    let width = loop_width(walls, &pieces, &starts, both, at, (&level, c), enough);
                    if width > enough {
                        return Ok(Crossing::Spoiled);
                    }
                    if widest.is_none_or(|s: Sliver| s.width < width) {
                        widest = Some(Sliver {
                            at: level.point(at, c),
                            width,
                        });
                    }
                }
                places += 1;
                if places >= MOST_PLACES {
                    return Ok(widest.map_or(Crossing::None, Crossing::Sliver));
                }
            }
        }
    }
    Ok(widest.map_or(Crossing::None, Crossing::Sliver))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Four times the area over the length round: of a rectangle 10 by 0.1, 2 / 10.1; of a wedge 10
    /// long, nearly its height at the wide end, 0.1; either way round.
    #[test]
    fn a_loops_width_is_that_of_its_narrow_side() {
        let points =
            |p: &[[f64; 2]]| -> Vec<Vec2> { p.iter().map(|[x, y]| Vec2::new(*x, *y)).collect() };
        let mut strip = points(&[[5.0, 3.0], [15.0, 3.0], [15.0, 3.1], [5.0, 3.1]]);
        assert!((width_of(&strip) - 2.0 / 10.1).abs() < 1e-12);
        strip.reverse();
        assert!((width_of(&strip) - 2.0 / 10.1).abs() < 1e-12);
        let wedge = points(&[[0.0, 0.0], [10.0, 0.0], [10.0, 0.1]]);
        assert!((width_of(&wedge) - 0.1).abs() < 1e-3);
        assert!(width_of(&[]) == 0.0);
    }
}
