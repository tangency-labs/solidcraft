//! A sweep path's segment as a plain value with its maths ([`PathSpan`]): a line, an arc, a sketch
//! curve on its plane, or a rational Bézier span in space; its ends and end directions, length,
//! the point a share of the way along it by length, the segment reversed or carried by a
//! placement, and points along it.
//!
//! One type for every kernel and application: the kernel interface re-exports it and the adapter's
//! path segment is it. The code moved here from the adapter unchanged, operation for operation,
//! so its results are bit-identical (pinned in the tests below).

use cad_values::{MAX_BEZIER_CTRL, Plane, Seg2, Vec2, Vec3};

use crate::bezier::{HPoint, SpaceBezier};
use crate::profile::Seg2Geom as _;
use crate::sketch::{
    cross3, len3, plane_dir_to_world, plane_new, plane_normal, plane_to_world, seg_end,
    seg_end_tangent, seg_polyline, seg_reversed, seg_start, seg_start_tangent, unit3,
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
}

/// Whether `path` runs square to `normal` all the way: at `samples + 1` evenly spaced stations of
/// every span ([`PathSpan::along`]), its direction of travel is within `tol` (the sine of the
/// angle) of square to the normal. `false` for an empty path, a zero normal, or a span that does
/// not evaluate. A profile on a plane with that normal, carried along such a path with the path's
/// turns, stays in its plane (#29057).
#[must_use]
pub fn runs_square_to(path: &[PathSpan], normal: Vec3, samples: usize, tol: f64) -> bool {
    let Some(n) = unit3(normal) else { return false };
    let samples = samples.max(1);
    !path.is_empty()
        && path.iter().all(|s| {
            (0..=samples).all(|i| {
                s.along(i as f64 / samples as f64)
                    .is_some_and(|(_, t)| crate::vector::dot(n.into(), t.into()).abs() < tol)
            })
        })
}

/// The corner of a closed path a profile stands on, by how many of the path's spans end there, and
/// which of the two spans meeting there the profile is drawn across ([`profile_corner`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileCorner {
    /// Across the span that arrives there, the last of so many.
    Arriving(usize),
    /// Across the span that leaves, the one after so many.
    Leaving(usize),
}

