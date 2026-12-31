//! 3D sketch constraints (#10608): relations among the fit points of curves drawn in a 3D sketch
//! ([`crate::Wire::fit`]), solved in a pass of their own after the planar sketch. The planar
//! solve never sees them and a 3D constraint never moves planar geometry; their freedoms and
//! their failures are reported apart from the planar sketch's ([`WireReport`]).
//!
//! A constraint names a drawn curve by its wire id and one of its fit points by index
//! ([`WirePoint`]). Axes are those of the wires' own coordinate space ([`crate::WireSpace`]): a
//! sketch in a component is constrained in the component's frame. All wires one constraint
//! names share a space.
//!
//! Points made coincident are one unknown, and a fixed point is a constant. The rest is solved
//! group by connected group with Levenberg–Marquardt, each constraint's exact Jacobian coming
//! from the same formula as its residuals ([`dual`]).

use std::collections::{HashMap, HashSet, VecDeque, hash_map::Entry};

use cad_geom::det::DetMath;

use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use crate::linalg::{self, Mat, Reduced};
use crate::model::{CEILING_CONSTRAINTS, Result, Sketch, SketchError, in_range3};
use crate::sparse::{Normal, Pattern, Slots};
use crate::union_find::{find, union};
use crate::wire::{Wire, arc_from_3_points, arc_polyline};

#[path = "wire_dual.rs"]
mod dual;
use cad_geom::constraint::values::{arc_circle_points, circle_points, plane_abs_distance, plane_normal, plane_point, point_to_curve_distance_sq};
use cad_geom::constraint::{self, circumcenter, circumradius, size, unit, weight};
use cad_geom::isolated;
use dual::{Dual, Num, V};

/// Every residual below this (mm) ends the solve.
const TOL: f64 = 1e-10;
/// A solution is accepted when every residual is below this (mm).
pub const ACCEPT: f64 = 1e-6;
/// Most Levenberg–Marquardt iterations per connected group.
const MAX_ITERS: usize = 200;
/// Most unknowns (point coordinates) in one connected group: the normal equations are dense.
pub const MAX_WIRE_VARS: usize = 1_500;
/// Most residual rows in one connected group: the freedom count reads a dense Jacobian of
/// rows by unknowns (at most 36 MB).
pub const MAX_WIRE_ROWS: usize = 2 * MAX_WIRE_VARS;
/// The multiply-adds one solve may spend on its linear systems and its freedom count, a few
/// seconds' work at most. A design that asks for more is left where it is and reported as too large to
/// solve in time, rather than hold the window.
const WORK_BUDGET: f64 = 4e9;
/// The most a point moves in one solver step, as a share of its group's size (more when a length
/// or a dragged point has further to go): a step that turns a line moves its end along an arc in
/// small steps, rather than straight off to where the linear model says, which stretches it.
const MAX_STEP: f64 = 0.05;
/// A solve gives up on a group once it has stalled far from a solution: over the last
/// `STALL_ITERS` iterations the sum of squared residuals fell by at most `STALL_DECREASE` of
/// itself while the largest residual is above `STALL_RESIDUAL` (mm), as the planar solve does.
const STALL_ITERS: usize = 20;
const STALL_DECREASE: f64 = 1e-5;
const STALL_RESIDUAL: f64 = 1e-4;
/// Two fit points closer than this (mm) meet: drawn end to end, they are joined.
pub(crate) const MEET: f64 = 1e-9;
/// Chord-height tolerance (mm) of a re-sampled arc, as when it was drawn.
const ARC_TOL: f64 = 1e-3;
/// The least movement, in model units, that counts as a constrained move reaching towards its
/// target ([`Sketch::move_drawn_points_towards`]): well above the solver's rounding, well below any
/// move a person asks for.
const PROGRESS: f64 = 1e-6;

/// One fit point of a drawn 3D curve: `index` into its wire's `fit`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct WirePoint {
    pub wire: String,
    pub index: usize,
}

/// An axis of the wires' coordinate space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn unit(self) -> Vec3 {
        match self {
            Axis::X => Vec3::new(1.0, 0.0, 0.0),
            Axis::Y => Vec3::new(0.0, 1.0, 0.0),
            Axis::Z => Vec3::new(0.0, 0.0, 1.0),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Axis::X => "x",
            Axis::Y => "y",
            Axis::Z => "z",
        }
    }
    /// The axis a direction runs along, either way, when it runs along one.
    pub fn along(d: Vec3) -> Option<Axis> {
        let n = d.len();
        [Axis::X, Axis::Y, Axis::Z].into_iter().find(|a| n > 1e-12 && d.cross(a.unit()).len() <= 1e-9 * n)
    }
}

/// The expressions placing a 3D point, over the design's parameters, in the coordinates of its
/// curve's space; a coordinate without one keeps the number in its Fix.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PointExprs3 {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<String>,
}

impl PointExprs3 {
    /// The expressions set, each with what it sets.
    pub fn list(&self) -> Vec<(&'static str, &String)> {
        [("3D Point X", &self.x), ("3D Point Y", &self.y), ("3D Point Z", &self.z)]
            .into_iter()
            .filter_map(|(what, e)| e.as_ref().map(|e| (what, e)))
            .collect()
    }

    /// Mutable view of [`PointExprs3::list`], for renaming the parameters they refer to.
    pub fn list_mut(&mut self) -> Vec<&mut String> {
        [&mut self.x, &mut self.y, &mut self.z].into_iter().filter_map(Option::as_mut).collect()
    }

    /// Each axis's expression, in x, y, z order.
    pub fn by_axis(&self) -> [Option<&String>; 3] {
        [self.x.as_ref(), self.y.as_ref(), self.z.as_ref()]
    }
}

/// Most a 3D length dimension may ask for (mm).
pub const MAX_WIRE_LENGTH: f64 = 1e6;
/// The shortest distance a 3D distance dimension drives (mm): a distance of nothing has no
/// direction to move along; two points at one place are made coincident instead.
const MIN_WIRE_DISTANCE: f64 = 1e-6;
/// An angle this close to 0 or 180 degrees (radians) holds the lines parallel, the way it was
/// asked (2 freedoms, not 1).
const PARALLEL_ANGLE: f64 = 1e-9;

/// An origin plane of the wires' coordinate space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginPlane {
    Xy,
    Yz,
    Xz,
}

impl OriginPlane {
    /// Its unit normal (XY's is +Z, YZ's +X, XZ's +Y).
    pub fn normal(self) -> Vec3 {
        match self {
            OriginPlane::Xy => Vec3::new(0.0, 0.0, 1.0),
            OriginPlane::Yz => Vec3::new(1.0, 0.0, 0.0),
            OriginPlane::Xz => Vec3::new(0.0, 1.0, 0.0),
        }
    }
    /// The plane a name gives: `xy`, `yz` or `xz` (either case, either order).
    pub fn from_name(name: &str) -> Option<OriginPlane> {
        match name.to_ascii_lowercase().as_str() {
            "xy" | "yx" => Some(OriginPlane::Xy),
            "yz" | "zy" => Some(OriginPlane::Yz),
            "xz" | "zx" => Some(OriginPlane::Xz),
            _ => None,
        }
    }
}

/// A plane of the model a 3D constraint is held to (#10616): an origin plane by name
/// (`LinkSource::Plane`), a construction plane by id (`LinkSource::ConstructionPlane`), or a planar face of a body (`LinkSource::Face`, kept by its face
/// name like other face references). The document resolves it, exactly, whenever the sketch's
/// links are refreshed; until then it is unresolved and the constraint does not solve.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelPlane {
    pub source: crate::LinkSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_name: Option<String>,
    /// Where it is now, in the 3D curves' component coordinates. Not saved.
    #[serde(skip)]
    pub resolved: Option<cad_values::Plane>,
    /// Face index in the same current body as `resolved`, for duplicate-target checks. Not saved.
    #[serde(skip)]
    pub resolved_face: Option<usize>,
}

impl PartialEq for ModelPlane {
    /// The saved plane reference, independent of its transient resolution.
    fn eq(&self, other: &ModelPlane) -> bool {
        self.source == other.source && self.face_name == other.face_name
    }
}

impl ModelPlane {
    /// Whether two references currently name the same target. A persistent face family may
    /// resolve to different trimmed faces, so its name alone does not identify a target.
    fn same_target(&self, other: &Self) -> bool {
        match (&self.source, &other.source, self.resolved_face, other.resolved_face) {
            (crate::LinkSource::Face { body, .. }, crate::LinkSource::Face { body: other, .. }, Some(a), Some(b)) => body == other && a == b,
            _ => self == other,
        }
    }
}

/// The plane a 3D plane constraint is held to: an origin plane of the curves' space (saved as
/// `"xy"`, `"yz"` or `"xz"`) or a plane of the model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PlaneOf {
    Origin(OriginPlane),
    Model(Box<ModelPlane>),
}

impl From<OriginPlane> for PlaneOf {
    fn from(p: OriginPlane) -> PlaneOf {
        PlaneOf::Origin(p)
    }
}

impl PlaneOf {
    /// A point on the plane and its unit normal; `None` for a model plane not resolved yet.
    pub fn frame(&self) -> Option<(Vec3, Vec3)> {
        match self {
            PlaneOf::Origin(p) => Some((Vec3::ZERO, p.normal())),
            PlaneOf::Model(m) => m.resolved.map(|p| (p.origin, plane_normal(&p))),
        }
    }
    /// Whether these references currently identify the same origin plane or model target.
    fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (PlaneOf::Origin(a), PlaneOf::Origin(b)) => a == b,
            (PlaneOf::Model(a), PlaneOf::Model(b)) => a.same_target(b),
            _ => false,
        }
    }

    /// The origin plane, when it is one.
    pub fn origin_plane(&self) -> Option<OriginPlane> {
        match self {
            PlaneOf::Origin(p) => Some(*p),
            PlaneOf::Model(_) => None,
        }
    }
    /// The model plane, when it is one.
    pub fn model(&self) -> Option<&ModelPlane> {
        match self {
            PlaneOf::Model(m) => Some(m),
            PlaneOf::Origin(_) => None,
        }
    }
}

/// What a 3D constraint asks for. Its points and lines are drawn 3D geometry, which the solve
/// moves, or fixed geometry it is held to (#10616): a 3D curve included from the model (its
/// ends, and its line or circle), or a point or curve of the sketch's own 2D geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WireConstraintKind {
    /// Two fit points at the same place.
    Coincident { a: WirePoint, b: WirePoint },
    /// A fit point on the infinite line through a drawn 3D line.
    PointOnLine { p: WirePoint, line: String },
    /// A point held at the middle of a straight line in three dimensions.
    Midpoint { p: WirePoint, line: String },
    /// A fit point held where it was fixed. With `exprs`, those coordinates follow the design's
    /// parameters (applied before each solve).
    Fix {
        p: WirePoint,
        at: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exprs: Option<Box<PointExprs3>>,
    },
    /// A drawn 3D line parallel to an axis.
    AlongAxis { line: String, axis: Axis },
    /// The distance between two fit points (a line's length is the distance between its ends).
    Distance { a: WirePoint, b: WirePoint, value: f64 },
    /// The distance from `a` to `b` along an axis, the way it was measured: `reversed` when `b`
    /// lay before `a` along the axis, so the dimension keeps that side.
    AxisDistance {
        a: WirePoint,
        b: WirePoint,
        axis: Axis,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reversed: bool,
        value: f64,
    },
    /// The angle (radians, 0 to π) between the directions of two drawn 3D lines, each from its
    /// start to its end, or from its end to its start where `*_reversed`: two lines that meet
    /// are measured from the end they share, as the corner they make.
    Angle {
        a: String,
        b: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        a_reversed: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        b_reversed: bool,
        value: f64,
    },
    /// The distance between the infinite lines through two lines, at least one of them drawn in 3D.
    /// `parallel`, as they were when it was made or as a Parallel holds them: how far `b`'s start is
    /// from `a`'s line. Else the shortest distance between the two, on the side `b` was on
    /// (`reversed`).
    LinesDistance {
        a: String,
        b: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        parallel: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reversed: bool,
        value: f64,
    },
    /// The radius of a drawn 3D arc.
    Radius { arc: String, value: f64 },
    /// The diameter of a drawn 3D arc.
    Diameter { arc: String, value: f64 },
    /// The length of a drawn 3D arc along its curve.
    ArcLength { arc: String, value: f64 },
    /// Two drawn 3D lines parallel (either way round).
    Parallel { a: String, b: String },
    /// Two drawn 3D lines square to each other (they need not meet).
    Perpendicular { a: String, b: String },
    /// Two drawn 3D lines on one infinite line.
    Collinear { a: String, b: String },
    /// Two drawn 3D lines of equal length, or with `arcs` two drawn 3D arcs of equal radius.
    Equal {
        a: String,
        b: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        arcs: bool,
    },
    /// A drawn 3D line tangent to a drawn 3D arc where they meet: the line's end `line_end`
    /// (0: start, 1: end) on the arc's end `arc_end` (0: start, 2: end), the line leaving it the
    /// way the arc runs on past that end (in its plane, without folding back over the arc).
    Tangent { line: String, arc: String, line_end: usize, arc_end: usize },
    /// A drawn 3D line parallel to a plane.
    ParallelToPlane { line: String, plane: PlaneOf },
    /// A drawn 3D line perpendicular to a plane.
    PerpendicularToPlane { line: String, plane: PlaneOf },
    /// A drawn 3D curve (line, arc, or control-point spline) tangent to a target curve: a 2D
    /// line, circle or arc, a straight or circular model edge, or a drawn 3D line or arc.
    /// `end` is `None` for a free drawn 3D line tangent to a circle (either end may slide), or
    /// `Some(fit_index)` for the constrained end (`0`/`1` on a line, `0`/`2` on an arc, `0`/`last`
    /// on a control-point spline).
    TangentCurve {
        curve: String,
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<usize>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        curve_is_arc: bool,
    },
    /// A drawn 3D curve (line, arc, or control-point spline) tangent to a plane: a line lies on
    /// the plane, while an arc or control-point spline's `end` lies on the plane with its tangent
    /// parallel to it.
    TangentToPlane {
        curve: String,
        plane: PlaneOf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<usize>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        curve_is_arc: bool,
    },
    /// Two points mirror images of each other across a plane.
    Symmetric { a: WirePoint, b: WirePoint, plane: PlaneOf },
    /// A fit point on a plane.
    OnPlane { p: WirePoint, plane: PlaneOf },
    /// The signed distance of a fit point from a plane, along its normal (`reversed`: on the
    /// plane's back side, the way it was measured).
    PlaneDistance {
        p: WirePoint,
        plane: PlaneOf,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reversed: bool,
        value: f64,
    },
    /// The shortest distance of a point from the infinite line through a drawn 3D line, a
    /// straight included model edge or a 2D line.
    LineDistance { p: WirePoint, line: String, value: f64 },
    /// The angle (radians, 0 to π/2) between a drawn 3D line and a plane, the line rising from
    /// its start towards the plane's normal (`reversed`: away from it, the way it was measured).
    PlaneAngle {
        line: String,
        plane: PlaneOf,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reversed: bool,
        value: f64,
    },
    /// A drawn 3D point on a curve it is held to (#10616): a straight or circular 3D curve
    /// included from the model, a 2D line, circle or arc of the sketch, or a drawn 3D arc's
    /// circle. A straight curve is taken as its infinite line, a circular one as its whole circle.
    PointOnCurve { p: WirePoint, curve: String },
}

impl WireConstraintKind {
    /// The fit points it reads, lines as their two ends.
    pub fn points(&self) -> Vec<WirePoint> {
        let ends = |line: &str| [WirePoint { wire: line.to_string(), index: 0 }, WirePoint { wire: line.to_string(), index: 1 }];
        match self {
            WireConstraintKind::Coincident { a, b } | WireConstraintKind::Symmetric { a, b, .. } => vec![a.clone(), b.clone()],
            WireConstraintKind::PointOnLine { p, line }
            | WireConstraintKind::Midpoint { p, line }
            | WireConstraintKind::LineDistance { p, line, .. } => {
                let mut v = vec![p.clone()];
                v.extend(ends(line));
                v
            }
            WireConstraintKind::Fix { p, .. } => vec![p.clone()],
            WireConstraintKind::AlongAxis { line, .. } => ends(line).to_vec(),
            WireConstraintKind::Distance { a, b, .. } | WireConstraintKind::AxisDistance { a, b, .. } => vec![a.clone(), b.clone()],
            WireConstraintKind::Angle { a, b, .. } | WireConstraintKind::LinesDistance { a, b, .. } => ends(a).into_iter().chain(ends(b)).collect(),
            WireConstraintKind::Radius { arc, .. } | WireConstraintKind::Diameter { arc, .. } | WireConstraintKind::ArcLength { arc, .. } => {
                (0..3).map(|index| WirePoint { wire: arc.clone(), index }).collect()
            }
            WireConstraintKind::Parallel { a, b } | WireConstraintKind::Perpendicular { a, b } | WireConstraintKind::Collinear { a, b } => {
                ends(a).into_iter().chain(ends(b)).collect()
            }
            WireConstraintKind::Equal { a, b, arcs } => {
                let n = if *arcs { 3 } else { 2 };
                (0..n).map(|index| WirePoint { wire: a.clone(), index }).chain((0..n).map(|index| WirePoint { wire: b.clone(), index })).collect()
            }
            WireConstraintKind::Tangent { line, arc, .. } => {
                ends(line).into_iter().chain((0..3).map(|index| WirePoint { wire: arc.clone(), index })).collect()
            }
            WireConstraintKind::ParallelToPlane { line, .. }
            | WireConstraintKind::PerpendicularToPlane { line, .. }
            | WireConstraintKind::PlaneAngle { line, .. } => ends(line).to_vec(),
            // `TangentCurve` and `TangentToPlane` resolve their fit points in `operands` /
            // `operand_refs` (see `tangent_curve_indices`), like `PointOnCurve` for its curve.
            WireConstraintKind::TangentCurve { .. } | WireConstraintKind::TangentToPlane { .. } => Vec::new(),
            WireConstraintKind::OnPlane { p, .. } | WireConstraintKind::PlaneDistance { p, .. } => vec![p.clone()],
            // The curve's points are its own (see `Sketch::operands`).
            WireConstraintKind::PointOnCurve { p, .. } => vec![p.clone()],
        }
    }

    /// The wires it names.
    pub fn wires(&self) -> Vec<&str> {
        match self {
            WireConstraintKind::Coincident { a, b } | WireConstraintKind::Symmetric { a, b, .. } => vec![&a.wire, &b.wire],
            WireConstraintKind::PointOnLine { p, line }
            | WireConstraintKind::Midpoint { p, line }
            | WireConstraintKind::LineDistance { p, line, .. } => vec![&p.wire, line],
            WireConstraintKind::Fix { p, .. } => vec![&p.wire],
            WireConstraintKind::AlongAxis { line, .. } => vec![line],
            WireConstraintKind::Distance { a, b, .. } | WireConstraintKind::AxisDistance { a, b, .. } => vec![&a.wire, &b.wire],
            WireConstraintKind::Angle { a, b, .. } | WireConstraintKind::LinesDistance { a, b, .. } => vec![a, b],
            WireConstraintKind::Radius { arc, .. } | WireConstraintKind::Diameter { arc, .. } | WireConstraintKind::ArcLength { arc, .. } => {
                vec![arc]
            }
            WireConstraintKind::Parallel { a, b }
            | WireConstraintKind::Perpendicular { a, b }
            | WireConstraintKind::Collinear { a, b }
            | WireConstraintKind::Equal { a, b, .. } => vec![a, b],
            WireConstraintKind::Tangent { line, arc, .. } => vec![line, arc],
            WireConstraintKind::ParallelToPlane { line, .. }
            | WireConstraintKind::PerpendicularToPlane { line, .. }
            | WireConstraintKind::PlaneAngle { line, .. } => vec![line],
            WireConstraintKind::TangentCurve { curve, target, .. } => vec![curve, target],
            WireConstraintKind::TangentToPlane { curve, .. } => vec![curve],
            WireConstraintKind::OnPlane { p, .. } | WireConstraintKind::PlaneDistance { p, .. } => vec![&p.wire],
            WireConstraintKind::PointOnCurve { p, curve } => vec![&p.wire, curve],
        }
    }

