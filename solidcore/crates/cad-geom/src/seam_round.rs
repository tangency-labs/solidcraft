//! A tangent round across two planar rims meeting at a straight seam in space.
//! The two arcs stay in their own planes. Only the seam station is shared.

use crate::constraint::values::corner_round_fit;
use crate::det;
use crate::plate_layout::{self, line_crossings, lines_meet, seg_piece};
use crate::prelude::*;
use crate::rigid::Rigid3;
use crate::sketch::line_meets_circle;
use crate::vec_geom::EPS;
use cad_values::{Seg2, Vec2, Vec3};

/// Preserve at least 1e-6 mm of each adjoining edge when rounding.
const EDGE_TOL: f64 = 1e-6;

/// Find the full straight seam in a boundary. The flag is true if traversal
/// goes from the root to the tip. A partial or curved edge is not the seam.
#[must_use]
pub fn seam_segment(
    boundary: &[Seg2],
    root: Vec2,
    tip: Vec2,
    tolerance: f64,
) -> Option<(usize, bool)> {
    boundary.iter().enumerate().find_map(|(index, s)| {
        let Seg2::Line { a, b } = *s else { return None };
        if a.dist(root) <= tolerance && b.dist(tip) <= tolerance {
            Some((index, true))
        } else if a.dist(tip) <= tolerance && b.dist(root) <= tolerance {
            Some((index, false))
        } else {
            None
        }
    })
}

/// Does the pick fall on either exposed edge at this end of the seam?
/// Reuse the two trimmed edges for every pick, including picks on both sides.
#[must_use]
pub fn hits_end(point: Vec3, edges: &[Option<[Vec3; 2]>; 2], tolerance: f64) -> bool {
    edges
        .iter()
        .flatten()
        .any(|&[a, b]| point.dist_to_segment(a, b) <= tolerance)
}

/// A straight boundary leaving the end of a seam, in its plane's coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Rim {
    /// Placement of the plane in space.
    pub frame: Rigid3,
    /// Opposite end of the seam.
    pub root: Vec2,
    /// Intersection of the untrimmed rim and seam.
    pub tip: Vec2,
    /// The next corner along the rim.
    pub far: Vec2,
    /// Width taken off perpendicular to the seam, towards the rim.
    pub inset: f64,
}

impl Rim {
    /// The part of this rim's arc left after the seam is cut back. Only this
    /// part has to clear the bend. Keep the full arc for the uncut outline.
    #[must_use]
    pub fn exposed_arc(&self, arc: &Seg2) -> Option<Seg2> {
        let inward = Side::new(*self, 1.0)?.x;
        if self.inset <= plate_layout::EPS {
            return Some(*arc);
        }
        // The arc runs from the seam to a tangent past the inset, crossing
        // the inset line exactly once.
        let cut = self.tip + inward * self.inset;
        let t = line_crossings(arc, cut, inward).into_iter().next()?;
        Some(seg_piece(arc, t, 1.0))
    }

    /// Whether the rim overlaps the given part of a line of unit direction
    /// `dir`. With no known length test the supporting line.
    #[must_use]
    pub fn along(&self, origin: Vec2, dir: Vec2, length: Option<f64>, tolerance: f64) -> bool {
        let ends = [self.tip - origin, self.far - origin];
        ends.iter().all(|p| p.cross(dir).abs() <= tolerance)
            && length.is_none_or(|length| {
                let [a, b] = ends.map(|p| p.dot(dir));
                a.max(b) > tolerance && a.min(b) < length - tolerance
            })
    }

    /// The exposed end of the rim, from one skin to the other.
    /// The inset moves the end along the rim, including on a slanted cut.
    #[must_use]
    pub fn pick_edge(&self, thickness: f64) -> Option<[Vec3; 2]> {
        let side = Side::new(*self, 1.0)?;
        if !(thickness > 0.0 && thickness.is_finite()) {
            return None;
        }
        let end = self.tip.lerp(self.far, self.inset / side.edge.x);
        let a = self.frame.point(end.extend(0.0));
        let b = self.frame.point(end.extend(thickness));
        (a.is_finite() && b.is_finite()).then_some([a, b])
    }
}

/// The rim in coordinates across and along the common seam, with the two
/// interiors on opposite sides of x = 0.
struct Side {
    rim: Rim,
    x: Vec2,
    y: Vec2,
    edge: Vec2,
}

impl Side {
    fn new(rim: Rim, sign: f64) -> Option<Self> {
        let y = (rim.tip - rim.root).normalized()?;
        let d = rim.far - rim.tip;
        let x = y.perp() * (sign * y.perp().dot(d).signum());
        let edge = Vec2::new(d.dot(x), d.dot(y));
        (rim.inset >= 0.0 && edge.x.abs() > rim.inset + EDGE_TOL).then_some(Self {
            rim,
            x,
            y,
            edge,
        })
    }

