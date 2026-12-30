//! What the model a release kept in a design file says of the pieces it had a wall in.
//!
//! solidcore cuts a round wall at a seam and may leave its faces, and the edges across the seam, in
//! pieces (`F2:side#1`), which scx has whole. A saved name alone does not say whether its piece was
//! a seam's or one that a feature cut, nor whether the release rounded it. The model saved with the
//! design shows more: what the release made of exactly this document, with the pieces the round was
//! given and whether it ran without a word. That is what is checked (decision 151); it is no proof
//! that the cut in the wall was a seam.

use serde::Deserialize;

use crate::naming::strip_piece;
use crate::persistent_name::FaceName;

/// The names a release's saved model has for the faces of each body, after each feature. The parts
/// of the model's records that hold them, and nothing else of it. Whatever does not fit together
/// says nothing.
#[derive(Debug, Deserialize)]
pub struct SavedPieces {
    features: Vec<SavedFeature>,
    states: Vec<SavedState>,
    model_bodies: Vec<SavedBody>,
    names: Vec<SavedNames>,
}

#[derive(Debug, Deserialize)]
struct SavedFeature {
    id: u64,
    /// `None` where the model was saved without the state it left.
    #[serde(default)]
    state: Option<usize>,
    #[serde(default)]
    errored: bool,
    /// Suppressed, or after the history marker: its state is the one before it.
    #[serde(default)]
    skipped: Option<bool>,
    /// What it said, in the words of the release, which saved no kind with them.
    #[serde(default)]
    warning: Option<serde_json::Value>,
}

impl SavedFeature {
    /// Whether it says that it ran, and built.
    fn ran(&self) -> bool {
        self.skipped == Some(false) && !self.errored
    }
}

#[derive(Debug, Deserialize)]
struct SavedState {
    /// Runs of the bodies: the first and how many.
    bodies: Vec<(usize, usize)>,
}

#[derive(Debug, Deserialize)]
struct SavedBody {
    name: String,
    names: usize,
    /// Which build of the body it is: the same in two states while no feature changed it.
    #[serde(default)]
    key: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SavedNames {
    faces: Vec<String>,
}

/// Whether a round's whole warning is the sentence the releases wrote for a radius reduced to fit.
/// They joined whatever else a round had to say, a lost pick too, to the same text, so this
/// sentence alone says that no pick was lost.
fn only_reduced(warning: &serde_json::Value) -> bool {
    let sizes = |s: &str| s.split(", ").all(|n| n.parse::<f64>().is_ok_and(|n| n.is_finite() && n > 0.0));
    let count = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let Some(rest) = warning.as_str().and_then(|w| w.strip_prefix("the radius is reduced to ")) else { return false };
    if let Some(size) = rest.strip_suffix(" mm, the largest that fits these edges") {
        return sizes(size);
    }
    let some = rest.strip_suffix(" edges, the largest that fits them").and_then(|r| r.split_once(" mm on "));
    some.is_some_and(|(size, edges)| sizes(size) && edges.split_once(" of ").is_some_and(|(n, all)| count(n) && count(all)))
}

impl SavedPieces {
    /// Those of a saved model's records (`model` of the container's manifest), which the caller has
    /// found to be a release's for exactly the design being read. `None` when they do not read.
    pub fn read(model: serde_json::Value) -> Option<SavedPieces> {
        serde_json::from_value(model).ok()
    }

    /// The faces of `body` in the model that the round or chamfer `id` was given, which ran without a
    /// word, or with none but that its radius was reduced to fit ([`only_reduced`]): one that builds
    /// may have left out a pick it lost and said so, and nothing saved with a warning tells which
    /// kind it is. `before` is the feature just before it in the design.
    fn given(&self, id: u64, before: u64, body: &str) -> Option<&[String]> {
        let at = self.features.iter().position(|f| f.id == id)?;
        let (last, own) = (self.features.get(at.checked_sub(1)?)?, self.features.get(at)?);
        if last.id != before || !last.ran() || !own.ran() || !own.warning.as_ref().is_none_or(only_reduced) {
            return None;
        }
        let state = self.states.get(last.state?)?;
        let held = |&(first, count): &(usize, usize)| self.model_bodies.get(first..first.checked_add(count)?);
        let body = state.bodies.iter().filter_map(held).flatten().find(|b| b.name == body)?;
        self.names.get(body.names).map(|n| n.faces.as_slice())
    }

    /// The bodies feature `id` made or changed that have their least face name in common, in the
    /// order the model lists them, which is that of their names ([`crate::tied_pieces`]). Where two
    /// have the same faces the model says no more: it has no place for a body. Empty where the
    /// feature did not build, and where no two are tied.
    pub(crate) fn tied(&self, id: u64) -> Vec<crate::tied_pieces::TiedPiece> {
        let bodies = |at: usize| -> Option<Vec<&SavedBody>> {
            let state = self.states.get(self.features.get(at).filter(|f| !f.errored)?.state?)?;
            let run = |&(first, count): &(usize, usize)| self.model_bodies.get(first..first.checked_add(count)?);
            Some(state.bodies.iter().map(run).collect::<Option<Vec<_>>>()?.into_iter().flatten().collect())
        };
        let Some(at) = self.features.iter().position(|f| f.id == id && f.ran()) else { return Vec::new() };
        let Some(after) = bodies(at) else { return Vec::new() };
        let before = at.checked_sub(1).and_then(bodies).unwrap_or_default();
        let kept = |b: &SavedBody| b.key.is_some() && before.iter().any(|was| was.name == b.name && was.key == b.key);
        let made = after.into_iter().filter(|b| !kept(b)).filter_map(|b| {
            let names: std::collections::BTreeSet<String> =
                self.names.get(b.names)?.faces.iter().map(|n| crate::tied_pieces::steady_name(n)).collect();
            Some(names.into_iter().collect::<Vec<_>>())
        });
        let made: Vec<Vec<String>> = made.collect();
        let tied = |own: &Vec<String>| !own.is_empty() && made.iter().filter(|other| other.first() == own.first()).count() > 1;
        made.iter().filter(|own| tied(own)).map(|own| crate::tied_pieces::TiedPiece { faces: own.clone(), at: None }).collect()
    }

    /// What the release had, on `body` as feature `id` was given it, of the walls that `faces` are, or
    /// are pieces of: each wall whole, or every piece of it.
    pub(crate) fn pieces_of(&self, id: u64, before: u64, body: &str, faces: &[FaceName]) -> Vec<&str> {
        let walls: Vec<String> = faces.iter().map(|f| strip_piece(&f.to_string()).to_string()).collect();
        let given = self.given(id, before, body).unwrap_or_default().iter().map(String::as_str);
        given.filter(|face| walls.iter().any(|w| w == strip_piece(face))).collect()
    }

    /// Whether on `body`, as feature `id` was given it, the release had the very `faces` that an
    /// edge's name tells it by, one of them at least a piece beside another of the same wall.
    pub(crate) fn has_piece(&self, id: u64, before: u64, body: &str, faces: &[FaceName]) -> bool {
        let Some(given) = self.given(id, before, body) else { return false };
        let named: Vec<String> = faces.iter().map(ToString::to_string).collect();
        let has = |face: &String| given.contains(face);
        let beside = |face: &String| given.iter().any(|other| other != face && strip_piece(other) == strip_piece(face));
        named.iter().all(has) && named.iter().any(beside)
    }
}
