//! Save the names of the bodies a cut that keeps the material it removes makes (#29393) in the
//! feature's own `kept_names`, apart from the `body_names` of the pieces the cut splits a body
//! into, so turning Keep Removed Material on or off never moves a piece's name to another body.
//! The names asked for them are saved apart too, in `requested_kept_names`, as
//! `requested_body_names` keeps them for `body_names`: a configuration that suppresses the feature
//! holding such a name gives it back. The kept bodies' `kept_removed` mark in a saved model says
//! which list names them. 0.60.1 stored both kinds of name in `body_names`, in the order the cut
//! makes its bodies: such a design is rewritten as it opens, each name to the list of the body it
//! names, so every body keeps its name. The cut is built for that even when it is suppressed or
//! rolled back, and one that cannot be built is read as a cut through one body, the first name the
//! kept body's. Older designs never keep removed material and are unchanged. The last release
//! warns about the newer format number, names the kept bodies from `body_names` as it did, so a
//! kept body and a piece can swap names there, and keeps the fields it cannot read.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    // A cut that keeps what it removes, with names stored in the old shared list only.
    fn shared(f: &Value) -> bool {
        f.get("keep_removed").and_then(Value::as_bool) == Some(true)
            && f.get("body_names").and_then(Value::as_array).is_some_and(|names| !names.is_empty())
            && f.get("kept_names").is_none()
    }
    let Some(features) = v.get("features").and_then(Value::as_array) else {
        return Ok(());
    };
    let shared_at: Vec<usize> = features.iter().enumerate().filter(|(_, f)| shared(f)).map(|(i, _)| i).collect();
    if shared_at.is_empty() {
        return Ok(());
    }
    // Deserialize directly: calling the public reader here would reenter upgrades.
    let Ok(mut doc) = serde_json::from_value::<crate::Document>(v.clone()) else {
        return Ok(());
    };
    let mut model = crate::Model::new();
    for index in shared_at {
        let Some(feature) = doc.features.get(index) else {
            continue;
        };
        let id = feature.id;
        // Which of the feature's bodies are kept material, in the order the cut makes them: the
        // order 0.60.1 read the names in. Names play no part in that, so the cut is built without
        // them, and built even when it is suppressed or past the timeline marker, so its names
        // are right when it comes back.
        let mut trial = doc.clone();
        trial.marker = None;
        if let Some(f) = trial.features.get_mut(index) {
            f.suppressed = false;
            f.body_names.clear();
            f.requested_body_names.clear();
        }
        model.evaluate(&trial);
        let mut kept: Vec<bool> = model
            .result(id)
            .filter(|r| r.error.is_none() && !r.skipped)
            .map(|r| r.state.bodies.iter().filter(|b| b.feature == id).map(|b| b.kept_removed).collect())
            .unwrap_or_default();
        // A cut that builds no kept body here (it fails, or its targets are gone) still made one
        // when 0.60.1 saved its names, so it is read as a cut through one body: the first name is
        // the kept body's, the rest are the pieces'.
        if !kept.contains(&true) {
            kept = vec![true];
        }
        // Each name to the list of the body it named, in order; names past the bodies stay with
        // the pieces.
        let split = |names: &[String]| {
            let (mut kept_names, mut piece_names) = (Vec::new(), Vec::new());
            for (i, name) in names.iter().enumerate() {
                if kept.get(i).copied().unwrap_or(false) {
                    kept_names.push(name.clone());
                } else {
                    piece_names.push(name.clone());
                }
            }
            (kept_names, piece_names)
        };
        let Some(f) = doc.features.get_mut(index) else {
            continue;
        };
        let (kept_names, body_names) = split(&f.body_names);
        let (requested_kept, requested) = split(&f.requested_body_names);
        let (requested_kept, requested) = (crate::Feature::requests(&requested_kept), crate::Feature::requests(&requested));
        f.kept_names.clone_from(&kept_names);
        f.body_names.clone_from(&body_names);
        f.requested_kept_names.clone_from(&requested_kept);
        f.requested_body_names.clone_from(&requested);
        let Some(saved) = v.get_mut("features").and_then(Value::as_array_mut).and_then(|a| a.get_mut(index)).and_then(Value::as_object_mut) else {
            continue;
        };
        for (key, names) in
            [("kept_names", kept_names), ("body_names", body_names), ("requested_kept_names", requested_kept), ("requested_body_names", requested)]
        {
            if names.is_empty() {
                saved.remove(key);
            } else {
                saved.insert(key.into(), Value::from(names));
            }
        }
    }
    Ok(())
}
