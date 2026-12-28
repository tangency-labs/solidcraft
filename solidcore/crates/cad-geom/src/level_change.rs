//! Parallel planes one wall's mid-surface changes between where the wall steps in thickness: the
//! edges either side of the step, how they face each other, and the flat face between them.

use cad_values::{Loop2, Plane, Seg2, Vec2, Vec3};

use crate::sketch::segs_reach;
use crate::vector::{
    add, cross, distance_along, dot, length, length_squared, reach_along, scaled, sub, unit,
};

/// `point` moved `distance` along the unit direction `along`.
#[must_use]
pub fn moved(point: [f64; 3], along: [f64; 3], distance: f64) -> [f64; 3] {
    add(point, scaled(along, distance))
}

/// How far `point` lies from `plane`, along the plane's normal (its x axis cross its y axis).
#[must_use]
pub fn height_over(plane: &Plane, point: [f64; 3]) -> f64 {
    let axis = |v: Vec3| [v.x, v.y, v.z];
    distance_along(
        point,
        axis(plane.origin),
        cross(axis(plane.x), axis(plane.y)),
    )
}

/// Whether two points lie within `tolerance` of one another.
#[must_use]
pub fn together(a: [f64; 3], b: [f64; 3], tolerance: f64) -> bool {
    length_squared(sub(a, b)) <= tolerance * tolerance
}

/// How far two points lie from one another.
#[must_use]
pub fn gap_between(a: [f64; 3], b: [f64; 3]) -> f64 {
    length(sub(a, b))
}

/// Whether two curves, each read at the same number of points spread evenly along it, are one
/// curve within `tolerance`, whichever way round each runs.
#[must_use]
pub fn same_curve(a: &[[f64; 3]], b: &[[f64; 3]], tolerance: f64) -> bool {
    let near = |(p, q): (&[f64; 3], &[f64; 3])| together(*p, *q, tolerance);
    !a.is_empty()
        && a.len() == b.len()
        && (a.iter().zip(b).all(near) || a.iter().zip(b.iter().rev()).all(near))
}

/// Whether two straight edges are parallel, neither end of either turned more than `tolerance`
/// off the other's direction, and run beside one another for more than `tolerance`.
#[must_use]
pub fn side_by_side(a: [[f64; 3]; 2], b: [[f64; 3]; 2], tolerance: f64) -> bool {
    let Some(along) = unit(sub(a[1], a[0])) else {
        return false;
    };
    let run = sub(b[1], b[0]);
    let off = sub(run, scaled(along, dot(run, along)));
    if length_squared(off) > tolerance * tolerance {
        return false;
    }
    let (s, t) = (
        distance_along(b[0], a[0], along),
        distance_along(b[1], a[0], along),
    );
    let length = distance_along(a[1], a[0], along);
    s.max(t).min(length) - s.min(t).max(0.0) > tolerance
}

/// The stretch two edges running [`side_by_side`] have in common, read on each: `a`'s part and
/// `b`'s, both from the end `a` starts at. `None` when `a` has no length.
#[must_use]
pub fn common_stretch(a: [[f64; 3]; 2], b: [[f64; 3]; 2]) -> Option<[[[f64; 3]; 2]; 2]> {
    let along = unit(sub(a[1], a[0]))?;
    let place = |p: [f64; 3]| distance_along(p, a[0], along);
    let (s, t) = (place(b[0]), place(b[1]));
    let (lo, hi) = (s.min(t).max(0.0), s.max(t).min(place(a[1])));
    let on_b = |at: f64| moved(b[0], along, at - s);
    Some([
        [moved(a[0], along, lo), moved(a[0], along, hi)],
        [on_b(lo), on_b(hi)],
    ])
}

/// Edges `a` and `b`, running [`side_by_side`], as the two ends of what lies between them: where
/// `own` says so of an end, the two edges' own ends there (a corner of what lies between runs from
/// one to the other), else as far as both edges go ([`common_stretch`]). Both read from the end `a`
/// starts at. `None` when no more than `tolerance` is left of either.
#[must_use]
pub fn stretch_between(
    a: [[f64; 3]; 2],
    b: [[f64; 3]; 2],
    own: [bool; 2],
    tolerance: f64,
) -> Option<[[[f64; 3]; 2]; 2]> {
    let along = unit(sub(a[1], a[0]))?;
    let b = if dot(sub(b[1], b[0]), along) < 0.0 {
        [b[1], b[0]]
    } else {
        b
    };
    let [mut on_a, mut on_b] = common_stretch(a, b)?;
    if own[0] {
        (on_a[0], on_b[0]) = (a[0], b[0]);
    }
    if own[1] {
        (on_a[1], on_b[1]) = (a[1], b[1]);
    }
    let long = |e: [[f64; 3]; 2]| distance_along(e[1], e[0], along) > tolerance;
    (long(on_a) && long(on_b)).then_some([on_a, on_b])
}

