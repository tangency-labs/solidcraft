//! Which sketches of a design saved before keep a loop that one piece of a spline closes at a corner in one
//! wall ([`solidcraft_sketch::Sketch::one_wall_loops`], #45052).
//!
//! Such a loop is two walls that meet at the corner. 0.78.0 made one of it, `F2:side:s1`, and so did 0.77.0
//! and older of a whole spline drawn counterclockwise. Two walls are `F2:side:s1#1` and `F2:side:s1#2`: what
//! was on the one is lost, or on a half of it, and features that keep only a point take a half in silence.
//! Of a loop drawn clockwise 0.77.0 and older made some 300 flat strips, with numbers of their own.

use solidcraft_sketch::CurveKind;

use crate::{Document, Feature, FeatureKind};

/// The splines of `f`, a sketch, that are one piece and may close on themselves.
fn lone_pieces(f: &Feature) -> Vec<&str> {
    let FeatureKind::Sketch { sketch, .. } = &f.kind else { return Vec::new() };
    let one = |kind: &CurveKind| match kind {
        CurveKind::Spline { periodic: false, nurbs: Some(_), .. } => true,
        CurveKind::Spline { pts, control: true, degree, periodic: false, .. } => pts.len() == usize::from(*degree) + 1,
        CurveKind::Spline { pts, control: false, periodic: false, .. } => pts.len() <= 2,
        _ => false,
    };
    sketch.curves.iter().filter(|c| !c.construction && one(&c.kind)).map(|c| c.id.as_str()).collect()
}

/// The features whose side `curve` a text names: as one wall (`F2:side:s1`, alone or in the name of what was
/// made on it; `None` where the feature can't be read), and by the number of a strip (`F2:side:s1#7`).
#[derive(Debug, Default, PartialEq)]
struct Named {
    as_one: Vec<Option<u64>>,
    strips_of: Vec<u64>,
}

fn named(text: &str, curve: &str) -> Named {
    let mut out = Named::default();
    let side = format!(":side:{curve}");
    for (at, _) in text.match_indices(&side) {
        let after = text.get(at.saturating_add(side.len())..).unwrap_or_default();
        let before = text.get(..at).unwrap_or_default();
        let maker = before.trim_end_matches(|c: char| c.is_ascii_digit());
        let id = before.get(maker.len()..).filter(|_| maker.ends_with('F')).and_then(|id| id.parse().ok());
        let mut next = after.chars();
        match (next.next(), next.next()) {
            // Another curve (`s1` in `s12`).
            (Some(c), _) if c.is_alphanumeric() || c == '_' => {}
            (Some('#'), Some(c)) if c.is_ascii_digit() => out.strips_of.extend(id),
            _ => out.as_one.push(id),
        }
    }
    out
}

/// The parts of `doc` that can name a wall of sketch `sketch`'s splines, each as text. `None` where one can't be
/// written, so can't be looked through.
fn texts_beside(doc: &Document, sketch: u64) -> Option<Vec<String>> {
    // (an import names no wall, and its records are large)
    let imported = |f: &Feature| matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. });
    let mut out: Vec<String> =
        doc.features.iter().filter(|f| f.id != sketch && !imported(f)).map(serde_json::to_string).collect::<serde_json::Result<_>>().ok()?;
    let mut rest = doc.clone();
    rest.features = Default::default();
    out.push(serde_json::to_string(&rest).ok()?);
    Some(out)
}

/// Mark the sketches of `doc`, just read from a design from before, that keep such loops in one wall: each with
/// a spline of one piece, but for one whose wall the design knows only by the numbers of its strips.
pub(crate) fn mark(doc: &mut Document) {
    let marked: Vec<u64> = doc.features.iter().filter(|f| !lone_pieces(f).is_empty()).filter(|f| !was_strips(doc, f)).map(|f| f.id).collect();
    for id in marked {
        if let Some(FeatureKind::Sketch { sketch, .. }) = doc.feature_mut(id).map(|f| &mut f.kind) {
            sketch.one_wall_loops = true;
        }
    }
}

/// Whether `doc` names walls of the splines of `sketch` by the numbers of strips, and none as one wall.
fn was_strips(doc: &Document, sketch: &Feature) -> bool {
    let Some(texts) = texts_beside(doc, sketch.id) else { return false };
    let made_of_it = |id: &u64| doc.feature(*id).is_some_and(|f| f.kind.input_sketches().contains(&sketch.id));
    let mut strips = false;
    for curve in lone_pieces(sketch) {
        for text in &texts {
            let found = named(text, curve);
            if found.as_one.iter().any(|id| id.is_none_or(|id| doc.feature(id).is_none() || made_of_it(&id))) {
                return false;
            }
            strips |= found.strips_of.iter().any(made_of_it);
        }
    }
    strips
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_of_the_one_wall_or_of_a_strip() {
        let as_one = Named { as_one: vec![Some(2)], strips_of: Vec::new() };
        for text in ["F2:side:s1", "F2:side:s1|F2:top", "F5:blend(F2:side:s1|F2:top)", "F2:side:s1@F10.1", "F2:side:s1#[F3:+x]", "F2:side:s1~2"] {
            assert_eq!(named(text, "s1"), as_one, "{text}");
        }
        assert_eq!(named("F2:side:s1#1|F2:side:s1#296", "s1"), Named { as_one: vec![], strips_of: vec![2, 2] });
        assert_eq!(named("F12:side:s1#3", "s1"), Named { as_one: vec![], strips_of: vec![12] });
        assert_eq!(named("x:side:s1", "s1"), Named { as_one: vec![None], strips_of: vec![] });
        for text in ["F2:side:s12", "F2:side:s1_a", "F2:top", ""] {
            assert_eq!(named(text, "s1"), Named::default(), "{text}");
        }
        assert_eq!(named("F2:side:s1#1 F2:side:s1", "s1"), Named { as_one: vec![Some(2)], strips_of: vec![2] });
    }
}
