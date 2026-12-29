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

#[test]
fn viewport_manipulation_editor_reuses_the_canonical_field_and_cancel_value() {
    let cx = context();
    let module = description(json!({"value":{"ty":"length","value":{"length":12.0},"revision":37,"availability":"enabled","commit":"on_release"}}));
    let mut editor = manipulations::Editor::open(&module.instance, &module.root).unwrap();
    let output = raw_frame(&cx, egui::RawInput::default(), |ui| {
        let response = editor.show(ui);
        assert!(response.rect.is_positive());
    });
    assert!(!output.shapes.is_empty());
    editor.text = "invalid".into();
    assert!(editor.intent(&cx, Phase::Commit).is_none());
    editor.text = "18".into();
    let commit = editor.intent(&cx, Phase::Commit).unwrap();
    assert_eq!(commit.node, module.root.id);
    assert_eq!(commit.instance, module.instance);
    assert_eq!(commit.act.kind(), solidcraft_ui_intent::ActKind::Set);
    assert_eq!(commit.act, Act::SetAt { revision: 37, value: ValueData::Length(18.0) });
    assert_eq!(editor.intent(&cx, Phase::Cancel).unwrap().act, Act::SetAt { revision: 37, value: ValueData::Length(12.0) });
}

#[test]
fn viewport_manipulation_hints_keep_gap_and_yield_to_focused_values() {
    use egui::{Rect, pos2, vec2};
    let mut placement = manipulations::Placement::default();
    let view = Rect::from_min_size(pos2(0.0, 0.0), vec2(440.0, 260.0));
    let pivot = view.center();
    let size = vec2(80.0, 24.0);
    let cursor = pos2(420.0, 80.0);
    let first = placement.place(view, pivot, cursor, size, &[]).unwrap();
    assert!(view.contains_rect(first) && first.right() < cursor.x);
    let delta = vec2(-3.0, 1.0);
    let next = placement.place(view, pivot, cursor + delta, size, &[]).unwrap();
    assert_eq!(next, first.translate(delta));
    let alternate = placement.place(view, pivot, cursor, size, &[first]).unwrap();
    assert!(!alternate.intersects(first));
    assert!(placement.place(view, pivot, cursor, size, &[view]).is_none());
    assert!(placement.place(first, pivot, cursor, size, &[]).is_none());
    let t = solidcraft_theme::Tokens::get();
    let mark = manipulations::Mark::Span {
        pivot,
        end: pivot,
        axis: vec2(1.0, 0.0),
        ink: manipulations::HandleInk::Neutral,
        style: manipulations::HandleStyle::themed(&t),
    };
    let grip = mark.grip().unwrap();
    assert!(pivot.distance(grip) >= t.space_24);
    let near = grip + vec2(t.space_16, 0.0);
    assert!(mark.hit(near, PointerPrecision::Coarse));
    assert!(!mark.hit(near, PointerPrecision::Fine));
    let cx = context();
    raw_frame(&cx, egui::RawInput { screen_rect: Some(view), ..Default::default() }, |ui| {
        mark.paint(ui.painter(), true, None);
        let mut occupied = vec![first];
        let hint = placement.hint(ui.painter(), pivot, cursor, "12 mm".into(), &mut occupied).unwrap();
        assert_eq!(occupied, vec![first, hint]);
        assert!(!hint.contains(cursor) && !hint.contains(pivot));
    });
}

#[test]
fn viewport_manipulation_marks_survive_a_scaled_view_without_hover() {
    use crate::test_support::{raster, textures_update};
    use egui::{Rect, Stroke, pos2, vec2};
    use manipulations::{HandleInk, HandleStyle, Mark, Placement};
    use solidcraft_theme::Tokens;
    use std::collections::HashMap;

    let bounds = Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 180.0));
    let t = Tokens::get();
    let turn = pos2(258.0, 132.0);
    let arc = (0..=32).map(|i| turn + egui::Vec2::angled(-std::f32::consts::FRAC_PI_2 * i as f32 / 32.0) * 80.0).collect();
    let marks = [
        Mark::Span {
            pivot: pos2(36.0, 106.0),
            end: pos2(148.0, 106.0),
            axis: vec2(1.0, 0.0),
            ink: HandleInk::WorldX,
            style: HandleStyle::themed(&t),
        },
        Mark::Turn {
            pivot: turn,
            arc,
            guide: Vec::new(),
            tangent: None,
            clearance: None,
            rolling: true,
            ink: HandleInk::WorldZ,
            style: HandleStyle::themed(&t),
        },
        Mark::Plane {
            pivot: pos2(464.0, 118.0),
            axes: [vec2(1.0, 0.0), vec2(0.0, -1.0)],
            inks: [HandleInk::WorldX, HandleInk::WorldY],
            style: HandleStyle::themed(&t),
        },
    ];
    for scale in [1.0, 2.0] {
        let ctx = context();
        ctx.set_pixels_per_point(scale);
        let mut textures = HashMap::new();
        let mut render = |show| {
            let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), ..Default::default() }, |ui| {
                let p = ui.painter();
                p.rect_filled(bounds, 0.0, t.dialog_body);
                let witness = Stroke::new(1.0, t.text_dim);
                for mark in &marks {
                    p.circle_stroke(mark.pivot(), 4.0, witness);
                }
                p.line_segment([turn, turn + vec2(80.0, 0.0)], witness);
                p.line_segment([turn, turn - vec2(0.0, 80.0)], witness);
                if show {
                    let mut occupied = Vec::new();
                    for (mark, label) in marks.iter().zip(["18 mm", "90°", "2, 3 mm"]) {
                        let grip = mark.grip().unwrap();
                        mark.paint(p, false, None);
                        Placement::default().hint(p, mark.pivot(), grip, label.into(), &mut occupied).unwrap();
                    }
                }
            });
            textures_update(&mut textures, &output.textures_delta);
            output.textures_delta.clear();
            raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures)
        };
        let before = render(false);
        let after = render(true);
        assert_eq!(before.dimensions(), after.dimensions());
        for mark in &marks {
            let grip = mark.grip().unwrap() * scale;
            let at = (grip.x as u32, grip.y as u32);
            assert!(before.enumerate_pixels().any(|(x, y, p)| x.abs_diff(at.0) < 5 && y.abs_diff(at.1) < 5 && p != after.get_pixel(x, y)));
        }
        if let Some(dir) = std::env::var_os("SOLIDCRAFT_VIEWPORT_EVIDENCE") {
            std::fs::create_dir_all(&dir).unwrap();
            for (name, image) in [("before", before), ("after", after)] {
                image.save(std::path::Path::new(&dir).join(format!("{name}@{scale}x.png"))).unwrap();
            }
        }
    }
}

