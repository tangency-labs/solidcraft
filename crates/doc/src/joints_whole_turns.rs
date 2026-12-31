//! Whole turns of two joints on one axis. Two turning joints between the same parts, on the same
//! axis, turn together: 725° on one is 725° on the other. The loop solver only sees where the
//! parts are, and 725° puts them where 5° does, so from a joint standing at 0° it settled at 5°,
//! and a gear linked to that joint turned for 5°. Where the value of one of the two is set by an
//! expression, the other's follows from it exactly, whole turns included.
//!
//! The pose alone leaves the number of whole turns open. It is taken so that the two joints' turns
//! (each its value and its fixed angle) stay the same part of a turn apart, at most a half turn,
//! whatever the value: it does not depend on the values the design had before, so a design gives
//! the same turns when it is edited, rebuilt or opened.

use super::{Assembly, CONFLICT_MM, CONFLICT_RAD, JointKind, Tree, Values, link_sources, mat_inverse, mat_mul, reach};
use cad_geom::det;
use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, PI};

/// A joint whose first value turns B about the joint's axis and which leaves no other turn.
fn turns(kind: JointKind) -> bool {
    matches!(kind, JointKind::Revolute | JointKind::Cylindrical)
}

/// The turning joints whose angle only expressions decide: typed as one, or set by motion links
/// that all start from values typed as one.
pub(super) fn decided(asm: &Assembly) -> BTreeSet<u64> {
    let typed: BTreeSet<(u64, usize)> =
        asm.joints.iter().flat_map(|j| (0..j.kind.dofs().len()).filter(|i| j.exprs.value(*i).is_some()).map(|i| (j.id, i))).collect();
    if typed.is_empty() {
        return BTreeSet::new();
    }
    let sources = link_sources(asm);
    let set = |v: (u64, usize)| match sources.get(&v) {
        Some(from) => !from.is_empty() && from.is_subset(&typed),
        None => typed.contains(&v),
    };
    asm.joints.iter().filter(|j| turns(j.kind) && set((j.id, 0))).map(|j| j.id).collect()
}

/// Give the angles that `closing`'s loops take from a joint on the same axis with a `decided`
/// angle their whole turns, in `vals`. Returns the joints whose angle changed, with the angle
/// each had. An angle within a quarter turn of its place is left to the loop solve, which ends
/// there; so is one whose place is outside its limits.
pub(super) fn keep(tree: &Tree, closing: &[u64], decided: &BTreeSet<u64>, linked: &BTreeSet<(u64, usize)>, vals: &mut Values) -> Vec<(u64, f64)> {
    let mut known = decided.clone();
    let mut changed = Vec::new();
    if known.is_empty() {
        return changed;
    }
    let mut pairs: Vec<(u64, u64)> = closing.iter().filter_map(|id| Some((*id, partner(tree, *id)?))).collect();
    // An angle found decides the ones of further joints on its axis.
    loop {
        let before = pairs.len();
        pairs.retain(|&(closing, other)| {
            let (set, free) = match (known.contains(&closing), known.contains(&other)) {
                (true, false) => (closing, other),
                (false, true) => (other, closing),
                (true, true) => return false,
                (false, false) => return true,
            };
            if linked.contains(&(free, 0)) {
                return false;
            }
            let Some(angle) = angle_with(tree, closing, set, free, vals) else { return false };
            let within = tree
                .joints
                .get(&free)
                .and_then(|j| j.limits.first().copied().flatten())
                .is_none_or(|(lo, hi)| (lo.min(hi)..=hi.max(lo)).contains(&angle));
            if !within {
                return false;
            }
            known.insert(free);
            if let Some(v) = vals.get_mut(&free).and_then(|q| q.first_mut())
                && (*v - angle).abs() > FRAC_PI_2
            {
                changed.push((free, *v));
                *v = angle;
            }
            false
        });
        if pairs.len() == before {
            return changed;
        }
    }
}

/// The one joint that moves in the loop `closing` closes, besides itself, where both turn.
fn partner(tree: &Tree, closing: u64) -> Option<u64> {
    let j = tree.joints.get(&closing).filter(|j| turns(j.kind) && j.a.occurrence != j.b.occurrence)?;
    let side = |occ: u64| -> BTreeSet<u64> { tree.path(occ).1.iter().map(|(id, _)| *id).collect() };
    let (a, b) = (side(j.a.occurrence), side(j.b.occurrence));
    let mut moving = a.symmetric_difference(&b).filter_map(|id| tree.joints.get(id)).filter(|j| j.kind != JointKind::Rigid);
    let only = moving.next().filter(|j| turns(j.kind))?;
    moving.next().is_none().then_some(only.id)
}

/// The angle of `free` that meets `closing` with the angle `set` has, whole turns included. None
/// when the two are not on one axis.
fn angle_with(tree: &Tree, closing: u64, set: u64, free: u64, vals: &Values) -> Option<f64> {
    let (j, frames) = (tree.joints.get(&closing)?, tree.frames.get(&closing)?);
    let around = [j.a.occurrence, j.b.occurrence].into_iter().flat_map(|occ| tree.path(occ).1).map(|(id, _)| id).chain([closing]);
    let mut at: Values = around.filter_map(|id| Some((id, vals.get(&id)?.clone()))).collect();
    // How far B is turned about the closing joint's axis from where that joint wants it, with the
    // two at these angles.
    let mut off = |angles: [f64; 2]| -> Option<f64> {
        for (id, angle) in [set, free].iter().zip(angles) {
            *at.get_mut(id)?.first_mut()? = angle;
        }
        let want = tree.step(closing, true, &tree.world(j.a.occurrence, &at)?, &at)?;
        let got = tree.world(j.b.occurrence, &at)?;
        let [x, z, o] = {
            let [x, _, z, o] = mat_mul(&mat_inverse(&mat_mul(&want, &frames.b))?, &mat_mul(&got, &frames.b));
            [x, z, o]
        };
        let on_axis = z[2] > 0.0 && det::hypot(z[0], z[1]) <= CONFLICT_RAD && det::hypot(o[0], o[1]) <= CONFLICT_MM;
        on_axis.then(|| det::atan2(x[1], x[0]))
    };
    // Which way each of them turns it: a radian's worth, one way or the other.
    let rest = off([0.0, 0.0])?;
    let way = |turned: f64| {
        let by = reach::wrap(turned - rest, 0.0);
        ((by.abs() - 1.0).abs() <= CONFLICT_RAD).then_some(by.signum())
    };
    let (set_way, free_way) = (way(off([1.0, 0.0])?)?, way(off([0.0, 1.0])?)?);
    let fixed = |id: u64| tree.joints.get(&id).map(|j| j.angle);
    let (set_fixed, free_fixed) = (fixed(set)?, fixed(free)?);
    // What the two are apart by without their own turns. A half turn is the same one from
    // whichever side rounding leaves it.
    let mut apart = reach::wrap(rest - set_way * set_fixed - free_way * free_fixed, 0.0);
    if apart <= CONFLICT_RAD - PI {
        apart += 2.0 * PI;
    }
    let turned = vals.get(&set)?.first()? + set_fixed;
    let angle = -free_way * (apart + set_way * turned) - free_fixed;
    angle.is_finite().then_some(angle)
}
