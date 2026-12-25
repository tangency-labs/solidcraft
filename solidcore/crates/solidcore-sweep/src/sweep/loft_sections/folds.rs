//! Whether the walls between two matched loft sections fold through themselves, and the start
//! of a smooth section that keeps them from it.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`walls_fold`]       | (none)   |
//! | [`unfolded_start`]   | (none)   |
//!
//! **The walls of two sections.** Between two sections the skin is ruled: the point of the first
//! at a run's parameter `u` joins the point of the second at the same `u` in a straight line,
//! `S(u, v) = (1 - v) A(u) + v B(u)`. With `D = B(u) - A(u)`, the wall's normal along that line
//! is `(1 - v) A'(u) × D + v B'(u) × D`: linear in `v`, so it vanishes on the line exactly where
//! `A' × D` and `B' × D` point opposite ways. Both are square to `D`, so the angle from the one
//! to the other, signed about `D`, goes round continuously with `u`, and the walls fold (the
//! normal turns over through a cusp and the wall passes through itself) exactly where that angle
//! reaches half a turn. Two parallel sections fold where their paired tangents point opposite
//! ways. The check samples the angle at exact points and derivatives of the sections' curves,
//! at the parameters the skin pairs them by ([`RunParams`]: each run's pieces on the widths that
//! keep the speed through each joint, as [`super::runs`] joins them, the run on `[0, 1]`), and
//! finds a fold where a sample is within [`HALF_TURN_TOL`] of half a turn, or where two samples
//! in a row lie on either side of it.
//!
//! **A smooth start.** Two sections that are each one smooth run pair by their runs' parameters
//! from their starts, so the second section's start is the one choice their pairing has. Where
//! the start nearest the first section's start folds, [`unfolded_start`] tries every start on a
//! grid of the run's parameter and takes the one whose angle turns least far from nought (the
//! bottleneck of the pairing), of equals the one nearest the old start along the run. Where
//! every start folds, the old one stays and the check refuses the loft.
//!
//! Deviations: both are only for sections in parallel planes, where the skin keeps the starts
//! the match gives (`create_skin_from_faces_traced` moves a start where a section's plane turns
//! from the one before).

use super::{cross3, derivative, det, dot3, to_world, wrap, Point2, Seg2, Traced, Vec2, Vec3};

/// How close to half a turn (radians) a sampled angle between the wall's normals at its two
/// ends counts as a fold: the wall's normal there is no more than rounding from vanishing.
pub(super) const HALF_TURN_TOL: f64 = 1e-9;
/// The fewest samples a run is checked at, and how many each of its pieces adds.
const SAMPLES_PER_PIECE: usize = 32;
/// The most samples a run is checked at.
const MOST_SAMPLES: usize = 4096;
/// [`unfolded_start`] tries as many starts round a smooth section as a run of this many more
/// pieces than it has is sampled at (so at least 256), and at most [`MOST_STARTS`].
const START_PIECES: usize = 8;
const MOST_STARTS: usize = 2048;
/// How much of the larger of `|A'| |D|` and `|B'| |D|` a normal at a wall's end must keep to have
/// a direction: below it the wall's line runs along its section there, and the sample is left out.
const NORMAL_SHARE: f64 = 1e-12;

/// A section's plane: its loop's plane coordinates placed in space.
#[derive(Clone, Copy, Debug)]
pub(super) struct Placed {
    pub(super) origin: Vec3,
    pub(super) x: Vec3,
    pub(super) y: Vec3,
}

impl Placed {
    fn point(&self, p: Point2) -> Vec3 {
        to_world(self.origin, self.x, self.y, p)
    }

    fn dir(&self, d: Vec2) -> Vec3 {
        self.x * d.x + self.y * d.y
    }

    fn normal(&self) -> Vec3 {
        cross3(self.x, self.y)
    }

    /// Whether `other`'s plane is parallel to this one, as the skin keeps a section's start
    /// (its planes within the kernel's angular zero, [`crate::math::EFF_ZERO_RAD`]).
    pub(super) fn parallel(&self, other: &Placed) -> bool {
        let (a, b) = (self.normal(), other.normal());
        let (la, lb) = (dot3(a, a).sqrt(), dot3(b, b).sqrt());
        let c = cross3(a, b);
        la > 0.0 && lb > 0.0 && dot3(c, c).sqrt() <= crate::math::EFF_ZERO_RAD * la * lb
    }
}

