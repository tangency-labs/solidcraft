//! The numbers a ruled strip along a chain of edges is checked and refined by, for the law
//! extension (a strip leaving the edges at a constant angle to their surface) and the ruled
//! surface it is built as. Each strip has an edge (its base curve) and a far edge, with one
//! parameter between them, joined by straight rulings.
//!
//! - The angle: the law extension's angle to the surface, `±`[`ANGLE_LIMIT`] (a right angle:
//!   perpendicular to the surface) at most, as the angle from the surface's normal a ruled
//!   surface takes ([`ruling_angle`]).
//! - Turning back: a flat strip whose rulings all run one way folds, however narrow it is, where
//!   its edge turns round against that way's side ([`turns_back`]).
//! - Folding: where the far edge runs against the edge (or stands still), the rulings between
//!   have crossed and the strip overlaps itself ([`folds`], [`strip_folds`] at
//!   [`FOLD_SAMPLES`] parameters).
//! - Closeness: a free far edge is fitted to its rulings' ends; it strays when it passes more
//!   than a tolerance ([`far_tolerance`]) from them at any of [`STRAY_SAMPLES`] parameters
//!   ([`strays`]; sampled only, no whole-span bound: see its notes). The edge's spans are then
//!   halved ([`crate::nurbs::knots::span_midpoints`]), at most [`MAX_HALVINGS`] times.
//! - The widest strip: how wide a strip may be before it folds ([`fold_limit`]), and whether a
//!   flat one runs into itself further along ([`flat_strip_crosses`]).
//! - A straight strip whose corners leave no length along its edge ([`cut_away`]).
//! - A copy: a strip whose rulings lie on a face beside its edge wherever they are beside it
//!   ([`ruling_copies_face`]: read at points of a ruling by [`ruling_on_face`], and proved
//!   between them).
//! - The face a strip leaves: along a chain, the one that carries on from the edge before it
//!   ([`nearest_normal`]); its directions are made unit by [`unit_direction`].
//! - The axis a round corner between two strips off two different faces turns about
//!   ([`corner_axis`]).
//! - Two strips that overlap at a corner ([`overlap`]) may both end where their rulings' ends meet
//!   ([`curves_meeting`]): exactly the strips cut there when they lie in one plane ([`in_one_plane`]), and
//!   otherwise as far off the strips their rulings sweep as [`tilt`] measures.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::eval::query::{bezier_spans, halves};
use crate::eval::vec::VecExt;
use crate::geom::vector3d::Vec3;
use crate::math::det;

mod face;

pub use face::{ruling_copies_face, Look, MOST_READS};

/// The largest law-extension angle (radians, either way): a right angle, where the strip stands
/// along the surface's normal (a perpendicular extension). An angle past it within
/// [`ANGLE_ROUNDING`] (a right angle typed in degrees and converted) is taken as the right angle.
pub const ANGLE_LIMIT: f64 = std::f64::consts::FRAC_PI_2;

/// How far past [`ANGLE_LIMIT`] (radians) an angle is still taken as the right angle: the
/// rounding of a right angle converted from degrees, with room to spare.
pub const ANGLE_ROUNDING: f64 = 1e-12;

/// How near its rulings' ends a law strip's far edge passes, in parts of the body's size and the
/// strip's length together ([`far_tolerance`]).
pub const FAR_TOLERANCE: f64 = 1e-5;

/// Parameters along a strip, ends included, where [`strip_folds`] compares its far edge with
/// its edge.
pub const FOLD_SAMPLES: usize = 64;

/// Parameters along a free strip, ends included, where [`strays`] measures its far edge against
/// its rulings' ends.
pub const STRAY_SAMPLES: usize = 64;

/// Most rounds of halving a free strip's spans while its far edge strays.
pub const MAX_HALVINGS: usize = 6;

/// The angle from the surface's normal, turned away from the face, that a ruled surface takes
/// for a law extension at `angle` to the surface (0: tangent to it, positive toward the side the
/// face's normal points to): `π/2 − angle`. `None` for an angle that is not finite or lies past
/// `±`[`ANGLE_LIMIT`] by more than [`ANGLE_ROUNDING`]; within it, the right angle itself (0 or
/// `π` from the normal: along it, or against it).
#[must_use]
pub fn ruling_angle(angle: f64) -> Option<f64> {
    (angle.is_finite() && angle.abs() <= ANGLE_LIMIT + ANGLE_ROUNDING)
        .then(|| std::f64::consts::FRAC_PI_2 - angle.clamp(-ANGLE_LIMIT, ANGLE_LIMIT))
}

/// How near its rulings' ends the far edge of a law strip `length` long, on a body of `size`,
/// must pass: [`FAR_TOLERANCE`] of the two together.
#[must_use]
pub fn far_tolerance(size: f64, length: f64) -> f64 {
    FAR_TOLERANCE * (size + length)
}

/// Whether a strip folds where its edge runs along `along` and its far edge, at the same
/// parameter, along `far`: the far edge does not run forward with the edge (its tangent's
/// component along the edge's is not positive, past rounding), so the rulings there have
/// crossed. A tangent that is not a number folds.
#[must_use]
pub fn folds(along: Vec3, far: Vec3) -> bool {
    let ahead = far.dot(along).partial_cmp(&(1e-9 * along.length_squared()));
    ahead != Some(std::cmp::Ordering::Greater)
}

/// Whether a strip folds anywhere at [`FOLD_SAMPLES`] parameters `f` from 0 to 1, `at(f)`
/// giving its edge's and its far edge's tangents there ([`folds`]). `None` where `at` cannot
/// evaluate one.
pub fn strip_folds(mut at: impl FnMut(f64) -> Option<(Vec3, Vec3)>) -> Option<bool> {
    for i in 0..=FOLD_SAMPLES {
        let (along, far) = at(i as f64 / FOLD_SAMPLES as f64)?;
        if folds(along, far) {
            return Some(true);
        }
    }
    Some(false)
}

/// Parameters in each span of an edge, ends included, where [`fold_limit`] reads its bend.
pub const BEND_SAMPLES: usize = 16;

/// Most rounds of narrowing down the tightest bend between two of [`BEND_SAMPLES`]' parameters,
/// and how near (in parts of the width) the widths at both sides come before it stops.
const BEND_ROUNDS: usize = 60;
const BEND_CLOSE: f64 = 1e-8;

/// The golden section: the part of a range each of those rounds keeps.
const GOLDEN: f64 = 0.618_033_988_749_894_9;

/// How far a ruling turns (radians, about) over one step of the differences [`turning`] takes:
/// far enough above rounding, and near enough that what they leave out (its fourth power) does
/// not show.
const TURN_STEP: f64 = 1e-3;

/// Neighbouring rulings cross where the edge's step square to them runs along their turn, within
/// this angle (its sine). Further off they pass each other at different heights, as the steps of
/// a spiral stair do at its axis, and the strip twists there but does not fold.
const CROSSING_ANGLE: f64 = 1e-3;

/// How wide a strip may be where its edge runs along `along` and its unit ruling turns by `turn`
/// (both by one parameter): at the width `w` the far edge runs along `along + w turn`, and the
/// strip folds there once that no longer runs forward with the edge ([`folds`]). Infinite where
/// the rulings spread or keep their distance.
#[must_use]
pub fn unfolded_width(along: Vec3, turn: Vec3) -> f64 {
    let closing = -turn.dot(along);
    if closing > 0.0 {
        along.length_squared() / closing
    } else {
        f64::INFINITY
    }
}

/// The unit ruling at `t` and its derivative there, from differences of fourth order inside
/// `a..=b`: central ones, or one-sided ones beside an end. Their step is shortened until the
/// ruling turns no more than about [`TURN_STEP`] over it, so a tight bend in a long span is read
/// as closely as a wide one. `None` where a ruling cannot be read.
fn turning(
    (a, b): (f64, f64),
    t: f64,
    ruling: &mut impl FnMut(f64) -> Option<Vec3>,
) -> Option<(Vec3, Vec3)> {
    let here = ruling(t)?;
    let toward = if t - a < b - t { 1.0 } else { -1.0 };
    let mut h = (b - a) * TURN_STEP;
    let mut next = ruling(t + toward * h)?;
    for _ in 0..40 {
        let turned = (next - here).length();
        if turned <= 1.5 * TURN_STEP {
            break;
        }
        h *= (TURN_STEP / turned).clamp(0.05, 0.5);
        next = ruling(t + toward * h)?;
    }
    let turn = if t - 2.0 * h >= a && t + 2.0 * h <= b {
        let back = ruling(t - toward * h)?;
        let (far, far_back) = (ruling(t + toward * 2.0 * h)?, ruling(t - toward * 2.0 * h)?);
        (next - back) * 8.0 - (far - far_back)
    } else {
        let mut on = |k: f64| ruling(t + toward * k * h);
        next * 48.0 - here * 25.0 - on(2.0)? * 36.0 + on(3.0)? * 16.0 - on(4.0)? * 3.0
    };
    Some((here, turn * (toward / (12.0 * h))))
}

