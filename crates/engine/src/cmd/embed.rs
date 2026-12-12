//! Another Craft app live inside this window, as its own process (docs/embedding-protocol.md).
//! The engine holds no window, so, as with the `tab.view.*` commands, each command checks its
//! parameters and echoes them, and the window starts or closes the app (`ui-egui`'s
//! `embed_workspace`).

use serde_json::Value;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::TypedContract;
use crate::schema::embed::{EmbedCloseParams, EmbedOpenParams, EmbedReply, EmbedRunParams, MAX_COMMAND, MAX_TOOL_SET_ID, MAX_TOOL_SETS};
use crate::schema::output_schema_for;
use crate::{Result, Session};

const OPEN_CONTRACT: TypedContract<EmbedOpenParams> = TypedContract::new();
const CLOSE_CONTRACT: TypedContract<EmbedCloseParams> = TypedContract::new();
const RUN_CONTRACT: TypedContract<EmbedRunParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("app.embed.open", "Open FieldCraft", crate::checked!("app.embed.open", open))
        .icon("display").noundo().doc_only().contract(&OPEN_CONTRACT).output(output_schema_for::<EmbedReply>)
        .params("app?: fieldcraft (default); tool_sets?: the app's tool set ids to show (default: its own choice) → the request, running, program; the window starts the app as its own process and shows it live in place of the 3D view; never edits the design or opens a dialog; refused on the web and when the app is not installed"),
    CommandSpec::new("app.embed.close", "Close FieldCraft", crate::checked!("app.embed.close", close))
        .icon("close").noundo().doc_only().contract(&CLOSE_CONTRACT).output(output_schema_for::<EmbedReply>)
        .params("{} → running: false; the window asks the app to close (it keeps its unsaved changes for recovery) and shows the 3D view again"),
    CommandSpec::new("app.embed.run", "Run in FieldCraft", crate::checked!("app.embed.run", run))
        .icon("display").noundo().doc_only().contract(&RUN_CONTRACT).output(output_schema_for::<EmbedReply>)
        .params("command: a method of FieldCraft's control channel (engine.execute, job.status, ui.inspect, …); params?: its parameters → command, params, result: FieldCraft's reply; runs inside the FieldCraft open in this window, as its own control channel would, so one control channel drives both apps; refused when none is open; a long job is best started with params.wait false and followed with job.status"),
];

fn run(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "app.embed.run";
    let request: EmbedRunParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if request.command.is_empty() || request.command.len() > MAX_COMMAND {
        return Err(bad(cmd, format!("command must be 1 to {MAX_COMMAND} bytes")));
    }
    let reply = EmbedReply { command: Some(request.command), params: Some(request.params.unwrap_or_else(|| Value::Object(Default::default()))), ..Default::default() };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn open(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "app.embed.open";
    let p = if p.is_null() { Value::Object(Default::default()) } else { p.clone() };
    let request: EmbedOpenParams = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    if let Some(sets) = &request.tool_sets {
        if sets.len() > MAX_TOOL_SETS {
            return Err(bad(cmd, format!("tool_sets names at most {MAX_TOOL_SETS} tool sets")));
        }
        if let Some(set) = sets.iter().find(|set| set.is_empty() || set.len() > MAX_TOOL_SET_ID) {
            return Err(bad(cmd, format!("tool set id {set:?} must be 1 to {MAX_TOOL_SET_ID} bytes")));
        }
    }
    let reply = EmbedReply { app: Some(request.app.unwrap_or_default()), tool_sets: request.tool_sets, ..Default::default() };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn close(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "app.embed.close";
    let p = if p.is_null() { Value::Object(Default::default()) } else { p.clone() };
    let _: EmbedCloseParams = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    serde_json::to_value(EmbedReply { running: Some(false), ..Default::default() }).map_err(|e| bad(cmd, e.to_string()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn open_echoes_the_app_and_tool_sets_and_close_echoes_not_running() {
        let mut s = Session::default();
        let v = s.execute("app.embed.open", &json!({"tool_sets": ["mesh", "results"]})).unwrap();
        assert_eq!(v, json!({"app": "fieldcraft", "tool_sets": ["mesh", "results"]}));
        let v = s.execute("app.embed.open", &json!({})).unwrap();
        assert_eq!(v, json!({"app": "fieldcraft"}));
        let v = s.execute("app.embed.close", &json!({})).unwrap();
        assert_eq!(v, json!({"running": false}));
        let v = s.execute("app.embed.run", &json!({"command": "engine.execute", "params": {"command": "mesh.generate"}})).unwrap();
        assert_eq!(v, json!({"command": "engine.execute", "params": {"command": "mesh.generate"}}));
        let v = s.execute("app.embed.run", &json!({"command": "ui.inspect"})).unwrap();
        assert_eq!(v, json!({"command": "ui.inspect", "params": {}}));
    }

    #[test]
    fn open_refuses_hostile_params() {
        let mut s = Session::default();
        assert!(s.execute("app.embed.open", &json!({"app": "solidcraft"})).is_err());
        assert!(s.execute("app.embed.open", &json!({"tool_sets": [""]})).is_err());
        assert!(s.execute("app.embed.open", &json!({"tool_sets": ["x".repeat(65)]})).is_err());
        assert!(s.execute("app.embed.open", &json!({"tool_sets": vec!["a"; 33]})).is_err());
        assert!(s.execute("app.embed.open", &json!({"unknown": true})).is_err());
        assert!(s.execute("app.embed.close", &json!({"unknown": true})).is_err());
        assert!(s.execute("app.embed.run", &json!({"command": ""})).is_err());
        assert!(s.execute("app.embed.run", &json!({"command": "x".repeat(129)})).is_err());
        assert!(s.execute("app.embed.run", &json!({})).is_err());
    }
}
