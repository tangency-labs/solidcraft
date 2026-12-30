//! A sweep path's segment as a plain value with its maths ([`PathSpan`]): a line, an arc, a sketch
//! curve on its plane, or a rational Bézier span in space; its ends and end directions, length,
//! the point a share of the way along it by length, the segment reversed or carried by a
//! placement, and points along it.
//!
//! One type for every kernel and application: the kernel interface re-exports it and the adapter's
//! path segment is it. The code moved here from the adapter unchanged, operation for operation,
//! so its results are bit-identical (pinned in the tests below).

use cad_values::{MAX_BEZIER_CTRL, Plane, Seg2, Vec2, Vec3};

use crate::bezier::{HPoint, MeasuredBezier, SpaceBezier};
use crate::profile::{Seg2Geom as _, split_unguarded};
use crate::sketch::{
    cross3, len3, plane_dir_to_world, plane_new, plane_normal, plane_to_world, seg_end,
    seg_end_tangent, seg_point_at, seg_polyline, seg_polyline_steps, seg_reversed, seg_start,
    seg_start_tangent, unit3,
};
use crate::vec_geom::Vec2Geom as _;

/// Dash phase carried along consecutive pieces of one path. The caller decides when a source
/// or visibility change starts a new run, and whether two endpoints share its canonical grid cell.
#[derive(Clone, Copy, Debug, Default)]
pub struct DashPhase {
    phase: f64,
    end: Option<Vec2>,
}

impl DashPhase {
    /// The preceding piece's endpoint, for a caller's canonical grid comparison.
    #[must_use]
    pub fn end(&self) -> Option<Vec2> {
        self.end
    }

    /// Start a new independent run.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The phase at this piece's start, then retain its endpoint and advanced phase. Segment
    /// lengths are supplied by the caller's existing curve-length evaluator, in path order.
    /// Closed pieces begin and end their own run. Invalid numbers reset the run and return None.
    pub fn advance(
        &mut self,
        ends: [Vec2; 2],
        closed: bool,
        lengths: impl IntoIterator<Item = f64>,
        pattern: &[f64],
        join_tolerance: f64,
        same_cell: bool,
    ) -> Option<f64> {
        let previous = *self;
        self.reset();
        if !ends.iter().all(|p| p.is_finite())
            || !join_tolerance.is_finite()
            || join_tolerance < 0.0
            || !pattern
                .iter()
                .all(|length| length.is_finite() && *length >= 0.0)
        {
            return None;
        }
        let length = lengths.into_iter().try_fold(0.0, |sum, length| {
            (length.is_finite() && length >= 0.0).then_some(sum + length)
        })?;
        let period: f64 = pattern.iter().sum();
        if !(length.is_finite() && period.is_finite() && period > 0.0) {
            return None;
        }
        let connected = !closed
            && previous
                .end
                .is_some_and(|end| end.dist(ends[0]) <= join_tolerance || same_cell);
        let phase = if connected { previous.phase } else { 0.0 };
        let next = (phase + length).rem_euclid(period);
        if !next.is_finite() {
            return None;
        }
        self.phase = next;
        self.end = (!closed).then_some(ends[1]);
        Some(phase)
    }
}

/// A 3D path segment of a sweep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathSpan {
    /// A line from `a` to `b`.
    Line {
        /// Its start.
        a: Vec3,
        /// Its end.
        b: Vec3,
    },
    /// An arc around `center`, turning by `angle` about `axis` (right hand) from `a`.
    Arc {
        /// Its start.
        a: Vec3,
        /// Its centre.
        center: Vec3,
        /// The axis it turns about.
        axis: Vec3,
        /// The angle it turns by, radians.
        angle: f64,
    },
    /// A free-form curve of a sketch (a Bézier or conic piece): `seg` on `plane`.
    Curve {
        /// The sketch plane.
        plane: Plane,
        /// The piece.
        seg: Seg2,
    },
    /// A rational Bézier span in space: a span of a drawn 3D sketch spline or of an edge's curve.
    Bezier(SpaceBezier),
}

/// Whether `rail` runs beside `path` at one distance all along it, within `tol`, from either of its
/// ends: segment for segment a parallel line, or an arc about the same axis turning by the same
/// angle, each starting and ending square across from the path's. A section carried along the path
/// square to it then keeps its place against the rail. The rail's first and last lines may run on
/// past the path's ends. `false` for free-form segments.
#[must_use]
pub fn runs_beside(path: &[PathSpan], rail: &[PathSpan], tol: f64) -> bool {
    let turned: Vec<PathSpan> = rail.iter().rev().map(PathSpan::reversed).collect();
    runs_beside_from(path, rail, tol) || runs_beside_from(path, &turned, tol)
}

fn runs_beside_from(path: &[PathSpan], rail: &[PathSpan], tol: f64) -> bool {
    let last = path.len().saturating_sub(1);
    // The rail's place beside the path where the path starts, carried along it: every end is held to
    // this one, so what is within `tol` on each of many spans can't add up along them.
    let mut place: Option<Vec3> = None;
    let joined = |r: &[PathSpan]| match r {
        [one, next] => len3(next.start() - one.end()) <= tol,
        _ => false,
    };
    // (written so that a NaN is no match)
    let mut beside = |i: usize, p: &PathSpan, q: &PathSpan| -> Option<bool> {
        let plain = |s: &PathSpan| match *s {
            PathSpan::Curve { plane, seg } => PathSpan::of_sketch(&plane, &seg),
            other => other,
        };
        let (p, q) = (plain(p), plain(q));
        let (t0, t1) = p.tangents()?;
        let (from, to) = (q.start() - p.start(), q.end() - p.end());
        let (behind, past) = (
            crate::vector::dot(from.into(), t0.into()),
            crate::vector::dot(to.into(), t1.into()),
        );
        let (from, to) = (from - t0 * behind, to - t1 * past);
        let before = *place.get_or_insert(from);
        let after = match p {
            PathSpan::Arc { axis, angle, .. } => {
                rotate_about(before, Vec3::default(), unit3(axis)?, angle)
            }
            _ => before,
        };
        place = Some(after);
        let held = len3(from - before) <= tol && len3(to - after) <= tol;
        let runs = match (p, q) {
            (PathSpan::Line { .. }, PathSpan::Line { .. }) => {
                let starts = behind.abs() <= tol || (i == 0 && behind < 0.0);
                let ends = past.abs() <= tol || (i == last && past > 0.0);
                starts && ends
            }
            (
                PathSpan::Arc {
                    center,
                    axis,
                    angle,
                    ..
                },
                PathSpan::Arc {
                    center: other,
                    axis: about,
                    angle: turn,
                    a,
                },
            ) => {
                let (k, about) = (unit3(axis)?, unit3(about)?);
                let same_way = crate::vector::dot(k.into(), about.into());
                let turn = if same_way < 0.0 { -turn } else { turn };
                let radius = len3(cross3(k, a - center));
                len3(cross3(k, about)) * radius <= tol
                    && len3(cross3(k, other - center)) <= tol
                    && (turn - angle).abs() * radius <= tol
                    && behind.abs() <= tol
                    && past.abs() <= tol
            }
            _ => false,
        };
        Some(held && runs)
    };
    !path.is_empty()
        && path.len() == rail.len()
        && rail.windows(2).all(joined)
        && path
            .iter()
            .zip(rail)
            .enumerate()
            .all(|(i, (p, q))| beside(i, p, q) == Some(true))
}

/// `p` turned by `angle` about the unit axis `k` through `center` (right hand).
#[must_use]
pub fn rotate_about(p: Vec3, center: Vec3, k: Vec3, angle: f64) -> Vec3 {
    let v = p - center;
    let (s, c) = crate::det::sin_cos(angle);
    center + v * c + cross3(k, v) * s + k * (crate::vector::dot(k.into(), v.into()) * (1.0 - c))
}

impl PathSpan {
    /// The segment made longer along its own curve by `before` mm at its start and `after` mm at
    /// its end: an arc turned further about its axis, a free-form span carried on past its
    /// parameters ([`SpaceBezier::extended`]). `None` for a line (move its end instead), for an
    /// arc of no radius or made longer than a whole turn, and where a span can't be carried on.
    #[must_use]
    pub fn lengthened(&self, before: f64, after: f64) -> Option<PathSpan> {
        match *self {
            PathSpan::Line { .. } => None,
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => {
                let k = unit3(axis)?;
                let spoke = cross3(k, a - center);
                let radius = len3(spoke);
                // a negative angle runs the other way round the axis
                let s = if angle < 0.0 { -1.0 } else { 1.0 };
                let turned = angle + s * (before + after) / radius;
                (radius > 0.0 && turned.abs() <= std::f64::consts::TAU).then(|| PathSpan::Arc {
                    a: rotate_about(a, center, k, -s * before / radius),
                    center,
                    axis,
                    angle: turned,
                })
            }
            PathSpan::Curve {
                plane,
                seg: seg @ (Seg2::Line { .. } | Seg2::Arc { .. }),
            } => PathSpan::of_sketch(&plane, &seg).lengthened(before, after),
            PathSpan::Curve { .. } | PathSpan::Bezier(_) => self
                .space_bezier()?
                .extended(before, after)
                .map(PathSpan::Bezier),
        }
    }

    /// Where the segment starts.
    #[must_use]
    pub fn start(&self) -> Vec3 {
        match *self {
            PathSpan::Line { a, .. } | PathSpan::Arc { a, .. } => a,
            PathSpan::Curve { plane, seg } => plane_to_world(&plane, seg_start(&seg)),
            PathSpan::Bezier(b) => b.start(),
        }
    }

    /// Where the segment ends.
    #[must_use]
    pub fn end(&self) -> Vec3 {
        match *self {
            PathSpan::Line { b, .. } => b,
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => unit3(axis).map_or(a, |k| rotate_about(a, center, k, angle)),
            PathSpan::Curve { plane, seg } => plane_to_world(&plane, seg_end(&seg)),
            PathSpan::Bezier(b) => b.end(),
        }
    }

    /// Unit directions of the path where the segment starts and ends.
    #[must_use]
    pub fn tangents(&self) -> Option<(Vec3, Vec3)> {
        match *self {
            PathSpan::Line { a, b } => {
                let t = unit3(b - a)?;
                Some((t, t))
            }
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => {
                let k = unit3(axis)?;
                let end = rotate_about(a, center, k, angle);
                // a negative angle runs the other way round the axis
                let s = if angle < 0.0 { -1.0 } else { 1.0 };
                Some((
                    unit3(cross3(k, a - center) * s)?,
                    unit3(cross3(k, end - center) * s)?,
                ))
            }
            PathSpan::Curve { plane, seg } => Some((
                unit3(plane_dir_to_world(&plane, seg_start_tangent(&seg)))?,
                unit3(plane_dir_to_world(&plane, seg_end_tangent(&seg)))?,
            )),
            PathSpan::Bezier(b) => Some((unit3(b.derivative(0.0)?)?, unit3(b.derivative(1.0)?)?)),
        }
    }

    /// The segment as the rational Bézier span in space that is the same curve on the same
    /// parameter: a sketch cubic, Bézier or conic carried onto its plane (an affine image keeps
    /// the weights). `None` for a line or an arc, which have closed forms of their own, and for a
    /// span that does not evaluate.
    #[must_use]
    pub fn space_bezier(&self) -> Option<SpaceBezier> {
        let PathSpan::Curve { plane, seg } = *self else {
            return match *self {
                PathSpan::Bezier(b) => Some(b),
                _ => None,
            };
        };
        let w = |p: Vec2, weight: f64| HPoint::weighted(plane_to_world(&plane, p), weight);
        match seg {
            Seg2::Cubic { p0, p1, p2, p3 } => {
                SpaceBezier::new(&[w(p0, 1.0), w(p1, 1.0), w(p2, 1.0), w(p3, 1.0)])
            }
            Seg2::Bezier { n, p } => {
                let ctrl: Vec<HPoint> = p
                    .get(..=usize::from(n))?
                    .iter()
                    .map(|q| w(*q, 1.0))
                    .collect();
                SpaceBezier::new(&ctrl)
            }
            Seg2::Conic {
                a,
                apex,
                b,
                w: weight,
            } => SpaceBezier::new(&[w(a, 1.0), w(apex, weight), w(b, 1.0)]),
            Seg2::Line { .. } | Seg2::Arc { .. } => None,
        }
    }

    /// A Bézier span that lies in one plane as the sketch curve on that plane that is the same
    /// curve, the other way from [`PathSpan::space_bezier`]: its controls within a picometre of the
    /// plane, and its weights what a sketch segment holds (all alike, or a conic's three).
    /// `None` for any other span (one that leaves every plane, or a straight one, which lies in
    /// many) and any other segment.
    #[must_use]
    pub fn flat(&self) -> Option<PathSpan> {
        let PathSpan::Bezier(b) = self else {
            return None;
        };
        let points: Vec<Vec3> = b
            .ctrl()
            .iter()
            .map(|q| q.project())
            .collect::<Option<_>>()?;
        let a = *points.first()?;
        let wide = |n: &Vec3| crate::vector::dot((*n).into(), (*n).into());
        // The widest triangle the controls make with the first, its normal the plane's.
        let (along, normal) = points
            .iter()
            .flat_map(|p| points.iter().map(move |q| (*p - a, cross3(*p - a, *q - a))))
            .max_by(|(_, m), (_, n)| wide(m).total_cmp(&wide(n)))?;
        let size = points.iter().map(|p| len3(*p - a)).fold(0.0, f64::max);
        if len3(normal) <= 1e-6 * size * size {
            return None;
        }
        let plane = plane_new(a, along, cross3(normal, along))?;
        let on = |d: Vec3, axis: Vec3| crate::vector::dot(d.into(), axis.into());
        let up = plane_normal(&plane);
        if points.iter().any(|p| on(*p - a, up).abs() > 1e-9) {
            return None;
        }
        let flat: Vec<Vec2> = points
            .iter()
            .map(|p| Vec2::new(on(*p - a, plane.x), on(*p - a, plane.y)))
            .collect();
        let weights: Vec<f64> = b.ctrl().iter().map(|q| q.w).collect();
        let first = weights.first()?;
        let alike = weights.iter().all(|w| (w - first).abs() <= 1e-15 * first);
        let seg = match (flat.as_slice(), weights.as_slice()) {
            // (the weights of a conic's ends scaled to one, which only moves its parameter)
            ([a, apex, b], [w0, w1, w2]) => Seg2::Conic {
                a: *a,
                apex: *apex,
                b: *b,
                w: w1 / (w0 * w2).sqrt(),
            },
            ([p0, p1, p2, p3], _) if alike => Seg2::Cubic {
                p0: *p0,
                p1: *p1,
                p2: *p2,
                p3: *p3,
            },
            (ctrl, _) if alike => {
                let mut p = [Vec2::new(0.0, 0.0); MAX_BEZIER_CTRL];
                p.get_mut(..ctrl.len())?.copy_from_slice(ctrl);
                Seg2::Bezier {
                    n: u8::try_from(b.degree()).ok()?,
                    p,
                }
            }
            _ => return None,
        };
        Some(PathSpan::Curve { plane, seg })
    }

