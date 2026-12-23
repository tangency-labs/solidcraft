//! A body's blend faces and their record's definitions, through the modelling layer
//! (`solidcore_ops::blend_definition`): read off the body's faces for its record, and given back to
//! the faces of a body built from a record, rebuilt and their nets certified again. The flat
//! arrays carry only the nets.

use solidcore_record::brep::blend::BlendDefinition;
use solidcore_record::brep::sweep::SweepDefinition;
use solidcore_record::brep::{Brep, Loop, Surface};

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
/// `record` is the body's own record, its faces in that order: a net refused is told with the
/// face's place in it ([`net_refused`]).
pub(crate) fn adopt(body: &Body, record: &Brep, faces: &[(usize, &BlendDefinition)]) -> Result<()> {
    with_body("blend_definition::adopt", body, |k, b| Ok(solidcore_ops::blend_definition::adopt(k, b, faces)))?.map_err(|e| net_refused(e, record))
}

/// [`refused`], a net its definition does not certify told with where the face is (its index is
/// the result's, which nothing shows) and, for an offset, with both distances: the kernel's
/// refusal of one carries the distance it proved, not the one the record states, so its own words
/// said that a net proved within that distance was not.
fn net_refused(e: solidcore_ops::Error, record: &Brep) -> Error {
    let solidcore_ops::Error::DefinitionNotCertified { face, eps } = e else { return refused(e) };
    let at = outline_point(record, face).map(|[x, y, z]| format!(", whose outline passes ({x:.3}, {y:.3}, {z:.3}),")).unwrap_or_default();
    let stated = record.faces.get(face).and_then(|f| match &f.surface {
        Surface::Blend { definition } => match definition.as_ref() {
            BlendDefinition::Offset(offset) => Some(offset.bound),
            _ => None,
        },
        _ => None,
    });
    let why = match stated {
        Some(stated) => format!(": the offset is proved within {eps} mm, and its record states {stated} mm"),
        None => format!(" within {eps}"),
    };
    Error::Solidcore(format!("the definition of face {face}{at} does not certify its net{why}"))
}

/// A point of face `face`'s outline: where its first edge starts.
fn outline_point(record: &Brep, face: usize) -> Option<[f64; 3]> {
    let Some(Loop::Edges { edges }) = record.faces.get(face)?.loops.first() else { return None };
    let [start, _] = record.edges.get(edges.first()?.edge as usize)?.vertices;
    Some(record.vertices.get(start as usize)?.point)
}

/// [`adopt`] for blend faces built with "Certify geometry" off: their definitions taken with their
/// stated bounds and marked, never refused for want of a proof
/// (`solidcore_ops::blend_definition::adopt_unchecked`).
pub(crate) fn adopt_unchecked(body: &Body, faces: &[(usize, &BlendDefinition)]) -> Result<()> {
    with_body("blend_definition::adopt_unchecked", body, |k, b| Ok(solidcore_ops::blend_definition::adopt_unchecked(k, b, faces)))?.map_err(refused)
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
