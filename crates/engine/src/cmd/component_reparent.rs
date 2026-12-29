//! Moving a placement into another component, or out to the design, where it stays in the world.
//! Its local transform is worked out again in the new parent's frame. A parent placed more than
//! once is one definition: what goes in it goes in every instance, placed by the one instance
//! named (`parent_path`, else the active placement) and in the same place in the others. Paths
//! through the placement change: the session's paths (selection, active and hidden placements,
//! hidden folders), the design's face attachments found through it and the origin planes and axes
//! its joints name follow it, and a move that would still leave a feature failing that worked
//! before is refused.

use super::placing::{parent_path, placement_of};
use super::*;
use crate::Sel;
use solidcraft_doc::PlaneRef;
use solidcraft_doc::construct::GeoRef;

/// `path` with its leading `from` replaced by `to`, when it starts with `from`.
fn rebased(path: &[u64], from: &[u64], to: &[u64]) -> Option<Vec<u64>> {
    path.strip_prefix(from).map(|rest| to.iter().chain(rest).copied().collect())
}

/// Calls `f` on each placement path from the design that `p` is built on, wherever it is nested
/// (an offset of an origin datum, a plane through a datum point): the paths the model reads for
/// it (`plane_datum_paths` in `eval.rs`). False when it is nested deeper than a design keeps.
fn plane_paths(p: &mut PlaneRef, f: &mut impl FnMut(&mut Vec<u64>), depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    let depth = depth + 1;
    match p {
        PlaneRef::Datum { datum } => {
            f(&mut datum.path);
            true
        }
        PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => plane_paths(base, f, depth),
        PlaneRef::ThroughPoint { base, point } => plane_paths(base, f, depth) & geo_paths(point, f, depth),
        PlaneRef::AtAngle { base, line, pivot, .. } => {
            let mut fine = plane_paths(base, f, depth);
            for g in [line, pivot].into_iter().flatten() {
                fine &= geo_paths(g, f, depth);
            }
            fine
        }
        _ => p.refs_mut().into_iter().fold(true, |fine, g| geo_paths(g, f, depth) & fine),
    }
}

/// Whether plane `p` names a placement path `test` picks (a datum of a placement, or an edge on one).
pub(in crate::cmd) fn reads_placements(p: &PlaneRef, mut test: impl FnMut(&[u64]) -> bool) -> bool {
    let mut found = false;
    plane_paths(&mut p.clone(), &mut |path| found |= test(path), 0);
    found
}

/// [`plane_paths`] for a construct reference: an origin datum, a plane, an edge on a placement
/// or a snap point of one of them.
fn geo_paths(g: &mut GeoRef, f: &mut impl FnMut(&mut Vec<u64>), depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    match g {
        GeoRef::Datum { datum } => f(&mut datum.path),
        GeoRef::PlacedEdge { path, author_path, .. } => {
            f(path);
            f(author_path);
        }
        GeoRef::Plane { plane } => return plane_paths(plane, f, depth + 1),
        GeoRef::Snap { of, .. } => return geo_paths(of, f, depth + 1),
        _ => {}
    }
    true
}

