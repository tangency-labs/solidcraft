//! Merge Edge on the edited Form: two open rims of its base cage become one, or a rim of another
//! Form joins one of this Form's and brings its whole cage along. One undo step either way.
use super::*;
use crate::schema::forms_prototype::MergeEdgeReply;
use solidcraft_feature_forms::merge_edge::Keep;

/// A rim as a set of edges, each with its lower point first.
type Rim = BTreeSet<(usize, usize)>;

fn rim(edges: &[[usize; 2]]) -> Rim {
    edges.iter().map(|&[a, b]| (a.min(b), a.max(b))).collect()
}

impl Form {
    fn check_merge_edge(&self) -> Result<()> {
        if self.hierarchy.is_some() {
            return Err(error("Merge Edge requires a base cage without local refinement or dissolved seams"));
        }
        if self.profile.is_some() {
            return Err(error("Form Surface keeps its fixed source boundary and guide grid"));
        }
        if self.matching.is_some() {
            return Err(error("changing a matched opening's topology requires matching the new opening again"));
        }
        Ok(())
    }

    /// Merge the open rim `second` into the open rim `first`, both on this Form. With symmetry on,
    /// the mirror images or turned copies of the two rims merge too, and the Form keeps its
    /// symmetry or the merge is refused.
    pub fn merge_edge(&mut self, first: &[[usize; 2]], second: &[[usize; 2]], keep: Keep) -> Result<MergeEdgeReply> {
        self.check_merge_edge()?;
        // The pair of rims as given, then its copies under the symmetry, each pair once.
        let mut pairs = vec![(first.to_vec(), second.to_vec())];
        if let Some(symmetry) = &self.symmetry {
            let image = |edges: &[[usize; 2]]| {
                let copy = |&[a, b]: &[usize; 2]| Ok([symmetry.image(a).map_err(error)?, symmetry.image(b).map_err(error)?]);
                edges.iter().map(copy).collect::<Result<Vec<_>>>()
            };
            for _ in 1..symmetry.order() {
                let Some((first, second)) = pairs.last() else { break };
                let next = (image(first)?, image(second)?);
                pairs.push(next);
            }
            let mut kept: Vec<(Vec<[usize; 2]>, Vec<[usize; 2]>)> = Vec::new();
            for (first, second) in pairs {
                let (a, b) = (rim(&first), rim(&second));
                let same = |(other_first, other_second): &(Vec<[usize; 2]>, Vec<[usize; 2]>)| {
                    let (c, d) = (rim(other_first), rim(other_second));
                    (a == c && b == d) || (a == d && b == c)
                };
                if kept.iter().any(same) {
                    continue;
                }
                let overlaps = |(other_first, other_second): &(Vec<[usize; 2]>, Vec<[usize; 2]>)| {
                    let taken: Rim = rim(other_first).union(&rim(other_second)).copied().collect();
                    a.iter().chain(&b).any(|edge| taken.contains(edge))
                };
                if kept.iter().any(overlaps) {
                    return Err(error(
                        "with symmetry on, the two rims and their copies on the other side share some edges but not all; select rims that lie \
                         on one side, or that are their own copies, or turn symmetry off",
                    ));
                }
                kept.push((first, second));
            }
            pairs = kept;
        }
        let mut cage = self.cage.clone();
        let mut map: BTreeMap<usize, usize> = (0..cage.points.len()).map(|id| (id, id)).collect();
        let mut told = MergeEdgeReply { merged: 0, gap: 0.0, flipped: false, second: second.to_vec(), copies: pairs.len() };
        for (first, second) in pairs {
            // Earlier merges renumbered the points.
            let moved = |edges: &[[usize; 2]]| -> Result<Vec<[usize; 2]>> {
                let to = |v: usize| map.get(&v).copied().ok_or_else(|| error(format!("point {v} is not a point of this Form")));
                edges.iter().map(|&[a, b]| Ok([to(a)?, to(b)?])).collect()
            };
            let merged = cage.merge_rims(None, &moved(&first)?, Some(&moved(&second)?), keep).map_err(error)?;
            map = map.into_iter().filter_map(|(id, old)| Some((id, *merged.map.get(&old)?))).collect();
            cage = merged.cage;
            told.merged += merged.pairs;
            told.gap = told.gap.max(merged.gap);
            told.flipped |= merged.flipped;
        }
        self.kept_symmetry(&cage)?;
        self.replace_cage(cage, Some(&map))?;
        Ok(told)
    }

    /// Merge an open rim of another Form into the open rim `first` of this one. The other Form's
    /// cage becomes part of this Form's; `second` names its edges, or its nearest stretch is taken.
    /// With symmetry on the result must have it too.
    pub fn merge_edge_with(
        &mut self,
        other: &crate::doc::forms::Definition,
        first: &[[usize; 2]],
        second: Option<&[[usize; 2]]>,
        keep: Keep,
    ) -> Result<MergeEdgeReply> {
        self.check_merge_edge()?;
        if other.hierarchy.is_some() {
            return Err(error("Merge Edge requires base cages without local refinement or dissolved seams; the other Form is refined"));
        }
        if !other.frozen.is_empty() {
            return Err(error("the other Form has frozen points; unfreeze them there first"));
        }
        let mut cage = other.cage.clone();
        other.placement.validate()?;
        for p in &mut cage.points {
            *p = self.placement.local_point(other.placement.point(*p));
        }
        // This Form's points keep their numbers; a frozen one that would move refuses the merge.
        let merged = self.cage.merge_rims(Some(&cage), first, second, keep).map_err(error)?;
        // A match goes with its opening: refused while any point of that opening is still on a rim.
        if let Some(matched) = other.matched_opening()? {
            let open: BTreeSet<usize> = merged.cage.boundary_loops().map_err(error)?.into_iter().flatten().collect();
            if matched.iter().any(|v| merged.other.get(v).is_none_or(|v| open.contains(v))) {
                return Err(objects::match_would_be_lost("to merge with"));
            }
        }
        let mut definition = self.definition();
        if let Some(pipe) = &mut definition.pipe {
            pipe.follow_path = false;
        }
        definition.symmetry = self.kept_symmetry(&merged.cage)?;
        definition.cage = merged.cage;
        self.adopt_definition(definition, true, true)?;
        Ok(MergeEdgeReply { merged: merged.pairs, gap: merged.gap, flipped: merged.flipped, second: merged.second, copies: 1 })
    }

    /// This Form's symmetry in the merged cage, its faces and creases included, or why the merge is
    /// refused with symmetry on.
    fn kept_symmetry(&self, merged: &Cage) -> Result<Option<solidcraft_feature_forms::symmetry::Symmetry>> {
        let Some(symmetry) = &self.symmetry else { return Ok(None) };
        let kept = symmetry.rederive(merged).and_then(|found| found.validate_reflection(merged).map(|()| found));
        kept.map(Some).map_err(|why| {
            error(format!(
                "the merged Form would not keep its symmetry ({}); merge rims whose copies on the other side merge the same way, or turn symmetry off \
                 first",
                why.0
            ))
        })
    }
}
