//! The geometry of a wire bundle: conductors packed side by side in a round section
//! ([`pack_circle_offsets`]), the centreline each one takes along the bundle's spine
//! ([`conductor_centerlines`]) and the stretches a sleeve covers ([`sheath_spans`]).
//!
//! Lengths are in one unit (millimetres where an application says so) and angles in radians.
//! Nothing here knows of gauges, connectors or names: callers give radii and places.

use std::f64::consts::TAU;

use cad_values::{Vec2, Vec3};

use crate::bezier::{SpaceBezier, cubic_off_chord, split};
use crate::det;
use crate::frame::transport;
use crate::harness_drc::segment_segment_nearest;
use crate::harness_route::{BendCertificate, certify_bend_radius};
use crate::path::PathSpan;
use crate::vec_geom::{Vec2Geom as _, Vec3Geom as _};

/// The most conductors one bundle section may hold.
pub const MAX_CONDUCTORS: usize = 128;

/// The most places a spine is evaluated at.
const MAX_STATIONS: usize = 4096;

/// How many spans one conductor's centreline may have: under the 1000 a sweep takes, with room
/// for what a caller adds at its ends.
pub const MAX_CONDUCTOR_SPANS: usize = 960;

/// Steps across a fan-out, enough for its ease to be followed closely.
const FAN_STEPS: f64 = 12.0;

/// How far two packed circles may come short of their gap: rounding of the solves.
const PACK_SLACK: f64 = 1e-7;

/// The turn between two spans, radians, above which a spine has a corner no bundle follows.
const MAX_KINK: f64 = crate::harness_route::CORNER_ANGLE;

/// Why a harness computation has no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HarnessError {
    /// What was being worked out.
    pub operation: &'static str,
    /// Why it could not be.
    pub reason: String,
}

impl HarnessError {
    /// The refusal of `operation` for `reason`.
    pub fn new(operation: &'static str, reason: impl Into<String>) -> HarnessError {
        HarnessError {
            operation,
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for HarnessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.operation, self.reason)
    }
}

impl std::error::Error for HarnessError {}

/// Circles packed in a round section.
#[derive(Clone, Debug, PartialEq)]
pub struct CirclePacking {
    /// Each circle's centre, in the order the radii were given; the section's centre is the
    /// origin.
    pub offsets: Vec<Vec2>,
    /// The radius of a circle about the origin holding them all.
    pub enclosing_radius: f64,
}

/// Places circles of the given `radii`, at least `gap` apart, close together in a round section.
///
/// Up to three circles, and up to nine equal ones, get the smallest section there is; others get
/// the best of a ring, a ring round the largest circle and a greedy packing (each circle, largest
/// first, set against two placed ones where the section grows least). The places always keep the
/// gap and the enclosing radius always holds the circles; only its being smallest is not proven.
///
/// # Errors
///
/// No radii, more than [`MAX_CONDUCTORS`], a radius that is not positive and finite, or a gap
/// that is negative or not finite.
pub fn pack_circle_offsets(radii: &[f64], gap: f64) -> Result<CirclePacking, HarnessError> {
    let refuse = |reason: &str| Err(HarnessError::new("pack circles", reason));
    if radii.is_empty() {
        return refuse("there is no circle to pack");
    }
    if radii.len() > MAX_CONDUCTORS {
        return refuse("there are more circles than one section may hold (128)");
    }
    if radii
        .iter()
        .any(|r| !(r.is_finite() && *r > 0.0 && *r < 1e6))
    {
        return refuse("a radius is not a positive length");
    }
    if !(gap.is_finite() && (0.0..1e6).contains(&gap)) {
        return refuse("the gap is negative or not finite");
    }
    // Largest first; equal ones in the order given.
    let mut order: Vec<(usize, f64)> = radii.iter().copied().enumerate().collect();
    order.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let sorted: Vec<f64> = order.iter().map(|(_, r)| *r).collect();
    let best = [
        ring_packing(&sorted, gap, false),
        ring_packing(&sorted, gap, true),
        greedy_packing(&sorted, gap),
    ]
    .into_iter()
    .flatten()
    .filter(|places| keeps_gap(places, &sorted, gap))
    .map(|places| centred(&places, &sorted))
    .min_by(|a, b| a.enclosing_radius.total_cmp(&b.enclosing_radius));
    let Some(best) = best else {
        return refuse("the circles could not be placed");
    };
    let mut offsets = vec![Vec2::ZERO; radii.len()];
    for ((index, _), place) in order.iter().zip(&best.offsets) {
        if let Some(slot) = offsets.get_mut(*index) {
            *slot = *place;
        }
    }
    Ok(CirclePacking {
        offsets,
        enclosing_radius: best.enclosing_radius,
    })
}

/// The outer diameter of a bundle of conductors of the given `radii` packed by
/// [`pack_circle_offsets`], with no covering.
///
/// # Errors
///
/// As [`pack_circle_offsets`].
pub fn packed_bundle_od(radii: &[f64], gap: f64) -> Result<f64, HarnessError> {
    pack_circle_offsets(radii, gap).map(|p| 2.0 * p.enclosing_radius)
}

/// Whether every two circles stand at least `gap` apart.
fn keeps_gap(places: &[Vec2], radii: &[f64], gap: f64) -> bool {
    let circles: Vec<(Vec2, f64)> = places.iter().copied().zip(radii.iter().copied()).collect();
    circles.iter().enumerate().all(|(i, (p, r))| {
        circles
            .iter()
            .skip(i + 1)
            .all(|(q, s)| p.dist(*q) >= r + s + gap - PACK_SLACK)
    })
}

/// All circles (or all but the first, set in the middle) in one ring, each touching the next, in
/// the smallest round section they fit. `None` where they do not close into a ring.
fn ring_packing(radii: &[f64], gap: f64, first_inside: bool) -> Option<Vec<Vec2>> {
    let (inner, ring) = if first_inside {
        let (first, rest) = radii.split_first()?;
        (Some(*first), rest)
    } else {
        (None, radii)
    };
    let largest = ring.iter().copied().fold(0.0, f64::max);
    match ring {
        [] => return inner.map(|_| vec![Vec2::ZERO]),
        [only] if inner.is_none() => return (*only > 0.0).then(|| vec![Vec2::ZERO]),
        [_] => return None,
        [a, b] if inner.is_none() => {
            // Side by side: the section spans both across.
            let outer = a + b + 0.5 * gap;
            return Some(vec![Vec2::new(a - outer, 0.0), Vec2::new(outer - b, 0.0)]);
        }
        _ => {}
    }
    // The angle at the section's centre between neighbours that both touch its circle.
    let turn = |outer: f64, a: f64, b: f64| {
        let (p, q, d) = (outer - a, outer - b, a + b + gap);
        if p <= 0.0 || q <= 0.0 {
            return std::f64::consts::PI;
        }
        det::acos(((p * p + q * q - d * d) / (2.0 * p * q)).clamp(-1.0, 1.0))
    };
    let turns = |outer: f64| -> Vec<f64> {
        ring.iter()
            .zip(ring.iter().cycle().skip(1))
            .map(|(a, b)| turn(outer, *a, *b))
            .collect()
    };
    let floor = inner.map_or(largest, |r| r + gap + 2.0 * largest);
    let mut low = floor;
    let mut high = floor + ring.iter().map(|r| 2.0 * r + gap).sum::<f64>();
    let fits = |outer: f64| turns(outer).iter().sum::<f64>() <= TAU;
    if fits(low) {
        high = low;
    } else {
        for _ in 0..80 {
            let mid = 0.5 * (low + high);
            if fits(mid) {
                high = mid;
            } else {
                low = mid;
            }
        }
    }
    let steps = turns(high);
    // Room left over is shared between the neighbours.
    let spare = ((TAU - steps.iter().sum::<f64>()) / ring.len() as f64).max(0.0);
    let mut out: Vec<Vec2> = inner.iter().map(|_| Vec2::ZERO).collect();
    let mut angle = 0.0;
    for (r, step) in ring.iter().zip(steps) {
        out.push(Vec2::from_angle(angle) * (high - r));
        angle += step + spare;
    }
    Some(out)
}

/// Each circle, largest first, set against two placed ones where the section grows least.
fn greedy_packing(radii: &[f64], gap: f64) -> Option<Vec<Vec2>> {
    let mut placed: Vec<(Vec2, f64)> = Vec::with_capacity(radii.len());
    for &r in radii {
        let mut best: Option<(f64, Vec2)> = None;
        let mut offer = |p: Vec2, placed: &[(Vec2, f64)]| {
            if placed
                .iter()
                .any(|(q, s)| p.dist(*q) < r + s + gap - 0.1 * PACK_SLACK)
            {
                return;
            }
            let score = section_score(placed, p, r);
            if best.is_none_or(|(s, _)| score < s - 1e-12) {
                best = Some((score, p));
            }
        };
        match placed.as_slice() {
            [] => offer(Vec2::ZERO, &placed),
            [(p, s)] => offer(*p + Vec2::X * (s + r + gap), &placed),
            _ => {
                for (i, (p, a)) in placed.iter().enumerate() {
                    for (q, b) in placed.iter().skip(i + 1) {
                        for t in touching_both(*p, a + r + gap, *q, b + r + gap)
                            .into_iter()
                            .flatten()
                        {
                            offer(t, &placed);
                        }
                    }
                }
            }
        }
        // Two placed circles touch, so there is always a place beside them; the outermost pair's
        // is free.
        placed.push((best?.1, r));
    }
    Some(placed.into_iter().map(|(p, _)| p).collect())
}