/// `m`, a captured move of the old parent's frame that holds parameters, as a move of the new
/// parent's: `delta` is what it does today and `turned` the same along the new parent. Typed values
/// stay typed, so this answers only where the frames (`to_new`) leave each of them alone whatever
/// the parameters come to hold: a typed distance's axis is not turned, and a turn with a typed
/// angle or point keeps its axis line. `None` where one would have to change.
fn keep_typed(
    m: &solidcraft_doc::CapturedOccurrenceMove,
    vals: &std::collections::BTreeMap<String, solidcraft_doc::expr::Value>,
    delta: &solidcraft_doc::Mat,
    turned: &solidcraft_doc::Mat,
    to_new: &solidcraft_doc::Mat,
) -> Option<solidcraft_doc::CapturedOccurrenceMove> {
    let typed = |e: &solidcraft_doc::Expr| !solidcraft_doc::expr::references(e).is_empty();
    let same = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let keeps = |v: [f64; 3]| {
        let at = |row: usize| to_new[0][row] * v[0] + to_new[1][row] * v[1] + to_new[2][row] * v[2];
        (0..3).all(|row| same(at(row), v[row]))
    };
    let unit = |i: usize| std::array::from_fn(|j| if i == j { 1.0 } else { 0.0 });
    // A move given as a matrix reads no angle or point.
    let pivot = m.rotation.is_none() && (m.angle.iter().any(typed) || m.origin.iter().flatten().any(typed));
    if pivot {
        let axis = m.rotate_axis.unwrap_or([0.0, 0.0, 1.0]);
        // Half a turn takes the origin twice as far as the axis line lies from it: the point of the line.
        let probe = solidcraft_doc::CapturedOccurrenceMove {
            translate: std::array::from_fn(|_| solidcraft_doc::Expr::from("0")),
            angle: Some(solidcraft_doc::Expr::from("180 deg")),
            ..m.clone()
        };
        let half = probe.eval_delta(vals).ok()?;
        let on_line = [half[3][0] / 2.0, half[3][1] / 2.0, half[3][2] / 2.0];
        let there: [f64; 3] = std::array::from_fn(|row| {
            to_new[0][row] * on_line[0] + to_new[1][row] * on_line[1] + to_new[2][row] * on_line[2] + to_new[3][row] - on_line[row]
        });
        let off = [there[1] * axis[2] - there[2] * axis[1], there[2] * axis[0] - there[0] * axis[2], there[0] * axis[1] - there[1] * axis[0]];
        let fixed_origin = m.origin.iter().flatten().enumerate().all(|(i, e)| !typed(e) || keeps(unit(i)));
        if !keeps(axis) || !off.iter().all(|c| same(*c, 0.0)) || !fixed_origin {
            return None;
        }
    } else if !(0..3).all(|column| (0..3).all(|row| same(turned[column][row], delta[column][row]))) {
        return None;
    }
    let translate =
        solidcraft_doc::CapturedOccurrenceMove { origin: None, rotate_axis: None, angle: None, rotation: None, ..m.clone() }.eval_delta(vals).ok()?;
    let mut out = m.clone();
    for (i, e) in out.translate.iter_mut().enumerate() {
        let shift = turned[3][i] - delta[3][i];
        if typed(e) {
            if !keeps(unit(i)) || !same(shift, 0.0) {
                return None;
            }
        } else if !same(shift, 0.0) {
            *e = crate::occurrences::format_mm_expr(translate[3][i] + shift);
        }
    }
    Some(out)
}

/// Captured positions of occurrence `id` are moves along its parent's axes, so they are worked
/// out again for the new parent's: `to_new` takes the old parent's frame into the new one. A move
/// that reads the same along both is left as typed, and one holding parameters is kept where
/// [`keep_typed`] can and refused otherwise.
///
/// A World move of a part at the design's root (`from_root`) reads as a Local one. It is replayed
/// against the parent's frame of its own moment, so where a later capture moves the new parent or
/// a component above it (`above`), it is saved as a Local move of the parent's frame now.
fn reframe_captured_moves(
    s: &mut Session,
    id: u64,
    to_new: solidcraft_doc::Mat,
    from_root: bool,
    above: &[u64],
) -> std::result::Result<(), &'static str> {
    use solidcraft_doc::MoveSpace;
    let from_new = solidcraft_doc::mat_inverse(&to_new).ok_or("has a captured position, and the new parent's frame is not invertible")?;
    let captured = |f: &solidcraft_doc::Feature| match &f.kind {
        FeatureKind::CapturePosition { moves, .. } => moves.clone(),
        _ => Vec::new(),
    };
    let all: Vec<_> = s.doc.features.iter().flat_map(captured).collect();
    if !all.iter().any(|m| m.occurrence == id) {
        return Ok(());
    }
    // Where the last captured move of the new parents comes, counted over every move in order.
    let last_above = all.iter().rposition(|m| above.contains(&m.occurrence));
    let (vals, _) = s.doc.param_values();
    let mut at = 0;
    for f in &mut s.doc_mut().features {
        let FeatureKind::CapturePosition { moves, .. } = &mut f.kind else { continue };
        for m in moves.iter_mut() {
            let order = at;
            at += 1;
            let world = m.space == MoveSpace::World && from_root && last_above.is_some_and(|last| order < last);
            if m.occurrence != id || (m.space != MoveSpace::Local && !world) {
                continue;
            }
            let delta = m.eval_delta(&vals).map_err(|_| "has a captured position that can't be read")?;
            let turned = solidcraft_doc::mat_mul(&solidcraft_doc::mat_mul(&to_new, &delta), &from_new);
            let turned = solidcraft_doc::exact_placement(&turned).ok_or("has a captured position out of range along the new parent")?;
            let typed = m.translate.iter().chain(m.origin.iter().flatten()).chain(&m.angle);
            if typed.into_iter().any(|e| !solidcraft_doc::expr::references(e).is_empty()) {
                *m = keep_typed(m, &vals, &delta, &turned, &to_new)
                    .ok_or("has a captured position typed with parameters, which would have to turn with it: replace them with numbers first")?;
            } else if !turned.iter().flatten().zip(delta.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9) {
                *m = crate::occurrences::captured_move_from_delta(id, MoveSpace::Local, &turned, None);
            }
            if world {
                m.space = MoveSpace::Local;
                m.path = None;
            }
        }
    }
    Ok(())
}