    /// The model plane it is held to, if any.
    pub fn model_plane(&self) -> Option<&ModelPlane> {
        self.plane().and_then(PlaneOf::model)
    }

    /// The plane it is held to, if any.
    pub fn plane(&self) -> Option<&PlaneOf> {
        match self {
            WireConstraintKind::ParallelToPlane { plane, .. }
            | WireConstraintKind::PerpendicularToPlane { plane, .. }
            | WireConstraintKind::TangentToPlane { plane, .. }
            | WireConstraintKind::Symmetric { plane, .. }
            | WireConstraintKind::OnPlane { plane, .. }
            | WireConstraintKind::PlaneDistance { plane, .. }
            | WireConstraintKind::PlaneAngle { plane, .. } => Some(plane),
            _ => None,
        }
    }

    /// Mutable view of [`Self::plane`].
    pub fn plane_mut(&mut self) -> Option<&mut PlaneOf> {
        match self {
            WireConstraintKind::ParallelToPlane { plane, .. }
            | WireConstraintKind::PerpendicularToPlane { plane, .. }
            | WireConstraintKind::TangentToPlane { plane, .. }
            | WireConstraintKind::Symmetric { plane, .. }
            | WireConstraintKind::OnPlane { plane, .. }
            | WireConstraintKind::PlaneDistance { plane, .. }
            | WireConstraintKind::PlaneAngle { plane, .. } => Some(plane),
            _ => None,
        }
    }

    /// Whether it can be solved now: a model plane it is held to has been resolved.
    fn resolved(&self) -> bool {
        self.plane().is_none_or(|p| p.frame().is_some())
    }

    /// Whether it is a dimension (it has a value).
    pub fn is_dimension(&self) -> bool {
        self.value().is_some()
    }

    /// A dimension's value (mm, or radians for an angle).
    pub fn value(&self) -> Option<f64> {
        match self {
            WireConstraintKind::Distance { value, .. }
            | WireConstraintKind::AxisDistance { value, .. }
            | WireConstraintKind::Angle { value, .. }
            | WireConstraintKind::LinesDistance { value, .. }
            | WireConstraintKind::Radius { value, .. }
            | WireConstraintKind::Diameter { value, .. }
            | WireConstraintKind::ArcLength { value, .. }
            | WireConstraintKind::PlaneDistance { value, .. }
            | WireConstraintKind::LineDistance { value, .. }
            | WireConstraintKind::PlaneAngle { value, .. } => Some(*value),
            _ => None,
        }
    }

    /// Set a dimension's value; other constraints are unchanged.
    pub fn set_value(&mut self, v: f64) {
        match self {
            WireConstraintKind::Distance { value, .. }
            | WireConstraintKind::AxisDistance { value, .. }
            | WireConstraintKind::Angle { value, .. }
            | WireConstraintKind::LinesDistance { value, .. }
            | WireConstraintKind::Radius { value, .. }
            | WireConstraintKind::Diameter { value, .. }
            | WireConstraintKind::ArcLength { value, .. }
            | WireConstraintKind::PlaneDistance { value, .. }
            | WireConstraintKind::LineDistance { value, .. }
            | WireConstraintKind::PlaneAngle { value, .. } => *value = v,
            _ => {}
        }
    }

    /// Whether its residuals say how far a point has still to go: lengths, not angles (an angle's
    /// residual is weighed into mm too, but turning a line moves its end along an arc, in steps).
    fn in_mm(&self) -> bool {
        !matches!(
            self,
            WireConstraintKind::Angle { .. }
                | WireConstraintKind::PlaneAngle { .. }
                | WireConstraintKind::Parallel { .. }
                | WireConstraintKind::Perpendicular { .. }
                | WireConstraintKind::ParallelToPlane { .. }
                | WireConstraintKind::PerpendicularToPlane { .. }
                // Their direction rows, weighed into mm, would let a turned line step far.
                | WireConstraintKind::Collinear { .. }
                | WireConstraintKind::Tangent { .. }
                | WireConstraintKind::TangentCurve { .. }
                | WireConstraintKind::TangentToPlane { .. }
        )
    }

    /// Whether its value is an angle.
    pub fn is_angle(&self) -> bool {
        matches!(self, WireConstraintKind::Angle { .. } | WireConstraintKind::PlaneAngle { .. })
    }

    /// What a dimension measures with its points at `at` (in [`Self::points`] order); `None`
    /// where it measures nothing (an arc whose points are in a line has no radius).
    fn measure_at(&self, at: &[Vec3]) -> Option<f64> {
        let p = |i: usize| at.get(i).copied().unwrap_or(Vec3::ZERO);
        let v = match self {
            WireConstraintKind::Distance { .. } => p(0).dist(p(1)),
            WireConstraintKind::LineDistance { .. } => line_distance::<f64>(dual::of(p(0)), dual::of(p(1)), dual::of(p(2))),
            WireConstraintKind::AxisDistance { axis, reversed, .. } => {
                let d = constraint::plane_distance::<f64>(dual::of(p(1)), dual::of(p(0)), dual::of(axis.unit()));
                if *reversed { -d } else { d }
            }
            WireConstraintKind::Angle { a_reversed, b_reversed, .. } => {
                let (u, v) = (directed(p(0), p(1), *a_reversed), directed(p(2), p(3), *b_reversed));
                u.cross(v).len().det_atan2(u.dot(v))
            }
            WireConstraintKind::LinesDistance { parallel, reversed, .. } => {
                constraint::lines_distance::<f64>([p(0), p(1), p(2), p(3)].map(dual::of), *parallel, *reversed)
            }
            WireConstraintKind::Radius { .. } | WireConstraintKind::Diameter { .. } | WireConstraintKind::ArcLength { .. } => {
                let (a, b, c) = (p(0), p(1), p(2));
                let twice_area = (b - a).cross(c - a).len();
                if twice_area <= 1e-12 * (a.dist(b) * c.dist(a)).max(1e-300) {
                    return None;
                }
                let radius = a.dist(b) * b.dist(c) * c.dist(a) / (2.0 * twice_area);
                match self {
                    WireConstraintKind::Diameter { .. } => 2.0 * radius,
                    WireConstraintKind::ArcLength { .. } => constraint::arc_length::<f64>(dual::of(a), dual::of(b), dual::of(c)),
                    _ => radius,
                }
            }
            WireConstraintKind::PlaneDistance { plane, reversed, .. } => {
                let (o, n) = plane.frame()?;
                let d = constraint::plane_distance::<f64>(dual::of(p(0)), dual::of(o), dual::of(n));
                if *reversed { -d } else { d }
            }
            WireConstraintKind::PlaneAngle { plane, .. } => {
                let (_, n) = plane.frame()?;
                constraint::plane_angle::<f64>(dual::of(p(0)), dual::of(p(1)), dual::of(n)).0.abs()
            }
            _ => return None,
        };
        v.is_finite().then_some(v)
    }

    /// Its residuals, from the positions of [`Self::points`] in that order, appended to `out`.
    fn residuals<T: Num>(&self, at: &[V<T>], out: &mut Vec<T>) {
        let zero = V { x: T::num(0.0), y: T::num(0.0), z: T::num(0.0) };
        let p = |i: usize| at.get(i).copied().unwrap_or(zero);
        match self {
            WireConstraintKind::Midpoint { .. } => out.extend(constraint::values::midpoint(p(0), p(1), p(2))),
            WireConstraintKind::Coincident { .. } => out.extend((p(0) - p(1)).xyz()),
            WireConstraintKind::PointOnLine { .. } => {
                out.extend(constraint::values::point_on_curve(p(0), at.get(1..).unwrap_or(&[])));
            }
            WireConstraintKind::Fix { at, .. } => out.extend((p(0) - dual::of(*at)).xyz()),
            WireConstraintKind::AlongAxis { axis, .. } => {
                let d = p(1) - p(0);
                out.extend(match axis {
                    Axis::X => [d.y, d.z],
                    Axis::Y => [d.z, d.x],
                    Axis::Z => [d.x, d.y],
                });
            }
            WireConstraintKind::Distance { value, .. } => out.push((p(1) - p(0)).len() - T::num(*value)),
            WireConstraintKind::LineDistance { value, .. } => out.push(line_distance(p(0), p(1), p(2)) - T::num(*value)),
            WireConstraintKind::AxisDistance { axis, reversed, value, .. } => {
                let d = constraint::plane_distance(p(1), p(0), dual::of(axis.unit()));
                out.push(if *reversed { -d } else { d } - T::num(*value));
            }
            WireConstraintKind::LinesDistance { parallel, reversed, value, .. } => {
                out.push(constraint::lines_distance([p(0), p(1), p(2), p(3)], *parallel, *reversed) - T::num(*value));
            }
            WireConstraintKind::Angle { a_reversed, b_reversed, value, .. } => {
                // Weighed by the lines' size (a constant of the step, so shrinking a line gains
                // nothing): residuals in mm, so the angle weighs as much as a length at any size.
                let (du, dv) = (directed(p(0), p(1), *a_reversed), directed(p(2), p(3), *b_reversed));
                let (u, v, w) = (unit(du), unit(dv), size(du, dv));
                if *value <= PARALLEL_ANGLE {
                    // The same direction: smooth where the lines are parallel, unlike the angle.
                    out.extend((u - v).scale(w).xyz());
                } else if *value >= std::f64::consts::PI - PARALLEL_ANGLE {
                    out.extend((u + v).scale(w).xyz());
                } else {
                    // The angle itself: smooth everywhere but where the lines are parallel, which
                    // this value is not (a solve that starts there is nudged off it).
                    out.push((u.cross(v).len().atan2(u.dot(v)) - T::num(*value)) * w);
                }
            }
            WireConstraintKind::Radius { value, .. } => {
                // The circle through the arc's three points: |ab| |bc| |ca| / (2 |ab × ac|).
                out.push(circumradius(p(0), p(1), p(2)) - T::num(*value));
            }
            WireConstraintKind::Diameter { value, .. } => out.push(circumradius(p(0), p(1), p(2)) * T::num(2.0) - T::num(*value)),
            WireConstraintKind::ArcLength { value, .. } => out.push(constraint::arc_length(p(0), p(1), p(2)) - T::num(*value)),
            // Directions are compared as units, then weighed by the lines' size (a constant of the
            // step, so shrinking a line gains nothing): residuals in mm, so a direction weighs as
            // much as a length at any size.
            WireConstraintKind::Parallel { .. } => {
                // The sine of the angle between them, as a vector: zero either way round.
                let (u, v) = (p(1) - p(0), p(3) - p(2));
                out.extend(unit(u).cross(unit(v)).scale(size(u, v)).xyz());
            }
            // Zero gradient where they start parallel: such a start is nudged off.
            WireConstraintKind::Perpendicular { .. } => {
                let (u, v) = (p(1) - p(0), p(3) - p(2));
                out.push(unit(u).dot(unit(v)) * size(u, v));
            }
            WireConstraintKind::Collinear { .. } => {
                let (u, v) = (p(1) - p(0), p(3) - p(2));
                let d = unit(u);
                out.extend(d.cross(unit(v)).scale(size(u, v)).xyz());
                // b's start on a's line too.
                out.extend((p(2) - p(0)).cross(d).xyz());
            }
            WireConstraintKind::Equal { arcs: true, .. } => out.push(circumradius(p(0), p(1), p(2)) - circumradius(p(3), p(4), p(5))),
            WireConstraintKind::Equal { .. } => out.push((p(1) - p(0)).len() - (p(3) - p(2)).len()),
            WireConstraintKind::Tangent { line_end, arc_end, .. } => {
                // Where the arc ends, the way it runs on past that end: the circle's direction
                // about its normal (the arc runs from start through to end about it), out of
                // the arc. The line leaves the shared end that way, so it cannot fold back.
                let (s, m, e) = (p(2), p(3), p(4));
                let n = (m - s).cross(e - s);
                let center = circumcenter(s, m, e);
                let (at, out_of) = if *arc_end == 0 { (s, -T::num(1.0)) } else { (e, T::num(1.0)) };
                let along = unit(n.cross(at - center)).scale(out_of);
                let (near, far) = if *line_end == 0 { (p(0), p(1)) } else { (p(1), p(0)) };
                out.extend((unit(far - near) - along).scale(weight((far - near).len())).xyz());
                // And the line's end held on the arc's end.
                out.extend((near - at).xyz());
            }
            WireConstraintKind::ParallelToPlane { plane, .. } => {
                let u = p(1) - p(0);
                out.push(unit(u).dot(dual::of(plane_frame(plane).1)) * weight(u.len()));
            }
            WireConstraintKind::PerpendicularToPlane { plane, .. } => {
                out.extend(constraint::perpendicular_to_plane(p(0), p(1), dual::of(plane_frame(plane).1)));
            }
            WireConstraintKind::TangentCurve { end, curve_is_arc, .. } => match (*curve_is_arc, *end, at.len()) {
                (false, None, 5) => out.extend(constraint::line_tangent_to_circle(p(0), p(1), p(2), p(3), p(4))),
                (false, Some(_), 5) => out.extend(constraint::line_end_tangent_to_circle(p(0), p(1), p(2), p(3), p(4))),
                (false, Some(_), 4) => out.extend(constraint::direction_tangent_to_line(p(0), p(1), p(2), p(3))),
                (true, Some(arc_end), 5) => out.extend(constraint::arc_end_tangent_to_line(p(0), p(1), p(2), arc_end, p(3), p(4))),
                (true, Some(arc_end), 6) => out.extend(constraint::arc_end_tangent_to_circle(p(0), p(1), p(2), arc_end, p(3), p(4), p(5))),
                _ => out.push(T::num(f64::NAN)),
            },
            WireConstraintKind::TangentToPlane { plane, end, curve_is_arc, .. } => {
                let (o, n) = plane_frame(plane);
                match (*curve_is_arc, *end) {
                    (false, None) => out.extend(constraint::line_tangent_to_plane(p(0), p(1), dual::of(o), dual::of(n))),
                    (false, Some(_)) => out.extend(constraint::direction_tangent_to_plane(p(0), p(1), dual::of(o), dual::of(n))),
                    (true, Some(arc_end)) => out.extend(constraint::arc_end_tangent_to_plane(p(0), p(1), p(2), arc_end, dual::of(o), dual::of(n))),
                    _ => out.push(T::num(f64::NAN)),
                }
            }
            WireConstraintKind::Symmetric { plane, .. } => {
                let (o, n) = plane_frame(plane);
                out.extend((constraint::across_plane(p(0), dual::of(o), dual::of(n)) - p(1)).xyz());
            }
            WireConstraintKind::OnPlane { plane, .. } => {
                let (o, n) = plane_frame(plane);
                out.push(constraint::plane_distance(p(0), dual::of(o), dual::of(n)));
            }
            WireConstraintKind::PlaneDistance { plane, reversed, value, .. } => {
                let (o, n) = plane_frame(plane);
                let d = constraint::plane_distance(p(0), dual::of(o), dual::of(n));
                out.push(if *reversed { -d } else { d } - T::num(*value));
            }
            WireConstraintKind::PointOnCurve { .. } => {
                out.extend(constraint::values::point_on_curve(p(0), at.get(1..).unwrap_or(&[])));
            }
            WireConstraintKind::PlaneAngle { plane, reversed, value, .. } => {
                out.extend(constraint::plane_angle_residual(p(0), p(1), dual::of(plane_frame(plane).1), *reversed, *value));
            }
        }
    }

    /// Its residuals in plain numbers.
    fn residuals_at(&self, at: &[Vec3]) -> Vec<f64> {
        let at: Vec<V<f64>> = at.iter().map(|p| dual::of(*p)).collect();
        let mut out = Vec::new();
        self.residuals(&at, &mut out);
        out
    }

    /// How many residuals it has with `operands` points.
    fn rows(&self, operands: usize) -> usize {
        self.residuals_at(&vec![Vec3::ZERO; operands]).len()
    }

    /// The same relation, whichever order its operands were given in.
    pub(crate) fn same_as(&self, o: &WireConstraintKind) -> bool {
        use WireConstraintKind::*;
        match (self, o) {
            (Coincident { a, b }, Coincident { a: c, b: d }) => (a == c && b == d) || (a == d && b == c),
            (Midpoint { p, line }, Midpoint { p: q, line: m }) | (PointOnLine { p, line }, PointOnLine { p: q, line: m }) => p == q && line == m,
            (Fix { p, .. }, Fix { p: q, .. }) => p == q,
            (AlongAxis { line, axis }, AlongAxis { line: m, axis: b }) => line == m && axis == b,
            (Parallel { a, b }, Parallel { a: c, b: d })
            | (Perpendicular { a, b }, Perpendicular { a: c, b: d })
            | (Collinear { a, b }, Collinear { a: c, b: d })
            | (Equal { a, b, .. }, Equal { a: c, b: d, .. }) => (a == c && b == d) || (a == d && b == c),
            (Tangent { line, arc, .. }, Tangent { line: m, arc: r, .. }) => line == m && arc == r,
            (ParallelToPlane { line, plane }, ParallelToPlane { line: m, plane: q })
            | (PerpendicularToPlane { line, plane }, PerpendicularToPlane { line: m, plane: q }) => line == m && plane.same_target(q),
            (TangentCurve { curve, target, end, curve_is_arc }, TangentCurve { curve: c2, target: t2, end: e2, curve_is_arc: a2 }) => {
                curve == c2 && target == t2 && end == e2 && curve_is_arc == a2
            }
            (TangentToPlane { curve, plane, end, curve_is_arc }, TangentToPlane { curve: c2, plane: q, end: e2, curve_is_arc: a2 }) => {
                curve == c2 && end == e2 && curve_is_arc == a2 && plane.same_target(q)
            }
            (Symmetric { a, b, plane }, Symmetric { a: c, b: d, plane: q }) => ((a == c && b == d) || (a == d && b == c)) && plane.same_target(q),
            (OnPlane { p, plane }, OnPlane { p: q, plane: r }) => p == q && plane.same_target(r),
            (PointOnCurve { p, curve }, PointOnCurve { p: q, curve: c }) => p == q && curve == c,
            _ => false,
        }
    }

    /// A dimension of the same kind on the same geometry (a second one could only conflict or
    /// repeat it).
    fn same_dimension(&self, o: &WireConstraintKind) -> bool {
        use WireConstraintKind::*;
        let pair = |a: &WirePoint, b: &WirePoint, c: &WirePoint, d: &WirePoint| (a == c && b == d) || (a == d && b == c);
        match (self, o) {
            (Distance { a, b, .. }, Distance { a: c, b: d, .. }) => pair(a, b, c, d),
            (AxisDistance { a, b, axis, .. }, AxisDistance { a: c, b: d, axis: e, .. }) => axis == e && pair(a, b, c, d),
            (Angle { a, b, .. }, Angle { a: c, b: d, .. }) => (a == c && b == d) || (a == d && b == c),
            (LinesDistance { a, b, .. }, LinesDistance { a: c, b: d, .. }) => (a == c && b == d) || (a == d && b == c),
            // A radius and a diameter give the same size.
            (Radius { arc, .. } | Diameter { arc, .. }, Radius { arc: other, .. } | Diameter { arc: other, .. })
            | (ArcLength { arc, .. }, ArcLength { arc: other, .. }) => arc == other,
            (LineDistance { p, line, .. }, LineDistance { p: q, line: m, .. }) => p == q && line == m,
            (PlaneDistance { p, plane, .. }, PlaneDistance { p: q, plane: r, .. }) => p == q && plane.same_target(r),
            (PlaneAngle { line, plane, .. }, PlaneAngle { line: m, plane: q, .. }) => line == m && plane.same_target(q),
            _ => false,
        }
    }
}

/// A plane's point and unit normal for a residual; an unresolved model plane (which the solve
/// leaves out, see `WireConstraintKind::resolved`) reads as no plane.
fn plane_frame(plane: &PlaneOf) -> (Vec3, Vec3) {
    plane.frame().unwrap_or((Vec3::ZERO, Vec3::ZERO))
}

