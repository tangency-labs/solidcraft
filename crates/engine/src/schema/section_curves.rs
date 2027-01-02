//! Contract and result types for `inspect.section.curves` (cmd/section_curves.rs, #27922): the
//! exact cut of bodies by planes, read only.
//!
//! The handler reads its parameters from the raw JSON and refuses a wrong value with its own
//! message; the contract here only describes the keys.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::LengthExpr;
use super::section::Plane;

/// The `sample_tolerance` used when none is given, in mm.
pub const DEFAULT_SAMPLE_TOLERANCE: f64 = 0.01;
/// The smallest and the largest `sample_tolerance`, in mm.
pub const SAMPLE_TOLERANCE_RANGE: (f64, f64) = (1e-6, 10.0);
/// The most bodies and the most planes one call takes.
pub const MAX_BODIES: usize = 256;
pub const MAX_PLANES: usize = 256;

/// The exact cut of bodies by planes. Nothing is changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SectionCurvesParams {
    /// The bodies to cut, by name (a mesh or open body is listed in `unmeasured`).
    #[schemars(length(min = 1, max = 256))]
    pub bodies: Vec<String>,
    /// The planes to cut with, in the order the reply follows.
    #[schemars(length(min = 1, max = 256))]
    pub planes: Vec<SectionCurvesPlane>,
    /// Largest distance between a curved segment and its polyline, in design units or an expression
    /// (1e-6 to 10 mm, default 0.01 mm); never finer than a millionth of an arc's radius.
    pub sample_tolerance: Option<LengthExpr>,
}

/// One cutting plane.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SectionCurvesPlane {
    /// XY/XZ/YZ, a construction plane name or id, or {origin?, normal}, whose normal is three
    /// numbers (an axis name is refused).
    #[schemars(with = "Plane")]
    pub plane: serde_json::Value,
    /// Signed distance against the plane's normal, in design units or an expression.
    pub offset: Option<LengthExpr>,
    /// World coordinate on a named plane's normal axis; mutually exclusive with offset.
    pub at: Option<LengthExpr>,
}

/// A point in the plane's own coordinates, in mm.
pub type Point2 = [f64; 2];

/// One exact boundary segment, with its sampled polyline.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SectionSegment {
    Line {
        a: Point2,
        b: Point2,
        polyline: Vec<Point2>,
    },
    /// Radians; `sweep` is signed, positive counter-clockwise, and `direction` says so.
    Arc {
        center: Point2,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
        sweep: f64,
        direction: &'static str,
        polyline: Vec<Point2>,
    },
    Cubic {
        p0: Point2,
        p1: Point2,
        p2: Point2,
        p3: Point2,
        polyline: Vec<Point2>,
    },
    /// Rational quadratic Bezier of weight `w` at `apex`, weight 1 at both ends.
    Conic {
        a: Point2,
        apex: Point2,
        b: Point2,
        w: f64,
        polyline: Vec<Point2>,
    },
    /// Bezier of degree `degree`, its `degree + 1` control points.
    Bezier {
        degree: u8,
        points: Vec<Point2>,
        polyline: Vec<Point2>,
    },
    /// Rational Bezier of degree `degree`, its `degree + 1` control points with their weights.
    Rational {
        degree: u8,
        points: Vec<Point2>,
        weights: Vec<f64>,
        polyline: Vec<Point2>,
    },
}

/// A closed loop.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SectionLoop {
    /// Signed area in mm2: positive for an outer loop (counter-clockwise), negative for a hole.
    pub signed_area: f64,
    pub segments: Vec<SectionSegment>,
}

/// An outer loop less its holes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SectionRegion {
    /// The outer loop's area less the holes', in mm2.
    pub area: f64,
    pub outer: SectionLoop,
    pub holes: Vec<SectionLoop>,
}

/// Where the plane is, in the world (mm), after its offset.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SectionFrame {
    pub origin: [f64; 3],
    pub x_dir: [f64; 3],
    pub y_dir: [f64; 3],
    pub normal: [f64; 3],
}

/// The cut by one plane.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlaneCurves {
    pub frame: SectionFrame,
    /// Empty when the plane misses the body; null when the cut is in `unmeasured`.
    pub regions: Option<Vec<SectionRegion>>,
}

/// A cut `inspect.section.curves` could not read.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CurvesUnmeasured {
    pub body: String,
    /// The plane's index in the `planes` given, from 0.
    pub plane: usize,
    pub reason: String,
}

/// The cuts of one body, one per plane, in the order given.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyCurves {
    pub body: String,
    pub planes: Vec<PlaneCurves>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SectionCurvesResult {
    /// One entry per body, in the order given.
    pub bodies: Vec<BodyCurves>,
    /// The cuts that could not be read, with why.
    pub unmeasured: Vec<CurvesUnmeasured>,
    /// The sampling tolerance used, in mm.
    pub sample_tolerance: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
