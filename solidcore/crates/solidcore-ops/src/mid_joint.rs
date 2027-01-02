//! The joint between two mid-sheets for an application: the line two halfway planes meet in, and
//! a sheet's boundary edge moved onto it; the curve a halfway plane meets a halfway cylinder (or a
//! bore) in, an ellipse read in a sheet's frame as exact quarters, and a round sheet's end carried
//! along its axis ([`solidcore::surface::mid_joint`], at the kernel's angular and zone
//! tolerances), and which of a sheet's sides lie along a wall's edge or a line
//! ([`sides_along`]). Ops converts the arrays; the kernel computes. [`join_on_circles`] is the
//! construction of a flat sheet's circle joints: the kernel's regions about each circle and its
//! coverage test, sequenced with the exact planar booleans.

use solidcore::prism::profile as kp;
use solidcore::surface::face_pair::OutwardPlane as KernelPlane;
use solidcore::surface::face_pair_cylinder::CylinderFace as KernelCylinder;
use solidcore::surface::mid_joint::{
    along_axis_to_plane as kernel_along_axis, area_left, band_coverage as kernel_band_coverage,
    circle_joint_bands, circle_on_plane as kernel_circle_on_plane, corner_count,
    ellipse_in_frame as kernel_ellipse_in_frame, fillet_end_planes as kernel_fillet_end_planes,
    fillet_end_planes_counts, fillet_wedge_holds as kernel_fillet_wedge_holds,
    fillet_wedge_interior as kernel_fillet_wedge_interior, fillet_wedge_points_count,
    joint_lines as kernel_joint_lines, joint_lines_counts, move_side_onto_line as kernel_move_side,
    onto_cylinder as kernel_onto_cylinder, plane_meets_cylinder as kernel_plane_meets_cylinder,
    planes_angle as kernel_planes_angle, planes_meeting as kernel_planes_meeting,
    root_fillet as kernel_root_fillet, sewn_first as kernel_sewn_first,
    sharp_edge_meets_joint as kernel_sharp_edge_meets_joint, sides_along as kernel_sides_along,
    sides_on_line as kernel_sides_on_line, step_side_beside as kernel_step_side,
    whole_outline_beside as kernel_whole_outline, without_slits_beside as kernel_without_slits,
    Along as KernelAlong, Contact as KernelContact, Coverage, CurvedSide as KernelCurvedSide,
    EdgeMove as KernelEdgeMove, Ellipse3, FilletWedge as KernelFilletWedge,
    JointCircle as KernelJointCircle, Line3, Meeting as KernelMeeting,
    PlaneCylinder as KernelPlaneCylinder, SheetOnPlane as KernelSheet, FIRST, MOVE, SIDES, SLITS,
    STEP, WHOLE,
};
use solidcore::surface::mid_sheet::Frame as KernelFrame;
use solidcore::Vec3;
use solidcore_convert as convert;
use solidcore_record::brep::{Brep, Curve};
use solidcore_record::{Region2, Seg2, Vec2};

use crate::boolean::BooleanOp;
use crate::error::status;
use crate::face_pair::{CylinderFace, OutwardPlane};
use crate::mid_sheet::Frame;
use crate::prism::planar_regions_boolean;
use crate::session::{run, Answer};
use crate::Result;

/// An ellipse in space: its centre and two semi-axes at right angles (a circle when they are
/// equally long).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipse {
    /// The centre.
    pub centre: [f64; 3],
    /// The first semi-axis, the longer one.
    pub major: [f64; 3],
    /// The second semi-axis, at right angles to the first.
    pub minor: [f64; 3],
}

/// Where a plane meets a cylinder ([`plane_meets_cylinder`]).
#[derive(Clone, Debug, PartialEq)]
pub enum PlaneCylinder {
    /// The plane runs along the axis (to working precision): the lines it cuts the cylinder in
    /// (one where it touches).
    Lines(Vec<Line>),
    /// The plane crosses the axis: the exact ellipse, whatever the tilt.
    Ellipse {
        /// The curve.
        ellipse: Ellipse,
        /// Whether a circle-only joint may be made on it: the radius times the tangent of the
        /// plane's tilt from square to the axis is within the zone tolerance, so the circle of the
        /// radius square to the axis (a round sheet's end) lies within it of the plane and of the
        /// ellipse.
        square: bool,
        /// Whether the plane is tilted from square to the axis at all, to working precision (a
        /// bore so tilted opens a wall's two faces in two ellipses side by side), however small
        /// the tilt.
        tilted: bool,
    },
}

impl Answer for PlaneCylinder {}

/// A rational quadratic arc in a plane frame: from `a` to `b`, control point `apex` weighted `w`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conic {
    /// Its start.
    pub a: [f64; 2],
    /// Its control point.
    pub apex: [f64; 2],
    /// Its end.
    pub b: [f64; 2],
    /// The control point's weight.
    pub w: f64,
}

impl Answer for [Conic; 4] {}

/// A line: a point on it and its unit direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// A point on the line.
    pub point: [f64; 3],
    /// The line's unit direction.
    pub direction: [f64; 3],
}

