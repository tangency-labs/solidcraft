//! A Draft saves `from_face` where its angle is added to the lean a face has already (behaviour
//! decision 262): 5° and then 3° on one wall make 8°, as solidcore turned it. Without it the angle is
//! measured from the pull direction, and the second makes 3° (scx PF5888, behaviour decision 95). That is
//! what a new draft gets, and it writes nothing. An older design has no mark, and each kernel built such
//! a draft its own way, so a draft without one keeps the shape it had: each draft of a design last saved
//! on solidcore gets `true` here as it opens, and those of a design last saved by a build on scx (its
//! kernel stamp names scx) are left as they are. The last release warns about the newer format number,
//! opens what it can read and keeps the rest: it ignores `from_face` and adds every angle.
use crate::design_text::DesignText;
use serde_json::Value;

/// Every draft says it is one.
pub const TEXT_WORDS: &[&str] = &["draft"];

pub fn text_step(text: &str, _applied: Option<&[String]>) -> crate::Result<Option<String>> {
    if crate::former_names::saved_on_scx(text) {
        return Ok(None);
    }
    let Some(mut design) = DesignText::read(text) else { return Ok(None) };
    let drafts: Vec<usize> =
        design.features.iter().enumerate().filter(|(_, part)| part.contains("draft") || part.contains("\\u")).map(|(i, _)| i).collect();
    for index in drafts {
        design.edit(index, |feature| {
            if let Value::Object(feature) = feature
                && feature.get("type").and_then(Value::as_str) == Some("draft")
            {
                feature.entry("from_face").or_insert(Value::Bool(true));
            }
        })?;
    }
    if design.changed { design.text("").map(Some) } else { Ok(None) }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// The `from_face` of each draft of a design saved without it, on solidcore or on scx, and of one
    /// that says it itself. A save writes the choice, and it opens again the same: the scx stamp the
    /// save gets doesn't take it back.
    #[test]
    fn a_draft_saved_before_the_mark_keeps_the_angle_its_kernel_built() {
        let draft = |id: u64, says: Option<bool>| {
            let mut f = json!({"id": id, "name": format!("Draft{id}"), "suppressed": false, "type": "draft",
                "faces": [[20, 10, 10]], "angle": "3", "neutral": "XY", "pull": [0, 0, 1], "param_names": []});
            if let Some(says) = says {
                f["from_face"] = json!(says);
            }
            f
        };
        let marks = |d: &crate::Document| -> Vec<bool> {
            d.features.iter().filter_map(|f| if let crate::FeatureKind::Draft { from_face, .. } = f.kind { Some(from_face) } else { None }).collect()
        };
        for (kernel, want) in [(None, true), (Some(json!({"route": {"*": "solidcore"}})), true), (Some(json!({"route": {"*": "scx"}})), false)] {
            let mut file: Value = serde_json::from_str(&crate::Document::new("A").to_json()).unwrap();
            file["features"] = json!([draft(1, None), draft(2, Some(false)), draft(3, Some(true))]);
            let pending: Vec<String> = crate::format::pending_names().into_iter().filter(|n| n != "draft-from-face").collect();
            file["format_pending"] = json!(pending);
            file.as_object_mut().unwrap().remove("kernel");
            if let Some(kernel) = &kernel {
                file["kernel"] = kernel.clone();
            }
            let mut opened = crate::format::read(&file.to_string()).unwrap();
            assert_eq!(marks(&opened), [want, false, true], "{kernel:?}");
            opened.kernel = serde_json::from_value(json!({"route": {"*": "scx"}})).unwrap();
            assert_eq!(marks(&crate::format::read(&opened.to_json()).unwrap()), [want, false, true], "{kernel:?}, saved again");
        }
    }
}