/// `occurrence.reparent`, as the module comment describes it. The move is made on a scratch copy
/// of the session and taken over only when no feature that worked before fails after it, so a
/// refusal changes nothing.
pub(super) fn reparent(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "occurrence.reparent";
    let shifted = |before: &Session, after: &Session| {
        let id = occurrence(before, p, cmd).ok()?;
        shifted_placement(before, after, &occurrence_path(before, p, id, cmd).ok()?)
    };
    rolled_back::on_whole_design(s, cmd, |whole| reparent_in_whole_design(whole, p), shifted)
}

/// The first placement `after` shows elsewhere in the world than `before`, `after` being `before`
/// with the placement `moved` (its path) in another parent. A placement of a parent placed more than
/// once that came or went with it has nothing to be compared with.
fn shifted_placement(before: &Session, after: &Session, moved: &[u64]) -> Option<String> {
    let id = *moved.last()?;
    let frames: std::collections::BTreeMap<Vec<u64>, solidcraft_doc::Mat> =
        after.design_document().placements_as_designed().into_iter().map(|(_, path, frame)| (path, frame)).collect();
    // Where it was named, the moved placement is compared with the one that stands there now: of the
    // new parent's placements, one shows it in the same place.
    let ends: Vec<&Vec<u64>> = frames.keys().filter(|path| path.last() == Some(&id)).collect();
    let shifted = before.design_document().placements_as_designed().into_iter().find(|(_, path, frame)| {
        let same = |path: &[u64]| frames.get(path).is_none_or(|now| move_features::same_frame(frame, now));
        match path.strip_prefix(moved) {
            Some(rest) => !ends.iter().any(|end| same(&[end.as_slice(), rest].concat())),
            None => !same(path),
        }
    })?;
    let last = shifted.1.last()?;
    before.doc.occurrences.iter().find(|o| o.id == *last).map(|o| o.name.clone())
}

