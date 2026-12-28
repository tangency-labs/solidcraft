//! How far curves stray from a chain of curves at the most, all along them (not upstream).
//!
//! [`crate::query::deviation`] measures at stations, so a gap between two stations is missed. Here
//! the whole of each curve is looked at: both sides are cut into rational Bézier pieces, each
//! halved until its control points, and so the piece, lie within a given distance of its chord
//! (the hull of positive weights). What is left is the largest distance from one polyline to
//! another. A stretch of the first is halved while it could still hold a distance larger than the
//! largest found: between two of its points the distance is at most the larger of theirs with the
//! chain's bend between their feet, and at most half their sum with the stretch's length (a
//! distance changes no faster than the point moves). A run past an end is largest where the part of
//! the stretch nearest that end begins or stops, which is bounded by planes half way from it to the
//! chain's other feet; a stretch is parted in the middle of that part, however short it is, so a point
//! there is read or the part shrinks by half. Every distance reported is one measured, and
//! [`Spread::within`] says how much larger the true one can be.
//!
//! The chain is searched by the boxes of [`BLOCK`] segments, the box the last foot lay in first,
//! so a chain of hundreds of spans costs little more than one.
//!
//! Bounded: [`MOST_POINTS`] points of each polyline and [`MOST_STEPS`] halvings, [`MOST_RUNS`] of
//! them for a run past an end; past them the
//! answer stands, with the `within` that was reached.

use std::cmp::Ordering;

use crate::blend::blend_corner::on_face::{bezier_spans, Hom};
use crate::curve::curve::CurveKind;
use crate::curve::from_parameters::EdgeCurve;
use crate::error::Result;
use crate::eval::query::{halves, split_at};
use crate::geom::geom_utility::p1::segment_point_distance;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;

/// The most points of one polyline.
const MOST_POINTS: usize = 1 << 16;
/// The most halvings of the measured curves' stretches.
const MOST_STEPS: usize = 1 << 17;
/// The most of them that look for a run past an end: a curve all along as near an end as another part
/// of the chain leaves the rest for the distances beside it.
const MOST_RUNS: usize = 1 << 14;
/// The length of the part of a stretch nearest an end, in runs past it, up to which it is no more than
/// a touch: rounding tells no more.
const TOUCH: f64 = 1e-9;
/// The segments of the chain in one box, as a power of two.
const BLOCK_BITS: u32 = 4;
/// The segments of the chain in one box.
const BLOCK: usize = 1 << BLOCK_BITS;
/// The most chain segments between two feet whose bend is measured.
const MOST_BENDS: usize = 256;
/// The points read, or stretches looked at, from one look for a cancelled operation to the next.
const BETWEEN_POLLS: usize = 64;
/// The part of the largest distance it need not be known closer than.
const RELATIVE: f64 = 1e-4;

/// A distance and the point it was measured at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stray {
    /// The distance.
    pub distance: f64,
    /// The point of the measured curve.
    pub at: Point3,
}

/// How far curves stray from a chain ([`spread`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spread {
    /// The largest distance found beside the chain.
    pub beside: Option<Stray>,
    /// The largest run found past an end of an open chain.
    pub past: Option<Stray>,
    /// How much larger the true largest distance beside the chain can be. (That of a run past an end
    /// is no larger than [`Reading::within`] or a ten-thousandth of it, where [`MOST_RUNS`] allow; a
    /// part past an end between parts that are not can be missed only where it is shorter than
    /// [`TOUCH`] of its run.) The rounding of the coordinates themselves comes on top.
    pub within: f64,
}

/// How a chain is read by [`spread`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// Whether the chain closes on itself: it has no ends to run past.
    pub closed: bool,
    /// The unit direction the chain is swept along: a point whose foot is an end of the chain is
    /// past it by its distance from the line through that end along this. With none, by its
    /// distance from the end.
    pub sweep: Option<Vec3>,
    /// A run past an end up to this is none, and no distance beside the chain either. One that is
    /// larger by no more than the chords may be off counts as both: the curve may lie on either side.
    pub on: f64,
    /// How closely the largest distance is wanted.
    pub within: f64,
}

