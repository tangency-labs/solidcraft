//! Editing every hole in a History folder at once. A folder that holds only holes (and the folders
//! inside it) opens the Hole dialog filled in from its first hole, with nothing to pick: what OK
//! changes there (size, depth, type, thread, …) goes to each hole, and the rest of each hole (its
//! place first of all) stays its own. Each hole is redefined with `timeline.redefine`, as editing
//! it on its own does.

use serde_json::{Value, json};
use solidcraft_engine::doc::ids::ObjectId;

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
    for key in ["direction", "position_exprs", "hole_body", "all_points"] {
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
        // A hole at a point keeps the point it was made at: its edit dialog finds the face there
        // in the model before the hole (History rolled back to it), which this one is not.
        if let Some(f) = app.session.doc.feature(id)
            && let solidcraft_engine::doc::FeatureKind::Hole { points: None, position, at, .. } = &f.kind
        {
            let place = match at {
                Some(exprs) => json!(exprs.iter().map(|e| e.as_str()).collect::<Vec<_>>()),
                None => json!([position.0.x, position.0.y, position.0.z]),
            };
            params.insert("position".into(), place);
            // The body under that pick can be the one touching the hole's body there, as the hole's
            // mouth is open in this model: the hole's own is named instead.
            // (A body shown away from where it was made has the place in its own frame, not in the
            // one a body named here is read in.)
            params.remove("face_body");
            let st = app.session.model.state();
            let as_made = |name: &String| {
                let frames = app.session.doc.body_frames(&st);
                frames.iter().find(|(shown, ..)| shown == name).is_none_or(|(_, _, _, m)| *m == solidcraft_engine::doc::IDENTITY)
            };
            if let Some(home) = crate::dialogs::hole_home(&app.session, f, position.0).filter(as_made) {
                params.insert("face_body".into(), json!(home));
            }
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
        out.push((cmd, redefine));
    }
    Ok(out)
}

/// The line the folder dialog shows over its fields.
pub(crate) fn note(app: &SolveApp, d: &Dialog, host: &mut impl crate::dialogs::tool_body::ToolBody) {
    if let Some((count, name)) = summary(app, d) {
        let text = tr!("hole_folder.applies_to", count = &count.to_string(), folder = &name);
        host.show([crate::tool_form::Field::content("hole_folder_scope", crate::tool_form::Content::Note(&text))]);
    }
}
