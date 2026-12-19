use std::cell::Cell;
use std::collections::BTreeSet;

use solidcraft_ui_intent::*;

fn id(path: &str) -> NodeId {
    NodeId::new(path).unwrap()
}

fn node(id: NodeId, kind: NodeKind) -> Node {
    Node { id, kind, hints: Hints::default() }
}

#[derive(Default)]
struct Context {
    count: i64,
    describes: Cell<usize>,
    seen: Vec<Intent>,
    override_root: Option<Node>,
    row_badges: Vec<Node>,
    details_removed: bool,
    inline: Option<RowWindow>,
    retained: Option<std::sync::Arc<Described>>,
}

struct Counter {
    id: ModuleId,
    session: u64,
}

impl Module<Context> for Counter {
    fn id(&self) -> &ModuleId {
        &self.id
    }

    fn role(&self) -> Role {
        Role::ToolPanel
    }

    fn instance(&self) -> InstanceEpoch {
        InstanceEpoch { module: self.id.to_string(), instance: self.session }
    }

    fn placement(&self, cx: &Context) -> std::sync::Arc<Described> {
        cx.retained.clone().unwrap_or_else(|| {
            std::sync::Arc::new(Described { module: self.id.clone(), role: self.role(), instance: self.instance(), root: self.describe(cx) })
        })
    }

    fn describe(&self, cx: &Context) -> Node {
        cx.describes.set(cx.describes.get() + 1);
        if let Some(root) = &cx.override_root {
            return root.clone();
        }
        let root = self.id.as_node_id();
        let count = NodeKind::Value(ValueNode {
            label: Some(Text::User("Count".into())),
            ty: ValueType::Integer { min: None, max: None },
            value: ValueData::Integer(cx.count),
            revision: cx.seen.len() as u64,
            availability: Availability::Enabled,
            commit: CommitPolicy::OnSubmit,
            help: None,
        });
        let lazy = NodeKind::Deferred { key: "details".into(), placeholder: None };
        let list = NodeKind::Collection(Collection {
            shape: CollectionShape::List,
            columns: vec![],
            total_rows: 10,
            window: cx.inline.clone().unwrap_or(RowWindow { start: 0, rows: vec![] }),
            selection_actions: vec![],
            reorder: None,
            drag: None,
        });
        let mut children =
            vec![node(root.child("value").unwrap(), count), node(root.child("more").unwrap(), lazy), node(root.child("items").unwrap(), list)];
        let subject = if self.session == 1 && cx.count == 0 { "old" } else { "new" };
        children.push(node(root.child(subject).unwrap(), NodeKind::Separator));
        node(root.clone(), NodeKind::FocusScope { children })
    }

    fn handle(&mut self, cx: &mut Context, intent: Intent) -> Outcome {
        let mut outcome = Outcome::default();
        match &intent.act {
            Act::Set(ValueData::Integer(value)) => {
                cx.count = *value;
                if intent.phase == Phase::Commit {
                    outcome.undo = UndoClass::Document;
                }
            }
            Act::Dismiss => self.session += 1,
            Act::Focus => {
                outcome.effects.push(Effect::FocusRequest { node: intent.node.clone(), reason: FocusReason::User });
                outcome.effects.push(Effect::WakeAfter { ms: 40 });
                outcome.undo = UndoClass::Ui;
            }
            Act::Gesture(GesturePhase::Update { dt_ms }) => outcome.effects.push(Effect::WakeAfter { ms: *dt_ms }),
            _ => {}
        }
        cx.seen.push(intent);
        outcome
    }

    fn handle_from(&mut self, cx: &mut Context, _: HostInstance, input: Intent) -> Result<Outcome, Rejection> {
        if input.act == Act::Activate && input.node == id("counter/more") {
            cx.details_removed = true;
            cx.row_badges.clear();
            let mut removed = vec![id("counter/details"), id("counter/badge")];
            if let Some(window) = cx.inline.take() {
                removed.extend(window.rows.into_iter().map(|row| row.id));
            }
            return Err(Rejection::Invalidated(removed));
        }
        Ok(self.handle(cx, input))
    }

    fn fill(&self, cx: &Context, key: &str) -> Option<Node> {
        (key == "details" && !cx.details_removed).then(|| node(self.id.as_node_id().child("details").unwrap(), NodeKind::Separator))
    }

    fn rows(&self, cx: &Context, collection: &NodeId, start: u32, len: u32) -> Option<RowWindow> {
        if collection != &self.id.as_node_id().child("items").unwrap() {
            return None;
        }
        let rows = (start..start.saturating_add(len).min(10))
            .map(|n| Row {
                id: collection.child(&n.to_string()).unwrap(),
                label: Text::User(n.to_string()),
                depth: 0,
                icon: None,
                expanded: None,
                selected: false,
                cells: vec![],
                badges: cx.row_badges.clone(),
                actions: vec![],
                availability: Availability::Enabled,
            })
            .collect();
        Some(RowWindow { start, rows })
    }
}

fn fixture() -> (Runtime<Context>, Context, TestHost) {
    let mut runtime = Runtime::new();
    let module = ModuleId::new("counter").unwrap();
    runtime.visible.insert(module.clone());
    runtime.register(Box::new(Counter { id: module, session: 1 }));
    (runtime, Context::default(), TestHost::default())
}

fn intent(act: Act, phase: Phase) -> Intent {
    Intent { node: id("counter/value"), instance: InstanceEpoch { module: "counter".into(), instance: 1 }, act, phase }
}

fn set(value: i64, phase: Phase) -> Intent {
    intent(Act::Set(ValueData::Integer(value)), phase)
}

#[test]
fn interleaved_sinks_reach_the_module_in_arrival_order() {
    let (mut runtime, mut cx, mut host) = fixture();
    let first = runtime.post();
    let second = first.for_host(HostInstance(2));
    let inputs = [set(3, Phase::Commit), set(1, Phase::Commit), set(2, Phase::Commit)];
    for (sink, input) in [&first, &second, &first].into_iter().zip(&inputs) {
        sink.post(input.clone()).unwrap();
    }
    assert_eq!(runtime.frame(&mut cx, &mut host).handled, 3);
    assert_eq!(cx.seen, inputs);
}

#[test]
fn stamps_identify_the_host_and_increase_across_drains_and_threads() {
    let mut queue = IntentQueue::new();
    let main = queue.sink(HostInstance(1));
    let worker = main.for_host(HostInstance(2));
    let input = set(1, Phase::Commit);
    let post_many = |sink: IntentSink| {
        for _ in 0..50 {
            sink.post(input.clone()).unwrap();
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(|| post_many(worker));
        post_many(main.clone());
    });
    let batch = queue.drain();
    assert_eq!(batch.iter().map(|item| item.sequence).collect::<Vec<_>>(), (1..=100).collect::<Vec<_>>());
    for host in [HostInstance(1), HostInstance(2)] {
        assert_eq!(batch.iter().filter(|item| item.host == host).count(), 50);
    }
    main.post(input.clone()).unwrap();
    assert_eq!(queue.drain(), [StampedIntent { host: HostInstance(1), sequence: 101, intent: input.clone() }]);
    drop(queue);
    assert_eq!(main.post(input), Err(PostError::Closed));
}