    /// The segment's length: a line's and an arc's in closed form, a free-form span's by its
    /// arc-length integral ([`SpaceBezier::length`]). `None` for a segment that does not
    /// evaluate.
    #[must_use]
    pub fn length(&self) -> Option<f64> {
        let l = match *self {
            PathSpan::Line { a, b } => len3(a - b),
            PathSpan::Arc {
                a, center, angle, ..
            } => len3(a - center) * angle.abs(),
            PathSpan::Curve {
                plane,
                seg: seg @ (Seg2::Line { .. } | Seg2::Arc { .. }),
            } => {
                return PathSpan::of_sketch(&plane, &seg).length();
            }
            PathSpan::Curve { .. } | PathSpan::Bezier(_) => self.space_bezier()?.length()?,
        };
        l.is_finite().then_some(l)
    }

    /// The segment with its length known to a bound, however unevenly a free-form span's parameter
    /// runs along it ([`SpaceBezier::measured`]): for a cut whose place has to be right.
    /// [`Self::length`] reads such a span at fixed parameters. `None` for a segment that does not
    /// evaluate, or that takes more work to measure than a drawn curve needs.
    #[must_use]
    pub fn measured(&self) -> Option<MeasuredSpan> {
        let span = self.plain();
        let (length, curve) = match span {
            PathSpan::Line { .. } | PathSpan::Arc { .. } => (span.length()?, None),
            PathSpan::Curve { .. } | PathSpan::Bezier(_) => {
                let measured = span.space_bezier()?.measured()?;
                (measured.length(), Some(measured))
            }
        };
        Some(MeasuredSpan {
            span,
            length,
            curve,
        })
    }

    /// The point a fraction `f` (0…1) of the way along the segment by arc length, and the unit
    /// direction of travel there: a line's and an arc's in closed form (an arc's length grows
    /// with its angle), a free-form span's at the parameter where its arc-length integral reaches
    /// that fraction ([`SpaceBezier::along`]). `None` for a segment that does not evaluate or has
    /// no direction.
    #[must_use]
    pub fn along(&self, f: f64) -> Option<(Vec3, Vec3)> {
        let f = f.clamp(0.0, 1.0);
        match *self {
            PathSpan::Line { a, b } => Some((a + (b - a) * f, unit3(b - a)?)),
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => {
                let k = unit3(axis)?;
                let p = rotate_about(a, center, k, angle * f);
                Some((p, unit3(cross3(k, p - center) * angle.signum())?))
            }
            PathSpan::Curve {
                plane,
                seg: seg @ (Seg2::Line { .. } | Seg2::Arc { .. }),
            } => PathSpan::of_sketch(&plane, &seg).along(f),
            PathSpan::Curve { .. } | PathSpan::Bezier(_) => self.space_bezier()?.along(f),
        }
    }

    /// How far along `spans`, a path leading away from `corner` (each span starting where the
    /// one before it ends), it first lies more than `clear` beyond the plane through `corner`
    /// square to the unit `normal`, on the side the normal points to: arc length from the
    /// corner, exact on a line and over by at most a sixteenth of `clear` on a curve, and the whole
    /// length where the path never gets there. So a profile reaching no further than `clear` from
    /// the path cannot cross the plane at the first point found, which bounds where a mitre at the
    /// corner cuts its walls.
    ///
    /// Along a line the distance beyond the plane changes evenly, so the point is solved for. Along
    /// a curve it changes no faster than the arc length, so each step goes as far as the path
    /// still needs and cannot pass the first such point by more than the least step. `None` where a
    /// span does not evaluate or `clear` is not positive.
    #[must_use]
    pub fn length_until_beyond(
        spans: impl IntoIterator<Item = PathSpan>,
        corner: Vec3,
        normal: Vec3,
        clear: f64,
    ) -> Option<f64> {
        /// The most steps taken on curves; past them the rest of a curve counts by its whole length.
        const MOST: usize = 4096;
        let least = clear / 16.0;
        if least.is_nan() || least <= 0.0 {
            return None;
        }
        let beyond = |p: Vec3| crate::vector::dot((p - corner).into(), normal.into());
        let mut walked = 0.0;
        let mut steps = 0;
        for span in spans {
            let span = match span {
                PathSpan::Curve {
                    plane,
                    seg: seg @ Seg2::Line { .. },
                } => PathSpan::of_sketch(&plane, &seg),
                other => other,
            };
            let length = span.length()?;
            if let PathSpan::Line { a, b } = span {
                let (from, to) = (beyond(a), beyond(b));
                if from > clear {
                    return Some(walked);
                }
                if to > clear {
                    return Some(walked + length * ((clear - from) / (to - from)));
                }
                walked += length;
                continue;
            }
            let mut s = 0.0;
            loop {
                let (p, _) = span.along(if length > 0.0 { s / length } else { 1.0 })?;
                let short = clear - beyond(p);
                if short < 0.0 {
                    return Some(walked + s);
                }
                if s >= length || steps >= MOST {
                    break;
                }
                steps += 1;
                s = (s + short.max(least)).min(length);
            }
            walked += length;
        }
        Some(walked)
    }

    /// Whether, further than `from` along `spans` (each starting where the one before ends, lengths
    /// measured from the first's start), the path has a point both no more than `clear` beyond the
    /// plane through `corner` square to the unit `normal`, on the side the normal points to, and no
    /// further than `within` from `corner`: whether it comes back to where a mitre there cuts.
    ///
    /// Both distances change no faster than the arc length, so each step goes as far as the path
    /// still needs. A step is at least a sixteenth of `clear`, so only a point that far inside both
    /// limits is certain to be found. `true` where that cannot be measured.
    #[must_use]
    pub fn comes_back(
        spans: &[PathSpan],
        from: f64,
        corner: Vec3,
        normal: Vec3,
        clear: f64,
        within: f64,
    ) -> bool {
        /// The most steps taken; past them the path counts as coming back.
        const MOST: usize = 4096;
        let least = clear / 16.0;
        if least.is_nan() || least <= 0.0 {
            return true;
        }
        let mut walked = 0.0;
        let mut at = from;
        let mut steps = 0;
        for span in spans {
            let span = span.plain();
            let Some(length) = span.length() else {
                return true;
            };
            while at < walked + length {
                let f = if length > 0.0 {
                    (at - walked) / length
                } else {
                    1.0
                };
                let Some((p, _)) = span.along(f) else {
                    return true;
                };
                let beyond = crate::vector::dot((p - corner).into(), normal.into());
                let short = (beyond - clear).max(len3(p - corner) - within);
                if short <= 0.0 || steps >= MOST {
                    return true;
                }
                steps += 1;
                at += short.max(least);
            }
            walked += length;
        }
        false
    }

    /// The path of `spans` split at each length of `at` along it (from the first span's start):
    /// each part with the lengths it runs from and to. A split at a joint falls between the two
    /// spans, and one within 10⁻⁶ of an end or of the split before it is left out. `None` for a
    /// path with a free-form span, which is not split here.
    #[must_use]
    pub fn split_by_length(
        spans: &[PathSpan],
        at: &[f64],
    ) -> Option<Vec<(f64, f64, Vec<PathSpan>)>> {
        const JOINT: f64 = 1e-6;
        let mut at: Vec<f64> = at.to_vec();
        at.sort_by(f64::total_cmp);
        let mut next = at.into_iter().peekable();
        let mut parts = Vec::new();
        let mut part = Vec::new();
        let (mut from, mut walked) = (0.0, 0.0);
        for span in spans {
            let mut rest = span.plain();
            if !matches!(rest, PathSpan::Line { .. } | PathSpan::Arc { .. }) {
                return None;
            }
            let length = rest.length()?;
            // how much of this span is in parts already closed
            let mut done = 0.0;
            while let Some(x) = next.next_if(|x| *x <= walked + length - JOINT) {
                if x - from <= JOINT {
                    continue;
                }
                if x - (walked + done) > JOINT {
                    let (head, tail) = rest.split((x - walked - done) / (length - done))?;
                    part.push(head);
                    rest = tail;
                    done = x - walked;
                }
                parts.push((from, x, std::mem::take(&mut part)));
                from = x;
            }
            part.push(rest);
            walked += length;
        }
        parts.push((from, walked, part));
        Some(parts)
    }

    /// A sketch line or arc as the line or arc in space it is; any other span as it is.
    fn plain(&self) -> PathSpan {
        match *self {
            PathSpan::Curve {
                plane,
                seg: seg @ (Seg2::Line { .. } | Seg2::Arc { .. }),
            } => PathSpan::of_sketch(&plane, &seg),
            other => other,
        }
    }

    /// The part of the path of `spans` from the length `from` to the length `to` along it (from
    /// the first span's start): the spans between as they are, and the ones the two lengths fall
    /// in cut there, each the same curve as before. A cut within 10⁻⁶ of a joint falls between the
    /// two spans, and any other is where the spans' measured lengths ([`Self::measured`]) put it.
    /// `None` where nothing is left, or a span can't be measured.
    #[must_use]
    pub fn between(spans: &[PathSpan], from: f64, to: f64) -> Option<Vec<PathSpan>> {
        const JOINT: f64 = 1e-6;
        if from.is_nan() || to.is_nan() {
            return None;
        }
        let mut part = Vec::with_capacity(spans.len());
        let mut walked = 0.0;
        for span in spans {
            let measured = span.measured()?;
            let length = measured.length;
            let (a, b) = (from - walked, to - walked);
            walked += length;
            if a <= 0.0 && b >= length {
                part.push(*span);
                continue;
            }
            let (a, b) = (a.max(0.0), b.min(length));
            if b - a <= JOINT {
                continue;
            }
            let mut rest = measured;
            if length - b > JOINT {
                rest = rest.split(b)?.0.measured()?;
            }
            let rest = if a > JOINT {
                rest.split(a)?.1
            } else {
                rest.span
            };
            part.push(rest);
        }
        (!part.is_empty()).then_some(part)
    }

    /// A line or an arc cut in two the share `f` of the way along it; `None` for another span,
    /// which [`MeasuredSpan::split`] cuts.
    fn split(&self, f: f64) -> Option<(PathSpan, PathSpan)> {
        let (mid, _) = self.along(f)?;
        match *self {
            PathSpan::Line { a, b } => {
                Some((PathSpan::Line { a, b: mid }, PathSpan::Line { a: mid, b }))
            }
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => Some((
                PathSpan::Arc {
                    a,
                    center,
                    axis,
                    angle: angle * f,
                },
                PathSpan::Arc {
                    a: mid,
                    center,
                    axis,
                    angle: angle * (1.0 - f),
                },
            )),
            PathSpan::Curve {
                seg: Seg2::Line { .. } | Seg2::Arc { .. },
                ..
            } => self.plain().split(f),
            PathSpan::Curve { .. } | PathSpan::Bezier(_) => None,
        }
    }

    /// A free-form span cut in two at the parameter `t`; `None` for a line or an arc.
    fn split_at_parameter(&self, t: f64) -> Option<(PathSpan, PathSpan)> {
        match *self {
            PathSpan::Line { .. } | PathSpan::Arc { .. } => None,
            PathSpan::Curve { plane, seg } => {
                let (head, tail) = split_unguarded(&seg, t);
                Some((
                    PathSpan::Curve { plane, seg: head },
                    PathSpan::Curve { plane, seg: tail },
                ))
            }
            PathSpan::Bezier(b) => {
                let (head, tail) = crate::bezier::split(b.ctrl(), t);
                Some((
                    PathSpan::Bezier(SpaceBezier::new(&head)?),
                    PathSpan::Bezier(SpaceBezier::new(&tail)?),
                ))
            }
        }
    }

    /// Whether `p` lies on or beyond the plane through `corner` square to `normal`, on the side
    /// the normal points to, and no further than `reach` from the corner: what a mitre there cuts
    /// away of a wall, whose path may cross the plane again further off.
    #[must_use]
    pub fn beyond_corner(p: Vec3, corner: Vec3, normal: Vec3, reach: f64) -> bool {
        crate::vector::dot((p - corner).into(), normal.into()) >= 0.0 && len3(p - corner) <= reach
    }

    /// The segment the other way round.
    #[must_use]
    pub fn reversed(&self) -> PathSpan {
        match *self {
            PathSpan::Line { a, b } => PathSpan::Line { a: b, b: a },
            PathSpan::Arc {
                center,
                axis,
                angle,
                ..
            } => PathSpan::Arc {
                a: self.end(),
                center,
                axis: axis * -1.0,
                angle,
            },
            PathSpan::Curve { plane, seg } => PathSpan::Curve {
                plane,
                seg: seg_reversed(&seg),
            },
            PathSpan::Bezier(b) => PathSpan::Bezier(b.reversed()),
        }
    }