/// How far the section reaches from its circles' centre of area with one more circle at `p`,
/// then how far that circle is from it.
fn section_score(placed: &[(Vec2, f64)], p: Vec2, r: f64) -> f64 {
    let all = || placed.iter().copied().chain([(p, r)]);
    let area: f64 = all().map(|(_, s)| s * s).sum();
    let mid = all().fold(Vec2::ZERO, |sum, (q, s)| sum + q * (s * s)) * (1.0 / area);
    let reach = all().map(|(q, s)| q.dist(mid) + s).fold(0.0, f64::max);
    reach * 100.0 + p.dist(mid)
}

/// The two points `dp` from `p` and `dq` from `q`.
fn touching_both(p: Vec2, dp: f64, q: Vec2, dq: f64) -> [Option<Vec2>; 2] {
    let d = p.dist(q);
    if d < 1e-9 || d > dp + dq || d < (dp - dq).abs() {
        return [None, None];
    }
    let along = (dp * dp - dq * dq + d * d) / (2.0 * d);
    let across = det::sqrt((dp * dp - along * along).max(0.0));
    let u = (q - p) * (1.0 / d);
    let foot = p + u * along;
    [
        Some(foot + u.perp() * across),
        Some(foot - u.perp() * across),
    ]
}

/// The places moved so the smallest circle round them is about the origin, and its radius.
///
/// The reach from a centre, the greatest distance to a circle's far side, is convex in the centre,
/// so its least over y is convex in x: two nested golden-section searches find the centre. The
/// radius is the reach from the centre found, so it holds the circles whatever the search's error.
fn centred(places: &[Vec2], radii: &[f64]) -> CirclePacking {
    let reach = |c: Vec2| {
        places
            .iter()
            .zip(radii)
            .map(|(p, r)| p.dist(c) + r)
            .fold(0.0, f64::max)
    };
    let largest = radii.iter().copied().fold(0.0, f64::max);
    let single = places.first().copied().filter(|p| {
        // One circle holding the rest is the section.
        radii.first().is_some_and(|r| reach(*p) <= r + PACK_SLACK)
    });
    let centre = single.unwrap_or_else(|| {
        let coordinate = |pick: fn(Vec2) -> f64| {
            places
                .iter()
                .map(|p| pick(*p))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                    (lo.min(v), hi.max(v))
                })
        };
        let (x, y) = (coordinate(|p| p.x), coordinate(|p| p.y));
        let best_y = |cx: f64| golden(y, largest, |cy| reach(Vec2::new(cx, cy)));
        let (cx, _) = golden(x, largest, |cx| best_y(cx).1);
        Vec2::new(cx, best_y(cx).0)
    });
    CirclePacking {
        offsets: places.iter().map(|p| *p - centre).collect(),
        enclosing_radius: reach(centre),
    }
}

/// Where the convex `f` is least on the range, and its value there.
fn golden((mut lo, mut hi): (f64, f64), scale: f64, f: impl Fn(f64) -> f64) -> (f64, f64) {
    const RATIO: f64 = 0.618_033_988_749_894_9;
    let mut a = hi - (hi - lo) * RATIO;
    let mut b = lo + (hi - lo) * RATIO;
    let (mut fa, mut fb) = (f(a), f(b));
    for _ in 0..64 {
        if hi - lo <= 1e-10 * scale {
            break;
        }
        if fa <= fb {
            (hi, b, fb) = (b, a, fa);
            a = hi - (hi - lo) * RATIO;
            fa = f(a);
        } else {
            (lo, a, fa) = (a, b, fb);
            b = lo + (hi - lo) * RATIO;
            fb = f(b);
        }
    }
    if fa <= fb { (a, fa) } else { (b, fb) }
}

/// One place along a [`Spine`], with a frame carried along it without twisting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpineStation {
    /// Its distance along the spine.
    pub s: f64,
    /// The point there.
    pub point: Vec3,
    /// The unit direction of travel.
    pub tangent: Vec3,
    /// A unit direction across the spine, carried by parallel transport from its start.
    pub normal: Vec3,
    /// `tangent × normal`.
    pub binormal: Vec3,
}

impl SpineStation {
    /// The point `offset` across the spine: its x along the normal, its y along the binormal.
    #[must_use]
    pub fn place(&self, offset: Vec2) -> Vec3 {
        self.point + self.across(offset)
    }

    fn across(&self, offset: Vec2) -> Vec3 {
        self.normal * offset.x + self.binormal * offset.y
    }

    /// The part of `v` across the spine, in the frame [`SpineStation::place`] reads.
    #[must_use]
    pub fn offset_of(&self, v: Vec3) -> Vec2 {
        Vec2::new(v.dot(self.normal), v.dot(self.binormal))
    }
}

/// The centreline of a bundle: spans end to end, with no corner between them.
#[derive(Clone, Debug, PartialEq)]
pub struct Spine {
    /// Each span with the distance it starts at and its length.
    spans: Vec<(f64, f64, PathSpan)>,
    length: f64,
}

impl Spine {
    /// The spine over `spans`, each starting where the one before it ends.
    ///
    /// # Errors
    ///
    /// No spans, one with no length or direction, a break between two, or a corner of more than
    /// a thousandth of a radian (round it first).
    pub fn new(spans: &[PathSpan]) -> Result<Spine, HarnessError> {
        let refuse = |reason: String| HarnessError::new("bundle spine", reason);
        if spans.is_empty() || spans.len() > MAX_STATIONS / 2 {
            return Err(refuse(format!("{} spans are not a spine", spans.len())));
        }
        let mut out = Vec::with_capacity(spans.len());
        let mut length = 0.0;
        let mut last: Option<(Vec3, Vec3)> = None;
        for (i, span) in spans.iter().enumerate() {
            let own = span
                .length()
                .filter(|l| *l > 1e-9)
                .ok_or_else(|| refuse(format!("span {i} has no length")))?;
            let (first, end) = span
                .tangents()
                .ok_or_else(|| refuse(format!("span {i} has no direction at an end")))?;
            if let Some((point, tangent)) = last {
                if point.dist(span.start()) > 1e-4 {
                    return Err(refuse(format!(
                        "span {i} does not start where the last ends"
                    )));
                }
                if tangent.dot(first) < det::cos(MAX_KINK) {
                    return Err(refuse(format!(
                        "there is a corner before span {i}; round it first"
                    )));
                }
            }
            last = Some((span.end(), end));
            out.push((length, own, *span));
            length += own;
        }
        if !length.is_finite() {
            return Err(refuse("the spine has no finite length".into()));
        }
        Ok(Spine { spans: out, length })
    }

    /// Its length.
    pub fn length(&self) -> f64 {
        self.length
    }

    /// Its spans in order.
    pub fn spans(&self) -> Vec<PathSpan> {
        self.spans.iter().map(|(_, _, span)| *span).collect()
    }

    /// Its spans, every one cut so that no two stations are more than `step` or an eighth of a
    /// radian apart, and the frames there. The frame starts square to the spine at an arbitrary
    /// turn and is carried along without twisting.
    ///
    /// # Errors
    ///
    /// A step that is not positive, a spine too long for it, or one that turns straight back.
    pub fn stations(&self, step: f64) -> Result<Vec<SpineStation>, HarnessError> {
        self.zoned_stations(&[(f64::INFINITY, step)])
    }

