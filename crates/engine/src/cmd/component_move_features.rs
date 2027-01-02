//! Moving timeline features (sketches included) into another component.
//!
//! It is an organisational change: ids, names and timeline positions stay, nothing is copied, and
//! the geometry stays where it is in the world. Picks, planes and directions are re-expressed in
//! the frame that owns them: the feature's or the edited body's. Bodies follow the feature that made them. The move
//! is made on a scratch copy and the whole timeline is evaluated; the result is adopted only when
//! no feature, moved or left behind, gained an error and every body, and every plane on a face, is
//! where it was in the world. Otherwise nothing changes.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_doc::construct::ConstructGeom;
use solidcraft_doc::{Document, FaceAnchor, Feature, FeatureKind, Mat, ModelBody, PlaneRef, is_identity, mat_inverse, mat_mul};
use solidcraft_sketch::LinkSource;

use super::super::clipboard::{CopiedProfile, Turned, explicit_planes, external_plane_placement, keep_axes_with_profiles};
use super::super::component_link::attached_planes;
use super::super::sketch::face::{anchor, anchor_mut, same_place};
use super::*;
use crate::params::name_or_id_values;

pub(super) fn move_features(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.move_features";
    let dest = if p.get("component").is_some() { component(s, p, "component", cmd)? } else { s.active_component };
    // Named or numbered: an exact name wins over an id it looks like, as in the timeline (#9748).
    let keys = name_or_id_values(cmd, p, "features")?;
    if keys.is_empty() || keys.len() > 1000 {
        return Err(bad(cmd, "`features` must list 1…1000 features"));
    }
    if s.doc.marker.is_some_and(|m| m < s.doc.features.len()) {
        return Err(bad(cmd, "finish timeline rollback before moving features: move the timeline marker to the end first (timeline.roll_to_end)"));
    }
    if !s.pending_moves.is_empty() {
        return Err(bad(cmd, "finish the component move in progress first"));
    }
    let mut ids = BTreeSet::new();
    for k in keys {
        ids.insert(crate::cmd::edit::feature_id(s, Some(k), cmd)?);
    }
    let moving: BTreeSet<u64> = ids.into_iter().filter(|id| s.doc.feature(*id).is_some_and(|f| f.component != dest)).collect();
    if moving.is_empty() {
        return Err(bad(cmd, "already in that component"));
    }
    let moved: Vec<Feature> = s.doc.features.iter().filter(|f| moving.contains(&f.id)).cloned().collect();
    // One frame: inside the lowest component that holds both, the source and the target are each
    // placed once, so every placement of that component shows them together. Two parts of a
    // subassembly placed twice move between each other; a component shown twice where the
    // other is shown once (its own occurrences or an ancestor's) has no single frame to keep the
    // geometry in.
    let sources: BTreeSet<u64> = moved.iter().map(|f| f.component).collect();
    let one_frame = |source: u64| {
        let shared = s.doc.common_ancestor(source, dest);
        [source, dest].into_iter().all(|c| placements_inside(&s.doc, c, shared).is_some_and(|n| n <= 1))
    };
    if !sources.iter().all(|c| one_frame(*c)) {
        return Err(bad(cmd, "a component placed more than once can't take part in this move"));
    }
    // Every placement of the target can be suppressed: what moves there would leave the world.
    let placed: BTreeSet<u64> = s.doc.placements().into_iter().map(|(component, _, _)| component).collect();
    if !placed.contains(&dest) && sources.iter().any(|c| placed.contains(c)) {
        return Err(bad(cmd, "every placement of the target component is suppressed, so what moves there would no longer be shown"));
    }
    if moved.iter().any(|f| matches!(f.kind, FeatureKind::BodyTransfer { .. })) {
        return Err(bad(cmd, "a recorded body transfer can't be moved"));
    }
    // The bodies that move with the features: those they are the origin of.
    let origins = s.body_origins();
    let moved_bodies: BTreeSet<String> = origins.iter().filter(|(_, f)| moving.contains(f)).map(|(body, _)| body.clone()).collect();
    if moved_bodies.iter().any(|b| s.doc.body_components.contains_key(b) || s.doc.body_offsets.contains_key(b)) {
        return Err(bad(cmd, "a body that was transferred between components can't be moved with its features"));
    }
    // A join or boolean whose inputs would end up in two components.
    for f in &s.doc.features {
        let mut inputs: BTreeSet<String> = f.kind.input_bodies().into_iter().collect();
        inputs.extend(f.participants.iter().cloned());
        let (inside, outside) =
            (inputs.iter().filter(|b| moved_bodies.contains(*b)).count(), inputs.iter().filter(|b| !moved_bodies.contains(*b)).count());
        if inside > 0 && outside > 0 && inputs.len() > 1 {
            return Err(bad(cmd, format!("{} works on bodies that would be split between components", f.name)));
        }
    }
    let to_dest = mat_inverse(&s.doc.component_transform(dest)).ok_or_else(|| bad(cmd, "the target component's frame is not invertible"))?;
    let dest_path = s.doc.first_path(dest);
    let before_errors: BTreeMap<u64, bool> = s.doc.features.iter().map(|f| (f.id, s.model.result(f.id).is_some_and(|r| r.error.is_some()))).collect();

    // Points kept on a body (an extension's, #32918; a surface fillet's, #37978; a surface match's,
    // #36313) move with that body, whichever feature moves: re-expressed in the new component where
    // the body moves (its origin moves), left as they are where it stays.
    let body_delta = |name: &str| -> Option<solidcraft_doc::Mat> {
        let origin = origins.get(name).filter(|id| moving.contains(*id))?;
        let from = s.doc.feature(*origin)?.component;
        Some(mat_mul(&to_dest, &s.doc.component_transform(from)))
    };

    // How far the bodies a Scale works on move: its point and directions are in their frame. Read
    // from the model before the Scale, where a body a later feature uses up is still there. A
    // Scale whose bodies aren't found goes as it moves itself.
    let scaled_delta = |f: &Feature| -> Option<solidcraft_doc::Mat> {
        let FeatureKind::Scale { bodies, body_features, .. } = &f.kind else { return None };
        let made = s.model.state_before(f.id).scaled_body_maker(bodies, body_features);
        let delta = |of: &Feature| {
            if moving.contains(&of.id) { mat_mul(&to_dest, &s.doc.component_transform(of.component)) } else { solidcraft_doc::IDENTITY }
        };
        Some(made.and_then(|id| s.doc.feature(id)).map_or_else(|| delta(f), delta))
    };

    let turned: Vec<Turned> = {
        let of = |old: &Feature| Turned {
            id: old.id,
            original: old.kind.clone(),
            before: CopiedProfile::of(s, &s.doc, old),
            moved: mat_mul(&to_dest, &s.doc.component_transform(old.component)),
        };
        moved.iter().filter(|old| old.kind.turning_axis().is_some()).map(of).collect()
    };

    let mut scratch = s.scratch();
    let doc = scratch.doc_mut();
    for old in &moved {
        let delta = mat_mul(&to_dest, &s.doc.component_transform(old.component));
        let Some(f) = doc.feature_mut(old.id) else { continue };
        f.component = dest;
        if let Some(bodies) = scaled_delta(old) {
            f.kind.transform_geometry_on_bodies(&delta, &bodies);
        } else if !is_identity(&delta) {
            match &mut f.kind {
                FeatureKind::Sketch { plane, .. } | FeatureKind::ConstructionPlane { plane } | FeatureKind::Mirror { plane, .. } => {
                    explicit_planes(plane)
                }
                _ => {}
            }
            s.model.state_before(old.id).reframe_feature_geometry(&mut f.kind, &delta, &body_delta);
            // A Form that follows its source is rebuilt from it where the target component sees it.
            if let (FeatureKind::Form { definition, .. }, FeatureKind::Form { definition: was, .. }) = (&mut f.kind, &old.kind)
                && was.pipe.as_ref().is_some_and(|pipe| pipe.follow_path)
            {
                definition.placement = was.placement.moved_after_rebuild(&delta, &delta)?;
            }
        } else if f.kind.keeps_picks_on_bodies() {
            s.model.state_before(f.id).reframe_feature_geometry(&mut f.kind, &solidcraft_doc::IDENTITY, &body_delta);
        }
        // A Boundary Fill's cells are in its first tool's frame: they move with the tool, below.
        if let (FeatureKind::BoundaryFill { cells, cell_sides, .. }, FeatureKind::BoundaryFill { cells: kept, cell_sides: kept_sides, .. }) =
            (&mut f.kind, &old.kind)
        {
            cells.clone_from(kept);
            cell_sides.clone_from(kept_sides);
        }
        if let Some(m) = f.profile_frame
            && let Some(sketch_id) = f.kind.constructor_profile_sketch()
            && let Some(old_o) = s.doc.feature(sketch_id).map(|g| g.component)
        {
            let sketch_moved = moving.contains(&sketch_id);
            let new_o = if sketch_moved { dest } else { old_o };
            let old_lca = s.doc.common_ancestor(old.component, old_o);
            let new_lca = s.doc.common_ancestor(dest, new_o);
            let old_owner_in_lca = s.doc.component_transform_in(old_o, old_lca);
            let new_owner_in_lca = s.doc.component_transform_in(new_o, new_lca);
            let sketch_delta = if sketch_moved { mat_mul(&to_dest, &s.doc.component_transform(old_o)) } else { solidcraft_doc::IDENTITY };
            let updated = mat_inverse(&old_owner_in_lca)
                .and_then(|inv_old_o| {
                    mat_inverse(&delta).map(|inv_d| mat_mul(&mat_mul(&new_owner_in_lca, &sketch_delta), &mat_mul(&inv_old_o, &mat_mul(&m, &inv_d))))
                })
                .filter(solidcraft_doc::is_placement)
                .unwrap_or(m);
            f.profile_frame = if new_o == dest && is_identity(&updated) { None } else { Some(updated) };
        }
    }
    // Features outside `moved` whose captured profile sketch moved also need their frame rebased,
    // and points they keep on a body that moved are re-expressed with it.
    for f in &mut doc.features {
        if moving.contains(&f.id) {
            continue;
        }
        if f.kind.keeps_picks_on_bodies() {
            s.model.state_before(f.id).reframe_feature_geometry(&mut f.kind, &solidcraft_doc::IDENTITY, &body_delta);
        }
        if let Some(bodies) = scaled_delta(f) {
            f.kind.transform_geometry_on_bodies(&solidcraft_doc::IDENTITY, &bodies);
        }
        if let Some(m) = f.profile_frame
            && let Some(sketch_id) = f.kind.constructor_profile_sketch()
            && moving.contains(&sketch_id)
            && let Some(old_o) = s.doc.feature(sketch_id).map(|g| g.component)
        {
            let old_lca = s.doc.common_ancestor(f.component, old_o);
            let new_lca = s.doc.common_ancestor(f.component, dest);
            let old_owner_in_lca = s.doc.component_transform_in(old_o, old_lca);
            let new_owner_in_lca = s.doc.component_transform_in(dest, new_lca);
            let sketch_delta = mat_mul(&to_dest, &s.doc.component_transform(old_o));
            let updated = mat_inverse(&old_owner_in_lca)
                .map(|inv_old_o| mat_mul(&mat_mul(&new_owner_in_lca, &sketch_delta), &mat_mul(&inv_old_o, &m)))
                .filter(solidcraft_doc::is_placement)
                .unwrap_or(m);
            f.profile_frame = if dest == f.component && is_identity(&updated) { None } else { Some(updated) };
        }
    }
    // A Surface Chamfer's up turns with the surface whose frame it is in, whichever feature moves (#38421).
    for f in &mut doc.features {
        let FeatureKind::SurfaceChamfer { a, b, .. } = &f.kind else { continue };
        let turned = s.model.state_before(f.id).seam_frame_body(a, b).and_then(|body| body_delta(&body.name));
        if let Some(m) = turned {
            f.kind.turn_chamfer_up(&m);
        }
    }
    // A Boundary Fill made of another component's tools or planes keeps its place by the components
    // its inputs end up in.
    let mut fill_frames = Vec::new();
    for old in s.doc.features.iter().filter(|f| f.profile_frame.is_some() && matches!(f.kind, FeatureKind::BoundaryFill { .. })) {
        let Some(new) = doc.feature(old.id) else { continue };
        let frame = solidcraft_doc::fill_frame_after_move(&s.doc, &s.model.state_before(old.id), old, doc, new).ok_or_else(|| {
            bad(cmd, format!("{} has moved away from its tools and planes, and they would be split between components: move them all", old.name))
        })?;
        fill_frames.push((old.id, frame));
    }
    for (id, frame) in fill_frames {
        if let Some(f) = doc.feature_mut(id) {
            f.profile_frame = frame;
        }
    }
    // A Boundary Fill's cells, in its first tool's frame, go where that tool's feature goes.
    for f in &mut doc.features {
        let st = s.model.state_before(f.id);
        let first = solidcraft_doc::fill_tools(&st, &f.kind).first().and_then(|t| st.body(t)).map(|b| b.feature);
        if let FeatureKind::BoundaryFill { cells, cell_sides, .. } = &mut f.kind
            && let Some(tool) = first
            && let Some(made) = moved.iter().find(|m| m.id == tool)
        {
            let delta = mat_mul(&to_dest, &s.doc.component_transform(made.component));
            for cell in cells {
                cell.0 = solidcraft_doc::apply_point(&delta, cell.0);
            }
            for side in cell_sides {
                side.at.0 = solidcraft_doc::apply_point(&delta, side.at.0);
                for way in &mut side.toward {
                    way.0 = solidcraft_doc::apply_vector(&delta, way.0);
                }
            }
        }
    }
    pin_split_mirrors(s, doc, &moved_bodies, dest);
    // What is on a face carries the placement of the body it sits on and of the component it was
    // authored in: those that moved are rewritten, nothing else changes. `authored` is the
    // component a feature that moves leaves.
    let carry_face = |plane: &mut PlaneRef, authored: Option<u64>| -> Result<()> {
        let Some(anchor) = anchor_mut(plane) else { return Ok(()) };
        let moved = |from: u64| mat_mul(&to_dest, &s.doc.component_transform(from));
        let placed = |path: &[u64], from: u64| carried_path(&s.doc, path, from, dest).unwrap_or_else(|| dest_path.clone());
        let source = moved_bodies.contains(&anchor.target.body).then_some(anchor.component);
        anchor.reframe_placement(&authored.map_or(solidcraft_doc::IDENTITY, moved), &source.map_or(solidcraft_doc::IDENTITY, moved))?;
        if let Some(from) = authored {
            anchor.author_path = placed(&anchor.author_path, from);
        }
        if let Some(from) = source {
            anchor.path = placed(&anchor.path, from);
            anchor.component = dest;
        }
        Ok(())
    };
    // A copied body picked at a placement of the component it leaves is picked at the target's
    // placement in the same frame now: the part of the path down to the component that holds
    // both stays (which copy of a subassembly placed twice), the part below it is the target's.
    // Gives the (body, old placement, new placement) triples it changed.
    let carry_picked_placements = |bodies: &[solidcraft_doc::BodyName], placements: &mut [Vec<u64>]| {
        let mut carried = Vec::new();
        for (body, path) in bodies.iter().zip(placements.iter_mut()) {
            let Some(from) = origins.get(body.as_ref()).filter(|origin| moving.contains(*origin)).and_then(|origin| s.doc.feature(*origin)) else {
                continue;
            };
            if let Some(new_path) = carried_path(&s.doc, path, from.component, dest) {
                carried.push((body.as_ref().to_string(), std::mem::replace(path, new_path.clone()), new_path));
            }
        }
        carried
    };
    for f in &mut doc.features {
        let authored_here = moving.contains(&f.id);
        let authored = s.doc.feature(f.id).filter(|_| authored_here).map(|old| old.component);
        for plane in planes_on_faces(&mut f.kind) {
            carry_face(plane, authored)?;
        }
        let rewrite = |body: &str, path: &mut Vec<u64>, author_path: &mut Vec<u64>| {
            if moved_bodies.contains(body) {
                *path = dest_path.clone();
            }
            if authored_here {
                *author_path = dest_path.clone();
            }
        };
        match &mut f.kind {
            FeatureKind::Sketch { plane, sketch } => {
                let delta = |id| {
                    s.doc
                        .feature(id)
                        .filter(|_| moving.contains(&id))
                        .map(|old| mat_mul(&to_dest, &s.doc.component_transform(old.component)))
                        .unwrap_or(solidcraft_doc::IDENTITY)
                };
                let author_delta = delta(f.id);
                if authored_here && dest == 0 {
                    // In the root the links read their sources live, so they follow the joints.
                    if let Some(placement) = external_plane_placement(plane, |id| moving.contains(&id)) {
                        *placement = None;
                    }
                    solidcraft_doc::project::release_link_sketch_placements(sketch, &author_delta, |link| match &link.source {
                        LinkSource::SketchCurve { sketch, .. } | LinkSource::SketchPoint { sketch, .. } => moving.contains(sketch),
                        LinkSource::Body { body }
                        | LinkSource::Face { body, .. }
                        | LinkSource::Edge { body, .. }
                        | LinkSource::Vertex { body, .. } => moved_bodies.contains(body),
                        _ => false,
                    });
                } else {
                    solidcraft_doc::project::reframe_link_sketch_placements(sketch, &author_delta, delta)?;
                }
                solidcraft_doc::reframe_plane_placements(plane, &author_delta, delta)?;
            }
            // A body pattern or mirror copies each body where the placement it was picked at
            // shows it. A moved body is shown by the target component's placement now (the move
            // keeps it in place in the world), so the copies stay the same (#33878). A body picked
            // through the second placement of a subassembly that holds both components follows
            // to the target in that same placement. A path that does not lead to the component
            // the body leaves is left as it was, and evaluation refuses the move if it no longer
            // shows the body. A pattern's excluded copies name their body by the same placement,
            // so they follow it.
            FeatureKind::Pattern { bodies, placements, pattern, .. } => {
                let carried = carry_picked_placements(bodies, placements);
                let (solidcraft_doc::PatternKind::Rectangular { skip_members, .. }
                | solidcraft_doc::PatternKind::Circular { skip_members, .. }
                | solidcraft_doc::PatternKind::Path { skip_members, .. }) = pattern;
                for member in skip_members {
                    if let solidcraft_doc::PatternMemberKey::Stable(solidcraft_doc::PatternMemberIdentity::Body { body, path }) = &mut member.2
                        && let Some((_, _, new_path)) = carried.iter().find(|(b, old, _)| b == body.as_ref() && old == path)
                    {
                        *path = new_path.clone();
                    }
                }
            }
            FeatureKind::Mirror { bodies, placements, .. } => {
                carry_picked_placements(bodies, placements);
            }
            FeatureKind::Emboss { face: Some(face), .. } => {
                let body = face.body.as_ref().to_string();
                rewrite(&body, &mut face.path, &mut face.author_path);
            }
            FeatureKind::Split { body, keep_name_at, plane_trim, .. } if authored_here || moved_bodies.contains(body.as_ref()) => {
                // Both points are in the target body's frame, even when the split lives elsewhere.
                if let Some(FeatureKind::Split { keep_name_at: saved_name, plane_trim: saved_trim, .. }) = s.doc.feature(f.id).map(|old| &old.kind) {
                    let trim_point = plane_trim.as_mut().and_then(|trim| trim.keep_piece.as_mut()).and_then(|piece| piece.at.as_mut());
                    let saved_trim_point = saved_trim.as_ref().and_then(|trim| trim.keep_piece.as_ref()).and_then(|piece| piece.at.as_ref());
                    let delta = if moved_bodies.contains(body.as_ref()) {
                        s.model.state_before(f.id).body(body.as_ref()).map(|target| {
                            let owner = s.doc.model_body_component(target);
                            mat_mul(&to_dest, &s.doc.component_transform(owner))
                        })
                    } else {
                        None
                    };
                    for (point, saved) in [keep_name_at.as_mut().zip(saved_name.as_ref()), trim_point.zip(saved_trim_point)].into_iter().flatten() {
                        point.0 = delta.as_ref().map_or(saved.0, |delta| solidcraft_doc::apply_point(delta, saved.0));
                    }
                }
            }
            _ => {}
        }
    }
    // A picture on a face, and the plane a part is mirrored across, are no features and stay in their
    // component, on the same face.
    for plane in doc.canvases.iter_mut().map(|c| &mut c.plane).chain(doc.assembly.mirrors.iter_mut().map(|m| &mut m.plane)) {
        carry_face(plane, None)?;
    }
    // A kept measurement of a body whose maker moves goes with it (#39287): the point picked, which
    // is where the maker put it, and the component and placement it was picked in.
    let placed_name = |path: &[u64]| {
        let last = path.last().and_then(|id| s.doc.occurrences.iter().find(|o| o.id == *id));
        last.map(|o| o.name.clone()).unwrap_or_default()
    };
    for item in doc.measurements.iter_mut().flat_map(|m| m.items.iter_mut()) {
        let Some(maker) = moved.iter().find(|f| f.id == item.maker) else { continue };
        let delta = mat_mul(&to_dest, &s.doc.component_transform(maker.component));
        if let Some(at) = item.at.as_mut().filter(|_| !is_identity(&delta)) {
            *at = solidcraft_doc::apply_point(&delta, (*at).into()).into();
        }
        if item.component == maker.component
            && let Some(path) = carried_path(&s.doc, &item.path, maker.component, dest)
        {
            item.placed = placed_name(&path);
            (item.component, item.path) = (dest, path);
        }
    }
    let sketches: Vec<_> = doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| f.id).collect();
    for sketch in sketches {
        solidcraft_doc::project::capture_missing_sketch_references(doc, sketch, None)?;
    }
    scratch.refresh();
    keep_axes_with_profiles(&mut scratch, &turned);
    // Any feature that gains an error, moved or left behind, stops the move.
    let broken = scratch
        .doc
        .features
        .iter()
        .filter(|f| !before_errors.get(&f.id).copied().unwrap_or(false))
        .find_map(|f| scratch.model.result(f.id).and_then(|r| r.error.clone()).map(|e| (f.name.clone(), e)));
    if let Some((name, error)) = broken {
        return Err(bad(cmd, format!("moving would break {name}: {error}")));
    }
    if let Some(name) = displaced_body(s, &scratch, &before_errors) {
        return Err(bad(cmd, shift_refusal(s, &name, &moving)));
    }
    if let Some(name) = displaced_plane(s, &scratch, &before_errors) {
        return Err(bad(cmd, format!("moving would shift the plane {name}")));
    }
    keep_pictures(s, &mut scratch);
    s.accept_computed(scratch)?;
    let names: Vec<&str> = moved.iter().map(|f| f.name.as_str()).collect();
    Ok(json!({"moved": names, "component": dest, "bodies": moved_bodies}))
}

