//! The geometry of a wire bundle: conductors packed side by side in a round section
//! ([`pack_circle_offsets`]), the centreline each one takes along the bundle's spine
//! ([`conductor_centerlines`]) and the stretches a sleeve covers ([`sheath_spans`]).
//!
//! Lengths are in one unit (millimetres where an application says so) and angles in radians.
//! Nothing here knows of gauges or names: callers give radii and places.

use std::f64::consts::TAU;

use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};

use crate::bezier::{SpaceBezier, cubic_off_chord, split};
use crate::det;
use crate::frame::transport;
use crate::path::PathSpan;
use crate::vec_geom::{Vec2Geom as _, Vec3Geom as _};

/// The most conductors one bundle section may hold.
pub const MAX_CONDUCTORS: usize = 1024;

/// The most circles whose closest packing and seating are searched for: the work grows with the
/// fourth power of their number. More are packed in rings.
const MAX_SEARCHED: usize = 64;

/// The most places a spine is evaluated at.
const MAX_STATIONS: usize = 4096;

/// How many spans one conductor's centreline may have: under the 1000 a sweep takes, with room
/// for what a caller adds at its ends.
pub const MAX_CONDUCTOR_SPANS: usize = 960;

/// Steps across the stretch where conductors close from the places they start at to the
/// section, enough for its ease to be followed closely.
const FAN_STEPS: f64 = 12.0;

/// How much wider than the gap asks for a plait is made: two strands a little way along it from
/// each other pass closer than two at one place.
const PLAIT_ROOM: f64 = 1.02;

/// The most a plait's strands may turn (radians) over its `b` of length. Slanting strands pass
/// closer than their places across the spine, by about 0.56 of the square of this: 1.5% here,
/// which [`PLAIT_ROOM`] covers with room for the cubics that follow them.
const PLAIT_SLANT: f64 = 0.16;

/// How far two packed circles may come short of their gap: rounding of the solves.
const PACK_SLACK: f64 = 1e-7;

/// The turn between two spans, radians, above which a spine has a corner no bundle follows.
const MAX_KINK: f64 = 1e-3;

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
/// first, set against two placed ones where the section grows least). More than 64 are set in
/// rings about the largest. The places always keep the gap and the enclosing radius always holds
/// the circles; only its being smallest is not proven.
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
        return refuse("there are more circles than one section may hold (1024)");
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
    let candidates = if sorted.len() > MAX_SEARCHED {
        [nested_rings(&sorted, gap), None, None]
    } else {
        [
            ring_packing(&sorted, gap, false),
            ring_packing(&sorted, gap, true),
            greedy_packing(&sorted, gap),
        ]
    };
    let best = candidates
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

