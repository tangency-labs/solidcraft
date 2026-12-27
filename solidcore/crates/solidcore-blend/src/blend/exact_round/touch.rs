//! Strips of two blends on one plane face that just touch, in closed form: where a whole rim's
//! contact meets the contact of a line, an arc or another rim, and the pieces the contacts are
//! cut into there. The touch is one vertex of both contacts, and the face's boundary runs through
//! it twice (`docs/validity-and-tolerances.md` §4); solidcore-ops' `blend::exact_round::touch` puts
//! that into the body's record.
//!
//! Everything a blend here takes away or adds lies, seen along the plane's normal, over its strip
//! (a rim's in the disc of its contact, a link's no farther from its edge than its contact): so
//! what keeps clear on the plane keeps clear in space, and strips that touch at a point meet in
//! space only on the normal there, where both blends have run out into the plane.
//!
//! Not upstream. The fillet sessions take contacts nearer than their solvers' tolerance for
//! touching (`fillet_executive::session::touching_rails`); here they must meet to a thousandth of
//! the body's tolerance, and anything between that and clear is left to them.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::chain::{curve_at, EdgeShape};
use super::{add, at_most, cross, dot, exceeds, inside_polygon, norm, scale, sub, unit, V3};
use crate::eval::pcurve::segment;
use crate::eval::{Curve, Curve2};

/// The least a contact turns away from the disc it touches, as a fraction of the disc's own
/// turning: contacts nearer to one curve run together over a stretch.
const LEAST_BEND: f64 = 1e-3;
/// How far from square, in radians, the way to an edge's nearest point may be.
const SQUARE: f64 = 1e-9;

/// How a strip lies beside a disc on their plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Room {
    /// Apart.
    Clear,
    /// They touch at this one point.
    Touch(V3),
}

/// The gap `gap` between a disc of `radius` and a curve turning away from it by `bend` (one over
/// a radius, the disc's own included): a touch or not.
fn touches(gap: f64, radius: f64, bend: f64, tol: f64) -> bool {
    at_most(gap.abs(), tol / 1000.0) && exceeds(bend * radius, LEAST_BEND)
}

/// How the disc about `centre` of `radius` lies beside the strip `width` wide along `edge`, a line
/// or an arc of at most a half turn on the disc's plane. Every point of the strip is within
/// `width` of the edge, so the distance from the centre to the edge less both is a bound; it is
/// met where the way to the edge is square to it. `None` where they overlap, come nearer than ten
/// tolerances without touching, or the edge is another curve.
#[must_use]
pub fn beside_edge(
    centre: V3,
    radius: f64,
    edge: &EdgeShape<'_>,
    width: f64,
    tol: f64,
) -> Option<Room> {
    let curve = edge.form.unwrap_or(edge.curve);
    let ends = [
        curve_at(curve, edge.interval[0])?,
        curve_at(curve, edge.interval[1])?,
    ];
    let [a, b] = ends;
    // the edge's point nearest the centre, whether the way there is square to the edge, and how
    // much the strip's side turns towards the disc (below 0: with it)
    let (near, square, turn) = match edge.curve {
        Curve::Line { .. } => {
            let along = sub(b, a);
            let l2 = dot(along, along);
            if !exceeds(l2, 0.0) {
                return None;
            }
            #[allow(clippy::manual_clamp)] // `f64::clamp` is a tracked panic site
            let t = (dot(sub(centre, a), along) / l2).max(0.0).min(1.0);
            let q = add(a, scale(along, t));
            let lean = dot(unit(along)?, unit(sub(centre, q))?).abs();
            (q, at_most(lean, SQUARE), 0.0)
        }
        Curve::Circle { frame, radius: r } => {
            let c = frame.origin;
            let out = unit(sub(centre, c))?;
            let middle = unit(sub(scale(add(a, b), 0.5), c))?;
            let least = dot(unit(sub(a, c))?, middle);
            let turn = if norm(sub(centre, c)) < *r {
                -1.0 / (r - width)
            } else {
                1.0 / (r + width)
            };
            if dot(out, middle) >= least {
                (add(c, scale(out, *r)), true, turn)
            } else {
                let q = if norm(sub(centre, a)) <= norm(sub(centre, b)) {
                    a
                } else {
                    b
                };
                let lean = norm(cross(unit(sub(centre, q))?, unit(sub(q, c))?));
                (q, at_most(lean, SQUARE), turn)
            }
        }
        _ => return None,
    };
    let way = sub(centre, near);
    let gap = norm(way) - width - radius;
    if exceeds(gap, 10.0 * tol.max(1e-7)) {
        return Some(Room::Clear);
    }
    if !square || !touches(gap, radius, 1.0 / radius + turn, tol) {
        return None;
    }
    let at = add(near, scale(unit(way)?, width + 0.5 * gap));
    Some(Room::Touch(at))
}

