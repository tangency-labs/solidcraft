//! The point of an edge a flat view shows nearest a point of the view: where a drawing note's
//! leader ends when it takes the nearest place on its edge (#44663). It answers with the point of
//! the edge itself, not with its place on the paper.
//!
//! A circle or an arc is read exactly, on the ellipse the view shows it as
//! ([`crate::ellipse_distance`]), so on a circle seen from the front the leader runs along a
//! radius. Seen edge-on, and any other edge, it is read on the polyline drawn for the edge.

use std::f64::consts::TAU;

use cad_values::{Vec2, Vec3};

use crate::ellipse_distance::{Ellipse, Target, closest_within};
use crate::polyline::polyline_nearest_seen;
use crate::vec_geom::Vec3Geom;

/// How flat a circle is seen, its narrow way over its wide one, before it counts as edge-on.
const EDGE_ON: f64 = 1e-6;
/// The most splits of the search on an arc, far more than it takes unless all of the arc is almost
/// equally near, as from close to its centre. Stopped there it gives the nearest point of the arc it
/// has found, its ends looked at too.
const SPLITS: usize = 8192;

/// An edge, as the polyline drawn for it and, for a circle or an arc, its exact curve.
#[derive(Clone, Debug, PartialEq)]
pub struct SeenEdge {
    line: Vec<Vec3>,
    round: Option<Round>,
}

/// A circle, or the arc of one from `ring.at(0)` on through `angle` radians. A placement can turn or
/// mirror it: the ring's two ways round are all there is to it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Round {
    ring: Ellipse,
    angle: f64,
}

impl SeenEdge {
    /// The edge drawn as `line`.
    #[must_use]
    pub fn new(line: Vec<Vec3>) -> SeenEdge {
        SeenEdge { line, round: None }
    }

    /// The same edge as the arc round `center` from `start`, `angle` radians about the unit `axis`
    /// by the right hand (a whole turn for a circle), each point where `placed` puts it. It stays
    /// as it was for numbers that make no arc.
    #[must_use]
    pub fn with_arc(
        mut self,
        center: Vec3,
        axis: Vec3,
        start: Vec3,
        angle: f64,
        placed: impl Fn(Vec3) -> Vec3,
    ) -> SeenEdge {
        let u = start - center;
        let ring = moved(
            Ellipse {
                center,
                u,
                v: axis.cross(u),
            },
            placed,
        );
        let finite = ring.center.is_finite() && ring.u.is_finite() && ring.v.is_finite();
        if finite && angle.is_finite() && angle > 0.0 {
            self.round = Some(Round {
                ring,
                angle: angle.min(TAU),
            });
        }
        self
    }

    /// The point of the edge that a view shows nearest `to`, where `seen` says where the view shows
    /// a point (a flat view: `seen` keeps lines straight and evenly spaced). `None` for an edge
    /// with no points.
    #[must_use]
    pub fn nearest(&self, seen: impl Fn(Vec3) -> Vec2, to: Vec2) -> Option<Vec3> {
        let flat = |p: Vec3| {
            let q = seen(p);
            Vec3::new(q.x, q.y, 0.0)
        };
        if let Some(Round { ring, angle }) = &self.round {
            let shown = moved(*ring, flat);
            // The area its two ways round span, over the size of the wider one.
            let (wide, area) = (
                shown.u.len2().max(shown.v.len2()),
                shown.u.cross(shown.v).len(),
            );
            if area > EDGE_ON * wide {
                let to = Target::Point(Vec3::new(to.x, to.y, 0.0));
                if let Some(found) = closest_within(&shown, [0.0, *angle], &to, SPLITS) {
                    return Some(ring.at(found.parameter));
                }
            }
        }
        polyline_nearest_seen(&self.line, seen, to)
    }
}

