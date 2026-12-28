use serde_json::json;
use solidcraft_ui_intent::*;
use std::collections::{BTreeMap, BTreeSet};

fn id(path: &str) -> NodeId {
    NodeId::new(path).unwrap()
}

fn label() -> Text {
    Text::Msg { id: MessageId("test.label".into()), args: BTreeMap::from([("count".into(), Arg::Integer(3))]) }
}

fn node(path: &str, kind: NodeKind) -> Node {
    Node { id: id(path), kind, hints: Hints::default() }
}

fn value(ty: ValueType, value: ValueData) -> NodeKind {
    NodeKind::Value(ValueNode {
        label: Some(label()),
        ty,
        value,
        revision: 3,
        availability: Availability::Enabled,
        commit: CommitPolicy::OnSubmit,
        help: None,
    })
}

fn choice() -> ValueType {
    let option = ChoiceOption { id: "one".into(), label: label(), icon: None, availability: Availability::Enabled };
    ValueType::Choice { options: vec![option], cardinality: Cardinality::One }
}

fn action() -> Action {
    Action {
        label: label(),
        icon: Some(IconRef("action".into())),
        action: ActionRef::Command { id: "test.run".into(), params: Some(json!({"x": 1})) },
        availability: Availability::Disabled(Text::User("reason".into())),
        checked: Some(false),
        pressed: true,
        busy: false,
        help: None,
        shortcut: Some("Enter".into()),
    }
}

fn row() -> Row {
    Row {
        id: id("list/row:1"),
        depth: 0,
        label: label(),
        icon: None,
        expanded: Some(true),
        selected: false,
        cells: vec![label()],
        badges: vec![node("list/row:1/badge", NodeKind::Separator)],
        actions: vec![node("list/row:1/inspect", NodeKind::Action(action()))],
        availability: Availability::Enabled,
    }
}

fn collection(start: u32, total_rows: u32, rows: Vec<Row>) -> NodeKind {
    NodeKind::Collection(Collection {
        shape: CollectionShape::Table,
        columns: vec![Column { id: "name".into(), label: label() }],
        total_rows,
        window: RowWindow { start, rows },
        selection_actions: vec![node("list/apply", NodeKind::Action(action()))],
        reorder: Some(MoveRules { within: true, into: false }),
        drag: Some(DragPayloadKind("feature".into())),
    })
}

fn canvas(kind: CanvasKind, fallback: Node) -> NodeKind {
    NodeKind::Canvas { kind, data: json!({"samples":[1,2]}), fallback: Box::new(fallback) }
}

fn tree() -> Node {
    let children = vec![
        node("scope", NodeKind::FocusScope { children: vec![] }),
        node("modal", NodeKind::Modal { title: label(), children: vec![] }),
        node("title", NodeKind::Text { role: TextRole::Heading, text: label() }),
        node("readout", NodeKind::Readout { label: label(), value: Text::User("42".into()) }),
        node("apply", NodeKind::Action(action())),
        node(
            "set",
            NodeKind::ActionSet {
                purpose: ActionSetPurpose::Split { default: id("set/action") },
                label: None,
                children: vec![node("set/action", NodeKind::Action(action()))],
                reorder: None,
            },
        ),
        node("menu", NodeKind::Menu { label: label(), icon: None, children: vec![] }),
        node("line", NodeKind::Separator),
        node("choice", value(choice(), ValueData::Choice(vec!["one".into()]))),
        node("list", collection(1, 2, vec![row()])),
        node("feed", NodeKind::Feed { entries: vec![] }),
        node("notice", NodeKind::Notice { severity: Severity::Warning, text: label(), actions: vec![], lifetime: Lifetime::Timed { ms: 500 } }),
        node("status", NodeKind::StatusItem { label: label(), value: label(), severity: Severity::Info }),
        node("progress", NodeKind::Progress { label: label(), fraction: Some(0.5) }),
        node("attention", NodeKind::Attention { target: id("apply"), kind: AttentionKind::Reveal }),
        node("lazy", NodeKind::Deferred { key: "submenu".into(), placeholder: None }),
        node("canvas", canvas(CanvasKind::Chart, node("canvas/fallback", NodeKind::Separator))),
    ];
    let mut root = node("root", NodeKind::Group { purpose: GroupPurpose::Section, label: None, children });
    root.hints = Hints { density: Some(Density::Compact), continuous: Some(Continuous(true)), ..Hints::default() };
    root
}

fn kind_name(kind: &NodeKind) -> &'static str {
    match kind {
        NodeKind::Group { .. } => "group",
        NodeKind::FocusScope { .. } => "focus_scope",
        NodeKind::Modal { .. } => "modal",
        NodeKind::Text { .. } => "text",
        NodeKind::Readout { .. } => "readout",
        NodeKind::Action(_) => "action",
        NodeKind::ActionSet { .. } => "action_set",
        NodeKind::Menu { .. } => "menu",
        NodeKind::Separator => "separator",
        NodeKind::Value(_) => "value",
        NodeKind::Collection(_) => "collection",
        NodeKind::Feed { .. } => "feed",
        NodeKind::Notice { .. } => "notice",
        NodeKind::StatusItem { .. } => "status_item",
        NodeKind::Progress { .. } => "progress",
        NodeKind::Attention { .. } => "attention",
        NodeKind::Deferred { .. } => "deferred",
        NodeKind::Canvas { .. } => "canvas",
    }
}

#[test]
fn round_trip_every_node_kind() {
    let root = tree();
    assert_eq!(validate(&root), Ok(()));
    let bytes = serde_json::to_string(&root).unwrap();
    assert_eq!(serde_json::from_str::<Node>(&bytes).unwrap(), root);
}

#[test]
fn d8_node_kind_count() {
    let root = tree();
    let NodeKind::Group { children, .. } = &root.kind else { panic!("expected the group fixture") };
    let names: BTreeSet<_> = std::iter::once(&root).chain(children).map(|node| kind_name(&node.kind)).collect();
    assert_eq!(NODE_KIND_COUNT, 18);
    assert_eq!(names.len(), NODE_KIND_COUNT);
    assert_eq!(schemars::schema_for!(NodeKind).get("oneOf").unwrap().as_array().unwrap().len(), NODE_KIND_COUNT);
}

#[test]
fn duplicate_ids_among_siblings_and_across_nested_content() {
    let duplicate = node("repeat", NodeKind::Separator);
    let sibling = node("group", NodeKind::FocusScope { children: vec![duplicate.clone(), duplicate.clone()] });
    assert_eq!(validate(&sibling), Err(vec![ValidationError::DuplicateId { id: id("repeat") }]));

    // Feed -> notice -> canvas fallback -> collection -> row badge.
    let mut r = row();
    r.badges = vec![duplicate.clone()];
    let list = node("list", collection(0, 1, vec![r]));
    let chart = node("chart", canvas(CanvasKind::Chart, list));
    let notice = node("notice", NodeKind::Notice { severity: Severity::Info, text: label(), actions: vec![chart], lifetime: Lifetime::Persistent });
    let feed = node("feed", NodeKind::Feed { entries: vec![notice, duplicate, node("list/row:1", NodeKind::Separator)] });
    assert_eq!(validate(&feed), Err(vec![ValidationError::DuplicateId { id: id("repeat") }, ValidationError::DuplicateId { id: id("list/row:1") }]));
}

#[test]
fn split_names_an_immediate_child() {
    let child = node("menu", NodeKind::Menu { label: label(), icon: None, children: vec![node("menu/nested", NodeKind::Action(action()))] });
    let split = node(
        "set",
        NodeKind::ActionSet { purpose: ActionSetPurpose::Split { default: id("menu/nested") }, label: None, children: vec![child], reorder: None },
    );
    assert_eq!(validate(&split), Err(vec![ValidationError::MissingSplitDefault { node: id("set"), default: id("menu/nested") }]));
}

#[test]
fn mismatched_data_unknown_choice_and_single_selection() {
    let v = node("value", value(ValueType::Angle, ValueData::Number(1.0)));
    assert_eq!(validate(&v), Err(vec![ValidationError::ValueTypeMismatch { node: id("value") }]));
    let v = node("value", value(choice(), ValueData::Choice(vec!["one".into(), "missing".into()])));
    assert_eq!(
        validate(&v),
        Err(vec![
            ValidationError::MultipleSelections { node: id("value") },
            ValidationError::UnknownChoice { node: id("value"), option: "missing".into() },
        ])
    );
}

#[test]
fn fallback_canvas_must_have_a_different_kind() {
    let chart = node("chart", canvas(CanvasKind::Chart, node("list", collection(0, 0, vec![]))));
    assert!(validate(&node("outer", canvas(CanvasKind::MotionPlot, chart.clone()))).is_ok());
    assert_eq!(validate(&node("outer", canvas(CanvasKind::Chart, chart))), Err(vec![ValidationError::SameCanvasFallback { node: id("outer") }]));
}

fn projected_group(path: &str, fallback: Node) -> Node {
    node(path, NodeKind::Group { purpose: GroupPurpose::Section, label: None, children: vec![fallback] })
}

#[test]
fn manipulation_projection_replaces_only_unsupported_canvases_before_serialization() {
    let wrap = |path, version, fallback| {
        node(path, NodeKind::Canvas { kind: CanvasKind::ManipulationSet, data: json!({"version": version}), fallback: Box::new(fallback) })
    };
    let fallback = tree();
    let current = wrap("current", 1, fallback.clone());
    assert!(matches!(current.for_manipulation_version(Some(1)), std::borrow::Cow::Borrowed(_)));
    assert!(matches!(fallback.for_manipulation_version(None), std::borrow::Cow::Borrowed(_)));
    for version in [None, Some(0), Some(3)] {
        let wire = serde_json::to_string(&current.for_manipulation_version(version)).unwrap();
        assert_eq!(wire, serde_json::to_string(&projected_group("current", fallback.clone())).unwrap());
    }

    // A supported canvas can itself have a fallback containing a future payload.
    let future = wrap("future", 3, fallback.clone());
    let projected = projected_group("future", fallback);
    assert_eq!(future.for_manipulation_version(Some(2)).as_ref(), &projected);
    let nested = node("chart", canvas(CanvasKind::Chart, future));
    let expected = node("chart", canvas(CanvasKind::Chart, projected));
    assert_eq!(wrap("current", 1, nested).for_manipulation_version(Some(1)).as_ref(), &wrap("current", 1, expected));
    assert_eq!(manipulation_schema().get("title"), Some(&json!("ManipulationSet")));
}

