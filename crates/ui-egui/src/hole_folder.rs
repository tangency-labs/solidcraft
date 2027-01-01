//! Editing every hole in a History folder at once. A folder that holds only holes (and the folders
//! inside it) opens the Hole dialog filled in from its first hole, with nothing to pick: what OK
//! changes there (size, depth, type, thread, …) goes to each hole, and the rest of each hole (its
//! place first of all) stays its own. Each hole is redefined with `timeline.redefine`, as editing
//! it on its own does.

use serde_json::{Value, json};
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::{Feature, FeatureKind, Mat};

use crate::SolveApp;
use crate::dialogs::Dialog;

/// Where the folder dialog keeps the folder and its holes, and the parameters it opened with.
const FOLDER: &str = "hole_folder";
const OPENED: &str = "hole_folder_opened";

/// The holes of folder `id`, in History order, when it (with the folders inside it) holds holes
/// only and no joints.
pub(crate) fn holes(app: &SolveApp, id: ObjectId) -> Option<Vec<u64>> {
    let doc = &app.session.doc;
    let mut pending = vec![id];
    let mut seen = std::collections::BTreeSet::new();
    let mut ids = Vec::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let group = doc.timeline_groups.iter().find(|group| group.id == id)?;
        if !group.joints.is_empty() {
            return None;
        }
        for feature in &group.features {
            if !matches!(doc.feature(*feature)?.kind, solidcraft_engine::doc::FeatureKind::Hole { .. }) {
                return None;
            }
            ids.push(*feature);
        }
        pending.extend(doc.timeline_groups.iter().filter(|child| child.parent == Some(id)).map(|child| child.id));
    }
    ids.sort_by_key(|feature| doc.feature_index(*feature));
    (!ids.is_empty()).then_some(ids)
}

/// Whether `d` edits a folder of holes.
pub(crate) fn active(d: &Dialog) -> bool {
    d.extra.contains_key(FOLDER)
}

/// How many holes the open folder dialog edits, and the folder's name.
pub(crate) fn summary(app: &SolveApp, d: &Dialog) -> Option<(usize, String)> {
    let folder = d.extra.get(FOLDER)?;
    let id = folder.get("group").and_then(ObjectId::from_json)?;
    let count = folder.get("holes").and_then(Value::as_array).map_or(0, Vec::len);
    let name = app.session.doc.timeline_groups.iter().find(|group| group.id == id).map(|group| group.name.clone())?;
    Some((count, name))
}

/// Open the Hole dialog for every hole in folder `id`.
pub(crate) fn open(app: &mut SolveApp, id: ObjectId) -> Result<(), String> {
    let ids = holes(app, id).ok_or("the folder holds something other than holes")?;
    let first = *ids.first().ok_or("the folder holds no holes")?;
    crate::dialogs::cancel(app);
    let mut d = crate::dialogs::for_feature(app, first, None).ok_or("the hole can't be edited here")?;
    // It opens as a clearance hole only when every hole is one (#17948): a new bolt size, fit or
    // head then goes to each as the bolt it is sized for. A hole made from its numbers (or a
    // tapped one) would keep them and take the size as a record only, so a folder with any such
    // hole opens from the first hole's numbers, as Edit Hole opened every hole before.
    let all_clearance = ids.iter().all(|id| {
        matches!(
            app.session.doc.feature(*id).map(|f| &f.kind),
            Some(solidcraft_engine::doc::FeatureKind::Hole { clearance: Some(_), thread: None, .. })
        )
    });
    if !all_clearance && let crate::dialogs::Kind::Hole { opts, .. } = &mut d.kind {
        opts.clearance = false;
        opts.clearance_diameter = None;
        opts.clearance_follows = None;
        opts.head = 0;
        opts.head_filled = None;
        opts.recess_record = None;
    }
    d.editing = None;
    d.inputs.clear();
    d.active = 0;
    for key in ["direction", "position_exprs", "all_points"] {
        d.extra.remove(key);
    }
    d.extra.insert(FOLDER.into(), json!({"group": id, "holes": ids}));
    let opened = hole_params(&crate::dialogs::apply_commands(app, &d)?)?;
    d.extra.insert(OPENED.into(), opened);
    app.dialog = Some(d);
    Ok(())
}