fn handle_layers(shapes: &[egui::Shape], color: egui::Color32) -> Vec<egui::Rect> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if mesh.vertices.iter().any(|vertex| vertex.color == color) => Some(mesh.calc_bounds()),
            _ => None,
        })
        .collect()
}

#[test]
fn viewport_handle_style_changes_ink_and_casing_independently() {
    use egui::{Color32, Rect, Shape, pos2, vec2};
    use manipulations::{ArrowHead, HandleInk, HandleStyle, Mark};

    let t = solidcraft_theme::Tokens::get();
    let default = HandleStyle::themed(&t);
    let colors = [Color32::GOLD, Color32::GREEN, Color32::RED];
    let custom = HandleStyle { scale: 1.5, head: ArrowHead::Triangle, border_width: 2.0, arrow_colors: Some(colors), ..default };
    let pivot = pos2(30.0, 50.0);
    let end = pivot + vec2(4.0, 0.0);
    let mark = |style| Mark::Span { pivot, end, axis: vec2(1.0, 0.0), ink: HandleInk::Neutral, style };
    let base = mark(default);
    let enlarged = mark(custom);
    assert_eq!(base.grip().unwrap(), pivot + vec2(t.space_24, 0.0));
    assert_eq!(enlarged.grip().unwrap(), pivot + vec2(t.space_24 * 1.5, 0.0));
    let reduced = mark(HandleStyle { scale: 0.5, ..default });
    for precision in [PointerPrecision::Fine, PointerPrecision::Coarse] {
        let minimum = base.grip_radius(precision);
        assert_eq!(reduced.grip_radius(precision), minimum);
        assert!(enlarged.hit(enlarged.grip().unwrap() + vec2(0.0, minimum), precision));
    }

    let cx = context();
    let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(180.0, 110.0));
    let grip = enlarged.grip().unwrap();
    let blocker = enlarged.grip_bounds(PointerPrecision::Fine).unwrap();
    let label = manipulations::Placement::default().place(rect, pivot, grip, vec2(28.0, 14.0), &[blocker]).unwrap();
    assert!(!label.intersects(blocker));
    let paint = |style, moving| {
        let output = cx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            mark(style).paint(ui.painter(), false, moving);
        });
        output.shapes.into_iter().map(|shape| shape.shape).collect::<Vec<_>>()
    };
    let base_shapes = paint(default, None);
    assert!(base_shapes.iter().any(|s| matches!(s, Shape::Circle(circle) if circle.center == pivot && circle.fill == Color32::BLACK)));
    assert_eq!(handle_layers(&base_shapes, t.handle_outline).len(), 1);
    assert_eq!(handle_layers(&base_shapes, t.handle_neutral[0]).len(), 1);

    let opaque = paint(custom, None);
    let faded = paint(HandleStyle { border_opacity: 0.4, ..custom }, None);
    let thick = paint(HandleStyle { border_width: 4.0, ..custom }, None);
    let casing = handle_layers(&opaque, custom.border_color)[0];
    assert_eq!(handle_layers(&faded, custom.border_color.gamma_multiply(0.4)), vec![casing]);
    assert!(handle_layers(&thick, custom.border_color)[0].height() > casing.height());
    assert_eq!(handle_layers(&opaque, colors[0]), handle_layers(&faded, colors[0]));
    assert_eq!(handle_layers(&opaque, colors[0]), handle_layers(&thick, colors[0]));
    let moving = Some(enlarged.grip().unwrap() + vec2(8.0, 0.0));
    assert_eq!(handle_layers(&paint(custom, moving), colors[2]).len(), 1);
}