/// The largest distance of a point of `curves` from the chain `chain` (its curves end to end),
/// beside it and past its ends (see the module notes and [`Reading`]). `None` where one of the
/// curves has no rational Bézier form to bound it by, or the chain has no length. The curves are as
/// [`crate::curve::from_parameters::from_parameters`] makes them, a conic's B-spline over its
/// interval alone.
///
/// # Errors
/// Those of the curves' decomposition into Bézier pieces, and a cancelled operation's.
pub fn spread(
    k: &Kernel,
    curves: &[EdgeCurve],
    chain: &[EdgeCurve],
    how: &Reading,
) -> Result<Option<Spread>> {
    // Each side's chords stay within an eighth of what is asked.
    let bulge = how.within * 0.125;
    let mut beziers = Vec::new();
    for c in chain {
        let Some(more) = pieces(k, c)? else {
            return Ok(None);
        };
        beziers.extend(more);
    }
    let Some((points, off)) = chords(beziers, bulge) else {
        return Ok(None);
    };
    let Some(chain) = Chain::new(points, off, how) else {
        return Ok(None);
    };
    let mut out = Spread::default();
    let mut within = 0.0_f64;
    for c in curves {
        let Some((points, off)) = pieces(k, c)?.and_then(|p| chords(p, bulge)) else {
            return Ok(None);
        };
        within = within.max(off + chain.stray_along(k, &points, off, &mut out)?);
    }
    out.within = within + chain.off;
    Ok(Some(out))
}

/// The rational Bézier pieces of `c` over its interval, in order. (A conic from
/// [`crate::curve::from_parameters::from_parameters`] has its B-spline over its interval alone, so
/// it is not cut at an angle taken for the B-spline's parameter.)
pub(super) fn pieces(k: &Kernel, c: &EdgeCurve) -> Result<Option<Vec<Vec<Hom>>>> {
    let (from, to) = (c.interval.min(), c.interval.max());
    if let CurveKind::Line(_) = c.curve.kind() {
        let (p, q) = (
            c.curve.evaluate_point(k, from)?,
            c.curve.evaluate_point(k, to)?,
        );
        return Ok(Some(vec![vec![[p.x, p.y, p.z, 1.0], [q.x, q.y, q.z, 1.0]]]));
    }
    let Some(spans) = bezier_spans(k, &c.curve)? else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for ([a, b], mut piece) in spans {
        let (lo, hi) = (a.max(from), b.min(to));
        if lo.partial_cmp(&hi) != Some(Ordering::Less) {
            continue;
        }
        if hi < b {
            piece = split_at(&piece, (hi - a) / (b - a)).0;
        }
        if lo > a {
            piece = split_at(&piece, (lo - a) / (hi - a)).1;
        }
        out.push(piece);
    }
    Ok((!out.is_empty()).then_some(out))
}

/// The points of a polyline that `pieces` stay within the returned distance of (`bulge`, unless
/// that takes more than [`MOST_POINTS`]); `None` for a point that is not finite.
pub(super) fn chords(pieces: Vec<Vec<Hom>>, bulge: f64) -> Option<(Vec<Point3>, f64)> {
    let mut points: Vec<Point3> = Vec::new();
    let mut off = 0.0_f64;
    let mut todo = pieces;
    todo.reverse();
    while let Some(piece) = todo.pop() {
        let (from, to) = (at(piece.first()?)?, at(piece.last()?)?);
        let mut far = 0.0_f64;
        for h in &piece {
            far = far.max(segment_point_distance(from, to, at(h)?).0);
        }
        if far > bulge && points.len() + todo.len() < MOST_POINTS {
            let (left, right) = halves(&piece);
            todo.push(right);
            todo.push(left);
            continue;
        }
        off = off.max(far);
        if points.last() != Some(&from) {
            points.push(from);
        }
        points.push(to);
    }
    (points.len() > 1).then_some((points, off))
}

