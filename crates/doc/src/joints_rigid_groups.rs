//! Rigid groups: the parts an import placed (an imported assembly's), held where they are in
//! their parents by one record however many there are, where a rigid joint per placement used to.
//! The joint solver, mass properties and URDF export see the record as those rigid joints
//! ([`Document::rigid_group_joints`]); the joint list shows it as one row.

use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec3;
use serde::{Deserialize, Serialize};

use super::{Joint, JointKind, JointOrigin, Snap};
use crate::{Document, apply_point, apply_vector};

/// Occurrences that each keep their placement in their parent, as a rigid joint to the parent
/// would keep them: the parts an import made inside `component`. A part placed inside the
/// component later is not a member, so it moves on its own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RigidGroup {
    pub id: u64,
    pub name: String,
    /// The component whose parts it holds (`component.unlock` on it releases them).
    pub component: u64,
    /// The occurrences it holds, by id.
    #[serde(default)]
    pub members: Vec<u64>,
}

impl Document {
    /// The rigid group of `component` (the one `component.unlock` on it releases), if any.
    pub fn rigid_group_of(&self, component: u64) -> Option<&RigidGroup> {
        if component == 0 {
            return None;
        }
        self.assembly.rigid_groups.iter().find(|g| g.component == component)
    }

    /// The rigid group holding occurrence `occ` where it is in its parent, if any.
    pub fn rigid_group_holding(&self, occ: u64) -> Option<&RigidGroup> {
        self.assembly.rigid_groups.iter().find(|g| g.members.contains(&occ))
    }

    /// Why no joint moves occurrences `a` and `b` against each other, when rigid groups hold both
    /// in one place (`None` otherwise): both are parts of one import, or one is the import's own
    /// component. Names the component to unlock.
    pub fn locked_together(&self, a: u64, b: u64) -> Option<String> {
        if a == b || self.assembly.rigid_groups.is_empty() {
            return None;
        }
        // What an occurrence is held in, step by step outward: a group holds it at the first
        // placement of the component it sits in, as `rigid_group_joints` has it.
        let holders = |from: u64| {
            let mut out = vec![from];
            let mut at = from;
            while self.rigid_group_holding(at).is_some()
                && let Some(parent) = self.occurrences.iter().find(|o| o.id == at).map(|o| o.parent).filter(|p| *p != 0)
                && let Some(next) = self.occurrences.iter().find(|o| o.component == parent).map(|o| o.id)
                && !out.contains(&next)
            {
                out.push(next);
                at = next;
            }
            out
        };
        let (of_a, of_b) = (holders(a), holders(b));
        if !of_a.iter().any(|o| of_b.contains(o)) {
            return None;
        }
        // `a` is held in the component `b` is a placement of, or the other way round, or both are held.
        let group = if of_b.contains(&a) { self.rigid_group_holding(b) } else { self.rigid_group_holding(a) }?;
        let name = |id: u64| self.occurrences.iter().find(|o| o.id == id).map_or_else(|| id.to_string(), |o| o.name.clone());
        let holder = |g: &RigidGroup| self.components.iter().find(|c| c.id == g.component).map_or_else(|| g.name.clone(), |c| c.name.clone());
        let (first, held_in) = (self.rigid_groups_inside(group), holder(group));
        let how = if first.is_empty() {
            format!("right-click {held_in} in the Browser and choose Placement > Unlock Contents (component.unlock) first")
        } else {
            let order: Vec<String> = first.into_iter().chain([group]).map(holder).collect();
            format!(
                "right-click each of these in the Browser, in this order, and choose Placement > Unlock Contents (component.unlock) first: {}",
                order.join(", ")
            )
        };
        Some(format!(
            "{} and {} are locked together in {held_in} by a rigid group, so no joint moves them against each other: {how}",
            name(a),
            name(b)
        ))
    }

    /// The other rigid groups that hold something inside `group`'s component (an assembly imported
    /// into an import), innermost first: `component.unlock` refuses `group`'s while one is left.
    fn rigid_groups_inside(&self, group: &RigidGroup) -> Vec<&RigidGroup> {
        let parents: BTreeMap<_, _> = self.occurrences.iter().filter(|o| o.parent != 0).map(|o| (o.id, o.parent)).collect();
        let holds_inside =
            |g: &RigidGroup| g.members.iter().filter_map(|id| parents.get(id)).any(|&parent| self.component_within(parent, group.component));
        let mut inside: Vec<&RigidGroup> = self.assembly.rigid_groups.iter().filter(|g| g.id != group.id && holds_inside(g)).collect();
        let all = inside.clone();
        inside.sort_by_cached_key(|g| std::cmp::Reverse(all.iter().filter(|other| self.component_within(g.component, other.component)).count()));
        inside
    }