#[test]
fn coalesces_only_consecutive_live_sets_for_the_same_node() {
    use Phase::*;
    let (mut runtime, mut cx, mut host) = fixture();
    let other = Intent { node: id("counter/more"), ..set(5, Live) };
    let hover = intent(Act::Hover(true), Live);
    let inputs = [set(1, Live), set(2, Live), set(3, Commit), set(4, Live), other.clone(), set(6, Live), hover.clone(), set(7, Live), set(8, Cancel)];
    for input in inputs {
        host.queue(input);
    }
    let expected = [set(2, Live), set(3, Commit), set(4, Live), other, set(6, Live), hover, set(7, Live), set(8, Cancel)];
    let report = runtime.frame(&mut cx, &mut host);
    assert_eq!(report.handled, expected.len());
    assert_eq!(cx.seen, expected);
}

#[test]
fn checks_the_current_epoch_after_each_handler_and_reports_every_stale_input() {
    let (mut runtime, mut cx, mut host) = fixture();
    let dismiss = intent(Act::Dismiss, Phase::Commit);
    let obsolete = set(9, Phase::Live);
    host.queue(dismiss.clone());
    host.queue(obsolete.clone());
    host.queue(obsolete.clone());
    let report = runtime.frame(&mut cx, &mut host);
    assert_eq!(report.stale, [obsolete.clone(), obsolete]);
    assert_eq!(report.handled, 1);
    assert_eq!(cx.seen, [dismiss]);
    assert_eq!(cx.count, 0);
    assert_eq!(host.last_frame().unwrap().modules[0].instance.instance, 2);
}

#[test]
fn a_stale_live_set_cannot_replace_a_current_preview() {
    let (mut runtime, mut cx, mut host) = fixture();
    let valid = set(7, Phase::Live);
    let mut stale = set(2, Phase::Live);
    stale.instance.instance = 0;
    host.queue(valid);
    host.queue(stale.clone());
    let report = runtime.frame(&mut cx, &mut host);
    assert_eq!(report.stale, [stale]);
    assert_eq!(cx.count, 7);
}

#[test]
fn routing_uses_current_nodes_after_context_or_epoch_changes() {
    for (change, epoch) in [(set(1, Phase::Commit), 1), (intent(Act::Dismiss, Phase::Commit), 2)] {
        let (mut runtime, mut cx, mut host) = fixture();
        host.queue(change);
        let target = |path| Intent { node: id(path), instance: InstanceEpoch { module: "counter".into(), instance: epoch }, ..set(1, Phase::Commit) };
        let removed = target("counter/old");
        let added = target("counter/new");
        host.queue(removed.clone());
        host.queue(added.clone());
        let report = runtime.frame(&mut cx, &mut host);
        assert_eq!(report.unroutable, [removed]);
        assert_eq!(report.handled, 2);
        assert_eq!(cx.seen.last(), Some(&added));
    }
}

#[test]
fn unknown_module_is_reported_by_first_segment() {
    let (mut runtime, mut cx, mut host) = fixture();
    let unknown = Intent { node: id("counterfeit/value"), ..set(5, Phase::Live) };
    host.queue(unknown.clone());
    let report = runtime.frame(&mut cx, &mut host);
    assert_eq!(report.unroutable, [unknown]);
    assert_eq!(report.handled, 0);
    assert!(cx.seen.is_empty());
}

#[test]
fn exactly_one_settle_pass_follows_a_nonempty_handled_batch() {
    let (mut runtime, mut cx, mut host) = fixture();
    let mut stale = set(5, Phase::Commit);
    stale.instance.instance = 0;
    host.queue(stale);
    assert_eq!(runtime.frame(&mut cx, &mut host).handled, 0);
    assert_eq!((cx.describes.get(), host.frames.len()), (1, 1));
    host.queue(set(4, Phase::Commit));
    host.queue(set(8, Phase::Commit));
    assert_eq!(runtime.frame(&mut cx, &mut host).handled, 2);
    // One routing refresh between handlers, with only the final settle presented.
    assert_eq!((cx.describes.get(), host.frames.len()), (4, 3));
    assert!(matches!(&host.find(&id("counter/value")).unwrap().kind, NodeKind::Value(ValueNode { value: ValueData::Integer(8), .. })));
    assert_eq!(runtime.frame(&mut cx, &mut host).handled, 0);
    assert_eq!((cx.describes.get(), host.frames.len()), (5, 4));
}

#[test]
fn settle_posts_stay_queued_until_the_next_frame() {
    struct SettleHost(TestHost);
    impl Host for SettleHost {
        fn caps(&self) -> HostCaps {
            self.0.caps()
        }
        fn present(&mut self, frame: &Frame, sink: &IntentSink) {
            if self.0.frames.len() == 1 {
                self.0.queue(set(2, Phase::Commit));
            }
            self.0.present(frame, sink);
        }
        fn apply_effects(&mut self, effects: &[(ModuleId, Effect)]) {
            self.0.apply_effects(effects);
        }
    }
    let (mut runtime, mut cx, host) = fixture();
    let mut host = SettleHost(host);
    host.0.queue(set(1, Phase::Commit));
    assert_eq!(runtime.frame(&mut cx, &mut host).handled, 1);
    assert_eq!((cx.count, host.0.frames.len()), (1, 2));
    assert_eq!(runtime.frame(&mut cx, &mut host).handled, 1);
    assert_eq!((cx.count, host.0.frames.len()), (2, 4));
}

#[test]
fn effects_and_undo_keep_handler_order_and_repaint_uses_the_minimum_wake() {
    let (mut runtime, mut cx, mut host) = fixture();
    let module = ModuleId::new("counter").unwrap();
    host.queue(intent(Act::Focus, Phase::Live));
    for dt_ms in [7, 20] {
        host.queue(intent(Act::Gesture(GesturePhase::Update { dt_ms }), Phase::Live));
    }
    host.queue(set(1, Phase::Commit));
    let report = runtime.frame(&mut cx, &mut host);
    let effects = [
        Effect::FocusRequest { node: id("counter/value"), reason: FocusReason::User },
        Effect::WakeAfter { ms: 40 },
        Effect::WakeAfter { ms: 7 },
        Effect::WakeAfter { ms: 20 },
    ];
    assert_eq!(host.effects(), effects.map(|effect| (module.clone(), effect)));
    assert_eq!(report.repaint_after_ms, Some(7));
    assert_eq!(report.undo, [UndoClass::Ui, UndoClass::None, UndoClass::None, UndoClass::Document].map(|undo| (module.clone(), undo)));
    assert_eq!(runtime.frame(&mut cx, &mut host).repaint_after_ms, None);
}

