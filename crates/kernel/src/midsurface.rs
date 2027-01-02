//! The midsurface feature's geometry the router answers, as `solidcraft_kernel::midsurface`: pairs
//! of facing faces ([`facing_planes`], [`drafted_planes`], [`drafted_thickness`],
//! [`drafted_thickness_gradient`], [`drafted_contact_offset`], [`inset`], [`facing_cylinders`],
//! [`material_toward_axis`], [`round_directions`], [`wall_steps`], [`axial_range_in`]), the joints
//! between the sheets made from them ([`planes_meeting`], [`planes_angle`], [`joint_lines`],
//! [`sides_along`], [`sides_on_line`], [`move_edge_onto_line`], [`move_side_onto_line`], [`step_side`],
//! [`step_side_beside`], [`whole_outline`], [`whole_outline_beside`], [`without_slits`],
//! [`without_slits_beside`], [`sewn_first`], [`plane_meets_cylinder`],
//! [`ellipse_in_frame`], [`along_axis_to_plane`], [`onto_cylinder`], [`join_on_circles`],
//! [`root_fillet`], [`fillet_end_planes`], [`fillet_wedge_holds`], [`fillet_wedge_interior`],
//! [`sharp_edge_meets_joint`]), the exact round edges of a drafted wall's sheet
//! ([`sides_of`], [`exact_outline`]) and the
//! sheets' own checks and frames ([`wall_holds`], [`eroded`], [`corners_area`], [`onto_plane`],
//! [`in_frame`], [`from_frame`]).
//!
//! The values are plain data with the same fields as solidcore's. The router asks the kernel that
//! runs the call ([`crate::which`]). solidcore's midsurface geometry is the one implementation: the
//! solidcore build asks it through its adapter and keeps its refusals' words ([`MidRefused`]). The
//! stub build has no kernel to ask, so every call refuses.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use std::fmt;

use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::record::{Loop2, Region2, Seg2, Vec2};

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::services::{self, face_pair as fp, mid_joint as mj, mid_outline as mo, mid_sheet as msh};

/// A midsurface call refused, in the kernel's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MidRefused {
    /// The kernel's words.
    pub words: String,
    /// Whether the work was stopped (cancelled, out of fuel, or a call made inside another) rather
    /// than the input refused.
    pub stopped: bool,
}

impl MidRefused {
    /// A refusal of the input, in `words`.
    #[must_use]
    pub fn refusal(words: impl Into<String>) -> Self {
        Self { words: words.into(), stopped: false }
    }

    /// Work that was stopped, in `words`.
    #[must_use]
    pub fn stop(words: impl Into<String>) -> Self {
        Self { words: words.into(), stopped: true }
    }
}

impl fmt::Display for MidRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words)
    }
}

impl std::error::Error for MidRefused {}

/// What every call answers: the value, or the kernel's refusal.
pub type Result<T> = std::result::Result<T, MidRefused>;

/// A plane face as a point on it and its unit outward normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutwardPlane {
    /// A point on the plane.
    pub point: [f64; 3],
    /// The unit normal pointing out of the material.
    pub outward: [f64; 3],
}

/// Two parallel plane faces that face each other across material ([`facing_planes`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacingPlanes {
    /// The distance between the planes.
    pub thickness: f64,
    /// A point halfway between them.
    pub mid_point: [f64; 3],
    /// The unit direction from the halfway plane toward the first face.
    pub toward_first: [f64; 3],
}

/// Two plane faces that face each other at a small draft angle ([`drafted_planes`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DraftedPlanes {
    /// The angle between the faces, in degrees.
    pub draft_degrees: f64,
    /// The plane halfway between them.
    pub bisector: OutwardPlane,
    /// An in-plane axis of the bisector.
    pub x: [f64; 3],
    /// The other in-plane axis of the bisector.
    pub y: [f64; 3],
}

/// A cylinder face: its axis, radius and which side the material is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CylinderFace {
    /// A point on the axis.
    pub axis_point: [f64; 3],
    /// The unit axis.
    pub axis: [f64; 3],
    /// The radius.
    pub radius: f64,
    /// Whether the material lies toward the axis (an outer wall) rather than away from it (a bore).
    pub material_toward_axis: bool,
}

/// Two coaxial cylinder faces that face each other across material ([`facing_cylinders`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacingCylinders {
    /// The distance between the cylinders.
    pub thickness: f64,
    /// The radius halfway between them.
    pub mid_radius: f64,
    /// A point on the shared axis.
    pub axis_point: [f64; 3],
    /// The shared unit axis.
    pub axis: [f64; 3],
    /// How far apart the two axes are (0 when they are one): the wall is `thickness` thick to
    /// within this everywhere.
    pub apart: f64,
}

/// An ellipse in space: its centre and its two semi-axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipse {
    /// The centre.
    pub centre: [f64; 3],
    /// The major semi-axis.
    pub major: [f64; 3],
    /// The minor semi-axis.
    pub minor: [f64; 3],
}

/// Where a plane meets a cylinder ([`plane_meets_cylinder`]).
#[derive(Clone, Debug, PartialEq)]
pub enum PlaneCylinder {
    /// A plane along the axis: the rulings it cuts.
    Lines(Vec<Line>),
    /// A plane across the axis: the ellipse (a circle when square) it cuts.
    Ellipse {
        /// The ellipse.
        ellipse: Ellipse,
        /// Whether the plane is square to the axis (the ellipse is a circle).
        square: bool,
        /// Whether the plane is tilted to the axis (neither square nor along it).
        tilted: bool,
    },
}

/// A rational quadratic arc in a plane frame: end `a`, apex, end `b` and the apex weight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conic {
    /// The start.
    pub a: [f64; 2],
    /// The apex control.
    pub apex: [f64; 2],
    /// The end.
    pub b: [f64; 2],
    /// The apex weight.
    pub w: f64,
}

/// A line in space: a point and a unit direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// A point on the line.
    pub point: [f64; 3],
    /// The unit direction.
    pub direction: [f64; 3],
}

/// A round wall meeting a flat sheet square on, as a circle in the sheet's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointCircle {
    /// The circle's centre in the sheet's frame.
    pub centre: Vec2,
    /// The halfway radius of the round wall.
    pub radius: f64,
    /// The round wall's inner radius.
    pub inner: f64,
    /// The round wall's outer radius.
    pub outer: f64,
}

/// A flat sheet joined to the round walls that meet it ([`join_on_circles`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CircleJoints {
    /// The sheet's region after the joints.
    pub shared: Vec<Region2>,
    /// The area filled over by the joints.
    pub filled_over: f64,
    /// The circles joined all the way round.
    pub joined: Vec<usize>,
    /// The circles joined part of the way round.
    pub partial: Vec<usize>,
}

/// A wall between two faces whose midsurface a sheet stands for ([`wall_holds`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wall {
    /// A flat wall of `thickness` on the outer side of `face`.
    Flat {
        /// The face the wall stands on.
        face: OutwardPlane,
        /// The wall's thickness.
        thickness: f64,
    },
    /// A wall between two drafted plane faces.
    Drafted {
        /// The first face.
        first: OutwardPlane,
        /// The second face.
        second: OutwardPlane,
    },
    /// A wall between two coaxial cylinders.
    Round {
        /// A point on the axis.
        axis_point: [f64; 3],
        /// The unit axis.
        axis: [f64; 3],
        /// The inner radius.
        inner: f64,
        /// The outer radius.
        outer: f64,
    },
}

/// A plane frame: origin and two in-plane unit axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The origin.
    pub origin: [f64; 3],
    /// The x axis.
    pub x: [f64; 3],
    /// The y axis.
    pub y: [f64; 3],
}

/// A side of a sheet's outline that runs along a curve to the next corner, not straight to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvedSide {
    /// The side, by its first corner's index.
    pub side: usize,
    /// The curve from that corner to the next, in `frame`'s coordinates.
    pub curve: Seg2,
    /// The sheet's plane frame.
    pub frame: Frame,
}

/// A corner [`without_slits_beside`] keeps, and the curved side of the outline given that runs from
/// it to the next one, if one does.
pub type OutlineCorner = ([f64; 3], Option<usize>);