    /// The occurrences a rigid group holds that are still in the design.
    pub fn rigid_group_members(&self, group: &RigidGroup) -> Vec<u64> {
        let live: BTreeSet<u64> = self.occurrences.iter().filter(|o| o.parent != 0).map(|o| o.id).collect();
        group.members.iter().copied().filter(|m| live.contains(m)).collect()
    }

    /// The rigid groups as the rigid joints they stand for: one per occurrence they hold, from
    /// the first placement of the component it sits in to it, as built (B's origin seen from A,
    /// which is its placement there). Ids count down from `u64::MAX`, skipping the design's own
    /// joint ids; each is named after its group. Built anew from the placements each time.
    pub fn rigid_group_joints(&self) -> Vec<Joint> {
        if self.assembly.rigid_groups.is_empty() {
            return Vec::new();
        }
        let taken: BTreeSet<u64> = self.assembly.joints.iter().map(|j| j.id).collect();
        let mut next = u64::MAX;
        let mut out = Vec::new();
        let mut held = BTreeSet::new();
        let by_id: std::collections::BTreeMap<u64, &crate::Occurrence> = self.occurrences.iter().map(|o| (o.id, o)).collect();
        let mut first_of: std::collections::BTreeMap<u64, u64> = std::collections::BTreeMap::new();
        for o in &self.occurrences {
            first_of.entry(o.component).or_insert(o.id);
        }
        for group in &self.assembly.rigid_groups {
            for o in group.members.iter().filter_map(|m| by_id.get(m).copied()) {
                // An occurrence held by two groups is held once.
                if o.parent == 0 || !held.insert(o.id) {
                    continue;
                }
                // The first placement of the component it sits in, as `occurrence_of` finds it.
                let Some(&a) = first_of.get(&o.parent) else { continue };
                while taken.contains(&next) {
                    next = next.saturating_sub(1);
                }
                // One name per occurrence; URDF export suffixes any that still coincide, one step each.
                out.push(rigid_joint(next, format!("{}: {}", group.name, o.name), a, &o.transform, o.id));
                next = next.saturating_sub(1);
            }
        }
        out
    }

    /// The rigid joints the solver takes besides the design's own: its rigid groups', its welds'
    /// ([`Document::weld_joints`]) and those that hold parts in their components
    /// ([`Document::component_ties`]), ids counting down from `u64::MAX` past the design's.
    pub fn held_joints(&self, st: &crate::ModelState) -> Vec<Joint> {
        let mut held = self.rigid_group_joints();
        let welded = self.weld_joints(st, &held);
        held.extend(welded);
        let ties = self.component_ties(&held);
        held.extend(ties);
        held
    }

    /// The design's joints and, after them, the rigid joints its rigid groups stand for: what
    /// places its occurrences.
    pub fn joints_with_rigid_groups(&self) -> std::borrow::Cow<'_, [Joint]> {
        let held = self.rigid_group_joints();
        if held.is_empty() {
            return std::borrow::Cow::Borrowed(&self.assembly.joints);
        }
        let mut all = self.assembly.joints.clone();
        all.extend(held);
        std::borrow::Cow::Owned(all)
    }
}

/// A rigid joint `id` holding occurrence `b` at `m` in occurrence `a`'s frame (B's origin seen
/// from A), as built: a rigid group's or a weld's.
pub(super) fn rigid_joint(id: u64, name: String, a: u64, m: &crate::Mat, b: u64) -> Joint {
    Joint {
        id,
        name,
        kind: JointKind::Rigid,
        a: JointOrigin::new(a, Snap::Frame { origin: apply_point(m, Vec3::ZERO), z: apply_vector(m, Vec3::Z), x: Some(apply_vector(m, Vec3::X)) }),
        b: JointOrigin::new(b, Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) }),
        values: Vec::new(),
        limits: Vec::new(),
        dynamics: Vec::new(),
        reverse: false,
        flip: true,
        offset: 0.0,
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        offset_xy: [0.0; 2],
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
    }
}
