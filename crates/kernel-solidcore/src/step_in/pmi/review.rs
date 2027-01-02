//! Text attached to drawn annotations. Keep validation text and literal text separate even
//! when they disagree. Only follow explicit links in this exchange, never match by position.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_kernel_api::step_export::{CalloutEvidence, CalloutText};

use super::super::p21::{self, Entity, Exchange, Param};
use super::{is_callout, is_occurrence, is_requirement};
use crate::{KernelError, Result};

type Links = BTreeMap<u64, Vec<u64>>;

#[derive(Default)]
struct Index {
    parts: Links,
    planes: Links,
    definitions: Links,
    geometry: Links,
    validation: Links,
    occurrences: BTreeSet<u64>,
}

// Charge repeated visits as well as input. A long string, a representation or an occurrence
// can be shared by every callout. Never return a truncated string as a complete reading.
struct Budget {
    links: usize,
    bytes: usize,
}

impl Budget {
    fn visit(&mut self, n: usize) -> Result<()> {
        self.links = self.links.checked_sub(n).ok_or_else(|| KernelError::Invalid("too many STEP annotation links".into()))?;
        Ok(())
    }

    fn copy(&mut self, text: &str) -> Result<String> {
        self.bytes = self.bytes.checked_sub(text.len()).ok_or_else(|| KernelError::Invalid("too much STEP annotation text".into()))?;
        Ok(text.to_owned())
    }
}

fn reference(params: &[Param], index: usize) -> Option<u64> {
    params.get(index)?.as_ref_id()
}

fn members(params: &[Param]) -> impl Iterator<Item = u64> + '_ {
    params.iter().filter_map(Param::as_list).flatten().filter_map(Param::as_ref_id)
}

/// The validation property belongs to the item named by CHARACTERIZED_ITEM_WITHIN_REPRESENTATION.
/// Its representation may also hold counts, which are not readings.
fn validation(ex: &Exchange, p: &[Param], index: &mut Index, budget: &mut Budget) -> Result<()> {
    let Some(property) = reference(p, 0).and_then(|id| ex.get(id)).and_then(|e| e.record("PROPERTY_DEFINITION")) else { return Ok(()) };
    if property.first().and_then(Param::as_str).is_none_or(|s| !s.eq_ignore_ascii_case("pmi validation property")) {
        return Ok(());
    }
    let Some(owner) = reference(property, 2).and_then(|id| ex.get(id)) else { return Ok(()) };
    let Some(params) = owner.record("CHARACTERIZED_ITEM_WITHIN_REPRESENTATION") else { return Ok(()) };
    // A simple owner includes the inherited name and description before the item.
    let Some(item) = reference(params, if owner.is_complex() { 0 } else { 2 }) else { return Ok(()) };
    let Some(rep_id) = reference(p, 1) else { return Ok(()) };
    let Some(rep) = ex.get(rep_id) else {
        budget.visit(1)?;
        index.validation.entry(item).or_default().push(rep_id);
        return Ok(());
    };
    let items = rep.record("REPRESENTATION").unwrap_or(rep.params()).get(1).and_then(Param::as_list).unwrap_or_default();
    budget.visit(items.len())?;
    for id in items.iter().filter_map(Param::as_ref_id) {
        // Keep dangling links for the owning callout, but ignore known non-text items.
        if ex.get(id).is_none_or(|e| equivalent_text(e).is_some()) {
            index.validation.entry(item).or_default().push(id);
        }
    }
    Ok(())
}

fn equivalent_text(e: &Entity) -> Option<&str> {
    let p = e.record("DESCRIPTIVE_REPRESENTATION_ITEM")?;
    let name = e.record("REPRESENTATION_ITEM").unwrap_or(p).first()?.as_str()?;
    name.eq_ignore_ascii_case("equivalent unicode string").then_some(())?;
    p.get(usize::from(!e.is_complex()))?.as_str()
}

fn index(ex: &Exchange, budget: &mut Budget) -> Result<Index> {
    let mut index = Index::default();
    for (&id, entity) in &ex.entities {
        for r in &entity.records {
            let p = &r.params;
            match r.name.as_str() {
                kind if is_callout(kind) => {
                    let parts = index.parts.entry(id).or_default();
                    for member in members(p) {
                        budget.visit(1)?;
                        parts.push(member);
                    }
                }
                kind if is_occurrence(kind) => {
                    index.occurrences.insert(id);
                }
                "ANNOTATION_PLANE" => {
                    for member in p.last().and_then(Param::as_list).into_iter().flatten().filter_map(Param::as_ref_id) {
                        budget.visit(1)?;
                        index.planes.entry(member).or_default().push(id);
                    }
                }
                "GEOMETRIC_ITEM_SPECIFIC_USAGE" => {
                    let usage = entity.record("ITEM_IDENTIFIED_REPRESENTATION_USAGE").unwrap_or(p);
                    if let (Some(aspect), Some(item)) = (reference(usage, 2), reference(usage, 4)) {
                        budget.visit(1)?;
                        index.geometry.entry(aspect).or_default().push(item);
                    }
                }
                kind if kind.starts_with("DRAUGHTING_MODEL_ITEM_ASSOCIATION") => {
                    let usage = entity.record("ITEM_IDENTIFIED_REPRESENTATION_USAGE").unwrap_or(p);
                    if let (Some(definition), Some(item)) = (reference(usage, 2), reference(usage, 4)) {
                        budget.visit(1)?;
                        index.definitions.entry(item).or_default().push(definition);
                    }
                }
                "PROPERTY_DEFINITION_REPRESENTATION" => validation(ex, p, &mut index, budget)?,
                _ => {}
            }
        }
        if index.parts.len() > 10_000 || index.occurrences.len() > 100_000 {
            return Err(KernelError::Invalid("too many STEP callouts or occurrences".into()));
        }
    }
    let parts: BTreeSet<_> = index.parts.values().flatten().copied().collect();
    for &id in index.occurrences.difference(&parts) {
        index.parts.insert(id, vec![id]);
    }
    Ok(index)
}