/// Whether two curves, each read at points in order along it, run beside one another over some of
/// their length: a point of one, not an end, whose nearest point on the other is not an end either.
/// Any curve runs beside a closed one.
#[must_use]
pub fn abreast(a: &[[f64; 3]], b: &[[f64; 3]], tolerance: f64) -> bool {
    let inner = |c: &[[f64; 3]], other: &[[f64; 3]]| {
        c.iter()
            .skip(1)
            .take(c.len().saturating_sub(2))
            .any(|p| nearest_inside(other, *p, tolerance))
    };
    inner(a, b) || inner(b, a)
}

/// Whether the point nearest `at` on the curve read at `points` is no end of it, or the curve is
/// closed.
fn nearest_inside(points: &[[f64; 3]], at: [f64; 3], tolerance: f64) -> bool {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return false;
    };
    if points.len() > 2 && together(*first, *last, tolerance) {
        return true;
    }
    points
        .iter()
        .zip(points.iter().skip(1))
        .filter_map(|(p, q)| {
            let along = unit(sub(*q, *p))?;
            let t = distance_along(at, *p, along).clamp(0.0, distance_along(*q, *p, along));
            let on = moved(*p, along, t);
            Some((length_squared(sub(at, on)), on))
        })
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .is_some_and(|(_, on)| !together(on, *first, tolerance) && !together(on, *last, tolerance))
}

/// Whether `p` and `q` lie as far along straight `edge` as one another, within `tolerance`, however
/// far beside it.
#[must_use]
pub fn level_with(edge: [[f64; 3]; 2], p: [f64; 3], q: [f64; 3], tolerance: f64) -> bool {
    unit(sub(edge[1], edge[0])).is_some_and(|along| distance_along(p, q, along).abs() <= tolerance)
}

/// Whether outlines `a` and `b` are sure to have nothing in common, not even where they touch: the
/// boxes that hold them ([`segs_reach`]) stand apart. An outline that has no box may reach
/// anywhere, so it is never sure to; one of no segments holds nothing.
#[must_use]
pub fn outlines_apart(a: &Loop2, b: &Loop2) -> bool {
    if a.segs.is_empty() || b.segs.is_empty() {
        return true;
    }
    let (Some((a0, a1)), Some((b0, b1))) = (segs_reach(&a.segs, 0.0), segs_reach(&b.segs, 0.0))
    else {
        return false;
    };
    a1.x < b0.x || b1.x < a0.x || a1.y < b0.y || b1.y < a0.y
}

/// The least and the greatest height of `points` over `at` along the unit direction `up`; `None`
/// for no points. Read from `at`, a point near them, so that nothing is lost far from the origin.
fn heights(points: &[[f64; 3]], at: [f64; 3], up: [f64; 3]) -> Option<[f64; 2]> {
    let from_there: Vec<[f64; 3]> = points.iter().map(|p| sub(*p, at)).collect();
    reach_along(&from_there, up).map(|r| [r.near, r.far])
}

/// Whether `points`, those of a face's edges, lie on one level of a wall: no two of them further
/// apart along the unit direction `up` than `tolerance`. `at` is a point near them.
#[must_use]
pub fn on_one_level(points: &[[f64; 3]], at: [f64; 3], up: [f64; 3], tolerance: f64) -> bool {
    points.is_empty() || heights(points, at, up).is_some_and(|[lo, hi]| hi - lo <= tolerance)
}

/// Whether every one of `points` lies within `half` of the plane through `at` square to the unit
/// direction `up`.
#[must_use]
pub fn within_height(points: &[[f64; 3]], at: [f64; 3], up: [f64; 3], half: f64) -> bool {
    points.is_empty() || heights(points, at, up).is_some_and(|[lo, hi]| -half <= lo && hi <= half)
}

