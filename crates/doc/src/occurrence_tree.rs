//! The occurrence tree of a document: each component's child occurrences, gathered in one pass,
//! and the walk of every placement from the root over them. Walking it costs the placements,
//! where scanning every occurrence for each component visited cost placements times occurrences.

use std::collections::HashMap;

use crate::{Document, IDENTITY, MAX_PLACEMENT_DEPTH, MAX_PLACEMENTS, Mat, Occurrence, mat_mul};

/// Each component's child occurrences, in document order, as a document held them when made.
pub(crate) struct OccurrenceTree<'a> {
    children: HashMap<u64, Vec<&'a Occurrence>>,
}

impl<'a> OccurrenceTree<'a> {
    pub(crate) fn new(doc: &'a Document) -> Self {
        let mut children: HashMap<u64, Vec<&Occurrence>> = HashMap::new();
        for o in doc.active_occurrences() {
            children.entry(o.parent).or_default().push(o);
        }
        OccurrenceTree { children }
    }

    /// The occurrences placed in `component`, in document order.
    pub(crate) fn children(&self, component: u64) -> &[&'a Occurrence] {
        self.children.get(&component).map_or(&[], Vec::as_slice)
    }

    /// Check the root walk without building paths, poses or world transforms. The walk counts
    /// all siblings together, then expands the last one first. Keep one iterator per level.
    pub(crate) fn placements_complete(&self) -> bool {
        let root = self.children(0);
        let mut placed = 1 + root.len();
        let mut pending = vec![root.iter()];
        while let Some(siblings) = pending.last_mut() {
            let Some(o) = siblings.next_back() else {
                pending.pop();
                continue;
            };
            let children = self.children(o.component);
            // Crossing the count limit with the last group can still reach every placement.
            // Only an unexpanded parent means that some placement is missing.
            if children.is_empty() {
                continue;
            }
            if placed > MAX_PLACEMENTS || pending.len() > MAX_PLACEMENT_DEPTH {
                return false;
            }
            placed += children.len();
            pending.push(children.iter());
        }
        true
    }

    /// Every placement from the root: (component, occurrence path ids, world transform), with
    /// each occurrence placed in its parent by `transform`, which is given the path down to it
    /// (the same occurrence can be placed differently along different paths). Depth first,
    /// children in document order. A branch stops past [`MAX_PLACEMENT_DEPTH`] levels, the walk past [`MAX_PLACEMENTS`]
    /// placements.
    pub(crate) fn placements_with(&self, transform: impl Fn(&[u64], &Occurrence) -> Mat) -> Vec<(u64, Vec<u64>, Mat)> {
        self.placements_from(0, transform)
    }

    /// [`OccurrenceTree::placements_with`] from `root` instead of the design's root: every
    /// placement inside `root`, `root` itself first, each path and transform relative to `root`.
    pub(crate) fn placements_from(&self, root: u64, transform: impl Fn(&[u64], &Occurrence) -> Mat) -> Vec<(u64, Vec<u64>, Mat)> {
        self.walk_from(root, transform).0
    }

    /// [`OccurrenceTree::placements_from`], and whether the walk reached every placement: false
    /// when it stopped at [`MAX_PLACEMENTS`] or left a branch past [`MAX_PLACEMENT_DEPTH`].
    pub(crate) fn walk_from(&self, root: u64, transform: impl Fn(&[u64], &Occurrence) -> Mat) -> (Vec<(u64, Vec<u64>, Mat)>, bool) {
        let mut out = vec![(root, Vec::new(), IDENTITY)];
        let mut stack: Vec<(u64, Vec<u64>, Mat)> = vec![(root, Vec::new(), IDENTITY)];
        let mut complete = true;
        while let Some((comp, path, m)) = stack.pop() {
            if out.len() > MAX_PLACEMENTS {
                complete = false;
                break;
            }
            // Only this branch stops past the depth limit; the others are still walked.
            if path.len() > MAX_PLACEMENT_DEPTH {
                complete &= self.children(comp).is_empty();
                continue;
            }
            for o in self.children(comp) {
                let mut p = path.clone();
                p.push(o.id);
                let w = mat_mul(&m, &transform(&p, o));
                out.push((o.component, p.clone(), w));
                stack.push((o.component, p, w));
            }
        }
        (out, complete)
    }
}

#[cfg(test)]
#[path = "occurrence_tree_tests.rs"]
mod tests;