/// Where two discs side by side on one plane touch; `None` where they do not.
#[must_use]
pub fn discs_touch([c0, c1]: [V3; 2], [r0, r1]: [f64; 2], tol: f64) -> Option<V3> {
    let way = sub(c1, c0);
    let gap = norm(way) - r0 - r1;
    if !touches(gap, r0, 1.0 / r0 + 1.0 / r1, tol) {
        return None;
    }
    Some(add(c0, scale(unit(way)?, r0 + 0.5 * gap)))
}

/// Whether `p` is the vertex at `q` (`true`: within `tol`) or well away from it (`false`: a
/// hundred times that); `None` between, where a piece too short for the vertices' own
/// tolerance would be left.
#[must_use]
pub fn at_vertex(p: V3, q: V3, tol: f64) -> Option<bool> {
    let d = norm(sub(p, q));
    if at_most(d, tol) {
        Some(true)
    } else {
        exceeds(d, 100.0 * tol).then_some(false)
    }
}

/// The parameter at which `edge` (a line, or a circle on its form) passes within `tol` of `p`;
/// `None` where it does not, and for another curve.
#[must_use]
pub fn edge_parameter(edge: &EdgeShape<'_>, p: V3, tol: f64) -> Option<f64> {
    let curve = edge.form.unwrap_or(edge.curve);
    let [lo, hi] = edge.interval;
    let by = |t: f64| Some(at_most(norm(sub(curve_at(curve, t)?, p)), tol));
    let t = match (edge.curve, edge.form) {
        (Curve::Line { start, end }, None) => {
            let along = sub(*end, *start);
            (dot(sub(p, *start), along) / dot(along, along))
                .max(lo)
                .min(hi)
        }
        (Curve::Circle { frame, radius }, Some(Curve::RationalSpline { knots, .. })) => {
            let out = sub(p, frame.origin);
            if !at_most((norm(out) - radius).abs(), tol) {
                return None;
            }
            for t in [lo, hi] {
                if by(t)? {
                    return Some(t);
                }
            }
            // which side of the half-plane through `p` the curve is on, and whether it is on
            // `p`'s side of the axis
            let side = cross(cross(frame.x_axis, frame.y_axis), out);
            let at = |t: f64| {
                let q = sub(curve_at(curve, t)?, frame.origin);
                Some((dot(q, side), dot(q, out) > 0.0))
            };
            let mut bracket = None;
            let (mut from, mut was) = (lo, at(lo)?);
            for i in 1..=64 {
                let t = lo + (hi - lo) * f64::from(i) / 64.0;
                let now = at(t)?;
                if was.1 && now.1 && (was.0 > 0.0) != (now.0 > 0.0) {
                    bracket = Some((from, t, was.0 > 0.0));
                    break;
                }
                (from, was) = (t, now);
            }
            let (mut a, mut b, first) = bracket?;
            for _ in 0..60 {
                let m = 0.5 * (a + b);
                if (at(m)?.0 > 0.0) == first {
                    a = m;
                } else {
                    b = m;
                }
            }
            let t = 0.5 * (a + b);
            // on a knot of the form it is that knot: no piece starts with a sliver of a span
            knots
                .iter()
                .copied()
                .find(|k| at_most((k - t).abs(), 1e-10 * (hi - lo)))
                .unwrap_or(t)
        }
        _ => return None,
    };
    by(t)?.then_some(t)
}

