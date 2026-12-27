//! Contract and result for Split at Knot (`surface.split_at_knot`, `cmd/split_at_knot.rs`).
//!
//! The handler reads its parameters with the same functions as the contract ([`split_along`],
//! [`split_value`]), so a key fails with one message either way. Whether the face has such a line
//! stays the kernel's to say.

use schemars::JsonSchema;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::control_net::Uv;
use super::edit_face::{BODY, EditFacePick};
use super::features::FeatureResult;
use super::types::{FeatureCommon, feature_common};

pub(crate) const DIRECTION: &str = "`direction` must be \"u\" or \"v\" (the parameter the line holds, as model.control_net reads the knots)";
pub(crate) const VALUE: &str = "`value` must be a finite number on the face's own parameters, strictly between its ends";

/// The parameter a split's line holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SplitAlong {
    U,
    V,
}

/// `v` as a parameter's name, as both the contract and the handler read it.
pub(crate) fn split_along(v: Option<&Value>) -> Option<SplitAlong> {
    match v?.as_str()? {
        "u" => Some(SplitAlong::U),
        "v" => Some(SplitAlong::V),
        _ => None,
    }
}

/// `v` as a parameter: a finite number.
pub(crate) fn split_value(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|x| x.is_finite())
}

fn along<'de, D: Deserializer<'de>>(d: D) -> Result<SplitAlong, D::Error> {
    let v = Value::deserialize(d)?;
    split_along(Some(&v)).ok_or_else(|| D::Error::custom(whole(DIRECTION)))
}

fn value<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let v = Value::deserialize(d)?;
    split_value(Some(&v)).ok_or_else(|| D::Error::custom(whole(VALUE)))
}

fn body<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v = Value::deserialize(d)?;
    super::control_net::body_name(Some(&v)).map(|n| n.map(str::to_owned)).ok_or_else(|| D::Error::custom(whole(BODY)))
}

/// Split one B-spline face along the line where its u or v has a value, a knot's or any other: the
/// line is a row of the face's own net, so nothing is fitted. A piece whose edges all follow
/// parameter lines gets a net of its own; any other stays a trim of the whole surface, and the
/// feature's warning says how many do. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SplitAtKnotParams {
    /// The body the face is on; else the body the pick finds.
    #[serde(default, deserialize_with = "body")]
    #[schemars(length(min = 1))]
    pub body: Option<String>,
    pub face: EditFacePick,
    /// The parameter the line holds: `u` or `v`.
    #[serde(deserialize_with = "along")]
    pub direction: SplitAlong,
    /// Its value on the face's own parameters (model.control_net's `knots`), strictly between the
    /// face's ends.
    #[serde(deserialize_with = "value")]
    pub value: f64,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// One piece of the face split, as it can be read. That it is listed is no promise that
/// `surface.edit_face` or `surface.rebuild` takes it: see `trimmed`, and each checks the face itself.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SplitPiece {
    /// Its index in the body.
    pub face: usize,
    /// Its persistent name (`model.faces`).
    pub face_name: String,
    /// Whether it is still less than its surface: one of its edges follows no parameter line, or
    /// it goes the whole way round a surface on periodic knots. The net edits refuse such a piece.
    pub trimmed: bool,
    pub degree: Uv<usize>,
    pub count: Uv<usize>,
}

/// What `surface.split_at_knot` returns: [`FeatureResult`]'s fields, plus the pieces that have a net.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SplitAtKnotResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// The body the face is on.
    pub body: String,
    /// The pieces of the face that have a net to read. One that has none (put back on its cylinder)
    /// is left out, so there can be fewer than two. Where a piece stayed a trim of the whole
    /// surface, `warning` says so and its `trimmed` is true.
    pub faces: Vec<SplitPiece>,
}

#[cfg(test)]
mod tests {
    use super::{SplitAtKnotParams, SplitAtKnotResult};
    use crate::schema::{input_schema_for, output_schema_for};

    /// The schemas promise no more than a split gives: a piece can stay a trim that the net edits
    /// refuse, with a warning, and one with no net to read is not in the list.
    #[test]
    fn the_schemas_do_not_promise_every_piece_a_net() {
        // a description runs over the lines of the comment it comes from
        let text = |schema: &schemars::Schema| serde_json::to_string(schema).unwrap().replace("\\n", " ");
        let input = text(&input_schema_for::<SplitAtKnotParams>());
        assert!(input.contains("any other stays a trim of the whole surface"), "{input}");
        assert!(!input.contains("each piece gets a net of its own"), "{input}");
        let output = text(&output_schema_for::<SplitAtKnotResult>());
        for words in ["so there can be fewer than two", "`warning` says so", "The net edits refuse such a piece"] {
            assert!(output.contains(words), "no \"{words}\": {output}");
        }
    }
}
