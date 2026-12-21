use super::intent::*;
use super::*;
use crate::test_support::{context, key, pointer, raw_frame, text_shapes};
use serde_json::{Value, json};

fn description(kind: Value) -> Described {
    serde_json::from_value(json!({
        "module":"test", "instance":{"module":"test","instance":17}, "role":"inspector",
        "root":{"id":"test","kind":kind}
    }))
    .unwrap()
}

fn action() -> Value {
    json!({"action":{"label":{"user":"Apply this change"},"action":{"command":{"id":"model.apply"}},"availability":"enabled","pressed":false}})
}

fn number(policy: &str) -> Value {
    json!({"value":{"label":{"user":"Depth"},"ty":{"number":{"min":0,"max":100}},
        "value":{"number":1},"revision":0,"availability":"enabled","commit":policy}})
}

struct Test {
    ctx: egui::Context,
    state: PresentationState,
    queue: IntentQueue,
    d: Described,
}

impl Test {
    fn new(kind: Value) -> Self {
        let ctx = context();
        ctx.enable_accesskit();
        Self { ctx, state: Default::default(), queue: Default::default(), d: description(kind) }
    }
    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.frame_at_width(720.0, events)
    }
    fn frame_at_width(&mut self, width: f32, events: Vec<egui::Event>) -> egui::FullOutput {
        let input = egui::RawInput {
            events,
            focused: true,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 1200.0))),
            ..Default::default()
        };
        let sink = self.queue.sink(HostInstance::default());
        raw_frame(&self.ctx, input, |ui| present(ui, &self.d, &mut self.state, &sink))
    }
    fn intents(&mut self) -> Vec<Intent> {
        self.queue.drain().into_iter().map(|s| s.intent).collect()
    }
    fn focus(&mut self) {
        self.state
            .apply_effects(&self.ctx, &[(self.d.instance.clone(), Effect::FocusRequest { node: self.d.root.id.clone(), reason: FocusReason::Auto })]);
        self.frame(vec![]);
        self.frame(vec![]);
    }
    fn draft(&self) -> &str {
        &self.state.modules[&self.d.module].edits[&self.d.root.id].buffer
    }
    fn replace_text(&mut self, text: &str) {
        let mut events = key(egui::Key::A);
        if let egui::Event::Key { modifiers, .. } = &mut events[0] {
            modifiers.command = true;
            modifiers.ctrl = true;
        }
        events.push(egui::Event::Text(text.into()));
        self.frame(events);
    }
    fn text(&mut self, text: &str) {
        self.frame(vec![egui::Event::Text(text.into())]);
    }
}

#[test]
fn action_set_row_rects_follow_button_order_and_spacing() {
    let gap = solidcraft_theme::Tokens::get().space_4;
    for purpose in ["plain", "exit"] {
        for overflow in [false, true] {
            let mut children = vec![json!({"id":"test/cancel","kind":action()}), json!({"id":"test/apply","kind":action()})];
            if overflow {
                children.push(json!({"id":"test/extra","kind":action(),"hints":{"priority":"overflow"}}));
            }
            let mut test = Test::new(json!({"action_set":{"purpose":purpose,"children":children}}));
            for width in [720.0, 320.0, 144.0] {
                test.frame_at_width(width, vec![]);
                let rect = |handle| solidcraft_ui_registry::rect_of(handle).unwrap();
                let mut buttons = vec![rect("intent:test/cancel"), rect("intent:test/apply")];
                if overflow {
                    buttons.push(rect("intent:test"));
                }
                for (i, button) in buttons.iter().enumerate() {
                    assert!(button.is_positive() && button.left() >= 0.0 && button.right() <= width, "{purpose} at {width}: {buttons:?}");
                    assert!(buttons[i + 1..].iter().all(|other| !button.intersects(*other)), "{purpose} at {width}: {buttons:?}");
                }
                for pair in buttons.windows(2) {
                    if pair[0].y_range().intersects(pair[1].y_range()) {
                        assert!((pair[1].left() - pair[0].right() - gap).abs() <= 1.0, "{purpose} at {width}: {buttons:?}");
                    } else {
                        assert!(pair[0].bottom() < pair[1].top(), "{purpose} at {width}: {buttons:?}");
                    }
                }
                if purpose == "exit" {
                    assert!((buttons.last().unwrap().right() - width).abs() <= 1.0, "{buttons:?}");
                }
            }
        }
    }
}

#[test]
fn sections_keep_their_left_edge_after_exit_actions_and_modal_contents_are_inset() {
    let section = |id, title, children| json!({"id":id,"kind":{"group":{"purpose":"section","label":{"user":title},"children":children}}});
    let exit = json!({"id":"test/exit","kind":{"action_set":{"purpose":"exit","children":[
        {"id":"test/a","kind":action()},{"id":"test/b","kind":action()}]}}});
    let modal = json!({"id":"test/modal","kind":{"modal":{"title":{"user":"Preview"},"children":[{"id":"test/body","kind":{"text":{"role":"body","text":{"user":"Bracket A"}}}}]}}});
    let mut test = Test::new(json!({"group":{"purpose":"section","children":[
        section("test/first", "Actions", vec![exit]), {"id":"test/divider","kind":"separator"},
        section("test/second", "Fields", vec![modal])]}}));
    test.frame(vec![]);
    let heading = |name| solidcraft_ui_registry::rect_of(&format!("dialog:heading:{name}")).unwrap();
    assert_eq!(heading("Actions").left(), heading("Fields").left());
    let measured = &test.state.modules[&test.d.module].measured;
    let frame = measured[&NodeId::new("test/modal").unwrap()];
    let body = measured[&NodeId::new("test/body").unwrap()];
    let title = heading("Preview");
    let content = frame.shrink(solidcraft_theme::Tokens::get().space_12);
    assert!(content.contains_rect(title) && content.contains_rect(body), "{frame:?}, {title:?}, {body:?}");
    test.frame(vec![]);
    let behind = solidcraft_ui_registry::rect_of("intent:test/a").unwrap().center();
    test.frame(pointer(behind, true));
    test.frame(pointer(behind, false));
    assert!(!test.intents().iter().any(|i| i.act == Act::Activate));
}

#[test]
fn status_line_only_activates_enabled_actions() {
    let mut disabled = action();
    disabled["action"]["availability"] = json!({"disabled":{"user":"Unavailable"}});
    let mut test = Test::new(json!({"group":{"purpose":"section","children":[
        {"id":"test/enabled","kind":action()}, {"id":"test/disabled","kind":disabled}
    ]}}));
    let sink = test.queue.sink(HostInstance::default());
    let frame = |events| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
        raw_frame(&test.ctx, egui::RawInput { events, screen_rect: Some(screen), ..Default::default() }, |ui| {
            roles::status_line::show(ui, &test.d, &sink, &|_, _| None);
        });
    };
    frame(vec![]);
    for id in ["test/disabled", "test/enabled"] {
        let center = solidcraft_ui_registry::rect_of(id).unwrap().center();
        frame(pointer(center, true));
        frame(pointer(center, false));
    }
    let intents = test.queue.drain();
    assert_eq!(intents.len(), 1);
    assert_eq!(intents[0].intent.node.as_str(), "test/enabled");
    assert_eq!(intents[0].intent.act, Act::Activate);
}

#[test]
fn desktop_status_hidden_actions_have_no_text_accessibility_or_reserved_space() {
    let mut disabled = action();
    disabled["action"]["label"] = json!({"user":"Disabled status"});
    disabled["action"]["availability"] = json!({"disabled":{"user":"Locked"}});
    let mut hidden = action();
    hidden["action"]["label"] = json!({"user":"Hidden status"});
    hidden["action"]["availability"] = json!("hidden");
    let mut test = Test::new(json!({"group":{"purpose":"toolbar","children":[
        {"id":"test/enabled","kind":action()}, {"id":"test/hidden","kind":hidden}, {"id":"test/disabled","kind":disabled}
    ]}}));
    let draw = |test: &Test| {
        solidcraft_ui_registry::clear_handles();
        let sink = test.queue.sink(HostInstance::default());
        raw_frame(&test.ctx, Default::default(), |ui| {
            roles::status_line::show(ui, &test.d, &sink, &|_, _| None);
        })
    };
    draw(&test);
    let output = draw(&test);
    assert!(!text_shapes(&output).any(|s| s.galley.text() == "Hidden status"));
    assert!(text_shapes(&output).any(|s| s.galley.text() == "Disabled status"));
    let nodes = &output.platform_output.accesskit_update.as_ref().unwrap().nodes;
    assert!(!nodes.iter().any(|(_, n)| n.label() == Some("Hidden status")));
    assert!(nodes.iter().any(|(_, n)| n.label() == Some("Disabled status") && n.is_disabled()));
    assert!(solidcraft_ui_registry::rect_of("test/hidden").is_none());
    let before = ["test/enabled", "test/disabled"].map(|id| solidcraft_ui_registry::rect_of(id).unwrap());
    let NodeKind::Group { children, .. } = &mut test.d.root.kind else { panic!("status group") };
    children.retain(|node| node.id.as_str() != "test/hidden");
    draw(&test);
    let after = ["test/enabled", "test/disabled"].map(|id| solidcraft_ui_registry::rect_of(id).unwrap());
    assert_eq!(after, before, "a hidden action must reserve no space");
    assert!(test.intents().is_empty());
}

