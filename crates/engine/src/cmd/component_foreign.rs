//! Pasting what was copied in another design (`Session::foreign_copy`). Bodies come as an
//! imported body each, without their history (that stays with the design they were made in), at
//! the same world coordinates as in their design, in one Import base feature in the target
//! component. Components come as a Paste New does: an independent copy of each with what it
//! holds, its history, appearances, joints and motion, where it is in the world, or with
//! `placement: "origin"` at the target component's origin (#17621). Bodies and components that
//! were cut together both come, where they were in the world (#46195).

use super::*;

pub(super) fn paste_from_design(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.paste_from_design";
    let copy = s.foreign_copy.clone().ok_or_else(|| bad(cmd, "nothing was copied in another design"))?;
    if copy.bodies.is_empty() && copy.placed.is_empty() {
        return Err(bad(cmd, "nothing was copied in another design"));
    }
    let at_origin = match p.get("placement") {
        None | Some(Value::Null) => false,
        Some(v) => match v.as_str() {
            Some("world") => false,
            Some("origin") => true,
            _ => return Err(bad(cmd, "`placement` must be \"world\" or \"origin\"")),
        },
    };
    let to = if p.get("component").is_some() { component(s, p, "component", cmd)? } else { s.active_component };
    let given = match p.get("component_path") {
        None => None,
        Some(v) => Some(
            v.as_array()
                .filter(|a| a.len() <= 64)
                .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
                .ok_or_else(|| bad(cmd, "`component_path` must list 0..64 occurrence ids"))?,
        ),
    };
    let path = match given {
        Some(path) => path,
        None if to == s.active_component => s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(to)),
        None => placing::placement_of(s, &s.design_document(), to, None, "component_path", cmd)?.0,
    };
    // The target as the design places it, without an exploded view shown.
    let frame = s.design_document().path_transform(to, &path).ok_or_else(|| bad(cmd, "that path is not a placement of the target"))?;
    let into_target = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(cmd, "the target's frame is not invertible"))?;
    // At the origin: the first copied component's origin goes on the target's origin, the others
    // keeping where they are from it. Bodies have no origin to put there, so components that come
    // with some stay in their place beside them.
    let place = if at_origin && copy.bodies.is_empty() {
        let first = copy.placed.first().map(|(_, _, world)| *world).unwrap_or(solidcraft_doc::IDENTITY);
        solidcraft_doc::mat_inverse(&first).ok_or_else(|| bad(cmd, "the copied component's frame is not invertible"))?
    } else {
        into_target
    };
    let mut reply = json!({"component": to});
    let mut made: Vec<crate::Sel> = Vec::new();
    let mut computed: Option<Session> = None;
    if !copy.bodies.is_empty() {
        let (next, names, feature) = with_bodies(s, &copy, to, into_target)?;
        made.extend(names.iter().map(|name| crate::Sel::Body { name: name.clone() }));
        reply["bodies"] = json!(names);
        reply["feature"] = json!(feature);
        computed = Some(next);
    }
    if !copy.placed.is_empty() {
        let (next, paths, notices) = with_components(computed.as_ref().unwrap_or(s), &copy, to, &path, place, p)?;
        made.extend(paths.iter().map(|path| crate::Sel::Occurrence { path: path.clone() }));
        reply["paths"] = json!(paths);
        // What could not come across is said, not dropped.
        if !notices.is_empty() {
            reply["notices"] = json!(notices);
        }
        computed = Some(next);
    }
    let Some(mut scratch) = computed else { return Err(bad(cmd, "nothing was copied in another design")) };
    scratch.selection = made;
    s.accept_computed(scratch)?;
    Ok(reply)
}