    /// [`Spine::stations`] with a step of its own up to each distance along the spine, and a
    /// station where one gives way to the next. The last step runs on to the end.
    fn zoned_stations(&self, zones: &[(f64, f64)]) -> Result<Vec<SpineStation>, HarnessError> {
        let refuse = |reason: &str| HarnessError::new("bundle spine", reason);
        if zones.is_empty() || zones.iter().any(|(_, s)| !(s.is_finite() && *s > 0.0)) {
            return Err(refuse("the step is not a positive length"));
        }
        let mut out: Vec<SpineStation> = Vec::new();
        for (from, length, span) in &self.spans {
            let turns = turning(span) * 8.0;
            let last = zones.len() - 1;
            let mut begin = 0.0;
            for (z, (until, step)) in zones.iter().enumerate() {
                let reach = (until - from) / length;
                let finish = if z == last || reach >= 1.0 - 1e-6 {
                    1.0
                } else {
                    reach
                };
                if finish <= begin + 1e-6 {
                    continue;
                }
                let part = finish - begin;
                let steps = (length * part / step)
                    .ceil()
                    .max((turns * part).ceil())
                    .max(1.0);
                if steps + out.len() as f64 > MAX_STATIONS as f64 {
                    return Err(refuse("the spine is too long for its step (4096 stations)"));
                }
                let steps = steps as usize;
                for i in 0..=steps {
                    if i == 0 && !out.is_empty() {
                        continue;
                    }
                    let f = begin + part * (i as f64 / steps as f64);
                    let (point, tangent) = span
                        .along(f)
                        .ok_or_else(|| refuse("the spine has no direction at a point"))?;
                    let normal = match out.last() {
                        None => square_to(tangent),
                        Some(last) => {
                            transport(last.normal.into(), last.tangent.into(), tangent.into())
                                .map_err(|_| refuse("the spine turns straight back"))?
                                .into()
                        }
                    };
                    out.push(SpineStation {
                        s: from + length * f,
                        point,
                        tangent,
                        normal,
                        binormal: tangent.cross(normal),
                    });
                }
                begin = finish;
                if begin >= 1.0 {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// The most steps its own spans and turns take in [`Spine::zoned_stations`], whatever the
    /// step.
    fn least_steps(&self) -> f64 {
        self.spans
            .iter()
            .map(|(_, _, span)| 1.0 + (turning(span) * 8.0).ceil())
            .sum()
    }

    /// The part of the spine from `from` to `to` along it (kept within its ends), cut exactly.
    ///
    /// # Errors
    ///
    /// Distances that are not finite or out of order, or a span that does not evaluate.
    pub fn part(&self, from: f64, to: f64) -> Result<Vec<PathSpan>, HarnessError> {
        part_of(&self.spans, from, to)
    }

    /// Its greatest curvature: the reciprocal of its certified least bend radius.
    ///
    /// # Errors
    ///
    /// As [`certify_bend_radius`].
    pub fn max_curvature(&self) -> Result<f64, HarnessError> {
        let bend = certify_bend_radius(&self.spans())?;
        Ok(1.0 / bend.certified_radius)
    }
}

/// The part of `path` from `from` to `to` along it (kept within its ends), cut exactly. Unlike a
/// [`Spine`], the path may turn sharply between two spans.
///
/// # Errors
///
/// A span with no length, or as [`Spine::part`].
pub fn path_part(path: &[PathSpan], from: f64, to: f64) -> Result<Vec<PathSpan>, HarnessError> {
    let mut length = 0.0;
    let mut spans = Vec::with_capacity(path.len());
    for span in path {
        let own = span
            .length()
            .filter(|l| *l > 0.0)
            .ok_or_else(|| HarnessError::new("part of a path", "a span has no length"))?;
        spans.push((length, own, *span));
        length += own;
    }
    part_of(&spans, from, to)
}

/// The part between two distances along `spans`, each with where it starts and its length.
fn part_of(
    spans: &[(f64, f64, PathSpan)],
    from: f64,
    to: f64,
) -> Result<Vec<PathSpan>, HarnessError> {
    let refuse = |reason: &str| HarnessError::new("part of a spine", reason);
    if !(from.is_finite() && to.is_finite() && from < to) {
        return Err(refuse("its ends are not in order along the spine"));
    }
    let mut out = Vec::new();
    for (start, length, span) in spans {
        let (a, b) = ((from - start) / length, (to - start) / length);
        if b <= 1e-9 || a >= 1.0 - 1e-9 {
            continue;
        }
        let piece = if a <= 1e-9 && b >= 1.0 - 1e-9 {
            *span
        } else {
            sub_span(span, a.max(0.0), b.min(1.0))
                .ok_or_else(|| refuse("a span could not be cut"))?
        };
        out.push(piece);
    }
    Ok(out)
}

/// A unit direction square to the unit `t`: from +Z, or +X where the spine runs close to it.
fn square_to(t: Vec3) -> Vec3 {
    let up = if t.z.abs() < 0.92 { Vec3::Z } else { Vec3::X };
    (up - t * up.dot(t))
        .normalized()
        .unwrap_or_else(|| t.any_perp())
}

/// How far a span's direction turns, radians, from nine places along it.
fn turning(span: &PathSpan) -> f64 {
    match span {
        PathSpan::Line { .. } => 0.0,
        PathSpan::Arc { angle, .. } => angle.abs(),
        _ => {
            let directions: Vec<Vec3> = (0..=8)
                .filter_map(|i| span.along(f64::from(i) / 8.0))
                .map(|(_, t)| t)
                .collect();
            directions
                .windows(2)
                .map(|w| match w {
                    [a, b] => det::acos(a.dot(*b).clamp(-1.0, 1.0)),
                    _ => 0.0,
                })
                .sum()
        }
    }
}

/// The part of a span between two fractions of its length.
fn sub_span(span: &PathSpan, a: f64, b: f64) -> Option<PathSpan> {
    match *span {
        PathSpan::Line { .. } => Some(PathSpan::Line {
            a: span.along(a)?.0,
            b: span.along(b)?.0,
        }),
        PathSpan::Arc {
            center,
            axis,
            angle,
            ..
        } => Some(PathSpan::Arc {
            a: span.along(a)?.0,
            center,
            axis,
            angle: angle * (b - a),
        }),
        PathSpan::Curve { .. } | PathSpan::Bezier(_) => {
            let Some(whole) = span.space_bezier() else {
                // A line or an arc drawn on a sketch plane.
                let PathSpan::Curve { plane, seg } = span else {
                    return None;
                };
                let plain = PathSpan::of_sketch(plane, seg);
                return (!matches!(plain, PathSpan::Curve { .. }))
                    .then(|| sub_span(&plain, a, b))?;
            };
            let (x, y) = (whole.parameter_along(a)?, whole.parameter_along(b)?);
            let head = split(whole.ctrl(), y).0;
            let part = if a <= 0.0 {
                head
            } else {
                split(&head, x / y).1
            };
            SpaceBezier::new(&part).map(PathSpan::Bezier)
        }
    }
}

/// How the conductors of a bundle lie along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lay {
    /// Side by side, each keeping its place in the section.
    Parallel,
    /// The packed section turning as one, once per `pitch`.
    Twisted {
        /// The length of a turn asked for.
        pitch: f64,
    },
    /// Woven: three strands as a flat plait, more on carriers running both ways round a ring and
    /// passing over and under each other. Two are twisted.
    Braided {
        /// The length in which a strand comes back to its place asked for.
        pitch: f64,
    },
}

/// Where the conductors leave the bundle at one end.
#[derive(Clone, Debug, PartialEq)]
pub struct FanOut {
    /// Each conductor's pin measured from the spine's end, in the conductors' order. Only the
    /// part across the spine counts ([`pin_offsets`] makes them from a connector's rows).
    pub pins: Vec<Vec3>,
    /// The straight length at the pin, before the conductor turns towards the bundle.
    pub stub: f64,
    /// The length over which the pins' pattern closes to the bundle's section, or `None` for the
    /// least that keeps the bend radius.
    pub length: Option<f64>,
}

/// The radius of a circle about the spine that holds conductors laid as `lay`, `gap` apart: what
/// [`LaidBundle::enclosing_radius`] says, without laying them.
///
/// # Errors
///
/// What [`pack_circle_offsets`] refuses, or a braid no ring holds.
pub fn laid_bundle_radius(radii: &[f64], gap: f64, lay: Lay) -> Result<f64, HarnessError> {
    Section::new(radii, gap, lay).map(|(_, radius)| radius)
}

/// What [`conductor_centerlines`] lays.
#[derive(Clone, Debug, PartialEq)]
pub struct BundleRequest<'a> {
    /// Each conductor's outer radius.
    pub radii: &'a [f64],
    /// The least gap between two conductors in the section.
    pub gap: f64,
    /// How they lie.
    pub lay: Lay,
    /// The bend radius the lay and the fan-outs should keep. The laid conductors say what they
    /// reach.
    pub bend_radius: f64,
    /// The fan-out where the spine starts.
    pub start: Option<&'a FanOut>,
    /// The fan-out where the spine ends.
    pub end: Option<&'a FanOut>,
}

/// One conductor laid along a bundle.
#[derive(Clone, Debug, PartialEq)]
pub struct LaidConductor {
    /// Its centreline.
    pub spans: Vec<PathSpan>,
    /// The length of that.
    pub length: f64,
    /// Its least bend radius.
    pub bend: BendCertificate,
}

/// A bundle's conductors laid along its spine.
#[derive(Clone, Debug, PartialEq)]
pub struct LaidBundle {
    /// The conductors, in the order of their radii.
    pub conductors: Vec<LaidConductor>,
    /// The radius of a circle about the spine that holds them between the fan-outs.
    pub enclosing_radius: f64,
    /// The length of a turn used: longer than asked for where the bend radius needs it, and
    /// `None` where they lie parallel because no whole turn fits.
    pub pitch: Option<f64>,
    /// The whole turns made.
    pub turns: u32,
    /// How long the fan-outs are, after their stubs, at the start and the end.
    pub fan_out: [f64; 2],
    /// The least gap between two conductors at the same stretch of the bundle: a lower bound,
    /// negative where they run into each other. Pins closer than the conductors are wide, or pins
    /// that make conductors cross in a fan-out, show here.
    pub min_gap: f64,
}

/// Pins measured from a connector's middle, for [`FanOut::pins`]: `cells` across the unit `exit`
/// direction the conductors leave by, their x along the part of `row` square to it and their y
/// along `exit × row`.
///
/// # Errors
///
/// An exit with no direction, or a row along it.
pub fn pin_offsets(exit: Vec3, row: Vec3, cells: &[Vec2]) -> Result<Vec<Vec3>, HarnessError> {
    let refuse = |reason| HarnessError::new("pin offsets", reason);
    let exit = exit
        .normalized()
        .ok_or_else(|| refuse("the exit has no direction"))?;
    let row = row
        .normalized()
        .and_then(|r| (r - exit * r.dot(exit)).normalized())
        .ok_or_else(|| refuse("the row runs along the exit"))?;
    let column = exit.cross(row);
    Ok(cells.iter().map(|c| row * c.x + column * c.y).collect())
}

/// Where a bundle's conductors pass the place it splits at, for [`FanOut::pins`] of every bundle
/// that ends there: conductors of `radii` packed `gap` apart across `tangent`, each measured from
/// the split. The same `tangent`, `radii` and `gap` always give the same places, so a conductor
/// ends in one bundle where it goes on in the next.
///
/// # Errors
///
/// A tangent with no direction, or what [`pack_circle_offsets`] refuses.
pub fn split_places(tangent: Vec3, radii: &[f64], gap: f64) -> Result<Vec<Vec3>, HarnessError> {
    let along = tangent
        .normalized()
        .ok_or_else(|| HarnessError::new("split", "the bundle has no direction there"))?;
    let packed = pack_circle_offsets(radii, gap)?;
    pin_offsets(along, square_to(along), &packed.offsets)
}

/// The way a connector's rows run where nothing says: level, for one that conductors leave
/// sideways, and along the pad a connector lies on where its `pad` normal is given. For one they
/// leave along that, the part of X square to the `exit`.
///
/// `None` for an exit with no direction.
#[must_use]
pub fn pin_row(exit: Vec3, pad: Option<Vec3>) -> Option<Vec3> {
    /// How near the exit a normal may be, as the cosine between them.
    const ALONG: f64 = 0.85;
    let exit = exit.normalized()?;
    pad.and_then(Vec3::normalized)
        .into_iter()
        .chain([Vec3::Z])
        .find(|up| up.dot(exit).abs() < ALONG)
        .map_or(Vec3::X - exit * exit.x, |up| up.cross(exit))
        .normalized()
}

/// How the section's strands move with the lay's angle.
enum Section {
    /// Places turning as one.
    Rigid(Vec<Vec2>),
    /// Three strands on a figure of eight `4·b` by `2·b`.
    Plait { b: f64 },
    /// Strands on `carriers` (even) places, every other one going the other way round a ring of
    /// radius `ring`, `sway` in and out of it.
    Woven {
        carriers: usize,
        ring: f64,
        sway: f64,
    },
}

impl Section {
    fn new(radii: &[f64], gap: f64, lay: Lay) -> Result<(Section, f64), HarnessError> {
        let packed = pack_circle_offsets(radii, gap)?;
        let largest = radii.iter().copied().fold(0.0, f64::max);
        let apart = 2.0 * largest + gap;
        if !matches!(lay, Lay::Braided { .. }) || radii.len() < 3 {
            return Ok((Section::Rigid(packed.offsets), packed.enclosing_radius));
        }
        if radii.len() == 3 {
            // Two strands a third of a turn apart are at least √3·b from each other all along.
            let b = apart / det::sqrt(3.0);
            let reach = (0..=720)
                .map(|i| plait_place(b, TAU * f64::from(i) / 720.0).len())
                .fold(0.0, f64::max);
            // Off by under 1e-4 of b between the angles tried.
            return Ok((Section::Plait { b }, reach + 1e-4 * b + largest));
        }
        let carriers = radii.len().next_multiple_of(2);
        let half = carriers as f64 / 2.0;
        let sway = 0.5 * apart;
        // Strands going one way side by side, where the sway is inward.
        let mut ring = sway + 0.5 * apart / det::sin(TAU / carriers as f64);
        let strands: Vec<usize> = (0..carriers).collect();
        for _ in 0..200 {
            let section = Section::Woven {
                carriers,
                ring,
                sway,
            };
            // The pattern repeats after half the angle between two carriers of one direction.
            let clear = (0..=32).all(|i| {
                let angle = TAU / carriers as f64 * f64::from(i) / 32.0;
                let places: Vec<Vec2> = strands.iter().map(|c| section.place(*c, angle)).collect();
                let radii = vec![largest; carriers];
                keeps_gap(&places, &radii, gap)
            });
            if clear {
                return Ok((section, ring + sway + largest));
            }
            ring *= 1.02;
        }
        Err(HarnessError::new(
            "braid",
            format!("no ring holds {} strands of {half} pairs", radii.len()),
        ))
    }

    /// The place of strand `c` where the lay has turned by `angle`.
    fn place(&self, c: usize, angle: f64) -> Vec2 {
        match self {
            Section::Rigid(places) => turned(places.get(c).copied().unwrap_or_default(), angle),
            Section::Plait { b } => plait_place(*b, angle + TAU * c as f64 / 3.0),
            Section::Woven {
                carriers,
                ring,
                sway,
            } => {
                let (way, base) = if c.is_multiple_of(2) {
                    (1.0, c)
                } else {
                    (-1.0, c - 1)
                };
                let at = way * angle + TAU * base as f64 / *carriers as f64;
                let weave = det::cos(0.5 * *carriers as f64 * at);
                Vec2::from_angle(at) * (ring + way * sway * weave)
            }
        }
    }

    /// How much a strand bends for each (radian of lay per length)²: a bound.
    fn bend_factor(&self) -> f64 {
        match self {
            Section::Rigid(places) => places.iter().map(|p| p.len()).fold(0.0, f64::max),
            Section::Plait { b } => 6.0 * b,
            Section::Woven {
                carriers,
                ring,
                sway,
            } => {
                let k = 1.0 + 0.5 * *carriers as f64;
                ring + sway * k * k
            }
        }
    }

    /// How many strand places there are (a woven section of an odd number leaves one empty).
    fn places(&self) -> usize {
        match self {
            Section::Rigid(places) => places.len(),
            Section::Plait { .. } => 3,
            Section::Woven { carriers, .. } => *carriers,
        }
    }
}

/// A strand's place on a flat plait `4·b` wide.
fn plait_place(b: f64, angle: f64) -> Vec2 {
    Vec2::new(2.0 * b * det::sin(angle), b * det::sin(2.0 * angle))
}

/// `p` turned about the origin.
fn turned(p: Vec2, angle: f64) -> Vec2 {
    let (s, c) = det::sin_cos(angle);
    Vec2::new(p.x * c - p.y * s, p.x * s + p.y * c)
}

/// A step from 0 to 1 over `x` 0…1 with no slope or bend at either end; its second derivative is
/// at most 5.78.
fn ease(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * x * (10.0 + x * (6.0 * x - 15.0))
}

/// The integral from 0 to `x` of a rate that rises smoothly from 0 to 1 over `fade`, holds, and
/// falls to 0 over the last `fade` of `length`: it never runs back. The whole is `length - fade`.
fn eased_travel(x: f64, length: f64, fade: f64) -> f64 {
    let x = x.clamp(0.0, length);
    // ∫ 3t² - 2t³ over the part of a ramp done.
    let ramp = |d: f64| {
        let t = (d / fade).clamp(0.0, 1.0);
        fade * (t * t * t - 0.5 * t * t * t * t)
    };
    if x <= fade {
        ramp(x)
    } else if x <= length - fade {
        x - 0.5 * fade
    } else {
        length - fade - ramp(length - x)
    }
}

/// One end's pins across the spine, in the frame there.
struct End {
    pins: Vec<Vec2>,
    stub: f64,
}

/// Which strand place each conductor takes, and the turn of the whole section.
struct Seating<'a> {
    section: &'a Section,
    radii: &'a [f64],
    gap: f64,
    ends: Vec<&'a [Vec2]>,
}

impl Seating<'_> {
    fn place(&self, strand: usize, turn: f64) -> Vec2 {
        turned(self.section.place(strand, 0.0), turn)
    }