#[test]
fn invalid_descriptions_are_reported_and_omitted() {
    let (mut runtime, mut cx, mut host) = fixture();
    let module = ModuleId::new("counter").unwrap();
    let leaf = node(id("counter/value"), NodeKind::Separator);
    for (root, error) in [
        (leaf.clone(), ValidationError::InvalidModuleRoot { module: module.clone(), node: leaf.id.clone() }),
        (node(id("counter"), NodeKind::FocusScope { children: vec![leaf.clone(), leaf.clone()] }), ValidationError::DuplicateId { id: leaf.id }),
        (
            node(id("counter"), NodeKind::FocusScope { children: vec![node(id("counterfeit/value"), NodeKind::Separator)] }),
            ValidationError::OutsideModule { module: module.clone(), node: id("counterfeit/value") },
        ),
    ] {
        cx.override_root = Some(root);
        let report = runtime.frame(&mut cx, &mut host);
        assert_eq!(report.invalid, [(module.clone(), vec![error])]);
        assert!(host.last_frame().unwrap().modules.is_empty());
        assert!(runtime.describe_all(&cx).modules.is_empty());
    }
}

#[test]
fn deferred_fill_and_row_window_use_the_addressed_module() {
    let (mut runtime, mut cx, mut host) = fixture();
    runtime.frame(&mut cx, &mut host);
    let NodeKind::Deferred { key, .. } = &host.find(&id("counter/more")).unwrap().kind else { panic!("expected deferred node") };
    let module = &host.last_frame().unwrap().modules[0].module;
    assert_eq!(runtime.fill(&cx, module, key).unwrap().id, id("counter/details"));
    assert_eq!(runtime.fill(&cx, module, "unknown"), None);
    let collection = host.find(&id("counter/items")).unwrap();
    let window = runtime.rows(&cx, collection, 6, 2).unwrap();
    assert_eq!(window.start, 6);
    assert_eq!(window.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["counter/items/6", "counter/items/7"]);
    let unknown = Node { id: id("unknown/items"), ..collection.clone() };
    assert_eq!(runtime.rows(&cx, &unknown, 6, 2), None);
}

#[test]
fn fetched_row_selection_is_admitted_only_for_its_epoch() {
    let (mut runtime, mut cx, mut host) = fixture();
    let row = id("counter/items/6");
    let select = Intent { node: row.clone(), ..intent(Act::Select { ids: vec![row], mode: SelectMode::Replace }, Phase::Commit) };
    host.queue(select.clone());
    assert_eq!(runtime.frame(&mut cx, &mut host).unroutable, std::slice::from_ref(&select));

    runtime.rows(&cx, host.find(&id("counter/items")).unwrap(), 6, 2).unwrap();
    host.queue(select.clone());
    assert_eq!(runtime.frame(&mut cx, &mut host).handled, 1);
    assert_eq!(cx.seen, std::slice::from_ref(&select));

    let dismiss = intent(Act::Dismiss, Phase::Commit);
    host.queue(dismiss.clone());
    host.queue(select.clone());
    let mut current = select.clone();
    current.instance.instance += 1;
    host.queue(current.clone());
    let report = runtime.frame(&mut cx, &mut host);
    assert_eq!(report.stale, std::slice::from_ref(&select));
    assert_eq!(report.unroutable, [current]);
    assert_eq!(cx.seen, [select, dismiss]);
}

#[test]
fn filled_node_receives_intents_after_validation() {
    let (mut runtime, mut cx, mut host) = fixture();
    let target = runtime.fill(&cx, &ModuleId::new("counter").unwrap(), "details").unwrap();
    let focus = Intent { node: target.id, ..intent(Act::Focus, Phase::Commit) };
    host.queue(focus.clone());
    assert_eq!(runtime.frame(&mut cx, &mut host).handled, 1);
    assert_eq!(cx.seen, [focus]);
}

#[test]
fn rejection_refresh_reports_an_unchanged_invalid_module_once() {
    let (mut runtime, mut cx, mut host) = fixture();
    let other = ModuleId::new("other").unwrap();
    runtime.visible.insert(other.clone());
    runtime.register(Box::new(Counter { id: other.clone(), session: 1 }));
    // This root belongs to the counter alone. Both descriptions of the
    // other module fail, including the refresh after the rejected action.
    cx.override_root = Some(node(id("counter"), NodeKind::FocusScope { children: vec![node(id("counter/more"), NodeKind::Separator)] }));
    let trigger = Intent { node: id("counter/more"), ..intent(Act::Activate, Phase::Commit) };
    let posted = runtime.post().post_tracked(trigger).unwrap();
    let report = runtime.frame(&mut cx, &mut host);
    assert_eq!(report.outcomes[&posted], IntentOutcome::Invalid);
    assert!(cx.details_removed);
    assert_eq!(cx.describes.get(), 4);
    assert_eq!(report.invalid.len(), 1);
    assert_eq!(report.invalid[0].0, other);
}

#[test]
fn rejection_revokes_removed_fill_and_row_targets_but_keeps_the_rest() {
    let (mut runtime, mut cx, mut host) = fixture();
    cx.row_badges.push(node(id("counter/badge"), NodeKind::Separator));
    runtime.frame(&mut cx, &mut host);
    let module = ModuleId::new("counter").unwrap();
    let target = runtime.fill(&cx, &module, "details").unwrap();
    runtime.rows(&cx, host.find(&id("counter/items")).unwrap(), 6, 1).unwrap();
    let trigger = Intent { node: id("counter/more"), ..intent(Act::Activate, Phase::Commit) };
    let removed = Intent { node: target.id, ..set(12, Phase::Commit) };
    let badge = Intent { node: id("counter/badge"), ..intent(Act::Focus, Phase::Commit) };
    let row = Intent { node: id("counter/items/6"), ..intent(Act::Focus, Phase::Commit) };
    let posted = runtime.post().post_tracked(trigger).unwrap();
    for input in [removed.clone(), badge.clone(), row.clone()] {
        runtime.post().post(input).unwrap();
    }
    let report = runtime.frame(&mut cx, &mut host);
    assert_eq!(report.outcomes[&posted], IntentOutcome::Invalid);
    assert_eq!(report.unroutable, [removed, badge]);
    assert_eq!(cx.seen, [row]);
    assert_eq!(cx.count, 0);
    assert_eq!(runtime.fill(&cx, &module, "details"), None);
}