/// A flat sheet as [`joint_lines`] reads it: its corners in order, its curved sides, and the
/// halfway plane it lies in.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetOnPlane {
    /// The outline's corners, in order.
    pub corners: Vec<[f64; 3]>,
    /// The sides that are curved; the others run straight from corner to corner.
    pub curves: Vec<CurvedSide>,
    /// The halfway plane the sheet lies in.
    pub plane: OutwardPlane,
}

/// Where two walls' sheets were joined, or tried: the line their halfway planes meet in
/// ([`planes_meeting`]) and the sheets of both walls there (indices into the sheets given).
#[derive(Clone, Debug, PartialEq)]
pub struct Meeting {
    /// The line the two halfway planes meet in.
    pub line: Line,
    /// The sheets of both walls, as indices into the sheets given.
    pub sheets: Vec<usize>,
}

/// How the walls on a joint line meet ([`joint_lines`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallsMeet {
    /// Two walls, each ending on the line: a corner (an L).
    Corner,
    /// Two walls, one ending on the line and one running on past it on both sides: a T.
    Tee,
    /// Two walls, each running on past the line on both sides: an X.
    Cross,
    /// Three walls or more on the line.
    Star,
}

/// Sheets that meet on one joint line ([`joint_lines`]).
#[derive(Clone, Debug, PartialEq)]
pub struct JointLine {
    /// The sheets on the line, as indices into the sheets given, in increasing order.
    pub sheets: Vec<usize>,
    /// The line's two ends: where the stretch on which the same walls meet the same way starts
    /// and ends.
    pub ends: [[f64; 3]; 2],
    /// How the walls meet on it.
    pub meet: WallsMeet,
}

/// The angle between two planes ([`planes_angle`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanesAngle {
    /// The angle between the planes, radians, from 0 to a right angle.
    pub angle: f64,
    /// Whether they are square to each other within the kernel's angular tolerance.
    pub square: bool,
    /// Whether they are parallel to the kernel's precision (the angle effectively zero), not a
    /// slight kink.
    pub parallel: bool,
}

/// What [`move_edge_onto_line`] did with a side.
#[derive(Clone, Debug, PartialEq)]
pub enum EdgeMove {
    /// The side moved onto the line: the polygon's corners after it, as many as before.
    Moved(Vec<[f64; 3]>),
    /// The side is not parallel to the line within the angular tolerance, or a side beside it
    /// is parallel to the line (so it never crosses it, and the corner has nowhere to slide to).
    NotParallel,
    /// The move would turn side `side` (its first corner's index) round past its far corner,
    /// folding the polygon: not made.
    Folds {
        /// The side that would turn round.
        side: usize,
    },
    /// Side `side`, the one moved or one beside it, has no length: not moved.
    Collapsed {
        /// The side with no length.
        side: usize,
    },
    /// Moved, the side or one beside it would cross side `side`, one not beside it (the line
    /// runs through a notch): not made.
    Crosses {
        /// The side that would be crossed.
        side: usize,
    },
    /// Side `side`, the one moved or one beside it, is curved ([`CurvedSide`]): not moved.
    Curved {
        /// The curved side.
        side: usize,
    },
}

/// What [`sides_along`] looks for a polygon's sides along.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Along {
    /// A segment between two points: a side lies on its line, within its ends.
    Segment([[f64; 3]; 2]),
    /// A whole line: a side lies on it, anywhere.
    Line(Line),
}

/// The concave corner volume behind a root fillet ([`root_fillet`], [`fillet_wedge_holds`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilletWedge {
    /// A point on the fillet cylinder's axis.
    pub axis_point: [f64; 3],
    /// The fillet cylinder's unit axis direction.
    pub axis: [f64; 3],
    /// The fillet cylinder's radius (positive).
    pub radius: f64,
    /// Foot of the cylinder axis on plane A's tangent generatrix.
    pub q_a: [f64; 3],
    /// Unit outward normal of plane A.
    pub n_a: [f64; 3],
    /// Unit direction in plane A from `q_a` toward the sharp root corner.
    pub v_a: [f64; 3],
    /// Foot of the cylinder axis on plane B's tangent generatrix.
    pub q_b: [f64; 3],
    /// Unit outward normal of plane B.
    pub n_b: [f64; 3],
    /// Unit direction in plane B from `q_b` toward the sharp root corner.
    pub v_b: [f64; 3],
    /// Start of the fillet's axial span along `axis` from `axis_point`.
    pub t_min: f64,
    /// End of the fillet's axial span along `axis` from `axis_point`.
    pub t_max: f64,
    /// Optional outward end trim plane at the low end (`p · n <= point · n + slack`).
    pub end_lo: Option<OutwardPlane>,
    /// Optional outward end trim plane at the high end (`p · n <= point · n + slack`).
    pub end_hi: Option<OutwardPlane>,
}

/// The closed-form sharp-corner reconstruction of a concave cylindrical root fillet
/// ([`root_fillet`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootFillet {
    /// The virtual sharp root edge along the intersection of the two planes.
    pub sharp_edge: [[f64; 3]; 2],
    /// The planar extension strip on face A up to `sharp_edge`.
    pub strip_a: [[f64; 3]; 4],
    /// The planar extension strip on face B up to `sharp_edge`.
    pub strip_b: [[f64; 3]; 4],
    /// A point strictly inside `strip_a`.
    pub probe_a: [f64; 3],
    /// A point strictly inside `strip_b`.
    pub probe_b: [f64; 3],
    /// The point on `sharp_edge` halfway along the overlap span.
    pub probe_corner: [f64; 3],
    /// Distance from each tangent edge to the sharp root line.
    pub setback: f64,
    /// The three directed span rays along the reconstructed bridge (sharp root edge, strip A
    /// midline, strip B midline), each paired with its segment length.
    pub span_rays: [(Line, f64); 3],
    /// The closed-form corner volume behind the fillet for rim-point membership tests.
    pub wedge: FilletWedge,
}

/// A straight piece of a face's edge as a sheet's polygon was read from it, in the sheet's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RimPiece {
    /// Where the piece starts.
    pub from: [f64; 2],
    /// Where it ends.
    pub to: [f64; 2],
    /// The closing wall across the edge (an index).
    pub wall: usize,
}

/// A wall that closes a sheet: a face that runs from one of the wall's two faces to the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClosingWall {
    /// A plane.
    Flat,
    /// A cylinder.
    Round {
        /// A point on the axis.
        axis_point: [f64; 3],
        /// The axis.
        axis: [f64; 3],
        /// The radius.
        radius: f64,
    },
    /// A cone.
    Cone {
        /// The apex.
        apex: [f64; 3],
        /// The axis, pointing from the apex into the cone.
        axis: [f64; 3],
        /// The angle between the axis and the cone's side, radians.
        half_angle: f64,
    },
}

/// A straight edge two closing walls share, from one face of the wall to the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SharedEdge {
    /// The two walls (indices).
    pub walls: [usize; 2],
    /// The edge's two ends.
    pub ends: [[f64; 3]; 2],
}

/// A sheet's outline as a polygon ([`exact_outline`]).
#[derive(Clone, Copy, Debug)]
pub struct SheetOutline<'a> {
    /// The polygon's corners in order, in the sheet's frame.
    pub corners: &'a [[f64; 2]],
    /// The closing wall each side comes from ([`sides_of`]).
    pub sides: &'a [Option<usize>],
    /// Whether joints have placed the straight sides, so they stand where they are.
    pub placed: bool,
}

/// The stub build's refusal of `call`.
#[cfg(not(feature = "solidcore"))]
fn no_kernel<T>(call: &str) -> Result<T> {
    Err(MidRefused::refusal(format!("midsurface {call}: {NO_KERNEL}")))
}

#[cfg(feature = "solidcore")]
fn refused(e: services::Error) -> MidRefused {
    use services::Error;
    let stopped = matches!(e, Error::Cancelled | Error::OutOfFuel { .. } | Error::Reentered);
    MidRefused { words: e.to_string(), stopped }
}

#[cfg(feature = "solidcore")]
fn plane(p: &OutwardPlane) -> fp::OutwardPlane {
    fp::OutwardPlane { point: p.point, outward: p.outward }
}

#[cfg(feature = "solidcore")]
fn plane_back(p: fp::OutwardPlane) -> OutwardPlane {
    OutwardPlane { point: p.point, outward: p.outward }
}