    /// The segment moved to start at `start`, its end where it is, to close a small gap before it:
    /// a line runs from `start`, a free-form span's first control point moves there (no point of it
    /// moves further than the gap), and an arc is turned and scaled about its end, so it stays an
    /// arc of the same angle. `None` where a point of the segment would move further than `most`
    /// (an arc of nearly a full turn), or for a start that is not finite.
    #[must_use]
    pub fn starting_at(&self, start: Vec3, most: f64) -> Option<PathSpan> {
        let gap = start - self.start();
        let moved = len3(gap);
        if moved.is_nan() || moved > most {
            return None;
        }
        let bezier = |b: &SpaceBezier| {
            let mut ctrl = b.ctrl().to_vec();
            let first = ctrl.first_mut()?;
            *first = HPoint::weighted(start, first.w);
            SpaceBezier::new(&ctrl).map(PathSpan::Bezier)
        };
        match *self {
            PathSpan::Line { b, .. } => Some(PathSpan::Line { a: start, b }),
            PathSpan::Bezier(ref b) => bezier(b),
            PathSpan::Curve {
                seg: Seg2::Line { .. },
                ..
            } => Some(PathSpan::Line {
                a: start,
                b: self.end(),
            }),
            PathSpan::Curve {
                plane,
                seg: seg @ Seg2::Arc { .. },
            } => PathSpan::of_sketch(&plane, &seg).starting_at(start, most),
            PathSpan::Curve { .. } => bezier(&self.space_bezier()?),
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => {
                let end = self.end();
                let (from, to) = (a - end, start - end);
                let (l0, l1) = (len3(from), len3(to));
                // The farthest point of the arc from its end: its start up to half a turn, then
                // the point across the circle. A point moves its distance from the end times the
                // gap over the chord.
                let far = if angle <= std::f64::consts::PI {
                    l0
                } else {
                    2.0 * len3(a - center)
                };
                if !(l0 > 0.0 && l1 > 0.0 && far * len3(gap) <= most * l0) {
                    return None;
                }
                // The turn of `from` onto `to`: its cosine, and its axis times its sine.
                let scale = 1.0 / (l0 * l1);
                let c = crate::vector::dot(from.into(), to.into()) * scale;
                if c.is_nan() || c <= 0.0 {
                    return None;
                }
                let k = cross3(from, to) * scale;
                let turned = |v: Vec3| {
                    v * c + cross3(k, v) + k * (crate::vector::dot(k.into(), v.into()) / (1.0 + c))
                };
                Some(PathSpan::Arc {
                    a: start,
                    center: end + turned(center - end) * (l1 / l0),
                    axis: turned(axis),
                    angle,
                })
            }
        }
    }

    /// The segment carried by the rigid motion `point` of points and `vector` of directions
    /// (a placement); `None` where a carried span no longer evaluates.
    #[must_use]
    pub fn mapped(
        &self,
        point: impl Fn(Vec3) -> Vec3,
        vector: impl Fn(Vec3) -> Vec3,
    ) -> Option<PathSpan> {
        Some(match *self {
            PathSpan::Line { a, b } => PathSpan::Line {
                a: point(a),
                b: point(b),
            },
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => PathSpan::Arc {
                a: point(a),
                center: point(center),
                axis: vector(axis),
                angle,
            },
            PathSpan::Curve { plane, seg } => PathSpan::Curve {
                plane: plane_new(point(plane.origin), vector(plane.x), vector(plane.y))?,
                seg,
            },
            PathSpan::Bezier(b) => PathSpan::Bezier(b.mapped(point)?),
        })
    }

    /// A sketch segment on `plane` as the path segment that is the same curve: a line, an arc
    /// about the plane's normal, or the free curve on its plane.
    #[must_use]
    pub fn of_sketch(plane: &Plane, s: &Seg2) -> PathSpan {
        let w = |p: Vec2| plane_to_world(plane, p);
        match *s {
            Seg2::Line { a, b } => PathSpan::Line { a: w(a), b: w(b) },
            Seg2::Arc { center, sweep, .. } => PathSpan::Arc {
                a: w(seg_start(s)),
                center: w(center),
                axis: plane_normal(plane) * sweep.signum(),
                angle: sweep.abs(),
            },
            Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. } => PathSpan::Curve {
                plane: *plane,
                seg: *s,
            },
        }
    }

    /// The path with each free-form curve as the lines of its polyline within 0.01 mm, as the
    /// sheet sweeps follow it.
    #[must_use]
    pub fn flattened(path: &[PathSpan]) -> Vec<PathSpan> {
        path.iter()
            .flat_map(|s| match *s {
                PathSpan::Curve { plane, seg } => seg_polyline(&seg, 1e-2)
                    .windows(2)
                    .filter_map(|q| match q {
                        [a, b] => Some(PathSpan::Line {
                            a: plane_to_world(&plane, *a),
                            b: plane_to_world(&plane, *b),
                        }),
                        _ => None,
                    })
                    .collect(),
                _ => vec![*s],
            })
            .collect()
    }

    /// Point at native parameter `t` in `[0, 1]`.
    #[must_use]
    pub fn point_on(&self, t: f64) -> Option<Vec3> {
        let t = t.clamp(0.0, 1.0);
        match *self {
            PathSpan::Line { a, b } => Some(a + (b - a) * t),
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => Some(rotate_about(a, center, unit3(axis)?, angle * t)),
            PathSpan::Curve { plane, seg } => Some(plane_to_world(&plane, seg_point_at(&seg, t))),
            PathSpan::Bezier(b) => b.point(t),
        }
    }

    /// Exact interior parameter values `t` in `(0, 1)` where this span meets the plane through
    /// `origin` with normal `normal`.
    ///
    /// Returns an empty vector when the plane normal is degenerate, the span lies in or parallel
    /// to the plane, or no interior meeting point exists.
    #[must_use]
    pub fn plane_crossings(&self, origin: Vec3, normal: Vec3) -> Vec<f64> {
        let Some(n) = unit3(normal) else {
            return Vec::new();
        };
        if !origin.is_finite() {
            return Vec::new();
        }
        let dot = |v: Vec3| crate::vector::dot(v.into(), n.into());
        match *self {
            PathSpan::Line { a, b } => {
                let d = b - a;
                let denom = dot(d);
                if denom.abs() <= 1e-12 * len3(d).max(1.0) {
                    return Vec::new();
                }
                let t = dot(origin - a) / denom;
                if t > 1e-12 && t < 1.0 - 1e-12 {
                    vec![t]
                } else {
                    Vec::new()
                }
            }
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => {
                let Some(k) = unit3(axis) else {
                    return Vec::new();
                };
                if !(angle.is_finite() && angle.abs() > 1e-12) {
                    return Vec::new();
                }
                let v = a - center;
                let v_par = k * crate::vector::dot(k.into(), v.into());
                let u = v - v_par;
                let w = cross3(k, u);
                let radius = len3(u);
                if !(radius > 1e-12 && radius.is_finite()) {
                    return Vec::new();
                }
                let c0 = dot(center + v_par - origin);
                let ca = dot(u);
                let cb = dot(w);
                let amp = crate::det::hypot(ca, cb);
                if amp <= 1e-12 * radius {
                    return Vec::new();
                }
                let ratio = -c0 / amp;
                if ratio.abs() > 1.0 + 1e-12 {
                    return Vec::new();
                }
                let phi = crate::det::atan2(cb, ca);
                let delta = crate::det::acos(ratio.clamp(-1.0, 1.0));
                let lo = angle.min(0.0);
                let hi = angle.max(0.0);
                let tau = std::f64::consts::TAU;
                let mut roots = Vec::new();
                for base in [phi + delta, phi - delta] {
                    let m_lo = ((lo - base) / tau).floor() as i64 - 1;
                    let m_hi = ((hi - base) / tau).ceil() as i64 + 1;
                    // Guard against absurdly huge turn counts.
                    if m_hi.saturating_sub(m_lo) > 2048 {
                        continue;
                    }
                    for m in m_lo..=m_hi {
                        let theta = base + (m as f64) * tau;
                        let t = theta / angle;
                        if t > 1e-12 && t < 1.0 - 1e-12 {
                            roots.push(t);
                        }
                    }
                }
                dedup_params(&mut roots, 1e-11);
                roots
            }
            PathSpan::Curve {
                plane,
                seg: seg @ (Seg2::Line { .. } | Seg2::Arc { .. }),
            } => PathSpan::of_sketch(&plane, &seg).plane_crossings(origin, normal),
            PathSpan::Curve { .. } | PathSpan::Bezier(_) => {
                let Some(b) = self.space_bezier() else {
                    return Vec::new();
                };
                let ctrl = b.ctrl();
                let w_scale = ctrl.iter().fold(0.0_f64, |m, h| m.max(h.w.abs()));
                if !(w_scale > 0.0 && w_scale.is_finite()) {
                    return Vec::new();
                }
                let coeffs: Vec<f64> = ctrl
                    .iter()
                    .map(|h| dot(h.xyz() - origin * h.w) / w_scale)
                    .collect();
                let max_coord = ctrl.iter().fold(1.0_f64, |m, h| {
                    let p = h.xyz() / w_scale;
                    m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs())
                });
                let max_coeff = coeffs.iter().fold(0.0_f64, |m, &c| m.max(c.abs()));
                if !(max_coeff > 1e-12 * max_coord && max_coeff.is_finite()) {
                    return Vec::new();
                }
                let normalized: Vec<f64> = coeffs.iter().map(|&c| c / max_coeff).collect();
                bernstein_interior_roots(&normalized)
            }
        }
    }

    /// Points along the segment (an arc within `tol` of its chords), without its start.
    #[must_use]
    pub fn points_after_start(&self, tol: f64) -> Vec<Vec3> {
        match *self {
            PathSpan::Line { b, .. } => vec![b],
            PathSpan::Curve { plane, seg } => seg_polyline(&seg, tol)
                .into_iter()
                .skip(1)
                .map(|q| plane_to_world(&plane, q))
                .collect(),
            PathSpan::Bezier(b) => b.polyline(tol),
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => {
                let Some(k) = unit3(axis) else { return vec![a] };
                let r = len3(a - center);
                let step = if r > tol {
                    2.0 * crate::det::acos(1.0 - tol / r)
                } else {
                    angle.abs()
                };
                let n = ((angle.abs() / step.max(1e-6)).ceil() as usize).clamp(1, 512);
                (1..=n)
                    .map(|i| rotate_about(a, center, k, angle * i as f64 / n as f64))
                    .collect()
            }
        }
    }

    /// As [`PathSpan::points_after_start`], also including exact interior crossing points with
    /// each plane `(origin, normal)` in `planes` in parameter order.
    ///
    /// When no curved span crosses any given plane strictly in its interior, returns the exact
    /// same points as [`PathSpan::points_after_start`].
    #[must_use]
    pub fn points_after_start_at_planes(&self, tol: f64, planes: &[(Vec3, Vec3)]) -> Vec<Vec3> {
        let straight = matches!(
            *self,
            PathSpan::Line { .. }
                | PathSpan::Curve {
                    seg: Seg2::Line { .. },
                    ..
                }
        );
        if straight
            || planes
                .iter()
                .all(|&(origin, normal)| self.plane_crossings(origin, normal).is_empty())
        {
            return self.points_after_start(tol);
        }
        let steps = match *self {
            PathSpan::Line { .. } => 1,
            PathSpan::Curve { seg, .. } => seg_polyline_steps(&seg, tol),
            PathSpan::Bezier(b) => b.polyline_steps(tol),
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } => {
                if unit3(axis).is_none() {
                    return vec![a];
                }
                let r = len3(a - center);
                let step = if r > tol {
                    2.0 * crate::det::acos(1.0 - tol / r)
                } else {
                    angle.abs()
                };
                ((angle.abs() / step.max(1e-6)).ceil() as usize).clamp(1, 512)
            }
        };
        self.points_after_start_with_steps_at_planes(steps, tol, planes)
    }

    /// Uniform `steps` samples along the span (without its start), augmented with exact interior
    /// plane crossings from `planes` in parameter order.
    #[must_use]
    pub fn points_after_start_with_steps_at_planes(
        &self,
        steps: usize,
        tol: f64,
        planes: &[(Vec3, Vec3)],
    ) -> Vec<Vec3> {
        let mut crossings = Vec::new();
        for &(origin, normal) in planes {
            crossings.extend(self.plane_crossings(origin, normal));
        }
        dedup_params(&mut crossings, 1e-9);
        if crossings.is_empty() {
            return if steps == 0 {
                self.points_after_start(tol)
            } else {
                (1..=steps)
                    .filter_map(|i| self.point_on(i as f64 / steps as f64))
                    .collect()
            };
        }
        let steps = steps.max(1);
        let unit_planes: Vec<(Vec3, Vec3)> = planes
            .iter()
            .filter_map(|&(o, n)| unit3(n).map(|u| (o, u)))
            .collect();
        let min_plane_dist = |t: f64| -> f64 {
            let Some(p) = self.point_on(t) else {
                return f64::INFINITY;
            };
            unit_planes
                .iter()
                .map(|&(o, n)| {
                    let d = p - o;
                    (d.x * n.x + d.y * n.y + d.z * n.z).abs()
                })
                .fold(f64::INFINITY, f64::min)
        };
        let mut params = Vec::with_capacity(steps + crossings.len());
        let mut drop_crossing = vec![false; crossings.len()];
        for i in 1..steps {
            let t = i as f64 / steps as f64;
            let mut has_near = false;
            let mut uniform_better = true;
            let mut dt_cache: Option<f64> = None;
            for &c in &crossings {
                if (t - c).abs() <= 1e-6 {
                    has_near = true;
                    let dt = *dt_cache.get_or_insert_with(|| min_plane_dist(t));
                    let dc = min_plane_dist(c);
                    if dt > dc || (dt > 0.0 && dt == dc) {
                        uniform_better = false;
                        break;
                    }
                }
            }
            if !has_near {
                params.push(t);
            } else if uniform_better {
                params.push(t);
                for (c, drop) in crossings.iter().zip(&mut drop_crossing) {
                    if (t - *c).abs() <= 1e-6 {
                        *drop = true;
                    }
                }
            }
        }
        for (&c, &drop) in crossings.iter().zip(&drop_crossing) {
            if !drop {
                params.push(c);
            }
        }
        params.sort_by(f64::total_cmp);
        params.push(1.0);
        params
            .into_iter()
            .filter_map(|t| {
                if t >= 1.0 {
                    Some(self.end())
                } else {
                    self.point_on(t)
                }
            })
            .collect()
    }
}

fn dedup_params(params: &mut Vec<f64>, tol: f64) {
    params.sort_by(f64::total_cmp);
    let mut kept: Vec<f64> = Vec::with_capacity(params.len());
    for &t in params.iter() {
        if kept.last().is_none_or(|&prev| t - prev > tol) {
            kept.push(t);
        }
    }
    *params = kept;
}

