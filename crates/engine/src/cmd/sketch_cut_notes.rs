//! What Break and Trim say of the features they leave on one piece of the line they cut (#42978,
//! #43215). Paths, walls and continuous frames follow all the pieces of a cut line; a Frame Member of
//! separate members and an edge flange or hem stay on the piece that keeps the line's id, and are
//! shorter then.

use cad_values::Seg2;
use solidcraft_doc::{Document, FeatureKind, LeftOn, frame};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::fit::trimmed_mm;
use solidcraft_sketch::Sketch;

/// The sketch as it is before a cut, where the design has a feature that a cut can leave on one
/// piece.
pub(super) fn watch(sk: &Sketch, doc: &Document, sketch: Option<u64>) -> Option<(u64, Sketch)> {
    let sketch = sketch?;
    let stays = |kind: &FeatureKind| matches!(kind, FeatureKind::FrameMember { .. } | FeatureKind::SheetFlange { .. } | FeatureKind::SheetHem { .. });
    doc.features.iter().any(|f| stays(&f.kind)).then(|| (sketch, sk.clone()))
}

/// One text for each feature that `cuts` (each a curve and its pieces, in the order they were made)
/// leave on one piece of a line, given the sketch from before ([`watch`]) and after.
pub(super) fn notes(doc: &Document, watch: Option<&(u64, Sketch)>, after: &Sketch, cuts: &[(String, Vec<String>)]) -> Vec<String> {
    let Some((sketch, before)) = watch else { return Vec::new() };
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
        for (feature, left) in doc.left_on_one_piece(*sketch, line) {
            let member = |body: Option<String>| body.map_or_else(|| "its member there".to_string(), |b| format!("`{b}`"));
            out.push(match left {
                LeftOn::ListedLine { body } => {
                    format!("Frame Member `{feature}`: {} stands only on {piece}; it has no member on {others}", member(body))
                }
                LeftOn::EveryLine { body, turned } if takes(before, line) => {
                    let (member, new) = (member(body), if rest.len() == 1 { "a new member stands" } else { "new members stand" });
                    let turn = if turned { format!(", without the turn of {member}") } else { String::new() };
                    format!("Frame Member `{feature}`: {member} stands only on {piece}; {new} on {others}{turn}")
                }
                LeftOn::EveryLine { .. } => continue,
                LeftOn::SheetSide => format!("`{feature}` stands only on the side drawn by {piece}; it does not run along {others}"),
            });
        }
    }
    out
}

/// Whether the sketch has the curve, planar or in 3D.
fn has(sk: &Sketch, id: &str) -> bool {
    sk.curve_index(id).is_some() || sk.wire_index(id).is_some()
}

/// Whether a Frame Member of every line of the sketch lays a member on this one.
fn takes(sk: &Sketch, id: &str) -> bool {
    match sk.wire_index(id) {
        Some(wire) => frame::is_member_wire(sk, wire),
        None => sk.curve_index(id).is_some_and(|curve| frame::is_member_line(sk, curve)),
    }
}

/// The length of a planar curve, mm.
fn length(sk: &Sketch, id: &str) -> Option<f64> {
    Some(sk.segs(sk.curve_index(id)?).iter().map(Seg2::length).sum())
}

#[cfg(test)]
#[path = "sketch_cut_notes_tests.rs"]
mod tests;