/// The corner of the closed `path` that a profile in `plane`, its middle at `centre`, stands on,
/// where one of the two spans meeting there is plainly the one it is drawn across: the other lies
/// in the profile's plane (carried along it, the profile sweeps nothing), or the span that leaves
/// is square to the plane (to a thousandth of a radian) and the one that arrives is not. The
/// answer does not depend on the span the path is given from (#38472).
/// The corner is the one nearest `centre`; whether the profile reaches it is for the caller to
/// check, who has its outline.
///
/// `None` for an open path; where the path crosses the plane between its joints nearer the
/// profile; where neither holds, as for a profile square to the arriving span alone; and for a
/// profile at the path's own start across its first span, which is where the path starts already.
/// Spans are read at `samples + 1` stations, and where they turn back towards the plane between two;
/// `tol` is how far off the plane counts as on it.
#[must_use]
pub fn profile_corner(
    path: &[PathSpan],
    plane: &Plane,
    centre: Vec3,
    samples: usize,
    tol: f64,
) -> Option<ProfileCorner> {
    let n = unit3(plane_normal(plane))?;
    let (first, last) = (path.first()?, path.last()?);
    if len3(last.end() - first.start()) > tol {
        return None;
    }
    let height = |p: Vec3| crate::vector::dot(n.into(), (p - plane.origin).into());
    let away = |p: Vec3| len3(p - centre);
    // Of the joints on the plane the one nearest the profile, with the spans before and after it.
    let before = path.iter().cycle().skip(path.len() - 1);
    let (k, (arriving, leaving)) = before
        .zip(path)
        .enumerate()
        .filter(|(_, (_, s))| height(s.start()).abs() <= tol)
        .min_by(|(_, (_, a)), (_, (_, b))| away(a.start()).total_cmp(&away(b.start())))?;
    let at = leaving.start();
    let samples = samples.max(1);
    let stations = |s: &PathSpan| -> Option<Vec<(Vec3, f64)>> {
        // The point, its height, and how fast the height grows there.
        let read = |f: f64| {
            s.along(f)
                .map(|(p, t)| (p, height(p), crate::vector::dot(n.into(), t.into())))
        };
        let mut out: Vec<(Vec3, f64)> = Vec::with_capacity(samples + 1);
        let mut last: Option<(f64, f64)> = None;
        for i in 0..=samples {
            let f = i as f64 / samples as f64;
            let (p, h, rate) = read(f)?;
            // The span turns back between the two stations, and may cross the plane twice there.
            if let Some((mut lo, before)) = last.filter(|(_, before)| before * rate < 0.0) {
                let mut hi = f;
                for _ in 0..50 {
                    let mid = 0.5 * (lo + hi);
                    if read(mid)?.2 * before > 0.0 {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let (p, h, _) = read(lo)?;
                out.push((p, h));
            }
            last = Some((f, rate));
            out.push((p, h));
        }
        Some(out)
    };
    let in_plane = |s: &[(Vec3, f64)]| s.iter().all(|(_, h)| h.abs() <= tol);
    let (_, t_in) = arriving.tangents()?;
    let (t_out, _) = leaving.tangents()?;
    let square = |t: Vec3| len3(cross3(n, t)) <= 1e-3;
    let crosses = |t: Vec3| crate::vector::dot(n.into(), t.into()).abs() > 1e-3;
    let corner = match (
        in_plane(&stations(arriving)?),
        in_plane(&stations(leaving)?),
    ) {
        (false, true) if crosses(t_in) => {
            ProfileCorner::Arriving(if k == 0 { path.len() } else { k })
        }
        (true, false) if k > 0 && crosses(t_out) => ProfileCorner::Leaving(k),
        (false, false) if k > 0 && square(t_out) && !square(t_in) => ProfileCorner::Leaving(k),
        _ => return None,
    };
    // A crossing between two stations; one this close to the corner is the corner's own.
    let nearer = |w: &[(Vec3, f64)]| match w {
        [(p, h), (q, g)] if h * g <= 0.0 && h != g => {
            let x = *p + (*q - *p) * (h / (h - g));
            len3(x - at) > 1e3 * tol && away(x) < away(at)
        }
        _ => false,
    };
    for s in path {
        let s = stations(s)?;
        if !in_plane(&s) && s.windows(2).any(nearer) {
            return None;
        }
    }
    Some(corner)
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

#[cfg(test)]
mod tests {
    use super::*;

    use cad_values::Vec2;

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

    /// #38472: a rhombus of sides 50 (its turns' cosines 0.6 and -0.6), given from each corner, and
    /// a profile at its corner (50, 0). In the plane of the side that leaves, it is drawn across
    /// the one that arrives; square to the side that leaves, across that one; square to the side
    /// that arrives, across neither for certain. The start is no corner of its own.
    #[test]
    fn a_profile_stands_on_the_same_corner_whichever_span_a_closed_path_starts_with() {
        let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let corners = [v(0.0, 0.0), v(50.0, 0.0), v(80.0, 40.0), v(30.0, 40.0)];
        let from = |k: usize| -> Vec<PathSpan> {
            (0..4)
                .map(|i| PathSpan::Line {
                    a: corners[(k + i) % 4],
                    b: corners[(k + i + 1) % 4],
                })
                .collect()
        };
        let up = Vec3::new(0.0, 0.0, 1.0);
        let stands = |path: &[PathSpan], x: Vec3, off: f64| {
            let plane = plane_new(corners[1], x, up).unwrap();
            profile_corner(path, &plane, corners[1] + x * off, 32, 1e-6)
        };
        for k in 0..4 {
            // how many sides end at (50, 0)
            let ends = (5 - k) % 4;
            let path = from(k);
            let along = stands(&path, v(0.6, 0.8), -2.5);
            let whole = if ends == 0 { 4 } else { ends };
            assert_eq!(along, Some(ProfileCorner::Arriving(whole)), "from {k}");
            let square = stands(&path, v(-0.8, 0.6), 2.0);
            let want = (ends > 0).then_some(ProfileCorner::Leaving(ends));
            assert_eq!(square, want, "from {k}");
            assert_eq!(stands(&path, v(0.0, 1.0), 2.0), None, "from {k}");
            // open: the same sides less the last
            assert_eq!(stands(&path[..3], v(0.6, 0.8), -2.5), None, "from {k}");
        }
        // Nearer the middle of the side y = 40, which the plane x = 50 crosses there.
        let outline = [
            v(50.0, 0.0),
            v(80.0, 0.0),
            v(80.0, 40.0),
            v(20.0, 40.0),
            v(20.0, 20.0),
        ];
        let path: Vec<PathSpan> = (0..5)
            .map(|i| PathSpan::Line {
                a: outline[(i + 1) % 5],
                b: outline[(i + 2) % 5],
            })
            .collect();
        let near = |y: f64| stands(&path, v(0.0, 1.0), y);
        assert_eq!(near(2.0), Some(ProfileCorner::Leaving(4)));
        assert_eq!(near(38.0), None);
        // An arc of radius 1 whose lowest point, over (1, 0), is `lift` above the plane y = 0 and
        // between two stations. Below it, the arc crosses the plane at 1 +- sqrt(2e-4), nearer the
        // profile than the corner at the origin.
        let dips = |lift: f64| {
            let (a, b, c) = (v(0.0, 0.0), v(10.0, 0.0), v(2.0, 1.0 + lift));
            let arc = PathSpan::Arc {
                a: c,
                center: v(1.0, 1.0 + lift),
                axis: up,
                angle: std::f64::consts::TAU - 0.2,
            };
            let line = |a: Vec3, b: Vec3| PathSpan::Line { a, b };
            let (f, e) = (v(5.0, 5.0), v(0.0, -10.0));
            let path = [
                line(a, b),
                line(b, c),
                arc,
                line(arc.end(), f),
                line(f, e),
                line(e, a),
            ];
            let plane = plane_new(a, v(1.0, 0.0), up).unwrap();
            profile_corner(&path, &plane, v(1.0, 0.0), 32, 1e-6)
        };
        assert_eq!(dips(1e-4), Some(ProfileCorner::Arriving(6)));
        assert_eq!(dips(-1e-4), None);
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
}
