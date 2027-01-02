//! The exact round edges of a drafted wall's mid-sheet for an application
//! ([`solidcore::surface::mid_outline`]): which closing wall each side of the sheet's polygon
//! comes from ([`sides_of`]), and the loop those walls cut in the halfway plane, circles and
//! ellipses kept exact ([`exact_outline`]). Ops converts the arrays; the kernel computes.

use solidcore::math::Point2;
use solidcore::surface::mid_joint::corner_count;
use solidcore::surface::mid_outline::{
    exact_outline as kernel_exact_outline, sides_of as kernel_sides_of,
    ClosingWall as KernelClosingWall, RimPiece as KernelRimPiece, SharedEdge as KernelSharedEdge,
    SheetOutline as KernelSheetOutline, OUTLINE, SIDES_OF,
};
use solidcore::surface::mid_sheet::Frame as KernelFrame;
use solidcore::Vec3;
use solidcore_convert as convert;
use solidcore_record::Loop2;

use crate::mid_sheet::Frame;
use crate::session::{run, Answer};
use crate::Result;

/// The walls sides come from are no refusal.
impl Answer for Vec<Option<usize>> {}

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
        /// The axis direction (any nonzero length).
        axis: [f64; 3],
        /// The radius.
        radius: f64,
    },
    /// A cone.
    Cone {
        /// The apex.
        apex: [f64; 3],
        /// The axis, pointing from the apex into the cone (any nonzero length).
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
    /// Whether the straight sides stand where they are (joints have placed them), rather than
    /// being taken from the walls where all of those are known.
    pub placed: bool,
}

fn vec(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// Which wall each side of the polygon `corners` comes from, by its first corner's index: the
/// wall of the nearest of `rims` the whole side lies on within `slack`; `None` for a side on
/// none. A side no longer than `slack` is taken with the one before it.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of fewer than three or too many corners, a
/// point that is not finite, or a slack that is negative or not finite.
pub fn sides_of(corners: &[[f64; 2]], rims: &[RimPiece], slack: f64) -> Result<Vec<Option<usize>>> {
    run("mid_outline::sides_of", |_| {
        // The count first: nothing too large is copied before the kernel would refuse it.
        corner_count(SIDES_OF, corners.len())?;
        let corners: Vec<Point2> = corners.iter().copied().map(Point2::from_array).collect();
        let rims: Vec<KernelRimPiece> = rims
            .iter()
            .map(|r| KernelRimPiece {
                from: Point2::from_array(r.from),
                to: Point2::from_array(r.to),
                wall: r.wall,
            })
            .collect();
        kernel_sides_of(&corners, &rims, slack)
    })
}

/// The exact loop of `outline` in the plane of `frame`: every stretch of it that comes from a
/// cylinder or a cone of `walls` is that wall's section, a circular arc or an ellipse's exact
/// arcs, ending where the edges in `edges` cross the plane or on the straight side beside it; an
/// outline of flat walls alone, not placed, runs through the points their edges cross it at.
/// `None` when nothing is replaced, so the polygon is all that is known.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of fewer than three or too many corners, a
/// side for each corner missing, a wall that is not given, or values that are not finite.
pub fn exact_outline(
    frame: &Frame,
    walls: &[ClosingWall],
    edges: &[SharedEdge],
    outline: &SheetOutline<'_>,
) -> Result<Option<Loop2>> {
    run("mid_outline::exact_outline", |k| {
        corner_count(OUTLINE, outline.corners.len())?;
        let frame = KernelFrame {
            origin: vec(frame.origin),
            x: vec(frame.x),
            y: vec(frame.y),
        };
        let walls: Vec<KernelClosingWall> = walls
            .iter()
            .map(|w| match *w {
                ClosingWall::Flat => KernelClosingWall::Flat,
                ClosingWall::Round {
                    axis_point,
                    axis,
                    radius,
                } => KernelClosingWall::Round {
                    axis_point: vec(axis_point),
                    axis: vec(axis),
                    radius,
                },
                ClosingWall::Cone {
                    apex,
                    axis,
                    half_angle,
                } => KernelClosingWall::Cone {
                    apex: vec(apex),
                    axis: vec(axis),
                    half_angle,
                },
            })
            .collect();
        let edges: Vec<KernelSharedEdge> = edges
            .iter()
            .map(|e| KernelSharedEdge {
                walls: e.walls,
                ends: e.ends.map(vec),
            })
            .collect();
        let corners: Vec<Point2> = outline
            .corners
            .iter()
            .copied()
            .map(Point2::from_array)
            .collect();
        let outline = KernelSheetOutline {
            corners: &corners,
            sides: outline.sides,
            placed: outline.placed,
        };
        Ok(kernel_exact_outline(k, &frame, &walls, &edges, &outline)?
            .map(|l| convert::record_loop2(&l)))
    })
}
