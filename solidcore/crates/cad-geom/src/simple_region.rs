//! A proof that a planar region is simple ([`proven_simple`]): its loops closed, no loop
//! crossing or touching itself or another, its holes inside its outer loop and outside one
//! another, with room to spare. A straight prism over such a region (planar caps, a plane or a
//! cylinder for each wall) is a valid solid by construction, so a kernel may take it without
//! running its full validity check on it. Only regions of lines and whole circles are proven:
//! any other segment (a partial arc, a conic, a Bézier) answers `false`, and the caller checks
//! the solid instead.

use cad_values::{Loop2, Region2, Seg2, Vec2};

use crate::polyline::point_segment_distance;
use crate::prelude::*;

/// How far apart the region's boundaries must stay for [`proven_simple`], for a region of
/// extent `extent` (its box's diagonal): 1 µm, or 1e-5 of the extent on large parts. Over a
/// hundred times a modelling tolerance (1e-6 mm, 1e-6 relative), so a solid made from the region
/// holds no edge shorter than its tolerance and no two boundaries within it.
#[must_use]
pub fn simple_region_gap(extent: f64) -> f64 {
    1e-3_f64.max(1e-5 * extent)
}

/// Whether a straight extrusion of `region` over `distance` is a valid solid by construction:
/// the region [`proven_simple`] with the gap [`simple_region_gap`] gives for the prism's extent,
/// and the extrusion longer than that gap. Its caps are the region and its walls planes and
/// cylinders standing on loops that stay apart, so nothing of the solid meets itself.
#[must_use]
pub fn prism_proven(region: &Region2, distance: f64) -> bool {
    let mut bounds: Option<(Vec2, Vec2)> = None;
    for s in &region.outer.segs {
        let (lo, hi) = match *s {
            Seg2::Line { a, b } => (
                Vec2::new(a.x.min(b.x), a.y.min(b.y)),
                Vec2::new(a.x.max(b.x), a.y.max(b.y)),
            ),
            Seg2::Arc { center, radius, .. } => (
                center - Vec2::new(radius, radius),
                center + Vec2::new(radius, radius),
            ),
            _ => return false,
        };
        bounds = Some(bounds.map_or((lo, hi), |(l, h)| {
            (
                Vec2::new(l.x.min(lo.x), l.y.min(lo.y)),
                Vec2::new(h.x.max(hi.x), h.y.max(hi.y)),
            )
        }));
    }
    let Some((lo, hi)) = bounds else {
        return false;
    };
    let extent = (hi - lo).len().max(distance.abs());
    let gap = simple_region_gap(extent);
    extent.is_finite() && distance.abs() > gap && proven_simple(region, gap)
}

/// How near two corners of a region lie for [`may_touch_itself`] to take them for one point.
const ONE_POINT: f64 = 2e-4;

/// The cosine of the angle below which [`may_touch_itself`] takes a corner for a tip: 20 degrees,
/// far more than two curves cross at where they are drawn to touch.
const TIP_COS: f64 = 0.94;

/// Whether `region` may touch itself: its boundary ends in a thin tip, or passes one point twice.
/// So it does beside every point where two curves of a sketch only just touch, and there a solid
/// made of it may be another one than drawn, though each of its faces is right.
#[must_use]
pub fn may_touch_itself(region: &Region2) -> bool {
    let mut corners: Vec<Vec2> = Vec::new();
    for l in region.loops() {
        for (a, b) in l.segs.iter().zip(l.segs.iter().cycle().skip(1)) {
            let back = a.reversed().start_tangent().normalized();
            let on = b.start_tangent().normalized();
            let (Some(back), Some(on)) = (back, on) else {
                return true;
            };
            if back.dot(on) > TIP_COS {
                return true;
            }
            corners.push(b.start());
        }
    }
    corners.sort_by(|a, b| a.x.total_cmp(&b.x));
    corners.iter().enumerate().any(|(i, p)| {
        corners
            .iter()
            .skip(i + 1)
            .take_while(|q| q.x - p.x <= ONE_POINT)
            .any(|q| p.dist(*q) <= ONE_POINT)
    })
}

/// The largest cosine of the angle two segments may make at a joint: past it (about 0.5°) they
/// fold back over one another, a sliver no check of the solid would pass.
const FOLD_COS: f64 = 0.99996;

/// A loop's own shape, for the proof.
enum Shape {
    /// A whole circle: centre and radius.
    Circle(Vec2, f64),
    /// A closed chain of at least three lines, each as its two ends.
    Lines(Vec<(Vec2, Vec2)>),
}