/// The planes of a feature that can be on a face of a body, or measured from one: those of
/// [`attached_planes`] and the mirror planes of a surface's edges.
fn planes_on_faces(kind: &mut FeatureKind) -> Vec<&mut PlaneRef> {
    let sides: Vec<_> = match kind {
        FeatureKind::Patch { continuity, .. } => continuity.edges.iter_mut().filter_map(|edge| edge.mirror.as_mut()).collect(),
        FeatureKind::SurfaceNetwork { u, v, .. } => u.iter_mut().chain(v).filter_map(|curve| curve.mirror.as_mut()).collect(),
        FeatureKind::SurfaceMatch { mirror, .. } => mirror.iter_mut().collect(),
        _ => return attached_planes(kind),
    };
    sides.into_iter().filter_map(|side| side.plane.as_mut()).collect()
}

/// The frame `body`'s geometry is in, in the world: its component's, then its offset.
fn body_frame(doc: &Document, body: &ModelBody) -> Mat {
    let frame = doc.component_transform(doc.model_body_component(body));
    doc.model_body_offset(body).map_or(frame, |offset| mat_mul(&frame, offset))
}

/// Whether two frames place geometry alike.
fn same_frame(a: &Mat, b: &Mat) -> bool {
    a == b || mat_inverse(a).is_some_and(|inverse| is_identity(&mat_mul(&inverse, b)))
}

