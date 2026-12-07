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
            window: RowWindow { start: 0, rows: vec![] },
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

    fn fill(&self, _cx: &Context, key: &str) -> Option<Node> {
        (key == "details").then(|| node(self.id.as_node_id().child("details").unwrap(), NodeKind::Separator))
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