/// `ring` with each of its points where `to` puts it.
fn moved(ring: Ellipse, to: impl Fn(Vec3) -> Vec3) -> Ellipse {
    let center = to(ring.center);
    Ellipse {
        center,
        u: to(ring.center + ring.u) - center,
        v: to(ring.center + ring.v) - center,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;
    use crate::vec_geom::Vec2Geom;
    use std::f64::consts::{FRAC_PI_2, PI};

    const CENTER: Vec3 = Vec3 {
        x: 5.0,
        y: -3.0,
        z: 7.0,
    };

    /// The arc of radius 10 round [`CENTER`], about z from +x on, drawn with a point each 30°.
    fn arc(angle: f64) -> SeenEdge {
        let at = |t: f64| CENTER + Vec3::new(10.0 * t.det_cos(), 10.0 * t.det_sin(), 0.0);
        let line = (0..=12).map(|i| at(angle * f64::from(i) / 12.0)).collect();
        SeenEdge::new(line).with_arc(CENTER, Vec3::new(0.0, 0.0, 1.0), at(0.0), angle, |p| p)
    }

    fn from_above(p: Vec3) -> Vec2 {
        Vec2::new(p.x, p.y)
    }

    /// From the front, the nearest point of a circle lies on the line to its centre, exactly and not
    /// on the polyline, from outside it and from inside.
    #[test]
    fn a_circle_from_the_front_is_met_along_a_radius() {
        for i in 0..17 {
            let (s, c) = (0.1 + TAU * f64::from(i) / 17.0).det_sin_cos();
            for far in [4.0, 45.0] {
                let to = Vec2::new(CENTER.x + far * c, CENTER.y + far * s);
                let p = arc(TAU).nearest(from_above, to).unwrap();
                assert!(
                    p.dist(CENTER + Vec3::new(10.0 * c, 10.0 * s, 0.0)) < 1e-9,
                    "{i} {far}: {p:?}"
                );
            }
        }
    }

    /// An arc is met along a radius where it runs, else at its nearer end.
    #[test]
    fn an_arc_is_met_where_it_runs_or_at_its_end() {
        let quarter = arc(FRAC_PI_2);
        let at = |x: f64, y: f64| {
            quarter
                .nearest(from_above, Vec2::new(CENTER.x + x, CENTER.y + y))
                .unwrap()
                - CENTER
        };
        let r = 10.0 * 0.5_f64.sqrt();
        assert!(at(30.0, 30.0).dist(Vec3::new(r, r, 0.0)) < 1e-9);
        assert!(at(30.0, -20.0).dist(Vec3::new(10.0, 0.0, 0.0)) < 1e-6);
        assert!(at(-20.0, 30.0).dist(Vec3::new(0.0, 10.0, 0.0)) < 1e-6);
        let from_the_centre = at(0.0, 0.0);
        assert!(
            (from_the_centre.len() - 10.0).abs() < 1e-9,
            "all of it is equally near, any place on the arc will do: {from_the_centre:?}"
        );
        // So close to the centre that the search stops first: still its nearer end, not a chord.
        for (x, y, end) in [
            (0.01, -0.01, Vec3::new(10.0, 0.0, 0.0)),
            (-0.001, 0.001, Vec3::new(0.0, 10.0, 0.0)),
        ] {
            assert!(at(x, y).dist(end) < 1e-6, "{x} {y}: {:?}", at(x, y));
        }
    }

    /// Seen at a slant a circle is an ellipse: no other point of the circle is shown nearer. Edge-on it
    /// is a line, met at its end or straight below the point.
    #[test]
    fn a_circle_seen_at_a_slant_or_edge_on() {
        let slant = |p: Vec3| Vec2::new(p.x, 0.5 * p.y + 0.8 * p.z);
        let edge_on = |p: Vec3| Vec2::new(p.x, p.z);
        let circle = arc(TAU);
        for to in [
            Vec2::new(40.0, 30.0),
            Vec2::new(-20.0, 5.0),
            Vec2::new(6.0, -30.0),
        ] {
            let p = circle.nearest(slant, to).unwrap();
            assert!(
                (p.dist(CENTER) - 10.0).abs() < 1e-9 && (p.z - CENTER.z).abs() < 1e-9,
                "{p:?}"
            );
            let least = (0..3600)
                .map(|i| (PI * f64::from(i) / 1800.0).det_sin_cos())
                .map(|(s, c)| slant(CENTER + Vec3::new(10.0 * c, 10.0 * s, 0.0)).dist(to))
                .fold(f64::INFINITY, f64::min);
            assert!(
                slant(p).dist(to) <= least + 1e-9,
                "{to:?}: {} > {least}",
                slant(p).dist(to)
            );
        }
        let end = circle.nearest(edge_on, Vec2::new(40.0, 20.0)).unwrap();
        assert!(edge_on(end).dist(Vec2::new(15.0, 7.0)) < 1e-9, "{end:?}");
        let below = circle.nearest(edge_on, Vec2::new(8.0, 20.0)).unwrap();
        assert!(edge_on(below).dist(Vec2::new(8.0, 7.0)) < 1e-9, "{below:?}");
    }

    /// A mirrored and moved placement keeps the exact circle.
    #[test]
    fn a_placed_circle_is_met_where_it_was_put() {
        let put = |p: Vec3| Vec3::new(100.0 - p.x, p.y, p.z);
        let start = CENTER + Vec3::new(0.0, 10.0, 0.0);
        let circle = SeenEdge::new(vec![put(start), put(CENTER)]).with_arc(
            CENTER,
            Vec3::new(0.0, 0.0, 1.0),
            start,
            TAU,
            put,
        );
        let p = circle.nearest(from_above, Vec2::new(200.0, -3.0)).unwrap();
        assert!(p.dist(Vec3::new(105.0, -3.0, 7.0)) < 1e-9, "{p:?}");
    }

    /// Any other edge is met on its polyline; one seen end-on, or a single point, where it starts.
    #[test]
    fn a_straight_edge_is_met_square_to_it() {
        let edge = SeenEdge::new(vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(80.0, 0.0, 40.0)]);
        let p = edge.nearest(from_above, Vec2::new(60.0, 25.0)).unwrap();
        assert!(p.dist(Vec3::new(60.0, 0.0, 30.0)) < 1e-9, "{p:?}");
        let past = edge.nearest(from_above, Vec2::new(90.0, 25.0)).unwrap();
        assert!(past.dist(Vec3::new(80.0, 0.0, 40.0)) < 1e-9, "{past:?}");
        let end_on = |p: Vec3| Vec2::new(p.y, p.z - 0.5 * p.x);
        assert_eq!(
            edge.nearest(end_on, Vec2::new(9.0, 9.0)),
            Some(Vec3::new(0.0, 0.0, 0.0))
        );
        assert_eq!(
            SeenEdge::new(Vec::new()).nearest(from_above, Vec2::new(1.0, 1.0)),
            None
        );
    }
}