/// The point of a homogeneous control point; `None` where it is not finite.
pub(super) fn at(h: &Hom) -> Option<Point3> {
    let [x, y, z, w] = *h;
    let p = Vec3::new(x / w, y / w, z / w);
    (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some(p)
}

/// A point's nearest point of a chain.
#[derive(Clone, Copy, Debug)]
struct Foot {
    distance: f64,
    segment: usize,
    at: Point3,
    /// The end of an open chain it is.
    end: Option<Point3>,
}

/// A point of a measured curve against a chain: its foot, how far beside the chain it is (its
/// distance, less the run where the foot is an end), and how far past the chain's end.
#[derive(Clone, Copy, Debug)]
struct Read {
    p: Point3,
    foot: Foot,
    beside: f64,
    past: Option<f64>,
}

/// Neighbouring segments of a chain in one box.
struct Block {
    lo: Point3,
    hi: Point3,
    segments: Vec<(usize, Point3, Point3)>,
}

impl Block {
    fn grown(&mut self, i: usize, a: Point3, b: Point3) {
        for p in [a, b] {
            self.lo = Vec3::new(self.lo.x.min(p.x), self.lo.y.min(p.y), self.lo.z.min(p.z));
            self.hi = Vec3::new(self.hi.x.max(p.x), self.hi.y.max(p.y), self.hi.z.max(p.z));
        }
        self.segments.push((i, a, b));
    }

    /// How far `p` is from the box.
    fn distance(&self, p: Point3) -> f64 {
        let out = |lo: f64, hi: f64, x: f64| (lo - x).max(x - hi).max(0.0);
        Vec3::new(
            out(self.lo.x, self.hi.x, p.x),
            out(self.lo.y, self.hi.y, p.y),
            out(self.lo.z, self.hi.z, p.z),
        )
        .length()
    }
}

/// An end of an open chain.
#[derive(Clone, Copy, Debug)]
struct End {
    at: Point3,
    /// The way the chain leaves it.
    inward: Vec3,
}

struct Chain<'a> {
    points: Vec<Point3>,
    /// None of a closed chain.
    ends: Vec<End>,
    blocks: Vec<Block>,
    off: f64,
    how: &'a Reading,
}

impl<'a> Chain<'a> {
    fn new(points: Vec<Point3>, off: f64, how: &'a Reading) -> Option<Self> {
        let mut blocks: Vec<Block> = Vec::new();
        for (i, pair) in points.windows(2).enumerate() {
            let [a, b] = *pair else { continue };
            match blocks.last_mut() {
                Some(block) if block.segments.len() < BLOCK => block.grown(i, a, b),
                _ => {
                    let mut block = Block {
                        lo: a,
                        hi: a,
                        segments: Vec::new(),
                    };
                    block.grown(i, a, b);
                    blocks.push(block);
                }
            }
        }
        let end = |at: &Point3, next: Option<&Point3>| End {
            at: *at,
            inward: next.map_or(Vec3::ZERO, |p| *p - *at),
        };
        let ends = match (how.closed, points.first(), points.last()) {
            (false, Some(first), Some(last)) => vec![
                end(first, points.iter().find(|p| *p != first)),
                end(last, points.iter().rfind(|p| *p != last)),
            ],
            _ => Vec::new(),
        };
        (!blocks.is_empty()).then_some(Chain {
            points,
            ends,
            blocks,
            off,
            how,
        })
    }

