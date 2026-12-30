//! On-demand review of what the file says about a drawn annotation (#36627). Never infer
//! a requirement from a name, a face link, a number or a stroke. No path here creates one.

use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_doc::FeatureKind;
use solidcraft_kernel::api::step_export::CalloutEvidence;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::annotation_review::{Reading, ReviewParams, ReviewResult, ReviewState, SourceText};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const READ: &str = "annotation.graphics.read";
const CONTRACT: TypedContract<ReviewParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(READ, "Review Drawn PMI Text", crate::checked!("annotation.graphics.read", read))
    .icon("list")
    .noundo()
    .read_only()
    .doc_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<ReviewResult>)
    .params("feature: Import id from file.insert_step, items?: [STEP callout ids] (default all), search?: substring of text, name or kind → readings with source texts, occurrences, plane and face records, semantic links, state and reasons. Linked items already have data. Check all other readings against the drawing before entering any requirement. Read-only.")];

fn read(s: &mut Session, p: &Value) -> Result<Value> {
    let ReviewParams { feature, items, search } = crate::schema::read(READ, p)?;
    if items.as_ref().is_some_and(|ids| ids.len() > 10_000) {
        return Err(bad(READ, "choose at most 10000 STEP annotations"));
    }
    let selection = items.map(|ids| ids.into_iter().collect::<BTreeSet<_>>());
    let query = search.as_deref().unwrap_or_default().to_lowercase();
    let doc = s.design_document();
    let Some(FeatureKind::Import { step, .. }) = doc.feature(feature).map(|f| &f.kind) else {
        return Err(bad(READ, "feature must name a STEP import"));
    };
    if step.is_empty() {
        return Err(bad(READ, "this import has no STEP text to review"));
    }
    let evidence = solidcraft_kernel::step_read_callout_text(step).map_err(|e| bad(READ, e.to_string()))?;
    if let Some(ids) = &selection {
        let known: BTreeSet<_> = evidence.iter().map(|e| e.item).collect();
        if let Some(id) = ids.difference(&known).next() {
            return Err(bad(READ, format!("no drawn annotation #{id} in import {feature}")));
        }
    }
    let readings = evidence
        .into_iter()
        .filter(|e| selection.as_ref().is_none_or(|ids| ids.contains(&e.item)))
        .filter(|e| {
            query.is_empty()
                || e.name.to_lowercase().contains(&query)
                || e.kinds.iter().any(|name| name.to_lowercase().contains(&query))
                || e.texts.iter().any(|t| t.text.to_lowercase().contains(&query))
        })
        .map(review)
        .collect();
    serde_json::to_value(ReviewResult { feature, readings }).map_err(EngineError::from)
}

// Empty first frame compartment, explicit placeholders or an undecoded Part 21 escape.
// Other text also needs checking. There is deliberately no "verified" state.
fn unknown_symbol(text: &str) -> bool {
    text.contains(['\u{fffd}', '▯', '□', '?']) || text.starts_with(r"FCF\w\w") || text.contains(r"\X2\") || text.contains(r"\X4\")
}

fn review(e: CalloutEvidence) -> Reading {
    let texts: Vec<_> = e
        .texts
        .into_iter()
        .map(|t| SourceText { owner: t.owner, record: t.record, placement: t.placement, source: t.source.into(), text: t.text })
        .collect();
    let mut reasons = Vec::new();
    if texts.is_empty() || texts.iter().any(|t| t.text.trim().is_empty()) {
        reasons.push("missing_text".into());
    }
    if texts.iter().any(|t| unknown_symbol(&t.text)) {
        reasons.push("unknown_symbol".into());
    }
    // Differences may be separate rows. Never choose one, combine them or change a sign.
    if texts.windows(2).any(|pair| pair[0].text != pair[1].text) {
        reasons.push("different_texts".into());
    }
    if !e.missing.is_empty() {
        reasons.push("missing_record".into());
    }
    let state = if !e.semantic.is_empty() {
        reasons.push("linked_data".into());
        ReviewState::Linked
    } else if reasons.is_empty() {
        ReviewState::Check
    } else {
        ReviewState::Unknown
    };
    if e.planes.len() != 1 {
        reasons.push("check_plane".into());
    }
    if e.semantic.is_empty() {
        reasons.push("confirm_target_and_units".into());
    }
    Reading {
        item: e.item,
        name: e.name,
        occurrences: e.occurrences,
        kinds: e.kinds,
        texts,
        planes: e.planes,
        faces: e.faces,
        semantic: e.semantic,
        missing: e.missing,
        state,
        reasons,
    }
}