/// How far `p` is from the infinite line through `a` and `b`.
fn line_distance<T: Num>(p: V<T>, a: V<T>, b: V<T>) -> T {
    let [x, y, z] = constraint::point_on_line(p, a, b);
    V { x, y, z }.len()
}

/// A line's direction from `a` to `b`, or from `b` to `a` when `reversed`.
fn directed<P: std::ops::Sub<Output = P>>(a: P, b: P, reversed: bool) -> P {
    if reversed { a - b } else { b - a }
}

/// A 3D constraint as a sketch stores it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WireConstraint {
    pub id: String,
    #[serde(flatten)]
    pub kind: WireConstraintKind,
    /// For a dimension: the model parameter that drives its value (e.g. `d1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    /// A driven (reference) dimension: it measures, it does not constrain.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub driven: bool,
    /// For a driven dimension: the read-only parameter name exposing its measured value (#14426).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driven_param: Option<String>,
}

/// How a 3D solve went: apart from the planar sketch's report, whose freedoms and failures it
/// does not change.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WireReport {
    /// Every 3D constraint holds.
    pub ok: bool,
    /// Remaining degrees of freedom of the drawn 3D points (3 per point, less what the 3D
    /// constraints determine). Zero from a solve that did not count them.
    pub dof: usize,
    /// The constraints left violated by a solve that failed.
    pub failing: Vec<String>,
    /// The unknowns of a connected group too large to solve at once ([`MAX_WIRE_VARS`]
    /// unknowns, [`MAX_WIRE_ROWS`] residuals), with its residuals in `oversized_rows`.
    pub oversized: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oversized_rows: Option<usize>,
    /// The solve ran out of work ([`WORK_BUDGET`]) before every group was solved: those left
    /// are where they were, and none of their constraints is said to conflict.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub out_of_time: bool,
    /// The freedom count ran out of work: `dof` counts some groups as if unconstrained.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncounted: bool,
    /// The 3D blends that follow their curves but could not be made again from them as they are
    /// now ([`Sketch::follow_blends`]): each keeps the shape it had.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blends_kept: Vec<String>,
}

impl WireReport {
    fn new() -> WireReport {
        WireReport { ok: true, ..WireReport::default() }
    }

    /// Why it failed, in the words a refused edit uses; `conflict` words the list of the
    /// constraints left violated.
    pub fn failure(&self, conflict: impl FnOnce(&str) -> String) -> String {
        if let Some(n) = self.oversized {
            let rows = self.oversized_rows.unwrap_or(0);
            return format!(
                "the 3D sketch joins {n} unknowns (3D point coordinates) and {rows} constraint equations in one connected group, more than the {MAX_WIRE_VARS} unknowns or {MAX_WIRE_ROWS} equations the 3D solver takes at once: split the 3D curves over several sketches"
            );
        }
        if self.failing.is_empty() && self.out_of_time {
            return "the 3D sketch is too large to solve in time: split its 3D curves over several sketches".into();
        }
        conflict(&self.failing.join(", "))
    }
}

/// The sketch's 3D curves, 2D points and 2D curves by id, built once for a pass over many
/// constraints (the sketch's own lookups search).
struct Ids<'a> {
    wires: HashMap<&'a str, &'a Wire>,
    points: HashMap<&'a str, usize>,
    curves: HashMap<&'a str, usize>,
}

impl<'a> Ids<'a> {
    fn of(sk: &'a Sketch) -> Ids<'a> {
        Ids {
            wires: sk.wires.iter().map(|w| (w.id.as_str(), w)).collect(),
            points: sk.points.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect(),
            curves: sk.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect(),
        }
    }
    fn drawn(&self, id: &str) -> Option<&'a Wire> {
        self.wires.get(id).copied().filter(|w| w.link.is_none() && !w.fit.is_empty())
    }
    fn linked(&self, id: &str) -> Option<&'a Wire> {
        self.wires.get(id).copied().filter(|w| w.link.is_some() && !w.pts.is_empty())
    }
}

/// A constraint operand as the sketch has it: a drawn 3D point the solve moves, or a fixed one.
#[derive(Clone, Copy)]
enum Op {
    Moving(Vec3),
    Fixed(Vec3),
}

impl Op {
    fn at(&self) -> Vec3 {
        match self {
            Op::Moving(at) | Op::Fixed(at) => *at,
        }
    }
}

/// A constraint operand for the solve: a drawn point's slot, or where fixed geometry is.
#[derive(Clone, Copy)]
enum Ref {
    Slot(usize),
    At(Vec3),
}

/// A point of one group's constraint: an unknown (its index), or a constant.
#[derive(Clone, Copy)]
enum Pt {
    Var(usize),
    At(Vec3),
}

/// What a solver block constrains: a user-facing 3D constraint or an internal gauge.
enum BlockKind<'a> {
    Constraint(&'a WireConstraintKind),
    /// Keeps a fillet arc's middle point centered on the chord bisector so it cannot slide
    /// along the circle or collapse onto an endpoint (no user-facing constraint id).
    ArcMidpoint,
}

impl BlockKind<'_> {
    fn in_mm(&self) -> bool {
        match self {
            BlockKind::Constraint(k) => k.in_mm(),
            BlockKind::ArcMidpoint => true,
        }
    }

    fn rows(&self, operands: usize) -> usize {
        match self {
            BlockKind::Constraint(k) => k.rows(operands),
            BlockKind::ArcMidpoint => 1,
        }
    }

    fn residuals<T: Num>(&self, at: &[V<T>], out: &mut Vec<T>) {
        match self {
            BlockKind::Constraint(k) => k.residuals(at, out),
            BlockKind::ArcMidpoint => {
                if let (Some(&s), Some(&m), Some(&e)) = (at.first(), at.get(1), at.get(2)) {
                    out.push(constraint::arc_midpoint(s, m, e));
                } else {
                    out.push(T::num(f64::NAN));
                }
            }
        }
    }
}

/// One constraint of a group, its points as unknowns or constants.
struct Block<'a> {
    id: Option<&'a str>,
    kind: BlockKind<'a>,
    pts: Vec<Pt>,
    /// The distinct unknowns it reads, in the order its derivatives are seeded.
    vars: Vec<usize>,
}

impl Block<'_> {
    #[cfg_attr(not(test), allow(dead_code))]
    fn new<'a>(id: &'a str, kind: &'a WireConstraintKind, pts: Vec<Pt>) -> Block<'a> {
        Self::with_kind(Some(id), BlockKind::Constraint(kind), pts)
    }

    fn with_kind<'a>(id: Option<&'a str>, kind: BlockKind<'a>, pts: Vec<Pt>) -> Block<'a> {
        let mut vars = Vec::new();
        for p in &pts {
            if let Pt::Var(v) = p
                && !vars.contains(v)
            {
                vars.push(*v);
            }
        }
        Block { id, kind, pts, vars }
    }

    fn at(x: &[f64], v: usize) -> Vec3 {
        Vec3::new(x.get(3 * v).copied().unwrap_or(0.0), x.get(3 * v + 1).copied().unwrap_or(0.0), x.get(3 * v + 2).copied().unwrap_or(0.0))
    }

    fn residuals(&self, x: &[f64], out: &mut Vec<f64>) {
        let at: Vec<V<f64>> = self
            .pts
            .iter()
            .map(|p| match p {
                Pt::Var(v) => dual::of(Self::at(x, *v)),
                Pt::At(q) => dual::of(*q),
            })
            .collect();
        self.kind.residuals(&at, out);
    }

    /// Its residuals with their derivatives by [`Self::vars`] (three per unknown).
    fn jacobian(&self, x: &[f64]) -> Vec<Dual> {
        let at: Vec<V<Dual>> = self
            .pts
            .iter()
            .map(|p| match p {
                Pt::Var(v) => {
                    let q = Self::at(x, *v);
                    let k = 3 * self.vars.iter().position(|u| u == v).unwrap_or(0);
                    V { x: Dual::var(q.x, k), y: Dual::var(q.y, k + 1), z: Dual::var(q.z, k + 2) }
                }
                Pt::At(q) => dual::of(*q),
            })
            .collect();
        let mut out = Vec::new();
        self.kind.residuals(&at, &mut out);
        out
    }

    fn holds(&self, x: &[f64]) -> bool {
        let mut r = Vec::new();
        self.residuals(x, &mut r);
        r.iter().all(|v| v.abs() <= ACCEPT)
    }
}

impl Sketch {
    /// A drawn (not linked) 3D curve by id.
    fn drawn_wire(&self, id: &str) -> Option<&Wire> {
        self.wires.iter().find(|w| w.id == id && w.link.is_none() && !w.fit.is_empty())
    }

    /// Whether `id` is a drawn straight 3D line (two fit points, not an arc).
    pub fn is_drawn_line(&self, id: &str) -> bool {
        self.drawn_wire(id).is_some_and(|w| w.fit.len() == 2 && w.arc.is_none())
    }

    /// The fit point a reference names: `<wire>.start`, `<wire>.end`, `<wire>.through` (an
    /// arc's middle point), `<wire>.<n>` (fit point n), or a 3D point's own id. `@` works
    /// like `.` (`<wire>@<n>`, the notation `sketch.move` documents, #31004).
    pub fn wire_point(&self, r: &str) -> Option<WirePoint> {
        if let Some(w) = self.drawn_wire(r).filter(|w| w.fit.len() == 1) {
            return Some(WirePoint { wire: w.id.clone(), index: 0 });
        }
        let (id, role) = r.rsplit_once(['.', '@'])?;
        let w = self.drawn_wire(id)?;
        let n = w.fit.len();
        let index = match role {
            "start" => 0,
            "end" => n.checked_sub(1)?,
            "through" if w.arc.is_some() => 1,
            other => other.parse::<usize>().ok().filter(|i| *i < n)?,
        };
        Some(WirePoint { wire: w.id.clone(), index })
    }

    /// Where a fit point is now.
    pub fn wire_point_at(&self, p: &WirePoint) -> Option<Vec3> {
        self.drawn_wire(&p.wire).and_then(|w| w.fit.get(p.index)).copied()
    }

    /// Where a point operand of a 3D constraint is now: a drawn 3D point, an included curve's end or
    /// a 2D point (through the sketch's plane, once it is resolved).
    pub fn point_operand_at(&self, p: &WirePoint) -> Option<Vec3> {
        self.operand(&Ids::of(self), p).map(|op| op.at())
    }

    /// A point a 3D constraint may be held to (#10616), by reference: a drawn 3D point
    /// ([`Sketch::wire_point`]), the start or end of a 3D curve included from the model
    /// (`<curve>.start`, `.end`, or an included point's own id), or a 2D point of the sketch.
    pub fn point_operand(&self, r: &str) -> Option<WirePoint> {
        // A 2D point whose own id has an `@` in it keeps its name: `wire_point` would read the `@`
        // as a separator (#31004).
        if r.contains('@') && self.point_index(r).is_some() {
            return Some(WirePoint { wire: r.to_string(), index: 0 });
        }
        if let Some(p) = self.wire_point(r) {
            return Some(p);
        }
        if let Some(point) = self.point_by_ref(r) {
            return Some(WirePoint { wire: point.id.clone(), index: 0 });
        }
        if self.linked_wire(r).is_some_and(|w| w.pts.len() == 1) {
            return Some(WirePoint { wire: r.to_string(), index: 0 });
        }
        let (id, role) = r.rsplit_once('.')?;
        self.linked_wire(id)?;
        let index = match role {
            "start" => 0,
            "end" => 1,
            _ => return None,
        };
        Some(WirePoint { wire: id.to_string(), index })
    }

    /// A 3D curve included from the model, by id.
    fn linked_wire(&self, id: &str) -> Option<&Wire> {
        self.wires.iter().find(|w| w.id == id && w.link.is_some() && !w.pts.is_empty())
    }

    /// Whether `id` is a drawn 3D circular arc.
    pub fn is_drawn_arc(&self, id: &str) -> bool {
        self.drawn_wire(id).is_some_and(|w| w.arc.is_some())
    }

    /// Whether `id` is a drawn 3D control-point spline (at least two control points).
    pub fn is_drawn_control_spline(&self, id: &str) -> bool {
        self.drawn_wire(id).is_some_and(|w| w.control.is_some() && w.fit.len() >= 2)
    }

    /// Whether `id` names a 2D line of the sketch (without needing `self.frame` resolved).
    fn is_planar_line(&self, id: &str) -> bool {
        self.curve_index(id).and_then(|i| self.curves.get(i)).is_some_and(|c| matches!(c.kind, crate::model::CurveKind::Line { .. }))
    }

    /// Whether `id` names a 2D circle or arc of the sketch (without needing `self.frame` resolved).
    fn is_planar_round(&self, id: &str) -> bool {
        self.curve_index(id)
            .and_then(|i| self.curves.get(i))
            .is_some_and(|c| matches!(c.kind, crate::model::CurveKind::Circle { .. } | crate::model::CurveKind::Arc { .. }))
    }

    /// Whether `id` can stand for a line in a 3D constraint: a drawn 3D line, a straight 3D curve
    /// included from the model, or a 2D line of the sketch.
    pub fn is_line_operand(&self, id: &str) -> bool {
        self.is_drawn_line(id)
            || self.is_planar_line(id)
            || matches!(self.curve_operand(&Ids::of(self), id), Some(points) if points.len() == 2) && !self.is_drawn_arc(id)
    }

    /// Whether `id` names a curve a 3D point can be held on ([`WireConstraintKind::PointOnCurve`]).
    pub fn is_curve_operand(&self, id: &str) -> bool {
        self.is_planar_line(id) || self.is_planar_round(id) || self.curve_operand(&Ids::of(self), id).is_some()
    }

    /// Where a point operand is, and whether the solve moves it (a drawn 3D point) or it is
    /// held fixed (an included curve's end, a 2D point through the sketch's plane).
    fn operand(&self, ids: &Ids, p: &WirePoint) -> Option<Op> {
        if let Some(w) = ids.drawn(&p.wire) {
            return w.fit.get(p.index).map(|at| Op::Moving(*at));
        }
        if let Some(w) = ids.linked(&p.wire) {
            return match p.index {
                0 => w.pts.first(),
                1 if w.pts.len() > 1 => w.pts.last(),
                _ => None,
            }
            .map(|at| Op::Fixed(*at));
        }
        let frame = self.frame.0?;
        if p.index == 0
            && let Some(q) = ids.points.get(p.wire.as_str()).and_then(|i| self.points.get(*i))
        {
            return Some(Op::Fixed(plane_point(&frame, q.pos)));
        }
        // A 2D line's ends, for a line operand.
        match ids.curves.get(p.wire.as_str()).and_then(|i| self.curves.get(*i)).map(|c| &c.kind) {
            Some(crate::model::CurveKind::Line { a, b }) => {
                let i = if p.index == 0 {
                    *a
                } else if p.index == 1 {
                    *b
                } else {
                    return None;
                };
                self.points.get(i).map(|q| Op::Fixed(plane_point(&frame, q.pos)))
            }
            _ => None,
        }
    }

    /// The points a curve operand stands for: two on a line, three on a circle. A drawn 3D
    /// line or arc gives its own fit points (they move); an included model edge gives two
    /// points of its line or three of its circle, from its exact curve; a 2D line, circle or
    /// arc gives them through the sketch's plane. `None` for any other curve.
    fn curve_operand(&self, ids: &Ids, id: &str) -> Option<Vec<Op>> {
        if let Some(w) = ids.drawn(id) {
            return match (w.fit.len(), w.arc.is_some()) {
                (2, false) | (3, true) => Some(w.fit.iter().map(|at| Op::Moving(*at)).collect()),
                _ => None,
            };
        }
        if let Some(w) = ids.linked(id) {
            use solidcraft_kernel::api::record::brep::Curve;
            let v = |q: [f64; 3]| Vec3::new(q[0], q[1], q[2]);
            return match w.exact.as_slice() {
                [c] => match &c.curve {
                    Curve::Line { start, end } => Some(vec![Op::Fixed(v(*start)), Op::Fixed(v(*end))]),
                    Curve::Circle { frame, radius } => {
                        let (o, x, y) = (v(frame.origin), v(frame.x_axis), v(frame.y_axis));
                        Some(circle_points(o, x, y, *radius, 0.0).into_iter().map(Op::Fixed).collect())
                    }
                    _ => None,
                },
                // Known only by its points: straight when it is two.
                [] if w.pts.len() == 2 => Some(w.pts.iter().map(|at| Op::Fixed(*at)).collect()),
                _ => None,
            };
        }
        let frame = self.frame.0?;
        let pos = |i: usize| self.points.get(i).map(|q| q.pos);
        match &self.curves.get(*ids.curves.get(id)?)?.kind {
            crate::model::CurveKind::Line { a, b } => Some(vec![Op::Fixed(plane_point(&frame, pos(*a)?)), Op::Fixed(plane_point(&frame, pos(*b)?))]),
            crate::model::CurveKind::Circle { c, r } => {
                let c = plane_point(&frame, pos(*c)?);
                Some(circle_points(c, frame.x, frame.y, *r, 0.0).into_iter().map(Op::Fixed).collect())
            }
            crate::model::CurveKind::Arc { c, a, .. } => {
                let (c2, a2) = (pos(*c)?, pos(*a)?);
                Some(arc_circle_points([c2.x, c2.y], [a2.x, a2.y], &frame).into_iter().map(Op::Fixed).collect())
            }
            _ => None,
        }
    }

    /// Every operand of a 3D constraint, in the order its residuals read them; `None` when one
    /// is missing (a curve gone, a 2D point with no plane resolved yet).
    fn operands(&self, ids: &Ids, k: &WireConstraintKind) -> Option<Vec<Op>> {
        if k.model_plane().is_some() && k.wires().iter().any(|id| ids.wires.get(id).is_some_and(|w| w.space == crate::WireSpace::World)) {
            return None;
        }
        // Equal's arcs stand by three points each, a fixed circle's among them.
        if let WireConstraintKind::Equal { a, b, arcs: true } = k {
            let (mut ops, second) = (self.curve_operand(ids, a)?, self.curve_operand(ids, b)?);
            if ops.len() != 3 || second.len() != 3 {
                return None;
            }
            ops.extend(second);
            return Some(ops);
        }
        let mut ops: Vec<Op> = k.points().iter().map(|p| self.operand(ids, p)).collect::<Option<_>>()?;
        match k {
            WireConstraintKind::PointOnCurve { curve, .. } => {
                ops.extend(self.curve_operand(ids, curve)?);
            }
            WireConstraintKind::TangentCurve { curve, target, end, curve_is_arc } => {
                let w = ids.drawn(curve)?;
                for index in tangent_curve_indices(w, *curve_is_arc, *end)? {
                    ops.push(Op::Moving(*w.fit.get(index)?));
                }
                ops.extend(self.curve_operand(ids, target)?);
            }
            WireConstraintKind::TangentToPlane { curve, end, curve_is_arc, .. } => {
                let w = ids.drawn(curve)?;
                for index in tangent_curve_indices(w, *curve_is_arc, *end)? {
                    ops.push(Op::Moving(*w.fit.get(index)?));
                }
            }
            _ => {}
        }
        Some(ops)
    }

    /// Where every operand of a 3D constraint is now.
    fn operand_positions(&self, ids: &Ids, k: &WireConstraintKind) -> Option<Vec<Vec3>> {
        self.operands(ids, k).map(|ops| ops.iter().map(Op::at).collect())
    }

    /// Check a 3D constraint against the sketch: its curves exist, are drawn, are lines where a
    /// line is needed, and share one coordinate space.
    pub fn validate_wire_constraint(&self, k: &WireConstraintKind) -> Result<()> {
        validate_in(self, &Ids::of(self), k, false)
    }