    /// `p` against the chain, looked for first beside the segment `near`.
    fn read(&self, p: Point3, near: usize) -> Read {
        let last = self.points.len().saturating_sub(2);
        let mut foot = Foot {
            distance: f64::INFINITY,
            segment: 0,
            at: p,
            end: None,
        };
        let first = self.blocks.get(near >> BLOCK_BITS);
        for block in first.into_iter().chain(&self.blocks) {
            if block.distance(p) >= foot.distance {
                continue;
            }
            for &(i, a, b) in &block.segments {
                let (distance, t) = segment_point_distance(a, b, p);
                if distance < foot.distance {
                    let end = if self.how.closed {
                        None
                    } else if i == 0 && t <= 0.0 {
                        Some(a)
                    } else if i == last && t >= 1.0 {
                        Some(b)
                    } else {
                        None
                    };
                    foot = Foot {
                        distance,
                        segment: i,
                        at: a + (b - a) * t,
                        end,
                    };
                }
            }
        }
        let (beside, run) = match foot.end {
            None => (foot.distance, 0.0),
            Some(end) => {
                let over = self.how.sweep.map_or(0.0, |d| (p - end).dot(d).abs());
                (over, self.run(end, p))
            }
        };
        Read {
            p,
            foot,
            beside,
            past: (run > self.how.on).then_some(run),
        }
    }

    /// How far `p` is past the end `end`, the end being its foot.
    fn run(&self, end: Point3, p: Point3) -> f64 {
        let off = p - end;
        self.how
            .sweep
            .map_or(off, |d| off - d * off.dot(d))
            .length()
    }

    /// Keeps in `out` the largest distance beside the chain on the way from `a` to `b`, all of it
    /// nearest the end `end`: the height over the end where the way comes within
    /// [`Reading::on`] of the line through the end along the sweep, largest where it comes in or
    /// goes out. The curve may lie `off` from the way and the chain's own from its chords, so that
    /// much more counts too. With no sweep all of it is past the end.
    fn keep_over_end(&self, end: Point3, [a, b]: [&Read; 2], off: f64, out: &mut Spread) {
        let Some(d) = self.how.sweep else { return };
        let on = self.how.on + off + self.off;
        let flat = |v: Vec3| v - d * v.dot(d);
        let (from, by) = (flat(a.p - end), flat(b.p - a.p));
        let nearest = -from.dot(by) / by.dot(by);
        let along = !nearest.is_finite(); // along the sweep: as far past the end all the way
        let closest = if along { from } else { from + by * nearest };
        let room = on * on - closest.dot(closest);
        if room < 0.0 {
            return;
        }
        let (lo, hi) = if along {
            (0.0, 1.0)
        } else {
            let half = (room / by.dot(by)).sqrt();
            ((nearest - half).max(0.0), (nearest + half).min(1.0))
        };
        if lo > hi {
            return;
        }
        for t in [lo, hi] {
            let p = a.p + (b.p - a.p) * t;
            let distance = (p - end).dot(d).abs();
            if distance > found(out.beside) {
                out.beside = Some(Stray { distance, at: p });
            }
        }
    }

    /// The largest run past an end that a point between `a` and `b` can have, and the middle of the part
    /// that may have it, by its share of the way. A point whose foot is
    /// the end lies behind the plane square to the chain there, and no nearer the foot of `a` or of
    /// `b` than the end; what those three planes leave of the stretch has its largest run where it
    /// begins or stops.
    fn most_run(&self, a: &Read, b: &Read) -> (f64, f64) {
        let length = a.p.distance(b.p);
        let (mut most, mut middle) = (0.0_f64, 0.5_f64);
        for end in &self.ends {
            // Each at `a` and at `b`: not above zero where the end can be the foot.
            let nearer = |f: Point3| [a.p, b.p].map(|p| (f - end.at).dot((p - end.at) + (p - f)));
            let planes = [
                [a.p, b.p].map(|p| (p - end.at).dot(end.inward)),
                nearer(a.foot.at),
                nearer(b.foot.at),
            ];
            let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
            for [at_a, at_b] in planes {
                match (at_a > 0.0, at_b > 0.0) {
                    (true, true) => hi = -1.0,
                    (true, false) => lo = lo.max(at_a / (at_a - at_b)),
                    (false, true) => hi = hi.min(at_a / (at_a - at_b)),
                    (false, false) => {}
                }
            }
            if lo > hi {
                continue;
            }
            let [from, to] = [lo, hi].map(|t| self.run(end.at, a.p + (b.p - a.p) * t));
            let run = from.max(to);
            if run > self.how.on && run > most && (hi - lo) * length > TOUCH * run {
                (most, middle) = (run, 0.5 * (lo + hi));
            }
        }
        (most, middle)
    }