#[test]
fn viewport_handle_style_draws_and_picks_all_arrowheads() {
    use egui::{Color32, Rect, Shape, pos2, vec2};
    use manipulations::{ArrowHead, HandleInk, HandleStyle, Mark};

    let tokens = solidcraft_theme::Tokens::get();
    let default = HandleStyle::themed(&tokens);
    let pivot = pos2(170.0, 170.0);
    let marks = |style| {
        [
            Mark::Span { pivot, end: pivot + vec2(100.0, 0.0), axis: vec2(1.0, 0.0), ink: HandleInk::Neutral, style },
            Mark::Turn {
                pivot,
                arc: vec![pivot + vec2(0.0, -40.0), pivot + vec2(29.0, -29.0), pivot + vec2(40.0, 0.0)],
                guide: Vec::new(),
                tangent: None,
                clearance: None,
                rolling: true,
                ink: HandleInk::WorldZ,
                style,
            },
            Mark::Plane { pivot, axes: [vec2(1.0, 0.0), vec2(0.0, -1.0)], inks: [HandleInk::WorldX, HandleInk::Neutral], style },
            Mark::Surface { pivot, style },
        ]
    };
    let cx = context();
    let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 400.0));
    let draw = |mark: &Mark, hover, moving| {
        let output = cx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            mark.paint(ui.painter(), hover, moving);
        });
        output.shapes.into_iter().map(|shape| shape.shape).collect::<Vec<_>>()
    };
    let custom = HandleStyle {
        scale: 1.5,
        head: ArrowHead::Triangle,
        head_length_scale: 2.0,
        head_half_width_ratio: 1.0,
        border_width: 4.0,
        arrow_colors: Some([Color32::GOLD, Color32::GREEN, Color32::RED]),
        ..default
    };
    for ((base, mark), count) in marks(default).into_iter().zip(marks(custom)).zip([1, 1, 2, 4]) {
        assert_eq!(handle_layers(&draw(&base, false, None), Color32::BLACK).len(), count);
        for (hover, moving, color) in [(true, None, Color32::GREEN), (false, mark.grip(), Color32::RED)] {
            assert_eq!(handle_layers(&draw(&mark, hover, moving), color).len(), count);
        }
        let grip = mark.grip().unwrap();
        assert!(mark.hit(grip, PointerPrecision::Fine));
        assert!(mark.grip_bounds(PointerPrecision::Fine).unwrap().contains(grip));
    }

    let [_, turn, _, surface] = marks(custom);
    let point = pivot + vec2(0.0, -40.0);
    let moved = vec2(100.0, 0.0);
    let arc_casing = point + vec2(0.0, -custom.border_width * custom.scale);
    let covered = |bounds: Vec<Rect>, point| bounds.iter().any(|b| b.contains(point));
    assert!(covered(turn.obstacle_bounds(PointerPrecision::Fine, None), arc_casing));
    let moving_bounds = turn.obstacle_bounds(PointerPrecision::Fine, turn.grip().map(|grip| grip + moved));
    assert!(moving_bounds.iter().any(|b| b.contains(arc_casing + moved)));
    assert!(!moving_bounds.iter().any(|b| b.contains(arc_casing)));
    assert!(!covered(marks(default)[1].obstacle_bounds(PointerPrecision::Fine, None), pivot));
    let scaled_radius = surface.grip_radius(PointerPrecision::Fine);
    assert!(scaled_radius > marks(default)[3].grip_radius(PointerPrecision::Fine));
    assert!(draw(&surface, false, None).iter().any(|shape| matches!(shape, Shape::Circle(circle)
        if circle.fill == tokens.input_fill()
            && circle.stroke.color == custom.border_color
            && circle.radius > tokens.space_14)));

    let zero_tip = pivot + vec2(40.0, 0.0);
    let zero = Mark::Turn {
        pivot,
        arc: vec![zero_tip; 3],
        guide: Vec::new(),
        tangent: Some(vec2(0.0, 1.0)),
        clearance: None,
        rolling: true,
        ink: HandleInk::Neutral,
        style: default,
    };
    assert_eq!(zero.grip(), Some(zero_tip));
    assert_eq!(handle_layers(&draw(&zero, false, None), Color32::BLACK).len(), 1);

    for style in [
        HandleStyle { scale: f32::MIN_POSITIVE, border_width: f32::MAX, head_half_width_ratio: f32::MAX, ..default },
        HandleStyle { scale: f32::MAX, head_length_scale: f32::MAX, border_opacity: f32::NAN, ..default },
        HandleStyle { scale: f32::NAN, border_width: f32::INFINITY, ..default },
    ] {
        for mark in marks(style) {
            assert!(mark.grip_radius(PointerPrecision::Coarse) >= tokens.space_24);
            assert!(mark.grip_bounds(PointerPrecision::Coarse).unwrap().is_finite());
            assert!(draw(&mark, false, None).iter().filter(|s| !matches!(s, Shape::Noop)).all(|s| s.visual_bounding_rect().is_finite()));
        }
    }
}

#[test]
fn viewport_handle_style_rounds_caps_joins_and_short_guides() {
    use egui::{Color32, Rect, Shape, pos2, vec2};
    use manipulations::{HandleInk, HandleStyle, Mark};

    let tokens = solidcraft_theme::Tokens::get();
    let style = HandleStyle::themed(&tokens);
    let pivot = pos2(30.0, 40.0);
    let arc = vec![pivot, pos2(44.0, 47.0), pos2(50.0, 64.0)];
    let marks = [
        Mark::Span { pivot, end: pivot + vec2(2.0, 0.0), axis: vec2(1.0, 0.0), ink: HandleInk::Neutral, style },
        Mark::Turn { pivot, arc: arc.clone(), guide: Vec::new(), tangent: None, clearance: None, rolling: true, ink: HandleInk::Neutral, style },
        Mark::Turn { pivot, arc: vec![arc[2]], guide: Vec::new(), tangent: None, clearance: None, rolling: true, ink: HandleInk::Neutral, style },
        Mark::Plane { pivot, axes: [vec2(1.0, 0.0), vec2(0.0, 1.0)], inks: [HandleInk::Neutral; 2], style },
    ];
    let cx = context();
    let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(120.0, 100.0));
    for (i, mark) in marks.iter().enumerate() {
        let output = cx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            mark.paint(ui.painter(), false, None);
        });
        let shapes: Vec<_> = output.shapes.into_iter().map(|shape| shape.shape).collect();
        let ink = tokens.handle_neutral[0];
        let grip = mark.grip().unwrap();
        if i == 2 {
            assert!(shapes.iter().any(|shape| matches!(shape, Shape::Circle(c) if c.center == grip && c.fill == ink)));
        } else {
            let outer = handle_layers(&shapes, Color32::BLACK);
            let inner = handle_layers(&shapes, ink);
            assert_eq!(outer.len(), inner.len());
            assert_eq!(outer.len(), if i == 3 { 2 } else { 1 });
            assert!(outer.iter().zip(inner).all(|(outer, inner)| outer.contains_rect(inner)));
            assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Circle(c) if c.center == grip)));
        }
        if i == 0 {
            assert!(shapes.iter().any(|shape| matches!(shape, Shape::Circle(c) if c.center == pivot
                && c.fill == tokens.handle_outline)));
            assert!(shapes.iter().any(|shape| matches!(shape, Shape::LineSegment { stroke, .. } if stroke.color == ink && stroke.width < 2.0)));
        }
    }
}

