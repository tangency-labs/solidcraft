//! Rigid pairs: two occurrences that several joints hold so that neither can move against the
//! other (a plate mated, flushed and centred on a profile) solve as one rigid joint.
//!
//! Every joint between the same two occurrences beyond the first closes a loop of its own, and
//! each of its values joins the loop groups the solver closes together, that a drag
//! (`joint.reach`) works through and that the degrees of freedom count (`loop_dof`) ranks. A frame
//! of profiles held by three or four constraints per joint then chains every loop into one group
//! past `MAX_LOOP_VALUES`, and a drag or an exact count gives up. A rigid joint has no values: a
//! loop through it adds nothing to solve and ties no other loop to it.
//!
//! [`collapse`] solves each such pair on its own first. When the pair's joints agree and leave no
//! freedom between the two occurrences ([`pair_freedom`] counts it, or [`loop_dof`] when that
//! count can't be sure), the solve takes one rigid joint at the relative placement they give
//! instead of them. The design keeps its joints: they are solved again, and the rigid
//! joint made again, on every solve, so a pair follows edits to its parts. A pair whose joints
//! disagree, leave a freedom, are driven, take part in a motion link, have a datum side or fail
//! to resolve is left to the solve as it is, so it reports what it reported before.
//! [`Collapsed::fold`] reports what the solve says of a rigid joint on the pair's own joints.

use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet};

use super::{
    Analysis, Assembly, CONFLICT_MM, CONFLICT_RAD, ConflictDetail, Held, Joint, JointFrames, JointKind, JointOrigin, MAX_EXPR_VALUE, Params, Snap,
    Solution, Tree, Values, Vec3, bodies_by_component, close_loops, expressed, expressed_limits, frame, frame_snap, joint_values, loop_dof, mismatch,
    resolve_origin_with,
};
use crate::{Document, IDENTITY, Mat, ModelState, mat_inverse, mat_mul};

/// The joints a solve takes once the rigid pairs are each one rigid joint, and what it needs to
/// report the solve on the design's own joints.
pub(super) struct Collapsed {
    /// The design's joints with each rigid pair's joints replaced by its rigid joint.
    pub(super) assembly: Assembly,
    /// Each rigid joint made, by id: the pair's own joints (id, name).
    members: BTreeMap<u64, Vec<(u64, String)>>,
    /// The values of the pairs' joints that their own solve moved to meet (a part changed since
    /// they were stored).
    values: Values,
    /// The pairs made rigid, lowest occurrence id first.
    pairs: Vec<(u64, u64)>,
}

/// The rigid pairs of `asm` as one rigid joint each, or `None` when there is none. `held` are the
/// values a drive moves (a pair with a driven joint is left as it is); `also_taken` are joints
/// the solve takes besides `asm`'s (rigid groups), whose ids the rigid joints made must not reuse.
pub(super) fn collapse(doc: &Document, asm: &Assembly, st: &ModelState, held: &Held, also_taken: &[Joint]) -> Option<Collapsed> {
    let mut by_pair: BTreeMap<(u64, u64), Vec<&Joint>> = BTreeMap::new();
    for j in asm.joints.iter().filter(|j| !j.suppressed) {
        let (a, b) = (j.a.occurrence, j.b.occurrence);
        if a != b {
            by_pair.entry((a.min(b), a.max(b))).or_default().push(j);
        }
    }
    by_pair.retain(|_, joints| joints.len() > 1);
    if by_pair.is_empty() {
        return None;
    }
    // A component-pattern copy or associative mirror image is placed from its source, not by its joints.
    let mut copies = doc.pattern_occurrence_seeds();
    for (image, source) in doc.mirror_occurrence_sources() {
        copies.entry(image).or_insert(source);
    }
    let linked: BTreeSet<u64> = asm.links.iter().flat_map(|l| [l.a, l.b]).collect();
    let driven: BTreeSet<u64> = held.keys().map(|(id, _)| *id).collect();
    let params = Params::new(doc);
    let base = joint_values(asm);
    // As `build` does: a component's bodies grouped once, only when a geometry side needs them.
    let by_component = LazyCell::new(|| bodies_by_component(doc, st));
    let bodies_for = |comp| by_component.get(&comp).into_iter().flatten().copied();
    let mut taken: BTreeSet<u64> = asm.joints.iter().chain(also_taken).map(|j| j.id).collect();
    let mut next = u64::MAX;
    let (mut made, mut replaced) = (Vec::new(), BTreeSet::new());
    let (mut members, mut values, mut pairs) = (BTreeMap::new(), Values::new(), Vec::new());
    for (&(a, b), joints) in &by_pair {
        if copies.contains_key(&a) || copies.contains_key(&b) {
            continue;
        }
        if !may_lock(joints) || joints.iter().any(|j| linked.contains(&j.id) || driven.contains(&j.id) || !resolvable(&params, j)) {
            continue;
        }
        let Some(pair) = solve_pair(doc, st, &bodies_for, &base, (a, b), joints) else { continue };
        while taken.contains(&next) {
            next = next.saturating_sub(1);
        }
        taken.insert(next);
        made.push(rigid(next, (a, b), &pair.relative, joints));
        members.insert(next, joints.iter().map(|j| (j.id, j.name.clone())).collect());
        replaced.extend(joints.iter().map(|j| j.id));
        values.extend(pair.moved);
        pairs.push((a, b));
    }
    if made.is_empty() {
        return None;
    }
    let mut assembly = asm.clone();
    assembly.joints.retain(|j| !replaced.contains(&j.id));
    assembly.joints.extend(made);
    Some(Collapsed { assembly, members, values, pairs })
}