fn vec(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn array(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn plane(p: &OutwardPlane) -> KernelPlane {
    KernelPlane {
        point: vec(p.point),
        outward: vec(p.outward),
    }
}

/// The line two planes meet in, or `None` when they are parallel within the kernel's angular
/// tolerance, whichever way they face.
///
/// # Errors
/// The kernel's refusal of a point or normal that is not finite, or a normal of zero length
/// ([`crate::Error::Status`]).
pub fn planes_meeting(a: &OutwardPlane, b: &OutwardPlane) -> Result<Option<Line>> {
    run("mid_joint::planes_meeting", |k| {
        Ok(
            kernel_planes_meeting(k, &plane(a), &plane(b))?.map(|l| Line {
                point: array(l.point),
                direction: array(l.direction),
            }),
        )
    })
}

/// What [`move_edge_onto_line`] did with a side
/// ([`solidcore::surface::mid_joint::EdgeMove`]).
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

impl Answer for EdgeMove {}

/// A side of a sheet's outline that runs along a curve to the next corner, not straight to it
/// ([`solidcore::surface::mid_joint::CurvedSide`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvedSide {
    /// The side, by its first corner's index.
    pub side: usize,
    /// The curve from that corner to the next, in `frame`'s coordinates.
    pub curve: Seg2,
    /// The sheet's plane frame.
    pub frame: Frame,
}

/// `curves` as the kernel's, for an outline of `corners` corners: refused, for `operation`, when
/// there are more of them than sides, before any is copied.
fn curved_sides(
    operation: &'static str,
    corners: usize,
    curves: &[CurvedSide],
) -> solidcore::Result<Vec<KernelCurvedSide>> {
    if curves.len() > corners {
        return Err(solidcore::SolidError::InvalidInput {
            operation,
            reason: "an outline has more curved sides than sides",
        });
    }
    Ok(curves
        .iter()
        .map(|c| KernelCurvedSide {
            side: c.side,
            curve: convert::seg2(&c.curve),
            frame: KernelFrame {
                origin: vec(c.frame.origin),
                x: vec(c.frame.x),
                y: vec(c.frame.y),
            },
        })
        .collect())
}

/// Edge `edge` of the planar polygon `polygon` (from its corner `edge` to the next) moved onto
/// `line`, with the edges beside it met again there: the sheet grows where the line lies outside
/// the polygon and shrinks where it lies inside. One that cannot be moved there says why
/// ([`EdgeMove`]).
///
/// # Errors
/// [`crate::Error::Refused`], the kernel's refusal of fewer than three or too many corners, a
/// corner or line that is not finite, an edge past the corners, a line's direction of zero
/// length, or a line outside the polygon's plane.
pub fn move_edge_onto_line(polygon: &[[f64; 3]], edge: usize, line: &Line) -> Result<EdgeMove> {
    move_side_onto_line(polygon, &[], edge, line)
}

/// [`move_edge_onto_line`] for an outline with curved sides: `polygon` holds its corners, `curves`
/// the sides that do not run straight between them
/// ([`solidcore::surface::mid_joint::move_side_onto_line`]). Only a straight side between two
/// straight ones is moved; the curves stay as they are.
///
/// # Errors
/// As [`move_edge_onto_line`], and for a curved side past the corners.
pub fn move_side_onto_line(
    polygon: &[[f64; 3]],
    curves: &[CurvedSide],
    edge: usize,
    line: &Line,
) -> Result<EdgeMove> {
    run("mid_joint::move_edge_onto_line", |k| {
        // The count first: nothing too large is copied before the kernel would refuse it.
        corner_count(MOVE, polygon.len())?;
        let corners: Vec<Vec3> = polygon.iter().copied().map(vec).collect();
        let line = Line3 {
            point: vec(line.point),
            direction: vec(line.direction),
        };
        let curves = curved_sides(MOVE, corners.len(), curves)?;
        Ok(match kernel_move_side(k, &corners, &curves, edge, &line)? {
            KernelEdgeMove::Moved(moved) => EdgeMove::Moved(moved.into_iter().map(array).collect()),
            KernelEdgeMove::NotParallel => EdgeMove::NotParallel,
            KernelEdgeMove::Folds { side } => EdgeMove::Folds { side },
            KernelEdgeMove::Collapsed { side } => EdgeMove::Collapsed { side },
            KernelEdgeMove::Crosses { side } => EdgeMove::Crosses { side },
            KernelEdgeMove::Curved { side } => EdgeMove::Curved { side },
        })
    })
}

/// The sides of `polygon` (each by its first corner's index, in order) that already lie on
/// `line`, within the kernel's zone tolerance
/// ([`solidcore::surface::mid_joint::sides_on_line`]).
///
/// # Errors
/// [`crate::Error::Refused`], the kernel's refusal of fewer than three or too many corners (a
/// two-corner polygon, say), a corner or line that is not finite, or a line's direction of zero
/// length.
pub fn sides_on_line(polygon: &[[f64; 3]], line: &Line) -> Result<Vec<usize>> {
    run("mid_joint::sides_on_line", |k| {
        // The count first: nothing too large is copied before the kernel would refuse it.
        corner_count(SIDES, polygon.len())?;
        let corners: Vec<Vec3> = polygon.iter().copied().map(vec).collect();
        let line = Line3 {
            point: vec(line.point),
            direction: vec(line.direction),
        };
        kernel_sides_on_line(k, &corners, &line)
    })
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

/// An outline with parts of one side moved ([`solidcore::surface::mid_joint::Stepped`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Stepped {
    /// The outline's corners, the new ones after the side's first corner.
    pub corners: Vec<[f64; 3]>,
    /// Where each new corner was on the side before its part moved, in the same order.
    pub cuts: Vec<[f64; 3]>,
    /// The parts moved, each by its first corner's index in `corners`.
    pub parts: Vec<usize>,
}

impl Answer for Stepped {}

/// The planar polygon `polygon` with parts of its edge `edge` moved onto other lines, the outline
/// stepping between them and the rest of the edge, which stays; `None` when that makes no outline
/// ([`solidcore::surface::mid_joint::step_side`]).
///
/// # Errors
/// [`crate::Error::Refused`], the kernel's refusal of fewer than three or too many corners, a
/// corner or line that is not finite, an edge past the corners, a line's direction of zero
/// length, or a line outside the polygon's plane.
pub fn step_side(
    polygon: &[[f64; 3]],
    edge: usize,
    contacts: &[Contact],
) -> Result<Option<Stepped>> {
    step_side_beside(polygon, &[], edge, contacts)
}

/// [`step_side`] for an outline with curved sides: `polygon` holds its corners, `curves` the sides
/// that do not run straight between them
/// ([`solidcore::surface::mid_joint::step_side_beside`]). Only a straight side is stepped, and the
/// curves stay as they are.
///
/// # Errors
/// As [`step_side`], and for a curved side past the corners.
pub fn step_side_beside(
    polygon: &[[f64; 3]],
    curves: &[CurvedSide],
    edge: usize,
    contacts: &[Contact],
) -> Result<Option<Stepped>> {
    run("mid_joint::step_side", |k| {
        // The counts first: nothing too large is copied before the kernel would refuse it.
        corner_count(STEP, polygon.len())?;
        corner_count(STEP, polygon.len().saturating_add(contacts.len()))?;
        let corners: Vec<Vec3> = polygon.iter().copied().map(vec).collect();
        let line = |l: &Line| Line3 {
            point: vec(l.point),
            direction: vec(l.direction),
        };
        let contacts: Vec<KernelContact> = contacts
            .iter()
            .map(|c| KernelContact {
                line: line(&c.line),
                ends: [c.ends[0].as_ref().map(line), c.ends[1].as_ref().map(line)],
            })
            .collect();
        let curves = curved_sides(STEP, corners.len(), curves)?;
        let arrays = |points: Vec<Vec3>| points.into_iter().map(array).collect();
        Ok(
            kernel_step_side(k, &corners, &curves, edge, &contacts)?.map(|s| Stepped {
                corners: arrays(s.corners),
                cuts: arrays(s.cuts),
                parts: s.parts,
            }),
        )
    })
}

/// A sheet's outline with nothing in it run along twice ([`whole_outline`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Whole {
    /// The outline's corners, in order.
    pub outline: Vec<[f64; 3]>,
    /// The holes its slits led in to, each its corners in order.
    pub holes: Vec<Vec<[f64; 3]>>,
}

/// `polygon` without its slits (where the outline runs in along a line and straight back out, as
/// both sides of a rib's foot moved onto its halfway plane leave it), one that leads in to a closed
/// ring closed so that the ring is a hole (the slot the rib runs over), or `None` when it has none
/// ([`solidcore::surface::mid_joint::whole_outline`]).
///
/// # Errors
/// [`crate::Error::Refused`], the kernel's refusal of fewer than three or too many corners, or a
/// corner that is not finite; [`crate::Error::Cancelled`] when the work is stopped.
pub fn whole_outline(polygon: &[[f64; 3]]) -> Result<Option<Whole>> {
    let corners = |ring: Vec<OutlineCorner>| ring.into_iter().map(|(corner, _)| corner).collect();
    let whole = whole_outline_beside(polygon, &[])?;
    Ok(whole.map(|whole| Whole {
        outline: corners(whole.outline),
        holes: whole.holes.into_iter().map(corners).collect(),
    }))
}

/// [`Whole`] for an outline with curved sides ([`whole_outline_beside`]).
#[derive(Clone, Debug, PartialEq)]
pub struct WholeBeside {
    /// The outline's corners, in order.
    pub outline: Vec<OutlineCorner>,
    /// The holes its slits led in to, each its corners in order.
    pub holes: Vec<Vec<OutlineCorner>>,
}

/// [`whole_outline`] for an outline whose sides `curves` are curved
/// ([`solidcore::surface::mid_joint::whole_outline_beside`]): every curved side is kept, in the
/// outline or in the hole it is a side of.
///
/// # Errors
/// As [`whole_outline`].
pub fn whole_outline_beside(
    polygon: &[[f64; 3]],
    curves: &[CurvedSide],
) -> Result<Option<WholeBeside>> {
    run("mid_joint::whole_outline", |k| {
        // The count first: nothing too large is copied before the kernel would refuse it.
        corner_count(WHOLE, polygon.len())?;
        let corners: Vec<Vec3> = polygon.iter().copied().map(vec).collect();
        let curves = curved_sides(WHOLE, corners.len(), curves)?;
        let arrays = |ring: Vec<(Vec3, Option<usize>)>| -> Vec<OutlineCorner> {
            let corners = ring.into_iter();
            corners
                .map(|(corner, curve)| (array(corner), curve))
                .collect()
        };
        Ok(
            kernel_whole_outline(k, &corners, &curves)?.map(|whole| WholeBeside {
                outline: arrays(whole.outline),
                holes: whole.holes.into_iter().map(arrays).collect(),
            }),
        )
    })
}

