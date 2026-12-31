//! The curves an offset was made from, once it was released into ordinary curves that are held at
//! its distance by dimensions (a fillet or trim of one of its corners does that).
//!
//! Those dimensions read the same both ways, but the copies follow the sources: a new distance
//! moves the copies. Where the sources have room to move as well, a plain solve would share the
//! change between the two (#10658).

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Constraint, ConstraintKind, CurveKind, Sketch, TwoCircles};
use crate::solver::{DrivingValues, Hold};

impl Sketch {
    /// The values this sketch has now differ from `old` only in the distances of released offsets:
    /// the solve after that edit keeps their sources in place by itself.
    pub fn moves_released_offsets_only(&self, old: &DrivingValues) -> bool {
        self.released_offset_sources(old).is_some()
    }

    /// What stays in place when the values in `old` changed to the ones this sketch has now: the
    /// sources of the released offsets whose distance changed. `None` when no such distance
    /// changed, or when anything else did, which may have to move a source.
    pub(crate) fn released_offset_sources(&self, old: &DrivingValues) -> Option<Hold> {
        let mut pairs: BTreeMap<&str, Vec<(usize, usize)>> = BTreeMap::new();
        for c in &self.constraints {
            let (Some(now), Some(was)) = (c.kind.value(), old.get(&c.id)) else { continue };
            if c.driven || now == *was {
                continue;
            }
            pairs.entry(c.param.as_deref()?).or_default().push(self.released_pair(c)?);
        }
        // One parameter that drives several distances is what a released offset leaves; a
        // dimension placed by hand has a parameter to itself and either side of it may move.
        if pairs.is_empty() || pairs.values().any(|of_one| of_one.len() < 2) {
            return None;
        }
        // The copies of one instance are the sources of the next, and move.
        let copies: BTreeSet<usize> = pairs.values().flatten().map(|(_, copy)| *copy).collect();
        let mut hold = Hold::default();
        for (source, _) in pairs.values().flatten().filter(|(source, _)| !copies.contains(source)) {
            hold.points.extend(self.curves.get(*source)?.kind.point_ids());
            hold.radii.push(*source);
        }
        (!hold.radii.is_empty()).then_some(hold)
    }

    /// The source and the copy a dimension of a released offset holds apart: a line parallel to
    /// its source with a point of it dimensioned to the source, or two concentric circles or arcs.
    fn released_pair(&self, c: &Constraint) -> Option<(usize, usize)> {
        match c.kind {
            ConstraintKind::PointLineDistance { p, l, .. } => self.constraints.iter().find_map(|k| {
                let ConstraintKind::Parallel { a, b } = k.kind else { return None };
                let copy = if a == l {
                    b
                } else if b == l {
                    a
                } else {
                    return None;
                };
                self.is_on_line(p, copy).then_some((l, copy))
            }),
            ConstraintKind::CircleCircleDistance { a, b, circles: TwoCircles::Nested, .. } => Some((a, b)),
            _ => None,
        }
    }

    /// Point `p` is an end of line `l` or held on it (a corner kept where a fillet cut it off).
    fn is_on_line(&self, p: usize, l: usize) -> bool {
        matches!(self.curves.get(l).map(|c| &c.kind), Some(CurveKind::Line { a, b }) if *a == p || *b == p)
            || self.constraints.iter().any(|k| !k.driven && k.kind == ConstraintKind::PointOnCurve { p, c: l })
    }
}
