//! A body handed to another kernel in the neutral model ([`solidcraft_kernel_api::handover`]), for
//! a kernel that does not read solidcore's record: written by the kernel that holds it, read by the
//! one an operation is sent to, and its faces and edges matched to the body's own indices by the
//! ids that cross with it. Nothing is matched by its shape, and what a crossing did not keep is
//! named. The other way round, solidcore reads a body its kernel gives no record of ([`record_of`]).

use solidcore_record::brep::Brep;
use solidcraft_kernel_api::{BackendError, HandedOver, HeldKernel, Imported, Item, Moved, NeutralBody, NotKept};

use crate::body::{Body, RecordCell};
use crate::held::HeldCell;
use crate::{KernelError, Result};

/// A body another kernel read from the neutral model.
pub(crate) struct Crossed {
    /// The body as that kernel holds it, with its id of each face and edge of the original, in the
    /// original's order.
    pub(crate) imported: Imported,
    /// What did not cross whole, by the original's face and edge indices, or by the body read's id
    /// where no original is named for it.
    pub(crate) not_kept: Vec<NotKept>,
    /// What that kernel read a little off, by the same ids.
    pub(crate) moved: Vec<Moved>,
}

/// `body` as `kernel` reads it from the neutral model. `None` where the kernel does not read the
/// model, or the one that holds the body does not write it.
///
/// # Errors
/// The writing or the reading failed or was stopped, or a face or edge of the body is not one face
/// or edge of what was read.
pub(crate) fn crossed(body: &Body, kernel: &dyn HeldKernel) -> Result<Option<Crossed>> {
    let given = match &body.record {
        RecordCell::Held(cell) => match cell.body.to_neutral() {
            Some(given) => by_index(given.map_err(failed)?, cell.numbering_or_why()?)?,
            None => return Ok(None),
        },
        RecordCell::Ready(_) | RecordCell::Moved(_) => crate::neutral::to_neutral(body)?,
    };
    let Some(read) = solidcraft_kernel_api::asked::bypassed(|| kernel.from_neutral(&given)) else { return Ok(None) };
    matched(given, read.map_err(failed)?, body.face_count(), body.edge_count()).map(Some)
}

/// The record solidcore makes of the body `cell` holds, from the neutral model its kernel writes, and
/// what did not cross whole, by the body's indices. `None` where the kernel does not write the model.
/// The kernel may write the model in any order: the record is put in the order of the body's topology
/// ([`crate::own_order`]), whose numbers its history and names use, maybe before this.
///
/// # Errors
/// The writing or the reading failed, or the record is not the body its kernel's topology gives.
pub(crate) fn record_of(cell: &HeldCell) -> Result<Option<(Brep, Vec<NotKept>)>> {
    let Some(given) = cell.body.to_neutral() else { return Ok(None) };
    let given = by_index(given.map_err(failed)?, cell.numbering_or_why()?)?;
    let own = cell.topology().ok_or_else(|| KernelError::Invalid("a body written in the neutral model has no topology".into()))?;
    let read = crate::neutral::from_neutral(&given)?;
    let of = |what: &str, pairs: &[(u64, u64)], count: usize| -> Result<Vec<u32>> {
        let past = |_| KernelError::Invalid(format!("a body read from the neutral model has more {what}s than a record holds"));
        one_each(what, pairs, count)?.into_iter().map(|i| u32::try_from(i).map_err(past)).collect()
    };
    let (faces, edges) = (of("face", &read.faces, own.faces.len())?, of("edge", &read.edges, own.edges.len())?);
    let record = crate::own_order::in_own_order(read.body.record().clone(), own, &faces, &edges)?;
    let mut not_kept = given.not_kept;
    not_kept.extend(read.not_kept);
    Ok(Some((record, not_kept)))
}

/// A kernel's failure to write or read a body, a stop kept as one: it says nothing of the body.
pub(crate) fn failed(e: BackendError) -> KernelError {
    match e.into_kind() {
        e @ BackendError::Cancelled(_) => KernelError::Stopped(e.to_string()),
        e => e.into(),
    }
}

