use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::validate::{validate_tree, validate_window};
use crate::{
    Act, Described, Effect, Frame, Host, HostInstance, InstanceEpoch, Intent, IntentQueue, IntentSink, Module, ModuleId, Node, NodeId, NodeKind,
    Phase, Rejection, RowWindow, UndoClass, ValidationError,
};

#[derive(Debug, PartialEq)]
pub enum IntentOutcome {
    Handled(Vec<Effect>),
    Stale,
    Unroutable,
    Invalid,
}

#[derive(Debug, Default, PartialEq)]
pub struct FrameReport {
    /// One entry per post, including coalesced previews (handled with no effects).
    pub outcomes: BTreeMap<u64, IntentOutcome>,
    pub handled: usize,
    pub stale: Vec<Intent>,
    pub unroutable: Vec<Intent>,
    pub invalid: Vec<(ModuleId, Vec<ValidationError>)>,
    pub undo: Vec<(ModuleId, UndoClass)>,
    pub repaint_after_ms: Option<u64>,
}

/// Remember removals as well as additions. A host can dispatch against an
/// older placement or frame until the replacement has been painted.
#[derive(Default)]
struct Fetched {
    ids: HashSet<NodeId>,
    invalidated: HashSet<NodeId>,
}

type FetchedByModule = BTreeMap<ModuleId, (InstanceEpoch, Fetched)>;

fn for_instance<'a>(fetched: &'a mut FetchedByModule, module: &ModuleId, epoch: InstanceEpoch) -> &'a mut Fetched {
    let (stored_epoch, cache) = fetched.entry(module.clone()).or_insert_with(|| (epoch.clone(), Fetched::default()));
    if *stored_epoch != epoch {
        *stored_epoch = epoch;
        *cache = Fetched::default();
    }
    cache
}

pub struct Runtime<Cx> {
    modules: BTreeMap<ModuleId, Box<dyn Module<Cx>>>,
    fetched: RefCell<FetchedByModule>,
    queue: IntentQueue,
    last_frame: Frame,
    /// Application-selected modules for the presenting host.
    pub visible: BTreeSet<ModuleId>,
}

impl<Cx> Default for Runtime<Cx> {
    fn default() -> Self {
        Self {
            modules: BTreeMap::new(),
            fetched: RefCell::default(),
            queue: IntentQueue::new(),
            last_frame: Frame::default(),
            visible: BTreeSet::new(),
        }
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
        self.describe(cx, |_| true, &mut Vec::new())
    }

    pub fn last_frame(&self) -> &Frame {
        &self.last_frame
    }

    /// Describe only the requested registrations, e.g. hidden modules missing from a host snapshot.
    pub fn describe_matching(&self, cx: &Cx, include: impl Fn(&ModuleId) -> bool) -> Frame {
        self.describe(cx, include, &mut Vec::new())
    }