/// Whether `r` is proven simple with boundaries at least `gap` apart: every loop is either one
/// whole circle of radius over `gap` or a closed chain of at least three lines each longer than
/// `gap`; consecutive lines meet end to start (within `gap` / 1000) and do not fold back over
/// one another; no two lines that are not consecutive in one loop come within `gap` of each
/// other, nor a line within `gap` of a circle, nor two circles; each hole lies inside the
/// outer loop and outside every other hole. `false` when any of it is not shown, or for any
/// other kind of segment.
#[must_use]
pub fn proven_simple(r: &Region2, gap: f64) -> bool {
    if !(gap.is_finite() && gap > 0.0) {
        return false;
    }
    let mut shapes = Vec::with_capacity(1 + r.holes.len());
    for l in r.loops() {
        let Some(s) = shape(l, gap) else {
            return false;
        };
        shapes.push(s);
    }
    // Within each loop, and between every two loops.
    for (i, a) in shapes.iter().enumerate() {
        if let Shape::Lines(lines) = a
            && !lines_apart_within(lines, gap)
        {
            return false;
        }
        for b in shapes.iter().skip(i + 1) {
            if !shapes_apart(a, b, gap) {
                return false;
            }
        }
    }
    // Nothing crosses, so a loop is inside another where any one of its points is.
    let Some((outer, holes)) = shapes.split_first() else {
        return false;
    };
    holes.iter().enumerate().all(|(i, h)| {
        let p = a_point(h);
        inside(outer, p)
            && holes
                .iter()
                .enumerate()
                .all(|(j, other)| i == j || !inside(other, p))
    })
}

/// The loop `l` as a circle or a chain of lines, each part at least `gap` long (or in radius),
/// the chain closed; `None` otherwise.
fn shape(l: &Loop2, gap: f64) -> Option<Shape> {
    let close = gap * 1e-3;
    match l.segs.as_slice() {
        [
            Seg2::Arc {
                center,
                radius,
                sweep,
                ..
            },
        ] => {
            let whole = (sweep.abs() - std::f64::consts::TAU).abs() <= 1e-12;
            (whole && center.is_finite() && radius.is_finite() && *radius > gap)
                .then_some(Shape::Circle(*center, *radius))
        }
        segs if segs.len() >= 3 => {
            let mut lines = Vec::with_capacity(segs.len());
            for s in segs {
                let Seg2::Line { a, b } = *s else {
                    return None;
                };
                if !(a.is_finite() && b.is_finite()) || (b - a).len() <= gap {
                    return None;
                }
                lines.push((a, b));
            }
            let n = lines.len();
            for (i, &(a, b)) in lines.iter().enumerate() {
                let &(c, d) = lines.get((i + 1) % n)?;
                if (c - b).len() > close {
                    return None;
                }
                // the angle at the joint: going back along the first, out along the next
                let (back, out) = ((a - b).normalized()?, (d - c).normalized()?);
                if back.dot(out) > FOLD_COS {
                    return None;
                }
            }
            Some(Shape::Lines(lines))
        }
        _ => None,
    }
}

/// Whether no two lines of one closed chain that are not consecutive come within `gap` of each
/// other. Two consecutive lines meet only at their joint, as they do not fold back
/// ([`shape`]); the lines of a three-line chain are all consecutive.
fn lines_apart_within(lines: &[(Vec2, Vec2)], gap: f64) -> bool {
    let n = lines.len();
    lines.iter().enumerate().all(|(i, &(a, b))| {
        lines
            .iter()
            .enumerate()
            .skip(i + 2)
            // the last line is consecutive to the first
            .filter(|&(j, _)| !(i == 0 && j == n - 1))
            .all(|(_, &(c, d))| segment_distance(a, b, c, d) >= gap)
    })
}

/// Whether two different loops come no nearer than `gap` to each other.
fn shapes_apart(a: &Shape, b: &Shape, gap: f64) -> bool {
    match (a, b) {
        (Shape::Lines(p), Shape::Lines(q)) => p
            .iter()
            .all(|&(a, b)| q.iter().all(|&(c, d)| segment_distance(a, b, c, d) >= gap)),
        (Shape::Lines(p), &Shape::Circle(c, r)) | (&Shape::Circle(c, r), Shape::Lines(p)) => p
            .iter()
            .all(|&(a, b)| line_apart_from_circle(a, b, c, r, gap)),
        (&Shape::Circle(c, r), &Shape::Circle(e, s)) => {
            let d = (e - c).len();
            d >= r + s + gap || d + r.min(s) + gap <= r.max(s)
        }
    }
}

