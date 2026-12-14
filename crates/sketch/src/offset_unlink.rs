//! Offsets are plain geometry (owner, 2026-12-13): once the Offset tool has made its curves, the
//! source and the offset move on their own. A sketch saved while offsets stayed linked keeps its
//! association records until its next edit, which unlinks them where they are. A script may still
//! ask `sketch.offset` for a linked offset; its records say so (`linked`) and stay.
use crate::{ConstraintKind, CurveKind, Sketch, SketchError};
use std::collections::{BTreeMap, BTreeSet, HashSet};

type Result<T> = std::result::Result<T, SketchError>;

impl Sketch {
    /// Whether any offset still follows its source.
    pub fn has_offset_links(&self) -> bool {
        !self.offsets.is_empty() || !self.freeform_offsets.is_empty() || !self.freeform_chain_offsets.is_empty()
    }

    /// Whether an offset an older Offset saved still follows its source (one the next edit
    /// releases, see [`Sketch::unlink_offsets`]).
    pub fn has_released_offset_links(&self) -> bool {
        self.offsets.iter().any(|o| !o.linked)
            || self.freeform_offsets.iter().any(|o| !o.linked)
            || self.freeform_chain_offsets.iter().any(|o| !o.linked)
    }

    /// Mark every offset of the sketch as asked to stay linked (`sketch.offset`'s `linked`).
    pub fn keep_offsets_linked(&mut self) {
        self.offsets.iter_mut().for_each(|o| o.linked = true);
        self.freeform_offsets.iter_mut().for_each(|o| o.linked = true);
        self.freeform_chain_offsets.iter_mut().for_each(|o| o.linked = true);
    }

    /// The ids of the convex-outline offsets whose boundaries features may select by association,
    /// for the caller to freeze those selections before [`Sketch::unlink_offsets`].
    pub fn offset_boundary_associations(&self) -> Vec<String> {
        self.offsets.iter().filter(|o| !o.linked).filter_map(|o| o.topology.as_ref()).map(|t| t.id.clone()).collect()
    }

    /// Turn every offset not asked to stay linked into ordinary curves where they are now, without rebuilding or solving
    /// anything: the association records go, with the distance dimensions and the Parallels the
    /// Offset tool tied each output line to its source with; the output ends it held are freed;
    /// and an output arc or circle sharing its source's centre gets its own point there. Returns
    /// whether anything was unlinked.
    pub fn unlink_offsets(&mut self) -> Result<bool> {
        if !self.has_released_offset_links() {
            return Ok(false);
        }
        let mut outputs: HashSet<String> = HashSet::new();
        let mut pairs: Vec<(String, String)> = Vec::new();
        for offset in self.offsets.iter().filter(|o| !o.linked) {
            outputs.extend(offset.outputs.iter().cloned());
            if let Some(topology) = &offset.topology {
                outputs.extend(topology.roles.iter().map(|r| r.output.clone()));
            }
            for (i, (source, _)) in offset.sources.iter().enumerate() {
                let output = match &offset.topology {
                    Some(t) => t.roles.get(i).map(|r| r.output.clone()),
                    None => offset.outputs.get(i).cloned(),
                };
                if let Some(output) = output {
                    pairs.push((source.clone(), output));
                }
            }
        }
        for offset in self.freeform_offsets.iter().filter(|o| !o.linked) {
            outputs.insert(offset.output.clone());
        }
        for offset in self.freeform_chain_offsets.iter().filter(|o| !o.linked) {
            outputs.extend(offset.outputs.iter().cloned());
        }
        // Points the outputs hold: their ends (and a free-form output's every point).
        let mut held: BTreeSet<usize> = BTreeSet::new();
        let mut centres: BTreeSet<usize> = BTreeSet::new();
        for curve in self.curves.iter().filter(|c| outputs.contains(&c.id)) {
            match curve.kind {
                CurveKind::Line { a, b } => held.extend([a, b]),
                CurveKind::Arc { c, a, b } => {
                    held.extend([a, b]);
                    centres.insert(c);
                }
                CurveKind::Circle { c, .. } => {
                    centres.insert(c);
                }
                ref other => held.extend(other.point_ids()),
            }
        }
        // A centre an output shares with a curve that is not an output (its source) is detached,
        // so moving the source's centre leaves the offset where it is.
        let mut detached: BTreeMap<usize, usize> = BTreeMap::new();
        for centre in centres {
            let shared = self.curves.iter().any(|c| !outputs.contains(&c.id) && c.kind.uses(centre));
            if shared {
                let at = self.points.get(centre).map(|p| p.pos).ok_or_else(|| SketchError::Invalid("missing offset centre".into()))?;
                detached.insert(centre, self.add_point(at, None)?);
            }
        }
        for curve in &mut self.curves {
            if outputs.contains(&curve.id)
                && let CurveKind::Arc { c, .. } | CurveKind::Circle { c, .. } = &mut curve.kind
                && let Some(&point) = detached.get(c)
            {
                *c = point;
            }
        }
        for point in held {
            if point != 0
                && let Some(p) = self.points.get_mut(point)
            {
                p.fixed = false;
            }
        }
        let index: BTreeMap<&str, usize> = self.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
        let tied: HashSet<(usize, usize)> =
            pairs.iter().filter_map(|(s, o)| Some((*index.get(s.as_str())?, *index.get(o.as_str())?))).flat_map(|(s, o)| [(s, o), (o, s)]).collect();
        self.constraints.retain(|c| match &c.kind {
            ConstraintKind::OffsetDistance { output, .. } => !outputs.contains(output),
            ConstraintKind::Parallel { a, b } => !tied.contains(&(*a, *b)),
            _ => true,
        });
        self.offsets.retain(|o| o.linked);
        self.freeform_offsets.retain(|o| o.linked);
        self.freeform_chain_offsets.retain(|o| o.linked);
        Ok(true)
    }
}