#[test]
fn invalidated_rows_cannot_return_through_old_frames_or_placements() {
    let (mut runtime, mut cx, mut host) = fixture();
    runtime.frame(&mut cx, &mut host);
    let list = host.find(&id("counter/items")).unwrap().clone();
    let window = runtime.rows(&cx, &list, 6, 1).unwrap();
    cx.inline = Some(window.clone());
    runtime.rows(&cx, &list, 7, 1).unwrap();
    let frame = runtime.describe_all(&cx);
    let placement = &frame.modules[0];
    let retained = runtime.placement(&cx, "counter", None).unwrap();
    cx.retained = Some(retained.clone());
    let row = Intent { node: id("counter/items/6"), ..intent(Act::Focus, Phase::Commit) };
    let other = Intent { node: id("counter/items/7"), ..intent(Act::Focus, Phase::Commit) };
    let revoke = Intent { node: id("counter/more"), ..intent(Act::Activate, Phase::Commit) };
    let sink = runtime.post();
    sink.post(revoke.clone()).unwrap();
    runtime.dispatch_presented(&mut cx, &frame, &mut host);
    sink.post(row.clone()).unwrap();
    let report = runtime.dispatch_presented(&mut cx, &frame, &mut host);
    assert_eq!(report.unroutable, std::slice::from_ref(&row));
    sink.post(row.clone()).unwrap();
    sink.post(other.clone()).unwrap();
    let report = runtime.dispatch_placement(&mut cx, placement, &mut host);
    assert_eq!(report.unroutable, std::slice::from_ref(&row));
    assert_eq!(cx.seen, [other]);

    // A second host has never seen this retained placement. It must not
    // restore the removed inline row by requesting the same Arc again.
    let requested = runtime.placement(&cx, "counter", None).unwrap();
    assert!(std::sync::Arc::ptr_eq(&requested, &retained));
    sink.post(row.clone()).unwrap();
    assert_eq!(runtime.dispatch_placement(&mut cx, &requested, &mut host).unroutable, std::slice::from_ref(&row));

    // A new placement can show the restored row before describe_all.
    cx.inline = Some(window.clone());
    cx.retained = None;
    let current = runtime.placement(&cx, "counter", None).unwrap();
    sink.post(row.clone()).unwrap();
    assert_eq!(runtime.dispatch_placement(&mut cx, &current, &mut host).handled, 1);
    sink.post(revoke.clone()).unwrap();
    runtime.dispatch_placement(&mut cx, placement, &mut host);

    // Neither observing a temporary inline row nor dispatching to it
    // restores the fetched cache. An old frame can outlive both.
    for dispatch in [false, true] {
        cx.inline = Some(window.clone());
        let temporary = runtime.describe_all(&cx);
        if dispatch {
            sink.post(row.clone()).unwrap();
            assert_eq!(runtime.dispatch_presented(&mut cx, &temporary, &mut host).handled, 1);
        }
        cx.inline = None;
        sink.post(row.clone()).unwrap();
        assert_eq!(runtime.dispatch_presented(&mut cx, &frame, &mut host).unroutable, std::slice::from_ref(&row));
        sink.post(row.clone()).unwrap();
        assert_eq!(runtime.dispatch_placement(&mut cx, &requested, &mut host).unroutable, std::slice::from_ref(&row));
    }

    // A validated description can restore the inline row. A subsequent
    // invalidation can also be lifted by fetching just that window again.
    cx.inline = Some(window);
    let fresh = runtime.describe_all(&cx);
    sink.post(row.clone()).unwrap();
    assert_eq!(runtime.dispatch_presented(&mut cx, &fresh, &mut host).handled, 1);
    sink.post(revoke).unwrap();
    runtime.dispatch_placement(&mut cx, placement, &mut host);
    sink.post(row.clone()).unwrap();
    assert_eq!(runtime.dispatch_placement(&mut cx, placement, &mut host).handled, 0);
    runtime.rows(&cx, &list, 6, 1).unwrap();
    sink.post(row).unwrap();
    assert_eq!(runtime.dispatch_placement(&mut cx, placement, &mut host).handled, 1);
}

#[test]
fn returned_window_must_fit_the_collection_snapshot() {
    let (mut runtime, mut cx, mut host) = fixture();
    runtime.frame(&mut cx, &mut host);
    let mut node = host.find(&id("counter/items")).unwrap().clone();
    assert_eq!(runtime.rows(&cx, &node, 10, 1), Some(RowWindow { start: 10, rows: vec![] }));
    assert_eq!(runtime.rows(&cx, &node, 11, 1), None);
    let NodeKind::Collection(collection) = &mut node.kind else { panic!("expected collection") };
    collection.total_rows = 9;
    assert_eq!(runtime.rows(&cx, &node, 8, 2), None);
}

#[test]
fn a_window_cannot_introduce_a_node_owned_by_another_module() {
    let (mut runtime, mut cx, mut host) = fixture();
    runtime.frame(&mut cx, &mut host);
    cx.row_badges.push(node(id("other/badge"), NodeKind::Separator));
    assert_eq!(runtime.rows(&cx, host.find(&id("counter/items")).unwrap(), 0, 1), None);
    let row = Intent { node: id("counter/items/0"), ..intent(Act::Focus, Phase::Commit) };
    host.queue(row.clone());
    assert_eq!(runtime.frame(&mut cx, &mut host).unroutable, [row]);
}

#[test]
fn describe_all_includes_hidden_modules_and_preserves_identity() {
    let (mut runtime, mut cx, mut host) = fixture();
    runtime.visible.clear();
    runtime.frame(&mut cx, &mut host);
    assert_eq!(cx.describes.get(), 0);
    assert!(host.last_frame().unwrap().modules.is_empty());
    let frame = runtime.describe_all(&cx);
    let description = &frame.modules[0];
    assert_eq!(description.module.as_str(), "counter");
    assert_eq!(description.root.id, id("counter"));
    assert_eq!(description.role, Role::ToolPanel);
    assert_eq!(description.instance, InstanceEpoch { module: "counter".into(), instance: 1 });
    assert_eq!(serde_json::from_value::<Frame>(serde_json::to_value(&frame).unwrap()).unwrap(), frame);
}

#[test]
fn module_ids_validate_a_single_segment_on_construction_and_decode() {
    for invalid in ["", "counter/items", "Counter", &"x".repeat(MAX_ID_BYTES + 1)] {
        assert!(ModuleId::new(invalid).is_err());
        assert!(serde_json::from_value::<ModuleId>(serde_json::json!(invalid)).is_err());
    }
    let valid = "tool_panel.2:abc-1";
    assert_eq!(ModuleId::new(valid).unwrap(), serde_json::from_value(serde_json::json!(valid)).unwrap());
}

#[test]
fn test_host_declares_every_act_and_agent_input() {
    let caps = TestHost::default().caps();
    assert_eq!(caps.inputs, BTreeSet::from([InputSource::Agent]));
    let schema = schemars::schema_for!(ActKind);
    assert_eq!(caps.producible.len(), schema.get("enum").unwrap().as_array().unwrap().len());
    assert_eq!(serde_json::from_value::<HostCaps>(serde_json::to_value(&caps).unwrap()).unwrap(), caps);
}

mod manipulation_edits {
    use super::*;
    use manipulation::{Binding, Candidate, Capture, Datum, Edit, EditSession, ManipulationSet, Motion, Operation};

    const FIRST: HostInstance = HostInstance(1);
    const SECOND: HostInstance = HostInstance(2);
    const TOKEN: Capture = Capture { id: 8, revision: 3 };

    #[derive(Clone, Debug, PartialEq)]
    struct Draft {
        xy: [f64; 2],
        expression: String,
        sum: f64,
    }

    fn initial() -> Draft {
        Draft { xy: [2.0, 3.0], expression: "1 + 1".into(), sum: 5.0 }
    }