#[test]
fn viewport_handle_style_layers_all_surface_casings_before_ink() {
    use egui::{Color32, Rect, Shape, Vec2, pos2, vec2};
    use manipulations::{HandleStyle, Mark};

    let tokens = solidcraft_theme::Tokens::get();
    let pivot = pos2(100.0, 100.0);
    let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(200.0, 200.0));
    let ink = tokens.handle_neutral[0];
    let cx = context();
    for opacity in [1.0, 0.4] {
        let style = HandleStyle { scale: 1.5, border_width: 2.0, border_opacity: opacity, ..HandleStyle::themed(&tokens) };
        assert_eq!(style.border_color, Color32::BLACK);
        let casing = style.border_color.gamma_multiply(opacity);
        let mark = Mark::Surface { pivot, style };
        let output = cx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            mark.paint(ui.painter(), false, None);
        });
        let ink_or_casing = |shape: &Shape, color| match shape {
            Shape::Mesh(mesh) => mesh.vertices.iter().any(|v| v.color == color),
            Shape::Circle(circle) => circle.fill == color || circle.stroke.color == color,
            Shape::LineSegment { stroke, .. } => stroke.color == color,
            Shape::Path(path) => path.stroke.color == egui::epaint::ColorMode::Solid(color),
            _ => false,
        };
        let first_ink = output.shapes.iter().position(|shape| ink_or_casing(&shape.shape, ink)).unwrap();
        let last_casing = output.shapes.iter().rposition(|shape| ink_or_casing(&shape.shape, casing)).unwrap();
        assert!(last_casing < first_ink);

        let bounds = mark.obstacle_bounds(PointerPrecision::Fine, None);
        for dir in [Vec2::X, Vec2::Y, -Vec2::X, -Vec2::Y] {
            let tip = pivot + dir * (tokens.space_10 * style.scale);
            assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape, Shape::Circle(circle) if circle.center == tip)));
            let edge = tip + dir * (style.border_width * style.scale);
            assert!(mark.hit(edge, PointerPrecision::Fine));
            assert!(bounds.iter().any(|bounds| bounds.contains(edge)));
        }
        let disc_edge = pivot + Vec2::X * ((tokens.space_14 + tokens.space_2 * 0.5 + style.border_width) * style.scale);
        assert!(mark.hit(disc_edge - Vec2::X * 0.01, PointerPrecision::Fine));
        assert!(bounds.iter().any(|bounds| bounds.contains(disc_edge - Vec2::X * 0.01)));
    }
}

#[test]
fn viewport_handle_style_hover_wraps_the_whole_mark_and_bounds_its_guide() {
    use egui::{Color32, Rect, Shape, vec2};
    use manipulations::{HandleInk, HandleStyle, Mark};

    let cx = context();
    let t = solidcraft_theme::Tokens::get();
    let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 600.0));
    let pivot = viewport.center();
    let mark = Mark::Span { pivot, end: pivot + vec2(34.0, 0.0), axis: vec2(1.0, 0.0), ink: HandleInk::Neutral, style: HandleStyle::themed(&t) };
    let output = cx.run_ui(egui::RawInput { screen_rect: Some(viewport), ..Default::default() }, |ui| {
        mark.paint(ui.painter(), true, None);
    });
    let shapes: Vec<_> = output.shapes.iter().map(|shape| shape.shape.clone()).collect();
    let halo_color = t.handle_neutral[1].gamma_multiply(0.27);
    let halo = handle_layers(&shapes, halo_color);
    let outer = handle_layers(&shapes, Color32::BLACK);
    let inner = handle_layers(&shapes, t.handle_neutral[1]);
    assert_eq!((halo.len(), outer.len(), inner.len()), (1, 1, 1));
    assert!(halo[0].contains_rect(outer[0]) && outer[0].contains_rect(inner[0]));
    assert!(halo[0].height() - outer[0].height() <= t.space_2 * 2.0 + 1.0);
    // Each aligned quad describes one disjoint pixel run, including at the junction.
    let halo_mesh = shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.vertices.iter().any(|vertex| vertex.color == halo_color) => Some(mesh),
            _ => None,
        })
        .unwrap();
    let runs = halo_mesh.vertices.as_chunks::<4>().0.iter().map(|quad| Rect::from_two_pos(quad[0].pos, quad[3].pos)).collect::<Vec<_>>();
    for (i, run) in runs.iter().enumerate() {
        assert!(runs[..i].iter().all(|other| !run.intersect(*other).is_positive()));
    }
    assert!(output.shapes.iter().filter(|s| !matches!(s.shape, Shape::Noop)).all(|s| {
        let bounds = s.shape.visual_bounding_rect();
        bounds.left() > pivot.x - 150.0 && bounds.right() < pivot.x + 185.0
    }));
}

#[test]
fn viewport_handle_style_turn_uses_the_visible_approach_past_a_grazing_cusp() {
    use egui::{Rect, pos2, vec2};
    use manipulations::{HandleInk, HandleStyle, Mark};

    let cx = context();
    let t = solidcraft_theme::Tokens::get();
    let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(200.0, 140.0));
    let tip = pos2(100.0, 65.0);
    let mark = Mark::Turn {
        pivot: pos2(60.0, 64.0),
        arc: vec![pos2(63.0, 64.0), pos2(88.0, 64.5), pos2(101.0, 64.9), tip],
        guide: Vec::new(),
        tangent: Some(vec2(-0.2, 0.01)),
        clearance: None,
        rolling: true,
        ink: HandleInk::Neutral,
        style: HandleStyle::themed(&t),
    };
    let output = cx.run_ui(egui::RawInput { screen_rect: Some(viewport), ..Default::default() }, |ui| {
        mark.paint(ui.painter(), false, None);
    });
    let shapes: Vec<_> = output.shapes.into_iter().map(|shape| shape.shape).collect();
    let ink = handle_layers(&shapes, t.handle_neutral[0]);
    assert_eq!(ink.len(), 1);
    assert!(ink[0].left() < tip.x - t.space_8);
    assert!(ink[0].right() <= tip.x + t.space_2);
    assert_eq!(mark.grip(), Some(tip));
    assert!(mark.hit(tip, PointerPrecision::Fine));
    assert!(mark.obstacle_bounds(PointerPrecision::Fine, None).iter().any(|bounds| bounds.contains(tip)));
}

#[test]
fn viewport_handle_style_fixed_base_joins_the_shaft_at_fractional_positions() {
    use egui::{Rect, Shape, pos2, vec2};
    use manipulations::{HandleInk, HandleStyle, Mark};

    let tokens = solidcraft_theme::Tokens::get();
    let pivot = pos2(40.375, 64.375);
    let mark = Mark::Span { pivot, end: pivot + vec2(50.0, 0.0), axis: vec2(1.0, 0.0), ink: HandleInk::Neutral, style: HandleStyle::themed(&tokens) };
    let cx = context();
    let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(140.0, 120.0));
    let out = cx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| mark.paint(ui.painter(), false, None));
    let color = tokens.handle_neutral[0];
    let ink = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Mesh(mesh) if mesh.vertices.iter().any(|v| v.color == color) => Some(mesh),
            _ => None,
        })
        .unwrap();
    for x in [43.5, 44.5, 45.5, 46.5] {
        let at = pos2(x, 64.5);
        assert!(
            ink.vertices
                .as_chunks::<4>()
                .0
                .iter()
                .any(|quad| { quad[0].color == color && Rect::from_two_pos(quad[0].pos, quad[3].pos).contains(at) }),
            "light ink must remain continuous through the base/shaft join"
        );
    }
}

