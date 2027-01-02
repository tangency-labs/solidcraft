//! Copying offsets with their curves (#31484). An offset is more than its dimension: the sketch
//! keeps a record of the curves it follows and the curves it made, by id. A copy of those curves
//! needs a record of its own, over the copies' ids, before a dimension can drive it.
use std::collections::{BTreeMap, BTreeSet};

use crate::freeform_offset::{FreeformChainOffset, FreeformOffset};
use crate::model::Result;
use crate::offset_topology::MAX_GROUPS;
use crate::{OffsetChain, OffsetRoleKind, Sketch, SketchError};

/// The offsets copied with their curves, still over the ids of the sketch they were copied from.
#[derive(Clone, Debug, Default)]
pub struct CopiedOffsets {
    analytic: Vec<OffsetChain>,
    freeform: Vec<FreeformOffset>,
    freeform_chains: Vec<FreeformChainOffset>,
    /// Which of the free-form ones keep clear of their whole source ([`Sketch::clear_offsets`]).
    clear: Vec<String>,
}

impl CopiedOffsets {
    /// Whether one of them made curve `output`, or keeps that id for a corner arc it has no room
    /// for now.
    pub fn owns_output(&self, output: &str) -> bool {
        self.analytic.iter().any(|o| o.owns_output(output))
            || self.freeform.iter().any(|o| o.output == output)
            || self.freeform_chains.iter().any(|o| o.outputs.iter().any(|id| id == output))
    }
}

impl Sketch {
    /// The offsets whose sources and outputs are all among the curves `copied`. An offset copied
    /// in part is left out: its curves are then plain geometry.
    pub fn offsets_among(&self, copied: &BTreeSet<&str>) -> CopiedOffsets {
        let has = |id: &String| copied.contains(id.as_str());
        let all = |sources: &[(String, bool)], outputs: &[String]| sources.iter().all(|(id, _)| has(id)) && outputs.iter().all(has);
        let freeform: Vec<_> = self.freeform_offsets.iter().filter(|o| has(&o.source) && has(&o.output)).cloned().collect();
        let freeform_chains: Vec<_> = self.freeform_chain_offsets.iter().filter(|o| all(&o.sources, &o.outputs)).cloned().collect();
        let first: BTreeSet<&String> = freeform.iter().map(|o| &o.output).chain(freeform_chains.iter().filter_map(|o| o.outputs.first())).collect();
        let clear = self.clear_offsets.iter().filter(|id| first.contains(id)).cloned().collect();
        CopiedOffsets { analytic: self.offsets.iter().filter(|o| all(&o.sources, &o.outputs)).cloned().collect(), freeform, freeform_chains, clear }
    }

    /// Make `copied` again on the copies of its curves, which the sketch already has. `ids` gives
    /// the id each copied curve and point has here. The ids an offset keeps for corner arcs it has
    /// no room for now get new ones too, which are added to `ids`.
    pub fn add_copied_offsets(&mut self, copied: &CopiedOffsets, ids: &mut BTreeMap<String, String>) -> Result<()> {
        // The points an offset places are fixed, and the checks every refresh makes expect it.
        let mut placed = BTreeSet::new();
        for offset in &copied.analytic {
            let mut offset = offset.clone();
            if let Some(topology) = &mut offset.topology {
                if self.offsets.iter().filter(|o| o.topology.is_some()).count() >= MAX_GROUPS {
                    return Err(SketchError::TooLarge);
                }
                topology.id = self.fresh("o")?;
                for role in &mut topology.roles {
                    if role.retired {
                        let id = self.fresh(if role.kind == OffsetRoleKind::Arc { "a" } else { "l" })?;
                        ids.insert(role.output.clone(), id);
                    }
                    for id in [&mut role.output, &mut role.start, &mut role.end] {
                        rename(id, ids)?;
                    }
                    placed.extend([role.start.clone(), role.end.clone()]);
                }
            }
            offset.sources.iter_mut().map(|(id, _)| id).chain(&mut offset.outputs).try_for_each(|id| rename(id, ids))?;
            // An arc the offset left out may not be among the copied curves.
            offset.left_out = offset.left_out.iter().filter_map(|id| ids.get(id).cloned()).collect();
            self.offsets.push(offset);
        }
        let mut splines = BTreeSet::new();
        for offset in &copied.freeform {
            let mut offset = offset.clone();
            rename(&mut offset.source, ids)?;
            rename(&mut offset.output, ids)?;
            splines.insert(offset.output.clone());
            self.freeform_offsets.push(offset);
        }
        for offset in &copied.freeform_chains {
            let mut offset = offset.clone();
            offset.sources.iter_mut().map(|(id, _)| id).chain(&mut offset.outputs).try_for_each(|id| rename(id, ids))?;
            self.freeform_chain_offsets.push(offset);
        }
        for id in &copied.clear {
            let mut id = id.clone();
            rename(&mut id, ids)?;
            self.clear_offsets.push(id);
        }
        if placed.is_empty() && splines.is_empty() {
            return Ok(());
        }
        let nodes: BTreeSet<usize> = self.curves.iter().filter(|c| splines.contains(&c.id)).flat_map(|c| c.kind.point_ids()).collect();
        for (i, point) in self.points.iter_mut().enumerate() {
            if nodes.contains(&i) || placed.contains(&point.id) {
                point.fixed = true;
            }
        }
        Ok(())
    }
}

/// Change `id` to the id its copy has.
fn rename(id: &mut String, ids: &BTreeMap<String, String>) -> Result<()> {
    let copy = ids.get(id.as_str()).ok_or_else(|| SketchError::Unknown(id.clone()))?;
    id.clone_from(copy);
    Ok(())
}
