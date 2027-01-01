//! A drawing's references to a body that another feature builds now (#43002). Break Link takes a
//! linked part's bodies from its Import feature and builds them by the history it brings in: the
//! same bodies, with the same names, but made by other features, and their faces and edges named
//! by those. A dimension or a balloon keeps the feature that made its body and the names of its
//! faces and edges, so it follows them here ([`RemadeBody`]).
//!
//! A drawing keeps its own undo history, apart from the model's, so the model's Undo takes the
//! drawings as they are now into the design as it was. The design keeps what each change did
//! ([`RemadeLog`]), and Undo and Redo give the references the names of the design they go to
//! ([`crate::Document::drawing_as_remade_in`]), as they do for renamed bodies.

use std::sync::Arc;

use super::{BodyReference, Drawing};

/// What one change did to the references of one body: `from`, the feature that made it, builds it
/// no more, and `to` does, with the faces and edges `names` named otherwise. Both are the same
/// feature when only the names change: Update Links reading a linked design whose feature was made
/// again ([`crate::Document::follow_renamed_linked_faces`]).
#[derive(Clone, Debug, PartialEq)]
pub struct RemadeBody {
    /// The body's name, the same before and after.
    pub body: String,
    /// The placements of the component the body was in: a reference's path ends at one of them.
    pub placements: Vec<u64>,
    /// The feature that made the body.
    pub from: u64,
    /// The feature that makes it now.
    pub to: u64,
    /// The placements under those the body is placed through now, from the top: empty when it is
    /// still in the same component.
    pub below: Vec<u64>,
    /// Its faces' and edges' names as `from` named them, each with the name `to` gives it.
    pub names: Vec<(String, String)>,
}

impl RemadeBody {
    /// Whether `r` is a reference to this body as it was (`back` false) or as it is now.
    fn names_it(&self, r: &BodyReference<'_>, back: bool) -> bool {
        let (Some(feature), Some(path)) = (r.feature.as_deref(), r.path.as_deref()) else { return false };
        if *r.body != self.body || *feature != if back { self.to } else { self.from } {
            return false;
        }
        // A body its feature still makes (a linked design read again) is that feature's, whatever
        // placement a reference names it through: also a reference made without one.
        if self.from == self.to && path.is_empty() {
            return true;
        }
        let kept = if back {
            match path.len().checked_sub(self.below.len()).and_then(|n| path.split_at_checked(n)) {
                Some((kept, under)) if under == self.below.as_slice() => kept,
                _ => return false,
            }
        } else {
            &path[..]
        };
        kept.last().is_some_and(|o| self.placements.contains(o))
    }

    /// Give `r`, a reference to this body, the feature, path and names of the design after the
    /// change (`back` false) or before it. Returns how many of its names it has no other name for:
    /// those stay as they are.
    fn follow(&self, r: BodyReference<'_>, back: bool) -> usize {
        let BodyReference { feature, path, names, .. } = r;
        if let Some(feature) = feature {
            *feature = if back { self.from } else { self.to };
        }
        if let Some(path) = path {
            if back {
                path.truncate(path.len().saturating_sub(self.below.len()));
            } else {
                path.extend_from_slice(&self.below);
            }
        }
        let mut missed = 0;
        for name in names {
            let found = self.names.iter().find(|(old, new)| if back { new == name.as_str() } else { old == name.as_str() });
            match found {
                Some((old, new)) => *name = if back { old.clone() } else { new.clone() },
                None => missed += 1,
            }
        }
        missed
    }
}

/// `drawing` with its references to the bodies `remade` as the design names them after that
/// change (`back` false) or before it, and how many of its references keep a face or edge name
/// that has no other name. `None` when it refers to none of them. A drawing of another design's
/// file is left as it is: its paths and features are that design's.
pub fn with_bodies_remade(drawing: &Drawing, remade: &[RemadeBody], back: bool) -> Option<(Drawing, usize)> {
    if remade.is_empty() || drawing.sources.iter().any(|s| s.path.is_some()) {
        return None;
    }
    let mut out = drawing.clone();
    let mut missed = 0;
    out.each_reference_mut(&mut |r| {
        if let Some(body) = remade.iter().find(|b| b.names_it(&r, back)) {
            missed += usize::from(body.follow(r, back) > 0);
        }
    });
    (out != *drawing).then_some((out, missed))
}