/// `given` with the ids of the kernel that wrote it made the body's own indices.
fn by_index(mut given: NeutralBody, numbering: Option<&crate::topology::Numbering>) -> Result<NeutralBody> {
    let bad = |why: &str| KernelError::Invalid(format!("a body written in the neutral model {why}"));
    let numbering = numbering.ok_or_else(|| bad("has no topology to number its faces by"))?;
    let face = |id: &mut u64| numbering.faces.get(id).map(|&i| *id = u64::from(i)).ok_or_else(|| bad("names a face it does not have"));
    let edge = |id: &mut u64| numbering.edges.get(id).map(|&i| *id = u64::from(i)).ok_or_else(|| bad("names an edge it does not have"));
    given.faces.iter_mut().try_for_each(|(id, _)| face(id))?;
    given.edges.iter_mut().try_for_each(|(id, _)| edge(id))?;
    given.not_kept.iter_mut().try_for_each(|lost| match &mut lost.item {
        Item::Face(id) => face(id),
        Item::Edge(id) => edge(id),
        Item::MadeFace(_) | Item::MadeEdge(_) => Err(bad("names a face or an edge of a body read, and it was only written")),
    })?;
    Ok(given)
}

/// `read` with one id for each of the `faces` and `edges` of the body `given` was written from.
fn matched(given: NeutralBody, read: HandedOver, faces: usize, edges: usize) -> Result<Crossed> {
    let faces = one_each("face", &read.faces, faces)?;
    let edges = one_each("edge", &read.edges, edges)?;
    let mut not_kept = given.not_kept;
    not_kept.extend(read.not_kept);
    Ok(Crossed { imported: Imported { body: read.body, faces, edges }, not_kept, moved: read.moved })
}

/// The new id of each of the `count` originals of `pairs`, in their order: one for each. An
/// operation is asked for by face and by edge, and its history names them again, so a body with one
/// of them in pieces, or gone, is no operand.
fn one_each(what: &str, pairs: &[(u64, u64)], count: usize) -> Result<Vec<u64>> {
    let bad = |why: String| KernelError::Invalid(format!("a body read from the neutral model {why}"));
    let mut ids = vec![None; count];
    for &(from, to) in pairs {
        let slot = usize::try_from(from).ok().and_then(|i| ids.get_mut(i));
        let slot = slot.ok_or_else(|| bad(format!("names {what} {from}, which the original does not have")))?;
        if slot.replace(to).is_some() {
            return Err(bad(format!("has {what} {from} of the original in more than one piece")));
        }
    }
    ids.into_iter().enumerate().map(|(i, id)| id.ok_or_else(|| bad(format!("has no {what} for the original's {what} {i}")))).collect()
}

#[cfg(test)]
mod tests {
    use solidcore_record::Vec3;
    use solidcraft_kernel_api::{DefinitionKind, Item, NotKept, NotKeptReason};

    use super::{by_index, one_each};

    #[test]
    fn a_body_that_was_only_written_names_no_face_or_edge_of_a_body_read() {
        let body = crate::build::box_solid(Vec3 { x: 0.0, y: 0.0, z: 0.0 }, Vec3 { x: 2.0, y: 2.0, z: 2.0 }).unwrap();
        // Its kernel's ids are ten more than the body's own indices.
        let ids = |count: usize| (0..count as u32).map(|i| (u64::from(i) + 10, i)).collect();
        let numbering = crate::topology::Numbering { faces: ids(body.face_count()), edges: ids(body.edge_count()), ..Default::default() };
        let written = |item| {
            let mut given = crate::neutral::to_neutral(&body).unwrap();
            given.faces.iter_mut().for_each(|(id, _)| *id += 10);
            given.edges.iter_mut().for_each(|(id, _)| *id += 10);
            given.not_kept.push(NotKept { item, kind: DefinitionKind::Offset, reason: NotKeptReason::NotCarried });
            by_index(given, Some(&numbering))
        };
        assert_eq!(written(Item::Face(13)).unwrap().not_kept[0].item, Item::Face(3));
        assert_eq!(written(Item::Edge(11)).unwrap().not_kept[0].item, Item::Edge(1));
        for item in [Item::MadeFace(13), Item::MadeEdge(11)] {
            let why = written(item).unwrap_err().to_string();
            assert!(why.contains("of a body read"), "{why}");
        }
    }

    #[test]
    fn each_original_has_one_id_in_its_place() {
        assert_eq!(one_each("face", &[(2, 7), (0, 9), (1, 4)], 3).unwrap(), [9, 4, 7]);
        assert!(one_each("edge", &[], 0).unwrap().is_empty());
        let refused = |pairs: &[(u64, u64)]| one_each("face", pairs, 2).unwrap_err().to_string();
        assert!(refused(&[(0, 1), (1, 2), (1, 3)]).contains("face 1 of the original in more than one piece"));
        assert!(refused(&[(0, 1)]).contains("no face for the original's face 1"));
        assert!(refused(&[(0, 1), (2, 2)]).contains("names face 2, which the original does not have"));
        assert!(refused(&[(0, 1), (u64::MAX, 2)]).contains("which the original does not have"));
    }
}