/// A mirror of bodies that saved no placements mirrors each body's own geometry, as if the body
/// were in the mirror's frame. When the move to `dest` puts the two in different frames, the
/// mirror in `doc` (the moved design) names the placement that shows each body, so each body is
/// still mirrored where it is (#37336). A body that was in another frame than its mirror before
/// the move leaves the mirror as it is.
fn pin_split_mirrors(s: &Session, doc: &mut Document, moved_bodies: &BTreeSet<String>, dest: u64) {
    let mut pinned = Vec::new();
    for f in &doc.features {
        let FeatureKind::Mirror { bodies, placements, .. } = &f.kind else { continue };
        let Some(old) = s.doc.feature(f.id).filter(|_| !bodies.is_empty() && placements.is_empty()) else { continue };
        let (before, after) = (s.doc.component_transform(old.component), doc.component_transform(f.component));
        let st = s.model.state_before(f.id);
        let mut split = false;
        let paths: Option<Vec<Vec<u64>>> = bodies
            .iter()
            .map(|name| {
                let body = st.body(name.as_ref()).filter(|b| same_frame(&before, &body_frame(&s.doc, b)))?;
                let (owner, frame) = if moved_bodies.contains(name.as_ref()) {
                    (dest, doc.component_transform(dest))
                } else {
                    (s.doc.model_body_component(body), body_frame(&s.doc, body))
                };
                split |= !same_frame(&after, &frame);
                Some(doc.first_placed_path(owner))
            })
            .collect();
        if let Some(paths) = paths.filter(|_| split) {
            pinned.push((f.id, paths));
        }
    }
    for (id, paths) in pinned {
        if let Some(FeatureKind::Mirror { placements, .. }) = doc.feature_mut(id).map(|f| &mut f.kind) {
            *placements = paths;
        }
    }
}