#[cfg(feature = "solidcore")]
fn cylinder(c: &CylinderFace) -> fp::CylinderFace {
    fp::CylinderFace { axis_point: c.axis_point, axis: c.axis, radius: c.radius, material_toward_axis: c.material_toward_axis }
}

#[cfg(feature = "solidcore")]
fn frame(f: &Frame) -> msh::Frame {
    msh::Frame { origin: f.origin, x: f.x, y: f.y }
}

#[cfg(feature = "solidcore")]
fn curved(sides: &[CurvedSide]) -> Vec<mj::CurvedSide> {
    sides.iter().map(|c| mj::CurvedSide { side: c.side, curve: c.curve, frame: frame(&c.frame) }).collect()
}

#[cfg(feature = "solidcore")]
fn line_back(l: mj::Line) -> Line {
    Line { point: l.point, direction: l.direction }
}

#[cfg(feature = "solidcore")]
fn ellipse_back(e: mj::Ellipse) -> Ellipse {
    Ellipse { centre: e.centre, major: e.major, minor: e.minor }
}

#[cfg(feature = "solidcore")]
fn ops_wedge(wedge: &FilletWedge) -> mj::FilletWedge {
    mj::FilletWedge {
        axis_point: wedge.axis_point,
        axis: wedge.axis,
        radius: wedge.radius,
        q_a: wedge.q_a,
        n_a: wedge.n_a,
        v_a: wedge.v_a,
        q_b: wedge.q_b,
        n_b: wedge.n_b,
        v_b: wedge.v_b,
        t_min: wedge.t_min,
        t_max: wedge.t_max,
        end_lo: wedge.end_lo.as_ref().map(plane),
        end_hi: wedge.end_hi.as_ref().map(plane),
    }
}

/// The two faces as parallel planes facing each other across material; `None` when they are not.
/// `reach` is how far each face's points lie from its own plane's point (`a`'s, then `b`'s): the
/// kernel takes the planes as parallel only when their lean moves the far end of that reach by
/// no more than its zone tolerance.
///
/// # Errors
/// [`MidRefused`]: the kernel refuses the faces; always in the stub build.
pub fn facing_planes(a: &OutwardPlane, b: &OutwardPlane, reach: [f64; 2]) -> Result<Option<FacingPlanes>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => fp::facing_planes(&plane(a), &plane(b), reach)
            .map(|f| f.map(|f| FacingPlanes { thickness: f.thickness, mid_point: f.mid_point, toward_first: f.toward_first }))
            .map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("facing_planes"),
    }
}

/// The two faces as drafted planes facing each other across material; `None` when they are not.
/// `reach` as [`facing_planes`] takes it.
///
/// # Errors
/// [`MidRefused`]: the kernel refuses the faces; always in the stub build.
pub fn drafted_planes(a: &OutwardPlane, b: &OutwardPlane, reach: [f64; 2]) -> Result<Option<DraftedPlanes>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => fp::drafted_planes(&plane(a), &plane(b), reach)
            .map(|d| d.map(|d| DraftedPlanes { draft_degrees: d.draft_degrees, bisector: plane_back(d.bisector), x: d.x, y: d.y }))
            .map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("drafted_planes"),
    }
}

/// The thickness between two drafted faces at each of `points`.
///
/// # Errors
/// [`MidRefused`]: too many points or faces the kernel refuses; always in the stub build.
pub fn drafted_thickness(a: &OutwardPlane, b: &OutwardPlane, points: &[[f64; 3]]) -> Result<Vec<f64>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => fp::drafted_thickness(&plane(a), &plane(b), points).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("drafted_thickness"),
    }
}

/// The direction in which the thickness between two drafted faces grows fastest, scaled by the
/// rate.
///
/// # Errors
/// [`MidRefused`]: faces the kernel refuses; always in the stub build.
pub fn drafted_thickness_gradient(a: &OutwardPlane, b: &OutwardPlane) -> Result<[f64; 3]> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => fp::drafted_thickness_gradient(&plane(a), &plane(b)).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("drafted_thickness_gradient"),
    }
}

/// How far a drafted wall's contact moves for its `thickest` thickness at `draft_degrees`.
///
/// # Errors
/// [`MidRefused`]: values the kernel refuses; always in the stub build.
pub fn drafted_contact_offset(thickest: f64, draft_degrees: f64) -> Result<f64> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => fp::drafted_contact_offset(thickest, draft_degrees).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("drafted_contact_offset"),
    }
}

/// The plane `p` moved `by` into the material.
///
/// # Errors
/// [`MidRefused`]: values the kernel refuses; always in the stub build.
pub fn inset(p: &OutwardPlane, by: f64) -> Result<OutwardPlane> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => fp::inset(&plane(p), by).map(plane_back).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("inset"),
    }
}

/// The two faces as coaxial cylinders facing each other across material; `None` when they are
/// not.
///
/// # Errors
/// [`MidRefused`]: faces the kernel refuses; always in the stub build.
pub fn facing_cylinders(a: &CylinderFace, b: &CylinderFace) -> Result<Option<FacingCylinders>> {
    facing_cylinders_within(a, b, 0.0)
}

/// [`facing_cylinders`], with the two axes parallel and up to `apart` from each other.
///
/// # Errors
/// As [`facing_cylinders`], and for an `apart` that is negative or not finite.
pub fn facing_cylinders_within(a: &CylinderFace, b: &CylinderFace, apart: f64) -> Result<Option<FacingCylinders>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => fp::facing_cylinders_within(&cylinder(a), &cylinder(b), apart)
            .map(|f| {
                f.map(|f| FacingCylinders {
                    thickness: f.thickness,
                    mid_radius: f.mid_radius,
                    axis_point: f.axis_point,
                    axis: f.axis,
                    apart: f.apart,
                })
            })
            .map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("facing_cylinders"),
    }
}

/// Whether a cylinder face whose `outward` normal at `point` is given has its material toward
/// the axis.
///
/// # Errors
/// [`MidRefused`]: values the kernel refuses; always in the stub build.
pub fn material_toward_axis(axis_point: [f64; 3], axis: [f64; 3], point: [f64; 3], outward: [f64; 3]) -> Result<bool> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => fp::material_toward_axis(axis_point, axis, point, outward).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("material_toward_axis"),
    }
}

/// The directions square to `axis` that a round wall is probed along, starting at `along`.
///
/// # Errors
/// [`MidRefused`]: directions the kernel refuses; always in the stub build.
pub fn round_directions(axis: [f64; 3], along: [f64; 3]) -> Result<Vec<[f64; 3]>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => fp::round_directions(axis, along).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("round_directions"),
    }
}

/// The unit directions that stay inside a round wall from one of its points, where `across` points
/// across the wall at right angles to `axis`: both ways along the axis, then both ways round it.
///
/// # Errors
/// [`MidRefused`]: a vector that is not finite, an axis of zero length or an `across` along the
/// axis; always in the stub build.
pub fn wall_steps(axis: [f64; 3], across: [f64; 3]) -> Result<Vec<[f64; 3]>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => fp::wall_steps(axis, across).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("wall_steps"),
    }
}

/// The axial `range` of cylinder `b` mapped onto the axis of cylinder `a`.
///
/// # Errors
/// [`MidRefused`]: cylinders that are not coaxial or values the kernel refuses; always in the
/// stub build.
pub fn axial_range_in(a: &CylinderFace, b: &CylinderFace, range: [f64; 2]) -> Result<[f64; 2]> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => fp::axial_range_in(&cylinder(a), &cylinder(b), range).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("axial_range_in"),
    }
}

/// The line two planes meet in; `None` for parallel planes.
///
/// # Errors
/// [`MidRefused`]: planes the kernel refuses; always in the stub build.
pub fn planes_meeting(a: &OutwardPlane, b: &OutwardPlane) -> Result<Option<Line>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::planes_meeting(&plane(a), &plane(b)).map(|l| l.map(line_back)).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("planes_meeting"),
    }
}

