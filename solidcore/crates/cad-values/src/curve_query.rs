//! Curve queries as data: where a curve is nearest a point or a ray ([`CurvePoint`],
//! [`CurveRayPoint`]), where two curves cross ([`Crossing`]), where a curve meets a plane
//! ([`PlaneSection`], [`PlanePart`]), how far a curve lies from another all along it
//! ([`CurvesApart`]), what an imported cubic Bézier stands as ([`CubicStanding`], [`CubicPiece`]) and
//! what a fit spline's bounds certify ([`FitSplineBounds`]). Plain data: the queries themselves are
//! the kernel's, through solidcore-ops' `curve`, `curves_apart` and `curve_fit`.
use serde::{Deserialize, Serialize};

use crate::{Vec2, Vec3};

/// The point of a free curve nearest a given point.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    /// The curve's parameter there, the record's.
    pub parameter: f64,
    /// The curve's point there.
    pub point: [f64; 3],
    /// Its distance from the given point: the kernel solve's (not certified). A solution
    /// within the tolerance of an end is snapped to that end and keeps the solve's distance, so
    /// it is the distance to `point` within the tolerance.
    pub distance: f64,
}

/// The point of a free curve nearest a ray.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurveRayPoint {
    /// The curve's parameter there, the record's.
    pub parameter: f64,
    /// The curve's point there.
    pub point: [f64; 3],
    /// The ray's point nearest it.
    pub on_ray: [f64; 3],
    /// The distance between the two: the kernel solve's (not certified).
    pub distance: f64,
}

/// Where two free curves cross.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Crossing {
    /// The first curve's parameter there, the record's.
    pub a: f64,
    /// The second curve's parameter there, the record's.
    pub b: f64,
    /// The first curve's point there.
    pub on_a: [f64; 3],
    /// The second curve's point there: `on_a` within the tolerance in space; as seen along a
    /// direction, the point the second curve passes behind or in front of it.
    pub on_b: [f64; 3],
}

/// Where a curve meets a plane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaneSection {
    /// The curve lies in the plane over the whole interval.
    InPlane,
    /// The curve meets the plane at isolated points and over parts of its interval, or
    /// misses it.
    Meets {
        /// The isolated intersections, in curve order and in the plane's local coordinates.
        /// A point at an end of a part in `in_plane` is not among them.
        points: Vec<Vec2>,
        /// The parts of the curve lying in the plane, in curve order. Together they never
        /// cover the whole interval.
        in_plane: Vec<PlanePart>,
    },
}

/// A part of a curve lying in a plane.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanePart {
    /// The part's interval in the record's parameter (radians on a circle or ellipse).
    pub interval: [f64; 2],
    /// The curve's points at the two ends of `interval`.
    pub ends: [Vec3; 2],
}

/// What a measurement of one curve against another is asked, in mm ([`CurvesApart`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApartAsked {
    /// The most length of the first curve between two stations; less for a curve that would have
    /// fewer than 64 steps, more for one that would have more than 10 000.
    pub spacing: f64,
    /// How far past an end of the second curve a point still counts as opposite it.
    pub past: f64,
    /// The farthest a point may lie from the second curve to be compared with it.
    pub within: Option<f64>,
}

/// A station of the first of two curves and the nearest point of the second.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApartStation {
    /// The piece of the first curve the station is on.
    pub piece: usize,
    /// The length of that piece from the station before it; 0 at the piece's first.
    pub step: f64,
    /// The station.
    pub point: Vec3,
    /// The nearest point of the second curve.
    pub foot: Vec3,
    /// How far apart they are: no sign, a curve in space has no side. Past an end of the second
    /// curve, by no more than asked, the distance across the end's direction.
    pub distance: f64,
    /// Whether the two are compared here: not past an end of the second curve by more than asked,
    /// nor farther from it than asked.
    pub compared: bool,
}

/// How far one curve lies from another, all along it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurvesApart {
    /// The stations, piece by piece and in order along each: one at each end of a stretch
    /// compared, and one at the largest distance.
    pub stations: Vec<ApartStation>,
    /// Which of them has the largest distance compared; `None` where nothing is.
    pub largest: Option<usize>,
    /// The mean distance over the length compared; `None` where nothing is.
    pub mean: Option<f64>,
    /// The first curve's length.
    pub length: f64,
    /// How much of that length is compared.
    pub compared: f64,
    /// The spacing measured at.
    pub spacing: f64,
}

/// What a cubic Bézier curve on `[0, 1]`, the curve a profile cubic is built as, stands as in
/// the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CubicStanding {
    /// The whole curve lies within the model's zone tolerance of the segment between its ends:
    /// the model cannot tell it from that segment.
    Chord,
    /// A curve that passes the B-spline curve check.
    Curve,
    /// A curve the B-spline curve check refuses (a speed or a radius of curvature below its
    /// tolerance, for example), which no body could keep.
    Refused,
}