    /// What two conductors running closer than their gap in a fan-out costs: they move on
    /// straight lines at one rate, so the way from one to the other does too.
    fn meeting(&self, pins: &[Vec2], places: &[Vec2], i: usize, j: usize) -> f64 {
        let (Some(pi), Some(pj), Some(si), Some(sj), Some(ri), Some(rj)) = (
            pins.get(i),
            pins.get(j),
            places.get(i),
            places.get(j),
            self.radii.get(i),
            self.radii.get(j),
        ) else {
            return 0.0;
        };
        let near = crate::polyline::point_segment_distance(Vec2::ZERO, *pj - *pi, *sj - *si);
        let short = (ri + rj + self.gap - near).max(0.0);
        100.0 * short * short
    }

    /// The cost of conductor `i`'s own way and of its meetings with the others from `from` on.
    fn cost_of(&self, places: &[Vec2], i: usize, from: usize) -> f64 {
        self.ends
            .iter()
            .map(|pins| {
                let own = match (pins.get(i), places.get(i)) {
                    (Some(p), Some(s)) => (*p - *s).len2(),
                    _ => 0.0,
                };
                own + (from..places.len())
                    .filter(|j| *j != i)
                    .map(|j| self.meeting(pins, places, i, j))
                    .sum::<f64>()
            })
            .sum()
    }

    fn cost(&self, strands: &[usize], turn: f64) -> f64 {
        let places: Vec<Vec2> = strands.iter().map(|c| self.place(*c, turn)).collect();
        (0..places.len())
            .map(|i| self.cost_of(&places, i, i + 1))
            .sum()
    }

    /// Whether conductor `i` may take the strand place given for conductor `j`.
    fn may_take(&self, i: usize, j: usize) -> bool {
        // A packed place is made for its own conductor's size, a braid's for the largest.
        !matches!(self.section, Section::Rigid(_))
            || match (self.radii.get(i), self.radii.get(j)) {
                (Some(a), Some(b)) => (a - b).abs() <= 1e-9,
                _ => false,
            }
    }

