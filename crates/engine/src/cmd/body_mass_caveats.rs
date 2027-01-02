//! Record and report when a [`solidcraft_doc::Document::body_masses`] entry no longer matches the
//! whole body after a join, pattern join, mirror combine or split (#44914, rule 2).

use solidcraft_doc::{BodyMassCaveat, BodyMassCaveatKind, Document, FeatureKind, ModelState, Operation};
use std::collections::HashSet;

use crate::Session;

/// Update saved caveats after feature `id` builds, and return command text when it is new.
pub(crate) fn refresh(s: &mut Session, id: u64, before: &ModelState, existing: bool, failure: Option<&str>) -> Option<String> {
    if failure.is_some() {
        return None;
    }
    let Some(feature) = s.doc.feature(id).cloned() else { return None };
    let caveats = caveats_for(&s.doc, before, &s.model.state(), &feature);
    s.doc_mut().set_mass_caveats_for_feature(id, caveats);
    if existing {
        None
    } else {
        join_warnings(&s.doc, id)
    }
}

fn join_warnings(doc: &Document, feature: u64) -> Option<String> {
    let messages: Vec<String> = doc.body_mass_caveats.iter().filter(|c| c.feature == feature).map(BodyMassCaveat::warning).collect();
    (!messages.is_empty()).then(|| messages.join("; "))
}

fn material_mass_kg(doc: &Document, state: &ModelState, name: &str) -> Option<f64> {
    let body = state.body(name)?;
    if !body.is_closed() {
        return None;
    }
    let volume = body.measure().ok()?.volume;
    if !(volume.is_finite() && volume > 0.0) {
        return None;
    }
    Some(volume * doc.density(name) * 1e-6)
}

fn caveats_for(doc: &Document, before: &ModelState, after: &ModelState, feature: &solidcraft_doc::Feature) -> Vec<BodyMassCaveat> {
    match &feature.kind {
        FeatureKind::Combine { target, tools, tool_features, operation: Operation::Join, .. } => {
            combine_join(doc, before, after, feature.id, &target.0, tools, tool_features)
        }
        FeatureKind::Pattern { join: true, bodies, pattern, .. } => {
            pattern_join(doc, before, feature.id, bodies, pattern)
        }
        FeatureKind::Mirror { combine: true, bodies, .. } if *combine => mirror_combine(doc, before, feature.id, bodies),
        FeatureKind::Split { body, .. } => split_body(doc, before, after, feature.id, &body.0),
        _ => Vec::new(),
    }
}

fn combine_join(
    doc: &Document,
    before: &ModelState,
    _after: &ModelState,
    feature: u64,
    target: &str,
    tools: &[solidcraft_doc::BodyName],
    tool_features: &[solidcraft_doc::FeatureBodyRef],
) -> Vec<BodyMassCaveat> {
    let mut tool_names: Vec<String> = tools.iter().map(|b| b.0.clone()).collect();
    for r in tool_features {
        tool_names.extend(before.feature_body_names(r.0).into_iter().map(str::to_string));
    }
    tool_names.sort_unstable();
    tool_names.dedup();

    let mut out = Vec::new();
    let mut sum = 0.0;
    let mut any = false;

    if let Some(kg) = doc.body_mass(target) {
        sum += kg;
        any = true;
    } else if let Some(kg) = material_mass_kg(doc, before, target) {
        sum += kg;
        any = true;
    }

    for tool in &tool_names {
        if let Some(kg) = doc.body_mass(tool) {
            if tool != target {
                out.push(BodyMassCaveat {
                    feature,
                    kind: BodyMassCaveatKind::Dropped { from: tool.clone(), into: target.to_string(), given_kg: kg },
                });
            }
        } else if let Some(kg) = material_mass_kg(doc, before, tool) {
            sum += kg;
            any = true;
        }
    }

    if let Some(given) = doc.body_mass(target) {
        if !tool_names.is_empty() {
            let sum_kg = any.then_some(sum).filter(|s| s.is_finite() && *s > given);
            out.push(BodyMassCaveat {
                feature,
                kind: BodyMassCaveatKind::Partial { body: target.to_string(), given_kg: given, sum_kg },
            });
        }
    }
    out
}

fn pattern_join(
    doc: &Document,
    before: &ModelState,
    feature: u64,
    bodies: &[solidcraft_doc::BodyName],
    pattern: &solidcraft_doc::PatternKind,
) -> Vec<BodyMassCaveat> {
    let copies = solidcraft_doc::pattern_matrices(doc, before, pattern).map(|m| m.len().max(1)).unwrap_or(1);
    let mut out = Vec::new();
    for seed in bodies {
        let name = &seed.0;
        let Some(given) = doc.body_mass(name) else { continue };
        out.push(BodyMassCaveat {
            feature,
            kind: BodyMassCaveatKind::Partial {
                body: name.clone(),
                given_kg: given,
                sum_kg: Some(given * copies as f64),
            },
        });
    }
    out
}

fn mirror_combine(doc: &Document, before: &ModelState, feature: u64, bodies: &[solidcraft_doc::BodyName]) -> Vec<BodyMassCaveat> {
    let mut out = Vec::new();
    for seed in bodies {
        let name = &seed.0;
        let Some(given) = doc.body_mass(name) else { continue };
        out.push(BodyMassCaveat {
            feature,
            kind: BodyMassCaveatKind::Partial { body: name.clone(), given_kg: given, sum_kg: Some(given * 2.0) },
        });
    }
    out
}

fn split_body(doc: &Document, before: &ModelState, after: &ModelState, feature: u64, body: &str) -> Vec<BodyMassCaveat> {
    let Some(given) = doc.body_mass(body) else { return Vec::new() };
    let before_names: HashSet<&str> = before.bodies.iter().map(|b| b.name.as_str()).collect();
    let pieces: Vec<String> = after
        .bodies
        .iter()
        .filter(|b| b.feature == feature && b.name != body && !before_names.contains(b.name.as_str()))
        .map(|b| b.name.clone())
        .collect();
    pieces
        .into_iter()
        .map(|piece| BodyMassCaveat {
            feature,
            kind: BodyMassCaveatKind::SplitPiece { body: body.to_string(), piece, given_kg: given },
        })
        .collect()
}