/// Whether the solve takes the joint as it is: the checks [`super::build`] leaves a joint out
/// for, a datum side (it anchors a part to the design's frame and decides the order the tree is
/// laid out in), and nothing else.
fn resolvable(params: &Params, j: &Joint) -> bool {
    let datum = |s: &Snap| matches!(s, Snap::Plane { .. } | Snap::Axis { .. });
    j.offset_xy.iter().all(|v| v.is_finite() && v.abs() < MAX_EXPR_VALUE)
        && (j.exprs.is_empty() || (expressed(params, j).is_ok() && expressed_limits(params, j).is_ok()))
        && !datum(&j.a.snap)
        && !datum(&j.b.snap)
}

/// Whether the joints could hold B still against A at all: each joint takes away at most the
/// six freedoms less its own values, and B has six. (Two pins on one axis pass and still turn;
/// the pair's own solve tells those apart.)
fn may_lock(joints: &[&Joint]) -> bool {
    joints.iter().map(|j| 6usize.saturating_sub(j.kind.dofs().len())).sum::<usize>() >= 6
}

/// A joint origin's frame in its occurrence's coordinates, as [`super::build`] finds it, with
/// `bodies_for` giving a component's bodies (grouped once per collapse).
fn resolve<'a, B: IntoIterator<Item = &'a crate::ModelBody>>(
    doc: &Document,
    st: &ModelState,
    o: &JointOrigin,
    bodies_for: &impl Fn(u64) -> B,
) -> Option<Mat> {
    if let (Snap::Frame { origin, z, x }, true) = (&o.snap, o.inside.is_empty()) {
        return frame(*origin, *z, *x);
    }
    resolve_origin_with(doc, st, o, bodies_for).ok()
}

/// What a pair's own solve gives: where B is in A's coordinates, and the values of the pair's
/// joints it moved to meet.
struct Pair {
    relative: Mat,
    moved: Values,
}

/// The pair's joints solved alone, A held at the identity and B placed by the first joint, the
/// others closing loops as they would in the whole solve. `None` when they disagree or leave B a
/// freedom against A.
fn solve_pair<'a, B: IntoIterator<Item = &'a crate::ModelBody>>(
    doc: &Document,
    st: &ModelState,
    bodies_for: &impl Fn(u64) -> B,
    base: &Values,
    (a, b): (u64, u64),
    joints: &[&Joint],
) -> Option<Pair> {
    let mut frames = BTreeMap::new();
    for j in joints {
        let (fa, fb) = (resolve(doc, st, &j.a, bodies_for)?, resolve(doc, st, &j.b, bodies_for)?);
        frames.insert(j.id, JointFrames::new(j.offset_frame_a(fa), fb));
    }
    let (first, rest) = joints.split_first()?;
    let tree = Tree {
        joints: joints.iter().map(|j| (j.id, *j)).collect(),
        frames: std::sync::Arc::new(frames),
        fixed: std::sync::Arc::new(BTreeMap::from([(a, IDENTITY)])),
        parent: std::sync::Arc::new(BTreeMap::from([(b, (a, first.id, first.a.occurrence == a))])),
        order: std::sync::Arc::new(vec![b]),
        stored: Values::new(),
    };
    let closing: Vec<u64> = rest.iter().map(|j| j.id).collect();
    let asm = Assembly { joints: joints.iter().map(|j| (*j).clone()).collect(), ..Assembly::default() };
    let mut vals: Values = joints.iter().map(|j| (j.id, base.get(&j.id).cloned().unwrap_or_default())).collect();
    // Where B is with these values, when each loop-closing joint meets as the solve checks one.
    let met = |vals: &Values| -> Option<Mat> {
        let placed = tree.place(vals);
        let ok = closing.iter().all(|id| {
            let step = || {
                let (j, frames) = (tree.joints.get(id)?, tree.frames.get(id)?);
                let (ta, tb) = (placed.get(&j.a.occurrence)?, placed.get(&j.b.occurrence)?);
                let want = tree.step(*id, true, ta, vals)?;
                Some(mismatch(&mat_mul(&want, &frames.b), &mat_mul(tb, &frames.b)))
            };
            step().is_some_and(|(dt, da)| dt <= CONFLICT_MM && da <= CONFLICT_RAD)
        });
        ok.then(|| placed.get(&b).copied()).flatten()
    };
    let locked = |vals: &Values| {
        // The pair's own count, when it can be sure; otherwise the count the solve makes.
        if let Some(free) = pair_freedom(&tree, a, joints, vals) {
            return free == 0;
        }
        let mut dof = BTreeMap::from([(a, 0), (b, first.kind.dofs().len())]);
        loop_dof(&tree, &closing, &asm, vals, &mut dof, None);
        dof.get(&b) == Some(&0)
    };
    // Joints with no values (rigid ones) have nothing to move or count: the first places B and
    // the others only need to agree with it.
    if joints.iter().all(|j| j.kind.dofs().is_empty()) {
        return met(&vals).map(|relative| Pair { relative, moved: Values::new() });
    }
    // The stored values already meet (nothing changed since the last solve): closing the loops
    // would move nothing, so only the freedom is left to count.
    if let Some(relative) = met(&vals) {
        return locked(&vals).then_some(Pair { relative, moved: Values::new() });
    }
    let (moved, stuck, _) = close_loops(&tree, &closing, &asm, &Held::new(), &mut vals, None);
    if !stuck.is_empty() {
        return None;
    }
    let relative = met(&vals)?;
    locked(&vals).then_some(Pair { relative, moved })
}

