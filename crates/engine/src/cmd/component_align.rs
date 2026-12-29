//! Aligning component occurrences (`occurrence.align`): moves only the chosen occurrence
//! placements in world coordinates using the same `from` / `to` / `flip` rules as `solid.align`,
//! without modifying shared component geometry across other instances.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::{IDENTITY, mat_inverse, mat_mul, rigid};
use solidcraft_geom::prelude::*;

use super::{after_joints, occurrence, occurrence_path, valid_position};
use crate::params::{bad, vec3};
use crate::{Result, Session};

const MAX_ALIGNED: usize = 64;

fn opt_bool(p: &Value, key: &str, default: bool, cmd: &str) -> Result<bool> {
    match p.get(key) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(bad(cmd, format!("`{key}` must be a boolean"))),
    }
}

fn parse_path(v: &Value, key: &str, cmd: &str) -> Result<Vec<u64>> {
    v.as_array()
        .filter(|a| !a.is_empty() && a.len() <= 64)
        .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
        .ok_or_else(|| bad(cmd, format!("`{key}` must list 1..64 occurrence ids")))
}

pub(crate) fn resolve_paths(s: &Session, p: &Value, cmd: &str) -> Result<Vec<Vec<u64>>> {
    let raw: Vec<Vec<u64>> = if let Some(v) = p.get("paths") {
        if ["occurrences", "occurrence", "path"].into_iter().any(|k| p.get(k).is_some()) {
            return Err(bad(cmd, "give `paths`, `occurrences`, or `occurrence`/`path`, not more than one"));
        }
        let items = v
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= MAX_ALIGNED)
            .ok_or_else(|| bad(cmd, format!("`paths` must list 1..{MAX_ALIGNED} occurrence paths")))?;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let path = parse_path(item, "paths", cmd)?;
            s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
            out.push(path);
        }
        out
    } else if let Some(v) = p.get("occurrences") {
        if p.get("occurrence").is_some() || p.get("path").is_some() {
            return Err(bad(cmd, "give `occurrences` or `occurrence`/`path`, not both"));
        }
        let items: Vec<&Value> = match v {
            Value::Number(_) | Value::String(_) => vec![v],
            Value::Array(a) if !a.is_empty() && a.len() <= MAX_ALIGNED => a.iter().collect(),
            _ => return Err(bad(cmd, format!("`occurrences` must be an occurrence id/name or a list of 1..{MAX_ALIGNED} ids/names"))),
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let q = json!({ "occurrence": item });
            let id = occurrence(s, &q, cmd)?;
            out.push(occurrence_path(s, &json!({}), id, cmd)?);
        }
        out
    } else if p.get("occurrence").is_some() {
        let id = occurrence(s, p, cmd)?;
        vec![occurrence_path(s, p, id, cmd)?]
    } else if let Some(v) = p.get("path") {
        let path = parse_path(v, "path", cmd)?;
        s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
        vec![path]
    } else {
        return Err(bad(cmd, "give `occurrence`, `occurrences`, `path` or `paths`"));
    };

    let mut deduped: Vec<Vec<u64>> = Vec::with_capacity(raw.len());
    for path in raw {
        if !deduped.contains(&path) {
            deduped.push(path);
        }
    }

    // If both an ancestor placement and a placement under it were selected, moving the ancestor
    // already carries the descendant along; skip the descendant so it moves once. Only a path
    // prefix means "under it": another placement of the same component does not carry it.
    let all = deduped.clone();
    deduped.retain(|cand| !all.iter().any(|other| other.len() < cand.len() && cand.starts_with(other)));

    // Two distinct paths ending in the same nested occurrence id share one definition transform.
    for (i, a) in deduped.iter().enumerate() {
        if deduped[..i].iter().any(|b| b.last() == a.last()) {
            return Err(bad(cmd, "cannot align two placements of the same shared child occurrence at once; align their parent occurrences instead"));
        }
    }
    Ok(deduped)
}

