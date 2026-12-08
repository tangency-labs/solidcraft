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

use std::collections::HashMap;

use cad_values::{Seg2, Vec2};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{
    Plane, Vec3,
    brep::{Curve, Frame},
};

use crate::linalg::{self, Mat};
use crate::model::{CEILING_CONSTRAINTS, Result, Sketch, SketchError, in_range3};
use crate::sparse::{Normal, Pattern, Slots};
use crate::union_find::{find, union};
use crate::wire::{Wire, arc_from_3_points, arc_polyline};

#[path = "wire_dual.rs"]
mod dual;
use cad_geom::constraint::values::{arc_circle_points, circle_points, plane_normal, plane_point};
use cad_geom::constraint::{self, circumcenter, circumradius, size, unit, weight};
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

/// A plane of the model a 3D constraint is held to (#10616): an origin or construction plane by
/// name (`LinkSource::Plane`), or a planar face of a body (`LinkSource::Face`, kept by its face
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
    /// The radius of a drawn 3D arc.
    Radius { arc: String, value: f64 },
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
            WireConstraintKind::Coincident { a, b } => vec![a.clone(), b.clone()],
            WireConstraintKind::PointOnLine { p, line } => {
                let mut v = vec![p.clone()];
                v.extend(ends(line));
                v
            }
            WireConstraintKind::Fix { p, .. } => vec![p.clone()],
            WireConstraintKind::AlongAxis { line, .. } => ends(line).to_vec(),
            WireConstraintKind::Distance { a, b, .. } | WireConstraintKind::AxisDistance { a, b, .. } => vec![a.clone(), b.clone()],
            WireConstraintKind::Angle { a, b, .. } => ends(a).into_iter().chain(ends(b)).collect(),
            WireConstraintKind::Radius { arc, .. } => (0..3).map(|index| WirePoint { wire: arc.clone(), index }).collect(),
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
            WireConstraintKind::ParallelToPlane { line, .. } | WireConstraintKind::PlaneAngle { line, .. } => ends(line).to_vec(),
            WireConstraintKind::OnPlane { p, .. } | WireConstraintKind::PlaneDistance { p, .. } => vec![p.clone()],
            // The curve's points are its own (see `Sketch::operands`).
            WireConstraintKind::PointOnCurve { p, .. } => vec![p.clone()],
        }
    }

    /// The wires it names.
    pub fn wires(&self) -> Vec<&str> {
        match self {
            WireConstraintKind::Coincident { a, b } => vec![&a.wire, &b.wire],
            WireConstraintKind::PointOnLine { p, line } => vec![&p.wire, line],
            WireConstraintKind::Fix { p, .. } => vec![&p.wire],
            WireConstraintKind::AlongAxis { line, .. } => vec![line],
            WireConstraintKind::Distance { a, b, .. } | WireConstraintKind::AxisDistance { a, b, .. } => vec![&a.wire, &b.wire],
            WireConstraintKind::Angle { a, b, .. } => vec![a, b],
            WireConstraintKind::Radius { arc, .. } => vec![arc],
            WireConstraintKind::Parallel { a, b }
            | WireConstraintKind::Perpendicular { a, b }
            | WireConstraintKind::Collinear { a, b }
            | WireConstraintKind::Equal { a, b, .. } => vec![a, b],
            WireConstraintKind::Tangent { line, arc, .. } => vec![line, arc],
            WireConstraintKind::ParallelToPlane { line, .. } | WireConstraintKind::PlaneAngle { line, .. } => vec![line],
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

    /// Display name matching planar `ConstraintKind::name` where shared, plus 3D-specific kinds.
    pub fn name(&self) -> &'static str {
        match self {
            WireConstraintKind::Coincident { .. } => "Coincident",
            WireConstraintKind::PointOnLine { .. } => "Coincident",
            WireConstraintKind::PointOnCurve { .. } => "Coincident",
            WireConstraintKind::Fix { .. } => "Fix",
            WireConstraintKind::AlongAxis { axis: Axis::X, .. } => "Along X",
            WireConstraintKind::AlongAxis { axis: Axis::Y, .. } => "Along Y",
            WireConstraintKind::AlongAxis { axis: Axis::Z, .. } => "Along Z",
            WireConstraintKind::Distance { .. } => "Distance",
            WireConstraintKind::AxisDistance { axis: Axis::X, .. } => "Distance X",
            WireConstraintKind::AxisDistance { axis: Axis::Y, .. } => "Distance Y",
            WireConstraintKind::AxisDistance { axis: Axis::Z, .. } => "Distance Z",
            WireConstraintKind::Angle { .. } => "Angle",
            WireConstraintKind::Radius { .. } => "Radius",
            WireConstraintKind::Parallel { .. } => "Parallel",
            WireConstraintKind::ParallelToPlane { .. } => "Parallel",
            WireConstraintKind::Perpendicular { .. } => "Perpendicular",
            WireConstraintKind::Collinear { .. } => "Collinear",
            WireConstraintKind::Equal { .. } => "Equal",
            WireConstraintKind::Tangent { .. } => "Tangent",
            WireConstraintKind::OnPlane { .. } => "On Plane",
            WireConstraintKind::PlaneDistance { .. } => "Plane Distance",
            WireConstraintKind::PlaneAngle { .. } => "Plane Angle",
        }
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
            | WireConstraintKind::Radius { value, .. }
            | WireConstraintKind::PlaneDistance { value, .. }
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
            | WireConstraintKind::Radius { value, .. }
            | WireConstraintKind::PlaneDistance { value, .. }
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
                // Their direction rows, weighed into mm, would let a turned line step far.
                | WireConstraintKind::Collinear { .. }
                | WireConstraintKind::Tangent { .. }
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
            WireConstraintKind::AxisDistance { axis, reversed, .. } => {
                let d = constraint::plane_distance::<f64>(dual::of(p(1)), dual::of(p(0)), dual::of(axis.unit()));
                if *reversed { -d } else { d }
            }
            WireConstraintKind::Angle { a_reversed, b_reversed, .. } => {
                let (u, v) = (directed(p(0), p(1), *a_reversed), directed(p(2), p(3), *b_reversed));
                u.cross(v).len().atan2(u.dot(v))
            }
            WireConstraintKind::Radius { .. } => {
                let (a, b, c) = (p(0), p(1), p(2));
                let twice_area = (b - a).cross(c - a).len();
                if twice_area <= 1e-12 * (a.dist(b) * c.dist(a)).max(1e-300) {
                    return None;
                }
                a.dist(b) * b.dist(c) * c.dist(a) / (2.0 * twice_area)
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
            WireConstraintKind::AxisDistance { axis, reversed, value, .. } => {
                let d = constraint::plane_distance(p(1), p(0), dual::of(axis.unit()));
                out.push(if *reversed { -d } else { d } - T::num(*value));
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
            (PointOnLine { p, line }, PointOnLine { p: q, line: m }) => p == q && line == m,
            (Fix { p, .. }, Fix { p: q, .. }) => p == q,
            (AlongAxis { line, axis }, AlongAxis { line: m, axis: b }) => line == m && axis == b,
            (Parallel { a, b }, Parallel { a: c, b: d })
            | (Perpendicular { a, b }, Perpendicular { a: c, b: d })
            | (Collinear { a, b }, Collinear { a: c, b: d })
            | (Equal { a, b, .. }, Equal { a: c, b: d, .. }) => (a == c && b == d) || (a == d && b == c),
            (Tangent { line, arc, .. }, Tangent { line: m, arc: r, .. }) => line == m && arc == r,
            (ParallelToPlane { line, plane }, ParallelToPlane { line: m, plane: q }) => line == m && plane.same_target(q),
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
            (Radius { arc, .. }, Radius { arc: other, .. }) => arc == other,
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

/// One constraint of a group, its points as unknowns or constants.
struct Block<'a> {
    id: &'a str,
    kind: &'a WireConstraintKind,
    pts: Vec<Pt>,
    /// The distinct unknowns it reads, in the order its derivatives are seeded.
    vars: Vec<usize>,
}

impl Block<'_> {
    fn new<'a>(id: &'a str, kind: &'a WireConstraintKind, pts: Vec<Pt>) -> Block<'a> {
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
    /// arc's middle point), `<wire>.<n>` (fit point n), or a 3D point's own id.
    pub fn wire_point(&self, r: &str) -> Option<WirePoint> {
        if let Some(w) = self.drawn_wire(r).filter(|w| w.fit.len() == 1) {
            return Some(WirePoint { wire: w.id.clone(), index: 0 });
        }
        let (id, role) = r.rsplit_once('.')?;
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

    /// Resolve a UI `Sel::SketchPoint` or canonical wire-point reference to a drawn [`WirePoint`]
    /// and its canonical command ref (`"<wire>.<index>"` or `"<wire>"` for a 1-point wire).
    /// Accepts `"{sketch}:{wire}:{index}"` only when `active_sketch` matches (or is `None`),
    /// after ruling out any planar point whose own custom id matches `r`.
    pub fn resolve_wire_point_ref(&self, active_sketch: Option<u64>, r: &str) -> Option<(WirePoint, String)> {
        if self.point_index(r).is_some() {
            return None;
        }
        if let Some(p) = self.wire_point(r) {
            return Some((p, r.to_string()));
        }
        let local = strip_sketch_wire_prefix(active_sketch, r)?;
        let (wire, idx) = local.rsplit_once(':')?;
        let dot_ref = format!("{wire}.{idx}");
        let p = self.wire_point(&dot_ref)?;
        let canonical = if self.drawn_wire(&p.wire).is_some_and(|w| w.fit.len() == 1) { p.wire.clone() } else { format!("{}.{}", p.wire, p.index) };
        Some((p, canonical))
    }

    /// Resolve a 3D point operand from either canonical wire notation (`"<wire>.<idx>"`, `"<wire>.start"`,
    /// `"<wire>.end"`, `"<wire>"`) or viewport selection encoding (`"{sketch}:{wire}:{idx}"`),
    /// including 1-point included wires whose `"fit"` list is empty. Returns `None` for planar 2D points.
    pub fn wire_point_operand_ref(&self, active_sketch: Option<u64>, r: &str) -> Option<String> {
        if self.point_index(r).is_some() {
            return None;
        }
        if let Some((_, canonical)) = self.resolve_wire_point_ref(active_sketch, r) {
            return Some(canonical);
        }
        if self.linked_wire(r).is_some_and(|w| w.pts.len() == 1) {
            return Some(r.to_string());
        }
        if let Some((id, role)) = r.rsplit_once('.')
            && self.linked_wire(id).is_some()
            && matches!(role, "start" | "end")
        {
            return Some(r.to_string());
        }
        let local = strip_sketch_wire_prefix(active_sketch, r)?;
        let (wire, idx) = local.rsplit_once(':')?;
        (idx == "0" && self.linked_wire(wire).is_some_and(|w| w.pts.len() == 1)).then(|| wire.to_string())
    }

    /// Resolve a `WirePoint` naming either a 2D point id or an endpoint (`0 | 1`) of a 2D line.
    fn planar_point_index(&self, p: &WirePoint) -> Option<usize> {
        if p.index == 0
            && let Some(pi) = self.point_index(&p.wire)
        {
            return Some(pi);
        }
        if p.index <= 1
            && let Some(ci) = self.curve_index(&p.wire)
            && let Some(crate::model::CurveKind::Line { a, b }) = self.curves.get(ci).map(|c| &c.kind)
        {
            return Some(if p.index == 0 { *a } else { *b });
        }
        None
    }

    /// Where any 3D point operand (`"w1.0"`, `"w1"`, linked `"w2.start"`, or planar point id) is in world space.
    pub fn wire_operand_world_at(&self, p: &WirePoint, plane: &Plane) -> Option<Vec3> {
        if let Some(at) = self.operand(&Ids::of(self), p).map(|op| match op {
            Op::Moving(v) | Op::Fixed(v) => v,
        }) {
            return Some(at);
        }
        if let Some(pos2) = self.planar_point_index(p).and_then(|i| self.point(i)) {
            return Some(plane.to_world(pos2));
        }
        self.wire_point_at(p)
    }

    /// World midpoint and unit direction of a 3D curve (`Wire`), linked 3D curve, or 2D sketch curve.
    /// Measures exact arc length and samples the midpoint + unit tangent via `solidcraft_kernel::curves`.
    pub fn wire_curve_mid_world_at(&self, id: &str, plane: &Plane) -> Option<(Vec3, Option<Vec3>)> {
        if let Some(wi) = self.wire_index(id)
            && let Some(w) = self.wires.get(wi)
        {
            if let Some(res) = pieces_mid_and_tangent(&wire_record_pieces(w)) {
                return Some(res);
            }
            // Fallback for traced intersection wires (`Curve::SurfaceIntersection`) or degenerate single points.
            let pts = if w.pts.len() >= 2 { &w.pts } else { &w.fit };
            if pts.len() >= 2
                && let Some(poly) = polyline_record(pts)
                && let Some(res) = pieces_mid_and_tangent(&[poly])
            {
                return Some(res);
            }
            return pts.first().map(|p| (*p, None));
        }
        let ci = self.curve_index(id)?;
        let (pieces, fallback_pt) = self.planar_record_pieces(ci);
        if let Some((mid, dir)) = pieces_mid_and_tangent(&pieces) {
            let world_mid = plane.to_world(Vec2::new(mid.x, mid.y));
            let mut world_dir = dir.and_then(|d| plane.dir_to_world(Vec2::new(d.x, d.y)).unit().map(Vec3::from));
            if self.curves.get(ci).is_some_and(|c| c.reversed) {
                world_dir = world_dir.map(|d| -d);
            }
            return Some((world_mid, world_dir));
        }
        fallback_pt.map(|p| (plane.to_world(p), None))
    }

    /// World position of the corner shared by perpendicular line operands `a` and `b` according to
    /// the sketch's own coincidence (shared 2D vertex, 2D `Coincident` constraint, or 3D
    /// `Coincident` constraint), or `None` when they do not share a coincident corner.
    pub fn wire_perpendicular_corner_world_at(&self, a: &str, b: &str, plane: &Plane) -> Option<Vec3> {
        #[derive(Clone, PartialEq, Eq, Hash)]
        enum CornerNode {
            Planar(usize),
            Wire(String, usize),
        }

        let canon = |p: &WirePoint| -> CornerNode {
            self.planar_point_index(p).map_or_else(|| CornerNode::Wire(p.wire.clone(), p.index), CornerNode::Planar)
        };

        let mut ids: HashMap<CornerNode, usize> = HashMap::new();
        let mut parent: Vec<usize> = Vec::new();
        let join = |ids: &mut HashMap<CornerNode, usize>, parent: &mut Vec<usize>, u: CornerNode, v: CornerNode| {
            let mut slot = |n: CornerNode| {
                *ids.entry(n).or_insert_with(|| {
                    let id = parent.len();
                    parent.push(id);
                    id
                })
            };
            let (iu, iv) = (slot(u), slot(v));
            union(parent, iu, iv);
        };

        for c in &self.constraints {
            if let crate::model::ConstraintKind::Coincident { p, q } = &c.kind {
                join(&mut ids, &mut parent, CornerNode::Planar(*p), CornerNode::Planar(*q));
            }
        }
        for wc in &self.wire_constraints {
            if let WireConstraintKind::Coincident { a: p, b: q } = &wc.kind {
                join(&mut ids, &mut parent, canon(p), canon(q));
            }
        }

        for ia in 0..=1 {
            let pa = WirePoint { wire: a.to_string(), index: ia };
            let na = canon(&pa);
            for ib in 0..=1 {
                let nb = canon(&WirePoint { wire: b.to_string(), index: ib });
                let joined =
                    na == nb || (ids.get(&na).copied().zip(ids.get(&nb).copied())).is_some_and(|(u, v)| find(&mut parent, u) == find(&mut parent, v));
                if joined {
                    return self.wire_operand_world_at(&pa, plane);
                }
            }
        }
        None
    }

    /// Parametric record curves (`Curve` + optional interval) for 2D curve `ci` in local sketch XY
    /// coordinates, along with a fallback start point for degenerate zero-length geometry.
    fn planar_record_pieces(&self, ci: usize) -> (Vec<(Curve, Option<[f64; 2]>)>, Option<Vec2>) {
        let Some(cu) = self.curves.get(ci) else {
            return (Vec::new(), None);
        };
        let fallback = cu.kind.point_ids().into_iter().next().and_then(|pi| self.point(pi));
        let pieces = match &cu.kind {
            crate::model::CurveKind::Circle { c, r } => self
                .point(*c)
                .filter(|_| r.is_finite() && *r > 1e-12)
                .map(|c| {
                    let frame = Frame { origin: [c.x, c.y, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
                    vec![(Curve::Circle { frame, radius: *r }, None)]
                })
                .unwrap_or_default(),
            crate::model::CurveKind::Ellipse { c, m, r } => self
                .point(*c)
                .zip(self.point(*m))
                .and_then(|(c, m)| {
                    let u = m - c;
                    let rx = u.len();
                    if rx > 1e-12
                        && *r > 1e-12
                        && let Some(ux) = u.unit_above(cad_geom::vec_geom::EPS)
                    {
                        let uy = ux.perp();
                        let frame = Frame { origin: [c.x, c.y, 0.0], x_axis: [ux.x, ux.y, 0.0], y_axis: [uy.x, uy.y, 0.0] };
                        Some(vec![(Curve::Ellipse { frame, radii: [rx, *r] }, None)])
                    } else {
                        None
                    }
                })
                .unwrap_or_default(),
            crate::model::CurveKind::Spline { pts, control, degree, periodic, nurbs, .. } => {
                let mut p: Vec<Vec2> = pts.iter().filter_map(|i| self.point(*i)).collect();
                if *periodic
                    && !*control
                    && let Some(first) = p.first().copied()
                    && let Some(last) = p.last_mut()
                {
                    *last = first;
                }
                if let Some(record) = nurbs.as_ref().and_then(|n| n.rational_record(&p, *degree)) {
                    vec![(record, None)]
                } else if let Some(segs) = self.exact_segs(ci) {
                    segs.iter().filter_map(seg2_to_record_curve).collect()
                } else if *control {
                    let p3: Vec<Vec3> = p.iter().map(|q| Vec3::new(q.x, q.y, 0.0)).collect();
                    crate::wire::control_curve(&p3, *degree).map(|wc| vec![(wc.curve, Some(wc.interval))]).unwrap_or_default()
                } else {
                    let poly3: Vec<Vec3> = self.polyline(ci).into_iter().map(|q| Vec3::new(q.x, q.y, 0.0)).collect();
                    polyline_record(&poly3).into_iter().collect()
                }
            }
            _ => {
                if let Some(seg) = self.line_or_arc_seg(ci) {
                    seg2_to_record_curve(&seg).into_iter().collect()
                } else if let Some(segs) = self.exact_segs(ci) {
                    segs.iter().filter_map(seg2_to_record_curve).collect()
                } else {
                    Vec::new()
                }
            }
        };
        (pieces, fallback)
    }

    /// A point a 3D constraint may be held to (#10616), by reference: a drawn 3D point
    /// ([`Sketch::wire_point`]), the start or end of a 3D curve included from the model
    /// (`<curve>.start`, `.end`, or an included point's own id), or a 2D point of the sketch.
    pub fn point_operand(&self, r: &str) -> Option<WirePoint> {
        if let Some(p) = self.wire_point(r) {
            return Some(p);
        }
        if self.linked_wire(r).is_some_and(|w| w.pts.len() == 1) || self.point_index(r).is_some() {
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

    /// Whether `id` can stand for a line in a 3D constraint: a drawn 3D line, a straight 3D curve
    /// included from the model, or a 2D line of the sketch.
    pub fn is_line_operand(&self, id: &str) -> bool {
        self.is_drawn_line(id) || matches!(self.curve_operand(&Ids::of(self), id), Some(points) if points.len() == 2) && !self.is_drawn_arc(id)
    }

    /// Whether `id` names a curve a 3D point can be held on ([`WireConstraintKind::PointOnCurve`]).
    pub fn is_curve_operand(&self, id: &str) -> bool {
        self.curve_operand(&Ids::of(self), id).is_some()
    }

    /// Whether `id` is a drawn 3D arc.
    pub fn is_drawn_arc(&self, id: &str) -> bool {
        self.drawn_wire(id).is_some_and(|w| w.arc.is_some())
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
        let mut ops: Vec<Op> = k.points().iter().map(|p| self.operand(ids, p)).collect::<Option<_>>()?;
        if let WireConstraintKind::PointOnCurve { curve, .. } = k {
            ops.extend(self.curve_operand(ids, curve)?);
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
        self.wire_constraints.push(WireConstraint { id: id.clone(), kind, param, driven, driven_param: None });
        Ok(id)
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

    /// A Tangent between a drawn 3D line and a drawn 3D arc that meet at an end (the ends that
    /// are at the same place, or joined), or `None` when they do not meet.
    pub fn tangent_kind(&self, line: &str, arc: &str) -> Option<WireConstraintKind> {
        let l = self.drawn_wire(line).filter(|w| w.fit.len() == 2 && w.arc.is_none())?;
        let a = self.drawn_wire(arc).filter(|w| w.arc.is_some())?;
        let joined = |p: WirePoint, q: WirePoint| {
            self.wire_constraints
                .iter()
                .any(|c| matches!(&c.kind, WireConstraintKind::Coincident { a, b } if (*a == p && *b == q) || (*a == q && *b == p)))
        };
        for line_end in [0usize, 1] {
            for arc_end in [0usize, 2] {
                let meet = matches!((l.fit.get(line_end), a.fit.get(arc_end)), (Some(p), Some(q)) if p.dist(*q) < MEET)
                    || joined(WirePoint { wire: line.to_string(), index: line_end }, WirePoint { wire: arc.to_string(), index: arc_end });
                if meet {
                    return Some(WireConstraintKind::Tangent { line: line.to_string(), arc: arc.to_string(), line_end, arc_end });
                }
            }
        }
        None
    }

    /// An Equal between two drawn 3D lines or two drawn 3D arcs.
    pub fn equal_kind(&self, a: &str, b: &str) -> Option<WireConstraintKind> {
        if self.is_drawn_line(a) && self.is_drawn_line(b) {
            return Some(WireConstraintKind::Equal { a: a.to_string(), b: b.to_string(), arcs: false });
        }
        let arc = |id: &str| self.drawn_wire(id).is_some_and(|w| w.arc.is_some());
        (arc(a) && arc(b)).then(|| WireConstraintKind::Equal { a: a.to_string(), b: b.to_string(), arcs: true })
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

    /// [`Sketch::solve_wires_with`], counting the freedoms left.
    pub fn solve_wires(&mut self, hold: Option<&WirePoint>) -> WireReport {
        self.solve_wires_with(hold, true)
    }

    /// Solve the 3D constraints, moving drawn fit points. With `hold`, that point is kept at
    /// its position when the constraints allow (a drag); otherwise it moves like any other.
    /// With `count`, the freedoms left are counted (a rank pass the frames of a drag skip).
    /// Planar geometry is never touched. A failed solve leaves every point where it was.
    pub fn solve_wires_with(&mut self, hold: Option<&WirePoint>, count: bool) -> WireReport {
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
        // Each group's classes and constraints, for a curve that fails to rebuild below.
        let mut group_of: HashMap<usize, usize> = HashMap::new();
        let mut group_cons: Vec<Vec<String>> = Vec::new();
        let mut group_reads: Vec<Vec<usize>> = Vec::new();
        // The solved groups, counted once every group is solved: the count must not use up
        // the work a later group needs to solve.
        let mut to_count = Vec::new();
        for members in groups.values() {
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
                blocks.push(Block::new(id, k, pts));
            }
            let n = vars.len().saturating_mul(3);
            let rows: usize = blocks.iter().map(|b| b.kind.rows(b.pts.len())).sum();
            for c in &vars {
                group_of.insert(*c, group_cons.len());
            }
            group_cons.push(blocks.iter().map(|b| b.id.to_string()).collect());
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
                rep.failing.extend(blocks.iter().map(|b| b.id.to_string()));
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
                    rep.failing.extend(blocks.iter().filter(|b| !b.holds(&x)).map(|b| b.id.to_string()));
                    failed.extend(vars.iter().copied());
                }
                Lm::Diverged => {
                    rep.ok = false;
                    rep.failing.extend(blocks.iter().map(|b| b.id.to_string()));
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
                    None => w.samples_of(&fit).ok().map(|pts| (None, pts)),
                };
                match built {
                    Some((arc, pts)) => rebuilt.push((wi, fit, arc, pts)),
                    None => {
                        broken = Some((*s, *n));
                        break;
                    }
                }
            }
            let Some((s, n)) = broken else {
                for (wi, fit, arc, pts) in rebuilt {
                    if let Some(w) = self.wires.get_mut(wi) {
                        w.fit = fit;
                        w.arc = arc;
                        w.pts = pts;
                    }
                }
                self.measure_driven();
                return rep;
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
        let mut refs: Vec<Ref> = k
            .points()
            .iter()
            .map(|p| match self.operand(ids, p)? {
                Op::Moving(_) => slot(p).map(Ref::Slot),
                Op::Fixed(at) => Some(Ref::At(at)),
            })
            .collect::<Option<_>>()?;
        if let WireConstraintKind::PointOnCurve { curve, .. } = k {
            match self.curve_operand(ids, curve)? {
                // A drawn curve's own fit points move with it.
                ops if ids.drawn(curve).is_some() => {
                    for index in 0..ops.len() {
                        refs.push(Ref::Slot(slot(&WirePoint { wire: curve.clone(), index })?));
                    }
                }
                ops => refs.extend(ops.iter().map(|o| Ref::At(o.at()))),
            }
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
    for p in k.points() {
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
    let moving =
        k.points().iter().any(|p| drawn(&p.wire).is_some()) || matches!(k, WireConstraintKind::PointOnCurve { curve, .. } if drawn(curve).is_some());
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
        WireConstraintKind::PointOnLine { line: l, .. } | WireConstraintKind::AlongAxis { line: l, .. } if !line(l) => {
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
        // A line's or an arc's own ends together would squeeze it away; a spline may close.
        WireConstraintKind::Coincident { a, b } if a.wire == b.wire && drawn(&a.wire).is_some_and(|w| w.fit.len() <= 3) => {
            return bad(format!("`{}` cannot be joined to itself", a.wire));
        }
        WireConstraintKind::PointOnLine { p, line } if p.wire == *line => return bad("a line's own end is already on it".into()),
        WireConstraintKind::Fix { at, .. } if !in_range3(*at) => return bad("3D point out of range".into()),
        WireConstraintKind::Distance { a, b, .. } | WireConstraintKind::AxisDistance { a, b, .. } if a == b => {
            return bad("a distance needs two different points".into());
        }
        WireConstraintKind::Angle { a, b, .. } if a == b || !line(a) || !line(b) => {
            return bad("an angle needs two different drawn 3D lines".into());
        }
        WireConstraintKind::Radius { arc, .. } if !drawn(arc).is_some_and(|w| w.arc.is_some()) => {
            return bad(format!("`{arc}` is not a drawn 3D arc"));
        }
        WireConstraintKind::Parallel { a, b } | WireConstraintKind::Perpendicular { a, b } | WireConstraintKind::Collinear { a, b }
            if a == b || !line(a) || !line(b) =>
        {
            return bad("this needs two different drawn 3D lines".into());
        }
        WireConstraintKind::Equal { a, b, arcs } => {
            let arc = |id: &str| drawn(id).is_some_and(|w| w.arc.is_some());
            if a == b || !if *arcs { arc(a) && arc(b) } else { line(a) && line(b) } {
                return bad("Equal needs two different drawn 3D lines, or two different drawn 3D arcs".into());
            }
        }
        WireConstraintKind::Tangent { line: l, arc, line_end, arc_end }
            if !line(l) || !drawn(arc).is_some_and(|w| w.arc.is_some()) || *line_end > 1 || !matches!(arc_end, 0 | 2) =>
        {
            return bad("Tangent needs a drawn 3D line and a drawn 3D arc that meet at an end".into());
        }
        WireConstraintKind::ParallelToPlane { line: l, .. } | WireConstraintKind::PlaneAngle { line: l, .. } if !line(l) => {
            return bad(format!("`{l}` is not a drawn 3D line"));
        }
        _ => {}
    }
    match k.value() {
        Some(v) if driven && !v.is_finite() => return bad("a 3D dimension's value must be a number".into()),
        Some(v) if !driven => {
            let ok = match k {
                WireConstraintKind::Angle { .. } => (0.0..=std::f64::consts::PI).contains(&v),
                WireConstraintKind::PlaneAngle { .. } => (0.0..=std::f64::consts::FRAC_PI_2).contains(&v),
                WireConstraintKind::Radius { .. } => v > 1e-9 && v <= MAX_WIRE_LENGTH,
                WireConstraintKind::AxisDistance { .. } | WireConstraintKind::PlaneDistance { .. } => v.abs() <= MAX_WIRE_LENGTH,
                _ => (MIN_WIRE_DISTANCE..=MAX_WIRE_LENGTH).contains(&v),
            };
            if !ok {
                return bad(match k {
                    WireConstraintKind::Angle { .. } => "a 3D angle must be between 0 and 180 degrees".to_string(),
                    WireConstraintKind::PlaneAngle { .. } => "an angle to a plane must be between 0 and 90 degrees".to_string(),
                    WireConstraintKind::PlaneDistance { .. } => format!("a distance from a plane must be at most {MAX_WIRE_LENGTH} mm either way"),
                    WireConstraintKind::Radius { .. } => format!("a 3D radius must be above 0 and at most {MAX_WIRE_LENGTH} mm"),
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
        && !matches!(m.source, crate::LinkSource::Plane { .. } | crate::LinkSource::Face { .. })
    {
        return bad("a 3D constraint is held to an origin or construction plane or a planar model face".into());
    }
    Ok(())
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
    let mut costs = vec![cost(&r)];
    let mut lambda = 1e-3;
    let mut nudges = 0;
    for _ in 0..MAX_ITERS {
        if r.iter().all(|v| v.abs() < TOL) {
            break;
        }
        if let Some(was) = costs.len().checked_sub(STALL_ITERS + 1).and_then(|i| costs.get(i)) {
            let now = costs.last().copied().unwrap_or(0.0);
            if was - now <= STALL_DECREASE * was && r.iter().any(|v| v.abs() > STALL_RESIDUAL) {
                break;
            }
        }
        // (JᵀJ + λI) dx = −Jᵀr, built constraint by constraint over the unknowns each reads.
        g.fill(0.0);
        let top = match &mut system {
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
            let step = match &mut system {
                NormalSystem::Sparse(sys) => sys.solve(damp, &g, work),
                NormalSystem::Dense(a) => {
                    let mut damped = a.clone();
                    for c in 0..n {
                        damped.add(c, c, damp);
                    }
                    linalg::solve_counted(damped, g.clone(), work)
                }
            };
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
                continue;
            }
            break;
        }
    }
    if x.iter().all(|v| v.is_finite()) { Lm::Done(x) } else { Lm::Diverged }
}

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

/// A point's coordinates.
fn xyz(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// The rank of a solved group's constraints, the freedoms they take, its work added to `work`;
/// `None` when the solve's work runs out.
fn group_rank(blocks: &[Block], n: usize, rows: usize, x: &[f64], work: &mut f64) -> Option<usize> {
    if *work > WORK_BUDGET {
        return None;
    }
    let mut j = Mat::zeros(rows, n);
    let mut row = 0;
    for b in blocks {
        for r in b.jacobian(x) {
            for (i, v) in b.vars.iter().enumerate() {
                for axis in 0..3 {
                    j.set(row, 3 * v + axis, r.d.get(3 * i + axis).copied().unwrap_or(0.0));
                }
            }
            row += 1;
        }
    }
    linalg::rank_counted(&j, 1e-8, work, WORK_BUDGET)
}

/// Sample total arc length and midpoint + unit tangent via `solidcraft_kernel::curves`.
fn pieces_mid_and_tangent(pieces: &[(Curve, Option<[f64; 2]>)]) -> Option<(Vec3, Option<Vec3>)> {
    let mut lengths = Vec::with_capacity(pieces.len());
    let mut total = 0.0;
    for (curve, interval) in pieces {
        let len = solidcraft_kernel::curves::arc_length(curve, *interval).ok()?;
        if !(len.is_finite() && len >= 0.0) {
            return None;
        }
        lengths.push(len);
        total += len;
    }
    if !(total.is_finite() && total > 0.0) {
        return None;
    }
    let mut remaining = total * 0.5;
    let last = pieces.len().checked_sub(1)?;
    for (i, ((curve, interval), &len)) in pieces.iter().zip(&lengths).enumerate() {
        if remaining <= len || i == last {
            let sample = solidcraft_kernel::curves::point_at_arc_length(curve, *interval, false, remaining.min(len)).ok()?;
            let mid = Vec3::from(sample.point);
            let dir = sample.tangent.map(Vec3::from).filter(|v| v.is_finite());
            return mid.is_finite().then_some((mid, dir));
        }
        remaining -= len;
    }
    None
}

/// Exact parametric curve pieces of a 3D `Wire`, in order.
fn wire_record_pieces(w: &Wire) -> Vec<(Curve, Option<[f64; 2]>)> {
    if !w.exact.is_empty() {
        return w.exact.iter().map(|wc| (wc.curve.clone(), Some(wc.interval))).collect();
    }
    if let Some(arc) = &w.arc {
        let sweep = crate::wire::arc_sweep(arc);
        if arc.radius.is_finite()
            && arc.radius > 1e-12
            && sweep.is_finite()
            && sweep > 1e-12
            && let Some(x_axis) = cad_geom::vector::unit(xyz(arc.start - arc.center))
            && let Some(y_axis) = cad_geom::vector::unit(cad_geom::vector::cross(xyz(arc.normal), x_axis))
        {
            let frame = Frame { origin: xyz(arc.center), x_axis, y_axis };
            return vec![(Curve::Circle { frame, radius: arc.radius }, Some([0.0, sweep]))];
        }
    }
    if let Some(wc) = w.control_curve() {
        return vec![(wc.curve, Some(wc.interval))];
    }
    if w.link.is_none() && w.fit.len() >= 3 {
        return fit_spline_record(&w.fit).into_iter().collect();
    }
    if let [a, b] = w.fit.as_slice() {
        return if a.dist(*b) > 1e-12 { vec![(Curve::Line { start: xyz(*a), end: xyz(*b) }, Some([0.0, 1.0]))] } else { Vec::new() };
    }
    polyline_record(&w.pts).into_iter().collect()
}

fn fit_spline_record(fit: &[Vec3]) -> Option<(Curve, Option<[f64; 2]>)> {
    let spans = solidcraft_geom::catmull_rom::beziers(fit)?;
    let first = spans.first()?;
    let mut points = Vec::with_capacity(spans.len() * 3 + 1);
    let mut knots = Vec::with_capacity(spans.len() * 3 + 5);
    points.push(xyz(first[0]));
    let mut u = 0.0;
    knots.extend([u; 4]);
    for (i, span) in spans.iter().enumerate() {
        for p in &span[1..] {
            points.push(xyz(*p));
        }
        u += span[0].dist(span[3]).sqrt().max(1e-9);
        let mult = if i + 1 == spans.len() { 4 } else { 3 };
        knots.extend(std::iter::repeat_n(u, mult));
    }
    (u > 1e-12).then_some((Curve::Spline { knots, points }, Some([0.0, u])))
}

fn polyline_record(pts: &[Vec3]) -> Option<(Curve, Option<[f64; 2]>)> {
    let mut clean: Vec<[f64; 3]> = Vec::with_capacity(pts.len());
    for &p in pts {
        let last = clean.last().map(|q| Vec3::from(*q));
        if last.is_none_or(|prev| prev.dist(p) > 1e-12) {
            clean.push(xyz(p));
        }
    }
    (clean.len() >= 2).then_some((Curve::Polyline { points: clean }, None))
}

/// Convert a planar [`Seg2`] into its local XY `solidcraft_kernel::api::record::brep::Curve` + interval.
fn seg2_to_record_curve(seg: &Seg2) -> Option<(Curve, Option<[f64; 2]>)> {
    match *seg {
        Seg2::Line { a, b } => (a.dist(b) > 1e-12).then_some((Curve::Line { start: [a.x, a.y, 0.0], end: [b.x, b.y, 0.0] }, None)),
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius.is_finite() && radius > 0.0 && start.is_finite() && sweep.is_finite() && sweep.abs() > 1e-12) {
                return None;
            }
            if sweep >= 0.0 {
                let frame = Frame { origin: [center.x, center.y, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
                Some((Curve::Circle { frame, radius }, Some([start, start + sweep])))
            } else {
                let frame = Frame { origin: [center.x, center.y, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, -1.0, 0.0] };
                Some((Curve::Circle { frame, radius }, Some([-start, -(start + sweep)])))
            }
        }
        Seg2::Cubic { p0, p1, p2, p3 } => Some((
            Curve::Spline {
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                points: vec![[p0.x, p0.y, 0.0], [p1.x, p1.y, 0.0], [p2.x, p2.y, 0.0], [p3.x, p3.y, 0.0]],
            },
            None,
        )),
        Seg2::Conic { a, apex, b, w } => Some((
            Curve::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                homogeneous: vec![[a.x, a.y, 0.0, 1.0], [apex.x * w, apex.y * w, 0.0, w], [b.x, b.y, 0.0, 1.0]],
            },
            None,
        )),
        Seg2::Bezier { n, p } => {
            let deg = usize::from(n);
            let mut knots = vec![0.0; deg + 1];
            knots.extend(std::iter::repeat_n(1.0, deg + 1));
            let points: Vec<[f64; 3]> = p.get(0..=deg)?.iter().map(|q| [q.x, q.y, 0.0]).collect();
            Some((Curve::Spline { knots, points }, None))
        }
    }
}

/// Strip an optional numeric `{sketch}:` prefix from a wire point reference, rejecting another sketch's points.
pub fn strip_sketch_wire_prefix(active_sketch: Option<u64>, r: &str) -> Option<&str> {
    let Some((owner, rest)) = r.split_once(':') else {
        return Some(r);
    };
    if let Ok(owner_id) = owner.parse::<u64>() { active_sketch.is_none_or(|a| a == owner_id).then_some(rest) } else { Some(r) }
}

#[cfg(test)]
#[path = "wire_solve_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "wire_point_fixed_tests.rs"]
mod point_fixed_tests;
