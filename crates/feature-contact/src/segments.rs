//! Lines and arcs against each other: what outlines need beyond [`Seg2Geom`].
use solidcraft_math::det::DetMath;
use std::f64::consts::TAU;

use cad_values::{Loop2, Seg2, Vec2};
use solidcraft_math::prelude::*;
use solidcraft_math::{Aabb2, ArcMap};

/// How near a point is to count as on a segment, where two meet (mm).
pub(crate) const MEET: f64 = 1e-9;

/// A segment with its box.
pub(crate) type Boxed = (Seg2, Aabb2);

/// The distance between two boxes (0 where they meet).
pub(crate) fn box_gap(a: &Aabb2, b: &Aabb2) -> f64 {
    let apart = |a0: f64, a1: f64, b0: f64, b1: f64| (a0 - b1).max(b0 - a1).max(0.0);
    Vec2::new(apart(a.min.x, a.max.x, b.min.x, b.max.x), apart(a.min.y, a.max.y, b.min.y, b.max.y)).len()
}

/// How far `p` is from the nearest of the segments.
pub(crate) fn clearance(p: Vec2, segs: &[Boxed]) -> f64 {
    let at = Aabb2 { min: p, max: p };
    segs.iter().fold(f64::INFINITY, |best, (s, b)| if box_gap(&at, b) < best { best.min(s.distance_to(p)) } else { best })
}

/// The signed area in a loop, summed about a point of it, so that a sliver far from the origin keeps
/// its digits.
pub(crate) fn area(lp: &Loop2) -> f64 {
    let Some(o) = lp.segs.first().map(Seg2::start) else { return 0.0 };
    lp.segs.iter().map(|s| s.mapped(|p| p - o, ArcMap::turn(0.0, false)).area_term()).sum()
}

/// The points where the line or circle of `s` meets that of `t`, or nearly does (a tangent a rounding
/// error apart); one point is given twice. `None`: apart, or the same line or centre.
fn carriers_meet(s: &Seg2, t: &Seg2) -> Option<[Vec2; 2]> {
    match (s, t) {
        (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) => {
            let (x, y) = ((*b - *a).cross(*c - *a), (*b - *a).cross(*d - *a));
            (x != y).then(|| [c.lerp(*d, x / (x - y)); 2])
        }
        (Seg2::Line { a, b }, Seg2::Arc { center, radius, .. }) | (Seg2::Arc { center, radius, .. }, Seg2::Line { a, b }) => {
            let along = (*b - *a).normalized()?;
            let (foot, off) = (along.dot(*center - *a), along.cross(*center - *a));
            let half = (radius * radius - off * off).max(0.0).sqrt();
            Some([*a + along * (foot - half), *a + along * (foot + half)])
        }
        (Seg2::Arc { center: c0, radius: r0, .. }, Seg2::Arc { center: c1, radius: r1, .. }) => {
            let apart = c0.dist(*c1);
            let along = (*c1 - *c0).normalized()?;
            let x = (apart * apart + r0 * r0 - r1 * r1) / (2.0 * apart);
            let half = (r0 * r0 - x * x).max(0.0).sqrt();
            let foot = *c0 + along * x;
            Some([foot + along.perp() * half, foot - along.perp() * half])
        }
        // Never kept in an outline.
        _ => None,
    }
}

/// Each point where two segments cross, touch, or begin or stop running along each other.
pub(crate) fn meetings<'a>(s: &'a Seg2, t: &'a Seg2) -> impl Iterator<Item = Vec2> + 'a {
    let on_both = |p: &Vec2| s.distance_to(*p) <= MEET && t.distance_to(*p) <= MEET;
    carriers_meet(s, t).into_iter().flatten().chain([s.start(), s.end(), t.start(), t.end()]).filter(on_both)
}

/// How far apart two segments are (0 where they meet). The nearest points of two that do not meet
/// are an end of one and the point of the other nearest it, or lie where both are square to the line
/// between them: on the line through an arc's centre.
pub(crate) fn distance(s: &Seg2, t: &Seg2) -> f64 {
    if meetings(s, t).next().is_some() {
        return 0.0;
    }
    let ends = [s.start(), s.end()].map(|p| t.distance_to(p)).into_iter().chain([t.start(), t.end()].map(|p| s.distance_to(p)));
    let best = ends.fold(f64::INFINITY, f64::min);
    let between = match (s, t) {
        (line @ Seg2::Line { .. }, arc @ Seg2::Arc { center, .. }) | (arc @ Seg2::Arc { center, .. }, line @ Seg2::Line { .. }) => {
            arc.distance_to(line.point_at(line.closest_param(*center)))
        }
        (Seg2::Arc { center: c0, radius, .. }, Seg2::Arc { center: c1, .. }) => {
            let Some(along) = (*c1 - *c0).normalized() else { return best };
            let on_s = [1.0, -1.0].map(|side| *c0 + along * (radius * side)).into_iter().filter(|p| s.distance_to(*p) <= MEET);
            on_s.map(|p| t.distance_to(p)).fold(f64::INFINITY, f64::min)
        }
        _ => f64::INFINITY,
    };
    best.min(between)
}

/// Whether `p` is in the material the loops bound, for a point that is not on them: how often they
/// wind round it. An arc winds as its chord does, and once more round a point between the two.
pub(crate) fn inside(p: Vec2, loops: &[Boxed]) -> bool {
    let wound = |s: &Seg2| {
        let (a, b) = (s.start() - p, s.end() - p);
        let chord = a.cross(b).det_atan2(a.dot(b));
        match *s {
            Seg2::Arc { center, radius, sweep, .. } if p.dist(center) < radius => {
                // The side of the chord `p` is on.
                let right = chord < 0.0;
                if sweep.abs() >= TAU {
                    TAU.copysign(sweep)
                } else if sweep > 0.0 && right {
                    chord + TAU
                } else if sweep < 0.0 && !right {
                    chord - TAU
                } else {
                    chord
                }
            }
            _ => chord,
        }
    };
    (loops.iter().map(|(s, _)| wound(s)).sum::<f64>() / TAU).abs() > 0.5
}