/// `s` with the bodies copied in another design in `to`, as one Import feature; the names they got
/// and the feature's.
fn with_bodies(s: &Session, copy: &crate::ForeignCopy, to: u64, into_target: solidcraft_doc::Mat) -> Result<(Session, Vec<String>, String)> {
    let cmd = "component.paste_from_design";
    // Each body at its world coordinates in its design, in the target's frame, named as in its
    // component (a body seen in another placement without that placement) where that name is
    // free here, else numbered.
    let state = s.model.state();
    // With the history rolled back, the names bodies get after the marker are taken too, and so are
    // those of bodies that are gone but keep their material.
    let later = crate::cmd::clipboard::taken_body_names(s);
    let mut names: Vec<String> = Vec::new();
    let mut shapes = Vec::new();
    for (i, seen) in copy.bodies.iter().enumerate() {
        let body = copy.world.body(seen).ok_or_else(|| bad(cmd, format!("no body `{seen}` in {}", copy.design)))?;
        let name = copy.names.get(i).unwrap_or(seen);
        let taken = |n: &str| state.body(n).is_some() || later.contains(n) || names.iter().any(|x| x == n);
        let new = if taken(name) { solidcraft_doc::copy_name(name, taken) } else { name.clone() };
        let base = body.exchange_body()?;
        shapes.push(solidcraft_kernel::transform_matrix(&base, into_target)?);
        names.push(new);
    }
    drop(state);
    let list: Vec<solidcraft_kernel::ExportBody> =
        names.iter().zip(&shapes).map(|(name, body)| solidcraft_kernel::ExportBody { name: name.clone(), body, color: body.color() }).collect();
    let header = solidcraft_kernel::StepHeader { organization: "SolidCraft".into(), ..Default::default() };
    let step = solidcraft_kernel::step_export_bodies(&list, &header)?;
    let read = solidcraft_kernel::step_import_shared(&step)?;
    let in_file: Vec<String> = read.bodies.iter().map(|b| b.name.clone()).collect();
    let mut scratch = s.scratch();
    let kind = FeatureKind::Import {
        file: format!("{} (pasted)", copy.design),
        step: step.into(),
        components: Vec::new(),
        skip: Vec::new(),
        records: None,
        body_index: None,
    };
    // Named as any import is ("Import1"); the design they came from stays on it as its file.
    let id = scratch.doc_mut().add_feature(kind, None)?;
    let feature = scratch.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    if let Some(f) = scratch.doc_mut().feature_mut(id) {
        f.component = to;
        f.body_names = in_file;
    }
    scratch.refresh();
    if let Some(error) = scratch.model.result(id).and_then(|r| r.error.as_ref()) {
        return Err(bad(cmd, format!("the pasted bodies didn't import: {error}")));
    }
    // Each body is made of and looks like what it was in its design: its material (one that design
    // defines comes along), the mass it is given, and its look, its own or else its component's.
    let mut assigned = Vec::new();
    for (i, seen) in copy.bodies.iter().enumerate() {
        let (Some(old), Some(new)) = (copy.names.get(i), names.get(i)) else { continue };
        if let Some(style) = copy.doc.body_visual_styles.get(old) {
            scratch.doc_mut().body_visual_styles.insert(new.clone(), *style);
        }
        if let Some(material) = copy.doc.resolved_body_material(old) {
            scratch.doc_mut().materials.insert(new.clone(), material.to_string());
            assigned.push((new.clone(), material.to_string()));
        }
        if let Some(mass) = copy.doc.body_mass(old) {
            scratch.doc_mut().body_masses.insert(new.clone(), mass);
        }
        let component = copy.world.body(seen).map(|body| copy.doc.model_body_component(body)).filter(|c| *c != 0);
        let look = copy.doc.appearances.bodies.get(old).or_else(|| component.and_then(|c| copy.doc.appearances.components.get(&c)));
        if let Some(look) = look {
            scratch.doc_mut().appearances.bodies.insert(new.clone(), look.clone());
        }
    }
    crate::cmd::component_clone::bring_materials(&mut scratch, &copy.doc, &assigned, &[])?;
    // `copied_body_properties` kept the built-in ones the copied bodies are made of, and no other.
    crate::cmd::component_clone::bring_built_in_contacts(&mut scratch, &copy.doc, &copy.names);
    Ok((scratch, names, feature))
}

/// `s` with independent copies of the components copied in another design, each with what it
/// holds, in `to` (placed by `path`; `into_target` takes their world placements in the copied
/// design to placements in `to`); the copies' paths, and what could not come across.
fn with_components(
    s: &Session,
    copy: &crate::ForeignCopy,
    to: u64,
    path: &[u64],
    into_target: solidcraft_doc::Mat,
    p: &Value,
) -> Result<(Session, Vec<Vec<u64>>, Vec<String>)> {
    let origin = crate::cmd::component_clone::Source::copied(copy);
    let mut computed: Option<Session> = None;
    let mut made = Vec::new();
    let mut notices: Vec<String> = Vec::new();
    for (component, occurrence, world) in &copy.placed {
        let source_occurrence = copy.doc.occurrences.iter().find(|o| o.id == *occurrence).cloned();
        let transform = solidcraft_doc::mat_mul(&into_target, world);
        if !super::valid_position(&transform) {
            return Err(bad("component.paste_from_design", "copy transform exceeds supported numeric range"));
        }
        let target = computed.as_ref().unwrap_or(s);
        let (next, out) = crate::cmd::component_clone::build(target, &origin, *component, source_occurrence, transform, to, Some(path.to_vec()), p)?;
        notices.extend(out.get("notices").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
        if let Some(id) = out.get("occurrence").and_then(Value::as_u64) {
            made.push(path.iter().copied().chain([id]).collect::<Vec<u64>>());
        }
        computed = Some(next);
    }
    let scratch = computed.ok_or_else(|| bad("component.paste_from_design", "the copied components are gone"))?;
    Ok((scratch, made, notices))
}