fn touch_status_action(id: &str, label: &str) -> Value {
    json!({"id":id,"kind":{"action":{"label":{"user":label},"action":{"ui":{"open_menu":{"target":id}}},
        "availability":"enabled","pressed":false,"help":{"user":"Choose the document units"}}}})
}

fn touch_status_readout(id: &str, value: &str) -> Value {
    json!({"id":id,"kind":{"status_item":{"label":{"user":"Current state"},"value":{"user":value},"severity":"info"}}})
}

fn touch_status_test(children: Vec<Value>) -> Test {
    let mut test = Test::new(json!({"group":{"purpose":"toolbar","children":[]}}));
    test.d = serde_json::from_value(json!({
        "module":"status", "instance":{"module":"status","instance":37}, "role":"status_line",
        "root":{"id":"status","kind":{"group":{"purpose":"toolbar","children":children}}}
    }))
    .unwrap();
    test
}

impl Test {
    fn touch_status_frame(&mut self, screen: egui::Rect, events: Vec<egui::Event>) -> egui::FullOutput {
        solidcraft_ui_registry::clear_handles();
        let input = egui::RawInput {
            events,
            focused: true,
            time: Some(self.ctx.cumulative_frame_nr() as f64 / 60.0),
            screen_rect: Some(screen),
            ..Default::default()
        };
        let sink = self.queue.sink(HostInstance(3));
        raw_frame(&self.ctx, input, |ui| {
            roles::touch_status_line::show(ui, &self.d, &sink, &|id, shown| (id == "status/units").then(|| format!("Units: {shown}")));
        })
    }
}

fn status_finger(pos: egui::Pos2, phase: egui::TouchPhase) -> Vec<egui::Event> {
    let mut events = match phase {
        egui::TouchPhase::Start => pointer(pos, true),
        egui::TouchPhase::End => pointer(pos, false),
        _ => vec![egui::Event::PointerMoved(pos)],
    };
    events.push(egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos, force: None });
    if phase == egui::TouchPhase::End {
        events.push(egui::Event::PointerGone);
    }
    events
}

#[test]
fn touch_status_finger_lift_posts_one_commit_with_the_described_identity() {
    let mut test = touch_status_test(vec![touch_status_action("status/units", "mm"), touch_status_action("status/navigation", "Touch")]);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 480.0));
    test.touch_status_frame(screen, vec![]);
    test.touch_status_frame(screen, vec![]);
    for (node, alias) in [("status/units", "status:units"), ("status/navigation", "status:navigation")] {
        let button = solidcraft_ui_registry::rect_of(alias).unwrap();
        assert_eq!(Some(button), solidcraft_ui_registry::rect_of(&format!("intent:{node}")));
        test.touch_status_frame(screen, status_finger(button.center(), egui::TouchPhase::Start));
        assert!(test.intents().is_empty(), "a contact landing must not activate {node}");
        test.touch_status_frame(screen, status_finger(button.center(), egui::TouchPhase::End));
        assert_eq!(
            test.intents(),
            vec![Intent { node: NodeId::new(node).unwrap(), instance: test.d.instance.clone(), act: Act::Activate, phase: Phase::Commit }]
        );
        test.touch_status_frame(screen, vec![]);
        test.touch_status_frame(screen, vec![]);
        assert!(test.intents().is_empty(), "PointerGone and subsequent paint must not repeat {node}");
    }
}

#[test]
fn touch_status_disabled_and_hidden_actions_never_activate() {
    let mut disabled = touch_status_action("status/navigation", "Navigation");
    disabled["kind"]["action"]["availability"] = json!({"disabled":{"user":"Navigation is locked"}});
    let mut hidden = touch_status_action("status/hidden", "Hidden action");
    hidden["kind"]["action"]["availability"] = json!("hidden");
    let mut test = touch_status_test(vec![touch_status_action("status/units", "mm"), disabled, hidden]);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 360.0));
    test.touch_status_frame(screen, vec![]);
    let output = test.touch_status_frame(screen, vec![]);
    assert!(solidcraft_ui_registry::rect_of("intent:status/hidden").is_none());
    assert!(!text_shapes(&output).any(|s| s.galley.text() == "Hidden action"));
    let tree = output.platform_output.accesskit_update.as_ref().unwrap();
    assert!(!tree.nodes.iter().any(|(_, n)| n.label() == Some("Hidden action")));
    let (_, node) = tree.nodes.iter().find(|(_, n)| n.label() == Some("Navigation")).unwrap();
    assert!(node.is_disabled());
    assert_eq!(node.description(), Some("Navigation is locked"));
    let at = solidcraft_ui_registry::rect_of("status:navigation").unwrap().center();
    test.touch_status_frame(screen, status_finger(at, egui::TouchPhase::Start));
    test.touch_status_frame(screen, status_finger(at, egui::TouchPhase::End));
    assert!(test.intents().is_empty());

    let NodeKind::Group { children, .. } = &mut test.d.root.kind else { panic!("status group") };
    let NodeKind::Action(action) = &mut children[0].kind else { panic!("units action") };
    action.availability = Availability::Hidden;
    let formerly_visible = solidcraft_ui_registry::rect_of("status:units").unwrap().center();
    test.touch_status_frame(screen, vec![]);
    assert!(solidcraft_ui_registry::rect_of("status:units").is_none(), "hidden aliases must not retain stale hit geometry");
    test.touch_status_frame(screen, status_finger(formerly_visible, egui::TouchPhase::Start));
    test.touch_status_frame(screen, status_finger(formerly_visible, egui::TouchPhase::End));
    assert!(test.intents().is_empty());
}

#[test]
fn touch_status_targets_stay_large_and_inside_resized_content_bounds() {
    let mut test = touch_status_test(vec![
        touch_status_action("status/units", "Millimeter"),
        touch_status_action("status/navigation", "Touch-Navigation"),
        touch_status_readout("status/sketch", "Nicht vollständig bestimmt (vier Freiheitsgrade)"),
        touch_status_readout("status/feature", "Bearbeitung: Befestigungslasche mit Langloch und Verstärkung"),
    ]);
    for width in [1024.0, 320.0, 768.0, 480.0, 1024.0] {
        // A nonzero origin and a keyboard-reduced height must not move controls outside the content.
        let screen = egui::Rect::from_min_size(egui::pos2(13.0, 24.0), egui::vec2(width, 301.0));
        test.touch_status_frame(screen, vec![]);
        test.touch_status_frame(screen, vec![]);
        let bar = solidcraft_ui_registry::rect_of("status:bar").unwrap();
        assert!(screen.contains_rect(bar), "{width}: {bar:?} outside {screen:?}");
        assert_eq!((bar.left(), bar.right(), bar.bottom()), (screen.left(), screen.right(), screen.bottom()));
        assert_eq!(bar.height(), roles::touch_status_line::height());
        let buttons = ["status:units", "status:navigation"].map(|id| solidcraft_ui_registry::rect_of(id).unwrap());
        for button in buttons {
            assert!(button.width() >= 48.0 && button.height() >= 48.0, "{width}: touch target {button:?}");
            assert!(bar.contains_rect(button), "{width}: {button:?} outside {bar:?}");
        }
        assert!(!buttons[0].intersects(buttons[1]), "{width}: targets overlap: {buttons:?}");
    }
    assert!(test.intents().is_empty(), "resizing never activates status actions");
}

