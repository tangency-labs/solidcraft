//! A loft that follows a centerline (#20229): between its sections the loft is carried along a
//! chain of lines and arcs like a sweep along its path, each in-between section square to the
//! centerline where the drawn sections are, while it blends from one profile to the next. The
//! centerline only has to cross (or end on) the plane of every section; it need not pass
//! through the profiles.
//!
//! The geometry is solidcore's ([`solidcore_ops::sweep::centerline`]). Here the centerline's
//! segments become its pieces, and the sections are paired as a plain loft pairs them, but as
//! they would lie were the centerline pulled straight: along a bent centerline two sections
//! can face each other, or stand at right angles, and which way each is wound and where each
//! starts is decided in the frame that travels along the centerline, not in space.

use solidcore_ops::sweep::centerline::straightened_planes;
use solidcore_ops::sweep::controlled::Piece;
use solidcore_record::{Loop2, Plane, Vec3};
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::build::PathSeg;
use crate::history::FaceOrigin;
use crate::{KernelError, Result};

/// A centerline segment as solidcore's path piece: a line, or an arc turning the positive way
/// about its axis, or an exact rational spline.
fn piece(seg: &PathSeg) -> Result<Piece> {
    match *seg {
        PathSeg::Line { a, b } => Ok(Piece::Line { a: a.into(), b: b.into() }),
        PathSeg::Arc { a, center, axis, angle } => {
            let (axis, angle) = if angle < 0.0 { (axis * -1.0, -angle) } else { (axis, angle) };
            Ok(Piece::Arc { centre: center.into(), axis: axis.into(), start: a.into(), angle })
        }
        PathSeg::Curve { .. } | PathSeg::Bezier(_) => {
            use solidcore_ops::sweep::Curve;
            match crate::smlib_sweeps::path_curve(seg)? {
                Curve::Nurbs { degree, points, knots } => Ok(Piece::Spline { degree, points, knots }),
                Curve::Line { start, end } => Ok(Piece::Line { a: start, b: end }),
                _ => Err(KernelError::Invalid("a centerline curve needs a line, arc or rational spline representation".into())),
            }
        }
    }
}

/// A loft through `sections` (2…50 closed loops, in order) that follows `centerline`, a chain
/// of lines, arcs and splines meeting tangent that crosses the plane of every section once, in the
/// sections' order. `homogeneous_spacing` as [`crate::LoftShape::homogeneous_spacing`].
pub fn loft_along_centerline(sections: &[(Plane, Loop2)], centerline: &[PathSeg], homogeneous_spacing: bool) -> Result<Body> {
    loft_along_centerline_connected(sections, centerline, homogeneous_spacing, &[], &[])
}

// Pair in the moving frame. Handles use these same planes, but keep the points on the
// original sketch planes for display.
fn straightened(sections: &[(Plane, Loop2)], centerline: &[PathSeg]) -> Result<(Vec<Piece>, Vec<Plane>)> {
    if centerline.is_empty() || centerline.len() > 1000 {
        return Err(KernelError::Invalid("a loft's centerline needs 1…1000 curves".into()));
    }
    let context = |e: String| {
        if centerline.iter().any(|s| matches!(s, PathSeg::Curve { .. } | PathSeg::Bezier(_))) {
            KernelError::Invalid(format!("a spline in a loft's centerline: {e}"))
        } else {
            KernelError::Invalid(e)
        }
    };
    let pieces = centerline.iter().map(piece).collect::<Result<Vec<_>>>()?;
    let planes: Vec<Plane> = sections.iter().map(|(p, _)| *p).collect();
    // A section is at the crossing of its plane nearest its middle (the two ends of a U bend
    // lie in one plane).
    let middles: Vec<[f64; 3]> = sections.iter().map(|(p, l)| p.to_world(l.centroid()).into()).collect();
    let straight = straightened_planes(&pieces, &planes, &middles).map_err(|e| context(e.to_string()))?;
    if straight.len() != sections.len() {
        return Err(KernelError::Invalid("loft sections".into()));
    }
    Ok((pieces, straight))
}

/// Section planes for a centerline loft's connector handles, in the order drawn.
///
/// # Errors
/// A path that cannot locate all sections in order.
pub fn loft_centerline_planes(sections: &[(Plane, Loop2)], centerline: &[PathSeg]) -> Result<Vec<Plane>> {
    straightened(sections, centerline).map(|(_, planes)| planes)
}