    /// Check every stored 3D constraint.
    pub fn validate_wire_constraints(&self) -> Result<()> {
        // The ceiling, as for a sketch's planar constraints: a design made where the limit was
        // raised opens anywhere (#10874).
        if self.wire_constraints.len() > CEILING_CONSTRAINTS {
            return Err(SketchError::TooLarge);
        }
        // Not another entity's id either: a delete by id would take the wrong one.
        let others: std::collections::HashSet<&str> = self
            .points
            .iter()
            .map(|p| p.id.as_str())
            .chain(self.curves.iter().map(|c| c.id.as_str()))
            .chain(self.constraints.iter().map(|c| c.id.as_str()))
            .chain(self.wires.iter().map(|w| w.id.as_str()))
            .chain(self.links.iter().map(|l| l.id.as_str()))
            .chain(self.patterns.iter().map(|p| p.id.as_str()))
            .collect();
        let lookup = Ids::of(self);
        let mut ids = std::collections::BTreeSet::new();
        for c in &self.wire_constraints {
            if c.id.is_empty() || c.id.len() > 512 || others.contains(c.id.as_str()) || !ids.insert(c.id.as_str()) {
                return Err(SketchError::Invalid("3D constraint ids are invalid".into()));
            }
            validate_in(self, &lookup, &c.kind, c.driven).map_err(|e| match e {
                SketchError::Invalid(m) => SketchError::Invalid(format!("{}: {m}", c.id)),
                e => e,
            })?;
        }
        Ok(())
    }

    /// Add a 3D constraint; one that says what another already says returns that one's id.
    pub fn add_wire_constraint(&mut self, kind: WireConstraintKind) -> Result<String> {
        self.add_wire_dimension(kind, None, false)
    }

    /// Add a 3D constraint or dimension; a dimension takes its model parameter (`param`) or is
    /// driven (it measures, and its value need only be a number). A dimension on geometry
    /// another dimension of that kind already measures is refused, naming it.
    pub fn add_wire_dimension(&mut self, kind: WireConstraintKind, param: Option<String>, driven: bool) -> Result<String> {
        let driven = driven && kind.is_dimension();
        validate_in(self, &Ids::of(self), &kind, driven)?;
        if let Some(same) = self.wire_constraints.iter().find(|c| c.kind.same_as(&kind)) {
            return Ok(same.id.clone());
        }
        if let Some(same) = self.wire_constraints.iter().find(|c| c.kind.same_dimension(&kind)) {
            return Err(SketchError::Invalid(format!("that is already dimensioned by {}", same.id)));
        }
        if self.constraints.len().saturating_add(self.wire_constraints.len()) >= crate::limits::max_constraints() {
            return Err(SketchError::TooLarge);
        }
        let id = self.fresh("k")?;
        let param = if driven || !kind.is_dimension() { None } else { param };
        // A constraint on a blend's inner control point, or on the blend as a curve, takes it
        // over for good: it no longer follows its curves. A driven dimension only measures.
        if !driven {
            self.release_blends_held_by(&kind);
        }
        let on_lines = matches!(kind, WireConstraintKind::Parallel { .. } | WireConstraintKind::LinesDistance { .. });
        self.wire_constraints.push(WireConstraint { id: id.clone(), kind, param, driven, driven_param: None });
        if on_lines {
            self.measure_parallel_lines_as_such();
        }
        Ok(id)
    }

    /// A distance between two lines that a Parallel holds is measured as between parallel lines,
    /// whichever of the two was added first: the solve then never sees a direction square to both,
    /// which parallel lines do not have.
    fn measure_parallel_lines_as_such(&mut self) {
        let held: Vec<(String, String)> = self
            .wire_constraints
            .iter()
            .filter_map(|c| match &c.kind {
                WireConstraintKind::Parallel { a, b } => Some((a.clone(), b.clone())),
                _ => None,
            })
            .collect();
        for c in &mut self.wire_constraints {
            if let WireConstraintKind::LinesDistance { a, b, parallel, reversed, .. } = &mut c.kind
                && !*parallel
                && held.iter().any(|(x, y)| (x == a && y == b) || (x == b && y == a))
            {
                (*parallel, *reversed) = (true, false);
            }
        }
    }

    /// An Angle between two drawn 3D lines, value unset: lines that meet at an end (or are
    /// joined there) are measured from that end, as the corner a drawing shows.
    pub fn angle_kind(&self, a: &str, b: &str) -> Option<WireConstraintKind> {
        let line = |id: &str| self.drawn_wire(id).filter(|w| w.fit.len() == 2 && w.arc.is_none());
        let (la, lb) = (line(a)?, line(b)?);
        let joined = |p: WirePoint, q: WirePoint| {
            self.wire_constraints
                .iter()
                .any(|c| matches!(&c.kind, WireConstraintKind::Coincident { a, b } if (*a == p && *b == q) || (*a == q && *b == p)))
        };
        let angle =
            |a_reversed: bool, b_reversed: bool| WireConstraintKind::Angle { a: a.to_string(), b: b.to_string(), a_reversed, b_reversed, value: 0.0 };
        for ia in [0usize, 1] {
            for ib in [0usize, 1] {
                let meet = matches!((la.fit.get(ia), lb.fit.get(ib)), (Some(p), Some(q)) if p.dist(*q) < MEET)
                    || joined(WirePoint { wire: a.to_string(), index: ia }, WirePoint { wire: b.to_string(), index: ib });
                if meet {
                    return Some(angle(ia == 1, ib == 1));
                }
            }
        }
        Some(angle(false, false))
    }

    /// A Tangent between a line operand (drawn 3D line, included straight model edge, or 2D
    /// line) and a drawn 3D arc that meet at an end (the ends that are at the same place, or
    /// joined), or `None` when they do not meet.
    pub fn tangent_kind(&self, line: &str, arc: &str) -> Option<WireConstraintKind> {
        if self.is_drawn_arc(line) || self.is_drawn_control_spline(line) {
            return None;
        }
        let ids = Ids::of(self);
        let l_ops = self.curve_operand(&ids, line).filter(|ops| ops.len() == 2)?;
        let a = self.drawn_wire(arc).filter(|w| w.arc.is_some())?;
        let joined = |p: WirePoint, q: WirePoint| {
            self.wire_constraints
                .iter()
                .any(|c| matches!(&c.kind, WireConstraintKind::Coincident { a, b } if (*a == p && *b == q) || (*a == q && *b == p)))
        };
        for line_end in [0usize, 1] {
            let lp = l_ops.get(line_end)?.at();
            for arc_end in [0usize, 2] {
                let meet = a.fit.get(arc_end).is_some_and(|q| lp.dist(*q) < MEET)
                    || joined(WirePoint { wire: line.to_string(), index: line_end }, WirePoint { wire: arc.to_string(), index: arc_end });
                if meet {
                    return Some(WireConstraintKind::Tangent { line: line.to_string(), arc: arc.to_string(), line_end, arc_end });
                }
            }
        }
        None
    }

    /// Parse a curve operand or an explicit endpoint (`<wire>.start`, `.end`, `.0`, `.<last>`) for
    /// 3D Tangent. Returns `None` if `r` names an interior point (like `.through`) or a lone
    /// 3D point.
    fn parse_tangent_ref(&self, r: &str) -> Option<(String, Option<usize>)> {
        if let Some(wp) = self.wire_point(r) {
            let w = self.drawn_wire(&wp.wire)?;
            let last = w.fit.len().checked_sub(1)?;
            if last == 0 {
                return None;
            }
            let valid = if w.arc.is_some() {
                wp.index == 0 || wp.index == 2
            } else if w.fit.len() == 2 || w.control.is_some() {
                wp.index == 0 || wp.index == last
            } else {
                false
            };
            return valid.then_some((wp.wire, Some(wp.index)));
        }
        if r.rsplit_once(['.', '@']).is_some_and(|(id, _)| self.drawn_wire(id).is_some()) {
            return None;
        }
        Some((r.to_string(), None))
    }

    /// A 3D Tangent between two curve (or endpoint) operands, at least one drawn 3D geometry
    /// (line, arc, or control-point spline): covers drawn 3D line + drawn 3D arc meeting at an
    /// end, 3D curves to 2D lines/circles/arcs, 3D curves to included model edges, two 3D arcs,
    /// and 3D control-point splines.
    pub fn tangent_relation(&self, a: &str, b: &str) -> Option<WireConstraintKind> {
        let (pa, ea) = self.parse_tangent_ref(a)?;
        let (pb, eb) = self.parse_tangent_ref(b)?;
        if pa == pb {
            return None;
        }
        if ea.is_none() && eb.is_none() {
            if let Some(k) = self.tangent_kind(&pa, &pb).or_else(|| self.tangent_kind(&pb, &pa)) {
                return Some(k);
            }
            // Preserve the rule that a drawn 3D line and a drawn 3D arc picked as whole curves must
            // meet at an end first.
            if (self.is_drawn_line(&pa) && self.is_drawn_arc(&pb)) || (self.is_drawn_arc(&pa) && self.is_drawn_line(&pb)) {
                return None;
            }
        }
        let ids = Ids::of(self);
        let try_order = |(curve, end): (&str, Option<usize>), target: &str| -> Option<WireConstraintKind> {
            let w = self.drawn_wire(curve)?;
            let target_ops = self.curve_operand(&ids, target)?;
            let target_pts: Vec<Vec3> = target_ops.iter().map(Op::at).collect();
            let target_is_round = target_pts.len() == 3;
            let closer_end = |ends: [usize; 2]| -> Option<usize> {
                let (e0, e1) = (ends[0], ends[1]);
                let p0 = *w.fit.get(e0)?;
                let p1 = *w.fit.get(e1)?;
                let d0 = point_to_curve_distance_sq(p0, &target_pts);
                let d1 = point_to_curve_distance_sq(p1, &target_pts);
                Some(if d0 <= d1 { e0 } else { e1 })
            };
            if w.arc.is_some() && w.fit.len() == 3 {
                let end = end.or_else(|| closer_end([0, 2]))?;
                return Some(WireConstraintKind::TangentCurve {
                    curve: curve.to_string(),
                    target: target.to_string(),
                    end: Some(end),
                    curve_is_arc: true,
                });
            }
            if w.control.is_some() && w.fit.len() >= 2 {
                let last = w.fit.len() - 1;
                let end = end.or_else(|| closer_end([0, last]))?;
                return Some(WireConstraintKind::TangentCurve {
                    curve: curve.to_string(),
                    target: target.to_string(),
                    end: Some(end),
                    curve_is_arc: false,
                });
            }
            if w.fit.len() == 2 && w.arc.is_none() && target_is_round {
                let end = end.or_else(|| {
                    let on_target = |idx: usize| -> bool {
                        let wp = WirePoint { wire: curve.to_string(), index: idx };
                        let linked = self.wire_constraints.iter().any(|c| match &c.kind {
                            WireConstraintKind::PointOnCurve { p, curve: c } => p == &wp && c == target,
                            WireConstraintKind::Coincident { a, b } => (a == &wp && b.wire == target) || (b == &wp && a.wire == target),
                            _ => false,
                        });
                        linked || w.fit.get(idx).is_some_and(|p| point_to_curve_distance_sq(*p, &target_pts) <= ACCEPT * ACCEPT)
                    };
                    match (on_target(0), on_target(1)) {
                        (true, false) => Some(0),
                        (false, true) => Some(1),
                        _ => None,
                    }
                });
                return Some(WireConstraintKind::TangentCurve { curve: curve.to_string(), target: target.to_string(), end, curve_is_arc: false });
            }
            None
        };
        match (ea, eb) {
            (Some(_), Some(_)) => None,
            (Some(_), None) => try_order((&pa, ea), &pb),
            (None, Some(_)) => try_order((&pb, eb), &pa),
            (None, None) => try_order((&pa, None), &pb).or_else(|| try_order((&pb, None), &pa)),
        }
    }

    /// A 3D Tangent between a drawn 3D curve (line, arc, or control-point spline) and a plane.
    pub fn tangent_to_plane(&self, r: &str, plane: PlaneOf) -> Option<WireConstraintKind> {
        let (curve, explicit_end) = self.parse_tangent_ref(r)?;
        let w = self.drawn_wire(&curve)?;
        let (origin, normal) = plane.frame()?;
        let closer_to_plane = |ends: [usize; 2]| -> Option<usize> {
            let p0 = *w.fit.get(ends[0])?;
            let p1 = *w.fit.get(ends[1])?;
            let d0 = plane_abs_distance(p0, origin, normal);
            let d1 = plane_abs_distance(p1, origin, normal);
            Some(if d0 <= d1 { ends[0] } else { ends[1] })
        };
        if w.arc.is_some() && w.fit.len() == 3 {
            let end = explicit_end.or_else(|| closer_to_plane([0, 2]))?;
            return Some(WireConstraintKind::TangentToPlane { curve, plane, end: Some(end), curve_is_arc: true });
        }
        if w.control.is_some() && w.fit.len() >= 2 {
            let last = w.fit.len() - 1;
            let end = explicit_end.or_else(|| closer_to_plane([0, last]))?;
            return Some(WireConstraintKind::TangentToPlane { curve, plane, end: Some(end), curve_is_arc: false });
        }
        if w.fit.len() == 2 && w.arc.is_none() {
            return Some(WireConstraintKind::TangentToPlane { curve, plane, end: explicit_end, curve_is_arc: false });
        }
        None
    }

    /// An Equal between two lines (their lengths) or two circles or arcs (their radii), at least
    /// one of them drawn in 3D. The other may be an included model edge or a 2D curve.
    pub fn equal_kind(&self, a: &str, b: &str) -> Option<WireConstraintKind> {
        if (self.is_drawn_line(a) && self.is_line_operand(b)) || (self.is_line_operand(a) && self.is_drawn_line(b)) {
            return Some(WireConstraintKind::Equal { a: a.to_string(), b: b.to_string(), arcs: false });
        }
        let round = |id: &str| self.is_curve_operand(id) && !self.is_line_operand(id);
        ((self.is_drawn_arc(a) && round(b)) || (round(a) && self.is_drawn_arc(b))).then(|| WireConstraintKind::Equal {
            a: a.to_string(),
            b: b.to_string(),
            arcs: true,
        })
    }

    /// The distance between two lines, at least one of them drawn in 3D; the other may be an
    /// included straight model edge or a 2D line.
    pub fn lines_distance_kind(&self, a: &str, b: &str) -> Option<WireConstraintKind> {
        if !(self.is_line_operand(a) && self.is_line_operand(b)) || !(self.is_drawn_line(a) || self.is_drawn_line(b)) {
            return None;
        }
        let ids = Ids::of(self);
        let ends = |id: &str| match self.curve_operand(&ids, id)?.as_slice() {
            [p, q] => Some([p.at(), q.at()].map(dual::of::<f64>)),
            _ => None,
        };
        let ([a0, a1], [b0, b1]) = (ends(a)?, ends(b)?);
        let parallel = constraint::are_parallel([a0, a1, b0, b1]);
        Some(WireConstraintKind::LinesDistance { a: a.to_string(), b: b.to_string(), parallel, reversed: false, value: 0.0 })
    }

    /// What holds `a` and `b` mirror images across `plane`: two points, two straight lines, or two
    /// drawn 3D arcs or splines of one kind, by the points that define them. Curves pair up in the
    /// direction that moves them least. `None` for two that do not match.
    pub fn symmetric_kinds(&self, a: &str, b: &str, plane: &PlaneOf) -> Option<Vec<WireConstraintKind>> {
        let pair = |a: WirePoint, b: WirePoint| WireConstraintKind::Symmetric { a, b, plane: plane.clone() };
        if let (Some(p), Some(q)) = (self.point_operand(a), self.point_operand(b)) {
            return Some(vec![pair(p, q)]);
        }
        let count = if self.is_line_operand(a) && self.is_line_operand(b) {
            2
        } else {
            let (u, v) = (self.drawn_wire(a)?, self.drawn_wire(b)?);
            if u.fit.len() < 2 || u.fit.len() != v.fit.len() || u.arc.is_some() != v.arc.is_some() || u.control != v.control {
                return None;
            }
            u.fit.len()
        };
        let points = |id: &str| (0..count).map(|index| WirePoint { wire: id.to_string(), index }).collect::<Vec<_>>();
        let (from, mut to) = (points(a), points(b));
        let ids = Ids::of(self);
        let place = |points: &[WirePoint]| points.iter().map(|p| self.operand(&ids, p).map(|o| o.at())).collect::<Option<Vec<Vec3>>>();
        if let (Some(u), Some(v), Some((o, n))) = (place(&from), place(&to), plane.frame()) {
            let apart = |p: &Vec3, q: &Vec3| (constraint::across_plane::<f64>(dual::of(*p), dual::of(o), dual::of(n)) - dual::of(*q)).len();
            let along: f64 = u.iter().zip(&v).map(|(p, q)| apart(p, q)).sum();
            let against: f64 = u.iter().zip(v.iter().rev()).map(|(p, q)| apart(p, q)).sum();
            if against < along {
                to.reverse();
            }
        }
        Some(from.into_iter().zip(to).map(|(p, q)| pair(p, q)).collect())
    }

    /// The distance between a point and a line, given in either order, at least one of them
    /// drawn in 3D.
    pub fn line_distance_kind(&self, a: &str, b: &str) -> Option<WireConstraintKind> {
        let (p, line) = if self.is_line_operand(b) { (a, b) } else { (b, a) };
        let p = self.point_operand(p)?;
        self.is_line_operand(line).then(|| WireConstraintKind::LineDistance { p, line: line.to_string(), value: 0.0 })
    }

    /// What a 3D dimension measures now.
    pub fn measure_wire_dimension(&self, k: &WireConstraintKind) -> Option<f64> {
        k.measure_at(&self.operand_positions(&Ids::of(self), k)?)
    }

    /// The side a dimension should keep, read from the same current operands as its measure.
    pub fn wire_dimension_reversed(&self, k: &WireConstraintKind) -> Option<bool> {
        let at = self.operand_positions(&Ids::of(self), k)?;
        let p = |i| at.get(i).copied().map(dual::of::<f64>);
        Some(match k {
            WireConstraintKind::AxisDistance { axis, .. } => constraint::plane_distance(p(1)?, p(0)?, dual::of(axis.unit())) < -1e-9,
            WireConstraintKind::PlaneDistance { plane, .. } => {
                let (o, n) = plane.frame()?;
                constraint::plane_distance(p(0)?, dual::of(o), dual::of(n)) < -1e-9
            }
            WireConstraintKind::LinesDistance { parallel, .. } => constraint::lines_distance([p(0)?, p(1)?, p(2)?, p(3)?], *parallel, false) < -1e-9,
            WireConstraintKind::PlaneAngle { plane, .. } => constraint::plane_reversed(p(0)?, p(1)?, dual::of(plane.frame()?.1)),
            _ => false,
        })
    }

    /// The model parameters that drive the sketch's dimensions, planar and 3D.
    pub fn dimension_params(&self) -> Vec<&String> {
        self.constraints.iter().filter_map(|c| c.param.as_ref()).chain(self.wire_constraints.iter().filter_map(|c| c.param.as_ref())).collect()
    }

    /// Mutable view of [`Sketch::dimension_params`] (for renaming or re-pointing them).
    pub fn dimension_params_mut(&mut self) -> Vec<&mut Option<String>> {
        self.constraints.iter_mut().map(|c| &mut c.param).chain(self.wire_constraints.iter_mut().map(|c| &mut c.param)).collect()
    }

    /// The (dimension id, parameter) of every dimension driven by a parameter, planar and 3D.
    pub fn dimension_param_ids(&self) -> Vec<(&str, &str)> {
        self.constraints
            .iter()
            .filter_map(|c| c.param.as_deref().map(|p| (c.id.as_str(), p)))
            .chain(self.wire_constraints.iter().filter_map(|c| c.param.as_deref().map(|p| (c.id.as_str(), p))))
            .collect()
    }

    /// Read-only parameter names exposed by driven dimensions, planar and 3D (#14426).
    pub fn driven_dimension_params(&self) -> Vec<&String> {
        self.constraints
            .iter()
            .filter(|c| c.driven)
            .filter_map(|c| c.driven_param.as_ref())
            .chain(self.wire_constraints.iter().filter(|c| c.driven).filter_map(|c| c.driven_param.as_ref()))
            .collect()
    }

    /// Mutable view of [`Sketch::driven_dimension_params`] (for renaming them).
    pub fn driven_dimension_params_mut(&mut self) -> Vec<&mut Option<String>> {
        self.constraints
            .iter_mut()
            .filter(|c| c.driven)
            .map(|c| &mut c.driven_param)
            .chain(self.wire_constraints.iter_mut().filter(|c| c.driven).map(|c| &mut c.driven_param))
            .collect()
    }

