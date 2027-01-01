//! Surface analysis as a view draws it: the shading mode and the colours it uses.

use cad_values::Vec3;
use solidcraft_color::AnalysisColors;

/// A way of shading the model's faces to judge their shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnalysisMode {
    /// Reflected stripes: `stripes` across the view, reflections of light bars along
    /// `direction` (world; +Z stands them upright around the viewer), each white for `width` of
    /// its period (0.05 to 0.95; 0.5 is half white, half black).
    Zebra { stripes: f64, direction: Vec3, width: f64 },
    /// Isophotes: `stripes` bands of equal angle between the surface and `light` (world, unit
    /// length), half white and half black. They follow the normal alone, so they stay where they
    /// are on the model as the view turns.
    Isophotes { stripes: f64, light: Vec3 },
    /// Faces by draft angle (degrees) to `pull`.
    Draft { pull: Vec3, angle: f64 },
    /// Downward-facing surfaces steeper than `angle` from vertical, in degrees.
    /// The build plate is at `plate_level` along the unit build direction in world space.
    Overhang { direction: Vec3, angle: f64, plate_level: Option<f64> },
    /// Colour by curvature, reaching the tight end at 1 / `radius`.
    Curvature { radius: f64 },
    /// Mirror finish reflecting a studio.
    Environment,
    /// Reachable along `dir` (facing it, nothing above) or blocked.
    Access { dir: Vec3 },
    /// Colour by a value given at each mesh vertex ([`crate::SceneMesh::values`]: a measured
    /// curvature, say), on the curvature colours' ramp from `low` (flat's colour) through the
    /// middle to `high` (tight's): with `low = -high`, zero is the middle colour, so a signed map
    /// reads its sign at a glance. A mesh without values is coloured as [`Self::Curvature`] does
    /// at a radius of 1 mm.
    Values { low: f64, high: f64 },
    /// Thickness Analysis: per-vertex negated thickness on the curvature ramp from `low`
    /// (`-thick_end`) to `high` (`-min`), with values above `high` (thinner than `min`) clipped
    /// to hatched black, values below `low` (thicker than `max`) clipped to hatched white when
    /// `clip_low` is true, and in-range points left in the body's own shading when `focus` is
    /// true. Triangles without values (unmeasured or excluded by `edge_margin`) draw in the
    /// body's own colour.
    Thickness { low: f64, high: f64, clip_low: bool, focus: bool },
    /// Scan Deviation: the vertices' signed values in the middle colour up to `tolerance` to
    /// either side of 0 and past it in [`DEVIATION_STEPS`] even steps up to `end`, toward tight's
    /// colour for plus and flat's for minus ([`deviation_place`]). A triangle with a corner of
    /// [`NOT_MEASURED`] is hatched black and white, one with a corner of [`NOT_SAMPLED`] is
    /// hatched in the body's own colour, and one without values keeps the body's own shading.
    Deviation { tolerance: f64, end: f64 },
}

/// The even steps of [`AnalysisMode::Deviation`] from its tolerance to its end, each way.
pub const DEVIATION_STEPS: u8 = 4;
/// The value of a vertex whose measuring failed, for [`AnalysisMode::Deviation`].
pub const NOT_MEASURED: f32 = 1.0e30;
/// The value of a vertex nothing was measured at, for [`AnalysisMode::Deviation`].
pub const NOT_SAMPLED: f32 = -1.0e30;

/// The values the corners of one triangle are drawn with, from those of its vertices: `None` unless
/// all three have a finite one (a corner without would spread into the others'). Across the triangle
/// the colour follows their blend, so what is no distance goes to all three: [`NOT_MEASURED`] where a
/// corner has it, else [`NOT_SAMPLED`].
#[must_use]
pub fn corner_values(corners: [Option<f32>; 3]) -> Option<[f32; 3]> {
    let [Some(a), Some(b), Some(c)] = corners.map(|v| v.filter(|v| v.is_finite())) else { return None };
    let values = [a, b, c];
    let whole = [NOT_MEASURED, NOT_SAMPLED].into_iter().find(|mark| values.contains(mark));
    Some(whole.map_or(values, |mark| [mark; 3]))
}

/// Where on the curvature colours' ramp (0 to 1, the middle colour at 0.5) step `step` past the
/// tolerance of [`AnalysisMode::Deviation`] lies: 0 is within it, up to [`DEVIATION_STEPS`] for
/// plus, as many below 0 for minus.
#[must_use]
pub fn deviation_place(step: i8) -> f32 {
    0.5 + 0.5 * (f32::from(step) / f32::from(DEVIATION_STEPS)).clamp(-1.0, 1.0)
}

/// A surface analysis shading a picture: the mode and its colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneAnalysis {
    pub mode: AnalysisMode,
    pub colors: AnalysisColors,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is no distance goes to the whole triangle, a failed corner before one left out: their
    /// blend would show the other, or a distance between them.
    #[test]
    fn a_corner_without_a_distance_marks_its_whole_triangle() {
        let all = |a: f32, b: f32, c: f32| corner_values([Some(a), Some(b), Some(c)]);
        assert_eq!(all(0.1, -0.2, 0.3), Some([0.1, -0.2, 0.3]));
        assert_eq!(all(0.1, NOT_SAMPLED, 0.3), Some([NOT_SAMPLED; 3]));
        for mixed in [[NOT_MEASURED, NOT_SAMPLED, 0.1], [NOT_SAMPLED, 0.1, NOT_MEASURED], [0.1, NOT_MEASURED, 0.2]] {
            assert_eq!(corner_values(mixed.map(Some)), Some([NOT_MEASURED; 3]), "{mixed:?}");
        }
        assert_eq!(corner_values([Some(0.1), None, Some(0.2)]), None);
        assert_eq!(all(0.1, f32::NAN, NOT_MEASURED), None);
    }
}
