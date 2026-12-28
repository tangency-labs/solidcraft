//! scx's neutral model (`scx_cadir_model::Model`) as JSON values, and read back (decision 69). The
//! form is scx's own ([`x::json`], which took over the one first written here): this file only takes
//! its text to `serde_json`'s values and back, to the same bits. Nothing is judged here: the reader
//! checks the shape only; [`super::read`] checks the model.

use scx_cadir_model as x;
use serde_json::Value;

/// The JSON form's name and version, written as `"format"` of a model that holds no definition.
pub const FORMAT: &str = x::json::FORMAT;

/// `model` as JSON.
///
/// # Errors
/// A number that is not finite (JSON has none), naming where it is.
pub fn to_json(model: &x::Model) -> Result<Value, String> {
    let text = x::json::write(model).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// The model `v` gives.
///
/// # Errors
/// Another format, or a field missing or of the wrong kind, naming where.
pub fn from_json(v: &Value) -> Result<x::Model, String> {
    x::json::read(&v.to_string()).map_err(|e| e.to_string())
}