#[test]
fn manipulation_projection_reaches_collection_badges_and_actions_inside_a_fallback() {
    // Synthetic canvases in action-only slots test traversal, not a valid input tree.
    let wrap = |path, fallback| node(path, canvas(CanvasKind::ManipulationSet, fallback));
    let NodeKind::Collection(mut list) = collection(0, 1, vec![row()]) else { panic!("collection fixture") };
    let mut expected = list.clone();
    let row = &mut expected.window.rows[0];
    row.badges[0] = projected_group("badge", row.badges[0].clone());
    row.actions[0] = projected_group("action", row.actions[0].clone());
    expected.selection_actions[0] = projected_group("selection", expected.selection_actions[0].clone());
    let r = &mut list.window.rows[0];
    r.badges[0] = wrap("badge", r.badges[0].clone());
    r.actions[0] = wrap("action", r.actions[0].clone());
    list.selection_actions[0] = wrap("selection", list.selection_actions[0].clone());
    let notice =
        |list| node("notice", NodeKind::Notice { severity: Severity::Info, text: label(), actions: vec![list], lifetime: Lifetime::Persistent });
    let feed = |list| node("feed", NodeKind::Feed { entries: vec![notice(list)] });
    let root = wrap("root", feed(node("list", NodeKind::Collection(list))));
    let projected = root.for_manipulation_version(None);
    assert_eq!(projected.as_ref(), &projected_group("root", feed(node("list", NodeKind::Collection(expected)))));
}

#[test]
fn manipulation_projection_keeps_the_split_default_addressable() {
    let child = node("set/view", canvas(CanvasKind::ManipulationSet, node("set/edit", NodeKind::Action(action()))));
    let set = node(
        "set",
        NodeKind::ActionSet { purpose: ActionSetPurpose::Split { default: id("set/view") }, label: None, children: vec![child], reorder: None },
    );
    let projected = set.for_manipulation_version(None);
    assert_eq!(validate(&projected), Ok(()));
    let NodeKind::ActionSet { purpose, .. } = &projected.kind else { panic!("expected action set") };
    assert_eq!(purpose, &ActionSetPurpose::Split { default: id("set/view") });
}

#[test]
fn row_window_bounds_include_the_empty_window_at_the_end() {
    assert!(validate(&node("list", collection(u32::MAX, u32::MAX, vec![]))).is_ok());
    for kind in [collection(u32::MAX, u32::MAX, vec![row()]), collection(1, 0, vec![])] {
        assert_eq!(validate(&node("list", kind)), Err(vec![ValidationError::RowWindowOutOfBounds { node: id("list") }]));
    }
}

#[test]
fn wire_schemas_cover_identity_intent_and_effect() {
    let schema = serde_json::to_value(node_schema()).unwrap();
    let node_id = &schema["$defs"]["NodeId"];
    assert_eq!(node_id["type"], "string");
    assert_eq!(node_id["maxLength"], MAX_ID_BYTES);
    assert!(node_id["pattern"].is_string());
    let intent = Intent {
        node: id("root"),
        instance: InstanceEpoch { module: "test".into(), instance: 1 },
        act: Act::Gesture(GesturePhase::Update { dt_ms: 20 }),
        phase: Phase::Live,
    };
    assert_eq!(serde_json::from_value::<Intent>(serde_json::to_value(&intent).unwrap()).unwrap(), intent);
    let effect = Effect::OpenMenu { target: id("root"), context: json!({"pick":[1,2]}) };
    assert_eq!(serde_json::from_value::<Effect>(serde_json::to_value(&effect).unwrap()).unwrap(), effect);
    assert_eq!(intent_schema().get("title"), Some(&json!("Intent")));
    assert_eq!(effect_schema().get("title"), Some(&json!("Effect")));
}

#[test]
fn acts_round_trip() {
    let target = DropTarget::Into(id("list/row"));
    let payload = DragPayload { kind: DragPayloadKind("feature".into()), items: vec!["feature:42".into()] };
    for act in [
        Act::Activate,
        Act::Set(ValueData::Bool(true)),
        Act::SetAt { revision: 3, value: ValueData::Length(12.) },
        Act::Select { ids: vec![id("list/row")], mode: SelectMode::Toggle },
        Act::Pick(vec!["face:1".into()]),
        Act::Move { items: vec![id("list/other")], to: target.clone() },
        Act::Drop { payload, to: target },
        Act::Rename("Bracket".into()),
        Act::Expand(true),
        Act::Focus,
        Act::Hover(true),
        Act::Dismiss,
        Act::Gesture(GesturePhase::Start),
        Act::Canvas(json!({"tick": 10})),
    ] {
        assert_eq!(serde_json::from_value::<Act>(serde_json::to_value(&act).unwrap()).unwrap(), act);
    }
}

#[test]
fn outcome_reports_the_modules_undo_class() {
    let outcome = Outcome { effects: vec![Effect::Close], undo: UndoClass::Document };
    let wire = serde_json::to_value(&outcome).unwrap();
    assert_eq!(wire, json!({"effects": ["close"], "undo": "document"}));
    assert_eq!(serde_json::from_value::<Outcome>(wire).unwrap(), outcome);

    let legacy: Outcome = serde_json::from_value(json!({"effects": ["close"]})).unwrap();
    assert_eq!(legacy, Outcome { effects: vec![Effect::Close], undo: UndoClass::None });
    assert_eq!(Outcome::default().undo, UndoClass::None);
}

#[test]
fn collection_actions_are_addressable_immediate_children() {
    let NodeKind::Collection(mut list) = collection(0, 1, vec![row()]) else { panic!("collection fixture") };
    for (owner, actions) in [("list", &mut list.selection_actions), ("list/row:1", &mut list.window.rows[0].actions)] {
        let valid = id(owner).child("inspect").unwrap();
        *actions = vec![
            node(valid.as_str(), NodeKind::Separator),
            node(&format!("{owner}0/inspect"), NodeKind::Action(action())),
            node(&format!("{owner}/sub/inspect"), NodeKind::Action(action())),
        ];
    }
    let errors = validate(&node("list", NodeKind::Collection(list))).unwrap_err();
    assert_eq!(errors.len(), 6);
    for owner in ["list", "list/row:1"] {
        assert!(errors.contains(&ValidationError::ExpectedAction { node: id(&format!("{owner}/inspect")) }));
        for path in [format!("{owner}0/inspect"), format!("{owner}/sub/inspect")] {
            assert!(errors.contains(&ValidationError::InvalidActionId { owner: id(owner), node: id(&path) }));
        }
    }
}

#[test]
fn action_ids_share_the_tree_namespace() {
    let mut r = row();
    r.actions.push(node("list/row:1/badge", NodeKind::Action(action())));
    let list = node("list", collection(0, 1, vec![r]));
    let root = node("root", NodeKind::FocusScope { children: vec![list, node("list/apply", NodeKind::Separator)] });
    assert_eq!(
        validate(&root),
        Err(vec![ValidationError::DuplicateId { id: id("list/row:1/badge") }, ValidationError::DuplicateId { id: id("list/apply") },])
    );
}

#[test]
fn choice_ids_are_unique_within_their_own_option_list() {
    let mut ty = choice();
    let ValueType::Choice { options, .. } = &mut ty else { panic!("choice fixture") };
    options.push(options[0].clone());
    assert_eq!(
        validate(&node("value", value(ty, ValueData::Choice(vec![])))),
        Err(vec![ValidationError::DuplicateChoiceOption { node: id("value"), option: "one".into() }])
    );
    let make_choice = || value(choice(), ValueData::Choice(vec!["one".into()]));
    let root = node("group", NodeKind::FocusScope { children: vec![node("a", make_choice()), node("b", make_choice())] });
    assert!(validate(&root).is_ok());
}

#[test]
fn numeric_values_and_constraints_must_be_finite() {
    for number in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let numeric = ValueType::Number { unit: None, min: Some(number), max: Some(number), step: Some(number) };
        let errors = validate(&node("field", value(numeric, ValueData::Number(number)))).unwrap_err();
        assert_eq!(errors.len(), 4);
        for field in ["value", "min", "max", "step"] {
            assert!(errors.contains(&ValidationError::NonFiniteNumber { node: id("field"), field: field.into() }));
        }
        for kind in [value(ValueType::Length, ValueData::Length(number)), value(ValueType::Angle, ValueData::Angle(number))] {
            assert_eq!(validate(&node("field", kind)), Err(vec![ValidationError::NonFiniteNumber { node: id("field"), field: "value".into() }]));
        }
    }
}

#[test]
fn numeric_bounds_must_be_in_order_but_values_may_lie_outside_them() {
    let integer = |min, max, v| validate(&node("field", value(ValueType::Integer { min: Some(min), max: Some(max) }, ValueData::Integer(v))));
    assert_eq!(integer(10, 0, 5), Err(vec![ValidationError::ReversedBounds { node: id("field") }]));
    assert!(integer(4, 4, 4).is_ok());
    assert!(integer(0, 10, 20).is_ok());
    let number = |min, max| {
        validate(&node("field", value(ValueType::Number { unit: None, min: Some(min), max: Some(max), step: None }, ValueData::Number(5.0))))
    };
    assert_eq!(number(1.0, -1.0), Err(vec![ValidationError::ReversedBounds { node: id("field") }]));
    assert!(number(-1.0, 1.0).is_ok());
}