/// The first body that `after` shows elsewhere in the world than `before`, in another shape, another
/// number of times (its component is placed more or less often), or not at all. A body of a feature that already had an error (`errors`) is not compared, nor is one
/// the kernel cannot measure.
fn displaced_body(before: &Session, after: &Session, errors: &BTreeMap<u64, bool>) -> Option<String> {
    let (old, new) = (before.model.state(), after.model.state());
    let compared: Vec<&ModelBody> = old.bodies.iter().filter(|b| !errors.get(&b.feature).copied().unwrap_or(false)).collect();
    // How many placements show each component, and the frame of the first of them.
    let shown = |doc: &Document| {
        let mut shown: BTreeMap<u64, (usize, Mat)> = BTreeMap::new();
        for (component, _, frame) in doc.placements_as_designed() {
            shown.entry(component).or_insert((0, frame)).0 += 1;
        }
        shown
    };
    let (old_shown, new_shown) = (shown(&before.doc), shown(&after.doc));
    let place = |doc: &Document, shown: &BTreeMap<u64, (usize, Mat)>, body: &ModelBody| {
        let (times, frame) = shown.get(&doc.model_body_component(body)).copied()?;
        Some((times, doc.model_body_offset(body).map_or(frame, |offset| mat_mul(&frame, offset))))
    };
    let stays = |a: &&ModelBody| {
        new.body(&a.name).is_some_and(|b| match (place(&before.doc, &old_shown, a), place(&after.doc, &new_shown, b)) {
            (Some((was, from)), Some((is, to))) => was == is && super::super::component_link::same_shape(a, &from, b, &to).unwrap_or(true),
            // A body that no placement showed before the move has no place in the world to keep.
            (was, _) => was.is_none(),
        })
    };
    let kept = solidcraft_kernel::map_on_threads(&compared, 16, stays);
    compared.iter().zip(kept).find(|(_, kept)| *kept == Some(false)).map(|(b, _)| b.name.clone())
}

