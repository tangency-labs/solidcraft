//! Not upstream: whether the walls of a loft's skin pass through each other between two parallel
//! end sections, proved on the skin's own surfaces (through any number of sections, with any
//! ends).
//!
//! | Rust            | Upstream |
//! |-----------------|----------|
//! | [`walls_cross`] | (none)   |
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
/// How often the bracket of `u` about a piece's points at a height is widened, twice as wide each
/// time, and its least width as a share of the wall's.
const WIDENINGS: usize = 12;
const LEAST_BRACKET: f64 = 1e-7;
/// The halvings that find where a line has a height: past the last bit of its parameter.
const HALVINGS: usize = 60;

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
    let at = |u: f64, v: f64| wall.evaluate_point(Vec2::new(u, v)).ok();
    let end = |v: f64| -> Option<(f64, Vec2)> {
        let (mut below, mut above) = (lo, hi);
        for _ in 0..HALVINGS {
            let mid = 0.5 * (below + above);
            if level.height(at(mid, v)?) < c {
                below = mid;
            } else {
                above = mid;
            }
        }
        let u = 0.5 * (below + above);
        Some((u, level.flat(at(u, v)?)))
    };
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

/// Whether the pieces `a` and `b`, whose chords seem to cross at the height `c`, are proved to:
/// on shorter and shorter pieces about that place.
fn proved(
    walls: &[BSplineSurface],
    (mut a, mut b): (Piece, Piece),
    level: &Level,
    c: f64,
    near: f64,
) -> bool {
    let path = |p: Piece| strip(walls.get(p.wall)?, p.v, level, c);
    // How far along the ends `p` the line through `q` is met.
    let share = |p: [Vec2; 2], q: [Vec2; 2]| {
        let side = |r: Vec2| cross2(q[1] - q[0], r - q[0]);
        let (from, to) = (side(p[0]), side(p[1]));
        let t = from / (from - to);
        if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.5
        }
    };
    let shorter = |p: Piece, t: f64| {
        let (v0, v1) = p.v;
        let (mid, half) = (v0 + (v1 - v0) * t, (v1 - v0) * KEPT);
        Piece {
            wall: p.wall,
            v: ((mid - half).max(v0), (mid + half).min(v1)),
        }
    };
    for _ in 0..CUTS {
        let Some((pa, pb)) = path(a).zip(path(b)) else {
            return false;
        };
        if chords_cross(pa.ends, pb.ends, pa.off + pb.off + near) {
            return true;
        }
        let (ta, tb) = (share(pa.ends, pb.ends), share(pb.ends, pa.ends));
        (a, b) = (shorter(a, ta), shorter(b, tb));
    }
    false
}

/// Whether two of the walls `walls` of a loft's skin, or two parts of one, are proved to pass
/// through each other (see the module notes), more than `near` deep. `false` where they are not,
/// and where the end sections are not parallel planes.
///
/// # Errors
/// A cancel.
pub(crate) fn walls_cross(k: &Kernel, walls: &[BSplineSurface], near: f64) -> Result<bool> {
    let Some(level) = Level::of(walls, near) else {
        return Ok(false);
    };
    let mut spans = Vec::new();
    for (wall, s) in walls.iter().enumerate() {
        let (knots, _) = s.knots(SurfParamType::V, None)?;
        for (a, b) in knots.iter().zip(knots.iter().skip(1)) {
            if a < b {
                spans.push((wall, *a, *b));
            }
        }
    }
    if spans.is_empty() || spans.len() > MOST_SPANS {
        return Ok(false);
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
            return Ok(false);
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
    let mut places = 0;
    for i in 0..HEIGHTS {
        k.check_cancelled(OP)?;
        let c = level.top * (i as f64 + HEIGHT_OFFSET) / HEIGHTS as f64;
        // The pieces' chords at this height, by where they start along the sections' long way.
        let mut chords: Vec<(f64, f64, [Vec2; 2], Piece)> = lines
            .iter()
            .zip(&pieces)
            .filter_map(|([start, end], piece)| {
                let (p, q) = (on(start, c)?, on(end, c)?);
                Some((p.x.min(q.x), p.x.max(q.x), [p, q], *piece))
            })
            .collect();
        chords.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (j, (_, reach, a, pa)) in chords.iter().enumerate() {
            for (from, _, b, pb) in chords.iter().skip(j + 1) {
                if from > reach {
                    break;
                }
                // Pieces one after the other share an end.
                let beside = pa.wall == pb.wall && (pa.v.1 == pb.v.0 || pb.v.1 == pa.v.0);
                if beside || !chords_cross(*a, *b, 0.0) {
                    continue;
                }
                if proved(walls, (*pa, *pb), &level, c, near) {
                    return Ok(true);
                }
                places += 1;
                if places >= MOST_PLACES {
                    return Ok(false);
                }
            }
        }
    }
    Ok(false)
}
