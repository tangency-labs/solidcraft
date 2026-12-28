//! Bind the solver's rigid groups to occurrence IDs once, then return the local
//! placements a viewer needs at any sample. All frame operations use SolidCore.

use std::collections::BTreeMap;

use cad_geom::affine::from_axes;
use serde::{Deserialize, Serialize};
use solidcraft_doc::{Document, MAX_PLACEMENT_DEPTH, Mat, joints};
use solidcraft_kernel::affine::{inverse, then};

use crate::schema::motion_simulate::{GroupPose, SimulatedGroup};

#[derive(Debug, Serialize, Deserialize)]
struct Member {
    id: u64,
    group: usize,
    offset: Mat,
    /// Nearest moving ancestor's group, including across empty subassemblies.
    anchor: Option<usize>,
    /// From the anchor (or world if fixed) to this member's parent.
    to_parent: Option<Mat>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MotionPlacements(Vec<Member>);

impl MotionPlacements {
    /// Use the design at the start of the solve, before any drive is applied.
    pub fn new(doc: &Document, groups: &[SimulatedGroup]) -> Option<Self> {
        let worlds: BTreeMap<_, _> = doc.occurrences.iter().map(|o| o.id).zip(joints::occurrence_worlds(doc)).collect();
        let mut first = BTreeMap::new();
        let mut parents = BTreeMap::new();
        for o in &doc.occurrences {
            first.entry(o.component).or_insert(o.id);
            parents.insert(o.id, o.parent);
        }
        let mut moving = BTreeMap::new();
        let mut origins = BTreeMap::new();
        for g in groups {
            // assembly.mass_properties takes the first occurrence as the group's frame.
            let origin = worlds.get(g.occurrences.first()?)?;
            if origins.insert(g.group, *origin).is_some() {
                return None;
            }
            for &id in &g.occurrences {
                if moving.insert(id, g.group).is_some() {
                    return None;
                }
            }
        }
        let mut members = Vec::new();
        for g in groups {
            let from_world = inverse(origins.get(&g.group)?).ok()?;
            for &id in &g.occurrences {
                let offset = then(worlds.get(&id)?, &from_world).ok()?;
                let mut parent = *parents.get(&id)?;
                let mut anchor = None;
                let mut to_parent = None;
                for _ in 0..MAX_PLACEMENT_DEPTH {
                    if parent == 0 {
                        break;
                    }
                    let occurrence = first.get(&parent)?;
                    if to_parent.is_none() {
                        to_parent = Some(inverse(worlds.get(occurrence)?).ok()?);
                    }
                    if let Some(&group) = moving.get(occurrence) {
                        anchor = Some(group);
                        to_parent = Some(then(origins.get(&group)?, &to_parent?).ok()?);
                        break;
                    }
                    parent = *parents.get(occurrence)?;
                }
                if parent != 0 && anchor.is_none() {
                    return None;
                }
                members.push(Member { id, group: g.group, offset, anchor, to_parent });
            }
        }
        Some(Self(members))
    }

    /// Convert a complete sample independently of the order of its groups or occurrences.
    pub fn at(&self, poses: &[GroupPose]) -> Option<BTreeMap<u64, Mat>> {
        let frames: BTreeMap<_, _> = poses.iter().map(|p| (p.group, from_axes([p.x, p.y, p.z], p.origin))).collect();
        if frames.len() != poses.len() {
            return None;
        }
        let mut inverses = BTreeMap::new();
        let mut moves = BTreeMap::new();
        for m in &self.0 {
            let mut pose = then(&m.offset, frames.get(&m.group)?).ok()?;
            if let Some(group) = m.anchor {
                let back = inverses.entry(group).or_insert_with(|| frames.get(&group).and_then(|f| inverse(f).ok()));
                pose = then(&pose, back.as_ref()?).ok()?;
            }
            if let Some(local) = &m.to_parent {
                pose = then(&pose, local).ok()?;
            }
            moves.insert(m.id, pose);
        }
        Some(moves)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::affine::translation_of;
    use solidcraft_doc::Occurrence;

    #[test]
    fn motion_placements_follow_the_moving_ancestor_through_an_empty_parent() {
        let part = |id, parent, x| Occurrence {
            id,
            component: id,
            parent,
            name: format!("O{id}"),
            transform: translation_of([x, 0.0, 0.0]),
            base_transform: None,
            grounded: false,
            bom_type: None,
            expressed_moves: Vec::new(),
        };
        // At rest the child is at x=15 and its rigid partner is at x=17.
        let doc = Document { occurrences: vec![part(1, 2, 3.0), part(2, 3, 2.0), part(3, 0, 10.0), part(4, 2, 5.0)], ..Document::default() };
        let group = |group, occurrences| SimulatedGroup { group, occurrences, mass_kg: 1.0 };
        let bindings = MotionPlacements::new(&doc, &[group(4, vec![1, 4]), group(8, vec![3])]).unwrap();
        let pose = |group, y| GroupPose { group, origin: [20.0, y, 0.0], x: [0.0, 1.0, 0.0], y: [-1.0, 0.0, 0.0], z: [0.0, 0.0, 1.0] };
        // The parent now sits at (20, 2). The solver puts the child at (20, 9).
        let moves = bindings.at(&[pose(8, 0.0), pose(4, 9.0)]).unwrap();
        assert_eq!(moves[&1], translation_of([7.0, 0.0, 0.0]));
        assert_eq!(moves[&4], translation_of([9.0, 0.0, 0.0]));
        assert!(!moves.contains_key(&2));
        assert!(bindings.at(&[pose(4, 9.0)]).is_none());
        assert!(bindings.at(&[pose(4, 9.0), pose(4, 10.0)]).is_none());
    }
}