#[test]
fn touch_status_accessibility_keeps_node_identity_help_and_checked_state() {
    let mut units = touch_status_action("status/units", "mm");
    units["kind"]["action"]["checked"] = json!(true);
    let mut test = touch_status_test(vec![units]);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 360.0));
    let mut identity = None;
    for (label, checked) in [("mm", true), ("Millimeter", false)] {
        let NodeKind::Group { children, .. } = &mut test.d.root.kind else { panic!("status group") };
        let NodeKind::Action(action) = &mut children[0].kind else { panic!("units action") };
        action.label = Text::User(label.into());
        action.checked = Some(checked);
        let output = test.touch_status_frame(screen, vec![]);
        let tree = output.platform_output.accesskit_update.as_ref().unwrap();
        let spoken = format!("Units: {label}");
        let (id, node) = tree.nodes.iter().find(|(_, n)| n.label() == Some(spoken.as_str())).unwrap();
        assert_eq!(node.role(), egui::accesskit::Role::Button);
        assert!(!node.is_disabled());
        assert_eq!(node.description(), Some("Choose the document units"), "help remains available without pointer hover");
        assert_eq!(node.toggled(), Some(if checked { egui::accesskit::Toggled::True } else { egui::accesskit::Toggled::False }));
        if let Some(first) = identity {
            assert_eq!(*id, first, "a label/state change must not replace the accessible node");
        }
        identity = Some(*id);
        let at = solidcraft_ui_registry::rect_of("intent:status/units").unwrap().center();
        test.touch_status_frame(screen, status_finger(at, egui::TouchPhase::Start));
        test.touch_status_frame(screen, status_finger(at, egui::TouchPhase::End));
        let intents = test.intents();
        assert_eq!(intents.len(), 1);
        assert_eq!(intents[0].node.as_str(), "status/units");
        assert_eq!(intents[0].instance, test.d.instance);
    }
}

#[test]
fn touch_status_tab_reveals_an_offscreen_action_and_enter_commits_it_once() {
    let mut test = touch_status_test(vec![
        touch_status_action("status/units", "Millimeter"),
        touch_status_readout("status/sketch", "Nicht vollständig bestimmt: Befestigungslasche mit Langloch und Verstärkung"),
        touch_status_action("status/navigation", "Touch-Navigation"),
    ]);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 480.0));
    test.touch_status_frame(screen, vec![]);
    test.touch_status_frame(screen, vec![]);
    assert!(solidcraft_ui_registry::rect_of("status:navigation").is_none(), "the second action must begin offscreen");
    let release = |key| vec![egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Default::default() }];
    for node in ["status/units", "status/navigation"] {
        let id = widget_id(&test.d.instance, &NodeId::new(node).unwrap());
        test.touch_status_frame(screen, key(egui::Key::Tab));
        test.touch_status_frame(screen, release(egui::Key::Tab));
        assert!(test.ctx.memory(|m| m.has_focus(id)), "Tab must focus {node} even when initially clipped");
        let mut revealed = false;
        // Advance the actual scroll animation with frame time, never a wall-clock sleep.
        for _ in 0..30 {
            let output = test.touch_status_frame(screen, vec![]);
            let response = test.ctx.read_response(id).unwrap();
            let published = solidcraft_ui_registry::rect_of(&format!("intent:{node}"));
            revealed = published == Some(response.rect)
                && output.shapes.iter().any(|shape| {
                    matches!(&shape.shape, egui::Shape::Rect(r)
                        if r.rect == response.rect && r.stroke.width > 0.0 && shape.clip_rect.contains_rect(r.rect))
                });
            if revealed {
                assert!(response.rect.width() >= 48.0 && response.rect.height() >= 48.0);
                break;
            }
        }
        assert!(revealed, "{node}: the entire target and its keyboard focus ring must scroll into the clip");
        assert!(test.intents().is_empty(), "Tab and automatic scrolling must not activate {node}");
    }
    test.touch_status_frame(screen, key(egui::Key::Enter));
    test.touch_status_frame(screen, release(egui::Key::Enter));
    test.touch_status_frame(screen, vec![]);
    test.touch_status_frame(screen, vec![]);
    assert_eq!(
        test.intents(),
        vec![Intent { node: NodeId::new("status/navigation").unwrap(), instance: test.d.instance.clone(), act: Act::Activate, phase: Phase::Commit }]
    );
}

#[test]
fn touch_status_horizontal_finger_drag_reveals_full_readouts_without_activation() {
    let readout = "Bearbeitung: Befestigungslasche mit Langloch, Verstärkung und vollständig beschriebenem Abschluss";
    let mut test = touch_status_test(vec![
        touch_status_action("status/units", "Millimeter"),
        touch_status_action("status/navigation", "Touch-Navigation"),
        touch_status_readout("status/sketch", "Nicht vollständig bestimmt (vier Freiheitsgrade)"),
        touch_status_readout("status/feature", readout),
    ]);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 480.0));
    test.touch_status_frame(screen, vec![]);
    test.touch_status_frame(screen, vec![]);
    assert!(solidcraft_ui_registry::rect_of("status:editing").is_none(), "the long readout must actually begin outside the viewport");
    let bar = solidcraft_ui_registry::rect_of("status:bar").unwrap();
    let start = solidcraft_ui_registry::rect_of("status:navigation").unwrap().center();
    let y = start.y;
    let mut reached_end = false;
    for swipe in 0..12 {
        let from = if swipe == 0 { start } else { egui::pos2(bar.right() - 24.0, y) };
        let to = egui::pos2(bar.left() + 24.0, y);
        test.touch_status_frame(screen, status_finger(from, egui::TouchPhase::Start));
        let mut output = test.touch_status_frame(screen, status_finger(from.lerp(to, 1.0 / 6.0), egui::TouchPhase::Move));
        for step in 2..=6 {
            let at = from.lerp(to, step as f32 / 6.0);
            output = test.touch_status_frame(screen, status_finger(at, egui::TouchPhase::Move));
        }
        test.touch_status_frame(screen, status_finger(to, egui::TouchPhase::End));
        assert!(test.intents().is_empty(), "swiping from an action must scroll, never activate it");
        reached_end = output.shapes.iter().any(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == readout => {
                assert!(!text.galley.elided, "the complete readout must survive overflow");
                let painted = text.visual_bounding_rect();
                shape.clip_rect.contains(egui::pos2(painted.right() - 1.0, painted.center().y))
            }
            _ => false,
        });
        if reached_end {
            break;
        }
    }
    assert!(reached_end, "horizontal finger dragging must expose the end of the full readout");
    let visible = solidcraft_ui_registry::rect_of("status:editing").unwrap();
    assert_eq!(Some(visible), solidcraft_ui_registry::rect_of("intent:status/feature"));
    assert!(bar.contains_rect(visible));
}

#[test]
fn action_click_and_accessible_name() {
    let mut test = Test::new(action());
    test.frame(vec![]);
    let output = test.frame(vec![]);
    let tree = output.platform_output.accesskit_update.unwrap();
    assert!(tree.nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some("Apply this change")));
    let center = solidcraft_ui_registry::rect_of("intent:test").unwrap().center();
    test.frame(pointer(center, true));
    test.frame(pointer(center, false));
    let activated: Vec<_> = test.intents().into_iter().filter(|i| i.act == Act::Activate).collect();
    assert_eq!(activated, vec![Intent { node: test.d.root.id.clone(), instance: test.d.instance.clone(), act: Act::Activate, phase: Phase::Commit }]);
}

#[test]
fn translated_and_user_labels_share_one_stable_action_identity() {
    let mut test = Test::new(action());
    if let NodeKind::Action(a) = &mut test.d.root.kind {
        a.label = Text::Msg { id: MessageId("ui.cancel".into()), args: Default::default() };
    }
    let name = |output: &egui::FullOutput, title: &str| {
        output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some(title))
            .unwrap()
            .0
    };
    let english = name(&test.frame(vec![]), "Cancel");
    let _locale = solidcraft_ui_text::scope("de");
    assert_eq!(name(&test.frame(vec![]), "Abbrechen"), english);
    if let NodeKind::Action(a) = &mut test.d.root.kind {
        a.label = Text::User("Cancel".into());
    }
    assert_eq!(name(&test.frame(vec![]), "Cancel"), english);
}

fn open_menu(test: &mut Test, trigger: &str) {
    test.frame(vec![]);
    let pos = solidcraft_ui_registry::rect_of(trigger).unwrap().center();
    test.frame(pointer(pos, true));
    test.frame(pointer(pos, false));
    for _ in 0..3 {
        test.frame(vec![]);
    }
}

