//! A drawing's references to a placed body, and the placements a view shows or hides, follow a
//! placement that gets another parent and a body that gets another component (#41888).
//!
//! What moved is read from the two designs, as [`Document::drawing_as_named_in_with`] reads the
//! renamed bodies: a command, an undo or redo of it, and a drawing's own undo after it all give the
//! same path. The path only says through which placements the body is read; where it is measured
//! still comes from the design.

use std::collections::HashMap;
use std::sync::Arc;

use super::Drawing;
use crate::drawing_view::{HiddenBody, OccurrencePaths};
use crate::{Document, FeatureKind, IDENTITY, MAX_PLACEMENT_DEPTH, Mat, mat_mul};

/// The most placements looked through for the one that is where the reference was. With more, no reference
/// follows: a second one in the same place could be among those not looked at.
const MAX_FOUND: usize = 256;

/// How the paths of `from` read in `to`, for the bodies named as `named` says there.
struct Moved<'a> {
    from: &'a Document,
    to: &'a Document,
    named: &'a dyn Fn(&str) -> String,
    /// [`moved_bodies`] of each design, read once for all references.
    were: HashMap<&'a str, (u64, u64, Mat)>,
    are: HashMap<&'a str, (u64, u64, Mat)>,
}

/// The bodies moved to another component (`component.move_bodies`), by name: the component each was in
/// before its first move, the one its last move took it to, and what the moves took its geometry through.
/// A suppressed or rolled back move counts too: its references wait for it to come back.
fn moved_bodies(doc: &Document) -> HashMap<&str, (u64, u64, Mat)> {
    let mut found: HashMap<&str, (u64, u64, Mat)> = HashMap::new();
    for f in &doc.features {
        if let FeatureKind::BodyTransfer { bodies, from, to, transform } = &f.kind {
            for body in bodies {
                let moved = found.entry(body.0.as_str()).or_insert((*from, *from, IDENTITY));
                (moved.1, moved.2) = (*to, mat_mul(transform, &moved.2));
            }
        }
    }
    found
}

/// Every path to occurrence `id`; `None` when there are more than [`MAX_FOUND`].
fn paths_to(doc: &Document, id: u64, depth: usize) -> Option<Vec<Vec<u64>>> {
    let Some(o) = doc.occurrences.iter().find(|o| o.id == id) else { return Some(Vec::new()) };
    let mut paths = paths_of(doc, o.parent, depth)?;
    paths.iter_mut().for_each(|path| path.push(id));
    Some(paths)
}

/// Every path to a placement of `component`, `[]` alone for the design itself; `None` when there are more
/// than [`MAX_FOUND`], or they go deeper than a design may.
fn paths_of(doc: &Document, component: u64, depth: usize) -> Option<Vec<Vec<u64>>> {
    if component == 0 {
        return Some(vec![Vec::new()]);
    }
    if depth >= MAX_PLACEMENT_DEPTH {
        return None;
    }
    let mut paths = Vec::new();
    for o in doc.occurrences.iter().filter(|o| o.component == component) {
        paths.extend(paths_to(doc, o.id, depth.saturating_add(1))?);
        if paths.len() > MAX_FOUND {
            return None;
        }
    }
    Some(paths)
}

/// Whether two frames put the same geometry in the same place, to a millionth of a millimetre.
fn same_place(a: &Mat, b: &Mat) -> bool {
    let near = |row: usize, within: f64| a.get(row).zip(b.get(row)).is_some_and(|(a, b)| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= within));
    (0..3).all(|row| near(row, 1e-8)) && near(3, 1e-6)
}

impl Moved<'_> {
    /// The new path of a placement, or of body `body` placed by it, when it moved: `None` when it
    /// did not, is gone, or can't be told from another placement of the same part. An empty path to a
    /// body of a part is that part's first placement, and stays so. `made_by` is the feature the reference
    /// says made the body: a body another feature makes there was remade, not moved, and its references
    /// follow it by [`super::remade`], path included.
    fn path(&self, body: Option<&str>, made_by: Option<u64>, path: &[u64]) -> Option<Vec<u64>> {
        #[cfg(test)]
        tests::LOOKED_AT.with(|n| n.set(n.get() + 1));
        let (component, frame) = self.from.stored_path_placement(path)?;
        if let Some(body) = body.filter(|_| made_by.is_none_or(|id| self.to.feature(id).is_some())) {
            let (was, now) = (self.were.get(body).copied(), self.are.get((self.named)(body).as_str()).copied());
            // Where it was before its first move, for the design that has none of them.
            let start = was.or(now).map(|(first, ..)| (first, first, IDENTITY));
            if let (Some((_, owner, old)), Some((_, new_owner, new))) = (was.or(start), now.or(start))
                && owner == component
                && owner != new_owner
            {
                let once = paths_of(self.from, owner, 0).is_some_and(|paths| paths.len() == 1);
                return self.found(paths_of(self.to, new_owner, 0)?, once, &mat_mul(&frame, &old), &new);
            }
        }
        if self.to.stored_path_placement(path).is_some_and(|(c, _)| c == component) {
            return None;
        }
        let id = *path.last()?;
        if self.to.occurrences.iter().find(|o| o.id == id)?.component != component {
            return None;
        }
        let once = paths_to(self.from, id, 0).is_some_and(|paths| paths.len() == 1);
        self.found(paths_to(self.to, id, 0)?, once, &frame, &IDENTITY)
    }

    /// The one of `paths` the reference means: the only one when it had only one before (`once`), else
    /// the one that puts the geometry, `local` in its frame, where it was in the world.
    fn found(&self, mut paths: Vec<Vec<u64>>, once: bool, world: &Mat, local: &Mat) -> Option<Vec<u64>> {
        if !once || paths.len() != 1 {
            paths.retain(|path| self.to.stored_path_placement(path).is_some_and(|(_, frame)| same_place(&mat_mul(&frame, local), world)));
        }
        let path = paths.pop()?;
        paths.is_empty().then_some(path)
    }

    fn paths(&self, paths: &mut Option<OccurrencePaths>) {
        let Some(saved) = paths.as_ref() else { return };
        // `[]` is the design's own bodies, which no placement moves.
        let next: Vec<Vec<u64>> = saved
            .iter()
            .map(|path| Some(path).filter(|p| !p.is_empty()).and_then(|p| self.path(None, None, p)).unwrap_or_else(|| path.clone()))
            .collect();
        if next[..] != saved[..] {
            *paths = Some(next.into());
        }
    }
}

