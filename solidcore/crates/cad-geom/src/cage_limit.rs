//! The point of a Catmull-Clark surface at a control of its cage of quads, where a closed
//! formula gives it: on a boundary or a crease, and inside a smooth fan of quads; and which of
//! those rules a control takes ([`VertexRule`]). The Forms
//! evaluator (`solidcore-forms`, `form_subdivision`) weighs a control's point with these, and so
//! does a cage that is solved to pass through given points ([`crate::cage_profile`]): one copy,
//! so that both have one surface. On plain numbers, a point is `[x, y, z]`.

use crate::vector::add;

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

/// The point on a boundary or a crease of the control `point`, whose two neighbours along it are
/// `ends`: four sixths of the control and a sixth of each neighbour.
#[must_use]
pub fn crease_limit(point: [f64; 3], ends: [[f64; 3]; 2]) -> [f64; 3] {
    let [x, y, z] = point;
    let [[ax, ay, az], [bx, by, bz]] = ends;
    [
        (x * 4.0 + ax + bx) / 6.0,
        (y * 4.0 + ay + by) / 6.0,
        (z * 4.0 + az + bz) / 6.0,
    ]
}

/// The point of the control `point` inside a smooth fan of `valence` quads, `n`: `n * n` of the
/// control, 4 of each of `neighbours`, the controls at the other ends of its edges, and 1 of
/// each of `opposite`, the control across each of its quads, over `n * (n + 5)`. Each of the two
/// is summed from zero in the order given, which is the rounding order the Forms evaluator has.
#[must_use]
pub fn smooth_limit(
    point: [f64; 3],
    neighbours: impl IntoIterator<Item = [f64; 3]>,
    opposite: impl IntoIterator<Item = [f64; 3]>,
    valence: usize,
) -> [f64; 3] {
    let [x, y, z] = point;
    let [nx, ny, nz] = neighbours.into_iter().fold([0.0; 3], add);
    let [ox, oy, oz] = opposite.into_iter().fold([0.0; 3], add);
    let n = valence as f64;
    let (own, whole) = (n * n, n * (n + 5.0));
    [
        (x * own + nx * 4.0 + ox) / whole,
        (y * own + ny * 4.0 + oy) / whole,
        (z * own + nz * 4.0 + oz) / whole,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_takes_its_rule_from_its_sharp_edges_unless_it_is_a_corner() {
        let rules = [0, 1, 2, 3, 4].map(|sharp| VertexRule::of(false, sharp));
        let (smooth, crease, corner) = (VertexRule::Smooth, VertexRule::Crease, VertexRule::Corner);
        assert_eq!(rules, [smooth, smooth, crease, corner, corner]);
        assert_eq!(
            [0, 2].map(|sharp| VertexRule::of(true, sharp)),
            [corner, corner]
        );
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
        let neighbours = [
            [9.0, 0.0, 0.0],
            [0.0, 9.0, 0.0],
            [0.0, 0.0, 9.0],
            [9.0, 9.0, 9.0],
        ];
        let opposite = [
            [1.0, 2.0, 3.0],
            [1.0, 2.0, 3.0],
            [1.0, 2.0, 3.0],
            [6.0, 3.0, 0.0],
        ];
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