#[test]
fn disabling_a_collection_row_closes_its_badge_menu() {
    let mut test = Test::new(json!({"collection":{"shape":"list","columns":[],"selection_actions":[],"total_rows":1,
        "window":{"start":0,"rows":[{"id":"test/row","depth":0,"label":{"user":"Row"},"selected":false,"availability":"enabled",
            "cells":[],"badges":[{"id":"test/row/menu","kind":{"menu":{"label":{"user":"Options"},"children":[{"id":"test/row/menu/apply","kind":action()}]}}}]}]}}}));
    open_menu(&mut test, "intent:test/row/menu");
    let apply = NodeId::new("test/row/menu/apply").unwrap();
    let pos = test.ctx.read_response(test.state.modules[&test.d.module].widgets[&apply]).unwrap().rect.center();
    test.frame(pointer(pos, true));
    let NodeKind::Collection(list) = &mut test.d.root.kind else { panic!("collection fixture") };
    list.window.rows[0].availability = Availability::Disabled(Text::User("Locked".into()));
    test.frame(pointer(pos, false));
    let state = &test.state.modules[&test.d.module];
    assert!(state.open_menus.is_empty());
    assert!(!state.widgets.contains_key(&apply));
    assert!(!test.intents().iter().any(|i| i.act == Act::Activate));
}

#[test]
fn a_gallery_command_inside_two_submenus_can_be_activated() {
    let menu =
        json!({"id":"test/family/menu","kind":{"menu":{"label":{"user":"Tools"},"children":[{"id":"test/family/menu/apply","kind":action()}]}}});
    let family = json!({"id":"test/family","kind":{"group":{"purpose":"section","label":{"user":"Family"},"children":[menu]}}});
    let mut test = Test::new(json!({"action_set":{"purpose":"gallery","children":[family]}}));
    open_menu(&mut test, "intent:test");
    for _ in 0..2 {
        test.frame(key(egui::Key::ArrowRight));
        test.frame(vec![]);
        test.frame(vec![]);
    }
    test.frame(key(egui::Key::Enter));
    assert!(test.intents().iter().any(|i| i.node.as_str() == "test/family/menu/apply" && i.act == Act::Activate));
}

#[test]
fn gallery_boolean_is_a_visible_checkbox_and_posts_its_value() {
    let checkbox = json!({"value":{"label":{"user":"Show preview"},"ty":"bool","value":{"bool":false},
        "revision":0,"availability":"enabled","commit":"on_submit"}});
    let mut test = Test::new(json!({"action_set":{"purpose":"gallery","children":[{"id":"test/preview","kind":checkbox}]}}));
    open_menu(&mut test, "intent:test");
    let output = test.frame(vec![]);
    assert!(text_shapes(&output).any(|s| s.galley.text() == "Show preview"), "a boolean gallery must not become a blank icon tile");
    assert!(output.platform_output.accesskit_update.as_ref().unwrap().nodes.iter().any(|(_, n)| {
        n.role() == egui::accesskit::Role::CheckBox && n.label() == Some("Show preview") && n.toggled() == Some(egui::accesskit::Toggled::False)
    }));
    let id = NodeId::new("test/preview").unwrap();
    let widget = test.state.modules[&test.d.module].widgets[&id];
    let at = test.ctx.read_response(widget).unwrap().rect.center();
    test.intents();
    test.frame(pointer(at, true));
    test.frame(pointer(at, false));
    let sets: Vec<_> = test.intents().into_iter().filter(|i| matches!(i.act, Act::Set(_))).collect();
    assert_eq!(sets, vec![Intent { node: id, instance: test.d.instance.clone(), act: Act::Set(ValueData::Bool(true)), phase: Phase::Commit }]);
}

#[test]
fn gallery_readout_keeps_its_label_and_value_visible_without_hover() {
    let mut test = Test::new(json!({"action_set":{"purpose":"gallery","children":[
        {"id":"test/volume","kind":{"readout":{"label":{"user":"Predicted volume"},"value":{"user":"123.50 mm³"}}}}
    ]}}));
    open_menu(&mut test, "intent:test");
    let output = test.frame(vec![egui::Event::PointerGone]);
    let text_bounds: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((t.galley.text(), t.visual_bounding_rect(), s.clip_rect, t.galley.elided)),
            _ => None,
        })
        .collect();
    for wanted in ["Predicted volume", "123.50 mm³"] {
        assert!(
            output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
            if t.galley.text() == wanted && !t.galley.elided && s.clip_rect.contains_rect(t.visual_bounding_rect()))),
            "{wanted} must be painted in full, not hidden in a tile tooltip: {text_bounds:?}"
        );
    }
    assert!(test.intents().is_empty(), "a readout has no action");
}

#[test]
fn gallery_readout_and_its_flyout_fit_narrow_windows_without_clipping_the_value() {
    for width in [240.0, 320.0] {
        for nested in [false, true] {
            let readout = json!({"id":"test/volume","kind":{"readout":{
                "label":{"user":"Predicted volume"},"value":{"user":"123.50 mm³"}}}});
            let entry = if nested { json!({"id":"test/details","kind":{"menu":{"label":{"user":"Details"},"children":[readout]}}}) } else { readout };
            let mut test = Test::new(json!({"action_set":{"purpose":"gallery","children":[entry]}}));
            test.frame_at_width(width, vec![]);
            let at = solidcraft_ui_registry::rect_of("intent:test").unwrap().center();
            test.frame_at_width(width, pointer(at, true));
            test.frame_at_width(width, pointer(at, false));
            for _ in 0..3 {
                test.frame_at_width(width, vec![]);
            }
            if nested {
                let at = solidcraft_ui_registry::rect_of("intent:test/details").unwrap().center();
                test.frame_at_width(width, pointer(at, true));
                test.frame_at_width(width, pointer(at, false));
                for _ in 0..3 {
                    test.frame_at_width(width, vec![]);
                }
            }
            let output = test.frame_at_width(width, vec![egui::Event::PointerGone]);
            let screen = test.ctx.content_rect();
            let popup = widget_id(&test.d.instance, &test.d.root.id).with("menu");
            for depth in 0..=usize::from(nested) {
                let rect = crate::Menu::level_rect(&test.ctx, popup, depth).unwrap();
                assert!(screen.contains_rect(rect), "{width}, nested={nested}, depth={depth}: {rect:?} outside {screen:?}");
            }
            let row = test.state.modules[&test.d.module].measured[&NodeId::new("test/volume").unwrap()];
            assert!(screen.contains_rect(row), "{width}, nested={nested}: {row:?}");
            assert!(
                output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
                    if t.galley.text() == "123.50 mm³" && !t.galley.elided
                    && s.clip_rect.contains_rect(t.visual_bounding_rect()) && screen.contains_rect(t.visual_bounding_rect()))),
                "{width}, nested={nested}: the value must remain fully visible in the narrow popup"
            );
            assert!(test.intents().is_empty(), "opening the readout's menu must not activate it");
        }
    }
}

#[test]
fn described_tree_arrow_keys_expand_and_collapse_only_the_focused_branch() {
    let mut test = Test::new(json!({"collection":{"shape":"tree","columns":[],"selection_actions":[],"total_rows":2,
    "window":{"start":0,"rows":[
        {"id":"test/body","depth":0,"label":{"user":"Body"},"expanded":false,"selected":false,"availability":"enabled","cells":[],"badges":[]},
        {"id":"test/leaf","depth":0,"label":{"user":"Leaf"},"selected":false,"availability":"enabled","cells":[],"badges":[]}
    ]}}}));
    let tap_key = |key| {
        vec![
            egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() },
            egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Default::default() },
        ]
    };
    test.frame(vec![]);
    test.frame(vec![]);
    test.frame(tap_key(egui::Key::Tab));
    test.frame(vec![]);
    let body = NodeId::new("test/body").unwrap();
    assert!(test.ctx.memory(|m| m.has_focus(widget_id(&test.d.instance, &body))));
    test.intents();
    for (key, expanded) in [(egui::Key::ArrowRight, true), (egui::Key::ArrowLeft, false)] {
        test.frame(tap_key(key));
        assert_eq!(
            test.intents(),
            vec![Intent { node: body.clone(), instance: test.d.instance.clone(), act: Act::Expand(expanded), phase: Phase::Commit }]
        );
        let NodeKind::Collection(list) = &mut test.d.root.kind else { panic!("tree") };
        list.window.rows[0].expanded = Some(expanded);
        test.frame(vec![]);
        test.frame(tap_key(key));
        assert!(test.intents().is_empty(), "the branch is already in the requested state");
    }
    test.frame(tap_key(egui::Key::Tab));
    test.frame(vec![]);
    assert!(test.ctx.memory(|m| m.has_focus(widget_id(&test.d.instance, &NodeId::new("test/leaf").unwrap()))));
    test.intents();
    test.frame(tap_key(egui::Key::ArrowRight));
    test.frame(tap_key(egui::Key::ArrowLeft));
    assert!(test.intents().is_empty(), "a leaf has no expansion state");
}