/// The first construction plane on a face that `after` has elsewhere in the world than `before`, its
/// origin and axes included: what is drawn on it would shift with it. A plane that already had an
/// error (`errors`) is not compared.
fn displaced_plane(before: &Session, after: &Session, errors: &BTreeMap<u64, bool>) -> Option<String> {
    let place = |s: &Session, id: u64| -> Option<Mat> {
        let frame = s.doc.component_transform(s.doc.feature(id)?.component);
        let state = s.model.state();
        let ConstructGeom::Plane(plane) = state.construct.iter().find(|c| c.feature == id)?.geom.placed(&frame) else { return None };
        let row = |v: Vec3, w: f64| [v.x, v.y, v.z, w];
        // The normal follows from the two directions.
        Some([row(plane.x, 0.0), row(plane.y, 0.0), [0.0; 4], row(plane.origin, 1.0)])
    };
    let on_face = |f: &&Feature| matches!(&f.kind, FeatureKind::ConstructionPlane { plane } if anchor(plane).is_some());
    let mut compared = before.doc.features.iter().filter(on_face).filter(|f| !errors.get(&f.id).copied().unwrap_or(false));
    let shifted = |f: &&Feature| place(before, f.id).zip(place(after, f.id)).is_some_and(|(was, is)| !same_place(&was, &is));
    compared.find(shifted).map(|f| f.name.clone())
}