/// The parameters of the one `solid.hole` command among `cmds`.
fn hole_params(cmds: &[(String, Value)]) -> Result<Value, String> {
    match cmds {
        [(cmd, params)] if cmd == "solid.hole" => Ok(params.clone()),
        _ => Err("the Hole dialog made no hole".into()),
    }
}

/// The folder dialog's commands: `edited` is the one hole its fields make (with no place). Each
/// hole of the folder is redefined from its own parameters with the fields that differ from those
/// the dialog opened with; none at all before the dialog has opened.
pub(crate) fn commands(app: &SolveApp, d: &Dialog, edited: Vec<(String, Value)>) -> Result<Vec<(String, Value)>, String> {
    let Some(opened) = d.extra.get(OPENED) else { return Ok(edited) };
    let edited = hole_params(&edited)?;
    let (Some(opened), Some(edited)) = (opened.as_object(), edited.as_object()) else { return Err("the hole's fields are not a map".into()) };
    // A bolt the first hole follows as a text parameter is sent written out once a screw head is
    // chosen (#36051): that is no new bolt size, and each hole keeps its own (below).
    let written_out = match &d.kind {
        crate::dialogs::Kind::Hole { opts, .. } => opts.clearance_follows.as_ref().is_some_and(|(given, size)| {
            opened.get("clearance").and_then(Value::as_str) == Some(given.as_str())
                && edited.get("clearance").and_then(Value::as_str) == Some(size.as_str())
        }),
        _ => false,
    };
    let changed: Vec<(&String, Option<&Value>)> = opened
        .keys()
        .chain(edited.keys())
        .filter(|key| opened.get(*key) != edited.get(*key) && !(written_out && key.as_str() == "clearance"))
        .map(|key| (key, edited.get(key)))
        .collect();
    let ids: Vec<u64> = d
        .extra
        .get(FOLDER)
        .and_then(|folder| folder.get("holes"))
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    for id in ids {
        let one = crate::dialogs::for_feature(app, id, None).ok_or("a hole in the folder can't be edited")?;
        let Some((cmd, mut redefine)) = crate::dialogs::apply_commands(app, &one)?.into_iter().next() else { continue };
        let Some(params) = redefine.get_mut("params").and_then(Value::as_object_mut) else { continue };
        let mut keep: Option<Vec<&str>> = None;
        // A hole at a point keeps the point it was made at: its edit dialog finds the face there
        // in the model before the hole (History rolled back to it), which this one is not.
        if let Some(f) = app.session.doc.feature(id)
            && let FeatureKind::Hole { points: None, position, position_in_component, at, to, to_ref, .. } = &f.kind
        {
            // The edit needs a place where the model shows the hole now: on the body it was picked on
            // and the face it follows, or in its component for a place in free space. The hole keeps
            // the saved one.
            let doc = &app.session.doc;
            let st = app.session.model.state();
            let on_faces = doc.hole_points_on_faces_now(&st, f);
            let written = at.as_ref().and_then(|exprs| doc.eval_point(exprs).ok());
            // One written off its face is not on it, and keeps the point it was made at there.
            let on_face = on_faces.first().copied().filter(|p| written.is_none_or(|w| w == position.0 || *p != position.0));
            let now = on_face.or(written).unwrap_or(position.0);
            let on = if *position_in_component { None } else { picked_on(app, f, now) };
            let frame = match &on {
                Some((_, frame)) => *frame,
                None if *position_in_component => crate::dialogs::feature_frame(&app.session, f.component),
                None => solidcraft_engine::doc::IDENTITY,
            };
            let shown = |p: cad_values::Vec3| {
                let p = solidcraft_engine::doc::apply_point(&frame, p);
                json!([p.x, p.y, p.z])
            };
            params.insert("position".into(), shown(now));
            let mut kept = vec!["position"];
            // A To Object point the dialog changes, or takes away, is no longer the saved one.
            if let (Some(to), None) = (to, to_ref) {
                params.insert("to".into(), shown(on_faces.get(1).copied().unwrap_or(to.0)));
                if !changed.iter().any(|(key, _)| key.as_str() == "to") {
                    kept.push("to");
                }
            }
            // Another body can be at that place, as the hole's mouth is open in this model: the one
            // it was picked on is named.
            params.remove("face_body");
            if let Some((body, _)) = on {
                // `body` comes first where both are named: it stays only for the same one.
                if params.get("body").is_some_and(|named| *named != json!(body)) {
                    params.remove("body");
                }
                params.insert("face_body".into(), json!(body));
            }
            keep = Some(kept);
        }
        for (key, value) in &changed {
            match value {
                Some(value) => {
                    params.insert((*key).clone(), (*value).clone());
                }
                None => {
                    params.remove(*key);
                }
            }
        }
        // Sizes alone are set as they are: the hole's place is not read again. Those of a hole for sheet
        // metal hardware are its hardware's, which its own command reads.
        let hardware = matches!(app.session.doc.feature(id).map(|f| &f.kind), Some(FeatureKind::Hole { hardware: Some(_), .. }));
        if keep.is_some()
            && !hardware
            && let Some(mut set) = sizes_alone(&app.session.doc, params, &changed)
        {
            // With nothing changed the hole stays as it is.
            if changed.is_empty()
                && let Some(FeatureKind::Hole { position_in_component, .. }) = app.session.doc.feature(id).map(|f| &f.kind)
            {
                set["position_in_component"] = json!(position_in_component);
            }
            out.push(("timeline.edit".into(), json!({"feature": id, "set": set})));
            continue;
        }
        // A clearance hole's screw head sits only in its own recess (#17948). A folder opened
        // from numbers (a mixed one) that changes the Hole Type takes the head off: the folder's
        // own numbers size the new recess, and the hole keeps its bolt size and fit.
        let fits = |head: &str| match params.get("type").and_then(Value::as_str) {
            None => true,
            Some("counterbore") => crate::dialogs_hole::head_hole_kind(head) == 1,
            Some("countersink") => crate::dialogs_hole::head_hole_kind(head) == 2,
            Some(_) => false,
        };
        if params.get("head").and_then(Value::as_str).is_some_and(|head| !fits(head)) {
            params.remove("head");
        }
        // A head sizes its recess for the bolt as it is now (#36051): a hole that follows a text
        // parameter takes the size it comes to, written out, as the dialog sends it for one hole.
        if params.contains_key("head")
            && let Some(bolt) = params.get("clearance").and_then(Value::as_str)
            && !solidcraft_engine::doc::hole_clearance::is_written_size(bolt)
        {
            let doc = &app.session.doc;
            let now = doc
                .hole_bolt_size(bolt, &doc.param_values().0)
                .ok()
                .and_then(|now| solidcraft_engine::doc::hole_clearance::clearance_size_name(&now));
            let now = now.ok_or_else(|| format!("`{bolt}` comes to no bolt size from M1.6 to M64, so no screw head can size the recess"))?;
            params.insert("clearance".into(), json!(now));
        }
        // A modelled thread sets its own wall and takes no allowance, as the dialog leaves it out
        // for one such hole: the folder's allowance goes to the others.
        if params.get("modeled").and_then(Value::as_bool) == Some(true) && params.contains_key("thread") {
            params.remove("allowance");
        }
        // The edit works the place out again from where it is shown. That can be another one (on a
        // second placement of the part at that spot, or on another body with a face there): the hole
        // keeps its own.
        if let Some(keep) = keep {
            redefine["keep_place"] = json!(keep);
        }
        out.push((cmd, redefine));
    }
    Ok(out)
}

