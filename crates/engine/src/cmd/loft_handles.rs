//! `inspect.loft_handles` (#16528): what the app draws to edit a loft's shape, as a command for
//! scripts, the command line and tests. The window's loft dialogs call the same code
//! ([`crate::Session::loft_handles`], [`crate::Session::loft_handles_of`]).

use serde_json::Value;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::loft_handles::{LoftHandles, LoftHandlesParams};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<LoftHandlesParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("inspect.loft_handles", "Loft Handles", crate::checked!("inspect.loft_handles", loft_handles))
    .icon("loft")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<LoftHandles>)
    .params(
        "feature?: name (an existing loft or surface loft) | command?: solid.loft|surface.loft and params?: {…} (that command's parameters, as a window's preview has them; nothing is made) \
         → sections: [{outline: [{at: [x,y,z], curve, fraction}]}]; connectors: [{stored: index | null (a vertex pair the loft finds by itself), points: [{at, curve, fraction}] (one a section)}]; \
         ends: [{foot: {at, curve, fraction}, leaving, speed, tangent, normal, outward (null where the kernel gives none), angle, strength}] (the first section's, then the last's); \
         problems: [why connectors are missing]. A point's curve is a sketch curve id and fraction the fraction of that curve's own parameter, as a connector point stores it",
    )];

fn loft_handles(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.loft_handles";
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let handles = match (given("feature"), given("command")) {
        (Some(Value::String(name)), None) => s.loft_handles_of(name)?,
        (None, Some(Value::String(command))) if command == "solid.loft" || command == "surface.loft" => {
            let params = match given("params") {
                None => Value::Object(serde_json::Map::new()),
                Some(v @ Value::Object(_)) => v.clone(),
                Some(_) => return Err(bad(cmd, "`params` must be the loft command's parameters, an object")),
            };
            s.loft_handles(command, &params)?
        }
        (Some(_), Some(_)) => return Err(bad(cmd, "give `feature` or `command`, not both")),
        (None, None) => return Err(bad(cmd, "give `feature`: a loft's name, or `command`: solid.loft or surface.loft with its `params`")),
        (Some(_), None) => return Err(bad(cmd, "`feature` must be the name of a loft or surface loft")),
        (None, Some(_)) => return Err(bad(cmd, "`command` must be solid.loft or surface.loft")),
    };
    serde_json::to_value(LoftHandles::from(handles)).map_err(|e| crate::EngineError::Other(format!("{cmd}: {e}")))
}