/// Rings about the largest circle, filled largest first: each ring is as far out as the one inside
/// it needs, and its circles are spread over the room it has left.
fn nested_rings(radii: &[f64], gap: f64) -> Option<Vec<Vec2>> {
    let (first, mut rest) = radii.split_first()?;
    let mut out = vec![Vec2::ZERO];
    let mut reach = *first;
    while let Some(largest) = rest.first() {
        let middle = reach + gap + largest;
        let turn = |a: f64, b: f64| 2.0 * det::asin(((a + b + gap) / (2.0 * middle)).min(1.0));
        let mut steps: Vec<f64> = Vec::new();
        let mut used = 0.0;
        for pair in rest.windows(2) {
            let [a, b] = pair else { break };
            // The next one fits if the ring still closes back to its first.
            if used + turn(*a, *b) + turn(*b, *largest) > TAU {
                break;
            }
            steps.push(turn(*a, *b));
            used += turn(*a, *b);
        }
        let count = steps.len() + 1;
        let closing = rest
            .get(count - 1)
            .map_or(0.0, |last| turn(*last, *largest));
        let spare = ((TAU - used - closing) / count as f64).max(0.0);
        let mut angle = 0.0;
        out.push(Vec2::from_angle(angle) * middle);
        for step in steps {
            angle += step + spare;
            out.push(Vec2::from_angle(angle) * middle);
        }
        reach = middle + largest;
        rest = rest.get(count..)?;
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
struct SpineStation {
    /// Its distance along the spine.
    s: f64,
    /// The point there.
    point: Vec3,
    /// The unit direction of travel.
    tangent: Vec3,
    /// A unit direction across the spine, carried by parallel transport from its start.
    normal: Vec3,
    /// `tangent × normal`.
    binormal: Vec3,
}

impl SpineStation {
    /// The point `offset` across the spine: its x along the normal, its y along the binormal.
    fn place(&self, offset: Vec2) -> Vec3 {
        self.point + self.across(offset)
    }

    fn across(&self, offset: Vec2) -> Vec3 {
        self.normal * offset.x + self.binormal * offset.y
    }

    /// The part of `v` across the spine, in the frame [`SpineStation::place`] reads.
    fn offset_of(&self, v: Vec3) -> Vec2 {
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

    /// Its spans, every one cut so that no two stations are more than `step` or an eighth of a
    /// radian apart, and the frames there. The frame starts square to the spine at an arbitrary
    /// turn and is carried along without twisting.
    ///
    /// # Errors
    ///
    /// A step that is not positive, a spine too long for it, or one that turns straight back.
    fn stations(&self, step: f64) -> Result<Vec<SpineStation>, HarnessError> {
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
        let refuse = |reason: &str| HarnessError::new("part of a spine", reason);
        if !(from.is_finite() && to.is_finite() && from < to) {
            return Err(refuse("its ends are not in order along the spine"));
        }
        let mut out = Vec::new();
        for (start, length, span) in &self.spans {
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
}

/// The greatest curvature over the steps between `stations`.
fn greatest_curvature(stations: &[SpineStation]) -> f64 {
    stations
        .windows(2)
        .map(|pair| {
            let [a, b] = pair else { return 0.0 };
            let turn = det::atan2(a.tangent.cross(b.tangent).len(), a.tangent.dot(b.tangent));
            turn / (b.s - a.s)
        })
        .fold(0.0, f64::max)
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

/// The radius of a circle about the spine that holds conductors laid as `lay`, `gap` apart, by
/// [`conductor_centerlines`], past the stretch where they leave the places they start at.
///
/// # Errors
///
/// What [`pack_circle_offsets`] refuses, or a braid no ring holds.
pub fn laid_bundle_radius(radii: &[f64], gap: f64, lay: Lay) -> Result<f64, HarnessError> {
    Section::new(radii, gap, lay).map(|(_, radius)| radius)
}

/// What [`conductor_centerlines`] lays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BundleRequest<'a> {
    /// Each conductor's outer radius.
    pub radii: &'a [f64],
    /// The least gap between two conductors in the section.
    pub gap: f64,
    /// How they lie.
    pub lay: Lay,
    /// The bend radius the lay and the moves from the starting places should keep.
    pub bend_radius: f64,
    /// Where each conductor starts, measured from the spine's start, in the order of their radii:
    /// the places a trunk's conductors pass the split a branch leaves at. Each closes smoothly to
    /// its place in the section. `None` starts a conductor in the section, and an empty list all
    /// of them.
    pub start: &'a [Option<Vec3>],
}

/// A bundle's conductors laid along its spine.
#[derive(Clone, Debug, PartialEq)]
pub struct LaidBundle {
    /// Each conductor's centreline, in the order of their radii.
    pub conductors: Vec<Vec<PathSpan>>,
    /// The whole turns the lay makes: fewer than asked for where the bend radius needs it, and 0
    /// where they lie parallel or no whole turn fits.
    pub turns: u32,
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
            // Two strands a third of a turn apart are at least √3·b from each other all along,
            // measured across the spine.
            let b = PLAIT_ROOM * apart / det::sqrt(3.0);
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

    /// The fastest lay (radians of it per length) round a spine bending by `curvature` whose
    /// strands keep their gap from each other's places further along, not only from those
    /// straight across. Strands woven on a ring cross at their full gap however they slant.
    fn fastest_lay(&self, curvature: f64) -> f64 {
        match self {
            Section::Rigid(_) | Section::Woven { .. } => f64::INFINITY,
            // The inside of a bend, as far in as the plait reaches, is that much shorter.
            Section::Plait { b } => PLAIT_SLANT * (1.0 - curvature * 2.0 * b).max(0.0) / b,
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

/// Which strand place each conductor takes, and the turn of the whole section, for conductors
/// that start at places of their own.
struct Seating<'a> {
    section: &'a Section,
    radii: &'a [f64],
    gap: f64,
    /// Where each starts across the spine; `None` in its place in the section.
    starts: &'a [Option<Vec2>],
}

impl Seating<'_> {
    fn place(&self, strand: usize, turn: f64) -> Vec2 {
        turned(self.section.place(strand, 0.0), turn)
    }

    fn start(&self, conductor: usize) -> Option<Vec2> {
        self.starts.get(conductor).copied().flatten()
    }

    /// What two conductors running closer than their gap on the way in costs: they move on
    /// straight lines at one rate, so the way from one to the other does too.
    fn meeting(&self, places: &[Vec2], i: usize, j: usize) -> f64 {
        let (Some(si), Some(sj), Some(ri), Some(rj)) = (
            places.get(i),
            places.get(j),
            self.radii.get(i),
            self.radii.get(j),
        ) else {
            return 0.0;
        };
        let (pi, pj) = (self.start(i).unwrap_or(*si), self.start(j).unwrap_or(*sj));
        let near = crate::polyline::point_segment_distance(Vec2::ZERO, pj - pi, *sj - *si);
        let short = (ri + rj + self.gap - near).max(0.0);
        100.0 * short * short
    }

    /// The cost of conductor `i`'s own way and of its meetings with the others from `from` on.
    fn cost_of(&self, places: &[Vec2], i: usize, from: usize) -> f64 {
        let own = match (self.start(i), places.get(i)) {
            (Some(p), Some(s)) => (p - *s).len2(),
            _ => 0.0,
        };
        let meetings = (from..places.len()).filter(|j| *j != i);
        own + meetings.map(|j| self.meeting(places, i, j)).sum::<f64>()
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

    /// Each conductor given the nearest free place to where it starts.
    fn nearest(&self, turn: f64) -> Vec<usize> {
        let count = self.radii.len();
        let mut free: Vec<bool> = vec![true; self.section.places()];
        let mut strands = vec![0; count];
        // Those that start farthest out choose first.
        let far = |i: usize| self.start(i).map_or(-1.0, crate::vec_geom::Vec2Geom::len2);
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by(|a, b| far(*b).total_cmp(&far(*a)).then(a.cmp(b)));
        for i in order {
            let pick = free
                .iter()
                .enumerate()
                .filter(|(j, free)| **free && self.may_take(i, *j))
                .map(|(j, _)| {
                    let way = self.start(i).map(|p| (p - self.place(j, turn)).len2());
                    (way.unwrap_or(0.0), j)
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

    /// The places and turn that let the conductors close to the section with the least travel
    /// and no meetings, as far as swaps of two find.
    fn seat(&self) -> (Vec<usize>, f64) {
        let count = self.radii.len();
        if self.starts.iter().all(Option::is_none) {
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
        if count > MAX_SEARCHED {
            return (strands, turn);
        }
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

/// A bundle laid out along its spine, before its conductors are drawn.
struct Layout {
    section: Section,
    stations: Vec<SpineStation>,
    length: f64,
    /// The strand place each conductor takes, and the turn of the whole section.
    strands: Vec<usize>,
    turn: f64,
    /// Where each conductor starts: across the spine in its first frame (x and y) and along it
    /// (z).
    starts: Vec<Option<Vec3>>,
    /// Where the conductors have closed to the section and the lay starts.
    from: f64,
    turns: u32,
    /// How far the lay runs, radians per unit of [`eased_travel`].
    rate: f64,
    fade: f64,
}

impl Layout {
    fn new(spine: &Spine, request: &BundleRequest<'_>) -> Result<Layout, HarnessError> {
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
        let (section, _) = Section::new(request.radii, request.gap, request.lay)?;
        let length = spine.length();
        let coarse = spine.stations((length / 64.0).max(1.0))?;
        let first = coarse
            .first()
            .ok_or_else(|| refuse("the spine has no start"))?;
        if !request.start.is_empty() && request.start.len() != count {
            return Err(refuse("there is not one starting place per conductor"));
        }
        if request.start.iter().flatten().any(|p| !p.is_finite()) {
            return Err(refuse("a starting place is not finite"));
        }
        // The first frame does not depend on the steps, so these hold for the stations below.
        let starts: Vec<Option<Vec3>> = request
            .start
            .iter()
            .map(|p| {
                p.map(|p| {
                    let across = first.offset_of(p);
                    Vec3::new(across.x, across.y, p.dot(first.tangent))
                })
            })
            .collect();
        let across: Vec<Option<Vec2>> = starts
            .iter()
            .map(|p| p.map(|p| Vec2::new(p.x, p.y)))
            .collect();
        let seating = Seating {
            section: &section,
            radii: request.radii,
            gap: request.gap,
            starts: &across,
        };
        let (strands, turn) = seating.seat();

        // The bend left for the conductors' own moves once the spine has taken its share; at
        // least a third where they close to the section, so a spine at its limit does not make
        // that endless.
        let curvature = greatest_curvature(&coarse);
        let budget = 1.0 / request.bend_radius - curvature;
        let closing_budget = budget.max(0.35 / request.bend_radius);
        let from = if across.iter().all(Option::is_none) {
            0.0
        } else {
            let moves: Vec<(f64, f64)> = starts
                .iter()
                .zip(&strands)
                .filter_map(|(p, strand)| {
                    let p = p.as_ref()?;
                    let sideways = Vec2::new(p.x, p.y).dist(seating.place(*strand, turn));
                    Some((sideways, p.z))
                })
                .collect();
            let widest = request.radii.iter().copied().fold(0.0, f64::max);
            closing_length(&moves, closing_budget, 2.0 * widest, 0.9 * length).ok_or_else(|| {
                refuse(
                    "it is too short for its conductors to come in from where they start without \
                     bending tighter than they may",
                )
            })?
        };

        // Fine enough for a turn, a weave and the closing to be followed closely.
        let weave = if let Section::Woven { carriers, .. } = section {
            0.5 * carriers as f64
        } else {
            2.0
        };
        // The steps left for the lay once the spine's own turns, the closing and the place where
        // the step changes have theirs.
        let spare = MAX_CONDUCTOR_SPANS as f64 - spine.least_steps() - FAN_STEPS - 4.0;
        if spare < 64.0 {
            return Err(refuse(
                "the spine has too many spans or turns for one conductor",
            ));
        }
        let fade = (0.25 * (length - from)).min(24.0);
        let travel = length - from - fade;
        let turns = match request.lay {
            Lay::Twisted { pitch } | Lay::Braided { pitch } if count > 1 => {
                // At least half as fine as a short lay.
                let most = (0.9 * spare * travel / (length * 6.0 * weave)).floor();
                whole_turns(travel, pitch, strand_rate(budget, curvature, &section))
                    .min(most.clamp(0.0, 1e6) as u32)
            }
            _ => 0,
        };
        let pitch = (turns > 0).then(|| travel / f64::from(turns));
        let longest = 8.0_f64.max(length / 1024.0);
        let lay = pitch.map_or(longest, |p| longest.min(p / (12.0 * weave)));
        let closing = |lay: f64| {
            if from > 0.0 {
                lay.min(from / FAN_STEPS)
            } else {
                lay
            }
        };
        let step = closing(lay);
        let stations = if spine.least_steps() + length / step <= MAX_CONDUCTOR_SPANS as f64 {
            spine.stations(step)?
        } else {
            // Fine steps only where the closing needs them, and the rest shared over what is
            // left.
            let lay = lay.max(length / (0.9 * spare));
            spine.zoned_stations(&[(from, closing(lay)), (length, lay)])?
        };
        Ok(Layout {
            section,
            stations,
            length,
            strands,
            turn,
            starts,
            from,
            turns,
            rate: pitch.map_or(0.0, |p| TAU / p),
            fade,
        })
    }

    /// Where a conductor is off the spine at `s`: across it in the frame there (x and y) and
    /// along it (z).
    fn offset(&self, conductor: usize, s: f64) -> Vec3 {
        let angle = if self.rate == 0.0 {
            0.0
        } else {
            self.rate * eased_travel(s - self.from, self.length - self.from, self.fade)
        };
        let strand = self.strands.get(conductor).copied().unwrap_or(conductor);
        let slot = turned(self.section.place(strand, angle), self.turn);
        let slot = Vec3::new(slot.x, slot.y, 0.0);
        match self.starts.get(conductor).copied().flatten() {
            Some(start) if s < self.from => slot + (start - slot) * (1.0 - ease(s / self.from)),
            _ => slot,
        }
    }

    /// How fast that changes along the spine.
    fn slope(&self, conductor: usize, s: f64) -> Vec3 {
        const STEP: f64 = 1e-3;
        let (a, b) = ((s - STEP).max(0.0), (s + STEP).min(self.length));
        (self.offset(conductor, b) - self.offset(conductor, a)) * (1.0 / (b - a))
    }

    /// The cubics a conductor takes between `stations`, which are some of the layout's own.
    fn cubics(&self, conductor: usize, stations: &[SpineStation]) -> Vec<[Vec3; 4]> {
        conductor_cubics(stations, |s| {
            (self.offset(conductor, s), self.slope(conductor, s))
        })
    }

    /// Where each conductor is `at` a distance along the spine.
    fn places(&self, at: f64) -> Option<Vec<Vec3>> {
        if !at.is_finite() {
            return None;
        }
        // The step the distance falls in, with the steps either side that set its ends'
        // directions.
        let last = self.stations.len().checked_sub(2)?;
        let after = self.stations.partition_point(|f| f.s <= at);
        let step = after.saturating_sub(1).min(last);
        let first = step.saturating_sub(1);
        let near = self
            .stations
            .get(first..(step + 3).min(self.stations.len()))?;
        let (a, b) = (self.stations.get(step)?, self.stations.get(step + 1)?);
        let t = ((at - a.s) / (b.s - a.s)).clamp(0.0, 1.0);
        (0..self.strands.len())
            .map(|i| SpaceBezier::cubic(*self.cubics(i, near).get(step - first)?)?.point(t))
            .collect()
    }
}

/// The centreline of every conductor of a bundle along its `spine`.
///
/// Each keeps its own place across the spine in a frame that does not twist, so parallel
/// conductors make only the turns the spine makes. A lay runs in whole turns, starting and
/// stopping smoothly, with its pitch lengthened until the strands' own bend and the spine's
/// together keep the bend radius and the strands of a plait keep their gap. Conductors that start at places of their own close smoothly to
/// the section, in the places in it they reach with the least travel and, where it can be done,
/// without crossing.
///
/// No conductor has more than [`MAX_CONDUCTOR_SPANS`] spans: a long lay is followed with longer
/// steps, and one with more turns than those can follow gets a longer pitch.
///
/// # Errors
///
/// Radii or a gap [`pack_circle_offsets`] refuses, a bend radius or pitch that is not positive,
/// starting places that are not one per conductor, a spine too short for the conductors to come
/// in from those places within the bend radius, or one with too many spans or turns of its own.
pub fn conductor_centerlines(
    spine: &Spine,
    request: &BundleRequest<'_>,
) -> Result<LaidBundle, HarnessError> {
    let layout = Layout::new(spine, request)?;
    let conductors = (0..request.radii.len()).map(|i| {
        joined_spans(&layout.cubics(i, &layout.stations))
            .ok_or_else(|| HarnessError::new("lay a bundle", "a conductor does not evaluate"))
    });
    Ok(LaidBundle {
        conductors: conductors.collect::<Result<_, _>>()?,
        turns: layout.turns,
    })
}

/// Where the conductors [`conductor_centerlines`] lays are `at` a distance along the `spine`, in
/// the order of their radii: on their centrelines, so a branch laid from there
/// ([`BundleRequest::start`]) goes on where its trunk's conductors pass.
///
/// # Errors
///
/// As [`conductor_centerlines`], or a distance that is not finite.
pub fn conductor_places(
    spine: &Spine,
    request: &BundleRequest<'_>,
    at: f64,
) -> Result<Vec<Vec3>, HarnessError> {
    Layout::new(spine, request)?
        .places(at)
        .ok_or_else(|| HarnessError::new("lay a bundle", "no conductor passes there"))
}

/// How far from the `spine` the conductors [`conductor_centerlines`] lays reach between `from` and
/// `to` along it while they come in from places of their own ([`BundleRequest::start`]), their
/// radii included; 0 where none is still on its way. What encloses them there is at least this
/// thick, where that is more than [`laid_bundle_radius`].
///
/// # Errors
///
/// As [`conductor_centerlines`].
pub fn starting_reach(
    spine: &Spine,
    request: &BundleRequest<'_>,
    from: f64,
    to: f64,
) -> Result<f64, HarnessError> {
    const STEPS: u32 = 128;
    if request.start.iter().all(Option::is_none) {
        return Ok(0.0);
    }
    let layout = Layout::new(spine, request)?;
    let step = layout.from / f64::from(STEPS);
    let mut reach: f64 = 0.0;
    for (conductor, (radius, start)) in request.radii.iter().zip(&layout.starts).enumerate() {
        if start.is_none() {
            continue;
        }
        // A conductor moves straight across, so between two places it is no further out than at
        // one of them; the next place past either end is counted for that.
        let margin = radius + 2.0 * step;
        for i in 0..=STEPS {
            let s = step * f64::from(i);
            let off = layout.offset(conductor, s);
            if (from - margin..=to + margin).contains(&(s + off.z)) {
                reach = reach.max(Vec2::new(off.x, off.y).len() + radius);
            }
        }
    }
    Ok(reach)
}

/// How far along the spine the conductors take to come in from where they start to the section:
/// at least `least`, and as far as it takes for none to bend more than `budget`. `moves` are how
/// far each goes across the spine, and how far along it from the spine's start it starts. `None`
/// where that is more than `room`.
fn closing_length(moves: &[(f64, f64)], budget: f64, least: f64, room: f64) -> Option<f64> {
    let along = moves.iter().map(|(_, z)| z.abs()).fold(0.0, f64::max);
    // The ease runs at most 1.875 times as fast as its mean, so over this a conductor never turns
    // back along the spine.
    if 2.5 * along > room {
        return None;
    }
    let sideways = moves.iter().map(|(d, _)| *d).fold(0.0, f64::max);
    // The cubics that follow the ease bend a little more than it does.
    let budget = 0.95 * budget;
    let level = det::sqrt(5.78 * sideways / budget);
    let mut from = level.max(least).max(4.0 * along).min(room);
    // One that starts ahead of or behind the spine's start covers less or more of the spine than
    // the others, and bends tighter where it covers less.
    while closing_bend(moves, from) > budget {
        if from >= room {
            return None;
        }
        from = (1.05 * from).min(room);
    }
    Some(from)
}

/// The greatest curvature of conductors making `moves` ([`closing_length`]) over `from` of a
/// straight spine.
fn closing_bend(moves: &[(f64, f64)], from: f64) -> f64 {
    const STEPS: u32 = 64;
    let steps = (0..=STEPS).map(|i| f64::from(i) / f64::from(STEPS));
    steps
        .flat_map(|x| {
            // The ease's slope and bend at x.
            let y = x * (1.0 - x);
            let (slope, bend) = (
                30.0 * y * y / from,
                60.0 * y * (1.0 - 2.0 * x) / (from * from),
            );
            moves.iter().map(move |(sideways, along)| {
                let speed = Vec2::new(1.0 - along * slope, sideways * slope).len();
                (sideways * bend).abs() / (speed * speed * speed)
            })
        })
        .fold(0.0, f64::max)
}

/// The fastest lay (radians of it per length) whose strands keep to the bend `budget` and clear
/// of each other, round a spine that bends by `curvature`.
fn strand_rate(budget: f64, curvature: f64, section: &Section) -> f64 {
    // Hermite pieces and the ramps' own bend take a little more than the steady lay.
    let bend = det::sqrt(0.9 * budget.max(0.0) / section.bend_factor().max(1e-12));
    bend.min(section.fastest_lay(curvature))
}

/// The whole turns of a lay over `travel`: as near the pitch asked for as turning by at most
/// `rate` lets it.
fn whole_turns(travel: f64, pitch: f64, rate: f64) -> u32 {
    if rate <= 0.0 || travel <= 0.0 {
        return 0;
    }
    let least = TAU / rate;
    let asked = (travel / pitch).round().max(1.0);
    asked.min((travel / least).floor()).clamp(0.0, 1e6) as u32
}

/// The cubics through a conductor's places at the stations. The two that meet at a station leave
/// and arrive there at one speed, so a conductor moving across a spine whose bend changes has no
/// corner.
fn conductor_cubics(stations: &[SpineStation], at: impl Fn(f64) -> (Vec3, Vec3)) -> Vec<[Vec3; 4]> {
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
            // moves a point off the spine only along the spine, and one ahead of it across.
            let bend = Vec2::new(turn.dot(f.normal), turn.dot(f.binormal));
            let (offset, slope) = at(f.s);
            let across = Vec2::new(offset.x, offset.y);
            let sideways = Vec2::new(slope.x, slope.y) + bend * offset.z;
            let speed = f.tangent * (1.0 + slope.z - bend.dot(across)) + f.across(sideways);
            (f.place(across) + f.tangent * offset.z, speed)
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
fn sheath_sleeves(length: f64, layout: &SheathLayout<'_>) -> Result<Vec<(f64, f64)>, HarnessError> {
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

/// A disc of radius `outer`, or with `inner` the ring between the two, each circle in `arcs` equal
/// arcs starting `phase` radians round.
#[must_use]
pub fn round_section(inner: Option<f64>, outer: f64, arcs: u32, phase: f64) -> Region2 {
    let circle = |radius: f64, full: f64| {
        let sweep = full / f64::from(arcs);
        Loop2 {
            segs: (0..arcs)
                .map(|i| Seg2::Arc {
                    center: Vec2::ZERO,
                    radius,
                    start: phase + f64::from(i) * sweep,
                    sweep,
                })
                .collect(),
        }
    };
    Region2 {
        outer: circle(outer, TAU),
        holes: inner.map(|r| circle(r, -TAU)).into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Region2Geom as _;
    use std::f64::consts::FRAC_PI_2;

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
            start: &[],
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

    /// The least gap between two conductors, from their places near each other along the spine.
    fn least_gap(spine: &Spine, request: &BundleRequest<'_>) -> f64 {
        let layout = Layout::new(spine, request).unwrap();
        let mut least = f64::INFINITY;
        for k in 0..=400 {
            let places = layout
                .places(spine.length() * f64::from(k) / 400.0)
                .unwrap();
            for (i, (p, r)) in places.iter().zip(request.radii).enumerate() {
                for (q, s) in places.iter().zip(request.radii).skip(i + 1) {
                    least = least.min(p.dist(*q) - r - s);
                }
            }
        }
        least
    }

    fn length_of(spans: &[PathSpan]) -> f64 {
        spans.iter().map(|s| s.length().unwrap()).sum()
    }

    #[test]
    fn a_bundles_radius_holds_its_conductors() {
        let spine = straight(400.0);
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
                let radius = laid_bundle_radius(&radii, 0.08, lay).unwrap();
                let layout = Layout::new(&spine, &request).unwrap();
                for k in 0..200 {
                    for p in layout.places(2.0 * f64::from(k)).unwrap() {
                        let out = Vec2::new(p.y, p.z).len() + 1.0;
                        assert!(out <= radius + 1e-3, "{lay:?} {count}: {out} > {radius}");
                    }
                }
            }
        }
    }

    #[test]
    fn small_bundles_are_as_small_as_can_be() {
        let near = |radii: &[f64], want: f64| {
            let od = 2.0 * pack_circle_offsets(radii, 0.0).unwrap().enclosing_radius;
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
    fn a_bundle_of_many_circles_is_packed_in_rings() {
        let many: Vec<f64> = (0..300).map(|i| 0.5 + f64::from(i % 7) * 0.2).collect();
        let packed = check_packed(&many, 0.05);
        let area: f64 = many.iter().map(|r| r * r).sum();
        assert!(area > 0.6 * packed.enclosing_radius * packed.enclosing_radius);
        check_packed(&[1.0; MAX_CONDUCTORS], 0.08);
        check_packed(&[1.0; MAX_SEARCHED + 1], 0.0);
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
        let parallel = request(&radii, Lay::Parallel);
        let spine = straight(200.0);
        let laid = conductor_centerlines(&spine, &parallel).unwrap();
        for c in &laid.conductors {
            assert_eq!(c.len(), 1);
            assert!((length_of(c) - 200.0).abs() < 1e-9);
        }
        assert!(least_gap(&spine, &parallel).abs() < 1e-6);
        // Round a quarter turn a conductor `y` nearer its centre is y·π/2 shorter.
        let spine = Spine::new(&[quarter(40.0)]).unwrap();
        let laid = conductor_centerlines(&spine, &parallel).unwrap();
        for c in &laid.conductors {
            let inwards = c[0].start().y;
            assert!((length_of(c) - (40.0 - inwards) * FRAC_PI_2).abs() < 1e-3);
        }
        assert!(least_gap(&spine, &parallel) > -0.02);
    }

    #[test]
    fn a_twist_makes_whole_turns() {
        let radii = [1.0; 2];
        let twist = request(&radii, Lay::Twisted { pitch: 26.0 });
        let laid = conductor_centerlines(&straight(300.0), &twist).unwrap();
        assert!(laid.turns > 5);
        assert!(least_gap(&straight(300.0), &twist) > -0.05);
        for c in &laid.conductors {
            assert!(length_of(c) > 300.0);
            // It ends where it began in the section, whole turns on.
            let (a, b) = (c[0].start(), c.last().unwrap().end());
            assert!((b - a).dist(Vec3::X * 300.0) < 1e-6);
        }
        let short = conductor_centerlines(&straight(15.0), &twist).unwrap();
        assert_eq!(short.turns, 0);
        // A spine already at the bend radius leaves no bend for a lay.
        let tight = Spine::new(&[quarter(10.0)]).unwrap();
        assert_eq!(conductor_centerlines(&tight, &twist).unwrap().turns, 0);
    }

    #[test]
    fn braided_strands_pass_without_meeting() {
        for count in [3, 4, 5, 8] {
            let radii = vec![0.8; count];
            let braid = request(&radii, Lay::Braided { pitch: 60.0 });
            let spine = straight(400.0);
            let laid = conductor_centerlines(&spine, &braid).unwrap();
            assert!(laid.turns > 0, "{count}");
            let gap = least_gap(&spine, &braid);
            assert!(gap > -0.05, "{count}: {gap}");
        }
    }

    /// How near two centrelines come to each other, wherever along them, each drawn within a
    /// thousandth of a millimetre.
    fn least_between(a: &[PathSpan], b: &[PathSpan]) -> f64 {
        let drawn = |spans: &[PathSpan]| -> Vec<Vec3> {
            spans
                .iter()
                .flat_map(|s| s.points_after_start(1e-3))
                .collect()
        };
        let (a, b) = (drawn(a), drawn(b));
        let mut least = f64::INFINITY;
        for (i, p) in a.iter().enumerate() {
            // Both run along one spine at nearly one rate.
            let near = i * b.len() / a.len();
            let (from, to) = (near.saturating_sub(100), (near + 100).min(b.len()));
            for w in b.get(from..to).unwrap_or_default().windows(2) {
                least = least.min(p.dist_to_segment(w[0], w[1]));
            }
        }
        least
    }

    #[test]
    fn braided_strands_keep_their_gap_from_each_other_further_along() {
        let arc = |angle| PathSpan::Arc {
            a: Vec3::ZERO,
            center: Vec3::Y * 400.0,
            axis: Vec3::Z,
            angle,
        };
        let bent = Spine::new(&[arc(4.0)]).unwrap();
        // Thick strands at the shortest pitch their bend allows slant the most; the first is the
        // one a plait sized only across its spine laid 19.85 mm apart.
        for (count, radius, bend_radius, spine) in [
            (3, 10.0, 80.0, straight(4000.0)),
            (3, 10.0, 25.0, straight(600.0)),
            (3, 10.0, 80.0, bent),
            (4, 10.0, 25.0, straight(600.0)),
            (5, 10.0, 25.0, straight(600.0)),
            (8, 10.0, 25.0, straight(600.0)),
        ] {
            let radii = vec![radius; count];
            let braid = BundleRequest {
                gap: 0.08,
                bend_radius,
                ..request(&radii, Lay::Braided { pitch: 54.0 })
            };
            let laid = conductor_centerlines(&spine, &braid).unwrap();
            assert!(laid.turns > 0, "{count} at {bend_radius}");
            for (i, a) in laid.conductors.iter().enumerate() {
                for b in laid.conductors.iter().skip(i + 1) {
                    let apart = least_between(a, b);
                    assert!(
                        apart > 2.0 * radius + 0.08 - 3e-3,
                        "{count} at {bend_radius}: {apart}"
                    );
                }
            }
        }
    }

    /// The bend radius of a centreline at its tightest, from its direction every half millimetre.
    fn least_bend(spans: &[PathSpan]) -> f64 {
        let stations = Spine::new(spans).unwrap().stations(0.5).unwrap();
        1.0 / greatest_curvature(&stations)
    }

    #[test]
    fn a_branch_starts_where_its_trunks_conductors_pass() {
        let trunk = Spine::new(&[
            PathSpan::Line {
                a: Vec3::X * -100.0,
                b: Vec3::ZERO,
            },
            quarter(60.0),
        ])
        .unwrap();
        let radii = [1.0, 0.6, 1.0, 0.6];
        for lay in [
            Lay::Parallel,
            Lay::Twisted { pitch: 40.0 },
            Lay::Braided { pitch: 60.0 },
        ] {
            let whole = BundleRequest {
                gap: 0.08,
                ..request(&radii, lay)
            };
            let laid = conductor_centerlines(&trunk, &whole).unwrap();
            let split = trunk.part(0.0, 120.0).unwrap().last().unwrap().end();
            let passes = conductor_places(&trunk, &whole, 120.0).unwrap();
            for (conductor, p) in laid.conductors.iter().zip(&passes) {
                // On the centreline the trunk's conductor was given.
                let near = Spine::new(conductor)
                    .unwrap()
                    .stations(1.0)
                    .unwrap()
                    .windows(2)
                    .map(|w| p.dist_to_segment(w[0].point, w[1].point))
                    .fold(f64::INFINITY, f64::min);
                assert!(near < 0.03, "{lay:?}: {near}");
            }
            // The branch takes the trunk's first and last conductor and adds one of its own, square to
            // the trunk and bending as it goes.
            let out = Vec3::Z;
            let branch = Spine::new(&[
                PathSpan::Line {
                    a: split,
                    b: split + out * 30.0,
                },
                PathSpan::Arc {
                    a: split + out * 30.0,
                    center: split + out * 30.0 + Vec3::Y * 40.0,
                    axis: Vec3::X * -1.0,
                    angle: 1.0,
                },
            ])
            .unwrap();
            let start = [Some(passes[0] - split), None, Some(passes[3] - split)];
            let laid = conductor_centerlines(
                &branch,
                &BundleRequest {
                    start: &start,
                    ..request(&[1.0, 0.8, 0.6], Lay::Parallel)
                },
            )
            .unwrap();
            for (i, want) in [(0, passes[0]), (2, passes[3])] {
                let begins = laid.conductors[i][0].start();
                assert!(begins.dist(want) < 1e-9, "{lay:?}: {begins:?} {want:?}");
            }
            for conductor in &laid.conductors {
                let (leaves, _) = conductor[0].tangents().unwrap();
                assert!(leaves.dot(out) > 1.0 - 1e-6, "{lay:?}: {leaves:?}");
                assert!(least_bend(conductor) > 3.0, "{lay:?}");
            }
        }
    }

    #[test]
    fn a_branch_too_short_to_close_along_itself_is_refused() {
        let radii = [0.5; 2];
        let start = [
            Some(Vec3::new(4.0, 1.0, 0.0)),
            Some(Vec3::new(-4.0, 1.0, 0.0)),
        ];
        let short = BundleRequest {
            start: &start,
            ..request(&radii, Lay::Parallel)
        };
        assert!(conductor_centerlines(&straight(10.0), &short).is_err());
        // With room for it, each starts where it was asked to.
        let laid = conductor_centerlines(&straight(60.0), &short).unwrap();
        for (c, start) in laid.conductors.iter().zip(&start) {
            assert!(start.is_some_and(|p| c[0].start().dist(p) < 1e-9));
            Spine::new(c).expect("no corner or break");
            assert!(least_bend(c) > 10.0 - 1e-2, "{}", least_bend(c));
        }
        for start in [&start[..1], &[None, Some(Vec3::X * f64::NAN)]] {
            let wrong = BundleRequest { start, ..short };
            assert!(conductor_centerlines(&straight(60.0), &wrong).is_err());
        }
        assert!(conductor_places(&straight(60.0), &short, f64::NAN).is_err());
    }

    #[test]
    fn a_conductor_closes_within_its_bend_radius_or_not_at_all() {
        // 10 mm to go across: over 9 mm of spine it would bend to a radius near 2 mm.
        let start = [Some(Vec3::Y * 10.0)];
        let one = BundleRequest {
            bend_radius: 8.0,
            start: &start,
            ..request(&[1.0], Lay::Parallel)
        };
        assert!(conductor_centerlines(&straight(10.0), &one).is_err());
        let fits = (11..60)
            .filter_map(|length| conductor_centerlines(&straight(f64::from(length)), &one).ok())
            .collect::<Vec<_>>();
        assert!(fits.len() > 30, "{}", fits.len());
        for laid in &fits {
            let c = &laid.conductors[0];
            assert!(c[0].start().dist(Vec3::Y * 10.0) < 1e-9);
            assert!(least_bend(c) > 8.0 - 1e-2, "{}", least_bend(c));
        }
    }

    #[test]
    fn conductors_on_their_way_in_reach_past_the_section() {
        // One wire of a pair goes on alone: it starts 1.04 off the spine.
        let start = [Some(Vec3::Y * 1.04)];
        let one = BundleRequest {
            start: &start,
            ..request(&[1.0], Lay::Parallel)
        };
        let spine = straight(100.0);
        let reach = |from, to| starting_reach(&spine, &one, from, to).unwrap();
        assert!((reach(0.0, 100.0) - 2.04).abs() < 1e-9);
        let (near, further) = (reach(8.0, 100.0), reach(50.0, 100.0));
        assert!(near < 2.04 && near > 1.0, "{near}");
        assert_eq!(further, 0.0);
        let packed = BundleRequest { start: &[], ..one };
        assert_eq!(starting_reach(&spine, &packed, 0.0, 100.0).unwrap(), 0.0);
    }

    #[test]
    fn a_long_bundle_keeps_its_conductors_under_the_span_cap() {
        // Eight wires at a 26 mm lay down a bundle over a metre long, round two bends, closing
        // from a row in a short way: followed as finely as a short one it would be thousands of
        // spans.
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
        let row: Vec<Option<Vec3>> = (0..8)
            .map(|i| Some(v(0.0, 0.0, 0.9 * (f64::from(i) - 3.5))))
            .collect();
        for lay in [
            Lay::Parallel,
            Lay::Twisted { pitch: 26.0 },
            Lay::Twisted { pitch: 6.0 },
            Lay::Braided { pitch: 26.0 },
        ] {
            let request = BundleRequest {
                start: &row,
                ..request(&radii, lay)
            };
            let laid = conductor_centerlines(&spine, &request).expect("laid");
            assert_eq!(laid.conductors.len(), 8);
            for (wire, start) in laid.conductors.iter().zip(&row) {
                assert!(
                    wire.len() <= MAX_CONDUCTOR_SPANS,
                    "{lay:?}: {} spans",
                    wire.len()
                );
                // Still one smooth wire from its place, no shorter than the way between the ends.
                let first = wire[0].start();
                let wire = Spine::new(wire).expect("no corner or break");
                assert!(start.is_some_and(|p| first.dist(p) < 1e-6), "{first:?}");
                assert!(wire.length() > spine.length() - 20.0);
            }
            if lay == (Lay::Twisted { pitch: 26.0 }) {
                let turns = spine.length() / 26.0;
                assert!(f64::from(laid.turns) > 0.9 * turns, "{}", laid.turns);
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
    fn a_ring_is_as_wide_in_any_number_of_arcs() {
        for (arcs, phase) in [(2, 0.0), (8, 0.4)] {
            let ring = round_section(Some(1.0), 2.0, arcs, phase);
            assert_eq!(ring.outer.segs.len(), arcs as usize);
            assert!(
                (ring.area() - 3.0 * 0.5 * TAU).abs() < 1e-9,
                "{}",
                ring.area()
            );
        }
        assert!(round_section(None, 2.0, 2, 0.0).holes.is_empty());
    }
}
