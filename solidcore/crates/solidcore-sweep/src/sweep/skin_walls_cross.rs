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
//! the hull of the piece's control points, and so does its image in the hull of theirs under any
//! linear map: slid back along the way the wall leans, by as much as it leans from the height `c`,
//! the control points come close to the path, which that slide leaves where it is. So the path is
//! no further from the line through its ends than the furthest of the points so slid ([`strip`]).
//!
//! **The proof.** Two such paths, of two different pieces, have a point in common where the ends of
//! each lie on both sides of the other's line, further from it than both paths may be from
//! theirs ([`chords_cross`]): each then goes across the strip the other goes along. The two walls
//! meet there at one height, away from any corner or edge they share (a shared end lies on both
//! lines).
//!
//! **Where to look.** The skin is cut at [`HEIGHTS`] steps of height. Between two of them a piece's
//! chord is taken to move straight from the one to the other, and two chords so moving cross from
//! the time an end of one passes the other's line to the time an end does again: the roots of
//! quadratics ([`crossing_time`]), so a crossing much shorter than a step is seen too. About such a
//! time the pieces and the step are taken shorter and shorter, on the walls themselves, till the
//! crossing is proved there or gone ([`proved`]). Nothing is judged by the chords alone: a place
//! counts if the proof holds there, else not. So a crossing can be missed, and is then built as
//! before; a skin whose walls stay apart is never refused.
//!
//! Every point and bound is taken from the surfaces as made, so nothing is assumed of how the skin
//! spaces its walls along the profile: beside a tangent joint, on a wide arc or on a run of several
//! pieces, where the judgement before the skin is made ([`crate::sweep::loft_sections`]) needs a
//! margin.
//!
//! **How large.** Two walls that pass through each other cut a loop off the outline at that height,
//! and the loop's width says how much of the part is wrong: four times its area over its
//! length round, which of a narrow wedge is its height at the wide end. Where the outline crosses
//! itself more than once, as where one arm of it runs a little into another, the loop goes over from
//! the one wall to the other at every crossing ([`loops`]): so it goes round the overlap, not round
//! all that lies between the arms. It is measured on the outline as sampled ([`loop_width`]): that
//! they cross is proved, how far is not. Walls whose
//! widest loop is wider than [`SLIVER_SHARE`] of the skin's size spoil the part, and the loft is
//! refused. A narrower one is a sliver: the loft is made, and the sliver noted for the caller to
//! say ([`take_loft_sliver`]). A loop that fits through a gap of less than [`TURNED_PIECE`]
//! ([`gap_through`]) is neither: nobody can see it, and the loft is made as if the walls did not
//! cross.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Vec2, Vec3};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::prism::profile::cross2;
use crate::sweep::api_surfaces::TURNED_PIECE;
use crate::sweep::loft_sections::crossing::chords_cross;

const OP: &str = "sweep::skin_walls_cross::walls_cross";