#[test]
fn modal_color_hex_editor_keeps_focus_and_commits_typed_color() {
    let color = json!({"value":{"label":{"user":"Color"},"ty":"color","value":{"color":[128,128,128,255]},
        "revision":0,"availability":"enabled","commit":"on_submit"}});
    let mut test = Test::new(json!({"modal":{"title":{"user":"Appearance"},"children":[
        {"id":"test/first","kind":action()},{"id":"test/color","kind":color}
    ]}}));
    test.frame(vec![]);
    test.frame(vec![]);
    let at = solidcraft_ui_registry::rect_of("intent:test/color").unwrap().center();
    test.frame(pointer(at, true));
    test.frame(pointer(at, false));
    test.frame(vec![]);
    let format = solidcraft_ui_registry::handle_at("color:format:Hex").unwrap();
    test.frame(pointer(format, true));
    test.frame(pointer(format, false));
    test.frame(vec![]);
    let hex = solidcraft_ui_registry::rect_of("color:hex").unwrap();
    test.frame(pointer(hex.center(), true));
    test.frame(pointer(hex.center(), false));
    test.frame(vec![]);
    let focused = test.ctx.memory(|m| m.focused()).expect("the hex editor has keyboard focus");
    assert_eq!(test.ctx.read_response(focused).unwrap().rect, hex, "the modal must not steal focus from its color popup");
    test.intents();
    test.replace_text("#12345680");
    assert_eq!(test.ctx.memory(|m| m.focused()), Some(focused));
    let sets: Vec<_> = test.intents().into_iter().filter(|i| matches!(i.act, Act::Set(_))).collect();
    assert_eq!(
        sets,
        vec![Intent {
            node: NodeId::new("test/color").unwrap(),
            instance: test.d.instance.clone(),
            act: Act::Set(ValueData::Color([18, 52, 86, 128])),
            phase: Phase::Commit,
        }]
    );
}

fn count_test(value: i64) -> Test {
    let mut kind = number("on_submit");
    kind["value"]["ty"] = json!({"integer":{"min":0,"max":5}});
    kind["value"]["value"] = json!({"integer":value});
    Test::new(kind)
}

#[test]
fn accessible_count_arrows_commit_the_requested_step_without_pointer_input() {
    for (label, expected) in [("Depth +1", 4), ("Depth −1", 2)] {
        let mut test = count_test(3);
        test.frame(vec![]);
        let output = test.frame(vec![]);
        let (target, _) = output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some(label))
            .unwrap();
        assert!(test.ctx.memory(|m| m.focused()).is_none());
        test.frame(vec![egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_node: *target,
            target_tree: egui::accesskit::TreeId::ROOT,
            data: None,
        })]);
        let sets: Vec<_> = test.intents().into_iter().filter(|i| matches!(i.act, Act::Set(_))).collect();
        assert_eq!(
            sets,
            vec![Intent {
                node: test.d.root.id.clone(),
                instance: test.d.instance.clone(),
                act: Act::Set(ValueData::Integer(expected)),
                phase: Phase::Commit,
            }],
            "{label} is an explicit accessibility edit"
        );
    }
}

#[test]
fn count_pointer_steps_commit_but_idle_clamping_does_not_change_the_document() {
    let mut test = count_test(3);
    test.frame(vec![]);
    test.frame(vec![]);
    let up = solidcraft_ui_registry::handle_at("dialog:Depth up").unwrap();
    test.frame(pointer(up, true));
    test.frame(pointer(up, false));
    let sets: Vec<_> = test.intents().into_iter().filter(|i| matches!(i.act, Act::Set(_))).collect();
    assert_eq!(
        sets,
        vec![Intent { node: test.d.root.id.clone(), instance: test.d.instance.clone(), act: Act::Set(ValueData::Integer(4)), phase: Phase::Commit }]
    );
    let mut out_of_range = count_test(99);
    for _ in 0..3 {
        out_of_range.frame(vec![]);
    }
    assert!(!out_of_range.intents().iter().any(|i| matches!(i.act, Act::Set(_))), "painting a saved out-of-range value must not commit a clamp");
}

#[test]
fn replacing_a_focused_subject_isolates_its_draft_and_keyboard_input() {
    let mut test = Test::new(number("on_submit"));
    test.focus();
    test.replace_text("42");
    let editor = test.ctx.memory(|m| m.focused()).unwrap();
    assert_eq!(test.draft(), "42");
    test.frame(vec![]);
    assert_eq!(test.ctx.memory(|m| m.focused()), Some(editor));
    test.intents();
    test.d.instance.instance += 1;
    test.text("7");
    assert!(!test.state.modules[&test.d.module].widgets.values().any(|id| *id == editor));
    assert!(!test.state.modules[&test.d.module].edits.contains_key(&test.d.root.id));
    assert!(!test.intents().iter().any(|i| matches!(i.act, Act::Set(_) | Act::Focus)));
}

#[test]
fn disabled_fields_retain_focus_requests_only_for_the_requesting_instance() {
    for replace in [false, true] {
        let mut test = Test::new(number("on_submit"));
        let NodeKind::Value(v) = &mut test.d.root.kind else { panic!("value fixture") };
        v.availability = Availability::Disabled(Text::User("Locked".into()));
        test.focus();
        assert!(test.ctx.memory(|m| m.focused()).is_none());
        if replace {
            test.d.instance.instance += 1;
        }
        let NodeKind::Value(v) = &mut test.d.root.kind else { panic!("value fixture") };
        v.availability = Availability::Enabled;
        test.frame(vec![]);
        assert_eq!(test.ctx.memory(|m| m.has_focus(widget_id(&test.d.instance, &test.d.root.id))), !replace);
    }
}

#[test]
fn disabled_slider_release_cancels_only_a_live_preview() {
    for policy in ["on_submit", "on_release"] {
        let mut test = Test::new(number(policy));
        test.d.root.hints.continuous = Some(Continuous(true));
        test.frame(vec![]);
        let rect = solidcraft_ui_registry::rect_of("intent:test").unwrap();
        let to = egui::pos2(rect.right() - 10.0, rect.center().y);
        test.frame(pointer(rect.center(), true));
        test.frame(vec![egui::Event::PointerMoved(to)]);
        let preview = policy == "on_release";
        assert_eq!(test.intents().iter().any(|i| i.phase == Phase::Live), preview);
        assert!(test.state.modules[&test.d.module].drags.contains_key(&test.d.root.id));
        let NodeKind::Value(v) = &mut test.d.root.kind else { panic!("value fixture") };
        v.availability = Availability::Disabled(Text::User("Locked".into()));
        test.frame(vec![]);
        test.frame(pointer(to, false));
        assert!(test.state.modules[&test.d.module].drags.is_empty());
        let sets: Vec<_> = test.intents().into_iter().filter(|i| matches!(i.act, Act::Set(_))).map(|i| (i.act, i.phase)).collect();
        assert_eq!(sets, if preview { vec![(Act::Set(ValueData::Number(1.0)), Phase::Cancel)] } else { vec![] });
    }
}

#[test]
fn forward_tab_wraps_before_a_control_drawn_after_the_modal() {
    let mut test = Test::new(json!({"modal":{"title":{"user":"Options"},"children":[
        {"id":"test/first","kind":action()},{"id":"test/last","kind":action()}]}}));
    test.frame(vec![]);
    test.frame(vec![]);
    let widgets = &test.state.modules[&test.d.module].widgets;
    let first = widgets[&NodeId::new("test/first").unwrap()];
    let last = widgets[&NodeId::new("test/last").unwrap()];
    // On the opening pass egui has no modal layer from the preceding pass to block the background.
    raw_frame(&test.ctx, Default::default(), |_| {});
    test.ctx.memory_mut(|m| m.request_focus(last));
    let sink = test.queue.sink(HostInstance::default());
    raw_frame(&test.ctx, egui::RawInput { events: key(egui::Key::Tab), ..Default::default() }, |ui| {
        present(ui, &test.d, &mut test.state, &sink);
        assert!(ui.memory(|m| m.allows_interaction(ui.layer_id())));
        let sibling = ui.button("Background");
        assert!(!sibling.has_focus());
        assert_eq!(ui.memory(|m| m.focused()), Some(first));
    });
}

