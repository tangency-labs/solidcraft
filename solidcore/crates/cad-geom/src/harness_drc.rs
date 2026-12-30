//! Distances and angles a wire-harness check is made from: how near two routed bundles come, how
//! far they run side by side, whether one enters or leaves a box, and how a lug's wire lies on its
//! pad. Callers hold the limits and say what each finding means.
//!
//! A [`Tube`] stands for its curve by chords and keeps how far the curve may leave them, and every
//! gap here is less that much: a gap reported is never more than the real one.

use cad_values::Vec3;

use crate::Aabb3;
use crate::det;
use crate::harness_bundle::HarnessError;
use crate::path::PathSpan;
use crate::vec_geom::Vec3Geom as _;

/// The most chords one tube is made of.
const MAX_CHORDS: usize = 65_536;

/// The nearest points of two segments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SegmentsNearest {
    /// How far apart they are.
    pub distance: f64,
    /// The one on the first segment.
    pub on_first: Vec3,
    /// The one on the second.
    pub on_second: Vec3,
    /// How far along the first segment, 0…1.
    pub first_fraction: f64,
    /// How far along the second.
    pub second_fraction: f64,
}

/// The nearest points of the segments `p1`–`q1` and `p2`–`q2`; either may be a single point.
///
/// The least of a convex function on a square: the lines' own nearest points where both lie on
/// the segments, and otherwise the nearest of an end of one to the other.
#[must_use]
pub fn segment_segment_nearest(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> SegmentsNearest {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e) = (d1.len2(), d2.len2());
    let (b, c, f) = (d1.dot(d2), d1.dot(r), d2.dot(r));
    let at = |s: f64, t: f64| {
        let (on_first, on_second) = (p1 + d1 * s, p2 + d2 * t);
        SegmentsNearest {
            distance: on_first.dist(on_second),
            on_first,
            on_second,
            first_fraction: s,
            second_fraction: t,
        }
    };
    // The nearest place on a segment for a place on the other.
    let first_for = |t: f64| {
        if a > 0.0 {
            ((b * t - c) / a).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let second_for = |s: f64| {
        if e > 0.0 {
            ((b * s + f) / e).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let mut best = at(0.0, second_for(0.0));
    let mut offer = |s: f64, t: f64| {
        let other = at(s, t);
        if other.distance < best.distance {
            best = other;
        }
    };
    offer(1.0, second_for(1.0));
    offer(first_for(0.0), 0.0);
    offer(first_for(1.0), 1.0);
    let spread = a * e - b * b;
    if spread > 1e-12 * a * e {
        let s = (b * f - c * e) / spread;
        if (0.0..=1.0).contains(&s) {
            offer(s, second_for(s));
        }
    }
    best
}

/// How far the segment `a`–`b` is from the box: 0 where it touches or enters it, infinite for an
/// empty box.
///
/// Between the places where a coordinate passes a face of the box the squared distance is one
/// quadratic, so its least is at one of those places or at a quadratic's own.
#[must_use]
pub fn segment_box_distance(a: Vec3, b: Vec3, solid: &Aabb3) -> f64 {
    segment_box_nearest(a, b, solid).0
}

/// The distance [`segment_box_distance`] gives and where along the segment, 0…1, it is.
fn segment_box_nearest(a: Vec3, b: Vec3, solid: &Aabb3) -> (f64, f64) {
    if solid.is_empty() {
        return (f64::INFINITY, 0.0);
    }
    let d = b - a;
    let axes = [
        (a.x, d.x, solid.min.x, solid.max.x),
        (a.y, d.y, solid.min.y, solid.max.y),
        (a.z, d.z, solid.min.z, solid.max.z),
    ];
    let mut cuts = vec![0.0, 1.0];
    for (from, step, lo, hi) in axes {
        for face in [lo, hi] {
            let t = (face - from) / step;
            if t.is_finite() && t > 0.0 && t < 1.0 {
                cuts.push(t);
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    let distance = |t: f64| solid.distance_to(a + d * t);
    let mut best = (distance(0.0), 0.0);
    let mut offer = |t: f64| {
        let away = distance(t);
        if away < best.0 {
            best = (away, t);
        }
    };
    for pair in cuts.windows(2) {
        let [t0, t1] = pair else { continue };
        offer(*t1);
        // Σ (from + step·t - face)² over the axes outside the box here.
        let mid = 0.5 * (t0 + t1);
        let (mut num, mut den) = (0.0, 0.0);
        for (from, step, lo, hi) in axes {
            let at = from + step * mid;
            let face = if at < lo {
                lo
            } else if at > hi {
                hi
            } else {
                continue;
            };
            num += step * (face - from);
            den += step * step;
        }
        if den > 0.0 {
            offer((num / den).clamp(*t0, *t1));
        }
    }
    best
}

/// How deep the segment `a`–`b` goes into the box: the greatest distance from a point of it to
/// the box's nearest face, and where along it; 0 or less where it stays outside.
fn segment_box_depth(a: Vec3, b: Vec3, solid: &Aabb3) -> (f64, f64) {
    let depth = |t: f64| {
        let p = a.lerp(b, t);
        [
            p.x - solid.min.x,
            solid.max.x - p.x,
            p.y - solid.min.y,
            solid.max.y - p.y,
            p.z - solid.min.z,
            solid.max.z - p.z,
        ]
        .into_iter()
        .fold(f64::INFINITY, f64::min)
    };
    // The least of linear functions is concave: thirds close in on its greatest.
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..80 {
        let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if depth(m1) < depth(m2) {
            lo = m1;
        } else {
            hi = m2;
        }
    }
    [0.0, 0.5 * (lo + hi), 1.0]
        .into_iter()
        .map(|t| (depth(t), t))
        .fold((f64::NEG_INFINITY, 0.0), |best, next| {
            if next.0 > best.0 { next } else { best }
        })
}

/// A routed bundle as the checks see it: chords along its centreline and its radius.
#[derive(Clone, Debug, PartialEq)]
pub struct Tube {
    points: Vec<Vec3>,
    /// How far along the centreline each point is.
    along: Vec<f64>,
    radius: f64,
    /// How far the centreline may be from its chords.
    stray: f64,
    bounds: Aabb3,
}

/// The nearest approach of a tube to something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Approach {
    /// The least gap between the surfaces: negative where they run into each other.
    pub gap: f64,
    /// The point of the tube's centreline there.
    pub at: Vec3,
    /// How far along the tube that is.
    pub along: f64,
    /// How far along the other tube, or 0 where the other is a box.
    pub other_along: f64,
}

/// A stretch where two tubes run side by side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideBySide {
    /// How much of the first tube runs near the second.
    pub length: f64,
    /// The nearest they come along it.
    pub nearest: Approach,
}

impl Tube {
    /// The tube of `radius` along `spans`, its chords within `tolerance` of them, or as near as
    /// the most chords a span is given come: every gap is less what they may be off.
    ///
    /// # Errors
    ///
    /// No spans, one that does not evaluate, a break between two, or a radius or tolerance that
    /// is not usable.
    pub fn new(spans: &[PathSpan], radius: f64, tolerance: f64) -> Result<Tube, HarnessError> {
        let refuse = |reason: &str| HarnessError::new("tube", reason);
        if !(radius.is_finite() && radius >= 0.0 && tolerance.is_finite() && tolerance > 0.0) {
            return Err(refuse("its radius or tolerance is not usable"));
        }
        let first = spans.first().ok_or_else(|| refuse("it has no spans"))?;
        let mut points = vec![first.start()];
        let mut along = vec![0.0];
        let mut length = 0.0;
        let mut stray = 0.0_f64;
        let mut bounds = Aabb3::EMPTY;
        bounds.add(first.start());
        for span in spans {
            let own = span
                .length()
                .ok_or_else(|| refuse("a span has no length"))?;
            let from = points.last().copied().unwrap_or_default();
            if from.dist(span.start()) > 1e-4 {
                return Err(refuse("a span does not start where the last ends"));
            }
            let added = span.points_after_start(tolerance);
            stray = stray.max(chord_stray(span, added.len(), tolerance));
            if added.is_empty()
                || added.iter().any(|p| !p.is_finite())
                || points.len() + added.len() > MAX_CHORDS
            {
                return Err(refuse("a span does not evaluate"));
            }
            // Chords share out the span's own length, so places along it stay true to the curve.
            let mut last = from;
            let chords: Vec<f64> = added
                .iter()
                .map(|p| p.dist(std::mem::replace(&mut last, *p)))
                .collect();
            let whole: f64 = chords.iter().sum();
            let scale = if whole > 0.0 { own / whole } else { 0.0 };
            let mut at = length;
            for (p, chord) in added.into_iter().zip(chords) {
                at += chord * scale;
                points.push(p);
                along.push(at);
                bounds.add(p);
            }
            length += own;
        }
        Ok(Tube {
            points,
            along,
            radius,
            stray,
            bounds,
        })
    }

    /// The length of its centreline.
    pub fn length(&self) -> f64 {
        self.along.last().copied().unwrap_or(0.0) - self.along.first().copied().unwrap_or(0.0)
    }

    /// The box its surface lies in.
    pub fn bounds(&self) -> Aabb3 {
        self.bounds.inflated(self.radius + self.stray)
    }

    /// The tube without its first `start` and last `end` of length (places along it still count
    /// from its own start), or `None` where that leaves nothing.
    #[must_use]
    pub fn without_ends(&self, start: f64, end: f64) -> Option<Tube> {
        let from = self.along.first()? + start.max(0.0);
        let to = self.along.last()? - end.max(0.0);
        if from.is_nan() || to.is_nan() || from >= to {
            return None;
        }
        let mut points = Vec::new();
        let mut along = Vec::new();
        let mut bounds = Aabb3::EMPTY;
        for (a, b, sa, sb) in self.chords() {
            if sb <= from || sa >= to {
                continue;
            }
            let at = |s: f64| a.lerp(b, (s - sa) / (sb - sa));
            let first = along.is_empty().then_some(sa.max(from));
            for s in first.into_iter().chain([sb.min(to)]) {
                points.push(at(s));
                along.push(s);
                bounds.add(at(s));
            }
        }
        (points.len() > 1).then_some(Tube {
            points,
            along,
            radius: self.radius,
            stray: self.stray,
            bounds,
        })
    }

    /// How far to either side of its place `at` the tube stays less than `gap` from `other`,
    /// where the two are held together at `other`'s place `other_at`: at most `most` each way,
    /// and no more than is there. `other` counts only near that place.
    #[must_use]
    pub fn held_together(
        &self,
        at: f64,
        other: &Tube,
        other_at: f64,
        gap: f64,
        most: f64,
    ) -> [f64; 2] {
        const STEPS: u32 = 64;
        let (Some(first), Some(last)) = (self.along.first(), self.along.last()) else {
            return [0.0; 2];
        };
        let limit = gap + self.radius + other.radius + self.stray + other.stray;
        let near: Vec<(Vec3, Vec3)> = other
            .chords()
            .filter(|(_, _, a, b)| *b >= other_at - 2.0 * most && *a <= other_at + 2.0 * most)
            .map(|(c, d, _, _)| (c, d))
            .collect();
        let clear = |s: f64| {
            self.point_at(s)
                .is_none_or(|p| near.iter().all(|(c, d)| p.dist_to_segment(*c, *d) >= limit))
        };
        [(-1.0, at - first), (1.0, last - at)].map(|(way, left)| {
            let reach = most.min(left.max(0.0));
            (0..=STEPS)
                .map(|i| reach * f64::from(i) / f64::from(STEPS))
                .find(|away| clear(at + way * away))
                .unwrap_or(reach)
        })
    }

    /// The centreline's place `s` along it.
    fn point_at(&self, s: f64) -> Option<Vec3> {
        let i = self
            .along
            .partition_point(|a| *a < s)
            .clamp(1, self.along.len().max(2) - 1);
        let (a, b) = (self.points.get(i - 1)?, self.points.get(i)?);
        let (sa, sb) = (self.along.get(i - 1)?, self.along.get(i)?);
        let f = if sb > sa { (s - sa) / (sb - sa) } else { 0.0 };
        Some(a.lerp(*b, f.clamp(0.0, 1.0)))
    }

    /// Each chord's ends and how far along they are.
    fn chords(&self) -> impl Iterator<Item = (Vec3, Vec3, f64, f64)> + '_ {
        self.points
            .windows(2)
            .zip(self.along.windows(2))
            .filter_map(|(p, s)| {
                let ([a, b], [sa, sb]) = (p, s) else {
                    return None;
                };
                Some((*a, *b, *sa, *sb))
            })
    }

    /// The nearest `self` and `other` come, or `None` where they are more than `within` apart.
    pub fn approach(&self, other: &Tube, within: f64) -> Option<Approach> {
        if self.bounds().distance_to_box(&other.bounds()) > within {
            return None;
        }
        let covers = self.radius + other.radius + self.stray + other.stray;
        let mut best: Option<Approach> = None;
        for (a, b, sa, sb) in self.chords() {
            for (c, d, sc, sd) in other.chords() {
                let near = segment_segment_nearest(a, b, c, d);
                let gap = near.distance - covers;
                if gap <= within && best.is_none_or(|b| gap < b.gap) {
                    best = Some(Approach {
                        gap,
                        at: near.on_first,
                        along: sa + (sb - sa) * near.first_fraction,
                        other_along: sc + (sd - sc) * near.second_fraction,
                    });
                }
            }
        }
        best
    }

    /// How much of `self` runs less than `gap` from `other` and within `angle` radians of its
    /// direction (either way round), counted once however many of its stretches are near.
    ///
    /// The distance from a point moving along a chord to another chord is convex, so where it is
    /// under the limit is one interval of the chord, found from its nearest place outwards.
    pub fn side_by_side(&self, other: &Tube, gap: f64, angle: f64) -> Option<SideBySide> {
        let limit = gap + self.radius + other.radius + self.stray + other.stray;
        if self.bounds().distance_to_box(&other.bounds()) > gap || limit <= 0.0 {
            return None;
        }
        let aligned = det::cos(angle.clamp(0.0, std::f64::consts::FRAC_PI_2));
        let mut length = 0.0;
        let mut nearest: Option<Approach> = None;
        for (a, b, sa, sb) in self.chords() {
            let Some(way) = (b - a).normalized() else {
                continue;
            };
            let mut runs: Vec<(f64, f64)> = Vec::new();
            for (c, d, sc, sd) in other.chords() {
                if (d - c)
                    .normalized()
                    .is_none_or(|w| way.dot(w).abs() < aligned)
                {
                    continue;
                }
                let near = segment_segment_nearest(a, b, c, d);
                if near.distance >= limit {
                    continue;
                }
                let inside = |t: f64| a.lerp(b, t).dist_to_segment(c, d) < limit;
                let edge = |mut within: f64, mut beyond: f64| {
                    if inside(beyond) {
                        return beyond;
                    }
                    for _ in 0..50 {
                        let mid = 0.5 * (within + beyond);
                        if inside(mid) {
                            within = mid;
                        } else {
                            beyond = mid;
                        }
                    }
                    within
                };
                let t = near.first_fraction;
                runs.push((edge(t, 0.0), edge(t, 1.0)));
                let apart = near.distance - limit + gap;
                if nearest.is_none_or(|n| apart < n.gap) {
                    nearest = Some(Approach {
                        gap: apart,
                        at: near.on_first,
                        along: sa + (sb - sa) * t,
                        other_along: sc + (sd - sc) * near.second_fraction,
                    });
                }
            }
            runs.sort_by(|p, q| p.0.total_cmp(&q.0));
            let mut done = 0.0;
            for (from, to) in runs {
                length += (to - from.max(done)).max(0.0) * (sb - sa);
                done = to.max(done);
            }
        }
        nearest
            .filter(|_| length > 0.0)
            .map(|nearest| SideBySide { length, nearest })
    }

    /// How near the tube comes to a solid box: a negative gap is how deep it goes in, by its
    /// surface where its centreline stays out and by its far side where that goes in too. `None`
    /// for an empty box.
    pub fn box_approach(&self, solid: &Aabb3) -> Option<Approach> {
        if solid.is_empty() {
            return None;
        }
        let covers = self.radius + self.stray;
        let mut best: Option<Approach> = None;
        for (a, b, sa, sb) in self.chords() {
            let (mut away, mut t) = segment_box_nearest(a, b, solid);
            if away <= 0.0 {
                let (depth, deepest) = segment_box_depth(a, b, solid);
                (away, t) = (-depth, deepest);
            }
            let gap = away - covers;
            if best.is_none_or(|b| gap < b.gap) {
                best = Some(Approach {
                    gap,
                    at: a.lerp(b, t),
                    along: sa + (sb - sa) * t,
                    other_along: 0.0,
                });
            }
        }
        best
    }

    /// The tube's least gap to the walls of a box it should stay inside: negative by how far it
    /// reaches out. `None` for an empty box.
    ///
    /// The distance out of a box is convex along a chord, so it is greatest at the chords' ends.
    pub fn wall_approach(&self, envelope: &Aabb3) -> Option<Approach> {
        if envelope.is_empty() {
            return None;
        }
        let covers = self.radius + self.stray;
        self.points
            .iter()
            .zip(&self.along)
            .map(|(p, s)| {
                let inside = segment_box_depth(*p, *p, envelope).0;
                Approach {
                    gap: inside - covers,
                    at: *p,
                    along: *s,
                    other_along: 0.0,
                }
            })
            .min_by(|a, b| a.gap.total_cmp(&b.gap))
    }
}

/// How far a span may be from its `chords` chords made for `tolerance`: an arc gets only so many,
/// so a wide one is farther off than was asked.
fn chord_stray(span: &PathSpan, chords: usize, tolerance: f64) -> f64 {
    match span {
        PathSpan::Line { .. } => 0.0,
        PathSpan::Arc {
            a, center, angle, ..
        } => {
            let half = 0.5 * angle.abs() / chords.max(1) as f64;
            tolerance.max(a.dist(*center) * (1.0 - det::cos(half.min(std::f64::consts::PI))))
        }
        PathSpan::Curve { .. } | PathSpan::Bezier(_) => tolerance,
    }
}

/// The distance between two points.
#[must_use]
pub fn point_distance(a: Vec3, b: Vec3) -> f64 {
    a.dist(b)
}

/// How far a wire's `exit` direction tilts out of the plane its pad's `normal` stands on,
/// radians: 0 for a lug lying flat, a quarter turn for one standing on end. `None` where either
/// has no direction.
#[must_use]
pub fn exit_pad_tilt(exit: Vec3, normal: Vec3) -> Option<f64> {
    let (exit, normal) = (exit.normalized()?, normal.normalized()?);
    Some(det::atan2(exit.dot(normal).abs(), exit.cross(normal).len()))
}

/// The angle between two directions, radians: 0 for the same way, a half turn for opposite ones,
/// as two mated connectors' exits are. `None` where either has no direction.
#[must_use]
pub fn direction_angle(a: Vec3, b: Vec3) -> Option<f64> {
    let (a, b) = (a.normalized()?, b.normalized()?);
    Some(det::atan2(a.cross(b).len(), a.dot(b)))
}

/// Whether two mounting places are on one face, near enough: their normals within `angle` radians
/// of one line, and the second no more than `offset` off the plane of the first. `false` where
/// either normal has no direction.
#[must_use]
pub fn on_one_face(first: (Vec3, Vec3), second: (Vec3, Vec3), angle: f64, offset: f64) -> bool {
    let (Some(n), Some(m)) = (first.1.normalized(), second.1.normalized()) else {
        return false;
    };
    det::atan2(n.cross(m).len(), n.dot(m).abs()) <= angle
        && (second.0 - first.0).dot(n).abs() <= offset
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, PI};

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn line(a: Vec3, b: Vec3) -> PathSpan {
        PathSpan::Line { a, b }
    }

    fn solid(min: Vec3, max: Vec3) -> Aabb3 {
        Aabb3 { min, max }
    }

    /// A repeatable value in 0…1.
    fn draw(seed: &mut u64) -> f64 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 33) as f64 / (1_u64 << 31) as f64
    }

    #[test]
    fn mounts_are_on_one_face_whichever_way_their_normals_point() {
        let floor = (Vec3::ZERO, Vec3::Z);
        assert!(on_one_face(floor, (v(50.0, 9.0, 2.0), -Vec3::Z), 0.5, 5.0));
        assert!(!on_one_face(floor, (v(50.0, 9.0, 8.0), Vec3::Z), 0.5, 5.0));
        assert!(!on_one_face(floor, (v(50.0, 9.0, 2.0), Vec3::X), 0.5, 5.0));
        assert!(!on_one_face(floor, (Vec3::ZERO, Vec3::ZERO), 0.5, 5.0));
    }

    #[test]
    fn segments_are_as_near_as_the_nearest_of_many_points_on_them() {
        let mut seed = 7;
        let mut p = || {
            let mut c = || (10.0 * draw(&mut seed)).round();
            v(c(), c(), c())
        };
        for _ in 0..200 {
            let (a, b, c, d) = (p(), p(), p(), p());
            let found = segment_segment_nearest(a, b, c, d);
            assert!((found.distance - found.on_first.dist(found.on_second)).abs() < 1e-12);
            let sampled = (0..=400)
                .map(|i| a.lerp(b, f64::from(i) / 400.0).dist_to_segment(c, d))
                .fold(f64::INFINITY, f64::min);
            assert!(found.distance <= sampled + 1e-9, "{a:?} {b:?} {c:?} {d:?}");
            assert!(found.distance >= sampled - 0.05, "{a:?} {b:?} {c:?} {d:?}");
        }
    }

    #[test]
    fn a_segment_is_as_near_a_box_as_the_nearest_of_many_points_on_it() {
        let mut seed = 11;
        let cube = solid(v(3.0, 4.0, 5.0), v(6.0, 6.0, 9.0));
        for _ in 0..200 {
            let mut p = || {
                let mut c = || 14.0 * draw(&mut seed) - 2.0;
                v(c(), c(), c())
            };
            let (a, b) = (p(), p());
            let found = segment_box_distance(a, b, &cube);
            let sampled = (0..=2000)
                .map(|i| cube.distance_to(a.lerp(b, f64::from(i) / 2000.0)))
                .fold(f64::INFINITY, f64::min);
            assert!(found <= sampled + 1e-9 && found >= sampled - 0.02);
        }
        assert_eq!(
            segment_box_distance(Vec3::ZERO, Vec3::X, &Aabb3::EMPTY),
            f64::INFINITY
        );
    }

    #[test]
    fn a_long_chord_past_a_thin_plate_is_seen_to_enter_it() {
        let plate = solid(v(499.9, -5.0, -5.0), v(500.0, 5.0, 5.0));
        let tube = Tube::new(&[line(Vec3::ZERO, v(1000.0, 0.0, 0.0))], 1.0, 0.05).unwrap();
        let hit = tube.box_approach(&plate).unwrap();
        assert!((hit.gap + 1.05).abs() < 1e-9, "{hit:?}");
        assert!((hit.along - 499.95).abs() < 1e-6);
    }

    #[test]
    fn parallel_tubes_run_together_only_where_they_overlap() {
        let power = Tube::new(&[line(Vec3::ZERO, v(200.0, 0.0, 0.0))], 3.0, 0.05).unwrap();
        let signal = Tube::new(
            &[
                line(v(50.0, 10.0, 0.0), v(120.0, 10.0, 0.0)),
                line(v(120.0, 10.0, 0.0), v(120.0, 90.0, 0.0)),
            ],
            1.0,
            0.05,
        )
        .unwrap();
        assert!((power.approach(&signal, 50.0).unwrap().gap - 6.0).abs() < 1e-12);
        assert!(power.approach(&signal, 5.0).is_none());
        // Centre distances under 14 reach √(14² - 10²) past each end of the overlap.
        let run = power.side_by_side(&signal, 10.0, 0.5).unwrap();
        let past = det::sqrt(96.0);
        assert!((run.length - (70.0 + 2.0 * past)).abs() < 1e-6, "{run:?}");
        assert!((run.nearest.gap - 6.0).abs() < 1e-12);
        assert!(power.side_by_side(&signal, 5.0, 0.5).is_none());
    }

    #[test]
    fn ends_cut_off_a_tube_keep_its_own_places() {
        let arc = PathSpan::Arc {
            a: v(10.0, 0.0, 0.0),
            center: Vec3::ZERO,
            axis: Vec3::Z,
            angle: PI,
        };
        let tube = Tube::new(&[arc], 1.0, 0.01).unwrap();
        assert!((tube.length() - 10.0 * PI).abs() < 1e-9);
        let cut = tube.without_ends(5.0, 10.0).unwrap();
        assert!((cut.length() - (10.0 * PI - 15.0)).abs() < 1e-9);
        let near = cut
            .box_approach(&solid(v(9.0, -20.0, -1.0), v(11.0, -19.0, 1.0)))
            .unwrap();
        assert!((near.along - 5.0).abs() < 1e-9, "{near:?}");
        assert!(tube.without_ends(20.0, 20.0).is_none());
    }

    #[test]
    fn a_wide_arc_says_how_far_its_chords_are_off() {
        // Half a circle of 100 m gets 512 chords, each 0.47 mm off in its middle.
        let r = 100_000.0;
        let arc = PathSpan::Arc {
            a: v(r, 0.0, 0.0),
            center: Vec3::ZERO,
            axis: Vec3::Z,
            angle: PI,
        };
        let tube = Tube::new(&[arc], 1.0, 0.05).unwrap();
        // A box whose real gap to the arc's own surface is 1 mm, at the middle of a chord.
        let way = Vec3::new(det::cos(PI / 1024.0), det::sin(PI / 1024.0), 0.0);
        let post = Tube::new(&[line(way * (r + 3.0), way * (r + 9.0))], 1.0, 0.05).unwrap();
        let near = tube.approach(&post, 50.0).unwrap();
        assert!(near.gap <= 1.0 && near.gap > 0.99, "{near:?}");
        let small = PathSpan::Arc {
            a: v(10.0, 0.0, 0.0),
            center: Vec3::ZERO,
            axis: Vec3::Z,
            angle: PI,
        };
        assert_eq!(Tube::new(&[small], 1.0, 0.05).unwrap().stray, 0.05);
    }

    #[test]
    fn tubes_held_together_part_where_they_are_clear() {
        let one = Tube::new(&[line(Vec3::ZERO, v(100.0, 0.0, 0.0))], 1.0, 0.05).unwrap();
        let away = Tube::new(&[line(v(50.0, 0.0, 0.0), v(50.0, 90.0, 0.0))], 1.0, 0.05).unwrap();
        let [back, on] = one.held_together(50.0, &away, 0.0, 1.0, 32.0);
        assert!((back - 3.0).abs() < 0.51 && (on - 3.0).abs() < 0.51);
        // Side by side they never part, and only so much is let pass.
        assert_eq!(one.held_together(50.0, &one, 50.0, 1.0, 32.0), [32.0; 2]);
        assert_eq!(one.held_together(0.0, &one, 0.0, 1.0, 32.0), [0.0, 32.0]);
    }

    #[test]
    fn a_tube_reaches_out_of_its_envelope_by_its_radius() {
        let tube = Tube::new(&[line(Vec3::ZERO, v(0.0, 0.0, 9.5))], 1.0, 0.05).unwrap();
        let room = solid(v(-5.0, -5.0, -5.0), v(5.0, 5.0, 10.0));
        assert!((tube.wall_approach(&room).unwrap().gap + 0.5).abs() < 1e-12);
    }

    #[test]
    fn a_lug_lies_flat_on_its_pad() {
        assert!(exit_pad_tilt(v(3.0, 1.0, 0.0), Vec3::Z).unwrap().abs() < 1e-12);
        assert!((exit_pad_tilt(-Vec3::Z, Vec3::Z).unwrap() - FRAC_PI_2).abs() < 1e-12);
        assert!((direction_angle(Vec3::X, -Vec3::X).unwrap() - PI).abs() < 1e-12);
        assert!(exit_pad_tilt(Vec3::ZERO, Vec3::Z).is_none());
    }

    #[test]
    fn a_broken_path_is_refused() {
        let gap = [
            line(Vec3::ZERO, Vec3::X),
            line(v(2.0, 0.0, 0.0), v(3.0, 0.0, 0.0)),
        ];
        assert!(Tube::new(&gap, 1.0, 0.1).is_err());
        assert!(Tube::new(&[], 1.0, 0.1).is_err());
        assert!(Tube::new(&[line(Vec3::ZERO, Vec3::X)], f64::NAN, 0.1).is_err());
    }
}