/// How many ways B can still move against A with these values, or `None` when the count can't
/// be sure (the pair is then counted as the solve counts it, [`loop_dof`]).
///
/// Each joint allows the small motions of B that its own values make, found by nudging each
/// value as the solve's own count does ([`super::jacobian`]); B can move in the ways every joint
/// allows. That is six less the motions some joint forbids, the motions square to all a joint
/// allows, taken together.
///
/// A joint whose values make fewer motions than it has values is at a pose where its own
/// angles lock (a ball joint at pitch 0): it allows more than the nudges show, so the count
/// would come out low and says nothing. A motion that is neither plainly new nor plainly one
/// already found is too close to call and says nothing either.
fn pair_freedom(tree: &Tree, a: u64, joints: &[&Joint], vals: &Values) -> Option<usize> {
    const NUDGE: f64 = 1e-5;
    // What is left of a unit motion once the ones found are taken out: under `SAME` it is one of
    // them, over `NEW` it is new, between the two the count can't tell.
    const SAME: f64 = 1e-7;
    const NEW: f64 = 1e-3;
    // Lengths are taken in the pair's size, so that a motion's turn and its shift weigh alike.
    let size = 1.0
        + tree
            .frames
            .values()
            .flat_map(|f| [&f.a, &f.b])
            .map(|m| (m[3][0] * m[3][0] + m[3][1] * m[3][1] + m[3][2] * m[3][2]).sqrt())
            .fold(0.0, f64::max);
    // `v` less its parts along the (orthonormal) `basis`, made unit, with how much of it was left.
    let orth = |basis: &[[f64; 6]], v: [f64; 6]| -> Option<([f64; 6], f64)> {
        let norm = |v: &[f64; 6]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
        let n0 = norm(&v);
        if !n0.is_finite() || n0 < 1e-12 {
            return None;
        }
        let mut r = v;
        for e in basis {
            let d: f64 = r.iter().zip(e).map(|(x, y)| x * y).sum();
            r.iter_mut().zip(e).for_each(|(x, y)| *x -= d * y);
        }
        let n = norm(&r);
        (n > 0.0).then(|| (r.map(|x| x / n), n / n0))
    };
    // Adds `v` to `basis` when it is plainly new; `None` when it is too close to call.
    let add = |basis: &mut Vec<[f64; 6]>, v: [f64; 6]| -> Option<()> {
        match orth(basis, v) {
            Some((e, left)) if left > NEW => basis.push(e),
            Some((_, left)) if left > SAME => return None,
            _ => {}
        }
        Some(())
    };
    let mut forbidden: Vec<[f64; 6]> = Vec::new();
    for j in joints {
        let from_a = j.a.occurrence == a;
        let n = j.kind.dofs().len();
        let mut q = vals.get(&j.id).cloned().unwrap_or_default();
        q.resize(n, 0.0);
        // B in A's coordinates through this joint alone.
        let place = |q: &[f64]| tree.step(j.id, from_a, &IDENTITY, &Values::from([(j.id, q.to_vec())]));
        let mut allowed: Vec<[f64; 6]> = Vec::new();
        for i in 0..n {
            let (mut up, mut down) = (q.clone(), q.clone());
            let (u, d) = (up.get_mut(i)?, down.get_mut(i)?);
            *u += NUDGE;
            *d -= NUDGE;
            let (tu, td) = (place(&up)?, place(&down)?);
            let back = mat_inverse(&td)?;
            // The motion from one nudge to the other: its turn and its shift, per unit nudge.
            let m = mat_mul(&tu, &back);
            let s = 1.0 / (2.0 * NUDGE);
            let motion = [
                (m[1][2] - m[2][1]) * 0.5 * s,
                (m[2][0] - m[0][2]) * 0.5 * s,
                (m[0][1] - m[1][0]) * 0.5 * s,
                m[3][0] * s / size,
                m[3][1] * s / size,
                m[3][2] * s / size,
            ];
            add(&mut allowed, motion)?;
        }
        // Fewer motions than values: the joint's angles lock at this pose.
        if allowed.len() < n {
            return None;
        }
        // What this joint forbids: the motions square to all it allows, made from the six unit
        // motions (each one only a matter of how the motions are written down, not of the
        // pair, so a plain cut-off picks them).
        let mut basis = allowed;
        for k in 0..6 {
            let mut unit = [0.0; 6];
            *unit.get_mut(k)? = 1.0;
            if let Some((e, left)) = orth(&basis, unit)
                && left > 0.1
            {
                basis.push(e);
                add(&mut forbidden, e)?;
            }
        }
        if basis.len() != 6 {
            return None;
        }
    }
    Some(6 - forbidden.len())
}