/// The pairs of `sheets` (each its corners in order, and whether a side of it was moved in parts
/// onto the sheets it stands on) to be sewn to each other before the rest: where the same three
/// sheets end on one line in several pieces, the two that run on into each other there
/// ([`solidcore::surface::mid_joint::sewn_first`]).
///
/// # Errors
/// As [`whole_outline`].
pub fn sewn_first(sheets: &[(&[[f64; 3]], bool)]) -> Result<Vec<[usize; 2]>> {
    run("mid_joint::sewn_first", |k| {
        for (corners, _) in sheets {
            corner_count(FIRST, corners.len())?;
        }
        let sheets: Vec<(Vec<Vec3>, bool)> = sheets
            .iter()
            .map(|(corners, stood)| (corners.iter().copied().map(vec).collect(), *stood))
            .collect();
        kernel_sewn_first(k, &sheets)
    })
}

/// `polygon` without its slits: where the outline runs in along a line and straight back out, as
/// both sides of a rib's foot moved onto its halfway plane leave it
/// ([`solidcore::surface::mid_joint::without_slits`]). `None` when it has none.
///
/// # Errors
/// [`crate::Error::Refused`], the kernel's refusal of fewer than three or too many corners, or a
/// corner that is not finite.
pub fn without_slits(polygon: &[[f64; 3]]) -> Result<Option<Vec<[f64; 3]>>> {
    let whole = without_slits_beside(polygon, &[])?;
    Ok(whole.map(|corners| corners.into_iter().map(|(corner, _)| corner).collect()))
}

/// A corner [`without_slits_beside`] keeps, and the curved side of the outline given that runs from
/// it to the next one, if one does.
pub type OutlineCorner = ([f64; 3], Option<usize>);

/// [`without_slits`] for an outline whose sides `curved` (each by its first corner's index) are
/// curved ([`solidcore::surface::mid_joint::without_slits_beside`]): every curved side is kept.
///
/// # Errors
/// As [`without_slits`].
pub fn without_slits_beside(
    polygon: &[[f64; 3]],
    curved: &[usize],
) -> Result<Option<Vec<OutlineCorner>>> {
    run("mid_joint::without_slits", |k| {
        // The count first: nothing too large is copied before the kernel would refuse it.
        corner_count(SLITS, polygon.len())?;
        let corners: Vec<Vec3> = polygon.iter().copied().map(vec).collect();
        let whole = kernel_without_slits(k, &corners, curved)?;
        Ok(whole.map(|corners| {
            corners
                .into_iter()
                .map(|(corner, curve)| (array(corner), curve))
                .collect()
        }))
    })
}

/// What [`sides_along`] looks for a polygon's sides along.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Along {
    /// A segment between two points: a side lies on its line, within its ends.
    Segment([[f64; 3]; 2]),
    /// A whole line: a side lies on it, anywhere.
    Line(Line),
}

/// The sides of `polygon` (each by its first corner's index, in order) that lie along `along`
/// within `slack`, parallel to it within the kernel's angular tolerance
/// ([`solidcore::surface::mid_joint::sides_along`]). A segment no longer than `slack` (an edge
/// seen end on) has none.
///
/// # Errors
/// [`crate::Error::Refused`], the kernel's refusal of fewer than three or too many corners (a
/// two-corner polygon, say), a corner, point or direction that is not finite, a line's direction
/// of zero length, or a slack that is negative or not finite.
pub fn sides_along(polygon: &[[f64; 3]], along: &Along, slack: f64) -> Result<Vec<usize>> {
    run("mid_joint::sides_along", |k| {
        // The count first: nothing too large is copied before the kernel would refuse it.
        corner_count(SIDES, polygon.len())?;
        let corners: Vec<Vec3> = polygon.iter().copied().map(vec).collect();
        let along = match along {
            Along::Segment([a, b]) => KernelAlong::Segment([vec(*a), vec(*b)]),
            Along::Line(line) => KernelAlong::Line(Line3 {
                point: vec(line.point),
                direction: vec(line.direction),
            }),
        };
        kernel_sides_along(k, &corners, &along, slack)
    })
}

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

/// How the walls on a joint line meet ([`solidcore::surface::mid_joint::WallsMeet`]).
pub use solidcore::surface::mid_joint::WallsMeet;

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

impl Answer for Vec<JointLine> {}
impl Answer for Vec<[usize; 2]> {}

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

impl Answer for PlanesAngle {}

/// The angle between planes `a` and `b`, from 0 (parallel) to a right angle, and whether they
/// are square to each other within the kernel's angular tolerance
/// ([`solidcore::surface::mid_joint::planes_angle`]).
///
/// # Errors
/// [`crate::Error::Refused`], the kernel's refusal of a normal that is not finite or of zero
/// length.
pub fn planes_angle(a: &OutwardPlane, b: &OutwardPlane) -> Result<PlanesAngle> {
    run("mid_joint::planes_angle", |k| {
        let got = kernel_planes_angle(k, &plane(a), &plane(b))?;
        Ok(PlanesAngle {
            angle: got.angle,
            square: got.square,
            parallel: got.parallel,
        })
    })
}

/// The joint lines `meetings` make among `sheets`
/// ([`solidcore::surface::mid_joint::joint_lines`]): each stretch of a line on which the same
/// walls meet the same way, with a sheet's edge on it all along, the sheets on it (ending there,
/// or running on past it on both sides), its two ends and how the walls meet. A stretch with
/// fewer than two walls is left out.
///
/// # Errors
/// [`crate::Error::Refused`], the kernel's refusal of too many sheets or meetings, a meeting
/// naming more sheets than are given or a sheet past them, a sheet with fewer than three or too
/// many corners, a corner, plane or line that is not finite, or a normal or direction of zero
/// length. [`crate::Error::Cancelled`] or [`crate::Error::OutOfFuel`] when the work is stopped
/// while it reads.
pub fn joint_lines(sheets: &[SheetOnPlane], meetings: &[Meeting]) -> Result<Vec<JointLine>> {
    run("mid_joint::joint_lines", |k| {
        // The counts first: nothing too large is copied before the kernel would refuse it.
        joint_lines_counts(
            sheets.iter().map(|s| s.corners.len()),
            meetings.iter().map(|m| m.sheets.len()),
        )?;
        let corners: Vec<Vec<Vec3>> = sheets
            .iter()
            .map(|s| s.corners.iter().copied().map(vec).collect())
            .collect();
        let curves = sheets
            .iter()
            .map(|s| curved_sides("mid_joint::joint_lines", s.corners.len(), &s.curves))
            .collect::<solidcore::Result<Vec<_>>>()?;
        let on: Vec<KernelSheet> = sheets
            .iter()
            .zip(corners.iter().zip(&curves))
            .map(|(s, (corners, curves))| KernelSheet {
                corners,
                curves,
                plane: plane(&s.plane),
            })
            .collect();
        let meetings: Vec<KernelMeeting> = meetings
            .iter()
            .map(|m| KernelMeeting {
                line: Line3 {
                    point: vec(m.line.point),
                    direction: vec(m.line.direction),
                },
                sheets: m.sheets.clone(),
            })
            .collect();
        Ok(kernel_joint_lines(k, &on, &meetings)?
            .into_iter()
            .map(|j| {
                let [from, to] = j.ends;
                JointLine {
                    sheets: j.sheets,
                    ends: [array(from), array(to)],
                    meet: j.meet,
                }
            })
            .collect())
    })
}

fn line(l: &Line3) -> Line {
    Line {
        point: array(l.point),
        direction: array(l.direction),
    }
}

/// Where `plane` meets the cylinder of `radius` about the axis through `axis_point` along `axis`
/// ([`solidcore::surface::mid_joint::plane_meets_cylinder`]): lines when the plane runs along the
/// axis, an ellipse (a circle when square) when it crosses it. `None` when it runs along the axis
/// clear of the cylinder.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a plane, axis or radius that is not finite,
/// a radius that is not positive, a normal or axis of zero length, or a crossing too shallow to
/// place.
pub fn plane_meets_cylinder(
    on: &OutwardPlane,
    axis_point: [f64; 3],
    axis: [f64; 3],
    radius: f64,
) -> Result<Option<PlaneCylinder>> {
    run("mid_joint::plane_meets_cylinder", |k| {
        let met = kernel_plane_meets_cylinder(k, &plane(on), vec(axis_point), vec(axis), radius)?;
        Ok(met.map(|m| match m {
            KernelPlaneCylinder::Lines(lines) => {
                PlaneCylinder::Lines(lines.iter().map(line).collect())
            }
            KernelPlaneCylinder::Ellipse {
                ellipse,
                square,
                tilted,
            } => PlaneCylinder::Ellipse {
                ellipse: Ellipse {
                    centre: array(ellipse.centre),
                    major: array(ellipse.major),
                    minor: array(ellipse.minor),
                },
                square,
                tilted,
            },
        }))
    })
}

