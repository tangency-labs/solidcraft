//! Wire view of the desktop module host. Request receipts follow queue sequences,
//! so interleaved desktop input and other connections keep their own effects.
use crate::ui_intent::{Act, Described, FrameReport, Intent, IntentOutcome, IntentSink, ModuleId, NodeId, Text};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::mpsc::Sender;

#[derive(Default)]
pub(super) struct AgentView {
    pending: Vec<Pending>,
    ready: Vec<(Sender<Value>, Value)>,
}

struct Pending {
    nodes: Vec<(u64, NodeId)>,
    reply: Sender<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Describe {
    pub module: Option<ModuleId>,
    #[serde(default)]
    pub all: bool,
}

impl AgentView {
    pub(super) fn describe<'a>(frame: u64, modules: impl Iterator<Item = (&'a Described, bool)>) -> Result<Value, String> {
        let mut messages = BTreeMap::new();
        let mut descriptions = Vec::new();
        for (module, visible) in modules {
            let mut root = serde_json::to_value(&module.root).map_err(|e| e.to_string())?;
            if matches!(module.module.as_str(), "notices" | "status" | "viewport_overlay") {
                write_hyphens(&mut root);
            }
            collect_messages(&root, &mut messages);
            descriptions.push(json!({"id": module.module, "role": module.role, "instance": module.instance, "visible": visible, "root": root}));
        }
        let strings: BTreeMap<_, _> = messages
            .into_iter()
            .map(|(id, text)| {
                let label = text.as_ref().map(crate::ui_kit::present::resolve).unwrap_or_else(|| solidcraft_ui_text::tr_by_id(&id).to_owned());
                (id, label)
            })
            .collect();
        Ok(json!({"frame": frame, "caps": super::desktop_caps(), "modules": descriptions, "strings": strings}))
    }

    pub(super) fn enqueue(&mut self, p: &Value, sink: &IntentSink, reply: Sender<Value>) -> Result<(), String> {
        let intents = if let Some(batch) = p.get("intents") {
            if let Some(extra) = p.as_object().and_then(|o| o.keys().find(|k| *k != "intents")) {
                return Err(format!("unknown field `{extra}` alongside `intents`"));
            }
            batch
                .as_array()
                .ok_or("intents must be an array")?
                .iter()
                .enumerate()
                .map(|(i, v)| parse_intent(v).map_err(|e| format!("intents[{i}]: {e}")))
                .collect::<Result<Vec<_>, _>>()?
        } else {
            vec![parse_intent(p)?]
        };
        let mut nodes = Vec::with_capacity(intents.len());
        for intent in intents {
            let node = intent.node.clone();
            nodes.push((sink.post_tracked(intent).map_err(|e| e.to_string())?, node));
        }
        self.pending.push(Pending { nodes, reply });
        Ok(())
    }

    pub(super) fn applied(&mut self, frame: u64, report: &mut FrameReport) {
        for pending in self.pending.drain(..) {
            let mut effects = Vec::new();
            let mut results = Vec::with_capacity(pending.nodes.len());
            for (seq, node) in pending.nodes {
                let status = match report.outcomes.remove(&seq) {
                    Some(IntentOutcome::Handled(returned)) => {
                        effects.extend(returned);
                        "handled"
                    }
                    Some(IntentOutcome::Unroutable) => "unroutable",
                    Some(IntentOutcome::Stale) => "stale",
                    Some(IntentOutcome::Invalid) | None => "invalid",
                };
                results.push(json!({"node": node, "outcome": status}));
            }
            let reply = json!({"ok": true, "result": {"frame": frame, "results": results, "effects": effects}});
            self.ready.push((pending.reply, reply));
        }
    }

    pub(super) fn reply(&mut self) {
        for (sender, value) in self.ready.drain(..) {
            let _ = sender.send(value);
        }
    }
}

fn parse_intent(p: &Value) -> Result<Intent, String> {
    use solidcraft_engine::schema::{Contract, TypedContract};
    if !p.is_object() {
        return Err("intent must be an object with node, instance, act and phase".into());
    }
    if !p.get("instance").is_some_and(Value::is_object) {
        return Err("instance must be an object with module and instance".into());
    }
    if !p.get("phase").is_some_and(Value::is_string) {
        return Err("phase must be live, commit or cancel".into());
    }
    let intent = Intent::deserialize(p).map_err(|e| {
        // The shared contract checker annotates serde errors with their field path.
        TypedContract::<Intent>::new().check(p).into_iter().next().map_or_else(|| e.to_string(), |issue| issue.message)
    })?;
    // Serde also accepts positional arrays for structs and {"activate":null}
    // for unit variants. Require the tagged wire shape advertised to clients.
    if let Some(act) = p.get("act").filter(|v| !v.is_string())
        && !matches!(intent.act, Act::Canvas(_))
        && !same_shape(act, &serde_json::to_value(&intent.act).map_err(|e| e.to_string())?)
    {
        return Err("act must use its named intent fields".into());
    }
    Ok(intent)
}

fn same_shape(input: &Value, wire: &Value) -> bool {
    match (input, wire) {
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && b.iter().all(|(k, v)| a.get(k).is_some_and(|x| same_shape(x, v))),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_shape(x, y)),
        _ => std::mem::discriminant(input) == std::mem::discriminant(wire),
    }
}

/// The texts of the window in a module that shows messages and readouts, with the `-` a program reads
/// on their numbers. Params and data already hold what a command takes.
fn write_hyphens(root: &mut Value) {
    let mut pending = vec![root];
    while let Some(value) = pending.pop() {
        match value {
            Value::Object(o) => {
                for (key, value) in o.iter_mut().filter(|(key, _)| !matches!(key.as_str(), "params" | "data")) {
                    match value {
                        Value::String(text) if key == "user" => {
                            if let std::borrow::Cow::Owned(plain) = solidcraft_display_units::unshown(text) {
                                *text = plain;
                            }
                        }
                        _ => pending.push(value),
                    }
                }
            }
            Value::Array(a) => pending.extend(a),
            _ => {}
        }
    }
}

/// Read the externally tagged Text wire form everywhere in the tree. Command
/// params and canvas data are opaque application payloads and may contain arbitrary JSON.
fn collect_messages(root: &Value, messages: &mut BTreeMap<String, Option<Text>>) {
    let mut pending = vec![root];
    while let Some(value) = pending.pop() {
        match value {
            Value::Object(o) if o.contains_key("msg") => {
                if let Ok(text) = Text::deserialize(value)
                    && let Text::Msg { id, .. } = &text
                {
                    messages
                        .entry(id.0.clone())
                        .and_modify(|prior| {
                            if prior.as_ref() != Some(&text) {
                                *prior = None;
                            }
                        })
                        .or_insert(Some(text));
                }
            }
            Value::Object(o) => pending.extend(o.iter().filter(|(k, _)| !matches!(k.as_str(), "params" | "data")).map(|(_, v)| v)),
            Value::Array(a) => pending.extend(a),
            _ => {}
        }
    }
}