/// One piece of an imported cubic Bézier curve: the cubic Bézier curve through `points` on
/// `[0, 1]` and what it stands as.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CubicPiece {
    /// Its four control points.
    pub points: [[f64; 3]; 4],
    /// What it stands as in the model.
    pub standing: CubicStanding,
}

/// What a fit spline's bounds certify, in the points' units.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FitSplineBounds {
    /// How far, at most, a point given with a fit point is from the curve there; 0 without
    /// such points.
    pub deviation: f64,
    /// How far, at most, the curve is from the polygon through its fit points, each span
    /// against its chord at the same share of the span.
    pub bulge: f64,
}

/// Maximum number of active control points per planar B-spline span (`MAX_BEZIER_DEGREE + 1`).
pub const MAX_BSPLINE_COLS: usize = crate::MAX_BEZIER_DEGREE + 1;

/// Exact closest-point result on a non-rational planar B-spline, including the active control
/// point indices, basis weights, and unit left normal for envelope-theorem derivatives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanarBsplineClosest {
    /// Signed distance to the curve (positive on the left of its tangent).
    pub signed_dist: f64,
    /// Unit left normal at the closest point, or zero when the tangent is degenerate.
    pub normal: Vec2,
    /// Effective spline degree (`1..=MAX_BEZIER_DEGREE`).
    pub degree: usize,
    /// Control-point indices active on the winning knot span (`0..=degree` are populated).
    pub cp_indices: [usize; MAX_BSPLINE_COLS],
    /// Cox–de Boor basis weights for `cp_indices` at the closest parameter (`0..=degree`).
    pub basis: [f64; MAX_BSPLINE_COLS],
    /// Whether the closest point is interior, C1-smooth, orthogonal, non-degenerate, and
    /// unambiguous so the envelope-theorem gradient applies directly.
    pub analytic_grad_ok: bool,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn curve_query_data_keeps_its_serde_names() {
        assert_eq!(
            serde_json::to_string(&CubicStanding::Chord).unwrap(),
            "\"chord\""
        );
        let s = PlaneSection::Meets {
            points: vec![Vec2::new(1.0, 2.0)],
            in_plane: Vec::new(),
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.starts_with("{\"meets\":"), "{json}");
        assert_eq!(serde_json::from_str::<PlaneSection>(&json).unwrap(), s);
        assert_eq!(
            serde_json::to_string(&PlaneSection::InPlane).unwrap(),
            "\"in_plane\""
        );
    }
}

/// What an ellipse is measured against ([`EllipseClosest`], solidcore-ops'
/// `curve::ellipse_closest`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EllipseTarget {
    /// A point.
    Point {
        /// The point.
        point: [f64; 3],
    },
    /// The segment between two points.
    Segment {
        /// One end.
        start: [f64; 3],
        /// The other end.
        end: [f64; 3],
    },
    /// A circle (`angle` a full turn) or a circular arc: from `center + radius * start`,
    /// `angle` radians round `normal` by the right hand.
    Arc {
        /// Its centre.
        center: [f64; 3],
        /// The normal of its plane.
        normal: [f64; 3],
        /// The direction from the centre to its start, perpendicular to `normal`.
        start: [f64; 3],
        /// Its radius.
        radius: f64,
        /// How far round it runs, in radians, in `(0, 2π]`.
        angle: f64,
    },
    /// A plane that runs on for ever.
    Plane {
        /// A point on it.
        point: [f64; 3],
        /// Its normal.
        normal: [f64; 3],
    },
    /// Another whole ellipse (or circle) record.
    Ellipse {
        /// The ellipse.
        curve: crate::brep::Curve,
    },
}

/// The closest points of an ellipse, over a range of its parameter, and an [`EllipseTarget`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EllipseClosest {
    /// The ellipse's parameter at `on_ellipse`, the record's (radians), within the range asked.
    pub parameter: f64,
    /// The point on the ellipse.
    pub on_ellipse: [f64; 3],
    /// The point on the target.
    pub on_target: [f64; 3],
    /// The distance between the two.
    pub distance: f64,
    /// Whether the answer is proved closest: by a closed form, or by a search whose certified
    /// lower bound closed to within its tolerance (1e-9 of the ellipse's size). False where the
    /// search stopped at its split limit first.
    pub certified: bool,
    /// How much lower than `distance` the true closest distance could be: 0 for a closed form,
    /// within the tolerance where certified, the bound left open where not.
    pub gap: f64,
}