/// The spline's degree on `knots` with `count` control points.
fn degree(knots: &[f64], count: usize) -> Option<usize> {
    knots.len().checked_sub(count + 1).filter(|p| *p > 0)
}

/// `[a, b]` held to the domain of the spline on `knots`: an end past it by rounding is at it.
fn held(knots: &[f64], p: usize, count: usize, [a, b]: [f64; 2]) -> Option<[f64; 2]> {
    let (lo, hi) = (*knots.get(p)?, *knots.get(count)?);
    let slack = 1e-12 * (hi - lo).abs();
    (a >= lo - slack && b <= hi + slack).then(|| [a.max(lo), b.min(hi)])
}

/// The rational form `form` from `span[0]` to `span[1]`, at the same parameters.
#[must_use]
pub fn cut_form(form: &Curve, span: [f64; 2]) -> Option<Curve> {
    let Curve::RationalSpline { knots, homogeneous } = form else {
        return None;
    };
    let p = degree(knots, homogeneous.len())?;
    let [a, b] = held(knots, p, homogeneous.len(), span)?;
    let (knots, homogeneous) = segment(p, knots, homogeneous, a, b).ok()?;
    Some(Curve::RationalSpline { knots, homogeneous })
}

/// The pcurve `c` from `span[0]` to `span[1]`, at the same parameters.
#[must_use]
pub fn cut_pcurve(c: &Curve2, span: [f64; 2]) -> Option<Curve2> {
    let (knots, rows): (&[f64], Vec<[f64; 4]>) = match c {
        Curve2::Spline { knots, points } => (
            knots,
            points.iter().map(|&[u, v]| [u, v, 0.0, 1.0]).collect(),
        ),
        Curve2::RationalSpline { knots, homogeneous } => (
            knots,
            homogeneous
                .iter()
                .map(|&[u, v, w]| [u, v, 0.0, w])
                .collect(),
        ),
    };
    let p = degree(knots, rows.len())?;
    let [a, b] = held(knots, p, rows.len(), span)?;
    let (knots, rows) = segment(p, knots, &rows, a, b).ok()?;
    Some(match c {
        Curve2::Spline { .. } => Curve2::Spline {
            knots,
            points: rows.iter().map(|h| [h[0], h[1]]).collect(),
        },
        Curve2::RationalSpline { .. } => Curve2::RationalSpline {
            knots,
            homogeneous: rows.iter().map(|h| [h[0], h[1], h[3]]).collect(),
        },
    })
}

/// A loop of a plane face as a polygon in the face's (u, v), to tell which of the pieces of a
/// split face another loop lies in.
pub struct Outline {
    points: Vec<[f64; 2]>,
    /// Twice the area it encloses.
    area: f64,
}

impl Outline {
    /// The loop of the pcurves `uses` (each with whether the loop runs along it).
    #[must_use]
    pub fn new(uses: &[(&Curve2, bool)]) -> Option<Outline> {
        let mut points = Vec::new();
        for (c, forward) in uses {
            for i in 0..32 {
                let s = f64::from(i) / 32.0;
                points.push(at_fraction(c, if *forward { s } else { 1.0 - s })?);
            }
        }
        let area = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
            .sum::<f64>()
            .abs();
        Some(Outline { points, area })
    }

    /// Whether it encloses more than `other`.
    #[must_use]
    pub fn larger_than(&self, other: &Outline) -> bool {
        self.area > other.area
    }

    /// Whether the loop of `uses` lies inside: points of each use, none at its ends, where loops
    /// of different pieces share their vertices. `None` where they do not agree.
    #[must_use]
    pub fn holds(&self, uses: &[(&Curve2, bool)]) -> Option<bool> {
        let mut inside = None;
        for (c, _) in uses {
            for s in [0.125, 0.375, 0.625, 0.875] {
                let here = inside_polygon(at_fraction(c, s)?, &self.points);
                if *inside.get_or_insert(here) != here {
                    return None;
                }
            }
        }
        inside
    }
}