fn world_pick(
    s: &Session,
    p: &Value,
    pk: &str,
    fk: &str,
    plane: &Option<solidcraft_doc::PlaneRef>,
    vals: &std::collections::BTreeMap<String, solidcraft_doc::expr::Value>,
    cmd: &str,
) -> Result<(Vec3, Option<Vec3>)> {
    if let Some(pl_ref) = plane {
        if p.get(pk).is_some() || p.get(fk).is_some() {
            return Err(bad(cmd, format!("give `{pk}_plane` or `{pk}`/`{fk}`, not both")));
        }
        let world = s.world_state()?;
        let pl = s.placed_document().resolve_plane_in(vals, pl_ref, 0, 0, Some(&*world)).map_err(|e| bad(cmd, e.to_string()))?;
        return Ok((pl.origin, Some(pl.normal())));
    }
    if let Some(fv) = p.get(fk) {
        if p.get(pk).is_some() {
            return Err(bad(cmd, format!("give `{pk}` or `{fk}`, not both")));
        }
        let fp = vec3(fv).ok_or_else(|| bad(cmd, format!("`{fk}` must be [x, y, z]")))?;
        let world = s.world_state()?;
        let n = super::super::features_more::planar_face_normal(&world, fp)
            .or_else(|| super::super::face::face_normal_world(s, fp))
            .ok_or_else(|| bad(cmd, format!("`{fk}` must be on a planar face of a solid body")))?;
        return Ok((fp, Some(n)));
    }
    if p.get(pk).and_then(Value::as_str).is_some_and(|o| o.eq_ignore_ascii_case("origin")) {
        return Ok((Vec3::ZERO, None));
    }
    if let Some(o) = p.get(pk).and_then(Value::as_object)
        && (o.contains_key("at") || o.contains_key("snap"))
    {
        let at = o.get("at").and_then(vec3).ok_or_else(|| bad(cmd, format!("`{pk}.at` must be [x, y, z]")))?;
        let kind = match o.get("snap") {
            None => "vertex",
            Some(Value::String(k)) if matches!(k.as_str(), "vertex" | "edge_mid" | "face_center" | "circle_center") => k.as_str(),
            _ => return Err(bad(cmd, format!("`{pk}.snap` must be vertex, edge_mid, face_center or circle_center"))),
        };
        return super::super::features_more::snap_pick(&*s.world_state()?, kind, at, &|_| true)
            .map_err(|why| bad(cmd, why))?
            .ok_or_else(|| bad(cmd, format!("no {kind} to snap to near `{pk}`")));
    }
    p.get(pk)
        .and_then(vec3)
        .map(|v| (v, None))
        .ok_or_else(|| bad(cmd, format!("give `{pk}`, `{fk}` or `{pk}_plane` ([x, y, z], \"origin\", or a plane)")))
}

