use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::validate::{validate_tree, validate_window};
use crate::{
    Act, Described, Effect, Frame, Host, HostInstance, InstanceEpoch, Intent, IntentQueue, IntentSink, Module, ModuleId, Node, NodeId, NodeKind,
    Phase, RowWindow, UndoClass, ValidationError,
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
    fetched: RefCell<BTreeMap<ModuleId, (InstanceEpoch, HashSet<NodeId>)>>,
    queue: IntentQueue,
    /// Application-selected modules for the presenting host.
    pub visible: BTreeSet<ModuleId>,
}

impl<Cx> Default for Runtime<Cx> {
    fn default() -> Self {
        Self { modules: BTreeMap::new(), fetched: RefCell::default(), queue: IntentQueue::new(), visible: BTreeSet::new() }
    }
}

impl<Cx> Runtime<Cx> {
    pub fn new() -> Self {
        Self::default()
    }

    /// A replacement using the same id must supply a new instance epoch.
    pub fn register(&mut self, module: Box<dyn Module<Cx>>) -> Option<Box<dyn Module<Cx>>> {
        self.fetched.get_mut().remove(module.id());
        self.modules.insert(module.id().clone(), module)
    }

    /// The main host uses instance zero. Other producers can bind their own host instance.
    pub fn post(&self) -> IntentSink {
        self.queue.sink(HostInstance::default())
    }

    /// Include valid descriptions from every registered module, including hidden modules.
    pub fn describe_all(&self, cx: &Cx) -> Frame {
        self.describe(cx, false, &mut Vec::new(), |_, _| {})
    }

    fn describe(
        &self,
        cx: &Cx,
        visible_only: bool,
        invalid: &mut Vec<(ModuleId, Vec<ValidationError>)>,
        mut record: impl FnMut(&ModuleId, HashSet<&NodeId>),
    ) -> Frame {
        let mut frame = Frame::default();
        for (id, module) in &self.modules {
            if visible_only && !self.visible.contains(id) {
                continue;
            }
            let root = module.describe(cx);
            match description_ids(id, &root) {
                Ok(ids) => {
                    record(id, ids);
                    frame.modules.push(Described { module: id.clone(), role: module.role(), instance: module.instance(), root });
                }
                Err(errors) => {
                    record(id, HashSet::new());
                    invalid.push((id.clone(), errors));
                }
            }
        }
        frame
    }

    pub fn fill(&self, cx: &Cx, module: &ModuleId, key: &str) -> Option<Node> {
        let provider = self.modules.get(module)?;
        let epoch = provider.instance();
        let subtree = provider.fill(cx, key)?;
        self.remember(module, epoch, validate_tree(&subtree, Some(module)).ok()?);
        Some(subtree)
    }

    /// Request rows that fit the collection snapshot the host will update.
    pub fn rows(&self, cx: &Cx, node: &Node, start: u32, len: u32) -> Option<RowWindow> {
        let NodeKind::Collection(collection) = &node.kind else { return None };
        let module = self.modules.get(node.id.first_segment())?;
        let epoch = module.instance();
        let window = module.rows(cx, &node.id, start, len)?;
        self.remember(module.id(), epoch, validate_window(&node.id, collection.total_rows, &window, module.id()).ok()?);
        Some(window)
    }

    fn remember(&self, module: &ModuleId, epoch: InstanceEpoch, ids: HashSet<&NodeId>) {
        let mut fetched = self.fetched.borrow_mut();
        let (stored_epoch, stored_ids) = fetched.entry(module.clone()).or_insert_with(|| (epoch.clone(), HashSet::new()));
        if *stored_epoch != epoch {
            *stored_epoch = epoch;
            stored_ids.clear();
        }
        stored_ids.extend(ids.into_iter().cloned());
    }

    pub fn frame(&mut self, cx: &mut Cx, host: &mut dyn Host) -> FrameReport {
        let mut report = FrameReport::default();
        let sink = self.post();
        let mut described = BTreeMap::new();
        let frame = self.describe(cx, true, &mut report.invalid, |id, ids| {
            described.insert(id.clone(), ids.into_iter().cloned().collect::<HashSet<_>>());
        });
        host.present(&frame, &sink);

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
            let id = module.id();
            let fetched = self.fetched.get_mut().get(id).is_some_and(|(epoch, ids)| epoch == &intent.instance && ids.contains(&intent.node));
            if !fetched {
                let targets = described.entry(id.clone()).or_insert_with(|| {
                    let root = module.describe(cx);
                    description_ids(id, &root).unwrap_or_default().into_iter().cloned().collect()
                });
                if !targets.contains(&intent.node) {
                    report.unroutable.push(intent);
                    continue;
                }
            }
            if live_set(&intent) && batch.peek().is_some_and(|next| live_set(next) && next.node == intent.node && next.instance == intent.instance) {
                continue;
            }
            let epoch = intent.instance.clone();
            let outcome = module.handle(cx, intent);
            let id = module.id();
            if module.instance() != epoch {
                self.fetched.get_mut().remove(id);
                described.remove(id);
            }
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
            host.present(&self.describe(cx, true, &mut report.invalid, |_, _| {}), &sink);
        }
        host.apply_effects(&effects);
        report
    }
}

fn description_ids<'a>(id: &ModuleId, root: &'a Node) -> Result<HashSet<&'a NodeId>, Vec<ValidationError>> {
    if &root.id != id.as_node_id() {
        return Err(vec![ValidationError::InvalidModuleRoot { module: id.clone(), node: root.id.clone() }]);
    }
    validate_tree(root, Some(id))
}

fn live_set(intent: &Intent) -> bool {
    intent.phase == Phase::Live && matches!(intent.act, Act::Set(_))
}