    fn reduce(draft: &mut Draft, values: &[(NodeId, ValueData)]) -> Result<(), String> {
        for (field, value) in values {
            let ValueData::Length(n) = value else { return Err("wrong unit".into()) };
            match field.as_str() {
                "panel/x" => {
                    draft.xy[0] = *n;
                    draft.expression = n.to_string();
                }
                "panel/y" => draft.xy[1] = *n,
                _ => return Err("unknown field".into()),
            }
        }
        draft.sum = draft.xy.iter().sum();
        if draft.sum > 20.0 {
            return Err("combined travel exceeds 20 mm".into());
        }
        Ok(())
    }

    fn describe(draft: &Draft, revision: u64) -> Node {
        let field = |key: &str, n| {
            node(
                id(key),
                NodeKind::Value(ValueNode {
                    label: Some(Text::User(key.into())),
                    ty: ValueType::Length,
                    value: ValueData::Length(n),
                    revision,
                    availability: Availability::Enabled,
                    commit: CommitPolicy::OnRelease,
                    help: None,
                }),
            )
        };
        let children = vec![field("panel/x", draft.xy[0]), field("panel/y", draft.xy[1])];
        let fallback = node(id("panel/fields"), NodeKind::Group { purpose: GroupPurpose::Section, label: None, children });
        let mut x = Binding::length(id("panel/x"));
        x.min = Some(0.0);
        let operation = Operation {
            id: id("panel/slide"),
            datum: Datum { reference: id("panel/base"), frame: manipulation::Frame::World, origin_mm: [0.0; 3] },
            motion: Motion::Translate { offsets: [id("panel/x"), id("panel/y")], directions: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] },
        };
        let set = ManipulationSet::new(vec![x, Binding::length(id("panel/y"))], vec![operation]);
        node(id("panel"), set.canvas(fallback).unwrap())
    }

    fn epoch(instance: u64) -> InstanceEpoch {
        InstanceEpoch { module: "panel".into(), instance }
    }

    fn session(instance: u64) -> EditSession<Draft> {
        EditSession::new(epoch(instance), &describe(&initial(), TOKEN.revision), initial()).unwrap()
    }

    struct Panel(ModuleId);

    impl Module<EditSession<Draft>> for Panel {
        fn id(&self) -> &ModuleId {
            &self.0
        }

        fn role(&self) -> Role {
            Role::ToolPanel
        }

        fn instance(&self) -> InstanceEpoch {
            epoch(1)
        }

        fn describe(&self, cx: &EditSession<Draft>) -> Node {
            describe(cx.draft(), cx.revision())
        }

        fn handle(&mut self, _: &mut EditSession<Draft>, _: Intent) -> Outcome {
            panic!("the queue must preserve source identity")
        }

        fn handle_from(&mut self, cx: &mut EditSession<Draft>, host: HostInstance, input: Intent) -> Result<Outcome, Rejection> {
            cx.handle(host, input, reduce)
        }
    }

    fn panel() -> Runtime<EditSession<Draft>> {
        let mut runtime = Runtime::new();
        let module = ModuleId::new("panel").unwrap();
        runtime.visible.insert(module.clone());
        runtime.register(Box::new(Panel(module)));
        runtime
    }

    fn send(edit: Edit) -> Intent {
        edit.intent(epoch(1), id("panel")).unwrap()
    }

    fn begin() -> Intent {
        send(Edit::Begin { operation: id("panel/slide"), capture: TOKEN })
    }

    fn update(sequence: u64, xy: [f64; 2]) -> Intent {
        send(Edit::Update { capture: TOKEN, sequence, value: Candidate::Translate(xy) })
    }

    fn commit(sequence: u64, xy: [f64; 2]) -> Intent {
        send(Edit::Commit { capture: TOKEN, sequence, value: Candidate::Translate(xy) })
    }

    fn exact(cx: &EditSession<Draft>, value: f64, phase: Phase) -> Intent {
        Intent {
            node: id("panel/x"),
            instance: epoch(1),
            act: Act::SetAt { revision: cx.attempt_revision(), value: ValueData::Length(value) },
            phase,
        }
    }

    #[test]
    fn canvas_posts_stay_ordered_and_conflicting_hosts_cannot_take_the_draft() {
        let mut runtime = panel();
        let mut cx = session(1);
        let mut host = TestHost::default();
        let a = runtime.post().for_host(FIRST);
        let b = a.for_host(SECOND);
        a.post(begin()).unwrap();
        let conflict = b.post_tracked(begin()).unwrap();
        a.post(update(1, [4.0, 5.0])).unwrap();
        let interference = b.post_tracked(exact(&cx, 9.0, Phase::Live)).unwrap();
        let stolen = b.post_tracked(send(Edit::Cancel { capture: TOKEN })).unwrap();
        a.post(update(2, [6.0, 7.0])).unwrap();
        a.post(commit(3, [8.0, 9.0])).unwrap();
        let report = runtime.frame(&mut cx, &mut host);
        for sequence in [conflict, interference, stolen] {
            assert_eq!(report.outcomes[&sequence], IntentOutcome::Stale);
        }
        assert_eq!(report.handled, 4);
        assert!(report.undo.iter().all(|(_, class)| *class == UndoClass::None));
        assert_eq!(report.repaint_after_ms, Some(0));
        assert_eq!(host.frames.len(), 2);
        assert_eq!(cx.revision(), 6);
        assert_eq!(cx.draft().xy, [8.0, 9.0]);
        assert_eq!(cx.draft().sum, 17.0);
        assert!(cx.can_apply());
    }

    #[test]
    fn adjacent_exact_edits_from_two_hosts_cannot_coalesce_across_the_lock() {
        let mut runtime = panel();
        let mut cx = session(1);
        let a = runtime.post().for_host(FIRST);
        a.post(exact(&cx, 4.0, Phase::Live)).unwrap();
        let other = a.for_host(SECOND).post_tracked(exact(&cx, 8.0, Phase::Live)).unwrap();
        let report = runtime.frame(&mut cx, &mut TestHost::default());
        assert_eq!(report.outcomes[&other], IntentOutcome::Stale);
        assert_eq!(cx.draft().xy, [4.0, 3.0]);
        let live = cx.preview().unwrap().clone();
        cx.handle(FIRST, exact(&cx, 0.0, Phase::Cancel), reduce).unwrap();
        assert!(!cx.accepts_preview(&live));
        assert!(cx.preview().is_some());
        assert_eq!(cx.draft(), &initial());
        cx.handle(SECOND, exact(&cx, 4.0, Phase::Commit), reduce).unwrap();
        let mut direct = session(1);
        direct.handle(FIRST, begin(), reduce).unwrap();
        direct.handle(FIRST, commit(1, [4.0, 3.0]), reduce).unwrap();
        assert_eq!(direct.draft(), cx.draft());
    }

    #[test]
    fn begin_keeps_the_pending_commit_preview_until_the_draft_changes() {
        let mut cx = session(1);
        cx.handle(FIRST, begin(), reduce).unwrap();
        cx.handle(FIRST, commit(1, [5.0, 6.0]), reduce).unwrap();
        let pending = cx.preview().unwrap().clone();
        let capture = Capture { revision: cx.revision(), ..TOKEN };
        let outcome = cx.handle(SECOND, send(Edit::Begin { operation: id("panel/slide"), capture }), reduce).unwrap();
        assert!(matches!(outcome.effects.as_slice(), [Effect::WakeAfter { ms: 0 }]));
        assert!(cx.accepts_preview(&pending));
        cx.handle(SECOND, send(Edit::Cancel { capture }), reduce).unwrap();
        assert_eq!(cx.draft().xy, [5.0, 6.0]);
        assert!(!cx.accepts_preview(&pending));
        assert!(cx.accepts_preview(cx.preview().unwrap()));
    }

    #[test]
    fn late_results_cannot_survive_a_new_candidate_cancel_or_instance_change() {
        let mut cx = session(1);
        cx.handle(FIRST, begin(), reduce).unwrap();
        cx.handle(FIRST, update(1, [5.0, 6.0]), reduce).unwrap();
        let first = cx.preview().unwrap().clone();
        cx.handle(FIRST, update(3, [7.0, 8.0]), reduce).unwrap();
        let latest = cx.preview().unwrap().clone();
        assert!(!cx.accepts_preview(&first));
        assert!(cx.accepts_preview(&latest));
        assert!(matches!(cx.handle(FIRST, update(2, [1.0, 2.0]), reduce), Err(Rejection::Stale(_))));
        assert_eq!(cx.preview(), Some(&latest));
        cx.handle(FIRST, send(Edit::Cancel { capture: TOKEN }), reduce).unwrap();
        assert_eq!(cx.draft(), &initial());
        assert!(!cx.accepts_preview(&latest));
        assert!(cx.preview().is_some());
        assert!(matches!(cx.handle(FIRST, begin(), reduce), Err(Rejection::Stale(_))));
        assert!(matches!(cx.handle(FIRST, commit(4, [1.0, 2.0]), reduce), Err(Rejection::Stale(_))));

        // A replaced target can reuse both the revision and the host's local capture ID.
        let mut replacement = session(2);
        for input in [begin(), update(1, [5.0, 6.0])] {
            replacement.handle(FIRST, Intent { instance: epoch(2), ..input }, reduce).unwrap();
        }
        assert!(!replacement.accepts_preview(&first));
        assert!(matches!(replacement.handle(FIRST, send(Edit::Cancel { capture: TOKEN }), reduce), Err(Rejection::Stale(_))));
        assert_eq!(replacement.draft().xy, [5.0, 6.0]);
        assert!(!replacement.disconnect(SECOND));
        assert!(replacement.disconnect(FIRST));
        assert_eq!(replacement.draft(), &initial());
        assert!(replacement.preview().is_some());
    }

    #[test]
    fn invalid_final_pair_restores_the_original_draft_and_allows_a_fresh_capture() {
        for xy in [[-1.0, 1.0], [18.0, 9.0]] {
            let mut cx = session(1);
            cx.handle(FIRST, begin(), reduce).unwrap();
            cx.handle(FIRST, update(1, [5.0, 6.0]), reduce).unwrap();
            let preview = cx.preview().unwrap().clone();
            assert_eq!(cx.handle(FIRST, commit(2, xy), reduce), Err(Rejection::Invalid));
            assert_eq!(cx.draft(), &initial());
            assert_eq!(cx.revision(), TOKEN.revision + 2);
            assert!(!cx.accepts_preview(&preview));
            let restored = cx.preview().expect("restore the opening draft preview").clone();
            assert!(cx.accepts_preview(&restored));
            assert!(!cx.can_apply());
            assert!(!cx.is_editing());
            assert!(cx.error().is_some());
            assert!(matches!(cx.handle(FIRST, commit(3, [1.0, 2.0]), reduce), Err(Rejection::Stale(_))));
            assert!(matches!(cx.handle(FIRST, begin(), reduce), Err(Rejection::Stale(_))));
            let capture = Capture { id: 9, revision: cx.revision() };
            cx.handle(SECOND, send(Edit::Begin { operation: id("panel/slide"), capture }), reduce).unwrap();
            cx.handle(SECOND, send(Edit::Commit { capture, sequence: 1, value: Candidate::Translate([6.0, 7.0]) }), reduce).unwrap();
            assert!(cx.can_apply());
            assert!(!cx.accepts_preview(&restored));
            assert_eq!(cx.draft().xy, [6.0, 7.0]);
            assert_eq!(cx.draft().sum, 13.0);
        }
    }

    #[test]
    fn rejected_live_pair_keeps_its_capture_for_correction() {
        let mut cx = session(1);
        cx.handle(FIRST, begin(), reduce).unwrap();
        cx.handle(FIRST, update(1, [5.0, 6.0]), reduce).unwrap();
        let revoked = cx.preview().unwrap().clone();
        assert_eq!(cx.handle(FIRST, update(2, [18.0, 9.0]), reduce), Err(Rejection::Invalid));
        assert!(cx.is_editing());
        assert_eq!(cx.draft().xy, [5.0, 6.0]);
        assert!(cx.preview().is_none());
        cx.handle(FIRST, update(3, [3., 4.]), reduce).unwrap();
        let corrected = cx.preview().unwrap().clone();
        cx.handle(FIRST, update(4, [4., 5.]), reduce).unwrap();
        assert!(!cx.accepts_intermediate(&revoked));
        assert!(cx.accepts_intermediate(&corrected));
        cx.handle(FIRST, commit(5, [1.0, 2.0]), reduce).unwrap();
        assert!(cx.can_apply());
    }

    #[test]
    fn malformed_payloads_and_wrong_capture_do_not_mutate_the_draft() {
        let mut cx = session(1);
        let infinite = Edit::Update { capture: TOKEN, sequence: 1, value: Candidate::Translate([f64::INFINITY, 0.0]) };
        assert!(infinite.intent(epoch(1), id("panel")).is_err());
        let wrong_phase = Intent { phase: Phase::Commit, ..begin() };
        let wrong_target = Intent { node: id("panel/x"), ..begin() };
        for input in [wrong_phase, wrong_target] {
            assert_eq!(cx.handle(FIRST, input, reduce), Err(Rejection::Invalid));
        }
        assert!(cx.can_apply());
        cx.handle(FIRST, begin(), reduce).unwrap();
        let cancel = send(Edit::Cancel { capture: TOKEN });
        let malformed = Intent { act: Act::Canvas(serde_json::json!({"cancel": {"capture": TOKEN, "patch": {}}})), ..cancel.clone() };
        assert_eq!(cx.handle(FIRST, malformed, reduce), Err(Rejection::Invalid));
        assert!(!cx.can_apply());
        cx.handle(FIRST, cancel, reduce).unwrap();
        assert!(cx.can_apply());

        let mut cx = session(1);
        cx.handle(FIRST, begin(), reduce).unwrap();
        let wrong = send(Edit::Cancel { capture: Capture { id: 9, ..TOKEN } });
        assert!(matches!(cx.handle(FIRST, wrong, reduce), Err(Rejection::Stale(_))));
        let wrong_unit = send(Edit::Commit { capture: TOKEN, sequence: 1, value: Candidate::Turn(1.0) });
        assert_eq!(cx.handle(FIRST, wrong_unit, reduce), Err(Rejection::Invalid));
        assert_eq!(cx.draft(), &initial());
        assert!(!cx.can_apply());
        assert!(matches!(cx.handle(FIRST, send(Edit::Cancel { capture: TOKEN }), reduce), Err(Rejection::Stale(_))));
        let nan = exact(&cx, f64::NAN, Phase::Commit);
        assert_eq!(cx.handle(FIRST, nan, reduce), Err(Rejection::Invalid));
        assert_eq!(cx.draft(), &initial());
        assert!(!cx.can_apply());
        assert!(!cx.is_editing());
        assert!(matches!(cx.handle(FIRST, exact(&cx, 0.0, Phase::Cancel), reduce), Err(Rejection::Stale(_))));
        assert!(!cx.can_apply());
        cx.handle(FIRST, exact(&cx, 6.0, Phase::Live), reduce).unwrap();
        cx.handle(FIRST, exact(&cx, 0.0, Phase::Cancel), reduce).unwrap();
        assert_eq!(cx.draft(), &initial());
        assert!(cx.can_apply());
    }

    fn pair() -> manipulation::PairEdit {
        manipulation::PairEdit { operation: id("panel/slide"), accept: id("panel/accept"), cancel: id("panel/cancel"), current: initial().xy }
    }

    fn actions(cx: &EditSession<Draft>) -> [Intent; 2] {
        pair().actions(cx.attempt_revision()).unwrap().map(|node| Intent { node, instance: epoch(1), act: Act::Activate, phase: Phase::Commit })
    }

    #[test]
    fn delayed_exact_edits_cannot_acquire_a_new_scalar_or_pair_lock() {
        let mut cx = session(1);
        let delayed = exact(&cx, 8.0, Phase::Commit);
        cx.handle(SECOND, exact(&cx, 4.0, Phase::Commit), reduce).unwrap();
        let saved = cx.draft().clone();
        assert!(matches!(cx.handle(FIRST, delayed.clone(), reduce), Err(Rejection::Stale(_))));
        assert!(matches!(cx.handle_pair(FIRST, delayed.clone(), pair(), reduce), Err(Rejection::Stale(_))));
        assert!(cx.can_apply());
        cx.handle_pair(FIRST, exact(&cx, 5.0, Phase::Live), pair(), reduce).unwrap();
        let staged = cx.staged_pair().unwrap().1;
        assert!(matches!(cx.handle_pair(FIRST, delayed, pair(), reduce), Err(Rejection::Stale(_))));
        assert_eq!(cx.staged_pair().unwrap().1, staged);
        assert_eq!(cx.draft(), &saved);
    }

    #[test]
    fn corrected_partial_pair_reissues_the_pending_canonical_preview() {
        let mut cx = session(1);
        cx.handle(FIRST, exact(&cx, 4.0, Phase::Commit), reduce).unwrap();
        let prior = cx.preview().unwrap().clone();
        let draft = cx.draft().clone();
        let revision = cx.revision();
        let route = || manipulation::PairEdit { current: draft.xy, ..pair() };
        assert_eq!(cx.handle_pair(FIRST, exact(&cx, -1.0, Phase::Live), route(), reduce), Err(Rejection::Invalid));
        assert!(cx.error().is_some());
        assert!(cx.preview().is_none());
        cx.handle_pair(FIRST, exact(&cx, 7.0, Phase::Live), route(), reduce).unwrap();
        assert!(cx.error().is_none());
        assert!(!cx.can_apply());
        assert_eq!(cx.draft(), &draft);
        assert_eq!(cx.revision(), revision);
        assert_eq!(cx.staged_pair().unwrap().1, [Some(7.0), Some(3.0)]);
        let retry = cx.preview().unwrap().clone();
        assert!(!cx.accepts_preview(&prior));
        cx.handle_pair(FIRST, exact(&cx, 8.0, Phase::Live), route(), reduce).unwrap();
        assert!(cx.accepts_preview(&retry));
    }

    #[test]
    fn exact_pair_validates_both_fields_together_and_restores_expressions() {
        let mut cx = session(1);
        let [accept, cancel] = actions(&cx);
        let y = |cx: &EditSession<Draft>, n| Intent { node: id("panel/y"), ..exact(cx, n, Phase::Live) };
        cx.handle_pair(FIRST, exact(&cx, 19.0, Phase::Commit), pair(), reduce).unwrap();
        assert_eq!(cx.draft(), &initial());
        assert_eq!(cx.staged_pair().unwrap().1, [Some(19.0), Some(3.0)]);
        assert!(!cx.can_apply());
        assert!(matches!(cx.handle_pair(SECOND, y(&cx, 1.0), pair(), reduce), Err(Rejection::Stale(_))));
        assert!(matches!(cx.handle(FIRST, begin(), reduce), Err(Rejection::Stale(_))));
        cx.handle_pair(FIRST, y(&cx, 1.0), pair(), reduce).unwrap();
        assert_eq!(cx.draft().sum, 20.0);
        let preview = cx.preview().unwrap().clone();
        assert_eq!(cx.handle_pair(FIRST, exact(&cx, -1.0, Phase::Live), pair(), reduce), Err(Rejection::Invalid));
        assert_eq!(cx.handle_pair(FIRST, accept, pair(), reduce), Err(Rejection::Invalid));
        assert!(!cx.accepts_preview(&preview));
        cx.handle_pair(FIRST, cancel, pair(), reduce).unwrap();
        assert_eq!(cx.draft(), &initial());
        cx.handle_pair(SECOND, y(&cx, 1.0), pair(), reduce).unwrap();
        cx.handle_pair(SECOND, exact(&cx, 19.0, Phase::Live), pair(), reduce).unwrap();
        let [accept, _] = actions(&cx);
        cx.handle_pair(SECOND, accept, pair(), reduce).unwrap();
        assert_eq!(cx.draft().xy, [19.0, 1.0]);
        assert!(cx.can_apply());
    }

    #[test]
    fn accepting_y_alone_checks_the_pair_without_rewriting_x() {
        let mut cx = session(1);
        let y = |cx: &EditSession<Draft>, n| Intent { node: id("panel/y"), ..exact(cx, n, Phase::Commit) };
        let [accept, _] = actions(&cx);
        cx.handle_pair(FIRST, y(&cx, 19.0), pair(), reduce).unwrap();
        assert_eq!(cx.handle_pair(FIRST, accept.clone(), pair(), reduce), Err(Rejection::Invalid));
        assert_eq!(cx.draft(), &initial());
        cx.handle_pair(FIRST, y(&cx, 1.0), pair(), reduce).unwrap();
        cx.handle_pair(FIRST, accept, pair(), reduce).unwrap();
        assert_eq!(cx.draft(), &Draft { xy: [2.0, 1.0], expression: "1 + 1".into(), sum: 3.0 });
        assert!(cx.can_apply());
    }

    #[test]
    fn paired_field_cancel_releases_only_the_current_host_and_attempt() {
        let mut cx = session(1);
        cx.handle_pair(FIRST, exact(&cx, 7., Phase::Live), pair(), reduce).unwrap();
        let cancel = exact(&cx, 2., Phase::Cancel);
        assert!(matches!(cx.handle_pair(SECOND, cancel.clone(), pair(), reduce), Err(Rejection::Stale(_))));
        cx.handle_pair(FIRST, cancel.clone(), pair(), reduce).unwrap();
        assert!(cx.can_apply());
        assert_eq!(cx.draft(), &initial());
        cx.handle_pair(FIRST, exact(&cx, 8., Phase::Live), pair(), reduce).unwrap();
        assert!(matches!(cx.handle_pair(FIRST, cancel, pair(), reduce), Err(Rejection::Stale(_))));
        assert!(!cx.can_apply());
    }

    #[test]
    fn pair_actions_are_bound_to_the_attempt_even_on_the_same_host() {
        let mut cx = session(1);
        let old = actions(&cx);
        cx.handle_pair(FIRST, exact(&cx, 7.0, Phase::Live), pair(), reduce).unwrap();
        let y = |cx: &EditSession<Draft>| Intent { node: id("panel/y"), ..exact(cx, 1.0, Phase::Live) };
        cx.handle_pair(FIRST, y(&cx), pair(), reduce).unwrap();
        assert_eq!(old, actions(&cx));
        let preview = cx.preview().unwrap().clone();
        assert!(cx.disconnect(FIRST));
        assert!(!cx.accepts_preview(&preview));
        assert!(cx.preview().is_some());
        assert_eq!(cx.draft(), &initial());
        let next = actions(&cx);
        cx.handle_pair(FIRST, y(&cx), pair(), reduce).unwrap();
        for delayed in old {
            assert!(matches!(cx.handle_pair(FIRST, delayed, pair(), reduce), Err(Rejection::Stale(_))));
        }
        assert!(matches!(cx.handle_pair(FIRST, exact(&cx, 0.0, Phase::Cancel), pair(), reduce), Err(Rejection::Stale(_))));
        assert_eq!(cx.staged_pair().unwrap().1, [Some(2.0), Some(1.0)]);
        let [accept, cancel] = next;
        cx.handle_pair(FIRST, cancel, pair(), reduce).unwrap();
        cx.handle_pair(FIRST, y(&cx), pair(), reduce).unwrap();
        assert!(matches!(cx.handle_pair(FIRST, accept, pair(), reduce), Err(Rejection::Stale(_))));
        let [accept, cancel] = actions(&cx);
        cx.handle_pair(FIRST, accept, pair(), reduce).unwrap();
        let mut updated = pair();
        updated.current = cx.draft().xy;
        cx.handle_pair(FIRST, exact(&cx, 6.0, Phase::Live), updated, reduce).unwrap();
        assert!(matches!(cx.handle_pair(FIRST, cancel, pair(), reduce), Err(Rejection::Stale(_))));
        assert_eq!(cx.staged_pair().unwrap().1, [Some(6.0), Some(1.0)]);
    }

    #[test]
    fn rejected_exact_commit_restores_the_draft_and_releases_the_attempt() {
        let mut cx = session(1);
        cx.handle(FIRST, exact(&cx, 6., Phase::Live), reduce).unwrap();
        let stale = exact(&cx, 8., Phase::Commit);
        let live = cx.preview().unwrap().clone();
        assert_eq!(cx.handle(FIRST, exact(&cx, -1., Phase::Commit), reduce), Err(Rejection::Invalid));
        assert_eq!(cx.draft(), &initial());
        assert!(!cx.is_editing() && !cx.can_apply());
        assert!(cx.error().is_some() && !cx.accepts_preview(&live));
        assert_eq!(cx.attempt_revision(), cx.revision());
        assert!(matches!(cx.handle(FIRST, stale, reduce), Err(Rejection::Stale(_))));
        cx.handle(FIRST, exact(&cx, 7., Phase::Commit), reduce).unwrap();
        assert_eq!(cx.draft().xy, [7., 3.]);
        assert!(cx.can_apply());
    }

    #[test]
    fn invalid_commit_revokes_preview_repaints_and_rejects_delayed_updates() {
        let mut runtime = panel();
        let mut cx = session(1);
        let posts = runtime.post().for_host(FIRST);
        posts.post(begin()).unwrap();
        posts.post(update(1, [4.0, 5.0])).unwrap();
        runtime.frame(&mut cx, &mut TestHost::default());
        let preview = cx.preview().unwrap().clone();
        let mut host = TestHost::default();
        let wrong = send(Edit::Commit { capture: TOKEN, sequence: 3, value: Candidate::Turn(1.0) });
        let seq = posts.post_tracked(wrong).unwrap();
        let report = runtime.frame(&mut cx, &mut host);
        assert_eq!(report.outcomes[&seq], IntentOutcome::Invalid);
        assert_eq!(report.handled, 0);
        assert_eq!(report.repaint_after_ms, Some(0));
        assert_eq!(host.frames.len(), 2);
        assert!(!cx.accepts_preview(&preview));
        assert!(cx.accepts_preview(cx.preview().expect("restored preview")));
        assert!(cx.error().is_some());
        assert!(!cx.can_apply());
        assert!(matches!(cx.handle(FIRST, update(2, [1.0, 1.0]), reduce), Err(Rejection::Stale(_))));
        assert_eq!(cx.draft(), &initial());
        assert!(matches!(cx.handle(FIRST, commit(4, [1.0, 1.0]), reduce), Err(Rejection::Stale(_))));
        cx.handle(FIRST, exact(&cx, 7.0, Phase::Commit), reduce).unwrap();
        assert_eq!(cx.draft().xy, [7.0, 3.0]);
        assert!(cx.can_apply());
    }

    #[test]
    fn session_rejects_ambiguous_routes_and_mixed_driver_revisions() {
        let mut canvas = describe(&initial(), TOKEN.revision);
        canvas.id = id("panel/slide");
        assert!(EditSession::new(epoch(1), &canvas, initial()).is_err());
        let mut canvas = describe(&initial(), TOKEN.revision);
        let NodeKind::Canvas { data, fallback, .. } = &mut canvas.kind else { panic!() };
        let NodeKind::Group { children, .. } = &mut fallback.kind else { panic!() };
        let NodeKind::Value(field) = &mut children[0].kind else { panic!() };
        field.revision += 1;
        assert!(ManipulationSet::decode(data, fallback).is_err());
        let mut canvas = describe(&initial(), TOKEN.revision);
        let NodeKind::Canvas { data, fallback, .. } = &mut canvas.kind else { panic!() };
        let NodeKind::Group { children, .. } = &mut fallback.kind else { panic!() };
        children.push(node(id("panel/slide"), NodeKind::FocusScope { children: vec![] }));
        assert!(ManipulationSet::decode(data, fallback).is_err());
    }
}
