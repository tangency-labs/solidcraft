//! Which sections of a design saved by 0.69.0 to 0.73.0 were made before sections were exact.
//!
//! Such a design doesn't say ([`SectionReading::Unsettled`]), but what is built on the section does,
//! with the body as it was saved: an offset or a picked profile needs the circle of an old link, of a
//! cylinder cut at a slant, and the exact section doesn't have it. An edit of the body or of those steps
//! can hide that, so the answer is stored in the design before its first edit (#40999).
//!
//! A section saved before its curves kept the names of their faces gets those here too, while the body
//! still has the size it was saved with (#43660).

use std::sync::Arc;

use solidcraft_doc::{Document, Model};
use solidcraft_sketch::{Link, LinkKind, SectionReading, Sketch};

use super::{sketch_project, sketch_store};
use crate::{Session, feature_sketch};

fn has_unsettled(sketch: &Sketch) -> bool {
    sketch.links.iter().any(|link| link.section == SectionReading::Unsettled)
}

fn is_unnamed(link: &Link) -> bool {
    link.kind == LinkKind::Intersect && !link.lost && link.curve_edges.is_empty()
}

fn has_unnamed(sketch: &Sketch) -> bool {
    sketch.links.iter().any(is_unnamed)
}

/// The face names that `now`, `saved` as its design is evaluated, has for the sections `saved` keeps
/// without them: by link, in the order of its curves. Only for a link that still has the same curves
/// in the same order, since a name on another curve would move what is built on it.
fn faces_learned(saved: &Sketch, now: &Sketch) -> Vec<(String, Vec<String>)> {
    let curves = |sketch: &Sketch, link: &str| -> Vec<String> {
        sketch.link_curves(link).into_iter().filter_map(|i| sketch.curves.get(i)).map(|curve| curve.id.clone()).collect()
    };
    let learned = |link: &Link| {
        let faces = &now.link(&link.id).filter(|now| !now.lost)?.curve_edges;
        let held = curves(saved, &link.id);
        let known = faces.iter().any(|name| !name.is_empty()) && faces.len() == held.len() && curves(now, &link.id) == held;
        known.then(|| (link.id.clone(), faces.clone()))
    };
    saved.links.iter().filter(|link| is_unnamed(link)).filter_map(learned).collect()
}

/// Store the face names of `doc`'s sections that `model`, its evaluation, knows and `doc` doesn't
/// (#43660). Nothing is evaluated for it, and nothing is built differently.
pub(crate) fn keep_faces(doc: &mut Arc<Document>, model: &mut Model) {
    if model.is_stale() || model.has_unkept() || model.is_shown_only() {
        return;
    }
    let mut faces: Vec<(u64, String, Vec<String>)> = Vec::new();
    for feature in &doc.features {
        let Some(saved) = feature_sketch(feature).filter(|sketch| has_unnamed(sketch)) else { continue };
        let Some(result) = model.result(feature.id).filter(|r| r.error.is_none() && !r.skipped && !r.stale) else { continue };
        let Some(now) = result.state.sketch(feature.id) else { continue };
        faces.extend(faces_learned(saved, &now.sketch).into_iter().map(|(link, names)| (feature.id, link, names)));
    }
    if faces.is_empty() {
        return;
    }
    let ids: Vec<u64> = faces.iter().map(|(id, ..)| *id).collect();
    let keep = model.pinned_prefix(doc, &ids);
    let changed = Arc::make_mut(doc);
    for (id, link, names) in faces {
        sketch_store::settle_curve_edges(changed, id, &link, names);
    }
    model.refingerprint_shared(doc, keep);
}

/// Settle the section links of `s` that its design leaves open, by the model as it is now. It is no
/// unsaved change and no undo step, and nothing is evaluated for it: the evaluated sketches were
/// read this way already. A link that can't be read now (its sketch is suppressed or rolled back, its
/// source is lost) stays open.
pub(crate) fn settle(s: &mut Session) {
    let need_section = s.doc.features.iter().filter_map(feature_sketch).any(has_unsettled);
    // The rebuild beside the window would name the faces when it ends ([`keep_faces`]), which is after
    // this edit.
    let need_faces = s.rechecking() && s.doc.features.iter().filter_map(feature_sketch).any(has_unnamed);
    if !need_section && !need_faces {
        return;
    }
    if s.model.is_stale() || s.model.results.is_empty() {
        s.refresh();
    }
    let doc = s.doc.clone();
    let mut settled: Vec<(u64, String, SectionReading)> = Vec::new();
    let mut faces: Vec<(u64, String, Vec<String>)> = Vec::new();
    for feature in &doc.features {
        let Some(saved) = feature_sketch(feature).filter(|sketch| has_unsettled(sketch) || (need_faces && has_unnamed(sketch))) else { continue };
        if s.model.result(feature.id).is_none_or(|result| result.skipped) {
            continue;
        }
        let mut read = saved.clone();
        // A frozen link isn't read, but it is once it follows its source again, and by then an edit
        // may have hidden the answer.
        for link in read.links.iter_mut().filter(|link| link.section == SectionReading::Unsettled) {
            link.frozen = false;
        }
        sketch_project::refresh(s, &doc, feature.id, &mut read);
        for link in saved.links.iter().filter(|link| link.section == SectionReading::Unsettled) {
            if let Some(now) = read.link(&link.id).filter(|now| now.section != SectionReading::Unsettled) {
                settled.push((feature.id, link.id.clone(), now.section));
            }
        }
        if need_faces {
            faces.extend(faces_learned(saved, &read).into_iter().map(|(link, names)| (feature.id, link, names)));
        }
    }
    drop(doc);
    if settled.is_empty() && faces.is_empty() {
        return;
    }
    let clean = !s.document_differs();
    let ids: Vec<u64> = settled.iter().map(|(id, ..)| *id).chain(faces.iter().map(|(id, ..)| *id)).collect();
    let keep = s.model.pinned_prefix(&s.doc, &ids);
    let doc = s.doc_mut();
    for (id, link, section) in settled {
        sketch_store::settle_section(doc, id, &link, section);
    }
    for (id, link, edges) in faces {
        sketch_store::settle_curve_edges(doc, id, &link, edges);
    }
    s.model.refingerprint_shared(&s.doc, keep);
    if clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
}
