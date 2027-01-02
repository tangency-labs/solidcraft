//! Capture Position without a timeline entry (#42112, #23730): every pending move becomes its component's
//! placement, and every driven joint keeps the value it was driven to.
use super::{put_back_by_joints, repin_after_move, reply};
use crate::schema::component::CapturePositionResult;
use crate::{Result, Session};
use serde_json::Value;
use solidcraft_doc::joints::JointKind;
use solidcraft_doc::{CapturedOccurrenceMove, FeatureKind, Mat};
use std::collections::{BTreeMap, BTreeSet};

/// Whether `step` follows a parameter, which a placement of plain numbers would lose.
fn follows(step: &CapturedOccurrenceMove) -> bool {
    let exprs = step.translate.iter().chain(step.origin.iter().flatten()).chain(&step.angle);
    exprs.into_iter().any(|e| !solidcraft_doc::expr::references(e.as_ref()).is_empty())
}

/// Keep `uncaptured` as the placements they are, and the joints at their values, with no timeline entry. The moves
/// that follow a parameter are left pending.
pub(super) fn capture(s: &mut Session, uncaptured: &BTreeMap<u64, Mat>) -> Result<Value> {
    let driven = s.uncaptured_joints();
    let following: BTreeSet<u64> = s.pending_move_records.iter().filter(|r| follows(&r.step)).map(|r| r.occurrence).collect();
    let placed: BTreeMap<u64, Mat> = uncaptured.iter().filter(|(id, _)| !following.contains(id)).map(|(id, m)| (*id, *m)).collect();
    s.clear_pending_moves_of(|id| placed.contains_key(&id));
    let doc = s.doc_mut();
    for o in &mut doc.occurrences {
        if let Some(next) = placed.get(&o.id) {
            let before = o.transform;
            o.transform = *next;
            o.adjust_base_for_direct_move(&before, next);
        }
    }
    for id in placed.keys() {
        doc.note_placed(*id);
    }
    for id in placed.keys() {
        repin_after_move(s, *id);
    }
    let joints = keep_joints(s, &driven);
    if !placed.is_empty() || joints > 0 {
        s.revision += 1;
    }
    let pending = uncaptured.len() - placed.len();
    let (reverted, warning) = put_back_by_joints(s, &placed.keys().copied().collect());
    reply(CapturePositionResult { captured: placed.len(), joints, feature: None, pending, reverted, warning, param_warnings: Vec::new() })
}

/// Keep the values of the joints `changed`. A joint that Capture Position entries set has its value from the last
/// active one, and from its base where none is: all of them take the new value, so it is there after a reopen and
/// stays when any of those entries is deleted, as a part's place does. A joint that stands as it was captured keeps
/// the values of its entries, which may differ from one to the next. Returns how many joints are captured now.
fn keep_joints(s: &mut Session, changed: &BTreeSet<u64>) -> usize {
    let values = solidcraft_doc::joints::joint_values(&s.doc.assembly);
    let linked: BTreeSet<(u64, usize)> = s.doc.assembly.links.iter().map(|l| (l.b, l.ib)).collect();
    let marker = s.doc.marker.unwrap_or(usize::MAX);
    let driven: Vec<(u64, Vec<f64>, Vec<Option<String>>)> = s
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| j.kind != JointKind::Rigid && j.base_values.is_some() && changed.contains(&j.id))
        .map(|j| {
            let dofs = j.kind.dofs().len();
            let mut exprs = crate::normalize_joint_exprs(&j.exprs.values, dofs);
            for (i, slot) in exprs.iter_mut().enumerate() {
                if linked.contains(&(j.id, i)) {
                    *slot = None;
                }
            }
            (j.id, values.get(&j.id).cloned().unwrap_or_else(|| j.values.clone()), crate::normalize_joint_exprs(&exprs, dofs))
        })
        .collect();
    let doc = s.doc_mut();
    for (id, values, exprs) in driven {
        for f in doc.features.iter_mut().take(marker).filter(|f| !f.suppressed) {
            let FeatureKind::CapturePosition { joints, .. } = &mut f.kind else { continue };
            for entry in joints.iter_mut().filter(|j| j.joint == id) {
                entry.values.clone_from(&values);
                entry.exprs.clone_from(&exprs);
            }
        }
        if let Some(joint) = doc.assembly.joints.iter_mut().find(|j| j.id == id) {
            joint.base_values = Some(values);
            joint.base_exprs = exprs;
        }
    }
    let kept = super::super::joints::capture_values(s);
    s.pending_joint_bases.clear();
    kept
}
