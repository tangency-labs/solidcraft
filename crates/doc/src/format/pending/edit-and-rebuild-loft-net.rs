//! A Rebuild Surface or an Edit Face made by solidcore on a sheet loft saves `loft_net`: how the
//! control net it was made on lies to the net the loft has here. solidcore's net of a sheet loft runs
//! across the sections along u and along the drawn curves along v, scx's the other way round, and a
//! step's degrees, spans and moves are given along the net it was made on. `as_lofted`: the step was
//! made straight on the loft's net. `edited`: after a step without `keeps_directions`, which hands a
//! backward face back with u and v swapped (see `net-edit-keeps-directions.rs`).
//!
//! Steps run in the order of their names, and this one's has to come before `exact-piece-numbers`: that
//! one builds the design to follow the names saved in it, so an edit not yet read right fails there, and
//! the names on its body are then left waiting with marks this step can't read either.
//!
//! This step reads it from the steps between the loft and the edit, in a design last saved on
//! solidcore. It says nothing where they don't tell: the loft's body is not the one it made, another
//! feature names that body or its faces, a suppressed step may or may not have been there when the edit
//! was made, or the picked faces differ. Such a step is read as before. The last release warns about the newer format
//! number, opens the design and keeps the field it cannot read.
use crate::SavedLoftNet;
use crate::design_text::DesignText;
use serde_json::Value;

/// The two kinds of step it is saved on.
pub const TEXT_WORDS: &[&str] = &["surface_rebuild", "edit_face"];

pub fn text_step(text: &str, _applied: Option<&[String]>) -> crate::Result<Option<String>> {
    if crate::former_names::saved_on_scx(text) {
        return Ok(None);
    }
    let Some(mut design) = DesignText::read(text) else { return Ok(None) };
    let edits: Vec<(usize, Edit)> = design.features.iter().enumerate().filter_map(|(i, part)| Some((i, Edit::of(part)?))).collect();
    let mut told = Vec::new();
    for (index, edit) in &edits {
        if let Some(net) = net_of(&design, &edits, *index, edit) {
            told.push((*index, serde_json::to_value(net).map_err(|e| crate::DocError::Invalid(format!("design file: {e}")))?));
        }
    }
    for (index, net) in told {
        design.edit(index, |feature| {
            if let Value::Object(feature) = feature {
                feature.entry("loft_net").or_insert(net);
            }
        })?;
    }
    if design.changed { design.text("").map(Some) } else { Ok(None) }
}

/// What a saved Rebuild Surface or Edit Face says of itself.
struct Edit {
    body: String,
    /// The names of the faces it was made on.
    faces: Vec<String>,
    keeps_directions: bool,
    suppressed: bool,
}

impl Edit {
    fn of(part: &str) -> Option<Edit> {
        // (with an escape, a word may be spelled another way)
        if !(TEXT_WORDS.iter().any(|w| part.contains(w)) || part.contains("\\u")) {
            return None;
        }
        let feature = DesignText::value(part).ok()?;
        if !feature.get("type").and_then(Value::as_str).is_some_and(|t| TEXT_WORDS.contains(&t)) {
            return None;
        }
        let flag = |key: &str| feature.get(key).and_then(Value::as_bool).unwrap_or(false);
        let names = feature.get("face_names").and_then(Value::as_array).into_iter().flatten();
        Some(Edit {
            body: feature.get("body")?.as_str()?.to_owned(),
            faces: names.filter_map(Value::as_str).map(str::to_owned).collect(),
            keeps_directions: flag("keeps_directions"),
            suppressed: flag("suppressed"),
        })
    }
}

/// The feature whose whole face `name` is: 4 for `F4:face:0`, none for a piece or a side.
fn made_by(name: &str) -> Option<u64> {
    let (id, number) = name.strip_prefix('F')?.split_once(":face:")?;
    number.bytes().all(|b| b.is_ascii_digit()).then(|| id.parse().ok())?
}

/// The net the step `edit` at `index` was made on, where the design's steps tell.
fn net_of(design: &DesignText<'_>, edits: &[(usize, Edit)], index: usize, edit: &Edit) -> Option<SavedLoftNet> {
    let loft = made_by(edit.faces.first()?)?;
    if edit.faces.iter().any(|f| made_by(f) != Some(loft)) {
        return None;
    }
    let before = design.features.get(..index)?;
    let start = before.iter().rposition(|part| {
        part.contains("surface_loft")
            && DesignText::value(part)
                .is_ok_and(|f| f.get("type").and_then(Value::as_str) == Some("surface_loft") && f.get("id").and_then(Value::as_u64) == Some(loft))
    })?;
    let made = DesignText::value(before.get(start)?).ok()?;
    let its_own = made.get("body_names").and_then(Value::as_array).into_iter().flatten().any(|b| b.as_str() == Some(edit.body.as_str()));
    if !its_own || made.get("centerline").is_some_and(|c| !c.is_null()) {
        return None;
    }
    // Every feature between that may have touched the body names it, or a face or an edge of it.
    let (body, face) = (serde_json::to_string(&edit.body).ok()?, format!("F{loft}:"));
    let mut edited = false;
    for (at, part) in before.iter().enumerate().skip(start + 1) {
        let Some((_, step)) = edits.iter().find(|(i, _)| *i == at) else {
            if part.contains(&body) || part.contains(&face) || part.contains("\\u") {
                return None;
            }
            continue;
        };
        if step.body != edit.body || step.keeps_directions {
            continue;
        }
        // (a face the step didn't pick may have been handed back too: not known)
        if step.suppressed || edit.faces.iter().any(|f| !step.faces.contains(f)) {
            return None;
        }
        edited = true;
    }
    Some(if edited { SavedLoftNet::Edited } else { SavedLoftNet::AsLofted })
}