fn reparent_in_whole_design(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "occurrence.reparent";
    let id = occurrence(s, p, cmd)?;
    let to = component(s, p, "parent", cmd)?;
    let o = s.doc.occurrences.iter().find(|o| o.id == id).cloned().ok_or_else(|| bad(cmd, "no occurrence"))?;
    if o.parent == to {
        return Ok(json!({"occurrence": id, "parent": to, "path": occurrence_path(s, p, id, cmd)?}));
    }
    if s.doc.inside_component(to, o.component) {
        return Err(bad(cmd, format!("{} can't go inside itself or a component within it", o.name)));
    }
    if let Some(why) = crate::cmd::component_link::kept_component_refusal(s, to) {
        return Err(bad(cmd, why));
    }
    if let Some(why) = crate::cmd::component_link::kept_occurrence_refusal(s, id) {
        return Err(bad(cmd, why));
    }
    if s.held_by_rigid_group(id).is_some() {
        return Err(bad(cmd, format!("{} is held by a rigid group: Unlock Contents (component.unlock) first", o.name)));
    }
    // From the placement named (`path`), into the parent's placement named (`parent_path`).
    let moved = occurrence_path(s, p, id, cmd)?;
    let to_given = parent_path(p, cmd)?;
    let doc = s.design_document();
    let (from_path, from_frame) = placement_of(s, &doc, o.parent, moved.split_last().map(|(_, up)| up), "path", cmd)?;
    let (to_path, to_frame) = placement_of(s, &doc, to, to_given.as_deref(), "parent_path", cmd)?;
    let local = doc.occurrences.iter().find(|x| x.id == id).map(|x| x.transform).unwrap_or(o.transform);
    let world = solidcraft_doc::mat_mul(&from_frame, &local);
    let inverse = solidcraft_doc::mat_inverse(&to_frame).ok_or_else(|| bad(cmd, "the new parent's frame is not invertible"))?;
    let transform = solidcraft_doc::mat_mul(&inverse, &world);
    // The product of the placements down both paths carries the rounding of each; it is stored
    // as the exact placement nearest it.
    let placements = from_path.len() + to_path.len() + 1;
    let transform = solidcraft_doc::exact_placement(&transform)
        .filter(|_| solidcraft_doc::is_composed_placement(&transform, placements))
        .ok_or_else(|| bad(cmd, "the move exceeds the supported rigid coordinate range"))?;
    drop(doc);
    let old_path: Vec<u64> = from_path.iter().copied().chain([id]).collect();
    let new_path: Vec<u64> = to_path.iter().copied().chain([id]).collect();

    let mut scratch = s.scratch();
    // Pending moves along both parents and of the placement itself are kept: its new transform
    // was worked out from them.
    // The exploded view is shown only: an ancestor it moves keeps its placement, and stays shown.
    let uncaptured = s.uncaptured_moves().into_owned();
    for ancestor in from_path.iter().chain(&to_path) {
        let Some(pending) = uncaptured.get(ancestor).copied() else { continue };
        scratch.clear_pending_move(*ancestor);
        if let Some(x) = scratch.doc_mut().occurrences.iter_mut().find(|x| x.id == *ancestor) {
            let prev = x.transform;
            x.transform = pending;
            x.adjust_base_for_direct_move(&prev, &pending);
        }
    }
    scratch.clear_pending_move(id);
    if let Some(x) = scratch.doc_mut().occurrences.iter_mut().find(|x| x.id == id) {
        let prev = x.transform;
        if let Some(pending) = uncaptured.get(&id) {
            x.adjust_base_for_direct_move(&prev, pending);
        }
        if let Some(base) = x.base_transform {
            let reframed = solidcraft_doc::mat_mul(&inverse, &solidcraft_doc::mat_mul(&from_frame, &base));
            x.base_transform = solidcraft_doc::exact_placement(&reframed).filter(|_| solidcraft_doc::is_composed_placement(&reframed, placements));
        }
        x.parent = to;
        x.transform = transform;
        // A move typed in world axes takes them into the new parent's frame.
        if x.expressed_moves.iter().any(|m| m.world) {
            let mut frame = inverse;
            frame[3] = [0.0, 0.0, 0.0, 1.0];
            for m in x.expressed_moves.iter_mut().filter(|m| m.world) {
                m.frame = frame;
            }
        }
    }
    reframe_captured_moves(&mut scratch, id, solidcraft_doc::mat_mul(&inverse, &from_frame), o.parent == 0, &to_path)
        .map_err(|why| bad(cmd, format!("{} {why}", o.name)))?;
    let old_placed = s.placed_document();
    // Once all its placements sit in the new parent, the component belongs there too, so what
    // follows the component tree (the parent's eye, its bodies) takes it along.
    if scratch.doc.occurrences.iter().filter(|x| x.component == o.component).all(|x| x.parent == to)
        && let Some(c) = scratch.doc_mut().components.iter_mut().find(|c| c.id == o.component)
    {
        c.parent = to;
    }
    // Reparenting can change the common ancestor of a feature and its cross-component profile
    // sketch (or a Boundary Fill's tools); rebase stored `profile_frame` matrices so bodies keep their world position.
    let new_placed = scratch.placed_document();
    let rebased_frames: Vec<(u64, solidcraft_doc::Mat)> = scratch
        .doc
        .features
        .iter()
        .filter_map(|f| {
            let m = f.profile_frame?;
            let owner = solidcraft_doc::frame_source(&old_placed, &s.model.state_before(f.id), f.component, &f.kind)?.component;
            let old_lca = old_placed.common_ancestor(f.component, owner);
            let new_lca = new_placed.common_ancestor(f.component, owner);
            if old_lca == new_lca {
                return None;
            }
            let old_owner_in_lca = old_placed.component_transform_in(owner, old_lca);
            let new_owner_in_lca = new_placed.component_transform_in(owner, new_lca);
            let inv_old_o = solidcraft_doc::mat_inverse(&old_owner_in_lca)?;
            let updated = solidcraft_doc::mat_mul(&new_owner_in_lca, &solidcraft_doc::mat_mul(&inv_old_o, &m));
            solidcraft_doc::is_placement(&updated).then_some((f.id, updated))
        })
        .collect();
    for (fid, frame) in rebased_frames {
        if let Some(f) = scratch.doc_mut().feature_mut(fid) {
            f.profile_frame = Some(frame);
        }
    }
    // Face attachments found through it follow it too (#11063): a sketch on a face of a body
    // inside it kept the old path, which no longer starts at the design, and the move was refused.
    // A path through it by way of any placement of its old parent (a parent placed more than once
    // is one definition) now runs through its one new place. A path that would grow past the 64
    // placements a design keeps is refused here rather than saved where it can't be read back.
    let mut too_deep = false;
    let mut nested_too_deep = false;
    let mut rebase = |path: &mut Vec<u64>| {
        if let Some(at) = path.iter().position(|x| *x == id) {
            let moved: Vec<u64> = new_path.iter().chain(&path[at + 1..]).copied().collect();
            too_deep |= moved.len() > 64;
            *path = moved;
        }
    };
    for f in &mut scratch.doc_mut().features {
        match &mut f.kind {
            FeatureKind::Emboss { face: Some(face), .. } => {
                rebase(&mut face.path);
                rebase(&mut face.author_path);
            }
            FeatureKind::Sketch { plane, sketch } => {
                // A projection link names its source placement by path from the design (#34741).
                for link in &mut sketch.links {
                    if let Some(placement) = &mut link.placement {
                        rebase(&mut placement.source);
                        rebase(&mut placement.author);
                    }
                }
                if let Some(anchor) = crate::cmd::sketch::face::anchor_mut(plane) {
                    rebase(&mut anchor.path);
                    rebase(&mut anchor.author_path);
                }
            }
            FeatureKind::ConstructionPlane { plane } => {
                if let Some(anchor) = crate::cmd::sketch::face::anchor_mut(plane) {
                    rebase(&mut anchor.path);
                    rebase(&mut anchor.author_path);
                }
            }
            FeatureKind::Mirror { plane, placements, .. } => {
                for path in placements {
                    rebase(path);
                }
                if let Some(anchor) = crate::cmd::sketch::face::anchor_mut(plane) {
                    rebase(&mut anchor.path);
                    rebase(&mut anchor.author_path);
                }
                nested_too_deep |= !plane_paths(plane, &mut rebase, 0);
            }
            FeatureKind::Pattern { pattern, placements, .. } => {
                for path in placements {
                    rebase(path);
                }
                let skip_members = match pattern {
                    solidcraft_doc::PatternKind::Rectangular { reference1, reference2, skip_members, .. } => {
                        for end in [reference1, reference2].into_iter().flatten() {
                            nested_too_deep |= !geo_paths(&mut end.target, &mut rebase, 0);
                        }
                        skip_members
                    }
                    solidcraft_doc::PatternKind::Circular { axis_ref, skip_members, .. } => {
                        if let Some(geo) = axis_ref {
                            nested_too_deep |= !geo_paths(geo, &mut rebase, 0);
                        }
                        skip_members
                    }
                    solidcraft_doc::PatternKind::Path { skip_members, .. } => skip_members,
                };
                for member in skip_members {
                    if let solidcraft_doc::PatternMemberKey::Stable(solidcraft_doc::PatternMemberIdentity::Body { path, .. }) = &mut member.2 {
                        rebase(path);
                    }
                }
            }
            _ => {}
        }
    }
    // So does the plane a mirrored occurrence is placed across.
    for m in &mut scratch.doc_mut().assembly.mirrors {
        if let Some(anchor) = crate::cmd::sketch::face::anchor_mut(&mut m.plane) {
            rebase(&mut anchor.path);
            rebase(&mut anchor.author_path);
        }
        nested_too_deep |= !plane_paths(&mut m.plane, &mut rebase, 0);
    }
    // A joint side on a placement's origin plane or axis names it by its path from the design
    // (`o:4/origin/XY`), which follows the move the same way (#22216), also when the plane is
    // built on it (an offset of it, a plane through one of its points).
    for joint in &mut scratch.doc_mut().assembly.joints {
        for side in [&mut joint.a, &mut joint.b] {
            fn rebase_snap(snap: &mut solidcraft_doc::joints::Snap, rebase: &mut impl FnMut(&mut Vec<u64>)) -> bool {
                use solidcraft_doc::joints::{AxisRef, AxisTarget, Snap};
                match snap {
                    Snap::Plane { plane, .. } => !plane_paths(plane, rebase, 0),
                    Snap::Axis { axis, .. } => match axis.as_mut() {
                        AxisRef::Target(AxisTarget::Datum { datum }) => {
                            rebase(&mut datum.path);
                            false
                        }
                        AxisRef::Target(AxisTarget::Geo { geo }) => !geo_paths(geo, rebase, 0),
                        _ => false,
                    },
                    Snap::BetweenFaces { snap: Some(inner), .. } => rebase_snap(inner, rebase),
                    _ => false,
                }
            }
            nested_too_deep |= rebase_snap(&mut side.snap, &mut rebase);
        }
    }
    if too_deep || nested_too_deep {
        return Err(bad(
            cmd,
            format!(
                "moving {} would nest a face attachment, mirror or pattern placement, or joint origin plane more than 64 placements deep",
                o.name
            ),
        ));
    }
    // The paths through it follow it before the model is worked out again: that drops a selected
    // or active placement whose path no longer leads anywhere.
    for sel in &mut scratch.selection {
        if let Sel::Occurrence { path } = sel
            && let Some(moved) = rebased(path, &old_path, &new_path)
        {
            *path = moved;
        }
    }
    if let Some(active) = scratch.active_occurrence_path.as_deref().and_then(|path| rebased(path, &old_path, &new_path)) {
        scratch.active_occurrence_path = Some(active);
    }
    // Hidden placements follow too, or the refresh drops their old paths and accepting reads
    // that as the move showing them (#22153).
    follow_visibility(&mut scratch, &old_path, &new_path);
    scratch.refresh();
    for f in &scratch.doc.features {
        let broke = scratch.model.result(f.id).and_then(|r| r.error.as_ref());
        let was_fine = s.model.result(f.id).is_none_or(|r| r.error.is_none());
        if let Some(error) = broke.filter(|_| was_fine) {
            return Err(bad(cmd, format!("moving {} would break {}: {error}", o.name, f.name)));
        }
    }
    let names = s.placed_body_names();
    s.accept_computed(scratch)?;
    follow_visibility(s, &old_path, &new_path);
    s.follow_moved_body_opacity(&names, &[(old_path, new_path.clone())]);
    // A mirrored occurrence: where it is once the design has refreshed. Its mirror places it again
    // by its parent's first placement, which need not be the one named in `parent_path`. Any
    // other occurrence replies with the transform worked out for `parent_path`, as before.
    let transform = if s.doc.assembly.mirrors.iter().any(|m| m.occurrence == id) {
        s.doc.occurrences.iter().find(|x| x.id == id).map_or(transform, |x| x.transform)
    } else {
        transform
    };
    Ok(json!({"occurrence": id, "parent": to, "path": new_path, "transform": transform}))
}