/// `ellipse` read in frame `f` as four exact quarters running counter-clockwise
/// ([`solidcore::surface::mid_joint::ellipse_in_frame`]).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of an ellipse or frame that is not finite, or
/// an ellipse edge-on to the frame's plane.
pub fn ellipse_in_frame(f: &Frame, ellipse: &Ellipse) -> Result<[Conic; 4]> {
    let frame = KernelFrame {
        origin: vec(f.origin),
        x: vec(f.x),
        y: vec(f.y),
    };
    let ellipse = Ellipse3 {
        centre: vec(ellipse.centre),
        major: vec(ellipse.major),
        minor: vec(ellipse.minor),
    };
    run("mid_joint::ellipse_in_frame", |_| {
        Ok(kernel_ellipse_in_frame(&frame, &ellipse)?.map(|q| Conic {
            a: q.a,
            apex: q.apex,
            b: q.b,
            w: q.w,
        }))
    })
}

/// How far `point` lies from `plane` along `axis`, signed
/// ([`solidcore::surface::mid_joint::along_axis_to_plane`]); `None` when the axis runs along the
/// plane.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of input that is not finite, or a normal or
/// axis of zero length.
pub fn along_axis_to_plane(
    on: &OutwardPlane,
    point: [f64; 3],
    axis: [f64; 3],
) -> Result<Option<f64>> {
    run("mid_joint::along_axis_to_plane", |k| {
        kernel_along_axis(k, &plane(on), vec(point), vec(axis))
    })
}