#[test]
fn menu_rows_route_to_the_action_and_the_embedded_editor() {
    let mut test = Test::new(json!({"menu":{"label":{"user":"Options"},"children":[
        {"id":"test/apply","kind":action()},{"id":"test/depth","kind":number("on_change")}
    ]}}));
    test.frame(vec![]);
    let trigger = solidcraft_ui_registry::rect_of("intent:test").unwrap().center();
    test.frame(pointer(trigger, true));
    test.frame(pointer(trigger, false));
    for _ in 0..3 {
        test.frame(vec![]);
    }
    let field = NodeId::new("test/depth").unwrap();
    test.state.apply_effects(&test.ctx, &[(test.d.instance.clone(), Effect::FocusRequest { node: field.clone(), reason: FocusReason::User })]);
    test.frame(vec![]);
    test.text("3");
    assert!(test.intents().iter().any(|i| i.node == field && i.phase == Phase::Live));
    let button = solidcraft_ui_registry::rect_of("intent:test/apply").unwrap().center();
    test.frame(pointer(button, true));
    test.frame(pointer(button, false));
    assert!(test.intents().iter().any(|i| i.node.as_str() == "test/apply" && i.act == Act::Activate));
}

#[test]
fn auto_focus_targets_the_requested_editor_and_reports_focus() {
    let mut test =
        Test::new(json!({"focus_scope":{"children":[{"id":"test/a","kind":number("on_change")},{"id":"test/b","kind":number("on_change")}]}}));
    let id = NodeId::new("test/b").unwrap();
    test.state.apply_effects(&test.ctx, &[(test.d.instance.clone(), Effect::FocusRequest { node: id.clone(), reason: FocusReason::Auto })]);
    test.frame(vec![]);
    assert_eq!(test.ctx.memory(|m| m.focused()), Some(widget_id(&test.d.instance, &id)));
    assert!(test.intents().iter().any(|i| i.node == id && i.act == Act::Focus));
}

#[test]
fn number_edit_live_then_enter_commits() {
    let mut test = Test::new(number("on_change"));
    test.focus();
    test.text("2");
    let typed = test.draft().parse().unwrap();
    let live = test.intents();
    assert!(live.iter().any(|i| i.phase == Phase::Live && i.act == Act::Set(ValueData::Number(typed))));
    test.frame(key(egui::Key::Enter));
    assert!(test.intents().iter().any(|i| i.phase == Phase::Commit && i.act == Act::Set(ValueData::Number(typed))));
}

#[test]
fn escape_cancels_the_edit_without_submitting() {
    let mut test = Test::new(number("on_submit"));
    test.focus();
    test.text("4");
    assert!(!test.intents().iter().any(|i| matches!(i.act, Act::Set(_))));
    test.frame(key(egui::Key::Escape));
    let sets: Vec<_> = test.intents().into_iter().filter(|i| matches!(i.act, Act::Set(_))).collect();
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].phase, Phase::Cancel);
    assert_eq!(test.draft(), "1");
}

#[test]
fn revision_controls_focused_draft_replacement() {
    let mut test = Test::new(number("on_change"));
    test.focus();
    test.text("2");
    let buffer = test.draft().to_owned();
    assert_ne!(buffer, "1");
    if let NodeKind::Value(v) = &mut test.d.root.kind {
        v.value = ValueData::Number(98.0);
    }
    test.frame(vec![]);
    assert_eq!(test.draft(), buffer);
    if let NodeKind::Value(v) = &mut test.d.root.kind {
        v.revision += 1;
    }
    test.frame(vec![]);
    assert_eq!(test.draft(), "98");
    assert!(test.ctx.memory(|m| m.has_focus(widget_id(&test.d.instance, &test.d.root.id))));
}

#[test]
fn hover_and_scroll_over_stepped_sliders_post_no_intents() {
    let mut test = Test::new(number("on_change"));
    test.d.root.hints.continuous = Some(Continuous(true));
    for value in [0.6, 0.623] {
        if let NodeKind::Value(v) = &mut test.d.root.kind {
            v.ty = ValueType::Number { unit: None, min: Some(0.0), max: Some(1.0), step: Some(0.05) };
            v.value = ValueData::Number(value);
        }
        let mut positions = Vec::new();
        for delta in [0.0, -20.0, -10.0, 0.0, 10.0] {
            let mut events = vec![egui::Event::PointerMoved(egui::pos2(230.0, 15.0))];
            if delta != 0.0 {
                events.push(egui::Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, delta),
                    modifiers: Default::default(),
                    phase: egui::TouchPhase::Move,
                });
            }
            let input = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 250.0))),
                ..Default::default()
            };
            let sink = test.queue.sink(HostInstance::default());
            raw_frame(&test.ctx, input, |ui| {
                let area = egui::ScrollArea::vertical().show(ui, |ui| {
                    present(ui, &test.d, &mut test.state, &sink);
                    ui.add_space(600.0);
                });
                positions.push(area.state.clamped_offset().y);
            });
        }
        assert!(positions.windows(2).any(|p| p[0] != p[1]), "the test must actually scroll");
        assert!(test.intents().is_empty(), "idle slider changed {value}");
    }
}

#[test]
fn idle_angle_matches_the_kit_angle_field_and_keeps_exact_radians_on_blur() {
    let mut kind = number("on_change");
    kind["value"]["ty"] = json!("angle");
    kind["value"]["value"] = json!({"angle":0.5});
    let mut test = Test::new(kind);
    let reference = raw_frame(&context(), Default::default(), |ui| {
        let mut degrees = 0.5_f64.to_degrees();
        crate::angle_field(ui, &mut degrees);
    });
    let expected = text_shapes(&reference).find(|s| s.galley.text().contains("28.")).unwrap().galley.text();
    assert!(!expected.contains("28.64788975654116"));
    let output = test.frame(vec![]);
    assert!(text_shapes(&output).any(|s| s.galley.text() == expected));
    let pos = solidcraft_ui_registry::rect_of("intent:test").unwrap().center();
    test.frame(pointer(pos, true));
    test.frame(pointer(pos, false));
    test.frame(vec![]);
    assert!(test.ctx.memory(|m| m.has_focus(widget_id(&test.d.instance, &test.d.root.id))));
    test.frame(key(egui::Key::Enter));
    assert!(test.intents().iter().any(|i| i.phase == Phase::Commit && i.act == Act::Set(ValueData::Angle(0.5))));
}

#[test]
fn text_and_search_use_proportional_type_and_expressions_use_monospace() {
    for (ty, family) in
        [("text", egui::FontFamily::Proportional), ("search", egui::FontFamily::Proportional), ("expression", egui::FontFamily::Monospace)]
    {
        let mut kind = number("on_change");
        kind["value"]["ty"] = json!(ty);
        kind["value"]["value"] = json!({(ty):"Bracket A"});
        let mut test = Test::new(kind);
        let output = test.frame(vec![]);
        let drawn = text_shapes(&output).find(|s| s.galley.text() == "Bracket A").unwrap();
        assert_eq!(drawn.galley.job.sections[0].format.font_id.family, family, "{ty}");
    }
}

#[test]
fn notice_fills_the_form_width_and_insets_its_message() {
    let mut test = Test::new(json!({"notice":{"severity":"info","text":{"user":"The preview is ready."},"actions":[],"lifetime":"persistent"}}));
    let output = test.frame(vec![]);
    let band = test.state.modules[&test.d.module].measured[&test.d.root.id];
    let message = text_shapes(&output).find(|s| s.galley.text() == "The preview is ready.").unwrap().visual_bounding_rect();
    assert!(band.width() >= 700.0 && band.contains_rect(message));
    assert!(message.left() > band.left() && message.top() > band.top());
}

#[test]
fn reference_picks_precede_clear_and_fit_in_the_control_row() {
    let mut kind = number("on_change");
    kind["value"]["ty"] = json!({"reference":{"filter":["face"],"multiplicity":"many"}});
    kind["value"]["value"] = json!({"reference":["Face:2"]});
    let mut test = Test::new(kind);
    test.frame(vec![]);
    let pick = solidcraft_ui_registry::rect_of("intent:test").unwrap();
    let clear = solidcraft_ui_registry::rect_of("intent:test:clear").unwrap();
    assert!(pick.is_positive() && clear.is_positive() && pick.right() <= clear.left() && clear.right() <= 720.0);
    test.frame(pointer(clear.center(), true));
    test.frame(pointer(clear.center(), false));
    assert!(test.intents().iter().any(|i| i.act == Act::Set(ValueData::Reference(Vec::new()))));
}