#[test]
fn message_arguments_must_be_finite_in_nested_content() {
    let message = Text::Msg { id: MessageId("test".into()), args: BTreeMap::from([("amount".into(), Arg::Number(f64::NAN))]) };
    let mut r = row();
    r.cells = vec![message.clone()];
    let NodeKind::Action(action) = &mut r.actions[0].kind else { panic!("row action fixture") };
    action.availability = Availability::Disabled(message.clone());
    let mut ty = choice();
    let ValueType::Choice { options, .. } = &mut ty else { panic!("choice fixture") };
    options[0].label = message;
    let root = node(
        "root",
        NodeKind::FocusScope { children: vec![node("list", collection(0, 1, vec![r])), node("choice", value(ty, ValueData::Choice(vec![])))] },
    );
    let errors = validate(&root).unwrap_err();
    assert_eq!(errors.len(), 3);
    for path in ["list/row:1", "list/row:1/inspect", "choice"] {
        assert!(errors.contains(&ValidationError::NonFiniteNumber { node: id(path), field: "args.amount".into() }));
    }
}

#[test]
fn progress_fractions_are_finite_and_in_the_closed_unit_interval() {
    let check = |fraction| validate(&node("progress", NodeKind::Progress { label: label(), fraction }));
    for fraction in [None, Some(0.0), Some(1.0)] {
        assert!(check(fraction).is_ok());
    }
    for fraction in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY] {
        assert_eq!(check(Some(fraction)), Err(vec![ValidationError::NonFiniteNumber { node: id("progress"), field: "fraction".into() }]));
    }
    for fraction in [-0.01, 1.01] {
        assert_eq!(check(Some(fraction)), Err(vec![ValidationError::ProgressOutOfRange { node: id("progress") }]));
    }
}

#[test]
fn validation_bounds_node_depth_including_fallbacks() {
    let mut tree = node("leaf", NodeKind::Separator);
    assert_eq!(MAX_DEPTH, 64);
    for level in 0..MAX_DEPTH {
        let kind = if level % 2 == 0 { canvas(CanvasKind::Chart, tree) } else { NodeKind::FocusScope { children: vec![tree] } };
        tree = node(&format!("level-{level}"), kind);
    }
    assert!(validate(&tree).is_ok());
    let deeper = node("root", NodeKind::FocusScope { children: vec![tree] });
    assert_eq!(validate(&deeper), Err(vec![ValidationError::MaxDepthExceeded { node: id("leaf") }]));
}