/// The point of `c` at the fraction `s` of its interval.
fn at_fraction(c: &Curve2, s: f64) -> Option<[f64; 2]> {
    let [lo, hi] = c.interval()?;
    c.eval((lo + (hi - lo) * s).max(lo).min(hi))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start: V3, end: V3) -> Curve {
        Curve::Line { start, end }
    }

    fn shape(curve: &Curve) -> EdgeShape<'_> {
        EdgeShape {
            curve,
            form: None,
            interval: [0.0, 1.0],
            vertices: [0, 1],
        }
    }

    /// A contact of radius 4 about (5, 5) beside a strip 1 wide along x = 0: they touch at
    /// (1, 5); a hundredth nearer they overlap, a hundredth farther they are clear; and past the
    /// line's end nothing touches.
    #[test]
    fn a_disc_touches_a_strip_at_one_point_or_not_at_all() {
        let wall = line([0.0; 3], [0.0, 10.0, 0.0]);
        let at = |r: f64| beside_edge([5.0, 5.0, 0.0], r, &shape(&wall), 1.0, 1e-6);
        assert_eq!(at(4.0), Some(Room::Touch([1.0, 5.0, 0.0])));
        assert_eq!(at(4.01), None);
        assert_eq!(at(3.99), Some(Room::Clear));
        // near enough to be neither
        assert_eq!(at(4.0 - 1e-6), None);
        let short = line([0.0, 6.0, 0.0], [0.0, 10.0, 0.0]);
        let r = 26f64.sqrt() - 1.0;
        let past = beside_edge([5.0, 5.0, 0.0], r, &shape(&short), 1.0, 1e-6);
        assert_eq!(past, None);
        let two = [[0.0; 3], [8.0, 0.0, 0.0]];
        assert_eq!(discs_touch(two, [4.0; 2], 1e-6), Some([4.0, 0.0, 0.0]));
        assert_eq!(discs_touch(two, [4.0, 3.9], 1e-6), None);
    }

    /// A half circle's form cut at the point 60 degrees round: both pieces keep the circle, their
    /// parameters and the shared point, and so do a pcurve's.
    #[test]
    fn a_contact_is_cut_at_a_point_of_it() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let form = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            homogeneous: vec![
                [2.0, 0.0, 0.0, 1.0],
                [2.0 * w, 2.0 * w, 0.0, w],
                [0.0, 2.0, 0.0, 1.0],
                [-2.0 * w, 2.0 * w, 0.0, w],
                [-2.0, 0.0, 0.0, 1.0],
            ],
        };
        let circle = Curve::Circle {
            frame: crate::eval::Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 2.0,
        };
        let edge = EdgeShape {
            curve: &circle,
            form: Some(&form),
            interval: [0.0, 2.0],
            vertices: [0, 1],
        };
        let p = [1.0, 3f64.sqrt(), 0.0];
        let t = edge_parameter(&edge, p, 1e-9).unwrap();
        assert!(edge_parameter(&edge, [1.0, -3f64.sqrt(), 0.0], 1e-9).is_none());
        // the quarter is the knot itself
        assert_eq!(edge_parameter(&edge, [0.0, 2.0, 0.0], 1e-9), Some(1.0));
        for (span, ends) in [
            ([0.0, t], [[2.0, 0.0, 0.0], p]),
            ([t, 2.0], [p, [-2.0, 0.0, 0.0]]),
        ] {
            let piece = cut_form(&form, span).unwrap();
            for (t, want) in span.into_iter().zip(ends) {
                assert!(norm(sub(curve_at(&piece, t).unwrap(), want)) < 1e-12);
            }
            let middle = curve_at(&piece, 0.5 * (span[0] + span[1])).unwrap();
            assert!((norm(middle) - 2.0).abs() < 1e-12);
        }
        let straight = Curve2::Spline {
            knots: vec![0.0, 0.0, 2.0, 2.0],
            points: vec![[0.0, 3.0], [2.0, 3.0]],
        };
        let piece = cut_pcurve(&straight, [t, 2.0]).unwrap();
        let (start, interval) = (piece.eval(t).unwrap(), piece.interval().unwrap());
        assert_eq!(interval, [t, 2.0]);
        assert!((start[0] - t).abs() < 1e-14 && start[1] == 3.0);
    }
}