#[test]
fn slider_releases_the_last_live_value_even_without_a_snapshot_update() {
    let mut test = Test::new(number("on_release"));
    test.d.root.hints.continuous = Some(Continuous(true));
    test.frame(vec![]);
    let rect = solidcraft_ui_registry::rect_of("intent:test").unwrap();
    let from = egui::pos2(rect.left() + rect.width() * 0.3, rect.center().y);
    let to = egui::pos2(rect.left() + rect.width() * 0.7, rect.center().y);
    test.frame(pointer(from, true));
    test.frame(vec![egui::Event::PointerMoved(to)]);
    let live = test.intents().into_iter().rfind(|i| i.phase == Phase::Live).unwrap().act;
    test.frame(pointer(to, false));
    let commits: Vec<_> = test.intents().into_iter().filter(|i| i.phase == Phase::Commit && matches!(i.act, Act::Set(_))).collect();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].act, live);
}

#[test]
fn a_slider_hidden_mid_drag_commits_its_last_live_value() {
    let mut test = Test::new(number("on_release"));
    test.d.root.hints.continuous = Some(Continuous(true));
    test.frame(vec![]);
    let rect = solidcraft_ui_registry::rect_of("intent:test").unwrap();
    let from = egui::pos2(rect.left() + rect.width() * 0.3, rect.center().y);
    let to = egui::pos2(rect.left() + rect.width() * 0.7, rect.center().y);
    test.frame(pointer(from, true));
    test.frame(vec![egui::Event::PointerMoved(to)]);
    let live = test.intents().into_iter().rfind(|i| i.phase == Phase::Live).unwrap().act;
    let NodeKind::Value(value) = &mut test.d.root.kind else { panic!("value fixture") };
    value.availability = Availability::Hidden;
    test.frame(vec![]);
    let commits: Vec<_> = test.intents().into_iter().filter(|i| i.phase == Phase::Commit && matches!(i.act, Act::Set(_))).collect();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].act, live);
}

#[test]
fn drafts_accept_the_kits_number_spellings_exactly() {
    let ctx = context();
    let value = |ty: Value, data: Value| -> ValueNode {
        serde_json::from_value(json!({"label":null,"ty":ty,"value":data,"revision":0,"availability":"enabled","commit":"on_submit"})).unwrap()
    };
    let integer = value(json!({"integer":{"min":null,"max":null}}), json!({"integer":0}));
    assert_eq!(values::parse(&ctx, &integer, "\u{2212}12"), Some(ValueData::Integer(-12)));
    assert_eq!(values::parse(&ctx, &integer, "1 000"), Some(ValueData::Integer(1000)));
    assert_eq!(values::parse(&ctx, &integer, "9007199254740993"), Some(ValueData::Integer(9_007_199_254_740_993)));
    assert_eq!(values::parse(&ctx, &integer, "1.5"), None);
    let length = value(json!("length"), json!({"length":0.0}));
    assert_eq!(values::parse(&ctx, &length, "2,5"), Some(ValueData::Length(2.5)));
}

#[test]
fn reversed_bounds_given_straight_to_present_draw_the_plain_editor() {
    // `present` takes descriptions that skipped validation; the kit's ranged widgets panic on them.
    for (ty, value) in [(json!({"integer":{"min":5,"max":1}}), json!({"integer":3})), (json!({"number":{"min":5,"max":1}}), json!({"number":3}))] {
        for continuous in [false, true] {
            let mut test = Test::new(
                json!({"value":{"label":{"user":"Count"},"ty":ty,"value":value,"revision":0,"availability":"enabled","commit":"on_submit"}}),
            );
            test.d.root.hints.continuous = continuous.then_some(Continuous(true));
            test.frame(vec![]);
            test.frame(vec![]);
            assert!(test.intents().is_empty());
        }
    }
}

#[test]
fn blur_submits_the_focused_field() {
    let mut test =
        Test::new(json!({"focus_scope":{"children":[{"id":"test/depth","kind":number("on_submit")},{"id":"test/apply","kind":action()}]}}));
    let depth = NodeId::new("test/depth").unwrap();
    test.state.apply_effects(&test.ctx, &[(test.d.instance.clone(), Effect::FocusRequest { node: depth.clone(), reason: FocusReason::User })]);
    test.frame(vec![]);
    test.text("5");
    let control = solidcraft_ui_registry::rect_of("intent:test/apply").unwrap().center();
    test.frame(pointer(control, true));
    test.frame(pointer(control, false));
    test.frame(vec![]);
    assert!(test.intents().iter().any(|i| i.node == depth && i.phase == Phase::Commit && matches!(i.act, Act::Set(ValueData::Number(_)))));
}

#[test]
fn every_kind_presents_and_canvas_draws_its_fallback() {
    let label = json!({"user":"Example"});
    let kinds = [
        json!({"group":{"purpose":"section","label":label,"children":[]}}),
        json!({"focus_scope":{"children":[]}}),
        json!({"modal":{"title":label,"children":[]}}),
        json!({"text":{"role":"heading","text":label}}),
        json!({"readout":{"label":label,"value":label}}),
        action(),
        json!({"action_set":{"purpose":"plain","children":[]}}),
        json!({"menu":{"label":label,"children":[]}}),
        json!("separator"),
        number("on_change"),
        json!({"collection":{"shape":"table","columns":[],"selection_actions":[],"window":{"start":0,"rows":[]},"total_rows":0}}),
        json!({"feed":{"entries":[]}}),
        json!({"notice":{"text":label,"severity":"warning","actions":[],"lifetime":"persistent"}}),
        json!({"status_item":{"label":label,"value":label,"severity":"info"}}),
        json!({"progress":{"label":label,"fraction":0.5}}),
        json!({"attention":{"target":"test","kind":"pulse"}}),
        json!({"deferred":{"key":"details","placeholder":label}}),
        json!({"canvas":{"kind":"chart","data":{},"fallback":{"id":"test/fallback","kind":{"text":{"role":"body","text":{"user":"Chart summary"}}}}}}),
    ];
    assert_eq!(kinds.len(), NODE_KIND_COUNT);
    for kind in kinds {
        let mut test = Test::new(kind);
        let output = test.frame(vec![]);
        if matches!(test.d.root.kind, NodeKind::Canvas { .. }) {
            assert!(text_shapes(&output).any(|s| s.galley.text() == "Chart summary"));
        }
    }
}

#[test]
fn collection_measures_only_supplied_rows_and_reserves_the_full_height() {
    let rows: Vec<_> = (250..280).map(|i| json!({"id":format!("test/row:{i}"),"depth":0,"label":{"user":i.to_string()},"selected":false,"availability":"enabled","badges":[],"cells":[]})).collect();
    let mut test =
        Test::new(json!({"collection":{"shape":"list","columns":[],"selection_actions":[],"total_rows":10000,"window":{"start":250,"rows":rows}}}));
    let offset = 250.0 * crate::TREE_ROW_HEIGHT;
    test.state.module(&test.d.module, 17).0.scroll.insert(test.d.root.id.clone(), offset);
    test.frame(vec![]);
    let output = test.frame(vec![]);
    let visible = test.state.visible_rows(&test.d.module, &test.d.root.id).unwrap();
    assert!(visible.contains(&250) && !visible.contains(&200) && !visible.contains(&500), "{visible:?}");
    let access = output.platform_output.accesskit_update.unwrap();
    assert_eq!(access.nodes.iter().filter(|(_, n)| n.role() == egui::accesskit::Role::ListItem).count(), 30);
    let state = &test.state.modules[&test.d.module];
    assert_eq!(state.measured.len(), 31);
    assert!(state.measured.contains_key(&NodeId::new("test/row:279").unwrap()));
    assert_eq!(state.scroll[&test.d.root.id], offset);
    test.state.module(&test.d.module, 17).0.scroll.insert(test.d.root.id.clone(), 1_000_000.0);
    test.frame(vec![]);
    let end = test.state.modules[&test.d.module].scroll[&test.d.root.id];
    assert!((10_000.0 * crate::TREE_ROW_HEIGHT - 1200.0..=10_000.0 * crate::TREE_ROW_HEIGHT).contains(&end), "{end}");
}