#[test]
fn viewport_handle_style_turn_clears_the_covered_shaft_for_paint_and_hit() {
    use egui::{Rect, pos2, vec2};
    use manipulations::{HandleInk, HandleStyle, Mark};

    let mut mark = Mark::Turn {
        pivot: pos2(45.0, 60.0),
        arc: (1..=16).map(|i| pos2(i as f32 * 7.0, 60.0)).collect(),
        guide: Vec::new(),
        tangent: Some(vec2(1.0, 0.0)),
        clearance: None,
        rolling: true,
        ink: HandleInk::Neutral,
        style: HandleStyle::themed(&solidcraft_theme::Tokens::get()),
    };
    let hidden = pos2(45.0, 60.0);
    let far_side = pos2(21.0, 60.0);
    let visible = pos2(84.0, 60.0);
    assert!(mark.hit_turn_arc(hidden, PointerPrecision::Fine));
    let grip = mark.grip();
    let obstruction = Rect::from_center_size(mark.pivot(), vec2(34.0, 34.0));
    mark.clear_turn_shaft(obstruction);
    assert_eq!(mark.grip(), grip);
    assert!(!mark.hit_turn_arc(hidden, PointerPrecision::Fine));
    assert!(mark.hit_turn_arc(far_side, PointerPrecision::Fine));
    assert!(mark.hit_turn_arc(visible, PointerPrecision::Fine));
    assert!(mark.obstacle_bounds(PointerPrecision::Fine, None).iter().all(|bounds| !bounds.intersects(obstruction)));
}

#[test]
fn viewport_handle_style_turn_keeps_the_captured_head_visible_inside_the_mask() {
    use egui::{Rect, Shape, pos2, vec2};
    use manipulations::{HandleInk, HandleStyle, Mark};

    let t = solidcraft_theme::Tokens::get();
    let tip = pos2(64.0, 60.0);
    let mut mark = Mark::Turn {
        pivot: tip,
        arc: (1..=12).map(|i| pos2(i as f32 * 5.0 + 4.0, 60.0)).collect(),
        guide: Vec::new(),
        tangent: Some(vec2(1.0, 0.0)),
        clearance: None,
        rolling: true,
        ink: HandleInk::Neutral,
        style: HandleStyle::themed(&t),
    };
    let obstruction = Rect::from_center_size(tip, vec2(34.0, 34.0));
    mark.clear_turn_shaft(obstruction);
    assert!(!mark.hit(tip, PointerPrecision::Fine));
    let ctx = context();
    let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(160.0, 120.0));
    let frame = |moving| {
        ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            mark.paint(ui.painter(), false, moving);
        })
    };
    assert!(frame(None).shapes.iter().all(|entry| !entry.clip_rect.contains(tip) || !matches!(entry.shape, Shape::Mesh(_))));
    assert!(
        frame(Some(tip)).shapes.iter().any(|entry| {
            entry.clip_rect.contains(tip) && matches!(&entry.shape, Shape::Mesh(mesh) if mesh.calc_bounds().expand(2.0).contains(tip))
        })
    );
}
#[test]
fn viewport_manipulation_labels_clamp_in_their_own_pane() {
    use egui::{Rect, pos2, vec2};
    let mut placement = manipulations::Placement::default();
    let pane = Rect::from_min_size(pos2(320.0, 40.0), vec2(112.0, 208.0));
    let cursor = pane.center();
    let pivot = pane.left_bottom();
    let size = vec2(84.0, 24.0);
    // Neither horizontal side can fit the label, but the upper and lower bands can.
    let first = placement.place(pane, pivot, cursor, size, &[]).unwrap();
    assert!(pane.contains_rect(first) && first.right() == pane.right());
    assert_eq!(cursor.y - first.bottom(), solidcraft_theme::Tokens::get().space_12);
    let next = placement.place(pane, pivot, cursor, size, &[first]).unwrap();
    assert!(pane.contains_rect(next) && next.top() > cursor.y && !next.intersects(first));
    assert!(placement.place(pane, pivot, cursor, size, &[first, next]).is_none());
    assert!(placement.place(pane, pivot, cursor - vec2(pane.width(), 0.0), size, &[]).is_none());
    assert!(placement.place(pane, pivot, cursor, vec2(f32::NAN, 1.0), &[]).is_none());
}

#[test]
fn viewport_manipulation_inline_reading_expands_away_from_its_value() {
    use egui::{Event, Rect, pos2, vec2};
    use manipulations::{Editor, Label, Overlay};
    let ctx = context();
    let module = description(
        json!({"value":{"label":{"user":"Angle"},"ty":"angle","value":{"angle":0.5},"revision":0,"availability":"enabled","commit":"on_submit"}}),
    );
    let pane = Rect::from_min_size(pos2(0., 0.), vec2(600., 300.));
    let label = Label { field: &module.root, pivot: pane.left_center(), anchor: pane.center(), text: "28.6°" };
    let mut overlay = Overlay::inline(egui::Id::unique("height"));
    let mut bounds = Rect::NOTHING;
    let mut idle = Rect::NOTHING;
    for frame in 0..6 {
        let events = if frame == 0 { Vec::new() } else { vec![Event::PointerMoved(idle.center())] };
        let input = egui::RawInput { screen_rect: Some(pane), focused: true, time: Some(frame as f64 / 60.), events, ..Default::default() };
        raw_frame(&ctx, input, |ui| {
            let mut layout = manipulations::LabelLayout::new(pane, 2.);
            if frame > 0 {
                // Leave just the idle footprint free. Hover can cover the
                // neighbouring annotation without changing the chosen side.
                layout.reserve(Rect::from_min_max(pane.min, pos2(idle.left() - 4., pane.bottom())));
            }
            let response = overlay.show_with_layout(ui, &module.instance, None, std::slice::from_ref(&label), None, &mut layout);
            bounds = response.values[0].1.rect;
            if frame == 0 {
                idle = bounds;
            }
            assert!(bounds.right_center().distance(idle.right_center()) < 0.01);
            assert!(bounds.width() >= idle.width());
        });
    }
    assert!(bounds.width() > idle.width() + 10.);
    raw_frame(&ctx, egui::RawInput { screen_rect: Some(pane), focused: true, ..Default::default() }, |ui| {
        let mut layout = manipulations::LabelLayout::new(pane, 2.);
        let panel = Rect::from_min_max(pane.min, pos2(bounds.left() + 8., pane.bottom()));
        layout.reserve_panel(panel);
        let response = overlay.show_with_layout(ui, &module.instance, None, std::slice::from_ref(&label), None, &mut layout);
        let visible = response.values[0].1.rect;
        assert!(visible.left() >= panel.right());
        assert!(visible.right_center().distance(idle.right_center()) < 0.01);
    });
    let mut editor = Editor::open(&module.instance, &module.root).unwrap();
    raw_frame(&ctx, egui::RawInput { screen_rect: Some(pane), focused: true, ..Default::default() }, |ui| {
        let response = overlay.show(ui, &module.instance, None, std::slice::from_ref(&label), Some(&mut editor));
        let input = response.editor.unwrap();
        assert!(input.has_focus());
        assert!(bounds.expand(1.).contains_rect(input.rect));
        assert!(input.rect.right() < idle.right(), "unit has its own trailing space");
    });
}