/// Keeps each picture whose face `after` has in another component where `before` has it. Its place is
/// measured from the face's own frame, which on some faces starts where the component's origin falls
/// on them, so that frame lies elsewhere on the face now. A picture whose face was or is not found
/// stays as it is.
fn keep_pictures(before: &Session, after: &mut Session) {
    let (was, now) = (before.model.state(), after.model.state());
    let places: Vec<_> = before
        .doc
        .canvases
        .iter()
        .zip(&after.doc.canvases)
        .map(|(old, new)| {
            let (old_anchor, new_anchor) = (anchor(&old.plane)?, anchor(&new.plane)?);
            if old_anchor == new_anchor {
                return None;
            }
            let place = before.doc.resolve_face_anchor(old_anchor, old.component, &was).ok()?;
            let start = FaceAnchor { coordinates: [0.0, 0.0], x_axis: [1.0, 0.0], ..new_anchor.clone() };
            let frame = after.doc.resolve_face_anchor(&start, new.component, &now).ok()?;
            let (at, along) = (frame.to_local(place.origin), frame.dir_to_local(place.x));
            Some(([at.x, at.y], [along.x, along.y]))
        })
        .collect();
    if places.iter().all(Option::is_none) {
        return;
    }
    for (canvas, place) in after.doc_mut().canvases.iter_mut().zip(places) {
        if let (Some(anchor), Some((coordinates, x_axis))) = (anchor_mut(&mut canvas.plane), place) {
            (anchor.coordinates, anchor.x_axis) = (coordinates, x_axis);
        }
    }
}

