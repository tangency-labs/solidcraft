//! What a drawing's views do when a joint gets another type (#44105): a view's position keeps each
//! value as the value of the new type that means the same ([`JointKind::value_in`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::Drawing;
use super::view::View;
use crate::Document;
use crate::drawing_view::{JointPose, Pose};
use crate::joints::{JointKind, same_pose, same_poses};

/// The joints whose type changed: the type each had and the one it has.
type Changed = BTreeMap<u64, (JointKind, JointKind)>;

/// A value that a view's position held and the joint's new type has none for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LostValue {
    pub view: u64,
    /// Which of the view's overlays held it; `None`: the view's own position.
    pub overlay: Option<usize>,
    pub joint: u64,
    /// The value's name, as [`JointKind::dofs`] has it.
    pub value: &'static str,
    /// Nothing is left of the position: the view draws the design's, or the overlay is gone.
    pub emptied: bool,
}

/// `pose` with its joints of `changed` as their new types read, and the values that got lost, each
/// by its joint and name. A joint no value is left of goes. A lost 0 beside a value that stays is
/// not listed: the part stands where it stood.
fn carried(pose: &Pose, changed: &Changed) -> (Pose, Vec<(u64, &'static str)>) {
    let Pose::Joints(joints) = pose else { return (pose.clone(), Vec::new()) };
    let (mut kept, mut lost) = (Vec::with_capacity(joints.len()), Vec::new());
    for one in joints.iter() {
        let Some((was, now)) = changed.get(&one.joint) else {
            kept.push(one.clone());
            continue;
        };
        let values = was.values_in(*now, &one.values);
        let gone =
            one.values.iter().zip(was.dofs()).enumerate().filter(|(i, (v, _))| was.value_in(*now, *i).is_none() && (values.is_none() || **v != 0.0));
        lost.extend(gone.map(|(_, (_, name))| (one.joint, *name)));
        if let Some(values) = values {
            kept.push(JointPose { joint: one.joint, values });
        }
    }
    (if kept.is_empty() { Pose::Designed } else { Pose::Joints(kept.into()) }, lost)
}

/// `overlays` as [`carried`] gives each, without the ones nothing is left of.
fn carried_overlays(overlays: &[Pose], changed: &Changed) -> (Arc<[Pose]>, Vec<(usize, bool, u64, &'static str)>) {
    let (mut kept, mut lost) = (Vec::with_capacity(overlays.len()), Vec::new());
    for (at, pose) in overlays.iter().enumerate() {
        let (now, gone) = carried(pose, changed);
        let emptied = now == Pose::Designed && *pose != Pose::Designed;
        lost.extend(gone.into_iter().map(|(joint, value)| (at, emptied, joint, value)));
        if !emptied {
            kept.push(now);
        }
    }
    (kept.into(), lost)
}

/// `drawing` with its views' positions and overlays following the joints of `changed`, and the
/// values lost. `None` when it sets none of these joints. `known` is the drawing as the design with
/// the new types has it: a position that comes from the one there is that one again, so Undo gives
/// back a value the change dropped.
fn followed(drawing: &Drawing, changed: &Changed, known: Option<&Drawing>) -> Option<(Drawing, Vec<LostValue>)> {
    if changed.is_empty() {
        return None;
    }
    let back: Changed = changed.iter().map(|(joint, (was, now))| (*joint, (*now, *was))).collect();
    let sets = |pose: &Pose| matches!(pose, Pose::Joints(joints) if joints.iter().any(|j| changed.contains_key(&j.joint)));
    // Another design's joints are not this design's, whatever their ids.
    let here = |view: &View| {
        let source = drawing.resolve_view(view.id).ok().map(|resolved| resolved.source);
        drawing.sources.iter().any(|named| Some(named.id) == source && named.path.is_none())
    };
    let mut out: Option<Drawing> = None;
    let mut lost = Vec::new();
    for (at, view) in drawing.views.iter().enumerate() {
        let settings = &view.settings;
        let before = known.and_then(|d| d.views.iter().find(|v| v.id == view.id)).map(|v| &v.settings);
        let known_pose = before.and_then(|b| b.pose.as_ref()).filter(|pose| sets(pose));
        let known_overlays = before.and_then(|b| b.overlays.as_deref()).filter(|overlays| overlays.iter().any(sets));
        let touched = settings.pose.iter().chain(settings.overlays.iter().flat_map(|o| o.iter())).any(sets);
        if !(touched || known_pose.is_some() || known_overlays.is_some()) || !here(view) {
            continue;
        }
        let mut next = settings.clone();
        if let Some(pose) = &settings.pose {
            next.pose = Some(match known_pose.filter(|known| same_pose(&carried(known, &back).0, pose)) {
                Some(known) => known.clone(),
                None => {
                    let (now, gone) = carried(pose, changed);
                    let emptied = now == Pose::Designed && *pose != Pose::Designed;
                    lost.extend(gone.into_iter().map(|(joint, value)| LostValue { view: view.id, overlay: None, joint, value, emptied }));
                    now
                }
            });
        }
        if let Some(overlays) = &settings.overlays {
            next.overlays = Some(match known_overlays.filter(|known| same_poses(&carried_overlays(known, &back).0, overlays)) {
                Some(known) => known.into(),
                None => {
                    let (now, gone) = carried_overlays(overlays, changed);
                    let line = |(at, emptied, joint, value)| LostValue { view: view.id, overlay: Some(at), joint, value, emptied };
                    lost.extend(gone.into_iter().map(line));
                    now
                }
            });
        }
        if next != *settings
            && let Some(slot) = out.get_or_insert_with(|| drawing.clone()).views.get_mut(at)
        {
            Arc::make_mut(slot).settings = next;
        }
    }
    out.map(|out| (out, lost))
}

impl Document {
    /// Joint `joint` went from type `was` to `now`: the positions of this design's drawing views
    /// follow it. Returns each value that the new type has no place for, by its drawing.
    pub fn drawings_follow_joint_type(&mut self, joint: u64, was: JointKind, now: JointKind) -> Vec<(u64, LostValue)> {
        let mut all = Vec::new();
        if was == now {
            return all;
        }
        let changed = Changed::from([(joint, (was, now))]);
        for drawing in &mut self.drawings {
            // An untouched drawing keeps its `Arc`: history tells changes by it.
            if let Some((next, lost)) = followed(drawing, &changed, None) {
                all.extend(lost.into_iter().map(|one| (next.id, one)));
                *drawing = Arc::new(next);
            }
        }
        all
    }

    /// `drawing`, saved with this design, with its views' positions as the joints of `other` read
    /// them, for undo and redo, which keep a drawing's history apart from the model's. `known` is
    /// the drawing as `other` has it. `None` when none changes.
    pub fn drawing_as_jointed_in(&self, drawing: &Drawing, other: &Document, known: Option<&Drawing>) -> Option<Drawing> {
        let there: BTreeMap<u64, JointKind> = other.assembly.joints.iter().map(|j| (j.id, j.kind)).collect();
        let kinds = self.assembly.joints.iter().filter_map(|j| Some((j.id, (j.kind, *there.get(&j.id)?))));
        let changed: Changed = kinds.filter(|(_, (was, now))| was != now).collect();
        followed(drawing, &changed, known).map(|(next, _)| next)
    }
}
