//! Faces of a solid as what Thicken thickens (#15322): the faces are copied as a surface that
//! follows them (Offset Surface at 0), and that sheet is thickened. A design saves the two
//! features it would have if somebody had made the sheet first.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::FeatureKind;

use crate::params::{bad, vec3};
use crate::{Result, Session};

/// Most faces one Thicken takes, as Offset Surface's.
pub(crate) const MAX_FACES: usize = 10_000;

/// The faces `given` lists, each a point on it with the body it is on when named. The error is the
/// message.
pub(crate) fn face_picks(given: &Value) -> std::result::Result<Vec<(Vec3, Option<String>)>, String> {
    let read = |item: &Value| {
        let (at, body) = match item.as_object() {
            Some(o) if o.contains_key("face") => {
                if o.keys().any(|k| !matches!(k.as_str(), "face" | "body")) {
                    return None;
                }
                (o.get("face").and_then(vec3)?, o.get("body"))
            }
            _ => (vec3(item)?, None),
        };
        let body = match body {
            None | Some(Value::Null) => None,
            Some(body) => Some(body.as_str()?.to_string()),
        };
        at.is_finite().then_some((at, body))
    };
    given
        .as_array()
        .filter(|a| (1..=MAX_FACES).contains(&a.len()))
        .and_then(|faces| faces.iter().map(read).collect())
        .ok_or_else(|| format!("`faces` must list 1 to {MAX_FACES} points [x, y, z] on faces, or {{face: [x, y, z], body}}"))
}

/// The sheets that stand for the picked `faces`, by name: one for each body with faces among them,
/// so faces that meet are thickened as one wall. They are hidden, since they lie on the faces.
///
/// `kept` are the sheets given beside them. A Thicken that is edited adds the faces to the sheet it
/// already has of the same body, or a corner between an old face and a new one would stay open.
pub(super) fn sheets(s: &mut Session, p: &Value, kept: &[String], cmd: &str) -> Result<Vec<String>> {
    let Some(given) = p.get("faces").filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let faces = face_picks(given).map_err(|why| bad(cmd, why))?;
    let shown = s.world_state()?;
    let mut groups: Vec<(String, Vec<Vec3>)> = Vec::new();
    for (at, body) in faces {
        let hit = super::face::face_at_state(&shown, at, body.as_deref()).map_err(|names| {
            let names = super::features::and_list(&names, super::features::NAMED_BODIES);
            bad(cmd, format!("[{}, {}, {}] lies on faces of several bodies, {names}: name the one with {{face, body}}", at.x, at.y, at.z))
        })?;
        let Some(hit) = hit.filter(|hit| hit.distance <= hit.tolerance()) else {
            let of = body.map(|b| format!(" of `{b}`")).unwrap_or_default();
            return Err(bad(cmd, format!("no face{of} at [{}, {}, {}]", at.x, at.y, at.z)));
        };
        if shown.body(&hit.body).is_some_and(|b| b.body.is_mesh()) {
            return Err(bad(cmd, format!("`{}` is a mesh, which has no faces to thicken: convert it to a solid first", hit.body)));
        }
        match groups.iter_mut().find(|(name, _)| *name == hit.body) {
            Some((_, points)) => points.push(at),
            None => groups.push((hit.body, vec![at])),
        }
    }
    drop(shown);
    let mut sheets = Vec::with_capacity(groups.len());
    for (body, points) in groups {
        let points: Vec<_> = points.iter().map(|q| [q.x, q.y, q.z]).collect();
        let made = super::surface::offset(s, &json!({"faces": points, "body": body, "distance": 0}))?;
        if let Some(more) = join_kept_sheet(s, kept, &made) {
            sheets.extend(more);
            continue;
        }
        let names = made.get("created_bodies").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let before = sheets.len();
        sheets.extend(names.iter().filter_map(Value::as_str).map(str::to_string));
        if sheets.len() == before {
            return Err(bad(cmd, format!("the faces of `{body}` could not be copied as a surface")));
        }
    }
    if sheets.is_empty() {
        return Ok(sheets);
    }
    let hide = crate::find_command("browser.visibility").ok_or_else(|| bad(cmd, "browser.visibility"))?;
    (hide.run)(s, &json!({"items": sheets, "visible": false}))?;
    Ok(sheets)
}

/// Moves the faces of the Offset Surface just `made` into the one of the same body among `kept`,
/// when a Thicken is being edited and that sheet serves it alone. Gives the sheets that one now has
/// beside those of `kept`, or `None` where the new sheet stays.
fn join_kept_sheet(s: &mut Session, kept: &[String], made: &Value) -> Option<Vec<String>> {
    let edited = s.redefining?;
    let made = s.doc.feature(made.get("feature").and_then(Value::as_u64)?)?.clone();
    let FeatureKind::SurfaceOffset { faces: added, .. } = &made.kind else { return None };
    let state = s.model.state();
    let old = kept.iter().filter_map(|name| s.doc.feature(state.body(name)?.feature)).find(|f| {
        // The same but for the faces: the same body, at the same distance and in the same frame.
        let mut kind = f.kind.clone();
        let FeatureKind::SurfaceOffset { faces, .. } = &mut kind else { return false };
        let named = f.face_names.len() == faces.len() && made.face_names.len() == added.len();
        let fits = named && faces.len().saturating_add(added.len()) <= MAX_FACES;
        faces.clone_from(added);
        fits && kind == made.kind
            && f.component == made.component
            && f.profile_frame == made.profile_frame
            && (f.plain_face_names, f.piece_face_names) == (made.plain_face_names, made.piece_face_names)
    })?;
    let id = old.id;
    let of_it: Vec<String> = state.bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect();
    let used = |f: &solidcraft_doc::Feature| f.kind.names_feature(id, &old.name) || f.kind.input_bodies().iter().any(|b| of_it.contains(b));
    if s.doc.features.iter().any(|f| f.id != edited && f.id != id && used(f)) {
        return None;
    }
    let doc = s.doc_mut();
    if let Some(sheet) = doc.feature_mut(id)
        && let FeatureKind::SurfaceOffset { faces, .. } = &mut sheet.kind
    {
        for (face, name) in added.iter().zip(&made.face_names) {
            if name.is_empty() || !sheet.face_names.contains(name) {
                faces.push(*face);
                sheet.face_names.push(name.clone());
            }
        }
    }
    let before_marker = doc.feature_index(made.id).zip(doc.marker).is_some_and(|(at, marker)| at < marker);
    doc.features.retain(|f| f.id != made.id);
    for group in &mut doc.timeline_groups {
        group.features.retain(|f| *f != made.id);
    }
    if before_marker {
        doc.marker = doc.marker.map(|marker| marker.saturating_sub(1));
    }
    if doc.next_id == made.id.saturating_add(1) {
        doc.next_id = made.id;
    }
    s.refresh();
    let state = s.model.state();
    Some(state.bodies.iter().filter(|b| b.feature == id && b.body.is_surface() && !kept.contains(&b.name)).map(|b| b.name.clone()).collect())
}

/// The Offset Surfaces in `doc` for which `is_new` holds, when feature `id` is a Thicken: those
/// [`sheets`] made for the faces an edit of it was given. None for another feature.
pub(super) fn sheets_made(doc: &solidcraft_doc::Document, id: u64, is_new: impl Fn(u64) -> bool) -> Vec<u64> {
    if !doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Thicken { .. })) {
        return Vec::new();
    }
    doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::SurfaceOffset { .. }) && is_new(f.id)).map(|f| f.id).collect()
}