/// The angle between planes `a` and `b`, from 0 (parallel) to a right angle, and whether they are
/// square to each other within the kernel's angular tolerance.
///
/// # Errors
/// [`MidRefused`]: a normal that is not finite or of zero length; always in the stub build.
pub fn planes_angle(a: &OutwardPlane, b: &OutwardPlane) -> Result<PlanesAngle> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            mj::planes_angle(&plane(a), &plane(b)).map(|g| PlanesAngle { angle: g.angle, square: g.square, parallel: g.parallel }).map_err(refused)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("planes_angle"),
    }
}

/// The joint lines `meetings` make among `sheets`: each stretch of a line on which the same walls
/// meet the same way, with a sheet's edge on it all along, the sheets on it, its two ends and how
/// the walls meet. A stretch with fewer than two walls is left out.
///
/// # Errors
/// [`MidRefused`]: too many sheets, meetings or corners, a meeting naming a sheet past those
/// given, or values the kernel refuses; stopped work ([`MidRefused::stopped`]) when the work is
/// cancelled or runs out of fuel; always a refusal in the stub build.
pub fn joint_lines(sheets: &[SheetOnPlane], meetings: &[Meeting]) -> Result<Vec<JointLine>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            let sheets: Vec<mj::SheetOnPlane> =
                sheets.iter().map(|s| mj::SheetOnPlane { corners: s.corners.clone(), curves: curved(&s.curves), plane: plane(&s.plane) }).collect();
            let meetings: Vec<mj::Meeting> = meetings
                .iter()
                .map(|m| mj::Meeting { line: mj::Line { point: m.line.point, direction: m.line.direction }, sheets: m.sheets.clone() })
                .collect();
            mj::joint_lines(&sheets, &meetings)
                .map(|lines| {
                    lines
                        .into_iter()
                        .map(|l| JointLine {
                            sheets: l.sheets,
                            ends: l.ends,
                            meet: match l.meet {
                                mj::WallsMeet::Corner => WallsMeet::Corner,
                                mj::WallsMeet::Tee => WallsMeet::Tee,
                                mj::WallsMeet::Cross => WallsMeet::Cross,
                                mj::WallsMeet::Star => WallsMeet::Star,
                            },
                        })
                        .collect()
                })
                .map_err(refused)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("joint_lines"),
    }
}

/// `polygon` with its `edge` moved onto `line`, or why it was not moved ([`EdgeMove`]).
///
/// # Errors
/// [`MidRefused`]: a polygon or line the kernel refuses; always in the stub build.
pub fn move_edge_onto_line(polygon: &[[f64; 3]], edge: usize, line: &Line) -> Result<EdgeMove> {
    move_side_onto_line(polygon, &[], edge, line)
}

/// [`move_edge_onto_line`] for an outline with curved sides: `polygon` holds its corners, `curves`
/// the sides that do not run straight between them. Only a straight side between two straight ones
/// is moved; the curves stay as they are.
///
/// # Errors
/// [`MidRefused`]: an outline or line the kernel refuses; always in the stub build.
pub fn move_side_onto_line(polygon: &[[f64; 3]], curves: &[CurvedSide], edge: usize, line: &Line) -> Result<EdgeMove> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::move_side_onto_line(polygon, &curved(curves), edge, &mj::Line { point: line.point, direction: line.direction })
            .map(|m| match m {
                mj::EdgeMove::Moved(corners) => EdgeMove::Moved(corners),
                mj::EdgeMove::NotParallel => EdgeMove::NotParallel,
                mj::EdgeMove::Folds { side } => EdgeMove::Folds { side },
                mj::EdgeMove::Collapsed { side } => EdgeMove::Collapsed { side },
                mj::EdgeMove::Crosses { side } => EdgeMove::Crosses { side },
                mj::EdgeMove::Curved { side } => EdgeMove::Curved { side },
            })
            .map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("move_edge_onto_line"),
    }
}

/// A part of a side that meets another wall ([`step_side`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// The line that part is moved onto: where the two halfway planes meet.
    pub line: Line,
    /// The lines the outline steps along where the part starts and ends, in the side's own
    /// direction; `None` where it runs to the side's own end.
    pub ends: [Option<Line>; 2],
}

/// An outline with parts of one side moved ([`step_side`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Stepped {
    /// The outline's corners, the new ones after the side's first corner.
    pub corners: Vec<[f64; 3]>,
    /// Where each new corner was on the side before its part moved, in the same order.
    pub cuts: Vec<[f64; 3]>,
    /// The parts moved, each by its first corner's index in `corners`.
    pub parts: Vec<usize>,
}

/// `polygon` with parts of its side `edge` moved onto other lines, each as its [`Contact`] says,
/// in order along the side, the outline stepping between them and the rest of the side, which
/// stays; `None` when that makes no outline.
///
/// # Errors
/// [`MidRefused`]: a polygon or line the kernel refuses; always in the stub build.
pub fn step_side(polygon: &[[f64; 3]], edge: usize, contacts: &[Contact]) -> Result<Option<Stepped>> {
    step_side_beside(polygon, &[], edge, contacts)
}

/// [`step_side`] for an outline whose sides `curves` are curved: only a straight side is stepped,
/// and the curves stay as they are. `None` too where a part would slide a corner along a curve.
///
/// # Errors
/// As [`step_side`].
pub fn step_side_beside(polygon: &[[f64; 3]], curves: &[CurvedSide], edge: usize, contacts: &[Contact]) -> Result<Option<Stepped>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            let line = |l: Line| mj::Line { point: l.point, direction: l.direction };
            let contacts: Vec<mj::Contact> =
                contacts.iter().map(|c| mj::Contact { line: line(c.line), ends: c.ends.map(|end| end.map(line)) }).collect();
            mj::step_side_beside(polygon, &curved(curves), edge, &contacts)
                .map(|stepped| stepped.map(|s| Stepped { corners: s.corners, cuts: s.cuts, parts: s.parts }))
                .map_err(refused)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("step_side"),
    }
}

/// A sheet's outline with nothing in it run along twice ([`whole_outline`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Whole {
    /// The outline's corners, in order.
    pub outline: Vec<[f64; 3]>,
    /// The holes its slits led in to, each its corners in order.
    pub holes: Vec<Vec<[f64; 3]>>,
}

/// `polygon` without its slits (where the outline runs in along a line and straight back out), one
/// that leads in to a closed ring closed so that the ring is a hole; `None` when it has none.
///
/// # Errors
/// [`MidRefused`]: a polygon the kernel refuses, or work stopped; always in the stub build.
pub fn whole_outline(polygon: &[[f64; 3]]) -> Result<Option<Whole>> {
    let corners = |ring: Vec<OutlineCorner>| ring.into_iter().map(|(corner, _)| corner).collect();
    let whole = whole_outline_beside(polygon, &[])?;
    Ok(whole.map(|w| Whole { outline: corners(w.outline), holes: w.holes.into_iter().map(corners).collect() }))
}

/// [`Whole`] for an outline with curved sides ([`whole_outline_beside`]).
#[derive(Clone, Debug, PartialEq)]
pub struct WholeBeside {
    /// The outline's corners, in order.
    pub outline: Vec<OutlineCorner>,
    /// The holes its slits led in to, each its corners in order.
    pub holes: Vec<Vec<OutlineCorner>>,
}

/// [`whole_outline`] for an outline whose sides `curves` are curved: every curved side is kept, in
/// the outline or in the hole it is a side of.
///
/// # Errors
/// As [`whole_outline`].
pub fn whole_outline_beside(polygon: &[[f64; 3]], curves: &[CurvedSide]) -> Result<Option<WholeBeside>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::whole_outline_beside(polygon, &curved(curves))
            .map(|whole| whole.map(|w| WholeBeside { outline: w.outline, holes: w.holes }))
            .map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("whole_outline"),
    }
}

/// The pairs of `sheets` (each its corners in order, and whether a side of it was moved in parts
/// onto the sheets it stands on) to be sewn to each other before the rest: where the same three
/// sheets end on one line in several pieces, the two that run on into each other there.
///
/// # Errors
/// [`MidRefused`]: a sheet the kernel refuses, or work stopped; always in the stub build.
pub fn sewn_first(sheets: &[(&[[f64; 3]], bool)]) -> Result<Vec<[usize; 2]>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::sewn_first(sheets).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("sewn_first"),
    }
}