/// `occurrence.align`, as the module comment describes it: one rigid move in the world, from
/// `from` to `to`, for every placement chosen. A placement that is grounded (without
/// `move_grounded`), kept by a link or held in a rigid group refuses the whole call.
pub(super) fn align(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "occurrence.align";
    let paths = resolve_paths(s, p, cmd)?;
    let flip = opt_bool(p, "flip", false, cmd)?;
    let capture = opt_bool(p, "capture", true, cmd)?;
    let move_grounded = opt_bool(p, "move_grounded", false, cmd)?;

    // A pattern copy chosen together with its seed goes where the seed takes it.
    let chosen: std::collections::BTreeSet<u64> = paths.iter().filter_map(|path| path.last().copied()).collect();
    let seeds = s.doc.pattern_occurrence_seeds();
    for path in &paths {
        let Some(&id) = path.last() else {
            return Err(bad(cmd, "occurrence path is empty"));
        };
        super::mirror::placed_by_mirror(s, id, cmd)?;
        if seeds.get(&id).is_none_or(|seed| *seed == id || !chosen.contains(seed)) {
            super::placed_by_pattern(s, id, cmd)?;
        }
        let o = s.doc.occurrences.iter().find(|o| o.id == id).ok_or_else(|| bad(cmd, "no occurrence"))?;
        if o.grounded && !move_grounded {
            return Err(bad(
                cmd,
                format!("{} is grounded: unground it first (occurrence.ground; a design's first part is grounded when it is made)", o.name),
            ));
        }
        if let Some(why) = crate::cmd::component_link::kept_occurrence_refusal(s, id) {
            return Err(bad(cmd, why));
        }
        if let Some(mut group) = s.held_by_rigid_group(id) {
            for _ in 0..64 {
                match s.doc.occurrence_of(group).and_then(|occ| s.held_by_rigid_group(occ.id)) {
                    Some(up) => group = up,
                    None => break,
                }
            }
            let name = s.doc.components.iter().find(|c| c.id == group).map(|c| c.name.clone()).unwrap_or_default();
            return Err(bad(cmd, format!("{} is held in {name} by a rigid group: move {name}, or Unlock Contents (component.unlock) first", o.name)));
        }
    }

    if let Some(enabled) = super::super::features_more::frame_axes_match(p, cmd)? {
        if paths.iter().any(|path| s.occurrence_shared(path)) {
            return Err(bad(cmd, "frame alignment would also move another copy of this shared child. Select its parent instead"));
        }
        let world = |key: &str| -> Result<_> {
            let origin = super::super::joints::origin_param(s, p.get(key), cmd)?;
            if key == "to_frame" && origin.occurrence != 0 {
                let mut target = s.doc.occurrence_path(origin.occurrence).ok_or_else(|| bad(cmd, "missing target occurrence"))?;
                target.extend_from_slice(&origin.inside);
                if paths.iter().any(|moving| target.starts_with(moving)) {
                    return Err(bad(cmd, "pick a target frame outside the moving components"));
                }
            }
            solidcraft_doc::joints::resolve_for_align(&s.placed_document(), &s.model.state(), &origin, true).map_err(|e| bad(cmd, e.to_string()))
        };
        let angle = if p.get("angle").is_some() {
            let e = crate::params::expr(p, "angle").ok_or_else(|| bad(cmd, "expected an angle in degrees or an expression"))?;
            s.doc.eval(&e, solidcraft_doc::expr::Kind::Angle).map_err(|e| bad(cmd, e.to_string()))?
        } else {
            0.0
        };
        let m = solidcraft_doc::AlignFrame::motion(&world("from_frame")?, &world("to_frame")?, flip, angle, enabled)
            .map_err(|e| bad(cmd, e.to_string()))?;
        let unchanged = m.iter().take(3).flatten().zip(IDENTITY.iter().flatten()).all(|(a, b)| (a - b).abs() <= 1e-12)
            && m[3][..3].iter().all(|v| v.abs() <= solidcraft_geom::LINEAR_TOL);
        return apply_motion(s, &paths, capture, m, unchanged);
    }
    if ["from_frame", "to_frame", "angle"].iter().any(|key| p.get(key).is_some()) {
        return Err(bad(cmd, "supply both frames with `match_axes` to match their directions"));
    }

    let plane = |key: &str| -> Result<Option<solidcraft_doc::PlaneRef>> {
        p.get(key).map(|v| super::super::features::plane_param(s, Some(v), cmd)).transpose()
    };
    let (from_plane, to_plane) = (plane("from_plane")?, plane("to_plane")?);
    let vals = s.doc.evaluation_values();
    let (from, from_normal) = world_pick(s, p, "from", "from_face", &from_plane, &vals, cmd)?;
    let (to, to_normal) = world_pick(s, p, "to", "to_face", &to_plane, &vals, cmd)?;
    if flip && from_normal.is_none() && to_normal.is_none() {
        return Err(bad(cmd, super::super::features_more::FLIP_NEEDS));
    }
    // Coaxial only (a round side face picked): two circle centres, onto the target's axis.
    let coaxial = opt_bool(p, "coaxial", false, cmd)?;
    let circle = |key: &str| p.get(key).and_then(|v| v.get("snap")).and_then(Value::as_str) == Some("circle_center");
    if coaxial && !(circle("from") && circle("to")) {
        return Err(bad(cmd, super::super::features_more::COAXIAL_NEEDS));
    }
    let (from_normal, to_normal) = super::super::features_more::mate_ways(from_normal, to_normal, None, None);

    let (mut axis, mut ang) = (Vec3::Z, 0.0);
    if let (Some(a), Some(b)) = (from_normal.and_then(Vec3::normalized), to_normal.and_then(Vec3::normalized)) {
        // Coaxial, the least turn onto the axis; `flip` turns it over from there.
        let meet = if coaxial && a.dot(b) >= 0.0 { b } else { b * -1.0 };
        let want = if flip { meet * -1.0 } else { meet };
        if let Some((turn_axis, theta)) = solidcraft_kernel::affine::turn_between([a.x, a.y, a.z], [want.x, want.y, want.z])
            && theta.abs() > 1e-12
        {
            axis = Vec3::new(turn_axis[0], turn_axis[1], turn_axis[2]);
            ang = theta;
        }
    }
    // Onto a plane or a face the component goes straight along its normal, keeping where it is
    // across it (#21331); onto a point it lands on it.
    let onto = to_plane.is_some() || p.get("to_face").is_some();
    let along = |n: Vec3| solidcraft_kernel::affine::distance_along(from.into(), n.into(), to.into());
    let d = match to_normal.and_then(Vec3::normalized) {
        Some(n) if onto => n * along(n),
        // Coaxial: across the target's axis only, keeping the place along it.
        Some(n) if coaxial => (to - from) - n * along(n),
        _ => to - from,
    };
    if !(d.is_finite() && from.is_finite() && axis.is_finite() && ang.is_finite()) {
        return Err(bad(cmd, "non-finite alignment transform"));
    }
    let world_move = rigid(d, from, axis, ang);

    // Moves nothing: no turn and a translation within LINEAR_TOL, as a flush align leaves rounding
    // in `d`. `ang` stays 0.0 unless the turn above is past its 1e-12 rad cutoff, and two normals
    // that agree within rounding are about 1e-16 rad apart, so any turn Align makes is a real one.
    let moves_nothing = ang == 0.0 && world_move[3][..3].iter().all(|v| v.abs() <= solidcraft_geom::LINEAR_TOL);
    apply_motion(s, &paths, capture, world_move, moves_nothing)
}