impl Document {
    /// `drawing`, a drawing of this design, with its paths as they are in `other`, another state of
    /// this design where placements may have other parents and bodies other components. `named`
    /// gives a body's name there. `None` when none of its paths changes. A drawing of another design's
    /// file (`drawing.create`'s linked source) is left alone: its paths are that design's, and an id of it
    /// can be one of this design's too.
    pub(crate) fn drawing_as_placed_in(&self, drawing: &Drawing, other: &Document, named: &dyn Fn(&str) -> String) -> Option<Drawing> {
        if !self.places_otherwise(other) || drawing.sources.iter().any(|source| source.path.is_some()) {
            return None;
        }
        let moved = Moved { from: self, to: other, named, were: moved_bodies(self), are: moved_bodies(other) };
        let mut out = drawing.clone();
        out.each_reference_mut(&mut |r| {
            if let Some(path) = r.path
                && let Some(new) = moved.path(Some(r.body), r.feature.as_deref().copied(), path)
            {
                *path = new;
            }
        });
        // A balloon points at a part: on a body of the design itself it has none, and stays lost.
        for b in out.balloons.iter_mut().filter(|b| b.edge.path.is_empty()) {
            if let Some(was) = drawing.balloons.by_id(b.id) {
                *b = Arc::new(was.clone());
            }
        }
        for view in &mut out.views {
            let settings = &mut Arc::make_mut(view).settings;
            moved.paths(&mut settings.occurrences);
            moved.paths(&mut settings.hide);
            if let Some(hidden) = &settings.hide_bodies {
                let next: Vec<HiddenBody> = hidden
                    .iter()
                    .map(|b| HiddenBody { path: moved.path(Some(&b.body), None, &b.path).unwrap_or_else(|| b.path.clone()), body: b.body.clone() })
                    .collect();
                if next[..] != hidden[..] {
                    settings.hide_bodies = Some(next.into());
                }
            }
        }
        (out != *drawing && out.validate().is_ok()).then_some(out)
    }

    /// Whether `other` has a placement of this design under another parent, or another list of body
    /// moves: without either no path changes.
    fn places_otherwise(&self, other: &Document) -> bool {
        // A move can be edited to take its bodies elsewhere: its definition counts, not only that it is there.
        fn moves(doc: &Document) -> impl Iterator<Item = (u64, &FeatureKind)> + '_ {
            doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::BodyTransfer { .. })).map(|f| (f.id, &f.kind))
        }
        if !moves(self).eq(moves(other)) {
            return true;
        }
        // Nearly every command leaves the placements listed as they were: told without gathering them.
        let (mine, theirs) = (&self.occurrences, &other.occurrences);
        if mine.len() == theirs.len() && mine.iter().zip(theirs).all(|(a, b)| (a.id, a.parent) == (b.id, b.parent)) {
            return false;
        }
        let parents: HashMap<u64, u64> = theirs.iter().map(|o| (o.id, o.parent)).collect();
        mine.iter().any(|o| parents.get(&o.id).is_some_and(|parent| *parent != o.parent))
    }

    /// The drawings of this design whose paths change to follow what moved since `before`, the design
    /// before a command, each with its new paths.
    pub fn drawings_following_moves(&self, before: &Document) -> Vec<Arc<Drawing>> {
        if self.drawings.is_empty() || !before.places_otherwise(self) {
            return Vec::new();
        }
        self.drawings.iter().filter_map(|d| before.drawing_as_placed_in(d, self, &str::to_string)).map(Arc::new).collect()
    }
}

#[cfg(test)]
#[path = "moved_tests.rs"]
mod tests;