/// Match the sections of a centerline loft at the given sketch points. Each flag in
/// `joins` links a piece to the preceding piece of the same drawn curve.
///
/// # Errors
/// As for [`loft_along_centerline`], and a pairing the profile matcher refuses.
pub fn loft_along_centerline_connected(
    sections: &[(Plane, Loop2)],
    centerline: &[PathSeg],
    homogeneous_spacing: bool,
    joins: &[bool],
    connectors: &[Vec<crate::LoftPoint>],
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "loft_along_centerline");
    let (pieces, straight) = straightened(sections, centerline)?;
    let laid: Vec<(Plane, Loop2)> = straight.into_iter().zip(sections).map(|(p, (_, l))| (p, l.clone())).collect();
    // With no manual pairing retain the original piece-by-piece plan, including its seams.
    let (plan, first) = if connectors.is_empty() {
        crate::build::loft_plan(&laid)?
    } else {
        let pins = crate::loft_shape::Pins { connectors, guides: &[] };
        crate::build::loft_plan_by(&laid, Some(joins), pins)?
    };
    // The plan is in the loft's canonical order, which may run from the section given last:
    // each matched section goes back on the plane it was drawn on.
    let last = plan.len().saturating_sub(1);
    let matched = plan
        .into_iter()
        .enumerate()
        .map(|(i, (_, section))| {
            let given = if first == 0 { i } else { last.saturating_sub(i) };
            sections.get(given).map(|(p, _)| (*p, section)).ok_or_else(|| KernelError::Invalid("loft sections".into()))
        })
        .collect::<Result<Vec<_>>>()?;
    crate::smlib_sweeps::loft_centerline(&matched, first, &pieces, homogeneous_spacing)
}

/// [`loft_along_centerline`] as a surface (#7754): the walls of the loft along `centerline`
/// through `sections`, without its two ends. Each wall keeps the history the loft gives it (the
/// section segments it runs between), so a surface loft names its walls as a solid loft does,
/// and faces out of the region the sections bound, as the solid's walls do.
/// `homogeneous_spacing` as [`crate::LoftShape::homogeneous_spacing`].
///
/// # Errors
/// What [`loft_along_centerline`] refuses; a loft whose history does not say which faces are its
/// two ends.
pub fn loft_sheet_along_centerline(sections: &[(Plane, Loop2)], centerline: &[PathSeg], homogeneous_spacing: bool) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "loft_sheet_along_centerline");
    walls_of_loft(&loft_along_centerline(sections, centerline, homogeneous_spacing)?, crate::surfaces::remove_faces)
}

/// The walls of the loft `solid` as a surface, its two ends (told by its history) taken off by
/// `remove_faces` (the router's, for a loft another kernel holds): the step of
/// [`loft_sheet_along_centerline`] after the loft.
///
/// # Errors
/// A loft whose history does not say which faces are its two ends; what `remove_faces` refuses.
pub fn walls_of_loft(solid: &Body, remove_faces: impl FnOnce(&Body, &[usize]) -> Result<Body>) -> Result<Body> {
    let ends: Vec<usize> = solid
        .history()
        .filter(|h| h.faces.len() == solid.face_count())
        .map(|h| h.faces.iter().enumerate().filter(|(_, f)| f.origins.iter().any(|o| matches!(o, FaceOrigin::Cap { .. }))).map(|(i, _)| i).collect())
        .unwrap_or_default();
    if ends.len() != 2 {
        return Err(KernelError::Failed("a surface loft along a centerline: the loft's two end faces could not be told from its walls".into()));
    }
    let sheet = remove_faces(solid, &ends)?;
    // The walls' history over the loft's sections, not over the solid they were taken from.
    let history = crate::boolean_record::through(&sheet, 0, solid.history());
    Ok(sheet.with_checked_history(history, &[]))
}

/// Whether `rail` (a polyline) runs through the middle of every one of `sections` (closed loops
/// on their planes, in loft order) rather than along their outlines (T-5169): solidcore's
/// ([`solidcore_ops::sweep::centerline::rail_through_middles`]). Such a rail cannot guide the
/// loft, as it touches no section, but it is the loft's centerline.
pub fn loft_rail_runs_through_middles(sections: &[(Plane, Loop2)], rail: &[Vec3]) -> bool {
    let rail: Vec<[f64; 3]> = rail.iter().map(|p| (*p).into()).collect();
    solidcore_ops::sweep::centerline::rail_through_middles(sections, &rail)
}
