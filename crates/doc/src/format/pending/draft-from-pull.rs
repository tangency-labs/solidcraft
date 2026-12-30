//! A Draft saves `from_pull` where its angle is measured from the pull direction (behaviour decision
//! 262): 5° and then 3° on one wall make 3°, and 0° stands the wall upright (scx PF5888, behaviour
//! decision 95). Without it the angle is added to the lean the wall has, 8°, as solidcore turns it. That
//! is what a new draft gets, and it writes nothing. The builds on scx before this change measured every
//! draft from the pull and wrote nothing of it, so each draft of a design last saved by one of them (its
//! kernel stamp names scx) gets `true` here as it opens and keeps its shape; those of a design last saved
//! on solidcore are left as they are. A tangent draft reads neither. The last release warns about the newer
//! format number, opens what it can read and keeps the rest: it ignores `from_pull` and adds every angle.
use crate::design_text::DesignText;
use serde_json::Value;

/// Every draft says it is one.
pub const TEXT_WORDS: &[&str] = &["draft"];

pub fn text_step(text: &str, _applied: Option<&[String]>) -> crate::Result<Option<String>> {
    if !crate::former_names::saved_on_scx(text) {
        return Ok(None);
    }
    let Some(mut design) = DesignText::read(text) else { return Ok(None) };
    let drafts: Vec<usize> =
        design.features.iter().enumerate().filter(|(_, part)| part.contains("draft") || part.contains("\\u")).map(|(i, _)| i).collect();
    for index in drafts {
        design.edit(index, |feature| {
            if let Value::Object(feature) = feature
                && feature.get("type").and_then(Value::as_str) == Some("draft")
                && feature.get("tangent") != Some(&Value::Bool(true))
            {
                feature.entry("from_pull").or_insert(Value::Bool(true));
            }
        })?;
    }
    if design.changed { design.text("").map(Some) } else { Ok(None) }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// The `from_pull` of each draft of a design saved without it, on scx or on solidcore, and of one
    /// that says it itself; a tangent draft gets none. A save writes the choice, and it opens again the
    /// same: the scx stamp the save gets marks no draft that had none.
    #[test]
    fn a_draft_saved_before_the_mark_keeps_the_angle_its_kernel_built() {
        let draft = |id: u64, says: Option<bool>| {
            let mut f = json!({"id": id, "name": format!("Draft{id}"), "suppressed": false, "type": "draft",
                "faces": [[20, 10, 10]], "angle": "3", "neutral": {"type": "origin", "name": "XY"}, "pull": [0, 0, 1], "param_names": []});
            if let Some(says) = says {
                f["from_pull"] = json!(says);
            }
            f
        };
        let marks = |d: &crate::Document| -> Vec<bool> {
            d.features.iter().filter_map(|f| if let crate::FeatureKind::Draft { from_pull, .. } = f.kind { Some(from_pull) } else { None }).collect()
        };
        for (kernel, want) in [(Some(json!({"route": {"*": "scx"}})), true), (Some(json!({"route": {"*": "solidcore"}})), false), (None, false)] {
            let mut file: Value = serde_json::from_str(&crate::Document::new("A").to_json()).unwrap();
            let mut tangent = draft(4, None);
            tangent["tangent"] = json!(true);
            file["features"] = json!([draft(1, None), draft(2, Some(false)), draft(3, Some(true)), tangent]);
            let pending: Vec<String> = crate::format::pending_names().into_iter().filter(|n| n != "draft-from-pull").collect();
            file["format_pending"] = json!(pending);
            file.as_object_mut().unwrap().remove("kernel");
            if let Some(kernel) = &kernel {
                file["kernel"] = kernel.clone();
            }
            let mut opened = crate::format::read(&file.to_string()).unwrap();
            assert_eq!(marks(&opened), [want, false, true, false], "{kernel:?}");
            opened.kernel = serde_json::from_value(json!({"route": {"*": "scx"}})).unwrap();
            assert_eq!(marks(&crate::format::read(&opened.to_json()).unwrap()), [want, false, true, false], "{kernel:?}, saved again");
        }
    }
}