/// `polygon` without its slits (where the outline runs in along a line and straight back out), or
/// `None` when it has none.
///
/// # Errors
/// [`MidRefused`]: a polygon the kernel refuses; always in the stub build.
pub fn without_slits(polygon: &[[f64; 3]]) -> Result<Option<Vec<[f64; 3]>>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::without_slits(polygon).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("without_slits"),
    }
}

/// [`without_slits`] for an outline whose sides `curves` (each by its first corner's index) are
/// curved: every curved side is kept, from the corner it started at.
///
/// # Errors
/// [`MidRefused`]: an outline the kernel refuses; always in the stub build.
pub fn without_slits_beside(polygon: &[[f64; 3]], curves: &[usize]) -> Result<Option<Vec<OutlineCorner>>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::without_slits_beside(polygon, curves).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("without_slits_beside"),
    }
}

/// The sides of `polygon` (each by its first corner's index, in order) that already lie on
/// `line`, within the kernel's zone tolerance.
///
/// # Errors
/// [`MidRefused`]: a polygon or line the kernel refuses; always in the stub build.
pub fn sides_on_line(polygon: &[[f64; 3]], line: &Line) -> Result<Vec<usize>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::sides_on_line(polygon, &mj::Line { point: line.point, direction: line.direction }).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("sides_on_line"),
    }
}

/// The sides of `polygon` (each by its first corner's index, in order) lying along `along` within
/// `slack`, parallel to it within the kernel's angular tolerance; none along a segment no longer
/// than `slack`.
///
/// # Errors
/// [`MidRefused`]: a polygon, segment, line or slack the kernel refuses; always in the stub build.
pub fn sides_along(polygon: &[[f64; 3]], along: &Along, slack: f64) -> Result<Vec<usize>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            let along = match along {
                Along::Segment(ends) => mj::Along::Segment(*ends),
                Along::Line(line) => mj::Along::Line(mj::Line { point: line.point, direction: line.direction }),
            };
            mj::sides_along(polygon, &along, slack).map_err(refused)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("sides_along"),
    }
}

/// Where the plane `on` meets the cylinder at `axis_point` along `axis` of `radius`; `None` where
/// it does not.
///
/// # Errors
/// [`MidRefused`]: values the kernel refuses; always in the stub build.
pub fn plane_meets_cylinder(on: &OutwardPlane, axis_point: [f64; 3], axis: [f64; 3], radius: f64) -> Result<Option<PlaneCylinder>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::plane_meets_cylinder(&plane(on), axis_point, axis, radius)
            .map(|met| {
                met.map(|m| match m {
                    mj::PlaneCylinder::Lines(lines) => PlaneCylinder::Lines(lines.into_iter().map(line_back).collect()),
                    mj::PlaneCylinder::Ellipse { ellipse, square, tilted } => {
                        PlaneCylinder::Ellipse { ellipse: ellipse_back(ellipse), square, tilted }
                    }
                })
            })
            .map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("plane_meets_cylinder"),
    }
}

/// The ellipse as four rational quadratic arcs in the plane frame `f`.
///
/// # Errors
/// [`MidRefused`]: an ellipse not in the frame's plane or values the kernel refuses; always in
/// the stub build.
pub fn ellipse_in_frame(f: &Frame, ellipse: &Ellipse) -> Result<[Conic; 4]> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            let ellipse = mj::Ellipse { centre: ellipse.centre, major: ellipse.major, minor: ellipse.minor };
            mj::ellipse_in_frame(&frame(f), &ellipse).map(|arcs| arcs.map(|k| Conic { a: k.a, apex: k.apex, b: k.b, w: k.w })).map_err(refused)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("ellipse_in_frame"),
    }
}

/// How far along `axis` from `point` the plane `on` lies; `None` for an axis along the plane.
///
/// # Errors
/// [`MidRefused`]: values the kernel refuses; always in the stub build.
pub fn along_axis_to_plane(on: &OutwardPlane, point: [f64; 3], axis: [f64; 3]) -> Result<Option<f64>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::along_axis_to_plane(&plane(on), point, axis).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("along_axis_to_plane"),
    }
}

/// `point` moved square to the axis onto the cylinder at `axis_point` along `axis` of `radius`.
///
/// # Errors
/// [`MidRefused`]: a point on the axis or values the kernel refuses; always in the stub build.
pub fn onto_cylinder(axis_point: [f64; 3], axis: [f64; 3], radius: f64, point: [f64; 3]) -> Result<[f64; 3]> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::onto_cylinder(axis_point, axis, radius, point).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("onto_cylinder"),
    }
}

/// The flat sheet `shared` (with `filled`, already filled over by `filled_over`) joined to the
/// round walls `circles` that meet it square on, within `tol`.
///
/// # Errors
/// [`MidRefused`]: regions or circles the kernel refuses; always in the stub build.
pub fn join_on_circles(shared: &[Region2], filled: &[Region2], filled_over: f64, circles: &[JointCircle], tol: f64) -> Result<CircleJoints> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            let circles: Vec<_> =
                circles.iter().map(|c| mj::JointCircle { centre: c.centre, radius: c.radius, inner: c.inner, outer: c.outer }).collect();
            mj::join_on_circles(shared, filled, filled_over, &circles, tol)
                .map(|j| CircleJoints { shared: j.shared, filled_over: j.filled_over, joined: j.joined, partial: j.partial })
                .map_err(refused)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("join_on_circles"),
    }
}

/// Whether a concave cylindrical face is a root fillet between two planar faces along straight
/// tangent edges, and its closed-form sharp-corner reconstruction; `None` when it is not.
///
/// # Errors
/// [`MidRefused`]: values the kernel refuses; always in the stub build.
#[allow(clippy::too_many_arguments)]
pub fn root_fillet(
    cyl: &CylinderFace,
    plane_a: &OutwardPlane,
    edge_a: [[f64; 3]; 2],
    plane_b: &OutwardPlane,
    edge_b: [[f64; 3]; 2],
    end_planes: [Option<&OutwardPlane>; 2],
    tol: f64,
) -> Result<Option<RootFillet>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            let e0 = end_planes[0].map(plane);
            let e1 = end_planes[1].map(plane);
            let from_ops_plane = |p: fp::OutwardPlane| OutwardPlane { point: p.point, outward: p.outward };
            mj::root_fillet(&cylinder(cyl), &plane(plane_a), edge_a, &plane(plane_b), edge_b, [e0.as_ref(), e1.as_ref()], tol)
                .map(|r| {
                    r.map(|rf| {
                        let [r0, r1, r2] = rf.span_rays;
                        RootFillet {
                            sharp_edge: rf.sharp_edge,
                            strip_a: rf.strip_a,
                            strip_b: rf.strip_b,
                            probe_a: rf.probe_a,
                            probe_b: rf.probe_b,
                            probe_corner: rf.probe_corner,
                            setback: rf.setback,
                            span_rays: [(line_back(r0.0), r0.1), (line_back(r1.0), r1.1), (line_back(r2.0), r2.1)],
                            wedge: FilletWedge {
                                axis_point: rf.wedge.axis_point,
                                axis: rf.wedge.axis,
                                radius: rf.wedge.radius,
                                q_a: rf.wedge.q_a,
                                n_a: rf.wedge.n_a,
                                v_a: rf.wedge.v_a,
                                q_b: rf.wedge.q_b,
                                n_b: rf.wedge.n_b,
                                v_b: rf.wedge.v_b,
                                t_min: rf.wedge.t_min,
                                t_max: rf.wedge.t_max,
                                end_lo: rf.wedge.end_lo.map(from_ops_plane),
                                end_hi: rf.wedge.end_hi.map(from_ops_plane),
                            },
                        }
                    })
                })
                .map_err(refused)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("root_fillet"),
    }
}

/// Validates and deduplicates the planar end faces bordering a candidate root fillet's non-tangent
/// boundary edges; returns `Some([p0, p1])` iff all sampled edge points lie on their respective
/// planes within `tol` and span exactly two distinct co-oriented planes.
///
/// # Errors
/// [`MidRefused`]: too many edges or points, or values the kernel refuses; stopped work when
/// cancelled or out of fuel; always a refusal in the stub build.
pub fn fillet_end_planes(ends: &[(OutwardPlane, Vec<[f64; 3]>)], tol: f64) -> Result<Option<[OutwardPlane; 2]>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            let converted: Vec<(fp::OutwardPlane, Vec<[f64; 3]>)> = ends.iter().map(|(p, pts)| (plane(p), pts.clone())).collect();
            mj::fillet_end_planes(&converted, tol).map(|eps| eps.map(|[p0, p1]| [plane_back(p0), plane_back(p1)])).map_err(refused)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("fillet_end_planes"),
    }
}