    /// How far the chain bends from the chord between two feet.
    fn bend(&self, a: &Foot, b: &Foot) -> f64 {
        let (lo, hi) = (a.segment.min(b.segment), a.segment.max(b.segment));
        if hi - lo > MOST_BENDS {
            return f64::INFINITY;
        }
        let between = self.points.get(lo + 1..=hi).unwrap_or_default();
        between
            .iter()
            .map(|v| segment_point_distance(a.at, b.at, *v).0)
            .fold(0.0, f64::max)
    }

    /// The largest distances of the polyline `points`, which the curve lies within `off` of, from
    /// the chain, kept in `out` where larger than those there, and how much larger the polyline's
    /// true one beside the chain can be: [`Reading::within`] or a ten-thousandth of it, where
    /// [`MOST_STEPS`] allow. The run past an end is found as closely, by its own size: a long run
    /// says nothing of how near the chain the rest is.
    fn stray_along(
        &self,
        k: &Kernel,
        points: &[Point3],
        off: f64,
        out: &mut Spread,
    ) -> Result<f64> {
        const OP: &str = "query::curve_spread::stray_along";
        let within = self.how.within;
        let mut todo: Vec<[Read; 2]> = Vec::new();
        let mut before: Option<Read> = None;
        for (i, p) in points.iter().enumerate() {
            if i % BETWEEN_POLLS == 0 {
                k.check_cancelled(OP)?;
            }
            let read = self.read(*p, before.map_or(0, |b| b.foot.segment));
            keep(out, &read);
            if let Some(before) = before {
                todo.push([before, read]);
            }
            before = Some(read);
        }
        let (mut steps, mut runs, mut left) = (0_usize, 0_usize, 0.0_f64);
        let mut looked = 0_usize;
        while let Some([a, b]) = todo.pop() {
            if looked % BETWEEN_POLLS == 0 {
                k.check_cancelled(OP)?;
            }
            looked += 1;
            // One end is the foot of both, and so of all between them (the points nearest one point
            // of the chain are a convex set). The run past it is largest at `a` or at `b`.
            if let (Some(end), true) = (a.foot.end, a.foot.end == b.foot.end) {
                self.keep_over_end(end, [&a, &b], off, out);
                continue;
            }
            let beside = self.beside_could_be_more(&a, &b, out);
            let (run, part) = self.most_run(&a, &b);
            let near = |more: f64, largest| more <= within.max(RELATIVE * found(largest));
            let further = runs < MOST_RUNS && !near(run - found(out.past), out.past);
            if (near(beside, out.beside) && !further) || steps >= MOST_STEPS {
                left = left.max(beside);
                continue;
            }
            steps += 1;
            runs += usize::from(further);
            let share = if further { part } else { 0.5 };
            let middle = self.read(a.p + (b.p - a.p) * share, a.foot.segment);
            keep(out, &middle);
            todo.push([middle, b]);
            todo.push([a, middle]);
        }
        Ok(left)
    }

    /// How much larger than the largest distance beside the chain in `out` one between `a` and `b`,
    /// whose feet are not one end, can be.
    fn beside_could_be_more(&self, a: &Read, b: &Read, out: &Spread) -> f64 {
        let length = a.p.distance(b.p);
        let slow = 0.5 * (a.foot.distance + b.foot.distance + length);
        let beside = match (a.past, b.past) {
            (None, None) => {
                slow.min(a.foot.distance.max(b.foot.distance) + self.bend(&a.foot, &b.foot))
            }
            _ => slow,
        };
        (beside - found(out.beside)).max(0.0)
    }
}

