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
        // Plan the sibling groups before allocating the output. Each group points to the
        // parent placement and to its children in the tree. Walking siblings from the back
        // keeps the same expansion order as a stack of whole placements.
        let top = self.children(root);
        let mut count = 1 + top.len();
        let mut groups = vec![(0, top)];
        let mut pending = vec![(1, top.iter().enumerate())];
        let mut complete = true;
        while let Some((first, siblings)) = pending.last_mut() {
            let Some((offset, o)) = siblings.next_back() else {
                pending.pop();
                continue;
            };
            if count > MAX_PLACEMENTS {
                complete = false;
                break;
            }
            let parent = *first + offset;
            let children = self.children(o.component);
            if children.is_empty() {
                continue;
            }
            if pending.len() > MAX_PLACEMENT_DEPTH {
                complete = false;
                continue;
            }
            groups.push((parent, children));
            pending.push((count, children.iter().enumerate()));
            count += children.len();
        }

        let mut out = Vec::with_capacity(count);
        out.push((root, Vec::new(), IDENTITY));
        for (parent, children) in groups {
            for o in children {
                let Some((_, prefix, m)) = out.get(parent) else { return (out, false) };
                let mut path = Vec::with_capacity(prefix.len() + 1);
                path.extend_from_slice(prefix);
                path.push(o.id);
                let w = mat_mul(m, &transform(&path, o));
                out.push((o.component, path, w));
            }
        }
        (out, complete)
    }
}

#[cfg(test)]
#[path = "occurrence_tree_tests.rs"]
mod tests;
