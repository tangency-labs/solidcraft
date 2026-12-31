//! Partition a solid by planes and replay a choice of one connected piece.

use super::{
    ModelBody, ModelState, Traced, body_world, construction_planes_in_frame, construction_state, half_space_traced, placed_plane,
    plane_reads_geometry, square_to_axes,
};
use crate::lineage::{Lineage, SplitCut, split_pick};
use crate::{DocError, Document, Feature, MAX_PLANE_TRIM_PLANES, PlaneTrim, PlaneTrimPiece, Position, Result, expr};
use cad_values::Vec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{Body, PointClass};
use std::collections::BTreeMap;

const MAX_PIECES: usize = 256;

pub(super) struct Cell {
    sides: Vec<bool>,
    parts: Vec<Traced>,
}

/// The parts of `body` between the planes of `trim`, and which way each plane looks in the frame of the body.
pub(super) fn cells(
    doc: &Document,
    vals: &BTreeMap<String, expr::Value>,
    st: &ModelState,
    component: u64,
    body: &ModelBody,
    trim: &PlaneTrim,
) -> Result<(Vec<Cell>, Vec<Vec3>)> {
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
    let mut looks = Vec::with_capacity(trim.planes.len());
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
        looks.push(plane.normal());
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
    let cells = cells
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
        .collect::<Result<Vec<_>>>()?;
    Ok((cells, looks))
}

fn too_many_pieces() -> DocError {
    DocError::Invalid(format!("a plane trim can produce at most {MAX_PIECES} pieces"))
}

pub(super) fn preview_pieces(cells: Vec<Cell>) -> Result<(Vec<Traced>, Vec<PlaneTrimPiece>)> {
    let mut parts = Vec::new();
    let mut pieces = Vec::new();
    for Cell { sides, parts: cell_parts } in cells {
        let bodies = bodies(&cell_parts);
        for index in 0..bodies.len() {
            let at = if bodies.len() == 1 { None } else { Some(piece_witness(&bodies, index, None)?) };
            pieces.push(PlaneTrimPiece { sides: sides.clone(), at });
        }
        parts.extend(cell_parts);
    }
    Ok((parts, pieces))
}

/// The piece of `source` that Split Body `f` keeps, and what to store of it for later rebuilds. Of several
/// pieces on the chosen sides it is the one picked by the saved point ([`crate::lineage::split_pick`]). Where
/// nothing tells which one that is, the split fails: the others are cut away, so none is taken in its place.
pub(super) fn retain(
    cells: Vec<Cell>,
    looks: Vec<Vec3>,
    piece: &PlaneTrimPiece,
    source: &ModelBody,
    before: &ModelState,
    f: &Feature,
) -> Result<(Traced, Option<Vec<(u64, String)>>)> {
    let lost = || DocError::Invalid("the selected trim piece can no longer be identified".into());
    let cell = cells.into_iter().next().ok_or_else(lost)?;
    let (index, record) = match piece.at {
        Some(at) => {
            let cut = SplitCut::by_planes(cell.parts.iter().map(|_| piece.sides.as_slice()), looks);
            split_pick(&cell.parts, &cut, source, before, f, |_| unique_piece_at(&bodies(&cell.parts), at.0)?.ok_or_else(lost))?
        }
        None if cell.parts.len() == 1 => (0, None),
        None => return Err(lost()),
    };
    let part = cell.parts.into_iter().nth(index).ok_or_else(lost)?;
    Ok((part, record))
}

impl ModelState {
    /// What Keep One Piece offers while Split Body `id` is edited, this being the model with all its pieces: they
    /// are [`ModelState::plane_trim_pieces`], with the place of the one that is `kept`. That is the body the
    /// same edit leaves with the selector `saved`, or `None` where it fails with it.
    ///
    /// The saved point doesn't tell that piece. After a change of size it can lie in another one, or even be the
    /// point the other one is offered with. Sent again it means the piece the split has kept so far (#45358), so
    /// the other one gets a different point here, and can be picked.
    pub fn edited_trim_pieces(
        &self,
        id: u64,
        saved: &PlaneTrimPiece,
        kept: Option<&ModelBody>,
    ) -> Result<(Vec<(String, PlaneTrimPiece)>, Option<usize>)> {
        let mut pieces = self.plane_trim_pieces.get(&id).cloned().unwrap_or_default();
        let beside: Vec<(usize, &Body)> = pieces
            .iter()
            .enumerate()
            .filter(|(_, (_, piece))| piece.sides == saved.sides)
            .filter_map(|(place, (name, _))| Some((place, &self.body(name)?.body)))
            .collect();
        let bodies: Vec<&Body> = beside.iter().map(|(_, body)| *body).collect();
        let mut found = None;
        for (index, (place, _)) in beside.iter().enumerate() {
            let Some((_, piece)) = pieces.get_mut(*place) else { continue };
            let is_kept = match (kept, piece.at) {
                (Some(kept), Some(point)) => kept.body.classify_point(point.0)? != PointClass::Outside,
                (kept, None) => kept.is_some(),
                (None, Some(_)) => false,
            };
            if is_kept {
                found = Some(*place);
            } else if let Some(taken) = saved.at.filter(|_| *piece == *saved) {
                piece.at = Some(piece_witness(&bodies, index, Some(taken.0))?);
            }
        }
        Ok((pieces, found))
    }
}

fn bodies(parts: &[Traced]) -> Vec<&Body> {
    parts.iter().map(|part| &part.body).collect()
}

/// A point that only the piece at `index` contains, other than `taken`. Try the exact bounds' centre for a point
/// clear of the boundary. An exact vertex is also sufficient when only one piece contains it, even when the
/// centre falls outside the material.
fn piece_witness(parts: &[&Body], index: usize, taken: Option<Vec3>) -> Result<Position> {
    let tells = |point: Vec3| -> Result<bool> { Ok(taken != Some(point) && unique_piece_at(parts, point)? == Some(index)) };
    if let Some(body) = parts.get(index) {
        if let Ok(bounds) = body.exact_bounds() {
            let centre = bounds.center();
            if tells(centre)? {
                return Ok(Position(centre));
            }
        }
        for vertex in (0..body.vertex_count()).filter_map(|i| body.vertex_point(i)) {
            if tells(vertex)? {
                return Ok(Position(vertex));
            }
        }
        // A seam can have no unique vertex. Try centres integrated from the exact trimmed faces.
        for face in 0..body.face_count() {
            if let Ok(Some((_, centre))) = body.face_centroid(face)
                && tells(centre)?
            {
                return Ok(Position(centre));
            }
        }
    }
    Err(DocError::Invalid("a trim piece could not be distinguished from the other pieces on the same sides".into()))
}

fn unique_piece_at(parts: &[&Body], point: Vec3) -> Result<Option<usize>> {
    let mut found = None;
    for (index, body) in parts.iter().enumerate() {
        if body.classify_point(point)? != PointClass::Outside && found.replace(index).is_some() {
            return Ok(None);
        }
    }
    Ok(found)
}