/// Whether a face with edges through `points` rises along the unit direction `up` from `at`, a
/// point of it (else it falls). `None` when it does both or neither by more than `tolerance`.
#[must_use]
pub fn rises_from(points: &[[f64; 3]], at: [f64; 3], up: [f64; 3], tolerance: f64) -> Option<bool> {
    let [lo, hi] = heights(points, at, up)?;
    match (lo < -tolerance, hi > tolerance) {
        (true, false) => Some(false),
        (false, true) => Some(true),
        _ => None,
    }
}

/// Whether a face with the unit `normals` stands square to a wall with the unit normal `up`: over
/// a height of `height` it leans by no more than `tolerance` at any of them.
#[must_use]
pub fn stands_square(normals: &[[f64; 3]], up: [f64; 3], height: f64, tolerance: f64) -> bool {
    normals
        .iter()
        .all(|n| dot(*n, up).abs() * height <= tolerance)
}

/// The far ends of those of `edges`, one face's, that start or end at one of `from`: where a walk
/// along one edge of the face leads from there. Each once, so that a walk over many faces keeps no
/// more points than a face has ends of edges.
#[must_use]
pub fn along_one_edge(from: &[[f64; 3]], edges: &[[[f64; 3]; 2]], tolerance: f64) -> Vec<[f64; 3]> {
    let mut out: Vec<[f64; 3]> = Vec::new();
    for [s, t] in edges {
        for p in from {
            let far = if together(*s, *p, tolerance) {
                *t
            } else if together(*t, *p, tolerance) {
                *s
            } else {
                continue;
            };
            if !out.contains(&far) {
                out.push(far);
            }
        }
    }
    out
}

/// Whether `at` lies on the straight line through `edge`'s ends, within `tolerance`.
#[must_use]
pub fn on_line(edge: [[f64; 3]; 2], at: [f64; 3], tolerance: f64) -> bool {
    let Some(along) = unit(sub(edge[1], edge[0])) else {
        return false;
    };
    let v = sub(at, edge[0]);
    length_squared(sub(v, scaled(along, dot(v, along)))) <= tolerance * tolerance
}

/// Whether those of `lines` that lie along straight `side` reach from one end of it to the other,
/// within `tolerance`; what is missing between two of them is not looked at.
#[must_use]
pub fn spanned_by(side: [[f64; 3]; 2], lines: &[[[f64; 3]; 2]], tolerance: f64) -> bool {
    let Some(along) = unit(sub(side[1], side[0])) else {
        return false;
    };
    let place = |p: [f64; 3]| distance_along(p, side[0], along);
    let on = lines
        .iter()
        .filter(|l| l.iter().all(|p| on_line(side, *p, tolerance)));
    let (lo, hi) = on
        .flatten()
        .map(|p| place(*p))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
            (lo.min(t), hi.max(t))
        });
    lo <= tolerance && hi >= place(side[1]) - tolerance
}

/// Whether `at` lies on the curve read at `points` in order along it: within `tolerance` and the
/// little an arc of up to a full turn, read at 64 points or more, stands off its chords (an
/// eightieth of one).
#[must_use]
pub fn on_curve(points: &[[f64; 3]], at: [f64; 3], tolerance: f64) -> bool {
    points.iter().zip(points.iter().skip(1)).any(|(p, q)| {
        let run = sub(*q, *p);
        let Some(along) = unit(run) else {
            return together(*p, at, tolerance);
        };
        let length = dot(run, along);
        let t = distance_along(at, *p, along).clamp(0.0, length);
        together(moved(*p, along, t), at, tolerance + 0.02 * length)
    })
}

/// The line from the first end of `a` to the farthest end of `b`, two stretches of one straight
/// line in any order and either way round. `None` when they are not on one line within
/// `tolerance`.
#[must_use]
pub fn as_one(a: [[f64; 3]; 2], b: [[f64; 3]; 2], tolerance: f64) -> Option<[[f64; 3]; 2]> {
    let along = unit(sub(a[1], a[0]))?;
    if !b.iter().all(|p| on_line(a, *p, tolerance)) {
        return None;
    }
    let place = |p: [f64; 3]| distance_along(p, a[0], along);
    let ends = [a[0], a[1], b[0], b[1]].map(place);
    let lo = ends.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = ends.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Some([moved(a[0], along, lo), moved(a[0], along, hi)])
}