    fn arc(
        &self,
        offset: f64,
        split: Vec2,
        tangent: Vec2,
        center: Vec2,
        radius: f64,
    ) -> Option<Seg2> {
        let chart = |p: Vec2| self.rim.tip + self.x * p.x + self.y * (p.y - offset);
        let (split, tangent, center) = (chart(split), chart(tangent), chart(center));
        if !((split - self.rim.root).dot(self.y) > EDGE_TOL
            && tangent.dist(self.rim.far) > EDGE_TOL)
        {
            return None;
        }
        let (u, v) = (split - center, tangent - center);
        let arc = Seg2::Arc {
            center,
            radius,
            start: u.angle(),
            sweep: det::atan2(u.cross(v), u.dot(v)),
        };
        (arc.start().dist(split) < EDGE_TOL && arc.end().dist(tangent) < EDGE_TOL).then_some(arc)
    }
}

/// A tangent round split between the two rims.
pub struct Round {
    /// The arcs, in the two input planes and in input order.
    pub arcs: [Seg2; 2],
    /// An inside round extends the rims beyond their old boundaries.
    pub adds_material: bool,
}

/// Round the two rim lines across their common seam. Each arc runs from the
/// new seam end to the tangent point on its rim. The ends may be at different
/// stations before rounding. Neither inset may consume its arc.
#[must_use]
pub fn round([first, second]: [Rim; 2], radius: f64) -> Option<Round> {
    let (a, b) = (Side::new(first, 1.0)?, Side::new(second, -1.0)?);
    let axis = first.frame.vector(a.y.extend(0.0));
    let other = second.frame.vector(b.y.extend(0.0));
    let delta =
        second.frame.point(second.tip.extend(0.0)) - first.frame.point(first.tip.extend(0.0));
    if !(axis.dist(other) < EPS
        && delta.cross(axis).len() < EDGE_TOL
        && a.x.cross(a.y) * b.x.cross(b.y) > 0.0)
    {
        return None;
    }
    let offset = delta.dot(axis);
    let origin_b = Vec2::new(0.0, offset);
    let (u, v) = (a.edge.normalized()?, b.edge.normalized()?);
    let corner = lines_meet(Vec2::ZERO, u, origin_b, v)?;
    let ([ta, _, tb], _) = corner_round_fit(
        corner.extend(0.0),
        a.edge.extend(0.0),
        (origin_b + b.edge).extend(0.0),
        radius,
    )
    .ok()?;
    let (ta, tb) = (Vec2::new(ta.x, ta.y), Vec2::new(tb.x, tb.y));
    if !(ta.x > first.inset + EDGE_TOL
        && ta.x < a.edge.x
        && tb.x < -second.inset - EDGE_TOL
        && tb.x > b.edge.x)
    {
        return None;
    }
    // The minor arc runs from positive to negative x with both tangents
    // pointing left. The sign of the turn selects the crossing on that arc.
    let turn = u.cross(v).signum();
    let center = ta + u.perp() * (turn * radius);
    let [lower, upper] = line_meets_circle(Vec2::ZERO, Vec2::Y, center, radius)?;
    let split = if turn > 0.0 { lower } else { upper };
    Some(Round {
        arcs: [
            a.arc(0.0, split, ta, center, radius)?,
            b.arc(offset, split, tb, center, radius)?,
        ],
        adds_material: turn > 0.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::SQRT_2;

    fn rim(x: f64, y: f64) -> Rim {
        Rim {
            frame: Rigid3::IDENTITY,
            root: Vec2::new(0.0, -10.0),
            tip: Vec2::ZERO,
            far: Vec2::new(x, y),
            inset: 0.25,
        }
    }

    #[test]
    fn either_turn_meets_at_the_seam_and_ends_tangent_to_both_rims() {
        for sign in [1.0, -1.0] {
            let sides = [rim(10.0, sign * 10.0), rim(-10.0, sign * 10.0)];
            let Round {
                arcs,
                adds_material,
            } = round(sides, SQRT_2).unwrap();
            assert_eq!(adds_material, sign > 0.0);
            // A right angle, with its centre two units along the seam.
            let split = Vec2::new(0.0, sign * (2.0 - SQRT_2));
            for (arc, side) in arcs.into_iter().zip(sides) {
                assert!(arc.start().dist(split) < 1e-12);
                assert!(arc.end().dist(side.far * 0.1) < 1e-12);
                assert!(arc.end_tangent().dist(side.far.normalized().unwrap()) < 1e-12);
            }
        }
    }

    #[test]
    fn only_the_arc_beyond_the_inset_reaches_the_stock() {
        let side = |far| Rim {
            root: Vec2::new(9.8, 9.8),
            tip: Vec2::ZERO,
            far,
            inset: 0.085,
            frame: Rigid3::IDENTITY,
        };
        let sides = [side(Vec2::X * 100.0), side(Vec2::Y * 100.0)];
        // The uncut arc crosses 8.3 mm on both rounds. After the gap is
        // taken out, only the second reaches that depth on either lip.
        for radius in [28.54, 28.55] {
            let arcs = round(sides, radius).unwrap().arcs;
            for (side, arc) in sides.into_iter().zip(arcs) {
                let exposed = side.exposed_arc(&arc).unwrap();
                let normal = side.far.normalized().unwrap().perp();
                let depth = radius
                    - (det::sqrt(radius * radius - side.inset * side.inset) + side.inset) / SQRT_2;
                assert!(arc.start().dot(normal).abs() > 8.3);
                assert!((exposed.start().dot(normal).abs() - depth).abs() < 1e-12);
                assert!(exposed.end().dist(arc.end()) < 1e-12);
            }
        }
    }

    #[test]
    fn different_tip_stations_share_one_crossing_in_space() {
        let a = rim(10.0, 10.0);
        let mut b = rim(-10.0, 10.0);
        b.frame = Rigid3::frame(Vec3::Y * 2.0, Vec3::Z, Vec3::Y).unwrap();
        // The extended lines meet at (1, 1), the circle's centre is (1, 5).
        // Its lower crossing with x = 0 has y = 5 - sqrt(8 - 1).
        let split = Vec3::Y * (5.0 - det::sqrt(7.0));
        for sides in [[a, b], [b, a]] {
            let arcs = round(sides, 2.0 * SQRT_2).unwrap().arcs;
            for (arc, side) in arcs.into_iter().zip(sides) {
                assert!(side.frame.point(arc.start().extend(0.0)).dist(split) < 1e-12);
                assert!(arc.end_tangent().dist(side.far.normalized().unwrap()) < 1e-12);
            }
        }
    }

    #[test]
    fn both_arcs_must_survive_the_insets_and_leave_the_next_edges() {
        let a = rim(10.0, 10.0);
        let b = rim(-10.0, 10.0);
        assert!(round([Rim { inset: 1.0, ..a }, b], SQRT_2).is_none());
        assert!(round([a, Rim { inset: 1.0, ..b }], SQRT_2).is_none());
        assert!(round([a, b], 20.0).is_none());
        assert!(round([a, b], 0.0).is_none());
        assert!(round([a, rim(-10.0, -10.0)], SQRT_2).is_none());
        let short = Rim {
            root: -Vec2::Y * 0.5,
            ..rim(10.0, -10.0)
        };
        assert!(round([short, rim(-10.0, -10.0)], SQRT_2).is_none());
        let mut displaced = b;
        displaced.frame.shift = Vec3::Z;
        assert!(round([a, displaced], SQRT_2).is_none());
        assert!(round([a, Rim { root: Vec2::Y, ..b }], SQRT_2).is_none());
    }

    #[test]
    fn matching_a_seam_requires_both_ends_in_either_direction() {
        let (root, tip) = (Vec2::ZERO, Vec2::Y);
        let near = root + Vec2::X * (EDGE_TOL / 2.0);
        let edges = [
            Seg2::Line {
                a: root,
                b: tip * 0.5,
            },
            Seg2::Line { a: tip, b: near },
        ];
        assert_eq!(seam_segment(&edges, root, tip, EDGE_TOL), Some((1, false)));
        assert_eq!(seam_segment(&edges, tip, root, EDGE_TOL), Some((1, true)));
        assert_eq!(seam_segment(&edges, root, tip, EDGE_TOL / 4.0), None);
        assert_eq!(seam_segment(&edges, root, tip * 2.0, EDGE_TOL), None);
    }

    #[test]
    fn pick_the_trimmed_end_through_the_thickness() {
        let a = rim(10.0, 10.0);
        let dir = a.far.normalized().unwrap();
        assert!(a.along(Vec2::ZERO, dir, Some(1.0), EDGE_TOL));
        assert!(!a.along(a.far, dir, Some(1.0), EDGE_TOL));
        assert!(!a.along(Vec2::ZERO, Vec2::X, None, EDGE_TOL));
        let [start, end] = a.pick_edge(2.0).unwrap();
        assert!(Vec3::new(0.25, 0.25, 1.0).dist_to_segment(start, end) < 1e-12);
        assert!(Vec3::new(0.25, 0.25, 2.5).dist_to_segment(start, end) > 0.49);
        assert!(Vec3::ZERO.dist_to_segment(start, end) > 0.35);
        let edges = [a.pick_edge(2.0), rim(-10.0, 10.0).pick_edge(2.0)];
        for x in [-0.25, 0.25] {
            assert!(hits_end(Vec3::new(x, 0.25, 1.0), &edges, EDGE_TOL));
        }
        assert!(!hits_end(Vec3::new(0.0, 0.25, 1.0), &edges, EDGE_TOL));
        assert!(!hits_end(Vec3::new(0.25, 0.25, 2.5), &edges, EDGE_TOL));
    }
}