/// Whether some open edge of `sheet` (an edge with one use: its rim, not a seam) is a circle lying
/// whole within `tol` of `on`: the kernel's exact bound of the circle's distance from the plane
/// ([`solidcore::surface::mid_joint::circle_on_plane`]), no points sampled. An edge that is not a
/// circle answers no (an arc is bounded by its whole circle).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a plane or circle that is not finite, a
/// normal of zero length, a circle frame with no normal, or a tolerance that is not finite or is
/// negative.
pub fn rim_on_plane(sheet: &Brep, on: &OutwardPlane, tol: f64) -> Result<bool> {
    run("mid_joint::rim_on_plane", |_| {
        for edge in sheet.edges.iter().filter(|e| e.uses.len() == 1) {
            let Curve::Circle { frame, radius } = &edge.curve else {
                continue;
            };
            let (centre, x, y) = (vec(frame.origin), vec(frame.x_axis), vec(frame.y_axis));
            if kernel_circle_on_plane(&plane(on), centre, x, y, *radius, tol)? {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

/// `point` moved straight out from (or in toward) the axis onto the cylinder of `radius`
/// ([`solidcore::surface::mid_joint::onto_cylinder`]).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of input that is not finite, a radius that is
/// not positive, an axis of zero length, or a point on the axis.
pub fn onto_cylinder(
    axis_point: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    point: [f64; 3],
) -> Result<[f64; 3]> {
    run("mid_joint::onto_cylinder", |_| {
        Ok(array(kernel_onto_cylinder(
            vec(axis_point),
            vec(axis),
            radius,
            vec(point),
        )?))
    })
}

/// A circle a flat sheet is to be joined to a round wall on, in the flat sheet's frame: its
/// centre (on the wall's axis), the joint's radius (the wall's halfway radius) and the round
/// wall's inner and outer radii.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointCircle {
    /// The centre, on the round wall's axis.
    pub centre: Vec2,
    /// The joint's radius: the round wall's halfway radius.
    pub radius: f64,
    /// The round wall's inner radius.
    pub inner: f64,
    /// The round wall's outer radius.
    pub outer: f64,
}

/// A flat sheet with its circle joints made ([`join_on_circles`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CircleJoints {
    /// What the sheet covers, ended on each circle joined.
    pub shared: Vec<Region2>,
    /// What of it is still filled over openings (mm²).
    pub filled_over: f64,
    /// The circles it was joined on (indices into those given).
    pub joined: Vec<usize>,
    /// The circles it was not joined on because the flat wall does not reach all the way round
    /// the round wall (indices into those given).
    pub partial: Vec<usize>,
}

/// The tolerance the joints' region booleans close their loops to (mm).
const JOIN_TOLERANCE: f64 = 1e-7;

/// How much of `band` the sheet `shared` covers: the kernel's `band_coverage` of the two
/// intersected.
fn covers(shared: &[Region2], band: &kp::Region2, tol: f64) -> Result<Coverage> {
    let touched = planar_regions_boolean(
        shared,
        &[convert::record_region2(band)],
        BooleanOp::Intersect,
        JOIN_TOLERANCE,
    )?;
    let touched: Vec<kp::Region2> = touched.iter().map(convert::region2).collect();
    kernel_band_coverage(&touched, band, tol).map_err(status)
}

/// A flat sheet `shared` (with `filled`, where it is filled over openings, `filled_over` mm² of
/// them) ended on each of `circles`, on the side the flat wall lies: a plate a tube stands on (or
/// a ring round a tube) reaches in to the circle from outside (`(shared ∪ disc(outer)) −
/// disc(radius)`), the floor of a bore (a cup's bottom) out to it from inside (`(shared −
/// (disc(outer) − disc(inner))) ∪ (disc(radius) − disc(inner))`: only the wall's foot is taken
/// away, so the sheet's other parts are kept, and only the ring from the floor's rim at the bore
/// out to the circle is added, so holes in the floor stay open). What the faces left open of the
/// round wall's foot is the joint's, not an opening filled over. The regions are the kernel's
/// ([`circle_joint_bands`](solidcore::surface::mid_joint::circle_joint_bands)), combined by exact
/// planar booleans ([`planar_regions_boolean`]); `tol` (a length) is how small an area counts as
/// none.
///
/// Only a flat wall that reaches all the way round the round wall is joined to it: the sheet
/// covers the whole band a wall thickness wide beside the wall (outside it for a plate, inside
/// the bore for a floor; [`band_coverage`](solidcore::surface::mid_joint::band_coverage)). A
/// plate the tube stands at the edge of would otherwise gain the tube's foot past its own
/// outline; such a circle is `partial`, and the sheet keeps its own edge there. A circle whose
/// bands the sheet does not touch is neither joined nor partial. Once the sheet is empty the
/// circles left are neither.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a circle that is not finite or whose radii
/// are not ordered, or of a malformed region; those of [`planar_regions_boolean`].
pub fn join_on_circles(
    shared: &[Region2],
    filled: &[Region2],
    filled_over: f64,
    circles: &[JointCircle],
    tol: f64,
) -> Result<CircleJoints> {
    let regions = |x: &[Region2], y: &kp::Region2, op: BooleanOp| {
        planar_regions_boolean(x, &[convert::record_region2(y)], op, JOIN_TOLERANCE)
    };
    let mut out = shared.to_vec();
    let mut left = filled.to_vec();
    let mut joined = Vec::new();
    let mut partial = Vec::new();
    for (i, c) in circles.iter().enumerate() {
        if out.is_empty() {
            break;
        }
        let bands = circle_joint_bands(&KernelJointCircle {
            centre: convert::vec2(c.centre),
            radius: c.radius,
            inner: c.inner,
            outer: c.outer,
        })
        .map_err(status)?;
        let outside = covers(&out, &bands.outside, tol)?;
        let inside = if outside == Coverage::Clear {
            covers(&out, &bands.inside, tol)?
        } else {
            Coverage::Clear
        };
        if outside == Coverage::Part || inside == Coverage::Part {
            partial.push(i);
            continue;
        }
        if outside == Coverage::Whole {
            let closed = regions(&out, &bands.outer_disc, BooleanOp::Union)?;
            out = regions(&closed, &bands.joint_disc, BooleanOp::Subtract)?;
            if !left.is_empty() {
                left = regions(&left, &bands.outer_disc, BooleanOp::Subtract)?;
            }
        } else if inside == Coverage::Whole {
            // Only the wall's foot is taken away: the floor keeps what lies inside the bore, and
            // the sheet's other parts (clear of the band outside the wall, so not this floor) are
            // kept for the circles after.
            let kept = regions(&out, &bands.foot, BooleanOp::Subtract)?;
            // The ring between the floor's rim (the bore) and the circle: the floor's own holes
            // are left as they are.
            out = regions(&kept, &bands.rim, BooleanOp::Union)?;
            if !left.is_empty() {
                left = regions(&left, &bands.foot, BooleanOp::Subtract)?;
            }
        } else {
            continue;
        }
        joined.push(i);
    }
    let filled_over = if joined.is_empty() || filled.is_empty() {
        filled_over
    } else {
        let left: Vec<kp::Region2> = left.iter().map(convert::region2).collect();
        area_left(&left, tol).map_err(status)?
    };
    Ok(CircleJoints {
        shared: out,
        filled_over,
        joined,
        partial,
    })
}

/// The concave corner volume behind a root fillet ([`solidcore::surface::mid_joint::FilletWedge`]).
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
/// ([`solidcore::surface::mid_joint::RootFillet`]).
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

fn kernel_wedge(wedge: &FilletWedge) -> KernelFilletWedge {
    KernelFilletWedge {
        axis_point: vec(wedge.axis_point),
        axis: vec(wedge.axis),
        radius: wedge.radius,
        q_a: vec(wedge.q_a),
        n_a: vec(wedge.n_a),
        v_a: vec(wedge.v_a),
        q_b: vec(wedge.q_b),
        n_b: vec(wedge.n_b),
        v_b: vec(wedge.v_b),
        t_min: wedge.t_min,
        t_max: wedge.t_max,
        end_lo: wedge.end_lo.as_ref().map(plane),
        end_hi: wedge.end_hi.as_ref().map(plane),
    }
}

/// Checks whether a concave cylindrical face is a root fillet between two planar faces along
/// straight tangent edges ([`solidcore::surface::mid_joint::root_fillet`]).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Refused`]) of non-finite inputs, a non-positive radius, a
/// negative tolerance, or a zero-length axis or normal.
#[allow(clippy::too_many_arguments)]
pub fn root_fillet(
    cylinder: &CylinderFace,
    plane_a: &OutwardPlane,
    edge_a: [[f64; 3]; 2],
    plane_b: &OutwardPlane,
    edge_b: [[f64; 3]; 2],
    end_planes: [Option<&OutwardPlane>; 2],
    tol: f64,
) -> Result<Option<RootFillet>> {
    let cyl = KernelCylinder {
        axis_point: vec(cylinder.axis_point),
        axis: vec(cylinder.axis),
        radius: cylinder.radius,
        material_toward_axis: cylinder.material_toward_axis,
    };
    let ea = [vec(edge_a[0]), vec(edge_a[1])];
    let eb = [vec(edge_b[0]), vec(edge_b[1])];
    let e0 = end_planes[0].map(plane);
    let e1 = end_planes[1].map(plane);
    let from_kernel_plane = |p: solidcore::surface::face_pair::OutwardPlane| OutwardPlane {
        point: array(p.point),
        outward: array(p.outward),
    };
    run("mid_joint::root_fillet", |k| {
        Ok(kernel_root_fillet(
            k,
            &cyl,
            &plane(plane_a),
            ea,
            &plane(plane_b),
            eb,
            [e0.as_ref(), e1.as_ref()],
            tol,
        )?
        .map(|rf| {
            let [r0, r1, r2] = rf.span_rays;
            RootFillet {
                sharp_edge: [array(rf.sharp_edge[0]), array(rf.sharp_edge[1])],
                strip_a: [
                    array(rf.strip_a[0]),
                    array(rf.strip_a[1]),
                    array(rf.strip_a[2]),
                    array(rf.strip_a[3]),
                ],
                strip_b: [
                    array(rf.strip_b[0]),
                    array(rf.strip_b[1]),
                    array(rf.strip_b[2]),
                    array(rf.strip_b[3]),
                ],
                probe_a: array(rf.probe_a),
                probe_b: array(rf.probe_b),
                probe_corner: array(rf.probe_corner),
                setback: rf.setback,
                span_rays: [
                    (line(&r0.0), r0.1),
                    (line(&r1.0), r1.1),
                    (line(&r2.0), r2.1),
                ],
                wedge: FilletWedge {
                    axis_point: array(rf.wedge.axis_point),
                    axis: array(rf.wedge.axis),
                    radius: rf.wedge.radius,
                    q_a: array(rf.wedge.q_a),
                    n_a: array(rf.wedge.n_a),
                    v_a: array(rf.wedge.v_a),
                    q_b: array(rf.wedge.q_b),
                    n_b: array(rf.wedge.n_b),
                    v_b: array(rf.wedge.v_b),
                    t_min: rf.wedge.t_min,
                    t_max: rf.wedge.t_max,
                    end_lo: rf.wedge.end_lo.map(from_kernel_plane),
                    end_hi: rf.wedge.end_hi.map(from_kernel_plane),
                },
            }
        }))
    })
}

/// Validates and deduplicates the planar end faces bordering a candidate root fillet's non-tangent
/// edges ([`solidcore::surface::mid_joint::fillet_end_planes`]).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Refused`]) of too many end edges or points, non-finite
/// inputs, a negative tolerance, or a zero-length normal. [`crate::Error::Cancelled`] or
/// [`crate::Error::OutOfFuel`] when the work is stopped while it reads.
pub fn fillet_end_planes(
    ends: &[(OutwardPlane, Vec<[f64; 3]>)],
    tol: f64,
) -> Result<Option<[OutwardPlane; 2]>> {
    run("mid_joint::fillet_end_planes", |k| {
        fillet_end_planes_counts(ends.len(), ends.iter().map(|(_, pts)| pts.len()))?;
        let converted: Vec<(KernelPlane, Vec<Vec3>)> = ends
            .iter()
            .map(|(p, pts)| (plane(p), pts.iter().copied().map(vec).collect()))
            .collect();
        let refs: Vec<(KernelPlane, &[Vec3])> = converted
            .iter()
            .map(|(p, pts)| (*p, pts.as_slice()))
            .collect();
        Ok(kernel_fillet_end_planes(k, &refs, tol)?.map(|[p0, p1]| {
            [
                OutwardPlane {
                    point: array(p0.point),
                    outward: array(p0.outward),
                },
                OutwardPlane {
                    point: array(p1.point),
                    outward: array(p1.outward),
                },
            ]
        }))
    })
}

/// Whether every point in `points` lies inside or on the boundary of `wedge` within `slack`
/// ([`solidcore::surface::mid_joint::fillet_wedge_holds`]).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Refused`]) of too many points, non-finite inputs,
/// negative `slack`, a non-positive radius, inverted span, or zero-length vectors.
pub fn fillet_wedge_holds(wedge: &FilletWedge, points: &[[f64; 3]], slack: f64) -> Result<bool> {
    let w = kernel_wedge(wedge);
    run("mid_joint::fillet_wedge_holds", |_| {
        fillet_wedge_points_count(points.len(), "surface::mid_joint::fillet_wedge_holds")?;
        let pts: Vec<Vec3> = points.iter().copied().map(vec).collect();
        kernel_fillet_wedge_holds(&w, &pts, slack)
    })
}

/// Whether **any** point in `points` lies strictly inside the open interior of `wedge`, separated
/// from its planar wall and end boundaries by more than `margin`
/// ([`solidcore::surface::mid_joint::fillet_wedge_interior`]).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Refused`]) of too many points, non-finite inputs,
/// negative `margin`, a non-positive radius, inverted span, or zero-length vectors.
/// [`crate::Error::Cancelled`] or [`crate::Error::OutOfFuel`] when the work is stopped.
pub fn fillet_wedge_interior(
    wedge: &FilletWedge,
    points: &[[f64; 3]],
    margin: f64,
) -> Result<bool> {
    let w = kernel_wedge(wedge);
    run("mid_joint::fillet_wedge_interior", |k| {
        fillet_wedge_points_count(points.len(), "surface::mid_joint::fillet_wedge_interior")?;
        let pts: Vec<Vec3> = points.iter().copied().map(vec).collect();
        kernel_fillet_wedge_interior(k, &w, &pts, margin)
    })
}

/// Whether a reconstructed root fillet's `sharp_edge` runs parallel to `joint_ends` and overlaps
/// its axial span by more than `tol` ([`solidcore::surface::mid_joint::sharp_edge_meets_joint`]).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Refused`]) of non-finite endpoints or a negative or
/// non-finite tolerance.
pub fn sharp_edge_meets_joint(
    sharp_edge: [[f64; 3]; 2],
    joint_ends: [[f64; 3]; 2],
    tol: f64,
) -> Result<bool> {
    let [s0, s1] = sharp_edge;
    let [j0, j1] = joint_ends;
    run("mid_joint::sharp_edge_meets_joint", |k| {
        kernel_sharp_edge_meets_joint(k, [vec(s0), vec(s1)], [vec(j0), vec(j1)], tol)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_floor_and_a_wall_ending_on_one_line_are_a_corner_through_ops() {
        // An L's two sheets as its joint leaves them: the floor at z = 1 and the wall at x = 1,
        // each with an edge on x = 1, z = 1 from y = 1 to 40. One corner, those ends; the planes
        // square to each other.
        let floor = OutwardPlane {
            point: [0.0, 0.0, 1.0],
            outward: [0.0, 0.0, -1.0],
        };
        let wall = OutwardPlane {
            point: [1.0, 0.0, 0.0],
            outward: [-1.0, 0.0, 0.0],
        };
        let sheets = [
            SheetOnPlane {
                corners: vec![
                    [1.0, 1.0, 1.0],
                    [40.0, 1.0, 1.0],
                    [40.0, 40.0, 1.0],
                    [1.0, 40.0, 1.0],
                ],
                curves: Vec::new(),
                plane: floor,
            },
            SheetOnPlane {
                corners: vec![
                    [1.0, 1.0, 1.0],
                    [1.0, 40.0, 1.0],
                    [1.0, 40.0, 30.0],
                    [1.0, 1.0, 30.0],
                ],
                curves: Vec::new(),
                plane: wall,
            },
        ];
        let line = planes_meeting(&floor, &wall).unwrap().unwrap();
        let got = joint_lines(
            &sheets,
            &[Meeting {
                line,
                sheets: vec![0, 1],
            }],
        )
        .unwrap();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].meet, got[0].sheets.clone()),
            (WallsMeet::Corner, vec![0, 1])
        );
        let [a, b] = got[0].ends;
        let mut ys = [a[1], b[1]];
        ys.sort_by(f64::total_cmp);
        assert!(
            (ys[0] - 1.0).abs() < 1e-12 && (ys[1] - 40.0).abs() < 1e-12,
            "{got:?}"
        );
        assert!(
            [a, b]
                .iter()
                .all(|p| (p[0] - 1.0).abs() < 1e-12 && (p[2] - 1.0).abs() < 1e-12),
            "{got:?}"
        );
        let angle = planes_angle(&floor, &wall).unwrap();
        assert!(angle.square, "{angle:?}");
        // A meeting naming a sheet past those given, or a normal of zero length, is the
        // kernel's refusal: `Error::Refused`, as documented.
        assert!(matches!(
            joint_lines(
                &sheets,
                &[Meeting {
                    line,
                    sheets: vec![2]
                }]
            ),
            Err(crate::Error::Refused { .. })
        ));
        let zero = OutwardPlane {
            point: [0.0, 0.0, 0.0],
            outward: [0.0, 0.0, 0.0],
        };
        assert!(matches!(
            planes_angle(&floor, &zero),
            Err(crate::Error::Refused { .. })
        ));
        // Too many corners (MAX_CORNERS + 1) or too many meetings (MAX_SHEETS + 1) are the
        // kernel's refusal, read from the counts before anything is copied.
        let big = SheetOnPlane {
            corners: vec![[1.0, 1.0, 1.0]; solidcore::surface::mid_joint::MAX_CORNERS + 1],
            curves: Vec::new(),
            plane: floor,
        };
        assert!(joint_lines(&[big], &[]).is_err());
        let many = vec![
            Meeting {
                line,
                sheets: vec![0],
            };
            solidcore::surface::mid_joint::MAX_SHEETS + 1
        ];
        assert!(joint_lines(&sheets, &many).is_err());
        // A wall leaning so its normal is (3, 0, 4) / 5 from the floor's: not square.
        let lean = OutwardPlane {
            point: [0.0, 0.0, 0.0],
            outward: [3.0, 0.0, 4.0],
        };
        assert!(!planes_angle(&floor, &lean).unwrap().square);
    }

    #[test]
    fn a_tubes_halfway_cylinder_meets_a_plates_halfway_plane_in_a_circle_through_ops() {
        let half = OutwardPlane {
            point: [0.0, 0.0, 2.0],
            outward: [0.0, 0.0, 1.0],
        };
        let met = plane_meets_cylinder(&half, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 9.0).unwrap();
        let Some(PlaneCylinder::Ellipse {
            ellipse,
            square,
            tilted,
        }) = met
        else {
            panic!("{met:?}");
        };
        assert!(square && !tilted);
        assert_eq!(ellipse.centre, [0.0, 0.0, 2.0]);
        let frame = Frame {
            origin: [0.0, 0.0, 2.0],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
        };
        let quarters = ellipse_in_frame(&frame, &ellipse).unwrap();
        for q in &quarters {
            // 9 from the centre: 81 squared.
            assert!((q.a[0] * q.a[0] + q.a[1] * q.a[1] - 81.0).abs() < 1e-10);
        }
        let d = along_axis_to_plane(&half, [10.0, 0.0, 4.0], [0.0, 0.0, 1.0]).unwrap();
        assert!(d.is_some_and(|d| (d + 2.0).abs() < 1e-12));
        let p = onto_cylinder([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 9.0, [10.0, 0.0, 4.0]).unwrap();
        assert!((p[0] - 9.0).abs() < 1e-12 && p[1].abs() < 1e-12 && (p[2] - 4.0).abs() < 1e-12);
        assert!(onto_cylinder([0.0; 3], [0.0, 0.0, 1.0], 9.0, [0.0, 0.0, 4.0]).is_err());
        let rib = OutwardPlane {
            point: [0.0, 0.0, 0.0],
            outward: [1.0, 0.0, 0.0],
        };
        let met = plane_meets_cylinder(&rib, [0.0; 3], [0.0, 0.0, 1.0], 9.0).unwrap();
        assert!(matches!(met, Some(PlaneCylinder::Lines(l)) if l.len() == 2));
        // A radius-1 bore tilted 1 in 4096: tilted, and no circle (r·tan θ = 1/4096).
        let bore = OutwardPlane {
            point: [0.0, 0.0, 2.0],
            outward: [0.0, 1.0, 4096.0],
        };
        let met = plane_meets_cylinder(&bore, [0.0; 3], [0.0, 0.0, 1.0], 1.0).unwrap();
        assert!(matches!(
            met,
            Some(PlaneCylinder::Ellipse {
                square: false,
                tilted: true,
                ..
            })
        ));
    }

    /// A clockwise circle of `r` about `c`: a hole.
    fn hole(c: Vec2, r: f64) -> solidcore_record::Loop2 {
        solidcore_record::Loop2 {
            segs: vec![Seg2::Arc {
                center: c,
                radius: r,
                start: 0.0,
                sweep: -std::f64::consts::TAU,
            }],
        }
    }

    fn square(half: f64, holes: Vec<solidcore_record::Loop2>) -> Region2 {
        Region2 {
            outer: solidcore_record::Loop2::polygon(&[
                Vec2::new(-half, -half),
                Vec2::new(half, -half),
                Vec2::new(half, half),
                Vec2::new(-half, half),
            ]),
            holes,
        }
    }

    fn area(regions: &[Region2]) -> f64 {
        regions
            .iter()
            .map(|r| crate::prism::region_area(r).unwrap().value)
            .sum()
    }

    /// A tube of radii 8 and 10 about `c`, joined on its halfway radius 9.
    fn tube(c: Vec2) -> JointCircle {
        JointCircle {
            centre: c,
            radius: 9.0,
            inner: 8.0,
            outer: 10.0,
        }
    }

    #[test]
    fn a_plates_sheet_is_ended_on_the_circle_of_the_tube_it_carries() {
        use std::f64::consts::PI;
        // A plate's sheet 60 x 60 with the bore's hole (radius 8): 3600 - 64 pi, filled over the
        // tube's foot (radii 8 to 10, 36 pi). Joined on radius 9: 3600 - 81 pi, one hole, the
        // foot the joint's.
        let o = Vec2::new(0.0, 0.0);
        let foot = Region2 {
            outer: solidcore_record::Loop2::circle(o, 10.0),
            holes: vec![hole(o, 8.0)],
        };
        let plate = square(30.0, vec![hole(o, 8.0)]);
        let made = join_on_circles(&[plate], &[foot], 36.0 * PI, &[tube(o)], 1e-6).unwrap();
        assert_eq!(
            (made.joined.as_slice(), made.partial.as_slice()),
            (&[0][..], &[][..])
        );
        assert_eq!(made.shared.len(), 1, "{made:?}");
        assert_eq!(made.shared[0].holes.len(), 1, "{made:?}");
        let a = area(&made.shared);
        assert!((a - (3600.0 - 81.0 * PI)).abs() < 1e-9, "{a}");
        assert_eq!(made.filled_over, 0.0, "{made:?}");
    }

    #[test]
    fn a_cups_floor_reaches_out_to_the_circle_and_keeps_its_own_holes() {
        use std::f64::consts::PI;
        // A cup's floor sheet: radius 18 (the bore), a hole of radius 2 at (8, 0). Its wall of
        // radii 18 and 20 is joined on 19: the floor gains the rim 18..19, its hole stays open:
        // 361 pi - 4 pi = 357 pi.
        let o = Vec2::new(0.0, 0.0);
        let floor = Region2 {
            outer: solidcore_record::Loop2::circle(o, 18.0),
            holes: vec![hole(Vec2::new(8.0, 0.0), 2.0)],
        };
        let wall = JointCircle {
            centre: o,
            radius: 19.0,
            inner: 18.0,
            outer: 20.0,
        };
        let made = join_on_circles(&[floor], &[], 0.0, &[wall], 1e-6).unwrap();
        assert_eq!(made.joined, vec![0], "{made:?}");
        let a = area(&made.shared);
        assert!((a - 357.0 * PI).abs() < 1e-9, "{a}");
        assert_eq!(made.shared[0].holes.len(), 1, "{made:?}");
    }

    #[test]
    fn joining_one_cups_floor_keeps_the_other_floor_and_joins_it_too() {
        use std::f64::consts::PI;
        // Two floors of radius 18, about (0, 0) and (100, 0), each in a wall of radii 18 and 20
        // joined on 19. Joining the first must not drop the second: both are kept and both
        // joined, each reaching out to 19: 2 x 361 pi.
        let (a, b) = (Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0));
        let floor = |c: Vec2| Region2 {
            outer: solidcore_record::Loop2::circle(c, 18.0),
            holes: vec![],
        };
        let wall = |c: Vec2| JointCircle {
            centre: c,
            radius: 19.0,
            inner: 18.0,
            outer: 20.0,
        };
        let made =
            join_on_circles(&[floor(a), floor(b)], &[], 0.0, &[wall(a), wall(b)], 1e-6).unwrap();
        assert_eq!(
            (made.joined.as_slice(), made.partial.as_slice()),
            (&[0, 1][..], &[][..]),
            "{made:?}"
        );
        assert_eq!(made.shared.len(), 2, "{made:?}");
        for r in &made.shared {
            let one = area(std::slice::from_ref(r));
            assert!((one - 361.0 * PI).abs() < 1e-9, "{one}");
        }
    }

    #[test]
    fn a_tube_at_a_plates_edge_is_partial_and_the_sheet_keeps_its_edge() {
        use std::f64::consts::PI;
        // The tube at (19, 0): the ring a wall thickness outside it (10 to 12) runs past the
        // plate's edge x = 30. Not joined: partial, the sheet as it was (3600 - 64 pi), and the
        // filled-over area as given. A circle the sheet does not touch at all (at (100, 0)) is
        // neither joined nor partial.
        let c = Vec2::new(19.0, 0.0);
        let plate = square(30.0, vec![hole(c, 8.0)]);
        let made = join_on_circles(
            &[plate],
            &[],
            5.0,
            &[tube(c), tube(Vec2::new(100.0, 0.0))],
            1e-6,
        )
        .unwrap();
        assert_eq!((made.joined.len(), made.partial.as_slice()), (0, &[0][..]));
        let a = area(&made.shared);
        assert!((a - (3600.0 - 64.0 * PI)).abs() < 1e-9, "{a}");
        assert_eq!(made.filled_over, 5.0);
        // Radii out of order are the kernel's refusal.
        let bad = JointCircle {
            inner: 12.0,
            ..tube(c)
        };
        assert!(join_on_circles(&[square(30.0, vec![])], &[], 0.0, &[bad], 1e-6).is_err());
    }

    #[test]
    fn an_l_brackets_leg_is_extended_to_the_joint_line_through_ops() {
        let joint = planes_meeting(
            &OutwardPlane {
                point: [0.0, 1.0, 0.0],
                outward: [0.0, 1.0, 0.0],
            },
            &OutwardPlane {
                point: [1.0, 0.0, 0.0],
                outward: [1.0, 0.0, 0.0],
            },
        )
        .unwrap()
        .unwrap();
        let leg = [
            [2.0, 1.0, 0.0],
            [40.0, 1.0, 0.0],
            [40.0, 1.0, 20.0],
            [2.0, 1.0, 20.0],
        ];
        let EdgeMove::Moved(moved) = move_edge_onto_line(&leg, 3, &joint).unwrap() else {
            panic!("not moved");
        };
        let near = |p: &[f64; 3], x: f64, z: f64| {
            (p[0] - x).abs() < 1e-12 && (p[1] - 1.0).abs() < 1e-12 && (p[2] - z).abs() < 1e-12
        };
        assert!(moved.iter().any(|p| near(p, 1.0, 0.0)), "{moved:?}");
        assert!(moved.iter().any(|p| near(p, 1.0, 20.0)), "{moved:?}");
        assert_eq!(moved.len(), 4);
    }

    #[test]
    fn parallel_planes_have_no_joint_and_nonsense_is_refused() {
        let floor = OutwardPlane {
            point: [0.0, 0.0, 0.0],
            outward: [0.0, 0.0, 1.0],
        };
        let roof = OutwardPlane {
            point: [0.0, 0.0, 3.0],
            outward: [0.0, 0.0, -1.0],
        };
        assert_eq!(planes_meeting(&floor, &roof).unwrap(), None);
        let line = Line {
            point: [f64::NAN, 0.0, 0.0],
            direction: [0.0, 1.0, 0.0],
        };
        let sheet = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
        ];
        assert!(move_edge_onto_line(&sheet, 0, &line).is_err());
    }

    #[test]
    fn a_side_on_its_line_or_one_that_would_fold_is_said_through_ops() {
        // The 4 x 2 sheet's left side (corner 3 to 0, x = 0): on the line x = 0 already, not on
        // x = 5; moved to x = 5 it would turn the top side (corner 2 to 3) round past x = 4.
        let sheet = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
        ];
        let at = |x: f64| Line {
            point: [x, 0.0, 0.0],
            direction: [0.0, 1.0, 0.0],
        };
        assert_eq!(sides_on_line(&sheet, &at(0.0)).unwrap(), vec![3]);
        assert!(sides_on_line(&sheet, &at(5.0)).unwrap().is_empty());
        assert!(matches!(
            sides_on_line(&sheet[..2], &at(0.0)),
            Err(crate::Error::Refused { .. })
        ));
        assert_eq!(
            move_edge_onto_line(&sheet, 3, &at(5.0)).unwrap(),
            EdgeMove::Folds { side: 2 }
        );
        let closed = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
        ];
        assert_eq!(
            move_edge_onto_line(&closed, 1, &at(5.0)).unwrap(),
            EdgeMove::Collapsed { side: 1 }
        );
    }

    #[test]
    fn the_sides_along_an_edge_or_a_line_are_read_through_ops() {
        let sheet = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
        ];
        // The bottom side lies within an edge from x = -1 to 5, either way round; the top side
        // (corner 2 to 3) on the line y = 2.
        let edge = Along::Segment([[5.0, 0.0, 0.0], [-1.0, 0.0, 0.0]]);
        assert_eq!(sides_along(&sheet, &edge, 1e-9).unwrap(), vec![0]);
        let top = Along::Line(Line {
            point: [9.0, 2.0, 0.0],
            direction: [1.0, 0.0, 0.0],
        });
        assert_eq!(sides_along(&sheet, &top, 1e-9).unwrap(), vec![2]);
        let point = Along::Segment([[1.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
        assert!(sides_along(&sheet, &point, 1e-9).unwrap().is_empty());
        // Refused, as the docs say: a two-corner polygon, a negative slack.
        assert!(matches!(
            sides_along(&sheet[..2], &edge, 1e-9),
            Err(crate::Error::Refused { .. })
        ));
        assert!(matches!(
            sides_along(&sheet, &edge, -1.0),
            Err(crate::Error::Refused { .. })
        ));
        // Too many corners: refused on the count, before the corners are copied, by all three.
        let crowd = vec![[0.0, 0.0, 0.0]; solidcore::surface::mid_joint::MAX_CORNERS + 1];
        let line = Line {
            point: [0.0, 0.0, 0.0],
            direction: [1.0, 0.0, 0.0],
        };
        assert!(matches!(
            sides_along(&crowd, &edge, 1e-9),
            Err(crate::Error::Refused { .. })
        ));
        assert!(matches!(
            sides_on_line(&crowd, &line),
            Err(crate::Error::Refused { .. })
        ));
        assert!(matches!(
            move_edge_onto_line(&crowd, 0, &line),
            Err(crate::Error::Refused { .. })
        ));
    }

    /// A record holding only edges: circles of radius 1 about the origin in frame (`x`, `y`), each
    /// with `uses` uses.
    fn circle_edges(edges: &[([f64; 3], [f64; 3], usize)]) -> Brep {
        use solidcore_record::brep::{Edge, EdgeUseRef, Frame as RecordFrame};
        let edge = |(x_axis, y_axis, uses): ([f64; 3], [f64; 3], usize)| Edge {
            curve: Curve::Circle {
                frame: RecordFrame {
                    origin: [0.0, 0.0, 0.0],
                    x_axis,
                    y_axis,
                },
                radius: 1.0,
            },
            nurbs: None,
            interval: [0.0, 6.0],
            vertices: [0, 0],
            tolerance: 1e-7,
            uses: vec![
                EdgeUseRef {
                    face: 0,
                    r#loop: 0,
                    position: 0,
                    upper: false,
                };
                uses
            ],
        };
        Brep {
            version: 1,
            tolerance: 1e-7,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: Vec::new(),
            edges: edges.iter().copied().map(edge).collect(),
            vertices: Vec::new(),
        }
    }

    #[test]
    fn a_sheets_rim_is_checked_whole_against_the_plane_through_ops() {
        // Against z = 0. A circle square to z: 0 off, on the plane at any tolerance. The frame
        // x = (2, 1, 2) / 3, y = (-2, 2, 1) / 3 tilts it: its farthest point lies √5 / 3 =
        // 0.745 off (the kernel's closed form), past 0.72 although its points at every eighth of
        // a turn lie within √2 / 2 = 0.707. An edge of two faces is no rim.
        let floor = OutwardPlane {
            point: [0.0, 0.0, 0.0],
            outward: [0.0, 0.0, 1.0],
        };
        let square = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let third = 1.0 / 3.0;
        let tilted = (
            [2.0 * third, third, 2.0 * third],
            [-2.0 * third, 2.0 * third, third],
        );
        assert!(rim_on_plane(&circle_edges(&[(square.0, square.1, 1)]), &floor, 0.0).unwrap());
        assert!(!rim_on_plane(&circle_edges(&[(square.0, square.1, 2)]), &floor, 0.0).unwrap());
        let tilted_rim = circle_edges(&[(tilted.0, tilted.1, 1)]);
        assert!(!rim_on_plane(&tilted_rim, &floor, 0.72).unwrap());
        assert!(rim_on_plane(&tilted_rim, &floor, 0.75).unwrap());
        assert!(rim_on_plane(
            &circle_edges(&[(tilted.0, tilted.1, 1), (square.0, square.1, 1)]),
            &floor,
            0.72
        )
        .unwrap());
        assert!(rim_on_plane(&tilted_rim, &floor, f64::NAN).is_err());
    }

    #[test]
    fn a_concave_root_fillet_and_its_wedge_round_trip_through_ops() {
        let floor = OutwardPlane {
            point: [0.0, 0.0, 4.0],
            outward: [0.0, 0.0, 1.0],
        };
        let rib = OutwardPlane {
            point: [28.5, 0.0, 10.0],
            outward: [-1.0, 0.0, 0.0],
        };
        let cyl = CylinderFace {
            axis_point: [26.5, 0.0, 6.0],
            axis: [0.0, 1.0, 0.0],
            radius: 2.0,
            material_toward_axis: false,
        };
        let rf = root_fillet(
            &cyl,
            &floor,
            [[26.5, 0.0, 4.0], [26.5, 100.0, 4.0]],
            &rib,
            [[28.5, 0.0, 6.0], [28.5, 100.0, 6.0]],
            [None, None],
            1e-4,
        )
        .unwrap()
        .unwrap();
        assert!((rf.setback - 2.0).abs() < 1e-12);
        assert!(rf
            .span_rays
            .iter()
            .all(|(_, len)| (*len - 100.0).abs() < 1e-12));
        assert!(fillet_wedge_holds(&rf.wedge, &[[28.5, 50.0, 4.0]], 1e-6).unwrap());
        assert!(!fillet_wedge_holds(&rf.wedge, &[[10.0, 50.0, 2.0]], 1e-6).unwrap());
        assert!(!fillet_wedge_interior(&rf.wedge, &[[28.5, 50.0, 4.0]], 1e-4).unwrap());
        assert!(fillet_wedge_interior(&rf.wedge, &[[28.3, 50.0, 4.2]], 1e-4).unwrap());
        let lo = OutwardPlane {
            point: [0.0, 0.0, 0.0],
            outward: [0.0, -1.0, 0.0],
        };
        let hi = OutwardPlane {
            point: [0.0, 100.0, 0.0],
            outward: [0.0, 1.0, 0.0],
        };
        let eps = fillet_end_planes(
            &[
                (lo, vec![[26.5, 0.0, 4.0], [28.5, 0.0, 6.0]]),
                (hi, vec![[26.5, 100.0, 4.0], [28.5, 100.0, 6.0]]),
            ],
            1e-4,
        )
        .unwrap();
        assert!(eps.is_some());
        assert!(sharp_edge_meets_joint(
            rf.sharp_edge,
            [[28.5, 0.0, 2.0], [28.5, 100.0, 2.0]],
            1e-4
        )
        .unwrap());
        assert!(!sharp_edge_meets_joint(
            rf.sharp_edge,
            [[0.0, 50.0, 2.0], [100.0, 50.0, 2.0]],
            1e-4
        )
        .unwrap());
        assert!(matches!(
            root_fillet(
                &cyl,
                &floor,
                [[26.5, 0.0, 4.0], [26.5, 100.0, 4.0]],
                &rib,
                [[28.5, 0.0, 6.0], [28.5, 100.0, 6.0]],
                [None, None],
                -1.0,
            ),
            Err(crate::Error::Refused { .. })
        ));
        assert!(matches!(
            fillet_wedge_holds(&rf.wedge, &[[28.5, 50.0, 4.0]], -1.0),
            Err(crate::Error::Refused { .. })
        ));
        assert!(matches!(
            fillet_wedge_interior(&rf.wedge, &[[28.3, 50.0, 4.2]], -1.0),
            Err(crate::Error::Refused { .. })
        ));
        assert!(matches!(
            fillet_end_planes(&[(lo, vec![[26.5, 0.0, 4.0]])], -1.0),
            Err(crate::Error::Refused { .. })
        ));
        assert!(matches!(
            sharp_edge_meets_joint(rf.sharp_edge, rf.sharp_edge, -1.0),
            Err(crate::Error::Refused { .. })
        ));
    }
}
