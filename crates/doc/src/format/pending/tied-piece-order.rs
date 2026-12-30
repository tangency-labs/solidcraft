//! A feature whose bodies have their least face name in common (points of a star, pieces of one
//! split) saves the order they took their names in, `tied_pieces`: for each its face names, and its
//! centre where another has the same ones (APP-155, decision 236). Before, the kernel's own order
//! decided, and that is not the same in solidcore and in scx.
//!
//! An older design gets it here from the model saved with it, whichever build saved that: the
//! bodies in it have the names the design was saved with. One without such a model gets the order
//! of the faces' names at its first evaluation, and says so where a later step uses such a body
//! (`Document::tied_pieces_unsaid`).
//!
//! The last release warns about the newer format number, opens the design and keeps the field; it
//! names the bodies by its own kernel's order.
use crate::design_text::DesignText;
use serde_json::Value;

/// Every design has them; the step does nothing without a saved model that has tied pieces.
pub const TEXT_WORDS: &[&str] = &["features"];

pub fn text_step(text: &str, _applied: Option<&[String]>) -> crate::Result<Option<String>> {
    let Some(saved) = crate::render_resources::container_model_names() else { return Ok(None) };
    let Some(mut design) = DesignText::read(text) else { return Ok(None) };
    for index in 0..design.features.len() {
        let Some(part) = design.features.get(index) else { break };
        #[derive(serde::Deserialize)]
        struct Id {
            id: Option<u64>,
            #[serde(default)]
            tied_pieces: Option<serde::de::IgnoredAny>,
        }
        let Ok(Id { id: Some(id), tied_pieces: None }) = serde_json::from_str::<Id>(part) else { continue };
        let tied = saved.tied(id);
        if tied.is_empty() {
            continue;
        }
        let tied = serde_json::to_value(tied).map_err(|e| crate::DocError::Invalid(format!("design file: {e}")))?;
        design.edit(index, |feature| {
            if let Value::Object(feature) = feature {
                feature.insert("tied_pieces".into(), tied);
            }
        })?;
    }
    if design.changed { design.text("").map(Some) } else { Ok(None) }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// The order of a star's points comes from the saved model, by their faces; a body apart from
    /// them, one an earlier feature made and a design without a model get none.
    #[test]
    fn the_saved_model_gives_the_order_of_tied_pieces() {
        let body = |name: &str, names: usize| json!({"name": name, "names": names, "key": format!("k{names}")});
        let faces = |of: &[&str]| json!({"faces": of});
        let model = json!({
            "features": [{"id": 1, "state": 0, "skipped": false}, {"id": 2, "state": 1, "skipped": false}],
            "states": [{"bodies": [[0, 1]]}, {"bodies": [[0, 5]]}],
            "model_bodies": [body("Old", 0), body("Body1", 1), body("Body2", 2), body("Body3", 3), body("Body4", 4)],
            "names": [
                faces(&["F1:a"]),
                faces(&["F2:top", "F2:side:l4", "F2:side:l1"]),
                faces(&["F2:side:l2#0", "F2:side:l2#1", "F2:side:l1"]),
                faces(&["F2:side:l5", "F2:side:l3"]),
                faces(&["F2:side:l1", "F2:side:l3"])
            ]
        });
        let text = json!({"format": "solidcraft-design/1", "features": [{"id": 1, "type": "box"}, {"id": 2, "type": "extrude"}]}).to_string();
        let model = std::sync::Arc::new(crate::saved_pieces::SavedPieces::read(model).expect("a model is read"));
        let parts = crate::render_resources::ContainerParts { model_names: Some(model), ..Default::default() };
        let (given, _) = crate::render_resources::with_container_parts(parts, || super::text_step(&text, None).unwrap());
        let given: serde_json::Value = serde_json::from_str(&given.expect("the step writes the order")).unwrap();
        assert!(given["features"][0].get("tied_pieces").is_none(), "{given}");
        assert_eq!(
            given["features"][1]["tied_pieces"],
            json!([
                {"faces": ["F2:side:l1", "F2:side:l4", "F2:top"]},
                {"faces": ["F2:side:l1", "F2:side:l2"]},
                {"faces": ["F2:side:l1", "F2:side:l3"]}
            ])
        );
        assert_eq!(super::text_step(&text, None).unwrap(), None);
    }
}
