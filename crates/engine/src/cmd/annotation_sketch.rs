//! The dimensions of ordinary sketches in `annotation.list` and `annotation.check` (RFC 0025 §4.3,
//! #39134): each with a tolerance, or exact, with the faces of the part it is on
//! ([`solidcraft_doc::sketch_pmi`]). `file.export_step` writes the same ones.

use solidcraft_doc::model_ref::Status;
use solidcraft_doc::sketch_pmi::SketchPmi;

use super::annotation::{dimension_text, json};
use super::annotation_check::{kind_of, status_fix};
use super::annotation_coverage::{Recorder, checked};
use super::drawing_dimension::status_words;
use crate::schema::annotation::{CheckFinding, CheckKind, CheckedRecord, ItemResult, ReferenceResult};
use crate::{Result, Session};

/// The design's, or component `component`'s.
fn of(s: &Session, component: Option<u64>) -> impl Iterator<Item = SketchPmi> {
    s.doc.sketch_pmi(&s.model).into_iter().filter(move |d| component.is_none_or(|c| c == d.component))
}

/// What needs attention about `d`, and as which kind of finding.
fn attention(d: &SketchPmi) -> Option<(CheckKind, String)> {
    kind_of(d.on.as_ref().err()?.clone(), "what it measures")
}

/// As `annotation.list` lists them.
pub(super) fn items(s: &Session, component: Option<u64>) -> Result<Vec<ItemResult>> {
    let scale = solidcraft_doc::display_units::unit_scale(&s.doc.units).0;
    of(s, component)
        .map(|d| {
            let faces = d.on.as_ref().map(|on| on.faces()).unwrap_or_default();
            Ok(ItemResult {
                kind: "dimension".into(),
                id: d.dimension.id.clone().into(),
                plane: None,
                sketch: Some(d.sketch),
                component: d.component,
                record: json(&d.dimension)?,
                inspection: None,
                text: d.dimension.kind.value().map(|value| dimension_text(&d.dimension, value, scale)),
                references: faces
                    .into_iter()
                    .map(|f| ReferenceResult { kind: "face".into(), body: f.body.clone(), name: f.name.clone(), path: f.path.clone() })
                    .collect(),
                status: status_words(d.on.as_ref().err().cloned().unwrap_or(Status::Ok)).0.into(),
                attention: attention(&d).map(|(_, why)| why).into_iter().collect(),
                frames: Vec::new(),
                effective: None,
                dry_run: false,
            })
        })
        .collect()
}

/// As `annotation.check` finds what is wrong with them.
pub(super) fn findings(s: &Session, component: Option<u64>, mut report: Option<&mut Recorder>) -> Result<Vec<CheckFinding>> {
    let mut findings = Vec::new();
    for d in of(s, component) {
        let issue = attention(&d);
        if let Some(r) = &mut report {
            r.dimension(s, d.component, None, Some(d.sketch), &d.dimension.id, checked(issue.as_ref().map(|f| f.0))?)?;
        }
        if let Some((kind, why)) = issue {
            let off = "take its tolerance or role off with sketch.dimension_tolerance";
            let fix = match kind {
                CheckKind::Lost => format!("undo the change that took the faces it measures, or {off}"),
                CheckKind::Unmeasurable => format!("dimension what the sketch makes a face of, or {off}"),
                CheckKind::Ambiguous => format!("make the bodies from sketches of their own, or {off}"),
                _ => status_fix(kind, "dimension"),
            };
            let object = CheckedRecord { kind: "dimension".into(), id: d.dimension.id.into() };
            findings.push(CheckFinding { kind, object, plane: None, sketch: Some(d.sketch), component: d.component, why, fix, affects: None });
        }
    }
    Ok(findings)
}