/// Into how many steps of height the walls are cut, evenly from the first section to the last.
const HEIGHTS: usize = 32;
/// The fewest and the most pieces a wall's span along the profile is looked at in, and how many
/// the walls of a skin have together, where that leaves each span between the two.
const FEWEST_PIECES: usize = 2;
const MOST_PIECES: usize = 8;
const PIECES: usize = 4096;
/// The most spans a skin is judged with.
const MOST_SPANS: usize = 8192;
/// How many times two pieces and the heights about the place where they seem to cross are taken
/// shorter, the share of a piece's length kept on either side of it, and the heights kept on either
/// side as a multiple of the time the chords crossed.
const CUTS: usize = 8;
const KEPT: f64 = 0.2;
const TIMES_KEPT: f64 = 2.0;
/// The least time two chords are taken to cross for, as a share of the step.
const LEAST_TIME: f64 = 1e-3;
/// The most places looked at closely.
const MOST_PLACES: usize = 256;
/// The widest loop two walls that cross may cut off, as a share of the size of the skin (the diagonal
/// of its box), for the loft to be made: ten times how far a mesh of the standard export quality may
/// stand off a body of that size (`MeshQuality::Standard` of the app's export), 0.2 mm on 100 mm.
///
/// Measured on lofts 0.72.0 made with crossed walls, by what it could still do with them: up to
/// this width, of 467 a cut through or beside the place or a hole down it failed in 17; past it, of
/// 775, in 501. On lofts whose walls stay apart the same cuts failed in none of 295. All but three
/// had a closed mesh. (Measured by the loop to one side of a crossing alone; by [`loops`] about one
/// in eleven of the wider ones is a narrow overlap.)
const SLIVER_SHARE: f64 = 2e-3;
/// Into how many each piece of a narrow loop is cut to measure it, and the most pieces of a loop
/// measured so. A loop past them, or [`CLEARLY_WIDER`] times the width that makes a sliver, is taken
/// as the outline's chords have it.
const LOOP_PARTS: usize = 6;
const MOST_LOOP_PIECES: usize = 64;
const CLEARLY_WIDER: f64 = 3.0;
/// How often the bracket of `u` about a piece's points at a height is widened, twice as wide each
/// time, and its least width as a share of the wall's.
const WIDENINGS: usize = 24;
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
    // Between two ends at one `u` the height may still vary with the weights.
    let mid = 0.5 * (v.0 + v.1);
    let (um, _) = end(mid)?;
    let (_, way) = Vec3::from(q - p).length_and_unit()?;
    let way = Vec2::new(way.x, way.y);
    let (least, most) = (u0.min(u1).min(um), u0.max(u1).max(um));
    let bow = (um - 0.5 * (u0 + u1)).abs();
    let mut wide = (0.2 * (u1 - u0).abs())
        .max(0.4 * bow)
        .max(LEAST_BRACKET * (hi - lo));
    for _ in 0..WIDENINGS {
        let (ua, ub) = ((least - wide).max(lo), (most + wide).min(hi));
        let (rows, slack) = wall.piece_points(&Extent2d::from_bounds(ua, v.0, ub, v.1))?;
        let slack = 2.0 * slack;
        let under = rows.first()?.iter().all(|p| level.height(*p) < c - slack);
        let over = rows.last()?.iter().all(|p| level.height(*p) > c + slack);
        if under && over {
            // How far the wall goes sideways for each unit of height, at the piece's middle.
            let at = |u: f64| wall.evaluate_point(Vec2::new(u, mid)).ok();
            let (from, to) = (at(ua)?, at(ub)?);
            let lean = (level.flat(to) - level.flat(from))
                * (1.0 / (level.height(to) - level.height(from)));
            let size = Vec3::from(lean).length();
            if !size.is_finite() {
                return None;
            }
            let off = rows
                .iter()
                .flatten()
                .map(|r| {
                    let slid = level.flat(*r) - lean * (level.height(*r) - c);
                    cross2(way, slid - p).abs()
                })
                .fold(0.0, f64::max);
            return Some(Strip {
                ends: [p, q],
                off: off + slack * (1.0 + size),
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

/// The longest time two chords cross for as they move, their ends each straight from `p[0]` to `p[1]`
/// and from `q[0]` to `q[1]`, in the time from 0 to 1: its length and its middle.
fn crossing_time(p: [[Vec2; 2]; 2], q: [[Vec2; 2]; 2]) -> Option<(f64, f64)> {
    let at = |m: [[Vec2; 2]; 2], t: f64| {
        let [[a0, b0], [a1, b1]] = m;
        [a0 + (a1 - a0) * t, b0 + (b1 - b0) * t]
    };
    let mut times = vec![0.0, 1.0];
    // The chords begin or cease to cross only where an end of one is on the other's line: a
    // quadratic in the time, by its values at 0, 1/2 and 1.
    let mut meets = |line: [[Vec2; 2]; 2], point: &dyn Fn(f64) -> Vec2| {
        let side = |t: f64| {
            let [a, b] = at(line, t);
            cross2(b - a, point(t) - a)
        };
        let (from, half, to) = (side(0.0), side(0.5), side(1.0));
        let a = 2.0 * (from + to - 2.0 * half);
        let b = to - from - a;
        let room = b * b - 4.0 * a * from;
        if room >= 0.0 {
            let r = -0.5 * (b + room.sqrt().copysign(b));
            times.extend([r / a, from / r]);
        }
    };
    for end in [0, 1] {
        let of = |m: [[Vec2; 2]; 2], t: f64| {
            let [a, b] = at(m, t);
            if end == 0 {
                a
            } else {
                b
            }
        };
        meets(p, &|t| of(q, t));
        meets(q, &|t| of(p, t));
    }
    times.retain(|t| (0.0..=1.0).contains(t));
    times.sort_by(f64::total_cmp);
    times
        .iter()
        .zip(times.iter().skip(1))
        .map(|(from, to)| (to - from, 0.5 * (from + to)))
        .filter(|&(long, mid)| long > 0.0 && chords_cross(at(p, mid), at(q, mid), 0.0))
        .max_by(|a, b| a.0.total_cmp(&b.0))
}

/// Where the pieces `a` and `b`, whose chords seem to cross at the height `c` for a range `long` of
/// heights, are proved to by more than `near`: the height and the place, on shorter and shorter
/// pieces about it.
fn proved(
    walls: &[BSplineSurface],
    (mut a, mut b): (Piece, Piece),
    level: &Level,
    (mut c, mut long): (f64, f64),
    near: f64,
) -> Option<(f64, Vec2)> {
    let path = |p: Piece, c: f64| strip(walls.get(p.wall)?, p.v, level, c);
    let ends = |p: Piece, c: f64| -> Option<[Vec2; 2]> {
        let wall = walls.get(p.wall)?;
        Some([
            at_height(wall, p.v.0, level, c)?.1,
            at_height(wall, p.v.1, level, c)?.1,
        ])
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
        if let Some((pa, pb)) = path(a, c).zip(path(b, c)) {
            if chords_cross(pa.ends, pb.ends, pa.off + pb.off + near) {
                let [from, to] = pa.ends;
                return Some((c, from + (to - from) * met(pa.ends, pb.ends)));
            }
        }
        let (low, high) = (
            (c - TIMES_KEPT * long).max(0.0),
            (c + TIMES_KEPT * long).min(level.top),
        );
        let (time, mid) = crossing_time(
            [ends(a, low)?, ends(a, high)?],
            [ends(b, low)?, ends(b, high)?],
        )?;
        c = low + (high - low) * mid;
        long = (high - low) * time.max(LEAST_TIME);
        let (on_a, on_b) = (ends(a, c)?, ends(b, c)?);
        (a, b) = (shorter(a, met(on_a, on_b)), shorter(b, met(on_b, on_a)));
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

/// The narrowest gap all of `points` fit through, of any direction: the least width of their hull,
/// which has a side along the gap.
fn gap_through(points: &[Vec2]) -> f64 {
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    // The hull's lower side from left to right, then its upper side from right to left.
    let half = |along: Vec<Vec2>| {
        let mut side: Vec<Vec2> = Vec::new();
        for p in along {
            while let [.., a, b] = side.as_slice() {
                if cross2(*b - *a, p - *a) > 0.0 {
                    break;
                }
                side.pop();
            }
            side.push(p);
        }
        side
    };
    let mut hull = half(sorted.clone());
    hull.pop();
    hull.extend(half(sorted.into_iter().rev().collect()));
    let least = hull
        .iter()
        .zip(hull.iter().skip(1))
        .filter_map(|(a, b)| {
            let (long, _) = Vec3::from(*b - *a).length_and_unit()?;
            let off = |p: &Vec2| cross2(*b - *a, *p - *a).abs() / long;
            Some(hull.iter().map(off).fold(0.0, f64::max))
        })
        .fold(f64::INFINITY, f64::min);
    if least.is_finite() {
        least
    } else {
        0.0
    }
}

/// A loop of an outline that crosses itself ([`loops`]).
struct Loop {
    /// Its width ([`width_of`]).
    width: f64,
    /// The narrowest gap it fits through ([`gap_through`]).
    gap: f64,
    /// The chords it runs on.
    on: Vec<usize>,
}

/// A place on a closed outline of points: the chord it is on, numbered as its first point, and the
/// share of the chord before it.
type Place = (usize, f64);

/// Where the chords of the closed outline through `points` cross each other, on each of the two.
fn crossings(points: &[Vec2]) -> Vec<[Place; 2]> {
    let next = points.iter().cycle().skip(1);
    let low = |c: &[Vec2; 2]| c[0].x.min(c[1].x);
    let mut chords: Vec<(usize, [Vec2; 2])> = points
        .iter()
        .zip(next)
        .map(|(a, b)| [*a, *b])
        .enumerate()
        .collect();
    chords.sort_by(|a, b| low(&a.1).total_cmp(&low(&b.1)));
    let mut out = Vec::new();
    for (k, (i, p)) in chords.iter().enumerate() {
        let right = p[0].x.max(p[1].x);
        for (j, q) in chords.iter().skip(k + 1) {
            if low(q) > right {
                break;
            }
            if chords_cross(*p, *q, 0.0) {
                out.push([(*i, met(*p, *q)), (*j, met(*q, *p))]);
            }
        }
    }
    out
}

/// The two loops of the closed outline through `points` that meet at the crossing `from` of
/// `crossings`: from there on along the one chord and
/// along the other, going over to the other chord at every crossing met, till back. One of the two
/// goes round what the crossing makes wrong.
fn loops(points: &[Vec2], crossings: &[[Place; 2]], from: usize) -> Option<[Loop; 2]> {
    // On each chord its crossings in order, each with its number and its place on the other chord.
    let mut on: BTreeMap<usize, Vec<(f64, usize, Place)>> = BTreeMap::new();
    for (x, &[a, b]) in crossings.iter().enumerate() {
        on.entry(a.0).or_default().push((a.1, x, b));
        on.entry(b.0).or_default().push((b.1, x, a));
    }
    for met in on.values_mut() {
        met.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let n = points.len();
    let at = |(k, share): Place| -> Option<Vec2> {
        let (a, b) = (*points.get(k)?, *points.get((k + 1) % n)?);
        Some(a + (b - a) * share)
    };
    let round = |start: Place| -> Loop {
        let (mut k, mut share) = start;
        let mut out: Vec<Vec2> = at(start).into_iter().collect();
        let mut used = vec![k];
        for _ in 0..4 * (n + crossings.len()) {
            let ahead = on.get(&k).and_then(|met| met.iter().find(|m| m.0 > share));
            match ahead {
                Some(&(_, x, _)) if x == from => break,
                Some(&(here, _, other)) => {
                    out.extend(at((k, here)));
                    (k, share) = other;
                }
                None => {
                    (k, share) = ((k + 1) % n, -1.0);
                    out.extend(points.get(k));
                }
            }
            used.push(k);
        }
        Loop {
            width: width_of(&out),
            gap: gap_through(&out),
            on: used,
        }
    };
    crossings.get(from).map(|[a, b]| [round(*a), round(*b)])
}

/// The narrower of the two [`loops`].
fn narrower(points: &[Vec2], crossings: &[[Place; 2]], from: usize) -> Option<Loop> {
    loops(points, crossings, from).map(|[a, b]| if a.width <= b.width { a } else { b })
}

/// The width of the loop, and the narrowest gap it fits through, that the crossing of the pieces `i`
/// and `j` (`i` before `j`) cuts off the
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
) -> (f64, f64) {
    let share = |k: usize| -> f64 {
        let ends = starts.get(k).zip(starts.get((k + 1) % starts.len()));
        ends.map_or(0.5, |(a, b)| {
            let (along, d) = (*b - *a, at - *a);
            let share = (d.x * along.x + d.y * along.y) / (along.x * along.x + along.y * along.y);
            if share.is_finite() {
                share.clamp(0.0, 1.0)
            } else {
                0.5
            }
        })
    };
    // The proved crossing at its own place, whether or not these chords cross there.
    let mut found = crossings(starts);
    found.retain(|[a, b]| (a.0.min(b.0), a.0.max(b.0)) != (i, j));
    found.push([(i, share(i)), (j, share(j))]);
    let Some(Loop { width, gap, on }) = narrower(starts, &found, found.len() - 1) else {
        return (0.0, 0.0);
    };
    let on: BTreeSet<usize> = on.into_iter().collect();
    if width > CLEARLY_WIDER * enough || on.len() > MOST_LOOP_PIECES {
        return (width, gap);
    }
    // The same outline with the loop's pieces on finer chords, each point at the height itself.
    let fine = |k: usize| -> Option<Vec<Vec2>> {
        let p = pieces.get(k)?;
        let wall = walls.get(p.wall)?;
        (0..LOOP_PARTS)
            .map(|q| {
                let v = p.v.0 + (p.v.1 - p.v.0) * (q as f64 / LOOP_PARTS as f64);
                Some(at_height(wall, v, level, c)?.1)
            })
            .collect()
    };
    let (mut points, mut piece_of) = (Vec::new(), Vec::new());
    for (k, start) in starts.iter().enumerate() {
        if on.contains(&k) {
            let Some(line) = fine(k) else {
                return (width, gap);
            };
            points.extend(line);
            piece_of.extend([k; LOOP_PARTS]);
        } else {
            points.push(*start);
            piece_of.push(k);
        }
    }
    let found = crossings(&points);
    let piece = |place: &Place| piece_of.get(place.0).copied();
    found
        .iter()
        .position(|[a, b]| {
            let two = (piece(a), piece(b));
            two == (Some(i), Some(j)) || two == (Some(j), Some(i))
        })
        .and_then(|from| narrower(&points, &found, from))
        .map_or((width, gap), |l| (l.width, l.gap))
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

/// A piece's chord as it moves from one step of height to the next, and the box it moves in.
struct Moving {
    piece: usize,
    /// The chord at the lower height and at the higher.
    chords: [[Vec2; 2]; 2],
    x: (f64, f64),
    y: (f64, f64),
}

impl Moving {
    /// `None` for a point that is not finite.
    fn new(piece: usize, chords: [[Vec2; 2]; 2]) -> Option<Moving> {
        let within = |of: &dyn Fn(Vec2) -> f64| {
            chords
                .iter()
                .flatten()
                .map(|p| of(*p))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                    (lo.min(v), hi.max(v))
                })
        };
        let (x, y) = (within(&|p: Vec2| p.x), within(&|p: Vec2| p.y));
        [x.0, x.1, y.0, y.1]
            .iter()
            .all(|v| v.is_finite())
            .then_some(Moving {
                piece,
                chords,
                x,
                y,
            })
    }
}

/// Whether two of the walls `walls` of a loft's skin, or two parts of one, are proved to pass
/// through each other (see the module notes) more than `near` deep and so far that it can be seen
/// ([`TURNED_PIECE`]), and whether that spoils the part. [`Crossing::None`] where they are not, and where the end sections are not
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
    // Each piece's start and end at every step of height.
    let steps: Vec<f64> = (0..=HEIGHTS)
        .map(|i| level.top * (i as f64 / HEIGHTS as f64))
        .collect();
    let at_steps = |l: &Line| -> Option<Vec<Vec2>> {
        let (first, last) = (l.first()?, l.last()?);
        steps
            .iter()
            .map(|c| {
                if *c <= first.0 {
                    Some(first.1)
                } else if *c >= last.0 {
                    Some(last.1)
                } else {
                    on(l, *c)
                }
            })
            .collect()
    };
    let moved: Option<Vec<[Vec<Vec2>; 2]>> = lines
        .iter()
        .map(|[start, end]| Some([at_steps(start)?, at_steps(end)?]))
        .collect();
    let Some(moved) = moved else {
        return Ok(Crossing::None);
    };
    let enough = sliver_width(walls).max(near);
    let mut widest: Option<Sliver> = None;
    let mut places = 0;
    for (i, (low, high)) in steps.iter().zip(steps.iter().skip(1)).enumerate() {
        k.check_cancelled(OP)?;
        // Each piece's chord at both heights with the box it moves in, by where that starts along
        // the sections' long way.
        let mut chords: Vec<Moving> = moved
            .iter()
            .enumerate()
            .filter_map(|(piece, [start, end])| {
                Moving::new(
                    piece,
                    [
                        [*start.get(i)?, *end.get(i)?],
                        [*start.get(i + 1)?, *end.get(i + 1)?],
                    ],
                )
            })
            .collect();
        chords.sort_by(|a, b| a.x.0.total_cmp(&b.x.0));
        for (j, a) in chords.iter().enumerate() {
            for b in chords.iter().skip(j + 1) {
                if b.x.0 > a.x.1 {
                    break;
                }
                if b.y.0 > a.y.1 || a.y.0 > b.y.1 {
                    continue;
                }
                let (Some(pa), Some(pb)) = (pieces.get(a.piece), pieces.get(b.piece)) else {
                    continue;
                };
                // Pieces one after the other share an end.
                let beside = pa.wall == pb.wall && (pa.v.1 == pb.v.0 || pb.v.1 == pa.v.0);
                if beside {
                    continue;
                }
                let Some((time, mid)) = crossing_time(a.chords, b.chords) else {
                    continue;
                };
                places += 1;
                if places > MOST_PLACES {
                    return Ok(widest.map_or(Crossing::None, Crossing::Sliver));
                }
                let step = high - low;
                let about = (low + step * mid, step * time.max(LEAST_TIME));
                let Some((c, at)) = proved(walls, (*pa, *pb), &level, about, near) else {
                    continue;
                };
                let Some(starts) = lines
                    .iter()
                    .map(|[start, _]| on(start, c))
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                let both = (a.piece.min(b.piece), a.piece.max(b.piece));
                let (width, gap) =
                    loop_width(walls, &pieces, &starts, both, at, (&level, c), enough);
                if gap < TURNED_PIECE {
                    continue;
                }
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
        }
    }
    Ok(widest.map_or(Crossing::None, Crossing::Sliver))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Two chords 2 long, one lying still on the x axis about 0 and one square to it that goes
    /// from 3 to its left to 3 to its right: they cross while it is over the first, for a third of
    /// the time about its middle. Passing by above, they do not; still and crossing, they do all
    /// the time.
    #[test]
    fn two_moving_chords_cross_while_one_is_over_the_other() {
        let v = Vec2::new;
        let still = [[v(-1.0, 0.0), v(1.0, 0.0)]; 2];
        let square = |x: f64, y: f64| [v(x, y - 1.0), v(x, y + 1.0)];
        let (time, mid) = crossing_time(still, [square(-3.0, 0.0), square(3.0, 0.0)]).unwrap();
        assert!((time - 1.0 / 3.0).abs() < 1e-12 && (mid - 0.5).abs() < 1e-12);
        assert!(crossing_time(still, [square(-3.0, 1.5), square(3.0, 1.5)]).is_none());
        let (time, mid) = crossing_time(still, [square(0.2, 0.1); 2]).unwrap();
        assert_eq!((time, mid), (1.0, 0.5));
    }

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
        assert_eq!(width_of(&[]), 0.0);
    }

    /// A strip 10 by 0.1 fits through 0.1, however it is turned, with points along its sides too; a
    /// triangle with a side of 6 and its corner 4 over the middle of it, its other sides 5, through
    /// its least height, 2 * 12 / 6 = 4.
    #[test]
    fn a_loop_fits_through_its_least_width() {
        let turned = |p: &[[f64; 2]]| -> Vec<Vec2> {
            p.iter()
                .map(|[x, y]| Vec2::new(0.6 * x - 0.8 * y, 0.8 * x + 0.6 * y))
                .collect()
        };
        let strip = [[0.0, 0.0], [4.0, 0.0], [10.0, 0.0], [10.0, 0.1], [0.0, 0.1]];
        assert!((gap_through(&turned(&strip)) - 0.1).abs() < 1e-12);
        let triangle = [[0.0, 0.0], [6.0, 0.0], [3.0, 4.0]];
        assert!((gap_through(&turned(&triangle)) - 4.0).abs() < 1e-12);
        assert_eq!(gap_through(&[]), 0.0);
        assert_eq!(gap_through(&turned(&[[1.0, 1.0], [2.0, 1.0]])), 0.0);
    }

    /// A C 40 by 30 whose two lips, 3 thick and one 1 lower, run 0.05 into each other: the outline
    /// crosses itself twice, and what it cuts off there is the overlap, 0.05 by 2, not the hollow of
    /// the C. A corner pushed through one wall crosses once and cuts off a triangle, whose other
    /// side is the rest of the outline.
    #[test]
    fn a_loop_goes_round_an_overlap_not_round_what_lies_between() {
        let points =
            |p: &[[f64; 2]]| -> Vec<Vec2> { p.iter().map(|[x, y]| Vec2::new(*x, *y)).collect() };
        let c = points(&[
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 29.0],
            [19.975, 29.0],
            [19.975, 26.0],
            [37.0, 26.0],
            [37.0, 3.0],
            [3.0, 3.0],
            [3.0, 27.0],
            [20.025, 27.0],
            [20.025, 30.0],
            [0.0, 30.0],
        ]);
        let found = crossings(&c);
        assert_eq!(found.len(), 2);
        for from in [0, 1] {
            let Loop { width, gap, .. } = narrower(&c, &found, from).unwrap();
            assert!((gap - 0.05).abs() < 1e-9, "{gap}");
            assert!((width - 4.0 * 0.05 * 2.0 / 4.1).abs() < 1e-9, "{width}");
        }
        // From (0, 0) to (10, 0), up, back past the first wall's end and down through it: the
        // crossing at (1, 0) cuts off the triangle (0, 0), (1, 0), (0, -1).
        let pushed = points(&[[0.0, 0.0], [10.0, 0.0], [10.0, 9.0], [0.0, -1.0]]);
        let found = crossings(&pushed);
        assert_eq!(found.len(), 1);
        let Loop { width, .. } = narrower(&pushed, &found, 0).unwrap();
        assert!((width - 2.0 / (2.0 + 2f64.sqrt())).abs() < 1e-9, "{width}");
    }
}