/// Whether every one of `points` lies within `wedge`, give or take `slack`.
///
/// # Errors
/// [`MidRefused`]: too many points or a wedge the kernel refuses; always in the stub build.
pub fn fillet_wedge_holds(wedge: &FilletWedge, points: &[[f64; 3]], slack: f64) -> Result<bool> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::fillet_wedge_holds(&ops_wedge(wedge), points, slack).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("fillet_wedge_holds"),
    }
}

/// Whether **any** point in `points` lies strictly inside the open interior of `wedge`, separated
/// from its planar wall and end boundaries by more than `margin`.
///
/// # Errors
/// [`MidRefused`]: too many points or a wedge the kernel refuses; stopped work when cancelled or
/// out of fuel; always a refusal in the stub build.
pub fn fillet_wedge_interior(wedge: &FilletWedge, points: &[[f64; 3]], margin: f64) -> Result<bool> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::fillet_wedge_interior(&ops_wedge(wedge), points, margin).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("fillet_wedge_interior"),
    }
}

/// Whether a reconstructed root fillet's `sharp_edge` runs parallel to `joint_ends` and overlaps
/// its axial span by more than `tol`.
///
/// # Errors
/// [`MidRefused`]: non-finite endpoints or a negative tolerance; always in the stub build.
pub fn sharp_edge_meets_joint(sharp_edge: [[f64; 3]; 2], joint_ends: [[f64; 3]; 2], tol: f64) -> Result<bool> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => mj::sharp_edge_meets_joint(sharp_edge, joint_ends, tol).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("sharp_edge_meets_joint"),
    }
}

/// Which closing wall each side of the polygon `corners` comes from, by its first corner's index:
/// the wall of the nearest of `rims` the whole side lies on within `slack`; `None` for a side on
/// none.
///
/// # Errors
/// [`MidRefused`]: values the kernel refuses; always in the stub build.
pub fn sides_of(corners: &[[f64; 2]], rims: &[RimPiece], slack: f64) -> Result<Vec<Option<usize>>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            let rims: Vec<mo::RimPiece> = rims.iter().map(|r| mo::RimPiece { from: r.from, to: r.to, wall: r.wall }).collect();
            mo::sides_of(corners, &rims, slack).map_err(refused)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("sides_of"),
    }
}

/// The exact loop of `outline` in the plane of `f`: every stretch of it that comes from a cylinder
/// or a cone of `walls` is that wall's section, a circular arc or an ellipse's exact arcs, ending
/// where the edges in `edges` cross the plane or on the straight side beside it; an outline of flat
/// walls alone, not placed, runs through the points their edges cross it at. `None` when nothing is
/// replaced, so the polygon is all that is known.
///
/// # Errors
/// [`MidRefused`]: values the kernel refuses; always in the stub build.
pub fn exact_outline(f: &Frame, walls: &[ClosingWall], edges: &[SharedEdge], outline: &SheetOutline) -> Result<Option<Loop2>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            let walls: Vec<mo::ClosingWall> = walls
                .iter()
                .map(|w| match *w {
                    ClosingWall::Flat => mo::ClosingWall::Flat,
                    ClosingWall::Round { axis_point, axis, radius } => mo::ClosingWall::Round { axis_point, axis, radius },
                    ClosingWall::Cone { apex, axis, half_angle } => mo::ClosingWall::Cone { apex, axis, half_angle },
                })
                .collect();
            let edges: Vec<mo::SharedEdge> = edges.iter().map(|e| mo::SharedEdge { walls: e.walls, ends: e.ends }).collect();
            let outline = mo::SheetOutline { corners: outline.corners, sides: outline.sides, placed: outline.placed };
            mo::exact_outline(&frame(f), &walls, &edges, &outline).map_err(refused)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("exact_outline"),
    }
}

/// Whether every one of `points` lies within `wall`, give or take `slack`.
///
/// # Errors
/// [`MidRefused`]: too many points or a wall the kernel refuses; always in the stub build.
pub fn wall_holds(wall: &Wall, points: &[[f64; 3]], slack: f64) -> Result<bool> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            let wall = match *wall {
                Wall::Flat { face, thickness } => msh::Wall::Flat { face: plane(&face), thickness },
                Wall::Drafted { first, second } => msh::Wall::Drafted { first: plane(&first), second: plane(&second) },
                Wall::Round { axis_point, axis, inner, outer } => msh::Wall::Round { axis_point, axis, inner, outer },
            };
            msh::wall_holds(&wall, points, slack).map_err(refused)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("wall_holds"),
    }
}

/// `regions` shrunk by `width` on every side, within `tolerance`.
///
/// # Errors
/// [`MidRefused`]: regions or values the kernel refuses; always in the stub build.
pub fn eroded(regions: &[Region2], width: f64, tolerance: f64) -> Result<Vec<Region2>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => msh::eroded(regions, width, tolerance).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("eroded"),
    }
}

/// The area of the planar polygon with `corners`.
///
/// # Errors
/// [`MidRefused`]: a polygon the kernel refuses; always in the stub build.
pub fn corners_area(corners: &[[f64; 3]]) -> Result<f64> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => msh::polygon_area(corners).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("corners_area"),
    }
}

/// `point` moved square onto the plane `on`.
///
/// # Errors
/// [`MidRefused`]: values the kernel refuses; always in the stub build.
pub fn onto_plane(on: &OutwardPlane, point: [f64; 3]) -> Result<[f64; 3]> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => msh::onto_plane(&plane(on), point).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("onto_plane"),
    }
}

/// `point` in the plane frame `f`'s coordinates.
///
/// # Errors
/// [`MidRefused`]: a frame or point the kernel refuses; always in the stub build.
pub fn in_frame(f: &Frame, point: [f64; 3]) -> Result<[f64; 2]> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => msh::in_frame(&frame(f), point).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("in_frame"),
    }
}