#[test]
fn viewport_manipulation_readings_share_space_with_a_pinned_editor() {
    use egui::{Rect, pos2, vec2};
    use manipulations::{Label, LabelLayout, Overlay};
    let ctx = context();
    let module = description(
        json!({"value":{"label":{"user":"Angle"},"ty":"angle","value":{"angle":0.5},"revision":0,"availability":"enabled","commit":"on_submit"}}),
    );
    let mut height = module.root.clone();
    height.id = NodeId::new("test/height").unwrap();
    let mut overlay = Overlay::default();
    let pane = Rect::from_min_size(pos2(40., 20.), vec2(380., 220.));
    let pivot = pane.center();
    let pin = Rect::from_min_size(pivot + vec2(24., -50.), vec2(130., 34.));
    let mut last: Option<Rect> = None;
    for offset in [0., 1., 0.] {
        let anchor = pivot + vec2(32., offset);
        let grip = Rect::from_center_size(anchor, vec2(48., 48.));
        let labels = [Label { field: &height, pivot, anchor, text: "18 mm" }, Label { field: &module.root, pivot, anchor, text: "135.0°" }];
        raw_frame(&ctx, egui::RawInput { screen_rect: Some(pane), focused: true, ..Default::default() }, |ui| {
            let mut layout = LabelLayout::new(pane, 2.);
            layout.reserve(pin);
            layout.reserve(grip);
            let result = overlay.show_with_layout(ui, &module.instance, None, &labels, None, &mut layout);
            assert_eq!(result.values.len(), 2);
            let angle = result.values[1].1.rect;
            assert!(!angle.intersects(result.values[0].1.rect));
            for (_, response) in result.values {
                assert!(pane.contains_rect(response.rect));
                assert!(!pin.intersects(response.rect) && !grip.intersects(response.rect));
            }
            if let Some(old) = last {
                assert!(old.center().distance(angle.center()) < 2.);
            }
            last = Some(angle);
        });
    }
}

#[test]
fn viewport_manipulation_overlay_prioritizes_grip_then_editor_and_falls_back_to_panel() {
    use egui::{Rect, pos2, vec2};
    use manipulations::{Editor, Label, Overlay};
    let ctx = context();
    let module = description(
        json!({"value":{"label":{"user":"Slope"},"ty":"angle","value":{"angle":0.5},"revision":0,"availability":"enabled","commit":"on_submit"}}),
    );
    let mut editor = Editor::open(&module.instance, &module.root).unwrap();
    let mut other = module.root.clone();
    other.id = NodeId::new("test/other").unwrap();
    let pane = Rect::from_min_size(pos2(320.0, 40.0), vec2(600.0, 240.0));
    let anchor = pane.center();
    let pivot = pane.left_center();
    let labels = [Label { field: &other, pivot, anchor, text: "90°" }, Label { field: &module.root, pivot, anchor, text: "28.65°" }];
    let mut overlay = Overlay::default();
    let grip = Some((anchor, PointerPrecision::Coarse));
    let input = egui::RawInput { screen_rect: Some(pane), focused: true, ..Default::default() };
    raw_frame(&ctx, input, |ui| {
        let response = overlay.show(ui, &module.instance, grip, &labels, Some(&mut editor));
        assert!(response.panel.is_empty());
        let field = response.editor.unwrap();
        assert!(pane.contains_rect(field.rect) && field.rect.left() > anchor.x && field.rect.bottom() < anchor.y);
        assert!(ui.memory(|m| m.has_focus(field.id)));
        assert_eq!(response.values.len(), 1);
        let (id, value) = &response.values[0];
        assert_eq!(id, &other.id);
        let protected = Rect::from_center_size(anchor, egui::Vec2::splat(solidcraft_theme::Tokens::get().space_24 * 2.0));
        assert!(!protected.intersects(field.rect) && !protected.intersects(value.rect) && !field.rect.intersects(value.rect));
        ui.set_clip_rect(Rect::from_center_size(anchor, vec2(24.0, 24.0)));
        let small = overlay.show(ui, &module.instance, grip, &labels, Some(&mut editor));
        assert!(small.editor.is_none() && small.values.is_empty());
        assert_eq!(small.panel, [module.root.id.clone(), other.id.clone()]);
    });
    editor.text = "90".into();
    assert_eq!(editor.intent(&ctx, Phase::Commit).unwrap().act, Act::SetAt { revision: 0, value: ValueData::Angle(std::f64::consts::FRAC_PI_2) });
    assert_eq!(editor.intent(&ctx, Phase::Cancel).unwrap().act, Act::SetAt { revision: 0, value: ValueData::Angle(0.5) });
    let mut changed = module.root.clone();
    let NodeKind::Value(v) = &mut changed.kind else { unreachable!() };
    v.revision += 1;
    assert!(!editor.matches(&module.instance, &changed));
}

