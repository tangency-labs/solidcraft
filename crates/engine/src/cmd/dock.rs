//! Another Craft app live inside this window, as its own process (docs/docking-protocol.md).
//! The engine holds no window, so, as with the `tab.view.*` commands, each command checks its
//! parameters and echoes them, and the window starts or closes the app (`ui-egui`'s
//! `dock_workspace`).

use serde_json::Value;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::TypedContract;
use crate::schema::dock::{
    DockCloseParams, DockCommandsParams, DockMoveParams, DockOpenParams, DockReply, DockRunParams, MAX_COMMAND, MAX_TOOL_SET_ID, MAX_TOOL_SETS,
};
use crate::schema::output_schema_for;
use crate::{Result, Session};

const OPEN_CONTRACT: TypedContract<DockOpenParams> = TypedContract::new();
const CLOSE_CONTRACT: TypedContract<DockCloseParams> = TypedContract::new();
const RUN_CONTRACT: TypedContract<DockRunParams> = TypedContract::new();
const COMMANDS_CONTRACT: TypedContract<DockCommandsParams> = TypedContract::new();
const MOVE_CONTRACT: TypedContract<DockMoveParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("app.dock.open", "Open FieldCraft", crate::checked!("app.dock.open", open))
        .icon("display").noundo().doc_only().contract(&OPEN_CONTRACT).output(output_schema_for::<DockReply>)
        .params("app?: fieldcraft (default); tool_sets?: the app's tool set ids to show (default: its own choice) → the request, running, program; the window starts the app as its own process and shows it live in place of the 3D view; never edits the design or opens a dialog; refused on the web and when the app is not installed"),
    CommandSpec::new("app.dock.close", "Close FieldCraft", crate::checked!("app.dock.close", close))
        .icon("close").noundo().doc_only().contract(&CLOSE_CONTRACT).output(output_schema_for::<DockReply>)
        .params("{} → running: false; the window asks the app to close (it keeps its unsaved changes for recovery) and shows the 3D view again"),
    CommandSpec::new("app.dock.run", "Run in FieldCraft", crate::checked!("app.dock.run", run))
        .delegated(super::Delegated::Only)
        .icon("display").noundo().doc_only().contract(&RUN_CONTRACT).output(output_schema_for::<DockReply>)
        .params("command: a command of FieldCraft's catalogue (app.dock.commands: mesh.tet.generate, solve.run, …); params?: its parameters; timeout_ms?: how long FieldCraft has to answer (default and most: the control channel's ceiling for a long request) → command, params, result: FieldCraft's reply; runs inside the FieldCraft open in this window, as its own buttons and scripts run it, so one control channel drives both apps; a long command answers when its job ends; refused when none is open, and for a command FieldCraft does not have or cannot run now"),
    CommandSpec::new("app.dock.commands", "FieldCraft's commands", crate::checked!("app.dock.commands", list))
        .delegated(super::Delegated::Only)
        .icon("display").noundo().doc_only().contract(&COMMANDS_CONTRACT).output(output_schema_for::<DockReply>)
        .params("{} → commands: FieldCraft's catalogue (name, title, description, params and result as JSON Schema, effect, long, enabled with its reason); what app.dock.run runs; refused when none is open"),
    CommandSpec::new("app.dock.undock", "Open FieldCraft in its own window", crate::checked!("app.dock.undock", undock))
        .delegated(super::Delegated::Waits)
        .icon("display").noundo().doc_only().contract(&MOVE_CONTRACT).output(output_schema_for::<DockReply>)
        .params("{} → undocked: true; the FieldCraft open in this window moves into a top-level window of its own, where its panel was, keeping its model, selection, undo and running job; this window shows the 3D view meanwhile; a control request is answered once FieldCraft shows in its own window, and stopping it docks FieldCraft back; refused when none is open"),
    CommandSpec::new("app.dock.dock", "Dock FieldCraft", crate::checked!("app.dock.dock", dock))
        .delegated(super::Delegated::Waits)
        .icon("display").noundo().doc_only().contract(&MOVE_CONTRACT).output(output_schema_for::<DockReply>)
        .params("{} → undocked: false; FieldCraft's own window closes and it shows in this window again, as it was; a control request is answered once it does; refused when none is open"),
];

fn list(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "app.dock.commands";
    let p = if p.is_null() { Value::Object(Default::default()) } else { p.clone() };
    let _: DockCommandsParams = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    serde_json::to_value(DockReply::default()).map_err(|e| bad(cmd, e.to_string()))
}