#[test]
fn deeply_nested_node_json_is_rejected() {
    let leaf = r#"{"id":"leaf","kind":"separator"}"#;
    for (open, close) in [
        (r#"{"id":"scope","kind":{"focus_scope":{"children":["#, "]}}}"),
        (r#"{"id":"plot","kind":{"canvas":{"kind":"chart","data":{},"fallback":"#, "}}}"),
    ] {
        assert!(serde_json::from_str::<Node>(&format!("{open}{leaf}{close}")).is_ok());
        let wire = format!("{}{leaf}{}", open.repeat(10_000), close.repeat(10_000));
        let error = serde_json::from_str::<Node>(&wire).unwrap_err();
        assert!(error.to_string().contains("recursion limit"), "{error}");
    }
}

#[test]
fn hostile_json_never_panics() {
    let intent = r#"{"node":"a","instance":{"module":"tool","instance":1},"act":"focus","phase":"live"}"#;
    let snapshot = r#"{"id":"a","kind":"separator"}"#;
    let mut seed = 0x31a5_597du32;
    for len in 0..256 {
        let garbage: String = (0..len)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                char::from((seed >> 24) as u8)
            })
            .collect();
        for input in [&garbage, &intent[..len.min(intent.len())], &snapshot[..len.min(snapshot.len())]] {
            let _ = serde_json::from_str::<Node>(input);
            let _ = serde_json::from_str::<Intent>(input);
        }
    }
    let deep = format!("{}0{}", "[".repeat(512), "]".repeat(512));
    assert!(serde_json::from_str::<Intent>(&intent.replace("\"focus\"", &format!("{{\"canvas\":{deep}}}"))).is_err());
    assert!(serde_json::from_str::<Node>(&snapshot.replace("\"a\"", "\"invalid/id/\"")).is_err());
    assert!(serde_json::from_str::<Intent>(&intent.replace("\"a\"", "\"INVALID\"")).is_err());
    assert!(serde_json::from_str::<Node>(r#"{"id":"a","kind":{"focus_scope":{"children":[],"typo":1}}}"#).is_err());
}

#[test]
fn tool_form_ids_are_scoped_to_their_parent_even_when_the_parent_is_closed() {
    use solidcraft_ui_intent::form::{Field, validate};

    let valid = [
        Field::section("first", "Side", true, vec![Field::hint("distance", "Depth")]),
        Field::section("second", "Side", false, vec![Field::hint("distance", "Depth")]),
    ];
    assert!(validate(&valid).is_ok());
    let duplicate = [Field::section("second", "Side", false, vec![Field::hint("depth", "A"), Field::hint("depth", "B")])];
    let reason = validate(&duplicate).expect_err("duplicate binding roles must be rejected");
    assert!(reason.contains("second") && reason.contains("depth"));
    assert!(validate(&[Field::hint("  ", "label")]).is_err());
}

#[test]
fn a_host_can_edit_a_field_by_semantic_identity_without_a_widget_or_its_label() {
    use solidcraft_ui_intent::form::{Element, Field, Numeric, validate};

    let mut start = 2.0;
    let mut end = 7.0;
    let group = Field::section(
        "extent",
        "Ausdehnung",
        true,
        vec![
            Field::numeric("start", Numeric::BoundedLength("Abstand", &mut start, "cm", 2, 0.0..=50.0, 0.1)),
            Field::numeric("end", Numeric::BoundedLength("Abstand", &mut end, "cm", 2, 0.0..=50.0, 0.1)),
        ],
    );
    let mut fields = [group];
    assert!(validate(&fields).is_ok());
    let Element::Section { children, .. } = &mut fields[0].element else { panic!("expected section") };
    let selected = children.iter_mut().find(|field| field.id == "end").expect("end field");
    let Element::Numeric(Numeric::BoundedLength(_, value, units, decimals, _, _)) = &mut selected.element else { panic!("expected length") };
    assert_eq!((*units, *decimals), ("cm", 2));
    **value = 9.0;
    assert_eq!((start, end), (2.0, 9.0));
}

#[test]
fn action_groups_reject_ambiguous_intent_targets() {
    use solidcraft_ui_intent::form::{Control, Field, validate};
    let (mut apply, mut remove) = (false, false);
    let buttons = vec![("apply", "Apply", true, &mut apply), ("apply", "Remove", true, &mut remove)];
    assert!(validate(&[Field::control("actions", Control::Actions { buttons })]).is_err());
}

#[test]
fn tool_accept_requires_a_named_action_and_an_idle_valid_draft() {
    use solidcraft_ui_intent::tool::ToolActions;
    let ready = ToolActions::confirm(true);
    assert!(ready.can_accept());
    assert!(!ToolActions { valid: false, ..ready }.can_accept());
    assert!(!ToolActions { applying: true, ..ready }.can_accept());
    assert!(!ToolActions { accept: None, ..ready }.can_accept());
    assert!(!ToolActions { accept: Some(" "), ..ready }.can_accept());
}

#[test]
fn choice_labels_remain_bound_to_their_own_targets_and_icons() {
    use solidcraft_ui_intent::form::{Control, Field, validate};
    let names = ["first", "second"];
    let mut selected = 0;
    for (targets, valid) in [(&[][..], true), (&["one", "two"][..], true), (&["one"][..], false), (&["one", "one"][..], false)] {
        assert_eq!(validate(&[Field::segments("direction", "Direction", &mut selected, &names, targets)]).is_ok(), valid);
    }
    let field = Field::control(
        "direction",
        Control::Icons { leading: None, label: "Direction", selected: &mut selected, labels: &names, icons: &["forward"] },
    );
    assert!(validate(&[field]).is_err());
    let mut chosen = None;
    let field = Field::control(
        "blends",
        Control::MixedIcons { label: "Blend", options: vec![("a", "icon", String::new())], states: &[], caption: "", chosen: &mut chosen },
    );
    assert!(validate(&[field]).is_err());
}

#[test]
fn reference_cards_scope_fields_and_leading_actions_to_the_selected_object() {
    use solidcraft_ui_intent::form::{Control, Element, Field, IconAction, validate};

    let (mut hovered, mut swap) = (false, false);
    let mut corner = 1;
    let card = Field::reference_card(
        "rim:A",
        "Corner",
        "corner",
        true,
        vec![Field::control(
            "kind",
            Control::Icons {
                label: "Corner type",
                selected: &mut corner,
                labels: &["Butt", "Overlap"],
                icons: &["butt", "overlap"],
                leading: Some(IconAction { icon: "swap", label: "Swap sides", target: "swap", visible: true, clicked: &mut swap }),
            },
        )],
    )
    .with_card_hover(&mut hovered);
    let mut cards = [card, Field::reference_card("rim:B", "Corner", "corner", false, vec![Field::value("kind", "Corner type", "Butt")])];
    assert!(validate(&cards).is_ok());
    cards.swap(0, 1);
    let Element::Reference { children, hovered: Some(on_hover), .. } = &mut cards[1].element else { panic!("missing reference") };
    let Element::Control(Control::Icons { leading: Some(action), .. }) = &mut children[0].element else { panic!("missing action") };
    *action.clicked = true;
    **on_hover = true;
    cards[0].id = cards[1].id;
    assert!(validate(&cards).is_err(), "repeated reference keys would share focus and disclosure state");
    assert!(hovered && swap);
    assert_eq!(corner, 1, "swapping sides must preserve the corner type");
}

fn manipulation_tool() -> Described {
    use manipulation::{Authority, Binding, Datum, Motion, Operation, TurnDomain};
    let mut result = Binding::length(id("tool/result"));
    result.authority = Authority::Result;
    let bindings = vec![
        Binding::length(id("tool/depth")),
        Binding::angle(id("tool/slope")),
        Binding::length(id("tool/x")),
        Binding::length(id("tool/y")),
        result,
    ];
    let datum = Datum { reference: id("tool/base"), frame: manipulation::Frame::World, origin_mm: [0.0; 3] };
    let operations = vec![
        Operation { id: id("tool/pull"), datum: datum.clone(), motion: Motion::Span { length: id("tool/depth"), direction: [0.0, 0.0, 1.0] } },
        Operation {
            id: id("tool/tilt"),
            datum: datum.clone(),
            motion: Motion::Turn { angle: id("tool/slope"), axis: [1.0, 0.0, 0.0], domain: TurnDomain::Sweep },
        },
        Operation {
            id: id("tool/slide"),
            datum,
            motion: Motion::Translate { offsets: [id("tool/x"), id("tool/y")], directions: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] },
        },
    ];
    let mut result = node("tool/result", value(ValueType::Length, ValueData::Length(24.0)));
    if let NodeKind::Value(field) = &mut result.kind {
        field.availability = Availability::Disabled(label());
    }
    let children = vec![
        node("tool/depth", value(ValueType::Length, ValueData::Length(12.0))),
        node("tool/slope", value(ValueType::Angle, ValueData::Angle(0.1))),
        node("tool/x", value(ValueType::Length, ValueData::Length(2.0))),
        node("tool/y", value(ValueType::Length, ValueData::Length(3.0))),
        result,
    ];
    let fallback = node("tool/fields", NodeKind::Group { purpose: GroupPurpose::Section, label: Some(label()), children });
    let kind = manipulation::ManipulationSet::new(bindings, operations).canvas(fallback).unwrap();
    Described {
        module: ModuleId::new("tool").unwrap(),
        role: Role::ToolPanel,
        instance: InstanceEpoch { module: "tool".into(), instance: 1 },
        root: node("tool", NodeKind::Group { purpose: GroupPurpose::Section, label: None, children: vec![node("tool/spatial", kind)] }),
    }
}

#[test]
fn manipulation_tool_round_trips_with_one_canonical_group() {
    let source = manipulation_tool();
    let decoded: Described = serde_json::from_slice(&serde_json::to_vec(&source).unwrap()).unwrap();
    assert_eq!(decoded, source);
    validate(&decoded.root).unwrap();
    let NodeKind::Group { children, .. } = &decoded.root.kind else { panic!("missing tool") };
    let NodeKind::Canvas { data, fallback, .. } = &children[0].kind else { panic!("missing canvas") };
    let set = manipulation::ManipulationSet::decode(data, fallback).unwrap();
    assert_eq!(set.operations.len(), 3);
    assert_eq!(set.operations[0].id, id("tool/pull"));
    assert_eq!(set.bindings[4].authority, manipulation::Authority::Result);
    let legacy = decoded.root.for_manipulation_version(None);
    assert_eq!(&legacy.id, source.module.as_node_id());
    let NodeKind::Group { children, .. } = &legacy.kind else { panic!("missing legacy tool") };
    assert_eq!(children[0], projected_group("tool/spatial", fallback.as_ref().clone()));
    validate(&legacy).unwrap();
    assert!(!serde_json::to_string(&legacy).unwrap().contains("manipulation_set"));
}

#[test]
fn manipulation_projection_preserves_module_root_and_attention_target() {
    let NodeKind::Group { mut children, .. } = manipulation_tool().root.kind else { panic!("missing tool") };
    let mut root = children.remove(0);
    root.id = id("tool");
    let NodeKind::Canvas { fallback, .. } = &mut root.kind else { panic!("missing canvas") };
    let NodeKind::Group { children, .. } = &mut fallback.kind else { panic!("missing fields") };
    children.push(node("tool/reveal", NodeKind::Attention { target: id("tool"), kind: AttentionKind::Reveal }));
    validate(&root).unwrap();
    let projected = root.for_manipulation_version(None);
    validate(&projected).unwrap();
    assert_eq!(projected.id, root.id);
    let NodeKind::Group { children, .. } = &projected.kind else { panic!("missing wrapper") };
    let NodeKind::Group { children, .. } = &children[0].kind else { panic!("missing fallback") };
    assert!(matches!(&children.last().unwrap().kind, NodeKind::Attention { target, .. } if target == &projected.id));
}

#[test]
fn manipulation_rejects_invalid_wire_data_and_fallbacks() {
    let reject = |change: fn(&mut serde_json::Value, &mut Node)| {
        let mut root = manipulation_tool().root;
        let NodeKind::Group { children, .. } = &mut root.kind else { panic!("missing tool") };
        let NodeKind::Canvas { data, fallback, .. } = &mut children[0].kind else { panic!("missing canvas") };
        change(data, fallback);
        assert!(validate(&root).unwrap_err().iter().any(|e| matches!(e, ValidationError::InvalidManipulation { .. })));
    };
    reject(|data, _| data["version"] = json!(2));
    reject(|data, _| data["extra"] = json!(true));
    reject(|data, _| data["operations"][0]["motion"]["span"]["length"] = json!("tool/missing"));
    reject(|data, _| data["operations"][0]["motion"]["span"]["length"] = json!("tool/result"));
    reject(|data, _| data["operations"][0]["id"] = json!("tool/slide"));
    reject(|data, _| data["operations"][0]["id"] = json!("tool/spatial"));
    reject(|data, _| data["bindings"][1]["field"] = json!("tool/depth"));
    reject(|data, _| data["bindings"][0]["unit"] = json!("radians"));
    reject(|data, _| data["bindings"][0]["max"] = json!(10.0));
    reject(|data, _| data["operations"][2]["motion"]["translate"]["offsets"] = json!(["tool/x", "tool/x"]));
    reject(|data, _| data["operations"][2]["motion"]["translate"]["directions"] = json!([[1, 0, 0], [1, 0, 0]]));
    reject(|data, _| data["operations"][2]["motion"]["translate"]["directions"] = json!([[1, 0, 0], [-2, 0, 0]]));
    reject(|data, _| data["bindings"][4]["authority"] = json!({"linked":{"driver":"tool/missing"}}));
    reject(|data, _| data["bindings"][4]["authority"] = json!({"linked":{"driver":"tool/result"}}));
    reject(|_, fallback| fallback.kind = NodeKind::Separator);
    reject(|_, fallback| {
        if let NodeKind::Group { children, .. } = &mut fallback.kind {
            children.pop();
        }
    });
}

#[test]
fn manipulation_inventory_matches_the_wire_kinds() {
    let inventory = include_str!("../canvas-kinds.txt");
    let names = inventory.lines().filter(|line| !line.starts_with('#')).collect::<Vec<_>>();
    let schema = schemars::schema_for!(CanvasKind);
    let mut variants = schema.get("enum").unwrap().as_array().unwrap().iter().map(|kind| kind.as_str().unwrap()).collect::<Vec<_>>();
    variants.sort_unstable();
    assert_eq!(names, variants);
}

fn registered_depth(expanded: bool, draft: &mut f64, edit: Option<&Intent>) -> Result<form::registration::Mode, String> {
    use form::registration::{Input, Mode, Route};
    use form::{CardDelete, Element, Field, Numeric};
    use manipulation::{Binding, Datum, Frame, ManipulationSet, Motion, Operation};

    let height = id("tool/edge:9/segment:17/height");
    let datum = Datum { reference: id("tool/base"), frame: Frame::World, origin_mm: [0.0; 3] };
    let motion = Motion::Span { length: height.clone(), direction: [0.0, 0.0, 1.0] };
    let operation = Operation { id: id("tool/pull"), datum, motion };
    let mut binding = Binding::length(height.clone());
    binding.min = Some(0.0);
    binding.max = Some(100.0);
    let set = ManipulationSet::new(vec![binding], vec![operation]);
    let mut remove = false;
    let group = Field::removable_group(
        "segment:17",
        "Segment",
        vec![Field::numeric("height", Numeric::BoundedLength("Height", draft, "mm", 2, 0.0..=100.0, 1.0))],
        CardDelete { tooltip: "Remove", target: "remove", clicked: &mut remove },
    );
    let mut sibling = 37.0;
    let mut from = "0".to_owned();
    let mut to = "1".to_owned();
    let pair = Field::control(
        "range",
        form::Control::TextPair {
            label: "Range",
            captions: ["From", "To"],
            values: [&mut from, &mut to],
            names: ["start", "end"],
            hints: ["0", "1"],
        },
    );
    let mut fields = [
        Field::reference_card("edge:9", "Edge", "edge", expanded, vec![group, pair]),
        Field::reference_card(
            "edge:4",
            "Other edge",
            "edge",
            true,
            vec![Field::numeric("height", Numeric::BoundedLength("Height", &mut sibling, "mm", 2, 0.0..=100.0, 1.0))],
        ),
    ];
    if !expanded {
        fields.reverse();
    }
    // A stand-in for #31874's borrowed field visit. Do not retain or clone the draft.
    let mut writes = 0;
    fn visit(parent: &NodeId, fields: &mut [Field<'_>], edit: Option<&Intent>, writes: &mut usize) -> Vec<Node> {
        let mut nodes = Vec::new();
        for field in fields {
            let path = parent.child(field.id).unwrap();
            if let Some(children) = field.children_mut() {
                nodes.extend(visit(&path, children, edit, writes));
            } else if let Element::Numeric(Numeric::BoundedLength(_, current, ..)) = &mut field.element {
                if let Some(intent) = edit.filter(|intent| intent.node == path)
                    && let Act::Set(ValueData::Length(n)) = &intent.act
                {
                    **current = *n;
                    *writes += 1;
                }
                nodes.push(node(path.as_str(), value(ValueType::Length, ValueData::Length(**current))));
            }
        }
        nodes
    }
    let children = visit(&id("tool"), &mut fields, edit, &mut writes);
    assert_eq!(writes, usize::from(edit.is_some()));
    let fallback = node("tool/fields", NodeKind::Group { purpose: GroupPurpose::Section, label: Some(label()), children });
    let canvas = node("tool", set.canvas(fallback)?);
    let inputs = [
        Input { parameter: Some("height"), route: Route::Driver(height) },
        Input { parameter: None, route: Route::NonSpatial { field: id("tool/edge:9/range/0"), reason: "Unitless fraction of the interval" } },
        Input { parameter: None, route: Route::NonSpatial { field: id("tool/edge:9/range/1"), reason: "Unitless fraction of the interval" } },
        Input { parameter: None, route: Route::PanelOnly { field: id("tool/edge:4/height"), reason: "Datum unavailable", reviewer: "fixture" } },
    ];
    let result = Mode::bind(id("split"), &id("tool"), &fields, &inputs, Some(&canvas));
    drop(fields);
    assert_eq!(sibling, 37.0);
    result
}

#[test]
fn registered_tool_accounts_for_collapsed_fields_and_every_command_input() {
    use form::registration::{Registration, audit};

    let mut draft = 12.0;
    for expanded in [true, false] {
        let edit = Intent {
            instance: InstanceEpoch { module: "tool".into(), instance: 1 },
            node: id("tool/edge:9/segment:17/height"),
            act: Act::Set(ValueData::Length(18.0)),
            phase: Phase::Commit,
        };
        registered_depth(expanded, &mut draft, (!expanded).then_some(&edit)).unwrap();
        assert_eq!(draft, if expanded { 12.0 } else { 18.0 });
    }
    let definition = || {
        Ok(Registration::Interactive {
            command: "test.depth",
            boundary: id("tool"),
            modes: vec![registered_depth(false, &mut 12.0, None)?],
            inventory: None,
        })
    };
    let schema = |_: &str| Some(json!({"properties":{"height":{"type":"number"}}}));
    assert!(audit(["test.depth"], "", &[definition], schema, |_| true).is_ok());
    assert!(audit(["test.depth", "test.new"], "", &[definition], schema, |_| true).is_err());
    assert!(audit(["test.depth"], "test.depth", &[definition], schema, |_| true).is_err());
    assert!(
        audit(["test.depth"], "", &[definition], |_| Some(json!({"properties":{"height":{"type":"number"},"side":{"type":"string"}}})), |_| true)
            .is_err()
    );
    assert!(audit(["test.depth"], "", &[definition], |_| None, |_| true).is_err());
    let mislabeled = || Ok(Registration::NonInteractive { command: "test.depth", reason: "Internal" });
    assert!(audit(["test.depth"], "", &[mislabeled], schema, |_| true).is_err());
}

#[test]
fn spatial_panel_omission_needs_a_reason_and_reviewer_per_binding() {
    use form::registration::{Input, Mode, Route};
    use form::{Field, Quantity};

    let mut value = "12 mm".to_owned();
    let fields = [Field::expr("depth", "Depth", &mut value, "").with_quantity(Quantity::Length)];
    let check = |route| Mode::bind(id("one_side"), &id("tool"), &fields, &[Input { parameter: Some("depth"), route }], None);
    assert!(Mode::bind(id("one_side"), &id("tool"), &fields, &[], None).is_err());
    assert!(check(Route::Panel(id("tool/depth"))).is_err());
    assert!(check(Route::Driver(id("tool/depth"))).is_err());
    let omission = |reviewer| Route::PanelOnly { field: id("tool/depth"), reason: "No fixed datum in this mode", reviewer };
    assert!(check(omission("")).is_err());
    assert!(check(omission("reviewer")).is_ok());
}

#[test]
fn registration_checks_nested_members_and_every_finite_mode() {
    use form::Field;
    use form::registration::{Input, Mode, Registration, Route, audit};

    fn mode(name: &str) -> Mode {
        let mut selected = 0;
        let mut reverse = false;
        let fields = [Field::choice("mode", "Mode", &mut selected, &["Split", "Full"]), Field::toggle("reverse", "Reverse", &mut reverse)];
        let inputs = [
            Input { parameter: Some("mode"), route: Route::Panel(id("tool/mode")) },
            Input { parameter: Some("rows[].reverse"), route: Route::Panel(id("tool/reverse")) },
            Input { parameter: Some("origin[0]"), route: Route::System { reason: "X from the support" } },
            Input { parameter: Some("origin[1]"), route: Route::System { reason: "Y from the support" } },
        ];
        Mode::bind(id(name), &id("tool"), &fields, &inputs, None).unwrap()
    }

    let schema = json!({
        "type":"object", "$defs":{
            "row":{"properties":{"reverse":{"type":"boolean"}}},
            "direction":{"type":"string","enum":["split","full"]}
        },
        "allOf":[{"properties":{
            "mode":{"anyOf":[{"$ref":"#/$defs/direction"},{"type":"null"}]},
            "rows":{"type":"array","items":{"$ref":"#/$defs/row"}},
            "origin":{"type":"array","prefixItems":[{"type":"number"},{"type":"number"}],"items":false}
        }}]
    });
    let definition =
        || Ok(Registration::Interactive { command: "test.rows", boundary: id("tool"), modes: vec![mode("split"), mode("full")], inventory: None });
    let check = |schema: serde_json::Value| audit(["test.rows"], "", &[definition], |_| Some(schema.clone()), |_| true);
    check(schema.clone()).unwrap();
    let mut changed = schema.clone();
    changed["allOf"][0]["properties"]["origin"].as_object_mut().unwrap().remove("items");
    assert!(check(changed.clone()).unwrap_err().contains("unconstrained tuple tail"));
    changed["allOf"][0]["properties"]["origin"]["maxItems"] = json!(2);
    check(changed.clone()).unwrap();
    changed["allOf"][0]["required"] = json!(["mode", "width"]);
    assert!(check(changed).unwrap_err().contains("width"));
    let mut changed = schema.clone();
    changed["$defs"]["row"]["properties"]["spacing"] = json!({"type":"number"});
    assert!(check(changed).unwrap_err().contains("rows[].spacing"));
    let mut changed = schema.clone();
    changed["$defs"]["direction"]["enum"] = json!(["split", "full", "mirrored"]);
    assert!(check(changed).unwrap_err().contains("unclassified mode mirrored"));
    let mut changed = schema.clone();
    changed["$defs"]["row"] = json!({"$ref":"#/$defs/missing"});
    assert!(check(changed).unwrap_err().contains("unresolved"));
    let mut recursive = schema;
    recursive["$defs"]["row"] = json!({"$ref":"#/$defs/row"});
    assert!(check(recursive).unwrap_err().contains("recursive"));
}

#[test]
fn registration_consumes_each_field_and_command_slot_exactly_once() {
    use form::Field;
    use form::registration::{Input, Mode, Route};
    let (mut a, mut b) = (false, false);
    let fields = [Field::toggle("a", "One", &mut a), Field::toggle("b", "Two", &mut b)];
    let check = |parameter, field| {
        let inputs =
            [Input { parameter: Some("a"), route: Route::Panel(id("tool/a")) }, Input { parameter: Some(parameter), route: Route::Panel(id(field)) }];
        Mode::bind(id("default"), &id("tool"), &fields, &inputs, None)
    };
    check("b", "tool/b").unwrap();
    assert!(check("a", "tool/b").unwrap_err().contains("repeated input"));
    assert!(check("b", "tool/a").unwrap_err().contains("repeated field"));
}

#[test]
fn registration_preserves_authored_expressions_across_field_batches() {
    use form::registration::{Input, Route, Visit};
    use form::{Field, Quantity};
    use manipulation::{Binding, Datum, Frame, ManipulationSet, Motion, Operation, TurnDomain};

    let depth = id("tool/distance");
    let taper = id("tool/advanced/taper");
    let mut length = Binding::length(depth.clone());
    length.max = Some(50.0);
    let angle = Binding::angle(taper.clone());
    let datum = Datum { reference: id("tool/profile"), frame: Frame::World, origin_mm: [0.0; 3] };
    let set = ManipulationSet::new(
        vec![length.clone(), angle.clone()],
        vec![
            Operation { id: id("tool/pull"), datum: datum.clone(), motion: Motion::Span { length: depth.clone(), direction: [0.0, 0.0, 1.0] } },
            Operation { id: id("tool/turn"), datum, motion: Motion::Turn { angle: taper.clone(), axis: [1.0, 0.0, 0.0], domain: TurnDomain::Sweep } },
        ],
    );
    let children = vec![
        node(depth.as_str(), value(ValueType::Length, ValueData::Length(12.0))),
        node(taper.as_str(), value(ValueType::Angle, ValueData::Angle(0.1))),
    ];
    let fallback = node("tool/fields", NodeKind::Group { purpose: GroupPurpose::Section, label: Some(label()), children });
    let canvas = node("tool/handles", set.canvas(fallback).unwrap());
    let inputs = [
        Input { parameter: Some("distance"), route: Route::Driver(depth.clone()) },
        Input { parameter: Some("taper"), route: Route::Driver(taper.clone()) },
    ];
    let collect = || {
        let mut distance = "width / 2".to_owned();
        let mut slope = "0.1 rad".to_owned();
        let first = Visit::new(id("tool")).batch(&[Field::expr("distance", "Distance", &mut distance, "").with_quantity(Quantity::Length)]).unwrap();
        let step = Field::step("taper", "Taper", &mut slope, "", "1 deg", &|_, _| None);
        first.batch(&[Field::advanced("advanced", vec![step])]).unwrap()
    };
    let finish = |binding, mm| {
        collect()
            .evaluate(binding, |source| {
                assert_eq!(source, "width / 2");
                Ok(mm)
            })?
            .evaluate(angle.clone(), |source| {
                assert_eq!(source, "0.1 rad");
                Ok(0.1)
            })?
            .finish(id("one_side"), &inputs, Some(&canvas))
    };
    let mode = finish(length.clone(), 12.0).unwrap();
    let result = mode.expression(&depth).unwrap();
    assert_eq!(result.source, "width / 2");
    assert_eq!(result.binding, length);
    assert_eq!(result.value, 12.0);
    assert_eq!(mode.expression(&taper).unwrap().value, 0.1);
    assert!(finish(length.clone(), 13.0).is_err());
    assert!(finish(Binding::length(depth.clone()), 12.0).is_err());
    assert!(collect().evaluate(Binding::angle(depth), |_| Ok(12.0)).is_err());
    assert!(collect().evaluate(length, |_| Err("incomplete input".into())).is_err());
    assert!(collect().batch(&[Field::toggle("distance", "Repeated", &mut false)]).is_err());
}

#[test]
fn registration_one_resolved_pick_claims_explicit_nested_inputs() {
    use form::registration::{Input, Route, Visit};
    use form::{Accessory, Field, GeometryPick, PickOutcome};

    let target = id("tool/field:abc");
    let role = id("end_reference");
    let collect = || {
        let mut outcome = PickOutcome::default();
        let pick = GeometryPick {
            label: "To Object",
            prompt: "Choose an object",
            help: "",
            active: true,
            filled: false,
            available: true,
            clearable: false,
            expanded: None,
            chain: None,
            listed: None,
        };
        let field = Field::accessory("pick_To Object", Accessory::GeometryPick(&pick, &mut outcome));
        Visit::new(id("tool")).resolved_pick(target.clone(), &field).unwrap()
    };
    let check = |parameters: &[&str]| {
        let input = Input { parameter: None, route: Route::PickGroup { field: target.clone(), role: role.clone(), parameters } };
        collect().finish(id("to_object"), &[input], None)
    };
    let mode = check(&["to.sketch", "to.point", "to.plane"]).unwrap();
    assert_eq!(mode.pick(&role), Some(&target));
    assert!(check(&["to.plane", "to.plane"]).is_err());
    assert!(check(&[]).is_err());
}

#[test]
fn registration_checks_disabled_length_snapshots() {
    use form::registration::{Input, Mode, Route};
    use form::{Field, Numeric};
    use manipulation::{Authority, Binding, Datum, Frame, ManipulationSet, Motion, Operation};

    let check = |current: f64, upper: f64, angle: bool, enabled: bool| {
        let mut depth = Binding::length(id("tool/depth"));
        depth.min = Some(0.0);
        depth.max = Some(100.0);
        let mut result = if angle { Binding::angle(id("tool/result")) } else { Binding::length(id("tool/result")) };
        result.authority = Authority::Result;
        result.min = Some(0.0);
        result.max = Some(upper);
        let datum = Datum { reference: id("tool/base"), frame: Frame::World, origin_mm: [0.0; 3] };
        let motion = Motion::Span { length: depth.field.clone(), direction: [0.0, 0.0, 1.0] };
        let operation = Operation { id: id("tool/pull"), datum, motion };
        let set = ManipulationSet::new(vec![depth, result], vec![operation]);
        let kind = if angle { value(ValueType::Angle, ValueData::Angle(current)) } else { value(ValueType::Length, ValueData::Length(current)) };
        let mut output = node("tool/result", kind);
        if let NodeKind::Value(field) = &mut output.kind {
            field.availability = Availability::Disabled(label());
        }
        let children = vec![node("tool/depth", value(ValueType::Length, ValueData::Length(12.0))), output];
        let fallback = node("tool/fields", NodeKind::Group { purpose: GroupPurpose::Section, label: Some(label()), children });
        let canvas = node("tool/handles", set.canvas(fallback).unwrap());
        let mut draft = 12.0;
        let mut borrowed = 5.0;
        let fields = [
            Field::numeric("depth", Numeric::BoundedLength("Depth", &mut draft, "mm", 2, 0.0..=100.0, 1.0)),
            Field::numeric("result", Numeric::BoundedLength("Result", &mut borrowed, "mm", 2, 0.0..=100.0, 1.0)).enabled(enabled),
        ];
        let inputs = [
            Input { parameter: Some("depth"), route: Route::Driver(id("tool/depth")) },
            Input { parameter: None, route: Route::Derived(id("tool/result")) },
        ];
        Mode::bind(id("split"), &id("tool"), &fields, &inputs, Some(&canvas))
    };
    check(5.0, 100.0, false, false).unwrap();
    for (current, upper, angle) in [(99.0, 100.0, false), (5.0, 90.0, false), (5.0, 100.0, true)] {
        assert!(check(current, upper, angle, false).unwrap_err().contains("borrowed value or limits"));
    }
    assert!(check(5.0, 100.0, false, true).unwrap_err().contains("writable draft"));
}

#[test]
fn registration_intersects_finite_mode_constraints() {
    use form::Field;
    use form::registration::{Input, Mode, Registration, Route, audit};

    let definition = || {
        let mut selected = 0;
        let fields = [Field::choice("mode", "Mode", &mut selected, &["Split", "Full"])];
        let inputs = [Input { parameter: Some("mode"), route: Route::Panel(id("tool/mode")) }];
        let mode = Mode::bind(id("split"), &id("tool"), &fields, &inputs, None)?;
        Ok(Registration::Interactive { command: "test.span", boundary: id("tool"), modes: vec![mode], inventory: None })
    };
    let check = |schema: serde_json::Value| audit(["test.span"], "", &[definition], |_| Some(schema.clone()), |_| true);
    check(json!({"properties":{"mode":{"allOf":[{"enum":["split","full"]},{"enum":["split"]}]}}})).unwrap();
    check(json!({
        "$defs":{"modes":{"anyOf":[{"const":"split"},{"const":"full"}]}},
        "allOf":[{"properties":{"mode":{"$ref":"#/$defs/modes"}}},{"properties":{"mode":{"const":"split"}}}]
    }))
    .unwrap();
    let remaining = json!({"properties":{"mode":{"allOf":[{"type":"string"},{"enum":["full","split"]}]}}});
    assert!(check(remaining).unwrap_err().contains("unclassified mode full"));
    let disjoint = json!({"properties":{"mode":{"allOf":[{"const":"split"},{"const":"full"}]}}});
    assert!(check(disjoint).unwrap_err().contains("disjoint mode constraints"));
}

#[test]
fn registration_distinguishes_open_and_nullable_mode_alternatives() {
    use form::Field;
    use form::registration::{Input, Mode, Registration, Route, audit};

    let definition = || {
        let mut selected = 0;
        let fields = [Field::choice("mode", "Mode", &mut selected, &["Split", "Full"])];
        let inputs = [Input { parameter: Some("mode"), route: Route::Panel(id("tool/mode")) }];
        let mode = Mode::bind(id("split"), &id("tool"), &fields, &inputs, None)?;
        Ok(Registration::Interactive { command: "test.span", boundary: id("tool"), modes: vec![mode], inventory: None })
    };
    let check = |mode: serde_json::Value| {
        let schema = json!({"properties":{"mode":mode}});
        audit(["test.span"], "", &[definition], |_| Some(schema.clone()), |_| true)
            .map(|report| report.iter().any(|line| line.contains("no finite discriminator")))
    };
    let open = json!({"anyOf":[{"const":"split"},{"type":"string"}]});
    assert!(check(open.clone()).unwrap());
    assert!(check(json!({"oneOf":[{"type":["string","null"]},{"const":"full"}]})).unwrap());
    assert!(!check(json!({"anyOf":[{"const":"split"},{"type":"null"}]})).unwrap());
    assert!(!check(json!({"allOf":[open,{"const":"split"}]})).unwrap());
    let finite = json!({"anyOf":[{"const":"split"},{"const":"full"},{"const":null}]});
    assert!(check(finite).unwrap_err().contains("unclassified mode full"));
}

#[test]
fn registration_requires_review_for_object_alternatives_without_a_mode_restriction() {
    use form::Field;
    use form::registration::{Input, Mode, Registration, Route, audit};

    let definition = || {
        let mut selected = 0;
        let fields = [Field::choice("mode", "Mode", &mut selected, &["Split", "Full"])];
        let inputs = [
            Input { parameter: Some("mode"), route: Route::Panel(id("tool/mode")) },
            Input { parameter: Some("width"), route: Route::System { reason: "Width from the support" } },
        ];
        let mode = Mode::bind(id("split"), &id("tool"), &fields, &inputs, None)?;
        Ok(Registration::Interactive { command: "test.span", boundary: id("tool"), modes: vec![mode], inventory: None })
    };
    let check = |mode: serde_json::Value, other: serde_json::Value| {
        let schema = json!({
            "properties":{"mode":mode,"width":{"type":"number"}},
            "anyOf":[{"properties":{"mode":{"const":"split"}}},other]
        });
        audit(["test.span"], "", &[definition], |_| Some(schema.clone()), |_| true)
            .map(|report| report.iter().any(|line| line.contains("no finite discriminator")))
    };
    let open = json!({"type":"string"});
    let width = json!({"required":["width"]});
    assert!(check(open.clone(), width.clone()).unwrap());
    assert!(check(open.clone(), json!({"properties":{"width":{"type":"number"}}})).unwrap());
    assert!(!check(open.clone(), json!({"properties":{"mode":{"type":"null"}}})).unwrap());
    assert!(!check(open, json!({"properties":{"width":{"type":"number"}},"additionalProperties":false})).unwrap());
    assert!(!check(json!({"const":"split"}), width.clone()).unwrap());
    assert!(check(json!({"enum":["split","full"]}), width).unwrap_err().contains("unclassified mode full"));
}

#[test]
fn registration_counts_exclusive_mode_matches_before_narrowing() {
    use form::Field;
    use form::registration::{Input, Mode, Registration, Route, audit};

    let definition = || {
        let mut selected = 0;
        let fields = [Field::choice("mode", "Mode", &mut selected, &["Split", "Full"])];
        let inputs = [Input { parameter: Some("mode"), route: Route::Panel(id("tool/mode")) }];
        let mode = Mode::bind(id("split"), &id("tool"), &fields, &inputs, None)?;
        Ok(Registration::Interactive { command: "test.span", boundary: id("tool"), modes: vec![mode], inventory: None })
    };
    let check = |mode: serde_json::Value| {
        let schema = json!({"properties":{"mode":mode}, "$defs":{"both":{"enum":["split","full"]}}});
        audit(["test.span"], "", &[definition], |_| Some(schema.clone()), |_| true)
            .map(|report| report.iter().any(|line| line.contains("no finite discriminator")))
    };
    let branches = json!([{"enum":["split","full"]},{"const":"full"}]);
    for excluded in [json!({"type":"null","enum":["full",null]}), json!({"type":["null"],"const":"full"})] {
        let mode = json!({"oneOf":[{"enum":["split","full"]},excluded]});
        assert!(check(mode).unwrap_err().contains("unclassified mode full"));
    }
    assert!(!check(json!({"oneOf":branches})).unwrap());
    assert!(check(json!({"anyOf":branches})).unwrap_err().contains("unclassified mode full"));
    assert!(!check(json!({"oneOf":[{"$ref":"#/$defs/both"},{"const":"full"},{"const":"full"}]})).unwrap());
    let open = json!({"oneOf":[{"type":"string"},{"const":"full"}]});
    assert!(check(open.clone()).unwrap());
    assert!(!check(json!({"allOf":[open,{"$ref":"#/$defs/both"}]})).unwrap());
    assert!(!check(json!({"allOf":[{"$ref":"#/$defs/both"},open]})).unwrap());
    // A pattern is not an unconditional string match: "full" is
    // admitted by the const alone. Keep the explicit review note
    // regardless of the ordering of the enclosing allOf.
    for restricted in [json!({"type":"string","pattern":"^split$"}), json!({"type":"string","minLength":5}), json!({"type":"string","maxLength":5})] {
        let either = json!({"oneOf":[restricted,{"const":"full"}]});
        assert!(check(json!({"allOf":[either,{"$ref":"#/$defs/both"}]})).unwrap());
        assert!(check(json!({"allOf":[{"$ref":"#/$defs/both"},either]})).unwrap());
    }
    let empty = json!({"oneOf":[{"const":"full"},{"const":"full"}]});
    assert!(!check(json!({"anyOf":[empty,{"const":"split"}]})).unwrap());
    assert!(check(empty).unwrap_err().contains("disjoint mode constraints"));
}

#[test]
fn registration_resolved_expressions_keep_scope_identity_and_source() {
    use form::registration::Visit;
    use manipulation::Binding;
    let field = id("tool/advanced/taper");
    let collect = || Visit::new(id("tool")).resolved_expression(field.clone(), "draft / 2", true).unwrap();
    assert!(Visit::new(id("tool")).resolved_expression(id("toolbox/taper"), "1", true).is_err());
    assert!(collect().resolved_expression(field.clone(), "2", true).is_err());
    assert!(collect().evaluate(Binding::angle(id("tool/taper")), |_| Ok(0.1)).is_err());
    assert!(
        collect()
            .evaluate(Binding::angle(field.clone()), |source| {
                assert_eq!(source, "draft / 2");
                Ok(0.1)
            })
            .is_ok()
    );
    let linked = Visit::new(id("tool")).resolved_expression(field.clone(), "", false).unwrap();
    assert!(linked.evaluate(Binding::angle(field), |_| Ok(0.1)).is_err());
}

#[test]
fn selection_dimensions_deduplicate_across_witnesses_and_keep_the_same_activation() {
    use manipulation::{
        Binding,
        selection::{Access, DimensionId, Emphasis, Measurement, Selection, Witness},
    };

    let mut selection = Selection::default();
    let mut instance = InstanceEpoch { module: "tool".into(), instance: 1 };
    let fields = [node("tool/depth", value(ValueType::Length, ValueData::Length(12.0)))];
    let bindings = [Binding::length(id("tool/depth"))];
    let depth = Measurement { id: DimensionId { owner: id("sketch/1"), local: id("constraint/1") }, field: Some(id("saved/depth")), published: true };
    let other = Measurement { id: DimensionId { owner: id("sketch/2"), local: id("constraint/1") }, field: None, published: false };
    let reports = [
        (Witness::Face(id("face/top")), depth.clone()),
        (Witness::Edge(id("edge/rim")), depth.clone()),
        (Witness::Sketch(id("sketch/1")), depth.clone()),
        (Witness::Face(id("face/top")), depth.clone()),
        (Witness::Sketch(id("sketch/2")), other.clone()),
    ];
    let draft = [(depth.id.clone(), fields[0].id.clone())];
    let mut dims = selection.collect(&instance, &bindings, &fields, &draft, reports.clone()).unwrap();
    assert_eq!(dims.marks().count(), 2);
    let mark = dims.marks().find(|m| m.measurement.id == depth.id).unwrap();
    assert_eq!(mark.witnesses.len(), 3);
    assert!(mark.measurement.published);
    assert_eq!(mark.field(), Some(&fields[0]));
    assert_eq!(mark.binding(), Some(&bindings[0]));
    assert_eq!(dims.emphasis(&depth.id), Some(Emphasis::Passive));
    assert!(dims.access().is_none());
    assert!(dims.activate(&depth.id));
    assert_eq!(dims.emphasis(&depth.id), Some(Emphasis::Chosen));
    assert_eq!(dims.emphasis(&other.id), Some(Emphasis::Active));
    assert!(matches!(dims.access(), Some(Access::Edit(n)) if std::ptr::eq(n, &fields[0])));

    let mut unpublished = reports.clone();
    for (_, m) in &mut unpublished {
        m.published = false;
    }
    let dims = selection.collect(&instance, &bindings, &fields, &draft, unpublished.clone()).unwrap();
    assert_eq!(dims.emphasis(&depth.id), Some(Emphasis::Chosen));
    assert!(matches!(dims.access(),Some(Access::Edit(n)) if std::ptr::eq(n,&fields[0])));
    assert!(!dims.marks().find(|m| m.measurement.id == depth.id).unwrap().measurement.published);

    let mut dims = selection.collect(&instance, &bindings, &fields, &draft, reports.clone().into_iter().rev()).unwrap();
    assert_eq!(dims.emphasis(&depth.id), Some(Emphasis::Chosen));
    assert!(dims.activate(&other.id));
    assert!(matches!(dims.access(), Some(Access::ReadOnly)));
    unpublished[0].1.published = true;
    assert!(selection.collect(&instance, &bindings, &fields, &draft, unpublished).is_err());
    let invalid = [(other.id.clone(), fields[0].id.clone())];
    assert!(selection.collect(&instance, &bindings, &fields, &invalid, [reports[4].clone()]).is_err());
    let mut dims = selection.collect(&instance, &bindings, &fields, &draft, reports.clone()).unwrap();
    assert!(dims.activate(&other.id));
    instance.instance += 1;
    let mut dims = selection.collect(&instance, &bindings, &fields, &draft, reports.clone()).unwrap();
    assert!(dims.access().is_none());
    assert!(dims.activate(&depth.id));
    assert_eq!(selection.collect(&instance, &[], &[], &[], []).unwrap().marks().count(), 0);
    assert!(selection.collect(&instance, &bindings, &fields, &draft, reports).unwrap().access().is_none());
}

#[test]
fn selection_dimensions_resolve_links_and_reject_ambiguous_or_stale_fields() {
    use manipulation::{
        Authority, Binding,
        selection::{Access, DimensionId, Measurement, Selection, Witness},
    };

    let mut selection = Selection::default();
    let instance = InstanceEpoch { module: "tool".into(), instance: 1 };
    let mut fields =
        ["tool/interval", "tool/span", "tool/depth", "tool/result"].map(|path| node(path, value(ValueType::Length, ValueData::Length(5.0))));
    for i in [0, 1, 3] {
        let NodeKind::Value(v) = &mut fields[i].kind else { panic!() };
        v.availability = Availability::Disabled(label());
    }
    let mut bindings = fields.each_ref().map(|n| Binding::length(n.id.clone()));
    bindings[0].authority = Authority::Linked { driver: fields[1].id.clone() };
    bindings[1].authority = Authority::Linked { driver: fields[2].id.clone() };
    bindings[3].authority = Authority::Result;
    let report = |i: usize| {
        (
            Witness::Face(id("face/top")),
            Measurement {
                id: DimensionId { owner: id("feature/1"), local: fields[i].id.clone() },
                field: Some(fields[i].id.clone()),
                published: false,
            },
        )
    };
    let reports = [report(0), report(3)];
    let angle = node("tool/angle", value(ValueType::Angle, ValueData::Angle(1.0)));
    let wrong = [(report(2).1.id, angle.id.clone())];
    let axes = [bindings[2].clone(), Binding::angle(angle.id.clone())];
    assert!(selection.collect(&instance, &axes, &[fields[2].clone(), angle], &wrong, [report(2)]).is_err());
    let mut dims = selection.collect(&instance, &bindings, &fields, &[], reports.clone()).unwrap();
    assert!(dims.activate(&reports[1].1.id));
    assert!(matches!(dims.access(), Some(Access::ReadOnly)));
    assert!(dims.activate(&reports[0].1.id));
    assert!(matches!(dims.access(), Some(Access::Reveal(n)) if std::ptr::eq(n, &fields[2])));

    let overrides = reports.clone().map(|(_, m)| (m.id, fields[2].id.clone()));
    let mut dims = selection.collect(&instance, &bindings, &fields, &overrides, reports.clone()).unwrap();
    assert!(dims.activate(&reports[1].1.id));
    assert!(matches!(dims.access(), Some(Access::ReadOnly)));
    assert!(dims.activate(&reports[0].1.id));
    assert!(matches!(dims.access(), Some(Access::Reveal(n)) if std::ptr::eq(n, &fields[2])));

    let mut conflict = report(3);
    conflict.1.id = reports[0].1.id.clone();
    assert!(selection.collect(&instance, &bindings, &fields, &[], [report(0), conflict]).is_err());
    assert!(selection.collect(&instance, &bindings, &fields, &[], reports.clone()).unwrap().access().is_none());
    assert!(selection.collect(&instance, &bindings[..2], &fields, &[], reports.clone()).is_err());
    let other = InstanceEpoch { module: "other".into(), instance: 1 };
    assert!(selection.collect(&other, &bindings, &fields, &[], reports.clone()).is_err());
    bindings[1].authority = Authority::Linked { driver: fields[0].id.clone() };
    assert!(selection.collect(&instance, &bindings, &fields, &[], reports).is_err());
}

#[test]
fn surface_canvas_negotiates_and_edits_one_support_and_point() {
    use manipulation::{Binding, Candidate, Capture, Datum, Edit, EditSession, Frame, ManipulationSet, Motion, Operation, SURFACE_VERSION, surface};
    let epoch = InstanceEpoch { module: "tool".into(), instance: 1 };
    let support = surface::Support { occurrence: id("model/block"), face: id("model/top") };
    let other = surface::Support { face: id("model/side"), ..support.clone() };
    let recipe = surface::Recipe {
        version: surface::VERSION,
        revision: surface::Revision { instance: epoch.clone(), draft: 3, model: 4 },
        support: support.clone(),
        attachment: None,
        turn: None,
        span: None,
    };
    let binding = surface::Binding {
        support: id("tool/support"),
        coordinates: [id("tool/x"), id("tool/y"), id("tool/z")],
        accept: id("tool/accept"),
        cancel: id("tool/cancel"),
    };
    let support_type = ValueType::Choice {
        cardinality: Cardinality::One,
        options: ["0", "1"].map(|id| ChoiceOption { id: id.into(), label: label(), icon: None, availability: Availability::Enabled }).to_vec(),
    };
    let mut fields = vec![node("tool/support", value(support_type, ValueData::Choice(vec!["0".into()])))];
    fields.extend(["tool/x", "tool/y", "tool/z"].map(|path| node(path, value(ValueType::Length, ValueData::Length(0.)))));
    for id in binding.actions(3).unwrap() {
        fields.push(Node {
            id,
            kind: NodeKind::Action(Action { action: ActionRef::Ui(UiAction::ApplyPreset), availability: Availability::Enabled, ..action() }),
            hints: Hints::default(),
        });
    }
    let fallback = node("tool/fields", NodeKind::Group { purpose: GroupPurpose::Section, label: Some(label()), children: fields });
    let op_id = id("tool/surface");
    let operation = Operation {
        id: op_id.clone(),
        datum: Datum { reference: support.face.clone(), frame: Frame::Support(support.face), origin_mm: [0.; 3] },
        motion: Motion::Surface(Box::new(surface::Motion { binding: binding.clone(), recipe, transitions: vec![other] })),
    };
    let set = ManipulationSet::new(binding.coordinates.clone().map(Binding::length).to_vec(), vec![operation]);
    assert_eq!(set.version, SURFACE_VERSION);
    let mut invalid = set.clone();
    invalid.version = 1;
    assert!(invalid.canvas(fallback.clone()).is_err());
    let canvas = node("tool/canvas", set.canvas(fallback.clone()).unwrap());
    let projected = canvas.for_manipulation_version(Some(1));
    assert_eq!(projected.as_ref(), &projected_group("tool/canvas", fallback));
    assert_eq!(canvas.for_manipulation_version(Some(2)).as_ref(), &canvas);
    let legacy: Node = serde_json::from_slice(&serde_json::to_vec(projected.as_ref()).unwrap()).unwrap();
    let NodeKind::Group { children, .. } = &legacy.kind else { panic!("missing projected section") };
    let [group] = children.as_slice() else { panic!("missing fallback group") };
    let NodeKind::Group { children, .. } = &group.kind else { panic!("missing projected fields") };
    let picker = children.iter().find(|child| child.id == binding.support).unwrap();
    let NodeKind::Value(picker) = &picker.kind else { panic!("missing projected support picker") };
    let revision = picker.revision;
    assert_eq!(revision, 3);

    let initial = surface::Location { support: 0, point_mm: [0.; 3], attachment: None };
    let expected = vec![
        (binding.support.clone(), ValueData::Choice(vec!["1".into()])),
        (binding.coordinates[0].clone(), ValueData::Length(5.)),
        (binding.coordinates[1].clone(), ValueData::Length(0.)),
        (binding.coordinates[2].clone(), ValueData::Length(0.)),
    ];
    let host = HostInstance(1);
    let reduce = |draft: &mut Vec<(NodeId, ValueData)>, writes: &[(NodeId, ValueData)]| {
        *draft = writes.to_vec();
        Ok(())
    };
    let mut spatial = EditSession::new(epoch.clone(), &canvas, Vec::new()).unwrap();
    let mut exact = EditSession::new(epoch.clone(), &canvas, Vec::new()).unwrap();
    let capture = Capture { id: 1, revision: 3 };
    let send = |edit: Edit| edit.intent(epoch.clone(), canvas.id.clone()).unwrap();
    let begin = send(Edit::Begin { operation: op_id.clone(), capture });
    spatial.handle(host, begin.clone(), reduce).unwrap();
    let location = surface::Location { support: 1, point_mm: [5., 0., 0.], attachment: None };
    let attachment = surface::sketch_point_attachment(42, "corner").unwrap();
    assert_eq!(surface::sketch_point_reference(&attachment), Some((42, "corner")));
    let snapped = surface::Location { attachment: Some(attachment.clone()), ..location.clone() };
    let update = send(Edit::Update { capture, sequence: 1, value: Candidate::Surface(snapped) });
    spatial
        .handle_with_surface(host, update.clone(), |draft, writes, location| {
            assert_eq!(location.and_then(|value| value.attachment.as_ref()), Some(&attachment));
            reduce(draft, writes)
        })
        .unwrap();
    assert_eq!(spatial.draft(), &expected);
    spatial.handle(host, send(Edit::Cancel { capture }), reduce).unwrap();
    assert!(spatial.draft().is_empty());
    assert!(spatial.handle(host, update, reduce).is_err());
    let capture = Capture { id: 2, revision: spatial.revision() };
    spatial.handle(host, send(Edit::Begin { operation: op_id.clone(), capture }), reduce).unwrap();
    spatial.handle(host, send(Edit::Commit { capture, sequence: 1, value: Candidate::Surface(location) }), reduce).unwrap();

    let set =
        |(node, value): (NodeId, ValueData), phase, revision| Intent { node, instance: epoch.clone(), phase, act: Act::SetAt { revision, value } };
    let accept = |node| Intent { node, instance: epoch.clone(), phase: Phase::Commit, act: Act::Activate };
    let stale = |result: Result<Outcome, Rejection>| assert!(matches!(result, Err(Rejection::Stale(_))));
    let pick = set(expected[0].clone(), Phase::Commit, revision);
    let sibling_cancel = set(expected[1].clone(), Phase::Cancel, revision);
    let picker_cancel = set(expected[0].clone(), Phase::Cancel, revision);
    let reduce_exact = |draft: &mut Vec<_>, writes: &[_], _: &surface::Location| reduce(draft, writes);
    exact.handle_surface(host, pick.clone(), &op_id, initial.clone(), reduce_exact).unwrap();
    stale(exact.handle_surface(host, sibling_cancel, &op_id, initial.clone(), reduce_exact));
    assert_eq!(exact.staged_surface(), Some((&op_id, surface::Location { support: 1, ..initial.clone() })));
    exact.handle_surface(host, picker_cancel.clone(), &op_id, initial.clone(), reduce_exact).unwrap();
    assert!(exact.staged_surface().is_none());
    stale(exact.handle_surface(host, pick, &op_id, initial.clone(), reduce_exact));

    let retry = exact.attempt_revision();
    exact.handle_surface(host, set(expected[1].clone(), Phase::Commit, retry), &op_id, initial.clone(), reduce_exact).unwrap();
    stale(exact.handle_surface(host, picker_cancel, &op_id, initial.clone(), reduce_exact));
    let [_, cancel] = binding.actions(retry).unwrap();
    exact.handle_surface(host, accept(cancel.clone()), &op_id, initial.clone(), reduce_exact).unwrap();
    assert!(exact.staged_surface().is_none());

    let retry = exact.attempt_revision();
    for field in expected.iter().take(2).cloned() {
        exact.handle_surface(host, set(field, Phase::Commit, retry), &op_id, initial.clone(), reduce_exact).unwrap();
        assert!(exact.draft().is_empty());
    }
    stale(exact.handle_surface(host, accept(cancel), &op_id, initial.clone(), reduce_exact));
    let [submit, _] = binding.actions(retry).unwrap();
    exact.handle_surface(host, accept(submit), &op_id, initial, reduce_exact).unwrap();
    assert_eq!(exact.draft(), spatial.draft());
    assert_eq!(exact.draft(), &expected);
}