/// The rigid joint that holds B where the pair's joints put it in A's coordinates, as a rigid
/// group's joint does: A's frame is B's placement there, B's its own origin.
fn rigid(id: u64, (a, b): (u64, u64), relative: &Mat, joints: &[&Joint]) -> Joint {
    Joint {
        id,
        name: joints.iter().map(|j| j.name.as_str()).collect::<Vec<_>>().join(" + "),
        kind: JointKind::Rigid,
        a: JointOrigin::new(a, frame_snap(relative)),
        b: JointOrigin::new(b, Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) }),
        values: Vec::new(),
        limits: Vec::new(),
        dynamics: Vec::new(),
        value_params: Vec::new(),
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

impl Collapsed {
    /// What the solve says of a rigid joint made here, said of the pair's own joints instead:
    /// its conflicts and errors on each of them, the values their own solve moved, and, for
    /// [`Analysis::PairFreedom`], each pair's freedom (none).
    pub(super) fn fold(&self, sol: &mut Solution, analysis: Analysis) {
        let conflicts = std::mem::take(&mut sol.conflicts);
        let details = std::mem::take(&mut sol.conflict_details);
        // One detail per conflict, in their order, or none at all (a placement-only solve).
        let paired = details.len() == conflicts.len();
        let mut details = details.into_iter();
        for (id, name, why) in conflicts {
            let detail = if paired { details.next().map(|d| self.named(d)) } else { None };
            match self.members.get(&id) {
                Some(members) => {
                    for (member, member_name) in members {
                        sol.conflicts.push((*member, member_name.clone(), why.clone()));
                        if let Some(d) = &detail {
                            sol.conflict_details.push(ConflictDetail { joint: *member, ..d.clone() });
                        }
                    }
                }
                None => {
                    sol.conflicts.push((id, name, why));
                    sol.conflict_details.extend(detail);
                }
            }
        }
        sol.conflict_details.extend(details.map(|d| self.named(d)));
        let errors = std::mem::take(&mut sol.errors);
        for (id, name, why) in errors {
            match self.members.get(&id) {
                Some(members) => sol.errors.extend(members.iter().map(|(member, member_name)| (*member, member_name.clone(), why.clone()))),
                None => sol.errors.push((id, name, why)),
            }
        }
        for (id, q) in &self.values {
            sol.values.entry(*id).or_insert_with(|| q.clone());
        }
        if analysis == Analysis::PairFreedom {
            for pair in &self.pairs {
                sol.pair_dof.insert(*pair, 0);
            }
        }
    }

    /// A conflict's loop with each rigid joint made here named as the pair's own joints.
    fn named(&self, mut d: ConflictDetail) -> ConflictDetail {
        d.joints = d
            .joints
            .into_iter()
            .flat_map(|(id, name)| match self.members.get(&id) {
                Some(members) => members.clone(),
                None => vec![(id, name)],
            })
            .collect();
        d
    }
}
