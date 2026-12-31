//! Partition a solid by planes and replay a choice of one connected piece.

use super::{
    ModelBody, ModelState, Traced, body_world, construction_planes_in_frame, construction_state, half_space_traced, placed_plane,
    plane_reads_geometry, square_to_axes,
};
use crate::{DocError, Document, Feature, MAX_PLANE_TRIM_PLANES, PlaneTrim, PlaneTrimPiece, Position, Result, expr, lineage::Lineage};
use cad_values::Vec3;
use solidcraft_kernel::PointClass;
use std::collections::BTreeMap;

const MAX_PIECES: usize = 256;

pub(super) struct Cell {
    sides: Vec<bool>,
    parts: Vec<Traced>,
}

pub(super) fn cells(
    doc: &Document,
    vals: &BTreeMap<String, expr::Value>,
    st: &ModelState,
    component: u64,
    body: &ModelBody,
    trim: &PlaneTrim,
) -> Result<Vec<Cell>> {
    if trim.planes.is_empty() || trim.planes.len() > MAX_PLANE_TRIM_PLANES {
        return Err(DocError::Invalid(format!("a plane trim needs between 1 and {MAX_PLANE_TRIM_PLANES} planes")));
    }
    if let Some(piece) = &trim.keep_piece
        && (piece.sides.len() != trim.planes.len() || piece.at.is_some_and(|p| !p.0.is_finite()))
    {
        return Err(DocError::Invalid("invalid piece selector for the trimming planes".into()));
    }
    if body.is_surface() || body.body.is_mesh() {
        return Err(DocError::Invalid("trimming with planes requires a solid body".into()));
    }

    let source = doc.component_transform(component);
    let target = body_world(doc, body);
    let to_body = if source == target {
        None
    } else {
        let inverse = crate::mat_inverse(&target).ok_or_else(|| DocError::Invalid("the trim body has a singular placement".into()))?;
        Some(crate::mat_mul(&inverse, &source))
    };
    let geometry = trim.planes.iter().any(plane_reads_geometry).then(|| construction_state(doc, st, component)).transpose()?;
    let mut cells = vec![(Vec::new(), body.traced())];
    for (index, reference) in trim.planes.iter().enumerate() {
        let frame = if plane_reads_geometry(reference) { geometry.as_deref().unwrap_or(st) } else { st };
        let reference = construction_planes_in_frame(doc, st, component, reference)?;
        let plane = doc.resolve_plane_in(vals, &reference, 0, component, Some(frame))?;
        let plane = match &to_body {
            Some(matrix) => placed_plane(matrix, &plane)?,
            None => plane,
        };
        let plane = square_to_axes(&plane);
        let cap = format!("section-{}", index + 1);
        let mut next = Vec::new();
        for (sides, before) in cells {
            for positive in [true, false] {
                if let Some(after) = half_space_traced(&before, &plane, positive, &cap)? {
                    if next.len() == MAX_PIECES {
                        return Err(too_many_pieces());
                    }
                    let mut sides = sides.clone();
                    sides.push(positive);
                    next.push((sides, after));
                }
            }
        }
        cells = next;
    }
    if cells.len() < 2 {
        return Err(DocError::Invalid("the trimming planes do not split the body".into()));
    }

    let mut count = 0;
    cells
        .into_iter()
        .filter(|(sides, _)| trim.keep_piece.as_ref().is_none_or(|piece| &piece.sides == sides))
        .map(|(sides, cell)| {
            count += cell.body.material_region_count();
            if count > MAX_PIECES {
                return Err(too_many_pieces());
            }
            let lumps = cell.body.lumps()?;
            let parts = if lumps.len() == 1 {
                vec![cell]
            } else {
                let lineages = Lineage::lumps(&cell.body, cell.lineage.as_ref(), &lumps);
                lumps.into_iter().zip(lineages).map(|(body, lineage)| Traced { body, lineage, recipe: cell.recipe }).collect()
            };
            Ok(Cell { sides, parts })
        })
        .collect()
}

fn too_many_pieces() -> DocError {
    DocError::Invalid(format!("a plane trim can produce at most {MAX_PIECES} pieces"))
}

pub(super) fn preview_pieces(cells: Vec<Cell>) -> Result<(Vec<Traced>, Vec<PlaneTrimPiece>)> {
    let mut parts = Vec::new();
    let mut pieces = Vec::new();
    for Cell { sides, parts: cell_parts } in cells {
        for index in 0..cell_parts.len() {
            let at = if cell_parts.len() == 1 { None } else { Some(piece_witness(&cell_parts, index)?) };
            pieces.push(PlaneTrimPiece { sides: sides.clone(), at });
        }
        parts.extend(cell_parts);
    }
    Ok((parts, pieces))
}

/// The piece of `source` that Split Body `f` keeps, and what to store of it for later rebuilds. Of several
/// pieces on the chosen sides it is the one that was at the saved point when it was picked, or where that
/// is not recorded the one there now.
pub(super) fn retain(
    cells: Vec<Cell>,
    piece: &PlaneTrimPiece,
    source: &ModelBody,
    before: &ModelState,
    f: &Feature,
) -> Result<(Traced, Option<Vec<(u64, String)>>)> {
    if let Some(cell) = cells.into_iter().next() {
        let index = match piece.at {
            Some(at) => match crate::lineage::picked_split_piece(&cell.parts, source, before, f) {
                Some(index) => Some(index),
                None => unique_piece_at(&cell.parts, at.0)?,
            },
            None if cell.parts.len() == 1 => Some(0),
            None => None,
        };
        if let Some(index) = index {
            let record = piece.at.and_then(|_| crate::lineage::trim_pick_record(&cell.parts, source, before, index));
            if let Some(part) = cell.parts.into_iter().nth(index) {
                return Ok((part, record));
            }
        }
    }
    Err(DocError::Invalid("the selected trim piece can no longer be identified".into()))
}

/// Try the exact bounds' centre for a point clear of the boundary. An exact vertex is also
/// sufficient when only one piece contains it, even when the centre falls outside the material.
fn piece_witness(parts: &[Traced], index: usize) -> Result<Position> {
    if let Some(part) = parts.get(index) {
        let body = &part.body;
        if let Ok(bounds) = body.exact_bounds() {
            let centre = bounds.center();
            if unique_piece_at(parts, centre)? == Some(index) {
                return Ok(Position(centre));
            }
        }
        for vertex in (0..body.vertex_count()).filter_map(|i| body.vertex_point(i)) {
            if unique_piece_at(parts, vertex)? == Some(index) {
                return Ok(Position(vertex));
            }
        }
        // A seam can have no unique vertex. Try centres integrated from the exact trimmed faces.
        for face in 0..body.face_count() {
            if let Ok(Some((_, centre))) = body.face_centroid(face)
                && unique_piece_at(parts, centre)? == Some(index)
            {
                return Ok(Position(centre));
            }
        }
    }
    Err(DocError::Invalid("a trim piece could not be distinguished from the other pieces on the same sides".into()))
}

fn unique_piece_at(parts: &[Traced], point: Vec3) -> Result<Option<usize>> {
    let mut found = None;
    for (index, part) in parts.iter().enumerate() {
        if part.body.classify_point(point)? != PointClass::Outside && found.replace(index).is_some() {
            return Ok(None);
        }
    }
    Ok(found)
}