    fn describe(&self, cx: &Cx, include: impl Fn(&ModuleId) -> bool, invalid: &mut Vec<(ModuleId, Vec<ValidationError>)>) -> Frame {
        let mut frame = Frame::default();
        for (id, module) in &self.modules {
            if !include(id) {
                continue;
            }
            let root = module.describe(cx);
            match description_ids(id, &root) {
                Ok(ids) => {
                    let instance = module.instance();
                    self.described(id, &instance, &ids);
                    frame.modules.push(Described { module: id.clone(), role: module.role(), instance, root });
                }
                Err(errors) => {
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

    /// Validate new placement snapshots once. An unchanged shared snapshot is immutable.
    pub fn placement(&self, cx: &Cx, id: &str, previous: Option<&std::sync::Arc<Described>>) -> Option<std::sync::Arc<Described>> {
        let module = self.modules.get(id)?;
        let placement = module.placement(cx);
        if placement.module != *module.id() || placement.role != module.role() || placement.instance != module.instance() {
            return None;
        }
        if previous.is_none_or(|old| !std::sync::Arc::ptr_eq(old, &placement)) {
            // A snapshot new to this host may have been retained before
            // invalidation. Only a current description or fetch restores IDs.
            description_ids(module.id(), &placement.root).ok()?;
        }
        Some(placement)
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

    fn described(&self, module: &ModuleId, epoch: &InstanceEpoch, ids: &HashSet<&NodeId>) {
        if let Some((stored_epoch, cache)) = self.fetched.borrow_mut().get_mut(module)
            && stored_epoch == epoch
        {
            cache.invalidated.retain(|node| !ids.contains(node));
        }
    }

    fn remember(&self, module: &ModuleId, epoch: InstanceEpoch, ids: HashSet<&NodeId>) {
        let mut fetched = self.fetched.borrow_mut();
        let cache = for_instance(&mut fetched, module, epoch);
        for id in ids {
            cache.invalidated.remove(id);
            cache.ids.insert(id.clone());
        }
    }

    pub fn frame(&mut self, cx: &mut Cx, host: &mut dyn Host) -> FrameReport {
        let mut report = FrameReport::default();
        let sink = self.post();
        let frame = self.describe(cx, |id| self.visible.contains(id), &mut report.invalid);
        host.present(&frame, &sink);
        let effects = self.dispatch(cx, &frame.modules, false, &mut report);
        self.last_frame = frame;
        if report.handled > 0 || report.repaint_after_ms.is_some() {
            self.last_frame = self.describe(cx, |id| self.visible.contains(id), &mut report.invalid);
            host.present(&self.last_frame, &sink);
        }
        host.apply_effects(&effects);
        report
    }

    /// A separately placed surface already painted this snapshot. Dispatch its
    /// input now and let the next paint refresh it without allocating the band twice.
    pub fn dispatch_presented(&mut self, cx: &mut Cx, frame: &Frame, host: &mut dyn Host) -> FrameReport {
        self.apply_presented(cx, &frame.modules, false, host)
    }

    /// A placement can contain just the active tab. Queued intents from other
    /// hosts still route against the full module if their node is outside it.
    pub fn dispatch_placement(&mut self, cx: &mut Cx, placement: &Described, host: &mut dyn Host) -> FrameReport {
        self.apply_presented(cx, std::slice::from_ref(placement), true, host)
    }

    fn apply_presented(&mut self, cx: &mut Cx, modules: &[Described], partial: bool, host: &mut dyn Host) -> FrameReport {
        let mut report = FrameReport::default();
        let effects = self.dispatch(cx, modules, partial, &mut report);
        host.apply_effects(&effects);
        report
    }

    fn dispatch(&mut self, cx: &mut Cx, modules: &[Described], partial: bool, report: &mut FrameReport) -> Vec<(ModuleId, Effect)> {
        let mut effects = Vec::new();
        let mut batch = self.queue.drain().into_iter().peekable();
        let mut targets = BTreeMap::new();
        while let Some(post) = batch.next() {
            let intent = post.intent;
            let Some(module) = self.modules.get_mut(intent.node.first_segment()) else {
                report.outcomes.insert(post.sequence, IntentOutcome::Unroutable);
                report.unroutable.push(intent);
                continue;
            };
            if intent.instance != module.instance() {
                report.outcomes.insert(post.sequence, IntentOutcome::Stale);
                report.stale.push(intent);
                continue;
            }
            let id = module.id();
            let fetched = self.fetched.get_mut().get(id).filter(|(epoch, _)| epoch == &intent.instance);
            // A retained placement can predate revocation. Only the current
            // validated description can restore a revoked inline row.
            if fetched.is_some_and(|(_, cache)| cache.invalidated.contains(&intent.node)) {
                let root = module.describe(cx);
                let Ok(ids) = description_ids(id, &root) else {
                    report.outcomes.insert(post.sequence, IntentOutcome::Invalid);
                    continue;
                };
                if !ids.contains(&intent.node) {
                    report.outcomes.insert(post.sequence, IntentOutcome::Unroutable);
                    report.unroutable.push(intent);
                    continue;
                }
                if let Some((_, cache)) = self.fetched.get_mut().get_mut(id) {
                    cache.invalidated.remove(&intent.node);
                }
                targets.insert(id.clone(), Some(node_ids(&root)));
            } else if !fetched.is_some_and(|(_, cache)| cache.ids.contains(&intent.node)) {
                let nodes = targets.entry(id.clone()).or_insert_with(|| {
                    if report.handled == 0 && report.repaint_after_ms.is_none() && report.invalid.iter().any(|(invalid, _)| invalid == id) {
                        None
                    } else {
                        if report.handled == 0
                            && report.repaint_after_ms.is_none()
                            && let Some(m) = modules.iter().find(|m| &m.module == id && m.instance == intent.instance)
                        {
                            let ids = node_ids(&m.root);
                            if !partial || ids.contains(&intent.node) {
                                return Some(ids);
                            }
                        }
                        let root = module.describe(cx);
                        (&root.id == id.as_node_id() && validate_tree(&root, Some(id)).is_ok()).then(|| node_ids(&root))
                    }
                });
                let Some(nodes) = nodes else {
                    report.outcomes.insert(post.sequence, IntentOutcome::Invalid);
                    continue;
                };
                if !nodes.contains(&intent.node) {
                    report.outcomes.insert(post.sequence, IntentOutcome::Unroutable);
                    report.unroutable.push(intent);
                    continue;
                }
            }
            if live_set(&intent)
                && batch.peek().is_some_and(|next| {
                    next.host == post.host && live_set(&next.intent) && next.intent.node == intent.node && next.intent.instance == intent.instance
                })
            {
                report.outcomes.insert(post.sequence, IntentOutcome::Handled(Vec::new()));
                continue;
            }
            let epoch = intent.instance.clone();
            let outcome = match module.handle_from(cx, post.host, intent) {
                Ok(outcome) => outcome,
                Err(Rejection::Stale(input)) => {
                    report.outcomes.insert(post.sequence, IntentOutcome::Stale);
                    report.stale.push(*input);
                    continue;
                }
                Err(rejection @ (Rejection::Invalid | Rejection::Invalidated(_))) => {
                    if let Rejection::Invalidated(removed) = rejection
                        && epoch == module.instance()
                    {
                        let cache = for_instance(self.fetched.get_mut(), module.id(), epoch);
                        for target in removed {
                            cache.ids.remove(&target);
                            cache.invalidated.insert(target);
                        }
                    }
                    // A rejected candidate can revoke a preview and expose a validation error.
                    targets.clear();
                    effects.push((module.id().clone(), Effect::WakeAfter { ms: 0 }));
                    report.repaint_after_ms = Some(0);
                    report.outcomes.insert(post.sequence, IntentOutcome::Invalid);
                    continue;
                }
            };
            // A handler can change any module's description through the shared context.
            targets.clear();
            let id = module.id();
            if module.instance() != epoch {
                self.fetched.get_mut().remove(id);
            }
            report.handled += 1;
            report.undo.push((id.clone(), outcome.undo));
            for effect in &outcome.effects {
                if let Effect::WakeAfter { ms } = effect {
                    report.repaint_after_ms = Some(report.repaint_after_ms.map_or(*ms, |prior| prior.min(*ms)));
                }
                effects.push((id.clone(), effect.clone()));
            }
            report.outcomes.insert(post.sequence, IntentOutcome::Handled(outcome.effects));
        }

        effects
    }
}

fn node_ids(root: &Node) -> BTreeSet<NodeId> {
    let mut ids = BTreeSet::new();
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        ids.insert(node.id.clone());
        if let NodeKind::Collection(collection) = &node.kind {
            ids.extend(collection.window.rows.iter().map(|row| row.id.clone()));
        }
        pending.extend(node.children());
    }
    ids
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InstanceEpoch, Outcome, Role, TestHost, ValueData};

    struct Probe(ModuleId);

    impl Module<()> for Probe {
        fn id(&self) -> &ModuleId {
            &self.0
        }
        fn role(&self) -> Role {
            Role::Inspector
        }
        fn instance(&self) -> InstanceEpoch {
            InstanceEpoch { module: self.0.to_string(), instance: 1 }
        }
        fn describe(&self, _: &()) -> Node {
            Node { id: self.0.as_node_id().clone(), kind: NodeKind::FocusScope { children: Vec::new() }, hints: Default::default() }
        }
        fn handle(&mut self, _: &mut (), _: Intent) -> Outcome {
            Outcome { effects: vec![Effect::WakeAfter { ms: 10 }], ..Default::default() }
        }
    }

    #[test]
    fn frame_reports_coalesced_and_dispatched_posts_by_sequence() {
        let module = Probe(ModuleId::new("probe").unwrap());
        let preview =
            Intent { node: module.id().as_node_id().clone(), instance: module.instance(), act: Act::Set(ValueData::Integer(1)), phase: Phase::Live };
        let mut rt = Runtime::new();
        rt.visible.insert(module.id().clone());
        rt.register(Box::new(module));
        let first = rt.post().post_tracked(preview.clone()).unwrap();
        let second = rt.post().post_tracked(preview).unwrap();
        let report = rt.frame(&mut (), &mut TestHost::default());
        assert_eq!(report.handled, 1);
        assert_eq!(
            report.outcomes,
            BTreeMap::from([(first, IntentOutcome::Handled(vec![])), (second, IntentOutcome::Handled(vec![Effect::WakeAfter { ms: 10 }]))])
        );
    }
}
