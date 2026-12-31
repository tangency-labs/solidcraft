//! What Break and Trim do to the features on a line they cut (#42978, #43215), and what they say of it.
//! Paths, walls and continuous frames take all its pieces as they are cut
//! ([`Document::follow_split_curve`]), and so do the separate members of a frame here ([`CutFrames`]). An
//! edge flange or hem goes on along the whole side ([`Document::follow_cut_sides`]).

use solidcraft_doc::frame::{self, CutFrames};
use solidcraft_doc::{Document, FeatureKind};
use solidcraft_sketch::Sketch;

use crate::Session;

/// What stands on the lines of a sketch, before a cut.
pub(super) struct Watch {
    sketch: Option<u64>,
    frames: Option<CutFrames>,
}

impl Watch {
    /// `sketch`: none for a drawing's own sketch, which no feature is built on.
    pub(super) fn of(s: &Session, sketch: Option<u64>) -> Watch {
        // While a sketch is open for an edit the features after it are not built.
        let entry = s.sketch_entry.as_ref().filter(|entry| Some(entry.sketch) == s.active_sketch);
        let opened = entry.and_then(|entry| Some((entry.doc.clone(), entry.model.clone()?)));
        Watch { sketch, frames: sketch.and_then(|sketch| CutFrames::before(&s.doc, &s.model, opened, sketch)) }
    }

    /// The sketch as it is before a cut, where the design has a feature that the cut is to be followed in.
    pub(super) fn sketch(&self, sk: &Sketch, doc: &Document) -> Option<Sketch> {
        self.sketch?;
        let on_side = |kind: &FeatureKind| matches!(kind, FeatureKind::SheetFlange { .. } | FeatureKind::SheetHem { .. });
        (self.frames.is_some() || doc.features.iter().any(|f| on_side(&f.kind))).then(|| sk.clone())
    }

    /// Follow `cuts` (each a curve and its pieces, in the order they were made) in the frames, flanges and hems on the
    /// sketch, which was `before` ([`Self::sketch`]) and is `after`. What to say of the features that lost something.
    pub(super) fn follow(&self, doc: &mut Document, before: Option<&Sketch>, after: &Sketch, cuts: &[(String, Vec<String>)]) -> Vec<String> {
        let (Some(sketch), Some(before)) = (self.sketch, before) else { return Vec::new() };
        let mut lost = Vec::new();
        if let Some(frames) = &self.frames {
            let followed = frames.follow(doc, sketch, before, after, cuts);
            super::features::give_looks(doc, &followed.bodies);
            for (piece, whole) in &followed.bodies {
                if !frame::copy_body_columns(&mut doc.configs, whole, piece) {
                    lost.push(format!(
                        "the configuration table is full: `{piece}` does not take the material or appearance that `{whole}` has there"
                    ));
                }
            }
            lost.extend(followed.lost);
        }
        doc.follow_cut_sides(sketch, &frame::line_pieces_cut(before, after, cuts), &|line| after.curve_index(line).is_some());
        lost
    }

    /// [`Self::follow`] for a preview, which leaves the design as it is.
    pub(super) fn preview(&self, doc: &Document, before: Option<&Sketch>, after: &Sketch, cuts: &[(String, Vec<String>)]) -> Vec<String> {
        // Only a frame can lose something.
        if self.frames.is_some() { self.follow(&mut doc.clone(), before, after, cuts) } else { Vec::new() }
    }
}

#[cfg(test)]
#[path = "sketch_cut_notes_tests.rs"]
mod tests;