/// A loop's segments on the parameters the skin pairs them by: each run of segments (from one
/// that starts a run to the next) on `[0, 1]`, each segment on the width that keeps the speed
/// through the joint before it (`h[k+1] = h[k] |C'[k+1](0)| / |C'[k](1)|`, as
/// [`super::runs`] joins a run), its own parameter linear on it.
pub(super) struct RunParams<'a> {
    segs: &'a [Seg2],
    /// Each run's first segment, then the number of segments.
    bounds: Vec<usize>,
    /// Each segment's start on its run's parameter, and its width there.
    starts: Vec<f64>,
    widths: Vec<f64>,
}

impl<'a> RunParams<'a> {
    /// The runs of `segs`, each starting at a segment `starts_run` says starts one (the first
    /// always does). `None` for no segments or a run with no width.
    pub(super) fn new(segs: &'a [Seg2], starts_run: impl Fn(usize) -> bool) -> Option<Self> {
        let n = segs.len();
        if n == 0 {
            return None;
        }
        let mut bounds: Vec<usize> = (0..n).filter(|&i| i == 0 || starts_run(i)).collect();
        bounds.push(n);
        let mut raw = vec![0.0; n];
        for w in bounds.windows(2) {
            let (&a, &b) = (w.first()?, w.get(1)?);
            let mut h = 1.0;
            for i in a..b {
                if i > a {
                    let (before, here) = (segs.get(i - 1)?, segs.get(i)?);
                    let (out, into) = (len(derivative(before, 1.0)), len(derivative(here, 0.0)));
                    let ratio = into / out;
                    // A joint with no speed on one side: the pieces' lengths instead.
                    let ratio = if ratio.is_finite() && ratio > 0.0 {
                        ratio
                    } else {
                        let r = super::length(here) / super::length(before);
                        if r.is_finite() && r > 0.0 {
                            r
                        } else {
                            1.0
                        }
                    };
                    h *= ratio;
                }
                *raw.get_mut(i)? = h;
            }
        }
        let (mut starts, mut widths) = (vec![0.0; n], vec![0.0; n]);
        for w in bounds.windows(2) {
            let (&a, &b) = (w.first()?, w.get(1)?);
            let total: f64 = raw.get(a..b)?.iter().sum();
            if !(total.is_finite() && total > 0.0) {
                return None;
            }
            let mut at = 0.0;
            for i in a..b {
                let h = raw.get(i)? / total;
                *starts.get_mut(i)? = at;
                *widths.get_mut(i)? = h;
                at += h;
            }
        }
        Some(RunParams {
            segs,
            bounds,
            starts,
            widths,
        })
    }

    fn runs(&self) -> usize {
        self.bounds.len().saturating_sub(1)
    }

    /// The segments of run `r`.
    fn run(&self, r: usize) -> Option<std::ops::Range<usize>> {
        Some(*self.bounds.get(r)?..*self.bounds.get(r + 1)?)
    }

