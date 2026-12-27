//! Which sections of a design saved by 0.69.0 to 0.73.0 were made before sections were exact.
//!
//! Such a design doesn't say ([`SectionReading::Unsettled`]), but what is built on the section does,
//! with the body as it was saved: an offset or a picked profile needs the circle of an old link, of a
//! cylinder cut at a slant, and the exact section doesn't have it. An edit of the body or of those steps
//! can hide that, so the answer is stored in the design before its first edit (#40999).

use solidcraft_sketch::SectionReading;

use super::{sketch_project, sketch_store};
use crate::{Session, feature_sketch};

fn has_unsettled(sketch: &solidcraft_sketch::Sketch) -> bool {
    sketch.links.iter().any(|link| link.section == SectionReading::Unsettled)
}

/// Settle the section links of `s` that its design leaves open, by the model as it is now. It is no
/// unsaved change and no undo step, and nothing is evaluated for it: the evaluated sketches were
/// read this way already. A link that can't be read now (its sketch is suppressed or rolled back, its
/// source is lost) stays open.
pub(crate) fn settle(s: &mut Session) {
    if !s.doc.features.iter().filter_map(feature_sketch).any(has_unsettled) {
        return;
    }
    if s.model.is_stale() || s.model.results.is_empty() {
        s.refresh();
    }
    let doc = s.doc.clone();
    let mut settled: Vec<(u64, String, SectionReading)> = Vec::new();
    for feature in &doc.features {
        let Some(saved) = feature_sketch(feature).filter(|sketch| has_unsettled(sketch)) else { continue };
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
    }
    drop(doc);
    if settled.is_empty() {
        return;
    }
    let clean = !s.document_differs();
    let ids: Vec<u64> = settled.iter().map(|(id, ..)| *id).collect();
    let keep = s.model.pinned_prefix(&s.doc, &ids);
    let doc = s.doc_mut();
    for (id, link, section) in settled {
        sketch_store::settle_section(doc, id, &link, section);
    }
    s.model.refingerprint_shared(&s.doc, keep);
    if clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
}