/// What `timeline.edit` sets for the `changed` fields of a hole that is made with `params`, if they
/// are only its diameter, depth and the sizes of its type. `None` for any other change, and where
/// another field of the hole goes by them (a bolt, a screw head, a thread, To Object).
fn sizes_alone(
    doc: &solidcraft_engine::doc::Document,
    params: &serde_json::Map<String, Value>,
    changed: &[(&String, Option<&Value>)],
) -> Option<Value> {
    use solidcraft_engine::doc::expr::Kind;
    const TYPE: [&str; 8] = ["type", "cb_diameter", "cb_depth", "cs_diameter", "cs_angle", "tip_angle", "bridge", "head_clearance"];
    let is = |keys: &[&str]| changed.iter().any(|(key, _)| keys.contains(&key.as_str()));
    let plain = changed.iter().all(|(key, _)| ["diameter", "depth"].contains(&key.as_str()) || TYPE.contains(&key.as_str()));
    let others = ["clearance", "head", "thread"].iter().any(|key| params.contains_key(*key));
    if !plain || params.contains_key("to") || (others && changed.iter().any(|(key, _)| key.as_str() != "depth")) {
        return None;
    }
    // A bare number is in the design's unit, as the hole's own command reads it. A new parameter
    // (`Name = 5`) is that command's too.
    let text = |key: &str, kind: Kind| match params.get(key)? {
        Value::String(text) if !text.contains('=') => Some(json!(doc.with_design_unit(text, kind))),
        Value::Number(number) => Some(json!(doc.with_design_unit(&number.to_string(), kind))),
        _ => None,
    };
    // One the hole does not have is set to none.
    let optional = |key: &str, kind: Kind| if params.contains_key(key) { text(key, kind) } else { Some(Value::Null) };
    let mut set = json!({});
    if is(&["diameter"]) {
        set["diameter"] = text("diameter", Kind::Length)?;
    }
    if is(&["depth"]) {
        set["depth"] = optional("depth", Kind::Length)?;
    }
    if is(&TYPE) {
        let tip = || optional("tip_angle", Kind::Angle);
        set["hole"] = match params.get("type").and_then(Value::as_str)? {
            // An angled bottom makes a simple blind hole a drilled one, as the hole's command does.
            "simple" if params.contains_key("tip_angle") && params.contains_key("depth") => {
                json!({"type": "drilled", "tip_angle": text("tip_angle", Kind::Angle)?})
            }
            "simple" => json!({"type": "simple"}),
            "drilled" => json!({"type": "drilled", "tip_angle": text("tip_angle", Kind::Angle)?}),
            "counterbore" => json!({
                "type": "counterbore",
                "cb_diameter": text("cb_diameter", Kind::Length)?,
                "cb_depth": text("cb_depth", Kind::Length)?,
                "tip_angle": tip()?,
                "bridge": optional("bridge", Kind::Length)?,
            }),
            "countersink" => json!({
                "type": "countersink",
                "cs_diameter": text("cs_diameter", Kind::Length)?,
                "cs_angle": text("cs_angle", Kind::Angle)?,
                "tip_angle": tip()?,
                "head_clearance": optional("head_clearance", Kind::Length)?,
            }),
            _ => return None,
        };
    }
    Some(set)
}

