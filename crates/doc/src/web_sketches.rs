//! A Web along the curves of several sketches on one plane (#36495): what is saved for each sketch
//! after the first, the walls' curves read from it, and what such a Web keeps through an edit.

use std::collections::BTreeSet;

use cad_geom::det::DetMath;
use cad_geom::facing::opposed;
use cad_geom::plane_geom::{PlaneGeom, PlanesLie, planes_lie};
use cad_values::Plane;
use serde::{Deserialize, Serialize};

use crate::{DocError, Document, Feature, FeatureKind, ModelState, Result, SketchId, SolvedSketch};

/// The most curves a Rib or a Web takes, all its sketches together.
pub(crate) const MAX_CURVES: usize = 1000;

/// Curves a Web takes from a sketch other than its own `sketch`, on the same plane.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct WebSketch {
    pub sketch: SketchId,
    pub curves: Vec<String>,
    /// The number this sketch's walls carry in the names of their faces (`side:s1.l1`), from 1: two
    /// sketches can both have a curve `l1`. It stays when another sketch is taken out of the Web.
    pub number: u32,
}

/// A further sketch of a Web as its walls are built from it: in the frame of the Web's own sketch,
/// each curve's id led by the sketch's number.
pub(crate) struct WebSource {
    pub solved: SolvedSketch,
    pub curves: Vec<String>,
    /// Its plane faces against the plane of the Web's own sketch.
    pub against: bool,
    lead: String,
    name: String,
}

impl WebSource {
    /// `why` with a curve of this sketch called as the sketch has it, and the sketch named.
    pub fn explain(&self, why: DocError) -> DocError {
        let DocError::Invalid(why) = why else { return why };
        let (lead, name) = (format!("`{}", self.lead), &self.name);
        DocError::Invalid(if why.contains(&lead) { why.replace(&lead, &format!("`{name}: ")) } else { format!("{name}: {why}") })
    }
}

/// The curves `kind` takes from sketches other than its own: none for a Rib, or a Web of one sketch.
fn others(kind: &FeatureKind) -> &[WebSketch] {
    match kind {
        FeatureKind::Rib { other_sketches, .. } => other_sketches,
        _ => &[],
    }
}

fn listed(curves: &[String]) -> String {
    const NAMED: usize = 8;
    let mut said = curves.iter().take(NAMED).map(|c| format!("`{c}`")).collect::<Vec<_>>().join(", ");
    if curves.len() > NAMED {
        said.push_str(&format!(" and {} more", curves.len() - NAMED));
    }
    said
}

/// The refusal of a Web whose walls along `curves` have lost their sketch.
fn sketch_gone(sketch: SketchId, curves: &[String]) -> DocError {
    let walls = if curves.is_empty() { "whose plane the Web is on".to_string() } else { format!("of the walls along {}", listed(curves)) };
    DocError::Invalid(format!("the sketch {walls} is missing (sketch {sketch}). Undo its deletion, or edit the Web and pick curves that are there"))
}

/// The name in the design of the sketch solved as `ss`.
fn named(doc: &Document, ss: &SolvedSketch) -> String {
    doc.feature(ss.feature).map_or_else(|| ss.name.clone(), |f| f.name.to_string())
}

/// Whether a Web has walls along `curves` of `sketch`. An error names the sketch, or the first of
/// the curves, that is gone.
pub(crate) fn has_curves(doc: &Document, st: &ModelState, sketch: SketchId, curves: &[String]) -> Result<bool> {
    let solved = st.sketch(sketch.0).ok_or_else(|| sketch_gone(sketch, curves))?;
    match curves.iter().find(|c| solved.sketch.curve_index(c).is_none()) {
        Some(gone) => Err(DocError::Invalid(format!(
            "the sketch {} has no curve `{gone}` any more. Edit the Web and pick its curves again",
            named(doc, solved)
        ))),
        None => Ok(!curves.is_empty()),
    }
}

