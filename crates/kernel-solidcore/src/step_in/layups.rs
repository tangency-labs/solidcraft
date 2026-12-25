//! The layups a STEP file describes for its composite parts ([`solidcore_step::layups`]), with the
//! bodies the import made of those parts and how the file places them.

use std::collections::HashMap;
use std::sync::Arc;

use solidcore_step::layups;
use solidcraft_kernel_api::import::{LayupBody, PartLayup, ReadLayups};

use super::{ImportedBody, LiveReading, Planned, Reader, check_class, linear_det, p21, step_import_selection_shared_mode};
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
    LiveReading::structure(&mut rd);
    if rd.cancelled || rd.watch.as_ref().is_some_and(|w| w.cancelled()) {
        return Err(crate::watch::cancelled_error("STEP layup"));
    }
    if let Some(index) = body_index {
        rd.plan = std::mem::take(&mut rd.plan).into_iter().skip(index).take(1).collect();
    }
    // Every solid the walk finds is a body, unless one could not be read: then the bodies say
    // which they are.
    let made: Vec<Option<usize>> = if rd.plan.len() == bodies {
        (0..bodies).map(Some).collect()
    } else {
        rd.planned_of(&step_import_selection_shared_mode(text, body_index, closed_surface_models)?.bodies)
    };
    let mut of_part: HashMap<u64, Vec<LayupBody>> = HashMap::new();
    for (index, at) in made.into_iter().enumerate() {
        let Some(batch) = at.and_then(|at| rd.plan.get(at)).and_then(|planned| rd.batches.get(planned.batch)) else { continue };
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

impl Reader {
    /// Which of `plan` each of `bodies`, the import's, was made from: they are in its order.
    fn planned_of(&self, bodies: &[ImportedBody]) -> Vec<Option<usize>> {
        let made = |planned: &Planned, body: &ImportedBody| {
            planned.item == body.source_item && self.batches.get(planned.batch).is_some_and(|b| b.path == body.path && b.instance == body.instance)
        };
        let mut next = 0;
        let mut find = |body: &ImportedBody| {
            let rest = self.plan.get(next..)?;
            let at = next + rest.iter().position(|planned| made(planned, body))?;
            next = at + 1;
            Some(at)
        };
        bodies.iter().map(&mut find).collect()
    }
}