#[test]
fn legacy_plain_text_fields_keep_their_monospace_font() {
    let output = raw_frame(&context(), Default::default(), |ui| {
        crate::text_field(ui, &mut "regular".to_owned(), "");
        crate::scrollable_text_field(ui, &mut "scrollable".to_owned(), "");
        crate::text_field_reserving(ui, &mut "reserved".to_owned(), "", 4.0);
    });
    for label in ["regular", "scrollable", "reserved"] {
        let drawn = text_shapes(&output).find(|s| s.galley.text() == label).unwrap();
        assert_eq!(drawn.galley.job.sections[0].format.font_id.family, egui::FontFamily::Monospace);
    }
}

#[test]
fn large_explicit_numeric_edit_survives_submission() {
    let mut kind = number("on_submit");
    kind["value"]["ty"] = json!({"number":{"step":1.0}});
    kind["value"]["value"] = json!({"number":2000000000000000.0});
    let mut test = Test::new(kind);
    test.focus();
    test.replace_text("2000000000000001");
    assert_eq!(test.draft(), "2000000000000001");
    test.frame(key(egui::Key::Enter));
    assert!(test.intents().iter().any(|i| i.phase == Phase::Commit && i.act == Act::Set(ValueData::Number(2000000000000001.0))));
}

#[test]
fn continuous_fields_with_one_bound_use_the_numeric_editor() {
    for ty in ["number", "integer"] {
        let mut kind = number("on_submit");
        kind["value"]["ty"] = json!({(ty):{"min":200}});
        kind["value"]["value"] = json!({(ty):200});
        let mut test = Test::new(kind);
        test.d.root.hints.continuous = Some(Continuous(true));
        let output = test.frame(vec![]);
        assert!(output.platform_output.accesskit_update.unwrap().nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::SpinButton));
    }
}

#[test]
fn on_submit_slider_only_sends_the_released_value() {
    let mut test = Test::new(number("on_submit"));
    test.d.root.hints.continuous = Some(Continuous(true));
    test.frame(vec![]);
    let rect = solidcraft_ui_registry::rect_of("intent:test").unwrap();
    let from = rect.center();
    let to = egui::pos2(rect.right() - 10.0, from.y);
    test.frame(pointer(from, true));
    test.frame(vec![egui::Event::PointerMoved(to)]);
    assert!(!test.intents().iter().any(|i| matches!(i.act, Act::Set(_))));
    test.frame(pointer(to, false));
    assert_eq!(test.intents().iter().filter(|i| i.phase == Phase::Commit && matches!(i.act, Act::Set(ValueData::Number(x)) if x > 1.0)).count(), 1);
}

#[test]
fn tabs_and_steps_skip_hidden_children() {
    for purpose in ["tabs", "steps"] {
        let mut hidden = action();
        hidden["action"]["availability"] = json!("hidden");
        let mut test = Test::new(json!({"group":{"purpose":purpose,"children":[
            {"id":"test/hidden","kind":hidden},{"id":"test/visible","kind":number("on_submit")}
        ]}}));
        let output = test.frame(vec![]);
        assert!(!text_shapes(&output).any(|s| s.galley.text().contains("Apply this change")));
        assert_eq!(test.state.modules[&test.d.module].pages[&test.d.root.id].as_str(), "test/visible");
    }
}

#[test]
fn leaving_a_tab_finalizes_its_draft_once() {
    for (input, phase, value) in [("5", Phase::Commit, 5.0), ("bad", Phase::Cancel, 1.0)] {
        let mut test = Test::new(json!({"group":{"purpose":"tabs","children":[
            {"id":"test/depth","kind":number("on_submit")},{"id":"test/action","kind":action()}
        ]}}));
        let depth = NodeId::new("test/depth").unwrap();
        test.state.apply_effects(&test.ctx, &[(test.d.instance.clone(), Effect::FocusRequest { node: depth.clone(), reason: FocusReason::User })]);
        test.frame(vec![]);
        test.frame(vec![]);
        test.replace_text(input);
        test.state.modules.get_mut(&test.d.module).unwrap().pages.insert(test.d.root.id.clone(), NodeId::new("test/action").unwrap());
        test.frame(vec![]);
        test.frame(vec![]);
        let sets: Vec<_> = test.intents().into_iter().filter(|i| matches!(i.act, Act::Set(_))).collect();
        assert_eq!(sets.len(), 1);
        assert_eq!((sets[0].phase, &sets[0].act), (phase, &Act::Set(ValueData::Number(value))));
    }
}

#[test]
fn gallery_choice_popup_accepts_an_option_outside_the_parent_menu() {
    let options: Vec<_> = (0..6).map(|id| json!({"id":id.to_string(),"label":{"user":format!("Option {id}")},"availability":"enabled"})).collect();
    let mut choice = number("on_submit");
    choice["value"]["ty"] = json!({"choice":{"options":options,"cardinality":"one"}});
    choice["value"]["value"] = json!({"choice":["0"]});
    let mut test = Test::new(json!({"action_set":{"purpose":"gallery","children":[{"id":"test/choice","kind":choice}]}}));
    test.frame(vec![]);
    let trigger = solidcraft_ui_registry::rect_of("intent:test").unwrap().center();
    test.frame(pointer(trigger, true));
    test.frame(pointer(trigger, false));
    for _ in 0..3 {
        test.frame(vec![]);
    }
    let id = NodeId::new("test/choice").unwrap();
    let combo = test.state.modules[&test.d.module].widgets[&id];
    let pos = test.ctx.read_response(combo).unwrap().rect.center();
    test.frame(pointer(pos, true));
    test.frame(pointer(pos, false));
    for _ in 0..3 {
        test.frame(vec![]);
    }
    let option = solidcraft_ui_registry::rect_of("dialog:list:5").unwrap().center();
    test.frame(pointer(option, true));
    assert!(test.state.modules[&test.d.module].open_menus.contains(&test.d.root.id));
    test.frame(pointer(option, false));
    assert!(test.intents().iter().any(|i| i.node == id && i.phase == Phase::Commit && i.act == Act::Set(ValueData::Choice(vec!["5".into()]))));
    let outside = egui::pos2(710.0, 1190.0);
    test.frame(pointer(outside, true));
    assert!(!test.state.modules[&test.d.module].open_menus.contains(&test.d.root.id));
}

#[test]
fn arrow_navigation_reaches_the_menu_numeric_editor() {
    let mut test = Test::new(json!({"menu":{"label":{"user":"Options"},"children":[
        {"id":"test/action","kind":action()},{"id":"test/depth","kind":number("on_submit")}
    ]}}));
    test.frame(vec![]);
    let trigger = solidcraft_ui_registry::rect_of("intent:test").unwrap().center();
    test.frame(pointer(trigger, true));
    test.frame(pointer(trigger, false));
    for _ in 0..3 {
        test.frame(vec![]);
    }
    test.frame(key(egui::Key::Home));
    test.frame(key(egui::Key::ArrowDown));
    test.frame(vec![]);
    test.frame(vec![]);
    test.text("7");
    test.frame(key(egui::Key::Enter));
    assert!(test.state.modules[&test.d.module].open_menus.contains(&test.d.root.id));
    let depth = NodeId::new("test/depth").unwrap();
    assert!(test.intents().iter().any(|i| i.node == depth && i.phase == Phase::Commit && i.act == Act::Set(ValueData::Number(7.0))));
}

#[test]
fn the_host_can_supply_the_visible_table_window_after_scrolling() {
    let mut test =
        Test::new(json!({"collection":{"shape":"table","columns":[],"selection_actions":[],"total_rows":10000,"window":{"start":0,"rows":[]}}}));
    test.state.module(&test.d.module, 17).0.scroll.insert(test.d.root.id.clone(), 500.0 * crate::table_row_height());
    test.frame(vec![]);
    let wanted = test.state.visible_rows(&test.d.module, &test.d.root.id).unwrap();
    assert!(wanted.contains(&500) && wanted.start > 400, "{wanted:?}");
    let NodeKind::Collection(c) = &mut test.d.root.kind else { unreachable!() };
    c.window.start = wanted.start;
    c.window.rows = wanted.clone().map(|i| serde_json::from_value(json!({"id":format!("test/row:{i}"),"depth":0,"label":{"user":i.to_string()},"selected":false,"availability":"enabled","badges":[],"cells":[]})).unwrap()).collect();
    test.frame(vec![]);
    let measured = &test.state.modules[&test.d.module].measured;
    assert_eq!(measured.len(), 1 + wanted.len());
    let row = measured[&NodeId::new("test/row:500").unwrap()];
    assert!((0.0..1200.0).contains(&row.center().y));
}