#[cfg(test)]
mod tests {
    use super::SavedLoftNet::{AsLofted, Edited};
    use serde_json::{Value, json};

    /// What each net edit of a sheet loft (feature 4, body `Skin`) is read as, from the steps before
    /// it: straight on the loft; after one without `keeps_directions`; and not told where something
    /// else touched the body, a step before it is suppressed, the body is a copy of the loft's or the
    /// face is not the loft's. Nothing is told in a design last saved on scx. A save keeps what was told.
    #[test]
    fn a_net_edit_is_told_by_the_steps_before_it() {
        let loft = json!({"id": 4, "name": "Loft", "suppressed": false, "type": "surface_loft", "body_names": ["Skin"],
            "sections": [{"sketch": 1, "curves": ["s1"]}, {"sketch": 2, "curves": ["s1"]}]});
        let rebuild = |id: u64, change: Value| {
            let mut f = json!({"id": id, "name": format!("Rebuild{id}"), "suppressed": false, "type": "surface_rebuild", "body": "Skin",
                "faces": [[0, 0, 0]], "face_names": ["F4:face:0"], "degree": {"u": 1, "v": 3}, "spans": {"u": 1, "v": 2}, "tolerance": "0.01"});
            f.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            f
        };
        let other = |id: u64, change: Value| {
            let mut f = json!({"id": id, "name": "Other", "suppressed": false, "type": "box", "corner": [0, 0, 0], "length": "1", "width": "1",
                "height": "1", "operation": "new_body"});
            f.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            f
        };
        let reverse = json!({"id": 5, "name": "Reverse", "suppressed": false, "type": "reverse_normal", "body": "Skin"});
        let none = json!({});
        let keeps = json!({"keeps_directions": true});
        let cases = [
            ("straight on the loft", vec![rebuild(5, none.clone())], vec![Some(AsLofted)]),
            ("one after the other", vec![rebuild(5, none.clone()), rebuild(6, none.clone())], vec![Some(AsLofted), Some(Edited)]),
            ("after one that keeps", vec![rebuild(5, keeps.clone()), rebuild(6, keeps)], vec![Some(AsLofted), Some(AsLofted)]),
            ("after a feature elsewhere", vec![other(5, none.clone()), rebuild(6, none.clone())], vec![Some(AsLofted)]),
            ("after the body was reversed", vec![reverse, rebuild(6, none.clone())], vec![None]),
            ("after a suppressed one", vec![rebuild(5, json!({"suppressed": true})), rebuild(6, none.clone())], vec![Some(AsLofted), None]),
            ("on a copy", vec![rebuild(5, json!({"body": "Skin (1)"}))], vec![None]),
            ("on another feature's face", vec![rebuild(5, json!({"face_names": ["F3:face:0"]}))], vec![None]),
            ("on a piece of it", vec![rebuild(5, json!({"face_names": ["F4:face:0#[F3:side]"]}))], vec![None]),
        ];
        let nets = |d: &crate::Document| -> Vec<_> {
            d.features
                .iter()
                .filter_map(|f| if let crate::FeatureKind::SurfaceRebuild { loft_net, .. } = f.kind { Some(loft_net) } else { None })
                .collect()
        };
        for (what, steps, want) in cases {
            for (kernel, want) in [(None, want.clone()), (Some(json!({"route": {"*": "scx"}})), vec![None; want.len()])] {
                let mut file: Value = serde_json::from_str(&crate::Document::new("A").to_json()).unwrap();
                file["features"] = Value::Array(std::iter::once(loft.clone()).chain(steps.clone()).collect());
                file["format_pending"] =
                    json!(crate::format::pending_names().into_iter().filter(|n| n != "edit-and-rebuild-loft-net").collect::<Vec<_>>());
                file.as_object_mut().unwrap().remove("kernel");
                if let Some(kernel) = &kernel {
                    file["kernel"] = kernel.clone();
                }
                let opened = crate::format::read(&file.to_string()).unwrap();
                assert_eq!(nets(&opened), want, "{what}, {kernel:?}");
                assert_eq!(nets(&crate::format::read(&opened.to_json()).unwrap()), want, "{what}, {kernel:?}, saved again");
            }
        }
    }
}