    /// The segment and its parameter at the parameter `u` of run `r`.
    fn place(&self, r: usize, u: f64) -> Option<(usize, f64)> {
        let range = self.run(r)?;
        let last = range.end.checked_sub(1)?;
        let i = range
            .clone()
            .find(|&i| {
                i == last
                    || self
                        .starts
                        .get(i)
                        .zip(self.widths.get(i))
                        .is_some_and(|(s, w)| u < s + w)
            })
            .unwrap_or(last);
        let (s, w) = (*self.starts.get(i)?, *self.widths.get(i)?);
        let t = if w > 0.0 {
            ((u - s) / w).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Some((i, t))
    }

    /// The point and the derivative's direction at the parameter `u` of run `r`.
    pub(super) fn at(&self, r: usize, u: f64) -> Option<(Point2, Vec2)> {
        let (i, t) = self.place(r, u)?;
        let s = self.segs.get(i)?;
        Some((s.point_at(t), derivative(s, t)))
    }

    /// Run `r`'s parameter at the parameter `t` of its segment `i`.
    fn param(&self, i: usize, t: f64) -> Option<f64> {
        Some(self.starts.get(i)? + t * self.widths.get(i)?)
    }
}

fn len(a: Vec2) -> f64 {
    (a.x * a.x + a.y * a.y).sqrt()
}

/// A sample of the walls: the point and derivative of the first section's run and of the
/// second's, in space.
type Pair = (Vec3, Vec3, Vec3, Vec3);

/// The angle from the wall's normal at the first section to its normal at the second, signed
/// about the wall's line from the first point to the second; `None` where either has no
/// direction (the points meet, or the line runs along a section).
fn turn((pa, ta, pb, tb): Pair) -> Option<f64> {
    let d = pb - pa;
    let dl = dot3(d, d).sqrt();
    let (n0, n1) = (cross3(ta, d), cross3(tb, d));
    let (l0, l1) = (dot3(n0, n0).sqrt(), dot3(n1, n1).sqrt());
    let scale = dot3(ta, ta).sqrt().max(dot3(tb, tb).sqrt()) * dl;
    if !(dl > 0.0)
        || !(scale.is_finite())
        || !(l0 > NORMAL_SHARE * scale)
        || !(l1 > NORMAL_SHARE * scale)
    {
        return None;
    }
    let sin = dot3(cross3(n0, n1), d) / dl;
    let cos = dot3(n0, n1);
    let a = det::atan2(sin, cos);
    a.is_finite().then_some(a)
}

/// The furthest the angle of [`turn`] goes from nought along `turns` (in order, round again to
/// the first when `closed`), or `None` where it reaches half a turn: within [`HALF_TURN_TOL`]
/// of it, or two samples in a row on either side of it.
fn furthest(turns: impl Iterator<Item = Option<f64>>, closed: bool) -> Option<f64> {
    furthest_within(turns, closed, f64::INFINITY)
}

/// [`furthest`], or `None` as soon as the angle goes further from nought than `bound`.
fn furthest_within(
    turns: impl Iterator<Item = Option<f64>>,
    closed: bool,
    bound: f64,
) -> Option<f64> {
    use std::f64::consts::PI;
    let (mut worst, mut first, mut last) = (0.0f64, None::<f64>, None::<f64>);
    let crosses = |a: f64, b: f64| (a - b).abs() > PI;
    for a in turns.flatten() {
        if a.abs() >= PI - HALF_TURN_TOL || a.abs() > bound || last.is_some_and(|b| crosses(a, b)) {
            return None;
        }
        worst = worst.max(a.abs());
        first.get_or_insert(a);
        last = Some(a);
    }
    if closed && first.zip(last).is_some_and(|(a, b)| crosses(a, b)) {
        return None;
    }
    Some(worst)
}

/// How many samples a run of `pieces` segments (the more of its two sections') is checked at.
fn samples(pieces: usize) -> usize {
    SAMPLES_PER_PIECE
        .saturating_mul(pieces.max(1))
        .min(MOST_SAMPLES)
}

/// Whether the ruled walls from the loop `a` (in the plane `pa`) to the loop `b` (in `pb`), both
/// cut alike and started alike, with `joins[i]` saying segment `i` goes on the run of the one
/// before it, fold through themselves anywhere (see the module notes).
pub(super) fn walls_fold(a: &Traced, pa: &Placed, b: &Traced, pb: &Placed, joins: &[bool]) -> bool {
    let starts_run = |i: usize| !joins.get(i).copied().unwrap_or(false);
    let (Some(ra), Some(rb)) = (
        RunParams::new(&a.segs, starts_run),
        RunParams::new(&b.segs, starts_run),
    ) else {
        return false;
    };
    if ra.runs() != rb.runs() {
        return false;
    }
    let one_run = ra.runs() == 1;
    let mut all: Vec<Option<f64>> = Vec::new();
    for r in 0..ra.runs() {
        let pieces = ra
            .run(r)
            .map_or(1, |x| x.len())
            .max(rb.run(r).map_or(1, |x| x.len()));
        let n = samples(pieces);
        // A closed loop of one run comes round to its start; runs of their own end on a vertex.
        let count = if one_run { n } else { n + 1 };
        let mut turns = Vec::new();
        for i in 0..count {
            let u = i as f64 / n as f64;
            let (Some((p, d)), Some((q, e))) = (ra.at(r, u), rb.at(r, u)) else {
                return false;
            };
            turns.push(turn((pa.point(p), pa.dir(d), pb.point(q), pb.dir(e))));
        }
        if !one_run && furthest(turns.iter().copied(), false).is_none() {
            return true;
        }
        all.extend(turns);
    }
    one_run && furthest(all.into_iter(), true).is_none()
}

/// For the loop `b` (in the plane `pb`, one smooth run from its own start) paired with the loop
/// `a` (in `pa`, one smooth run from its start), and `near`, the segment and parameter of `b`
/// where it would start: `None` when the walls from that start do not fold, else the start of
/// `b` on a grid of its run's parameter whose walls turn least far from nought, of equals the
/// nearest `near` along the run (also `None` when every start folds).
pub(super) fn unfolded_start(
    a: &Traced,
    pa: &Placed,
    b: &Traced,
    pb: &Placed,
    near: (usize, f64),
) -> Option<(usize, f64)> {
    let ra = RunParams::new(&a.segs, |_| false)?;
    let rb = RunParams::new(&b.segs, |_| false)?;
    let n = samples(a.segs.len().max(b.segs.len()).saturating_add(START_PIECES)).min(MOST_STARTS);
    let side = |r: &RunParams, p: &Placed, u: f64| {
        r.at(0, u.rem_euclid(1.0))
            .map(|(q, d)| (p.point(q), p.dir(d)))
    };
    let first: Vec<(Vec3, Vec3)> = (0..n)
        .map(|i| side(&ra, pa, i as f64 / n as f64))
        .collect::<Option<_>>()?;
    let from = rb.param(near.0, near.1)?;
    let pairs = |second: &dyn Fn(usize) -> Option<(Vec3, Vec3)>| {
        first
            .iter()
            .enumerate()
            .map(|(i, &(p, d))| second(i).and_then(|(q, e)| turn((p, d, q, e))))
            .collect::<Vec<_>>()
    };
    let at_near = pairs(&|i| side(&rb, pb, from + i as f64 / n as f64));
    if furthest(at_near.into_iter(), true).is_some() {
        return None;
    }
    let second: Vec<(Vec3, Vec3)> = (0..n)
        .map(|j| side(&rb, pb, j as f64 / n as f64))
        .collect::<Option<_>>()?;
    let mut best: Option<(f64, f64, usize)> = None;
    for shift in 0..n {
        // A start whose walls already turn as far as the best's somewhere is no better: the
        // samples stop there (`bound`).
        let bound = best.map_or(f64::INFINITY, |(w, _, _)| w);
        let turns = first.iter().enumerate().map(|(i, &(p, d))| {
            second
                .get(wrap(i + shift, n))
                .and_then(|&(q, e)| turn((p, d, q, e)))
        });
        let Some(worst) = furthest_within(turns, true, bound) else {
            continue;
        };
        let u = shift as f64 / n as f64;
        let off = (u - from).rem_euclid(1.0);
        let away = off.min(1.0 - off);
        if best.is_none_or(|(w, a, _)| worst < w || (worst == w && away < a)) {
            best = Some((worst, away, shift));
        }
    }
    let (_, _, shift) = best?;
    rb.place(0, shift as f64 / n as f64)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    /// A circle of radius `r` about the origin as four quarter arcs, counter-clockwise, or
    /// clockwise when `back`.
    fn circle(r: f64, back: bool) -> Traced {
        let sweep = if back { -FRAC_PI_2 } else { FRAC_PI_2 };
        let segs: Vec<Seg2> = (0..4)
            .map(|k| Seg2::Arc {
                center: Vec2::new(0.0, 0.0),
                radius: r,
                start: f64::from(k) * sweep,
                sweep,
            })
            .collect();
        Traced {
            from: (0..4).map(|i| vec![i]).collect(),
            hard: vec![true, false, false, false],
            marks: Vec::new(),
            segs,
        }
    }

    fn at(z: f64) -> Placed {
        Placed {
            origin: Vec3::new(0.0, 0.0, z),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        }
    }

    /// Two circles wound alike pair points whose tangents agree: a cone's walls, no fold. Wound
    /// opposite ways, every paired tangent points back along the other (the angle between the
    /// walls' normals is half a turn all round): they fold, and no start of the second keeps
    /// them from it, since every start pairs opposite tangents.
    #[test]
    fn circles_wound_alike_do_not_fold_and_wound_apart_fold_from_every_start() {
        let joins = [false, true, true, true];
        let (a, b) = (circle(10.0, false), circle(20.0, false));
        assert!(!walls_fold(&a, &at(0.0), &b, &at(30.0), &joins));
        assert_eq!(unfolded_start(&a, &at(0.0), &b, &at(30.0), (0, 0.0)), None);
        let turned = circle(20.0, true);
        assert!(walls_fold(&a, &at(0.0), &turned, &at(30.0), &joins));
        assert_eq!(
            unfolded_start(&a, &at(0.0), &turned, &at(30.0), (0, 0.0)),
            None
        );
    }

    /// A circle against a circle a quarter turn on: from the start opposite the first's, the
    /// walls are a cone turned half a turn, which folds at its waist; the start that pairs like
    /// points (a quarter of the run on from the second's own) does not fold.
    #[test]
    fn a_start_half_way_round_folds_and_the_start_that_pairs_like_points_does_not() {
        let a = circle(10.0, false);
        let mut b = circle(20.0, false);
        b.rotate_left(2);
        let joins = [false, true, true, true];
        assert!(walls_fold(&a, &at(0.0), &b, &at(30.0), &joins));
        let (e, t) = unfolded_start(&a, &at(0.0), &b, &at(30.0), (0, 0.0)).unwrap();
        assert!(e == 2 && t.abs() < 1e-9, "{e} {t}");
    }
}