    /// Each conductor given the nearest free place to its pin.
    fn nearest(&self, turn: f64) -> Vec<usize> {
        let count = self.radii.len();
        let mut free: Vec<bool> = vec![true; self.section.places()];
        let mut strands = vec![0; count];
        // Those whose pins are farthest out choose first.
        let far = |i: usize| {
            self.ends
                .iter()
                .filter_map(|pins| pins.get(i))
                .map(|p| p.len2())
                .fold(0.0, f64::max)
        };
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by(|a, b| far(*b).total_cmp(&far(*a)).then(a.cmp(b)));
        for i in order {
            let pick = free
                .iter()
                .enumerate()
                .filter(|(j, free)| **free && self.may_take(i, *j))
                .map(|(j, _)| {
                    let p = self.place(j, turn);
                    let far: f64 = self
                        .ends
                        .iter()
                        .filter_map(|pins| pins.get(i))
                        .map(|pin| (*pin - p).len2())
                        .sum();
                    (far, j)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let j = pick.map_or(i, |(_, j)| j);
            if let (Some(slot), Some(f)) = (strands.get_mut(i), free.get_mut(j)) {
                *slot = j;
                *f = false;
            }
        }
        strands
    }

    /// The places and turn that let the pins' pattern close to the section with the least travel
    /// and no meetings, as far as swaps of two find.
    fn seat(&self) -> (Vec<usize>, f64) {
        let count = self.radii.len();
        if self.ends.is_empty() {
            return ((0..count).collect(), 0.0);
        }
        let turns = |n: u32| (0..n).map(move |i| TAU * f64::from(i) / f64::from(n));
        let mut best = (f64::INFINITY, (0..count).collect::<Vec<usize>>(), 0.0);
        for turn in turns(24) {
            let strands = self.nearest(turn);
            let cost = self.cost(&strands, turn);
            if cost < best.0 - 1e-9 {
                best = (cost, strands, turn);
            }
        }
        let (mut cost, mut strands, mut turn) = best;
        for _ in 0..4 {
            let before = cost;
            self.swap_places(&mut strands, turn);
            for t in turns(144) {
                let c = self.cost(&strands, t);
                if c < cost - 1e-9 {
                    (cost, turn) = (c, t);
                }
            }
            cost = cost.min(self.cost(&strands, turn));
            if cost > before - 1e-6 {
                break;
            }
        }
        (strands, turn)
    }

    fn swap_places(&self, strands: &mut [usize], turn: f64) {
        let mut places: Vec<Vec2> = strands.iter().map(|c| self.place(*c, turn)).collect();
        for _ in 0..8 {
            let mut changed = false;
            for i in 0..strands.len() {
                for j in i + 1..strands.len() {
                    if !self.may_take(i, j) {
                        continue;
                    }
                    let of_two =
                        |places: &[Vec2]| self.cost_of(places, i, 0) + self.cost_of(places, j, 0);
                    let before = of_two(&places);
                    places.swap(i, j);
                    if of_two(&places) < before - 1e-9 {
                        strands.swap(i, j);
                        changed = true;
                    } else {
                        places.swap(i, j);
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }
}

/// Where a conductor is across the spine, all along it.
struct Layout<'a> {
    section: &'a Section,
    turn: f64,
    /// How far the lay has run, radians per unit of [`eased_travel`].
    rate: f64,
    fade: f64,
    /// Where the lay starts and ends along the spine.
    from: f64,
    to: f64,
    length: f64,
    start: Option<(&'a End, f64)>,
    end: Option<(&'a End, f64)>,
}

impl Layout<'_> {
    fn offset(&self, conductor: usize, strand: usize, s: f64) -> Vec2 {
        let angle = if self.rate == 0.0 {
            0.0
        } else {
            self.rate * eased_travel(s - self.from, self.to - self.from, self.fade)
        };
        let slot = turned(self.section.place(strand, angle), self.turn);
        let pull = |end: Option<(&End, f64)>, from_pin: f64| {
            let (end, fan) = end?;
            let pin = end.pins.get(conductor)?;
            let w = 1.0 - ease((from_pin - end.stub) / fan);
            Some((*pin - slot) * w)
        };
        slot + pull(self.start, s).unwrap_or_default()
            + pull(self.end, self.length - s).unwrap_or_default()
    }

    /// How fast that changes along the spine.
    fn slope(&self, conductor: usize, strand: usize, s: f64) -> Vec2 {
        const STEP: f64 = 1e-3;
        let (a, b) = ((s - STEP).max(0.0), (s + STEP).min(self.length));
        (self.offset(conductor, strand, b) - self.offset(conductor, strand, a)) * (1.0 / (b - a))
    }
}

/// The centreline of every conductor of a bundle along its `spine`.
///
/// Each keeps its own place across the spine in a frame that does not twist, so parallel
/// conductors make only the turns the spine makes. A lay runs in whole turns between the
/// fan-outs, starting and stopping smoothly, with its pitch lengthened until the strands' own bend
/// and the spine's together keep the bend radius. In a fan-out the pins' pattern closes smoothly
/// to the section; conductors are given the places in it that let them reach their pins with the
/// least travel and, where it can be done, without crossing.
///
/// The lay and the fan-outs are laid out to keep the bend radius and the gap, but pins may not
/// allow it: read [`LaidConductor::bend`] and [`LaidBundle::min_gap`] for what was reached.
///
/// No conductor has more than [`MAX_CONDUCTOR_SPANS`] spans: a long lay is followed with longer
/// steps, and one with more turns than those can follow gets a longer pitch.
///
/// # Errors
///
/// Radii or a gap [`pack_circle_offsets`] refuses, a bend radius or pitch that is not positive, a
/// fan-out without one pin per conductor, stubs that leave no length between them, or a spine with
/// too many spans or turns of its own.
pub fn conductor_centerlines(
    spine: &Spine,
    request: &BundleRequest<'_>,
) -> Result<LaidBundle, HarnessError> {
    let refuse = |reason: &str| HarnessError::new("lay a bundle", reason);
    let positive = |v: f64| v.is_finite() && v > 0.0;
    if !positive(request.bend_radius) {
        return Err(refuse("the bend radius is not a positive length"));
    }
    if let Lay::Twisted { pitch } | Lay::Braided { pitch } = request.lay
        && !positive(pitch)
    {
        return Err(refuse("the pitch is not a positive length"));
    }
    let count = request.radii.len();
    let (section, enclosing_radius) = Section::new(request.radii, request.gap, request.lay)?;
    let length = spine.length();
    let coarse = spine.stations((length / 64.0).max(1.0))?;
    let read_end = |fan: Option<&FanOut>, at: Option<&SpineStation>| -> Result<_, HarnessError> {
        let (Some(fan), Some(at)) = (fan, at) else {
            return Ok(None);
        };
        if fan.pins.len() != count {
            return Err(refuse("a fan-out does not have one pin per conductor"));
        }
        if fan.pins.iter().any(|p| !p.is_finite())
            || !(fan.stub.is_finite() && fan.stub >= 0.0)
            || fan.length.is_some_and(|l| !positive(l))
        {
            return Err(refuse("a fan-out has a length that is not usable"));
        }
        Ok(Some(End {
            pins: fan.pins.iter().map(|p| at.offset_of(*p)).collect(),
            stub: fan.stub,
        }))
    };
    let start = read_end(request.start, coarse.first())?;
    let end = read_end(request.end, coarse.last())?;
    let stubs: f64 = [&start, &end].into_iter().flatten().map(|e| e.stub).sum();
    let free = length - stubs;
    if free <= 0.0 {
        return Err(refuse("the stubs are longer than the bundle"));
    }
    let seating = Seating {
        section: &section,
        radii: request.radii,
        gap: request.gap,
        ends: [&start, &end]
            .into_iter()
            .flatten()
            .map(|e| e.pins.as_slice())
            .collect(),
    };
    let (strands, turn) = seating.seat();

    // The bend left for the conductors' own moves once the spine has taken its share; at least a
    // third, so a spine at its limit does not make them endless.
    let spine_bend = spine.max_curvature()?;
    let budget = 1.0 / request.bend_radius - spine_bend;
    let fan_budget = budget.max(0.35 / request.bend_radius);
    let fan_length = |end: &Option<End>, asked: Option<f64>| -> f64 {
        let Some(end) = end else { return 0.0 };
        let travel = end
            .pins
            .iter()
            .zip(&strands)
            .map(|(pin, strand)| pin.dist(seating.place(*strand, turn)))
            .fold(0.0, f64::max);
        let widest = request.radii.iter().copied().fold(0.0, f64::max);
        asked
            .unwrap_or_else(|| det::sqrt(5.78 * travel / fan_budget).max(2.0 * widest))
            .min(0.48 * free)
    };
    let fans = [
        fan_length(&start, request.start.and_then(|f| f.length)),
        fan_length(&end, request.end.and_then(|f| f.length)),
    ];
    let [fan_start, fan_end] = fans;
    let from = start.as_ref().map_or(0.0, |e| e.stub + fan_start);
    let to = length - end.as_ref().map_or(0.0, |e| e.stub + fan_end);

    // Fine enough for a turn, a weave and a fan-out to be followed closely.
    let weave = if let Section::Woven { carriers, .. } = section {
        0.5 * carriers as f64
    } else {
        2.0
    };
    // The steps left for the lay once the spine's own turns, the fan-outs and the places where
    // the step changes have theirs.
    let spare = MAX_CONDUCTOR_SPANS as f64 - spine.least_steps() - 2.0 * FAN_STEPS - 8.0;
    if spare < 64.0 {
        return Err(refuse(
            "the spine has too many spans or turns for one conductor",
        ));
    }

    let fade = (0.25 * (to - from)).min(24.0);
    let travel = to - from - fade;
    let turns = match request.lay {
        Lay::Twisted { pitch } | Lay::Braided { pitch } if count > 1 => {
            // At least half as fine as a short lay.
            let most = (0.9 * spare * travel / (length * 6.0 * weave)).floor();
            whole_turns(travel, pitch, budget, section.bend_factor())
                .min(most.clamp(0.0, 1e6) as u32)
        }
        _ => 0,
    };
    let pitch = (turns > 0).then(|| travel / f64::from(turns));
    let longest = 8.0_f64.max(length / 1024.0);
    let lay = pitch.map_or(longest, |p| longest.min(p / (12.0 * weave)));
    let fan_steps = [fan_start, fan_end].map(|fan| {
        if fan > 0.0 {
            lay.min(fan / FAN_STEPS)
        } else {
            lay
        }
    });
    let step = fan_steps.into_iter().fold(lay, f64::min);
    let stations = if spine.least_steps() + length / step <= MAX_CONDUCTOR_SPANS as f64 {
        spine.stations(step)?
    } else {
        // Fine steps only where a fan-out needs them, and the rest shared over what is left.
        let lay = lay.max(length / (0.9 * spare));
        let zone = |fan: f64| {
            if fan > 0.0 {
                lay.min(fan / FAN_STEPS)
            } else {
                lay
            }
        };
        spine.zoned_stations(&[
            (start.as_ref().map_or(0.0, |e| e.stub), lay),
            (from, zone(fan_start)),
            (to, lay),
            (length - end.as_ref().map_or(0.0, |e| e.stub), zone(fan_end)),
            (length, lay),
        ])?
    };
    // How the frame turns along the spine depends a little on the steps, so the pins are read again
    // in the frames the conductors are laid in: those end on the pins.
    let start = read_end(request.start, stations.first())?;
    let end = read_end(request.end, stations.last())?;
    let layout = Layout {
        section: &section,
        turn,
        rate: pitch.map_or(0.0, |p| TAU / p),
        fade,
        from,
        to,
        length,
        start: start.as_ref().map(|e| (e, fan_start)),
        end: end.as_ref().map(|e| (e, fan_end)),
    };
    let mut conductors = Vec::with_capacity(count);
    let mut chains = Vec::with_capacity(count);
    for (i, strand) in strands.iter().enumerate() {
        let cubics = conductor_cubics(&stations, |s| {
            (layout.offset(i, *strand, s), layout.slope(i, *strand, s))
        });
        let spans = joined_spans(&cubics).ok_or_else(|| refuse("a conductor does not evaluate"))?;
        let length = spans
            .iter()
            .try_fold(0.0, |sum, span| Some(sum + span.length()?))
            .ok_or_else(|| refuse("a conductor has no length"))?;
        conductors.push(LaidConductor {
            length,
            bend: certify_bend_radius(&spans)?,
            spans,
        });
        chains.push(cubics);
    }
    Ok(LaidBundle {
        conductors,
        enclosing_radius,
        pitch,
        turns,
        fan_out: fans,
        min_gap: least_gap(&chains, request.radii),
    })
}

/// The whole turns of a lay over `travel`: as near the pitch asked for as the bend `budget` lets
/// strands that bend by `factor`·(2π/pitch)² turn.
fn whole_turns(travel: f64, pitch: f64, budget: f64, factor: f64) -> u32 {
    if budget <= 0.0 || travel <= 0.0 {
        return 0;
    }
    // Hermite pieces and the ramps' own bend take a little more than the steady lay.
    let least = TAU / det::sqrt(0.9 * budget / factor.max(1e-12));
    let asked = (travel / pitch).round().max(1.0);
    asked.min((travel / least).floor()).clamp(0.0, 1e6) as u32
}

/// The cubics through a conductor's places at the stations. The two that meet at a station leave
/// and arrive there at one speed, so a conductor moving across a spine whose bend changes has no
/// corner.
fn conductor_cubics(stations: &[SpineStation], at: impl Fn(f64) -> (Vec2, Vec2)) -> Vec<[Vec3; 4]> {
    // How the spine turns over each step, and at a station the mean of the steps either side.
    let turns: Vec<Vec3> = stations
        .windows(2)
        .filter_map(|pair| {
            let [a, b] = pair else { return None };
            Some((b.tangent - a.tangent) * (1.0 / (b.s - a.s)))
        })
        .collect();
    let ends: Vec<(Vec3, Vec3)> = stations
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let before = i.checked_sub(1).and_then(|j| turns.get(j)).copied();
            let after = turns.get(i).copied();
            let turn = match (before, after) {
                (Some(before), Some(after)) => (before + after) * 0.5,
                (one, other) => one.or(other).unwrap_or(Vec3::ZERO),
            };
            // The spine's bend across each frame direction. In a frame that does not twist it
            // moves a point off the spine only along the spine.
            let bend = Vec2::new(turn.dot(f.normal), turn.dot(f.binormal));
            let (offset, slope) = at(f.s);
            let speed = f.tangent * (1.0 - bend.dot(offset)) + f.across(slope);
            (f.place(offset), speed)
        })
        .collect();
    stations
        .windows(2)
        .zip(ends.windows(2))
        .filter_map(|(stations, ends)| {
            let ([a, b], [(p, leaving), (q, arriving)]) = (stations, ends) else {
                return None;
            };
            let third = (b.s - a.s) / 3.0;
            Some([*p, *p + *leaving * third, *q - *arriving * third, *q])
        })
        .collect()
}

/// The cubics as spans, straight ones as lines and those in one line as one.
fn joined_spans(cubics: &[[Vec3; 4]]) -> Option<Vec<PathSpan>> {
    let mut out: Vec<PathSpan> = Vec::with_capacity(cubics.len());
    for cubic in cubics {
        let [a, _, _, b] = *cubic;
        if cubic_off_chord(*cubic) > 1e-7 {
            out.push(PathSpan::Bezier(SpaceBezier::cubic(*cubic)?));
            continue;
        }
        if let Some(PathSpan::Line { a: from, b: to }) = out.last_mut()
            && to.dist_to_segment(*from, b) <= 1e-7
        {
            *to = b;
            continue;
        }
        out.push(PathSpan::Line { a, b });
    }
    Some(out)
}

/// A lower bound of the gap between any two conductors over neighbouring steps, within a
/// hundredth of the least there is.
fn least_gap(chains: &[Vec<[Vec3; 4]>], radii: &[f64]) -> f64 {
    /// How many steps ahead or behind a neighbour's nearest point may be.
    const REACH: usize = 3;
    let chains: Vec<Vec<([Vec3; 4], f64)>> = chains
        .iter()
        .map(|chain| chain.iter().map(|c| (*c, cubic_off_chord(*c))).collect())
        .collect();
    let mut gap = Gap {
        proven: f64::INFINITY,
        met: f64::INFINITY,
    };
    for (i, (one, ri)) in chains.iter().zip(radii).enumerate() {
        for (two, rj) in chains.iter().zip(radii).skip(i + 1) {
            for (k, a) in one.iter().enumerate() {
                let near = two
                    .iter()
                    .skip(k.saturating_sub(REACH))
                    .take(k.min(REACH) + REACH + 1);
                for b in near {
                    gap.look(a, b, ri + rj, 6);
                }
            }
        }
    }
    gap.proven
}

/// The least gap being closed in on.
struct Gap {
    /// No gap looked at is less.
    proven: f64,
    /// A gap there is.
    met: f64,
}

impl Gap {
    /// Looks at two cubics, each with how far it strays from its chord, halving them where the
    /// strays leave in doubt whether they come nearer than what was met.
    fn look(&mut self, a: &([Vec3; 4], f64), b: &([Vec3; 4], f64), widths: f64, halvings: u32) {
        let ([a0, _, _, a1], [b0, _, _, b1]) = (a.0, b.0);
        let least = segment_segment_nearest(a0, a1, b0, b1).distance - a.1 - b.1 - widths;
        if least >= self.met - 0.01 || halvings == 0 {
            self.proven = self.proven.min(least);
            return;
        }
        for p in [a0, a1] {
            for q in [b0, b1] {
                self.met = self.met.min(p.dist(q) - widths);
            }
        }
        if a.1 + b.1 < 0.005 {
            self.proven = self.proven.min(least);
            return;
        }
        let half = |c: [Vec3; 4]| {
            let [p, q, r, s] = c;
            let (pq, qr, rs) = (p.lerp(q, 0.5), q.lerp(r, 0.5), r.lerp(s, 0.5));
            let (x, y) = (pq.lerp(qr, 0.5), qr.lerp(rs, 0.5));
            let mid = x.lerp(y, 0.5);
            [[p, pq, x, mid], [mid, y, rs, s]].map(|c| (c, cubic_off_chord(c)))
        };
        for a in &half(a.0) {
            for b in &half(b.0) {
                self.look(a, b, widths, halvings - 1);
            }
        }
    }
}

/// What covers a stretch of a bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheathPart {
    /// The sleeve or loom itself.
    Sleeve,
    /// The band holding an end of a sleeve, over it.
    Cuff,
}

/// A covered stretch of a bundle.
#[derive(Clone, Debug, PartialEq)]
pub struct SheathSpan {
    /// What covers it.
    pub part: SheathPart,
    /// Where it starts along the spine.
    pub from: f64,
    /// Where it ends.
    pub to: f64,
    /// The spine over it.
    pub spans: Vec<PathSpan>,
}

/// Where a sheath lies along a bundle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheathLayout<'a> {
    /// The lengths left bare at the spine's start and end.
    pub bare_ends: [f64; 2],
    /// Stretches peeled open, from and to along the spine.
    pub windows: &'a [[f64; 2]],
    /// The length of the cuff at every end of a sleeve; 0 for none.
    pub cuff: f64,
    /// Sleeves shorter than this are left out.
    pub least: f64,
}

/// Where the sleeves of a sheath run, from and to along a bundle `length` long, in order.
///
/// # Errors
///
/// Lengths that are negative or not finite, or a window whose ends are not in order.
pub fn sheath_sleeves(
    length: f64,
    layout: &SheathLayout<'_>,
) -> Result<Vec<(f64, f64)>, HarnessError> {
    let refuse = |reason: &str| HarnessError::new("sheath", reason);
    let [head, tail] = layout.bare_ends;
    if [length, head, tail, layout.cuff, layout.least]
        .iter()
        .any(|l| !(l.is_finite() && *l >= 0.0))
    {
        return Err(refuse("a length is negative or not finite"));
    }
    if layout
        .windows
        .iter()
        .any(|[a, b]| !(a.is_finite() && b.is_finite() && a < b))
    {
        return Err(refuse("a window's ends are not in order"));
    }
    let mut windows = layout.windows.to_vec();
    windows.sort_by(|[a, _], [b, _]| a.total_cmp(b));
    let last = length - tail;
    let mut sleeves = Vec::new();
    let mut at = head;
    for [a, b] in windows {
        if a.min(last) > at {
            sleeves.push((at, a.min(last)));
        }
        at = at.max(b);
    }
    if last > at {
        sleeves.push((at, last));
    }
    sleeves.retain(|(from, to)| to - from >= layout.least.max(1e-6));
    Ok(sleeves)
}

/// How much of a bundle `length` long a sheath covers: its [`sheath_sleeves`] together.
///
/// # Errors
///
/// As [`sheath_sleeves`].
pub fn sheathed_length(length: f64, layout: &SheathLayout<'_>) -> Result<f64, HarnessError> {
    Ok(sheath_sleeves(length, layout)?
        .iter()
        .map(|(from, to)| to - from)
        .sum())
}

/// The sleeves of a sheath along `spine`, in order, each followed by its cuffs. A sleeve too
/// short for two whole cuffs has two of half its length.
///
/// # Errors
///
/// Lengths that are negative or not finite, or a window whose ends are not in order.
pub fn sheath_spans(
    spine: &Spine,
    layout: &SheathLayout<'_>,
) -> Result<Vec<SheathSpan>, HarnessError> {
    let mut out = Vec::new();
    let mut cover = |part, from, to| -> Result<(), HarnessError> {
        out.push(SheathSpan {
            part,
            from,
            to,
            spans: spine.part(from, to)?,
        });
        Ok(())
    };
    for (from, to) in sheath_sleeves(spine.length(), layout)? {
        cover(SheathPart::Sleeve, from, to)?;
        let cuff = layout.cuff.min(0.5 * (to - from));
        if cuff > 1e-6 {
            cover(SheathPart::Cuff, from, from + cuff)?;
            cover(SheathPart::Cuff, to - cuff, to)?;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    #[test]
    fn a_path_with_a_corner_is_cut_and_a_split_keeps_its_places() {
        let corner = [
            PathSpan::Line {
                a: Vec3::ZERO,
                b: Vec3::X * 10.0,
            },
            PathSpan::Line {
                a: Vec3::X * 10.0,
                b: Vec3::X * 10.0 + Vec3::Y * 10.0,
            },
        ];
        let part = path_part(&corner, 5.0, 15.0).unwrap();
        assert_eq!(part.len(), 2);
        assert!(part[0].start().dist(Vec3::X * 5.0) < 1e-12);
        assert!(part[1].end().dist(Vec3::X * 10.0 + Vec3::Y * 5.0) < 1e-12);
        assert!(path_part(&corner, 15.0, 5.0).is_err());

        let places = split_places(Vec3::X * 3.0, &[1.0, 1.0], 0.2).unwrap();
        assert!((places[0].dist(places[1]) - 2.2).abs() < 1e-9);
        assert!(places.iter().all(|p| p.x.abs() < 1e-12));
        assert!(split_places(Vec3::ZERO, &[1.0], 0.0).is_err());
    }

    fn straight(length: f64) -> Spine {
        Spine::new(&[PathSpan::Line {
            a: Vec3::ZERO,
            b: Vec3::X * length,
        }])
        .unwrap()
    }

    fn quarter(radius: f64) -> PathSpan {
        PathSpan::Arc {
            a: Vec3::ZERO,
            center: Vec3::Y * radius,
            axis: Vec3::Z,
            angle: FRAC_PI_2,
        }
    }

    fn request(radii: &[f64], lay: Lay) -> BundleRequest<'_> {
        BundleRequest {
            radii,
            gap: 0.0,
            lay,
            bend_radius: 10.0,
            start: None,
            end: None,
        }
    }

    /// Checks a packing against its promises.
    fn check_packed(radii: &[f64], gap: f64) -> CirclePacking {
        let packed = pack_circle_offsets(radii, gap).unwrap();
        for (i, (p, r)) in packed.offsets.iter().zip(radii).enumerate() {
            assert!(p.len() + r <= packed.enclosing_radius + 1e-9);
            for (q, s) in packed.offsets.iter().zip(radii).skip(i + 1) {
                assert!(p.dist(*q) >= r + s + gap - 2.0 * PACK_SLACK);
            }
        }
        packed
    }

    #[test]
    fn conductors_end_on_their_pins_however_the_spine_turns() {
        let v = |x, y, z| Vec3::new(x, y, z);
        let curve = SpaceBezier::cubic([
            Vec3::ZERO,
            v(100.0, 0.0, 0.0),
            v(0.0, 100.0, 0.0),
            v(100.0, 100.0, 100.0),
        ])
        .unwrap();
        let spine = Spine::new(&[PathSpan::Bezier(curve)]).unwrap();
        let last = *spine.stations(1.0).unwrap().last().unwrap();
        let fan = FanOut {
            pins: vec![last.across(Vec2::new(5.0, 0.0))],
            stub: 0.0,
            length: Some(100.0),
        };
        let laid = conductor_centerlines(
            &spine,
            &BundleRequest {
                end: Some(&fan),
                ..request(&[0.5], Lay::Parallel)
            },
        )
        .unwrap();
        let end = laid.conductors[0].spans.last().unwrap().end();
        let pin = v(100.0, 100.0, 100.0) + fan.pins[0];
        assert!(end.dist(pin) < 1e-6, "{}", end.dist(pin));
    }

    #[test]
    fn a_bundles_radius_is_known_before_it_is_laid() {
        for lay in [
            Lay::Parallel,
            Lay::Twisted { pitch: 60.0 },
            Lay::Braided { pitch: 60.0 },
        ] {
            for count in 1..7 {
                let radii = vec![1.0; count];
                let request = BundleRequest {
                    gap: 0.08,
                    ..request(&radii, lay)
                };
                let laid = conductor_centerlines(&straight(400.0), &request).unwrap();
                let radius = laid_bundle_radius(&radii, 0.08, lay).unwrap();
                assert_eq!(radius, laid.enclosing_radius);
            }
        }
    }

    #[test]
    fn small_bundles_are_as_small_as_can_be() {
        let near = |radii: &[f64], want: f64| {
            let od = packed_bundle_od(radii, 0.0).unwrap();
            assert!((od - want).abs() < 1e-5, "{od} is not {want}");
        };
        near(&[1.0], 2.0);
        near(&[1.0; 2], 4.0);
        near(&[1.0, 0.5], 3.0);
        near(&[1.0; 3], 2.0 * (1.0 + 2.0 / 3.0_f64.sqrt()));
        near(&[1.0; 4], 2.0 * (1.0 + 2.0_f64.sqrt()));
        near(&[1.0; 7], 6.0);
    }

    #[test]
    fn unequal_circles_keep_their_gap() {
        check_packed(&[2.0, 0.4, 1.1, 0.4, 3.0, 0.8, 0.8, 0.4], 0.2);
        check_packed(&[5.0, 0.1, 0.1], 0.0);
        let many: Vec<f64> = (0..60).map(|i| 0.5 + f64::from(i % 7) * 0.2).collect();
        let packed = check_packed(&many, 0.05);
        // Six parts in ten of the section filled is what a loose bundle does.
        let area: f64 = many.iter().map(|r| r * r).sum();
        assert!(area > 0.6 * packed.enclosing_radius * packed.enclosing_radius);
    }

    #[test]
    fn circles_that_are_none_are_refused() {
        assert!(pack_circle_offsets(&[], 0.0).is_err());
        assert!(pack_circle_offsets(&[1.0, 0.0], 0.0).is_err());
        assert!(pack_circle_offsets(&[f64::NAN], 0.0).is_err());
        assert!(pack_circle_offsets(&[1.0], -1.0).is_err());
        assert!(pack_circle_offsets(&[1.0; MAX_CONDUCTORS + 1], 0.0).is_err());
    }

    #[test]
    fn a_spine_with_a_corner_or_a_break_is_refused() {
        let line = |a, b| PathSpan::Line { a, b };
        let corner = [line(Vec3::ZERO, Vec3::X), line(Vec3::X, Vec3::X + Vec3::Y)];
        assert!(Spine::new(&corner).is_err());
        let broken = [
            line(Vec3::ZERO, Vec3::X),
            line(Vec3::X * 2.0, Vec3::X * 3.0),
        ];
        assert!(Spine::new(&broken).is_err());
        assert!(Spine::new(&[]).is_err());
    }

    #[test]
    fn parts_of_a_spine_add_up_to_it() {
        let arc = quarter(40.0);
        let on = Vec3::new(40.0, 40.0, 0.0);
        let curve = SpaceBezier::cubic([
            on,
            on + Vec3::Y * 20.0,
            on + Vec3::new(10.0, 40.0, 5.0),
            on + Vec3::new(30.0, 60.0, 10.0),
        ])
        .unwrap();
        let spine = Spine::new(&[arc, PathSpan::Bezier(curve)]).unwrap();
        let cuts = [0.0, 11.0, 62.9, 80.0, spine.length()];
        let mut whole = 0.0;
        let mut last = Vec3::ZERO;
        for w in cuts.windows(2) {
            let part = spine.part(w[0], w[1]).unwrap();
            assert!(part[0].start().dist(last) < 1e-6);
            last = part.last().unwrap().end();
            let length: f64 = part.iter().map(|s| s.length().unwrap()).sum();
            assert!((length - (w[1] - w[0])).abs() < 1e-5);
            whole += length;
        }
        assert!((whole - spine.length()).abs() < 1e-5);
        assert!(spine.part(5.0, 5.0).is_err());
    }

    #[test]
    fn parallel_conductors_keep_their_place_round_a_bend() {
        let radii = [1.0; 3];
        let laid =
            conductor_centerlines(&straight(200.0), &request(&radii, Lay::Parallel)).unwrap();
        for c in &laid.conductors {
            assert_eq!(c.spans.len(), 1);
            assert!((c.length - 200.0).abs() < 1e-9);
        }
        assert!(laid.min_gap.abs() < 1e-6);
        // Round a quarter turn a conductor `y` nearer its centre is y·π/2 shorter.
        let spine = Spine::new(&[quarter(40.0)]).unwrap();
        let laid = conductor_centerlines(&spine, &request(&radii, Lay::Parallel)).unwrap();
        let mean: f64 = laid.conductors.iter().map(|c| c.length).sum::<f64>() / 3.0;
        assert!((mean - spine.length()).abs() < 1e-3);
        for c in &laid.conductors {
            let inwards = c.spans[0].start().y;
            assert!((c.length - (40.0 - inwards) * FRAC_PI_2).abs() < 1e-3);
            assert!((c.bend.certified_radius - (40.0 - inwards)).abs() < 0.2);
        }
        assert!(laid.min_gap > -0.02);
    }

    #[test]
    fn a_twist_makes_whole_turns_and_keeps_its_bend() {
        let radii = [1.0; 2];
        let laid = conductor_centerlines(
            &straight(300.0),
            &request(&radii, Lay::Twisted { pitch: 26.0 }),
        )
        .unwrap();
        assert!(laid.turns > 5);
        assert!(laid.min_gap > -0.05, "{}", laid.min_gap);
        for c in &laid.conductors {
            assert!(c.length > 300.0);
            assert!(c.bend.certified_radius >= 10.0);
            // It ends where it began in the section, whole turns on.
            let (a, b) = (c.spans[0].start(), c.spans.last().unwrap().end());
            assert!((b - a).dist(Vec3::X * 300.0) < 1e-6);
        }
        let short = conductor_centerlines(
            &straight(15.0),
            &request(&radii, Lay::Twisted { pitch: 26.0 }),
        )
        .unwrap();
        assert_eq!((short.pitch, short.turns), (None, 0));
    }

    #[test]
    fn braided_strands_pass_without_meeting() {
        for count in [3, 4, 5, 8] {
            let radii = vec![0.8; count];
            let laid = conductor_centerlines(
                &straight(400.0),
                &request(&radii, Lay::Braided { pitch: 60.0 }),
            )
            .unwrap();
            assert!(laid.turns > 0, "{count}");
            assert!(laid.min_gap > -0.05, "{count}: {}", laid.min_gap);
            for c in &laid.conductors {
                assert!(c.bend.certified_radius >= 10.0, "{count}");
            }
        }
    }

    #[test]
    fn a_fan_out_ends_at_the_pins() {
        let radii = [0.8; 4];
        let cells: Vec<Vec2> = (0..4)
            .map(|i| Vec2::new(5.0 * (f64::from(i) - 1.5), 0.0))
            .collect();
        let fan = FanOut {
            pins: pin_offsets(Vec3::X, Vec3::Y, &cells).unwrap(),
            stub: 6.0,
            length: None,
        };
        let spine = straight(200.0);
        let laid = conductor_centerlines(
            &spine,
            &BundleRequest {
                start: Some(&fan),
                end: Some(&fan),
                ..request(&radii, Lay::Parallel)
            },
        )
        .unwrap();
        for (c, pin) in laid.conductors.iter().zip(&fan.pins) {
            assert!(c.spans[0].start().dist(*pin) < 1e-9);
            let end = c.spans.last().unwrap();
            assert!(end.end().dist(Vec3::X * 200.0 + *pin) < 1e-9);
            assert!(end.tangents().unwrap().1.dot(Vec3::X) > 1.0 - 1e-9);
            assert!(c.bend.certified_radius >= 9.0, "{:?}", c.bend);
        }
        assert!(laid.min_gap > -0.1, "{}", laid.min_gap);
        let few = FanOut {
            pins: vec![Vec3::ZERO],
            ..fan
        };
        let wrong = BundleRequest {
            start: Some(&few),
            ..request(&radii, Lay::Parallel)
        };
        assert!(conductor_centerlines(&spine, &wrong).is_err());
        assert!(pin_offsets(Vec3::X, Vec3::X, &cells).is_err());
    }

    #[test]
    fn a_long_bundle_keeps_its_conductors_under_the_span_cap() {
        // Eight wires at a 26 mm lay down a harness over a metre long, round two bends, with
        // short fan-outs: followed as finely as a short one it would be thousands of spans.
        let v = Vec3::new;
        let bend = |p: [Vec3; 4]| PathSpan::Bezier(SpaceBezier::cubic(p).expect("a cubic"));
        let spine = Spine::new(&[
            PathSpan::Line {
                a: v(0.0, 0.0, 0.0),
                b: v(700.0, 0.0, 0.0),
            },
            bend([
                v(700.0, 0.0, 0.0),
                v(780.0, 0.0, 0.0),
                v(860.0, 40.0, 60.0),
                v(860.0, 140.0, 60.0),
            ]),
            bend([
                v(860.0, 140.0, 60.0),
                v(860.0, 240.0, 60.0),
                v(780.0, 300.0, 0.0),
                v(700.0, 300.0, 0.0),
            ]),
            PathSpan::Line {
                a: v(700.0, 300.0, 0.0),
                b: v(100.0, 300.0, 0.0),
            },
        ])
        .expect("a spine");
        let radii = [0.4; 8];
        let fan = FanOut {
            pins: (0..8)
                .map(|i| v(0.0, 0.0, 0.9 * (f64::from(i) - 3.5)))
                .collect(),
            stub: 8.0,
            length: Some(6.0),
        };
        for lay in [
            Lay::Parallel,
            Lay::Twisted { pitch: 26.0 },
            Lay::Twisted { pitch: 6.0 },
            Lay::Braided { pitch: 26.0 },
        ] {
            let laid = conductor_centerlines(
                &spine,
                &BundleRequest {
                    start: Some(&fan),
                    end: Some(&fan),
                    ..request(&radii, lay)
                },
            )
            .expect("laid");
            assert_eq!(laid.conductors.len(), 8);
            for (wire, pin) in laid.conductors.iter().zip(&fan.pins) {
                assert!(
                    wire.spans.len() <= MAX_CONDUCTOR_SPANS,
                    "{lay:?}: {} spans",
                    wire.spans.len()
                );
                // Still one smooth wire from its pin, no shorter than the way between the ends.
                Spine::new(&wire.spans).expect("no corner or break");
                let first = wire.spans.first().expect("spans").start();
                let end = wire.spans.last().expect("spans").end();
                assert!(first.dist(*pin) < 1e-6, "{first:?}");
                let pin = v(100.0, 300.0, 0.0) + *pin;
                assert!(end.dist(pin) < 1e-3, "{end:?} and {pin:?}");
                assert!(wire.length > spine.length() - 20.0);
            }
            if lay == (Lay::Twisted { pitch: 26.0 }) {
                let turns = spine.length() / 26.0;
                assert!(f64::from(laid.turns) > 0.9 * turns, "{}", laid.turns);
                assert!(laid.pitch.is_some_and(|p| (p - 26.0).abs() < 2.0));
            }
        }
    }

    #[test]
    fn a_fan_out_over_a_bending_spine_has_no_corner() {
        // A 19 mm branch: three 3.5 mm phase wires leave a trunk and close onto their pins while
        // the spine still bends and then runs straight into the connector.
        let v = Vec3::new;
        let (node, port) = (v(307.0, -174.0, 76.0), v(292.0, -170.0, 65.5));
        let exit = v(0.789_007_3, -0.263_002_4, 0.555_245_1);
        let tip = port + exit * 5.0;
        let leaving = v(-0.695_01, 0.097_108, -0.712_413);
        let spine = Spine::new(&[
            PathSpan::Bezier(
                SpaceBezier::cubic([node, node + leaving * 6.19, tip + exit * 4.59, tip])
                    .expect("a cubic"),
            ),
            PathSpan::Line { a: tip, b: port },
        ])
        .expect("a spine");
        let radius = 1.75;
        for row in [Vec3::Y, Vec3::Z] {
            for pitch in [2.54, 3.0, 4.0] {
                let cells = [-pitch, 0.0, pitch].map(|x| Vec2::new(x, 0.0));
                let fan = FanOut {
                    pins: pin_offsets(exit, row, &cells).expect("pins"),
                    stub: 5.0,
                    length: None,
                };
                let laid = conductor_centerlines(
                    &spine,
                    &BundleRequest {
                        bend_radius: 14.0,
                        end: Some(&fan),
                        ..request(&[radius; 3], Lay::Parallel)
                    },
                )
                .expect("laid");
                for wire in &laid.conductors {
                    Spine::new(&wire.spans).expect("no corner or break");
                    // A corner certifies as 0; the wire has to bend wider than it is thick.
                    assert!(
                        wire.bend.certified_radius > 1.3 * radius,
                        "{pitch}: {:?}",
                        wire.bend
                    );
                }
            }
        }
    }

    #[test]
    fn a_sheath_leaves_its_windows_open() {
        let spine = straight(100.0);
        let layout = SheathLayout {
            bare_ends: [10.0, 5.0],
            windows: &[[40.0, 60.0], [92.0, 94.5]],
            cuff: 4.0,
            least: 2.0,
        };
        let covers = sheath_spans(&spine, &layout).unwrap();
        let sleeves: Vec<(f64, f64)> = covers
            .iter()
            .filter(|c| c.part == SheathPart::Sleeve)
            .map(|c| (c.from, c.to))
            .collect();
        assert_eq!(sleeves, [(10.0, 40.0), (60.0, 92.0)]);
        assert_eq!(covers.len(), 6);
        assert!((sheathed_length(spine.length(), &layout).unwrap() - 62.0).abs() < 1e-9);
        for c in &covers {
            assert!((c.spans[0].start().x - c.from).abs() < 1e-9);
            assert!((c.spans.last().unwrap().end().x - c.to).abs() < 1e-9);
        }
        let wrong = SheathLayout {
            windows: &[[60.0, 40.0]],
            ..layout
        };
        assert!(sheath_spans(&spine, &wrong).is_err());
    }

    #[test]
    fn rows_run_level_unless_the_pad_says_otherwise() {
        let row = |exit, pad| pin_row(exit, pad).unwrap();
        assert_eq!(row(Vec3::Y, None), Vec3::X * -1.0);
        assert_eq!(row(Vec3::Z, None), Vec3::X);
        assert_eq!(row(Vec3::Y, Some(Vec3::X)), Vec3::Z);
        // A pad across the exit says nothing of the rows.
        assert_eq!(row(Vec3::Y, Some(Vec3::Y)), row(Vec3::Y, None));
        assert_eq!(pin_row(Vec3::ZERO, None), None);
    }
}