/// Whether the line from `a` to `b` stays `gap` clear of the circle about `c` of radius `r`:
/// wholly outside it by `gap`, or wholly inside by `gap`.
fn line_apart_from_circle(a: Vec2, b: Vec2, c: Vec2, r: f64, gap: f64) -> bool {
    let nearest = point_segment_distance(c, a, b);
    let farthest = (a - c).len().max((b - c).len());
    nearest >= r + gap || farthest + gap <= r
}

/// The distance between the segments `a`–`b` and `c`–`d`: zero where they cross, else the
/// least of each end's distance to the other segment.
fn segment_distance(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    let side = |p: Vec2, q: Vec2, x: Vec2| (q - p).cross(x - p);
    let (s1, s2) = (side(a, b, c), side(a, b, d));
    let (s3, s4) = (side(c, d, a), side(c, d, b));
    if s1 * s2 < 0.0 && s3 * s4 < 0.0 {
        return 0.0;
    }
    point_segment_distance(a, c, d)
        .min(point_segment_distance(b, c, d))
        .min(point_segment_distance(c, a, b))
        .min(point_segment_distance(d, a, b))
}

/// A point on the loop.
fn a_point(s: &Shape) -> Vec2 {
    match s {
        &Shape::Circle(c, r) => Vec2::new(c.x + r, c.y),
        Shape::Lines(lines) => lines.first().map_or(Vec2::ZERO, |l| l.0),
    }
}