/// How the rulings beside a parameter meet: the width they cross at ([`unfolded_width`]), and the
/// sine of the angle, with its side, by which they pass each other there instead of crossing.
fn meeting(along: Vec3, ruling: Vec3, turn: Vec3) -> (f64, f64) {
    let step = along - ruling * along.dot(ruling);
    let size = step.length() * turn.length();
    let apart = if size > 0.0 {
        step.cross(turn).dot(ruling) / size
    } else {
        0.0
    };
    (unfolded_width(step, turn), apart)
}

/// The widest strip an edge takes before it folds ([`unfolded_width`]) and the parameter where
/// the edge bends that tightly; an infinite width where neighbouring rulings cross nowhere
/// (they close in nowhere, or pass each other as on a spiral stair). `spans` are the edge's
/// parameter spans, `along(t)` its tangent (by its parameter) and `ruling(t)` its unit ruling at
/// `t`. `None` where one cannot be evaluated.
///
/// Each span is read on its own, just inside its ends: the curvature may jump from one to the
/// next, and a cubic's is often tightest there. On a twisted strip, neighbouring rulings cross
/// only where the side they pass each other on changes: those places are searched for too.
/// Sampled, not a certificate: a bend that is tight between two neighbouring parameters only is
/// missed.
pub fn fold_limit(
    spans: &[(f64, f64)],
    mut along: impl FnMut(f64) -> Option<Vec3>,
    mut ruling: impl FnMut(f64) -> Option<Vec3>,
) -> Option<(f64, f64)> {
    let mut least = (f64::INFINITY, spans.first().map_or(0.0, |s| s.0));
    for &(from, to) in spans {
        let inset = (to - from) * 1e-6;
        let (a, b) = (from + inset, to - inset);
        let mut read = |t: f64| {
            let (r, turn) = turning((a, b), t, &mut ruling)?;
            Some(meeting(along(t)?, r, turn))
        };
        let crossing = |(w, apart): (f64, f64)| {
            if apart.abs() <= CROSSING_ANGLE {
                w
            } else {
                f64::INFINITY
            }
        };
        let step = (b - a) / BEND_SAMPLES as f64;
        let mut here = (f64::INFINITY, a);
        let mut before: Option<(f64, (f64, f64))> = None;
        let mut widths = Vec::new();
        for i in 0..=BEND_SAMPLES {
            let t = (a + step * i as f64).min(b);
            let now = read(t)?;
            let w = crossing(now);
            widths.push(w);
            if w < here.0 {
                here = (w, t);
            }
            if let Some((mut lo, was)) = before {
                let passing = |m: (f64, f64)| m.0.is_finite() && m.1.abs() > CROSSING_ANGLE;
                if passing(was) && passing(now) && (was.1 > 0.0) != (now.1 > 0.0) {
                    let mut hi = t;
                    for _ in 0..BEND_ROUNDS {
                        let mid = 0.5 * (lo + hi);
                        let m = read(mid)?;
                        let w = crossing(m);
                        if w < here.0 {
                            here = (w, mid);
                        }
                        if m.1.abs() < CROSSING_ANGLE * 1e-3 {
                            break;
                        }
                        if (m.1 > 0.0) == (was.1 > 0.0) {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                }
            }
            before = Some((t, now));
        }
        if !here.0.is_finite() {
            continue;
        }
        // A bend that spreads over the parameters beside its tightest is not much tighter
        // between them: it can't set the limit where another span's is far tighter.
        let spread = widths
            .windows(3)
            .any(|w| w.iter().all(|w| *w <= 4.0 * here.0) && w.contains(&here.0));
        if spread && here.0 >= 2.0 * least.0 {
            continue;
        }
        // Golden sections between the parameters on either side.
        let (mut lo, mut hi) = ((here.1 - step).max(a), (here.1 + step).min(b));
        let (mut t0, mut t1) = (hi - (hi - lo) * GOLDEN, lo + (hi - lo) * GOLDEN);
        let (mut w0, mut w1) = (crossing(read(t0)?), crossing(read(t1)?));
        for _ in 0..BEND_ROUNDS {
            for found in [(w0, t0), (w1, t1)] {
                if found.0 < here.0 {
                    here = found;
                }
            }
            if w0.max(w1) <= here.0 * (1.0 + BEND_CLOSE) || !w0.min(w1).is_finite() {
                break;
            }
            if w0 < w1 {
                hi = t1;
                (t1, w1) = (t0, w0);
                t0 = hi - (hi - lo) * GOLDEN;
                w0 = crossing(read(t0)?);
            } else {
                lo = t0;
                (t0, w0) = (t1, w1);
                t1 = lo + (hi - lo) * GOLDEN;
                w1 = crossing(read(t1)?);
            }
        }
        if here.0 < least.0 {
            least = here;
        }
    }
    Some(least)
}

/// Whether a flat strip `width` wide runs into itself: `edge` the points of its edge and
/// `rulings` its unit rulings there, `along` and `across` two directions its plane holds (the
/// edge's and a ruling's). Its outline (the edge, the last ruling, the far edge back, the first
/// ruling) crosses itself where two pieces pass more than `tol` through each other, or where it
/// passes through itself at one of the points given. Pieces that only meet, touch or run along
/// each other do not count, so neither does a closed edge's strip along the ruling where it
/// starts and ends.
#[must_use]
pub fn flat_strip_crosses(
    edge: &[Vec3],
    rulings: &[Vec3],
    width: f64,
    along: Vec3,
    across: Vec3,
    tol: f64,
) -> bool {
    let (Some(&o), Some(x)) = (edge.first(), along.normalized()) else {
        return false;
    };
    let Some(y) = (across - x * across.dot(x)).normalized() else {
        return false;
    };
    let far = edge.iter().zip(rulings).rev().map(|(p, r)| *p + *r * width);
    let outline: Vec<[f64; 2]> = edge
        .iter()
        .copied()
        .chain(far)
        .map(|p| [(p - o).dot(x), (p - o).dot(y)])
        .collect();
    let next = outline.iter().skip(1).chain(outline.first());
    let mut pieces: Vec<Piece> = outline
        .iter()
        .zip(next)
        .enumerate()
        .map(|(at, (a, b))| Piece { at, a: *a, b: *b })
        .collect();
    let least = |p: &Piece| p.a[0].min(p.b[0]);
    pieces.sort_by(|p, q| least(p).total_cmp(&least(q)));
    pieces.iter().enumerate().any(|(i, p)| {
        let end = p.a[0].max(p.b[0]) + tol;
        pieces
            .iter()
            .skip(i + 1)
            .take_while(|q| least(q) <= end)
            .any(|q| {
                (p.parts(q, tol) && q.parts(p, tol))
                    || passes_at_start(&outline, p, q, tol)
                    || passes_at_start(&outline, q, p, tol)
            })
    })
}

/// Unit direction of `tangent`, or `None` when it is zero or non-finite.
#[must_use]
pub fn unit_tangent(tangent: Vec3) -> Option<Vec3> {
    let u = tangent.normalized()?;
    u.is_finite().then_some(u)
}

/// Whether `tangent` (an edge's traversal direction along the current chain) runs opposite to a
/// saved direction `saved` (`dot < 0`), indicating that the stitched ruled sheet should be turned
/// over to keep its side after an edge edit (solidcraft#43662). Zero or non-finite inputs never
/// request a flip.
#[must_use]
pub fn chain_tangent_reverses(tangent: Vec3, saved: Vec3) -> bool {
    let (Some(a), Some(b)) = (unit_tangent(tangent), unit_tangent(saved)) else {
        return false;
    };
    a.dot(b) < 0.0
}

/// One straight piece of a flat outline, from its point `at` to the next.
struct Piece {
    at: usize,
    a: [f64; 2],
    b: [f64; 2],
}

impl Piece {
    /// Whether the ends of `other` lie more than `tol` off this piece's line, on either side.
    fn parts(&self, other: &Piece, tol: f64) -> bool {
        let d = less(self.b, self.a);
        let length = dot(d, d).sqrt();
        if length <= 0.0 {
            return false;
        }
        let left = |p: [f64; 2]| cross(d, less(p, self.a)) / length;
        let (d0, d1) = (left(other.a), left(other.b));
        (d0 > tol && d1 < -tol) || (d0 < -tol && d1 > tol)
    }

    /// The point of this piece nearest to `p`.
    fn nearest(&self, p: [f64; 2]) -> [f64; 2] {
        let d = less(self.b, self.a);
        let size = dot(d, d);
        let f = if size > 0.0 {
            (dot(d, less(p, self.a)) / size).clamp(0.0, 1.0)
        } else {
            0.0
        };
        [self.a[0] + d[0] * f, self.a[1] + d[1] * f]
    }
}

fn less(p: [f64; 2], q: [f64; 2]) -> [f64; 2] {
    [p[0] - q[0], p[1] - q[1]]
}

fn dot(p: [f64; 2], q: [f64; 2]) -> f64 {
    p[0] * q[0] + p[1] * q[1]
}

fn cross(p: [f64; 2], q: [f64; 2]) -> f64 {
    p[0] * q[1] - p[1] * q[0]
}

/// Whether the closed `outline` passes through itself where the first point of its piece `p`
/// lies on its piece `q` (within `tol`): the ways it comes to that point and leaves it lie on
/// different sides of the ways it comes and leaves along `q`, each more than `tol` off them.
fn passes_at_start(outline: &[[f64; 2]], p: &Piece, q: &Piece, tol: f64) -> bool {
    let away = |to: [f64; 2]| {
        let d = less(to, p.a);
        dot(d, d) > 4.0 * tol * tol
    };
    let off = less(q.nearest(p.a), p.a);
    if dot(off, off) > tol * tol {
        return false;
    }
    let n = outline.len();
    // The first point away from the meeting, back from the point `from` and on from `to`.
    let back = |from: usize| {
        let before = n.saturating_sub(from + 1);
        let mut round = outline.iter().rev().cycle().skip(before).take(n);
        round.find(|to| away(**to)).copied()
    };
    let on = |to: usize| {
        let mut round = outline.iter().cycle().skip(to).take(n);
        round.find(|to| away(**to)).copied()
    };
    let ways = (back(p.at), on(p.at), back(q.at), on(q.at + 1));
    let (Some(from), Some(to), Some(q_from), Some(q_to)) = ways else {
        return false;
    };
    let (q_from, q_to) = (less(q_from, p.a), less(q_to, p.a));
    // How far a way's end lies off the ray along `ray`.
    let clear = |v: [f64; 2], ray: [f64; 2]| {
        let off = if dot(v, ray) > 0.0 {
            cross(ray, v).abs() / dot(ray, ray).sqrt()
        } else {
            dot(v, v).sqrt()
        };
        off > tol
    };
    // Whether a way lies to the left of the bend from `q_from` to `q_to`.
    let left = |v: [f64; 2]| {
        let (after, before) = (cross(q_to, v) > 0.0, cross(v, q_from) > 0.0);
        if cross(q_to, q_from) > 0.0 {
            after && before
        } else {
            after || before
        }
    };
    let ways = [less(from, p.a), less(to, p.a)];
    ways.iter().all(|v| clear(*v, q_from) && clear(*v, q_to)) && left(ways[0]) != left(ways[1])
}

/// Whether a far edge strays more than `tol` from its rulings' ends at any of [`STRAY_SAMPLES`]
/// parameters `f` from 0 to 1, `at(f)` giving the far edge's point and the ruling's end there.
/// `None` where `at` cannot evaluate one, where a distance is not a number, or for a tolerance
/// that is not a finite, non-negative number: nothing is accepted that was not measured.
///
/// What `Some(false)` guarantees, and what it does not (a known limit, not a certificate):
/// - Guaranteed: at each of the `STRAY_SAMPLES + 1` parameters `f = i / STRAY_SAMPLES`
///   (`i = 0 ..= 64`) the far edge lies within `tol` of the ruling's end, every distance
///   measured finite. The law extension passes `tol` = [`far_tolerance`]
///   (`FAR_TOLERANCE · (size + length)`).
/// - Only sampled: between two of those parameters nothing is measured, so a far edge that
///   leaves `tol` and comes back between samples is not caught. This is no whole-span
///   enclosure (control-point, Bernstein or interval bound) of the deviation.
/// - Why: `at` gives points only, and the rulings' ends are the edge pushed along a direction
///   taken from its face's normal (an offset-like curve with no spline form here). Bounding the
///   gap between samples needs a bound on how fast those ends move, that is on the face's
///   curvature along the edge, which this function is not given. A hull bound on the fitted far
///   edge alone would not bound the difference.
/// - Exact strips (on planes, cylinders, cones) are built in closed form and never checked here.
pub fn strays(tol: f64, mut at: impl FnMut(f64) -> Option<(Vec3, Vec3)>) -> Option<bool> {
    if !(tol.is_finite() && tol >= 0.0) {
        return None;
    }
    for i in 0..=STRAY_SAMPLES {
        let (far, end) = at(i as f64 / STRAY_SAMPLES as f64)?;
        let off = (far - end).length();
        if !off.is_finite() {
            return None;
        }
        if off > tol {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether two strips overlap at a corner, the one ending there with its edge along `along_a` and
/// its last ruling `ruling_a`, the other starting there along `along_b` with `ruling_b` (all unit):
/// each ruling leans over the other's edge, not away from it.
#[must_use]
pub fn overlap(along_a: Vec3, ruling_a: Vec3, along_b: Vec3, ruling_b: Vec3) -> bool {
    ruling_b.dot(along_a) - ruling_a.dot(along_b) < -1e-9
}

/// Whether four unit directions lie in one plane, that of the first two (which must not be
/// parallel).
#[must_use]
pub fn in_one_plane(dirs: [Vec3; 4]) -> bool {
    let [a, b, c, d] = dirs;
    a.cross(b)
        .unitize()
        .is_ok_and(|n| n.dot(c).abs() <= 1e-9 && n.dot(d).abs() <= 1e-9)
}

/// Most steps [`curves_meeting`] takes.
pub const MEETING_STEPS: usize = 50;
/// The step of a curve's parameter its slope is read over ([`curves_meeting`]).
const SLOPE_STEP: f64 = 1e-4;

/// Where the curve `first` (its parameter from 0 to 1), followed back from its end, meets
/// `second`, followed on from its start: both parameters and the point, midway between the two
/// where curves in space pass each other. Each step goes along both tangents to where they come
/// nearest, until neither parameter moves by more than 1e-9. Two curves that all but run along one
/// another meet as sharply as any, since nothing is held to a distance.
///
/// `None` where they don't meet so within their ends, run parallel, or can't be evaluated.
pub fn curves_meeting(
    mut first: impl FnMut(f64) -> Option<Vec3>,
    mut second: impl FnMut(f64) -> Option<Vec3>,
) -> Option<(f64, f64, Vec3)> {
    let (mut s, mut t) = (1.0_f64, 0.0_f64);
    for _ in 0..MEETING_STEPS {
        let (p, u) = point_and_slope(&mut first, s)?;
        let (q, v) = point_and_slope(&mut second, t)?;
        let w = p - q;
        let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
        let (uw, vw) = (u.dot(w), v.dot(w));
        let den = uu * vv - uv * uv;
        if den.partial_cmp(&(1e-14 * uu * vv)) != Some(std::cmp::Ordering::Greater) {
            return None;
        }
        let (ds, dt) = ((uv * vw - vv * uw) / den, (uu * vw - uv * uw) / den);
        (s, t) = (s + ds, t + dt);
        if !((0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t)) {
            return None;
        }
        if ds.abs().max(dt.abs()) <= 1e-9 {
            return Some((s, t, (first(s)? + second(t)?) * 0.5));
        }
    }
    None
}

/// A curve's point at `f` and its slope there, read over [`SLOPE_STEP`] towards its middle.
fn point_and_slope(at: &mut impl FnMut(f64) -> Option<Vec3>, f: f64) -> Option<(Vec3, Vec3)> {
    let h = if f > 0.5 { -SLOPE_STEP } else { SLOPE_STEP };
    let (p, q, r) = (at(f)?, at(f + h)?, at(f + 2.0 * h)?);
    Some((p, (q * 4.0 - p * 3.0 - r) * (0.5 / h)))
}

/// Parameters along a strip, ends included, where [`tilt`] measures it.
pub const TILT_SAMPLES: usize = 32;

/// How far a strip lies off the one its rulings sweep, `at(f)` giving the edge's point and the
/// ruling's end at the parameter `f` from 0 to 1, when its far edge runs over the rulings' ends from
/// the parameter `from` to `to` only, the edge's whole length still under it: every straight line
/// across it then leans a little from its ruling. `a` and `b` are the far edge's own ends.
///
/// The largest distance of its points to the swept strip, at [`TILT_SAMPLES`] + 1 lines across it
/// and four places on each: measured there only, not bounded between. `None` where `at` can't
/// evaluate one or a distance is not a number.
pub fn tilt(
    mut at: impl FnMut(f64) -> Option<(Vec3, Vec3)>,
    [from, to]: [f64; 2],
    [a, b]: [Vec3; 2],
) -> Option<f64> {
    let mut worst = 0.0_f64;
    for i in 0..=TILT_SAMPLES {
        let f = i as f64 / TILT_SAMPLES as f64;
        let over = from + (to - from) * f;
        let edge = at(f)?.0;
        let far = match i {
            0 => a,
            TILT_SAMPLES => b,
            _ => at(over)?.1,
        };
        for v in [0.25, 0.5, 0.75, 1.0] {
            let point = edge + (far - edge) * v;
            // The swept strip's nearest point, from the one as far across, a few steps along both
            // of its directions.
            let (mut s, mut t) = (f + (over - f) * v, v);
            for _ in 0..4 {
                let h = if s > 0.5 { -1e-6 } else { 1e-6 };
                let ((p, q), (p1, q1)) = (at(s)?, at(s + h)?);
                let on = p + (q - p) * t;
                let (u, w) = ((p1 + (q1 - p1) * t - on) * (1.0 / h), q - p);
                let r = point - on;
                let (uu, uw, ww) = (u.dot(u), u.dot(w), w.dot(w));
                let den = uu * ww - uw * uw;
                if den.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                    return None;
                }
                let (ur, wr) = (u.dot(r), w.dot(r));
                s = (s + (ww * ur - uw * wr) / den).clamp(0.0, 1.0);
                t = (t + (uu * wr - uw * ur) / den).clamp(0.0, 1.0);
            }
            let (p, q) = at(s)?;
            let off = (point - (p + (q - p) * t)).length();
            if !off.is_finite() {
                return None;
            }
            worst = worst.max(off);
        }
    }
    Some(worst)
}

/// Most halvings of one Bézier piece of an edge in [`turns_back`]: past them a piece is as good as
/// its two ends.
const TURN_HALVINGS: u32 = 48;
/// The part of the tolerance a piece may run back unread in [`turns_back`].
const TURN_UNREAD: f64 = 1.0 / 64.0;

/// Whether the edge of a flat strip turns back by more than `tol`, so that the strip, its rulings
/// all along `direction`, lies on itself from there on. The rulings sweep the strip's plane
/// sideways as the edge runs, one way until the edge runs along them; past that they come back
/// over the part already swept, whatever the strip's width. False too where the edge and
/// `direction` lie in no one plane (within `tol`: such a strip bends with its edge, as a wall
/// does). The edge is the B-spline on `knots` with homogeneous control points `ctrl` over
/// `[t0, t1]`; `None` where it is not a valid one or a direction has no length.
///
/// Read on the edge's Bézier pieces, not at samples. Where the control points of a piece run one
/// way sideways, so does the piece (it crosses no line more often than they do, its weights being
/// positive), and its ends say how far. Any other piece is halved until it does, or until its
/// control points span no more than [`TURN_UNREAD`] of `tol`: that much of a turn goes unread.
pub fn turns_back(
    knots: &[f64],
    ctrl: &[[f64; 4]],
    range: [f64; 2],
    direction: Vec3,
    tol: f64,
) -> Option<bool> {
    let along = direction.normalized()?;
    let pieces: Vec<Vec<[f64; 4]>> = bezier_spans(knots, ctrl, range)?
        .into_iter()
        .map(|(_, piece)| piece)
        .collect();
    let place = |h: &[f64; 4]| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    let start = place(pieces.first()?.first()?);
    // How far beside the first ruling's line each point lies, and which way.
    let beside = |h: &[f64; 4]| {
        let from = place(h) - start;
        from - along * from.dot(along)
    };
    let farthest = pieces
        .iter()
        .flatten()
        .map(beside)
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))?;
    let Some(side) = farthest.normalized().filter(|_| farthest.length() > tol) else {
        return Some(false);
    };
    let off = |h: &[f64; 4]| {
        let b = beside(h);
        (b - side * b.dot(side)).length()
    };
    let mut left: Vec<(Vec<[f64; 4]>, u32)> = pieces.iter().map(|c| (c.clone(), 0)).collect();
    while let Some((c, depth)) = left.pop() {
        if [c.first()?, c.last()?].into_iter().any(|h| off(h) > tol) {
            return Some(false);
        }
        if depth < TURN_HALVINGS && c.iter().any(|h| off(h) > tol) {
            let (a, b) = halves(&c);
            left.extend([(b, depth + 1), (a, depth + 1)]);
        }
    }
    // The farthest the edge has come each way, and whether it has come back from there.
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    let (mut rises, mut falls) = (false, false);
    let mut left: Vec<(Vec<[f64; 4]>, u32)> = pieces.into_iter().rev().map(|c| (c, 0)).collect();
    while let Some((c, depth)) = left.pop() {
        let across: Vec<f64> = c.iter().map(|h| beside(h).dot(side)).collect();
        let runs = |way: f64| {
            across
                .iter()
                .zip(across.iter().skip(1))
                .all(|(a, b)| (b - a) * way >= 0.0)
        };
        let least = across.iter().copied().fold(f64::INFINITY, f64::min);
        let most = across.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let unread = most - least <= TURN_UNREAD * tol;
        if depth < TURN_HALVINGS && !unread && !runs(1.0) && !runs(-1.0) {
            let (a, b) = halves(&c);
            left.extend([(b, depth + 1), (a, depth + 1)]);
            continue;
        }
        let end = *across.last()?;
        (low, high) = (low.min(end), high.max(end));
        rises |= end - low > tol;
        falls |= high - end > tol;
        if rises && falls {
            return Some(true);
        }
    }
    Some(false)
}

/// The next, longer length tried for an extension up to a target that it missed, short of any
/// that was too long: twice `length` (a caller holds it under its longest).
#[must_use]
pub fn doubled_length(length: f64) -> f64 {
    2.0 * length
}

/// The next, shorter length tried for a strip up to a target while it folds: half of `length`.
#[must_use]
pub fn halved_length(length: f64) -> f64 {
    0.5 * length
}

/// The length halfway between a strip `lo` long that the target missed and one `hi` long that
/// folded, tried next; halved first, so lengths near the largest finite number do not overflow.
#[must_use]
pub fn length_between(lo: f64, hi: f64) -> f64 {
    0.5 * lo + 0.5 * hi
}

/// Whether a straight strip's far edge, from corner to corner (`step`), leaves no more than
/// `eps` along its edge's direction `direction`: the corners have cut the strip away.
#[must_use]
pub fn cut_away(step: Vec3, direction: Vec3, eps: f64) -> bool {
    step.dot(direction) <= eps
}

/// `v` made unit, for a strip's fixed direction or the direction its angle is measured from.
/// `None` where it has no length, or one that is not finite.
#[must_use]
pub fn unit_direction(v: Vec3) -> Option<Vec3> {
    v.normalized().filter(|u| VecExt::is_finite(*u))
}

/// Which of `normals`, the unit normals of the faces beside an edge at its vertex, is nearest
/// `want`, that of the face the strip before it leaves there: the last of equal ones, a face with
/// no normal behind every other. `None` for no faces.
#[must_use]
pub fn nearest_normal(want: Vec3, normals: impl Iterator<Item = Option<Vec3>>) -> Option<usize> {
    normals
        .map(|n| n.map_or(f64::NEG_INFINITY, |n| n.dot(want)))
        .enumerate()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(k, _)| k)
}

/// How many equal steps of the length asked for [`ruling_on_face`] reads a face at.
pub const LOOK_STEPS: usize = 8;

/// How many times [`ruling_on_face`] halves its first step toward the edge, for a face that ends
/// short of it.
pub const LOOK_HALVINGS: usize = 8;

/// A face beside a ruling, read at the foot of one of the ruling's points on it, measured along
/// the face's normal there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceBeside {
    /// The point's height over the face.
    pub height: f64,
    /// How fast the ruling climbs from the face's tangent plane: its unit direction along the
    /// normal.
    pub slope: f64,
    /// The face's normal curvature along the ruling, positive toward the normal.
    pub curvature: f64,
}

