//! Joint sides on a body that has gone to another component since, where joints move that component: the
//! solve takes such a side on the part that carries the body.
//!
//! The side keeps the occurrence it was made on, and its face is found on the body where the design shows
//! it ([`super::face::named_face`]). That place is right while nothing moves the body in the same solve.
//! Where a joint does, the solve would read where the body stood before it: the joined part would come
//! one solve late, and never settle where the body's own part hangs on it (#41827).

use std::collections::{BTreeSet, HashMap};

use super::{Assembly, JointOrigin, bodies_by_component, component_of, face, frame_snap, occurrence_world, resolve_origin_with};
use crate::{Document, ModelState, mat_inverse, mat_mul};

/// The design's joints with each side on a body that joints carry in another part put on that part, or
/// `None` when there is none.
pub(super) fn assembly(doc: &Document, st: &ModelState) -> Option<Assembly> {
    let transfers = doc.features.iter().any(|f| matches!(f.kind, crate::FeatureKind::BodyTransfer { .. }) && !f.suppressed);
    let made_in: HashMap<u64, u64> = doc.features.iter().map(|f| (f.id, f.component)).collect();
    // A side whose face was made in its own component, in a design that gives no body away, is there still.
    let may_be_away = |side: &JointOrigin| {
        let Some(name) = side.snap.own_faces().first().copied().filter(|_| side.inside.is_empty() && side.snap.uses_body_only_cache()) else {
            return false;
        };
        transfers
            || component_of(doc, side.occurrence)
                .is_ok_and(|own| crate::persistent_name::made_by(name).and_then(|f| made_in.get(&f)).is_none_or(|c| *c != own))
    };
    let mut away = Vec::new();
    for (index, j) in doc.assembly.joints.iter().enumerate().filter(|(_, j)| !j.suppressed) {
        away.extend([(index, false, &j.a), (index, true, &j.b)].into_iter().filter(|(.., side)| may_be_away(side)));
    }
    if away.is_empty() {
        return None;
    }
    let held_contents = doc.held_joints(st);
    let joined: BTreeSet<u64> =
        doc.assembly.joints.iter().chain(&held_contents).filter(|j| !j.suppressed).flat_map(|j| [j.a.occurrence, j.b.occurrence]).collect();
    let by_component = bodies_by_component(doc, st);
    let bodies_for = |component| by_component.get(&component).into_iter().flatten().copied();
    let mut out: Option<Assembly> = None;
    for (index, on_b, side) in away {
        let Some(moved) = on_carrier(doc, st, side, &joined, &bodies_for) else { continue };
        if let Some(j) = out.get_or_insert_with(|| doc.assembly.clone()).joints.get_mut(index) {
            *(if on_b { &mut j.b } else { &mut j.a }) = moved;
        }
    }
    out
}

/// `side` on the occurrence that carries the body its face is on, when that is in another component and
/// joints can move it: the nearest of the body's component and those above it that a joint joins.
fn on_carrier<'a, B: IntoIterator<Item = &'a crate::ModelBody>>(
    doc: &Document,
    st: &ModelState,
    side: &JointOrigin,
    joined: &BTreeSet<u64>,
    bodies_for: &impl Fn(u64) -> B,
) -> Option<JointOrigin> {
    let own = component_of(doc, side.occurrence).ok()?;
    // Another component's body is seen from the first placement of the side's own.
    if side.occurrence != 0 && doc.occurrence_of(own).is_none_or(|o| o.id != side.occurrence) {
        return None;
    }
    let mut component = face::owner(doc, st, own, side, bodies_for).filter(|owner| *owner != own)?;
    let mut carrier = None;
    for _ in 0..crate::assembly::MAX_PLACEMENT_DEPTH {
        let Some(o) = doc.occurrence_of(component) else { break };
        if joined.contains(&o.id) {
            carrier = Some(o).filter(|o| !o.grounded);
            break;
        }
        component = o.parent;
    }
    let carrier = carrier?.id;
    let on_side = resolve_origin_with(doc, st, side, bodies_for).ok()?;
    let world = mat_mul(&occurrence_world(doc, side.occurrence), &on_side);
    let on_carrier = mat_mul(&mat_inverse(&occurrence_world(doc, carrier))?, &world);
    Some(JointOrigin::new(carrier, frame_snap(&on_carrier)))
}
