//! A body's blend faces and their record's definitions, through the modelling layer
//! (`solidcore_ops::blend_definition`): read off the body's faces for its record, and given back to
//! the faces of a body built from a record, rebuilt and their nets certified again. The flat
//! arrays carry only the nets.

use solidcore_record::brep::blend::BlendDefinition;
use solidcore_record::brep::sweep::SweepDefinition;

use super::{Body, with_body};
use crate::{Error, Result};

impl super::dump::Answer for solidcore_ops::Result<Vec<Option<BlendDefinition>>> {}
impl super::dump::Answer for solidcore_ops::Result<()> {}
impl super::dump::Answer for solidcore_ops::Result<Vec<Option<SweepDefinition>>> {}

/// The modelling layer's refusal, as this crate's.
fn refused(e: solidcore_ops::Error) -> Error {
    Error::Solidcore(e.to_string())
}

/// Each face's definition, in the body's face order (the arrays'), where its surface carries one a
/// record keeps.
pub(crate) fn definitions(body: &Body) -> Result<Vec<Option<BlendDefinition>>> {
    with_body("blend_definition::definitions", body, |k, b| Ok(solidcore_ops::blend_definition::definitions(k, b)))?.map_err(refused)
}

/// Give the faces `faces` names (by their index in the body's face order) their definitions back.
pub(crate) fn adopt(body: &Body, faces: &[(usize, &BlendDefinition)]) -> Result<()> {
    with_body("blend_definition::adopt", body, |k, b| Ok(solidcore_ops::blend_definition::adopt(k, b, faces)))?.map_err(refused)
}

/// Each face's screw-sweep definition, in the body's face order (the arrays'), where its surface is
/// a screw-swept wall's net carrying one (`solidcore_ops::sweep_definition::definitions`).
pub(crate) fn sweeps(body: &Body) -> Result<Vec<Option<SweepDefinition>>> {
    with_body("sweep_definition::definitions", body, |k, b| Ok(solidcore_ops::sweep_definition::definitions(k, b)))?.map_err(refused)
}

/// Give the faces `faces` names (by their index in the body's face order) their screw-sweep
/// definitions back; a face whose net a definition does not describe keeps its net alone.
pub(crate) fn adopt_sweeps(body: &Body, faces: &[(usize, &SweepDefinition)]) -> Result<()> {
    with_body("sweep_definition::adopt", body, |k, b| Ok(solidcore_ops::sweep_definition::adopt(k, b, faces)))?.map_err(refused)
}

/// A body with an exact screw face or edges on a screw uses the portable conversion, which
/// retains the construction and the curves' shared sweep owners. Map back to the body's order
/// for the modelling history before releasing its lock.
pub(crate) fn retained_screw_record(body: &Body) -> Result<Option<(solidcore_record::brep::Brep, crate::history::Order, crate::export::Report)>> {
    use crate::history::{Order, Piece};
    use solidcore_record::brep::Curve;

    with_body("sweep_definition::retained_record", body, |k, b| {
        Ok((|| {
            let Some((record, order)) = solidcore_ops::sweep_definition::retained_record(k, b).map_err(Error::Refused)? else {
                return Ok(None);
            };
            let missing = || Error::Record(crate::import::Unsupported::Invalid("a retained screw record with an unmapped edge piece"));
            // The canonical walk may omit an unused entity. History uses MAX for its index.
            let record_faces = order.record_faces();
            let faces = b.face_list().iter().map(|id| record_faces.get(id).map_or(usize::MAX, |&i| i as usize)).collect();
            let record_edges = order.record_edges();
            let edges = b.edge_list().iter().map(|id| record_edges.get(id).map_or(usize::MAX, |&i| i as usize)).collect();
            let native_edges: std::collections::BTreeMap<_, _> = b.edge_list().iter().enumerate().map(|(i, &id)| (id, i)).collect();
            let mut pieces = order
                .pieces(&record)
                .map_err(|_| missing())?
                .into_iter()
                .map(|piece| {
                    Some(Piece {
                        edge: *native_edges.get(&piece.kernel)?,
                        canonical: piece.edge as usize,
                        faces: piece.faces.into_iter().map(|i| i as usize).collect(),
                    })
                })
                .collect::<Option<Vec<_>>>()
                .ok_or_else(missing)?;
            pieces.sort_by_key(|piece| (piece.edge, piece.canonical));
            let report = crate::export::Report {
                nurbs_edges: record.edges.iter().filter(|e| matches!(e.curve, Curve::Spline { .. } | Curve::RationalSpline { .. })).count(),
                split_edges: order.split_edges,
                ..Default::default()
            };
            Ok(Some((record, Order { faces, edges, pieces }, report)))
        })())
    })?
}