/// Hidden and disabled placements and folders under `old_path` follow it to `new_path`: in the computed copy
/// before its refresh, and in the session after accepting it, for what was hidden meanwhile.
pub(super) fn follow_visibility(s: &mut Session, old_path: &[u64], new_path: &[u64]) {
    for hidden in s.visibility.hidden_occurrences.iter_mut().chain(s.visibility.disabled_occurrences.iter_mut()) {
        if let Some(moved) = rebased(hidden, old_path, new_path) {
            *hidden = moved;
        }
    }
    for paths in s.visibility.hidden_sketch_copies.values_mut() {
        *paths = std::mem::take(paths).into_iter().map(|path| rebased(&path, old_path, new_path).unwrap_or(path)).collect();
    }
    let mut opacity = (*s.visibility.opacity).clone();
    opacity.move_placements(|path| rebased(path, old_path, new_path));
    if opacity != *s.visibility.opacity {
        s.visibility.opacity = opacity.into();
    }
    let (old_scope, new_scope) = (Session::folder_scope(old_path), Session::folder_scope(new_path));
    for key in &mut s.visibility.hidden_folders {
        if let Some(rest) = key.strip_prefix(&old_scope).filter(|rest| rest.starts_with('/')) {
            *key = format!("{new_scope}{rest}");
        }
    }
}