/// The body hole `f` was picked on, whose frame its saved place `p` is in, as the model shows it, and
/// that frame: the one with the face the hole was picked on, first of the bodies it cuts, else the
/// body it cuts there.
fn picked_on(app: &SolveApp, f: &Feature, p: cad_values::Vec3) -> Option<(String, Mat)> {
    let s = &app.session;
    let st = s.model.state();
    let cut = solidcraft_engine::doc::hole_target_names(&st, f);
    let world = crate::open_meshing::session_world(s);
    let with_face = f.face_names.first().filter(|name| !name.is_empty()).and_then(|name| {
        let (own, others): (Vec<_>, Vec<_>) = world.bodies.iter().partition(|b| cut.iter().any(|name| name == b.definition_name()));
        own.into_iter().chain(others).find(|b| solidcraft_engine::doc::naming::face_names(b).contains(name)).map(|b| b.name.clone())
    });
    let body = with_face.or_else(|| crate::dialogs::hole_cut_body(s, f, p).map(|(shown, _)| shown))?;
    let frame = s
        .placed_document()
        .body_frames(&st)
        .into_iter()
        .find(|(shown, ..)| *shown == body)
        .map_or(solidcraft_engine::doc::IDENTITY, |(.., frame)| frame);
    Some((body, frame))
}

/// The line the folder dialog shows over its fields.
pub(crate) fn note(app: &SolveApp, d: &Dialog, host: &mut impl crate::dialogs::tool_body::ToolBody) {
    if let Some((count, name)) = summary(app, d) {
        let text = tr!("hole_folder.applies_to", count = &count.to_string(), folder = &name);
        host.show([crate::tool_form::Field::content("hole_folder_scope", crate::tool_form::Content::Note(&text))]);
    }
}