/// The point at `uv` in the plane frame `f`.
///
/// # Errors
/// [`MidRefused`]: a frame or point the kernel refuses; always in the stub build.
pub fn from_frame(f: &Frame, uv: [f64; 2]) -> Result<[f64; 3]> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => msh::from_frame(&frame(f), uv).map_err(refused),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel("from_frame"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: [f64; 3] = [1.0, 0.0, 0.0];
    const Y: [f64; 3] = [0.0, 1.0, 0.0];
    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    /// solidcore's midsurface geometry answers through the router as it does through the adapter.
    #[cfg(feature = "solidcore")]
    #[test]
    fn the_shipped_kernel_answers_the_midsurface_geometry() {
        let bottom = OutwardPlane { point: [0.0; 3], outward: [0.0, 0.0, -1.0] };
        let top = OutwardPlane { point: [0.0, 0.0, 2.0], outward: Z };
        let facing = facing_planes(&top, &bottom, [10.0; 2]);
        assert!(facing.as_ref().is_ok_and(|f| f.is_some_and(|f| (f.thickness - 2.0).abs() < 1e-12)), "{facing:?}");
        assert_eq!(inset(&top, 0.5), Ok(OutwardPlane { point: [0.0, 0.0, 1.5], outward: Z }));
        assert_eq!(onto_plane(&top, [3.0, 4.0, 9.0]), Ok([3.0, 4.0, 2.0]));
        let met = planes_meeting(&top, &OutwardPlane { point: [0.0; 3], outward: X });
        assert!(met.as_ref().is_ok_and(|l| l.is_some_and(|l| l.direction[1].abs() > 1.0 - 1e-12)), "{met:?}");
        let frame = Frame { origin: [1.0, 2.0, 3.0], x: X, y: Y };
        assert_eq!(in_frame(&frame, [4.0, 6.0, 3.0]), Ok([3.0, 4.0]));
        assert_eq!(from_frame(&frame, [3.0, 4.0]), Ok([4.0, 6.0, 3.0]));
        let area = corners_area(&[[0.0; 3], [2.0, 0.0, 0.0], [2.0, 3.0, 0.0], [0.0, 3.0, 0.0]]);
        assert!(area.as_ref().is_ok_and(|a| (a - 6.0).abs() < 1e-12), "{area:?}");
        let on = onto_cylinder([0.0; 3], Z, 2.0, [1.0, 0.0, 5.0]);
        assert!(on.as_ref().is_ok_and(|p| (p[0] - 2.0).abs() < 1e-12 && p[1].abs() < 1e-12 && (p[2] - 5.0).abs() < 1e-12), "{on:?}");
        let across = plane_meets_cylinder(&OutwardPlane { point: [0.0; 3], outward: Z }, [0.0; 3], Z, 1.0);
        assert!(matches!(across, Ok(Some(PlaneCylinder::Ellipse { square: true, tilted: false, .. }))), "{across:?}");
        assert_eq!(along_axis_to_plane(&top, [0.0; 3], Z), Ok(Some(2.0)));
        let outer = CylinderFace { axis_point: [0.0; 3], axis: Z, radius: 2.0, material_toward_axis: true };
        let bore = CylinderFace { radius: 1.0, material_toward_axis: false, ..outer };
        let tube = facing_cylinders(&outer, &bore);
        assert!(tube.as_ref().is_ok_and(|t| t.is_some_and(|t| (t.thickness - 1.0).abs() < 1e-12)), "{tube:?}");
        assert_eq!(axial_range_in(&outer, &bore, [0.0, 1.0]), Ok([0.0, 1.0]));
        let wall = Wall::Flat { face: top, thickness: 2.0 };
        assert_eq!(wall_holds(&wall, &[[0.0, 0.0, 1.0]], 1e-9), Ok(true));
        assert_eq!(wall_holds(&wall, &[[0.0, 0.0, 5.0]], 1e-9), Ok(false));
        assert_eq!(wall_steps([0.0, 0.0, 2.0], X), Ok(vec![Z, [0.0, 0.0, -1.0], Y, [0.0, -1.0, 0.0]]));
        assert!(planes_angle(&top, &OutwardPlane { point: [0.0; 3], outward: X }).is_ok_and(|a| a.square));
        // An L's floor and wall ending on one line: one corner.
        let floor = OutwardPlane { point: [0.0, 0.0, 1.0], outward: [0.0, 0.0, -1.0] };
        let side = OutwardPlane { point: [1.0, 0.0, 0.0], outward: [-1.0, 0.0, 0.0] };
        let sheets = [
            SheetOnPlane { corners: vec![[1.0, 1.0, 1.0], [40.0, 1.0, 1.0], [40.0, 40.0, 1.0], [1.0, 40.0, 1.0]], curves: vec![], plane: floor },
            SheetOnPlane { corners: vec![[1.0, 1.0, 1.0], [1.0, 40.0, 1.0], [1.0, 40.0, 30.0], [1.0, 1.0, 30.0]], curves: vec![], plane: side },
        ];
        let line = planes_meeting(&floor, &side).ok().flatten();
        assert!(line.is_some(), "the planes meet");
        if let Some(line) = line {
            let got = joint_lines(&sheets, &[Meeting { line, sheets: vec![0, 1] }]);
            assert!(got.as_ref().is_ok_and(|g| g.len() == 1 && g[0].meet == WallsMeet::Corner && g[0].sheets == [0, 1]), "{got:?}");
        }
        // A concave R2 root fillet between z = 4 (+Z) and x = 28.5 (-X).
        let rf_cyl = CylinderFace { axis_point: [26.5, 0.0, 6.0], axis: Y, radius: 2.0, material_toward_axis: false };
        let rf_a = OutwardPlane { point: [0.0, 0.0, 4.0], outward: Z };
        let rf_b = OutwardPlane { point: [28.5, 0.0, 4.0], outward: [-1.0, 0.0, 0.0] };
        let rf =
            root_fillet(&rf_cyl, &rf_a, [[26.5, 0.0, 4.0], [26.5, 100.0, 4.0]], &rf_b, [[28.5, 0.0, 6.0], [28.5, 100.0, 6.0]], [None, None], 1e-4);
        assert!(rf.as_ref().is_ok_and(|r| r.is_some_and(|r| (r.setback - 2.0).abs() < 1e-9)), "{rf:?}");
        if let Ok(Some(rf)) = rf {
            assert!(rf.span_rays.iter().all(|(_, len)| (*len - 100.0).abs() < 1e-9), "{:?}", rf.span_rays);
            assert_eq!(fillet_wedge_holds(&rf.wedge, &[rf.probe_corner, [28.0, 0.0, 4.5]], 1e-6), Ok(true));
            assert_eq!(fillet_wedge_holds(&rf.wedge, &[[26.5, 0.0, 6.0]], 1e-6), Ok(false));
            assert_eq!(fillet_wedge_interior(&rf.wedge, &[rf.probe_corner], 1e-4), Ok(false));
            assert_eq!(fillet_wedge_interior(&rf.wedge, &[[28.3, 50.0, 4.2]], 1e-4), Ok(true));
            assert_eq!(sharp_edge_meets_joint(rf.sharp_edge, [[28.5, 0.0, 2.0], [28.5, 100.0, 2.0]], 1e-4), Ok(true));
            assert_eq!(sharp_edge_meets_joint(rf.sharp_edge, [[0.0, 50.0, 2.0], [100.0, 50.0, 2.0]], 1e-4), Ok(false));
        }
        let end_lo = OutwardPlane { point: [0.0; 3], outward: [0.0, -1.0, 0.0] };
        let end_hi = OutwardPlane { point: [0.0, 100.0, 0.0], outward: Y };
        assert!(fillet_end_planes(&[(end_lo, vec![[26.5, 0.0, 4.0]]), (end_hi, vec![[26.5, 100.0, 4.0]])], 1e-4).as_ref().is_ok_and(Option::is_some));
        // An octagon read from a round and from a tapered hole of radius 2 at the frame's origin:
        // both are the circle itself, two arcs.
        let (o, d) = (2.0, std::f64::consts::SQRT_2);
        let corners = [[o, 0.0], [d, d], [0.0, o], [-d, d], [-o, 0.0], [-d, -d], [0.0, -o], [d, -d]];
        let rims: Vec<RimPiece> = (0..8).map(|k| RimPiece { from: corners[k], to: corners[(k + 1) % 8], wall: 0 }).collect();
        let sides = sides_of(&corners, &rims, 1e-9);
        assert_eq!(sides, Ok(vec![Some(0); 8]));
        let bore = ClosingWall::Round { axis_point: frame.origin, axis: Z, radius: 2.0 };
        let taper = ClosingWall::Cone { apex: [1.0, 2.0, 1.0], axis: Z, half_angle: std::f64::consts::FRAC_PI_4 };
        for wall in [bore, taper] {
            let outline = SheetOutline { corners: &corners, sides: &[Some(0); 8], placed: false };
            let made = exact_outline(&frame, &[wall], &[], &outline);
            assert!(made.as_ref().is_ok_and(|l| l.as_ref().is_some_and(|l| l.segs.len() == 2)), "{wall:?}: {made:?}");
        }
        // A refusal keeps the kernel's words.
        let flat = Wall::Flat { face: OutwardPlane { point: [0.0; 3], outward: [0.0; 3] }, thickness: 1.0 };
        let refused = wall_holds(&flat, &[[0.0; 3]], 0.0);
        assert!(refused.as_ref().is_err_and(|e| !e.words.is_empty() && !e.stopped), "a zero normal is refused: {refused:?}");
    }

    /// A sheet's side read along an edge and moved onto a line through the router: the kernel's
    /// outcomes come back as they are.
    #[cfg(feature = "solidcore")]
    #[test]
    fn the_shipped_kernel_finds_and_moves_a_sheets_side() {
        let sheet = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 2.0, 0.0], [0.0, 2.0, 0.0]];
        let got = sides_along(&sheet, &Along::Segment([[-1.0, 0.0, 0.0], [5.0, 0.0, 0.0]]), 1e-9);
        assert_eq!(got, Ok(vec![0]));
        let at = |x: f64| Line { point: [x, 0.0, 0.0], direction: Y };
        assert_eq!(sides_on_line(&sheet, &at(0.0)), Ok(vec![3]));
        assert_eq!(sides_on_line(&sheet, &at(5.0)), Ok(vec![]));
        assert_eq!(move_edge_onto_line(&sheet, 3, &at(5.0)), Ok(EdgeMove::Folds { side: 2 }));
        // Trimmed to x = 1: the left side's corners slide along the top and bottom to it.
        let Ok(EdgeMove::Moved(trimmed)) = move_edge_onto_line(&sheet, 3, &at(1.0)) else { panic!("not moved") };
        let want = [[1.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 2.0, 0.0], [1.0, 2.0, 0.0]];
        assert!(trimmed.iter().zip(want).all(|(p, w)| p.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-12)), "{trimmed:?}");
        assert!(sides_along(&sheet, &Along::Segment([X, Y]), -1.0).is_err_and(|e| !e.stopped));
        // The bottom moved to y = -1 from x = 3 on: a step there, and the far corner slid down.
        let below = Line { point: [0.0, -1.0, 0.0], direction: X };
        let contact = Contact { line: below, ends: [Some(at(3.0)), None] };
        let Ok(Some(stepped)) = step_side(&sheet, 0, &[contact]) else { panic!("not stepped") };
        let want = [[0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, -1.0, 0.0], [4.0, -1.0, 0.0], [4.0, 2.0, 0.0], [0.0, 2.0, 0.0]];
        assert_eq!((stepped.corners.len(), stepped.cuts.len(), stepped.parts.as_slice()), (6, 2, &[2][..]));
        assert!(stepped.corners.iter().zip(want).all(|(p, w)| p.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-12)), "{stepped:?}");
        // Its top a half circle of radius 2 about (2, 2): the bottom moves and the curve stays; the
        // left side, beside the curve, does not. A slit up from the bottom is left out, and the
        // curve leaves the corner it did.
        let curve = Seg2::Arc { center: Vec2::new(2.0, 2.0), radius: 2.0, start: 0.0, sweep: std::f64::consts::PI };
        let top = [CurvedSide { side: 2, curve, frame: Frame { origin: [0.0; 3], x: X, y: Y } }];
        let down = Line { point: [0.0, -1.0, 0.0], direction: X };
        assert!(matches!(move_side_onto_line(&sheet, &top, 0, &down), Ok(EdgeMove::Moved(c)) if c[2..] == sheet[2..]));
        assert_eq!(move_side_onto_line(&sheet, &top, 3, &at(-1.0)), Ok(EdgeMove::Curved { side: 2 }));
        let slit = [[0.0; 3], [2.0, 0.0, 0.0], [2.0, 1.0, 0.0], [2.0, 0.0, 0.0], sheet[1], sheet[2], sheet[3]];
        let whole = vec![(sheet[0], None), (sheet[1], None), (sheet[2], Some(5)), (sheet[3], None)];
        assert_eq!(without_slits_beside(&slit, &[5]), Ok(Some(whole.clone())));
        let beside = [CurvedSide { side: 5, ..top[0] }];
        assert_eq!(whole_outline_beside(&slit, &beside), Ok(Some(WholeBeside { outline: whole, holes: vec![] })));
        // Moved from x = 3 on, the bottom steps as it does under a straight top, the curve one side of
        // the outline still; the top itself does not step.
        let beside = step_side_beside(&sheet, &top, 0, &[contact]);
        assert_eq!(beside, Ok(Some(stepped)));
        assert_eq!(step_side_beside(&sheet, &top, 2, &[contact]), Ok(None));
    }

    /// The stub build has no kernel to ask, so every call refuses.
    #[cfg(not(feature = "solidcore"))]
    #[test]
    fn the_stub_refuses_the_midsurface_geometry() {
        let p = OutwardPlane { point: [0.0; 3], outward: Z };
        let c = CylinderFace { axis_point: [0.0; 3], axis: Z, radius: 1.0, material_toward_axis: true };
        let f = Frame { origin: [0.0; 3], x: X, y: Y };
        let said = |r: Result<()>| r.err().is_some_and(|e| e.words.contains(NO_KERNEL) && !e.stopped);
        assert!(said(facing_planes(&p, &p, [1.0; 2]).map(drop)));
        assert!(said(drafted_planes(&p, &p, [1.0; 2]).map(drop)));
        assert!(said(drafted_thickness(&p, &p, &[]).map(drop)));
        assert!(said(drafted_thickness_gradient(&p, &p).map(drop)));
        assert!(said(drafted_contact_offset(1.0, 1.0).map(drop)));
        assert!(said(inset(&p, 1.0).map(drop)));
        assert!(said(facing_cylinders(&c, &c).map(drop)));
        assert!(said(material_toward_axis(X, Z, X, X).map(drop)));
        assert!(said(round_directions(Z, X).map(drop)));
        assert!(said(axial_range_in(&c, &c, [0.0, 1.0]).map(drop)));
        assert!(said(wall_steps(Z, X).map(drop)));
        assert!(said(planes_angle(&p, &p).map(drop)));
        assert!(said(joint_lines(&[], &[]).map(drop)));
        assert!(said(planes_meeting(&p, &p).map(drop)));
        assert!(said(move_edge_onto_line(&[X, Y, Z], 0, &Line { point: X, direction: Z }).map(drop)));
        assert!(said(move_side_onto_line(&[X, Y, Z], &[], 0, &Line { point: X, direction: Z }).map(drop)));
        assert!(said(without_slits_beside(&[X, Y, Z], &[]).map(drop)));
        assert!(said(sides_along(&[X, Y, Z], &Along::Segment([X, Y]), 1e-6).map(drop)));
        assert!(said(sides_on_line(&[X, Y, Z], &Line { point: X, direction: Z }).map(drop)));
        assert!(said(step_side(&[X, Y, Z], 0, &[]).map(drop)));
        assert!(said(step_side_beside(&[X, Y, Z], &[], 0, &[]).map(drop)));
        assert!(said(whole_outline(&[X, Y, Z]).map(drop)));
        assert!(said(whole_outline_beside(&[X, Y, Z], &[]).map(drop)));
        assert!(said(sewn_first(&[(&[X, Y, Z], true)]).map(drop)));
        assert!(said(plane_meets_cylinder(&p, X, Z, 1.0).map(drop)));
        assert!(said(ellipse_in_frame(&f, &Ellipse { centre: X, major: X, minor: Y }).map(drop)));
        assert!(said(along_axis_to_plane(&p, X, Z).map(drop)));
        assert!(said(onto_cylinder(X, Z, 1.0, X).map(drop)));
        assert!(said(join_on_circles(&[], &[], 0.0, &[], 1e-6).map(drop)));
        assert!(said(root_fillet(&c, &p, [X, Y], &p, [X, Y], [None, None], 1e-4).map(drop)));
        let w = FilletWedge {
            axis_point: [0.0; 3],
            axis: Z,
            radius: 1.0,
            q_a: X,
            n_a: X,
            v_a: Y,
            q_b: Y,
            n_b: Y,
            v_b: X,
            t_min: 0.0,
            t_max: 1.0,
            end_lo: None,
            end_hi: None,
        };
        assert!(said(fillet_end_planes(&[], 1e-4).map(drop)));
        assert!(said(fillet_wedge_holds(&w, &[], 0.0).map(drop)));
        assert!(said(fillet_wedge_interior(&w, &[], 0.0).map(drop)));
        assert!(said(sharp_edge_meets_joint([X, Y], [X, Y], 1e-4).map(drop)));
        assert!(said(sides_of(&[], &[], 1e-6).map(drop)));
        assert!(said(exact_outline(&f, &[], &[], &SheetOutline { corners: &[], sides: &[], placed: false }).map(drop)));
        assert!(said(wall_holds(&Wall::Flat { face: p, thickness: 1.0 }, &[], 0.0).map(drop)));
        assert!(said(eroded(&[], 1.0, 1e-6).map(drop)));
        assert!(said(corners_area(&[]).map(drop)));
        assert!(said(onto_plane(&p, X).map(drop)));
        assert!(said(in_frame(&f, X).map(drop)));
        assert!(said(from_frame(&f, [0.0; 2]).map(drop)));
    }
}