/// Why the move of `moving` is refused when it would shift body `name`, with what to move too: the
/// pattern or mirror that makes the body, or what it copies when it is moving itself.
fn shift_refusal(s: &Session, name: &str, moving: &BTreeSet<u64>) -> String {
    let maker = s.model.state().body(name).and_then(|b| s.doc.feature(b.feature));
    let Some(maker) = maker else { return format!("moving would shift the body {name}") };
    let split: Vec<&str> = match &maker.kind {
        _ if !moving.contains(&maker.id) => vec![maker.name.as_str()],
        FeatureKind::Pattern { features, .. } | FeatureKind::Mirror { features, .. } => {
            features.iter().filter(|id| !moving.contains(&id.0)).filter_map(|id| s.doc.feature(id.0)).map(|f| f.name.as_str()).collect()
        }
        _ => Vec::new(),
    };
    let why = format!("moving would shift the body {name}, which {} makes", maker.name);
    if split.is_empty() { why } else { format!("{why}: move {} too", split.join(", ")) }
}

/// How many placements show `component` inside `ancestor` (`1` for the ancestor itself). `None`
/// when one of them does not go through `ancestor` (the world shows the component elsewhere too)
/// or the assembly is too deep or too large to walk.
fn placements_inside(doc: &solidcraft_doc::Document, component: u64, ancestor: u64) -> Option<usize> {
    let (mut count, mut visited) = (0, 0);
    let mut pending = vec![(component, 0)];
    while let Some((c, depth)) = pending.pop() {
        if c == ancestor {
            count += 1;
            continue;
        }
        if c == 0 || depth > solidcraft_doc::MAX_PLACEMENT_DEPTH {
            return None;
        }
        for o in doc.occurrences.iter().filter(|o| o.component == c) {
            visited += 1;
            if visited > solidcraft_doc::MAX_PLACEMENTS {
                return None;
            }
            pending.push((o.parent, depth + 1));
        }
    }
    Some(count)
}