/// Evaluate a 1D Bernstein polynomial at `t` in `[0, 1]` by de Casteljau's algorithm.
fn eval_bernstein(coeffs: &[f64], t: f64) -> f64 {
    let mut work = coeffs.to_vec();
    let u = 1.0 - t;
    while work.len() > 1 {
        let mut next = Vec::with_capacity(work.len() - 1);
        for pair in work.windows(2) {
            if let [a, b] = *pair {
                next.push(a * u + b * t);
            }
        }
        work = next;
    }
    work.first().copied().unwrap_or(0.0)
}

/// Split a 1D Bernstein polynomial at its midpoint `0.5` into its left and right halves.
fn split_bernstein_mid(coeffs: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let mut left = Vec::with_capacity(coeffs.len());
    let mut right = Vec::with_capacity(coeffs.len());
    let mut work = coeffs.to_vec();
    while let (Some(&f), Some(&l)) = (work.first(), work.last()) {
        left.push(f);
        right.push(l);
        let mut next = Vec::with_capacity(work.len().saturating_sub(1));
        for pair in work.windows(2) {
            if let [a, b] = *pair {
                next.push(0.5 * (a + b));
            }
        }
        work = next;
    }
    right.reverse();
    (left, right)
}

/// Count sign changes among nonzero Bernstein coefficients.
fn bernstein_sign_changes(coeffs: &[f64]) -> usize {
    let mut changes = 0usize;
    let mut prev: Option<f64> = None;
    for &c in coeffs {
        if c == 0.0 {
            continue;
        }
        if let Some(p) = prev
            && (p < 0.0) != (c < 0.0)
        {
            changes += 1;
        }
        prev = Some(c);
    }
    changes
}

/// Isolate all interior roots in `(0, 1)` of a 1D Bernstein polynomial `coeffs`.
fn bernstein_interior_roots(coeffs: &[f64]) -> Vec<f64> {
    const MAX_DEPTH: usize = 52;
    const MAX_SUBDIVISIONS: usize = 4096;
    if coeffs.len() < 2 || !coeffs.iter().all(|c| c.is_finite()) {
        return Vec::new();
    }
    let scale = coeffs.iter().fold(0.0_f64, |m, &c| m.max(c.abs()));
    if !(scale > 0.0 && scale.is_finite()) {
        return Vec::new();
    }
    let mut roots = Vec::new();
    let mut stack: Vec<(Vec<f64>, f64, f64, usize)> = vec![(coeffs.to_vec(), 0.0, 1.0, 0)];
    let mut subdivisions = 0usize;
    while let Some((c, lo, hi, depth)) = stack.pop() {
        if c.iter().all(|&v| v > 0.0) || c.iter().all(|&v| v < 0.0) {
            continue;
        }
        let changes = bernstein_sign_changes(&c);
        let (Some(&first), Some(&last)) = (c.first(), c.last()) else {
            continue;
        };
        // Variation diminishing: a single sign change with opposite nonzero endpoints guarantees
        // one unique simple root in (lo, hi); bisect directly on the original polynomial.
        if changes == 1 && first != 0.0 && last != 0.0 && ((first < 0.0) != (last < 0.0)) {
            let mut a = lo;
            let mut b = hi;
            let mut fa = eval_bernstein(coeffs, a);
            for _ in 0..64 {
                let mid = 0.5 * (a + b);
                if b - a <= 1e-14 {
                    break;
                }
                let fm = eval_bernstein(coeffs, mid);
                if fm == 0.0 {
                    a = mid;
                    b = mid;
                    break;
                }
                if (fa < 0.0) == (fm < 0.0) {
                    a = mid;
                    fa = fm;
                } else {
                    b = mid;
                }
            }
            let r = 0.5 * (a + b);
            if r > 1e-12 && r < 1.0 - 1e-12 {
                roots.push(r);
            }
            continue;
        }
        if hi - lo <= 1e-13 || depth >= MAX_DEPTH || subdivisions >= MAX_SUBDIVISIONS {
            let mid = 0.5 * (lo + hi);
            if mid > 1e-12 && mid < 1.0 - 1e-12 && eval_bernstein(coeffs, mid).abs() <= 1e-9 * scale
            {
                roots.push(mid);
            }
            continue;
        }
        subdivisions += 1;
        let mid = 0.5 * (lo + hi);
        let (left, right) = split_bernstein_mid(&c);
        if mid > 1e-12
            && mid < 1.0 - 1e-12
            && left.last().is_some_and(|&v| v == 0.0)
            && eval_bernstein(coeffs, mid) == 0.0
        {
            roots.push(mid);
        }
        stack.push((right, mid, hi, depth + 1));
        stack.push((left, lo, mid, depth + 1));
    }
    dedup_params(&mut roots, 1e-11);
    roots
}

/// Whether `path` runs square to `normal` all the way: at `samples + 1` evenly spaced stations of
/// every span ([`PathSpan::along`]), its direction of travel is within `tol` (the sine of the
/// angle) of square to the normal. A curve drawn on a plane square to the normal is looked at in
/// its ends only, so a cusp on its way does not count against it. `false` for an empty path, a
/// zero normal, or a span that does not evaluate. A profile on a plane with that normal, carried
/// along such a path with the path's turns, stays in its plane (#29057).
#[must_use]
pub fn runs_square_to(path: &[PathSpan], normal: Vec3, samples: usize, tol: f64) -> bool {
    let Some(n) = unit3(normal) else { return false };
    let samples = samples.max(1);
    !path.is_empty()
        && path.iter().all(|s| {
            let samples = pieces_to_look_at(s, n, samples, tol);
            (0..=samples).all(|i| {
                s.along(i as f64 / samples as f64)
                    .is_some_and(|(_, t)| crate::vector::dot(n.into(), t.into()).abs() < tol)
            })
        })
}

/// The pieces [`runs_square_to`] cuts `span` into, asked for `samples`, to look at the direction of
/// travel at their ends. One is enough, to tell whether the span evaluates, for a curve drawn on a
/// plane square to the unit `n`: every direction of travel is one of that plane's, so its sine to
/// `n` is at most the sum of those of the plane's two axes. Half of `tol` is asked of the sum, so
/// that rounding cannot tell this answer from the one all the stations give.
fn pieces_to_look_at(span: &PathSpan, n: Vec3, samples: usize, tol: f64) -> usize {
    let off = |axis: Vec3| crate::vector::dot(n.into(), axis.into()).abs();
    match span {
        PathSpan::Curve { plane, .. } if off(plane.x) + off(plane.y) < 0.5 * tol => 1,
        _ => samples,
    }
}

/// Where a path bends more tightly than a section swept along it allows ([`folding_bend`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldingBend {
    /// The point on the path.
    pub at: Vec3,
    /// The path's radius of curvature there.
    pub radius: f64,
    /// How far the section reaches from the path there towards the inside of the bend, square to
    /// the path.
    pub reach: f64,
    /// The most it may reach there, square to the path, tilted to the path as it is: `radius`
    /// for a section square to the path, less for a tilted one, which folds sooner.
    pub allowed: f64,
}

/// Stations a free-form span's curvature is read at by [`folding_bend`].
const BEND_STATIONS: u32 = 256;

/// The free-form bend of `path` at which a section swept along it, turning with it, folds back
/// through itself, the worst of them. The section is the outlines `segs` drawn on `plane`, where
/// the path starts.
///
/// Along a path in one plane the section keeps its offsets along the direction of travel `T` and
/// across it, `N = up × T`. A point carried at offsets `a` and `b` moves at `(1 − κb) T + κa N`,
/// which passes through the section's plane (normal `n`) as `n_T (1 − κ (b − a n_N / n_T))`: it
/// turns back where `κ` times its offset along `d = N − T n_N / n_T` exceeds one. The section
/// folds where that holds for part of it and not for the rest.
///
/// The offset along `d` decides, but it is a distance from the path only where the section is
/// square to it (`n_N = 0`). So the answer gives the reach along `N`, and as the most allowed
/// that reach shrunk in the ratio of the radius to the offset along `d`: the section scaled
/// about the start to that size folds no longer.
///
/// Curvature is read at 257 stations of each free-form span lying in a plane; lines
/// and arcs are not looked at (the sweep turns a section about an arc's own axis). `None` when no
/// station folds, when the path leaves a plane, or when the section lies along the path.
#[must_use]
pub fn folding_bend(path: &[PathSpan], plane: &Plane, segs: &[Seg2]) -> Option<FoldingBend> {
    let curve = |s: &PathSpan| match s.flat().unwrap_or(*s) {
        PathSpan::Curve {
            plane,
            seg: seg @ (Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. }),
        } => Some((plane, seg)),
        PathSpan::Curve { .. }
        | PathSpan::Line { .. }
        | PathSpan::Arc { .. }
        | PathSpan::Bezier(_) => None,
    };
    let up = plane_normal(&path.iter().find_map(curve)?.0);
    if !runs_square_to(path, up, 64, 1e-6) {
        return None;
    }
    let dot = |a: Vec3, b: Vec3| crate::vector::dot(a.into(), b.into());
    let t = path.first()?.tangents()?.0;
    let across = cross3(up, t);
    let n = unit3(plane_normal(plane))?;
    let through = dot(n, t);
    if through.abs() < 1e-6 {
        return None;
    }
    let d = across - t * (dot(n, across) / through);
    let start = path.first()?.start();
    let extent = |d: Vec3| section_reach(plane, segs, start, d);
    let (most, least) = (extent(d), -extent(d * -1.0));
    let mut worst: Option<(f64, FoldingBend)> = None;
    for (plane, seg) in path.iter().filter_map(curve) {
        for i in 0..=BEND_STATIONS {
            let u = f64::from(i) / f64::from(BEND_STATIONS);
            let ds = seg.derivatives(u, 2)?;
            let first = plane_dir_to_world(&plane, *ds.first()?);
            let second = plane_dir_to_world(&plane, *ds.get(1)?);
            let speed = len3(first);
            if speed <= 1e-9 {
                continue;
            }
            let k = dot(cross3(first, second), up) / (speed * speed * speed);
            let (far, near, offset, inward) = if k > 0.0 {
                (k * most, k * least, most, across)
            } else {
                (k * least, k * most, -least, across * -1.0)
            };
            if far > 1.0 + 1e-6 && near < 1.0 && worst.is_none_or(|(w, _)| far > w) {
                let radius = 1.0 / k.abs();
                let reach = extent(inward);
                let bend = FoldingBend {
                    at: plane_to_world(&plane, seg.point_at(u)),
                    radius,
                    reach,
                    allowed: radius * reach / offset,
                };
                worst = Some((far, bend));
            }
        }
    }
    worst.map(|(_, b)| b)
}

/// The farthest the outlines `segs` on `plane` reach from `start` along `d`, never more than
/// they really do: exactly for lines and arcs, by 65 points on a free-form piece.
fn section_reach(plane: &Plane, segs: &[Seg2], start: Vec3, d: Vec3) -> f64 {
    let along = |q: Vec2| crate::vector::dot((plane_to_world(plane, q) - start).into(), d.into());
    let toward = Vec2::new(
        crate::vector::dot(plane.x.into(), d.into()),
        crate::vector::dot(plane.y.into(), d.into()),
    );
    segs.iter().fold(f64::MIN, |most, seg| match *seg {
        Seg2::Line { a, b } => most.max(along(a)).max(along(b)),
        Seg2::Arc {
            center,
            radius,
            start: from,
            sweep,
        } => {
            let ends = most
                .max(along(seg.point_at(0.0)))
                .max(along(seg.point_at(1.0)));
            let at = crate::det::atan2(toward.y, toward.x);
            let turned = if sweep >= 0.0 { at - from } else { from - at };
            match toward.normalized() {
                Some(u) if turned.rem_euclid(std::f64::consts::TAU) <= sweep.abs() => {
                    ends.max(along(center + u * radius))
                }
                Some(_) | None => ends,
            }
        }
        Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. } => (0..=64)
            .map(|i| along(seg.point_at(f64::from(i) / 64.0)))
            .fold(most, f64::max),
    })
}

/// A path segment with its length known to a bound ([`PathSpan::measured`]): what cuts it at a
/// length, or finds the point there.
#[derive(Clone, Debug)]
pub struct MeasuredSpan {
    span: PathSpan,
    length: f64,
    /// A free-form span's measure; a line's and an arc's points follow from the length alone.
    curve: Option<MeasuredBezier>,
}

impl MeasuredSpan {
    /// The segment's length.
    #[must_use]
    pub fn length(&self) -> f64 {
        self.length
    }

    /// The point the share `f` (0…1) of the way along the segment by length, and the unit direction
    /// of travel there. `None` where the segment has no direction.
    #[must_use]
    pub fn along(&self, f: f64) -> Option<(Vec3, Vec3)> {
        let Some(curve) = &self.curve else {
            return self.span.along(f);
        };
        let b = self.span.space_bezier()?;
        let t = curve.parameter_at(self.length * f.clamp(0.0, 1.0))?;
        Some((b.point(t)?, unit3(b.derivative(t)?)?))
    }

