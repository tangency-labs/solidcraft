//! Wire view of the desktop module host. Request receipts follow queue sequences,
//! so interleaved desktop input and other connections keep their own effects.
use crate::tool_form::adapter;
use crate::ui_intent::{Act, Described, FrameReport, Intent, IntentOutcome, IntentSink, ModuleId, NodeId, Text};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::mpsc::Sender;

#[derive(Default)]
pub(super) struct AgentView {
    pending: Vec<Pending>,
    ready: Vec<Pending>,
}

enum Post {
    Runtime(u64),
    Tool(adapter::Receipt),
    Done(IntentOutcome),
}

struct Pending {
    nodes: Vec<(Post, NodeId)>,
    frame: u64,
    waiting: bool,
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
            let root = serde_json::to_value(&module.root).map_err(|e| e.to_string())?;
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

    pub(super) fn enqueue(&mut self, ctx: &egui::Context, p: &Value, sink: &IntentSink, reply: Sender<Value>) -> Result<(), String> {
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
            let post = if adapter::is_tool(&intent.instance.module) {
                Post::Tool(adapter::enqueue(ctx, intent))
            } else {
                Post::Runtime(sink.post_tracked(intent).map_err(|e| e.to_string())?)
            };
            nodes.push((post, node));
        }
        self.pending.push(Pending { nodes, reply, frame: 0, waiting: false });
        Ok(())
    }

    pub(super) fn applied(&mut self, frame: u64, report: &mut FrameReport) {
        for mut pending in self.pending.drain(..) {
            pending.frame = frame;
            for (post, _) in &mut pending.nodes {
                if let Post::Runtime(seq) = post {
                    *post = Post::Done(report.outcomes.remove(seq).unwrap_or(IntentOutcome::Invalid));
                }
            }
            self.ready.push(pending);
        }
    }

    pub(super) fn reply(&mut self) {
        self.ready.retain_mut(|pending| {
            // A tool can paint after the module host. Allow a full paint without
            // progress before expiring edits to a closed or minimized panel.
            let mut progress = false;
            for (post, _) in &mut pending.nodes {
                if let Post::Tool(receipt) = post
                    && let Some(status) = receipt.get()
                {
                    *post = Post::Done(match *status {
                        adapter::Status::Handled => IntentOutcome::Handled(Vec::new()),
                        adapter::Status::Stale => IntentOutcome::Stale,
                        adapter::Status::Invalid => IntentOutcome::Invalid,
                    });
                    progress = true;
                }
            }
            if pending.nodes.iter().any(|(post, _)| matches!(post, Post::Tool(_))) && (!pending.waiting || progress) {
                pending.waiting = true;
                return true;
            }
            let frame = pending.frame;
            let mut effects = Vec::new();
            let mut results = Vec::with_capacity(pending.nodes.len());
            for (post, node) in pending.nodes.drain(..) {
                let status = match post {
                    Post::Done(IntentOutcome::Handled(returned)) => {
                        effects.extend(returned);
                        "handled"
                    }
                    Post::Done(IntentOutcome::Unroutable) => "unroutable",
                    Post::Done(IntentOutcome::Stale) => "stale",
                    Post::Tool(receipt) => {
                        log::warn!("Stale tool intent for {node}");
                        let _ = receipt.set(adapter::Status::Stale);
                        "stale"
                    }
                    Post::Done(IntentOutcome::Invalid) | Post::Runtime(_) => "invalid",
                };
                results.push(json!({"node": node, "outcome": status}));
            }
            let reply = json!({"ok": true, "result": {"frame": frame, "results": results, "effects": effects}});
            let _ = pending.reply.send(reply);
            false
        });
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