fn run(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "app.dock.run";
    let request: DockRunParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if request.command.is_empty() || request.command.len() > MAX_COMMAND {
        return Err(bad(cmd, format!("command must be 1 to {MAX_COMMAND} bytes")));
    }
    if request.timeout_ms == Some(0) {
        return Err(bad(cmd, "timeout_ms must be at least 1"));
    }
    let reply = DockReply {
        command: Some(request.command),
        params: Some(request.params.unwrap_or_else(|| Value::Object(Default::default()))),
        ..Default::default()
    };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn open(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "app.dock.open";
    let p = if p.is_null() { Value::Object(Default::default()) } else { p.clone() };
    let request: DockOpenParams = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    if let Some(sets) = &request.tool_sets {
        if sets.len() > MAX_TOOL_SETS {
            return Err(bad(cmd, format!("tool_sets names at most {MAX_TOOL_SETS} tool sets")));
        }
        if let Some(set) = sets.iter().find(|set| set.is_empty() || set.len() > MAX_TOOL_SET_ID) {
            return Err(bad(cmd, format!("tool set id {set:?} must be 1 to {MAX_TOOL_SET_ID} bytes")));
        }
    }
    let reply = DockReply { app: Some(request.app.unwrap_or_default()), tool_sets: request.tool_sets, ..Default::default() };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn undock(_s: &mut Session, p: &Value) -> Result<Value> {
    moved("app.dock.undock", p, true)
}

fn dock(_s: &mut Session, p: &Value) -> Result<Value> {
    moved("app.dock.dock", p, false)
}

/// Check a move's (empty) params and echo where the app goes.
fn moved(cmd: &str, p: &Value, undocked: bool) -> Result<Value> {
    let p = if p.is_null() { Value::Object(Default::default()) } else { p.clone() };
    let _: DockMoveParams = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    serde_json::to_value(DockReply { undocked: Some(undocked), ..Default::default() }).map_err(|e| bad(cmd, e.to_string()))
}

fn close(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "app.dock.close";
    let p = if p.is_null() { Value::Object(Default::default()) } else { p.clone() };
    let _: DockCloseParams = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    serde_json::to_value(DockReply { running: Some(false), ..Default::default() }).map_err(|e| bad(cmd, e.to_string()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn open_echoes_the_app_and_tool_sets_and_close_echoes_not_running() {
        let mut s = Session::default();
        let v = s.execute("app.dock.open", &json!({"tool_sets": ["mesh", "results"]})).unwrap();
        assert_eq!(v, json!({"app": "fieldcraft", "tool_sets": ["mesh", "results"]}));
        let v = s.execute("app.dock.open", &json!({})).unwrap();
        assert_eq!(v, json!({"app": "fieldcraft"}));
        let v = s.execute("app.dock.close", &json!({})).unwrap();
        assert_eq!(v, json!({"running": false}));
        let v = s.execute("app.dock.run", &json!({"command": "mesh.tet.generate", "params": {"size": 3}})).unwrap();
        assert_eq!(v, json!({"command": "mesh.tet.generate", "params": {"size": 3}}));
        let v = s.execute("app.dock.run", &json!({"command": "solve.run"})).unwrap();
        assert_eq!(v, json!({"command": "solve.run", "params": {}}));
        let v = s.execute("app.dock.commands", &json!({})).unwrap();
        assert_eq!(v, json!({}));
        assert_eq!(s.execute("app.dock.undock", &json!({})).unwrap(), json!({"undocked": true}));
        assert_eq!(s.execute("app.dock.dock", &json!({})).unwrap(), json!({"undocked": false}));
    }

    #[test]
    fn open_refuses_hostile_params() {
        let mut s = Session::default();
        assert!(s.execute("app.dock.open", &json!({"app": "solidcraft"})).is_err());
        assert!(s.execute("app.dock.open", &json!({"tool_sets": [""]})).is_err());
        assert!(s.execute("app.dock.open", &json!({"tool_sets": ["x".repeat(65)]})).is_err());
        assert!(s.execute("app.dock.open", &json!({"tool_sets": vec!["a"; 33]})).is_err());
        assert!(s.execute("app.dock.open", &json!({"unknown": true})).is_err());
        assert!(s.execute("app.dock.close", &json!({"unknown": true})).is_err());
        assert!(s.execute("app.dock.undock", &json!({"rect": [0, 0, 10, 10]})).is_err());
        assert!(s.execute("app.dock.run", &json!({"command": ""})).is_err());
        assert!(s.execute("app.dock.run", &json!({"command": "x".repeat(129)})).is_err());
        assert!(s.execute("app.dock.run", &json!({})).is_err());
        assert!(s.execute("app.dock.commands", &json!({"unknown": true})).is_err());
    }
}