impl FaceBeside {
    /// Whether the face, to second order here, parts from the ruling by more than `tol` within
    /// `reach`. The parting `slope · x − curvature · x² / 2` is read at `reach` and at half of
    /// it, so a slope and a bend that cancel at the one do not at the other.
    fn parts(&self, reach: f64, tol: f64) -> bool {
        [0.5 * reach, reach]
            .into_iter()
            .any(|x| (x * (self.slope - 0.5 * self.curvature * x)).abs() > tol)
    }
}

/// Whether a ruling lies on a face beside the edge it leaves, at points of it up to `length` from
/// the edge. `at(s)` reads the face at the ruling's point `s` out, `Ok(None)` where the point is
/// not beside it (past its end, over a hole in it). `Some(false)`: the ruling leaves the face;
/// `Some(true)`: no point read shows it leaving; `None`: no point read is beside the face.
///
/// It leaves the face where the face bends or turns away from it by more than `tol` within
/// `reach`, to second order at a point read, or where such a point is off the face by more than
/// `tol` at `reach` (past `reach`, by the same angle).
///
/// The first point read is `clear` out, whatever the length. It settles a plane, a cylinder, a
/// cone and a sphere: along a line their equations are polynomials of degree 2 at most, so a line
/// that touches one with no slope and no curvature there lies on it whole. A torus or a spline
/// can touch a line closer than that and leave it later, so it is read again at [`LOOK_STEPS`]
/// steps of `length` and at halvings of the first ([`LOOK_HALVINGS`]). Those are samples: what
/// lies between them is [`ruling_copies_face`]'s to prove. At `length` itself only the height
/// counts, since the face may start to bend right there.
///
/// # Errors
/// Those of `at`.
pub fn ruling_on_face<E>(
    clear: f64,
    length: f64,
    [reach, tol]: [f64; 2],
    mut at: impl FnMut(f64) -> Result<Option<FaceBeside>, E>,
) -> Result<Option<bool>, E> {
    let step = length / LOOK_STEPS as f64;
    let steps = (1..=LOOK_STEPS).map(|k| (step * k as f64, k == LOOK_STEPS));
    let halvings = (0..LOOK_HALVINGS).scan(step, |s, _| {
        *s *= 0.5;
        Some((*s, false))
    });
    let further = steps.chain(halvings).filter(|(s, _)| *s > clear);
    let mut on = None;
    for (s, last) in std::iter::once((clear, false)).chain(further) {
        let Some(face) = at(s)? else { continue };
        let off = tol * (s / reach).max(1.0);
        if face.height.abs() > off || (!last && face.parts(reach, tol)) {
            return Ok(Some(false));
        }
        on = Some(true);
    }
    Ok(on)
}