/// The face and edge names the references of `drawing` give the body `body` made by `feature`
/// and placed through one of `placements`, each once, in the order the drawing has them.
pub fn names_used(drawing: &Drawing, body: &str, feature: u64, placements: &[u64]) -> Vec<String> {
    let probe =
        RemadeBody { body: body.to_string(), placements: placements.to_vec(), from: feature, to: feature, below: Vec::new(), names: Vec::new() };
    let mut out: Vec<String> = Vec::new();
    drawing.clone().each_reference_mut(&mut |r| {
        if probe.names_it(&r, false) {
            for name in r.names {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
        }
    });
    out
}

/// The most changes a design's [`RemadeLog`] keeps: as many as the body renames' log, more than
/// the model's undo history holds, so a step Undo can still reach is never cut off.
const MAX_REMADE_LOG: usize = 400;

static NEXT_REMADE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The changes that gave bodies to other features on the way to a design, each a [`RemadeBody`]
/// for every body it remade, as [`crate::document::NameLog`] keeps the renames: shared between
/// unchanged copies, at most [`MAX_REMADE_LOG`] of them, never saved.
#[derive(Clone, Debug, Default)]
pub struct RemadeLog {
    entries: Arc<Vec<(u64, Arc<[RemadeBody]>)>>,
    truncated: bool,
}

impl RemadeLog {
    /// Keep the change `step`, under an id no other has.
    pub(crate) fn note(&mut self, step: Vec<RemadeBody>) {
        if step.is_empty() {
            return;
        }
        let id = NEXT_REMADE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let entries = Arc::make_mut(&mut self.entries);
        if entries.len() >= MAX_REMADE_LOG {
            entries.drain(..=entries.len() - MAX_REMADE_LOG);
            self.truncated = true;
        }
        entries.push((id, step.into()));
    }

    /// The changes from the design with this log to the one with `other`, in order, each with
    /// whether it is undone (`true`) or made: this log's own changes after the last one the two
    /// share are undone, latest first, then `other`'s are made. None when the two share none and
    /// one was cut short, as nothing then tells what lies between.
    pub(crate) fn steps_to(&self, other: &RemadeLog) -> Vec<(Arc<[RemadeBody]>, bool)> {
        if Arc::ptr_eq(&self.entries, &other.entries) {
            return Vec::new();
        }
        let common = self.entries.iter().enumerate().rev().find_map(|(i, (id, _))| other.entries.iter().position(|(o, _)| o == id).map(|j| (i, j)));
        let (mine, theirs) = match common {
            Some((i, j)) => (self.entries.get(i + 1..).unwrap_or_default(), other.entries.get(j + 1..).unwrap_or_default()),
            None if (self.truncated && !self.entries.is_empty()) || (other.truncated && !other.entries.is_empty()) => return Vec::new(),
            None => (&self.entries[..], &other.entries[..]),
        };
        mine.iter().rev().map(|(_, step)| (step.clone(), true)).chain(theirs.iter().map(|(_, step)| (step.clone(), false))).collect()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn remade() -> RemadeBody {
        RemadeBody { body: "Plate".into(), placements: vec![7], from: 3, to: 9, below: vec![11], names: vec![("F3:link:a".into(), "F9:a".into())] }
    }

    #[test]
    fn a_reference_follows_the_body_there_and_back() {
        let body = remade();
        let (mut name, mut feature, mut path, mut owner) = ("F3:link:a".to_string(), 3, vec![7], "Plate".to_string());
        let r = BodyReference { body: &mut owner, feature: Some(&mut feature), path: Some(&mut path), names: vec![&mut name] };
        assert!(body.names_it(&r, false));
        assert!(!body.names_it(&r, true));
        assert_eq!(body.follow(r, false), 0);
        assert_eq!((name.as_str(), feature, path.as_slice()), ("F9:a", 9, &[7, 11][..]));
        let r = BodyReference { body: &mut owner, feature: Some(&mut feature), path: Some(&mut path), names: vec![&mut name] };
        assert!(body.names_it(&r, true));
        assert_eq!(body.follow(r, true), 0);
        assert_eq!((name.as_str(), feature, path.as_slice()), ("F3:link:a", 3, &[7][..]));
    }

    #[test]
    fn another_body_or_placement_is_left_alone() {
        let body = remade();
        let (mut name, mut feature, mut owner) = ("F3:link:a".to_string(), 3, "Plate".to_string());
        let mut path = vec![8];
        let r = BodyReference { body: &mut owner, feature: Some(&mut feature), path: Some(&mut path), names: vec![&mut name] };
        assert!(!body.names_it(&r, false));
        let mut other = "Lid".to_string();
        let mut path = vec![7];
        let r = BodyReference { body: &mut other, feature: Some(&mut feature), path: Some(&mut path), names: vec![&mut name] };
        assert!(!body.names_it(&r, false));
    }

    /// An update of a linked design keeps the body's feature and renames a face: a reference made
    /// without a placement path follows it there and back. A body another feature makes now (Break
    /// Link) is told by the placement, which such a reference does not give.
    #[test]
    fn a_reference_without_a_path_follows_a_face_its_feature_renames() {
        let body = RemadeBody { to: 3, below: Vec::new(), names: vec![("F3:link:a".into(), "F3:link:b".into())], ..remade() };
        let (mut name, mut feature, mut path, mut owner) = ("F3:link:a".to_string(), 3, Vec::new(), "Plate".to_string());
        let r = BodyReference { body: &mut owner, feature: Some(&mut feature), path: Some(&mut path), names: vec![&mut name] };
        assert!(body.names_it(&r, false));
        assert_eq!(body.follow(r, false), 0);
        assert_eq!((name.as_str(), feature, path.as_slice()), ("F3:link:b", 3, &[][..]));
        let r = BodyReference { body: &mut owner, feature: Some(&mut feature), path: Some(&mut path), names: vec![&mut name] };
        assert!(body.names_it(&r, true));
        assert_eq!(body.follow(r, true), 0);
        assert_eq!(name, "F3:link:a");
        let r = BodyReference { body: &mut owner, feature: Some(&mut feature), path: Some(&mut path), names: vec![&mut name] };
        assert!(!remade().names_it(&r, false));
    }

    #[test]
    fn the_log_undoes_its_own_changes_then_makes_the_others() {
        let mut base = RemadeLog::default();
        base.note(vec![remade()]);
        let (mut a, mut b) = (base.clone(), base.clone());
        a.note(vec![RemadeBody { from: 9, to: 20, ..remade() }]);
        b.note(vec![RemadeBody { from: 9, to: 30, ..remade() }]);
        let steps = a.steps_to(&b);
        let tos: Vec<(u64, bool)> = steps.iter().map(|(s, back)| (s[0].to, *back)).collect();
        assert_eq!(tos, vec![(20, true), (30, false)]);
        assert!(base.steps_to(&base.clone()).is_empty());
        assert_eq!(base.steps_to(&a).len(), 1);
    }

    /// The log keeps a change as long as Undo can go back past it: a drawing from before as many
    /// Break Links as the model's undo history holds still follows them.
    #[test]
    fn the_log_reaches_as_far_back_as_undo() {
        let mut base = RemadeLog::default();
        base.note(vec![remade()]);
        let mut later = base.clone();
        for to in 0..200 {
            later.note(vec![RemadeBody { from: 9 + to, to: 10 + to, ..remade() }]);
        }
        assert_eq!(base.steps_to(&later).len(), 200);
        assert_eq!(later.steps_to(&base).len(), 200);
    }
}