#[test]
fn selection_dimensions_edit_one_driver_and_reveal_its_linked_result() {
    use manipulation::{
        Authority, Binding, Datum, EditSession, Frame, ManipulationSet, Motion, Operation,
        selection::{Access, DimensionId, Measurement, Selection, Witness},
    };

    let module = description(
        json!({"value":{"label":{"user":"Depth"},"ty":"length","value":{"length":12.0},"revision":41,"availability":"enabled","commit":"on_release"}}),
    );
    let id = |path: &str| NodeId::new(path).unwrap();
    let mut depth = module.root;
    depth.id = id("test/depth");
    let mut span = depth.clone();
    span.id = id("test/span");
    let NodeKind::Value(v) = &mut span.kind else { panic!() };
    v.value = ValueData::Length(24.0);
    v.availability = Availability::Disabled(Text::User("Linked".into()));
    let bindings = [
        Binding::length(depth.id.clone()),
        Binding { authority: Authority::Linked { driver: depth.id.clone() }, ..Binding::length(span.id.clone()) },
    ];
    let operation = Operation {
        id: id("test/pull"),
        datum: Datum { reference: id("test/base"), frame: Frame::World, origin_mm: [0.0; 3] },
        motion: Motion::Span { length: depth.id.clone(), direction: [0.0, 0.0, 1.0] },
    };
    let fallback = Node {
        id: id("test/fields"),
        kind: NodeKind::Group { purpose: GroupPurpose::Section, label: None, children: vec![depth, span] },
        hints: Hints::default(),
    };
    let canvas = Node {
        id: id("test/canvas"),
        kind: ManipulationSet::new(bindings.to_vec(), vec![operation]).canvas(fallback).unwrap(),
        hints: Hints::default(),
    };
    let NodeKind::Canvas { fallback, .. } = &canvas.kind else { panic!() };
    let NodeKind::Group { children, .. } = &fallback.kind else { panic!() };
    let reports = bindings.each_ref().map(|b| {
        (
            Witness::Edge(id("edge/rim")),
            Measurement { id: DimensionId { owner: id("feature/1"), local: b.field.clone() }, field: Some(b.field.clone()), published: false },
        )
    });
    // Refresh a focused fallback. Its next submit must use the revision
    // of the displayed value, even though focus never changed.
    let mut test = Test::new(number("on_submit"));
    test.d.root = canvas.clone();
    let depth_id = children[0].id.clone();
    test.state.apply_effects(&test.ctx, &[(test.d.instance.clone(), Effect::FocusRequest { node: depth_id.clone(), reason: FocusReason::User })]);
    test.frame(vec![]);
    test.frame(vec![]);
    let NodeKind::Canvas { fallback, .. } = &mut test.d.root.kind else { panic!() };
    let NodeKind::Group { children: refreshed, .. } = &mut fallback.kind else { panic!() };
    let NodeKind::Value(value) = &mut refreshed[0].kind else { panic!() };
    value.revision = 42;
    value.value = ValueData::Length(16.0);
    test.frame(vec![]);
    assert!(test.ctx.memory(|m| m.has_focus(widget_id(&test.d.instance, &depth_id))));
    test.replace_text("21");
    let live = test.intents().into_iter().find(|i| i.phase == Phase::Live).unwrap();
    assert_eq!(live.act, Act::SetAt { revision: 42, value: ValueData::Length(21.0) });
    // The host echoed the preview, but has not ended this attempt.
    let NodeKind::Canvas { fallback, .. } = &mut test.d.root.kind else { panic!() };
    let NodeKind::Group { children: echoed, .. } = &mut fallback.kind else { panic!() };
    let NodeKind::Value(value) = &mut echoed[0].kind else { panic!() };
    value.revision = 43;
    value.value = ValueData::Length(21.0);
    test.frame(vec![]);
    test.frame(key(egui::Key::Enter));
    let commits: Vec<_> = test.intents().into_iter().filter(|i| i.phase == Phase::Commit && matches!(i.act, Act::SetAt { .. })).collect();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].act, Act::SetAt { revision: 42, value: ValueData::Length(21.0) });

    let mut selection = Selection::default();
    let mut dims = selection.collect(&module.instance, &bindings, children, &[], reports.clone()).unwrap();
    assert!(dims.activate(&reports[1].1.id));
    assert!(matches!(dims.access(), Some(Access::Reveal(n)) if std::ptr::eq(n, &children[0])));
    assert!(manipulations::Editor::open(&module.instance, &children[1]).is_none());
    assert!(dims.activate(&reports[0].1.id));
    let Some(Access::Edit(field)) = dims.access() else { panic!() };
    let mut editor = manipulations::Editor::open(&module.instance, field).unwrap();
    editor.text = "18".into();
    let intent = editor.intent(&context(), Phase::Commit).unwrap();
    assert_eq!(intent.act, Act::SetAt { revision: 41, value: ValueData::Length(18.0) });
    let stale = intent.clone();
    let mut session = EditSession::new(module.instance, &canvas, [12.0, 24.0]).unwrap();
    session
        .handle(HostInstance(0), intent, |draft, writes| {
            let [(target, ValueData::Length(n))] = writes else { panic!() };
            assert_eq!(target, &children[0].id);
            *draft = [*n, *n * 2.0];
            Ok(())
        })
        .unwrap();
    assert!(matches!(
        session.handle(HostInstance(0), stale, |_, _| panic!("stale editor wrote twice")),
        Err(solidcraft_ui_intent::Rejection::Stale(_))
    ));
    assert_eq!(session.draft(), &[18.0, 36.0]);
}

/// Reordering a provider or changing DPI cannot change which dimension
/// gets the first lane. A grip is fixed, then the focused editor wins.
#[test]
fn dimension_layout_keeps_the_grip_editor_and_stable_mark_order() {
    use egui::{Id, Rect, pos2, vec2};
    use manipulations::{LabelBox, LabelLayout, Priority};
    for scale in [0.75, 1.0, 1.5, 2.0] {
        let view = Rect::from_min_size(pos2(313., 47.), vec2(390., 260.) * scale);
        let at = view.center();
        let wanted = Rect::from_center_size(at, vec2(70., 18.) * scale);
        let grip = Rect::from_center_size(at, vec2(20., 18.) * scale);
        let make = |n, rank| LabelBox::new(Id::unique(("mark", n)), wanted, rank);
        let mut labels = vec![
            make(1, Priority::Normal),
            make(2, Priority::Placed),
            make(3, Priority::Focused),
            LabelBox::new(Id::unique("grip"), grip, Priority::Grip),
            make(4, Priority::Normal),
        ];
        let mut backwards = labels.clone();
        backwards.reverse();
        let mut layout = LabelLayout::new(view, 2. * scale);
        assert!(layout.arrange(&mut labels).is_empty());
        assert_eq!(labels[3].rect, grip);
        assert!(labels[2].rect.bottom() < grip.top());
        assert!(labels[1].rect.top() > grip.bottom());
        assert!(layout.overflow_rect().is_none());
        for (i, b) in labels.iter().enumerate() {
            assert!(view.contains_rect(b.rect));
            assert!(labels[..i].iter().all(|other| !other.rect.intersects(b.rect)));
        }
        let mut other = LabelLayout::new(view, 2. * scale);
        assert!(other.arrange(&mut backwards).is_empty());
        backwards.reverse();
        assert_eq!(labels, backwards);
    }
}

