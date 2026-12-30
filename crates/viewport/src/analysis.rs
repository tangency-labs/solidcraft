//! Surface analysis as a view draws it: the shading mode and the colours it uses.

use cad_values::Vec3;
use solidcraft_color::AnalysisColors;

/// A finite row of straight lights. The base light passes through the row's midpoint
/// for odd counts and halfway between the two middle lights for even counts.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ParallelLights {
    /// Number of lights in the row, including both ends.
    pub count: u16,
    /// Distance between adjacent lights, in mm.
    pub spacing_mm: f64,
}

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
    /// The highlight of a straight light or a row centred on the line through `through` along `direction` (world,
    /// unit length): a band where the line through the surface point along its normal passes the
    /// light within `width` / 2 (mm), on the side of the face the light is on. It stays where it
    /// is on the model as the view turns, and is drawn at least about 1.5 pixels wide.
    LightLine { direction: Vec3, through: Vec3, width: f64, parallel: Option<ParallelLights> },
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
}

/// Which side of the model a light line is placed on. Use the same model axis to
/// orient its row, deciding the 45° boundary before rounding for the GPU.
pub fn light_line_side(direction: Vec3) -> Vec3 {
    if direction.z.abs() > std::f64::consts::FRAC_1_SQRT_2 { -Vec3::Y } else { Vec3::Z }
}

/// The point of a light line ([`AnalysisMode::LightLine`]) a shader is given: of all that say the
/// same light, the one nearest the origin its positions are measured from. A shader's numbers have
/// about seven digits, so with a point far along the light the light itself would move: by
/// millimetres where the point is 1e8 mm away.
pub fn light_line_point(direction: Vec3, through: Vec3) -> Vec3 {
    cad_geom::stepped_lines::nearest_on_line([0.0; 3], through.into(), direction.into()).into()
}

/// A surface analysis shading a picture: the mode and its colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneAnalysis {
    pub mode: AnalysisMode,
    pub colors: AnalysisColors,
}