/// Where straight `edge` of a sheet's outline has gone when the outline's corners `before` became
/// `after`, sides beside it having moved: the same line, each end that was a corner carried to the
/// end of the side now there. An edge on no side of `before` (a hole's) stays as it is. `None`
/// when no side of `after` lies along it any more.
#[must_use]
pub fn edge_after(
    edge: [[f64; 3]; 2],
    before: &[[f64; 3]],
    after: &[[f64; 3]],
    tolerance: f64,
) -> Option<[[f64; 3]; 2]> {
    let along = unit(sub(edge[1], edge[0]))?;
    let length = distance_along(edge[1], edge[0], along);
    // What the sides on the edge's line cover of it, end to end.
    let covered = |corners: &[[f64; 3]]| -> Option<[f64; 2]> {
        let on = |p: [f64; 3]| {
            let v = sub(p, edge[0]);
            let t = dot(v, along);
            (length_squared(sub(v, scaled(along, t))) <= tolerance * tolerance).then_some(t)
        };
        let next = corners.iter().skip(1).chain(corners.first());
        corners
            .iter()
            .zip(next)
            .filter_map(|(p, q)| Some((on(*p)?, on(*q)?)))
            .map(|(s, t)| [s.min(t), s.max(t)])
            .filter(|[lo, hi]| hi.min(length) - lo.max(0.0) > tolerance)
            .reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
    };
    let Some(was) = covered(before) else {
        return Some(edge);
    };
    let now = covered(after)?;
    let start = if was[0].abs() <= tolerance {
        now[0]
    } else {
        now[0].max(0.0)
    };
    let end = if (was[1] - length).abs() <= tolerance {
        now[1]
    } else {
        now[1].min(length)
    };
    (end - start > tolerance).then(|| [moved(edge[0], along, start), moved(edge[0], along, end)])
}

/// The flat face between parallel straight edges `a` and `b`: its plane and its outline there,
/// the corners in the order `a`'s two ends, then `b`'s from the far one back. `None` when the two
/// lie on one line within `tolerance`, or either has no length: there is nothing between them.
#[must_use]
pub fn face_between(
    a: [[f64; 3]; 2],
    b: [[f64; 3]; 2],
    tolerance: f64,
) -> Option<(Plane, [[f64; 3]; 4])> {
    let x = unit(sub(a[1], a[0]))?;
    let b = if dot(sub(b[1], b[0]), x) < 0.0 {
        [b[1], b[0]]
    } else {
        b
    };
    let v = sub(b[0], a[0]);
    let across = sub(v, scaled(x, dot(v, x)));
    if length_squared(across) <= tolerance * tolerance {
        return None;
    }
    let y = unit(across)?;
    let v3 = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let plane = Plane {
        origin: v3(a[0]),
        x: v3(x),
        y: v3(y),
    };
    Some((plane, [a[0], a[1], b[1], b[0]]))
}

/// Outline `corners` with a corner added wherever one of `at` lies on a side of it, more than
/// `tolerance` from both ends: the outline is the same, its sides cut there.
#[must_use]
pub fn cut_at(corners: &[[f64; 3]], at: &[[f64; 3]], tolerance: f64) -> Vec<[f64; 3]> {
    let mut out = Vec::new();
    let next = corners.iter().skip(1).chain(corners.first());
    for (p, q) in corners.iter().zip(next) {
        out.push(*p);
        let Some(along) = unit(sub(*q, *p)) else {
            continue;
        };
        let length = distance_along(*q, *p, along);
        let mut cuts: Vec<f64> = at
            .iter()
            .filter_map(|c| {
                let t = distance_along(*c, *p, along);
                (t > tolerance
                    && t < length - tolerance
                    && together(moved(*p, along, t), *c, tolerance))
                .then_some(t)
            })
            .collect();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() <= tolerance);
        out.extend(cuts.into_iter().map(|t| moved(*p, along, t)));
    }
    out
}

