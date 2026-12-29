//! The point of a Catmull-Clark surface at a control of its cage of quads, where a closed
//! formula gives it, and which rule a control takes ([`VertexRule`]). The formulas are scx's
//! (`form_subdivision`), which the Forms evaluator weighs with too, so a cage that is solved to
//! pass through given points ([`crate::cage_profile`]) has the same surface. A point is
//! `[x, y, z]`.

use scx_num::vector3d::Point3;
use solidcraft_geom::form_services::form_subdivision as limits;

/// Which rule weighs a control of the cage, by what meets there: the one place that decides
/// it, for a step of the surface and for its limit point alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexRule {
    /// No sharp edge, or one, where a crease ends: the rule of a smooth fan.
    Smooth,
    /// Two sharp edges, a boundary or a crease running through: weighed along them alone.
    Crease,
    /// A control marked as a corner, or three or more sharp edges: it stays where it is.
    Corner,
}

impl VertexRule {
    /// The rule of a control with `sharp` sharp edges (boundary edges among them), marked as a
    /// corner or not.
    #[must_use]
    pub fn of(corner: bool, sharp: usize) -> Self {
        match sharp {
            _ if corner => Self::Corner,
            0 | 1 => Self::Smooth,
            2 => Self::Crease,
            _ => Self::Corner,
        }
    }
}

fn to_scx([x, y, z]: [f64; 3]) -> Point3 {
    Point3::new(x, y, z)
}

fn from_scx(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// The point on a boundary or a crease of the control `point`, whose two neighbours along it are
/// `ends`: four sixths of the control and a sixth of each neighbour.
#[must_use]
pub fn crease_limit(point: [f64; 3], ends: [[f64; 3]; 2]) -> [f64; 3] {
    from_scx(limits::crease_limit(to_scx(point), ends.map(to_scx)))
}

/// The point of the control `point` inside a smooth fan of `valence` quads, `n`: `n * n` of the
/// control, 4 of each of `neighbours`, the controls at the other ends of its edges, and 1 of
/// each of `opposite`, the control across each of its quads, over `n * (n + 5)`.
#[must_use]
pub fn smooth_limit(
    point: [f64; 3],
    neighbours: impl IntoIterator<Item = [f64; 3]>,
    opposite: impl IntoIterator<Item = [f64; 3]>,
    valence: usize,
) -> [f64; 3] {
    from_scx(limits::smooth_limit(to_scx(point), neighbours.into_iter().map(to_scx), opposite.into_iter().map(to_scx), valence))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_takes_its_rule_from_its_sharp_edges_unless_it_is_a_corner() {
        let rules = [0, 1, 2, 3, 4].map(|sharp| VertexRule::of(false, sharp));
        let (smooth, crease, corner) = (VertexRule::Smooth, VertexRule::Crease, VertexRule::Corner);
        assert_eq!(rules, [smooth, smooth, crease, corner, corner]);
        assert_eq!([0, 2].map(|sharp| VertexRule::of(true, sharp)), [corner, corner]);
    }

    #[test]
    fn a_crease_weighs_the_control_four_times_and_each_neighbour_once() {
        // (4 x 6 + 0 + 0, 0 + 6 + 0, 0 + 0 + 12) / 6.
        let limit = crease_limit([6.0, 0.0, 0.0], [[0.0, 6.0, 0.0], [0.0, 0.0, 12.0]]);
        assert_eq!(limit, [4.0, 1.0, 2.0]);
    }

    #[test]
    fn a_smooth_fan_weighs_by_its_number_of_quads() {
        // Four quads: 16 of the control, 4 of each neighbour, 1 of each opposite control, over
        // 36. (16 x 9 + 4 x 18 + 9, 4 x 18 + 9, 4 x 18 + 9) / 36 = (225, 81, 81) / 36.
        let neighbours = [[9.0, 0.0, 0.0], [0.0, 9.0, 0.0], [0.0, 0.0, 9.0], [9.0, 9.0, 9.0]];
        let opposite = [[1.0, 2.0, 3.0], [1.0, 2.0, 3.0], [1.0, 2.0, 3.0], [6.0, 3.0, 0.0]];
        let limit = smooth_limit([9.0, 0.0, 0.0], neighbours, opposite, 4);
        assert_eq!(limit, [6.25, 2.25, 2.25]);
        // Three quads, as at the corner of a pole's grid on its rim: 9 of the control, over 24.
        // (9 x 8 + 4 x 3, 4 x 6, 24) / 24 = (84, 24, 24) / 24.
        let neighbours = [[1.0, 2.0, 0.0], [1.0, 2.0, 0.0], [1.0, 2.0, 0.0]];
        let opposite = [[0.0, 0.0, 8.0], [0.0, 0.0, 8.0], [0.0, 0.0, 8.0]];
        let limit = smooth_limit([8.0, 0.0, 0.0], neighbours, opposite, 3);
        assert_eq!(limit, [3.5, 1.0, 1.0]);
    }
}