/// The curves of Web `f` that are not in its own sketch, solved as `own` in `st`: a source for each
/// sketch, in order. Refuses a sketch that is gone or not on the plane of `own`, naming it.
pub(crate) fn sources(doc: &Document, st: &ModelState, f: &Feature, own: &SolvedSketch) -> Result<Vec<WebSource>> {
    let others = others(&f.kind);
    if others.is_empty() {
        return Ok(Vec::new());
    }
    let FeatureKind::Rib { web: true, curves, .. } = &f.kind else {
        return Err(DocError::Invalid("a rib is one wall along the curves of one sketch. Use Web for curves of several sketches".into()));
    };
    if others.iter().map(|o| o.curves.len()).sum::<usize>().saturating_add(curves.len()) > MAX_CURVES {
        return Err(DocError::Invalid(format!("a web needs 1…{MAX_CURVES} sketch curves")));
    }
    let mut seen = BTreeSet::new();
    if !others.iter().all(|o| o.number > 0 && o.number as usize <= MAX_CURVES && seen.insert(o.number)) {
        return Err(DocError::Invalid("the web's sketches are not numbered apart. Edit the Web and pick its curves again".into()));
    }
    let consumer = doc.feature(own.feature).map_or(0, |f| f.component);
    let mut found = Vec::new();
    for other in others.iter().filter(|o| !o.curves.is_empty()) {
        has_curves(doc, st, other.sketch, &other.curves)?;
        let there = st.sketch(other.sketch.0).ok_or_else(|| sketch_gone(other.sketch, &other.curves))?;
        let name = named(doc, there);
        let mut solved = crate::eval::sketch_in_feature_frame(doc, there, consumer)?;
        let against = on_one_plane(&own.plane, &solved.plane).map_err(|how| {
            DocError::Invalid(format!(
                "the sketch {name} is not on the plane of {}: it {how}. A Web takes curves from sketches on one plane. Pick curves of such sketches, or make another Web for these",
                named(doc, own)
            ))
        })?;
        let lead = format!("s{}.", other.number);
        for curve in &mut solved.sketch.curves {
            curve.id.insert_str(0, &lead);
        }
        let curves = other.curves.iter().map(|c| format!("{lead}{c}")).collect();
        found.push(WebSource { solved, curves, against, lead, name });
    }
    Ok(found)
}

/// Whether plane `b` faces against `a`, where they are one plane. The error says how `b` lies.
fn on_one_plane(a: &Plane, b: &Plane) -> std::result::Result<bool, String> {
    match planes_lie(a, b) {
        PlanesLie::Together => Ok(opposed(a.normal(), b.normal())),
        PlanesLie::Apart(gap) => Err(format!("lies {} mm away from it", rounded(gap))),
        PlanesLie::Tilted(angle) => Err(format!("is tilted by {}° to it", rounded(angle.to_degrees()))),
    }
}

/// `x` to four significant digits, so a small gap doesn't read as none.
fn rounded(x: f64) -> String {
    let digits = 3 - x.abs().det_log10().floor().clamp(-9.0, 3.0) as i32;
    let text = format!("{x:.*}", digits.max(0) as usize);
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_string() } else { text }
}

/// The curve of each wall of a Rib or a Web `kind` in order, as a message names it.
pub(crate) fn wall_labels(doc: &Document, kind: &FeatureKind) -> Vec<String> {
    let FeatureKind::Rib { curves, .. } = kind else { return Vec::new() };
    let of = |o: &WebSketch| {
        let name = doc.feature(o.sketch.0).map_or_else(|| o.sketch.to_string(), |f| f.name.to_string());
        o.curves.iter().map(move |c| format!("{name}: {c}")).collect::<Vec<_>>()
    };
    curves.iter().cloned().chain(others(kind).iter().flat_map(of)).collect()
}

impl FeatureKind {
    /// How many walls a Rib or a Web has: a Web one for each curve of all its sketches.
    pub(crate) fn wall_count(&self) -> usize {
        match self {
            FeatureKind::Rib { web: true, curves, other_sketches, .. } => {
                other_sketches.iter().fold(curves.len(), |n, o| n.saturating_add(o.curves.len()))
            }
            _ => 1,
        }
    }

    /// Whether a Web takes curves from more than one sketch.
    pub(crate) fn is_web_of_several_sketches(&self) -> bool {
        others(self).iter().any(|o| !o.curves.is_empty())
    }