fn literal(ex: &Exchange, id: u64, out: &mut CalloutEvidence, budget: &mut Budget) -> Result<()> {
    let Some(occurrence) = ex.get(id) else {
        out.missing.push(id);
        return Ok(());
    };
    if !occurrence.records.iter().any(|r| is_occurrence(&r.name)) {
        return Ok(());
    }
    // When REPRESENTATION_ITEM holds the name, STYLED_ITEM has just the style list
    // and the item. Also accept the three-value form with the name inline.
    let styled = occurrence.record("STYLED_ITEM").unwrap_or(occurrence.params());
    let item_index = if occurrence.is_complex() && styled.len() == 2 { 1 } else { 2 };
    let Some(item) = reference(styled, item_index) else { return Ok(()) };
    let Some(e) = ex.get(item) else {
        out.missing.push(item);
        return Ok(());
    };
    if let Some(r) = e.records.iter().find(|r| r.name == "TEXT_LITERAL" || (!e.is_complex() && r.name.starts_with("TEXT_LITERAL_WITH_"))) {
        let at = usize::from(!e.is_complex());
        if let Some(text) = r.params.get(at).and_then(Param::as_str) {
            let placement = reference(&r.params, at + 1);
            if let Some(place) = placement
                && ex.get(place).is_none()
            {
                out.missing.push(place);
            }
            out.texts.push(CalloutText { owner: id, record: item, placement, source: "literal", text: budget.copy(text)? });
        }
    } else if matches!(e.name(), "GEOMETRIC_SET" | "GEOMETRIC_CURVE_SET" | "TESSELLATED_GEOMETRIC_SET")
        && let Some(name) = e.params().first().and_then(Param::as_str)
        && !name.is_empty()
    {
        out.kinds.push(budget.copy(name)?);
    }
    Ok(())
}

fn collect(ex: &Exchange, index: &Index, id: u64, out: &mut CalloutEvidence, budget: &mut Budget) -> Result<()> {
    for &plane in index.planes.get(&id).into_iter().flatten() {
        budget.visit(1)?;
        out.planes.push(plane);
    }
    for &record in index.validation.get(&id).into_iter().flatten() {
        budget.visit(1)?;
        let Some(e) = ex.get(record) else {
            out.missing.push(record);
            continue;
        };
        if let Some(text) = equivalent_text(e) {
            out.texts.push(CalloutText { owner: id, record, placement: None, source: "validation", text: budget.copy(text)? });
        }
    }
    for &record in index.definitions.get(&id).into_iter().flatten() {
        budget.visit(1)?;
        let Some(e) = ex.get(record) else {
            out.missing.push(record);
            continue;
        };
        if is_requirement(e) || e.record("PROPERTY_DEFINITION").and_then(|p| p.first()).and_then(Param::as_str) == Some("semantic text") {
            out.semantic.push(record);
        }
        for &face in index.geometry.get(&record).into_iter().flatten() {
            budget.visit(1)?;
            match ex.get(face) {
                Some(e) if e.has("ADVANCED_FACE") => out.faces.push(face),
                None => out.missing.push(face),
                _ => {}
            }
        }
    }
    Ok(())
}

/// Read a STEP import's drawing evidence on request. The import itself stays passive.
///
/// # Errors
/// A malformed file, ambiguous record numbers or a work limit exceeded.
pub fn step_read_callout_text(text: &str) -> Result<Vec<CalloutEvidence>> {
    p21::check_memory(text.len()).map_err(|why| KernelError::Invalid(String::from(why)))?;
    let ex = p21::parse(text).map_err(KernelError::Invalid)?;
    if !ex.duplicates.is_empty() {
        return Err(KernelError::Invalid("duplicate STEP ids prevent annotation review".into()));
    }
    let mut budget = Budget { links: 200_000, bytes: 4 * 1024 * 1024 };
    let index = index(&ex, &mut budget)?;
    if index.parts.len() > 10_000 {
        return Err(KernelError::Invalid("more than 10000 STEP annotations to review".into()));
    }
    let mut readings = Vec::new();
    for (&item, parts) in &index.parts {
        let Some(e) = ex.get(item) else { continue };
        let p = e.record("REPRESENTATION_ITEM").or_else(|| e.record("DRAUGHTING_CALLOUT")).or_else(|| e.record("STYLED_ITEM")).unwrap_or(e.params());
        let name = budget.copy(p.first().and_then(Param::as_str).unwrap_or_default())?;
        let mut out = CalloutEvidence { item, name, occurrences: parts.clone(), ..CalloutEvidence::default() };
        collect(&ex, &index, item, &mut out, &mut budget)?;
        for &id in parts {
            if id != item {
                collect(&ex, &index, id, &mut out, &mut budget)?;
            }
            literal(&ex, id, &mut out, &mut budget)?;
        }
        for ids in [&mut out.planes, &mut out.faces, &mut out.semantic, &mut out.missing] {
            ids.sort_unstable();
            ids.dedup();
        }
        readings.push(out);
    }
    Ok(readings)
}
