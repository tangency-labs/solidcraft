use std::collections::{BTreeMap, BTreeSet};

use crate::validate::{validate_tree, validate_window};
use crate::{
    Act, Described, Effect, Frame, Host, HostInstance, Intent, IntentQueue, IntentSink, Module, ModuleId, Node, NodeKind, Phase, RowWindow,
    UndoClass, ValidationError,
};

#[derive(Debug, Default, PartialEq)]
pub struct FrameReport {
    pub handled: usize,
    pub stale: Vec<Intent>,
    pub unroutable: Vec<Intent>,
    pub invalid: Vec<(ModuleId, Vec<ValidationError>)>,
    pub undo: Vec<(ModuleId, UndoClass)>,
    pub repaint_after_ms: Option<u64>,
}

pub struct Runtime<Cx> {
    modules: BTreeMap<ModuleId, Box<dyn Module<Cx>>>,
    queue: IntentQueue,
    /// Application-selected modules for the presenting host.
    pub visible: BTreeSet<ModuleId>,
}

impl<Cx> Default for Runtime<Cx> {
    fn default() -> Self {
        Self { modules: BTreeMap::new(), queue: IntentQueue::new(), visible: BTreeSet::new() }
    }
}

impl<Cx> Runtime<Cx> {
    pub fn new() -> Self {
        Self::default()
    }

    /// A replacement using the same id must supply a new instance epoch.
    pub fn register(&mut self, module: Box<dyn Module<Cx>>) -> Option<Box<dyn Module<Cx>>> {
        self.modules.insert(module.id().clone(), module)
    }

    /// The main host uses instance zero. Other producers can bind their own host instance.
    pub fn post(&self) -> IntentSink {
        self.queue.sink(HostInstance::default())
    }

    /// Include valid descriptions from every registered module, including hidden modules.
    pub fn describe_all(&self, cx: &Cx) -> Frame {
        self.describe(cx, false, &mut Vec::new())
    }

    fn describe(&self, cx: &Cx, visible_only: bool, invalid: &mut Vec<(ModuleId, Vec<ValidationError>)>) -> Frame {
        let mut frame = Frame::default();
        for (id, module) in &self.modules {
            if visible_only && !self.visible.contains(id) {
                continue;
            }
            let root = module.describe(cx);
            if &root.id != id.as_node_id() {
                invalid.push((id.clone(), vec![ValidationError::InvalidModuleRoot { module: id.clone(), node: root.id.clone() }]));
            } else if let Err(errors) = validate_tree(&root, Some(id)) {
                invalid.push((id.clone(), errors));
            } else {
                frame.modules.push(Described { module: id.clone(), role: module.role(), instance: module.instance(), root });
            }
        }
        frame
    }

    pub fn fill(&self, cx: &Cx, module: &ModuleId, key: &str) -> Option<Node> {
        let subtree = self.modules.get(module)?.fill(cx, key)?;
        validate_tree(&subtree, Some(module)).ok()?;
        Some(subtree)
    }

    /// Request rows that fit the collection snapshot the host will update.
    pub fn rows(&self, cx: &Cx, node: &Node, start: u32, len: u32) -> Option<RowWindow> {
        let NodeKind::Collection(collection) = &node.kind else { return None };
        let module = self.modules.get(node.id.first_segment())?;
        let window = module.rows(cx, &node.id, start, len)?;
        validate_window(&node.id, collection.total_rows, &window, module.id()).ok()?;
        Some(window)
    }

    pub fn frame(&mut self, cx: &mut Cx, host: &mut dyn Host) -> FrameReport {
        let mut report = FrameReport::default();
        let sink = self.post();
        host.present(&self.describe(cx, true, &mut report.invalid), &sink);

        let mut effects = Vec::new();
        let mut batch = self.queue.drain().into_iter().map(|posted| posted.intent).peekable();
        while let Some(intent) = batch.next() {
            let Some(module) = self.modules.get_mut(intent.node.first_segment()) else {
                report.unroutable.push(intent);
                continue;
            };
            if intent.instance != module.instance() {
                report.stale.push(intent);
                continue;
            }
            if live_set(&intent) && batch.peek().is_some_and(|next| live_set(next) && next.node == intent.node && next.instance == intent.instance) {
                continue;
            }
            let outcome = module.handle(cx, intent);
            let id = module.id();
            report.handled += 1;
            report.undo.push((id.clone(), outcome.undo));
            for effect in outcome.effects {
                if let Effect::WakeAfter { ms } = effect {
                    report.repaint_after_ms = Some(report.repaint_after_ms.map_or(ms, |prior| prior.min(ms)));
                }
                effects.push((id.clone(), effect));
            }
        }

        if report.handled > 0 {
            host.present(&self.describe(cx, true, &mut report.invalid), &sink);
        }
        host.apply_effects(&effects);
        report
    }
}

fn live_set(intent: &Intent) -> bool {
    intent.phase == Phase::Live && matches!(intent.act, Act::Set(_))
}