fn apply_motion(s: &mut Session, paths: &[Vec<u64>], capture: bool, world_move: solidcraft_doc::Mat, moves_nothing: bool) -> Result<Value> {
    let cmd = "occurrence.align";
    // Compute every new local placement from the current placements before mutating anything.
    let mut updates = Vec::with_capacity(paths.len());
    for path in paths {
        let placement = s.occurrence_placement(path).map_err(|e| bad(cmd, e.to_string()))?;
        let inverse = mat_inverse(&placement.parent_world).ok_or_else(|| bad(cmd, "parent frame is singular"))?;
        let local_delta = mat_mul(&mat_mul(&inverse, &world_move), &placement.parent_world);
        let next = mat_mul(&local_delta, &placement.local);
        if !valid_position(&next) {
            return Err(bad(cmd, "alignment transform exceeds supported numeric range"));
        }
        updates.push((placement.occurrence, next, local_delta));
    }

    let moved: Vec<u64> = updates.iter().map(|(id, _, _)| *id).collect();
    // Placements inside a component placed more than once move in every placement of it: the
    // command still runs (as occurrence.move does), and says so for the dialog's warning.
    let shared: Vec<&Vec<u64>> = paths.iter().filter(|path| s.occurrence_shared(path)).collect();
    let mut placed = Vec::new();
    if capture {
        // An align that moves nothing captures the user's own pending moves only: a shown exploded
        // view's placement stays the view's.
        let updates: Vec<_> = updates.into_iter().filter(|(id, _, _)| !moves_nothing || !crate::cmd::sketch::face::view_entry(s, *id)).collect();
        if !moves_nothing || updates.iter().any(|(id, _, _)| s.pending_moves.contains_key(id)) {
            for (id, next, _) in updates {
                placed.push((id, next));
                s.clear_pending_move(id);
                if let Some(x) = s.doc_mut().occurrences.iter_mut().find(|x| x.id == id) {
                    let prev = x.transform;
                    x.transform = next;
                    x.adjust_base_for_direct_move(&prev, &next);
                }
            }
        }
    } else if !moves_nothing {
        // Only an align that moves something is a move of the user's own: one that moves nothing
        // leaves the pending moves alone, so a shown exploded view's placement stays the view's.
        for (id, next, local_delta) in updates {
            let doc_transform = s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.transform).unwrap_or(IDENTITY);
            let prior_uncaptured = s.uncaptured_moves().get(&id).copied();
            s.set_pending_move(id, next);
            let step = crate::occurrences::captured_move_from_delta(id, solidcraft_doc::MoveSpace::Local, &local_delta, None);
            s.record_pending_move(id, doc_transform, prior_uncaptured, None, next, step);
        }
        s.revision += 1;
    }

    // Joints that hold a placement to something fixed put it back when the design is solved: say
    // so, as `occurrence.move` does, instead of answering with a move that did not happen.
    let mut put_back = Vec::new();
    for (id, next) in placed {
        let held = after_joints(s, &json!({}), id, next, cmd);
        if held.reverted
            && let Some(warning) = held.warning
        {
            put_back.push(warning);
        }
    }
    let mut reply = json!({
        "occurrences": moved,
        "paths": paths,
        "world_transform": world_move,
        "pending": !capture,
    });
    if !put_back.is_empty()
        && let Some(o) = reply.as_object_mut()
    {
        o.insert("reverted".into(), json!(true));
        o.insert("warning".into(), json!(put_back.join(" ")));
    }
    if !shared.is_empty()
        && let Some(o) = reply.as_object_mut()
    {
        o.insert("shared".into(), json!(shared));
    }
    Ok(reply)
}