#[test]
fn dimension_layout_keeps_a_reference_under_the_pointer_while_placing_text() {
    use egui::{Id, Rect, Vec2, pos2, vec2};
    use manipulations::{LabelBox, LabelLayout, Priority};

    let view = Rect::from_min_size(pos2(100., 50.), vec2(400., 300.));
    let target = Rect::from_center_size(view.center(), vec2(70., 18.));
    for priority in [Priority::Normal, Priority::Placed, Priority::Focused] {
        for delta in [vec2(-20., 0.), Vec2::ZERO, vec2(15., 4.)] {
            let mut labels = [
                LabelBox::new(Id::unique("preview"), target.translate(delta), Priority::Preview),
                LabelBox::new(Id::unique("reference"), target, priority),
            ];
            let mut layout = LabelLayout::new(view, 2.);
            assert!(layout.arrange(&mut labels).is_empty());
            assert_eq!(labels[1].rect, target);
            assert!(!labels[0].rect.intersects(target));
        }
    }
}

#[test]
fn dimension_layout_protects_the_actual_overlay_editor_and_preserves_focus() {
    use egui::{Id, Rect, pos2, vec2};
    use manipulations::{Editor, Label, LabelBox, LabelLayout, Overlay, Priority};
    let ctx = context();
    let module = description(
        json!({"value":{"label":{"user":"Width"},"ty":"length","value":{"length":12.0},"revision":0,"availability":"enabled","commit":"on_submit"}}),
    );
    let mut editor = Editor::open(&module.instance, &module.root).unwrap();
    let pane = Rect::from_min_size(pos2(250., 10.), vec2(600., 300.));
    let grip = pane.center();
    let labels = [Label { field: &module.root, pivot: pane.left_center(), anchor: grip, text: "12 mm" }];
    let mut overlay = Overlay::default();
    let mut editor_id = None;
    for _ in 0..2 {
        raw_frame(&ctx, egui::RawInput { screen_rect: Some(pane), focused: true, ..Default::default() }, |ui| {
            let mut layout = LabelLayout::new(ui.clip_rect(), 2.);
            let result =
                overlay.show_with_layout(ui, &module.instance, Some((grip, PointerPrecision::Coarse)), &labels, Some(&mut editor), &mut layout);
            let r = result.editor.unwrap();
            assert!(ui.memory(|m| m.has_focus(r.id)));
            assert_eq!(r.id, *editor_id.get_or_insert(r.id));
            let mut dimensions = [LabelBox::new(Id::unique("pitch"), r.rect, Priority::Placed)];
            assert!(layout.arrange(&mut dimensions).is_empty());
            assert!(!dimensions[0].rect.intersects(r.rect));
            assert!(!dimensions[0].rect.contains(grip));
        });
    }
}

#[test]
fn dimension_layout_exposes_dense_overflow_to_the_keyboard_in_its_own_pane() {
    use egui::{Id, Rect, pos2, vec2};
    use manipulations::{LabelBox, LabelLayout, Priority};
    let ctx = context();
    let pane = Rect::from_min_size(pos2(140., 10.), vec2(370., 240.));
    let preferred = Rect::from_center_size(pane.center(), vec2(92., 18.));
    let mut labels: Vec<_> = (0..60).map(|i| LabelBox::new(Id::unique(("constraint", i)), preferred, Priority::Normal)).collect();
    let mut layout = LabelLayout::new(pane, 2.);
    let hidden = layout.arrange(&mut labels);
    assert!(!hidden.is_empty());
    let button = layout.overflow_rect().unwrap();
    assert!(pane.contains_rect(button));
    for (i, b) in labels.iter().enumerate() {
        if hidden.contains(&i) {
            assert_eq!(b.rect, preferred);
        } else {
            assert!(!b.rect.intersects(button));
        }
    }
    let rows: Vec<_> = hidden.iter().map(|&i| (labels[i].id, format!("Pitch {i}"))).collect();
    let frame = |events, focus| {
        let input = egui::RawInput { screen_rect: Some(pane), events, focused: true, ..Default::default() };
        let mut picked = None;
        raw_frame(&ctx, input, |ui| {
            ui.set_clip_rect(pane);
            let id = ui.make_persistent_id("dimension-overflow");
            if focus {
                ui.memory_mut(|m| m.request_focus(id));
            }
            if let Some(key) = layout.overflow_ui(ui, &rows) {
                picked = Some(key);
            }
        });
        picked
    };
    let _ = frame(vec![], true);
    let _ = frame(key(egui::Key::Enter), false);
    let _ = frame(vec![], false);
    assert!(crate::Menu::any_open(&ctx));
    let selected = frame(key(egui::Key::Enter), false).unwrap();
    assert!(rows.iter().any(|(id, _)| *id == selected));
}

#[test]
fn dimension_layout_does_not_move_invalid_boxes_or_offscreen_grips_into_another_pane() {
    use egui::{Id, Rect, pos2, vec2};
    use manipulations::{LabelBox, LabelLayout, Priority};
    let pane = Rect::from_min_size(pos2(200., 0.), vec2(120., 120.));
    let mut layout = LabelLayout::new(pane, 2.);
    let remote = Rect::from_center_size(pos2(100., 50.), vec2(18., 18.));
    let mut labels =
        [LabelBox::new(Id::unique("offscreen"), remote, Priority::Grip), LabelBox::new(Id::unique("missing"), Rect::NOTHING, Priority::Normal)];
    assert_eq!(layout.arrange(&mut labels), [0, 1]);
    assert_eq!(labels[0].rect, remote);
    assert_eq!(labels[1].rect, Rect::NOTHING);
}
