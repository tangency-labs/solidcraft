//! Separate Bodies in the windows of Extrude, Revolve and Sweep (#14126): with New Body and more
//! than one profile picked, a check box that makes a body of each, also of those that share an
//! edge, which are one body otherwise. It is the commands' `touching: each_region`.

use serde_json::{Map, Value, json};

use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind, body_name_slot};
use crate::tool_form::Field;

const KEY: &str = "touching";
const EACH: &str = "each_region";

/// Whether the window can make a body of each profile: New Body (or New Component) of a feature
/// that takes regions. A thin extrude's walls run along curves.
fn allowed(kind: &Kind) -> bool {
    matches!(kind, Kind::Extrude { thin: false, .. } | Kind::Revolve { .. } | Kind::Sweep { .. }) && body_name_slot(kind) == Some(true)
}

/// Whether the window shows the check box: where it can, once there are two profiles to keep apart
/// or the feature has it already.
pub(crate) fn offered(d: &Dialog) -> bool {
    allowed(&d.kind) && (ticked(&d.extra) || d.inputs.first().is_some_and(|profiles| profiles.items.len() > 1))
}

pub(crate) fn ticked(extra: &Map<String, Value>) -> bool {
    extra.get(KEY).and_then(Value::as_str) == Some(EACH)
}

/// Written back only once changed, so an edit that leaves it alone sends what the feature has.
pub(crate) fn put(extra: &mut Map<String, Value>, before: bool, now: bool) {
    if before != now {
        extra.insert(KEY.into(), json!(if now { EACH } else { "separate" }));
    }
}

pub(crate) fn field(separate: &mut bool) -> Field<'_> {
    Field::toggle("separate_bodies", "ui.separate_bodies", separate).with_help(tr!("ui.separate_bodies_tip"))
}

/// The Options section of a window whose only option with New Body is Separate Bodies.
pub(crate) fn section(host: &mut impl ToolBody, d: &mut Dialog) {
    if !offered(d) {
        return;
    }
    let before = ticked(&d.extra);
    let mut now = before;
    render(host, [Field::section("region_options", "Options", true, vec![field(&mut now)])]);
    put(&mut d.extra, before, now);
}

/// Sent only where a body can be made of each profile: a window switched to another operation
/// drops it. An edit's `timeline.redefine` holds the feature's parameters under `params`.
pub(crate) fn apply(d: &Dialog, cmds: &mut [(String, Value)]) {
    if allowed(&d.kind) || !ticked(&d.extra) {
        return;
    }
    for (cmd, params) in cmds.iter_mut() {
        let target = if cmd == "timeline.redefine" { params.get_mut("params") } else { Some(params) };
        if let Some(map) = target.and_then(Value::as_object_mut) {
            map.remove(KEY);
        }
    }
}
