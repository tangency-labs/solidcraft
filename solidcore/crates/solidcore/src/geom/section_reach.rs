//! The two measures a drawing's offset section needs of plain numbers: how far a box reaches
//! along a direction, and where its hatch lines are anchored.
//!
//! [`box_reach`] encloses a body in a cutting prism: how far a box of given half sizes reaches
//! along a direction, whichever way the box sits to it. [`hatch_origin`] anchors a section's
//! hatch lines so that no line runs through a vertex: the lines are laid at the middle of the
//! widest gap between the heights the vertices have across them, modulo the spacing.

use crate::geom::vector3d::Vec3;

/// How far a box with half sizes `half` (its centre at the origin, its sides along the axes)
/// reaches along the direction `axis`: the sum of each half size times the size of the
/// direction's component along it. For a unit direction this is the half width of the box's
/// shadow on it.
#[must_use]
pub fn box_reach(half: [f64; 3], axis: [f64; 3]) -> f64 {
    let [x, y, z] = axis;
    Vec3::from(half).dot(Vec3::new(x.abs(), y.abs(), z.abs()))
}

/// Where the hatch lines of a section are anchored. `normal` is the unit direction square to the
/// lines, `starts` are the points of the section's outline (the vertex heights are taken from
/// them), and `spacing` is the distance between lines. The result is the point
/// `normal * phase`, `phase` in `[0, spacing)`: the middle of the widest gap between the
/// vertex heights (each their height along `normal` modulo `spacing`, the gap after the highest
/// running on to the lowest plus `spacing`). A point that is not finite has no height and is
/// left out; with no heights the anchor is the origin.
#[must_use]
pub fn hatch_origin(
    normal: [f64; 2],
    starts: impl IntoIterator<Item = [f64; 2]>,
    spacing: f64,
) -> [f64; 2] {
    let [nx, ny] = normal;
    let mut heights: Vec<f64> = starts
        .into_iter()
        .map(|[x, y]| ((nx * x) + (ny * y)).rem_euclid(spacing))
        .filter(|height| height.is_finite())
        .collect();
    heights.sort_unstable_by(f64::total_cmp);
    let first = heights.first().copied().unwrap_or_default();
    let next = heights
        .iter()
        .copied()
        .skip(1)
        .chain(std::iter::once(first + spacing));
    let phase = heights
        .iter()
        .copied()
        .zip(next)
        .max_by(|(a, b), (c, d)| (b - a).total_cmp(&(d - c)))
        .map_or(0.0, |(a, b)| ((a + b) * 0.5).rem_euclid(spacing));
    [nx * phase, ny * phase]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_reaches_its_half_size_along_an_axis() {
        assert_eq!(box_reach([1.0, 2.0, 3.0], [1.0, 0.0, 0.0]), 1.0);
        assert_eq!(box_reach([1.0, 2.0, 3.0], [0.0, 0.0, -1.0]), 3.0);
    }

    #[test]
    fn a_box_reaches_the_sum_of_its_slanted_shadows() {
        // 3-4-5: 0.6 * 1 + 0.8 * 2 = 2.2 along (0.6, -0.8, 0); the sign of a component does not matter.
        let reach = box_reach([1.0, 2.0, 3.0], [0.6, -0.8, 0.0]);
        assert!((reach - 2.2).abs() < 1e-12, "{reach}");
    }

    #[test]
    fn hatch_lines_run_through_the_widest_gap_between_vertex_heights() {
        // Heights 1, 2, 9 on spacing 10: gaps 1, 7 and (1 + 10) - 9 = 2; the widest, 2 to 9, has its middle at 5.5.
        let origin = hatch_origin([0.0, 1.0], [[3.0, 1.0], [-4.0, 12.0], [0.0, 9.0]], 10.0);
        assert_eq!(origin, [0.0, 5.5]);
    }

    #[test]
    fn hatch_lines_wrap_past_the_highest_vertex() {
        // Heights 1 and 2 on spacing 10: the widest gap, 2 to 11, has its middle at 6.5.
        let origin = hatch_origin([1.0, 0.0], [[1.0, 7.0], [2.0, 7.0]], 10.0);
        assert_eq!(origin, [6.5, 0.0]);
    }

    #[test]
    fn hatch_lines_with_no_vertex_anchor_at_the_origin() {
        assert_eq!(
            hatch_origin([0.0, 1.0], [[f64::NAN, 0.0]], 10.0),
            [0.0, 0.0]
        );
        assert_eq!(
            hatch_origin([0.0, 1.0], std::iter::empty(), 10.0),
            [0.0, 0.0]
        );
    }
}