    /// The segment cut in two `along` from its start, both parts the same curve as before.
    fn split(&self, along: f64) -> Option<(PathSpan, PathSpan)> {
        let Some(curve) = &self.curve else {
            return self.span.split(along / self.length);
        };
        let t = curve.parameter_at(along)?;
        if t <= 0.5 {
            return self.span.split_at_parameter(t);
        }
        // From the nearer end: a parameter close to 1 has no digits left for how close.
        let back = self.span.reversed();
        let t = back
            .space_bezier()?
            .measured()?
            .parameter_at(self.length - along)?;
        let (tail, head) = back.split_at_parameter(t)?;
        Some((head.reversed(), tail.reversed()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use cad_values::Vec2;

    /// Along x to (40, 0), a quarter turn of radius 20 about (40, 20) and on along y to (60, 40): the
    /// outline 8 inside it, a radius of 12, runs beside it from either end, and so does one 3 above.
    /// Its first line may start before the path. A turn of radius 13 about the same centre doesn't
    /// meet the lines, a last line that stops 1 short ends too early, and a rail that leaves the path
    /// by 0.1 over a line, or comes in more pieces, is not beside it.
    #[test]
    fn an_outline_inside_a_path_runs_beside_it() {
        let outline = |inside: f64, up: f64, before: f64, end: f64, out: f64| {
            let p = |x: f64, y: f64| Vec3::new(x, y, up);
            let bend = p(40.0, inside);
            vec![
                PathSpan::Line {
                    a: p(-before, inside + out),
                    b: bend,
                },
                PathSpan::Arc {
                    a: bend,
                    center: p(40.0, 20.0),
                    axis: Vec3::new(0.0, 0.0, 1.0),
                    angle: std::f64::consts::FRAC_PI_2,
                },
                PathSpan::Line {
                    a: p(60.0 - inside, 20.0),
                    b: p(60.0 - inside, end),
                },
            ]
        };
        let path = outline(0.0, 0.0, 0.0, 40.0, 0.0);
        let back = |rail: &[PathSpan]| -> Vec<PathSpan> {
            rail.iter().rev().map(PathSpan::reversed).collect()
        };
        for rail in [
            outline(8.0, 0.0, 0.0, 40.0, 0.0),
            outline(8.0, 3.0, 5.0, 40.0, 0.0),
            outline(-8.0, 0.0, 0.0, 41.0, 0.0),
        ] {
            assert!(runs_beside(&path, &rail, 1e-6), "{rail:?}");
            assert!(runs_beside(&path, &back(&rail), 1e-6), "{rail:?}");
            assert!(runs_beside(&back(&path), &rail, 1e-6), "{rail:?}");
        }
        let mut tight = outline(8.0, 0.0, 0.0, 40.0, 0.0);
        if let Some(PathSpan::Arc { a, .. }) = tight.get_mut(1) {
            a.y -= 1.0;
        }
        let whole = outline(8.0, 0.0, 0.0, 40.0, 0.0);
        for rail in [
            tight,
            outline(8.0, 0.0, 0.0, 39.0, 0.0),
            outline(8.0, 0.0, 0.0, 40.0, 0.1),
            outline(f64::NAN, 0.0, 0.0, 40.0, 0.0),
            whole.get(..2).unwrap().to_vec(),
            Vec::new(),
        ] {
            assert!(!runs_beside(&path, &rail, 1e-6), "{rail:?}");
        }
        assert!(!runs_beside(&[], &[], 1e-6));
    }

    /// A rail that leaves the path by less than the tolerance on each of 1,000 lines is 0.005 off at
    /// the end: not beside it. One a constant distance away is, over as many lines.
    #[test]
    fn small_drifts_along_a_rail_add_up() {
        let chain = |away: f64, drift: f64| -> Vec<PathSpan> {
            let p = |i: u32| Vec3::new(f64::from(i), away + drift * f64::from(i), 0.0);
            (0..1000)
                .map(|i| PathSpan::Line {
                    a: p(i),
                    b: p(i + 1),
                })
                .collect()
        };
        let path = chain(0.0, 0.0);
        assert!(runs_beside(&path, &chain(1.0, 0.0), 1e-5));
        assert!(!runs_beside(&path, &chain(1.0, 5e-6), 1e-5));
        assert!(!runs_beside(&path, &chain(1.0, -5e-6), 1e-5));
    }

    /// The same round twenty quarter turns: a rail whose turns are each 5e-6 wider than the one
    /// before ends 1e-4 off.
    #[test]
    fn small_drifts_along_a_coil_add_up() {
        let coil = |radius: f64, drift: f64| -> Vec<PathSpan> {
            let mut at = Vec3::new(radius, 0.0, 0.0);
            let mut center = Vec3::default();
            let axis = Vec3::new(0.0, 0.0, 1.0);
            (0..20)
                .map(|_| {
                    let turn = PathSpan::Arc {
                        a: at,
                        center,
                        axis,
                        angle: std::f64::consts::FRAC_PI_2,
                    };
                    at = turn.end();
                    // the next turn's centre moves back from its start, which makes it wider
                    center = center + (center - at) * (drift / len3(center - at));
                    turn
                })
                .collect()
        };
        let path = coil(20.0, 0.0);
        assert!(runs_beside(&path, &coil(12.0, 0.0), 1e-5));
        assert!(!runs_beside(&path, &coil(12.0, 5e-6), 1e-5));
    }

    /// A path leaving a right-angle corner along x, the mitre plane halving the corner (normal
    /// (1, 1, 0)/√2): a point `s` along it is `s/√2` beyond the plane, so it is first 1 beyond
    /// at `s = √2`. Turning back before it gets there, the whole length (0.5 out and 0.5 back)
    /// counts, and a later span is measured on from the ones before it. A line leaving the plane
    /// at 0.0006 of its length is 1 beyond it at 1/0.0006, however long it runs on. A half circle
    /// of radius 2 from the corner, leaving along x and turning to y, is `2 sin t` along x, so 1
    /// beyond a plane square to x at `t = π/6`, 2t along it, found no more than a sixteenth over.
    #[test]
    fn a_path_is_followed_until_it_is_clear_of_a_plane() {
        let n = Vec3::new(
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
            0.0,
        );
        let line = |a: f64, b: f64| PathSpan::Line {
            a: Vec3::new(a, 0.0, 0.0),
            b: Vec3::new(b, 0.0, 0.0),
        };
        let want = std::f64::consts::SQRT_2;
        for spans in [vec![line(0.0, 10.0)], vec![line(0.0, 0.5), line(0.5, 10.0)]] {
            let s = PathSpan::length_until_beyond(spans, Vec3::new(0.0, 0.0, 0.0), n, 1.0).unwrap();
            assert!((s - want).abs() < 1e-12, "{s}");
        }
        let back = [line(0.0, 0.5), line(0.5, 0.0)];
        let s = PathSpan::length_until_beyond(back, Vec3::new(0.0, 0.0, 0.0), n, 1.0).unwrap();
        assert!((s - 1.0).abs() < 1e-12, "{s}");
        let shallow = Vec3::new(0.0006, 0.999_999_82, 0.0);
        let s =
            PathSpan::length_until_beyond([line(0.0, 4000.0)], Vec3::ZERO, shallow, 1.0).unwrap();
        assert!((s - 1.0 / 0.0006).abs() < 1e-9, "{s}");
        let round = PathSpan::Arc {
            a: Vec3::ZERO,
            center: Vec3::new(0.0, 2.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            angle: std::f64::consts::PI,
        };
        let s = PathSpan::length_until_beyond([round], Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), 1.0);
        let (s, want) = (s.unwrap(), std::f64::consts::FRAC_PI_3);
        assert!(s >= want - 1e-12 && s <= want + 1.0 / 16.0, "{s}");
    }

    /// A path from the origin 10 along x, then 3 up y, then 10 back: past length 4 it is at
    /// least 4 from the origin until the way back, which ends at (0, 3), 3 from it and 0 beyond
    /// a plane square to x. So it comes back within 3.5 and 1 of the plane, not within 2.5.
    /// Split 4 and 11.5 along (on the first span, and half way up the second, which is 10 to 13
    /// along), it is three parts, 0–4, 4–11.5 and 11.5–23; a split at the joint 10 along cuts no
    /// span, and one at the end is left out.
    #[test]
    fn a_path_that_comes_back_is_found_and_split_by_length() {
        let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let line = |a: Vec3, b: Vec3| PathSpan::Line { a, b };
        let path = [
            line(p(0.0, 0.0), p(10.0, 0.0)),
            line(p(10.0, 0.0), p(10.0, 3.0)),
            line(p(10.0, 3.0), p(0.0, 3.0)),
        ];
        let x = p(1.0, 0.0);
        assert!(PathSpan::comes_back(&path, 4.0, Vec3::ZERO, x, 1.0, 3.5));
        assert!(!PathSpan::comes_back(&path, 4.0, Vec3::ZERO, x, 1.0, 2.5));
        let parts = PathSpan::split_by_length(&path, &[11.5, 4.0]).unwrap();
        let ran: Vec<(f64, f64, usize)> = parts.iter().map(|(a, b, s)| (*a, *b, s.len())).collect();
        assert_eq!(ran, [(0.0, 4.0, 1), (4.0, 11.5, 2), (11.5, 23.0, 2)]);
        let joint = PathSpan::split_by_length(&path, &[10.0, 23.0]).unwrap();
        let ran: Vec<(f64, f64, usize)> = joint.iter().map(|(a, b, s)| (*a, *b, s.len())).collect();
        assert_eq!(ran, [(0.0, 10.0, 1), (10.0, 23.0, 2)]);
        // a half circle of radius 2 (2π long) cut in the middle: two quarters
        let round = PathSpan::Arc {
            a: Vec3::ZERO,
            center: p(0.0, 2.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            angle: std::f64::consts::PI,
        };
        let parts = PathSpan::split_by_length(&[round], &[std::f64::consts::PI]).unwrap();
        let ends: Vec<Vec3> = parts
            .iter()
            .flat_map(|(_, _, s)| s)
            .map(PathSpan::end)
            .collect();
        assert_eq!(ends.len(), 2);
        assert!(len3(ends[0] - p(2.0, 2.0)) < 1e-12 && len3(ends[1] - p(0.0, 4.0)) < 1e-12);
    }

    /// A line 10 along x, then a turn left of radius 6 through a right angle (3π long). From 4 to
    /// 10 + π: the line from (4, 0), and the arc up to 30 degrees, (6 sin 30° + 10, 6 - 6 cos 30°).
    /// From 10 on, a joint, the arc alone is left, as it was. The whole path is the spans
    /// themselves, and nothing is left between a length and itself, or past the end.
    #[test]
    fn the_part_of_a_path_between_two_lengths_ends_there() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let path = [
            PathSpan::Line {
                a: at(0.0, 0.0),
                b: at(10.0, 0.0),
            },
            PathSpan::Arc {
                a: at(10.0, 0.0),
                center: at(10.0, 6.0),
                axis: Vec3::new(0.0, 0.0, 1.0),
                angle: FRAC_PI_2,
            },
        ];
        let part = PathSpan::between(&path, 4.0, 10.0 + PI).unwrap();
        assert_eq!(part.len(), 2);
        assert!(len3(part[0].start() - at(4.0, 0.0)) < 1e-12);
        assert!(len3(part[0].end() - at(10.0, 0.0)) < 1e-12);
        assert!(len3(part[1].end() - at(13.0, 6.0 - 27f64.sqrt())) < 1e-12);
        let arc = PathSpan::between(&path, 10.0, 100.0).unwrap();
        assert_eq!(arc.len(), 1);
        assert!(len3(arc[0].start() - at(10.0, 0.0)) < 1e-12);
        assert!(len3(arc[0].end() - at(16.0, 6.0)) < 1e-12);
        assert_eq!(PathSpan::between(&path, 0.0, 100.0).unwrap().len(), 2);
        for (from, to) in [(5.0, 5.0), (7.0, 3.0), (30.0, 40.0), (f64::NAN, 3.0)] {
            assert!(PathSpan::between(&path, from, to).is_none(), "{from} {to}");
        }
    }

    /// Free-form spans are cut where their length is reached, not at that share of the parameter,
    /// and stay the same curve. In a sketch, (t², t³) from t = 1 to 2, whose length from 1 to t is
    /// ((4 + 9t²)^1.5 - 13^1.5) / 27: cut at the lengths of t = 1.25 and 1.5. In space,
    /// (t, t²/√2, t³/3) from 0 to 3, whose speed is 1 + t², so t + t³/3 long: cut at t = 1 and 2.
    /// A quarter circle of radius 5 as a conic: cut a third and two thirds along, at 30 and 60
    /// degrees, the middle of what is left at 45.
    #[test]
    fn a_free_form_span_is_cut_by_arc_length() {
        use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_6};
        let flat = Plane {
            origin: Vec3::ZERO,
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        };
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let cut = |span: PathSpan, from: f64, to: f64| {
            let part = PathSpan::between(&[span], from, to).unwrap();
            assert_eq!(part.len(), 1);
            assert!((part[0].length().unwrap() - (to - from)).abs() < 1e-9);
            part[0]
        };
        let near = |p: Vec3, q: Vec3| assert!(len3(p - q) < 1e-9, "{p:?} {q:?}");

        let cusp = PathSpan::Curve {
            plane: flat,
            seg: Seg2::Cubic {
                p0: Vec2::new(1.0, 1.0),
                p1: Vec2::new(5.0 / 3.0, 2.0),
                p2: Vec2::new(8.0 / 3.0, 4.0),
                p3: Vec2::new(4.0, 8.0),
            },
        };
        let run = |t: f64| {
            let h = |t: f64| {
                let q = 4.0 + 9.0 * t * t;
                q * q.sqrt()
            };
            (h(t) - h(1.0)) / 27.0
        };
        let part = cut(cusp, run(1.25), run(1.5));
        near(part.start(), at(1.5625, 1.953_125));
        near(part.end(), at(2.25, 3.375));

        let point = |t: f64| Vec3::new(t, t * t * FRAC_1_SQRT_2, t * t * t / 3.0);
        let twisted = SpaceBezier::new(&[
            HPoint::weighted(point(0.0), 1.0),
            HPoint::weighted(Vec3::new(1.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(2.0, 3.0 * FRAC_1_SQRT_2, 0.0), 1.0),
            HPoint::weighted(point(3.0), 1.0),
        ])
        .unwrap();
        let part = cut(PathSpan::Bezier(twisted), 4.0 / 3.0, 14.0 / 3.0);
        near(part.start(), point(1.0));
        near(part.end(), point(2.0));

        let quarter = PathSpan::Curve {
            plane: flat,
            seg: Seg2::Conic {
                a: Vec2::new(5.0, 0.0),
                apex: Vec2::new(5.0, 5.0),
                b: Vec2::new(0.0, 5.0),
                w: FRAC_1_SQRT_2,
            },
        };
        let part = cut(quarter, 5.0 * FRAC_PI_6, 10.0 * FRAC_PI_6);
        near(part.start(), at(5.0 * 0.75f64.sqrt(), 2.5));
        near(part.end(), at(2.5, 5.0 * 0.75f64.sqrt()));
        near(
            part.along(0.5).unwrap().0,
            at(5.0 * FRAC_1_SQRT_2, 5.0 * FRAC_1_SQRT_2),
        );
    }

    /// A curve whose weights crowd its run into slivers of its parameter is cut at its true lengths.
    /// The conic (0, 0), (50, 10), (100, 0) with the weight 1000 hugs its two legs: worked out apart
    /// with 40 digits it is 101.977298576037 long, a little under the legs' 2√2600, where a rule at
    /// fixed parameters sees 65.3, less than its chord. Half of it ends at its top, on x = 50, and 10
    /// cut from each end leaves mirror images. The parabola y = x²/2 from x = 0 to 2, run through
    /// with the weights 1, 10⁵ and 10¹⁰, is (x√(1 + x²) + asinh x)/2 long up to x.
    #[test]
    fn a_curve_its_parameter_hurries_over_is_cut_at_its_true_lengths() {
        use crate::det::DetMath as _;
        const LONG: f64 = 101.977_298_576_037_32;
        let flat = Plane {
            origin: Vec3::ZERO,
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        };
        let conic = PathSpan::Curve {
            plane: flat,
            seg: Seg2::Conic {
                a: Vec2::new(0.0, 0.0),
                apex: Vec2::new(50.0, 10.0),
                b: Vec2::new(100.0, 0.0),
                w: 1000.0,
            },
        };
        let measured = conic.measured().unwrap();
        assert!(
            (measured.length() - LONG).abs() < 1e-10,
            "{}",
            measured.length()
        );
        assert!((measured.along(0.5).unwrap().0.x - 50.0).abs() < 1e-9);
        let half = PathSpan::between(&[conic], 0.0, 0.5 * LONG).unwrap();
        assert!((half[0].end().x - 50.0).abs() < 1e-9, "{:?}", half[0].end());
        let kept = PathSpan::between(&[conic], 10.0, LONG - 10.0).unwrap();
        let (a, b) = (kept[0].start(), kept[0].end());
        // Along the first leg, but for the little the conic has bent from it by then.
        assert!((len3(a) - 10.0).abs() < 1e-5 && a.x > 9.8, "{a:?}");
        assert!(
            (a.x + b.x - 100.0).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9,
            "{a:?} {b:?}"
        );

        let at = |x: f64, y: f64, w: f64| HPoint::weighted(Vec3::new(x, y, 0.0), w);
        let parabola =
            SpaceBezier::new(&[at(0.0, 0.0, 1.0), at(1.0, 0.0, 1e5), at(2.0, 2.0, 1e10)]).unwrap();
        let run = |x: f64| {
            let slant = (1.0 + x * x).sqrt();
            0.5 * (x * slant + (x + slant).det_ln())
        };
        let part = PathSpan::between(&[PathSpan::Bezier(parabola)], run(0.5), run(1.5)).unwrap();
        for (p, x) in [(part[0].start(), 0.5), (part[0].end(), 1.5)] {
            assert!(
                len3(p - Vec3::new(x, 0.5 * x * x, 0.0)) < 1e-9,
                "{p:?}, not x = {x}"
            );
        }
    }

    /// A curve is measured through a point where it stands still, to the same bound: y² = x³ from
    /// (1, -1) over its cusp at the origin to (1, 1), (t², t³) from t = -1 to 1, is
    /// 2 (13√13 - 8) / 27 long, and cut at half of that ends at the cusp. A curve all at one point
    /// has no length.
    #[test]
    fn a_curve_with_a_cusp_is_measured() {
        let at = |x: f64, y: f64| HPoint::weighted(Vec3::new(x, y, 0.0), 1.0);
        let cusp = SpaceBezier::new(&[
            at(1.0, -1.0),
            at(-1.0 / 3.0, 1.0),
            at(-1.0 / 3.0, -1.0),
            at(1.0, 1.0),
        ])
        .unwrap();
        let want = 2.0 * (13.0 * 13f64.sqrt() - 8.0) / 27.0;
        let got = cusp.measured().unwrap().length();
        assert!((got - want).abs() < 1e-11, "{got}, not {want}");
        let half = PathSpan::between(&[PathSpan::Bezier(cusp)], 0.0, 0.5 * want).unwrap();
        assert!(len3(half[0].end()) < 1e-9, "{:?}", half[0].end());
        let point = PathSpan::Bezier(SpaceBezier::new(&[at(1.0, 2.0); 4]).unwrap());
        assert_eq!(point.measured().unwrap().length(), 0.0);
    }

    /// How near an end a curve is cut goes by length, not by its parameter: 0.001 off either end of
    /// a cubic running evenly along x for 10⁷ is 10⁻¹⁰ of its parameter, and 0.01 off either end of
    /// a conic of the weight 10⁶ less than 10⁻⁹ of its. A length under 10⁻⁶ is still none.
    #[test]
    fn a_long_curve_is_cut_very_near_its_ends() {
        let flat = Plane {
            origin: Vec3::ZERO,
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        };
        let long = 1e7;
        let on = |x: f64| Vec2::new(x, 0.0);
        let even = PathSpan::Curve {
            plane: flat,
            seg: Seg2::Cubic {
                p0: on(0.0),
                p1: on(long / 3.0),
                p2: on(long * 2.0 / 3.0),
                p3: on(long),
            },
        };
        let kept = PathSpan::between(&[even], 1e-3, long - 1e-3).unwrap();
        let (a, b) = (kept[0].start().x, kept[0].end().x);
        assert!(
            (a - 1e-3).abs() < 1e-7 && (long - b - 1e-3).abs() < 1e-7,
            "{a} {b}"
        );
        let whole = PathSpan::between(&[even], 1e-7, long).unwrap();
        assert_eq!(whole[0].start().x, 0.0);

        let (a, apex, b) = (
            Vec2::new(0.0, 0.0),
            Vec2::new(30.0, 40.0),
            Vec2::new(60.0, 0.0),
        );
        let sharp = PathSpan::Curve {
            plane: flat,
            seg: Seg2::Conic { a, apex, b, w: 1e6 },
        };
        // The legs are 50 long each, and the conic all but follows them.
        let kept = PathSpan::between(&[sharp], 0.01, 99.99).unwrap();
        let (from, to) = (kept[0].start(), kept[0].end());
        assert!(len3(from - Vec3::new(0.006, 0.008, 0.0)) < 1e-4, "{from:?}");
        assert!(len3(to - Vec3::new(59.994, 0.008, 0.0)) < 1e-4, "{to:?}");
    }

    /// A mitre at the origin whose normal is x, reaching 2: a point on its plane or beyond it is
    /// cut away up to 2 from the corner, one before the plane or further off is not.
    #[test]
    fn a_mitre_cuts_away_only_what_is_beyond_it_and_near_its_corner() {
        let corner = Vec3::new(0.0, 0.0, 0.0);
        let normal = Vec3::new(1.0, 0.0, 0.0);
        let cut =
            |x: f64, y: f64| PathSpan::beyond_corner(Vec3::new(x, y, 0.0), corner, normal, 2.0);
        assert!(cut(1.0, 1.0) && cut(0.0, 2.0));
        assert!(!cut(-0.1, 0.0) && !cut(3.0, 0.0));
    }

    /// A span moved to a start 0.0006 (0.0004, 0.0004, 0.0002) away starts there, ends where it did
    /// and moves by no more than that anywhere, at the same parameter; an arc stays an arc of its
    /// angle. Half a turn is the longest arc whose points all keep to it; one of 350 degrees (a
    /// chord of 2 sin 5 degrees = 0.174 radii, so its far side would move 2 / 0.174 = 11 times the
    /// gap) is moved only where that much is allowed. A start past the limit moves nothing.
    #[test]
    fn a_span_starts_at_a_point_near_its_start() {
        let off = Vec3::new(4e-4, 4e-4, 2e-4);
        let arc = |angle: f64| PathSpan::Arc {
            a: Vec3::new(35.0, 2.0, 1.0),
            center: Vec3::new(30.0, 2.0, 1.0),
            axis: Vec3::new(0.0, 0.6, 0.8),
            angle,
        };
        let curve = SpaceBezier::new(&[
            HPoint::weighted(Vec3::new(1.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(4.0, 5.0, 1.0), 0.5),
            HPoint::weighted(Vec3::new(9.0, 0.0, 3.0), 1.0),
        ])
        .unwrap();
        let line = PathSpan::Line {
            a: Vec3::new(1.0, 2.0, 3.0),
            b: Vec3::new(-4.0, 0.0, 5.0),
        };
        for span in [
            line,
            PathSpan::Bezier(curve),
            arc(1.2),
            arc(std::f64::consts::PI),
        ] {
            let moved = span.starting_at(span.start() + off, 1e-3).unwrap();
            assert!(len3(moved.start() - span.start() - off) < 1e-12);
            assert!(len3(moved.end() - span.end()) < 1e-12, "{moved:?}");
            for i in 0..=20 {
                let f = f64::from(i) / 20.0;
                let (p, q) = (span.along(f).unwrap().0, moved.along(f).unwrap().0);
                assert!(len3(q - p) < 1.2 * len3(off), "{span:?} at {f}");
            }
            if let PathSpan::Arc { a, center, .. } = moved {
                assert!(len3(center - moved.end()) - len3(a - center) < 1e-12);
            }
            assert!(span.starting_at(span.start() + off, 5e-4).is_none());
            assert!(
                span.starting_at(Vec3::new(f64::NAN, 0.0, 0.0), 1e-3)
                    .is_none()
            );
        }
        let long = arc(350f64.to_radians());
        assert!(long.starting_at(long.start() + off, 1e-3).is_none());
        assert!(long.starting_at(long.start() + off, 1e-2).is_some());
    }

    /// #30862 review. The quadratic (0, 0), (5, 0), (5, 5) starts along +x and turns towards +y;
    /// its tightest bend is at its middle, (3.75, 1.25), curvature sqrt 2 / 5, radius
    /// 5 / sqrt 2. A rectangle of half-width 4 along (-1, 1, 0) / sqrt 2 stands on a plane with
    /// normal (1, 1, 0) / sqrt 2, at 45 degrees to the path. Its corner reaches 4 / sqrt 2 =
    /// 2 sqrt 2 square to the path, within the radius, but its offset along d = (-1, 1, 0) is
    /// 4 sqrt 2, past it: it folds, and at half that size (offset 2 sqrt 2) it would not, so it
    /// may reach sqrt 2 square to the path at half-width 2, and at most 2 sqrt 2 * radius /
    /// (4 sqrt 2) = radius / 2 at the tightest point. Square to the path (the plane of y and z)
    /// it reaches 4 and may reach the radius.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's own expected values
    fn a_tilted_section_is_told_its_reach_and_limit_square_to_the_path() {
        let seg = Seg2::Conic {
            a: Vec2::new(0.0, 0.0),
            apex: Vec2::new(5.0, 0.0),
            b: Vec2::new(5.0, 5.0),
            w: 1.0,
        };
        let path = [PathSpan::Curve {
            plane: Plane::XY,
            seg,
        }];
        let rect = |x: Vec3| {
            let plane = Plane {
                origin: Vec3::new(0.0, 0.0, 0.0),
                x,
                y: Vec3::new(0.0, 0.0, 1.0),
            };
            let c =
                [(-4.0, -1.0), (4.0, -1.0), (4.0, 1.0), (-4.0, 1.0)].map(|(x, y)| Vec2::new(x, y));
            let sides: Vec<Seg2> = (0..4)
                .map(|i| Seg2::Line {
                    a: c[i],
                    b: c[(i + 1) % 4],
                })
                .collect();
            folding_bend(&path, &plane, &sides).unwrap()
        };
        let radius = 5.0 / 2f64.sqrt();
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let tilted = rect(Vec3::new(-half, half, 0.0));
        assert!(
            len3(tilted.at - Vec3::new(3.75, 1.25, 0.0)) < 1e-9,
            "{tilted:?}"
        );
        assert!((tilted.radius - radius).abs() < 1e-9, "{tilted:?}");
        assert!(
            (tilted.reach - 2.0 * 2f64.sqrt()).abs() < 1e-9,
            "{tilted:?}"
        );
        assert!((tilted.allowed - radius / 2.0).abs() < 1e-9, "{tilted:?}");
        let square = rect(Vec3::new(0.0, 1.0, 0.0));
        assert!((square.reach - 4.0).abs() < 1e-9, "{square:?}");
        assert!((square.allowed - radius).abs() < 1e-9, "{square:?}");
    }

    /// #29057: a circle and a line on XY run square to Z; a line that rises does not; nothing
    /// runs square to a zero normal, and an empty path runs nowhere.
    #[test]
    fn a_path_in_a_plane_runs_square_to_its_normal() {
        let circle = PathSpan::Arc {
            a: Vec3::new(30.0, 0.0, 0.0),
            center: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            angle: std::f64::consts::TAU,
        };
        let flat = PathSpan::Line {
            a: Vec3::new(0.0, 0.0, 0.0),
            b: Vec3::new(10.0, 5.0, 0.0),
        };
        let rising = PathSpan::Line {
            a: Vec3::new(0.0, 0.0, 0.0),
            b: Vec3::new(10.0, 0.0, 1.0),
        };
        let z = Vec3::new(0.0, 0.0, 2.0);
        assert!(runs_square_to(&[circle, flat], z, 16, 1e-6));
        assert!(!runs_square_to(&[circle, rising], z, 16, 1e-6));
        assert!(!runs_square_to(
            &[circle],
            Vec3::new(1.0, 0.0, 0.0),
            16,
            1e-6
        ));
        assert!(!runs_square_to(
            &[circle],
            Vec3::new(0.0, 0.0, 0.0),
            16,
            1e-6
        ));
        assert!(!runs_square_to(&[], z, 16, 1e-6));
    }

    /// `seg` drawn on a plane that the X axis runs in and that rises by `tilt` along Y.
    fn drawn_on_a_tilted_plane(tilt: f64, seg: Seg2) -> PathSpan {
        let y = Vec3::new(0.0, 1.0, tilt);
        let plane = plane_new(Vec3::ZERO, Vec3::X, y).unwrap();
        PathSpan::Curve { plane, seg }
    }

    /// Of a wave and a bow drawn on that plane: the pieces looked at to tell whether they run
    /// square to Z, and whether they do, which has to be what all their stations say.
    fn square_to_z(tilt: f64) -> [(usize, bool); 2] {
        let v = Vec2::new;
        let n = Vec3::new(0.0, 0.0, 1.0);
        let wave = Seg2::Cubic {
            p0: v(0.0, 0.0),
            p1: v(3.0, 5.0),
            p2: v(6.0, -5.0),
            p3: v(9.0, 1.0),
        };
        let bow = Seg2::Conic {
            a: v(0.0, 0.0),
            apex: v(4.0, 6.0),
            b: v(9.0, 0.0),
            w: 0.7,
        };
        [wave, bow].map(|seg| {
            let span = drawn_on_a_tilted_plane(tilt, seg);
            let square = runs_square_to(&[span], n, 64, 1e-6);
            let stations = (0..=64).all(|i| {
                let (_, t) = span.along(f64::from(i) / 64.0).unwrap();
                t.z.abs() < 1e-6
            });
            assert_eq!(square, stations, "{tilt}");
            (pieces_to_look_at(&span, n, 64, 1e-6), square)
        })
    }

    /// A curve drawn on a plane is square to that plane's normal all along, which its ends and the
    /// plane tell, on a plane tilted by less than half the tolerance too. One drawn into a point
    /// has no direction, and runs nowhere.
    #[test]
    fn a_curve_drawn_on_a_plane_is_square_to_its_normal_by_the_plane_alone() {
        for tilt in [0.0, 4e-7] {
            assert_eq!(square_to_z(tilt), [(1, true); 2], "{tilt}");
        }
        let v = Vec2::new;
        let n = Vec3::new(0.0, 0.0, 1.0);
        let p = v(2.0, 3.0);
        let point = Seg2::Cubic {
            p0: p,
            p1: p,
            p2: p,
            p3: p,
        };
        let point = drawn_on_a_tilted_plane(0.0, point);
        assert!(!runs_square_to(&[point], n, 64, 1e-6));
        // This curve stands still halfway, at one of the stations, where it has no direction or
        // only one that rounding gives.
        let cusp = Seg2::Cubic {
            p0: v(0.0, 0.0),
            p1: v(1.0, 1.0),
            p2: v(0.0, 1.0),
            p3: v(1.0, 0.0),
        };
        let cusp = drawn_on_a_tilted_plane(0.0, cusp);
        assert!(runs_square_to(&[cusp], n, 64, 1e-6));
    }

    /// On a plane tilted by more than half the tolerance the plane alone does not tell: all the
    /// stations of the curve are looked at, and they decide.
    #[test]
    fn a_curve_drawn_on_a_tilted_plane_is_square_to_a_direction_where_its_stations_are() {
        for (tilt, square) in [(9e-7, true), (3e-6, false), (1.0, false)] {
            assert_eq!(square_to_z(tilt), [(64, square); 2], "{tilt}");
        }
    }

    /// An arc of negative angle runs the other way round its axis, and its tangents say so:
    /// a quarter turn clockwise from (0, 3.5) about Z starts along +x and ends along -y, as the
    /// same arc reversed (axis flipped, angle kept) does backwards; so it meets a line on along
    /// -y smoothly, not turning back.
    #[test]
    fn an_arc_of_negative_angle_has_its_tangents_the_way_it_runs() {
        let arc = PathSpan::Arc {
            a: Vec3::new(0.0, 3.5, 0.0),
            center: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            angle: -std::f64::consts::FRAC_PI_2,
        };
        let near = |p: Vec3, q: [f64; 3]| {
            (p.x - q[0]).abs() + (p.y - q[1]).abs() + (p.z - q[2]).abs() < 1e-12
        };
        let (t0, t1) = arc.tangents().unwrap();
        assert!(
            near(t0, [1.0, 0.0, 0.0]) && near(t1, [0.0, -1.0, 0.0]),
            "{t0:?} {t1:?}"
        );
        let (r0, r1) = arc.reversed().tangents().unwrap();
        assert!(
            near(r0, [0.0, 1.0, 0.0]) && near(r1, [-1.0, 0.0, 0.0]),
            "{r0:?} {r1:?}"
        );
    }

    fn bits(v: Vec3) -> [u64; 3] {
        [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
    }

    fn segs() -> Vec<PathSpan> {
        let h = |x: f64, y: f64, z: f64, w: f64| HPoint::weighted(Vec3::new(x, y, z), w);
        let quintic = SpaceBezier::new(&[
            h(0.0, 0.0, 0.0, 1.0),
            h(1.0, 3.0, 0.0, 2.5),
            h(2.0, -1.0, 4.0, 0.4),
            h(3.5, 2.0, 1.0, 1.3),
            h(5.0, 0.5, -1.0, 0.9),
            h(7.0, 1.0, 0.0, 1.0),
        ])
        .unwrap();
        let plane = Plane {
            origin: Vec3::new(1.0, 2.0, 3.0),
            x: Vec3::new(0.6, 0.8, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
        };
        vec![
            PathSpan::Line {
                a: Vec3::new(0.5, -1.0, 2.0),
                b: Vec3::new(3.0, 4.0, -1.5),
            },
            PathSpan::Arc {
                a: Vec3::new(5.0, 0.0, 1.0),
                center: Vec3::new(0.0, 0.0, 1.0),
                axis: Vec3::new(0.0, 0.3, 1.0),
                angle: 2.1,
            },
            PathSpan::Curve {
                plane,
                seg: Seg2::Cubic {
                    p0: Vec2::new(0.0, 0.0),
                    p1: Vec2::new(1.0, 3.0),
                    p2: Vec2::new(4.0, -1.0),
                    p3: Vec2::new(6.0, 2.0),
                },
            },
            PathSpan::Curve {
                plane,
                seg: Seg2::Conic {
                    a: Vec2::new(0.0, 0.0),
                    apex: Vec2::new(2.0, 3.0),
                    b: Vec2::new(5.0, 0.5),
                    w: 0.6,
                },
            },
            PathSpan::Curve {
                plane,
                seg: Seg2::Arc {
                    center: Vec2::new(1.0, 1.0),
                    radius: 3.0,
                    start: 0.4,
                    sweep: -1.9,
                },
            },
            PathSpan::Curve {
                plane,
                seg: Seg2::Line {
                    a: Vec2::new(1.0, 1.0),
                    b: Vec2::new(-2.0, 5.0),
                },
            },
            PathSpan::Bezier(quintic),
        ]
    }

    /// The results the adapter's `PathSeg` gave before it moved here, to the bit: a line, an
    /// arc, a sketch cubic, conic, arc and line on a tilted plane, and a rational quintic span
    /// (ends, end directions, length, the point and direction 0.37 of the way along, the points
    /// after the start within 0.01, the reversed segment's start, and the placed segment's end
    /// and direction 0.81 along).
    #[test]
    fn results_are_the_adapters_to_the_bit() {
        struct Pin {
            start: [u64; 3],
            end: [u64; 3],
            tangents: ([u64; 3], [u64; 3]),
            length: u64,
            along: ([u64; 3], [u64; 3]),
            points: (usize, [u64; 3]),
            reversed_start: [u64; 3],
            mapped_end: [u64; 3],
            mapped_along: [u64; 3],
        }
        let pins = [
            Pin {
                start: [0x3fe0000000000000, 0xbff0000000000000, 0x4000000000000000],
                end: [0x4008000000000000, 0x4010000000000000, 0xbff8000000000000],
                tangents: (
                    [0x3fd84256d40aa7b7, 0x3fe84256d40aa7b7, 0xbfe0fb3cc7a10f00],
                    [0x3fd84256d40aa7b7, 0x3fe84256d40aa7b7, 0xbfe0fb3cc7a10f00],
                ),
                length: 0x401a61be6cfec997,
                along: (
                    [0x3ff6cccccccccccd, 0x3feb333333333334, 0x3fe68f5c28f5c290],
                    [0x3fd84256d40aa7b7, 0x3fe84256d40aa7b7, 0xbfe0fb3cc7a10f00],
                ),
                points: (
                    1,
                    [0x4008000000000000, 0x4010000000000000, 0xbff8000000000000],
                ),
                reversed_start: [0x4008000000000000, 0x4010000000000000, 0xbff8000000000000],
                mapped_end: [0xc008000000000000, 0x4008000000000000, 0x3fe0000000000000],
                mapped_along: [0xbfe84256d40aa7b7, 0x3fd84256d40aa7b7, 0xbfe0fb3cc7a10f00],
            },
            Pin {
                start: [0x4014000000000000, 0x0000000000000000, 0x3ff0000000000000],
                end: [0xc004319fc5bec67c, 0x4010893d5a55b6fc, 0xbfcebf19c99d4308],
                tangents: (
                    [0x0000000000000000, 0x3feea6834f48c4b8, 0xbfd263e862c542d5],
                    [0xbfeb9f693feb72fb, 0xbfdef2901f050bf8, 0x3fc29189ac363a62],
                ),
                length: 0x4025000000000000,
                along: (
                    [0x400c85539adc252d, 0x400adcea227fdb56, 0xbf7e2614b31d3400],
                    [0xbfe66fc4876e5860, 0x3fe5dab8d5e196d3, 0xbfca39aa9a41e830],
                ),
                points: (
                    17,
                    [0x403f2203c97dcac0, 0x404e2ace57cd42da, 0xbff19af017b281ba],
                ),
                reversed_start: [0xc004319fc5bec67c, 0x4010893d5a55b6fc, 0xbfcebf19c99d4308],
                mapped_end: [0xc009127ab4ab6df8, 0xc004319fc5bec67c, 0x3ffc281cc6cc579f],
                mapped_along: [0x3fbfd615b26d5d8d, 0xbfefbaa8982368fd, 0x3fa31a0d04a804ee],
            },
            Pin {
                start: [0x3ff0000000000000, 0x4000000000000000, 0x4008000000000000],
                end: [0x4012666666666666, 0x401b333333333334, 0x4014000000000000],
                tangents: (
                    [0x3fc8494a75f057ac, 0x3fd030dc4ea03a74, 0x3fee5b9d136c6d97],
                    [0x3fd54cecc047e3e7, 0x3fdc6691005fda8a, 0x3feaa027f059dce1],
                ),
                length: 0x401c3455c80a55dc,
                along: (
                    [0x4001af54ab03d9c6, 0x400ce9c6395a77b2, 0x401082653a560a00],
                    [0x3fe2e694d0c35b5d, 0x3fe933711659cf29, 0xbfc6832f8505b6fc],
                ),
                points: (
                    24,
                    [0x40505a0000000000, 0x4059cd5555555555, 0x4058400000000000],
                ),
                reversed_start: [0x4012666666666666, 0x401b333333333334, 0x4014000000000000],
                mapped_end: [0xc017333333333334, 0x4012666666666666, 0x401c000000000000],
                mapped_along: [0xbfe675890cf39c9c, 0x3fe0d826c9b6b573, 0x3fdeb717b831f7d4],
            },
            Pin {
                start: [0x3ff0000000000000, 0x4000000000000000, 0x4008000000000000],
                end: [0x4010000000000000, 0x4018000000000000, 0x400c000000000000],
                tangents: (
                    [0x3fd54cecc047e3e7, 0x3fdc6691005fda8a, 0x3feaa027f059dce1],
                    [0x3fdd7fec26cb5742, 0x3fe3aa9d6f323a2c, 0xbfe47c63fe7efc99],
                ),
                length: 0x4016682ec6a02860,
                along: (
                    [0x4000011f24ffa909, 0x400aac2986aa36b9, 0x4010a23052a739ba],
                    [0x3fe2758955556644, 0x3fe89cb71c71ddb1, 0x3fd19b658bb391ff],
                ),
                points: (
                    12,
                    [0x403ea55091529569, 0x40486e35b6370e46, 0x40478a4ebb457de0],
                ),
                reversed_start: [0x4010000000000000, 0x4018000000000000, 0x400c000000000000],
                mapped_end: [0xc014000000000000, 0x4010000000000000, 0x4016000000000000],
                mapped_along: [0xbfe7cdbe9c8afdf6, 0x3fe1da4ef5683e79, 0xbfd78d11f8c63528],
            },
            Pin {
                start: [0x400a103301efa2ef, 0x40140accabf5174a, 0x4014ac4b0bb82364],
                end: [0x3ffba32198f978e2, 0x4007c21665fba5ec, 0x3ff01ec8173d5bb0],
                tangents: (
                    [0x3fcde846b16748e6, 0x3fd3f02f20ef85f0, 0xbfed7954e7dba2f8],
                    [0xbfe326e329e774ed, 0xbfe9892ee289f13c, 0xbfb21bd54fc5f9a7],
                ),
                length: 0x4016cccccccccccc,
                along: (
                    [0x400a8b44b41fb2b4, 0x40145cd8781521ce, 0x4008d6b92935983e],
                    [0xbfc6ea7c48ee18d3, 0xbfce8dfb0be8211b, 0xbfee8ad1904670af],
                ),
                points: (
                    12,
                    [0x4041159a43faf5b9, 0x404ac7785aa3f24e, 0x403dd7870e9edd11],
                ),
                reversed_start: [0x3ffba32198f978e2, 0x4007c21665fba5ec, 0x3ff01ec8173d5bb0],
                mapped_end: [0xbfff842ccbf74bd9, 0x3ffba32198f978e2, 0x40080f640b9eadd8],
                mapped_along: [0x3fe74014ac6a56e5, 0xbfe1700f814fc12c, 0xbfdac8c081cd9be3],
            },
            Pin {
                start: [0x3ff999999999999a, 0x4006666666666666, 0x4010000000000000],
                end: [0xbfc9999999999998, 0x3fd9999999999998, 0x4020000000000000],
                tangents: (
                    [0xbfd70a3d70a3d70a, 0xbfdeb851eb851eb8, 0x3fe999999999999a],
                    [0xbfd70a3d70a3d70a, 0xbfdeb851eb851eb8, 0x3fe999999999999a],
                ),
                length: 0x4014000000000000,
                along: (
                    [0x3fede353f7ced917, 0x3ffe978d4fdf3b64, 0x4015eb851eb851ec],
                    [0xbfd70a3d70a3d70a, 0xbfdeb851eb851eb8, 0x3fe999999999999a],
                ),
                points: (
                    1,
                    [0xbfc9999999999998, 0x3fd9999999999998, 0x4020000000000000],
                ),
                reversed_start: [0xbfc9999999999998, 0x3fd9999999999998, 0x4020000000000000],
                mapped_end: [0x3fe3333333333334, 0xbfc9999999999998, 0x4024000000000000],
                mapped_along: [0x3fdeb851eb851eba, 0xbfd70a3d70a3d70a, 0x3fe999999999999a],
            },
            Pin {
                start: [0x0000000000000000, 0x0000000000000000, 0x0000000000000000],
                end: [0x401c000000000000, 0x3ff0000000000000, 0x0000000000000000],
                tangents: (
                    [0x3fd43d136248490e, 0x3fee5b9d136c6d96, 0x0000000000000000],
                    [0x3febee9056fb9c38, 0x3fcbee9056fb9c38, 0x3fdbee9056fb9c38],
                ),
                length: 0x402193487af59ec3,
                along: (
                    [0x3ffc507a1535aad0, 0x4000201ddc5ed18f, 0x3fe31777490034bd],
                    [0x3fedf2dae44d6c98, 0xbfd0ec2083d2e2c2, 0x3fcdcbb42d123f8d],
                ),
                points: (
                    101,
                    [0x4073257a94e9b557, 0x40632a1d05e37a7b, 0x403b56b9feae3faf],
                ),
                reversed_start: [0x401c000000000000, 0x3ff0000000000000, 0x0000000000000000],
                mapped_end: [0x0000000000000000, 0x401c000000000000, 0x4000000000000000],
                mapped_along: [0x3fc54428458676f3, 0x3fee97bf591936fe, 0xbfceefc3f30977eb],
            },
        ];
        let segs = segs();
        assert_eq!(segs.len(), pins.len());
        for (s, pin) in segs.iter().zip(pins) {
            let (t0, t1) = s.tangents().unwrap();
            let (ap, ad) = s.along(0.37).unwrap();
            let pts = s.points_after_start(0.01);
            let sum = pts.iter().fold(Vec3::new(0.0, 0.0, 0.0), |a, p| a + *p);
            let m = s
                .mapped(
                    |p| Vec3::new(-p.y + 1.0, p.x, p.z + 2.0),
                    |v| Vec3::new(-v.y, v.x, v.z),
                )
                .unwrap();
            assert_eq!(bits(s.start()), pin.start);
            assert_eq!(bits(s.end()), pin.end);
            assert_eq!((bits(t0), bits(t1)), pin.tangents);
            assert_eq!(s.length().unwrap().to_bits(), pin.length);
            assert_eq!((bits(ap), bits(ad)), pin.along);
            assert_eq!((pts.len(), bits(sum)), pin.points);
            assert_eq!(bits(s.reversed().start()), pin.reversed_start);
            assert_eq!(bits(m.end()), pin.mapped_end);
            assert_eq!(bits(m.along(0.81).unwrap().1), pin.mapped_along);
        }
    }

    #[test]
    fn dash_phase_tracks_lengths_and_resets_independent_runs() {
        let mut phase = DashPhase::default();
        let pattern = [3.0, 0.75];
        let a = Vec2::new(0.0, 0.0);
        let b = Vec2::new(4.0, 0.0);
        let c = Vec2::new(5.0, 0.0);
        assert_eq!(
            phase.advance([a, b], false, [1.0, 3.0], &pattern, 1e-9, false),
            Some(0.0)
        );
        assert_eq!(
            phase.advance([b, c], false, [1.0], &pattern, 1e-9, false),
            Some(0.25)
        );
        assert_eq!(
            phase.advance([b, c], false, [1.0], &pattern, 1e-9, false),
            Some(0.0),
            "a physical gap starts again"
        );
        phase.reset();
        assert_eq!(
            phase.advance([c, a], false, [5.0], &pattern, 1e-9, false),
            Some(0.0)
        );
        assert_eq!(
            phase.advance([a, a], true, [2.0], &pattern, 1e-9, false),
            Some(0.0)
        );
        assert_eq!(phase.end(), None, "a closed piece finishes its run");
    }

    #[test]
    fn dash_phase_accepts_tolerant_and_canonical_joins_without_moving_points() {
        let pattern = [3.0, 0.75];
        for (next, same_cell, expected) in [
            (1.0 + 5e-10, false, 1.0),
            (1.0 + 5e-7, true, 1.0),
            (1.0 + 5e-7, false, 0.0),
        ] {
            let mut phase = DashPhase::default();
            phase
                .advance(
                    [Vec2::ZERO, Vec2::new(1.0, 0.0)],
                    false,
                    [1.0],
                    &pattern,
                    1e-9,
                    false,
                )
                .unwrap();
            let end = Vec2::new(2.0, 0.0);
            assert_eq!(
                phase.advance(
                    [Vec2::new(next, 0.0), end],
                    false,
                    [1.0],
                    &pattern,
                    1e-9,
                    same_cell
                ),
                Some(expected)
            );
            assert_eq!(phase.end(), Some(end));
        }
        let mut phase = DashPhase::default();
        for lengths in [[f64::NAN], [f64::INFINITY], [-1.0]] {
            assert_eq!(
                phase.advance(
                    [Vec2::ZERO, Vec2::new(1.0, 0.0)],
                    false,
                    lengths,
                    &pattern,
                    1e-9,
                    false
                ),
                None
            );
            assert_eq!(phase.end(), None);
        }
        assert_eq!(
            phase.advance([Vec2::ZERO; 2], false, [1.0], &[0.0], 1e-9, false),
            None
        );
        assert_eq!(
            phase.advance(
                [Vec2::new(f64::NAN, 0.0); 2],
                false,
                [1.0],
                &pattern,
                1e-9,
                false
            ),
            None
        );
    }

    /// A cubic, a conic (its weights scaled, which keeps the curve) and a quintic drawn on a tilted
    /// plane and carried into space come back as a sketch curve that is the same curve there; a
    /// cubic that leaves its plane by a thousandth, a straight one and a line do not.
    #[test]
    fn a_span_in_one_plane_is_its_sketch_curve() {
        let tilted = plane_new(
            Vec3::new(3.0, -4.0, 5.0),
            Vec3::new(1.0, 2.0, 2.0),
            Vec3::new(-2.0, 1.0, 0.5),
        )
        .unwrap();
        let q = Vec2::new;
        let mut p = [q(0.0, 0.0); MAX_BEZIER_CTRL];
        for (slot, at) in p.iter_mut().zip([
            q(0.0, 0.0),
            q(5.0, 9.0),
            q(14.0, -8.0),
            q(20.0, 3.0),
            q(33.0, 1.0),
            q(40.0, 12.0),
        ]) {
            *slot = at;
        }
        let cubic = Seg2::Cubic {
            p0: q(0.0, 0.0),
            p1: q(10.0, 10.0),
            p2: q(20.0, -10.0),
            p3: q(30.0, 0.0),
        };
        let conic = Seg2::Conic {
            a: q(50.0, 0.0),
            apex: q(50.0, 50.0),
            b: q(0.0, 50.0),
            w: 0.6,
        };
        for seg in [cubic, conic, Seg2::Bezier { n: 5, p }] {
            let span = PathSpan::Curve { plane: tilted, seg }
                .space_bezier()
                .unwrap();
            let scaled: Vec<HPoint> = span.ctrl().iter().map(|h| *h * 3.0).collect();
            let span = PathSpan::Bezier(SpaceBezier::new(&scaled).unwrap());
            let flat = span.flat().unwrap();
            assert!(matches!(flat, PathSpan::Curve { .. }), "{flat:?}");
            for f in [0.0, 0.2, 0.5, 0.9, 1.0] {
                let ((a, _), (b, _)) = (span.along(f).unwrap(), flat.along(f).unwrap());
                assert!(len3(a - b) < 1e-9, "{f}: {a:?} {b:?}");
            }
        }
        let v = Vec3::new;
        let lifted = [
            v(0.0, 0.0, 0.0),
            v(10.0, 10.0, 0.0),
            v(20.0, -10.0, 1e-3),
            v(30.0, 0.0, 0.0),
        ];
        let straight = [0.0, 4.0, 7.0, 9.0].map(|s| v(s, 2.0 * s, -s));
        for ctrl in [lifted, straight] {
            assert_eq!(
                PathSpan::Bezier(SpaceBezier::cubic(ctrl).unwrap()).flat(),
                None
            );
        }
        assert_eq!(
            PathSpan::Line {
                a: v(0.0, 0.0, 0.0),
                b: v(1.0, 0.0, 0.0)
            }
            .flat(),
            None
        );
    }

    /// Exact plane crossings on a cubic, a circular arc, a conic and an S-curve land on the plane
    /// to rounding and are preserved in `points_after_start_at_planes`; when no plane crosses the
    /// span's interior, the polyline is bit-identical to `points_after_start`.
    #[test]
    fn plane_crossings_and_polyline_insertion_are_exact() {
        let xy = plane_new(Vec3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y).unwrap();
        let cubic = PathSpan::Curve {
            plane: xy,
            seg: Seg2::Cubic {
                p0: Vec2::new(4.0, 3.0),
                p1: Vec2::new(6.0, 3.0),
                p2: Vec2::new(8.0, 1.0),
                p3: Vec2::new(10.0, 0.0),
            },
        };
        let plane_x6 = (Vec3::new(6.0, 0.0, 0.0), Vec3::X);
        let ts = cubic.plane_crossings(plane_x6.0, plane_x6.1);
        assert_eq!(ts.len(), 1, "{ts:?}");
        let exact = cubic.point_on(ts[0]).unwrap();
        assert!((exact.x - 6.0).abs() < 1e-12, "{exact:?}");
        let pts = cubic.points_after_start_at_planes(1e-2, &[plane_x6]);
        let min_d = pts
            .iter()
            .map(|&p| len3(p - exact))
            .fold(f64::INFINITY, f64::min);
        assert!(min_d < 1e-12, "exact crossing missing: min_d={min_d:e}");
        // No interior crossing -> bit-identical to points_after_start.
        assert_eq!(
            cubic.points_after_start_at_planes(1e-2, &[(Vec3::new(10.0, 0.0, 0.0), Vec3::X)]),
            cubic.points_after_start(1e-2)
        );
        // The same for an arc and a line, bit for bit, whichever planes miss them.
        let miss = [
            (Vec3::new(0.0, 0.0, 3.0), Vec3::Z),
            (Vec3::new(50.0, 0.0, 0.0), Vec3::X),
        ];
        let bits = |pts: Vec<Vec3>| -> Vec<[u64; 3]> {
            pts.iter()
                .map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
                .collect()
        };
        for span in [
            PathSpan::Arc {
                a: Vec3::new(10.1, 0.3, 0.0),
                center: Vec3::new(0.7, 0.2, 0.0),
                axis: Vec3::Z,
                angle: 1.3,
            },
            PathSpan::Line {
                a: Vec3::new(0.1, 0.2, 0.0),
                b: Vec3::new(7.3, 0.4, 0.0),
            },
        ] {
            assert_eq!(
                bits(span.points_after_start_at_planes(1e-2, &miss)),
                bits(span.points_after_start(1e-2))
            );
        }
        // Circular arc of radius 10 in XY crossing x = 5 at (5, sqrt(75), 0).
        let arc = PathSpan::Arc {
            a: Vec3::new(10.0, 0.0, 0.0),
            center: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::Z,
            angle: std::f64::consts::FRAC_PI_2,
        };
        let arc_ts = arc.plane_crossings(Vec3::new(5.0, 0.0, 0.0), Vec3::X);
        assert_eq!(arc_ts.len(), 1, "{arc_ts:?}");
        let arc_p = arc.point_on(arc_ts[0]).unwrap();
        assert!((arc_p.x - 5.0).abs() < 1e-12 && (arc_p.y - 75.0_f64.sqrt()).abs() < 1e-12);
        // S-curve crossing y = 0 twice in its interior.
        let s_curve = PathSpan::Curve {
            plane: xy,
            seg: Seg2::Cubic {
                p0: Vec2::new(0.0, 1.0),
                p1: Vec2::new(3.0, -4.0),
                p2: Vec2::new(7.0, 4.0),
                p3: Vec2::new(10.0, -1.0),
            },
        };
        let s_ts = s_curve.plane_crossings(Vec3::new(0.0, 0.0, 0.0), Vec3::Y);
        assert_eq!(s_ts.len(), 3, "{s_ts:?}");
        for t in s_ts {
            assert!(s_curve.point_on(t).unwrap().y.abs() < 1e-12);
        }

        // Quadratic tangent to y = 0 at t = 0.5: must retain the exact y == 0.0 sample rather
        // than replacing it with a nearby off-plane approximation.
        let tangent_quad = PathSpan::Bezier(
            SpaceBezier::new(&[
                HPoint::weighted(Vec3::new(0.0, 1.0, 0.0), 1.0),
                HPoint::weighted(Vec3::new(5.0, -1.0, 0.0), 1.0),
                HPoint::weighted(Vec3::new(10.0, 1.0, 0.0), 1.0),
            ])
            .unwrap(),
        );
        let tangent_pts = tangent_quad.points_after_start_at_planes(1e-2, &[(Vec3::ZERO, Vec3::Y)]);
        assert!(
            tangent_pts.iter().any(|p| p.y == 0.0),
            "tangent quadratic must keep exact y == 0.0 sample: {tangent_pts:?}"
        );

        // Homogeneous scaling invariance: multiplying every homogeneous control point by 1e-13
        // represents the same cubic curve and must still find both interior y = 0 crossings.
        let unscaled = PathSpan::Bezier(
            SpaceBezier::cubic([
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(3.0, -1.0, 0.0),
                Vec3::new(7.0, -1.0, 0.0),
                Vec3::new(10.0, 1.0, 0.0),
            ])
            .unwrap(),
        );
        let scaled_factor = 1e-13;
        let scaled_ctrl: Vec<HPoint> = [
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(3.0, -1.0, 0.0),
            Vec3::new(7.0, -1.0, 0.0),
            Vec3::new(10.0, 1.0, 0.0),
        ]
        .into_iter()
        .map(|p| HPoint::weighted(p, scaled_factor))
        .collect();
        let scaled = PathSpan::Bezier(SpaceBezier::new(&scaled_ctrl).unwrap());
        let ts_unscaled = unscaled.plane_crossings(Vec3::ZERO, Vec3::Y);
        let ts_scaled = scaled.plane_crossings(Vec3::ZERO, Vec3::Y);
        assert_eq!(ts_unscaled.len(), 2, "{ts_unscaled:?}");
        assert_eq!(ts_scaled.len(), 2, "{ts_scaled:?}");
        for (a, b) in ts_unscaled.iter().zip(&ts_scaled) {
            assert!((a - b).abs() < 1e-11, "{ts_unscaled:?} vs {ts_scaled:?}");
        }
    }
}
