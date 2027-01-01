//! What Break and Trim do to the features on a line they cut (#42978, #43215), and what they say of it.
//! Paths, walls and continuous frames take all its pieces as they are cut
//! ([`Document::follow_split_curve`]), and so do the separate members of a frame here ([`CutFrames`]). An
//! edge flange or hem stays on the piece that keeps the line's id, and is shorter then.

use cad_values::Seg2;
use solidcraft_doc::frame::{self, CutFrames};
use solidcraft_doc::{Document, FeatureKind};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::fit::trimmed_mm;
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

    /// Follow `cuts` (each a curve and its pieces, in the order they were made) in the frames on the sketch,
    /// which was `before` ([`Self::sketch`]) and is `after`. What to say of the features that lost something.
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
        lost.extend(shorter_sides(doc, sketch, before, after, cuts));
        lost
    }

    /// [`Self::follow`] for a preview, which leaves the design as it is.
    pub(super) fn preview(&self, doc: &Document, before: Option<&Sketch>, after: &Sketch, cuts: &[(String, Vec<String>)]) -> Vec<String> {
        match (self.sketch, before, &self.frames) {
            (Some(_), Some(_), Some(_)) => self.follow(&mut doc.clone(), before, after, cuts),
            (Some(sketch), Some(before), None) => shorter_sides(doc, sketch, before, after, cuts),
            _ => Vec::new(),
        }
    }
}

/// One text for each flange and hem that `cuts` leave on one piece of the line that draws its side.
fn shorter_sides(doc: &Document, sketch: u64, before: &Sketch, after: &Sketch, cuts: &[(String, Vec<String>)]) -> Vec<String> {
    // Each line cut, with its new pieces: a stroke of Trim can cut one of those again.
    let mut lines: Vec<(&str, Vec<&str>)> = Vec::new();
    for (curve, pieces) in cuts {
        let curve = curve.as_str();
        let new: Vec<&str> = pieces.iter().map(String::as_str).filter(|p| *p != curve).collect();
        let known = lines.iter().position(|(line, rest)| *line == curve || rest.contains(&curve));
        match known.and_then(|at| lines.get_mut(at)) {
            Some((_, rest)) => rest.extend(new),
            None => lines.push((curve, new)),
        }
    }
    let mut out = Vec::new();
    for (line, mut rest) in lines {
        rest.retain(|piece| has(after, piece));
        if rest.is_empty() || !has(after, line) {
            continue;
        }
        let piece = match (length(before, line), length(after, line)) {
            (Some(was), Some(now)) => format!("`{line}`, now {} mm long (was {} mm)", trimmed_mm(now), trimmed_mm(was)),
            _ => format!("`{line}`, now one piece of the line it was"),
        };
        let others = rest.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ");
        for feature in doc.left_on_one_piece(sketch, line) {
            out.push(format!("`{feature}` stands only on the side drawn by {piece}; it does not run along {others}"));
        }
    }
    out
}

/// Whether the sketch has the curve, planar or in 3D.
fn has(sk: &Sketch, id: &str) -> bool {
    sk.curve_index(id).is_some() || sk.wire_index(id).is_some()
}

/// The length of a planar curve, mm.
fn length(sk: &Sketch, id: &str) -> Option<f64> {
    Some(sk.segs(sk.curve_index(id)?).iter().map(Seg2::length).sum())
}

#[cfg(test)]
#[path = "sketch_cut_notes_tests.rs"]
mod tests;
