//! A drawing's references to a placed body, and the placements a view shows or hides, follow a
//! placement that gets another parent and a body that gets another component (#41888).
//!
//! What moved is read from the two designs, as [`Document::drawing_as_named_in_with`] reads the
//! renamed bodies: a command, an undo or redo of it, and a drawing's own undo after it all give the
//! same path. The path only says through which placements the body is read; where it is measured
//! still comes from the design.

use std::sync::Arc;

use super::Drawing;
use crate::drawing_view::{HiddenBody, OccurrencePaths};
use crate::{Document, FeatureKind, IDENTITY, MAX_PLACEMENT_DEPTH, Mat, mat_mul};

/// The most placements looked through for the one that is where the reference was.
const MAX_FOUND: usize = 256;

/// How the paths of `from` read in `to`, for the bodies named as `named` says there.
struct Moved<'a> {
    from: &'a Document,
    to: &'a Document,
    named: &'a dyn Fn(&str) -> String,
}

/// The component body `name` was moved to last (`component.move_bodies`), and what the moves took its
/// geometry through; `None` for one never moved. A suppressed or rolled back move counts too: its
/// references wait for it to come back.
fn moved_to(doc: &Document, name: &str) -> Option<(u64, u64, Mat)> {
    let mut found: Option<(u64, u64, Mat)> = None;
    for f in &doc.features {
        if let FeatureKind::BodyTransfer { bodies, from, to, transform } = &f.kind
            && bodies.iter().any(|b| b.0 == name)
        {
            let (first, _, before) = found.unwrap_or((*from, *from, IDENTITY));
            found = Some((first, *to, mat_mul(transform, &before)));
        }
    }
    found
}

/// Every path to occurrence `id`, at most [`MAX_FOUND`].
fn paths_to(doc: &Document, id: u64, depth: usize) -> Vec<Vec<u64>> {
    let Some(o) = doc.occurrences.iter().find(|o| o.id == id) else { return Vec::new() };
    paths_of(doc, o.parent, depth)
        .into_iter()
        .map(|mut path| {
            path.push(id);
            path
        })
        .collect()
}

/// Every path to a placement of `component`, at most [`MAX_FOUND`]: `[]` alone for the design itself.
fn paths_of(doc: &Document, component: u64, depth: usize) -> Vec<Vec<u64>> {
    if component == 0 {
        return vec![Vec::new()];
    }
    if depth >= MAX_PLACEMENT_DEPTH {
        return Vec::new();
    }
    let placed = doc.occurrences.iter().filter(|o| o.component == component);
    placed.flat_map(|o| paths_to(doc, o.id, depth.saturating_add(1))).take(MAX_FOUND).collect()
}

/// Whether two frames put the same geometry in the same place, to a millionth of a millimetre.
fn same_place(a: &Mat, b: &Mat) -> bool {
    let near = |row: usize, within: f64| a.get(row).zip(b.get(row)).is_some_and(|(a, b)| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= within));
    (0..3).all(|row| near(row, 1e-8)) && near(3, 1e-6)
}

impl Moved<'_> {
    /// The new path of a placement, or of body `body` placed by it, when it moved: `None` when it
    /// did not, is gone, or can't be told from another placement of the same part.
    fn path(&self, body: Option<&str>, path: &[u64]) -> Option<Vec<u64>> {
        let (component, frame) = self.from.stored_path_placement(path)?;
        if let Some(body) = body {
            let (was, now) = (moved_to(self.from, body), moved_to(self.to, &(self.named)(body)));
            // Where it was before its first move, for the design that has none of them.
            let start = was.or(now).map(|(first, ..)| (first, first, IDENTITY));
            if let (Some((_, owner, old)), Some((_, new_owner, new))) = (was.or(start), now.or(start))
                && owner == component
                && owner != new_owner
            {
                let once = paths_of(self.from, owner, 0).len() == 1;
                return self.found(paths_of(self.to, new_owner, 0), once, &mat_mul(&frame, &old), &new);
            }
        }
        if self.to.stored_path_placement(path).is_some_and(|(c, _)| c == component) {
            return None;
        }
        let id = *path.last()?;
        if self.to.occurrences.iter().find(|o| o.id == id)?.component != component {
            return None;
        }
        let once = paths_to(self.from, id, 0).len() == 1;
        self.found(paths_to(self.to, id, 0), once, &frame, &IDENTITY)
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
        let next: Vec<Vec<u64>> =
            saved.iter().map(|path| Some(path).filter(|p| !p.is_empty()).and_then(|p| self.path(None, p)).unwrap_or_else(|| path.clone())).collect();
        if next[..] != saved[..] {
            *paths = Some(next.into());
        }
    }
}

impl Document {
    /// `drawing`, a drawing of this design, with its paths as they are in `other`, another state of
    /// this design where placements may have other parents and bodies other components. `named`
    /// gives a body's name there. `None` when none of its paths changes. A drawing that shows another
    /// design's model too is left alone: its paths may be that design's.
    pub(super) fn drawing_as_placed_in(&self, drawing: &Drawing, other: &Document, named: &dyn Fn(&str) -> String) -> Option<Drawing> {
        if !self.places_otherwise(other) || drawing.sources.iter().any(|source| source.path.is_some()) {
            return None;
        }
        let moved = Moved { from: self, to: other, named };
        let mut out = drawing.clone();
        out.each_body(&mut |body, path| {
            // An empty path is the body's own component, wherever that is.
            if let Some(path) = path.filter(|path| !path.is_empty())
                && let Some(new) = moved.path(Some(body), path)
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
                    .map(|b| HiddenBody { path: moved.path(Some(&b.body), &b.path).unwrap_or_else(|| b.path.clone()), body: b.body.clone() })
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
        let parents: std::collections::HashMap<u64, u64> = other.occurrences.iter().map(|o| (o.id, o.parent)).collect();
        let moves = |doc: &Document| -> Vec<u64> {
            doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::BodyTransfer { .. })).map(|f| f.id).collect()
        };
        self.occurrences.iter().any(|o| parents.get(&o.id).is_some_and(|parent| *parent != o.parent)) || moves(self) != moves(other)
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
