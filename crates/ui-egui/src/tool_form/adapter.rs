//! Bridge borrowed forms to the agent tree at the existing desktop build boundary.
//! No second controller run, retained draft pointers, or synthetic keyboard input.
mod fields;

use super::{
    Field,
    host::{ToolActions, ToolHeader},
};
use crate::ui_intent::{Act, Described, GroupPurpose, InstanceEpoch, Intent, ModuleId, Node, NodeId, NodeKind, Phase, Role, Text, ValueData};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Status {
    Handled,
    Invalid,
    Stale,
}

pub(crate) type Receipt = Arc<OnceLock<Status>>;

#[derive(Clone)]
struct Edit {
    intent: Intent,
    receipt: Receipt,
}

#[derive(Clone, Default)]
struct Registry {
    panels: BTreeMap<String, Panel>,
    active: Option<String>,
    serial: u64,
}

#[derive(Clone)]
struct Panel {
    frame: u64,
    tree: Described,
    blocks: Vec<Node>,
    pending: VecDeque<Edit>,
    live: BTreeMap<NodeId, ValueData>,
    previous: BTreeMap<NodeId, (ValueData, u64)>,
    phase: Option<Phase>,
    signal: Option<String>,
}

fn registry<R>(ctx: &egui::Context, f: impl FnOnce(&mut Registry) -> R) -> R {
    ctx.data_mut(|data| f(data.get_temp_mut_or_default(egui::Id::unique("tool_form_snapshots"))))
}

fn active<R: Default>(ctx: &egui::Context, f: impl FnOnce(&mut Panel) -> R) -> R {
    registry(ctx, |r| r.active.as_ref().and_then(|id| r.panels.get_mut(id)).map(f).unwrap_or_default())
}

pub(crate) fn descriptions(ctx: &egui::Context, opened: Option<u64>) -> Vec<Described> {
    let now = ctx.cumulative_frame_nr();
    registry(ctx, |r| {
        r.panels.retain(|_, p| now.saturating_sub(p.frame) <= 1);
        r.panels.values().filter(|p| p.tree.module.as_str() != "tool" || Some(p.tree.instance.instance) == opened).map(|p| p.tree.clone()).collect()
    })
}

pub(crate) fn is_tool(id: &str) -> bool {
    id == "tool" || id.starts_with("tool:")
}

fn stale(intent: &Intent, receipt: &Receipt) {
    log::warn!("Stale tool intent for {} ({:?})", intent.node, intent.instance);
    let _ = receipt.set(Status::Stale);
}

pub(crate) fn enqueue(ctx: &egui::Context, intent: Intent) -> Receipt {
    let receipt = Receipt::default();
    registry(ctx, |r| {
        let Some(p) = r.panels.get_mut(&intent.instance.module).filter(|p| p.tree.instance == intent.instance) else {
            stale(&intent, &receipt);
            return;
        };
        p.pending.push_back(Edit { intent, receipt: receipt.clone() });
    });
    receipt
}

pub(crate) fn pending(ctx: &egui::Context, opened: u64) -> bool {
    registry(ctx, |r| r.panels.get("tool").is_some_and(|p| p.tree.instance.instance == opened && !p.pending.is_empty()))
}

pub(crate) fn previewing(ctx: &egui::Context, plugin: u64) -> bool {
    registry(ctx, |r| r.panels.get(&format!("tool:plugin:{plugin}")).is_some_and(|p| !p.live.is_empty()))
}

pub(crate) fn phase(ctx: &egui::Context, key: &str) -> Option<Phase> {
    registry(ctx, |r| r.panels.get(key).and_then(|p| p.phase))
}

/// A tracked widget reports the remote edit alongside its normal response.
pub(super) fn changed(ctx: &egui::Context, id: &str) -> bool {
    active(ctx, |p| p.signal.take_if(|key| key == id).is_some())
}

pub(crate) fn placeholder(ctx: &egui::Context, key: &str, label: &str) {
    active(ctx, |p| {
        if let Some(id) = fields::child(p.parent(), key) {
            p.push(id, fields::deferred(label));
        }
    });
}

pub(super) fn field(ctx: &egui::Context, field: &mut Field<'_>, enabled: bool) {
    active(ctx, |p| {
        let parent = p.parent().clone();
        if let Some(node) = p.field(&parent, field, enabled) {
            p.push(node.id, node.kind);
        }
    });
}

