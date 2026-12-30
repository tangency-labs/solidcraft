//! Joint groups: the rigid joints one Rigid Group made, kept together under one name, so that they
//! are picked, edited, suppressed and deleted as one. The joints are ordinary joints and place the
//! parts by themselves; the group only says which belong together. (An import's parts are held by a
//! [`super::RigidGroup`], which has no joints of its own.)

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Assembly, Joint, JointKind};

/// The joints one Rigid Group made.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointGroup {
    pub id: u64,
    pub name: String,
    /// Its joints, by id. One the design no longer has, or that is no longer rigid, does not count.
    #[serde(default)]
    pub joints: Vec<u64>,
}

impl Assembly {
    /// The joints `group` holds: those of its list that are still in the design and still rigid,
    /// in the design's joint order.
    pub fn joints_of_group(&self, group: &JointGroup) -> Vec<&Joint> {
        let listed: BTreeSet<u64> = group.joints.iter().copied().collect();
        self.joints.iter().filter(|j| j.kind == JointKind::Rigid && listed.contains(&j.id)).collect()
    }

    /// The group that joint `joint` belongs to, if any.
    pub fn joint_group_of(&self, joint: u64) -> Option<&JointGroup> {
        let group = self.joint_groups.iter().find(|g| g.joints.contains(&joint))?;
        self.joints.iter().any(|j| j.id == joint && j.kind == JointKind::Rigid).then_some(group)
    }

    /// The group of every joint that has one, by joint id: for lists of many joints.
    pub fn joint_group_index(&self) -> BTreeMap<u64, &JointGroup> {
        if self.joint_groups.is_empty() {
            return BTreeMap::new();
        }
        let rigid: BTreeSet<u64> = self.joints.iter().filter(|j| j.kind == JointKind::Rigid).map(|j| j.id).collect();
        let mut index = BTreeMap::new();
        for group in &self.joint_groups {
            for joint in group.joints.iter().filter(|j| rigid.contains(j)) {
                index.entry(*joint).or_insert(group);
            }
        }
        index
    }

    /// The parts `group` holds together, each once: the one the others are joined to first.
    pub fn parts_of_group(&self, group: &JointGroup) -> Vec<u64> {
        let mut seen = BTreeSet::new();
        self.joints_of_group(group).into_iter().flat_map(|j| [j.a.part(), j.b.part()]).filter(|part| seen.insert(*part)).collect()
    }

    /// Take the joints the design no longer has out of the joint groups, and drop a group that has
    /// none left.
    pub fn prune_joint_groups(&mut self) {
        if self.joint_groups.is_empty() {
            return;
        }
        let live: BTreeSet<u64> = self.joints.iter().map(|j| j.id).collect();
        for group in &mut self.joint_groups {
            group.joints.retain(|j| live.contains(j));
        }
        self.joint_groups.retain(|g| !g.joints.is_empty());
    }
}
