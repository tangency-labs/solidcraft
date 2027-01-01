//! Curve queries as data: where a curve is nearest a point or a ray ([`CurvePoint`],
//! [`CurveRayPoint`]), where two curves cross ([`Crossing`]), where a curve meets another, a plane
//! or a face ([`Meets`]) and which of those places was chosen ([`KeptMeet`]), where a point is
//! straight over a face ([`Feet`]), where a curve lies in a plane ([`PlaneSection`], [`PlanePart`]), what an imported cubic Bézier stands as ([`CubicStanding`],
//! [`CubicPiece`]) and what a fit spline's bounds certify ([`FitSplineBounds`]). Plain data: the
//! queries themselves are the kernel's, through solidcore-ops' `curve` and `curve_fit`.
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

/// A place where a curve crosses or touches another curve, a plane or a face.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meet {
    /// The first curve's point there.
    pub at: Vec3,
    /// The first curve's unit tangent there, the way it runs.
    pub along: Vec3,
    /// The second curve's unit tangent there, or the unit normal of the plane or the face (out
    /// of its body); zero where a face has none (the tip of a cone).
    pub across: Vec3,
    /// Whether they touch there without crossing, to within the angle the model's tolerance
    /// leaves open at a touch.
    pub touch: bool,
    /// Where it is on the picks themselves, whatever they are moved by: how far along the first
    /// curve and along the second one, or across the face in its two directions, each from 0 to 1
    /// by the kernel's own parameter, which is not the length.
    /// Zero for what has no such place (a line without ends, a plane).
    pub own: [f64; 2],
}

/// Where a curve meets another curve, a plane or a face.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Meets {
    /// The places where they cross or touch, in order along the first curve.
    pub points: Vec<Meet>,
    /// The two ends of each stretch along which the first curve runs in the other one.
    pub shared: Vec<[Vec3; 2]>,
    /// Whether [`Meet::across`] is a normal (a plane or a face), not a second curve's tangent.
    pub on_surface: bool,
    /// Whether the first curve closes on itself, so its order starts anywhere along it.
    pub closed: bool,
    /// Which of the two numbers of [`Meet::own`] go round: 1 is the same place as 0.
    pub round: [bool; 2],
    /// The sides the first curve and what it meets lie to, by which a turned curve is told from
    /// one that was not: the unit normal of the plane a curve lies in, or of the plane that is
    /// met. Zero where there is none. An intersection leaves both zero: who picked the curves
    /// knows their planes.
    pub facing: [Vec3; 2],
    /// Whether the two can meet at one place only (two lines, or a line and a plane), so that the
    /// place where they meet is always the same one.
    pub once: bool,
}

/// Where a point is straight over a face: the places it projects to square to the face and nearest
/// to it, seen from around each.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Feet {
    /// The places, the nearest first. A place is no crossing: [`Meet::along`] is zero.
    pub meets: Meets,
    /// How many of them, from the first, are equally near.
    pub tied: usize,
    /// Whether the edge of the face is nearer than all of them: the point is beside the face.
    pub beside: bool,
    /// Whether the face bends round the point, as a cylinder does round its axis, so that no place
    /// stands out as the nearest.
    pub around: bool,
}

/// One chosen place of a [`Meets`], as it is saved to be found again after the curves change.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptMeet {
    /// Where it was when it was chosen.
    pub at: Vec3,
    /// [`Meet::along`] there; zero for a place a point projects to ([`Feet`]).
    pub along: Vec3,
    /// [`Meet::across`] there.
    pub across: Vec3,
    /// Its place, from 0, among the `of` places that cross the same way (a touch counts with
    /// them), in order along the first curve.
    pub place: usize,
    /// How many crossed the same way.
    pub of: usize,
    /// [`Meets::facing`] when it was chosen.
    pub facing: [Vec3; 2],
    /// [`Meet::own`] when it was chosen; `None` in a design saved without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own: Option<[f64; 2]>,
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