/// Whether `p`, at least the proof's gap from the loop `s`, lies inside it: within the circle,
/// or an odd number of the chain's lines crossed by the ray from `p` along +x.
fn inside(s: &Shape, p: Vec2) -> bool {
    match s {
        &Shape::Circle(c, r) => (p - c).len() < r,
        Shape::Lines(lines) => {
            let mut odd = false;
            for &(a, b) in lines {
                if (a.y > p.y) != (b.y > p.y) {
                    let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
                    if x > p.x {
                        odd = !odd;
                    }
                }
            }
            odd
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    fn square(x: f64, y: f64, s: f64) -> Loop2 {
        Loop2::polygon(&[
            Vec2::new(x, y),
            Vec2::new(x + s, y),
            Vec2::new(x + s, y + s),
            Vec2::new(x, y + s),
        ])
    }

    fn region(outer: Loop2, holes: Vec<Loop2>) -> Region2 {
        Region2 { outer, holes }
    }

    /// A disc less the smaller one that touches it inside ends in a tip at the touch, also where the
    /// two are 0.0001 mm past it and cross; a square less a disc in its middle has none, and two
    /// squares joined at a corner pass that corner twice.
    #[test]
    fn a_region_beside_a_touch_may_touch_itself() {
        let arc = |x: f64, radius: f64, start: f64, sweep: f64| Seg2::Arc {
            center: Vec2::new(x, 0.0),
            radius,
            start,
            sweep,
        };
        let tau = core::f64::consts::TAU;
        let moon = Loop2 {
            segs: vec![arc(0.0, 10.0, 0.0, tau), arc(4.0, 6.0, 0.0, -tau)],
        };
        assert!(may_touch_itself(&region(moon, vec![])));
        // The two cross where they are the same distance from both centres.
        let (big, small, off) = (10.0_f64, 6.0_f64, 4.0001_f64);
        let x = (big * big - small * small + off * off) / (2.0 * off);
        let y = (big * big - x * x).sqrt();
        let (a, b) = (y.det_atan2(x), y.det_atan2(x - off));
        let crossed = Loop2 {
            segs: vec![
                arc(0.0, big, a, tau - 2.0 * a),
                arc(off, small, -b, 2.0 * b - tau),
            ],
        };
        assert!(may_touch_itself(&region(crossed, vec![])));
        let hole = Loop2::circle(Vec2::new(5.0, 5.0), 2.0).reversed();
        assert!(!may_touch_itself(&region(
            square(0.0, 0.0, 10.0),
            vec![hole]
        )));
        let pair = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(5.0, 0.0),
            Vec2::new(5.0, 5.0),
            Vec2::new(10.0, 5.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(5.0, 10.0),
            Vec2::new(5.0, 5.0),
            Vec2::new(0.0, 5.0),
        ]);
        assert!(may_touch_itself(&region(pair, vec![])));
    }

    /// Simple regions of lines and whole circles are proven; a crossing, a hole outside the
    /// outer loop or inside another hole, a boundary nearer than the gap, a fold, a short line,
    /// an open chain and a partial arc are not.
    #[test]
    fn simple_regions_are_proven_and_others_are_not() {
        let gap = simple_region_gap(10.0);
        let hole = Loop2::circle(Vec2::new(5.0, 5.0), 2.0).reversed();
        assert!(proven_simple(&region(square(0.0, 0.0, 10.0), vec![]), gap));
        assert!(proven_simple(
            &region(Loop2::circle(Vec2::new(1.0, 2.0), 3.0), vec![]),
            gap
        ));
        assert!(proven_simple(
            &region(square(0.0, 0.0, 10.0), vec![hole.clone()]),
            gap
        ));
        assert!(proven_simple(
            &region(
                Loop2::circle(Vec2::ZERO, 5.0),
                vec![square(-1.0, -1.0, 2.0).reversed()]
            ),
            gap
        ));
        assert!(proven_simple(
            &region(
                square(0.0, 0.0, 10.0),
                vec![
                    square(1.0, 1.0, 2.0).reversed(),
                    square(5.0, 5.0, 2.0).reversed()
                ]
            ),
            gap
        ));
        // a 48-gon, as a peg is drawn
        let gon: Vec<Vec2> = (0..48)
            .map(|i| {
                let t = f64::from(i) * std::f64::consts::TAU / 48.0;
                Vec2::new(2.0 * t.det_cos(), 2.0 * t.det_sin())
            })
            .collect();
        assert!(proven_simple(&region(Loop2::polygon(&gon), vec![]), gap));
        // a bow tie crosses itself
        let bow = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(0.0, 10.0),
        ]);
        assert!(!proven_simple(&region(bow, vec![]), gap));
        // a hole crossing the outer loop, outside it, inside another hole, too near it
        assert!(!proven_simple(
            &region(
                square(0.0, 0.0, 10.0),
                vec![Loop2::circle(Vec2::new(9.0, 5.0), 2.0)]
            ),
            gap
        ));
        assert!(!proven_simple(
            &region(
                square(0.0, 0.0, 10.0),
                vec![Loop2::circle(Vec2::new(20.0, 5.0), 2.0)]
            ),
            gap
        ));
        assert!(!proven_simple(
            &region(
                square(0.0, 0.0, 10.0),
                vec![square(1.0, 1.0, 6.0), square(2.0, 2.0, 1.0)]
            ),
            gap
        ));
        assert!(!proven_simple(
            &region(
                square(0.0, 0.0, 10.0),
                vec![Loop2::circle(Vec2::new(5.0, 5.0), 5.0 - gap / 2.0)]
            ),
            gap
        ));
        // two sides nearer than the gap: a slot narrower than it
        let slot = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 5.0),
            Vec2::new(5.0, 5.0),
            Vec2::new(5.0, 0.0 + gap / 2.0),
            Vec2::new(4.0, gap / 2.0),
            Vec2::new(4.0, 5.0),
            Vec2::new(0.0, 5.0),
        ]);
        assert!(!proven_simple(&region(slot, vec![]), gap));
        // a spike folding back on itself
        let spike = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(0.0, 1e-6),
            Vec2::new(0.0, 10.0),
        ]);
        assert!(!proven_simple(&region(spike, vec![]), gap));
        // a line shorter than the gap
        let short = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, gap / 2.0),
            Vec2::new(0.0, 10.0),
        ]);
        assert!(!proven_simple(&region(short, vec![]), gap));
        // an open chain
        let mut open = square(0.0, 0.0, 10.0);
        if let Some(Seg2::Line { b, .. }) = open.segs.last_mut() {
            *b = Vec2::new(0.0, 0.5);
        }
        assert!(!proven_simple(&region(open, vec![]), gap));
        // a partial arc is not proven (the solid is checked instead)
        let d = Loop2 {
            segs: vec![
                Seg2::Line {
                    a: Vec2::new(-1.0, 0.0),
                    b: Vec2::new(1.0, 0.0),
                },
                Seg2::Arc {
                    center: Vec2::ZERO,
                    radius: 1.0,
                    start: 0.0,
                    sweep: std::f64::consts::PI,
                },
            ],
        };
        assert!(!proven_simple(&region(d, vec![]), gap));
    }
}