/// Loop `lp` read in other coordinates of a parallel plane: `origin`, `x` and `y` are where
/// (0, 0), (1, 0) and (0, 1) lie there. The two frames may face opposite ways; the loop then turns
/// the other way round.
#[must_use]
pub fn loop_in(lp: &Loop2, origin: Vec2, x: Vec2, y: Vec2) -> Loop2 {
    let (ux, uy) = (
        Vec2::new(x.x - origin.x, x.y - origin.y),
        Vec2::new(y.x - origin.x, y.y - origin.y),
    );
    let map = |p: Vec2| {
        Vec2::new(
            origin.x + ux.x * p.x + uy.x * p.y,
            origin.y + ux.y * p.x + uy.y * p.y,
        )
    };
    let turned = ux.x * uy.y - ux.y * uy.x < 0.0;
    let segs = lp
        .segs
        .iter()
        .map(|s| match s {
            Seg2::Line { a, b } => Seg2::Line {
                a: map(*a),
                b: map(*b),
            },
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                // Where angle 0 points in the new coordinates; a mirrored frame turns the other way.
                let zero = crate::det::atan2(ux.y, ux.x);
                let (start, sweep) = if turned {
                    (zero - start, -sweep)
                } else {
                    (zero + start, *sweep)
                };
                Seg2::Arc {
                    center: map(*center),
                    radius: *radius,
                    start,
                    sweep,
                }
            }
            Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
                p0: map(*p0),
                p1: map(*p1),
                p2: map(*p2),
                p3: map(*p3),
            },
            Seg2::Conic { a, apex, b, w } => Seg2::Conic {
                a: map(*a),
                apex: map(*apex),
                b: map(*b),
                w: *w,
            },
            Seg2::Bezier { n, p } => Seg2::Bezier {
                n: *n,
                p: p.map(map),
            },
        })
        .collect();
    Loop2 { segs }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGE: [[f64; 3]; 2] = [[50.0, 0.0, 2.0], [50.0, 60.0, 2.0]];

    #[test]
    fn stretches_of_one_line_span_a_side_and_join() {
        let part = |a: f64, b: f64| [[50.0, a, 2.0], [50.0, b, 2.0]];
        // Two stretches with 3 missing between them reach both ends of the 60 long edge.
        assert!(spanned_by(EDGE, &[part(31.5, 60.0), part(28.5, 0.0)], 1e-4));
        assert!(!spanned_by(EDGE, &[part(0.0, 28.5)], 1e-4));
        assert!(!spanned_by(
            EDGE,
            &[[[51.0, 0.0, 2.0], [51.0, 60.0, 2.0]]],
            1e-4
        ));
        assert_eq!(as_one(part(0.0, 28.5), part(60.0, 31.5), 1e-4), Some(EDGE));
        assert_eq!(
            as_one(EDGE, [[51.0, 0.0, 2.0], [51.0, 9.0, 2.0]], 1e-4),
            None
        );
    }

    #[test]
    fn a_point_of_a_circle_lies_on_its_64_chords() {
        // Halfway between two of the points it stands r (1 - cos(pi / 64)) = 0.0012 r off the
        // chord, under a fiftieth of the chord's 0.098 r.
        let at = |k: f64| {
            let (sin, cos) = crate::det::sin_cos(k * std::f64::consts::TAU / 64.0);
            [10.0 * cos, 10.0 * sin, 0.0]
        };
        let circle: Vec<[f64; 3]> = (0..=64u32).map(|k| at(f64::from(k))).collect();
        assert!(on_curve(&circle, at(7.5), 1e-6));
        assert!(!on_curve(&circle, [9.5, 0.0, 0.0], 1e-6));
    }

    #[test]
    fn edges_run_side_by_side_when_parallel_and_past_one_another() {
        let beside = |a: f64, b: f64| [[55.0, a, 1.0], [55.0, b, 1.0]];
        assert!(side_by_side(EDGE, beside(0.0, 60.0), 1e-4));
        assert!(
            side_by_side(EDGE, beside(60.0, 0.0), 1e-4),
            "either way round"
        );
        assert!(side_by_side(EDGE, beside(40.0, 90.0), 1e-4));
        assert!(
            !side_by_side(EDGE, beside(60.0, 90.0), 1e-4),
            "end to end only"
        );
        assert!(
            !side_by_side(EDGE, [[55.0, 0.0, 1.0], [56.0, 60.0, 1.0]], 1e-4),
            "turned"
        );
        assert!(!side_by_side([EDGE[0], EDGE[0]], EDGE, 1e-4), "no length");
        // What they have in common, each on its own line, from where the first starts.
        let [a, b] = common_stretch(EDGE, beside(90.0, 40.0)).unwrap();
        assert!(
            together(a[0], [50.0, 40.0, 2.0], 1e-12) && together(a[1], [50.0, 60.0, 2.0], 1e-12)
        );
        assert!(
            together(b[0], [55.0, 40.0, 1.0], 1e-12) && together(b[1], [55.0, 60.0, 1.0], 1e-12)
        );
    }

    #[test]
    fn what_lies_between_two_edges_ends_with_both_or_at_its_own_corners() {
        // 40 of the 60 long edge has the other beside it, whichever way that one runs.
        let short = [[55.0, 40.0, 1.0], [55.0, 0.0, 1.0]];
        let ends = |own| {
            let [a, b] = stretch_between(EDGE, short, own, 1e-4).unwrap();
            [a[0][1], a[1][1], b[0][1], b[1][1]]
        };
        assert_eq!(ends([false, false]), [0.0, 40.0, 0.0, 40.0]);
        assert_eq!(ends([false, true]), [0.0, 60.0, 0.0, 40.0]);
        // End to end, nothing lies between them.
        let past = [[55.0, 60.0, 1.0], [55.0, 90.0, 1.0]];
        assert_eq!(stretch_between(EDGE, past, [false, false], 1e-4), None);
    }

    #[test]
    fn arcs_about_one_centre_run_abreast_only_where_both_turn() {
        let arc = |r: f64, from: f64, to: f64| -> Vec<[f64; 3]> {
            (0..=16u32)
                .map(|k| {
                    let turn = from + (to - from) * f64::from(k) / 16.0;
                    let (sin, cos) = crate::det::sin_cos(turn);
                    [r * cos, r * sin, 0.0]
                })
                .collect()
        };
        assert!(abreast(&arc(10.0, 0.0, 1.5), &arc(11.0, 1.0, 2.5), 1e-6));
        assert!(!abreast(&arc(10.0, 0.0, 1.5), &arc(11.0, 1.5, 3.0), 1e-6));
        // One runs along a whole circle wherever the circle starts.
        let circle = arc(10.0, 0.0, std::f64::consts::TAU);
        assert!(abreast(&arc(10.0, -0.2, 0.2), &circle, 1e-6));
    }

    #[test]
    fn outlines_whose_boxes_meet_are_not_sure_to_be_apart() {
        let rect = |x: f64| {
            Loop2::polygon(&[
                Vec2::new(x, 0.0),
                Vec2::new(x + 2.0, 0.0),
                Vec2::new(x + 2.0, 2.0),
                Vec2::new(x, 2.0),
            ])
        };
        assert!(outlines_apart(&rect(0.0), &rect(2.5)));
        assert!(!outlines_apart(&rect(0.0), &rect(2.0)));
        // A circle of radius 1 about (4, 1) reaches x = 3.
        let circle = Loop2::circle(Vec2::new(4.0, 1.0), 1.0);
        assert!(outlines_apart(&rect(0.5), &circle));
        assert!(!outlines_apart(&rect(1.5), &circle));
    }

    #[test]
    fn an_outline_that_leaves_its_control_points_box_is_not_sure_to_be_apart() {
        // A conic of weight -1/2 over (0, 0), (1, 1), (2, 0) is at (a - apex + b) / 1 = (1, -1)
        // halfway: below its control points, and on the square from y = -2 to -0.5.
        let conic = |w: f64| Loop2 {
            segs: vec![Seg2::Conic {
                a: Vec2::new(0.0, 0.0),
                apex: Vec2::new(1.0, 1.0),
                b: Vec2::new(2.0, 0.0),
                w,
            }],
        };
        let below = Loop2::polygon(&[
            Vec2::new(0.0, -2.0),
            Vec2::new(2.0, -2.0),
            Vec2::new(2.0, -0.5),
            Vec2::new(0.0, -0.5),
        ]);
        assert!(!outlines_apart(&conic(-0.5), &below));
        assert!(!outlines_apart(&below, &conic(-0.5)));
        assert!(outlines_apart(&conic(0.5), &below));
        // Nothing is read from an outline that isn't finite; one of no segments holds nothing.
        assert!(!outlines_apart(&conic(f64::NAN), &below));
        assert!(outlines_apart(&Loop2 { segs: Vec::new() }, &below));
    }

    /// The corners of a face that leans from (0, 0, 4) to (3, 0, 0), 10 wide, a million from the
    /// origin.
    fn leaning() -> [[f64; 3]; 4] {
        [
            [1e6, 0.0, 4.0],
            [1e6, 10.0, 4.0],
            [1e6 + 3.0, 10.0, 0.0],
            [1e6 + 3.0, 0.0, 0.0],
        ]
    }

    #[test]
    fn a_face_is_on_one_level_when_its_heights_differ_by_no_more_than_the_tolerance() {
        let up = [0.0, 0.0, 1.0];
        let top = [[0.0, 0.0, 4.0], [5.0, 0.0, 4.0], [5.0, 5.0, 4.5]];
        // 0.5 between the lowest and the highest, wherever it is read from.
        for at in [[0.0; 3], [0.0, 0.0, 4.0], [9.0, 9.0, 7.0]] {
            assert!(on_one_level(&top, at, up, 0.5));
            assert!(!on_one_level(&top, at, up, 0.25));
        }
        // 3 apart along x.
        assert!(!on_one_level(
            &leaning(),
            [1e6, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            2.75
        ));
        assert!(on_one_level(
            &leaning(),
            [1e6, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            3.0
        ));
        assert!(on_one_level(&[], [0.0; 3], up, 0.0));
    }

    #[test]
    fn points_are_within_a_height_on_both_sides_of_the_plane() {
        let up = [0.0, 0.0, 1.0];
        // From z = 0 to 4: 2 either way of z = 2, and 1 and 3 of z = 1.
        assert!(within_height(&leaning(), [1e6, 0.0, 2.0], up, 2.0));
        assert!(!within_height(&leaning(), [1e6, 0.0, 1.0], up, 2.0));
        assert!(!within_height(&leaning(), [1e6, 0.0, 3.0], up, 2.0));
        assert!(within_height(&[], [0.0; 3], up, 0.0));
    }

    #[test]
    fn a_face_rises_or_falls_from_its_edge_or_neither() {
        let up = [0.0, 0.0, 1.0];
        let from = |z: f64, tolerance: f64| rises_from(&leaning(), [1e6, 5.0, z], up, tolerance);
        assert_eq!(from(4.0, 0.5), Some(false), "down from its upper edge");
        assert_eq!(from(0.0, 0.5), Some(true), "up from its lower edge");
        assert_eq!(from(2.0, 0.5), None, "both ways from its middle");
        assert_eq!(from(4.0, 4.0), None, "neither, by more than 4");
        assert_eq!(rises_from(&[], [0.0; 3], up, 0.5), None);
    }

    #[test]
    fn a_face_stands_square_when_it_leans_little_over_its_height() {
        // The face leaning 3 over 4 has the normal (4, 0, 3) / 5: over a height of 2 the lean
        // reads 2 x 3 / 5 = 1.2.
        let (up, normals) = ([0.0, 0.0, 1.0], [[1.0, 0.0, 0.0], [0.8, 0.0, 0.6]]);
        assert!(stands_square(&normals[..1], up, 2.0, 0.0));
        assert!(stands_square(&normals, up, 2.0, 1.25));
        assert!(!stands_square(&normals, up, 2.0, 1.125));
        // Whichever way it leans.
        assert!(!stands_square(&[[0.8, 0.0, -0.6]], up, 2.0, 1.125));
    }

    #[test]
    fn a_walk_over_many_triangles_keeps_each_point_once() {
        // A slope in triangles between two lines: corner k is at (k mod 2, k), and triangle k has
        // the corners k, k + 1 and k + 2. From corner 0, an edge of each triangle in turn leads to
        // 1 and 2, then to 1, 2 and 3, then to 2, 3 and 4, and so on.
        let corner = |k: u32| [f64::from(k % 2), f64::from(k), 0.0];
        let mut reached = vec![corner(0)];
        for k in 0..16 {
            let [a, b, c] = [corner(k), corner(k + 1), corner(k + 2)];
            reached = along_one_edge(&reached, &[[a, b], [b, c], [c, a]], 1e-6);
            assert!(reached.len() <= 3, "triangle {k}: {}", reached.len());
        }
        reached.sort_by(|p, q| p[1].total_cmp(&q[1]));
        assert_eq!(reached, [corner(15), corner(16), corner(17)]);
        // Nothing leads on from a point on none of the edges.
        assert!(along_one_edge(&[[5.0; 3]], &[[corner(0), corner(1)]], 1e-6).is_empty());
    }

    #[test]
    fn a_box_of_3_4_12_has_corners_13_apart() {
        assert!((gap_between([1.0; 3], [4.0, 5.0, 13.0]) - 13.0).abs() < 1e-12);
        assert!(gap_between([1.0; 3], [1.0; 3]).abs() < 1e-12);
    }

    #[test]
    fn points_are_level_however_far_beside_the_edge_they_lie() {
        assert!(level_with(EDGE, [50.0, 40.0, 4.0], [54.0, 40.0, 2.0], 1e-9));
        assert!(!level_with(
            EDGE,
            [50.0, 40.0, 4.0],
            [54.0, 41.0, 2.0],
            1e-9
        ));
        assert!(!level_with([EDGE[0], EDGE[0]], EDGE[0], EDGE[0], 1e-9));
    }

    #[test]
    fn an_edge_follows_the_corners_its_outline_moved() {
        // The side at x = 50 of a rectangle whose side at y = 0 moved to y = -1.
        let before = [
            [0.0, 0.0, 2.0],
            [50.0, 0.0, 2.0],
            [50.0, 60.0, 2.0],
            [0.0, 60.0, 2.0],
        ];
        let mut after = before;
        after[0][1] = -1.0;
        after[1][1] = -1.0;
        let got = edge_after(EDGE, &before, &after, 1e-4).unwrap();
        assert!(together(got[0], [50.0, -1.0, 2.0], 1e-12) && together(got[1], EDGE[1], 1e-12));
        // Only part of the side: an end inside it stays, one at its corner goes along.
        let part = [EDGE[0], [50.0, 20.0, 2.0]];
        let got = edge_after(part, &before, &after, 1e-4).unwrap();
        assert!(together(got[0], [50.0, -1.0, 2.0], 1e-12) && together(got[1], part[1], 1e-12));
        // On no side of the outline (a hole's edge): where it was.
        let hole = [[20.0, 10.0, 2.0], [20.0, 30.0, 2.0]];
        assert_eq!(edge_after(hole, &before, &after, 1e-4), Some(hole));
        // The side is gone.
        let gone = [
            [0.0, 0.0, 2.0],
            [40.0, 0.0, 2.0],
            [40.0, 60.0, 2.0],
            [0.0, 60.0, 2.0],
        ];
        assert_eq!(edge_after(EDGE, &before, &gone, 1e-4), None);
    }

    #[test]
    fn the_face_between_two_edges_leans_with_them() {
        // From (50, z 2) to (55, z 1) over 60: 60 x sqrt(5^2 + 1^2), whichever way b runs.
        for b in [
            [[55.0, 0.0, 1.0], [55.0, 60.0, 1.0]],
            [[55.0, 60.0, 1.0], [55.0, 0.0, 1.0]],
        ] {
            let (plane, corners) = face_between(EDGE, b, 1e-4).unwrap();
            assert!(
                corners
                    .iter()
                    .all(|c| height_over(&plane, *c).abs() < 1e-12)
            );
            let area = crate::vector::length(cross(
                sub(corners[1], corners[0]),
                sub(corners[3], corners[0]),
            ));
            assert!((area - 60.0 * 26.0_f64.sqrt()).abs() < 1e-9, "{area}");
        }
        assert!(
            face_between(EDGE, EDGE, 1e-4).is_none(),
            "nothing between an edge and itself"
        );
    }

    #[test]
    fn an_outline_is_cut_only_inside_its_sides() {
        let square = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
        ];
        let at = [
            [7.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [5.0, 5.0, 0.0],
        ];
        let cut = cut_at(&square, &at, 1e-4);
        assert_eq!(cut.len(), 6);
        assert!(
            together(cut[1], [3.0, 0.0, 0.0], 1e-12) && together(cut[2], [7.0, 0.0, 0.0], 1e-12)
        );
    }

    #[test]
    fn a_loop_read_in_a_turned_or_mirrored_frame_keeps_its_points() {
        let quarter = Seg2::Arc {
            center: Vec2::new(1.0, 2.0),
            radius: 3.0,
            start: 0.25,
            sweep: 1.5,
        };
        let end = |s: &Seg2, t: f64| match s {
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let (sin, cos) = crate::det::sin_cos(start + sweep * t);
                Vec2::new(center.x + radius * cos, center.y + radius * sin)
            }
            _ => unreachable!("an arc stays an arc"),
        };
        let lp = Loop2 {
            segs: vec![quarter],
        };
        // A quarter turn, and the same mirrored: (x, y) goes to (5 - y, x) and to (5 + y, x).
        for side in [-1.0, 1.0] {
            let to = |p: Vec2| Vec2::new(5.0 + side * p.y, p.x);
            let out = loop_in(
                &lp,
                to(Vec2::new(0.0, 0.0)),
                to(Vec2::new(1.0, 0.0)),
                to(Vec2::new(0.0, 1.0)),
            );
            for t in [0.0, 0.5, 1.0] {
                let (want, got) = (to(end(&quarter, t)), end(&out.segs[0], t));
                assert!(
                    (want.x - got.x).abs() < 1e-12 && (want.y - got.y).abs() < 1e-12,
                    "{side} {t}"
                );
            }
        }
    }
}