/// A placement `path` (from the root) of `from`, moved to `dest`: the part of it down to the
/// component that holds both is kept, the part below it becomes `dest`'s. `None` when `path`
/// does not place `from` that way. Both are placed once inside that component (the move checks
/// it first), so each has one path below it.
fn carried_path(doc: &solidcraft_doc::Document, path: &[u64], from: u64, dest: u64) -> Option<Vec<u64>> {
    let shared = doc.common_ancestor(from, dest);
    let base = doc.first_path(shared);
    let (from_path, dest_path) = (doc.first_path(from), doc.first_path(dest));
    let from_below = from_path.strip_prefix(base.as_slice())?;
    let dest_below = dest_path.strip_prefix(base.as_slice())?;
    let above = path.strip_suffix(from_below)?;
    if doc.stored_path_placement(above)?.0 != shared || doc.stored_path_placement(path)?.0 != from {
        return None;
    }
    Some([above, dest_below].concat())
}

impl Session {
    /// The feature each body depends on first, by body name: the earliest feature whose own result
    /// holds a body of that name (a converted mesh keeps its import), else the creator the body
    /// carries (the pieces of a split). Moving that feature moves the body.
    pub fn body_origins(&self) -> BTreeMap<String, u64> {
        let mut origins = BTreeMap::new();
        for f in &self.doc.features {
            if let Some(r) = self.model.result(f.id) {
                for b in r.state.bodies.iter().filter(|b| b.feature == f.id) {
                    origins.entry(b.name.clone()).or_insert(f.id);
                }
            }
        }
        for b in &self.model.state().bodies {
            origins.entry(b.name.clone()).or_insert(b.feature);
        }
        origins
    }
}
