//! A sheet of several pieces thickened piece by piece (not upstream, solidcraft#36824).
//!
//! The executive thickens every face of a sheet at once and tells solid from empty by the
//! regions its merge leaves. Two pieces whose thickened solids meet (two sheets on each other
//! facing apart, side by side, or nearer than the thickness) then lost part of the material, or
//! kept the sheets as faces inside it, and nothing said so. The solid asked for is the union of
//! the pieces' own thickened solids, so where they may meet it is made so. Pieces whose solids
//! lie apart thicken at once as before.

use std::collections::BTreeMap;

use crate::boolean::api_brep::boolean;
use crate::geom::a_object::BooleanOperation;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::query::api_queries::face_bounding_box;
use crate::query::face::p1::proved_bounding_box;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1::faces;
use crate::topology::brep::p3::brep_copy;
use crate::topology::face::p4 as face4;
use crate::topology::{Brep, FaceId, VertexId};
use crate::Result;

use super::by_shell::delete_faces;

/// The faces of `b` in the pieces their shared vertices join, each in face order.
fn pieces(b: &Brep) -> Result<Vec<Vec<FaceId>>> {
    let mut out: Vec<Vec<FaceId>> = Vec::new();
    let mut piece_of: BTreeMap<VertexId, usize> = BTreeMap::new();
    for f in faces(b, None)? {
        let corners = face4::vertices(b, f, None, false, None)?;
        let mut met: Vec<usize> = corners
            .iter()
            .filter_map(|v| piece_of.get(v).copied())
            .collect();
        met.sort_unstable();
        met.dedup();
        let into = met.first().copied().unwrap_or(out.len());
        if into == out.len() {
            out.push(Vec::new());
        }
        // the face joins the pieces it meets into the first of them
        for &from in met.iter().skip(1) {
            let moved = out.get_mut(from).map(std::mem::take).unwrap_or_default();
            if let Some(piece) = out.get_mut(into) {
                piece.extend(moved);
            }
            for at in piece_of.values_mut().filter(|at| **at == from) {
                *at = into;
            }
        }
        if let Some(piece) = out.get_mut(into) {
            piece.push(f);
        }
        piece_of.extend(corners.into_iter().map(|v| (v, into)));
    }
    out.retain(|piece| !piece.is_empty());
    Ok(out)
}

/// How many pieces (faces that share a vertex) the sheet `b` has.
///
/// # Errors
///
/// Those of the topology queries.
pub fn sheet_piece_count(b: &Brep) -> Result<usize> {
    Ok(pieces(b)?.len())
}

/// Each piece of the sheet `b` (faces that share a vertex) as a sheet of its own. Copies `b`
/// once a piece, so ask [`sheet_piece_count`] first where the count alone may do.
///
/// # Errors
///
/// Those of the topology queries, the copies and the face deletion.
pub fn sheet_pieces(k: &mut Kernel, b: &Brep) -> Result<Vec<Brep>> {
    (0..sheet_piece_count(b)?)
        .map(|i| {
            let mut c = brep_copy(k, b)?;
            c.set_editing_enabled(true);
            // (the copy lists its faces in the order of `b`)
            let gone: Vec<FaceId> = pieces(&c)?
                .into_iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .flat_map(|(_, piece)| piece)
                .collect();
            delete_faces(k, &mut c, &gone)?;
            Ok(c)
        })
        .collect()
}

/// Whether `made`, a sheet of `count` pieces thickened at once, is `count` pieces or more, whose
/// boxes lie apart: then no two of the pieces' solids met, and the merge had nothing to lose.
///
/// # Errors
///
/// Those of the topology queries and the faces' boxes.
pub fn thickened_apart(k: &Kernel, made: &Brep, count: usize) -> Result<bool> {
    let made_pieces = pieces(made)?;
    if made_pieces.len() < count {
        return Ok(false);
    }
    let mut scratch = None;
    let mut boxes: Vec<Extent3d> = Vec::new();
    for piece in made_pieces {
        let mut extent: Option<Extent3d> = None;
        for f in piece {
            let plane = made
                .face(f)?
                .surface
                .as_ref()
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
            // a flat face lies within its edges' box; one with no proved box may reach anywhere
            let of_face = if plane {
                Some(face_bounding_box(k, made, f, false)?)
            } else {
                proved_bounding_box(k, made, f, &mut scratch)?
            };
            let Some(of_face) = of_face else {
                return Ok(false);
            };
            extent = Some(extent.map_or(of_face, |e| e.union(&of_face)));
        }
        boxes.extend(extent);
    }
    let tol = made.tolerance();
    Ok(boxes.iter().enumerate().all(|(i, a)| {
        boxes
            .iter()
            .skip(i + 1)
            .all(|other| a.are_disjoint(other, tol))
    }))
}

/// The union of the solids `made`; `None` for none.
///
/// # Errors
///
/// Those of the booleans.
pub fn joined(k: &mut Kernel, made: Vec<Brep>) -> Result<Option<Brep>> {
    let mut made = made.into_iter();
    let Some(mut all) = made.next() else {
        return Ok(None);
    };
    for solid in made {
        all = boolean(k, all, solid, BooleanOperation::Union)?.result;
    }
    Ok(Some(all))
}