    /// The sketches a Web names its walls' faces after, each with its number there: 0 for its own.
    /// Empty for a feature that is no Web of several sketches.
    pub fn web_sketch_numbers(&self) -> Vec<(u32, SketchId)> {
        match self {
            FeatureKind::Rib { sketch, other_sketches, .. } if !other_sketches.is_empty() => {
                std::iter::once((0, *sketch)).chain(other_sketches.iter().map(|o| (o.number, o.sketch))).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Whether the feature is deleted with the sketches `gone` says are being deleted: with any it is
    /// built from ([`FeatureKind::deleted_with_sketches`]), but a Web of several sketches only with the
    /// last of them, the others being `missing` already. One that lost some of them keeps the others'
    /// walls to edit, and says what is missing. A feature whose sketch was missing before stays.
    pub(crate) fn deleted_with(&self, gone: impl Fn(u64) -> bool, missing: impl Fn(u64) -> bool) -> bool {
        if !self.is_web_of_several_sketches() {
            return self.deleted_with_sketches().into_iter().any(gone);
        }
        let FeatureKind::Rib { sketch, curves, other_sketches, .. } = self else { return false };
        let own = (!curves.is_empty()).then_some(sketch.0);
        let used: Vec<u64> = own.into_iter().chain(other_sketches.iter().filter(|o| !o.curves.is_empty()).map(|o| o.sketch.0)).collect();
        used.iter().any(|s| gone(*s)) && used.iter().all(|s| gone(*s) || missing(*s))
    }

    /// An edit of the Web `was` into this one, which counts its sketches anew: each sketch both have
    /// keeps its number, and the Web's own sketch stays its own while it still gives a curve. The
    /// faces of a wall then keep their names, whichever curve was picked first or taken out.
    pub fn keep_web_sketches(&mut self, was: &FeatureKind) {
        let FeatureKind::Rib { sketch: old, other_sketches: before, web: true, .. } = was else { return };
        let FeatureKind::Rib { sketch, curves, other_sketches, web: true, .. } = self else { return };
        if sketch != old
            && let Some(own) = other_sketches.iter_mut().find(|o| o.sketch == *old)
        {
            std::mem::swap(sketch, &mut own.sketch);
            std::mem::swap(curves, &mut own.curves);
        }
        let mut next = before.iter().map(|o| o.number).max().unwrap_or(0);
        for other in other_sketches {
            other.number = match before.iter().find(|o| o.sketch == other.sketch) {
                Some(kept) => kept.number,
                None => {
                    next = next.saturating_add(1);
                    next
                }
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_gap_is_said_with_the_digits_it_has() {
        for (x, said) in [(5.0, "5"), (12.5, "12.5"), (0.00123456, "0.001235"), (1234.5678, "1235"), (90.0, "90")] {
            assert_eq!(rounded(x), said);
        }
    }

    fn web(sketch: u64, curves: &[&str], others: &[(u64, &[&str], u32)]) -> FeatureKind {
        let other = |(sketch, curves, number): &(u64, &[&str], u32)| serde_json::json!({"sketch": sketch, "curves": curves, "number": number});
        serde_json::from_value(serde_json::json!({
            "type": "rib", "web": true, "sketch": sketch, "curves": curves, "thickness": "2",
            "other_sketches": others.iter().map(other).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    /// Sketch 3 is taken out, sketch 7 added, and the curves picked anew from sketch 5 on.
    #[test]
    fn an_edited_web_keeps_its_own_sketch_and_the_numbers_of_the_others() {
        let was = web(2, &["l1"], &[(3, &["l1"], 1), (5, &["l1", "l2"], 2)]);
        let mut now = web(5, &["l2"], &[(7, &["l1"], 1), (2, &["l1"], 2)]);
        now.keep_web_sketches(&was);
        assert_eq!(now, web(2, &["l1"], &[(7, &["l1"], 3), (5, &["l2"], 2)]));
    }

    #[test]
    fn a_web_goes_with_the_last_of_its_sketches_and_one_of_a_single_sketch_with_it() {
        let two = web(2, &["l1"], &[(3, &["l1"], 1)]);
        let one = web(2, &["l1"], &[]);
        let there = |_| false;
        assert!(!two.deleted_with(|s| s == 2, there) && !two.deleted_with(|s| s == 3, there) && two.deleted_with(|_| true, there));
        assert!(two.deleted_with(|s| s == 2, |s| s == 3));
        assert!(one.deleted_with(|s| s == 2, there));
        // Something else is deleted: a feature whose sketches were missing before stays.
        assert!(!two.deleted_with(|s| s == 9, |_| true) && !one.deleted_with(|s| s == 9, |_| true));
    }

    /// A Web of one sketch saves what it always has.
    #[test]
    fn one_sketch_saves_no_new_field() {
        assert!(serde_json::to_value(web(2, &["l1"], &[])).unwrap().get("other_sketches").is_none());
        let two = serde_json::to_value(web(2, &["l1"], &[(3, &["l1"], 1)])).unwrap();
        assert_eq!(two["other_sketches"], serde_json::json!([{"sketch": 3, "curves": ["l1"], "number": 1}]));
    }
}