/// A compact block emits several separate field batches, each with IDs
/// local to the block (e.g. every weld section has its own "heading").
pub(super) fn block(ctx: &egui::Context, key: &str, title: &str, body: impl FnOnce()) {
    let opened = active(ctx, |p| {
        let Some(id) = fields::child(p.parent(), key) else { return false };
        let kind = NodeKind::Group { purpose: GroupPurpose::Section, label: Some(Text::User(title.to_owned())), children: Vec::new() };
        p.blocks.push(Node { id, kind, hints: Default::default() });
        true
    });
    body();
    if opened {
        active(ctx, |p| {
            if let Some(node) = p.blocks.pop() {
                p.push(node.id, node.kind);
            }
        });
    }
}

fn remember(nodes: Vec<Node>, previous: &mut BTreeMap<NodeId, (ValueData, u64)>) {
    for node in nodes {
        match node.kind {
            NodeKind::Value(v) => {
                previous.insert(node.id, (v.value, v.revision));
            }
            NodeKind::Group { children, .. } => remember(children, previous),
            _ => {}
        }
    }
}

impl Panel {
    fn parent(&self) -> &NodeId {
        &self.blocks.last().unwrap_or(&self.tree.root).id
    }

    fn push(&mut self, id: NodeId, kind: NodeKind) {
        let parent = self.blocks.last_mut().unwrap_or(&mut self.tree.root);
        if let NodeKind::Group { children, .. } = &mut parent.kind {
            children.push(Node { id, kind, hints: Default::default() });
        }
    }

    fn expire(&mut self) {
        for edit in self.pending.drain(..) {
            stale(&edit.intent, &edit.receipt);
        }
    }
}

/// Bracket a single ToolHost, including collapsed panels. The frame stamp also
/// expires cards that have no Dialog (drawing and attachment tools).
pub(crate) fn show<R>(
    ctx: &egui::Context,
    key: &str,
    epoch: Option<u64>,
    header: ToolHeader<'_>,
    actions: ToolActions<'_>,
    body: impl FnOnce() -> R,
) -> R {
    let Ok(module) = ModuleId::new(key) else { return body() };
    let frame = ctx.cumulative_frame_nr();
    let (outer, queued) = registry(ctx, |r| {
        r.panels.retain(|_, p| frame.saturating_sub(p.frame) <= 1);
        if let Some(p) = r.panels.get_mut(key)
            && epoch.is_some_and(|e| e != p.tree.instance.instance)
        {
            p.expire();
            r.panels.remove(key);
        }
        let p = r.panels.entry(key.to_owned()).or_insert_with(|| {
            r.serial = r.serial.saturating_add(1);
            let root = Node { id: module.as_node_id().clone(), kind: NodeKind::Separator, hints: Default::default() };
            let instance = InstanceEpoch { module: key.to_owned(), instance: epoch.unwrap_or(r.serial) };
            Panel {
                frame,
                tree: Described { module, instance, root, role: Role::ToolPanel },
                blocks: Vec::new(),
                pending: Default::default(),
                live: Default::default(),
                previous: Default::default(),
                phase: None,
                signal: None,
            }
        });
        p.frame = frame;
        p.pending.retain(|e| e.receipt.get().is_none());
        p.phase = None;
        p.signal = None;
        p.previous.clear();
        let kind = NodeKind::Group { purpose: GroupPurpose::Section, label: Some(Text::User(header.title.to_owned())), children: Vec::new() };
        if let NodeKind::Group { children, .. } = std::mem::replace(&mut p.tree.root.kind, kind) {
            remember(children, &mut p.previous);
        }
        (r.active.replace(key.to_owned()), p.pending.len())
    });
    let result = body();
    let edited = active(ctx, |p| {
        for (name, label) in [("accept", actions.accept), ("secondary", actions.secondary.map(|a| a.label())), ("cancel", Some(actions.cancel))] {
            if let Some(label) = label
                && let Ok(id) = p.tree.root.id.child(&format!("footer:{name}"))
            {
                p.push(id, fields::action(label));
            }
        }
        // A missing binding must not discard subsequent edits to surviving rows.
        if p.pending.len() == queued
            && let Some(edit) = p.pending.pop_front()
        {
            stale(&edit.intent, &edit.receipt);
        }
        p.live.retain(|id, _| !p.previous.contains_key(id));
        p.phase.is_some() || !p.pending.is_empty()
    });
    registry(ctx, |r| r.active = outer);
    if edited {
        ctx.request_discard("settle tool intent");
        ctx.request_repaint();
    }
    result
}
