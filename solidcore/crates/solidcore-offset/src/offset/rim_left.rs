//! Not upstream: a thickened wall held to the rim of the sheet it stands on.
//!
//! A one-sided wall stands on the whole sheet, so each rim edge of the sheet is an edge of it. The
//! wall built back from the moved sheet can cut a corner off at the end of a fold whose rims slant
//! (solidcraft#45140): it is a closed solid all the same, and the edge it no longer has is what
//! tells it.

use crate::error::Result;
use crate::kernel::Kernel;
use crate::query::edge::closest_point;
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::topology::{edge, vertex, Brep, EdgeId};

/// Whether `wall`, the flat or curved `sheet` thickened to one side, has left the sheet's rim at the
/// end of a fold: a rim edge at a corner of the sheet where a fold ends, with a vertex of the wall on
/// that corner and no edge of the wall from there along the rim edge.
///
/// # Errors
///
/// A cancellation; those of the topology queries and of the curves' evaluations.
pub fn leaves_the_rim(k: &Kernel, sheet: &Brep, wall: &Brep) -> Result<bool> {
    let bodies = sheet.tolerance().max(wall.tolerance());
    for &corner in sheet.vertex_list() {
        k.check_cancelled("wall_leaves_the_rim")?;
        let mut rims = Vec::new();
        let mut folds = false;
        for e in vertex::edges(sheet, corner, None)? {
            if edge_is_lamina(sheet, e)? {
                rims.push(e);
            } else {
                folds = true;
            }
        }
        if !folds || rims.is_empty() {
            continue;
        }
        let at = vertex::point(sheet, corner)?;
        let mut there = Vec::new();
        for &v in wall.vertex_list() {
            let within = bodies.max(vertex::tolerance(wall, v)?);
            if vertex::point(wall, v)?.distance(at) <= within {
                there.extend(vertex::edges(wall, v, None)?);
            }
        }
        if there.is_empty() {
            continue;
        }
        for rim in rims {
            let mut kept = false;
            for &e in &there {
                // (the wall's edge can be a part of the rim's, or run on past its other end)
                if edge_lies_along(k, wall, e, sheet, rim)?
                    || edge_lies_along(k, sheet, rim, wall, e)?
                {
                    kept = true;
                    break;
                }
            }
            if !kept {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether edge `e` of `b` lies on edge `on` of `other`: its two ends and its middle within the
/// bodies' and the two edges' tolerances of it. An edge without a curve or an end lies on none.
fn edge_lies_along(k: &Kernel, b: &Brep, e: EdgeId, other: &Brep, on: EdgeId) -> Result<bool> {
    let within = b
        .tolerance()
        .max(other.tolerance())
        .max(edge::tolerance(b, e)?)
        .max(edge::tolerance(other, on)?);
    let (Some(curve), Some(start), Some(end), Some(_)) = (
        edge::curve(b, e)?,
        edge::start_vertex(b, e)?,
        edge::end_vertex(b, e)?,
        edge::curve(other, on)?,
    ) else {
        return Ok(false);
    };
    let points = [
        vertex::point(b, start)?,
        curve.evaluate_point(k, edge::interval(b, e)?.mid())?,
        vertex::point(b, end)?,
    ];
    for p in points {
        // (a point that does not drop onto the edge is not on it)
        if closest_point(k, other, on, p)?.is_none_or(|near| near.distance > within) {
            return Ok(false);
        }
    }
    Ok(true)
}