fn found(s: Option<Stray>) -> f64 {
    s.map_or(0.0, |s| s.distance)
}

/// Keeps `read` in `out` where it is farther than what is there.
fn keep(out: &mut Spread, read: &Read) {
    let (slot, distance) = match read.past {
        Some(run) => (&mut out.past, run),
        None => (&mut out.beside, read.beside),
    };
    if slot.is_none_or(|s| distance > s.distance) {
        *slot = Some(Stray {
            distance,
            at: read.p,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{det, PI};

    /// The polyline through `points` as a chain, against the polyline `curve`.
    fn stray(curve: &[Point3], chain: &[Point3], closed: bool, sweep: Option<Vec3>) -> Spread {
        let how = Reading {
            closed,
            sweep,
            on: 1e-5,
            within: 1e-6,
        };
        stray_as(curve, chain, &how)
    }

    fn stray_as(curve: &[Point3], chain: &[Point3], how: &Reading) -> Spread {
        let chain = Chain::new(chain.to_vec(), 0.0, how).unwrap();
        let mut out = Spread::default();
        out.within = chain
            .stray_along(&Kernel::default(), curve, 0.0, &mut out)
            .unwrap();
        out
    }

    /// A polyline of `n` chords round the circle of radius `r`.
    fn ring(r: f64, n: usize) -> Vec<Point3> {
        (0..=n)
            .map(|i| {
                let t = 2.0 * PI * i as f64 / n as f64;
                Vec3::new(r * det::cos(t), r * det::sin(t), 0.0)
            })
            .collect()
    }

    /// The circle of radius 10 touches the sides of the regular octagon round it at 0, 45, ...
    /// degrees, where every even station lies. It is farthest from the octagon half way between,
    /// `10 (1 - cos 22.5 deg)` = 0.761205 from the nearest side.
    #[test]
    fn the_largest_gap_between_touching_points_is_found() {
        let corner = 10.0 / det::cos(PI / 8.0);
        let octagon: Vec<Point3> = (0..=8)
            .map(|i| {
                let t = PI / 8.0 + PI / 4.0 * f64::from(i);
                Vec3::new(corner * det::cos(t), corner * det::sin(t), 0.0)
            })
            .collect();
        let s = stray(&ring(10.0, 4096), &octagon, true, None);
        let want = 10.0 * (1.0 - det::cos(PI / 8.0));
        let beside = s.beside.unwrap();
        assert!((beside.distance - want).abs() < 1e-4, "{s:?} vs {want}");
        assert!(s.past.is_none() && s.within < 1e-3 * want, "{s:?}");
    }

    /// One curve in chords of unlike lengths lies on itself: nothing but the chords' own bulge,
    /// `10 (1 - cos(pi / 1000))` = 4.9e-5, is found, and little more is left open.
    #[test]
    fn one_curve_cut_two_ways_lies_on_itself() {
        let s = stray(&ring(10.0, 4096), &ring(10.0, 1000), true, None);
        let bulge = 10.0 * (1.0 - det::cos(PI / 1000.0));
        let found = s.beside.unwrap().distance;
        assert!(found <= 1.01 * bulge, "{s:?} vs {bulge}");
        assert!(s.within <= 2.0 * bulge, "{s:?}");
    }

    /// The line y = 0 ... 20 at x = 27 against the chain from y = 5 to 15 there, 3 above it: 3
    /// beside it, and 5 past each end across the sweep. With no sweep a point past the end is as
    /// far as the end is.
    #[test]
    fn a_run_past_an_end_is_told_from_a_gap_beside() {
        let line = [Vec3::new(27.0, 0.0, 0.0), Vec3::new(27.0, 20.0, 0.0)];
        let chain = [Vec3::new(27.0, 5.0, 3.0), Vec3::new(27.0, 15.0, 3.0)];
        let s = stray(&line, &chain, false, Some(Vec3::Z));
        assert!((s.beside.unwrap().distance - 3.0).abs() < 1e-3, "{s:?}");
        assert!((s.past.unwrap().distance - 5.0).abs() < 1e-9, "{s:?}");
        let s = stray(&line, &chain, false, None);
        assert!(
            (s.past.unwrap().distance - 34f64.sqrt()).abs() < 1e-9,
            "{s:?}"
        );
    }

    /// The same line on the chain itself: it runs 5 past each end, and is nowhere beside it, not at
    /// the points a hair past an end either.
    #[test]
    fn a_run_past_an_end_leaves_no_gap_beside() {
        let line = [Vec3::new(27.0, 0.0, 0.0), Vec3::new(27.0, 20.0, 0.0)];
        let chain = [Vec3::new(27.0, 5.0, 0.0), Vec3::new(27.0, 15.0, 0.0)];
        for sweep in [Some(Vec3::Z), None] {
            let s = stray(&line, &chain, false, sweep);
            assert!(found(s.beside) < 1e-12 && s.within <= 1e-6, "{s:?}");
            assert!((s.past.unwrap().distance - 5.0).abs() < 1e-9, "{s:?}");
        }
    }

    /// The chain ends at the origin, and all of the line at x = 0 has that end as its foot: past it
    /// by 2e-5 where it starts and stops, and 10 over it where it crosses the sweep's line.
    #[test]
    fn a_crossing_over_an_end_is_a_gap_beside() {
        let chain = [Vec3::ZERO, Vec3::X];
        let line = [Vec3::new(0.0, 2e-5, 10.0), Vec3::new(0.0, -2e-5, 10.0)];
        let s = stray(&line, &chain, false, Some(Vec3::Z));
        assert!((s.beside.unwrap().distance - 10.0).abs() < 1e-9, "{s:?}");
        assert!((s.past.unwrap().distance - 2e-5).abs() < 1e-12, "{s:?}");
        // Climbing too, it is 10.5 over the end where it leaves the 1e-5 round that line.
        let line = [Vec3::new(0.0, 2e-5, 9.0), Vec3::new(0.0, -2e-5, 11.0)];
        let s = stray(&line, &chain, false, Some(Vec3::Z));
        assert!((s.beside.unwrap().distance - 10.5).abs() < 1e-9, "{s:?}");
        // Straight up inside those 1e-5 it is 11 over the end at its top.
        let line = [Vec3::new(0.0, 9e-6, 9.0), Vec3::new(0.0, 9e-6, 11.0)];
        let s = stray(&line, &chain, false, Some(Vec3::Z));
        assert!((s.beside.unwrap().distance - 11.0).abs() < 1e-9, "{s:?}");
        assert!(s.past.is_none(), "{s:?}");
        // 2e-5 to the side all the way it only runs past the end.
        let line = [Vec3::new(0.0, 2e-5, 10.0), Vec3::new(-1.0, 2e-5, 10.0)];
        let s = stray(&line, &chain, false, Some(Vec3::Z));
        assert!(s.beside.is_none(), "{s:?}");
        assert!((s.past.unwrap().distance - 1.0).abs() < 1e-9, "{s:?}");
    }

    /// The chain goes from the origin round to a side at y = -20, and the line at y = -9 has both
    /// ends' feet on that side. Between x = -sqrt 40 and sqrt 40 the origin is nearer, 9 off at the
    /// middle and 11 off where the side comes as near.
    #[test]
    fn a_run_past_an_end_between_two_feet_is_found_whole() {
        let chain = [
            [0.0, 0.0],
            [0.0, 20.0],
            [-30.0, 20.0],
            [-30.0, -20.0],
            [30.0, -20.0],
        ]
        .map(|[x, y]| Vec3::new(x, y, 0.0));
        let line = [Vec3::new(-15.0, -9.0, 0.0), Vec3::new(15.0, -9.0, 0.0)];
        for sweep in [Some(Vec3::Z), None] {
            let s = stray(&line, &chain, false, sweep);
            let past = s.past.unwrap().distance;
            assert!(past <= 11.0 + 1e-9 && past > 11.0 - 2e-3, "{s:?}");
            assert!((s.beside.unwrap().distance - 11.0).abs() < 2e-3, "{s:?}");
        }
        // The middle one of the points read is on the side's part here: the run is found all the same.
        let line = [Vec3::new(-29.0, -9.0, 0.0), Vec3::new(7.0, -9.0, 0.0)];
        let s = stray(&line, &chain, false, Some(Vec3::Z));
        assert!(s.past.unwrap().distance > 11.0 - 2e-3, "{s:?}");
    }

    /// The same chain with its side at y = -18.01: on the line at y = -9 the origin is nearer only
    /// where x^2 < 9.01^2 - 81, 0.849 long. That is shorter than the 1 the distance is wanted to, but
    /// the run there is 9 at the middle and 9.01 where it begins. The part is found wherever on the line
    /// it lies.
    #[test]
    fn a_short_part_past_an_end_is_found_by_its_run() {
        let chain = [
            [0.0, 0.0],
            [0.0, 20.0],
            [-30.0, 20.0],
            [-30.0, -18.01],
            [30.0, -18.01],
        ]
        .map(|[x, y]| Vec3::new(x, y, 0.0));
        let how = Reading {
            closed: false,
            sweep: Some(Vec3::Z),
            on: 1e-5,
            within: 1.0,
        };
        for [from, to] in [[-0.49, 0.49], [-0.49, 8.0], [-6.0, 0.6]] {
            let line = [from, to].map(|x| Vec3::new(x, -9.0, 0.0));
            let s = stray_as(&line, &chain, &how);
            let past = found(s.past);
            assert!(
                (9.0 - 1e-9..=9.01 + 1e-9).contains(&past),
                "{from} to {to}: {s:?}"
            );
        }
    }

    /// A cancelled operation stops the measuring.
    #[test]
    fn measuring_stops_when_cancelled() {
        let how = Reading {
            closed: true,
            sweep: None,
            on: 1e-5,
            within: 1e-6,
        };
        let chain = Chain::new(ring(10.0, 100), 0.0, &how).unwrap();
        let token = crate::kernel::CancelToken::new();
        let mut k = Kernel::default();
        k.set_cancel_token(token.clone());
        token.cancel();
        let stopped = chain.stray_along(&k, &ring(11.0, 100), 0.0, &mut Spread::default());
        assert!(stopped.is_err(), "{stopped:?}");
    }

    /// Against the slanted line z = y / 5 the gap grows along the curve: at y = 20 it is
    /// 20 / sqrt 26.
    #[test]
    fn a_growing_gap_is_largest_at_the_end() {
        let line = [Vec3::new(27.0, 0.0, 0.0), Vec3::new(27.0, 20.0, 0.0)];
        let chain = [Vec3::new(27.0, -10.0, -2.0), Vec3::new(27.0, 30.0, 6.0)];
        let s = stray(&line, &chain, false, Some(Vec3::Z));
        let beside = s.beside.unwrap();
        assert!(
            (beside.distance - 20.0 / 26f64.sqrt()).abs() < 1e-12,
            "{s:?}"
        );
        assert_eq!(beside.at, line[1]);
    }

    /// A cubic whose hull is 3 off its chord is cut into chords that stay within what is asked.
    #[test]
    fn a_bent_piece_is_cut_into_chords_near_it() {
        let cubic: Vec<Hom> = vec![
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 3.0, 0.0, 1.0],
            [2.0, 3.0, 0.0, 1.0],
            [3.0, 0.0, 0.0, 1.0],
        ];
        let (points, off) = chords(vec![cubic], 1e-3).unwrap();
        assert!(off <= 1e-3 && points.len() > 8, "{off} {}", points.len());
        // x = 3t, y = 9 t (1 - t) = x (3 - x).
        for p in &points {
            assert!((p.y - p.x * (3.0 - p.x)).abs() < 1e-12, "{p:?}");
        }
    }
}
