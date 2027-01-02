//! Input/output contracts for the first sheet-sketch command lifecycle.
use super::TypedContract;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Create {
    /// Exact sheet or view id in the open drawing, as returned by drawing.inspect.
    pub owner: String,
    pub name: Option<String>,
    /// Host Sheet tile displaying the owner's sheet; omitted in a headless session.
    #[serde(default)]
    #[schemars(range(min = 1, max = 9007199254740992_u64))]
    pub view: Option<u64>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub sketch: String,
    #[serde(default)]
    #[schemars(range(min = 1, max = 9007199254740992_u64))]
    pub view: Option<u64>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Inspect {
    pub sketch: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Empty {}
/// What a sheet sketch's lines, or some of them, are drawn with (#25625).
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LineWeight {
    /// Exact encoded sketch id in the open drawing.
    pub sketch: String,
    /// Its curves' local ids (drawing.sketch.inspect's `curves`); none for the whole sketch.
    #[serde(default)]
    pub curves: Option<Vec<String>>,
    /// A layer's name (`visible`, `hidden`, `tangent`, `centre`, `dimension`, `section_line`,
    /// `hatching`, `section_outline`, `sketch`), a width in millimetres from 0.05 to 2.11, text with `mm`, `in` or `"`,
    /// or `null`: the curves follow the sketch's choice again, the sketch the `sketch` layer.
    pub line: serde_json::Value,
}

#[derive(Serialize, JsonSchema)]
pub struct Point {
    pub id: String,
    pub at: [f64; 2],
    pub fixed: bool,
}
#[derive(Serialize, JsonSchema)]
pub struct Reading {
    pub drawing: String,
    pub sheet: String,
    /// The view it belongs to; left out for a sheet's own sketch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    /// Stable host Sheet tile; distinct from the drawing view owning the geometry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sketching_view: Option<u64>,
    pub sketch: String,
    pub name: String,
    pub editing: bool,
    pub solved: bool,
    pub dof: usize,
    pub points: Vec<Point>,
    pub curves: Vec<String>,
    pub constraints: Vec<String>,
    /// Parameters its expressions name that the design doesn't have. The dimensions and points
    /// that use them keep their last sizes; give those another expression, or add the parameters
    /// again. Left out when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing_parameters: Vec<String>,
    /// What its lines are drawn with, as saved: `line` (the whole sketch's: a layer's name or a
    /// width in millimetres) and `curves` (each curve's own, by id); empty when each line is on the
    /// drawing's `sketch` layer.
    pub weights: serde_json::Value,
}
/// The sheet Cancel reply names its exact drawing, sheet, view (a view's sketch only) and sketch
/// by encoded ids.
#[derive(Serialize, JsonSchema)]
pub struct Cancelled {
    pub drawing: String,
    pub sheet: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    pub sketch: String,
    pub removed: bool,
}

/// The one Cancel command reports the active receiver's existing reply, without
/// converting model feature ids into drawing object ids or adding a wire tag.
#[derive(Serialize, JsonSchema)]
#[serde(untagged)]
pub enum CancelResult {
    Model(super::sketch::CancelResult),
    Sheet(Cancelled),
}

/// Finish keeps the model reply and reports the drawing-owned receiver as a sheet reading.
#[derive(Serialize, JsonSchema)]
#[serde(untagged)]
pub enum FinishResult {
    Model(super::sketch::FinishResult),
    Sheet(Reading),
}

pub static CREATE: TypedContract<Create> = TypedContract::new();
pub static EDIT: TypedContract<Edit> = TypedContract::new();
pub static INSPECT: TypedContract<Inspect> = TypedContract::new();
pub static EMPTY: TypedContract<Empty> = TypedContract::new();
pub static LINE_WEIGHT: TypedContract<LineWeight> = TypedContract::new();

/// Cancel authors no parameters. As with other converted model commands, Off
/// keeps the legacy handler's ignored-input behavior; Warn/Strict check this shape.
pub static CANCEL: TypedContract<Empty> = TypedContract::new();

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{CancelResult, Empty};
    use crate::Session;
    use crate::schema::tests::{assert_keys, conforms};
    use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

    fn run(session: &mut Session, command: &str, params: Value) -> Value {
        session.execute(command, &params).unwrap_or_else(|error| panic!("{command}: {error}"))
    }

    #[test]
    fn cancel_authors_no_parameter_keys() {
        assert_keys(input_schema_for::<Empty>(), &[]);
        assert_keys(input_schema_for::<super::Create>(), &["name", "owner", "view"]);
        assert_keys(input_schema_for::<super::Edit>(), &["sketch", "view"]);
    }

    #[test]
    fn model_and_sheet_cancel_replies_match_the_shared_schema_off_and_strict() {
        let schema = output_schema_for::<CancelResult>();
        let schema = schema.as_value();
        for level in [ParamCheck::Off, ParamCheck::Strict] {
            let mut model = Session { param_check: level, ..Session::default() };
            let made = run(&mut model, "sketch.create", json!({"plane":"XY"}));
            let reply = run(&mut model, "sketch.cancel", json!({}));
            assert_eq!(reply["sketch"], made["sketch"]);
            assert!(reply["sketch"].is_u64() && reply["removed"] == true, "{reply}");
            assert!(conforms(schema, schema, &reply), "{level:?}: {reply} does not match {schema}");

            let mut sheet = Session { param_check: level, ..Session::default() };
            run(&mut sheet, "sketch.create", json!({"plane":"XY"}));
            run(&mut sheet, "sketch.finish", json!({}));
            run(&mut sheet, "solid.box", json!({"length":10,"width":10,"height":10}));
            let drawing = run(&mut sheet, "drawing.create", json!({}));
            let made = run(&mut sheet, "drawing.sketch.create", json!({"owner":drawing["sheets"][0]["id"]}));
            let reply = run(&mut sheet, "sketch.cancel", json!({}));
            assert_eq!(reply["drawing"], drawing["id"]);
            assert_eq!(reply["sheet"], made["sheet"]);
            assert_eq!(reply["sketch"], made["sketch"]);
            assert!(reply["sketch"].is_string() && reply["removed"] == true, "{reply}");
            assert!(conforms(schema, schema, &reply), "{level:?}: {reply} does not match {schema}");

            // A view's sketch: the reply names its view as well as its view's sheet.
            let view = run(&mut sheet, "drawing.view.base", json!({"sheet":drawing["sheets"][0]["id"],"scale":"1:1"}))["view"].clone();
            let made = run(&mut sheet, "drawing.sketch.create", json!({"owner":view}));
            let reply = run(&mut sheet, "sketch.cancel", json!({}));
            assert_eq!((&reply["sheet"], &reply["view"], &reply["removed"]), (&made["sheet"], &view, &json!(true)));
            assert!(conforms(schema, schema, &reply), "{level:?}: {reply} does not match {schema}");
        }
    }

    #[test]
    fn canonical_model_cancel_keeps_off_compatibility_and_strict_refusal_is_atomic() {
        let mut off = Session::default();
        run(&mut off, "sketch.create", json!({"plane":"XY"}));
        assert_eq!(run(&mut off, "sketch.cancel", json!({"legacy_ignored":true}))["removed"], true);

        let mut strict = Session { param_check: ParamCheck::Strict, ..Session::default() };
        run(&mut strict, "sketch.create", json!({"plane":"XY"}));
        let before = strict.doc.clone();
        let editing = strict.active_sketch;
        let history = (strict.undo.len(), strict.redo.len());
        assert!(strict.execute("sketch.cancel", &json!({"legacy_ignored":true})).is_err());
        assert!(std::sync::Arc::ptr_eq(&strict.doc, &before));
        assert_eq!(strict.active_sketch, editing);
        assert_eq!((strict.undo.len(), strict.redo.len()), history);
        assert_eq!(run(&mut strict, "sketch.cancel", json!({}))["removed"], true);
    }
}