/// How far apart two faces' unit normals must be for the faces to have a direction square to both
/// ([`corner_axis`]).
const TWO_NORMALS: f64 = 1e-6;

/// One strip at a corner: the unit normal of the face its rulings are measured from, and its unit
/// ruling there.
#[derive(Clone, Copy, Debug)]
pub struct AtCorner {
    /// The face's normal.
    pub normal: Vec3,
    /// The ruling.
    pub ruling: Vec3,
}

/// The direction square to the normals of two different faces, where a round corner between a strip
/// off each turns its ruling about that one (two upright walls: the upright direction). `None` where
/// it turns about the bisector of the two normals, or about neither.
///
/// Both strips must keep the same angle to the direction. A strip off a face between the two,
/// facing halfway, would lean from that face's normal as the two lean from theirs: so of the two
/// axes the one is taken whose corner leans most nearly so at its middle. For walls with level
/// tops that is the direction square to the normals, and the corner leans as the strips do all the
/// way: rulings at the angle `α` to the normals of walls that turn by `T` sweep
/// `w² / 2 · cos α · T`. About the bisector the same rulings go up and over instead, by nearly
/// half a turn where `α` is small. For two almost level faces it is the bisector, as for one flat
/// face its normal.
#[must_use]
pub fn corner_axis(a: AtCorner, b: AtCorner) -> Option<Vec3> {
    let across = a.normal.cross(b.normal);
    if across.length() <= TWO_NORMALS {
        return None;
    }
    let square = across.unitize().ok()?;
    let Ok(halfway) = (a.normal + b.normal).unitize() else {
        return halfway_ruling(a.ruling, b.ruling, square).map(|_| square);
    };
    let lean = 0.5 * (angle(a.ruling, a.normal) + angle(b.ruling, b.normal));
    let off = |axis: Vec3| {
        halfway_ruling(a.ruling, b.ruling, axis).map(|r| (angle(r, halfway) - lean).abs())
    };
    let about_square = off(square)?;
    off(halfway)
        .is_none_or(|other| about_square <= other + 1e-9)
        .then_some(square)
}

