//! The tools of the apps docked in the app (docs/docking-protocol.md, Agents), listed beside
//! SolidCraft's own as `<id>_<name>` and read afresh from `mcp.docked.tools` at each listing and
//! call, so an app that left is gone from the next listing.

use serde_json::{Value, json};
use solidcraft_control::docked::Ended;
use solidcraft_mcp_server::InvalidParams;

use crate::backend::Backend;

/// Longest tool name: what MCP clients take.
pub(crate) const MAX_NAME: usize = 64;

/// Where a call to a docked tool goes: its prefixed name, the app and the tool's own name.
pub(crate) struct Route {
    pub tool: String,
    app: String,
    name: String,
}

/// A tool of a docked app, as listed.
struct Docked {
    definition: Value,
    route: Route,
}

/// Whether `id` can lead a tool name: an app id as plugin ids are written (lower-case letters,
/// digits and inner `-`), so the first `_` of a prefixed name ends it.
fn valid_id(id: &str) -> bool {
    solidcraft_engine::plugin::valid_id(id)
}

/// Whether MCP takes `name` as a tool name: at most [`MAX_NAME`] letters, digits, `_`, `-` and `.`.
fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

/// Every docked app's tools, under their prefixed names. An app whose prefix starts one of the
/// `host`'s own tool names, and a tool whose prefixed name MCP does not take, are left out and
/// logged. None when the app answering has no docked tools (headless, or an older app).
fn listed(b: &mut dyn Backend, host: &[Value], host_title: &str) -> Vec<Docked> {
    if !b.supports_docked_tools() {
        return Vec::new();
    }
    let reply = match b.call("mcp.docked.tools", json!({})) {
        Ok(reply) => reply,
        Err(e) => {
            log::warn!("docked tools: the app did not list them: {e}");
            return Vec::new();
        }
    };
    let host_names: Vec<&str> = host.iter().filter_map(|t| t["name"].as_str()).collect();
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for app in reply["apps"].as_array().into_iter().flatten() {
        let (Some(id), Some(app_name)) = (app["id"].as_str(), app["name"].as_str()) else {
            log::warn!("docked tools: an app without an id and a name left out");
            continue;
        };
        let prefix = format!("{id}_");
        if !valid_id(id) || seen.contains(&id) {
            log::warn!("docked tools: app id `{id}` left out (not lower-case letters, digits and inner `-`, or named twice)");
            continue;
        }
        if let Some(clash) = host_names.iter().find(|n| n.starts_with(&prefix)) {
            log::warn!("docked tools: the tools of `{id}` left out: {host_title}'s own tool `{clash}` starts with `{prefix}`");
            continue;
        }
        seen.push(id);
        for tool in app["tools"].as_array().into_iter().flatten() {
            let Some(name) = tool["name"].as_str() else {
                log::warn!("docked tools: a tool of `{id}` without a name left out");
                continue;
            };
            let prefixed = format!("{prefix}{name}");
            if !valid_name(&prefixed) {
                log::warn!("docked tools: `{prefixed}` left out: more than {MAX_NAME} characters, or characters MCP does not take");
                continue;
            }
            let mut definition = tool.clone();
            definition["name"] = json!(prefixed);
            let description = tool["description"].as_str().unwrap_or_default();
            definition["description"] = json!(format!("{app_name} (docked in {host_title}):\n{description}"));
            out.push(Docked { definition, route: Route { tool: prefixed, app: id.to_owned(), name: name.to_owned() } });
        }
    }
    out
}

/// The docked tools for `tools/list`, after the `host`'s own.
pub(crate) fn definitions(b: &mut dyn Backend, host: &[Value], host_title: &str) -> Vec<Value> {
    listed(b, host, host_title).into_iter().map(|d| d.definition).collect()
}

/// Docked tool `name`'s current definition and where its call goes; `None` when no docked app
/// lists it.
pub(crate) fn find(b: &mut dyn Backend, name: &str, host: &[Value], host_title: &str) -> Option<(Value, Route)> {
    listed(b, host, host_title).into_iter().find(|d| d.route.tool == name).map(|d| (d.definition, d.route))
}

/// Run the docked tool `route` names. `Err`: the app refused the arguments. A call still running
/// past the wait answers as other calls do (`still running:`, then `pending`).
pub(crate) fn call(b: &mut dyn Backend, route: &Route, arguments: &Value) -> Result<Value, InvalidParams> {
    let (app, name) = (&route.app, &route.name);
    match b.call("mcp.docked.call", json!({"app": app, "name": name, "arguments": arguments})) {
        Ok(reply) => ended(app, name, reply),
        Err(e) => Ok(solidcraft_mcp_server::text_result(e, true)),
    }
}

/// The tool result of a docked call from the app's reply ([`Ended`]): the app's own result as it
/// is (pictures included), a cancel or failure as a tool error, refused arguments as `Err`.
pub(crate) fn ended(app: &str, name: &str, reply: Value) -> Result<Value, InvalidParams> {
    match serde_json::from_value::<Ended>(reply) {
        Ok(Ended::Result(result)) if result["content"].is_array() => Ok(result),
        Ok(Ended::Result(other)) => Ok(solidcraft_mcp_server::text_result(format!("`{app}` answered `{name}` without a tool result: {other}"), true)),
        Ok(Ended::BadParams(message)) => Err(InvalidParams(message)),
        Ok(Ended::Cancelled(message)) => Ok(solidcraft_mcp_server::text_result(format!("cancelled: {message}"), true)),
        Ok(Ended::Failed(message)) => Ok(solidcraft_mcp_server::text_result(message, true)),
        Err(e) => Ok(solidcraft_mcp_server::text_result(format!("`{app}` answered `{name}` with what is not a docked call's end: {e}"), true)),
    }
}