    /// Named driven dimensions as `(constraint_id, param_name, measured_value, is_angle)`, planar
    /// and 3D (#14426).
    pub fn driven_dimensions(&self) -> Vec<(&str, &str, Option<f64>, bool)> {
        self.constraints
            .iter()
            .filter(|c| c.driven)
            .filter_map(|c| c.driven_param.as_deref().map(|name| (c.id.as_str(), name, c.kind.value(), c.kind.is_angle())))
            .chain(
                self.wire_constraints
                    .iter()
                    .filter(|c| c.driven)
                    .filter_map(|c| c.driven_param.as_deref().map(|name| (c.id.as_str(), name, c.kind.value(), c.kind.is_angle()))),
            )
            .collect()
    }

    /// The expressions placing 3D points, each with what it sets.
    pub fn wire_point_exprs(&self) -> Vec<(&'static str, &String)> {
        self.wire_constraints
            .iter()
            .filter_map(|c| match &c.kind {
                WireConstraintKind::Fix { exprs: Some(e), .. } => Some(e.list()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// Mutable view of [`Sketch::wire_point_exprs`].
    pub fn wire_point_exprs_mut(&mut self) -> Vec<&mut String> {
        self.wire_constraints
            .iter_mut()
            .filter_map(|c| match &mut c.kind {
                WireConstraintKind::Fix { exprs: Some(e), .. } => Some(e.list_mut()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// Join drawn 3D curves that meet: each end of the curves `ids` (a 3D point is its own end)
    /// that is at the same place as an end of another drawn curve, in the same space, gets a
    /// Coincident with it, unless the two are joined already. Lines drawn end to end, one call
    /// or one segment at a time, stay joined when their constraints are solved. Ink strokes
    /// do not get automatic joints. Returns the constraints added.
    pub fn join_drawn_ends(&mut self, ids: &[String]) -> Result<Vec<String>> {
        struct End {
            point: WirePoint,
            at: Vec3,
            space: crate::WireSpace,
            joinable: bool,
        }
        let ends: Vec<End> = self
            .wires
            .iter()
            .filter(|w| w.link.is_none() && !w.fit.is_empty())
            .flat_map(|w| {
                let last = w.fit.len() - 1;
                let idx: Vec<usize> = if last == 0 { vec![0] } else { vec![0, last] };
                idx.into_iter().filter_map(move |index| {
                    w.fit.get(index).map(|&at| End {
                        point: WirePoint { wire: w.id.clone(), index },
                        at,
                        space: w.space,
                        joinable: w.ink_diameter.is_none(),
                    })
                })
            })
            .collect();
        // Include explicitly joined ink ends when finding which ends already move together.
        let slot: HashMap<&WirePoint, usize> = ends.iter().enumerate().map(|(i, e)| (&e.point, i)).collect();
        let mut parent: Vec<usize> = (0..ends.len()).collect();
        for c in &self.wire_constraints {
            if let WireConstraintKind::Coincident { a, b } = &c.kind
                && let (Some(i), Some(j)) = (slot.get(a), slot.get(b))
            {
                union(&mut parent, *i, *j);
            }
        }
        // Only ordinary ends can get automatic joints. Sort them along x to search nearby ends.
        let mut order: Vec<usize> = ends.iter().enumerate().filter_map(|(i, e)| e.joinable.then_some(i)).collect();
        order.sort_by(|a, b| {
            let (pa, pb) = (ends.get(*a).map_or(0.0, |e| e.at.x), ends.get(*b).map_or(0.0, |e| e.at.x));
            pa.total_cmp(&pb)
        });
        let rank: Vec<usize> = {
            let mut r = vec![0; ends.len()];
            for (k, i) in order.iter().enumerate() {
                if let Some(x) = r.get_mut(*i) {
                    *x = k;
                }
            }
            r
        };
        let wanted: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut pairs = Vec::new();
        for (i, end) in ends.iter().enumerate() {
            if !end.joinable || !wanted.contains(end.point.wire.as_str()) {
                continue;
            }
            let near = |j: &usize| {
                ends.get(*j).is_some_and(|other| other.point.wire != end.point.wire && other.space == end.space && end.at.dist(other.at) < MEET)
            };
            let k = rank.get(i).copied().unwrap_or(0);
            let below = order.get(..k).unwrap_or(&[]).iter().rev().take_while(|j| ends.get(**j).is_some_and(|e| end.at.x - e.at.x < MEET));
            let above = order.get(k + 1..).unwrap_or(&[]).iter().take_while(|j| ends.get(**j).is_some_and(|e| e.at.x - end.at.x < MEET));
            let mut found: Vec<usize> = below.chain(above).copied().filter(near).collect();
            found.sort_unstable();
            for j in found {
                if find(&mut parent, i) != find(&mut parent, j) {
                    union(&mut parent, i, j);
                    if let (Some(a), Some(b)) = (ends.get(j), ends.get(i)) {
                        pairs.push((a.point.clone(), b.point.clone()));
                    }
                }
            }
        }
        pairs.into_iter().map(|(a, b)| self.add_wire_constraint(WireConstraintKind::Coincident { a, b })).collect()
    }

    /// Drop the 3D constraints that no longer check out: they name a curve the sketch no longer
    /// has, a fit point it no longer has, or are damaged. Returns how many went.
    pub fn prune_wire_constraints(&mut self) -> usize {
        let ids = Ids::of(self);
        let keep: Vec<bool> = self.wire_constraints.iter().map(|c| validate_in(self, &ids, &c.kind, c.driven).is_ok()).collect();
        let before = self.wire_constraints.len();
        let mut keep = keep.into_iter();
        self.wire_constraints.retain(|_| keep.next().unwrap_or(false));
        before - self.wire_constraints.len()
    }

    /// Drop the 3D constraints that name curve `wire` (its points were rebuilt, a motion trace
    /// sampled again). Returns how many went.
    pub fn drop_wire_constraints_on(&mut self, wire: &str) -> usize {
        let before = self.wire_constraints.len();
        self.wire_constraints.retain(|c| !c.kind.wires().contains(&wire));
        before - self.wire_constraints.len()
    }

    /// How many points of a [`Sketch::wire_point_fixed`] walk rescan the constraints each. Most
    /// walks end there (a fixed point, one joined to nothing or to a few curve ends), with no
    /// index to build; a longer walk reads the constraints once and goes on from where it is.
    const WIRE_WALK_DIRECT: usize = 8;

    /// Whether a fit point is fixed, itself or through the points joined to it.
    pub fn wire_point_fixed(&self, p: &WirePoint) -> bool {
        // The points reached, in walk order.
        let mut joined = vec![p];
        // The index, built the first time the walk goes past the direct scans, and the points it
        // has reached (`joined` as a set).
        let mut index: Option<(_, _, std::collections::HashSet<&WirePoint>)> = None;
        let mut k = 0;
        while let Some(&q) = joined.get(k) {
            k += 1;
            if k > 4096 {
                break;
            }
            if k <= Self::WIRE_WALK_DIRECT {
                for c in &self.wire_constraints {
                    #[cfg(test)]
                    point_fixed_tests::SCANS.with(|n| n.set(n.get() + 1));
                    match &c.kind {
                        WireConstraintKind::Fix { p, .. } if p == q => return true,
                        // Joined to fixed geometry (an included curve's end, a 2D point).
                        WireConstraintKind::Coincident { a, b }
                            if (a == q && self.drawn_wire(&b.wire).is_none()) || (b == q && self.drawn_wire(&a.wire).is_none()) =>
                        {
                            return true;
                        }
                        WireConstraintKind::Coincident { a, b } if a == q && !joined.contains(&b) => joined.push(b),
                        WireConstraintKind::Coincident { a, b } if b == q && !joined.contains(&a) => joined.push(a),
                        _ => {}
                    }
                }
                continue;
            }
            let (fixed, adj, visited) = index.get_or_insert_with(|| {
                let (fixed, adj) = self.wire_joins();
                (fixed, adj, joined.iter().copied().collect())
            });
            if fixed.contains(q) {
                return true;
            }
            for &n in adj.get(q).into_iter().flatten() {
                if visited.insert(n) {
                    joined.push(n);
                }
            }
        }
        false
    }

    /// The 3D constraints read once for a long [`Sketch::wire_point_fixed`] walk: the points
    /// fixed on their own (a `Fix`, or joined to fixed geometry: an included curve's end, a 2D
    /// point) and each point's joined points, in constraint order.
    fn wire_joins(&self) -> (std::collections::HashSet<&WirePoint>, HashMap<&WirePoint, Vec<&WirePoint>>) {
        #[cfg(test)]
        point_fixed_tests::INDEXES.with(|n| n.set(n.get() + 1));
        let drawn: std::collections::HashSet<&str> =
            self.wires.iter().filter(|w| w.link.is_none() && !w.fit.is_empty()).map(|w| w.id.as_str()).collect();
        let (mut fixed, mut adj) = (std::collections::HashSet::new(), HashMap::<_, Vec<_>>::new());
        for c in &self.wire_constraints {
            #[cfg(test)]
            point_fixed_tests::SCANS.with(|n| n.set(n.get() + 1));
            match &c.kind {
                WireConstraintKind::Fix { p, .. } => {
                    fixed.insert(p);
                }
                WireConstraintKind::Coincident { a, b } => {
                    if !drawn.contains(b.wire.as_str()) {
                        fixed.insert(a);
                    }
                    if !drawn.contains(a.wire.as_str()) {
                        fixed.insert(b);
                    }
                    adj.entry(a).or_default().push(b);
                    adj.entry(b).or_default().push(a);
                }
                _ => {}
            }
        }
        (fixed, adj)
    }

    /// The driving 3D constraints that hold as the curves are now (no solve): what a move or an
    /// edit must keep. A driven dimension only measures, as in [`Sketch::wire_constraints_hold`].
    pub fn wire_constraints_holding(&self) -> std::collections::HashSet<String> {
        let ids = Ids::of(self);
        self.wire_constraints.iter().filter(|c| !c.driven && self.holds(&ids, &c.kind)).map(|c| c.id.clone()).collect()
    }

    /// Whether every 3D constraint holds as the curves are now (no solve).
    pub fn wire_constraints_hold(&self) -> bool {
        let ids = Ids::of(self);
        self.wire_constraints.iter().filter(|c| !c.driven).all(|c| self.holds(&ids, &c.kind))
    }

    /// Whether a 3D constraint holds as its operands are now.
    fn holds(&self, ids: &Ids, k: &WireConstraintKind) -> bool {
        k.resolved() && self.operand_positions(ids, k).is_some_and(|at| k.residuals_at(&at).iter().all(|v| v.abs() <= ACCEPT))
    }

    /// Whether `moves` (each point of the selection with its target) move the selection by one
    /// translation: every target is its point moved by the same vector.
    pub fn drawn_move_is_translation(&self, moves: &[(String, usize, Vec3)]) -> bool {
        let pairs: Vec<([f64; 3], [f64; 3])> = moves
            .iter()
            .filter_map(|(wire, index, target)| {
                let at = self.wire_point_at(&WirePoint { wire: wire.clone(), index: *index })?;
                Some(([at.x, at.y, at.z], [target.x, target.y, target.z]))
            })
            .collect();
        let size = moves.iter().map(|(_, _, t)| t.x.abs().max(t.y.abs()).max(t.z.abs())).fold(1.0, f64::max);
        constraint::one_translation(&pairs, size * 1e-12)
    }

    /// Apply move targets, then solve the design equations with the selection held rigid, as for
    /// planar move/copy. The targets are the starting pose, not constraints: the solve keeps
    /// the selection's own shape (a translation keeps every point's offset from the first, a
    /// turn every distance between them) and moves only its pose, as near the targets as the
    /// other constraints allow. Commit only a pose that holds every constraint that held before
    /// and moves the selection towards its targets; failures leave the sketch intact.
    pub fn move_drawn_points_towards(&mut self, moves: &[(String, usize, Vec3)]) -> Result<usize> {
        let held_before = self.wire_constraints_holding();
        // Main moves directly when no driving constraint held before the edit. In that case
        // a solve adds no protection and could refuse an otherwise valid move on its budget.
        if held_before.is_empty() {
            return self.move_drawn_points(moves);
        }
        let mut candidate = self.clone();
        let moved = candidate.move_drawn_points(moves)?;
        let rigid = rigid_selection(moves, self.drawn_move_is_translation(moves));
        let rigid_ids: Vec<String> = rigid.iter().map(|c| c.id.clone()).collect();
        candidate.wire_constraints.extend(rigid);
        let mut report = candidate.solve_wires_with(None, false);
        let held_rigid = candidate.wire_constraints_holding();
        let kept_shape = rigid_ids.iter().all(|id| held_rigid.contains(id));
        candidate.wire_constraints.retain(|c| !rigid_ids.contains(&c.id));
        if !kept_shape {
            return Err(SketchError::Invalid("the 3D constraints cannot hold the requested move without reshaping the selection".into()));
        }
        // An unresolved or conflicting constraint may predate this edit. Only failures
        // of constraints that held before the move invalidate this candidate.
        report.failing.retain(|id| held_before.contains(id));
        let held_after = candidate.wire_constraints_holding();
        for c in &self.wire_constraints {
            if held_before.contains(&c.id) && !held_after.contains(&c.id) && !report.failing.contains(&c.id) {
                report.failing.push(c.id.clone());
            }
        }
        if report.oversized.is_some() || report.out_of_time || !report.failing.is_empty() {
            return Err(SketchError::Invalid(report.failure(|ids| format!("the 3D constraints cannot hold the requested move: {ids}"))));
        }
        let requested = moves
            .iter()
            .any(|(wire, index, target)| self.wire_point_at(&WirePoint { wire: wire.clone(), index: *index }).is_some_and(|at| at != *target));
        let progress = constraint::target_progress(
            moves.iter().filter_map(|(wire, index, target)| {
                let point = WirePoint { wire: wire.clone(), index: *index };
                Some((dual::of(self.wire_point_at(&point)?), dual::of(candidate.wire_point_at(&point)?), dual::of(*target)))
            }),
            // A move that reduces target error counts, however small, but not the solver's
            // own rounding: a selection its constraints hold still (a turn of a line held
            // along an axis) only shifts by that much, and is refused.
            PROGRESS,
        );
        if requested && !progress {
            return Err(SketchError::Invalid(
                "the selection is fixed in the requested direction; its constraints cannot hold a move towards that target".into(),
            ));
        }
        *self = candidate;
        Ok(moved)
    }

    /// [`Sketch::solve_wires_with`], counting the freedoms left.
    pub fn solve_wires(&mut self, hold: Option<&WirePoint>) -> WireReport {
        self.solve_wires_with(hold, true)
    }

    /// Solve the 3D constraints, moving drawn fit points. With `hold`, that point is kept at
    /// its position when the constraints allow (a drag); otherwise it moves like any other.
    /// With `count`, the freedoms left are counted (a rank pass the frames of a drag skip).
    /// Planar geometry is never touched. A failed solve leaves every point where it was. The
    /// blends that follow their curves are then made again from them
    /// ([`Sketch::follow_blends`]); their inner control points still count as free, as any
    /// drawn point no constraint names, so a constraint that takes a blend over removes the
    /// freedoms it says.
    pub fn solve_wires_with(&mut self, hold: Option<&WirePoint>, count: bool) -> WireReport {
        let mut rep = self.solve_wire_constraints(hold, count);
        if self.wires.iter().any(|w| w.blend.is_some()) {
            rep.blends_kept = self.follow_blends();
            // A driven dimension measures the blends as they now are.
            self.measure_driven();
        }
        rep
    }

    /// [`Sketch::solve_wires_with`] before the blends follow.
    fn solve_wire_constraints(&mut self, hold: Option<&WirePoint>, count: bool) -> WireReport {
        let mut rep = WireReport::new();
        // Every fit point of every drawn curve, by curve.
        let mut first: HashMap<String, (usize, usize)> = HashMap::new();
        let mut positions: Vec<Vec3> = Vec::new();
        for w in self.wires.iter().filter(|w| w.link.is_none() && !w.fit.is_empty()) {
            first.insert(w.id.clone(), (positions.len(), w.fit.len()));
            positions.extend(&w.fit);
        }
        if self.wire_constraints.iter().all(|c| c.driven) {
            rep.dof = if count { positions.len().saturating_mul(3) } else { 0 };
            self.measure_driven();
            return rep;
        }
        let slot = |p: &WirePoint| first.get(&p.wire).filter(|(_, n)| p.index < *n).map(|(s, _)| s + p.index);
        // Each constraint's operands: a drawn point's slot, or where fixed geometry is. A
        // constraint on a model plane not resolved yet, or on geometry that is gone, fails.
        let ids = Ids::of(self);
        let mut cons: Vec<(&str, &WireConstraintKind, Vec<Ref>)> = Vec::new();
        for c in self.wire_constraints.iter().filter(|c| !c.driven) {
            let refs = c.kind.resolved().then(|| self.operand_refs(&ids, &c.kind, &slot)).flatten();
            match refs {
                Some(refs) => cons.push((c.id.as_str(), &c.kind, refs)),
                None => {
                    rep.ok = false;
                    rep.failing.push(c.id.clone());
                }
            }
        }
        // Points made coincident are one: classes of points, each one unknown (or constant).
        let mut parent: Vec<usize> = (0..positions.len()).collect();
        for (_, k, pts) in &cons {
            if let (WireConstraintKind::Coincident { .. }, [Ref::Slot(a), Ref::Slot(b)]) = (k, pts.as_slice()) {
                union(&mut parent, *a, *b);
            }
        }
        let class: Vec<usize> = (0..positions.len()).map(|s| find(&mut parent, s)).collect();
        let held = hold.and_then(slot);
        let held_class = held.and_then(|h| class.get(h).copied());
        // Where each class starts: where it is fixed, else where the held point was put, else
        // where its first point is.
        let mut start: HashMap<usize, Vec3> = HashMap::new();
        for (s, c) in class.iter().enumerate() {
            if let Some(at) = positions.get(s) {
                start.entry(*c).or_insert(*at);
            }
        }
        if let (Some(h), Some(c)) = (held, held_class)
            && let Some(at) = positions.get(h)
        {
            start.insert(c, *at);
        }
        // Classes a failure leaves where their points are: the rest still move.
        let mut failed: std::collections::HashSet<usize> = std::collections::HashSet::new();
        let mut fixed: HashMap<usize, Vec3> = HashMap::new();
        for (id, k, pts) in &cons {
            // A Fix, or a point made coincident with fixed geometry: held at that place.
            let held_at = match (k, pts.as_slice()) {
                (WireConstraintKind::Fix { at, .. }, [Ref::Slot(s)]) => Some((*s, *at)),
                (WireConstraintKind::Coincident { .. }, [Ref::Slot(s), Ref::At(at)] | [Ref::At(at), Ref::Slot(s)]) => Some((*s, *at)),
                _ => None,
            };
            if let Some((c, at)) = held_at.and_then(|(s, at)| class.get(s).map(|c| (c, at))) {
                let at = &at;
                match fixed.get(c) {
                    // Two fixes of one point (joined points) in different places.
                    Some(was) if was.dist(*at) > ACCEPT => {
                        rep.ok = false;
                        rep.failing.push(id.to_string());
                        failed.insert(*c);
                    }
                    Some(_) => {}
                    None => {
                        fixed.insert(*c, *at);
                        start.insert(*c, *at);
                    }
                }
            }
        }
        // The other constraints, grouped by the free classes they connect.
        let rel: Vec<usize> = (0..cons.len())
            .filter(|i| cons.get(*i).is_some_and(|c| !matches!(c.1, WireConstraintKind::Coincident { .. } | WireConstraintKind::Fix { .. })))
            .collect();
        let class_of = |r: &Ref| match r {
            Ref::Slot(s) => class.get(*s).copied(),
            Ref::At(_) => None,
        };
        let mut gparent: Vec<usize> = (0..positions.len()).collect();
        for i in &rel {
            let Some((_, _, pts)) = cons.get(*i) else { continue };
            let free: Vec<usize> = pts.iter().filter_map(class_of).filter(|c| !fixed.contains_key(c)).collect();
            for w in free.windows(2) {
                union(&mut gparent, w[0], w[1]);
            }
        }
        let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
        for i in &rel {
            let Some((id, k, pts)) = cons.get(*i) else { continue };
            match pts.iter().filter_map(class_of).find(|c| !fixed.contains_key(c)) {
                Some(c) => groups.entry(find(&mut gparent, c)).or_default().push(*i),
                // Every point fixed: it holds or it doesn't.
                None => {
                    let at: Vec<Vec3> = pts
                        .iter()
                        .filter_map(|r| match r {
                            Ref::Slot(s) => class.get(*s).and_then(|c| start.get(c)).copied(),
                            Ref::At(at) => Some(*at),
                        })
                        .collect();
                    if pts.iter().filter_map(class_of).any(|c| failed.contains(&c))
                        || k.residuals_at(&at).iter().any(|v| !v.is_finite() || v.abs() > ACCEPT)
                    {
                        rep.ok = false;
                        rep.failing.push(id.to_string());
                        failed.extend(pts.iter().filter_map(class_of));
                    }
                }
            }
        }
        let mut solved: HashMap<usize, Vec3> = HashMap::new();
        let mut rank = 0usize;
        let mut work = 0.0;
        let mut fillet_cache: Option<(Vec<FilletArc<'_>>, HashSet<WirePoint>, HashMap<usize, Vec<usize>>)> = None;
        // Each group's classes and constraints, for a curve that fails to rebuild below.
        let mut group_of: HashMap<usize, usize> = HashMap::new();
        let mut group_cons: Vec<Vec<String>> = Vec::new();
        let mut group_reads: Vec<Vec<usize>> = Vec::new();
        // The solved groups, counted once every group is solved: the count must not use up
        // the work a later group needs to solve.
        let mut to_count = Vec::new();
        for (&group_root, members) in &groups {
            let mut vars: Vec<usize> = Vec::new();
            let mut var_of: HashMap<usize, usize> = HashMap::new();
            let mut blocks = Vec::with_capacity(members.len());
            for i in members {
                let Some((id, k, pts)) = cons.get(*i) else { continue };
                let pts: Vec<Pt> = pts
                    .iter()
                    .map(|r| match r {
                        Ref::At(at) => Pt::At(*at),
                        Ref::Slot(s) => {
                            let c = class.get(*s).copied().unwrap_or(*s);
                            match fixed.get(&c) {
                                Some(at) => Pt::At(*at),
                                None => Pt::Var(*var_of.entry(c).or_insert_with(|| {
                                    vars.push(c);
                                    vars.len() - 1
                                })),
                            }
                        }
                    })
                    .collect();
                blocks.push(Block::with_kind(Some(id), BlockKind::Constraint(k), pts));
            }
            let n = vars.len().saturating_mul(3);
            let mut rows: usize = blocks.iter().map(|b| b.kind.rows(b.pts.len())).sum();
            for c in &vars {
                group_of.insert(*c, group_cons.len());
            }
            group_cons.push(blocks.iter().filter_map(|b| b.id.map(str::to_string)).collect());
            group_reads.push(
                members
                    .iter()
                    .filter_map(|i| cons.get(*i))
                    .flat_map(|(_, _, pts)| pts.iter().filter_map(class_of))
                    .filter(|c| fixed.contains_key(c))
                    .collect(),
            );
            if n > MAX_WIRE_VARS || rows > MAX_WIRE_ROWS {
                rep.ok = false;
                if rep.oversized.unwrap_or(0) <= n {
                    rep.oversized = Some(n);
                    rep.oversized_rows = Some(rows);
                }
                failed.extend(vars.iter().copied());
                continue;
            }
            if group_reads.last().is_some_and(|reads| reads.iter().any(|c| failed.contains(c))) {
                rep.ok = false;
                rep.failing.extend(blocks.iter().filter_map(|b| b.id.map(str::to_string)));
                failed.extend(vars.iter().copied());
                continue;
            }
            let (fillets, point_constrained, fillets_by_group) = fillet_cache.get_or_insert_with(|| {
                let fillets = collect_fillets(self, &cons);
                let point_constrained = collect_point_constrained(&cons);
                let mut by_group: HashMap<usize, Vec<usize>> = HashMap::new();
                for (fi, f) in fillets.iter().enumerate() {
                    let mut group_roots: [Option<usize>; 3] = [None; 3];
                    for idx in 0..3 {
                        let Some(s) = slot(&WirePoint { wire: f.arc.to_string(), index: idx }) else { continue };
                        let Some(&c) = class.get(s) else { continue };
                        if fixed.contains_key(&c) {
                            continue;
                        }
                        let root = find(&mut gparent, c);
                        if !group_roots.contains(&Some(root)) {
                            if let Some(dst) = group_roots.get_mut(idx) {
                                *dst = Some(root);
                            }
                            by_group.entry(root).or_default().push(fi);
                        }
                    }
                }
                (fillets, point_constrained, by_group)
            });
            let group_fillet_indices = fillets_by_group.get(&group_root).map(Vec::as_slice).unwrap_or(&[]);
            // Hold each filleted arc's midpoint on its chord bisector unless a constraint or drag
            // already pins it, removing its 1-DOF slide along the circle (#27442).
            for &fi in group_fillet_indices {
                let Some(f) = fillets.get(fi) else { continue };
                let mid = WirePoint { wire: f.arc.to_string(), index: 1 };
                if point_constrained.contains(&mid) {
                    continue;
                }
                let Some(mid_class) = slot(&mid).and_then(|s| class.get(s).copied()) else { continue };
                if Some(mid_class) == held_class || fixed.contains_key(&mid_class) || !var_of.contains_key(&mid_class) {
                    continue;
                }
                let pt_of = |index: usize| -> Option<Pt> {
                    let s = slot(&WirePoint { wire: f.arc.to_string(), index })?;
                    let c = class.get(s).copied()?;
                    match fixed.get(&c) {
                        Some(at) => Some(Pt::At(*at)),
                        None => var_of.get(&c).copied().map(Pt::Var),
                    }
                };
                if let (Some(p0), Some(p1), Some(p2)) = (pt_of(0), pt_of(1), pt_of(2)) {
                    blocks.push(Block::with_kind(None, BlockKind::ArcMidpoint, vec![p0, p1, p2]));
                    rows += 1;
                }
            }
            if rows > MAX_WIRE_ROWS {
                rep.ok = false;
                if rep.oversized.unwrap_or(0) <= n {
                    rep.oversized = Some(n);
                    rep.oversized_rows = Some(rows);
                }
                failed.extend(vars.iter().copied());
                continue;
            }
            let x0: Vec<f64> = vars.iter().flat_map(|c| xyz(start.get(c).copied().unwrap_or(Vec3::ZERO))).collect();
            let hold_var = held_class.and_then(|c| var_of.get(&c).copied());
            let mut x = Lm::Diverged;
            if let Some(h) = hold_var {
                x = lm(&blocks, n, &x0, Some(h), &mut work);
                if matches!(&x, Lm::Done(x) if !blocks.iter().all(|b| b.holds(x))) {
                    x = Lm::Diverged;
                }
            }
            if matches!(x, Lm::Diverged) && hold_var.is_none() && !blocks.iter().all(|b| b.holds(&x0)) {
                let mut x_seed = x0.clone();
                let group_fillets: Vec<&FilletArc<'_>> = group_fillet_indices.iter().filter_map(|&fi| fillets.get(fi)).collect();
                if seed_fillets(&group_fillets, &cons, &slot, &class, &fixed, &start, &var_of, &mut x_seed) {
                    let seeded = lm(&blocks, n, &x_seed, None, &mut work);
                    match &seeded {
                        Lm::Done(sol) if blocks.iter().all(|b| b.holds(sol)) => x = seeded,
                        Lm::OutOfTime => x = seeded,
                        _ => {}
                    }
                }
            }
            if matches!(x, Lm::Diverged) {
                x = lm(&blocks, n, &x0, None, &mut work);
            }
            match x {
                Lm::Done(x) if blocks.iter().all(|b| b.holds(&x)) => {
                    for (v, c) in vars.iter().enumerate() {
                        solved.insert(*c, Block::at(&x, v));
                    }
                    if count {
                        to_count.push((blocks, n, rows, x));
                    }
                }
                Lm::Done(x) => {
                    rep.ok = false;
                    rep.failing.extend(blocks.iter().filter(|b| !b.holds(&x)).filter_map(|b| b.id.map(str::to_string)));
                    failed.extend(vars.iter().copied());
                }
                Lm::Diverged => {
                    rep.ok = false;
                    rep.failing.extend(blocks.iter().filter_map(|b| b.id.map(str::to_string)));
                    failed.extend(vars.iter().copied());
                }
                // Out of work: this group and the ones after it stay where they are, and their
                // constraints are not said to conflict.
                Lm::OutOfTime => {
                    rep.ok = false;
                    rep.out_of_time = true;
                    failed.extend(vars.iter().copied());
                    work = f64::INFINITY;
                }
            }
        }
        for (blocks, n, rows, x) in &to_count {
            match group_rank(blocks, *n, *rows, x, &mut work) {
                Some(r) => rank = rank.saturating_add(r),
                None => rep.uncounted = true,
            }
        }
        if count {
            let mut classes: Vec<usize> = class.clone();
            classes.sort_unstable();
            classes.dedup();
            let free = classes.iter().filter(|c| !fixed.contains_key(c)).count();
            rep.dof = free.saturating_mul(3).saturating_sub(rank);
        }
        // Each point where its class is, but for the classes a failure leaves where they were,
        // rebuilding each curve from its fit points. A curve that can no longer be built (an
        // arc's points now in a line) fails its group, which stays where it was; the rest are
        // placed again without it.
        for _ in 0..=group_cons.len() {
            // A group must use the same anchors that writeback commits. Propagate rejected
            // classes before rebuilding, including anchors rejected by a later curve rebuild.
            for _ in 0..group_cons.len() {
                let mut changed = false;
                for (g, reads) in group_reads.iter().enumerate() {
                    if reads.iter().any(|c| failed.contains(c)) {
                        for c in group_of.iter().filter(|(_, group)| **group == g).map(|(c, _)| *c) {
                            changed |= failed.insert(c);
                        }
                        for id in group_cons.get(g).into_iter().flatten() {
                            if !rep.failing.contains(id) {
                                rep.ok = false;
                                rep.failing.push(id.clone());
                            }
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
            let place = |s: usize| match class.get(s) {
                Some(c) if failed.contains(c) => positions.get(s).copied(),
                Some(c) => solved.get(c).or_else(|| start.get(c)).copied(),
                None => positions.get(s).copied(),
            };
            let mut rebuilt = Vec::new();
            let mut broken = None;
            // Blends that follow their curves whose solved points make no curve on their own:
            // made again from their curves once these are written, and judged then.
            let mut deferred = Vec::new();
            for (wi, w) in self.wires.iter().enumerate().filter(|(_, w)| w.link.is_none() && !w.fit.is_empty()) {
                let Some((s, n)) = first.get(&w.id) else { continue };
                let fit: Vec<Vec3> = (0..*n).map(|i| place(s + i).unwrap_or(Vec3::ZERO)).collect();
                if fit == w.fit {
                    continue;
                }
                let built = match w.arc {
                    _ if fit.iter().any(|p| !in_range3(*p)) => None,
                    Some(_) => match fit.as_slice() {
                        [a, b, c] => arc_from_3_points(*a, *b, *c).map(|arc| (Some(arc), arc_polyline(&arc, ARC_TOL))),
                        _ => None,
                    },
                    None => w.samples_of(&fit).ok().map(|pts| (None, pts)).or_else(|| {
                        self.is_following_blend(&w.id).then(|| {
                            deferred.push((wi, (*s, *n)));
                            (None, w.pts.clone())
                        })
                    }),
                };
                match built {
                    Some((arc, pts)) => rebuilt.push((wi, fit, arc, pts)),
                    None => {
                        broken = Some((*s, *n));
                        break;
                    }
                }
            }
            let (s, n) = match broken {
                Some(slots) => slots,
                None => {
                    let saved = self.wires_before(rebuilt.iter().map(|r| r.0), !deferred.is_empty());
                    for (wi, fit, arc, pts) in rebuilt {
                        if let Some(w) = self.wires.get_mut(wi) {
                            w.fit = fit;
                            w.arc = arc;
                            w.pts = pts;
                        }
                    }
                    if deferred.is_empty() {
                        self.measure_driven();
                        return rep;
                    }
                    self.follow_blends();
                    let Some(slots) = self.first_unmade(deferred) else {
                        self.measure_driven();
                        return rep;
                    };
                    // A blend that cannot follow there breaks the solve as any curve would.
                    self.restore_wires(saved);
                    slots
                }
            };
            rep.ok = false;
            for c in (s..s + n).filter_map(|i| class.get(i).copied()) {
                match group_of.get(&c) {
                    Some(g) => {
                        failed.extend(group_of.iter().filter(|(_, h)| *h == g).map(|(c, _)| *c));
                        for id in group_cons.get(*g).into_iter().flatten() {
                            if !rep.failing.contains(id) {
                                rep.failing.push(id.clone());
                            }
                        }
                    }
                    None => {
                        failed.insert(c);
                    }
                }
            }
        }
        self.measure_driven();
        rep
    }

    /// A constraint's operands for the solve: a drawn point by its slot, fixed geometry by place.
    fn operand_refs(&self, ids: &Ids, k: &WireConstraintKind, slot: &dyn Fn(&WirePoint) -> Option<usize>) -> Option<Vec<Ref>> {
        if k.model_plane().is_some() && k.wires().iter().any(|id| ids.wires.get(id).is_some_and(|w| w.space == crate::WireSpace::World)) {
            return None;
        }
        if let WireConstraintKind::Equal { a, b, arcs: true } = k {
            let mut refs = Vec::with_capacity(6);
            for curve in [a, b] {
                let ops = self.curve_operand(ids, curve)?;
                if ops.len() != 3 {
                    return None;
                }
                for (index, op) in ops.iter().enumerate() {
                    refs.push(match op {
                        Op::Moving(_) => Ref::Slot(slot(&WirePoint { wire: curve.clone(), index })?),
                        Op::Fixed(at) => Ref::At(*at),
                    });
                }
            }
            return Some(refs);
        }
        let mut refs: Vec<Ref> = k
            .points()
            .iter()
            .map(|p| match self.operand(ids, p)? {
                Op::Moving(_) => slot(p).map(Ref::Slot),
                Op::Fixed(at) => Some(Ref::At(at)),
            })
            .collect::<Option<_>>()?;
        match k {
            WireConstraintKind::PointOnCurve { curve, .. } => match self.curve_operand(ids, curve)? {
                // A drawn curve's own fit points move with it.
                ops if ids.drawn(curve).is_some() => {
                    for index in 0..ops.len() {
                        refs.push(Ref::Slot(slot(&WirePoint { wire: curve.clone(), index })?));
                    }
                }
                ops => refs.extend(ops.iter().map(|o| Ref::At(o.at()))),
            },
            WireConstraintKind::TangentCurve { curve, target, end, curve_is_arc } => {
                let w = ids.drawn(curve)?;
                for index in tangent_curve_indices(w, *curve_is_arc, *end)? {
                    refs.push(Ref::Slot(slot(&WirePoint { wire: curve.clone(), index })?));
                }
                match self.curve_operand(ids, target)? {
                    ops if ids.drawn(target).is_some() => {
                        for index in 0..ops.len() {
                            refs.push(Ref::Slot(slot(&WirePoint { wire: target.clone(), index })?));
                        }
                    }
                    ops => refs.extend(ops.iter().map(|o| Ref::At(o.at()))),
                }
            }
            WireConstraintKind::TangentToPlane { curve, end, curve_is_arc, .. } => {
                let w = ids.drawn(curve)?;
                for index in tangent_curve_indices(w, *curve_is_arc, *end)? {
                    refs.push(Ref::Slot(slot(&WirePoint { wire: curve.clone(), index })?));
                }
            }
            _ => {}
        }
        Some(refs)
    }

    /// Driven 3D dimensions take what they measure (one that measures nothing keeps its value).
    fn measure_driven(&mut self) {
        let ids = Ids::of(self);
        let measured: Vec<Option<f64>> = self
            .wire_constraints
            .iter()
            .map(|c| if c.driven { self.operand_positions(&ids, &c.kind).and_then(|at| c.kind.measure_at(&at)) } else { None })
            .collect();
        for (c, m) in self.wire_constraints.iter_mut().zip(measured) {
            if let Some(v) = m {
                c.kind.set_value(v);
            }
        }
    }

    /// Remove 3D constraints by id; returns how many went.
    pub fn remove_wire_constraints(&mut self, ids: &[String]) -> usize {
        let before = self.wire_constraints.len();
        self.wire_constraints.retain(|c| !ids.contains(&c.id));
        before - self.wire_constraints.len()
    }
}

/// [`Sketch::validate_wire_constraint`]: its operands exist, at least one of them is drawn 3D
/// geometry the solve can move, lines are lines and arcs arcs where needed, and drawn curves
/// share one coordinate space (component space, when it is held to 2D geometry).
/// A driven dimension's value need only be a number: it is whatever it measures.
fn validate_in(sk: &Sketch, ids: &Ids, k: &WireConstraintKind, driven: bool) -> Result<()> {
    let bad = |m: String| Err(SketchError::Invalid(m));
    let drawn = |id: &str| ids.drawn(id);
    // The curves of an Equal between arcs are checked by kind below.
    let points = if matches!(k, WireConstraintKind::Equal { arcs: true, .. }) { Vec::new() } else { k.points() };
    for p in points {
        let known = drawn(&p.wire).and_then(|w| w.fit.get(p.index)).is_some()
            || ids.linked(&p.wire).is_some_and(|w| p.index == 0 || (p.index == 1 && w.pts.len() > 1))
            || (p.index <= 1
                && ids
                    .curves
                    .get(p.wire.as_str())
                    .is_some_and(|i| matches!(sk.curves.get(*i).map(|c| &c.kind), Some(crate::model::CurveKind::Line { .. }))))
            || (p.index == 0 && ids.points.contains_key(p.wire.as_str()));
        if !known {
            return bad(format!("`{}` has no 3D point {} (a drawn 3D point, an included model point or a 2D point)", p.wire, p.index));
        }
    }
    if let WireConstraintKind::Fix { p, .. } = k
        && drawn(&p.wire).is_none()
    {
        return bad(format!("`{}` is not a drawn 3D point (only those can be fixed)", p.wire));
    }
    let moving = k.points().iter().any(|p| drawn(&p.wire).is_some())
        || matches!(
            k,
            WireConstraintKind::PointOnCurve { curve, .. }
                | WireConstraintKind::TangentCurve { curve, .. }
                | WireConstraintKind::TangentToPlane { curve, .. }
                if drawn(curve).is_some()
        );
    if !moving {
        return bad("this holds nothing the 3D sketch can move: name a drawn 3D point or curve".into());
    }
    // A line: two moving or fixed points, not a drawn arc's chord.
    let line = |id: &str| {
        drawn(id).is_some_and(|w| w.fit.len() == 2 && w.arc.is_none())
            || (drawn(id).is_none() && matches!(sk.curve_operand(ids, id), Some(points) if points.len() == 2))
            || (drawn(id).is_none()
                && ids.curves.get(id).is_some_and(|i| matches!(sk.curves.get(*i).map(|c| &c.kind), Some(crate::model::CurveKind::Line { .. }))))
    };
    match k {
        WireConstraintKind::Midpoint { line: l, .. }
        | WireConstraintKind::PointOnLine { line: l, .. }
        | WireConstraintKind::LineDistance { line: l, .. }
        | WireConstraintKind::AlongAxis { line: l, .. }
            if !line(l) =>
        {
            return bad(format!("`{l}` is not a 3D line, an included straight model edge or a 2D line"));
        }
        WireConstraintKind::PointOnCurve { p, curve } => {
            // A 2D curve is checked by kind: its place needs the sketch's plane, resolved later.
            let flat = ids.curves.get(curve.as_str()).and_then(|i| sk.curves.get(*i)).is_some_and(|c| {
                matches!(c.kind, crate::model::CurveKind::Line { .. } | crate::model::CurveKind::Circle { .. } | crate::model::CurveKind::Arc { .. })
            });
            if sk.curve_operand(ids, curve).is_none() && !flat {
                return bad(format!(
                    "`{curve}` is not a curve a 3D point can be held on (a straight or circular included model edge, a 2D line, circle or arc, or a drawn 3D line or arc)"
                ));
            }
            if p.wire == *curve {
                return bad("a curve's own point is already on it".into());
            }
        }
        WireConstraintKind::Coincident { a, b } if a == b => return bad("a point cannot be coincident with itself".into()),
        WireConstraintKind::Symmetric { a, b, .. } if a == b => {
            return bad("symmetry needs two different points (On Plane holds one point on the plane)".into());
        }
        // A line's or an arc's own ends together would squeeze it away; a spline may close.
        WireConstraintKind::Coincident { a, b } if a.wire == b.wire && drawn(&a.wire).is_some_and(|w| w.fit.len() <= 3) => {
            return bad(format!("`{}` cannot be joined to itself", a.wire));
        }
        WireConstraintKind::Midpoint { p, line } if p.wire == *line => {
            return bad("a line's own end can't be its midpoint: the line would shrink to a point".into());
        }
        WireConstraintKind::PointOnLine { p, line } | WireConstraintKind::LineDistance { p, line, .. } if p.wire == *line => {
            return bad("a line's own end is already on it".into());
        }
        WireConstraintKind::Fix { at, .. } if !in_range3(*at) => return bad("3D point out of range".into()),
        WireConstraintKind::Distance { a, b, .. } | WireConstraintKind::AxisDistance { a, b, .. } if a == b => {
            return bad("a distance needs two different points".into());
        }
        WireConstraintKind::Angle { a, b, .. } if a == b || !line(a) || !line(b) => {
            return bad("an angle needs two different drawn 3D lines".into());
        }
        WireConstraintKind::LinesDistance { a, b, .. } if a == b || !line(a) || !line(b) => {
            return bad("a distance between lines needs two different lines, at least one of them drawn in 3D".into());
        }
        WireConstraintKind::Radius { arc, .. } | WireConstraintKind::Diameter { arc, .. } | WireConstraintKind::ArcLength { arc, .. }
            if !drawn(arc).is_some_and(|w| w.arc.is_some()) =>
        {
            return bad(format!("`{arc}` is not a drawn 3D arc"));
        }
        WireConstraintKind::Parallel { a, b } | WireConstraintKind::Perpendicular { a, b } | WireConstraintKind::Collinear { a, b }
            if a == b || !line(a) || !line(b) =>
        {
            return bad("this needs two different drawn 3D lines".into());
        }
        WireConstraintKind::Equal { a, b, arcs } => {
            // A 2D curve is checked by kind: its place needs the sketch's plane, resolved later.
            let arc = |id: &str| {
                sk.curve_operand(ids, id).is_some_and(|points| points.len() == 3)
                    || ids
                        .curves
                        .get(id)
                        .and_then(|i| sk.curves.get(*i))
                        .is_some_and(|c| matches!(c.kind, crate::model::CurveKind::Circle { .. } | crate::model::CurveKind::Arc { .. }))
            };
            if a == b || !if *arcs { arc(a) && arc(b) } else { line(a) && line(b) } {
                return bad("Equal needs two different lines, or two different circles or arcs, at least one of them drawn in 3D".into());
            }
        }
        WireConstraintKind::Tangent { line: l, arc, line_end, arc_end }
            if !line(l) || !drawn(arc).is_some_and(|w| w.arc.is_some()) || *line_end > 1 || !matches!(arc_end, 0 | 2) =>
        {
            return bad("Tangent needs a drawn 3D line and a drawn 3D arc that meet at an end".into());
        }
        WireConstraintKind::ParallelToPlane { line: l, .. }
        | WireConstraintKind::PerpendicularToPlane { line: l, .. }
        | WireConstraintKind::PlaneAngle { line: l, .. }
            if !line(l) =>
        {
            return bad(format!("`{l}` is not a drawn 3D line"));
        }
        WireConstraintKind::TangentCurve { curve, target, end, curve_is_arc } => {
            if curve == target {
                return bad("Tangent needs two different curves".into());
            }
            let Some(w) = drawn(curve).filter(|w| tangent_curve_indices(w, *curve_is_arc, *end).is_some()) else {
                return bad(format!("`{curve}` is not a drawn 3D line, arc or control-point spline for that end"));
            };
            let allow_line = *curve_is_arc || w.control.is_some();
            let flat_kind = ids.curves.get(target.as_str()).and_then(|i| sk.curves.get(*i)).map(|c| &c.kind);
            let target_ok = match flat_kind {
                Some(crate::model::CurveKind::Line { .. }) => allow_line,
                Some(crate::model::CurveKind::Circle { .. } | crate::model::CurveKind::Arc { .. }) => true,
                _ => match sk.curve_operand(ids, target) {
                    Some(ops) if ops.len() == 2 => allow_line,
                    Some(ops) if ops.len() == 3 => true,
                    _ => false,
                },
            };
            if !target_ok {
                return bad(format!("`{target}` cannot be made tangent to `{curve}`"));
            }
        }
        WireConstraintKind::TangentToPlane { curve, end, curve_is_arc, .. }
            if drawn(curve).is_none_or(|w| tangent_curve_indices(w, *curve_is_arc, *end).is_none()) =>
        {
            return bad(format!("`{curve}` is not a drawn 3D line, arc or control-point spline for that end"));
        }
        _ => {}
    }
    match k.value() {
        Some(v) if driven && !v.is_finite() => return bad("a 3D dimension's value must be a number".into()),
        Some(v) if !driven => {
            let ok = match k {
                WireConstraintKind::Angle { .. } => (0.0..=std::f64::consts::PI).contains(&v),
                WireConstraintKind::PlaneAngle { .. } => (0.0..=std::f64::consts::FRAC_PI_2).contains(&v),
                WireConstraintKind::Radius { .. } | WireConstraintKind::Diameter { .. } | WireConstraintKind::ArcLength { .. } => {
                    v > 1e-9 && v <= MAX_WIRE_LENGTH
                }
                WireConstraintKind::AxisDistance { .. } | WireConstraintKind::PlaneDistance { .. } => v.abs() <= MAX_WIRE_LENGTH,
                _ => (MIN_WIRE_DISTANCE..=MAX_WIRE_LENGTH).contains(&v),
            };
            if !ok {
                return bad(match k {
                    WireConstraintKind::Angle { .. } => "a 3D angle must be between 0 and 180 degrees".to_string(),
                    WireConstraintKind::PlaneAngle { .. } => "an angle to a plane must be between 0 and 90 degrees".to_string(),
                    WireConstraintKind::PlaneDistance { .. } => format!("a distance from a plane must be at most {MAX_WIRE_LENGTH} mm either way"),
                    WireConstraintKind::Radius { .. } => format!("a 3D radius must be above 0 and at most {MAX_WIRE_LENGTH} mm"),
                    WireConstraintKind::Diameter { .. } => format!("a 3D diameter must be above 0 and at most {MAX_WIRE_LENGTH} mm"),
                    WireConstraintKind::ArcLength { .. } => format!("a 3D arc length must be above 0 and at most {MAX_WIRE_LENGTH} mm"),
                    WireConstraintKind::AxisDistance { .. } => format!("a 3D distance along an axis must be at most {MAX_WIRE_LENGTH} mm either way"),
                    _ => format!(
                        "a 3D distance must be above 0 and at most {MAX_WIRE_LENGTH} mm (make two points coincident to put them at one place)"
                    ),
                });
            }
        }
        _ => {}
    }
    if let WireConstraintKind::Fix { exprs: Some(e), .. } = k
        && e.list().iter().any(|(_, x)| x.is_empty() || x.len() > 4096)
    {
        return bad("a 3D point's expression must be 1 to 4096 characters".into());
    }
    let spaces: Vec<_> = k.wires().iter().filter_map(|id| ids.wires.get(id).map(|w| w.space)).collect();
    if spaces.windows(2).any(|w| w[0] != w[1]) {
        return bad("these 3D curves are in different coordinate spaces (one fixed in the world, one in its component)".into());
    }
    // 2D geometry lies in the sketch's component: a curve fixed in the world cannot be held to it.
    let on_2d = k.wires().iter().any(|id| ids.points.contains_key(id) || ids.curves.contains_key(id));
    if on_2d && spaces.contains(&crate::WireSpace::World) {
        return bad("a 3D curve fixed in the world cannot be held to the sketch's 2D geometry".into());
    }
    if k.model_plane().is_some() && spaces.contains(&crate::WireSpace::World) {
        return bad("a 3D curve fixed in the world cannot be held to a component-space model plane".into());
    }
    if let Some(m) = k.model_plane()
        && !matches!(m.source, crate::LinkSource::Plane { .. } | crate::LinkSource::ConstructionPlane { .. } | crate::LinkSource::Face { .. })
    {
        return bad("a 3D constraint is held to an origin or construction plane or a planar model face".into());
    }
    Ok(())
}

/// Fit-point indices of a drawn 3D curve read by [`WireConstraintKind::TangentCurve`] and
/// [`WireConstraintKind::TangentToPlane`], in the order their residuals expect (`near` first).
fn tangent_curve_indices(w: &Wire, curve_is_arc: bool, end: Option<usize>) -> Option<Vec<usize>> {
    if curve_is_arc {
        return (w.arc.is_some() && w.fit.len() == 3 && matches!(end, Some(0 | 2))).then(|| vec![0, 1, 2]);
    }
    if w.arc.is_some() {
        return None;
    }
    if w.control.is_some() {
        let last = w.fit.len().checked_sub(1)?;
        if last == 0 {
            return None;
        }
        return match end {
            Some(0) => Some(vec![0, 1]),
            Some(e) if e == last => Some(vec![last, last - 1]),
            _ => None,
        };
    }
    if w.fit.len() == 2 {
        return match end {
            None | Some(0) => Some(vec![0, 1]),
            Some(1) => Some(vec![1, 0]),
            _ => None,
        };
    }
    None
}

/// How a Levenberg–Marquardt run ended.
enum Lm {
    /// Where it ended (solved or not).
    Done(Vec<f64>),
    /// The numbers stopped being finite.
    Diverged,
    /// The solve's work ran out ([`WORK_BUDGET`]).
    OutOfTime,
}

/// Minimum number of unknowns in a connected 3D wire group before solving its damped normal
/// equations with sparse Cholesky ([`crate::sparse`]) instead of dense Gaussian elimination.
const SPARSE_MIN_VARS: usize = 64;

/// Sparse normal equations for a large 3D wire group (`n >= SPARSE_MIN_VARS`): fill-reducing
/// Cholesky structure, sparse `JᵀJ` storage, bound factor slots, diagonal slots, per-block pair
/// slots, and a reusable diagonal shift buffer.
struct WireSparse {
    pattern: Pattern,
    normal: Normal,
    slots: Slots,
    diag: Vec<Option<usize>>,
    pairs: Vec<Vec<Option<usize>>>,
    shift: Vec<f64>,
    solve_ops: f64,
}

impl WireSparse {
    fn new(n: usize, block_cols: &[Vec<usize>]) -> WireSparse {
        let pattern = Pattern::new(n, block_cols);
        let normal = Normal::new(n, block_cols);
        let slots = pattern.bind(&normal);
        let diag = (0..n).map(|c| normal.slot(c, c)).collect();
        let pairs = block_cols
            .iter()
            .map(|cols| cols.iter().flat_map(|&ci| cols.iter().map(move |&cj| (ci, cj))).map(|(ci, cj)| normal.slot(ci, cj)).collect())
            .collect();
        let solve_ops = pattern.solve_ops();
        WireSparse { pattern, normal, slots, diag, pairs, shift: vec![0.0; n], solve_ops }
    }

    /// Assemble `JᵀJ` into [`Self::normal`] and `−Jᵀr` into `g` (zeroed by the caller), in the
    /// same row order as the dense normal-equations loop.
    fn fill(&mut self, blocks: &[Block], block_cols: &[Vec<usize>], x: &[f64], hold: Option<usize>, target: Option<Vec3>, g: &mut [f64]) {
        self.normal.clear();
        for ((b, cols), pairs) in blocks.iter().zip(block_cols).zip(&self.pairs) {
            let m = cols.len();
            let rows = b.jacobian(x);
            for row in &rows {
                for (i, ci) in cols.iter().enumerate() {
                    let ji = row.d.get(i).copied().unwrap_or(0.0);
                    if ji == 0.0 {
                        continue;
                    }
                    if let Some(gi) = g.get_mut(*ci) {
                        *gi -= ji * row.v;
                    }
                    let row_pairs = pairs.get(i * m..(i + 1) * m).unwrap_or(&[]);
                    for (j, &slot) in row_pairs.iter().enumerate() {
                        let jj = row.d.get(j).copied().unwrap_or(0.0);
                        if jj != 0.0
                            && let Some(a) = slot.and_then(|s| self.normal.vals.get_mut(s))
                        {
                            *a += ji * jj;
                        }
                    }
                }
            }
        }
        if let Some(h) = hold {
            let t = target.unwrap_or(Vec3::ZERO);
            let d = Block::at(x, h) - t;
            for (axis, v) in xyz(d).into_iter().enumerate() {
                if let Some(a) = self.diag.get(3 * h + axis).copied().flatten().and_then(|s| self.normal.vals.get_mut(s)) {
                    *a += 1.0;
                }
                if let Some(gi) = g.get_mut(3 * h + axis) {
                    *gi -= v;
                }
            }
        }
    }

    fn max_diag(&self) -> f64 {
        self.diag.iter().map(|&s| s.and_then(|idx| self.normal.vals.get(idx)).copied().unwrap_or(0.0)).fold(0.0f64, f64::max)
    }

    /// Solve `(JᵀJ + damp I) dx = g` via sparse Cholesky, falling back to dense elimination on a
    /// small pivot so near-singular systems behave identically to the dense path.
    fn solve(&mut self, damp: f64, g: &[f64], work: &mut f64) -> Option<Vec<f64>> {
        self.shift.fill(damp);
        *work += self.solve_ops;
        self.pattern.solve_bound(&self.normal, &self.slots, &self.shift, g, &|| false).or_else(|| {
            let mut damped = self.normal.dense();
            for c in 0..damped.rows {
                damped.add(c, c, damp);
            }
            linalg::solve_counted(damped, g.to_vec(), work)
        })
    }
}

enum NormalSystem {
    Dense(Mat),
    Sparse(Box<WireSparse>),
}

/// Levenberg–Marquardt on one connected group of `n` unknowns from `x0`; with `hold`, that
/// unknown point is also pulled to where it starts. The damping is the same for every unknown
/// (so a step moves the points as little as it can) and scales with the largest curvature (so a
/// group solves alike at any size); no point moves more than [`MAX_STEP`] of the group's size
/// in one step.
fn lm(blocks: &[Block], n: usize, x0: &[f64], hold: Option<usize>, work: &mut f64) -> Lm {
    lm_with_threshold(blocks, n, x0, hold, work, SPARSE_MIN_VARS)
}

fn lm_with_threshold(blocks: &[Block], n: usize, x0: &[f64], hold: Option<usize>, work: &mut f64, sparse_min: usize) -> Lm {
    let target = hold.map(|h| Block::at(x0, h));
    let cost = |r: &[f64]| r.iter().map(|v| v * v).sum::<f64>();
    // The group's size: every point its constraints read, fixed ones too.
    let size = {
        let all = blocks.iter().flat_map(|b| b.pts.iter()).map(|p| match p {
            Pt::Var(v) => Block::at(x0, *v),
            Pt::At(q) => *q,
        });
        let far = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let (lo, hi) = all.fold((far, far * -1.0), |(lo, hi), p| (lo.min(p), hi.max(p)));
        if lo.x <= hi.x { lo.dist(hi).max(1.0) } else { 1.0 }
    };
    let block_cols: Vec<Vec<usize>> = blocks.iter().map(|b| b.vars.iter().flat_map(|v| [3 * v, 3 * v + 1, 3 * v + 2]).collect()).collect();
    let mut system =
        if n >= sparse_min { NormalSystem::Sparse(Box::new(WireSparse::new(n, &block_cols))) } else { NormalSystem::Dense(Mat::zeros(n, n)) };
    let mut g = vec![0.0; n];
    let mut x = x0.to_vec();
    let mut r = Vec::new();
    let mut mm_ranges: Vec<(usize, usize)> = Vec::new();
    for b in blocks {
        let start = r.len();
        b.residuals(&x, &mut r);
        if b.kind.in_mm() {
            mm_ranges.push((start, r.len()));
        }
    }
    if let (Some(h), Some(t)) = (hold, target) {
        r.extend(xyz(Block::at(&x, h) - t));
    }
    let r_cap = r.len();
    let residuals = |x: &[f64]| -> Vec<f64> {
        let mut out = Vec::with_capacity(r_cap);
        for b in blocks {
            b.residuals(x, &mut out);
        }
        if let (Some(h), Some(t)) = (hold, target) {
            out.extend(xyz(Block::at(x, h) - t));
        }
        out
    };
    // The unknowns that the system with `damp` on its diagonal takes to `rhs`.
    let solve = |system: &mut NormalSystem, damp: f64, rhs: &[f64], work: &mut f64| match system {
        NormalSystem::Sparse(sys) => sys.solve(damp, rhs, work),
        NormalSystem::Dense(a) => {
            let mut damped = a.clone();
            for c in 0..n {
                damped.add(c, c, damp);
            }
            linalg::solve_counted(damped, rhs.to_vec(), work)
        }
    };
    let mut costs = vec![cost(&r)];
    let mut lambda = 1e-3;
    let mut nudges = 0;
    let mut last: Option<Vec<f64>> = None;
    let mut landed = false;
    let mut top = 0.0;
    for _ in 0..MAX_ITERS {
        if r.iter().all(|v| v.abs() < TOL) {
            // Solved, but maybe slowly: near a turning point each step only halves what is left, and the
            // residual says little of how much that is. Landing on it leaves the rest a little off, which
            // one more step takes away.
            let slow = matches!(costs.as_slice(), [.., was, now] if *now > SLOW_DECREASE * was);
            let Some(step) = last.take().filter(|_| slow && !landed && hold.is_none()) else { break };
            let jacobians: Vec<(Vec<Dual>, &Vec<usize>)> = blocks.iter().map(|b| b.jacobian(&x)).zip(&block_cols).collect();
            let rows: Vec<(&[usize], &[f64])> =
                jacobians.iter().flat_map(|(rows, cols)| rows.iter().map(|row| (cols.as_slice(), &row.d[..]))).collect();
            let damp = LANDING * top;
            let there = isolated::land(&x, &step, &rows, damp, |rhs| solve(&mut system, damp, rhs, work), residuals);
            let Some((rt, there)) = there.map(|x| (residuals(&x), x)).filter(|(rt, _)| rt.iter().all(|v| v.abs() <= ACCEPT)) else { break };
            (x, r) = (there, rt);
            landed = true;
        }
        if let Some(was) = costs.len().checked_sub(STALL_ITERS + 1).and_then(|i| costs.get(i)) {
            let now = costs.last().copied().unwrap_or(0.0);
            if was - now <= STALL_DECREASE * was && r.iter().any(|v| v.abs() > STALL_RESIDUAL) {
                break;
            }
        }
        // (JᵀJ + λI) dx = −Jᵀr, built constraint by constraint over the unknowns each reads.
        g.fill(0.0);
        top = match &mut system {
            NormalSystem::Sparse(sys) => {
                sys.fill(blocks, &block_cols, &x, hold, target, &mut g);
                sys.max_diag()
            }
            NormalSystem::Dense(a) => {
                a.data.fill(0.0);
                for (b, cols) in blocks.iter().zip(&block_cols) {
                    let rows = b.jacobian(&x);
                    for row in &rows {
                        for (i, ci) in cols.iter().enumerate() {
                            let ji = row.d.get(i).copied().unwrap_or(0.0);
                            if ji == 0.0 {
                                continue;
                            }
                            if let Some(gi) = g.get_mut(*ci) {
                                *gi -= ji * row.v;
                            }
                            for (j, cj) in cols.iter().enumerate() {
                                let jj = row.d.get(j).copied().unwrap_or(0.0);
                                if jj != 0.0 {
                                    a.add(*ci, *cj, ji * jj);
                                }
                            }
                        }
                    }
                }
                if let Some(h) = hold {
                    let t = target.unwrap_or(Vec3::ZERO);
                    let d = Block::at(&x, h) - t;
                    for (axis, v) in xyz(d).into_iter().enumerate() {
                        a.add(3 * h + axis, 3 * h + axis, 1.0);
                        if let Some(gi) = g.get_mut(3 * h + axis) {
                            *gi -= v;
                        }
                    }
                }
                (0..n).map(|c| a.get(c, c)).fold(0.0f64, f64::max)
            }
        };
        // How far a point has still to go, from the residuals that are lengths and the held
        // point's distance from where it was put.
        let held_off = hold.zip(target).map_or(0.0, |(h, t)| Block::at(&x, h).dist(t));
        let off_mm = mm_ranges.iter().fold(held_off, |m, &(start, end)| r.get(start..end).unwrap_or(&[]).iter().fold(m, |m, v| m.max(v.abs())));
        let mut cur_cost = cost(&r);
        let mut improved = false;
        for _ in 0..12 {
            if *work > WORK_BUDGET {
                // Out of work, though perhaps already solved to what is accepted.
                return if r.iter().all(|v| v.abs() <= ACCEPT) { Lm::Done(x) } else { Lm::OutOfTime };
            }
            let damp = lambda * (top + 1e-12);
            let step = solve(&mut system, damp, &g, work);
            let Some(mut dx) = step else {
                lambda *= 10.0;
                continue;
            };
            // At least twice what is still off, so a length asked to grow far gets there.
            let reach = (MAX_STEP * size).max(2.0 * off_mm);
            let longest = (0..n / 3).map(|v| Block::at(&dx, v).len()).fold(0.0f64, f64::max);
            if longest > reach {
                let s = reach / longest;
                dx.iter_mut().for_each(|v| *v *= s);
            }
            let trial: Vec<f64> = x.iter().zip(&dx).map(|(a, b)| a + b).collect();
            let rt = residuals(&trial);
            if rt.iter().all(|v| v.is_finite()) {
                let trial_cost = cost(&rt);
                if trial_cost < cur_cost {
                    x = trial;
                    last = Some(dx);
                    r = rt;
                    cur_cost = trial_cost;
                    lambda = (lambda / 3.0).max(1e-12);
                    improved = true;
                    break;
                }
            }
            lambda *= 4.0;
        }
        costs.push(cur_cost);
        if !improved {
            // No step lowers the cost: a constraint whose residual does not change to first
            // order where it starts (lines exactly or nearly parallel that must make an angle,
            // the through point of a semicircle whose radius must change) stalls the rest. Its
            // own points are nudged off that start, a few times at most.
            // Not while a dragged point is pulled: that pass's compromise is thrown away anyway.
            if hold.is_none() && nudges < MAX_NUDGES && nudge(blocks, &mut x, nudges) {
                nudges += 1;
                r = residuals(&x);
                // The stall window starts again from the nudged start.
                costs.clear();
                costs.push(cost(&r));
                lambda = 1e-3;
                last = None;
                continue;
            }
            break;
        }
    }
    if x.iter().all(|v| v.is_finite()) { Lm::Done(x) } else { Lm::Diverged }
}

/// A step that leaves more than this share of the squares of the residuals makes slow progress: one
/// to a double root leaves a sixteenth, one to a single root next to nothing.
const SLOW_DECREASE: f64 = 1e-3;
/// The share of the largest curvature below which a solve is slow in a direction
/// ([`isolated::land`]): 20 mm to a point 6e-5 mm from level curve by (6e-5 / 20)² = 1e-11 along its
/// height.
const LANDING: f64 = 1e-7;
/// Most times one run nudges a stalled start (see [`nudge`]).
const MAX_NUDGES: usize = 3;

/// Move the free points of the constraints still off by a thousandth of each one's own size (the
/// shortest step between its consecutive points: a line's length, not the gap between two
/// lines), in directions fixed by `round` (the same every run). Returns whether any moved.
fn nudge(blocks: &[Block], x: &mut [f64], round: usize) -> bool {
    let mut moved = false;
    let stuck: Vec<&Block> = blocks.iter().filter(|b| !b.holds(x)).collect();
    for b in stuck {
        let at: Vec<Vec3> = b
            .pts
            .iter()
            .map(|p| match p {
                Pt::Var(v) => Block::at(x, *v),
                Pt::At(q) => *q,
            })
            .collect();
        let size = at.windows(2).map(|w| w[0].dist(w[1])).filter(|d| *d > 1e-9).fold(f64::INFINITY, f64::min);
        let size = if size.is_finite() { size } else { 1.0 };
        for v in &b.vars {
            for axis in 0..3 {
                let k = (3 * v + axis + 7 * round) as f64 + 1.0;
                if let Some(c) = x.get_mut(3 * v + axis) {
                    *c += 1e-3 * size * ((k * 0.618_033_988_749_895).fract() - 0.5);
                    moved = true;
                }
            }
        }
    }
    moved
}

/// A drawn 3D arc rounding the corner between two lines via two Tangent constraints.
struct FilletArc<'a> {
    arc: &'a str,
    line_a: &'a str,
    end_a: usize,
    line_b: &'a str,
    end_b: usize,
    radius: f64,
}

/// Drawn 3D arcs tangent to two distinct lines (at `arc_end == 0` and `arc_end == 2`), with
/// their target radius from `Radius` or `Diameter`, propagated across `Equal { arcs: true }`, or the arc's
/// current radius.
fn collect_fillets<'a>(sk: &'a Sketch, cons: &[(&str, &'a WireConstraintKind, Vec<Ref>)]) -> Vec<FilletArc<'a>> {
    let mut radii: HashMap<&'a str, f64> = HashMap::new();
    let mut seeds: Vec<&'a str> = Vec::new();
    let mut eq_adj: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
    let mut tangents: HashMap<&'a str, (Option<(&'a str, usize)>, Option<(&'a str, usize)>)> = HashMap::new();

    for (_, k, refs) in cons {
        match k {
            WireConstraintKind::Radius { arc, value } | WireConstraintKind::Diameter { arc, value } => {
                if !radii.contains_key(arc.as_str()) {
                    seeds.push(arc.as_str());
                }
                let radius = if matches!(k, WireConstraintKind::Diameter { .. }) { *value / 2.0 } else { *value };
                radii.insert(arc.as_str(), radius);
            }
            WireConstraintKind::Equal { a, b, arcs: true } => {
                eq_adj.entry(a.as_str()).or_default().push(b.as_str());
                eq_adj.entry(b.as_str()).or_default().push(a.as_str());
                // A fixed circle gives the radius it has.
                for (curve, points) in [a, b].into_iter().zip(refs.as_chunks::<3>().0) {
                    if let [Ref::At(p), Ref::At(q), Ref::At(r)] = points
                        && !radii.contains_key(curve.as_str())
                    {
                        radii.insert(curve.as_str(), circumradius::<f64>(dual::of(*p), dual::of(*q), dual::of(*r)));
                        seeds.push(curve.as_str());
                    }
                }
            }
            WireConstraintKind::Tangent { line, arc, line_end, arc_end } => {
                let ends = tangents.entry(arc.as_str()).or_insert((None, None));
                if *arc_end == 0 && ends.0.is_none() {
                    ends.0 = Some((line.as_str(), *line_end));
                } else if *arc_end == 2 && ends.1.is_none() {
                    ends.1 = Some((line.as_str(), *line_end));
                }
            }
            _ => {}
        }
    }

    let mut queue: VecDeque<&'a str> = seeds.into();
    while let Some(arc) = queue.pop_front() {
        let Some(&r) = radii.get(arc) else { continue };
        let Some(neighbors) = eq_adj.get(arc) else { continue };
        for &next in neighbors {
            if let Entry::Vacant(slot) = radii.entry(next) {
                slot.insert(r);
                queue.push_back(next);
            }
        }
    }

    let mut out = Vec::new();
    for w in sk.wires.iter().filter(|w| w.link.is_none() && w.arc.is_some() && w.fit.len() == 3) {
        if let Some(&(Some((line_a, end_a)), Some((line_b, end_b)))) = tangents.get(w.id.as_str())
            && line_a != line_b
            && let Some(radius) = radii.get(w.id.as_str()).copied().or_else(|| w.arc.map(|a| a.radius))
        {
            out.push(FilletArc { arc: w.id.as_str(), line_a, end_a, line_b, end_b, radius });
        }
    }
    out
}

/// Drawn 3D points directly referenced by a point-level constraint (excluding curve-level
/// `Tangent`, the arc dimensions, and `Equal { arcs: true }`).
fn collect_point_constrained(cons: &[(&str, &WireConstraintKind, Vec<Ref>)]) -> HashSet<WirePoint> {
    let mut set = HashSet::new();
    for (_, k, _) in cons {
        if !matches!(
            k,
            WireConstraintKind::Tangent { .. }
                | WireConstraintKind::TangentCurve { .. }
                | WireConstraintKind::TangentToPlane { .. }
                | WireConstraintKind::Radius { .. }
                | WireConstraintKind::Diameter { .. }
                | WireConstraintKind::ArcLength { .. }
                | WireConstraintKind::Equal { arcs: true, .. }
        ) {
            set.extend(k.points());
        }
    }
    set
}

/// Re-seed filleted 3D corners from their moved virtual corners and far anchors before LM runs
/// (#27442), writing only free variables belonging to `var_of`. Returns whether `x_seed` changed.
#[allow(clippy::too_many_arguments)]
fn seed_fillets(
    fillets: &[&FilletArc<'_>],
    cons: &[(&str, &WireConstraintKind, Vec<Ref>)],
    slot: &dyn Fn(&WirePoint) -> Option<usize>,
    class: &[usize],
    fixed: &HashMap<usize, Vec3>,
    start: &HashMap<usize, Vec3>,
    var_of: &HashMap<usize, usize>,
    x_seed: &mut [f64],
) -> bool {
    if fillets.is_empty() {
        return false;
    }
    // Every `PointOnLine` virtual corner candidate indexed by line id: `(class, wire_point, position, is_fixed)`.
    type OnLine<'b> = (Option<usize>, &'b WirePoint, Vec3, bool);
    let mut on_lines_by_line: HashMap<&str, Vec<OnLine<'_>>> = HashMap::new();
    for (_, k, pts) in cons {
        if let WireConstraintKind::PointOnLine { p, line } = k {
            match pts.first() {
                Some(Ref::Slot(s)) => {
                    let Some(c) = class.get(*s).copied() else { continue };
                    if let Some(&at) = fixed.get(&c) {
                        on_lines_by_line.entry(line.as_str()).or_default().push((Some(c), p, at, true));
                    } else if let Some(&at) = start.get(&c) {
                        on_lines_by_line.entry(line.as_str()).or_default().push((Some(c), p, at, false));
                    }
                }
                Some(Ref::At(at)) => {
                    on_lines_by_line.entry(line.as_str()).or_default().push((None, p, *at, true));
                }
                None => {}
            }
        }
    }
    let same_corner =
        |(c1, p1): (Option<usize>, &WirePoint), (c2, p2): (Option<usize>, &WirePoint)| -> bool { (c1.is_some() && c1 == c2) || p1 == p2 };
    let mut changed = false;
    for f in fillets {
        let arc_in_group = (0..3)
            .any(|idx| slot(&WirePoint { wire: f.arc.to_string(), index: idx }).and_then(|s| class.get(s)).is_some_and(|c| var_of.contains_key(c)));
        if !arc_in_group {
            continue;
        }
        let Some(on_a_line) = on_lines_by_line.get(f.line_a) else { continue };
        let Some(on_b_line) = on_lines_by_line.get(f.line_b) else { continue };
        // Find the virtual corner shared by `line_a` and `line_b`, preferring a fixed one.
        let corner = on_a_line
            .iter()
            .filter_map(|&(ca, pa, pos_a, fix_a)| {
                on_b_line.iter().find(|&&(cb, pb, _, _)| same_corner((ca, pa), (cb, pb))).map(|&(_, _, _, fix_b)| (ca, pa, pos_a, fix_a || fix_b))
            })
            .max_by_key(|&(_, _, _, is_fix)| is_fix);
        let Some((c_corner, p_corner, corner_pos, _)) = corner else { continue };

        let far_for = |line_id: &str, corner_end: usize| -> Option<Vec3> {
            let opp = WirePoint { wire: line_id.to_string(), index: 1 - corner_end };
            let opp_class = slot(&opp).and_then(|s| class.get(s).copied());
            if let Some(pos) = opp_class.and_then(|c| fixed.get(&c).copied())
                && constraint::values::distinct_points(pos, corner_pos, ACCEPT)
            {
                return Some(pos);
            }
            let candidates = on_lines_by_line.get(line_id).map(Vec::as_slice).unwrap_or(&[]);
            if let Some(pos) = candidates
                .iter()
                .find(|&&(c2, p2, pos2, fix2)| {
                    fix2 && !same_corner((c_corner, p_corner), (c2, p2)) && constraint::values::distinct_points(pos2, corner_pos, ACCEPT)
                })
                .map(|&(_, _, pos2, _)| pos2)
            {
                return Some(pos);
            }
            if let Some(pos) = opp_class.and_then(|c| start.get(&c).copied())
                && constraint::values::distinct_points(pos, corner_pos, ACCEPT)
            {
                return Some(pos);
            }
            candidates
                .iter()
                .find(|&&(c2, p2, pos2, _)| {
                    !same_corner((c_corner, p_corner), (c2, p2)) && constraint::values::distinct_points(pos2, corner_pos, ACCEPT)
                })
                .map(|&(_, _, pos2, _)| pos2)
        };

        let (Some(far_a), Some(far_b)) = (far_for(f.line_a, f.end_a), far_for(f.line_b, f.end_b)) else {
            continue;
        };
        let Ok(([on_a, middle, on_b], _)) = constraint::values::corner_round_fit(corner_pos, far_a, far_b, f.radius) else {
            continue;
        };
        let mut write_var = |wire: &str, index: usize, pos: Vec3| {
            let Some(s) = slot(&WirePoint { wire: wire.to_string(), index }) else { return };
            let Some(c) = class.get(s).copied() else { return };
            let Some(&v) = var_of.get(&c) else { return };
            if let Some(dst) = x_seed.get_mut(3 * v..3 * v + 3) {
                let target = xyz(pos);
                if dst != target {
                    dst.copy_from_slice(&target);
                    changed = true;
                }
            }
        };
        write_var(f.line_a, f.end_a, on_a);
        write_var(f.arc, 0, on_a);
        write_var(f.arc, 1, middle);
        write_var(f.arc, 2, on_b);
        write_var(f.line_b, f.end_b, on_b);
    }
    changed
}

/// A point's coordinates.
fn xyz(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// A group's constraints as equations of its unknowns, for [`isolated::isolated`].
struct Equations<'s, 'a>(&'s [Block<'a>]);

impl isolated::Blocks for Equations<'_, '_> {
    fn columns(&self, block: usize) -> Vec<usize> {
        self.0.get(block).iter().flat_map(|b| &b.vars).flat_map(|v| [3 * v, 3 * v + 1, 3 * v + 2]).collect()
    }

    fn residuals(&mut self, x: &[f64], blocks: &[usize]) -> Vec<Vec<f64>> {
        blocks
            .iter()
            .map(|b| {
                let mut out = Vec::new();
                if let Some(b) = self.0.get(*b) {
                    b.residuals(x, &mut out);
                }
                out
            })
            .collect()
    }
}

/// Below this a pivot of a group's Jacobian is zero, and its row takes no freedom.
const RANK_TOL: f64 = 1e-8;

/// The rank of a solved group's constraints, the freedoms they take, its work added to `work`;
/// `None` when the solve's work runs out. A constraint at a turning point takes the freedom it
/// turns in, though its derivative there does not say so: a point 12 mm along X and 16 mm along Y
/// from another is at its shortest distance, 20 mm, only level with it ([`isolated`]).
fn group_rank(blocks: &[Block], n: usize, rows: usize, x: &[f64], work: &mut f64) -> Option<usize> {
    if *work > WORK_BUDGET {
        return None;
    }
    let mut j = Mat::zeros(rows, n);
    let (mut residuals, mut owner) = (Vec::with_capacity(rows), Vec::with_capacity(rows));
    let mut row = 0;
    for (k, b) in blocks.iter().enumerate() {
        for r in b.jacobian(x) {
            for (i, v) in b.vars.iter().enumerate() {
                for axis in 0..3 {
                    j.set(row, 3 * v + axis, r.d.get(3 * i + axis).copied().unwrap_or(0.0));
                }
            }
            residuals.push(r.v);
            owner.push(k);
            row += 1;
        }
    }
    let rank = linalg::rank_counted(&j, RANK_TOL, work, WORK_BUDGET)?;
    // Only a row that takes no freedom to first order can take one to second order.
    if rank >= n || rows <= rank || n > isolated::MAX_UNKNOWNS {
        return Some(rank);
    }
    // The null space and the rows' combinations, each about a reduction of the whole matrix.
    *work += 2.0 * (rows * n * n) as f64;
    if *work > WORK_BUDGET {
        return None;
    }
    let open = Reduced::of(&j, RANK_TOL).null_basis();
    if open.len() != n - rank {
        return Some(rank);
    }
    let solution = isolated::Solution { x, jacobian: &j.data, residuals: &residuals, owner: &owner, accept: ACCEPT };
    Some(rank + isolated::isolated(&solution, &open, &mut Equations(blocks)).rank)
}

#[cfg(test)]
#[path = "wire_solve_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "wire_point_fixed_tests.rs"]
mod point_fixed_tests;

/// Temporary constraints holding a moved selection's shape during its solve (each point with
/// its target in `moves`). A translation pins every point's offset from the first along X, Y
/// and Z, so only a translation is left; a turn holds every point's distance from up to four
/// spread-out anchors (the first, the farthest from it, the farthest from their line and the
/// farthest from their plane), which fixes the shape and leaves its position and turn free.
fn rigid_selection(moves: &[(String, usize, Vec3)], translation: bool) -> Vec<WireConstraint> {
    let points: Vec<(WirePoint, Vec3)> =
        moves.iter().map(|(wire, index, target)| (WirePoint { wire: wire.clone(), index: *index }, *target)).collect();
    let Some((first, origin)) = points.first().cloned() else { return Vec::new() };
    let size = points.iter().map(|(_, t)| t.x.abs().max(t.y.abs()).max(t.z.abs())).fold(1.0, f64::max);
    // Along X, Y and Z: `b` held at its offset from `a`.
    fn offsets(a: &WirePoint, from: Vec3, b: &WirePoint, to: Vec3, add: &mut dyn FnMut(WireConstraintKind)) {
        let d = to - from;
        for (axis, value) in [(Axis::X, d.x), (Axis::Y, d.y), (Axis::Z, d.z)] {
            add(WireConstraintKind::AxisDistance { a: a.clone(), b: b.clone(), axis, reversed: false, value });
        }
    }
    let mut out = Vec::new();
    let mut add = |kind: WireConstraintKind| {
        let id = format!("\u{0}rigid{}", out.len());
        out.push(WireConstraint { id, kind, param: None, driven: false, driven_param: None });
    };
    if translation {
        for (p, at) in points.iter().skip(1) {
            offsets(&first, origin, p, *at, &mut add);
        }
        return out;
    }
    let spread: Vec<[f64; 3]> = points.iter().map(|(_, t)| [t.x, t.y, t.z]).collect();
    let anchors: Vec<usize> = constraint::rigid_anchors(&spread, size * 1e-9);
    for (i, (p, at)) in points.iter().enumerate() {
        // An anchor is held only to the anchors before it, so no pair is held twice.
        let own = anchors.iter().position(|&k| k == i);
        for (j, &k) in anchors.iter().enumerate() {
            if own.is_some_and(|o| j >= o) {
                continue;
            }
            let Some((a, a_at)) = points.get(k) else { continue };
            let d = at.dist(*a_at);
            if d > size * 1e-9 {
                add(WireConstraintKind::Distance { a: a.clone(), b: p.clone(), value: d });
            } else {
                offsets(a, *a_at, p, *at, &mut add);
            }
        }
    }
    out
}