/// The angle between two directions, from 0 to π.
fn angle(a: Vec3, b: Vec3) -> f64 {
    det::atan2(a.cross(b).length(), a.dot(b))
}

/// The unit ruling halfway from `a` to `b` turned about the unit direction `axis`, the shorter way
/// round. `None` where the two are at different angles to the axis, run along it, or lie half a
/// turn apart about it.
fn halfway_ruling(a: Vec3, b: Vec3, axis: Vec3) -> Option<Vec3> {
    let along = a.dot(axis);
    if (along - b.dot(axis)).abs() > 1e-9 {
        return None;
    }
    let (from, to) = (a - axis * along, b - axis * b.dot(axis));
    let known = from.length() > 1e-6 && to.length() > 1e-6;
    if !known || angle(from, to) > std::f64::consts::PI - 1e-6 {
        return None;
    }
    let out = (from + to).unitize().ok()?;
    Some(out * from.length() + axis * along)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_6};

    #[test]
    fn the_ruling_angle_is_measured_from_the_normal() {
        assert_eq!(ruling_angle(0.0), Some(FRAC_PI_2));
        assert_eq!(ruling_angle(FRAC_PI_6), Some(FRAC_PI_2 - FRAC_PI_6));
        assert_eq!(ruling_angle(-FRAC_PI_3), Some(FRAC_PI_2 + FRAC_PI_3));
        // A right angle stands along the normal, either way: perpendicular to the surface.
        assert_eq!(ruling_angle(FRAC_PI_2), Some(0.0));
        assert_eq!(ruling_angle(-FRAC_PI_2), Some(std::f64::consts::PI));
        assert_eq!(ruling_angle(90f64.to_radians() + 1e-15), Some(0.0));
        for a in [
            FRAC_PI_2 + 1e-6,
            -FRAC_PI_2 - 1e-6,
            2.0,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert_eq!(ruling_angle(a), None, "{a}");
        }
    }

    #[test]
    fn the_far_tolerance_grows_with_size_and_length() {
        assert_eq!(far_tolerance(10.0, 5.0), FAR_TOLERANCE * 15.0);
        assert!((far_tolerance(10.0, 5.0) - 1.5e-4).abs() < 1e-18);
    }

    /// Reads a face given by its height over the ruling, `z(s)`, with its slope and second
    /// derivative there; beside the ruling up to `end`.
    fn read(
        end: f64,
        z: impl Fn(f64) -> [f64; 3],
    ) -> impl FnMut(f64) -> Result<Option<FaceBeside>, ()> {
        move |s| {
            let [h, d, dd] = z(s);
            Ok((s <= end).then_some(FaceBeside {
                height: -h,
                slope: -d,
                curvature: dd,
            }))
        }
    }

    /// Off a body of size 50 (reach 2.5, tolerance 5e-4, first read 0.004 out). A face that
    /// falls away as a round of radius 20 does, `z = −s² / 40`, has left the ruling: within the
    /// reach by 2.5² / 40 = 0.156. So even for a strip 0.1 long, which is only 2.5e-4 off it at
    /// its end. A flat one has not, however long the strip, nor where it ends at 3. One turned
    /// 0.5° has: 2.5 · 0.0087 = 0.022.
    #[test]
    fn a_ruling_leaves_a_face_that_bends_or_turns_away() {
        let look = |length: f64, end: f64, z: fn(f64) -> [f64; 3]| {
            ruling_on_face(0.004, length, [2.5, 5e-4], read(end, z)).unwrap()
        };
        let round = |s: f64| [-s * s / 40.0, -s / 20.0, -1.0 / 20.0];
        let flat = |_: f64| [0.0; 3];
        let turned = |s: f64| [0.0087 * s, 0.0087, 0.0];
        for length in [0.0, 0.1, 15.0, 1000.0] {
            assert_eq!(look(length, 19.0, round), Some(false), "{length}");
            assert_eq!(look(length, 3.0, flat), Some(true), "{length}");
            assert_eq!(look(length, 19.0, turned), Some(false), "{length}");
            assert_eq!(look(length, 0.0, flat), None, "never beside the face");
        }
        let fails = ruling_on_face(0.004, 1.0, [2.5, 5e-4], |_| {
            Err::<Option<FaceBeside>, _>("no")
        });
        assert_eq!(fails, Err("no"));
    }

    /// A face flat to 10 and bending from there, `z = −(s − 10)² / 40`: a strip 10 long lies on
    /// it whole, its end where the bend starts; one 18 long has left it. One that starts with no
    /// curvature, `z = −s³ / 1000`, touches the ruling to second order at the edge and has left
    /// it 15 out (3.4). One 0.02 long has not: its curvature there, 1.2e-4, would part them by
    /// 1.2e-4 · 2.5² / 2 = 3.8e-4 within the reach.
    #[test]
    fn a_ruling_is_followed_to_the_length_asked_for() {
        let look = |length: f64, z: fn(f64) -> [f64; 3]| {
            ruling_on_face(0.004, length, [2.5, 5e-4], read(20.0, z)).unwrap()
        };
        let later = |s: f64| match s - 10.0 {
            x if x >= 0.0 => [-x * x / 40.0, -x / 20.0, -1.0 / 20.0],
            _ => [0.0; 3],
        };
        assert_eq!(look(10.0, later), Some(true));
        assert_eq!(look(18.0, later), Some(false));
        let cubic = |s: f64| {
            [
                -s * s * s / 1000.0,
                -3.0 * s * s / 1000.0,
                -6.0 * s / 1000.0,
            ]
        };
        assert_eq!(look(15.0, cubic), Some(false));
        assert_eq!(look(0.02, cubic), Some(true));
    }

    /// A direction is made unit whatever its length; none, or one not finite, has no unit.
    #[test]
    fn a_direction_is_made_unit() {
        let unit = unit_direction(Vec3::new(3.0, 0.0, -4.0)).unwrap();
        assert!((unit - Vec3::new(0.6, 0.0, -0.8)).length() < 1e-15);
        for none in [
            Vec3::ZERO,
            Vec3::new(f64::NAN, 1.0, 0.0),
            Vec3::new(f64::INFINITY, 0.0, 0.0),
        ] {
            assert_eq!(unit_direction(none), None, "{none:?}");
        }
    }

    /// The nearest of the normals wins, the last of two alike; a face with none only where no
    /// other has one.
    #[test]
    fn the_nearest_normal_is_carried_on() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let (level, tilted) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.6, 0.0, 0.8));
        let nearest = |n: &[Option<Vec3>]| nearest_normal(up, n.iter().copied());
        assert_eq!(nearest(&[Some(level), Some(tilted)]), Some(1));
        assert_eq!(nearest(&[Some(tilted), Some(level), Some(-up)]), Some(0));
        assert_eq!(nearest(&[Some(tilted), Some(tilted)]), Some(1));
        assert_eq!(nearest(&[Some(-up), None]), Some(0));
        assert_eq!(nearest(&[None]), Some(0));
        assert_eq!(nearest(&[]), None);
    }

    /// Whether an arc of radius 10 from 0 to `end` degrees in the plane z = 3, in six exact pieces,
    /// turns back beside `direction`.
    fn arc(end: f64, direction: Vec3) -> Option<bool> {
        let half = end.to_radians() / 12.0;
        let w = det::cos(half);
        let mut ctrl = Vec::new();
        for i in 0..=12 {
            let t = half * f64::from(i);
            // The points between the pieces' ends stand where the tangents there meet.
            let (r, w) = if i % 2 == 0 {
                (10.0, 1.0)
            } else {
                (10.0 / w, w)
            };
            ctrl.push([r * det::cos(t) * w, r * det::sin(t) * w, 3.0 * w, w]);
        }
        let mut knots = vec![0.0];
        for i in 0..=6 {
            knots.extend([f64::from(i); 2]);
        }
        knots.push(6.0);
        turns_back(&knots, &ctrl, [0.0, 6.0], direction, 1e-5)
    }

    /// #41874: past 90 degrees an arc comes back in y, so a strip along x lies on itself there. By
    /// 0.1 degree past it, the edge comes back 10 (1 - cos 0.1°) = 1.5e-5.
    #[test]
    fn an_arc_past_a_quarter_turns_back_along_x() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        for end in [1.0, 60.0, 85.0, 90.0, 90.001, 90.08] {
            assert_eq!(arc(end, x), Some(false), "{end}");
        }
        for end in [90.1, 95.0, 120.0, 180.0, 270.0, 360.0] {
            for direction in [x, x * -7.0] {
                assert_eq!(arc(end, direction), Some(true), "{end}");
            }
        }
        // Along y an arc from 0 turns back past a half turn; out of its plane it never does.
        let y = Vec3::new(0.0, 1.0, 0.0);
        assert_eq!(arc(179.0, y), Some(false));
        assert_eq!(arc(181.0, y), Some(true));
        for direction in [Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.5)] {
            assert_eq!(arc(270.0, direction), Some(false));
        }
        assert_eq!(arc(120.0, Vec3::new(0.0, 0.0, 0.0)), None);
        assert_eq!(turns_back(&[], &[], [0.0, 1.0], x, 1e-5), None);
        let line = [[0.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]];
        for knots in [[0.0, 0.0, 1.0, 0.5], [0.0, 0.0, 1.0, f64::NAN]] {
            assert_eq!(turns_back(&knots, &line, [0.0, 1.0], x, 1e-5), None);
        }
    }

    /// The Bézier cubic (10 t, c0 t + c1 t² + c2 t³) as one span, turned back beside x or not.
    fn cubic(c: [f64; 3], tol: f64) -> Option<bool> {
        let ys = [
            0.0,
            c[0] / 3.0,
            (2.0 * c[0] + c[1]) / 3.0,
            c[0] + c[1] + c[2],
        ];
        let ctrl: Vec<[f64; 4]> = (0..4)
            .zip(ys)
            .map(|(i, y)| [10.0 * f64::from(i) / 3.0, y, 0.0, 1.0])
            .collect();
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        turns_back(&knots, &ctrl, [0.0, 1.0], Vec3::new(1.0, 0.0, 0.0), tol)
    }

    /// A line has one way to run, and one along its rulings sweeps nothing; a wave that keeps
    /// rising does not turn back, one that dips does, however short the dip.
    #[test]
    fn a_wave_turns_back_only_where_it_dips() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let line = |d: Vec3| {
            let ctrl = [[0.0, 0.0, 0.0, 1.0], [d.x, d.y, d.z, 1.0]];
            turns_back(&[0.0, 0.0, 1.0, 1.0], &ctrl, [0.0, 1.0], x, 1e-9)
        };
        assert_eq!(line(Vec3::new(1.0, 2.0, 0.0)), Some(false));
        assert_eq!(line(x), Some(false));
        // The height's slope 1000 ((t - a)² - h²) is below zero only within h of a: there it dips by
        // 1000 · 4 h³ / 3. With + h² it never does.
        for a in [33.0 / 64.0, 0.3, 0.77] {
            for h in [0.1_f64, 0.006, 0.001] {
                let dip = 4000.0 * h * h * h / 3.0;
                let wave = |sign: f64, tol: f64| {
                    let c0 = 1000.0 * (a * a + sign * h * h);
                    cubic([c0, -1000.0 * a, 1000.0 / 3.0], tol)
                };
                assert_eq!(wave(-1.0, 0.95 * dip), Some(true), "{a} {h}");
                assert_eq!(wave(-1.0, 1.05 * dip), Some(false), "{a} {h}");
                assert_eq!(wave(1.0, 1e-9), Some(false), "{a} {h}");
            }
        }
    }

    #[test]
    fn a_far_edge_running_against_its_edge_folds() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert!(!folds(x, x));
        assert!(!folds(x, Vec3::new(0.5, 3.0, 0.0)));
        assert!(folds(x, Vec3::new(-0.5, 3.0, 0.0)));
        assert!(folds(x, Vec3::new(0.0, 0.0, 0.0)));
        assert!(folds(x, Vec3::new(f64::NAN, 0.0, 0.0)));
    }

    /// A quarter arc of radius 10 (tangent 10 (−sin φ, cos φ) per unit of φ = f π/2), its rulings
    /// leaning in 60° over a length `l`: the far edge is the arc of radius 10 − l sin 60°, which
    /// runs backward past l = 10 / sin 60° = 11.547 (its rulings cross on the axis).
    #[test]
    fn an_arc_leaning_in_folds_past_its_axis() {
        let strip = |l: f64| {
            let r = 10.0 - l * det::sin(FRAC_PI_3);
            strip_folds(|f| {
                let phi = f * FRAC_PI_2;
                let t = Vec3::new(-det::sin(phi), det::cos(phi), 0.0);
                Some((t * 10.0, t * r))
            })
        };
        assert_eq!(strip(5.0), Some(false));
        assert_eq!(strip(11.5), Some(false));
        assert_eq!(strip(11.6), Some(true));
        assert_eq!(strip(15.0), Some(true));
        assert_eq!(strip_folds(|_| None), None);
    }

    /// A parabola y = c x² (tightest at its foot, radius 1/(2c)) with rulings along its normal
    /// on the inside: a strip up to that radius wide does not fold, read in one span whose
    /// middle is off the foot or in two that meet there. On the outside the rulings spread.
    #[test]
    fn a_parabola_takes_a_strip_as_wide_as_its_tightest_bend() {
        let c = 0.12;
        let along = |x: f64| Some(Vec3::new(1.0, 2.0 * c * x, 0.0));
        let inward = |x: f64| Vec3::new(-2.0 * c * x, 1.0, 0.0).normalized();
        for spans in [vec![(-10.0, 7.3)], vec![(-10.0, 0.0), (0.0, 7.3)]] {
            let (w, x) = fold_limit(&spans, along, inward).unwrap();
            assert!((w - 1.0 / (2.0 * c)).abs() < 1e-5, "{spans:?}: {w}");
            assert!(x.abs() < 1e-2, "{spans:?}: {x}");
            let outward = |x: f64| inward(x).map(|n| n * -1.0);
            assert_eq!(fold_limit(&spans, along, outward).unwrap().0, f64::INFINITY);
        }
        assert_eq!(fold_limit(&[(0.0, 1.0)], along, |_| None), None);
    }

    /// The parabola y = x² over 2000, its foot (radius 1/2) at a sampled parameter or off every
    /// one: the bend is a tiny part of the span, and the limit is still the radius.
    #[test]
    fn a_tight_bend_in_a_long_span_sets_the_limit() {
        let along = |x: f64| Some(Vec3::new(1.0, 2.0 * x, 0.0));
        let inward = |x: f64| Vec3::new(-2.0 * x, 1.0, 0.0).normalized();
        for spans in [[(-1000.0, 1000.0)], [(-1000.0, 1300.0)], [(0.0, 1000.0)]] {
            let (w, x) = fold_limit(&spans, along, inward).unwrap();
            assert!((w - 0.5).abs() < 1e-5, "{spans:?}: {w} at {x}");
        }
    }

    /// Rulings that climb with their edge as a spiral stair's steps do pass each other at the
    /// axis and never cross, so no width folds. On an edge that rises and comes down again, z =
    /// 0.3 sin(a + 0.2), those on either side of its top meet at the axis: 1 wide there.
    #[test]
    fn a_strip_climbing_like_a_stair_does_not_fold() {
        let strip = |rise: &dyn Fn(f64) -> f64| {
            let turned = |a: f64| (det::sin(a), det::cos(a));
            fold_limit(
                &[(0.0, FRAC_PI_2), (FRAC_PI_2, 3.0)],
                |a| Some(Vec3::new(-turned(a).0, turned(a).1, rise(a))),
                |a| Some(Vec3::new(-turned(a).1, -turned(a).0, 0.0)),
            )
            .unwrap()
        };
        assert_eq!(strip(&|_| 1.0).0, f64::INFINITY);
        assert_eq!(strip(&|_| -0.1).0, f64::INFINITY);
        assert!((strip(&|_| 0.0).0 - 1.0).abs() < 1e-9);
        let (w, a) = strip(&|a| 0.3 * det::cos(a + 0.2));
        assert!((w - 1.0).abs() < 1e-5, "{w}");
        assert!((a - (FRAC_PI_2 - 0.2)).abs() < 1e-2, "{a}");
    }

    /// An arc of radius 10 whose rulings lean in 60°: 10 / sin 60° wide, as
    /// `an_arc_leaning_in_folds_past_its_axis` finds by trying widths. A straight run beside it
    /// sets no limit, and the corner between the two is not read as a bend.
    #[test]
    fn an_arc_s_limit_is_where_its_rulings_cross() {
        let (s, k) = (det::sin(FRAC_PI_3), det::cos(FRAC_PI_3));
        let turned = |t: f64| (det::sin(t * FRAC_PI_2), det::cos(t * FRAC_PI_2));
        let along = |t: f64| {
            let (sn, cs) = turned(t);
            Some(if t < 1.0 {
                Vec3::new(-sn, cs, 0.0) * (10.0 * FRAC_PI_2)
            } else {
                Vec3::new(1.0, 0.0, 0.0)
            })
        };
        let ruling = |t: f64| {
            let (sn, cs) = turned(t);
            Some(if t < 1.0 {
                Vec3::new(-cs * s, -sn * s, k)
            } else {
                Vec3::new(0.0, 0.0, 1.0)
            })
        };
        let (w, t) = fold_limit(&[(0.0, 1.0), (1.0, 2.0)], along, ruling).unwrap();
        assert!((w - 10.0 / s).abs() < 1e-6, "{w}");
        assert!(t < 1.0);
    }

    /// A strip inside a horseshoe of radius 10 whose legs lean in to a neck 8 wide: 3 wide it
    /// stays clear of the other leg, 5 wide the two run through each other at the neck. A full
    /// circle's strip only touches itself along the ruling it starts and ends on.
    #[test]
    fn a_horseshoe_s_strip_crosses_itself_at_the_neck() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let circle = |r: f64, open: f64| -> Vec<Vec3> {
            let turn = 2.0 * std::f64::consts::PI - 2.0 * open;
            (0..=200)
                .map(|i| {
                    let a = open + turn * f64::from(i) / 200.0;
                    Vec3::new(r * det::cos(a), r * det::sin(a), 0.0)
                })
                .collect()
        };
        // Half the neck, 4, is 10 sin(open) at the arc's ends; a leg runs on from each.
        let open = det::atan2(4.0, 84f64.sqrt());
        let horseshoe = |w: f64| {
            let mut p = circle(10.0 - w, open);
            let leg = |y: f64| Vec3::new(20.0, y, 0.0);
            p.insert(0, leg(4.0 - w));
            p.push(leg(w - 4.0));
            p
        };
        let strip = |edge: &[Vec3], far: &[Vec3], w: f64| {
            let rulings: Vec<Vec3> = edge
                .iter()
                .zip(far)
                .map(|(p, q)| (*q - *p) * (1.0 / w))
                .collect();
            flat_strip_crosses(edge, &rulings, w, x, y, 1e-6)
        };
        let crosses = |w: f64| strip(&horseshoe(0.0), &horseshoe(w), w);
        assert!(!crosses(3.0));
        assert!(crosses(5.0));
        for w in [3.0, -3.0] {
            assert!(!strip(&circle(10.0, 0.0), &circle(10.0 - w, 0.0), w));
        }
        assert!(!flat_strip_crosses(&[], &[], 1.0, x, y, 1e-6));
    }

    /// An arc of radius 10 from (8, 6) round to (8, -6) with legs running on along it to
    /// (9.5, ±4), 7 wide inward: the legs' far edges cross at (3.75, 0), over the point
    /// (9.35, ±4.2) of the edge. Found with that point given and without it. 6.5 wide the legs
    /// end short of each other.
    #[test]
    fn a_crossing_on_a_point_of_the_outline_is_found() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let open = det::atan2(6.0, 8.0);
        let turn = 2.0 * std::f64::consts::PI - 2.0 * open;
        let arc = (0..=64).map(|i| {
            let a = open + turn * f64::from(i) / 64.0;
            let out = Vec3::new(det::cos(a), det::sin(a), 0.0);
            (out * 10.0, out * -1.0)
        });
        let leg = |s: f64, side: f64| {
            let p = Vec3::new(8.0 + 0.6 * s, side * (6.0 - 0.8 * s), 0.0);
            (p, Vec3::new(-0.8, -0.6 * side, 0.0))
        };
        let crosses = |stops: &[f64], w: f64| {
            let (edge, rulings): (Vec<_>, Vec<_>) = stops
                .iter()
                .rev()
                .map(|s| leg(*s, 1.0))
                .chain(arc.clone())
                .chain(stops.iter().map(|s| leg(*s, -1.0)))
                .unzip();
            flat_strip_crosses(&edge, &rulings, w, x, y, 1e-6)
        };
        for stops in [&[2.25, 2.5][..], &[2.5], &[1.0, 2.0, 2.4, 2.5]] {
            assert!(crosses(stops, 7.0), "{stops:?}");
            assert!(!crosses(stops, 6.5), "{stops:?}");
        }
        // 20/3 wide the legs' far edges only touch, end to end, at (4 1/6, 0).
        assert!(!crosses(&[2.25, 2.5], 20.0 / 3.0));
    }

    /// A far edge 1e-4 off its rulings' ends in the middle only (f = 1/2): it strays past 5e-5,
    /// not past 2e-4.
    #[test]
    fn a_far_edge_strays_where_it_passes_beyond_the_tolerance() {
        let at = |f: f64| {
            let off = if f == 0.5 { 1e-4 } else { 0.0 };
            Some((Vec3::new(f, off, 0.0), Vec3::new(f, 0.0, 0.0)))
        };
        assert_eq!(strays(5e-5, at), Some(true));
        assert_eq!(strays(2e-4, at), Some(false));
        assert_eq!(strays(1.0, |_| None), None);
    }

    /// A distance that is not a number (a NaN point), or a tolerance that is not a finite,
    /// non-negative number, is no measurement: `None`, never an accepted far edge. A tolerance of
    /// 0 still accepts a far edge exactly on its rulings' ends.
    #[test]
    fn a_far_edge_not_measured_is_not_accepted() {
        let on = |f: f64| Some((Vec3::new(f, 0.0, 0.0), Vec3::new(f, 0.0, 0.0)));
        let nan = |f: f64| Some((Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(f, 0.0, 0.0)));
        assert_eq!(strays(1.0, nan), None);
        for tol in [f64::NAN, f64::INFINITY, -1.0] {
            assert_eq!(strays(tol, on), None, "{tol}");
        }
        assert_eq!(strays(0.0, on), Some(false));
    }

    /// Halved: 2000 → 1000; between 7.8125 and 15.625: 11.71875 (all exact in binary); between
    /// 1e308 and 1.6e308, whose sum overflows: 1.3e308.
    #[test]
    fn lengths_are_halved_and_bisected() {
        assert_eq!(halved_length(2000.0), 1000.0);
        assert_eq!(length_between(7.8125, 15.625), 11.71875);
        assert!((length_between(1e308, 1.6e308) / 1.3e308 - 1.0).abs() < 1e-15);
    }

    /// A strip off a wall that faces `face` (degrees round z), whose top edge climbs by `climb`,
    /// leaning by `lean` from the wall's normal, up along the wall.
    fn off_a_wall(face: f64, climb: f64, lean: f64) -> AtCorner {
        let (c, s) = (det::cos(face.to_radians()), det::sin(face.to_radians()));
        let (cc, sc) = (det::cos(climb.to_radians()), det::sin(climb.to_radians()));
        let (cl, sl) = (det::cos(lean.to_radians()), det::sin(lean.to_radians()));
        let normal = Vec3::new(c, s, 0.0);
        let level = Vec3::new(-s, c, 0.0);
        let up = Vec3::new(0.0, 0.0, 1.0);
        AtCorner {
            normal,
            ruling: normal * cl + (up * cc - level * sc) * sl,
        }
    }

    /// Two walls 50° apart with level tops: the upright direction at every lean but straight up,
    /// where the two rulings are one, and halfway round the corner leans as the strips do (#41463).
    #[test]
    fn a_corner_between_two_level_topped_walls_turns_about_the_upright() {
        for lean in [0.0, 0.1, 1.0, 5.0, 20.0, 54.3, 80.0, -30.0] {
            let (a, b) = (off_a_wall(0.0, 0.0, lean), off_a_wall(50.0, 0.0, lean));
            let axis = corner_axis(a, b).unwrap_or_else(|| panic!("{lean}: no axis"));
            let up = Vec3::new(0.0, 0.0, 1.0);
            assert!((axis - up).length() < 1e-12, "{lean}: {axis:?}");
            let middle = halfway_ruling(a.ruling, b.ruling, axis).unwrap();
            let want = off_a_wall(25.0, 0.0, lean).ruling;
            assert!((middle - want).length() < 1e-12, "{lean}: {middle:?}");
        }
        assert!(corner_axis(off_a_wall(0.0, 0.0, 90.0), off_a_wall(50.0, 0.0, 90.0)).is_none());
    }

    /// Tops that climb by 5° to the corner and fall from it, or climb on past it: the upright still
    /// keeps the lean best, to within 0.4° at 60° where the bisector is 5° off. Climbing by 5° and
    /// then by 9° the rulings are at different angles to it, except straight out from the walls.
    #[test]
    fn a_corner_between_two_sloping_topped_walls_turns_about_the_upright() {
        for lean in [2.0, 30.0, 60.0] {
            let a = off_a_wall(0.0, 5.0, lean);
            assert!(corner_axis(a, off_a_wall(50.0, -5.0, lean)).is_some());
        }
        let a = off_a_wall(0.0, 5.0, 2.0);
        assert!(corner_axis(a, off_a_wall(50.0, 5.0, 2.0)).is_some());
        assert!(corner_axis(a, off_a_wall(50.0, 9.0, 2.0)).is_none());
        assert!(corner_axis(off_a_wall(0.0, 5.0, 0.0), off_a_wall(50.0, 9.0, 0.0)).is_some());
    }

    /// Strips off two roof slopes over their eaves at a square corner, from standing steeply on the
    /// slope (30° from its normal) to carrying it on (90°): shallow slopes turn about the bisector,
    /// as a flat top, whose normals are one, does about its normal. About the hip between the two
    /// the corner of slopes of 0.01° would lean by 22° more than its strips at 60°.
    #[test]
    fn a_corner_between_two_shallow_slopes_or_on_one_face_does_not_turn_about_the_hip() {
        for slope in [0.0, 0.01, 1.0, 10.0] {
            for lean in [30.0, 40.0, 60.0, 90.0, -60.0] {
                let (c, s) = (
                    det::cos(f64::to_radians(slope)),
                    det::sin(f64::to_radians(slope)),
                );
                let (cl, sl) = (
                    det::cos(f64::to_radians(lean)),
                    det::sin(f64::to_radians(lean)),
                );
                let strip = |normal: Vec3, down: Vec3| AtCorner {
                    normal,
                    ruling: normal * cl + down * sl,
                };
                let a = strip(Vec3::new(s, 0.0, c), Vec3::new(c, 0.0, -s));
                let b = strip(Vec3::new(0.0, s, c), Vec3::new(0.0, c, -s));
                assert!(corner_axis(a, b).is_none(), "{slope}° at {lean}°");
            }
        }
    }

    /// Two edges along X and, turned by `a` to the left, on from there; rulings to the left overlap,
    /// to the right they don't, and rulings that agree do neither.
    #[test]
    fn strips_overlap_on_the_inside_of_a_corner() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        for a in [1e-6_f64, 0.1, 1.5] {
            let along = Vec3::new(det::cos(a), det::sin(a), 0.0);
            let left = Vec3::new(-det::sin(a), det::cos(a), 0.0);
            assert!(overlap(x, y, along, left), "{a}");
            assert!(!overlap(x, y * -1.0, along, left * -1.0), "{a}");
        }
        assert!(!overlap(x, y, x, y));
        assert!(in_one_plane([x, y, x + y, x - y]));
        assert!(!in_one_plane([x, y, x, Vec3::new(0.0, 1.0, 1e-6)]));
        assert!(!in_one_plane([x, x, x, y]));
    }

    /// The line y = 1 to (0, 1), 10 long, and the line that starts at (-a, 1), where a = sin(turn),
    /// 1 to the left of an edge turned by `turn`: they cross at x = -tan(turn / 2), at every turn
    /// from a hundred-thousandth of a radian up. A line beside the first crosses it nowhere, nor
    /// does one that starts past it.
    #[test]
    fn far_edges_meet_at_the_bisector_however_blunt_the_corner() {
        let first = |f: f64| Some(Vec3::new(10.0 * f - 10.0, 1.0, 0.0));
        for turn in [1e-5_f64, 1e-3, 0.02, 0.5, 1.5] {
            let (c, s) = (det::cos(turn), det::sin(turn));
            let second = |f: f64| Some(Vec3::new(10.0 * f * c - s, 10.0 * f * s + c, 0.0));
            let back = det::tan(turn / 2.0);
            let (f, g, p) = curves_meeting(first, second).unwrap();
            assert!(
                (p - Vec3::new(-back, 1.0, 0.0)).length() < 1e-8,
                "{turn}: {p:?}"
            );
            assert!((10.0 * (1.0 - f) - back).abs() < 1e-8, "{turn}: {f}");
            assert!((10.0 * g - back).abs() < 1e-8, "{turn}: {g}");
        }
        let beside = |f: f64| Some(Vec3::new(10.0 * f, 2.0, 0.0));
        assert_eq!(curves_meeting(first, beside), None);
        let past = |f: f64| Some(Vec3::new(1.0 + f, 1.0 + f, 0.0));
        assert_eq!(curves_meeting(first, past), None);
        assert_eq!(curves_meeting(first, |_| None), None);
    }

    /// The edge (t, 0, 0) with rulings to (t, 1, t) sweeps z = x y. With its far edge over the first
    /// nine tenths only, the line across it at t runs from (t, 0, 0) to (0.9 t, 1, 0.9 t), 0.1 t v
    /// (1 - v) under that surface: most at its last line's middle, 0.025 along z and
    /// 0.025 / √(1 + 0.95² + 0.5²) = 0.017038 square to it. Over all of it, it lies on it.
    #[test]
    fn a_strip_over_part_of_its_rulings_is_as_far_off_as_its_lines_lean() {
        let at = |t: f64| Some((Vec3::new(t, 0.0, 0.0), Vec3::new(t, 1.0, t)));
        let off = tilt(
            at,
            [0.0, 0.9],
            [Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.9, 1.0, 0.9)],
        )
        .unwrap();
        assert!((off - 0.017038).abs() < 2e-4, "{off}");
        let on = tilt(
            at,
            [0.0, 1.0],
            [Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 1.0)],
        )
        .unwrap();
        assert!(on < 1e-12, "{on}");
        assert_eq!(
            tilt(|_| None, [0.0, 1.0], [Vec3::new(0.0, 0.0, 0.0); 2]),
            None
        );
    }

    #[test]
    fn corners_meeting_past_each_other_cut_a_strip_away() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert!(!cut_away(Vec3::new(2.0, 1.0, 0.0), x, 1e-9));
        assert!(cut_away(Vec3::new(0.0, 1.0, 0.0), x, 1e-9));
        assert!(cut_away(Vec3::new(-2.0, 0.0, 0.0), x, 1e-9));
    }

    #[test]
    fn chain_tangent_reverses_only_for_opposite_finite_directions() {
        let y = Vec3::new(0.0, 1.0, 0.0);
        assert!(!chain_tangent_reverses(y * 20.0, y));
        assert!(chain_tangent_reverses(-y * 20.0, y));
        assert!(!chain_tangent_reverses(Vec3::ZERO, y));
        assert!(!chain_tangent_reverses(y, Vec3::ZERO));
        assert!(!chain_tangent_reverses(Vec3::new(f64::NAN, 0.0, 0.0), y));
        assert_eq!(unit_tangent(Vec3::new(0.0, 5.0, 0.0)), Some(y));
        assert_eq!(unit_tangent(Vec3::ZERO), None);
    }
}
