//! The layups a STEP file describes for its composite parts ([`solidcore_step::layups`]), with the
//! bodies the import made of those parts and how the file places them.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use solidcore_step::layups;
use solidcraft_kernel_api::import::{LayupBody, PartLayup, ReadLayups};

use super::{LiveReading, Reader, StepNode, check_class, linear_det, p21, retain_step_body, step_import_selection_shared_mode};
use crate::{KernelError, Result};

/// The layups of `text`, a STEP file imported with `body_index` and `closed_surface_models` as
/// `bodies` bodies ([`super::step_import_selection_shared_mode`]). Of a file whose one body was
/// imported, that body's part's only. A file with none reads as an empty [`ReadLayups`], and is
/// not parsed again for it.
///
/// # Errors
/// The text does not parse, or the import was stopped.
pub fn step_read_layups(text: &str, body_index: Option<usize>, closed_surface_models: bool, bodies: usize) -> Result<ReadLayups> {
    let _span = solidcraft_profile::span("kernel", "step_read_layups");
    if !layups::mentioned(text) {
        return Ok(ReadLayups::default());
    }
    let ex = p21::parse(text).map_err(|e| KernelError::Invalid(format!("STEP layup: the file does not read: {e}")))?;
    let stated = layups::read(&ex);
    if stated.is_empty() {
        return Ok(ReadLayups::default());
    }
    let mut rd = Reader::new(Arc::new(ex), 1);
    rd.watch = crate::watch::current();
    rd.index();
    rd.own_representations();
    let mut tree = LiveReading::structure(&mut rd);
    if rd.cancelled || rd.watch.as_ref().is_some_and(|w| w.cancelled()) {
        return Err(crate::watch::cancelled_error("STEP layup"));
    }
    if let Some(index) = body_index {
        rd.plan = std::mem::take(&mut rd.plan).into_iter().skip(index).take(1).collect();
        tree.retain_mut(|node| retain_step_body(node, index));
    }
    // Every solid the walk finds is a body, in its order, unless one could not be read or
    // triangles may stand in for one, which come after all others: then the import says which
    // body it made of which solid.
    let may_stand_in = rd.plan.iter().any(|planned| rd.shown_exactly.contains_key(&planned.item));
    let made: Vec<(usize, usize)> = if rd.plan.len() == bodies && !may_stand_in {
        (0..bodies).map(|index| (index, index)).collect()
    } else {
        let import = step_import_selection_shared_mode(text, body_index, closed_surface_models)?;
        let mut made = Vec::new();
        // A product with nothing in it is not in the import's tree.
        tree.retain(|node| !node.bodies.is_empty() || !node.children.is_empty());
        bodies_made(&tree, &import.tree, &mut made);
        let of_item = |index: usize, at: usize| Some(import.bodies.get(index)?.source_item == rd.plan.get(at)?.item);
        made.retain(|(index, at)| of_item(*index, *at) == Some(true));
        made.sort_unstable();
        made
    };
    let mut of_part: HashMap<u64, Vec<LayupBody>> = HashMap::new();
    for (index, at) in made {
        let Some(batch) = rd.plan.get(at).and_then(|planned| rd.batches.get(planned.batch)) else { continue };
        let Some(part) = batch.owner else { continue };
        let mirrored = linear_det(&batch.m) < 0.0;
        // A mirror alone keeps every length.
        let mut turned = batch.m;
        if mirrored {
            for x in turned.iter_mut().take(3).flatten() {
                *x = -*x;
            }
        }
        of_part.entry(part).or_default().push(LayupBody { index, mirrored, scaled: check_class(&turned).is_some() });
    }
    let mut out = ReadLayups { parts: Vec::new(), not_read: stated.not_read };
    for layup in stated.parts {
        let bodies = layup.part.and_then(|part| of_part.remove(&part)).unwrap_or_default();
        // The other parts of a file are no business of an import of one body.
        if body_index.is_none() || !bodies.is_empty() || layup.part.is_none() {
            out.parts.push(PartLayup { layup, bodies });
        }
    }
    Ok(out)
}

/// Each body of an import with the planned solid it was made of. `planned` is the file's product
/// tree with the planned solids of each product, `made` the import's: the same products, with the
/// bodies made and the places of the solids that gave none.
fn bodies_made(planned: &[StepNode], made: &[StepNode], out: &mut Vec<(usize, usize)>) {
    for (planned, made) in planned.iter().zip(made) {
        let left_out: HashSet<usize> = made.left_out.iter().map(|l| l.at).collect();
        let solids = planned.bodies.iter().enumerate().filter(|(at, _)| !left_out.contains(at)).map(|(_, solid)| *solid);
        out.extend(made.bodies.iter().copied().zip(solids));
        bodies_made(&planned.children, &made.children, out);
    }
}
