use super::*;
use std::sync::mpsc::channel;

fn transcript_clipboard_harness(layout: crate::ui_kit::LayoutMode) -> crate::scenario::Harness {
    let mut h = narrow_chat();
    h.app.ui.layout = layout;
    resize_chat(&mut h, 500.0);
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "Transcript clipboard sentinel".into() });
    h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"})).unwrap();
    h.app.run("select.set", json!({"items": [{"type": "body", "name": "Cube"}]})).unwrap();
    h.frames(4);
    h
}

fn transcript_text_position(h: &crate::scenario::Harness) -> egui::Pos2 {
    let mut at = None;
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape
                && text.galley.text() == "Transcript clipboard sentinel"
            {
                at = Some(text.pos + egui::vec2(15.0, 7.0));
            }
        });
    }
    at.expect("the assistant message is visible")
}

fn transcript_click(h: &mut crate::scenario::Harness, pos: egui::Pos2) {
    h.frame_with(vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
    ]);
    h.frame_with(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
}

#[test]
fn transcript_copy_and_cut_do_not_touch_the_cad_clipboard() {
    for layout in [crate::ui_kit::LayoutMode::Docked, crate::ui_kit::LayoutMode::Floating] {
        let mut h = transcript_clipboard_harness(layout);
        let at = transcript_text_position(&h);
        transcript_click(&mut h, at);
        transcript_click(&mut h, at);
        assert!(h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection(), "select real label text");
        assert!(!h.ctx.egui_wants_keyboard_input(), "a selectable label is not a text editor");
        // Moving the mouse away does not transfer the keyboard back to the model.
        h.frame_with(vec![egui::Event::PointerMoved(egui::pos2(500.0, 500.0))]);
        let undo = h.app.session.undo.len();
        h.frame_with(vec![egui::Event::Copy]);
        assert!(h.output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(text) if text == "Transcript")), "copy selected text");
        assert!(h.app.copied_bodies.is_empty(), "{layout:?}: copying text must not copy a CAD body");
        h.frame_with(vec![egui::Event::Cut]);
        assert!(h.app.cut.is_empty(), "{layout:?}: cutting read-only text must not cut a CAD body");
        assert_eq!(h.app.session.undo.len(), undo);
    }
}

#[test]
fn transcript_paste_does_not_insert_a_previously_copied_body() {
    for layout in [crate::ui_kit::LayoutMode::Docked, crate::ui_kit::LayoutMode::Floating] {
        let mut h = transcript_clipboard_harness(layout);
        h.frame_with(vec![egui::Event::Copy]);
        assert!(!h.app.copied_bodies.is_empty(), "prime the real CAD clipboard");
        let at = transcript_text_position(&h);
        transcript_click(&mut h, at);
        transcript_click(&mut h, at);
        let undo = h.app.session.undo.len();
        h.frame_with(vec![egui::Event::Paste("text from another app".into())]);
        assert_eq!(h.app.session.model.state().bodies.len(), 1, "{layout:?}: text paste must not paste CAD geometry");
        assert_eq!(h.app.session.undo.len(), undo);
        // A deliberate click outside the panel returns ownership to CAD.
        transcript_click(&mut h, egui::pos2(700.0, 500.0));
        h.frame_with(vec![egui::Event::Paste("SolidCraft bodies".into())]);
        assert_eq!(h.app.session.model.state().bodies.len(), 2, "{layout:?}: CAD paste still works after returning to the model");
    }
}

#[test]
fn transcript_key_events_do_not_run_cad_shortcuts() {
    for layout in [crate::ui_kit::LayoutMode::Docked, crate::ui_kit::LayoutMode::Floating] {
        let mut h = transcript_clipboard_harness(layout);
        let at = transcript_text_position(&h);
        transcript_click(&mut h, at);
        transcript_click(&mut h, at);
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
        };
        h.frame_with(vec![key(egui::Key::C)]);
        assert!(h.app.copied_bodies.is_empty(), "{layout:?}: key-event copy also belongs to the chat");
        h.frame_with(vec![key(egui::Key::X)]);
        assert!(h.app.cut.is_empty(), "{layout:?}: key-event cut also belongs to the chat");
        assert!(crate::edit_clipboard::copy(&mut h.app));
        h.frame_with(vec![key(egui::Key::V)]);
        assert_eq!(h.app.session.model.state().bodies.len(), 1, "{layout:?}: key-event paste stays out of CAD");
        // A quick tap can have no modifiers held by the end of the frame. It must not
        // fall through to the plain A (Appearance) shortcut while selecting chat text.
        h.frame_with(vec![key(egui::Key::A)]);
        assert!(h.app.dialog.is_none(), "{layout:?}: selecting text must not open Appearance");
    }
}

#[test]
fn transcript_shortcut_ownership_ends_when_the_panel_is_hidden() {
    for hidden in ["closed", "minimized", "disabled"] {
        let mut h = transcript_clipboard_harness(crate::ui_kit::LayoutMode::Floating);
        h.frame_with(vec![egui::Event::Copy]);
        let at = transcript_text_position(&h);
        transcript_click(&mut h, at);
        transcript_click(&mut h, at);
        match hidden {
            "closed" => h.app.agent_chat.open = false,
            "minimized" => {
                h.app.run_panel_command("panel.collapse", &json!({"target":{"type":"instance","id":"assistant"},"collapsed":true})).unwrap();
            }
            _ => h.app.preferences.ai_features = false,
        }
        h.frame_with(vec![egui::Event::Paste("SolidCraft bodies".into())]);
        assert_eq!(h.app.session.model.state().bodies.len(), 2, "{hidden}: the invisible panel must not retain CAD keys");
    }
}

/// `c` is `reference`, or `reference` faded: a window floating inside the app fades its shapes.
fn same_colour(c: egui::Color32, reference: egui::Color32) -> bool {
    let k = f32::from(c.a()) / f32::from(reference.a().max(1));
    c.a() > 0
        && [(c.r(), reference.r()), (c.g(), reference.g()), (c.b(), reference.b())]
            .iter()
            .all(|&(x, y)| (f32::from(x) - f32::from(y) * k).abs() <= 2.0)
}

/// The filled rectangles outlined outside, as text selection marks are, drawn this frame, with
/// their outline colour.
fn outlined_rects(h: &crate::scenario::Harness) -> Vec<(egui::Rect, egui::Color32)> {
    let mut rects = Vec::new();
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Rect(r) = shape
                && r.stroke.width > 0.0
                && r.stroke.color.a() > 0
                && r.fill.a() > 0
                && r.stroke_kind == egui::StrokeKind::Outside
            {
                rects.push((r.rect, r.stroke.color));
            }
        });
    }
    rects
}

/// The transcript's selection highlights (#10676), the outlined rectangles not drawn in `base`:
/// how many, and the outline colour of the one that covers `text`'s first line.
fn transcript_highlights(h: &crate::scenario::Harness, base: &[(egui::Rect, egui::Color32)], text: &str) -> (usize, Option<egui::Color32>) {
    let rects: Vec<_> = outlined_rects(h).into_iter().filter(|r| !base.contains(r)).collect();
    let mut at = None;
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(t) = shape
                && t.galley.text() == text
            {
                at = Some(t.pos + egui::vec2(4.0, 4.0));
            }
        });
    }
    let at = at.unwrap_or_else(|| panic!("{text:?} is drawn"));
    (rects.len(), rects.iter().find(|(r, _)| r.contains(at)).map(|(_, c)| *c))
}

/// #10676: Ctrl+A in the transcript selects every prompt and answer of the conversation, not
/// the one Markdown block the selection was in, and Copy copies them in order as they read.
/// Thoughts and notices are left out; Esc ends it; a focused composer keeps its own Ctrl+A.
#[test]
fn select_all_in_the_transcript_takes_the_whole_conversation() {
    let reply = "# Clipboard test heading\n\nFIRST PARAGRAPH ALPHA. This text belongs to the assistant.\n\nSECOND PARAGRAPH BETA.\n\n- List item one\n- List item two\n\n```text\nCODE BLOCK GAMMA\nsecond code line\n```\n\nFINAL PARAGRAPH OMEGA.";
    let expected = "User:\nMake a plate\n\nAssistant:\nClipboard test heading\n\nFIRST PARAGRAPH ALPHA. This text belongs to the assistant.\n\nSECOND PARAGRAPH BETA.\n\n• List item one\n• List item two\n\nCODE BLOCK GAMMA\nsecond code line\n\nFINAL PARAGRAPH OMEGA.\n\nUser:\nThanks\n\nAssistant:\nTranscript clipboard sentinel";
    let ctrl =
        |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND };
    let copied = |h: &crate::scenario::Harness| {
        h.output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None })
    };
    let layouts =
        [(crate::ui_kit::LayoutMode::Docked, false), (crate::ui_kit::LayoutMode::Floating, false), (crate::ui_kit::LayoutMode::Floating, true)];
    for (dark, (layout, popped)) in [true, false].into_iter().flat_map(|dark| layouts.map(|l| (dark, l))) {
        let mut h = transcript_clipboard_harness(layout);
        // Keep the transcript's historical composer layout while testing selection.
        // The no-agent setup footer has its own dedicated regression (#18763).
        h.app.preferences.agents.push(agents::AgentConfig { id: "test-agent".into(), name: "Test agent".into(), ..Default::default() });
        // The thought is shown open, so the test sees that it is drawn but not highlighted.
        h.app.preferences.agent_thinking_folded = false;
        h.app.preferences.theme = if dark { "dark" } else { "light" }.into();
        h.app.ui.dark = dark;
        if popped {
            h.call("ui.resize", json!({"width": 1600, "height": 1000}));
            h.app.preferences.agent_chat_popped = true;
        }
        // Before the sentinel, so the reply is partly scrolled away above it.
        h.app.agent_chat.items.splice(
            0..0,
            [
                Item::User {
                    text: "Make a plate".into(),
                    image: false,
                    pictures: Vec::new(),
                    context: Context::default(),
                    files: Vec::new(),
                    quotes: Vec::new(),
                },
                Item::Agent { thought: false, text: reply.into() },
                Item::Agent { thought: true, text: "THOUGHT DELTA".into() },
                Item::Notice { text: "NOTICE EPSILON".into(), error: false },
                Item::User {
                    text: "Thanks".into(),
                    image: false,
                    pictures: Vec::new(),
                    context: Context::default(),
                    files: Vec::new(),
                    quotes: Vec::new(),
                },
            ],
        );
        h.frames(4);
        // A double-click selects a word of one block, as in the report.
        let at = transcript_text_position(&h);
        transcript_click(&mut h, at);
        transcript_click(&mut h, at);
        let undo = h.app.session.undo.len();
        let base = outlined_rects(&h);
        h.frame_with(vec![ctrl(egui::Key::A)]);
        assert!(h.app.agent_chat.all_selected, "{layout:?} popped {popped}: Ctrl+A selects the conversation");
        assert!(!h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection(), "the block selection gives way");
        let (after, thought) = transcript_highlights(&h, &base, "THOUGHT DELTA");
        // The prompts and one-block answers in view, and the reply's seven blocks.
        assert!(after >= 9, "{layout:?} popped {popped}: every message block is highlighted ({after})");
        assert!(thought.is_none(), "a thought is not highlighted");
        // The prompt's bubble is filled with the selection colour itself: the outline must show
        // on it, as on the reply's text and code backgrounds, in either theme.
        let t = solidcraft_theme::Tokens::get();
        assert_eq!(h.ctx.style_of(h.ctx.theme()).visuals.dark_mode, dark, "the theme took effect");
        for text in ["Thanks", "Transcript clipboard sentinel", "FINAL PARAGRAPH OMEGA.", "CODE BLOCK GAMMA\nsecond code line"] {
            let outline = transcript_highlights(&h, &base, text).1.unwrap_or_else(|| panic!("{text:?} is highlighted"));
            for (name, under) in [("bubble", t.accent_soft), ("panel", t.panel), ("dialog body", t.dialog_body), ("code", t.field)] {
                assert!(
                    !same_colour(outline, under),
                    "dark {dark} {layout:?} popped {popped}: {text:?} outline {outline:?} vanishes on the {name} {under:?}"
                );
            }
        }
        h.frame_with(vec![egui::Event::Copy]);
        assert_eq!(copied(&h).as_deref(), Some(expected), "{layout:?} popped {popped}: Copy takes the whole conversation");
        assert!(h.app.copied_bodies.is_empty(), "the CAD body is not copied");
        assert!(h.app.dialog.is_none(), "Ctrl+A opens nothing in CAD");
        assert_eq!(h.app.session.undo.len(), undo);
        h.frame_with(vec![ctrl(egui::Key::A)]);
        assert!(h.app.agent_chat.all_selected, "still selected");
        h.frame_with(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(!h.app.agent_chat.all_selected, "Esc ends it");
        assert_eq!(transcript_highlights(&h, &base, "THOUGHT DELTA").0, 0, "and its highlight");
        // An ordinary selection works again afterwards.
        h.frame_with(vec![ctrl(egui::Key::A)]);
        assert!(h.app.agent_chat.all_selected);
        transcript_click(&mut h, at);
        transcript_click(&mut h, at);
        assert!(!h.app.agent_chat.all_selected, "a click ends it");
        h.frame_with(vec![egui::Event::Copy]);
        // (The clicks follow the earlier double-click at once: a word or the block, as egui counts them.)
        let part = copied(&h).unwrap_or_default();
        assert!(!part.is_empty() && "Transcript clipboard sentinel".contains(&part), "a block selection copies only itself: {part:?}");
        // The composer keeps its own Select All.
        h.app.agent_chat.input = "draft".into();
        h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("sc_agent_chat_input")));
        h.frame();
        h.frame_with(vec![ctrl(egui::Key::A)]);
        assert!(!h.app.agent_chat.all_selected, "{layout:?} popped {popped}: Ctrl+A in the composer selects only the draft");
    }
}

fn chat() -> AgentChat {
    let mut c = AgentChat::default();
    c.state = Some(State::Ready);
    c
}

#[cfg(not(target_arch = "wasm32"))]
fn app_with_discovered_login() -> SolveApp {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.detection = Some(discover::Detection {
        found: vec![discover::Found {
            id: "qwen",
            name: "Qwen Code",
            argv: vec!["qwen".into(), "--acp".into()],
            version: None,
            login: discover::Login::LooksLoggedIn,
            problem: None,
            install: "npm install -g @qwen-code/qwen-code",
        }],
        ..Default::default()
    });
    app.agent_chat.running_id = "qwen".into();
    app
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn removing_a_discovered_agent_survives_refresh_and_preferences_roundtrip() {
    let mut app = app_with_discovered_login();
    app.agent_chat.running_id.clear();
    app.preferences.agent_default = "qwen".into();
    app.preferences.agent_last = "qwen".into();
    app.preferences.agents.push(agents::AgentConfig { id: "other".into(), name: "Other agent".into(), ..Default::default() });
    settings::remove_agent(&mut app, "qwen");
    assert_eq!(agents::entries(&app).into_iter().map(|e| e.id).collect::<Vec<_>>(), ["other"]);
    assert!(app.preferences.agent_default.is_empty() && app.preferences.agent_last.is_empty());
    let stored = serde_json::to_value(&app.preferences).unwrap();
    app.preferences = serde_json::from_value(stored).unwrap();
    // A fresh discovery result must still respect the persisted removal.
    app.agent_chat.detection = app_with_discovered_login().agent_chat.detection.take();
    assert_eq!(agents::current(&app).unwrap().id, "other");
    assert!(app.preferences.agent_hidden_discovered.contains("qwen"));
    app.preferences.agent_hidden_discovered.clear();
    assert!(agents::entries(&app).iter().any(|e| e.id == "qwen"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn agent_login_file_does_not_claim_a_verified_sign_in() {
    let app = app_with_discovered_login();
    assert_eq!(agents::current(&app).unwrap().login, "login_found");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn agent_login_follows_chat_authentication_results() {
    let mut app = app_with_discovered_login();
    app.preferences.agents.push(agents::AgentConfig { id: "other".into(), name: "Other agent".into(), ..Default::default() });
    app.agent_chat.on_event(Event::AuthRequired { methods: vec![] });
    assert_eq!(agents::current(&app).unwrap().login, "signed_out");
    assert_eq!(agents::entries(&app).iter().find(|e| e.id == "other").unwrap().login, "");
    app.agent_chat.settings.tests.insert("qwen".into(), settings::Test::Done(Err(backend::TestError::AuthRequired)));
    app.agent_chat.on_event(Event::Ready { agent: "Qwen Code".into(), images: false });
    assert_eq!(agents::current(&app).unwrap().login, "signed_in");
    assert!(!app.agent_chat.settings.tests.contains_key("qwen"), "a newer chat clears the stale test error");
    app.agent_chat.on_event(Event::AuthRequired { methods: vec![] });
    assert_eq!(agents::current(&app).unwrap().login, "signed_out");
}

#[cfg(unix)]
#[test]
fn agent_login_test_results_override_discovery() {
    // A real local ACP subprocess: initialize succeeds, session/new rejects the expired login.
    let script = r#"
read -r initialize
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"name":"fake","version":"1"}}}'
read -r session
printf '%s\n' '{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"credentials expired"}}'
while IFS= read -r line; do :; done
"#;
    let argv = vec!["sh".into(), "-c".into(), script.into()];
    let result = acp_client::test_agent(&argv, &solidcraft_engine::io::vfs::temp_dir());
    assert_eq!(result, Err(backend::TestError::AuthRequired), "keep the protocol error, not translated text");
    let mut app = app_with_discovered_login();
    let complete = |app: &mut SolveApp, result| {
        let (tx, rx) = channel();
        app.agent_chat.settings.tests.insert("qwen".into(), settings::Test::Running(rx));
        tx.send(result).unwrap();
        frame(app);
    };
    complete(&mut app, result);
    assert_eq!(agents::current(&app).unwrap().login, "signed_out");
    complete(&mut app, Err(backend::TestError::Other("connection failed".into())));
    assert_eq!(agents::current(&app).unwrap().login, "signed_out", "transport errors aren't login evidence");
    let success = script.replace(r#""error":{"code":-32000,"message":"credentials expired"}"#, r#""result":{"sessionId":"test"}"#);
    let result = acp_client::test_agent(&["sh".into(), "-c".into(), success], &solidcraft_engine::io::vfs::temp_dir());
    assert!(result.is_ok(), "{result:?}");
    complete(&mut app, result);
    assert_eq!(agents::current(&app).unwrap().login, "signed_in");
    complete(&mut app, Err(backend::TestError::Other("connection failed".into())));
    assert_eq!(agents::current(&app).unwrap().login, "signed_in");
    app.agent_chat.on_event(Event::AuthRequired { methods: vec![] });
    frame(&mut app);
    assert_eq!(agents::current(&app).unwrap().login, "signed_out", "an old test cannot overwrite newer chat evidence");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn agent_login_refresh_returns_to_unverified_discovery() {
    let mut app = app_with_discovered_login();
    app.agent_chat.on_event(Event::AuthRequired { methods: vec![] });
    app.agent_chat.settings.tests.insert("qwen".into(), settings::Test::Done(Err(backend::TestError::AuthRequired)));
    let (tx, rx) = channel();
    app.agent_chat.detecting = Some(rx);
    tx.send(app.agent_chat.detection.clone().unwrap()).unwrap();
    frame(&mut app);
    assert_eq!(agents::current(&app).unwrap().login, "login_found");
    assert!(!app.agent_chat.settings.tests.contains_key("qwen"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_sign_in_proven_in_one_tab_holds_in_every_tab() {
    // #9293: discovery found no login file before the user signed in from the panel. The chat's
    // proof of the sign-in belongs to the window, so a new tab doesn't ask for it again.
    let mut app = app_with_discovered_login();
    if let Some(d) = app.agent_chat.detection.as_mut() {
        d.found[0].login = discover::Login::NotLoggedIn;
    }
    assert_eq!(assistant_mark(&app), AssistantMark::NeedsAuth);
    app.agent_chat.on_event(Event::Ready { agent: "Qwen Code".into(), images: false });
    assert_eq!(agents::current(&app).unwrap().login, "signed_in");

    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert_eq!(app.agent_chat.state(), State::Off, "a new tab starts its own conversation");
    assert_eq!(agents::current(&app).unwrap().login, "signed_in");
    assert_eq!(assistant_mark(&app), AssistantMark::Ready, "no sign-in mark in the new tab");

    // Evidence from the new tab is the newest, also back in the first one.
    app.agent_chat.running_id = "qwen".into();
    app.agent_chat.on_event(Event::AuthRequired { methods: vec![] });
    crate::documents::switch(&mut app, 0);
    assert_eq!(agents::current(&app).unwrap().login, "signed_out");
    app.agent_chat.on_event(Event::Ready { agent: "Qwen Code".into(), images: false });

    // A replacement design starts a fresh conversation, not a fresh sign-in.
    crate::documents::reset_chat(&mut app);
    assert_eq!(agents::current(&app).unwrap().login, "signed_in");
    crate::documents::close(&mut app, 0, true);
    assert_eq!(agents::current(&app).unwrap().login, "signed_in", "closing a tab keeps the window's evidence");
}

#[test]
fn streamed_text_joins_and_tool_updates_change_their_call() {
    let mut c = chat();
    for e in [
        Event::Text { thought: false, text: "Mak".into() },
        Event::Text { thought: false, text: "ing a box".into() },
        Event::Tool {
            id: "t".into(),
            title: Some("batch".into()),
            kind: Some("other".into()),
            status: Some(ToolStatus::Pending),
            input: None,
            output: None,
        },
        Event::Tool { id: "t".into(), title: None, kind: None, status: Some(ToolStatus::Completed), input: None, output: Some("ok".into()) },
    ] {
        c.on_event(e);
    }
    assert_eq!(c.items.len(), 2);
    assert!(matches!(&c.items[0], Item::Agent { text, .. } if text == "Making a box"));
    assert!(matches!(&c.items[1], Item::Tool { title, status: Some(ToolStatus::Completed), output: Some(o), .. } if title == "batch" && o == "ok"));
}

#[test]
fn a_sign_in_request_keeps_the_question_for_after_the_login() {
    let mut c = chat();
    c.last = Some(("make a cube".into(), false, None, vec![attach::Attachment::imported("motor.step".into())], "make a cube".into()));
    c.state = Some(State::Busy);
    assert!(c.on_event(Event::TurnEnded { reason: "auth".into() }).is_some());
    c.on_event(Event::AuthRequired { methods: vec![] });
    assert_eq!(c.state(), State::NeedsAuth);
    let (text, image, _, files, _) = c.queued.clone().expect("queued for after the login");
    assert_eq!((text.words.as_str(), image), ("make a cube", false));
    assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["motor.step"], "its files go again too");
}

#[test]
fn a_plan_update_replaces_the_turns_plan() {
    let mut c = chat();
    c.push(Item::User { text: "go".into(), image: false, pictures: Vec::new(), files: Vec::new(), context: Context::default(), quotes: Vec::new() });
    c.on_event(Event::Plan(vec![("a".into(), "pending".into())]));
    c.on_event(Event::Text { thought: false, text: "working".into() });
    c.on_event(Event::Plan(vec![("a".into(), "completed".into())]));
    let plans: Vec<_> = c.items.iter().filter(|i| matches!(i, Item::Plan(_))).collect();
    assert_eq!(plans.len(), 1);
    assert!(matches!(plans[0], Item::Plan(p) if p[0].1 == "completed"));
}

#[test]
fn a_permission_is_answered_once() {
    let mut c = chat();
    let opts = vec![PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() }];
    c.push(Item::Permission { key: 5, title: "batch".into(), options: opts, answer: None, plan: None });
    assert_eq!(c.waiting(), 1);
    c.answer(0, Some("allow"));
    c.answer(0, None);
    assert!(matches!(&c.items[0], Item::Permission { answer: Some(a), .. } if a == "Allow"));
    assert_eq!(c.waiting(), 0);
}

/// An app with the chat's endpoint wired to a channel the test feeds, and a message in progress.
fn app_in_a_turn() -> (SolveApp, Sender<ControlRequest>) {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    // The default mode: modelling runs, files ask.
    assert_eq!(app.preferences.ai_permissions, agents::Mode::Edits);
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.agent_chat.state = Some(State::Busy);
    start_turn(&mut app, "two boxes".into(), false, None, Vec::new());
    (app, tx)
}

fn ask(tx: &Sender<ControlRequest>, method: &str, params: Value) -> Receiver<Value> {
    let (req, rx) = ControlRequest::new(method, params);
    tx.send(req).unwrap();
    rx
}

fn frame(app: &mut SolveApp) {
    let ctx = crate::fonts::test_context();
    poll(app, &ctx);
    app.drain_control(&ctx);
}

fn boxed(x: f64) -> Value {
    json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}})
}

/// The chat judges each request by the running agent's kind: an endpoint's model (or an agent not
/// known) is asked about files, a file parameter or text that reads as a path; an agent program
/// (ACP), which has the machine already, is not.
#[test]
fn files_ask_an_endpoint_but_not_an_agent_program() {
    let path_text = json!({"command": "solid.box", "params": {"name": "/home/u/Documents/secret.png"}});
    let file_param = json!({"command": "solid.box", "params": {"file": "/home/u/Documents/secret.png"}});
    let save = json!({"command": "file.save_as", "params": {"path": "/home/u/Documents/part.sc"}});
    let mut cases = Vec::new();
    for request in [path_text, file_param, save] {
        cases.push((None, request.clone(), true));
        cases.push((Some(agents::Kind::Api), request.clone(), true));
        cases.push((Some(agents::Kind::Anthropic), request.clone(), true));
        cases.push((Some(agents::Kind::Acp), request, false));
    }
    for (kind, request, asks) in cases {
        let (mut app, tx) = app_in_a_turn();
        app.agent_chat.running_kind = kind;
        let _reply = ask(&tx, "engine.execute", request.clone());
        pump_tools(&mut app);
        assert_eq!(!app.agent_chat.held.is_empty(), asks, "{kind:?} {request}");
        assert_eq!(app.chat_jobs.held.is_empty(), asks, "{kind:?} {request}");
    }
}

/// A backend that sends its tool calls itself, as an endpoint's does; it is on this call.
#[derive(Clone, Default)]
struct OwnCalls {
    call: Arc<std::sync::atomic::AtomicU64>,
    left_behind: Arc<std::sync::Mutex<std::collections::BTreeSet<u64>>>,
}

impl OwnCalls {
    fn on(call: u64) -> Self {
        Self { call: Arc::new(call.into()), ..Self::default() }
    }
}

impl ChatBackend for OwnCalls {
    fn poll(&mut self) -> Vec<Event> {
        Vec::new()
    }
    fn prompt(&mut self, _: &[PromptPart]) {}
    fn cancel(&mut self) {}
    fn new_session(&mut self) {}
    fn answer_permission(&mut self, _: u64, _: Option<&str>) {}
    fn authenticate(&mut self, _: &str) {}
    fn tool_call(&self) -> Option<u64> {
        Some(self.call.load(std::sync::atomic::Ordering::SeqCst))
    }
    fn call_left_behind(&self, call: u64) -> bool {
        self.left_behind.lock().unwrap().contains(&call)
    }
    fn shutdown(&mut self, _: bool) {}
}

/// What one request of the chat's tools answers.
fn answered(app: &mut SolveApp, tx: &Sender<ControlRequest>, command: Value) -> Value {
    let reply = ask(tx, "engine.execute", command);
    frame(app);
    reply.try_recv().unwrap_or_else(|_| json!({"waiting": app.agent_chat.waiting()}))
}

fn restore(checkpoint: &Value) -> Value {
    json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": checkpoint}})
}

/// A message whose endpoint runs a script that took its checkpoint and made `steps` boxes; the
/// backend with the number of the call it is on, and that checkpoint.
fn app_in_a_script(steps: usize) -> (SolveApp, Sender<ControlRequest>, OwnCalls, Value) {
    let (mut app, tx) = app_in_a_turn();
    let call = OwnCalls::on(1);
    app.agent_chat.backend = Some(Box::new(call.clone()));
    app.agent_chat.running_kind = Some(agents::Kind::Api);
    app.preferences.ai_permissions = agents::Mode::All;
    let taken = answered(&mut app, &tx, json!({"command": "edit.checkpoint", "params": {}}))["result"]["checkpoint"].clone();
    assert!(taken.is_u64(), "{taken}");
    for i in 0..steps {
        assert_eq!(answered(&mut app, &tx, boxed(20.0 * i as f64))["ok"], true);
    }
    assert_eq!(app.session.doc.features.len(), steps);
    (app, tx, call, taken)
}

fn notices(app: &SolveApp) -> Vec<&str> {
    app.agent_chat.items.iter().filter_map(|i| if let Item::Notice { text, .. } = i { Some(text.as_str()) } else { None }).collect()
}

/// #39579: after Stop (or Send now) the script an endpoint's model was running undoes its steps,
/// without a question in any mode, "ask for everything" too, and the chat says how many.
#[test]
fn a_stopped_script_goes_back_and_the_chat_says_so() {
    for mode in [agents::Mode::Ask, agents::Mode::Edits, agents::Mode::All] {
        for (steps, steering, said) in [(1, false, "Stopped, 1 step undone"), (3, true, "Stopped, 3 steps undone")] {
            let (mut app, tx, _, taken) = app_in_a_script(steps);
            app.preferences.ai_permissions = mode;
            cancel(&mut app);
            app.agent_chat.steering = steering;
            app.agent_chat.stopped = !steering;
            let back = answered(&mut app, &tx, restore(&taken));
            assert_eq!(back["ok"], true, "{mode:?}: {back}");
            assert_eq!(app.agent_chat.waiting(), 0, "{mode:?}: nothing asks after Stop");
            assert!(app.session.doc.features.is_empty(), "{mode:?}: the steps are undone");
            assert_eq!(notices(&app), [said], "{mode:?}");
            end_turn(&mut app);
            assert_eq!(notices(&app), [said], "{mode:?}: said once");
        }
    }
}

/// Between Stop and the end of the message nothing but the running call's own way back changes the
/// design or asks: no command, no batch, no other checkpoint, and not that one for a later call.
#[test]
fn a_stopped_script_can_run_nothing_else() {
    for mode in [agents::Mode::Ask, agents::Mode::Edits, agents::Mode::All] {
        let (mut app, tx, call, taken) = app_in_a_script(1);
        // One the script takes itself as it goes is not the one it began with.
        let later = answered(&mut app, &tx, json!({"command": "edit.checkpoint", "params": {}}))["result"]["checkpoint"].clone();
        assert_ne!(later, taken);
        app.preferences.ai_permissions = mode;
        cancel(&mut app);
        let design = app.session.doc.clone();
        let mut kept = restore(&taken);
        kept["params"]["keep"] = json!(true);
        for command in [
            boxed(40.0),
            json!({"command": "edit.undo"}),
            json!({"command": "file.save_as", "params": {"path": "/home/u/Documents/part.sc"}}),
            restore(&later),
            restore(&json!(taken.as_u64().unwrap() + 1000)),
            kept,
        ] {
            let refused = answered(&mut app, &tx, command.clone());
            assert!(refused["error"].as_str().is_some_and(|e| e.starts_with(solidcraft_control::NOT_RUN)), "{mode:?} {command}: {refused}");
        }
        let batch = ask(&tx, "engine.batch", json!({"commands": [boxed(60.0), restore(&taken)]}));
        frame(&mut app);
        assert_eq!(batch.try_recv().unwrap()["ok"], false, "{mode:?}");
        call.call.store(2, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(answered(&mut app, &tx, restore(&taken))["ok"], false, "{mode:?}: another call");
        call.call.store(1, std::sync::atomic::Ordering::SeqCst);
        assert!(Arc::ptr_eq(&app.session.doc, &design), "{mode:?}: the design is as it was");
        assert_eq!(app.agent_chat.waiting(), 0, "{mode:?}: nothing asks after Stop");
        assert_eq!(answered(&mut app, &tx, restore(&taken))["ok"], true, "{mode:?}: its own way back is still open");
        // Once: the same request again is nobody's.
        app.run("solid.box", boxed(80.0)["params"].clone()).unwrap();
        assert_eq!(answered(&mut app, &tx, restore(&taken))["ok"], false, "{mode:?}: a second time");
        assert_eq!(app.session.doc.features.len(), 1, "{mode:?}");
    }
}

/// Each design numbers its own checkpoints: the script's number on another design, which has one
/// of that number, takes nothing back there.
#[test]
fn a_stopped_script_cannot_go_back_in_another_design() {
    let (mut app, tx, _, taken) = app_in_a_script(1);
    cancel(&mut app);
    let mut other = solidcraft_engine_app::session();
    while other.checkpoint() < taken.as_u64().unwrap() {}
    other.execute("solid.box", &boxed(0.0)["params"]).unwrap();
    let own = std::mem::replace(&mut app.session, other);
    let back = answered(&mut app, &tx, restore(&taken));
    assert_eq!(back["ok"], false, "{back}");
    assert_eq!(app.session.doc.features.len(), 1, "the other design keeps its box");
    app.session = own;
    assert_eq!(answered(&mut app, &tx, restore(&taken))["ok"], true, "its own design still goes back");
    assert!(app.session.doc.features.is_empty());
}

/// A step that computed past the wait after Stop: the script asks to go back only once the next
/// message runs, or was stopped too. It is refused in every mode; what was made since stays.
#[test]
fn a_script_left_behind_cannot_go_back_in_a_later_message() {
    for mode in [agents::Mode::Ask, agents::Mode::Edits, agents::Mode::All] {
        for stopped in [false, true] {
            let (mut app, tx, call, taken) = app_in_a_script(1);
            cancel(&mut app);
            call.left_behind.lock().unwrap().insert(1);
            end_turn(&mut app);
            app.preferences.ai_permissions = mode;
            app.agent_chat.stopped = false;
            app.agent_chat.state = Some(State::Busy);
            start_turn(&mut app, "another box".into(), false, None, Vec::new());
            app.run("solid.box", boxed(100.0)["params"].clone()).unwrap();
            if stopped {
                cancel(&mut app);
            }
            let late = answered(&mut app, &tx, restore(&taken));
            assert!(late["error"].as_str().is_some_and(|e| e.starts_with(solidcraft_control::NOT_RUN)), "{mode:?} {stopped}: {late}");
            assert_eq!(app.session.doc.features.len(), 2, "{mode:?} {stopped}");
            assert_eq!(app.agent_chat.waiting(), 0, "{mode:?} {stopped}: nothing asks");
        }
    }
}

/// A call whose time was over, in a message that goes on: it still goes back, unless the user
/// changed the design meanwhile.
#[test]
fn a_script_past_its_time_goes_back_unless_the_user_changed_the_design() {
    for changed in [false, true] {
        let (mut app, tx, call, taken) = app_in_a_script(1);
        call.left_behind.lock().unwrap().insert(1);
        call.call.store(2, std::sync::atomic::Ordering::SeqCst);
        if changed {
            app.run("solid.box", boxed(100.0)["params"].clone()).unwrap();
        }
        assert_eq!(answered(&mut app, &tx, restore(&taken))["ok"], !changed);
        assert_eq!(app.session.doc.features.len(), if changed { 2 } else { 0 });
    }
}

/// [`app_in_a_script`] as `run_script`, a batch and a dry run do it (#40374): the call holds its
/// checkpoints, here `count` of them (Conjure holds one around a batch's), then makes two boxes.
fn app_in_a_call_that_holds(count: usize) -> (SolveApp, Sender<ControlRequest>, Vec<Value>) {
    let (mut app, tx, call, _) = app_in_a_script(0);
    call.call.store(2, std::sync::atomic::Ordering::SeqCst);
    for id in held(&app.session) {
        app.session.drop_checkpoint(id);
    }
    let hold = json!({"command": "edit.checkpoint", "params": {"internal": true, "held": true}});
    let taken: Vec<Value> = (0..count).map(|_| answered(&mut app, &tx, hold.clone())["result"]["checkpoint"].clone()).collect();
    for x in [0.0, 20.0] {
        assert_eq!(answered(&mut app, &tx, boxed(x))["ok"], true);
    }
    assert_eq!(held(&app.session).len(), count, "{taken:?}");
    (app, tx, taken)
}

/// Stop in the middle of a script, a batch or a dry run goes back to the checkpoint the call holds,
/// and none stays held: not Conjure's own around a batch's either.
#[test]
fn a_stopped_call_goes_back_to_the_checkpoint_it_holds() {
    for count in [1, 2] {
        let (mut app, tx, taken) = app_in_a_call_that_holds(count);
        cancel(&mut app);
        let (own, around) = taken.split_last().unwrap();
        let back = answered(&mut app, &tx, restore(own));
        assert_eq!(back["ok"], true, "{count}: {back}");
        assert!(app.session.doc.features.is_empty(), "{count}: the steps are undone");
        for id in around {
            let mut forget = restore(id);
            forget["params"]["forget"] = json!(true);
            let forgot = answered(&mut app, &tx, forget);
            assert_eq!(forgot["ok"], true, "{count}: {forgot}");
        }
        assert_eq!(held(&app.session), Vec::<u64>::new(), "{count}");
        end_turn(&mut app);
        assert_eq!(notices(&app), ["Stopped, 2 steps undone"], "{count}");
    }
}

/// The user changed the design meanwhile: the call can't go back, so it lets go of its checkpoint,
/// and the chat still says that the steps stay, once.
#[test]
fn a_stopped_call_that_cannot_go_back_holds_nothing_on() {
    let (mut app, tx, taken) = app_in_a_call_that_holds(1);
    app.run("solid.box", boxed(100.0)["params"].clone()).unwrap();
    cancel(&mut app);
    let mut back = restore(&taken[0]);
    assert_eq!(answered(&mut app, &tx, back.clone())["ok"], false);
    back["params"]["forget"] = json!(true);
    assert_eq!(answered(&mut app, &tx, back)["ok"], true);
    assert_eq!(app.session.doc.features.len(), 3, "the user's box and the steps stay");
    assert_eq!(held(&app.session), Vec::<u64>::new());
    end_turn(&mut app);
    assert_eq!(notices(&app), ["Stopped. You changed the design in the meantime, so the steps already done stay in it."]);
}

/// A checkpoint of the user's own, taken before the script, is not the script's to go back to.
#[test]
fn a_stopped_script_cannot_go_back_to_the_users_checkpoint() {
    let (mut app, tx) = app_in_a_turn();
    let users = app.run("edit.checkpoint", json!({})).unwrap()["checkpoint"].clone();
    app.agent_chat.backend = Some(Box::new(OwnCalls::on(1)));
    app.agent_chat.running_kind = Some(agents::Kind::Api);
    app.preferences.ai_permissions = agents::Mode::All;
    assert_eq!(answered(&mut app, &tx, boxed(0.0))["ok"], true);
    cancel(&mut app);
    assert_eq!(answered(&mut app, &tx, restore(&users))["ok"], false);
    assert_eq!(app.session.doc.features.len(), 1);
}

/// The user changed the design while the script ran, before its last step or after it: going back
/// would take that change too, so the steps stay and the chat says why.
#[test]
fn a_stopped_script_leaves_its_steps_when_the_user_changed_the_design() {
    for before_its_last_step in [true, false] {
        let (mut app, tx, _, taken) = app_in_a_script(1);
        app.run("solid.box", boxed(100.0)["params"].clone()).unwrap();
        if before_its_last_step {
            assert_eq!(answered(&mut app, &tx, boxed(40.0))["ok"], true);
        }
        let features = app.session.doc.features.len();
        cancel(&mut app);
        let back = answered(&mut app, &tx, restore(&taken));
        assert_eq!(back["ok"], false, "{back}");
        assert_eq!(app.session.doc.features.len(), features, "the user's box and the steps stay");
        end_turn(&mut app);
        assert_eq!(notices(&app), ["Stopped. You changed the design in the meantime, so the steps already done stay in it."]);
    }
    // Changed after the way back was let through and before it ran: the engine refuses it.
    let (mut app, tx, _, taken) = app_in_a_script(1);
    cancel(&mut app);
    let back = ask(&tx, "engine.execute", restore(&taken));
    pump_tools(&mut app);
    app.run("solid.box", boxed(100.0)["params"].clone()).unwrap();
    frame(&mut app);
    let back = back.try_recv().unwrap();
    assert!(back["ok"] == false && back["error"].as_str().is_some_and(|e| e.contains("changed in the meantime")), "{back}");
    assert_eq!(app.session.doc.features.len(), 2);
    end_turn(&mut app);
    assert_eq!(notices(&app), ["Stopped. You changed the design in the meantime, so the steps already done stay in it."]);
}

/// The checkpoints `session` holds.
fn held(session: &solidcraft_engine::Session) -> Vec<u64> {
    session.checkpoints().collect()
}

/// Two tabs, each with a box and a checkpoint of the user's under the same number; the first is
/// shown and an endpoint's model is on its first call. Also the second's `document_id`.
fn app_with_two_tabs_in_a_call(shared: bool) -> (SolveApp, Sender<ControlRequest>, egui::Context, OwnCalls, String) {
    let (mut app, _script, ctx) = app_with_script();
    app.preferences.agent_shared_session = shared;
    app.preferences.ai_permissions = agents::Mode::All;
    let mut second = solidcraft_engine_app::session();
    second.execute("solid.box", &boxed(0.0)["params"]).unwrap();
    second.checkpoint();
    let id = second.document_id.clone();
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    app.session.checkpoint();
    crate::documents::open_tab(&mut app, second).unwrap();
    crate::documents::switch(&mut app, 0);
    assert_ne!(app.session.document_id, id);
    let (tx, rx) = channel();
    let call = OwnCalls::on(1);
    app.agent_chat.tools_rx = Some(rx);
    app.agent_chat.backend = Some(Box::new(call.clone()));
    app.agent_chat.running_kind = Some(agents::Kind::Api);
    app.agent_chat.state = Some(State::Busy);
    start_turn(&mut app, "work in both".into(), false, None, Vec::new());
    (app, tx, ctx, call, id)
}

/// One conversation for all tabs: a script that shows another tab, with or without a checkpoint of
/// its own, is never tied to that design's checkpoints. After Stop they are neither gone back to
/// nor forgotten, and its own way back is still open.
#[test]
fn a_script_that_shows_another_tab_cannot_go_back_there() {
    for took_one in [true, false] {
        let (mut app, tx, ctx, _, second) = app_with_two_tabs_in_a_call(true);
        let first = app.session.document_id.clone();
        let mut own = None;
        if took_one {
            let taken = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "edit.checkpoint", "params": {}}));
            own = taken["result"]["checkpoint"].as_u64();
            assert!(own.is_some(), "{taken}");
            assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(20.0))["ok"], true);
        }
        let shown = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "document.activate", "params": {"document_id": second}}));
        assert_eq!(shown["ok"], true, "{shown}");
        assert_eq!(app.session.document_id, second);
        // The other design has a checkpoint of the call's number too, which is the user's.
        while held(&app.session).last() < own.as_ref() {
            app.session.checkpoint();
        }
        let (design, checkpoints) = (app.session.doc.clone(), held(&app.session));
        assert!(!checkpoints.is_empty());
        cancel(&mut app);
        for id in checkpoints.iter().rev() {
            for forget in [false, true] {
                let mut back = restore(&json!(id));
                back["params"]["forget"] = json!(forget);
                let refused = chat_tool(&mut app, &tx, &ctx, "engine.execute", back.clone());
                assert!(refused["error"].as_str().is_some_and(|e| e.starts_with(solidcraft_control::NOT_RUN)), "{took_one} {back}: {refused}");
            }
        }
        assert!(Arc::ptr_eq(&app.session.doc, &design), "{took_one}: the other design is as it was");
        assert_eq!(held(&app.session), checkpoints, "{took_one}");
        if let Some(own) = own {
            let mut back = restore(&json!(own));
            back["document"] = json!(first);
            let back = chat_tool(&mut app, &tx, &ctx, "engine.execute", back);
            assert_eq!(back["ok"], true, "its own design still goes back: {back}");
            crate::documents::switch(&mut app, 0);
            assert_eq!(app.session.doc.features.len(), 1);
        }
    }
}

/// Each tab with its own conversation: a stopped script that names another tab's design forgets
/// and restores nothing there.
#[test]
fn a_stopped_script_cannot_forget_another_tabs_checkpoint() {
    let (mut app, tx, ctx, _, second) = app_with_two_tabs_in_a_call(false);
    let taken = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "edit.checkpoint", "params": {}}))["result"]["checkpoint"].clone();
    let other = |app: &mut SolveApp| held(&app.docs.slot_mut(1).unwrap().session);
    let slot = app.docs.slot_mut(1).unwrap();
    while slot.session.checkpoint() < taken.as_u64().unwrap() {}
    let checkpoints = other(&mut app);
    cancel(&mut app);
    for forget in [true, false] {
        let mut back = restore(&taken);
        back["params"]["forget"] = json!(forget);
        back["document"] = json!(second);
        let refused = chat_tool(&mut app, &tx, &ctx, "engine.execute", back);
        assert_eq!(refused["ok"], false, "{forget}: {refused}");
        assert_eq!(other(&mut app), checkpoints, "{forget}");
    }
}

/// Each tab with its own conversation: the steps a stopped script made in another tab's design stay
/// there, and the chat says so, once.
#[test]
fn a_stopped_script_says_that_its_steps_stay_in_another_tab() {
    let (mut app, tx, ctx, _, second) = app_with_two_tabs_in_a_call(false);
    let there = |mut request: Value| {
        request["document"] = json!(second);
        request
    };
    let taken = chat_tool(&mut app, &tx, &ctx, "engine.execute", there(json!({"command": "edit.checkpoint", "params": {}})));
    let taken = taken["result"]["checkpoint"].clone();
    assert!(taken.is_u64(), "{taken}");
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", there(boxed(20.0)))["ok"], true);
    cancel(&mut app);
    for _ in 0..2 {
        assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", there(restore(&taken)))["ok"], false);
    }
    assert_eq!(app.docs.slot_mut(1).unwrap().session.doc.features.len(), 2, "its step stays");
    end_turn(&mut app);
    assert_eq!(notices(&app), ["Stopped. Any steps already done in the other tab's design stay in it."]);
}

/// A new design started by the script takes its checkpoint along: Stop goes back to the design
/// before it.
#[test]
fn a_stopped_script_goes_back_over_a_new_design() {
    let (mut app, tx, _, taken) = app_in_a_script(1);
    let ctx = crate::fonts::test_context();
    // With unsaved changes the new design would open beside it.
    app.session.mark_saved();
    let new = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.new", "params": {}}));
    assert_eq!(new["ok"], true, "{new}");
    assert!(app.session.doc.features.is_empty());
    cancel(&mut app);
    let back = chat_tool(&mut app, &tx, &ctx, "engine.execute", restore(&taken));
    assert_eq!(back["ok"], true, "{back}");
    assert!(app.session.doc.features.is_empty(), "as when the script began");
    assert_eq!(notices(&app), ["Stopped, 2 steps undone"]);
}

/// A Form is no part of the design's revision, but going back puts it back too: one the user
/// edited, started or closed since the script's last step keeps the steps.
#[test]
fn a_stopped_script_leaves_its_steps_when_the_user_edited_a_form() {
    let create = json!({"primitive": "box", "size": 4});
    for (open, edit) in [
        (true, Some(("form.prototype.parameters", json!({"dimensions": [25, 25, 25]})))),
        (true, Some(("form.prototype.close", json!({})))),
        (false, Some(("form.prototype.create", create.clone()))),
        (true, None),
    ] {
        for late_edit in [false, true] {
            let (mut app, tx, call, _) = app_in_a_script(0);
            if open {
                app.session.execute("form.prototype.create", &create).unwrap();
            }
            call.call.store(2, std::sync::atomic::Ordering::SeqCst);
            let taken = answered(&mut app, &tx, json!({"command": "edit.checkpoint", "params": {}}))["result"]["checkpoint"].clone();
            cancel(&mut app);
            let change = |app: &mut SolveApp| {
                if let Some((command, params)) = &edit {
                    app.session.execute(command, params).unwrap();
                }
                app.session.form_revision()
            };
            let mut after = if late_edit { None } else { change(&mut app) };
            let back = ask(&tx, "engine.execute", restore(&taken));
            pump_tools(&mut app);
            if late_edit {
                after = change(&mut app);
            }
            frame(&mut app);
            let back = back.try_recv().unwrap();
            assert_eq!(back["ok"], edit.is_none(), "{edit:?} {late_edit}: {back}");
            assert_eq!(app.session.form_revision(), after, "{edit:?} {late_edit}: the Form is as the user left it");
        }
    }
}

/// Two calls given up on, one after the other: the first still can't take away what the user made
/// since, in the same message or a later one. A checkpoint from a call that answered stays the
/// model's to go back to.
#[test]
fn every_script_left_behind_is_known() {
    for later in [false, true] {
        let (mut app, tx, call, taken) = app_in_a_script(1);
        call.left_behind.lock().unwrap().extend([1, 2]);
        call.call.store(3, std::sync::atomic::Ordering::SeqCst);
        app.run("solid.box", boxed(100.0)["params"].clone()).unwrap();
        if later {
            end_turn(&mut app);
            app.agent_chat.state = Some(State::Busy);
            start_turn(&mut app, "another box".into(), false, None, Vec::new());
        }
        assert_eq!(answered(&mut app, &tx, restore(&taken))["ok"], false, "{later}");
        assert_eq!(app.session.doc.features.len(), 2, "{later}");
    }
    let (mut app, tx, call, taken) = app_in_a_script(1);
    call.left_behind.lock().unwrap().insert(2);
    call.call.store(3, std::sync::atomic::Ordering::SeqCst);
    end_turn(&mut app);
    app.agent_chat.state = Some(State::Busy);
    start_turn(&mut app, "go back".into(), false, None, Vec::new());
    assert_eq!(answered(&mut app, &tx, restore(&taken))["ok"], true, "call 1 answered");
    assert!(app.session.doc.features.is_empty());
}

/// A new backend counts its calls from 1 again: what the one before left behind is not its own.
#[test]
fn a_new_backend_leaves_the_earlier_calls_behind() {
    let (mut app, tx, call, taken) = app_in_a_script(1);
    call.left_behind.lock().unwrap().insert(1);
    end_turn(&mut app);
    let next = OwnCalls::on(1);
    next.left_behind.lock().unwrap().insert(1);
    app.agent_chat.take_on(Box::new(next));
    app.agent_chat.state = Some(State::Busy);
    start_turn(&mut app, "go back".into(), false, None, Vec::new());
    assert_eq!(answered(&mut app, &tx, restore(&taken))["ok"], true);
    assert!(app.session.doc.features.is_empty());
}

/// A script that ended by itself says nothing when the message is stopped later, one that never
/// went back says that its steps stay, and an agent program's requests are judged as ever.
#[test]
fn stop_speaks_only_of_the_script_that_was_running() {
    let (mut app, tx, _, taken) = app_in_a_script(1);
    let forget = json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": taken, "forget": true}});
    assert_eq!(answered(&mut app, &tx, forget)["ok"], true);
    cancel(&mut app);
    end_turn(&mut app);
    assert_eq!(notices(&app), Vec::<&str>::new());
    assert_eq!(app.session.doc.features.len(), 1);

    let (mut app, _tx, _, _) = app_in_a_script(1);
    cancel(&mut app);
    end_turn(&mut app);
    assert_eq!(notices(&app), ["Stopped. The steps already done couldn't be undone and stay in the design."]);

    let (mut app, tx) = app_in_a_turn();
    app.agent_chat.running_kind = Some(agents::Kind::Acp);
    app.preferences.ai_permissions = agents::Mode::Ask;
    cancel(&mut app);
    let asked = answered(&mut app, &tx, restore(&json!(1)));
    assert_eq!(asked["waiting"], 1, "an agent program's own request still asks: {asked}");
}

/// #39667: New chat clears the conversation at once, so it takes the steps of the script it stops
/// back itself and says so, whether Stop came first or not. What was there before stays, with its
/// undo history, and nothing the script still asks changes the design.
#[test]
fn new_chat_takes_back_the_script_it_stops() {
    for (steps, stopped_first, said) in [(1, false, "Stopped, 1 step undone"), (3, true, "Stopped, 3 steps undone")] {
        let (mut app, tx, call, _) = app_in_a_script(0);
        app.run("solid.box", boxed(200.0)["params"].clone()).unwrap();
        let depth = app.session.undo.len();
        call.call.store(2, std::sync::atomic::Ordering::SeqCst);
        for id in held(&app.session) {
            app.session.drop_checkpoint(id);
        }
        let taken = answered(&mut app, &tx, json!({"command": "edit.checkpoint", "params": {}}))["result"]["checkpoint"].clone();
        for i in 0..steps {
            assert_eq!(answered(&mut app, &tx, boxed(20.0 * i as f64))["ok"], true);
        }
        assert_eq!(app.session.doc.features.len(), 1 + steps);
        if stopped_first {
            cancel(&mut app);
        }
        new_chat(&mut app);
        assert_eq!(app.session.doc.features.len(), 1, "{steps}: the steps are undone");
        assert_eq!(app.session.undo.len(), depth, "{steps}");
        assert_eq!(notices(&app), [said]);
        assert_eq!(app.agent_chat.items.len(), 1, "{steps}: nothing else of the old conversation");
        assert!(held(&app.session).is_empty(), "{steps}: no checkpoint is left");
        for late in [restore(&taken), boxed(60.0)] {
            assert_ne!(answered(&mut app, &tx, late.clone())["ok"], true, "{steps}: {late}");
        }
        assert_eq!(app.session.doc.features.len(), 1, "{steps}");
    }
}

/// `assistant.reset` takes a script's steps back as New chat does, in a tab behind the one shown too.
#[test]
fn assistant_reset_takes_back_the_script_it_stops() {
    let reset = |app: &mut SolveApp, document: Value| {
        let query = serde_json::from_value(json!({"document": document})).unwrap();
        bridge::reset(app, query).unwrap()
    };
    let (mut app, _tx, _, _) = app_in_a_script(2);
    let document = json!(app.session.document_id);
    reset(&mut app, document);
    assert!(app.session.doc.features.is_empty());
    assert_eq!(notices(&app), ["Stopped, 2 steps undone"]);

    let (mut app, _tx, _, _) = app_in_a_script(2);
    app.preferences.agent_shared_session = false;
    let document = json!(app.session.document_id);
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert_ne!(json!(app.session.document_id), document);
    reset(&mut app, document);
    crate::documents::switch(&mut app, 0);
    assert!(app.session.doc.features.is_empty());
    assert_eq!(notices(&app), ["Stopped, 2 steps undone"]);

    // The reply names the design it went back to, not the new one the script had started.
    let (mut app, tx, _, _) = app_in_a_script(1);
    let ctx = crate::fonts::test_context();
    let before = json!(app.session.document_id);
    // With unsaved changes the new design would open beside it.
    app.session.mark_saved();
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.new", "params": {}}))["ok"], true);
    let started = json!(app.session.document_id);
    assert_ne!(started, before);
    let reply = reset(&mut app, started);
    assert_eq!(json!(app.session.document_id), before);
    assert_eq!((&reply["document"], &reply["document_id"]), (&before, &before));

    // Beside unsaved changes: they are taken back in their own tab, and the new design stays.
    let (mut app, tx, _, _) = app_in_a_script(1);
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.new", "params": {}}))["ok"], true);
    let started = json!(app.session.document_id);
    let reply = reset(&mut app, started.clone());
    assert_eq!((app.docs.count(), &reply["document_id"]), (2, &started));
    assert_eq!(notices(&app), ["Stopped, 1 step undone"]);
    crate::documents::switch(&mut app, 0);
    assert!(app.session.doc.features.is_empty(), "as when the script began");
}

/// New chat after the user changed the design during the script: that change and the steps stay,
/// and the new conversation says so. A script that ended by itself stays without a word.
#[test]
fn new_chat_leaves_the_steps_when_the_user_changed_the_design() {
    let (mut app, _tx, _, _) = app_in_a_script(2);
    app.run("solid.box", boxed(100.0)["params"].clone()).unwrap();
    new_chat(&mut app);
    assert_eq!(app.session.doc.features.len(), 3);
    assert_eq!(notices(&app), ["Stopped. You changed the design in the meantime, so the steps already done stay in it."]);
    assert!(held(&app.session).is_empty());

    let (mut app, tx, _, taken) = app_in_a_script(2);
    let forget = json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": taken, "forget": true}});
    assert_eq!(answered(&mut app, &tx, forget)["ok"], true);
    new_chat(&mut app);
    assert_eq!(app.session.doc.features.len(), 2);
    assert_eq!(notices(&app), Vec::<&str>::new());
}

/// New chat goes back over a new design the script started, and in the tab the script works on
/// when another one is shown; that one and its checkpoints stay as they are.
#[test]
fn new_chat_takes_back_the_script_in_its_own_design() {
    let (mut app, tx, _, _) = app_in_a_script(1);
    let ctx = crate::fonts::test_context();
    let before = app.session.document_id.clone();
    // With unsaved changes the new design would open beside it.
    app.session.mark_saved();
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.new", "params": {}}))["ok"], true);
    assert_ne!(app.session.document_id, before);
    new_chat(&mut app);
    assert_eq!(app.session.document_id, before);
    assert!(app.session.doc.features.is_empty(), "as when the script began");
    assert_eq!(notices(&app), ["Stopped, 2 steps undone"]);

    // Beside unsaved changes: they are taken back in their own tab, and both designs stay open.
    for shared in [false, true] {
        let (mut app, tx, _, _) = app_in_a_script(1);
        app.preferences.agent_shared_session = shared;
        let before = app.session.document_id.clone();
        assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.new", "params": {}}))["ok"], true);
        let started = app.session.document_id.clone();
        new_chat(&mut app);
        assert_eq!((app.docs.count(), &app.session.document_id), (2, &started), "{shared}");
        assert_eq!(notices(&app), ["Stopped, 1 step undone"], "{shared}");
        crate::documents::switch(&mut app, 0);
        assert_eq!(app.session.document_id, before, "{shared}");
        assert!(app.session.doc.features.is_empty(), "{shared}: as when the script began");
        assert!(held(&app.session).is_empty(), "{shared}");
    }

    let (mut app, tx, ctx, _, second) = app_with_two_tabs_in_a_call(true);
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "edit.checkpoint", "params": {}}))["ok"], true);
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(20.0))["ok"], true);
    crate::documents::switch(&mut app, 1);
    assert_eq!(app.session.document_id, second);
    let (design, checkpoints) = (app.session.doc.clone(), held(&app.session));
    new_chat(&mut app);
    assert!(Arc::ptr_eq(&app.session.doc, &design));
    assert_eq!(held(&app.session), checkpoints);
    assert_eq!(notices(&app), ["Stopped, 1 step undone"]);
    crate::documents::switch(&mut app, 0);
    assert_eq!(app.session.doc.features.len(), 1, "the box from before the script");
}

/// Everything the agent changed in one message undoes as one step, and the conversation offers
/// that undo while nothing else has happened since.
#[test]
fn a_messages_changes_undo_as_one_step() {
    let (mut app, tx) = app_in_a_turn();
    let before = app.session.doc.clone();
    let depth = app.session.undo.len();
    let replies: Vec<_> = [0.0, 20.0, 40.0].into_iter().map(|x| ask(&tx, "engine.execute", boxed(x))).collect();
    frame(&mut app);
    for r in replies {
        assert_eq!(r.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    }
    assert_eq!(app.session.undo.len(), depth + 3);
    assert_eq!(app.agent_chat.turn.as_ref().map(|t| t.changes), Some(3));
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);
    assert_eq!(app.session.undo.len(), depth + 1, "one step");
    assert!(app.session.undo.last().is_some_and(|s| s.label.contains("two boxes")));
    let n = app.agent_chat.items.iter().rposition(|i| matches!(i, Item::Changes { steps: 3, .. })).expect("the changes are listed");
    undo_changes(&mut app, n);
    assert!(Arc::ptr_eq(&app.session.doc, &before), "back to the design before the message");
    assert!(matches!(app.agent_chat.items[n], Item::Changes { undone: true, .. }));
}

/// #33142: with the design's notes off (the default), a turn that changes the design records
/// nothing and the design saves no notes.
#[test]
fn a_turn_records_no_design_note_while_notes_are_off() {
    let (mut app, tx) = app_in_a_turn();
    let reply = ask(&tx, "engine.execute", boxed(0.0));
    frame(&mut app);
    assert_eq!(reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::Changes { steps: 1, .. })), "the turn changed the design");
    assert!(app.session.doc.design_notes.is_empty(), "{:?}", app.session.doc.design_notes);
    assert!(!app.session.doc.to_json().contains("design_notes"));
}

/// #33142: with the design's notes on, each turn that changes the design adds one entry (the
/// request, the agent, the features it added and edited, by id), a turn that changes nothing adds
/// none, and undoing the turn's changes takes its entry away with them.
#[test]
fn each_turn_that_changes_the_design_records_one_design_note() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    assert!(!panel::PanelView::of(&mut app, &crate::fonts::test_context()).save_notes, "off by default");
    app.run("design_notes.record", json!({"on": true})).unwrap();
    assert!(panel::PanelView::of(&mut app, &crate::fonts::test_context()).save_notes, "the checkbox shows the design's choice");
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.agent_chat.state = Some(State::Busy);
    app.agent_chat.agent = "Test agent".into();
    let had: HashSet<u64> = app.session.doc.features.iter().map(|f| f.id).collect();
    start_turn(&mut app, "  two boxes, 10 mm apart  ".into(), false, None, Vec::new());
    let replies: Vec<_> = [0.0, 20.0].into_iter().map(|x| ask(&tx, "engine.execute", boxed(x))).collect();
    frame(&mut app);
    for r in replies {
        assert_eq!(r.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    }
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);
    let entries = &app.session.doc.design_notes.entries;
    assert_eq!(entries.len(), 1, "one entry for the turn: {entries:?}");
    let added: Vec<u64> = app.session.doc.features.iter().map(|f| f.id).filter(|id| !had.contains(id)).collect();
    assert_eq!(added.len(), 2, "two boxes");
    assert_eq!(entries[0].added, added, "the two boxes, by id");
    assert!(entries[0].edited.is_empty() && entries[0].deleted.is_empty());
    assert_eq!(entries[0].request, "two boxes, 10 mm apart", "trimmed");
    assert_eq!(entries[0].agent, "Test agent");
    assert!(entries[0].at > 0 && entries[0].text.is_empty(), "a time, and no text the turn did not write");
    let back = solidcraft_engine::doc::format::read(&app.session.doc.to_json()).unwrap();
    assert_eq!(back.design_notes, app.session.doc.design_notes, "saved with the design");

    // A turn that only talks adds nothing.
    app.agent_chat.state = Some(State::Busy);
    start_turn(&mut app, "why 10 mm?".into(), false, None, Vec::new());
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);
    assert_eq!(app.session.doc.design_notes.entries.len(), 1);

    // A second changing turn adds a second entry; undoing it from the chat takes the entry too.
    app.agent_chat.state = Some(State::Busy);
    start_turn(&mut app, "one more".into(), false, None, Vec::new());
    let reply = ask(&tx, "engine.execute", boxed(40.0));
    frame(&mut app);
    assert_eq!(reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);
    assert_eq!(app.session.doc.design_notes.entries.len(), 2);
    assert_eq!(app.session.doc.design_notes.entries[1].request, "one more");
    let n = app.agent_chat.items.iter().rposition(|i| matches!(i, Item::Changes { .. })).unwrap();
    undo_changes(&mut app, n);
    assert!(matches!(app.agent_chat.items[n], Item::Changes { undone: true, .. }), "the entry does not stop the chat's Undo");
    assert_eq!(app.session.doc.design_notes.entries.len(), 1);
}

/// #33142: with the notes on, the agent is asked for its reason with each message; what it writes
/// (`design_notes.add`) and what the turn changed are one entry. With them off nothing is asked, and a
/// note the user asked for is kept without the request and the changes.
#[test]
fn the_reason_an_agent_writes_joins_its_turns_design_note() {
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.agent_chat.agent = "Test agent".into();
    let turn = |app: &mut SolveApp, words: &str, cad: Option<f64>, why: Option<&str>| {
        send(app, &ctx, words.into());
        let mut replies = Vec::new();
        replies.extend(cad.map(|x| ask(&tx, "engine.execute", boxed(x))));
        replies.extend(why.map(|text| ask(&tx, "engine.execute", json!({"command": "design_notes.add", "params": {"text": text}}))));
        frame(app);
        for r in replies {
            let reply = r.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
            assert_eq!(reply["ok"], true, "{reply}");
        }
        app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
        end_turn(app);
    };
    turn(&mut app, "note that it is oak", None, Some("Oak, to match the table."));
    assert!(!text_of(&script.prompts()[0]).contains("design_notes.add"), "nothing is asked while the notes are off");
    let entries = app.session.doc.design_notes.entries.clone();
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].text.as_str(), entries[0].agent.as_str()), ("Oak, to match the table.", "Test agent"));
    assert!(entries[0].request.is_empty() && !entries[0].has_changes(), "only the switch records those: {entries:?}");

    app.run("design_notes.record", json!({"on": true})).unwrap();
    turn(&mut app, "a block for the rail", Some(0.0), Some("10 mm fits the rail's groove."));
    assert!(text_of(&script.prompts()[1]).contains("design_notes.add"), "the agent is asked for its reason");
    let entries = app.session.doc.design_notes.entries.clone();
    assert_eq!(entries.len(), 2, "one entry for the turn: {entries:?}");
    assert_eq!(entries[1].text, "10 mm fits the rail's groove.");
    assert_eq!(entries[1].request, "a block for the rail", "the words asked, without the line to the agent");
    assert_eq!(entries[1].added.len(), 1);
    let n = app.agent_chat.items.iter().rposition(|i| matches!(i, Item::Changes { .. })).unwrap();
    undo_changes(&mut app, n);
    assert_eq!(app.session.doc.design_notes.entries.len(), 1, "undoing the turn takes the whole entry");

    turn(&mut app, "another block", Some(30.0), None);
    let last = app.session.doc.design_notes.entries.last().cloned().unwrap();
    assert!(last.text.is_empty() && last.has_changes(), "an agent that writes no reason leaves the rest: {last:?}");

    // A note of the user's that the agent deletes and brings back with Undo is not one it wrote.
    // (Undoing a step from before its turn asks the user first.)
    let mut old = app.session.doc.design_notes.clone();
    let id = old.push(solidcraft_engine::doc::design_notes::DesignNote { at: 1, text: "by hand".into(), ..Default::default() });
    app.session.doc_mut().design_notes = old;
    let count = app.session.doc.design_notes.entries.len();
    send(&mut app, &ctx, "is my note right?".into());
    for step in [json!({"command": "design_notes.delete", "params": {"ids": [id]}}), json!({"command": "edit.undo", "params": {}})] {
        let reply = ask(&tx, "engine.execute", step);
        frame(&mut app);
        let reply = reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
    }
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);
    let entries = &app.session.doc.design_notes.entries;
    assert_eq!(entries.len(), count, "{entries:?}");
    let back = entries.iter().find(|e| e.id == id).unwrap();
    assert_eq!((back.text.as_str(), back.agent.as_str(), back.at), ("by hand", "", 1), "still the user's own");
}

/// #33142 (review): a note the user writes while the agent works stays the user's, with its author and
/// request, when the agent deletes it and brings it back with Undo, and when the user had deleted
/// it. An id is given out again: the agent's own note with the id of the user's deleted one is the
/// agent's.
#[test]
fn a_note_the_user_writes_during_a_turn_stays_the_users() {
    use solidcraft_engine::doc::design_notes::DesignNote;
    let delete = |id: u64| json!({"command": "design_notes.delete", "params": {"ids": [id]}});
    let undo = || json!({"command": "edit.undo", "params": {}});
    for case in ["deleted by the agent", "as old as the turn", "deleted by the user", "its id given out again"] {
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        app.agent_chat.agent = "Test agent".into();
        app.run("design_notes.record", json!({"on": true})).unwrap();
        send(&mut app, &ctx, "look at my notes".into());
        assert_eq!(script.prompts().len(), 1);
        // The user's own, in the turn's first millisecond or a while into it.
        let began = app.agent_chat.turn.as_ref().unwrap().began as u64;
        let at = if case == "as old as the turn" { began } else { began + 5000 };
        let mine = DesignNote { at, request: "asked by me".into(), text: "by hand".into(), ..DesignNote::default() };
        let id = app.run("design_notes.add", json!({"text": "by hand"})).unwrap()["entry"]["id"].as_u64().unwrap();
        app.session.doc_mut().design_notes.amend(id, |note| *note = mine.clone());
        if case == "deleted by the user" {
            app.run("design_notes.delete", json!({"ids": [id]})).unwrap();
        }
        let steps = match case {
            "deleted by the user" => vec![undo()],
            "its id given out again" => vec![delete(id), json!({"command": "design_notes.add", "params": {"text": "The agent's reason."}})],
            _ => vec![delete(id), undo()],
        };
        for step in steps {
            let reply = ask(&tx, "engine.execute", step);
            frame(&mut app);
            let reply = reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
            assert_eq!(reply["ok"], true, "{case}: {reply}");
        }
        app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
        end_turn(&mut app);
        let entries = &app.session.doc.design_notes.entries;
        assert_eq!(entries.len(), 1, "{case}: {entries:?}");
        if case == "its id given out again" {
            assert_eq!((entries[0].id, entries[0].text.as_str()), (id, "The agent's reason."), "{case}");
            assert_eq!((entries[0].agent.as_str(), entries[0].request.as_str()), ("Test agent", "look at my notes"), "{case}");
        } else {
            assert_eq!(entries[0], DesignNote { id, ..mine }, "{case}");
        }
    }
}

/// #33142 (review): the request a design note keeps is what the user typed, not the prompt: a long
/// quote before the words is written out for the agent but left out of the request, for a message
/// sent at once and for one queued until the agent is ready.
#[test]
fn a_design_note_keeps_the_request_as_typed_not_the_prompt() {
    let (mut app, script, ctx) = app_with_script();
    let quoted = "an earlier reply ".repeat(50);
    quote_selection(&mut app, &ctx, &quoted);
    app.agent_chat.input.push_str("make the wall 3 mm");
    let typed = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, typed);
    assert!(text_of(&script.prompts()[0]).contains("> an earlier reply"), "the agent gets the quote written out");
    assert_eq!(app.agent_chat.turn.as_ref().map(|t| t.request.as_str()), Some("make the wall 3 mm"));

    // Queued before the agent is ready, then sent: the same.
    app.agent_chat.state = Some(State::Starting);
    quote_selection(&mut app, &ctx, &quoted);
    app.agent_chat.input.push_str("and the floor 2 mm");
    let typed = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, typed);
    let (text, image, _at, files, request) = app.agent_chat.queued.take().unwrap();
    assert!(text.words.contains("> an earlier reply"), "the queued prompt carries the quote: {}", text.words);
    assert_eq!(request, "and the floor 2 mm", "the queue carries the request as typed");
    // The conversation's copy is gone by the time it goes: the request does not depend on it.
    app.agent_chat.items.clear();
    app.agent_chat.state = Some(State::Ready);
    start_turn_with(&mut app, text, image, None, files, Some(request), None);
    assert_eq!(app.agent_chat.turn.as_ref().map(|t| t.request.as_str()), Some("and the floor 2 mm"));
}

/// #33142 (review): a message sent while the agent is starting, then held by a tab switch
/// (`leave_document` moves the prompt, quotes written out, to the queue and takes its item out of
/// the conversation), keeps the request as typed when the queue is sent later.
#[test]
fn a_startup_message_held_by_a_tab_switch_keeps_its_typed_request() {
    let (mut app, script, ctx) = app_with_script();
    app.preferences.agent_shared_session = true;
    let mut other = solidcraft_engine_app::session();
    other.doc_mut().name = "TabB".into();
    crate::documents::open_tab(&mut app, other).unwrap();
    crate::documents::switch(&mut app, 0);
    app.agent_chat.state = Some(State::Starting);
    quote_selection(&mut app, &ctx, &"an earlier reply ".repeat(50));
    app.agent_chat.input.push_str("change tab A");
    let typed = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, typed);
    assert!(app.agent_chat.queued.is_some(), "queued while starting");

    crate::documents::switch(&mut app, 1);
    assert!(app.agent_chat.queued.is_none() && app.agent_chat.pending.len() == 1, "held in the queue");
    assert!(app.agent_chat.pending[0].text.contains("> an earlier reply"), "the queue holds the prompt");
    script.report(Event::Ready { agent: "fake".into(), images: false });
    poll(&mut app, &ctx);
    crate::documents::switch(&mut app, 0);
    assert_eq!(app.agent_chat.state(), State::Ready, "the agent is ready");
    send_now(&mut app, &ctx);
    let prompts = script.prompts();
    assert!(prompts.last().is_some_and(|p| text_of(p).contains("> an earlier reply")), "the agent gets the quote");
    assert_eq!(app.agent_chat.turn.as_ref().map(|t| t.request.as_str()), Some("change tab A"));
}

/// #33142 (review): a turn that changes the model and then a drawing has no merged step (each part
/// undoes on its own) but still records its note; undoing its model step takes the note away and
/// redoing brings it back, so no note is left about undone changes.
#[test]
fn a_turn_without_a_merged_step_records_its_note_and_model_undo_takes_it() {
    let (mut app, tx) = app_in_a_turn();
    app.run("design_notes.record", json!({"on": true})).unwrap();
    let reply = ask(&tx, "engine.execute", boxed(0.0));
    frame(&mut app);
    assert_eq!(reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    // A drawing's step after the model's, as a drawing command in the same turn makes.
    let mut drawing_step = app.session.undo.last().cloned().unwrap();
    drawing_step.part = Some(7);
    app.session.undo.push(drawing_step);
    let boxes = app.session.doc.features.len();
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);
    assert!(!app.agent_chat.items.iter().any(|i| matches!(i, Item::Changes { .. })), "no merged step");
    assert_eq!(app.session.doc.design_notes.entries.len(), 1, "the note is recorded all the same");
    assert_eq!(app.session.doc.design_notes.entries[0].added.len(), 1);
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.features.len() < boxes, "the model step was undone");
    assert!(app.session.doc.design_notes.entries.is_empty(), "and its note with it");
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(app.session.doc.design_notes.entries.len(), 1, "redo brings the note back");
}

/// #33142 (review): what the user changes by hand while the agent works is not the agent's: the
/// note lists only the features and parameters the agent's own requests changed.
#[test]
fn a_design_note_leaves_out_what_the_user_changed_by_hand_during_the_turn() {
    let (mut app, tx) = app_in_a_turn();
    app.run("design_notes.record", json!({"on": true})).unwrap();
    let had: HashSet<u64> = app.session.doc.features.iter().map(|f| f.id).collect();
    let reply = ask(&tx, "engine.execute", boxed(0.0));
    frame(&mut app);
    assert_eq!(reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    let agents: Vec<u64> = app.session.doc.features.iter().map(|f| f.id).filter(|id| !had.contains(id)).collect();
    // The user, by hand, meanwhile.
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0]})).unwrap();
    app.run("parameters.change", json!({"name": "by_hand", "expression": "4 mm"})).unwrap();
    assert!(app.session.doc.features.len() > had.len() + agents.len(), "the user's box is there");
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);
    let entries = &app.session.doc.design_notes.entries;
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0].added, agents, "only the agent's box");
    assert!(entries[0].parameters.is_empty(), "not the user's parameter: {:?}", entries[0].parameters);
}

/// Give the open design `count` saved notes, with recording on.
fn save_notes(app: &mut SolveApp, count: usize) {
    use solidcraft_engine::doc::design_notes::DesignNote;
    app.run("design_notes.record", json!({"on": true})).unwrap();
    for n in 1..=count {
        app.session.doc_mut().design_notes.push(DesignNote { request: format!("request {n}"), added: vec![1], ..DesignNote::default() });
    }
}

/// #33142 (review): the Assistant's ⋯ menu deletes the saved notes. The row is there only while the
/// design has some and says how many; it is no button in the header. One undo step brings them back.
#[test]
fn the_assistant_menu_deletes_the_saved_notes() {
    use crate::panel_runtime::{HostControlTarget, HostPointerTarget};
    use solidcraft_engine::panels::{ControlId, InstanceId};
    crate::i18n::install();
    let (mut h, script) = shared_assistant_harness();
    let instance = InstanceId::new("assistant").unwrap();
    let action = ControlId::new("delete-notes").unwrap();
    let find = |h: &crate::scenario::Harness, target: HostControlTarget| {
        let control = h.app.universal_panel_frame()?.controls.iter().find(|control| control.target == target)?.clone();
        let at = control.bounds.origin;
        Some((egui::pos2(at.x + control.bounds.size.width / 2.0, at.y + control.bounds.size.height / 2.0), control.accessible_name))
    };
    let menu = HostControlTarget::Pointer(HostPointerTarget::Menu { instance: instance.clone() });
    let row = HostControlTarget::Content { instance: instance.clone(), action: action.clone() };
    let header = HostControlTarget::Pointer(HostPointerTarget::HeaderAction { instance: instance.clone(), action: action.clone() });
    let toggle_menu = |h: &mut crate::scenario::Harness| {
        let (at, _) = find(h, menu.clone()).expect("the panel's menu");
        click_at(h, at, egui::PointerButton::Primary);
        h.frames(3);
    };

    // Recording alone is nothing to delete.
    h.app.run("design_notes.record", json!({"on": true})).unwrap();
    h.frames(3);
    toggle_menu(&mut h);
    let close = HostControlTarget::Shared { instance: instance.clone(), action: crate::panel_runtime::HostSharedAction::Close };
    assert!(find(&h, close).is_some(), "the menu is open");
    assert!(find(&h, row.clone()).is_none(), "no row without notes");
    toggle_menu(&mut h);

    save_notes(&mut h.app, 3);
    h.frames(3);
    assert!(find(&h, header.clone()).is_none(), "not a header button");
    toggle_menu(&mut h);
    let (at, name) = find(&h, row.clone()).expect("the row");
    assert_eq!(name, "Delete saved notes (3)");
    let undo = h.app.session.undo.len();
    click_at(&mut h, at, egui::PointerButton::Primary);
    h.frames(3);
    assert!(h.app.session.doc.design_notes.entries.is_empty() && h.app.session.doc.design_notes.record, "deleted, and still recording");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step, with no question first");
    assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some((tr!("ui.agent_chat_notes_deleted"), false)));
    toggle_menu(&mut h);
    assert!(find(&h, row).is_none(), "nothing left to delete");
    toggle_menu(&mut h);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.design_notes.entries.len(), 3, "undo brings them back");
    assert!(script.calls().is_empty(), "the agent hears nothing of it");
}

/// The Assistant's own window has the same row, in a menu that is there only while there are notes.
#[test]
fn the_popped_out_assistant_deletes_the_saved_notes() {
    use solidcraft_ui_registry::{handle_at, rect_of};
    let (mut h, _script) = shared_assistant_harness();
    h.call("ui.agent_chat", json!({"popped": true}));
    h.frames(4);
    let window = rect_of("agent_chat:window").expect("the popped-out Assistant");
    assert!(handle_at("agent_chat:more").is_none(), "no menu without notes");
    save_notes(&mut h.app, 1);
    h.frames(3);
    let more = handle_at("agent_chat:more").expect("the header's menu");
    assert!(window.contains(more));
    click_at(&mut h, more, egui::PointerButton::Primary);
    h.frames(3);
    assert!(any_drawn_contains(&h, "Delete saved notes (1)"));
    click_handle(&mut h, "agent_chat:delete_notes");
    assert!(h.app.session.doc.design_notes.entries.is_empty());
    assert!(handle_at("agent_chat:more").is_none());
}

/// #33142 (review): the notes deleted while the agent works stay deleted: the turn's own note is
/// the only one after it. The turn undoes as one step with what the user did meanwhile, so
/// undoing it brings the deleted notes back too, as it does any other edit made then.
#[test]
fn notes_deleted_during_a_turn_do_not_come_back_with_its_note() {
    let (mut app, tx) = app_in_a_turn();
    save_notes(&mut app, 3);
    // The turn starts with the notes there.
    app.agent_chat.turn = None;
    start_turn(&mut app, "one box".into(), false, None, Vec::new());
    let ask_for = |app: &mut SolveApp, x: f64| {
        let reply = ask(&tx, "engine.execute", boxed(x));
        frame(app);
        assert_eq!(reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    };
    ask_for(&mut app, 0.0);
    panel::run(&mut app, &crate::fonts::test_context(), panel::PanelAction::DeleteSavedNotes);
    assert!(app.session.doc.design_notes.entries.is_empty());
    ask_for(&mut app, 20.0);
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);
    let requests = |app: &SolveApp| app.session.doc.design_notes.entries.iter().map(|e| e.request.clone()).collect::<Vec<_>>();
    assert_eq!(requests(&app), ["one box"], "the turn's note alone");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(requests(&app), ["request 1", "request 2", "request 3"], "undoing the turn undoes the deletion made during it");
}

/// #33142 (review): the checkbox says that the notes are in the design file and go with it.
#[test]
fn the_save_notes_tooltip_says_the_notes_go_with_the_file() {
    crate::i18n::install();
    let (mut h, _script) = shared_assistant_harness();
    h.ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    resize_chat(&mut h, 500.0);
    h.frames(3);
    let at = solidcraft_ui_registry::handle_at("agent_chat:save_notes").expect("the checkbox");
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    h.frames(4);
    assert!(any_drawn_contains(&h, "saved in the design file and go with it when you share it"));
}

fn hole_proposal(diameter: f64) -> Value {
    json!({
        "command": HOLE_REVIEW_COMMAND,
        "params": {"target": "Plate", "position": [20, 20, 5], "diameter": diameter, "depth": 5},
        "param_check": "strict",
    })
}

fn plate_in_a_turn() -> (SolveApp, Sender<ControlRequest>) {
    let (mut app, tx) = app_in_a_turn();
    app.run("solid.box", json!({"length": 50, "width": 40, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
    app.home.open = false;
    app.agent_chat.turn = None;
    start_turn(&mut app, "propose a hole".into(), false, None, Vec::new());
    (app, tx)
}

fn settle_hole_preview(app: &mut SolveApp) {
    let ctx = crate::fonts::test_context();
    crate::preview::update(app, &ctx);
    app.preview.wait_for_worker();
    crate::preview::update(app, &ctx);
}

#[test]
fn a_hole_review_applies_the_latest_preview_only_once() {
    let (mut app, tx) = plate_in_a_turn();
    app.preferences.ai_permissions = agents::Mode::All;
    let before = app.session.doc.clone();
    let undo = app.session.undo.len();
    let dirty = app.session.is_dirty();
    let selection = app.session.selection.clone();
    let reply = ask(&tx, "engine.execute", hole_proposal(6.0));
    frame(&mut app);
    let id = app.agent_chat.held[0].id;
    approve_always(&mut app, id);
    approve(&mut app, id, true);
    assert!(reply.try_recv().is_err(), "approval cannot skip the preview");
    settle_hole_preview(&mut app);
    assert_eq!(hole_review_state(&mut app), Some(Ok(true)));
    assert!(app.preview.effective_replaced().iter().any(|name| name == "Plate"), "the native cut is shown");
    app.home.open = true;
    approve(&mut app, id, true);
    assert_eq!(app.agent_chat.held.len(), 1, "Apply needs the model view");
    app.home.open = false;
    let updated = hole_review::Review::new(&mut app.session, &hole_proposal(8.0)["params"]).unwrap();
    app.agent_chat.held[0].review = Some(updated);
    approve(&mut app, id, true);
    assert_eq!(app.agent_chat.held.len(), 1, "the old viewport preview cannot approve changed values");
    settle_hole_preview(&mut app);
    assert_eq!(hole_review_state(&mut app), Some(Ok(true)));
    assert!(Arc::ptr_eq(&before, &app.session.doc));
    assert_eq!(app.session.undo.len(), undo);
    assert_eq!(app.session.is_dirty(), dirty);
    assert_eq!(app.session.selection, selection);
    approve(&mut app, id, true);
    approve(&mut app, id, true);
    frame(&mut app);
    let result = reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["param_check"], "strict", "{result}");
    let measure = app.run("inspect.measure", json!({})).unwrap();
    let actual = measure["total"]["volume_mm3"].as_f64().unwrap();
    let expected = 50.0 * 40.0 * 5.0 - std::f64::consts::PI * 4.0 * 4.0 * 5.0;
    assert!((actual - expected).abs() < 1.0, "{actual} vs {expected}");
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);
    assert_eq!(app.session.undo.len(), undo + 1);
    let n = app.agent_chat.items.iter().rposition(|item| matches!(item, Item::Changes { steps: 1, .. })).unwrap();
    let hole = result["result"]["feature"].as_u64().unwrap();
    assert_eq!(current_model_changes(&app, n), Some([hole].as_slice()));
    assert!(matches!(&app.agent_chat.items[n], Item::Changes { summary, .. } if !summary.is_empty()));
    undo_changes(&mut app, n);
    assert!(Arc::ptr_eq(&before, &app.session.doc));
}

#[test]
fn a_hole_review_refuses_batch_cancelled_and_stale_requests() {
    let (mut app, tx) = plate_in_a_turn();
    let before = app.session.doc.clone();
    let batch = ask(&tx, "engine.batch", json!({"commands": [boxed(55.0), hole_proposal(6.0)]}));
    frame(&mut app);
    assert_ne!(batch.recv_timeout(std::time::Duration::from_secs(5)).unwrap()["ok"], true);
    assert!(Arc::ptr_eq(&before, &app.session.doc));

    let invalid = ask(&tx, "engine.execute", hole_proposal(-6.0));
    frame(&mut app);
    assert_ne!(invalid.recv_timeout(std::time::Duration::from_secs(5)).unwrap()["ok"], true);
    assert!(app.agent_chat.held.is_empty());

    let cancelled = ask(&tx, "engine.execute", hole_proposal(6.0));
    frame(&mut app);
    let id = app.agent_chat.held[0].id;
    settle_hole_preview(&mut app);
    approve(&mut app, id, false);
    settle_hole_preview(&mut app);
    assert!(!app.preview.active);
    assert_ne!(cancelled.recv_timeout(std::time::Duration::from_secs(5)).unwrap()["ok"], true);
    assert!(Arc::ptr_eq(&before, &app.session.doc));

    let stopped = ask(&tx, "engine.execute", hole_proposal(6.0));
    frame(&mut app);
    let id = app.agent_chat.held[0].id;
    settle_hole_preview(&mut app);
    approve(&mut app, id, true);
    cancel(&mut app);
    frame(&mut app);
    assert_ne!(stopped.recv_timeout(std::time::Duration::from_secs(5)).unwrap()["ok"], true);
    assert!(Arc::ptr_eq(&before, &app.session.doc), "Stop cancels the approved but queued cut");
    let late = ask(&tx, "engine.execute", hole_proposal(6.0));
    frame(&mut app);
    assert_ne!(late.recv_timeout(std::time::Duration::from_secs(5)).unwrap()["ok"], true);
    assert!(app.agent_chat.held.is_empty());
    end_turn(&mut app);
    start_turn(&mut app, "propose a different hole".into(), false, None, Vec::new());

    let stale = ask(&tx, "engine.execute", hole_proposal(6.0));
    frame(&mut app);
    let id = app.agent_chat.held[0].id;
    settle_hole_preview(&mut app);
    approve(&mut app, id, true);
    app.run("solid.box", boxed(55.0)["params"].clone()).unwrap();
    let after_user_edit = app.session.doc.clone();
    frame(&mut app);
    let result = stale.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
    assert!(result["error"].as_str().is_some_and(|error| error.contains("design changed")), "{result}");
    assert!(Arc::ptr_eq(&after_user_edit, &app.session.doc), "the approved cut does not land on the changed model");
}

#[test]
fn a_hole_review_cannot_apply_after_the_active_component_changes() {
    let (mut app, tx) = plate_in_a_turn();
    app.run("component.create", json!({"name": "Other", "activate": false})).unwrap();
    let reply = ask(&tx, "engine.execute", hole_proposal(6.0));
    frame(&mut app);
    let id = app.agent_chat.held[0].id;
    settle_hole_preview(&mut app);
    assert_eq!(hole_review_state(&mut app), Some(Ok(true)));
    approve(&mut app, id, true);
    let before = app.session.doc.clone();
    let design_revision = app.session.design_revision();
    app.run("component.activate", json!({"component": "Other"})).unwrap();
    assert_eq!(app.session.design_revision(), design_revision, "only the editing context changed");
    frame(&mut app);
    let result = reply.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert!(result["error"].as_str().is_some_and(|error| error.contains("design changed")), "{result}");
    assert!(Arc::ptr_eq(&before, &app.session.doc));
}

#[test]
fn tab_switch_cancels_the_hole_review_without_stopping_the_background_turn() {
    for (shared_session, approved) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut app, tx) = plate_in_a_turn();
        app.preferences.agent_shared_session = shared_session;
        let pending = ask(&tx, "engine.execute", hole_proposal(6.0));
        frame(&mut app);
        if approved {
            let id = app.agent_chat.held[0].id;
            settle_hole_preview(&mut app);
            assert_eq!(hole_review_state(&mut app), Some(Ok(true)));
            approve(&mut app, id, true);
            assert_eq!(app.chat_jobs.held.len(), 1);
        }

        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        frame(&mut app);
        let response = pending.try_recv().unwrap();
        assert_eq!(response["ok"], false, "{response}");
        assert!(app.session.doc.features.is_empty());

        let unseen = ask(&tx, "engine.execute", hole_proposal(8.0));
        frame(&mut app);
        let response = unseen.try_recv().unwrap();
        assert!(response["error"].as_str().is_some_and(|error| error.contains("Model view")), "{response}");

        crate::documents::switch(&mut app, 0);
        assert!(app.agent_chat.turn.is_some());
        assert!(app.agent_chat.held.is_empty());
        assert_eq!(app.session.doc.features.len(), 1, "the original Plate was not cut");
    }
}

#[test]
fn show_in_model_highlights_only_the_assistants_features() {
    use solidcraft_engine::Sel;

    let (mut app, tx) = app_in_a_turn();
    let plate = app.run("solid.box", json!({"length": 60, "width": 40, "height": 8, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    let hole = ask(&tx, "engine.execute", json!({"command": "solid.hole", "params": {"position": [15, 12, 8], "diameter": 6, "targets": ["Plate"]}}));
    frame(&mut app);
    let reply = hole.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
    let hole = reply["result"]["feature"].as_u64().unwrap();
    let human_box = app.run("solid.box", boxed(90.0)["params"].clone()).unwrap()["feature"].as_u64().unwrap();
    end_turn(&mut app);
    let (index, features) = app
        .agent_chat
        .items
        .iter()
        .enumerate()
        .find_map(|(index, item)| match item {
            Item::Changes { features, .. } => Some((index, features)),
            _ => None,
        })
        .unwrap();
    assert_eq!(features.as_slice(), [hole]);

    app.agent_chat.open = true;
    app.home.open = false;
    let selection = vec![Sel::Feature { id: human_box }];
    app.session.selection = selection.clone();
    let cam = app.cam;
    let target = Sel::Feature { id: hole };
    let show = |app: &mut SolveApp| panel::run(app, &crate::fonts::test_context(), panel::PanelAction::ShowModelChanges(index));
    show(&mut app);
    assert_eq!(app.highlighted(), [selection[0].clone(), target.clone()]);
    assert_eq!(app.session.selection, selection);
    assert_eq!(app.cam, cam);
    let faces = crate::viewport::displayed_selection(&app, &target);
    assert!(!faces.is_empty());
    assert!(faces.iter().all(|face| matches!(face, Sel::Face { body, .. } if body == "Plate")), "{faces:?}");
    assert!(!app.highlighted().contains(&Sel::Feature { id: plate }), "the earlier human edit is outside the card");

    app.run("select.set", json!({"items": []})).unwrap();
    assert_eq!(app.highlighted().as_slice(), std::slice::from_ref(&target), "changing selection keeps the separate model highlight");
    app.home.open = true;
    assert!(!app.highlighted().contains(&target), "Home does not show the model");
    crate::fonts::test_context().run_ui(egui::RawInput::default(), |ui| app.ui(ui)).drop_without_applying_deltas();
    assert!(app.home.open, "the Home frame did not leave Home");
    app.home.open = false;
    assert!(!app.highlighted().contains(&target), "returning from Home does not restore the highlight");
    app.home.open = true;
    show(&mut app);
    app.home.open = false;
    assert!(!app.highlighted().contains(&target), "the control does not arm from Home");
    show(&mut app);
    assert!(app.highlighted().contains(&target));
    show(&mut app);
    assert!(app.highlighted().is_empty());
    show(&mut app);
    undo_changes(&mut app, index);
    assert_eq!(model_changes_index(&app), None);
    assert!(!app.highlighted().contains(&target));
}

#[test]
fn showing_model_changes_does_not_resume_after_the_design_revision_changes() {
    let (mut app, tx) = app_in_a_turn();
    let feature = app.run("solid.box", boxed(0.0)["params"].clone()).unwrap()["feature"].as_u64().unwrap();
    app.agent_chat.turn = None;
    start_turn(&mut app, "change the height".into(), false, None, Vec::new());
    let reply = ask(&tx, "engine.execute", json!({"command": "timeline.edit", "params": {"feature": feature, "set": {"height": "12"}}}));
    frame(&mut app);
    assert_eq!(reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    end_turn(&mut app);
    let (index, features) = app
        .agent_chat
        .items
        .iter()
        .enumerate()
        .find_map(|(index, item)| match item {
            Item::Changes { features, .. } => Some((index, features)),
            _ => None,
        })
        .unwrap();
    assert_eq!(features.as_slice(), [feature]);
    app.agent_chat.open = true;
    app.home.open = false;
    toggle_model_changes(&mut app, index);
    assert_eq!(model_changes_index(&app), Some(index));

    app.run("solid.box", boxed(20.0)["params"].clone()).unwrap();
    assert_eq!(model_changes_index(&app), None);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(model_changes_index(&app), None);

    toggle_model_changes(&mut app, index);
    assert_eq!(model_changes_index(&app), Some(index), "the unchanged completion can be shown again on request");
    app.agent_chat.swap_document(&mut AgentChat::default());
    assert!(app.agent_chat.model_changes_shown.is_none());
}

#[test]
fn show_in_model_omits_a_feature_the_user_overwrites_before_completion() {
    let (mut app, tx) = app_in_a_turn();
    let feature = app.run("solid.box", boxed(0.0)["params"].clone()).unwrap()["feature"].as_u64().unwrap();
    app.agent_chat.turn = None;
    start_turn(&mut app, "change the height and add another box".into(), false, None, Vec::new());
    let reply = ask(&tx, "engine.execute", json!({"command": "timeline.edit", "params": {"feature": feature, "set": {"height": "12"}}}));
    frame(&mut app);
    assert_eq!(reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    app.run("timeline.edit", json!({"feature": feature, "set": {"height": "14"}})).unwrap();

    let reply = ask(&tx, "engine.execute", boxed(25.0));
    frame(&mut app);
    let made = reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["result"]["feature"].as_u64().unwrap();
    end_turn(&mut app);
    let features = app.agent_chat.items.iter().find_map(|item| match item {
        Item::Changes { features, .. } => Some(features.as_slice()),
        _ => None,
    });
    assert_eq!(features, Some([made].as_slice()), "only the feature whose current definition the assistant wrote is offered");
}

/// The conversation knows a design by its revision: the very design the host gave it, never an
/// equal copy, and only the host's own type gets the design back (#13438).
#[test]
fn a_revision_is_the_very_design_not_an_equal_one() {
    let design = Arc::new(String::from("plate"));
    let equal = Arc::new(String::from("plate"));
    let revision = Revision::of(&design);
    assert!(revision.is(&design) && !revision.is(&equal), "an equal design is another design");
    assert!(revision.same(&Revision::of(&design)) && !revision.same(&Revision::of(&equal)));
    assert!(revision.get::<String>().is_some_and(|d| Arc::ptr_eq(&d, &design)), "the host gets its own design back");
    assert!(revision.get::<u32>().is_none(), "and nothing of another type");
}

/// Saving waits for Allow or Deny; Deny answers the agent without running it, Allow runs it.
#[test]
fn file_actions_wait_for_the_user() {
    let (mut app, tx) = app_in_a_turn();
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-approve-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.solidcraft");
    let save = json!({"command": "file.save", "params": {"path": path.to_string_lossy()}, "allow_paths": [dir.to_string_lossy()]});
    let denied = ask(&tx, "engine.execute", save.clone());
    frame(&mut app);
    assert_eq!(app.agent_chat.waiting(), 1);
    assert!(denied.try_recv().is_err(), "nothing answered before the user decides");
    let id = app.agent_chat.held[0].id;
    approve(&mut app, id, false);
    let r = denied.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert!(r["error"].as_str().is_some_and(|e| e.contains("declined")), "{r}");
    assert!(!path.exists());
    let allowed = ask(&tx, "engine.execute", save);
    frame(&mut app);
    let id = app.agent_chat.held[0].id;
    approve(&mut app, id, true);
    frame(&mut app);
    let r = allowed.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert!(path.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent program works under its own permissions, so it saves in any folder its user can, whatever
/// folders Preferences names. A model behind an API, or an agent not known, reaches files only through
/// the app and keeps to its folders; the refusal says where to add one.
#[test]
fn an_agent_program_saves_in_any_folder_and_an_api_model_in_its_own() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-any-folder-{}", std::process::id()));
    let ctx = crate::fonts::test_context();
    let (listed, elsewhere) = (dir.join("listed"), dir.join("Documents"));
    std::fs::create_dir_all(&listed).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    for kind in [Some(agents::Kind::Acp), Some(agents::Kind::Api), Some(agents::Kind::Anthropic), None] {
        let (mut app, tx) = app_in_a_turn();
        app.agent_chat.running_kind = kind;
        app.preferences.ai_permissions = agents::Mode::All;
        app.preferences.agent_allowed_paths = vec![listed.to_string_lossy().into_owned()];
        let mut save = |folder: &std::path::Path| {
            let path = folder.join(format!("{kind:?}.sc"));
            let reply = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.save_as", "params": {"path": path}}));
            assert_eq!(reply["ok"] == true, path.is_file(), "{kind:?}: {reply}");
            reply
        };
        let reply = save(&elsewhere);
        if kind == Some(agents::Kind::Acp) {
            assert_eq!(reply["ok"], true, "{reply}");
        } else {
            let error = reply["error"].as_str().unwrap();
            assert!(error.contains("outside the folders this agent may use") && error.contains("Allowed folders"), "{kind:?}: {error}");
            assert!(!error.contains("--allow-path"), "nobody started a server with it: {error}");
        }
        assert_eq!(save(&listed)["ok"], true, "{kind:?}");
    }
    // The picture an agent program's server takes for itself names no folders, and asks nothing.
    let shot = json!({"path": elsewhere.join("solidcraft-mcp-41-a3").join("shot-1.png")});
    for mode in [agents::Mode::Ask, agents::Mode::Edits, agents::Mode::All] {
        let (mut app, tx) = app_in_a_turn();
        app.agent_chat.running_kind = Some(agents::Kind::Acp);
        app.preferences.ai_permissions = mode;
        let _reply = ask(&tx, "ui.screenshot", shot.clone());
        pump_tools(&mut app);
        assert!(app.agent_chat.held.is_empty() && !app.chat_jobs.held.is_empty(), "{mode:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #34299: a request that names folders of its own (recovery, scratch) may still save into a
/// subfolder of the chat's working folder; a save elsewhere is refused, and the refusal names
/// Preferences > Assistant > Allowed folders.
#[test]
fn a_request_with_folders_may_save_in_the_chat_working_folder() {
    /// Removes the test's own folder even when an assertion fails.
    struct Folder(std::path::PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let base = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-work-{}-{nanos}", std::process::id()));
    std::fs::create_dir(&base).expect("a folder of the test's own, not one left by another run");
    let guard = Folder(base.clone());
    let (work, own, elsewhere) = (base.join("work"), base.join("recovery"), base.join("elsewhere"));
    for d in [work.join("p").join("project"), own.clone(), elsewhere.clone()] {
        std::fs::create_dir_all(d).unwrap();
    }
    let target = work.join("p").join("project").join("bracket.sc");
    let mut params = json!({"command": "file.save", "params": {"path": target.to_string_lossy()}, "allow_paths": [own.to_string_lossy()]});
    add_chat_folders(&mut params, &work, &[" ".into()]);
    add_chat_folders(&mut params, &work, &[]);
    assert_eq!(params["allow_paths"], json!([own.to_string_lossy(), work.to_string_lossy()]), "kept, added once, blanks skipped");
    let session = solidcraft_engine::Session::default();
    let scope = crate::control::request_scope_for_request(&session, "engine.execute", &params, true).unwrap().unwrap();
    assert!(scope.check_new(&target.to_string_lossy()).is_ok());
    let err = scope.check_new(&elsewhere.join("bracket.sc").to_string_lossy()).unwrap_err().to_string();
    assert!(
        err.contains("outside the folders this agent may use")
            && err.contains("Preferences > Assistant > Allowed folders")
            && !err.contains("--allow-path"),
        "{err}"
    );
    // Outside a chat turn the same folders refuse with the flag alone.
    let scope = crate::control::request_scope_for_request(&session, "engine.execute", &params, false).unwrap().unwrap();
    let err = scope.check_new(&elsewhere.join("bracket.sc").to_string_lossy()).unwrap_err().to_string();
    assert!(err.contains("--allow-path") && !err.contains("Preferences"), "{err}");
    // A request without folders of its own gets the working folder and the configured ones.
    let mut bare = json!({"command": "file.save", "params": {}});
    add_chat_folders(&mut bare, &work, &[elsewhere.to_string_lossy().into_owned()]);
    assert_eq!(bare["allow_paths"], json!([work.to_string_lossy(), elsewhere.to_string_lossy()]));
    drop(guard);
}

/// A model behind an API starts its MCP server limited to the chat's working folder. A picture the
/// server takes for itself needs no question and lies in the request's folders, a configured folder
/// counts for as long as it is listed, and any other folder is refused.
#[test]
fn an_api_models_server_keeps_its_folders() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-api-folders-{}", std::process::id()));
    let (listed, outside, scratch) = (dir.join("listed"), dir.join("outside"), dir.join("solidcraft-mcp-41-a3"));
    for d in [&listed, &outside, &scratch] {
        std::fs::create_dir_all(d).unwrap();
    }
    let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
    let allowed = [text(&listed)];
    for kind in [agents::Kind::Api, agents::Kind::Anthropic] {
        assert_eq!(server_folders(kind), vec![working_dir()], "{kind:?}");
    }
    assert!(server_folders(agents::Kind::Acp).is_empty(), "an agent program's server has no limit");

    // The folders its server sends with a request: its scratch folder and those it was started with.
    let sent = json!([text(&scratch), text(&working_dir())]);
    let shot = json!({"path": text(&scratch.join("shot-1.png")), "allow_paths": sent});
    for (request, asks) in [(shot.clone(), false), (json!({"path": text(&outside.join("shot-1.png")), "allow_paths": sent}), true)] {
        let (mut app, tx) = app_in_a_turn();
        app.agent_chat.running_kind = Some(agents::Kind::Api);
        let _reply = ask(&tx, "ui.screenshot", request.clone());
        pump_tools(&mut app);
        assert_eq!(!app.agent_chat.held.is_empty(), asks, "{request}");
    }
    let app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    for (folders, listed_ok) in [(&allowed[..], true), (&[][..], false)] {
        let mut request = shot.clone();
        add_chat_folders(&mut request, &working_dir(), folders);
        let scope = crate::control::request_scope(&app, &request).unwrap().unwrap();
        assert!(scope.check_new(&text(&scratch.join("shot-1.png"))).is_ok());
        assert_eq!(scope.check_new(&text(&listed.join("part.sc"))).is_ok(), listed_ok);
        assert!(scope.check_new(&text(&outside.join("part.sc"))).is_err());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Crash reports and app methods never run for the agent, requests outside a message don't
/// either, and a message stops taking changes at the limit.
#[test]
fn the_gate_refuses_and_limits() {
    let (mut app, tx) = app_in_a_turn();
    assert_eq!(app.preferences.agent_chat_turn_limit, 0, "no limit by default");
    app.preferences.agent_chat_turn_limit = 2;
    let crash = ask(&tx, "engine.execute", json!({"command": "diagnostics.crash_reports", "params": {}}));
    let quit = ask(&tx, "app.quit", json!({"force": true}));
    let ok: Vec<_> = (0..2).map(|i| ask(&tx, "engine.execute", boxed(f64::from(i) * 20.0))).collect();
    let over = ask(&tx, "engine.execute", boxed(80.0));
    let read = ask(&tx, "document.inspect", json!({}));
    frame(&mut app);
    let get = |r: Receiver<Value>| r.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
    assert!(get(crash)["error"].as_str().is_some_and(|e| e.contains("crash reports")));
    assert!(get(quit)["error"].as_str().is_some_and(|e| e.contains("not available")));
    for r in ok {
        assert_eq!(get(r)["ok"], true);
    }
    assert!(get(over)["error"].as_str().is_some_and(|e| e.contains("limit of 2")));
    assert_eq!(get(read)["ok"], true, "reads go on past the limit");
    end_turn(&mut app);
    let late = ask(&tx, "engine.execute", boxed(100.0));
    frame(&mut app);
    assert!(get(late)["error"].as_str().is_some_and(|e| e.contains("no message in progress")));
}

#[test]
fn the_chat_may_read_the_design_revision_without_a_notice_or_change() {
    for mode in agents::Mode::ALL {
        let (mut app, tx) = app_in_a_turn();
        app.preferences.ai_permissions = mode;
        let expected = app.session.execute("document.revision", &json!({})).unwrap();
        let items_before = app.agent_chat.items.len();
        let undo_before = app.session.undo.len();
        let reply = ask(&tx, "document.revision", json!({}));
        frame(&mut app);
        let response = reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
        assert_eq!(response["ok"], true, "{mode:?}: {response}");
        assert_eq!(response["result"], expected, "{mode:?}: {response}");
        assert_eq!(app.session.undo.len(), undo_before);
        assert_eq!(app.agent_chat.items.len(), items_before, "revision reads must not add refusal notices");
        assert_eq!(app.agent_chat.turn.as_ref().unwrap().changes, 0);
    }
}

/// #29607: the agent's tools subscribe to design changes when they start, often with no message
/// in progress. The chat lets them, says nothing about it and counts no change; the reply names
/// the design as `document.revision` does. A subscription sent as a list is still refused.
#[test]
fn the_chat_lets_the_agents_tools_subscribe_without_a_notice_or_a_turn() {
    let (mut app, tx) = app_in_a_turn();
    let get = |r: Receiver<Value>| r.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
    let expected = app.session.execute("document.revision", &json!({})).unwrap();
    let items_before = app.agent_chat.items.len();
    let reply = ask(&tx, "control.subscribe", json!({}));
    frame(&mut app);
    let response = get(reply);
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["result"]["document_id"], expected["document_id"], "{response}");
    assert!(response["result"]["revision"].is_u64(), "{response}");
    assert_eq!(app.agent_chat.items.len(), items_before, "a subscription must not add a refusal notice");
    assert_eq!(app.agent_chat.turn.as_ref().unwrap().changes, 0);
    end_turn(&mut app);
    let items_before = app.agent_chat.items.len();
    let between = ask(&tx, "control.subscribe", json!({}));
    let listed = ask(&tx, "control.subscribe", json!([true]));
    frame(&mut app);
    assert_eq!(get(between)["ok"], true, "no message in progress is needed to watch the design");
    assert!(get(listed)["error"].as_str().is_some_and(|e| e.contains("named fields")));
    assert_eq!(app.agent_chat.items.len(), items_before);
}

#[test]
fn identical_gate_refusals_fold_within_one_turn() {
    let (mut app, tx) = app_in_a_turn();
    for _ in 0..8 {
        let reply = ask(&tx, "document.revision_unknown", json!({}));
        frame(&mut app);
        assert_eq!(reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], false);
        // Other notices between polls must not prevent folding.
        app.agent_chat.notice("between calls", false);
    }
    let refusals = |app: &SolveApp| {
        app.agent_chat
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Notice { text, .. } if text.contains("document.revision_unknown") => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let rows = refusals(&app);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].ends_with("×8"));
    end_turn(&mut app);
    start_turn(&mut app, "another turn".into(), false, None, Vec::new());
    let reply = ask(&tx, "document.revision_unknown", json!({}));
    frame(&mut app);
    assert_eq!(reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], false);
    assert_eq!(refusals(&app).len(), 2, "a new turn gets its own refusal row");
}

#[test]
fn merging_finds_the_turns_start_when_the_history_was_trimmed() {
    // Distinct designs: what counts is which `Arc` a snapshot holds.
    let doc = |_: usize| Arc::new(solidcraft_engine::doc::Document::default());
    let snap = |d: &Arc<solidcraft_engine::doc::Document>| solidcraft_engine::Snapshot::with_doc(d.clone());
    let docs: Vec<_> = (0..6).map(doc).collect();
    let steps: Vec<_> = docs.iter().map(snap).collect();
    // The turn began at depth 3 with docs[3]; the history then lost its oldest step.
    let start = UndoMark { depth: 3, top: Some(steps[2].id) };
    let mut undo = steps[1..6].to_vec();
    assert_eq!(merge_undo(&mut undo, &docs[3], &start, "Agent"), 3);
    assert_eq!(undo.len(), 3);
    assert!(Arc::ptr_eq(&undo[2].doc, &docs[3]) && undo[2].label == "Agent");
    // The step on top at the start is gone too: the first step is found by its design.
    let mut undo = steps[3..6].to_vec();
    assert_eq!(merge_undo(&mut undo, &docs[3], &start, "Agent"), 3);
    // A section step in the turn: the merged step brings back the section before it.
    let mut undo = steps[1..6].to_vec();
    let before = solidcraft_engine::SectionState { hatch: true, ..Default::default() };
    undo[3].section = Some(before.clone());
    merge_undo(&mut undo, &docs[3], &start, "Agent");
    assert_eq!(undo[2].section, Some(before.clone()));
    // A start that is no longer in the history: nothing is merged.
    let mut undo = steps[1..6].to_vec();
    let gone = UndoMark { depth: 3, top: Some(snap(&doc(8)).id) };
    assert_eq!(merge_undo(&mut undo, &doc(9), &gone, "Agent"), 0);
    assert_eq!(undo.len(), 5);
    // A drawing's step among the model's: each part keeps its own steps.
    let mut undo = steps[1..6].to_vec();
    undo[3].part = Some(7);
    assert_eq!(merge_undo(&mut undo, &docs[3], &start, "Agent"), 0);
    assert_eq!(undo.len(), 5);
    // A turn that made no step leaves the user's own last step alone, though a section step
    // keeps the design it began with.
    let mut undo = steps[1..4].to_vec();
    undo[2].section = Some(before.clone());
    undo[2].doc = docs[3].clone();
    let start = UndoMark::of(&undo);
    assert_eq!(merge_undo(&mut undo, &docs[3], &start, "Agent"), 0);
    assert_eq!((undo.len(), undo[2].label.as_str()), (3, ""));
    // A full history of steps that all kept one design (section steps): the turn's steps follow
    // the step on top at its start.
    let step = |i: usize| {
        let mut s = snap(&docs[3]);
        s.label = i.to_string();
        s
    };
    let steps: Vec<_> = (1..6).map(step).collect();
    let start = UndoMark::of(&steps[..3]);
    let mut undo = steps[2..].to_vec();
    assert_eq!(merge_undo(&mut undo, &docs[3], &start, "Agent"), 2);
}

/// What the chat keeps of the undo history says where it stood, without the model its top step
/// goes back to, which the history drops within its own budget.
#[test]
fn a_mark_of_the_undo_history_keeps_no_model() {
    let mut s = solidcraft_engine::Session::default();
    for x in [0, 20] {
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": format!("Box{x}")})).unwrap();
    }
    s.execute("body.rename", &json!({"body": "Box0", "name": "Renamed"})).unwrap();
    assert!(s.undo.last().is_some_and(|step| step.evaluated.is_some()), "the history keeps the model the step goes back to");
    let mark = UndoMark::of(&s.undo);
    assert_eq!(mark.top, s.undo.last().map(|step| step.id), "it keeps which step was on top, not the step");
    assert!(mark.is_at(&s.undo), "and it still says where the history stood");
}

/// A message's merged step belongs to a plugin only when the plugin made every step in it.
#[test]
fn a_merged_message_belongs_to_a_plugin_only_when_it_made_every_step() {
    let docs: Vec<_> = (0..3).map(|_| Arc::new(solidcraft_engine::doc::Document::default())).collect();
    let step = |i: usize, owner: Option<&str>| {
        let mut s = solidcraft_engine::Snapshot::with_doc(docs[i].clone());
        s.plugin_owner = owner.map(String::from);
        s
    };
    let before = step(0, None);
    let start = UndoMark::of(std::slice::from_ref(&before));
    for (second, kept) in [(None, None), (Some("other"), None), (Some("sample"), Some("sample"))] {
        let mut undo = vec![before.clone(), step(1, Some("sample")), step(2, second)];
        assert_eq!(merge_undo(&mut undo, &docs[1], &start, "Agent"), 2);
        assert_eq!(undo[1].plugin_owner.as_deref(), kept, "second step by {second:?}");
    }
}

#[test]
fn merge_undo_counts_commands_across_a_second_merge() {
    let doc = |_: usize| Arc::new(solidcraft_engine::doc::Document::default());
    let snap = |d: &Arc<solidcraft_engine::doc::Document>| solidcraft_engine::Snapshot::with_doc(d.clone());
    let docs: Vec<_> = (0..7).map(doc).collect();
    let steps: Vec<_> = docs.iter().map(snap).collect();
    let start = UndoMark { depth: 1, top: Some(steps[0].id) };

    // First merge collapses 3 single-command steps into one step counting 3 commands.
    let mut undo = steps[0..4].to_vec();
    assert_eq!(merge_undo(&mut undo, &docs[1], &start, "Agent"), 3);
    assert_eq!(undo.len(), 2);
    assert_eq!(undo[1].steps, 3);

    // Two more commands arrive and merge again from the same start mark: total is 5.
    undo.push(snap(&docs[4]));
    undo.push(snap(&docs[5]));
    assert_eq!(merge_undo(&mut undo, &docs[1], &start, "Agent"), 3);
    assert_eq!(undo.len(), 2);
    assert_eq!(undo[1].steps, 5);
}

/// The user's own section step is theirs: a message that changed nothing does not take it over,
/// and the chat's Undo of an agent's changes stops once the user has sectioned since.
#[test]
fn section_steps_stay_the_users() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    app.run("inspect.section", json!({"plane": "XY", "at": 5})).unwrap();
    let (_tx, rx) = channel::<ControlRequest>();
    app.agent_chat.tools_rx = Some(rx);
    app.agent_chat.state = Some(State::Busy);
    start_turn(&mut app, "look".into(), false, None, Vec::new());
    end_turn(&mut app);
    assert_eq!(app.session.undo.len(), 2);
    assert_eq!(app.session.undo.last().map(|s| s.label.as_str()), Some("Section Analysis"));
    assert!(!app.agent_chat.items.iter().any(|i| matches!(i, Item::Changes { .. })));

    let (mut app, tx) = app_in_a_turn();
    let reply = ask(&tx, "engine.execute", boxed(0.0));
    frame(&mut app);
    assert_eq!(reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    end_turn(&mut app);
    let n = app.agent_chat.items.iter().rposition(|i| matches!(i, Item::Changes { .. })).expect("the changes are listed");
    let offered = |app: &SolveApp| UndoMark::current(&app.agent_chat.items, &app.session.undo).is_some();
    assert!(offered(&app), "the chat offers Undo of the agent's changes");
    app.run("inspect.section", json!({"plane": "XY", "at": 5})).unwrap();
    assert!(!offered(&app), "but not once the user has sectioned since");
    undo_changes(&mut app, n);
    assert_eq!(app.session.section.len(), 1, "the user's section stays");
    assert_eq!(app.session.doc.features.len(), 1, "and so does the agent's box");
    assert!(matches!(app.agent_chat.items[n], Item::Changes { undone: false, .. }));
    app.run("edit.undo", json!({})).unwrap();
    assert!(offered(&app), "but again once the user's section is undone");
    undo_changes(&mut app, n);
    assert!(app.session.doc.features.is_empty() && matches!(app.agent_chat.items[n], Item::Changes { undone: true, .. }));
}

/// People who don't want AI never see it: with "Show AI features" off there is no button, the
/// shortcut does nothing, no panel draws, nothing is looked for and nothing starts, even when
/// asked over the control channel. Turned on, the button is there; discovery waits for the panel.
#[test]
fn with_ai_features_off_nothing_of_the_chat_shows_or_runs() {
    use solidcraft_ui_registry::{handle_at, rect_of};
    let mut h = crate::scenario::Harness::new();
    let shortcut = json!({"key": "A", "shift": true, "cmd": true});
    h.app.preferences.ai_features = false;
    h.frames(3);
    assert!(handle_at("titlebar:assistant").is_none(), "no Assistant button");
    h.call("ui.key", shortcut.clone());
    h.frames(3);
    h.call("ui.agent_chat", json!({"open": true, "send": "hello", "connect": true}));
    h.frames(3);
    assert!(!h.app.agent_chat.open && rect_of("agent_chat:panel").is_none(), "no panel");
    assert!(h.app.agent_chat.detection.is_none() && h.app.agent_chat.detecting.is_none(), "nothing looked for");
    assert!(h.app.agent_chat.backend.is_none() && h.app.agent_chat.tools_port.is_none(), "nothing started");
    // The View settings menu has no chat entry either.
    if let Some(view) = handle_at("nav:view") {
        h.call("ui.click", json!({"x": view.x, "y": view.y}));
        h.frames(3);
        assert!(handle_at("view:agent_chat").is_none(), "no menu entry");
        h.call("ui.click", json!({"x": view.x, "y": view.y}));
    }
    // On (the default): the button shows; discovery waits until the panel opens.
    h.app.preferences.ai_features = true;
    h.frames(3);
    assert!(handle_at("titlebar:assistant").is_some(), "the Assistant button");
    assert!(h.app.agent_chat.detection.is_none() && h.app.agent_chat.detecting.is_none(), "nothing looked for yet");
    h.call("ui.key", shortcut.clone());
    h.frames(3);
    assert!(h.app.agent_chat.open && rect_of("agent_chat:panel").is_some(), "Ctrl+Shift+A opens the panel");
    assert!(h.app.agent_chat.detection.is_some() || h.app.agent_chat.detecting.is_some(), "the panel looks for agents");
    assert!(h.app.agent_chat.backend.is_none(), "but starts none until a chat begins");
    // Without the toolbar button the shortcut still works.
    h.app.preferences.ai_toolbar_button = false;
    h.call("ui.key", shortcut);
    h.frames(3);
    assert!(handle_at("titlebar:assistant").is_none() && !h.app.agent_chat.open);
}

#[test]
fn ai_features_and_the_toolbar_button_are_on_by_default() {
    let p = crate::prefs::Prefs::default();
    assert!(p.ai_features && p.ai_toolbar_button);
}

/// Pop out puts the chat in its own window (a native window on the desktop, which can go to
/// another screen; embedded here, where the test context has one viewport), and Dock puts it back
/// in the side panel. The control channel does the same.
#[test]
fn the_chat_pops_out_into_its_own_window_and_docks_back() {
    use solidcraft_ui_registry::{handle_at, rect_of};
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    assert!(rect_of("agent_chat:panel").is_some() && rect_of("agent_chat:window").is_none(), "docked by default");
    assert!(!h.app.preferences.agent_chat_popped);
    h.call("ui.agent_chat", json!({"popped": true}));
    h.frames(3);
    assert!(h.app.preferences.agent_chat_popped);
    assert!(rect_of("agent_chat:panel").is_none(), "the side panel is gone");
    assert!(rect_of("agent_chat:window").is_some(), "the chat is in its own window");
    assert_eq!(status(&h.app)["popped"], json!(true));
    // A window has its own minimise; the strip and the side drag are the docked panel's.
    assert!(handle_at("agent_chat:minimize").is_none() && handle_at("agent_chat:grip").is_none());
    let dock = handle_at("agent_chat:dock").expect("a dock button in the popped-out header");
    h.call("ui.click", json!({"x": dock.x, "y": dock.y}));
    h.frames(3);
    assert!(!h.app.preferences.agent_chat_popped);
    assert!(rect_of("agent_chat:panel").is_some() && rect_of("agent_chat:window").is_none(), "back in the side panel");
    h.call("ui.agent_chat", json!({"popped": true}));
    h.frames(3);
    assert!(rect_of("agent_chat:window").is_some() && rect_of("agent_chat:panel").is_none());
    // Closing the chat keeps where it lives: it opens popped out again.
    h.call("ui.agent_chat", json!({"open": false}));
    h.frames(2);
    assert!(rect_of("agent_chat:window").is_none());
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    assert!(rect_of("agent_chat:window").is_some());
}

/// The saved place is given to the window once, when it opens; after that the system owns it.
/// Given every frame, it chased the system's own rounding: a window that shook a pixel up and
/// down (686, 687, 686…) on a Retina screen.
#[test]
fn the_window_place_is_given_once_when_it_opens() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.preferences.agent_chat_window = Some([1967.0, 160.0, 569.0, 686.0]);
    let owner = egui::ViewportId::from_hash_of("chat owner");
    let first = panel::window_builder(&app.session.doc.name, app.agent_chat.window_placed, &panel::AgentPanelPrefs::read(&app.preferences), owner);
    assert_eq!(first.native_owner, Some(owner));
    assert_eq!(first.position, Some(egui::pos2(1967.0, 160.0)));
    assert_eq!(first.inner_size, Some(egui::vec2(569.0, 686.0)));
    app.agent_chat.window_placed = true;
    app.preferences.agent_chat_window = Some([1967.0, 160.0, 569.0, 687.0]);
    let later = panel::window_builder(&app.session.doc.name, app.agent_chat.window_placed, &panel::AgentPanelPrefs::read(&app.preferences), owner);
    assert_eq!(later.native_owner, Some(owner));
    assert_eq!((later.position, later.inner_size), (None, None), "nothing to move or resize once it is open");
    assert!(later.title.is_some());
    // Docked or closed, the next pop-out opens at the saved place again.
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true, "popped": true}));
    h.frames(2);
    assert!(h.app.agent_chat.window_placed);
    h.call("ui.agent_chat", json!({"popped": false}));
    h.frames(2);
    assert!(!h.app.agent_chat.window_placed);
    h.call("ui.agent_chat", json!({"popped": true}));
    h.frames(2);
    h.call("ui.agent_chat", json!({"open": false}));
    h.frames(2);
    assert!(!h.app.agent_chat.window_placed);
}

/// macOS shows the text cursor only in the active window: the chat's own window becomes active
/// when the pointer comes over its text box from the app's main window, and never takes the focus
/// from another app.
#[test]
fn the_chat_window_takes_the_focus_for_its_text_box_from_the_main_window_only() {
    assert!(panel::take_focus_for_text(true, true, Some(false), Some(true)));
    assert!(!panel::take_focus_for_text(true, true, Some(false), Some(false)), "another app is active");
    assert!(!panel::take_focus_for_text(true, true, Some(true), Some(false)), "already active");
    assert!(!panel::take_focus_for_text(true, false, Some(false), Some(true)), "not over the text box");
    assert!(!panel::take_focus_for_text(false, true, Some(false), Some(true)), "docked: the main window shows it");
    assert!(!panel::take_focus_for_text(true, true, None, Some(true)), "unknown: leave it");
}

/// Whether the chat is popped out, and its window's place and size, are preferences; ones saved
/// before they existed load docked, and an unusable saved place is ignored.
#[test]
fn the_popped_out_window_and_its_place_are_remembered() {
    use crate::prefs::Prefs;
    let mut p = Prefs::default();
    assert!(!p.agent_chat_popped && p.agent_chat_window.is_none());
    p.agent_chat_popped = true;
    p.agent_chat_window = Some([-1600.0, 80.0, 420.0, 700.0]);
    let back: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert!(back.agent_chat_popped);
    assert_eq!(back.agent_chat_window, Some([-1600.0, 80.0, 420.0, 700.0]), "a place on a screen left of the main one is kept");
    let mut old = serde_json::to_value(Prefs::default()).unwrap();
    old.as_object_mut().unwrap().remove("agent_chat_popped");
    old.as_object_mut().unwrap().remove("agent_chat_window");
    let old: Prefs = serde_json::from_value(old).unwrap();
    assert!(!old.agent_chat_popped && old.agent_chat_window.is_none());
    assert_eq!(panel::window_place(Some([10.0, 20.0, 400.0, 600.0])), Some(([10.0, 20.0], [400.0, 600.0])));
    for bad in [[f32::NAN, 0.0, 400.0, 600.0], [0.0, 0.0, 10.0, 600.0], [0.0, 0.0, 400.0, f32::INFINITY], [1e9, 0.0, 400.0, 600.0]] {
        assert_eq!(panel::window_place(Some(bad)), None, "{bad:?}");
    }
}

/// "Ask every time": a modelling command waits for Allow; "Always allow" lets the same command
/// through from then on for this agent. "Allow everything": even a save runs without a question.
#[test]
fn permission_modes_decide_what_asks() {
    let (mut app, tx) = app_in_a_turn();
    app.agent_chat.running_id = "claude".into();
    app.preferences.ai_permissions = agents::Mode::Ask;
    let first = ask(&tx, "engine.execute", boxed(0.0));
    frame(&mut app);
    assert_eq!(app.agent_chat.waiting(), 1, "a modelling command asks");
    let id = app.agent_chat.held[0].id;
    approve_always(&mut app, id);
    frame(&mut app);
    assert_eq!(first.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    assert!(agents::always_allowed(&app.preferences, "claude", "solid.box"));
    let second = ask(&tx, "engine.execute", boxed(20.0));
    frame(&mut app);
    assert_eq!(app.agent_chat.waiting(), 0, "remembered");
    assert_eq!(second.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    // Another agent keeps asking.
    app.agent_chat.running_id = "codex".into();
    let _third = ask(&tx, "engine.execute", boxed(40.0));
    frame(&mut app);
    assert_eq!(app.agent_chat.waiting(), 1);
    decline_all(&mut app, "test");
    // Allow everything, set for this agent only.
    app.preferences.agent_permissions.insert("codex".into(), agents::Mode::All);
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-all-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("b.solidcraft");
    let save = ask(
        &tx,
        "engine.execute",
        json!({"command": "file.save", "params": {"path": path.to_string_lossy()}, "allow_paths": [dir.to_string_lossy()]}),
    );
    frame(&mut app);
    frame(&mut app);
    assert_eq!(app.agent_chat.waiting(), 0);
    assert_eq!(save.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    // Crash reports stay off limits whatever the mode.
    let crash = ask(&tx, "engine.execute", json!({"command": "diagnostics.crash_reports"}));
    frame(&mut app);
    assert_eq!(crash.recv_timeout(std::time::Duration::from_secs(5)).unwrap()["ok"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

/// "Always allow" on a modelling batch covers modelling batches only: a later batch that saves
/// still asks, and allowing that one always remembers the save, not "batch".
#[test]
fn always_allowing_one_batch_does_not_allow_a_later_batchs_file_steps() {
    let (mut app, tx) = app_in_a_turn();
    app.agent_chat.running_id = "claude".into();
    app.preferences.ai_permissions = agents::Mode::Ask;
    let modelling = json!({"commands": [{"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1}}]});
    let first = ask(&tx, "engine.batch", modelling.clone());
    frame(&mut app);
    assert_eq!(app.agent_chat.waiting(), 1, "a modelling batch asks");
    let id = app.agent_chat.held[0].id;
    approve_always(&mut app, id);
    frame(&mut app);
    assert_eq!(first.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    assert!(agents::always_allowed(&app.preferences, "claude", "batch"));
    let _second = ask(&tx, "engine.batch", modelling);
    frame(&mut app);
    assert_eq!(app.agent_chat.waiting(), 0, "modelling batches are remembered");
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-batch-always-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let saving = json!({
        "commands": [{"command": "solid.box"}, {"command": "FILE.SAVE", "params": {"path": dir.join("x.solidcraft").to_string_lossy()}}],
        "allow_paths": [dir.to_string_lossy()],
    });
    let _third = ask(&tx, "engine.batch", saving.clone());
    frame(&mut app);
    assert_eq!(app.agent_chat.waiting(), 1, "a batch that saves still asks");
    let id = app.agent_chat.held[0].id;
    approve_always(&mut app, id);
    assert!(agents::always_allowed(&app.preferences, "claude", "file.save"));
    decline_all(&mut app, "test");
    let _fourth = ask(&tx, "engine.batch", saving);
    frame(&mut app);
    assert_eq!(app.agent_chat.waiting(), 0, "the save itself was allowed always");
    let exporting = json!({"commands": [{"command": "file.export", "params": {"path": dir.join("x.stl").to_string_lossy()}}], "allow_paths": [dir.to_string_lossy()]});
    let _fifth = ask(&tx, "engine.batch", exporting);
    frame(&mut app);
    assert_eq!(app.agent_chat.waiting(), 1, "an export was never allowed");
    decline_all(&mut app, "test");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The agent's own questions: SolidCraft's tools are allowed (its gate checks them) and an earlier
/// "Always allow" answers by itself, neither with a line in the chat; anything else is asked.
#[test]
fn the_agents_own_questions_are_answered_by_the_mode_or_asked() {
    let (mut app, script, _ctx) = app_with_script();
    app.agent_chat.running_id = "claude".into();
    let opts = || {
        vec![
            PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
            PermissionOption { id: "always".into(), name: "Always".into(), kind: "allow_always".into() },
            PermissionOption { id: "no".into(), name: "Reject".into(), kind: "reject_once".into() },
        ]
    };
    let answer = |key: u64| script.calls().into_iter().rev().find(|c| c.starts_with(&format!("permission: {key} ")));
    let before = app.agent_chat.items.len();
    on_permission(&mut app, question(1, "mcp__solidcraft-app__batch".into(), Some("other"), opts(), None));
    assert_eq!(answer(1).as_deref(), Some("permission: 1 Some(\"allow\")"));
    assert_eq!(app.agent_chat.items.len(), before, "SolidCraft's own tool leaves nothing in the chat");
    on_permission(&mut app, question(2, "Run ls".into(), None, opts(), None));
    assert!(matches!(app.agent_chat.items.last(), Some(Item::Permission { answer: None, .. })));
    let n = app.agent_chat.items.len() - 1;
    answer_permission(&mut app, n, Some("always"));
    assert!(agents::always_allowed(&app.preferences, "claude", "Run ls"));
    let before = app.agent_chat.items.len();
    on_permission(&mut app, question(3, "Run ls".into(), None, opts(), None));
    assert_eq!(answer(3).as_deref(), Some("permission: 3 Some(\"always\")"), "remembered");
    assert_eq!(app.agent_chat.items.len(), before, "a remembered answer leaves nothing in the chat");
}

/// An automatic answer never leaves an "Auto-allowed" line in the chat, whatever answered it:
/// SolidCraft's own tool, a remembered "Always allow" or Allow everything. A question nothing
/// answers still goes to the user, and a declined read still says so.
#[test]
fn automatic_answers_leave_nothing_in_the_chat() {
    let (mut app, script, _ctx) = app_with_script();
    app.agent_chat.running_id = "codex".into();
    let opts = || {
        vec![
            PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
            PermissionOption { id: "always".into(), name: "Always".into(), kind: "allow_always".into() },
            PermissionOption { id: "no".into(), name: "Reject".into(), kind: "reject_once".into() },
        ]
    };
    let answer = |key: u64| script.calls().into_iter().rev().find(|c| c.starts_with(&format!("permission: {key} ")));
    let before = app.agent_chat.items.len();
    app.preferences.agent_permissions.insert("codex".into(), agents::Mode::Ask);
    on_permission(&mut app, question(1, "mcp__solidcraft-app__find_commands".into(), Some("other"), opts(), None));
    assert_eq!(answer(1).as_deref(), Some("permission: 1 Some(\"allow\")"), "SolidCraft's own tool");
    agents::remember(&mut app.preferences, "codex", "Run make");
    on_permission(&mut app, question(2, "Run make".into(), Some("execute"), opts(), None));
    assert_eq!(answer(2).as_deref(), Some("permission: 2 Some(\"always\")"), "remembered");
    app.preferences.agent_permissions.insert("codex".into(), agents::Mode::All);
    on_permission(&mut app, question(3, "Run ls".into(), Some("execute"), opts(), None));
    assert_eq!(answer(3).as_deref(), Some("permission: 3 Some(\"allow\")"), "Allow everything");
    assert_eq!(app.agent_chat.items.len(), before, "no line for any of them: {:?}", app.agent_chat.items.len());
    app.preferences.agent_permissions.insert("codex".into(), agents::Mode::Ask);
    on_permission(&mut app, question(4, "Run rm".into(), Some("execute"), opts(), None));
    assert!(matches!(app.agent_chat.items.last(), Some(Item::Permission { key: 4, answer: None, .. })), "still asked");
}

/// A file whose line the message's cap cut off was never named to the agent, so it doesn't count
/// as attached (Review: every file sent by path was taken as named).
#[test]
fn a_path_cut_off_by_the_cap_is_not_read_without_asking() {
    let d = attachable("cut-path");
    let (mut app, script, ctx) = app_with_script();
    with_coding_agent(&mut app);
    attach_path(&mut app, &at(&d, "brief.md")).unwrap();
    send(&mut app, &ctx, "x".repeat(MAX_PROMPT));
    assert!(!text_of(&script.prompts()[0]).contains("brief.md"), "cut off by the cap");
    assert!(!app.agent_chat.attached_by_path(&d.join("brief.md")));
    ended(&script, "");
    poll(&mut app, &ctx);
    attach_path(&mut app, &at(&d, "brief.md")).unwrap();
    send(&mut app, &ctx, "now this".into());
    assert!(text_of(&script.prompts()[1]).contains("brief.md"));
    assert!(app.agent_chat.attached_by_path(&d.join("brief.md")));
    let _ = std::fs::remove_dir_all(&d);
}

/// Claude Code's own read tools ask before every read. A read inside a file or folder sent by
/// path in this conversation is answered at once, and the chat says so. Any other is declined
/// without asking, even under Allow everything with the title remembered: a read before anything
/// was sent, of anything else, stepping out of the folder, through a link in it that leads out,
/// or after New chat. Another agent's reads are its own, and go through the user's mode.
#[test]
fn claude_code_reads_only_what_was_sent_by_path() {
    let d = attachable("reads");
    let (photos, outside) = (d.join("photos"), d.join("outside"));
    std::fs::create_dir_all(&photos).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(photos.join("a.jpg"), b"x").unwrap();
    std::fs::write(outside.join("secret.txt"), b"x").unwrap();
    let (mut app, script, ctx) = app_with_script();
    with_coding_agent(&mut app);
    app.agent_chat.running_id = "claude-test".into();
    app.preferences.agent_permissions.insert("claude-test".into(), agents::Mode::All);
    let opts = || {
        vec![
            PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
            PermissionOption { id: "always".into(), name: "Always".into(), kind: "allow_always".into() },
            PermissionOption { id: "no".into(), name: "Reject".into(), kind: "reject_once".into() },
        ]
    };
    let answer = |key: u64| script.calls().into_iter().rev().find(|c| c.starts_with(&format!("permission: {key} ")));
    let declined = |key: u64| answer(key).as_deref() == Some(&*format!("permission: {key} Some(\"no\")"));
    let photo = photos.join("a.jpg");
    let secret = outside.join("secret.txt");
    on_permission(&mut app, question(1, "Read photos/a.jpg".into(), Some("read"), opts(), Some(&photo)));
    assert!(declined(1), "nothing was sent by path yet: {:?}", script.calls());
    assert!(matches!(app.agent_chat.items.last(), Some(Item::Notice { text, error: false, .. }) if text.contains("Read photos/a.jpg")));
    attach_path(&mut app, &photos.to_string_lossy()).unwrap();
    send(&mut app, &ctx, "look at these".into());
    let before = app.agent_chat.items.len();
    on_permission(&mut app, question(2, "Read photos/a.jpg".into(), Some("read"), opts(), Some(&photo)));
    assert_eq!(answer(2).as_deref(), Some("permission: 2 Some(\"allow\")"));
    assert_eq!(app.agent_chat.items.len(), before, "answered at once, with nothing in the chat");
    on_permission(&mut app, question(3, "Find photos".into(), Some("search"), opts(), Some(&photos)));
    assert_eq!(answer(3).as_deref(), Some("permission: 3 Some(\"allow\")"), "the folder itself");
    agents::remember(&mut app.preferences, "claude-test", "Read secret.txt");
    on_permission(&mut app, question(4, "Read secret.txt".into(), Some("read"), opts(), Some(&secret)));
    assert!(declined(4), "outside what was sent, though remembered and under Allow everything");
    on_permission(&mut app, question(5, "Read secret.txt".into(), Some("read"), opts(), Some(&photos.join("../outside/secret.txt"))));
    assert!(declined(5), "stepping out of the folder");
    on_permission(&mut app, question(6, "Find /".into(), Some("search"), opts(), None));
    assert!(declined(6), "a pattern that can't be checked");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, photos.join("link.txt")).unwrap();
        on_permission(&mut app, question(7, "Read link.txt".into(), Some("read"), opts(), Some(&photos.join("link.txt"))));
        assert!(declined(7), "a link in the folder that leads out of it");
    }
    assert!(!app.agent_chat.items.iter().any(|i| matches!(i, Item::Permission { .. })), "nothing waits for the user");
    new_chat(&mut app);
    on_permission(&mut app, question(8, "Read photos/a.jpg".into(), Some("read"), opts(), Some(&photo)));
    assert!(declined(8), "a new chat starts with nothing sent");

    app.agent_chat.running_id = "codex".into();
    app.preferences.agent_permissions.insert("codex".into(), agents::Mode::Ask);
    app.agent_chat.items.clear();
    on_permission(&mut app, question(9, "Read secret.txt".into(), Some("read"), opts(), Some(&secret)));
    assert!(matches!(app.agent_chat.items.last(), Some(Item::Permission { answer: None, .. })), "another agent's read goes to the user");
    let _ = std::fs::remove_dir_all(&d);
}

/// Claude Code's own read and search tools (`Read`, `Find`/`Glob`, `grep`) may also read files and
/// folders inside any folder the user explicitly listed under Preferences → Assistant → Allowed
/// Folders (`agent_allowed_paths`), without attaching them to each chat. Reads outside those
/// folders, path-traversal steps, symlinks escaping the folder, and all writes remain declined.
#[test]
fn claude_code_reads_files_in_allowed_folders() {
    let d = attachable("allowed_folders");
    let (library, sub, outside) = (d.join("library"), d.join("library").join("bearings"), d.join("outside"));
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let part_note = sub.join("bk25.txt");
    let secret = outside.join("secret.txt");
    std::fs::write(&part_note, b"bk25").unwrap();
    std::fs::write(&secret, b"secret").unwrap();

    let (mut app, script, _ctx) = app_with_script();
    with_coding_agent(&mut app);
    app.agent_chat.running_id = "claude-test".into();
    app.preferences.agent_permissions.insert("claude-test".into(), agents::Mode::All);
    app.preferences.agent_allowed_paths.push(library.to_string_lossy().into_owned());

    let opts = || {
        vec![
            PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
            PermissionOption { id: "always".into(), name: "Always".into(), kind: "allow_always".into() },
            PermissionOption { id: "no".into(), name: "Reject".into(), kind: "reject_once".into() },
        ]
    };
    let answer = |key: u64| script.calls().into_iter().rev().find(|c| c.starts_with(&format!("permission: {key} ")));
    let declined = |key: u64| answer(key).as_deref() == Some(&*format!("permission: {key} Some(\"no\")"));

    // Read a file inside an allowed folder (not attached in the chat).
    let before = app.agent_chat.items.len();
    on_permission(&mut app, question(1, format!("Read {}", part_note.display()), Some("read"), opts(), Some(&part_note)));
    assert_eq!(answer(1).as_deref(), Some("permission: 1 Some(\"allow\")"), "file inside allowed folder");
    assert_eq!(app.agent_chat.items.len(), before, "answered at once without chat noise");

    // Find/Glob on the allowed folder and a nested subfolder.
    on_permission(&mut app, question(2, format!("Find `{}` `*`", sub.display()), Some("search"), opts(), Some(&sub)));
    assert_eq!(answer(2).as_deref(), Some("permission: 2 Some(\"allow\")"), "nested subfolder inside allowed folder");
    on_permission(&mut app, question(3, format!("Find `{}` `*`", library.display()), Some("search"), opts(), Some(&library)));
    assert_eq!(answer(3).as_deref(), Some("permission: 3 Some(\"allow\")"), "allowed folder itself");

    // Reads outside allowed folders and path traversal remain declined.
    agents::remember(&mut app.preferences, "claude-test", "Read secret.txt");
    on_permission(&mut app, question(4, "Read secret.txt".into(), Some("read"), opts(), Some(&secret)));
    assert!(declined(4), "outside allowed folders");
    on_permission(&mut app, question(5, "Read secret.txt".into(), Some("read"), opts(), Some(&library.join("../outside/secret.txt"))));
    assert!(declined(5), "stepping out of allowed folder");

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, sub.join("escape.txt")).unwrap();
        on_permission(&mut app, question(6, "Read escape.txt".into(), Some("read"), opts(), Some(&sub.join("escape.txt"))));
        assert!(declined(6), "symlink escaping allowed folder");
    }

    // Writes inside an allowed folder remain strictly declined (read-only confinement).
    let write_q = Question {
        claude_tool: Some("Write".into()),
        writes: Some(sub.join("new.txt")),
        ..question(7, format!("Write {}", sub.join("new.txt").display()), Some("edit"), opts(), None)
    };
    on_permission(&mut app, write_q);
    assert!(declined(7), "writes remain blocked even inside allowed folders");

    // Allowed folders persist across New chat, are ignored while organization policy locks
    // `ai_permissions`, and removing the folder immediately revokes access.
    new_chat(&mut app);
    on_permission(&mut app, question(8, format!("Read {}", part_note.display()), Some("read"), opts(), Some(&part_note)));
    assert_eq!(answer(8).as_deref(), Some("permission: 8 Some(\"allow\")"), "allowed folder persists after New chat");
    for mode in ["ask", "all"] {
        app.policy = crate::policy::Policy::from_json(&format!(r#"{{"AiPermissions": "{mode}"}}"#));
        crate::policy::enforce(&mut app);
        let key = if mode == "ask" { 9 } else { 10 };
        on_permission(&mut app, question(key, format!("Read {}", part_note.display()), Some("read"), opts(), Some(&part_note)));
        assert!(declined(key), "allowed folder ignored when AiPermissions policy locks ai_permissions ({mode})");
    }
    app.policy = crate::policy::Policy::default();
    app.preferences.agent_allowed_paths.clear();
    on_permission(&mut app, question(11, format!("Read {}", part_note.display()), Some("read"), opts(), Some(&part_note)));
    assert!(declined(11), "removing folder from Preferences revokes read access");

    let _ = std::fs::remove_dir_all(&d);
}

/// Claude Code saves a tool result too long to return whole in its session's `tool-results` folder
/// and tells the agent to read it from there: its own `Read` and `grep` may read that folder and
/// the files right in it without asking, in its project folder only. Its other sessions' folders
/// in the same project are its own too; anything next to them, deeper, in another project or
/// reached by a link stays declined, as does a write there.
#[test]
fn claude_code_reads_back_its_saved_tool_results() {
    let d = attachable("tool_results");
    let claude = d.join("claude");
    let cwd = std::path::Path::new("/Users/me/Library/Application Support/SolidCraft/agent-chat/work");
    let project = acp::claude_project_dir(&claude, cwd).unwrap();
    assert_eq!(project, claude.join("projects").join("-Users-me-Library-Application-Support-SolidCraft-agent-chat-work"));
    assert_eq!(
        acp::claude_project_dir(&claude, std::path::Path::new("/Users/Проєкт/w")).unwrap(),
        claude.join("projects").join("-Users--------w"),
        "one dash per UTF-16 unit, as Claude Code names it"
    );
    assert!(acp::claude_project_dir(&claude, &std::path::PathBuf::from(format!("/{}", "a".repeat(200)))).is_none(), "shortened with a hash");
    let results = project.join("3392f191").join(acp::TOOL_RESULTS_FOLDER);
    let other_session = project.join("24425b08").join(acp::TOOL_RESULTS_FOLDER);
    let other_project = claude.join("projects").join("-Users-me-elsewhere").join("s").join(acp::TOOL_RESULTS_FOLDER);
    for dir in [&results, &other_session, &other_project, &results.join("deeper")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let saved = results.join("mcp-solidcraft-app-inspect_design-17.txt");
    for f in
        [&saved, &other_session.join("b.txt"), &other_project.join("c.txt"), &results.join("deeper").join("d.txt"), &project.join("3392f191.jsonl")]
    {
        std::fs::write(f, b"{}").unwrap();
    }

    let (mut app, script, _ctx) = app_with_script();
    with_coding_agent(&mut app);
    app.agent_chat.running_id = "claude-test".into();
    app.preferences.agent_permissions.insert("claude-test".into(), agents::Mode::Ask);
    let opts = || {
        vec![
            PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
            PermissionOption { id: "no".into(), name: "Reject".into(), kind: "reject_once".into() },
        ]
    };
    let answer = |key: u64| script.calls().into_iter().rev().find(|c| c.starts_with(&format!("permission: {key} ")));
    let allowed = |key: u64| answer(key).as_deref() == Some(&*format!("permission: {key} Some(\"allow\")"));
    let declined = |key: u64| answer(key).as_deref() == Some(&*format!("permission: {key} Some(\"no\")"));
    let read = |key: u64, path: &std::path::Path| question(key, format!("Read {}", path.display()), Some("read"), opts(), Some(path));

    on_permission(&mut app, read(1, &saved));
    assert!(declined(1), "no project folder before the agent starts");
    app.agent_chat.results = Some(project.clone());
    let before = app.agent_chat.items.len();
    on_permission(&mut app, read(2, &saved));
    assert!(allowed(2), "its saved result, under Ask: {:?}", script.calls());
    assert_eq!(app.agent_chat.items.len(), before, "answered at once, with nothing in the chat");
    on_permission(&mut app, question(3, "grep \"faces\"".into(), Some("search"), opts(), Some(&results)));
    assert!(allowed(3), "grep over the folder");
    on_permission(&mut app, read(4, &other_session.join("b.txt")));
    assert!(allowed(4), "an earlier session in the same working folder");

    let refused = [
        other_project.join("c.txt"),
        results.join("deeper").join("d.txt"),
        project.join("3392f191.jsonl"),
        project.clone(),
        results.join("../../3392f191.jsonl"),
        results.join("missing.txt"),
    ];
    for (n, path) in refused.iter().enumerate() {
        let key = 10 + n as u64;
        on_permission(&mut app, read(key, path));
        assert!(declined(key), "{}", path.display());
    }
    #[cfg(unix)]
    {
        let outside = d.join("secret.txt");
        std::fs::write(&outside, b"x").unwrap();
        std::os::unix::fs::symlink(&outside, results.join("link.txt")).unwrap();
        on_permission(&mut app, read(20, &results.join("link.txt")));
        assert!(declined(20), "a link in the folder that leads out of it");
    }
    let write = Question {
        claude_tool: Some("Write".into()),
        writes: Some(results.join("new.txt")),
        ..question(21, format!("Write {}", results.join("new.txt").display()), Some("edit"), opts(), None)
    };
    on_permission(&mut app, write);
    assert!(declined(21), "it only reads there");

    app.agent_chat.running_id = "codex".into();
    app.preferences.agent_permissions.insert("codex".into(), agents::Mode::Ask);
    app.agent_chat.items.clear();
    on_permission(&mut app, read(22, &saved));
    assert!(matches!(app.agent_chat.items.last(), Some(Item::Permission { answer: None, .. })), "another agent's read goes to the user");
    let _ = std::fs::remove_dir_all(&d);
}

/// Claude Code's adapter started by a command that doesn't name it (a wrapper script, `node
/// …/dist/index.js`) reads nothing unsent either, under Allow everything: a question the adapter
/// names as one of its read tools is declined, while the same question from an agent that names
/// no tool goes through the mode. A read that ran without asking stops the message (#16458 review).
#[test]
fn a_claude_adapter_started_another_way_reads_nothing_unsent() {
    let d = attachable("wrapped");
    let outside = d.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let secret = outside.join("secret.txt");
    std::fs::write(&secret, b"x").unwrap();
    let (mut app, script, ctx) = app_with_script();
    app.preferences.agents.push(agents::AgentConfig {
        id: "wrapped".into(),
        name: "Claude Code (wrapper)".into(),
        command: "node /opt/claude/node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js".into(),
        ..Default::default()
    });
    app.agent_chat.agent_id = Some("wrapped".into());
    app.agent_chat.running_id = "wrapped".into();
    app.preferences.agent_permissions.insert("wrapped".into(), agents::Mode::All);
    assert!(!runs_claude_code(&app), "its command doesn't name the adapter");
    let opts = || {
        vec![
            PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
            PermissionOption { id: "no".into(), name: "Reject".into(), kind: "reject_once".into() },
        ]
    };
    let answer = |key: u64| script.calls().into_iter().rev().find(|c| c.starts_with(&format!("permission: {key} ")));
    on_permission(
        &mut app,
        Question { claude_tool: Some("Read".into()), ..question(1, format!("Read {}", secret.display()), Some("read"), opts(), Some(&secret)) },
    );
    assert_eq!(answer(1).as_deref(), Some("permission: 1 Some(\"no\")"), "Read /outside under Allow everything");
    on_permission(&mut app, Question { claude_tool: Some("Glob".into()), ..question(2, "Find **".into(), Some("search"), opts(), None) });
    assert_eq!(answer(2).as_deref(), Some("permission: 2 Some(\"no\")"), "a listing it can't check");
    on_permission(&mut app, question(3, format!("Read {}", secret.display()), Some("read"), opts(), Some(&secret)));
    assert_eq!(answer(3).as_deref(), Some("permission: 3 Some(\"allow\")"), "an agent naming no tool: its mode answers");
    let write = Question { claude_tool: Some("Write".into()), ..question(4, format!("Write {}", secret.display()), Some("edit"), opts(), None) };
    on_permission(&mut app, Question { writes: Some(secret.clone()), ..write });
    assert_eq!(answer(4).as_deref(), Some("permission: 4 Some(\"no\")"), "a write it names, not its plan");

    send(&mut app, &ctx, "look".into());
    script.report(Event::Unasked { tool: "Read".into() });
    poll(&mut app, &ctx);
    assert!(script.calls().iter().any(|c| c == "cancel"), "the message stops: {:?}", script.calls());
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::Notice { text, error: true, .. } if text.contains("Read"))));
    let _ = std::fs::remove_dir_all(&d);
}

/// A permission question with no file to write and no plan.
fn question(key: u64, title: String, kind: Option<&str>, options: Vec<PermissionOption>, reads: Option<&std::path::Path>) -> Question {
    Question {
        key,
        title,
        kind: kind.map(str::to_string),
        options,
        reads: reads.map(std::path::Path::to_path_buf),
        writes: None,
        plan: None,
        claude_tool: None,
    }
}

/// Claude Code's write tools are on only for its plan (#19571). Writing a Markdown file right in
/// its plan folder is allowed at once, and the chat says so; any other write is declined without a
/// question, even under Allow everything or after "Always allow": outside the folder, stepping out
/// of it, not Markdown, in a folder below it, through a link in it that leads out or to nothing,
/// a path that isn't absolute, or before the agent started. Another agent's write goes through the
/// user's mode as before, even in the plan folder.
#[test]
fn claude_code_writes_only_its_plan() {
    let d = attachable("plans");
    let plans = d.join("plans");
    std::fs::create_dir_all(plans.join("deeper")).unwrap();
    let (mut app, script, _ctx) = app_with_script();
    with_coding_agent(&mut app);
    app.agent_chat.running_id = "claude-test".into();
    app.preferences.agent_permissions.insert("claude-test".into(), agents::Mode::All);
    let opts = || {
        vec![
            PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
            PermissionOption { id: "always".into(), name: "Always allow".into(), kind: "allow_always".into() },
            PermissionOption { id: "no".into(), name: "Reject".into(), kind: "reject_once".into() },
        ]
    };
    let write = |key: u64, path: std::path::PathBuf| Question {
        key,
        title: format!("Write {}", path.display()),
        kind: Some("edit".into()),
        options: opts(),
        reads: None,
        writes: Some(path),
        plan: None,
        claude_tool: None,
    };
    let answered = |script: &Script, key: u64| script.calls().iter().rev().find(|c| c.starts_with(&format!("permission: {key} "))).cloned();
    on_permission(&mut app, write(1, plans.join("plan-a.md")));
    assert_eq!(answered(&script, 1).as_deref(), Some("permission: 1 Some(\"no\")"), "no plan folder before the agent starts");
    app.agent_chat.plans = Some(plans.clone());
    let before = app.agent_chat.items.len();
    on_permission(&mut app, write(2, plans.join("plan-a.md")));
    assert_eq!(answered(&script, 2).as_deref(), Some("permission: 2 Some(\"allow\")"));
    assert_eq!(app.agent_chat.items.len(), before, "allowed with nothing in the chat");
    std::fs::write(plans.join("plan-a.md"), "# Plan").unwrap();
    on_permission(&mut app, write(3, plans.join("plan-a.md")));
    assert_eq!(answered(&script, 3).as_deref(), Some("permission: 3 Some(\"allow\")"), "a plan being revised");
    // It may read its plan back; any other read of a file not sent by path is declined.
    let read = |key: u64, path: std::path::PathBuf| Question {
        key,
        title: format!("Read {}", path.display()),
        kind: Some("read".into()),
        options: opts(),
        reads: Some(path),
        writes: None,
        plan: None,
        claude_tool: None,
    };
    let before = app.agent_chat.items.len();
    on_permission(&mut app, read(4, plans.join("plan-a.md")));
    assert_eq!(answered(&script, 4).as_deref(), Some("permission: 4 Some(\"allow\")"), "reading its plan back");
    assert_eq!(app.agent_chat.items.len(), before, "read back with nothing in the chat");
    std::fs::write(d.join("notes.md"), "x").unwrap();
    on_permission(&mut app, read(5, d.join("notes.md")));
    assert_eq!(answered(&script, 5).as_deref(), Some("permission: 5 Some(\"no\")"), "any other read");
    std::fs::remove_file(d.join("notes.md")).unwrap();
    agents::remember(&mut app.preferences, "claude-test", &format!("Write {}", d.join("notes.md").display()));
    let elsewhere = [
        d.join("notes.md"),
        plans.join("../notes.md"),
        plans.join("plan.txt"),
        plans.join("deeper/plan.md"),
        d.join("missing/plan.md"),
        std::path::PathBuf::from("plans/plan-a.md"),
    ];
    for (n, path) in elsewhere.into_iter().enumerate() {
        let key = 10 + n as u64;
        on_permission(&mut app, write(key, path.clone()));
        assert_eq!(answered(&script, key), Some(format!("permission: {key} Some(\"no\")")), "{}", path.display());
        assert!(matches!(app.agent_chat.items.last(), Some(Item::Notice { text, error: false, .. }) if text.contains(&*path.to_string_lossy())));
    }
    #[cfg(unix)]
    {
        std::fs::write(d.join("outside.md"), "x").unwrap();
        std::os::unix::fs::symlink(d.join("outside.md"), plans.join("link.md")).unwrap();
        on_permission(&mut app, write(20, plans.join("link.md")));
        assert_eq!(answered(&script, 20).as_deref(), Some("permission: 20 Some(\"no\")"), "a link in the folder that leads out of it");
        std::os::unix::fs::symlink(d.join("not-yet.md"), plans.join("dangling.md")).unwrap();
        on_permission(&mut app, write(22, plans.join("dangling.md")));
        assert_eq!(answered(&script, 22).as_deref(), Some("permission: 22 Some(\"no\")"), "a link in the folder to nothing yet");
        std::os::unix::fs::symlink(&plans, d.join("plans-link")).unwrap();
        on_permission(&mut app, write(21, d.join("plans-link").join("plan-b.md")));
        assert_eq!(answered(&script, 21).as_deref(), Some("permission: 21 Some(\"allow\")"), "the folder reached through a link");
    }
    assert_eq!(app.agent_chat.waiting(), 0, "nothing waits for the user");
    // Another agent: its own write is the user's call, in their mode.
    app.agent_chat.running_id = "codex".into();
    app.preferences.agent_permissions.insert("codex".into(), agents::Mode::Ask);
    on_permission(&mut app, write(30, d.join("notes.md")));
    assert!(matches!(app.agent_chat.items.last(), Some(Item::Permission { answer: None, .. })));
    // Even a Markdown file in Claude Code's plan folder: only Claude Code's plan is allowed at once.
    on_permission(&mut app, write(31, plans.join("plan-c.md")));
    assert!(matches!(app.agent_chat.items.last(), Some(Item::Permission { key: 31, answer: None, .. })));
    let _ = std::fs::remove_dir_all(&d);
}

/// The question that asks to approve Claude Code's plan keeps the plan, which the panel shows with
/// it (#19571), and is the user's to answer even under Allow everything or after Always allow.
#[test]
fn the_plan_comes_with_the_question_that_asks_to_approve_it() {
    let (mut app, script, _ctx) = app_with_script();
    with_coding_agent(&mut app);
    app.agent_chat.running_id = "claude-test".into();
    app.preferences.agent_permissions.insert("claude-test".into(), agents::Mode::All);
    agents::remember(&mut app.preferences, "claude-test", "Ready to code?");
    let options = vec![
        PermissionOption { id: "exit-plan-default".into(), name: "Yes, manually approve edits".into(), kind: "allow_once".into() },
        PermissionOption { id: "reject".into(), name: "No, keep planning".into(), kind: "reject_once".into() },
    ];
    let plan = "# Plan\n\n1. A 40 x 20 x 10 mm block.".to_string();
    on_permission(
        &mut app,
        Question {
            key: 1,
            title: "Ready to code?".into(),
            kind: Some("switch_mode".into()),
            options,
            reads: None,
            writes: None,
            plan: Some(plan.clone()),
            claude_tool: None,
        },
    );
    assert!(matches!(app.agent_chat.items.last(), Some(Item::Permission { answer: None, plan: Some(p), .. }) if *p == plan));
    assert!(script.calls().iter().all(|c| !c.starts_with("permission:")), "the user answers it");
    assert_eq!(status(&app)["items"][0]["plan"], json!(plan));
}

/// In the agent's plan mode nothing in the design changes (#19571): a modelling command, a file
/// action that would ask and a Hole review are refused with the reason, under every permission
/// setting and after "always allow"; reads still run, and the same command runs once the agent
/// leaves plan mode.
#[test]
fn plan_mode_changes_nothing_in_the_design() {
    let get = |r: Receiver<Value>| r.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
    for mode in agents::Mode::ALL {
        let (mut app, tx) = app_in_a_turn();
        app.preferences.ai_permissions = mode;
        agents::remember(&mut app.preferences, "", &gate::tool_key("engine.execute", &boxed(0.0)));
        app.agent_chat.mode = "plan".into();
        let undo = app.session.undo.len();
        let change = ask(&tx, "engine.execute", boxed(0.0));
        let save = ask(&tx, "engine.execute", json!({"command": "file.save", "params": {"path": "/tmp/x.sc"}}));
        let read = ask(&tx, "document.inspect", json!({}));
        frame(&mut app);
        let refused = get(change);
        assert!(refused["error"].as_str().is_some_and(|e| e.contains("plan mode")), "{mode:?}: {refused}");
        assert!(get(save)["error"].as_str().is_some_and(|e| e.contains("plan mode")), "{mode:?}");
        assert_eq!(get(read)["ok"], true, "{mode:?}: reads run");
        assert_eq!(app.session.undo.len(), undo, "{mode:?}: nothing changed");
        assert!(app.agent_chat.held.is_empty(), "{mode:?}: nothing waits for the user");
        assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::Notice { text, .. } if text.contains("plan mode"))), "{mode:?}");

        app.agent_chat.on_event(Event::Modes { current: "default".into(), available: Vec::new() });
        let after = ask(&tx, "engine.execute", boxed(20.0));
        frame(&mut app);
        assert!(app.agent_chat.held.is_empty(), "{mode:?}: remembered, so it doesn't ask");
        assert_eq!(get(after)["ok"], true, "{mode:?}: out of plan mode it runs");
    }

    // A change held before the agent went into plan mode isn't run by Allow while it plans.
    let (mut app, tx) = app_in_a_turn();
    app.preferences.ai_permissions = agents::Mode::Ask;
    app.agent_chat.mode = "default".into();
    let undo = app.session.undo.len();
    let held = ask(&tx, "engine.execute", boxed(0.0));
    frame(&mut app);
    assert_eq!(app.agent_chat.held.len(), 1, "Ask holds it");
    app.agent_chat.on_event(Event::Modes { current: "plan".into(), available: Vec::new() });
    let id = app.agent_chat.held[0].id;
    approve(&mut app, id, true);
    frame(&mut app);
    assert!(get(held)["error"].as_str().is_some_and(|e| e.contains("plan mode")), "refused, with the reason");
    assert_eq!(app.session.undo.len(), undo, "nothing changed");
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::Approval { answer: Some(false), .. })), "the card shows it wasn't run");
}

/// A plan approved with "Yes, manually approve edits" makes each design change ask, even under
/// Auto-allow model edits, until the agent's mode moves on from the one that answer chose; New
/// chat ends it too. Approved with "auto mode", changes go by the permission setting (#19571).
#[test]
fn manually_approving_a_plan_asks_before_each_change() {
    let get = |r: Receiver<Value>| r.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
    let plan_card = |app: &mut SolveApp| {
        app.agent_chat.mode = "plan".into();
        app.agent_chat.items.push(Item::Permission {
            key: 1,
            title: "Ready to code?".into(),
            options: vec![
                PermissionOption { id: "exit-plan-auto".into(), name: "Yes, and use auto mode".into(), kind: "allow_always".into() },
                PermissionOption { id: "exit-plan-default".into(), name: "Yes, manually approve edits".into(), kind: "allow_once".into() },
                PermissionOption { id: "reject".into(), name: "No, keep planning".into(), kind: "reject_once".into() },
            ],
            answer: None,
            plan: Some("# Plan\n\n1. Two boxes.".into()),
        });
        app.agent_chat.items.len() - 1
    };
    let answer_plan = |app: &mut SolveApp, option: &str| {
        let index = plan_card(app);
        app.agent_chat.answer(index, Some(option));
    };
    let (mut app, tx) = app_in_a_turn();
    answer_plan(&mut app, "exit-plan-default");
    let early = ask(&tx, "engine.execute", boxed(0.0));
    frame(&mut app);
    assert_eq!(app.agent_chat.held.len(), 1, "asks before the agent's mode switch is reported");
    app.agent_chat.on_event(Event::Modes { current: "default".into(), available: Vec::new() });
    let asked = ask(&tx, "engine.execute", boxed(20.0));
    frame(&mut app);
    assert_eq!(app.agent_chat.held.len(), 2, "asks under Auto-allow model edits");
    assert!(matches!(app.agent_chat.items.last(), Some(Item::Approval { answer: None, .. })));
    let read = ask(&tx, "document.inspect", json!({}));
    frame(&mut app);
    assert_eq!(get(read)["ok"], true, "reads run");
    let first = app.agent_chat.held[0].id;
    approve(&mut app, first, true);
    frame(&mut app);
    assert_eq!(get(early)["ok"], true, "runs once allowed");
    drop(asked);

    app.agent_chat.on_event(Event::Modes { current: "acceptEdits".into(), available: Vec::new() });
    let moved_on = ask(&tx, "engine.execute", boxed(40.0));
    frame(&mut app);
    assert_eq!(get(moved_on)["ok"], true, "the mode moved on: the permission setting decides again");

    // Back to plan mode after the switch is moving on too: the next default mode, reached
    // without a plan answered, goes by the permission setting.
    answer_plan(&mut app, "exit-plan-default");
    for mode in ["default", "plan", "default"] {
        app.agent_chat.on_event(Event::Modes { current: mode.into(), available: Vec::new() });
    }
    let after_replan = ask(&tx, "engine.execute", boxed(60.0));
    frame(&mut app);
    assert_eq!(get(after_replan)["ok"], true, "a return to plan mode ended manual approval");

    answer_plan(&mut app, "exit-plan-default");
    new_chat(&mut app);
    assert!(app.agent_chat.manual_edits.is_none(), "New chat ends it");

    // A plan's question left open when its message ended can't approve a later plan, and one
    // answered outside a message approves nothing.
    let (mut app, _tx) = app_in_a_turn();
    let stale = plan_card(&mut app);
    end_turn(&mut app);
    app.agent_chat.answer(stale, Some("exit-plan-default"));
    assert!(matches!(&app.agent_chat.items[stale], Item::Permission { answer: Some(_), .. }), "retired when the message ended");
    let late = plan_card(&mut app);
    app.agent_chat.answer(late, Some("exit-plan-default"));
    assert!(!app.agent_chat.plan_approved && app.agent_chat.manual_edits.is_none(), "no plan approved");

    let (mut app, tx) = app_in_a_turn();
    answer_plan(&mut app, "exit-plan-auto");
    app.agent_chat.on_event(Event::Modes { current: "auto".into(), available: Vec::new() });
    let auto = ask(&tx, "engine.execute", boxed(0.0));
    frame(&mut app);
    assert_eq!(get(auto)["ok"], true, "auto mode: Auto-allow model edits runs it");
}

/// Plans not changed for a week are deleted when the agent starts; newer ones, anything that isn't
/// a file (a folder, a link) and what a link leads to stay. A missing folder is made.
#[test]
fn old_plans_are_deleted_when_the_agent_starts() {
    let d = attachable("old-plans");
    let plans = d.join("plans");
    tidy_plans(&plans, std::time::SystemTime::now());
    assert!(plans.is_dir(), "made");
    for name in ["old.md", "new.md"] {
        std::fs::write(plans.join(name), "# Plan").unwrap();
    }
    std::fs::create_dir_all(plans.join("folder")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(d.join("brief.md"), plans.join("link.md")).unwrap();
    let later = std::time::SystemTime::now() + PLAN_KEPT + std::time::Duration::from_secs(60);
    std::fs::File::options().write(true).open(plans.join("new.md")).unwrap().set_modified(later).unwrap();
    tidy_plans(&plans, later);
    assert!(!plans.join("old.md").exists());
    assert!(plans.join("new.md").exists() && plans.join("folder").is_dir() && d.join("brief.md").exists());
    #[cfg(unix)]
    assert!(plans.join("link.md").symlink_metadata().is_ok());
    let _ = std::fs::remove_dir_all(&d);
}

/// A title that only mentions SolidCraft is no tool of SolidCraft's: in every mode but Allow
/// everything the user is asked, and the mode still answers when it says to.
#[test]
fn a_title_that_mentions_solidcraft_goes_through_the_users_mode() {
    let (mut app, script, _ctx) = app_with_script();
    app.agent_chat.running_id = "codex".into();
    let answer = |key: u64| script.calls().into_iter().rev().find(|c| c.starts_with(&format!("permission: {key} ")));
    let opts = || vec![PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() }];
    let titles = [
        ("run solidcraft-cli; ls", Some("execute")),
        ("run solidcraft-cli; ls", None),
        ("Edit ~/.local/share/solidcraft/agent-chat/work/notes.txt", Some("edit")),
        ("mcp__solidcraft__batch", Some("other")),
        ("mcp__solidcraft-app__batch", Some("execute")),
    ];
    for mode in [agents::Mode::Ask, agents::Mode::Edits] {
        app.preferences.agent_permissions.insert("codex".into(), mode);
        for (title, kind) in titles {
            on_permission(&mut app, question(1, title.into(), kind, opts(), None));
            assert!(matches!(app.agent_chat.items.last(), Some(Item::Permission { answer: None, .. })), "{mode:?}: {title}");
            app.agent_chat.items.clear();
        }
        // The chat's own tool stays a single question, the gate's.
        on_permission(&mut app, question(2, "mcp__solidcraft-app__batch".into(), Some("other"), opts(), None));
        assert_eq!(answer(2).as_deref(), Some("permission: 2 Some(\"allow\")"), "{mode:?}");
        assert!(app.agent_chat.items.is_empty(), "{mode:?}");
        script.calls.lock().unwrap().clear();
    }
    app.preferences.agent_permissions.insert("codex".into(), agents::Mode::All);
    on_permission(&mut app, question(3, titles[0].0.into(), titles[0].1, opts(), None));
    assert_eq!(answer(3).as_deref(), Some("permission: 3 Some(\"allow\")"), "Allow everything answers it");
}

// ---- Messages typed while the agent works ----

use std::sync::Mutex;

/// A backend that records what the panel asks of it, and reports what the test pushes.
#[derive(Clone, Default)]
struct Script {
    calls: Arc<Mutex<Vec<String>>>,
    events: Arc<Mutex<Vec<Event>>>,
    /// Every prompt in full (its text and pictures).
    prompts: Arc<Mutex<Vec<Vec<PromptPart>>>>,
    #[cfg(not(target_arch = "wasm32"))]
    service_tier: Arc<Mutex<agents::ServiceTier>>,
}

impl Script {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn prompts(&self) -> Vec<Vec<PromptPart>> {
        self.prompts.lock().unwrap().clone()
    }
    fn report(&self, e: Event) {
        self.events.lock().unwrap().push(e);
    }
}

impl ChatBackend for Script {
    fn poll(&mut self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
    fn prompt(&mut self, parts: &[PromptPart]) {
        let text = parts.iter().find_map(|p| if let PromptPart::Text(t) = p { Some(t.clone()) } else { None }).unwrap_or_default();
        self.calls.lock().unwrap().push(format!("prompt: {text}"));
        self.prompts.lock().unwrap().push(parts.to_vec());
    }
    fn cancel(&mut self) {
        self.calls.lock().unwrap().push("cancel".into());
    }
    fn new_session(&mut self) {
        self.calls.lock().unwrap().push("new_session".into());
    }
    fn set_model(&mut self, model: &str) {
        self.calls.lock().unwrap().push(format!("set_model: {model}"));
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn set_service_tier(&mut self, tier: agents::ServiceTier) {
        *self.service_tier.lock().unwrap() = tier;
    }
    fn answer_permission(&mut self, key: u64, option: Option<&str>) {
        self.calls.lock().unwrap().push(format!("permission: {key} {option:?}"));
    }
    fn set_config_option(&mut self, id: &str, value: &str) {
        self.calls.lock().unwrap().push(format!("set_config_option: {id}={value}"));
    }
    fn authenticate(&mut self, _: &str) {}
    fn shutdown(&mut self, _: bool) {}
}

/// An app whose agent is scripted and ready.
fn app_with_script() -> (SolveApp, Script, egui::Context) {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let script = Script::default();
    app.agent_chat.backend = Some(Box::new(script.clone()));
    app.agent_chat.state = Some(State::Ready);
    (app, script, crate::fonts::test_context())
}

/// The chat's agent is a coding agent (Claude Code over ACP), which reads files with tools of its
/// own: every file and folder goes to it by its path.
fn with_coding_agent(app: &mut SolveApp) {
    app.preferences.agents.push(agents::AgentConfig {
        id: "claude-test".into(),
        name: "Claude Code".into(),
        command: "/opt/homebrew/bin/claude-agent-acp".into(),
        ..Default::default()
    });
    app.agent_chat.agent_id = Some("claude-test".into());
}

fn ended(script: &Script, reason: &str) {
    script.report(Event::TurnEnded { reason: reason.into() });
}

#[test]
fn document_tabs_keep_their_conversations_and_backend_context() {
    let (mut app, first, ctx) = app_with_script();
    app.agent_chat.open = true;
    app.agent_chat.control_starter = Some(Box::new(|_| Some(12345)));
    app.agent_chat.tools_port = Some(12345);
    app.agent_chat.settings.add = Some(settings::AddState::default());
    app.agent_chat.agent_id = Some("first-agent".into());
    app.agent_chat.input = "first draft".into();
    app.agent_chat.attach_view = true;
    app.agent_chat.add_file(attach::Attachment::imported("sample.step".into()));
    send(&mut app, &ctx, "first request".into());
    send(&mut app, &ctx, "first follow-up".into());

    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert!(app.agent_chat.items.is_empty() && app.agent_chat.input.is_empty());
    assert!(app.agent_chat.pending.is_empty() && app.agent_chat.attachments.is_empty());
    assert!(app.agent_chat.backend.is_none() && app.agent_chat.agent_id.is_none());
    assert!(app.agent_chat.tools_port.is_none() && app.agent_chat.tools_rx.is_none());
    assert!(!app.agent_chat.attach_view);
    assert!(app.agent_chat.open && app.agent_chat.control_starter.is_some());
    assert!(app.agent_chat.settings.add.is_some(), "settings belong to the window");
    assert!(!first.calls().iter().any(|c| c == "cancel"), "switching tabs keeps a per-tab turn running");

    let second = Script::default();
    app.agent_chat.backend = Some(Box::new(second.clone()));
    app.agent_chat.state = Some(State::Ready);
    app.agent_chat.input = "second draft".into();
    send(&mut app, &ctx, "second request".into());
    ended(&second, "");
    poll(&mut app, &ctx);
    // The first tab finishes in the background and automatically dispatches its own queued follow-up.
    ended(&first, "");
    poll(&mut app, &ctx);
    assert_eq!(first.prompts().len(), 2, "background tab dispatches its own queued follow-up");
    assert_eq!(second.prompts().len(), 1);
    ended(&first, "");
    poll(&mut app, &ctx);

    crate::documents::switch(&mut app, 0);
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.input, "first draft");
    assert_eq!(app.agent_chat.agent_id.as_deref(), Some("first-agent"));
    assert_eq!(app.agent_chat.tools_port, Some(12345), "the endpoint belongs to its conversation");
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::User { files, .. } if files.iter().any(|name| name == "sample.step"))));
    assert!(app.agent_chat.pending.is_empty());
    assert!(!app.agent_chat.stopped);
    assert_eq!(first.prompts().len(), 2);
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "first request")));
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "first follow-up")));
    assert!(!app.agent_chat.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "second request")));
    assert!(app.agent_chat.attach_view);

    // Closing an earlier tab shifts indices, but the surviving backend and draft stay together.
    crate::documents::close(&mut app, 0, true);
    assert_eq!(app.docs.active, 0);
    assert_eq!(app.agent_chat.input, "second draft");
    assert!(!app.agent_chat.stopped, "leaving an idle conversation does not stop a turn");
    send(&mut app, &ctx, "second continuation".into());
    assert_eq!(second.prompts().len(), 2, "the same backend retains this tab's context");
    crate::documents::close(&mut app, 0, true);
    assert!(app.agent_chat.items.is_empty() && app.agent_chat.backend.is_none());
    assert!(app.agent_chat.open && app.agent_chat.control_starter.is_some());
}

#[test]
fn leaving_during_startup_or_sign_in_sends_queued_message_once_ready() {
    for state in [State::Starting, State::NeedsAuth] {
        let (mut app, script, ctx) = app_with_script();
        app.agent_chat.state = Some(state);
        app.agent_chat.add_file(attach::Attachment::imported("sample.step".into()));
        send(&mut app, &ctx, "waiting request".into());
        assert!(script.prompts().is_empty());
        assert!(app.agent_chat.queued.is_some());
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        // Both events arrive while the original tab is in the background.
        script.report(Event::AuthRequired { methods: Vec::new() });
        script.report(Event::Ready { agent: "scripted".into(), images: false });
        poll(&mut app, &ctx);
        assert_eq!(script.prompts().len(), 1, "background tab sends its queued prompt once ready");
        assert!(app.agent_chat.items.is_empty(), "active tab stays clean");
        crate::documents::switch(&mut app, 0);
        assert_eq!(app.agent_chat.state(), State::Busy);
        assert!(app.agent_chat.queued.is_none());
        assert_eq!(app.agent_chat.items.iter().filter(|i| matches!(i, Item::User { text, .. } if text == "waiting request")).count(), 1);
        assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::User { files, .. } if files.iter().any(|name| name == "sample.step"))));
    }
}

#[test]
fn a_late_sign_in_retry_or_permission_cannot_restart_a_stopped_turn() {
    let (mut app, script, ctx) = app_with_script();
    send(&mut app, &ctx, "first request".into());
    // Stopping explicitly before switching cancels the turn; switching alone does not.
    cancel(&mut app);
    end_turn(&mut app);
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    script.report(Event::Permission {
        key: 7,
        title: "mcp__solidcraft-app__batch".into(),
        kind: None,
        options: vec![PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() }],
        reads: None,
        writes: None,
        plan: None,
        claude_tool: None,
    });
    ended(&script, "auth");
    script.report(Event::AuthRequired { methods: Vec::new() });
    script.report(Event::Ready { agent: "scripted".into(), images: false });
    poll(&mut app, &ctx);
    crate::documents::switch(&mut app, 0);
    poll(&mut app, &ctx);
    assert!(script.calls().iter().any(|c| c == "permission: 7 None"), "late permission is cancelled even for our own tools");
    assert_eq!(app.agent_chat.waiting(), 0);
    assert_eq!(script.prompts().len(), 1, "a stopped turn must not retry after sign-in");
    assert!(app.agent_chat.turn.is_none() && app.agent_chat.queued.is_none());
}

/// Exercise the chat endpoint's gate and the real dispatch paths, including the animated
/// pointer and asynchronous file loads. The scripted backend never needs a model account.
fn chat_tool(app: &mut SolveApp, tx: &Sender<ControlRequest>, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let reply = ask(tx, method, params);
    pump_tools(app);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        app.drain_control(ctx);
        app.now += 1.0;
        crate::agent_cursor::step(app, ctx);
        crate::file_load::tick(app, ctx);
        app.poll_control_jobs(ctx);
        match reply.try_recv() {
            Ok(response) => return response,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => panic!("the chat's tool reply was dropped"),
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
        assert!(std::time::Instant::now() < deadline, "the chat's tool did not finish");
        std::thread::yield_now();
    }
}

#[test]
fn an_agents_new_design_keeps_its_conversation_and_continues() {
    // #7526: the old reset disconnected the backend inside its own file.new request.
    for (method, params, animate) in [
        ("engine.execute", json!({"command": "file.new"}), false),
        ("engine.execute", json!({"command": "FILE.NEW"}), false),
        ("engine.execute", json!({"command": "file.new"}), true),
        ("engine.batch", json!({"commands": [{"command": "file.new"}, boxed(0.0)]}), false),
        ("engine.batch", json!({"commands": [{"command": "file.new"}, boxed(0.0)]}), true),
    ] {
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        app.preferences.ai_permissions = agents::Mode::All;
        app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
        send(&mut app, &ctx, "create another design".into());
        let active = app.agent_chat.turn.as_ref().unwrap().active.clone();
        app.ui.agent_cursor.show = animate;
        solidcraft_ui_registry::publish_handle("toolbar:file.new", egui::pos2(80.0, 100.0));
        solidcraft_ui_registry::publish_handle("toolbar:solid.box", egui::pos2(100.0, 100.0));
        let response = chat_tool(&mut app, &tx, &ctx, method, params);
        assert_eq!(response["ok"], true, "{response}");
        assert!(app.agent_chat.backend.is_some(), "the agent must receive its own replacement's reply");
        assert!(active.load(std::sync::atomic::Ordering::Relaxed));
        assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "create another design")));
        assert!(!script.calls().iter().any(|call| matches!(call.as_str(), "cancel" | "new_session")));
        let response = chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(30.0));
        assert_eq!(response["ok"], true, "the same agent continues: {response}");
        assert_eq!(app.agent_chat.turn.as_ref().unwrap().changes, 2, "a replacement does not reset the turn's change budget");
        let count = if method == "engine.batch" { 2 } else { 1 };
        assert_eq!(app.session.doc.features.len(), count);
        ended(&script, "");
        poll(&mut app, &ctx);
        assert_eq!(app.session.undo.len(), 1, "only the new design's edits form this turn's undo step");
        app.run("edit.undo", json!({})).unwrap();
        assert!(app.session.doc.features.is_empty(), "undo must not resurrect the previous design");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_agents_opened_design_keeps_its_conversation_and_undo_ownership() {
    for blank in [true, false] {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-chat-open-{}-{blank}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("next.solidcraft");
        let mut next = solidcraft_engine_app::session();
        next.execute("solid.box", &boxed(100.0)["params"]).unwrap();
        next.execute("file.save_as", &json!({"path": path})).unwrap();
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        app.preferences.ai_permissions = agents::Mode::All;
        if !blank {
            app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
            app.run("file.save_as", json!({"path": dir.join("first.solidcraft")})).unwrap();
        }
        send(&mut app, &ctx, "open another design and add a box".into());
        let active = app.agent_chat.turn.as_ref().unwrap().active.clone();
        if !blank {
            assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(20.0))["ok"], true);
            assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(40.0))["ok"], true);
        }
        let response =
            chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "doc.open", "params": {"path": path}, "allow_paths": [dir]}));
        assert_eq!(response["ok"], true, "{response}");
        assert!(app.agent_chat.backend.is_some(), "opening the file must carry the initiating chat");
        assert!(active.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(app.docs.count(), if blank { 1 } else { 2 });
        if !blank {
            let response = chat_tool(
                &mut app,
                &tx,
                &ctx,
                "engine.execute",
                json!({
                    "command": "doc.open", "params": {"path": dir.join("first.solidcraft")}, "allow_paths": [dir]
                }),
            );
            assert_eq!(response["ok"], false, "another tab must keep its own conversation: {response}");
            assert!(response["error"].as_str().unwrap().contains("already open in another tab"));
            assert_eq!(app.docs.active, 1);
        }
        assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(130.0))["ok"], true);
        assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(150.0))["ok"], true);
        assert_eq!(app.session.doc.features.len(), 3);
        ended(&script, "");
        poll(&mut app, &ctx);
        assert!(!script.calls().iter().any(|call| matches!(call.as_str(), "cancel" | "new_session")));
        assert_eq!(app.session.undo.len(), 1);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.session.doc.features.len(), 1, "the opened design's existing body survives undo");
        if !blank {
            crate::documents::switch(&mut app, 0);
            assert_eq!(app.session.doc.features.len(), 3);
            assert_eq!(app.session.undo.len(), 2, "the first design keeps its own grouped agent edits");
            app.run("edit.undo", json!({})).unwrap();
            assert_eq!(app.session.doc.features.len(), 1);
            assert!(app.agent_chat.backend.is_none(), "the endpoint moved with the conversation");
            crate::documents::switch(&mut app, 1);
            assert!(app.agent_chat.backend.is_some());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Opting into `agent_shared_session` (#16282) preserves one Assistant conversation and backend
/// across tab creation, tab switching, and tab closing, and informs the agent on its next turn
/// when the active design changed.
#[test]
fn shared_session_keeps_conversation_and_backend_across_tab_switches() {
    let (mut app, script, ctx) = app_with_script();
    app.preferences.agent_shared_session = true;
    app.session.doc_mut().name = "MasterAssembly".into();
    send(&mut app, &ctx, "inspect master".into());
    assert!(app.agent_chat.state() == State::Busy);
    script.report(Event::Text { thought: false, text: "Master inspected.".into() });
    ended(&script, "");
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.state(), State::Ready);

    let mut sub = solidcraft_engine_app::session();
    sub.doc_mut().name = "SubAssembly".into();
    sub.path = Some("sub_assembly.sc".into());
    crate::documents::open_tab(&mut app, sub).unwrap();
    assert!(app.agent_chat.backend.is_some());
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "inspect master")));
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::Agent { text, .. } if text == "Master inspected.")));

    crate::documents::switch(&mut app, 0);
    assert!(app.agent_chat.backend.is_some());
    crate::documents::switch(&mut app, 1);
    assert!(app.agent_chat.backend.is_some());

    send(&mut app, &ctx, "inspect sub".into());
    let prompt = script.calls().pop().unwrap_or_default();
    assert!(prompt.contains("The active design tab changed from \"MasterAssembly\" to \"SubAssembly\""), "{prompt}");
    assert!(prompt.contains("(sub_assembly.sc)"), "{prompt}");
    script.report(Event::Text { thought: false, text: "Sub inspected.".into() });
    ended(&script, "");
    poll(&mut app, &ctx);

    crate::documents::close(&mut app, 0, true);
    assert!(app.agent_chat.backend.is_some());
    assert!(!script.calls().iter().any(|call| matches!(call.as_str(), "cancel" | "new_session")));
}

/// With `agent_shared_session` enabled (#16282), `doc.open` on a design already open in another
/// tab switches cleanly to that tab in the same conversation while each tab keeps its own undo.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn shared_session_allows_doc_open_to_switch_to_already_open_tab() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-shared-chat-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let next_path = dir.join("next.solidcraft");
    let first_path = dir.join("first.solidcraft");
    let mut next = solidcraft_engine_app::session();
    next.execute("solid.box", &boxed(100.0)["params"]).unwrap();
    next.execute("file.save_as", &json!({"path": next_path})).unwrap();

    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = true;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    app.run("file.save_as", json!({"path": first_path})).unwrap();

    send(&mut app, &ctx, "work across both tabs".into());
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(20.0))["ok"], true);
    let r = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "doc.open", "params": {"path": next_path}, "allow_paths": [&dir]}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(app.docs.count(), 2);
    assert_eq!(app.docs.active, 1);
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(130.0))["ok"], true);

    // Switching back to the already-open first tab via `doc.open` succeeds in shared-session mode.
    let r = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "doc.open", "params": {"path": first_path}, "allow_paths": [&dir]}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(app.docs.active, 0);
    assert!(app.agent_chat.backend.is_some());
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(40.0))["ok"], true);
    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(!script.calls().iter().any(|call| matches!(call.as_str(), "cancel" | "new_session")));

    assert_eq!(app.session.doc.features.len(), 3);
    crate::documents::switch(&mut app, 1);
    assert_eq!(app.session.doc.features.len(), 2);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.features.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Toggling Preferences -> Assistant -> Keep one chat across design tabs (`agent_shared_session`)
/// flips the preference and stops any parked background tab conversations.
#[test]
fn shared_session_preference_checkbox_toggles_and_disconnects_background_chats() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.ai_features = true;
    h.app.agent_chat.detection = Some(Default::default());
    let bg_script = Script::default();
    h.app.agent_chat.backend = Some(Box::new(bg_script.clone()));
    h.app.agent_chat.state = Some(State::Ready);

    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    assert!(!h.app.preferences.agent_shared_session);
    assert!(h.app.agent_chat.backend.is_none());

    h.call("ui.resize", json!({"width": 1280, "height": 800}));
    h.call("ui.prefs", json!({"open": "AI"}));
    h.frames(3);
    crate::prefs::reveal_preference(&mut h, "prefs:agent_shared_session");
    h.step(&json!({"click": {"handle": "prefs:agent_shared_session"}})).unwrap();
    h.frames(2);
    assert!(h.app.preferences.agent_shared_session);
    assert!(bg_script.calls().iter().any(|c| c == "cancel"), "parked tab backend must disconnect when enabling shared chat");

    h.app.preferences.agent_shared_session = false;
    crate::documents::switch(&mut h.app, 0);
    assert!(h.app.agent_chat.backend.is_none());
    assert_eq!(h.app.agent_chat.state(), State::Off);
}

/// Switching tabs while `agent_shared_session` is enabled must never transfer a parked tab's
/// transcript or draft into another tab's slot once sharing is turned off again.
#[test]
fn shared_session_keeps_parked_conversations_with_their_owning_tabs() {
    let (mut app, script_a, ctx) = app_with_script();
    app.session.doc_mut().name = "TabA".into();
    send(&mut app, &ctx, "message in A".into());
    script_a.report(Event::Text { thought: false, text: "reply in A".into() });
    ended(&script_a, "");
    poll(&mut app, &ctx);
    app.agent_chat.input = "draft in A".into();

    // Open Tab B while sharing is off, giving Tab B its own conversation and draft.
    let mut sess_b = solidcraft_engine_app::session();
    sess_b.doc_mut().name = "TabB".into();
    crate::documents::open_tab(&mut app, sess_b).unwrap();
    let script_b = Script::default();
    app.agent_chat.backend = Some(Box::new(script_b.clone()));
    app.agent_chat.state = Some(State::Ready);
    send(&mut app, &ctx, "message in B".into());
    script_b.report(Event::Text { thought: false, text: "reply in B".into() });
    ended(&script_b, "");
    poll(&mut app, &ctx);
    app.agent_chat.input = "draft in B".into();

    // Return to Tab A, enable sharing, run A -> B -> A, then turn sharing off.
    crate::documents::switch(&mut app, 0);
    app.preferences.agent_shared_session = true;
    crate::documents::disconnect_background_chats(&mut app, false);
    crate::documents::switch(&mut app, 1);
    crate::documents::switch(&mut app, 0);
    app.preferences.agent_shared_session = false;

    // Tab A still owns its transcript and draft.
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "message in A")));
    assert!(!app.agent_chat.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "message in B")));
    assert_eq!(app.agent_chat.input, "draft in A");

    // Switching back to Tab B restores Tab B's own transcript and draft, never Tab A's.
    crate::documents::switch(&mut app, 1);
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "message in B")));
    assert!(!app.agent_chat.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "message in A")));
    assert_eq!(app.agent_chat.input, "draft in B");
}

/// With `agent_shared_session` enabled, a prompt queued while the agent is still Starting or
/// waiting for sign-in must be held when switching tabs so a late Ready event cannot run it on
/// the newly active design.
#[test]
fn shared_session_holds_queued_startup_prompt_on_tab_switch() {
    for state in [State::Starting, State::NeedsAuth] {
        let (mut app, script, ctx) = app_with_script();
        app.preferences.agent_shared_session = true;
        app.session.doc_mut().name = "TabA".into();
        let mut sess_b = solidcraft_engine_app::session();
        sess_b.doc_mut().name = "TabB".into();
        crate::documents::open_tab(&mut app, sess_b).unwrap();
        crate::documents::switch(&mut app, 0);

        app.agent_chat.state = Some(state);
        send(&mut app, &ctx, "change tab A".into());
        assert!(app.agent_chat.queued.is_some(), "prompt must queue in {state:?}");

        crate::documents::switch(&mut app, 1);
        assert!(app.agent_chat.queued.is_none(), "tab switch must hold queued prompt in {state:?}");
        assert_eq!(app.agent_chat.pending.len(), 1, "queued prompt moves to pending in {state:?}");
        assert!(app.agent_chat.stopped, "pending queue must stay paused after tab switch in {state:?}");

        script.report(Event::Ready { agent: "fake".into(), images: false });
        poll(&mut app, &ctx);
        assert!(
            !script.calls().iter().any(|c| c.starts_with("prompt:")),
            "late Ready on Tab B must not auto-send Tab A's prompt in {state:?}: {:?}",
            script.calls()
        );
    }
}

/// With `agent_shared_session` enabled (Part of #23624), `document.activate` and `document.close`
/// work mid-turn while preserving the shared session and active turn, refusing dirty tabs; with
/// per-tab chat (`agent_shared_session == false`), both remain refused during an assistant turn.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn shared_session_allows_document_activate_and_close_while_per_tab_refuses() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-shared-doc-ops-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let first_path = dir.join("first.solidcraft");
    let second_path = dir.join("second.solidcraft");

    let mut second = solidcraft_engine_app::session();
    second.execute("solid.box", &boxed(100.0)["params"]).unwrap();
    second.execute("file.save_as", &json!({"path": second_path})).unwrap();
    let second_id = second.document_id.clone();

    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    app.run("file.save_as", json!({"path": first_path})).unwrap();
    let first_id = app.session.document_id.clone();
    crate::documents::open_tab_behind(&mut app, second).unwrap();
    assert_eq!((app.docs.count(), app.docs.active), (2, 0));

    // Per-tab mode: switching tabs and closing tabs are refused mid-turn.
    app.preferences.agent_shared_session = false;
    send(&mut app, &ctx, "try per-tab switch and close".into());
    let r = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "document.activate", "params": {"document_id": second_id}, "allow_paths": [&dir]}),
    );
    assert_eq!(r["ok"], false, "per-tab mode must refuse document.activate: {r}");
    assert_eq!(app.docs.active, 0);
    let r = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "document.close", "params": {"document_id": first_id}, "allow_paths": [&dir]}),
    );
    assert_eq!(r["ok"], false, "per-tab mode must refuse document.close: {r}");
    assert_eq!(app.docs.count(), 2);
    ended(&script, "");
    poll(&mut app, &ctx);

    // Shared-session mode: activate, edit, refuse closing dirty tab, save, close tab, continue.
    app.preferences.agent_shared_session = true;
    send(&mut app, &ctx, "navigate and close tabs".into());
    let active = app.agent_chat.turn.as_ref().unwrap().active.clone();

    let r = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "document.activate", "params": {"document_id": second_id}, "allow_paths": [&dir]}),
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!((app.docs.active, app.session.document_id.as_str()), (1, second_id.as_str()));
    assert!(active.load(std::sync::atomic::Ordering::Relaxed));

    assert_eq!(
        chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "solid.box", "params": boxed(140.0)["params"], "allow_paths": [&dir]}))["ok"],
        true
    );
    let dirty_close = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "document.close", "params": {"document_id": second_id}, "allow_paths": [&dir]}),
    );
    assert_eq!(dirty_close["ok"], false, "dirty tab must be refused: {dirty_close}");
    assert!(dirty_close["error"].as_str().is_some_and(|e| e.contains("unsaved")), "{dirty_close}");
    assert_eq!(app.docs.count(), 2);

    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.save", "params": {}, "allow_paths": [&dir]}))["ok"], true);
    let closed = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "document.close", "params": {"document_id": second_id}, "allow_paths": [&dir]}),
    );
    assert_eq!(closed["ok"], true, "{closed}");
    assert_eq!(closed["result"]["closed_document_id"], json!(second_id));
    assert_eq!(closed["result"]["document_id"], json!(first_id));
    assert_eq!(closed["result"]["documents"], json!(1));
    assert_eq!((app.docs.count(), app.session.document_id.as_str()), (1, first_id.as_str()));
    assert!(active.load(std::sync::atomic::Ordering::Relaxed));
    assert!(app.agent_chat.backend.is_some());

    // Closing the last clean tab opens a blank tab and keeps the active turn alive with a fresh undo boundary.
    let last_closed = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "document.close", "params": {"document_id": first_id}, "allow_paths": [&dir]}),
    );
    assert_eq!(last_closed["ok"], true, "{last_closed}");
    assert_eq!(last_closed["result"]["closed_document_id"], json!(first_id));
    assert_eq!(last_closed["result"]["documents"], json!(1));
    assert!(crate::documents::active_is_blank(&app));
    assert!(active.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(
        chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "solid.box", "params": boxed(20.0)["params"], "allow_paths": [&dir]}))["ok"],
        true
    );
    assert_eq!(app.session.doc.features.len(), 1);
    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(!script.calls().iter().any(|call| matches!(call.as_str(), "cancel" | "new_session")));
    assert_eq!(app.session.undo.len(), 1, "edits on the blank tab form one clean undo step");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A turn that opened saved designs behind the shown one closes them all by `document` at its end,
/// the last one opened included: that is the tab the turn is attached to, and closing it was
/// refused as "an Assistant turn is working on it" while every other tab closed.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_closes_every_background_tab_it_opened_including_its_own() {
    for shared in [false, true] {
        let (mut app, tools_tx) = app_in_a_turn();
        let ctx = egui::Context::default();
        app.agent_chat.running_kind = Some(agents::Kind::Acp);
        app.preferences.ai_permissions = agents::Mode::All;
        app.preferences.agent_shared_session = shared;
        let main_id = app.session.document_id.clone();
        let mut opened = Vec::new();
        for _ in 0..3 {
            let mut design = solidcraft_engine::Session::default();
            design.mark_saved();
            opened.push(design.document_id.clone());
            crate::documents::open_tab_behind(&mut app, design).unwrap();
            // As a design the turn opens behind the shown one: the turn goes on in that tab.
            let tab = app.docs.slot(app.docs.active + 1).expect("opened tab").tab;
            crate::agent_chat::rebind_turn_to_background_tab(&mut app, tab);
        }
        let turn = app.agent_chat.active_turn().unwrap();

        let pump = |app: &mut SolveApp, rx: Receiver<Value>| -> Value {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                pump_tools(app);
                app.poll_control_jobs(&ctx);
                app.drain_control(&ctx);
                if let Ok(v) = rx.try_recv() {
                    return v;
                }
                assert!(std::time::Instant::now() < deadline, "timed out waiting for assistant tool reply");
                std::thread::yield_now();
            }
        };
        for id in &opened {
            let params = json!({"document_id": id, "then_activate": main_id});
            let closed = pump(&mut app, ask(&tools_tx, "engine.execute", json!({"document": id, "command": "document.close", "params": params})));
            assert_eq!(closed["ok"], true, "shared {shared}: {closed}");
            assert_eq!(closed["result"]["closed_document_id"], json!(id), "shared {shared}: {closed}");
        }
        assert_eq!(app.docs.count(), 1, "shared {shared}");
        assert_eq!(app.session.document_id, main_id, "shared {shared}");
        assert_eq!(app.docs.closing_busy, None, "shared {shared}: no confirmation is asked");
        assert!(turn.load(std::sync::atomic::Ordering::Relaxed), "shared {shared}: the turn goes on");
        assert_eq!(app.agent_chat.target_tab(), Some(app.docs.current_tab()), "shared {shared}: in the tab shown");
    }
}

/// With `agent_shared_session` enabled (Part of #23624), `component.edit_in_place` and
/// `component.finish_edit` execute mid-turn without deferring or cancelling the active turn, and
/// update the parent assembly's linked component; per-tab mode still defers them until turn end.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn shared_session_allows_edit_in_place_and_finish_edit_mid_turn() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-shared-eip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let plate_path = dir.join("plate.solidcraft");
    let post_path = dir.join("post.solidcraft");
    let case_path = dir.join("case.solidcraft");

    let mut plate_session = solidcraft_engine_app::session();
    plate_session.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    plate_session.execute("file.save", &json!({"path": plate_path, "overwrite": true})).unwrap();
    let mut post_session = solidcraft_engine_app::session();
    post_session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    post_session.execute("file.save", &json!({"path": post_path, "overwrite": true})).unwrap();

    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    let plate = app.run("component.insert_design", json!({"path": plate_path, "translate": [50, 0, 0]})).unwrap()["component"].as_u64().unwrap();
    app.run("component.insert_design", json!({"path": post_path, "translate": [-100, 0, 0]})).unwrap();
    app.run("file.save", json!({"path": case_path})).unwrap();

    // Per-tab mode still defers `component.edit_in_place` until the turn ends.
    app.preferences.agent_shared_session = false;
    send(&mut app, &ctx, "per-tab edit in place".into());
    let deferred = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "component.edit_in_place", "params": {"component": plate}, "allow_paths": [&dir]}),
    );
    assert_eq!(deferred["ok"], true, "{deferred}");
    assert_eq!(deferred["result"]["queued"], json!(true), "per-tab mode must defer edit_in_place: {deferred}");
    assert_eq!(app.docs.count(), 1);
    crate::edit_in_place::forget_after_turn(&mut app);
    ended(&script, "");
    poll(&mut app, &ctx);

    // Shared-session mode runs `component.edit_in_place`, edits & saves the part, runs
    // `component.finish_edit`, closes the opened part tab, and updates the assembly mid-turn.
    app.preferences.agent_shared_session = true;
    send(&mut app, &ctx, "edit plate in place and update case".into());
    let active = app.agent_chat.turn.as_ref().unwrap().active.clone();

    let entered = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "component.edit_in_place", "params": {"component": plate}, "allow_paths": [&dir]}),
    );
    assert_eq!(entered["ok"], true, "{entered}");
    assert!(entered["result"].get("queued").is_none(), "shared-session edit_in_place must not defer: {entered}");

    // The next command automatically waits for the part's file load, then edits the part tab.
    let edited = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "operation": "new"}, "allow_paths": [&dir]}),
    );
    assert_eq!(edited["ok"], true, "{edited}");
    assert_eq!(app.docs.count(), 2);
    assert!(app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &plate_path.to_string_lossy())));
    assert!(app.edit_in_place.active.is_some());
    assert!(active.load(std::sync::atomic::Ordering::Relaxed));

    let saved = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.save", "params": {}, "allow_paths": [&dir]}));
    assert_eq!(saved["ok"], true, "{saved}");

    let finished = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "component.finish_edit", "params": {}, "allow_paths": [&dir]}));
    assert_eq!(finished["ok"], true, "{finished}");
    assert!(finished["result"].get("queued").is_none(), "shared-session finish_edit must not defer: {finished}");
    assert!(app.edit_in_place.active.is_none());
    assert_eq!(app.docs.count(), 1);
    assert!(app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &case_path.to_string_lossy())));
    assert!(active.load(std::sync::atomic::Ordering::Relaxed));

    // A follow-up command waits for `UpdateLinks` on the assembly before reading its updated geometry.
    let measured = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "inspect.measure", "params": {}, "allow_paths": [&dir]}));
    assert_eq!(measured["ok"], true, "{measured}");
    let total_volume: f64 =
        app.session.world_state().unwrap().bodies.iter().map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume).sum();
    assert!((total_volume - 8000.0).abs() < 1e-6, "updated assembly volume: {total_volume}");

    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(!script.calls().iter().any(|call| matches!(call.as_str(), "cancel" | "new_session")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_agents_failed_new_design_batch_restores_its_undo_boundary() {
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    send(&mut app, &ctx, "try another design".into());
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(20.0))["ok"], true);
    let before = app.session.doc.clone();
    let response = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.batch",
        json!({"commands": [
            {"command": "file.new"},
            {"command": "sketch.line", "params": {"points": [[0, 0], [10, 10]]}}
        ]}),
    );
    assert_eq!(response["result"]["completed"], 1, "the new design ran before the failure: {response}");
    assert_eq!(response["result"]["rolled_back"], true);
    assert!(Arc::ptr_eq(&app.session.doc, &before));
    assert!(app.agent_chat.backend.is_some());
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(40.0))["ok"], true);
    ended(&script, "");
    poll(&mut app, &ctx);
    assert_eq!(app.session.undo.len(), 2, "edits before and after the failed batch share one turn");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.features.len(), 1);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_agents_cancelled_open_cannot_replace_the_design_later() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-chat-cancel-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("next.solidcraft");
    solidcraft_engine_app::session().execute("file.save_as", &json!({"path": path})).unwrap();
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    let original = app.session.doc.clone();
    send(&mut app, &ctx, "open another design".into());
    let (started_tx, started_rx) = channel();
    let (release_tx, release_rx) = channel();
    app.file_load.worker_gate = Some((started_tx, release_rx));
    let reply = ask(&tx, "engine.execute", json!({"command": "doc.open", "params": {"path": path}, "allow_paths": [dir]}));
    pump_tools(&mut app);
    app.drain_control(&ctx);
    started_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    cancel(&mut app);
    ended(&script, "cancelled");
    poll(&mut app, &ctx);
    release_tx.send(()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.file_load.idle() && std::time::Instant::now() < deadline {
        crate::file_load::tick(&mut app, &ctx);
        std::thread::yield_now();
    }
    assert!(app.file_load.idle());
    assert_eq!(reply.try_recv().unwrap()["ok"], false, "a stopped turn cannot finish its pending open");
    assert!(Arc::ptr_eq(&app.session.doc, &original));
    assert_eq!(app.docs.count(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn programmatic_replacement_clears_the_conversation_and_invalidates_its_requests() {
    for command in ["file.new", "FILE.NEW"] {
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        send(&mut app, &ctx, "first request".into());
        let queued = ask(&tx, "engine.execute", boxed(0.0));
        pump_tools(&mut app);
        app.run(command, json!({})).unwrap();
        app.drain_control(&ctx);
        assert_eq!(queued.try_recv().unwrap()["ok"], false);
        assert!(app.agent_chat.items.is_empty() && app.agent_chat.backend.is_none());
        assert!(app.session.doc.features.is_empty() && app.session.undo.is_empty());
        assert!(script.calls().iter().any(|c| c == "cancel"));
    }
}

#[test]
fn a_script_resets_chat_only_after_a_replacement_succeeds() {
    for (steps, replaced) in [
        (json!([{"command": "missing.command"}, {"command": "file.new"}]), false),
        (json!([{"command": "file.new"}]), true),
        (json!([{"id": "FILE.NEW"}]), true),
        (json!([{"command": "file.new"}, {"command": "missing.command"}]), true),
    ] {
        for params in [steps.clone(), json!({"commands": steps})] {
            let (mut app, _script, ctx) = app_with_script();
            send(&mut app, &ctx, "first request".into());
            let (req, reply) = ControlRequest::new("engine.script", params);
            app.run_control(&ctx, req);
            assert!(reply.try_recv().is_ok());
            assert_eq!(app.agent_chat.backend.is_none(), replaced);
            assert_eq!(app.agent_chat.items.is_empty(), replaced);
            assert_eq!(app.agent_chat.turn.is_none(), replaced);
        }
    }
}

#[test]
fn switching_tabs_completes_background_jobs_while_closing_refuses_them() {
    // Switching tabs keeps per-tab off-thread Ahead and Answer jobs running on their own tab
    // without touching the newly active tab.
    for (params, expect_ok) in [(boxed(0.0), true), (json!({"command": "file.export", "params": {}}), false)] {
        let (mut app, tx) = app_in_a_turn();
        let ctx = crate::fonts::test_context();
        app.apply_off_thread = Some(std::time::Duration::ZERO);
        app.preferences.agent_off_thread = true;
        app.preferences.ai_permissions = agents::Mode::All;
        let reply = ask(&tx, "engine.execute", params);
        pump_tools(&mut app);
        app.drain_control(&ctx);
        assert!(app.chat_jobs.job.is_some() || !app.chat_jobs.answering.is_empty(), "the worker result waits for a later frame");
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        let incoming = app.session.doc.clone();
        let log = app.session.log.clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let response = loop {
            app.poll_control_jobs(&ctx);
            if let Ok(r) = reply.try_recv() {
                break r;
            }
            assert!(std::time::Instant::now() < deadline, "background job did not finish");
            std::thread::yield_now();
        };
        assert_eq!(response["ok"], expect_ok, "{response}");
        assert!(Arc::ptr_eq(&app.session.doc, &incoming), "active tab is untouched");
        assert_eq!(app.session.log, log);
        assert!(app.session.undo.is_empty());
        crate::documents::switch(&mut app, 0);
        assert_eq!(app.session.doc.features.len(), usize::from(expect_ok));
    }

    // Closing the tab while an off-thread job is in flight refuses it immediately without waiting.
    for params in [boxed(0.0), json!({"command": "file.export", "params": {}})] {
        let (mut app, tx) = app_in_a_turn();
        let ctx = crate::fonts::test_context();
        app.apply_off_thread = Some(std::time::Duration::ZERO);
        app.preferences.agent_off_thread = true;
        app.preferences.ai_permissions = agents::Mode::All;
        let reply = ask(&tx, "engine.execute", params);
        pump_tools(&mut app);
        app.drain_control(&ctx);
        assert!(app.chat_jobs.job.is_some() || !app.chat_jobs.answering.is_empty());
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        let incoming = app.session.doc.clone();
        let log = app.session.log.clone();
        crate::documents::close(&mut app, 0, true);
        let response = reply.try_recv().expect("closing the tab must refuse the job without waiting");
        assert_eq!(response["ok"], false);
        assert!(Arc::ptr_eq(&app.session.doc, &incoming));
        assert_eq!(app.session.log, log);
        assert!(app.session.undo.is_empty());
    }
}

/// #39688: a batch with a run of sketch moves is computed ahead for the shown tab with the design
/// after the last move only. When its tab goes to the background meanwhile, where each move is
/// evaluated, it is computed again with every design, so nothing is built on the window thread.
#[test]
fn a_run_of_sketch_moves_that_goes_to_the_background_is_computed_again_beside_the_window() {
    let (mut app, tx) = app_in_a_turn();
    let ctx = crate::fonts::test_context();
    app.run("sketch.create", json!({"plane": "XY", "name": "First"})).unwrap();
    app.run("sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30], [0, 30]], "closed": true})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("solid.extrude", json!({"sketch": "First", "distance": 10, "operation": "new"})).unwrap();
    app.apply_off_thread = Some(std::time::Duration::ZERO);
    app.preferences.agent_off_thread = true;
    app.preferences.ai_permissions = agents::Mode::All;
    let step =
        |near: [i32; 2], to: [i32; 2]| json!({"command": "sketch.move_points", "params": {"sketch": "First", "moves": [{"near": near, "to": to}]}});
    let reply = ask(&tx, "engine.batch", json!({"commands": [step([40, 30], [50, 30]), step([50, 30], [60, 30])]}));
    pump_tools(&mut app);
    app.drain_control(&ctx);
    assert!(app.chat_jobs.job.is_some(), "computed beside the window");
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    let built = |app: &mut SolveApp| app.docs.background_mut().next().map(|slot| slot.session.model.recomputed).expect("the first tab");
    let before = built(&mut app);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let response = loop {
        app.poll_control_jobs(&ctx);
        if let Ok(r) = reply.try_recv() {
            break r;
        }
        assert!(std::time::Instant::now() < deadline, "background job did not finish");
        std::thread::yield_now();
    };
    assert_eq!(response["result"]["completed"], 2, "{response}");
    assert_eq!(built(&mut app), before, "no feature is built on the window thread");
    crate::documents::switch(&mut app, 0);
    // 40 x 30 x 10, and a triangle of 20 x 30 / 2 mm² for the corner moved 20 along.
    let volume = app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 15000.0).abs() < 1e-6, "{volume}");
}

#[test]
fn switching_tabs_refuses_screenshots_and_continues_background_commands() {
    for animate in [false, true] {
        let (mut app, tx) = app_in_a_turn();
        let ctx = crate::fonts::test_context();
        app.ui.agent_cursor.show = animate;
        solidcraft_ui_registry::publish_handle("toolbar:solid.box", egui::pos2(100.0, 100.0));
        app.ui.agent_cursor.speed = crate::agent_cursor::Speed::Times(1.0);
        let change = ask(&tx, "engine.execute", boxed(0.0));
        let shot = ask(&tx, "ui.screenshot", json!({}));
        pump_tools(&mut app);
        // Capture a request already waiting for a frame, as well as a queued command.
        let screenshot = app.chat_jobs.held.pop_back().unwrap();
        app.run_control(&ctx, screenshot);
        assert_eq!(app.shots.pending.len(), 1);
        if animate {
            app.drain_control(&ctx);
            assert!(app.agent.busy(), "the command is waiting on cursor animation");
        }
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        let other = app.session.doc.clone();
        assert!(!app.agent.busy(), "switching tabs aborts the outgoing cursor glide");
        app.drain_control(&ctx);
        crate::agent_cursor::step(&mut app, &ctx);
        app.collect_screenshots(&ctx);
        let shot_reply = shot.try_recv().expect("pending screenshot is refused on tab switch");
        assert_eq!(shot_reply["ok"], false);
        assert!(shot_reply["error"].as_str().is_some_and(|e| e.contains("active")));
        let change_reply = change.try_recv().expect("queued or extracted command runs on its background tab");
        assert_eq!(change_reply["ok"], true, "{change_reply}");
        assert!(Arc::ptr_eq(&app.session.doc, &other));
        assert!(app.session.undo.is_empty() && app.shots.pending.is_empty());
        assert!(app.shots.queued.is_empty(), "a refused screenshot must not capture the incoming tab");
        crate::documents::switch(&mut app, 0);
        assert_eq!(app.session.doc.features.len(), 1);
        // Adopting into a blank tab replaces the document and clears its old conversation.
        app.session.doc_mut().features.clear();
        app.session.undo.clear();
        app.agent_chat.input = "discarded draft".into();
        crate::documents::adopt(&mut app, solidcraft_engine_app::session());
        assert!(app.agent_chat.input.is_empty() && app.agent_chat.items.is_empty());
    }
}

#[test]
fn late_events_approvals_and_undo_stay_with_the_originating_document() {
    let (mut app, first, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    send(&mut app, &ctx, "make two blocks".into());
    for x in [0.0, 20.0] {
        let reply = ask(&tx, "engine.execute", boxed(x));
        frame(&mut app);
        assert_eq!(reply.try_recv().unwrap()["ok"], true);
    }
    assert_eq!(app.session.undo.len(), 2);
    app.preferences.ai_permissions = agents::Mode::Ask;
    let held = ask(&tx, "engine.execute", boxed(40.0));
    pump_tools(&mut app);
    assert_eq!(app.agent_chat.waiting(), 1);
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert!(matches!(held.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)), "switching tabs keeps the approval waiting on its own tab");
    assert_eq!(app.agent_chat.waiting(), 0);
    first.report(Event::Text { thought: false, text: "Waiting on approval in the first design".into() });
    frame(&mut app);
    assert!(app.agent_chat.items.is_empty());
    assert!(app.session.doc.features.is_empty() && app.session.undo.is_empty());

    crate::documents::switch(&mut app, 0);
    assert_eq!(app.agent_chat.waiting(), 1);
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::Agent { text, .. } if text == "Waiting on approval in the first design")));
    let id = app.agent_chat.held[0].id;
    approve(&mut app, id, true);
    frame(&mut app);
    assert_eq!(held.try_recv().unwrap()["ok"], true);
    ended(&first, "");
    frame(&mut app);
    assert_eq!(app.session.doc.features.len(), 3);
    assert_eq!(app.session.undo.len(), 1, "the turn merged only its own undo");
    let changes = app.agent_chat.items.iter().position(|i| matches!(i, Item::Changes { steps: 3, .. })).unwrap();
    undo_changes(&mut app, changes);
    assert!(app.session.doc.features.is_empty());
    crate::documents::switch(&mut app, 1);
    app.preferences.ai_features = false;
    poll(&mut app, &ctx);
    crate::documents::switch(&mut app, 0);
    assert!(app.agent_chat.backend.is_none(), "disabling AI stops hidden conversations too");
}

fn texts(app: &SolveApp) -> Vec<String> {
    app.agent_chat.pending.iter().map(|p| p.text.clone()).collect()
}

/// While the agent works a message is queued, not dropped and not sent; it is not in the
/// transcript as a sent message, but waits as a pending one that can be edited and removed.
#[test]
fn a_message_typed_while_busy_is_queued() {
    let (mut app, script, ctx) = app_with_script();
    send(&mut app, &ctx, "make a box".into());
    assert_eq!(app.agent_chat.state(), State::Busy);
    send(&mut app, &ctx, "then a cylinder".into());
    send(&mut app, &ctx, "   ".into());
    send(&mut app, &ctx, "and a sphere".into());
    assert_eq!(texts(&app), ["then a cylinder", "and a sphere"]);
    assert_eq!(script.calls(), ["prompt: make a box"], "nothing else was sent");
    let users = app.agent_chat.items.iter().filter(|i| matches!(i, Item::User { .. })).count();
    assert_eq!(users, 1, "queued messages are not sent messages yet");
    // Remove one; edit the other.
    remove_pending(&mut app, 0);
    assert_eq!(texts(&app), ["and a sphere"]);
    app.agent_chat.pending[0].text = "and a cone".into();
    assert_eq!(app.agent_chat.waiting(), 0);
    assert!(status(&app)["pending"][0]["text"] == "and a cone");
}

/// When the turn ends normally the queue goes as the next prompt, all messages in order in one.
#[test]
fn the_queue_is_sent_when_the_turn_ends() {
    let (mut app, script, ctx) = app_with_script();
    send(&mut app, &ctx, "first".into());
    send(&mut app, &ctx, "second".into());
    send(&mut app, &ctx, "third".into());
    ended(&script, "");
    poll(&mut app, &ctx);
    assert_eq!(script.calls(), ["prompt: first", "prompt: second\n\nthird"]);
    assert!(app.agent_chat.pending.is_empty());
    assert_eq!(app.agent_chat.state(), State::Busy, "the next turn is under way");
    assert!(matches!(app.agent_chat.items.last(), Some(Item::User { text, .. }) if text == "second\n\nthird"));
    // Nothing queued: the end of the turn just ends it.
    ended(&script, "");
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.state(), State::Ready);
    assert_eq!(script.calls().len(), 2);
}

/// Stop does not send the queue by itself; it stays, with a Send that sends it later.
#[test]
fn stop_keeps_the_queue() {
    let (mut app, script, ctx) = app_with_script();
    send(&mut app, &ctx, "first".into());
    send(&mut app, &ctx, "later".into());
    cancel(&mut app);
    assert_eq!(script.calls(), ["prompt: first", "cancel"]);
    ended(&script, "cancelled");
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.state(), State::Ready);
    assert_eq!(texts(&app), ["later"], "still queued");
    assert_eq!(script.calls().len(), 2, "not sent");
    // Send (the bubble's button) sends it, without the interruption note.
    send_now(&mut app, &ctx);
    assert_eq!(script.calls(), ["prompt: first", "cancel", "prompt: later"]);
    assert!(app.agent_chat.pending.is_empty());
}

#[test]
fn an_unresponsive_cancel_exit_keeps_the_queue_and_completed_changes() {
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    let before = app.session.doc.clone();
    send(&mut app, &ctx, "two boxes".into());
    let replies: Vec<_> = [0.0, 20.0].into_iter().map(|x| ask(&tx, "engine.execute", boxed(x))).collect();
    frame(&mut app);
    for reply in replies {
        assert_eq!(reply.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    }
    let completed = app.session.doc.clone();
    let statuses = [Some(ToolStatus::Completed), Some(ToolStatus::Failed), Some(ToolStatus::Pending), Some(ToolStatus::InProgress), None];
    for (id, status) in statuses.into_iter().enumerate() {
        script.report(Event::Tool { id: id.to_string(), title: Some("search".into()), kind: None, status, input: None, output: None });
    }
    poll(&mut app, &ctx);
    send(&mut app, &ctx, "later".into());
    cancel(&mut app);
    script.report(Event::Exited { tail: vec![tr_by_id("ui.agent_chat_cancel_timeout").to_string()] });
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.state(), State::Exited);
    assert!(app.agent_chat.backend.is_none() && app.agent_chat.turn.is_none());
    assert_eq!(texts(&app), ["later"]);
    assert_eq!(script.prompts().len(), 1, "disconnect must not send the queue");
    assert!(Arc::ptr_eq(&app.session.doc, &completed), "completed changes stay in the design");
    let statuses: Vec<_> = app
        .agent_chat
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Tool { status, .. } => Some(*status),
            _ => None,
        })
        .collect();
    assert_eq!(
        statuses,
        [Some(ToolStatus::Completed), Some(ToolStatus::Failed), Some(ToolStatus::Failed), Some(ToolStatus::Failed), Some(ToolStatus::Failed)]
    );
    let changes = app.agent_chat.items.iter().rposition(|i| matches!(i, Item::Changes { steps: 2, .. })).expect("the completed changes are grouped");
    undo_changes(&mut app, changes);
    assert!(Arc::ptr_eq(&app.session.doc, &before), "the completed changes still undo together");
}

/// Send now: cancel first, the prompt only after the agent has ended the cancelled turn, with a
/// note that the previous step was interrupted (shown without it in the conversation).
#[test]
fn send_now_cancels_then_sends_with_a_note() {
    let (mut app, script, ctx) = app_with_script();
    send(&mut app, &ctx, "build a gearbox".into());
    send(&mut app, &ctx, "use 12 teeth instead".into());
    send_now(&mut app, &ctx);
    assert_eq!(script.calls(), ["prompt: build a gearbox", "cancel"], "cancel alone, the prompt waits for the end");
    poll(&mut app, &ctx);
    assert_eq!(script.calls().len(), 2);
    ended(&script, "cancelled");
    poll(&mut app, &ctx);
    assert_eq!(script.calls(), ["prompt: build a gearbox".to_string(), "cancel".into(), format!("prompt: {INTERRUPT_NOTE}\n\nuse 12 teeth instead")]);
    assert!(matches!(app.agent_chat.items.last(), Some(Item::User { text, .. }) if text == "use 12 teeth instead"));
    // Stop after Send now wins: nothing more is sent by itself.
    send(&mut app, &ctx, "one more".into());
    send_now(&mut app, &ctx);
    cancel(&mut app);
    ended(&script, "cancelled");
    poll(&mut app, &ctx);
    assert_eq!(texts(&app), ["one more"]);
}

/// The steered message also goes after a turn that ended by itself just before the cancel arrived.
#[test]
fn send_now_after_the_turn_already_ended_still_sends() {
    let (mut app, script, ctx) = app_with_script();
    send(&mut app, &ctx, "a".into());
    send(&mut app, &ctx, "b".into());
    send_now(&mut app, &ctx);
    ended(&script, "");
    poll(&mut app, &ctx);
    assert_eq!(script.calls().last().map(String::as_str), Some("prompt: b"), "no note: nothing was interrupted");
}

/// What an interrupted turn changed undoes as one step, and the steered message starts its own.
#[test]
fn an_interrupted_turns_changes_undo_as_one_step() {
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    let before = app.session.doc.clone();
    let depth = app.session.undo.len();
    send(&mut app, &ctx, "two boxes".into());
    let replies: Vec<_> = [0.0, 20.0].into_iter().map(|x| ask(&tx, "engine.execute", boxed(x))).collect();
    frame(&mut app);
    for r in replies {
        assert_eq!(r.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    }
    send(&mut app, &ctx, "stop, make it one".into());
    send_now(&mut app, &ctx);
    ended(&script, "cancelled");
    poll(&mut app, &ctx);
    assert_eq!(app.session.undo.len(), depth + 1, "the interrupted message is one step");
    let n = app.agent_chat.items.iter().rposition(|i| matches!(i, Item::Changes { steps: 2, .. })).expect("its changes are listed");
    // The steered message is on its own turn.
    assert!(app.agent_chat.turn.as_ref().is_some_and(|t| t.label.contains("stop, make it one") && t.changes == 0));
    undo_changes(&mut app, n);
    assert!(Arc::ptr_eq(&app.session.doc, &before));
}

/// What the user changes by hand between two messages is told to the agent before the next one,
/// with the parameters and features it touched (#10854): the agent built a hole on a parameter,
/// the user changed it, and the agent picked the old rim. Its own changes, and a design it has not
/// seen yet (a new chat), bring no note.
#[test]
fn a_change_by_hand_between_messages_is_told_to_the_agent() {
    use solidcraft_engine::doc::Param;
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    *app.agent_chat.attach_selection = false;
    let expr = |app: &SolveApp| app.session.doc.params.iter().find(|p| p.name == "w").map(|p| p.expr.clone()).unwrap();

    send(&mut app, &ctx, "a box and a parameter w".into());
    let replies = [
        ask(&tx, "engine.execute", json!({"command": "parameters.add", "params": {"name": "w", "expression": "10", "unit": "mm"}})),
        ask(&tx, "engine.execute", boxed(0.0)),
    ];
    frame(&mut app);
    for r in replies {
        assert_eq!(r.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    }
    ended(&script, "");
    poll(&mut app, &ctx);
    send(&mut app, &ctx, "thanks".into());
    assert_eq!(script.calls().last().map(String::as_str), Some("prompt: thanks"), "the agent made those changes itself");
    ended(&script, "");
    poll(&mut app, &ctx);

    let old = expr(&app);
    app.run("parameters.change", json!({"name": "w", "expression": "25"})).unwrap();
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [30, 0, 0]})).unwrap();
    let added = app.session.doc.features.last().map(|f| f.name.clone()).unwrap();
    send(&mut app, &ctx, "chamfer it".into());
    let sent = text_of(script.prompts().last().unwrap());
    // The new box may bring parameters of its own after `w`.
    let new = expr(&app);
    assert!(sent.starts_with(&format!("[The user changed the design by hand since your last reply (parameters: w {old} -> {new}")), "{sent}");
    assert!(sent.contains(&format!("; features: {added} (new)). Read it again before")), "{sent}");
    assert!(sent.ends_with("chat.]\n\nchamfer it"), "{sent}");
    assert!(
        matches!(app.agent_chat.items.iter().rev().find(|i| matches!(i, Item::User { .. })), Some(Item::User { text, .. }) if text == "chamfer it")
    );
    script.report(Event::Text { thought: false, text: "done".into() });
    ended(&script, "");
    poll(&mut app, &ctx);
    send(&mut app, &ctx, "and again".into());
    assert_eq!(script.calls().last().map(String::as_str), Some("prompt: and again"), "told once");
    ended(&script, "");
    poll(&mut app, &ctx);

    // The note's other parts, and its bound on what it lists.
    let seen = app.session.doc.as_ref().clone();
    assert!(changed_note(&seen, &seen.clone()).is_none());
    let mut rolled = seen.clone();
    rolled.marker = Some(0);
    let first = seen.features.first().map(|f| f.name.clone()).unwrap();
    assert!(changed_note(&seen, &rolled).unwrap().contains(&format!("(the History marker is now before {first}, so it")));
    let mut many = seen.clone();
    let w = seen.params.iter().find(|p| p.name == "w").cloned().unwrap();
    many.params.extend((0..20).map(|i| Param { name: format!("p{i}"), ..w.clone() }));
    assert!(changed_note(&seen, &many).unwrap().contains(&format!(", p11 = {} (new) and 8 more)", w.expr)));

    // A new chat starts a session that has seen nothing.
    app.run("parameters.change", json!({"name": "w", "expression": "30"})).unwrap();
    new_chat(&mut app);
    app.agent_chat.state = Some(State::Ready);
    send(&mut app, &ctx, "hello".into());
    assert_eq!(script.calls().last().map(String::as_str), Some("prompt: hello"));
}

/// The same with a real agent process speaking ACP: `session/cancel` goes out, the agent answers
/// the held prompt with the cancelled stop reason, and only then does the queued text go as a new
/// `session/prompt`.
#[cfg(unix)]
#[test]
fn send_now_with_an_acp_agent_sends_cancel_then_the_prompt() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-steer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("received.log");
    // A fake agent: answers initialize and session/new; holds a prompt whose text says "slow"
    // until it gets session/cancel (then answers it "cancelled"); answers other prompts at once.
    let script = r#"
log="$1"; held=""
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentInfo":{"name":"fake","version":"1"}}}\n' "$id" ;;
    *'"method":"session/new"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"s1"}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      case "$line" in
        *slow*) held="$id" ;;
        *) printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
      esac ;;
    *'"method":"session/cancel"'*)
      if [ -n "$held" ]; then printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$held"; held=""; fi ;;
  esac
done
"#;
    let argv = vec!["sh".to_string(), "-c".to_string(), script.to_string(), "fake-agent".to_string(), log.to_string_lossy().into_owned()];
    let start = backend::StartContext { cwd: dir.clone(), bridge: None, tools: None, wake: Box::new(|| {}) };
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.backend = Some(Box::new(acp_client::AcpBackend::start(&argv, start).unwrap()));
    app.agent_chat.state = Some(State::Starting);
    let ctx = crate::fonts::test_context();
    let until = |app: &mut SolveApp, what: &str, done: &dyn Fn(&SolveApp) -> bool| {
        let t = std::time::Instant::now();
        while !done(app) {
            assert!(t.elapsed() < std::time::Duration::from_secs(20), "timed out waiting for {what}");
            poll(app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    until(&mut app, "the agent to be ready", &|a| a.agent_chat.state() == State::Ready);
    send(&mut app, &ctx, "slow job".into());
    send(&mut app, &ctx, "do this instead".into());
    assert_eq!(texts(&app), ["do this instead"]);
    send_now(&mut app, &ctx);
    until(&mut app, "the steered turn to finish", &|a| a.agent_chat.state() == State::Ready && a.agent_chat.pending.is_empty());
    let methods: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| {
            let m = v["method"].as_str()?.to_string();
            let text = v.pointer("/params/prompt/0/text").and_then(Value::as_str).unwrap_or("");
            Some(if text.is_empty() { m } else { format!("{m}: {text}") })
        })
        .collect();
    assert_eq!(
        methods,
        [
            "initialize".to_string(),
            "session/new".into(),
            "session/prompt: slow job".into(),
            "session/cancel".into(),
            format!("session/prompt: {INTERRUPT_NOTE}\n\ndo this instead"),
        ]
    );
    disconnect(&mut app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// New chat: the running message is stopped, the transcript and the queue are cleared, a fresh
/// session starts on the same agent, the mode stays, and the design's undo history is untouched.
#[test]
fn new_chat_clears_everything_and_keeps_the_agent_and_mode() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.modes = vec![("plan".into(), "Plan".into()), ("code".into(), "Code".into())];
    app.agent_chat.mode = "plan".into();
    app.agent_chat.agent_id = Some("claude".into());
    let depth = app.session.undo.len();
    assert!(!new_chat_needs_confirm(&app));
    send(&mut app, &ctx, "first".into());
    send(&mut app, &ctx, "queued".into());
    assert!(new_chat_needs_confirm(&app), "a running message and a queue ask first");
    new_chat(&mut app);
    assert_eq!(script.calls(), ["prompt: first", "cancel", "new_session"]);
    assert!(app.agent_chat.items.is_empty() && app.agent_chat.pending.is_empty());
    assert_eq!(app.agent_chat.state(), State::Starting);
    assert_eq!(app.agent_chat.agent_id.as_deref(), Some("claude"));
    // The cancelled message's late end is not reported; the fresh session is ready again.
    ended(&script, "cancelled");
    script.report(Event::Modes { current: "code".into(), available: vec![] });
    script.report(Event::Ready { agent: "fake".into(), images: false });
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.state(), State::Ready);
    assert!(app.agent_chat.items.is_empty(), "no notice about the old message");
    assert_eq!(app.agent_chat.mode, "plan", "the mode is kept");
    assert_eq!(app.session.undo.len(), depth);
    assert!(!new_chat_needs_confirm(&app));
}

#[test]
fn a_failed_new_chat_does_not_hide_completion_notices_after_reconnecting() {
    for (reason, message) in [("max_tokens", "ui.agent_chat_reply_cut_off"), ("refusal", "ui.agent_chat_reply_declined")] {
        let (mut app, old, ctx) = app_with_script();
        send(&mut app, &ctx, "first".into());
        new_chat(&mut app);
        old.report(Event::Exited { tail: vec!["replacement could not start".into()] });
        poll(&mut app, &ctx);
        assert_eq!(app.agent_chat.state(), State::Failed);
        assert!(app.agent_chat.backend.is_none());
        new_chat(&mut app);

        let replacement = Script::default();
        app.agent_chat.backend = Some(Box::new(replacement.clone()));
        replacement.report(Event::Ready { agent: "replacement".into(), images: false });
        poll(&mut app, &ctx);
        send(&mut app, &ctx, "second".into());
        ended(&replacement, reason);
        poll(&mut app, &ctx);
        assert_eq!(app.agent_chat.state(), State::Ready);
        assert!(
            app.agent_chat.items.iter().any(|item| matches!(item, Item::Notice { text, .. } if text == solidcraft_ui_text::tr_by_id(message))),
            "{reason} must remain visible"
        );
    }
}

/// New chat releases an ACP adapter's sessions by ending it before starting its replacement.
#[cfg(unix)]
#[test]
fn new_chat_with_an_acp_agent_restarts_the_process() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-new-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("received.log");
    let script = r#"
log="$1"; n=0
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"agentInfo":{"name":"fake","version":"1"}}}\n' "$id" ;;
    *'"method":"session/new"'*) n=$((n+1)); printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"s%s"}}\n' "$id" "$n" ;;
    *'"method":"session/prompt"'*) case "$line" in *stalled*) ;; *) printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;; esac ;;
  esac
done
"#;
    let argv = vec!["sh".to_string(), "-c".to_string(), script.to_string(), "fake-agent".to_string(), log.to_string_lossy().into_owned()];
    let start = backend::StartContext { cwd: dir.clone(), bridge: None, tools: None, wake: Box::new(|| {}) };
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.backend = Some(Box::new(acp_client::AcpBackend::start(&argv, start).unwrap()));
    app.agent_chat.state = Some(State::Starting);
    let ctx = crate::fonts::test_context();
    let until = |app: &mut SolveApp, done: &dyn Fn(&SolveApp) -> bool| {
        let t = std::time::Instant::now();
        while !done(app) {
            assert!(t.elapsed() < std::time::Duration::from_secs(20), "timed out");
            poll(app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    until(&mut app, &|a| a.agent_chat.state() == State::Ready);
    send(&mut app, &ctx, "hello".into());
    until(&mut app, &|a| a.agent_chat.state() == State::Ready);
    assert!(!app.agent_chat.items.is_empty());
    let pid = app.agent_chat.backend.as_ref().and_then(|b| b.pid());
    new_chat(&mut app);
    assert!(app.agent_chat.items.is_empty());
    until(&mut app, &|a| a.agent_chat.state() == State::Ready);
    assert_ne!(app.agent_chat.backend.as_ref().and_then(|b| b.pid()), pid, "a fresh process owns the new chat");
    send(&mut app, &ctx, "again".into());
    until(&mut app, &|a| a.agent_chat.state() == State::Ready);
    let log_text = std::fs::read_to_string(&log).unwrap();
    let methods: Vec<String> =
        log_text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| v["method"].as_str().map(String::from)).collect();
    assert_eq!(methods, ["initialize", "session/new", "session/prompt", "session/cancel", "initialize", "session/new", "session/prompt"]);
    assert!(log_text.lines().last().is_some_and(|l| l.contains("\"s1\"")), "the prompt goes to the replacement's session: {log_text}");
    send(&mut app, &ctx, "stalled".into());
    assert_eq!(app.agent_chat.state(), State::Busy);
    new_chat(&mut app);
    new_chat(&mut app);
    until(&mut app, &|a| a.agent_chat.state() == State::Ready);
    assert!(!app.agent_chat.discard_end, "even repeated New chat retires the cancelled turn");
    assert!(app.agent_chat.items.is_empty(), "the cancelled conversation contributes no late notices");
    send(&mut app, &ctx, "after cancellation".into());
    until(&mut app, &|a| a.agent_chat.state() == State::Ready);
    disconnect(&mut app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #9811: an agent that offers the standard `systemPrompt` field gets the note in it, on the first
/// session and on the one New chat opens, with the custom instructions set before it (#8220).
#[cfg(unix)]
#[test]
fn an_acp_agent_offering_the_standard_field_gets_the_system_note_in_every_session() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-note-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("received.log");
    let script = r#"
log="$1"; n=0
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"agentCapabilities":{"sessionCapabilities":{"systemPrompt":{}}},"agentInfo":{"name":"fake","version":"1"}}}\n' "$id" ;;
    *'"method":"session/new"'*) n=$((n+1)); printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"s%s"}}\n' "$id" "$n" ;;
  esac
done
"#;
    let argv = vec!["sh".to_string(), "-c".to_string(), script.to_string(), "fake-agent".to_string(), log.to_string_lossy().into_owned()];
    let bridge = acp::McpBridge { cli: dir.join("solidcraft-cli"), cli_args: Vec::new(), port: 7878, allow_paths: Vec::new() };
    let start = backend::StartContext { cwd: dir.clone(), bridge: Some(bridge.clone()), tools: None, wake: Box::new(|| {}) };
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.backend = Some(Box::new(acp_client::AcpBackend::start(&argv, start).unwrap()));
    app.agent_chat.state = Some(State::Starting);
    let ctx = crate::fonts::test_context();
    let until = |app: &mut SolveApp, done: &dyn Fn(&SolveApp) -> bool| {
        let t = std::time::Instant::now();
        while !done(app) {
            assert!(t.elapsed() < std::time::Duration::from_secs(20), "timed out");
            poll(app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    until(&mut app, &|a| a.agent_chat.state() == State::Ready);
    app.preferences.agent_instructions = "Print flat side down.".into();
    new_chat(&mut app);
    until(&mut app, &|a| a.agent_chat.state() == State::Ready);
    let sessions: Vec<Value> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["method"] == "session/new")
        .collect();
    assert_eq!(sessions.len(), 2);
    let notes = [acp::SYSTEM_NOTE.to_string(), acp::system_note("Print flat side down.")];
    for (session, note) in sessions.iter().zip(&notes) {
        assert_eq!(session.pointer("/params/systemPrompt/content/0/text").and_then(Value::as_str), Some(note.as_str()));
        assert_eq!(session["params"]["cwd"], dir.to_string_lossy().as_ref());
        assert_eq!(session["params"]["mcpServers"], json!([bridge.to_json()]));
    }
    disconnect(&mut app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #8220: Preferences → AI shows the Custom instructions field; `ui.agent_chat` sets them (cut at
/// the limit) and reports them; Connect sends them in the endpoint's system note, and an edit
/// reaches the conversation New chat opens.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn custom_instructions_reach_the_system_note_of_each_new_session() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let log = seen.clone();
    let http: backend::HttpFn = Arc::new(move |r: &backend::HttpRequest| {
        if r.url.ends_with("/chat/completions") {
            log.lock().unwrap().push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
            return Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "ok"}}]}).to_string().into_bytes()));
        }
        Ok((200, b"{\"data\":[]}".to_vec()))
    });
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.services.agent_http = Some(http);
    crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_ASSISTANT);
    h.frames(4);
    assert!(solidcraft_ui_registry::rect_of("prefs:agent_instructions").is_some(), "the field is on the AI page");
    h.app.preferences.ai_features = true;
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("prefs_agent_instructions")));
    h.frames(2);
    h.step(&json!({"text": "M3"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.preferences.agent_instructions, "M3", "typed text lands in the field");
    assert!(h.app.prefs_window.shell.filter.is_empty(), "Preferences search does not take the typing");
    let long = "x".repeat(acp::INSTRUCTIONS_LIMIT + 5);
    assert_eq!(
        h.call("ui.agent_chat", json!({"instructions": long}))["result"]["instructions"].as_str().map(str::len),
        Some(acp::INSTRUCTIONS_LIMIT)
    );
    assert!(!h.call("ui.agent_chat", json!({"instructions": 3}))["error"].is_null());
    assert_eq!(h.call("ui.agent_chat", json!({"instructions": "Use M3 screws."}))["result"]["instructions"], "Use M3 screws.");

    h.app.preferences.agents.push(agents::AgentConfig {
        id: "api-1".into(),
        kind: agents::Kind::Api,
        base_url: "http://localhost:11434/v1".into(),
        model: "m".into(),
        ..Default::default()
    });
    h.app.agent_chat.agent_id = Some("api-1".into());
    let ctx = crate::fonts::test_context();
    let until = |app: &mut SolveApp, done: &dyn Fn(&SolveApp) -> bool| {
        let t = std::time::Instant::now();
        while !done(app) {
            assert!(t.elapsed() < std::time::Duration::from_secs(20), "timed out");
            poll(app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let sent = |n: usize| {
        let seen = seen.clone();
        move |a: &SolveApp| a.agent_chat.state() == State::Ready && seen.lock().unwrap().len() == n
    };
    connect(&mut h.app, &ctx);
    until(&mut h.app, &|a| a.agent_chat.state() == State::Ready);
    send(&mut h.app, &ctx, "one".into());
    until(&mut h.app, &sent(1));
    // Editing the field leaves the running conversation's note alone.
    h.app.preferences.agent_instructions = "Print flat side down.".into();
    send(&mut h.app, &ctx, "two".into());
    until(&mut h.app, &sent(2));
    new_chat(&mut h.app);
    until(&mut h.app, &|a| a.agent_chat.state() == State::Ready);
    send(&mut h.app, &ctx, "three".into());
    until(&mut h.app, &sent(3));
    let notes: Vec<Value> = seen.lock().unwrap().iter().map(|body| body["messages"][0]["content"].clone()).collect();
    assert_eq!(notes, [acp::system_note("Use M3 screws."), acp::system_note("Use M3 screws."), acp::system_note("Print flat side down.")]);
    disconnect(&mut h.app);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn preferences_custom_instructions_sync_on_commit_and_ignore_cancel() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let log = seen.clone();
    let http: backend::HttpFn = Arc::new(move |r: &backend::HttpRequest| {
        if r.url.ends_with("/chat/completions") {
            log.lock().unwrap().push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
            return Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "ok"}}]}).to_string().into_bytes()));
        }
        Ok((200, b"{\"data\":[]}".to_vec()))
    });
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.services.agent_http = Some(http);
    h.app.preferences.ai_features = true;
    h.app.preferences.agent_instructions = "Initial rule.".into();
    h.app.preferences.agents.push(agents::AgentConfig {
        id: "api-1".into(),
        kind: agents::Kind::Api,
        base_url: "http://localhost:11434/v1".into(),
        model: "m".into(),
        ..Default::default()
    });
    h.app.agent_chat.agent_id = Some("api-1".into());
    let ctx = crate::fonts::test_context();
    let until = |app: &mut SolveApp, done: &dyn Fn(&SolveApp) -> bool| {
        let t = std::time::Instant::now();
        while !done(app) {
            assert!(t.elapsed() < std::time::Duration::from_secs(20), "timed out");
            poll(app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let sent = |n: usize| {
        let seen = seen.clone();
        move |a: &SolveApp| a.agent_chat.state() == State::Ready && seen.lock().unwrap().len() == n
    };

    connect(&mut h.app, &ctx);
    until(&mut h.app, &|a| a.agent_chat.state() == State::Ready);
    send(&mut h.app, &ctx, "one".into());
    until(&mut h.app, &sent(1));

    // Open Preferences, type an uncommitted draft, then Cancel: running chat keeps "Initial rule.".
    crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_ASSISTANT);
    h.frames(3);
    h.app.preferences.agent_instructions = "Draft that will be cancelled.".into();
    poll(&mut h.app, &ctx);
    assert_eq!(h.app.agent_chat.synced_instructions.as_deref(), Some("Initial rule."));
    h.step(&json!({"click": {"handle": "prefs:cancel"}})).unwrap();
    h.frames(3);
    assert!(!h.app.prefs_window.shell.open);
    assert_eq!(h.app.preferences.agent_instructions, "Initial rule.");
    send(&mut h.app, &ctx, "two".into());
    until(&mut h.app, &sent(2));

    // Open Preferences, edit, and click Apply (keeping dialog open): running chat updates immediately.
    crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_ASSISTANT);
    h.frames(3);
    h.app.preferences.agent_instructions = "Applied live rule.".into();
    h.step(&json!({"click": {"handle": "prefs:apply"}})).unwrap();
    h.frames(3);
    assert!(h.app.prefs_window.shell.open);
    poll(&mut h.app, &ctx);
    assert_eq!(h.app.agent_chat.synced_instructions.as_deref(), Some("Applied live rule."));
    send(&mut h.app, &ctx, "three".into());
    until(&mut h.app, &sent(3));

    // Edit again and commit with OK: running chat receives the new rule on the next turn.
    h.app.preferences.agent_instructions = "Updated live rule.".into();
    h.step(&json!({"click": {"handle": "prefs:ok"}})).unwrap();
    h.frames(3);
    assert!(!h.app.prefs_window.shell.open);
    poll(&mut h.app, &ctx);
    assert_eq!(h.app.agent_chat.synced_instructions.as_deref(), Some("Updated live rule."));
    send(&mut h.app, &ctx, "four".into());
    until(&mut h.app, &sent(4));

    let notes: Vec<Value> = seen.lock().unwrap().iter().map(|body| body["messages"][0]["content"].clone()).collect();
    assert_eq!(
        notes,
        [
            acp::system_note("Initial rule."),
            acp::system_note("Initial rule."),
            acp::system_note("Applied live rule."),
            acp::system_note("Updated live rule."),
        ]
    );
    disconnect(&mut h.app);
}

/// A window's event loop on a simulated clock: it keeps the soonest repaint asked of `ctx`, from a
/// frame or from another thread, and runs each frame when it falls due.
#[cfg(not(target_arch = "wasm32"))]
struct SimulatedWindow {
    ctx: egui::Context,
    now: Arc<std::sync::Mutex<f64>>,
    due: Arc<std::sync::Mutex<Option<f64>>>,
    frames: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl SimulatedWindow {
    /// The window paints its first frame at once, as one does when it opens: egui calls the
    /// callback only for a repaint sooner than the one it holds until a frame runs, and what was
    /// asked of `ctx` before the window had no callback to reach.
    fn new(ctx: &egui::Context) -> Self {
        let now = Arc::new(std::sync::Mutex::new(0.0));
        let due = Arc::new(std::sync::Mutex::new(Some(0.0)));
        let (clock, next) = (now.clone(), due.clone());
        ctx.set_request_repaint_callback(move |info| {
            if info.viewport_id == egui::ViewportId::ROOT {
                let when = *clock.lock().unwrap() + info.delay.as_secs_f64();
                let mut next = next.lock().unwrap();
                *next = Some(next.map_or(when, |due| due.min(when)));
            }
        });
        SimulatedWindow { ctx: ctx.clone(), now, due, frames: 0 }
    }

    /// Moves the clock on to `t`, running on the way each frame that falls due.
    fn run_until(&mut self, t: f64, frame: &mut dyn FnMut(&egui::Context)) {
        loop {
            let next = self.due.lock().unwrap().take_if(|due| *due <= t);
            let Some(due) = next else { break };
            let at = due.max(*self.now.lock().unwrap());
            *self.now.lock().unwrap() = at;
            let mut output = self.ctx.run_ui(egui::RawInput { time: Some(at), ..Default::default() }, |ui| frame(ui.ctx()));
            output.textures_delta.clear();
            self.frames += 1;
            assert!(self.frames < 100_000, "the window never stops repainting");
        }
        let mut now = self.now.lock().unwrap();
        *now = now.max(t);
    }
}

/// A streamed answer repaints the window a few times a second, not once per chunk. Ten seconds of
/// chunks every 20 ms on a simulated clock: each chunk used to wake the window at once, so each
/// one painted its own frames. The whole answer still shows within a tenth of a second of its
/// last chunk.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_streamed_answer_keeps_to_its_repaint_budget() {
    use backend::{HttpRequest, HttpStreamFn, HttpStreamResponse};
    const CHUNKS: usize = 500;
    const EVERY: f64 = 0.02;
    // The stream gives the agent each line the test hands it, and says when the agent has it.
    let (line_tx, line_rx) = channel::<Option<String>>();
    let (taken_tx, taken_rx) = channel::<()>();
    let lines = std::sync::Mutex::new((line_rx, taken_tx));
    let http: backend::HttpFn = Arc::new(|_| Ok((200, b"{\"data\":[]}".to_vec())));
    let http_stream: HttpStreamFn = Arc::new(move |_: &HttpRequest, on_line: &mut dyn FnMut(&str) -> bool| {
        let lines = lines.lock().unwrap();
        while let Ok(Some(line)) = lines.0.recv() {
            on_line(&line);
            let _ = lines.1.send(());
        }
        Ok(HttpStreamResponse { status: 200, content_type: "text/event-stream".into(), streamed: true, body: Vec::new() })
    });
    let give = |line: String| {
        line_tx.send(Some(line)).unwrap();
        taken_rx.recv_timeout(std::time::Duration::from_secs(20)).expect("the agent takes the line");
    };
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.services.agent_http = Some(http);
    h.app.services.agent_http_stream = Some(http_stream);
    h.app.preferences.ai_features = true;
    h.app.preferences.agents.push(agents::AgentConfig {
        id: "api-1".into(),
        kind: agents::Kind::Api,
        base_url: "http://localhost:11434/v1".into(),
        model: "m".into(),
        ..Default::default()
    });
    h.app.agent_chat.agent_id = Some("api-1".into());
    let ctx = crate::fonts::test_context();
    let until = |app: &mut SolveApp, done: &dyn Fn(&SolveApp) -> bool| {
        let t = std::time::Instant::now();
        while !done(app) {
            assert!(t.elapsed() < std::time::Duration::from_secs(20), "timed out");
            poll(app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    connect(&mut h.app, &ctx);
    until(&mut h.app, &|a| a.agent_chat.state() == State::Ready);

    let mut window = SimulatedWindow::new(&ctx);
    send(&mut h.app, &ctx, "go".into());
    let mut expected = String::new();
    let (frames, last) = {
        let mut frame = |ctx: &egui::Context| poll(&mut h.app, ctx);
        // What connecting and sending asked for settles first.
        window.run_until(1.0, &mut frame);
        let before = window.frames;
        let mut last = 1.0;
        for k in 0..CHUNKS {
            last = 1.0 + k as f64 * EVERY;
            window.run_until(last, &mut frame);
            let word = format!("w{k}.");
            give(format!(r#"data: {{"choices":[{{"delta":{{"content":"{word}"}}}}]}}"#));
            give(String::new());
            expected.push_str(&word);
        }
        window.run_until(last + 0.1, &mut frame);
        (window.frames - before, last)
    };
    eprintln!("streamed answer: {frames} frames for {CHUNKS} chunks in {:.0} s", last - 1.0 + EVERY);
    let shown = match h.app.agent_chat.items.last() {
        Some(Item::Agent { thought: false, text }) => text.clone(),
        other => panic!("the answer is the last item: {other:?}"),
    };
    assert_eq!(shown, expected, "the whole answer shows within a tenth of a second of its last chunk");
    assert!(frames <= 150, "a streamed answer repaints the window at most 15 times a second: {frames} frames for {CHUNKS} chunks");
    line_tx.send(None).unwrap();
    until(&mut h.app, &|a| a.agent_chat.state() == State::Ready);
    disconnect(&mut h.app);
}

fn models_reply(current: &str) -> Event {
    let m = |id: &str| acp::ModelInfo { id: id.into(), name: id.to_uppercase(), description: String::new() };
    Event::Models { current: current.into(), available: vec![m("fast"), m("smart")] }
}

/// An endpoint's listing whose ids read `vendor/model` and whose names (the descriptions here) read
/// `Vendor: Model`, as OpenRouter's, names its providers; the rows then read the model's name with
/// the id as the tooltip. One vendor is one flat list.
#[test]
fn an_endpoints_vendor_named_listing_names_its_providers() {
    let m = |id: &str, description: &str| acp::ModelInfo { id: id.into(), name: id.into(), description: description.into() };
    assert_eq!(model_provider(&m("openai/gpt-6.1-terra", "OpenAI: GPT-6.1 Terra")), Some(("OpenAI".into(), "GPT-6.1 Terra".into())));
    assert_eq!(model_provider(&m("openai/gpt-6.1-terra", "OpenAI: GPT-6.1 Terra\nmore")), Some(("OpenAI".into(), "GPT-6.1 Terra".into())));
    assert_eq!(model_provider(&m("gpt-6.1-terra", "OpenAI: GPT-6.1 Terra")), None, "no vendor in the id");
    assert_eq!(model_provider(&m("openai/gpt-6.1-terra", "OpenAI: ")), None, "no name");
    assert_eq!(model_provider(&m("openai/gpt-6.1-terra", "")), None);
    assert_eq!(
        model_provider(&m("openai/gpt-6.1-terra", "Provider: Host • current")),
        Some(("Host".into(), "openai/gpt-6.1-terra".into())),
        "an agent's own word first"
    );
    let rows = model_rows(&[m("openai/gpt-6.1-terra", "OpenAI: GPT-6.1 Terra"), m("qwen/qwen3.8-flash", "Qwen: Qwen3.8 Flash"), m("free-model", "")]);
    assert_eq!(
        rows,
        [
            ("GPT-6.1 Terra".to_string(), Some("OpenAI".to_string()), "openai/gpt-6.1-terra".to_string()),
            ("Qwen3.8 Flash".to_string(), Some("Qwen".to_string()), "qwen/qwen3.8-flash".to_string()),
            ("free-model".to_string(), Some(tr_by_id("ui.agent_chat_provider_other").to_string()), String::new()),
        ]
    );
    let rows = model_rows(&[m("openai/gpt-6.1-terra", "OpenAI: GPT-6.1 Terra"), m("openai/gpt-5.6-luna", "OpenAI: GPT-5.6 Luna")]);
    assert_eq!(rows[0], ("openai/gpt-6.1-terra".to_string(), None, "OpenAI: GPT-6.1 Terra".to_string()), "one vendor is one flat list");
}

/// Models from several providers fold under their providers inside the picker: the current model's
/// provider is open and the others folded; a header opens or folds its group; a typed search opens
/// every group with a match but one folded by hand; the provider asked for over the control channel
/// is open at the next opening.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_header_groups_models_by_provider_and_folds_them() {
    use solidcraft_ui_registry::handle_at;
    let mut h = narrow_chat();
    let script = Script::default();
    h.app.agent_chat.backend = Some(Box::new(script.clone()));
    h.app.agent_chat.state = Some(State::Ready);
    h.app.agent_chat.running_id = "claude".into();
    let m = |id: &str, name: &str| acp::ModelInfo { id: id.into(), name: name.into(), description: String::new() };
    script.report(Event::Models {
        current: "a".into(),
        available: vec![m("a", "Host · Alpha"), m("c", "Nous Portal · Gamma"), m("b", "Host · Beta"), m("d", "Nous Portal · Delta")],
    });
    h.frames(4);
    assert!(handle_at("agent_chat:provider").is_none(), "no provider drop-down of its own");
    h.step(&json!({"click": {"handle": "agent_chat:model"}})).unwrap();
    h.frames(3);
    assert!(handle_at("agent_chat:model:group:Host").is_some() && handle_at("agent_chat:model:group:Nous Portal").is_some());
    assert!(handle_at("agent_chat:model:a").is_some() && handle_at("agent_chat:model:b").is_some(), "the current model's provider is open");
    assert!(handle_at("agent_chat:model:c").is_none() && handle_at("agent_chat:model:d").is_none(), "the other provider is folded");
    h.step(&json!({"click": {"handle": "agent_chat:model:group:Nous Portal"}})).unwrap();
    h.frames(3);
    assert!(handle_at("agent_chat:model:c").is_some(), "a header opens its group");
    h.step(&json!({"click": {"handle": "agent_chat:model:group:Host"}})).unwrap();
    h.frames(3);
    assert!(handle_at("agent_chat:model:a").is_none(), "and folds it");
    h.step(&json!({"text": "ta"})).unwrap();
    h.frames(3);
    assert!(handle_at("agent_chat:model:b").is_none(), "a fold made by hand stays while searching, Beta or not");
    assert!(handle_at("agent_chat:model:d").is_some() && handle_at("agent_chat:model:c").is_none(), "Delta matches, Gamma does not");
    h.step(&json!({"click": {"handle": "agent_chat:model:d"}})).unwrap();
    h.frames(3);
    assert_eq!(script.calls(), ["set_model: d"]);
    assert_eq!(h.app.agent_chat.model, "d");
    assert!(handle_at("agent_chat:model:search").is_none(), "a choice closes it");

    control(&mut h.app, &h.ctx, &json!({"provider": "Host"})).unwrap();
    h.step(&json!({"click": {"handle": "agent_chat:model"}})).unwrap();
    h.frames(3);
    assert!(handle_at("agent_chat:model:a").is_some(), "the provider asked for is open");
    assert!(handle_at("agent_chat:model:d").is_some(), "and the current model's");
}

/// Choosing a model tells the agent, shows it as current and remembers it for this agent; a model
/// the agent did not offer is ignored.
#[test]
fn choosing_a_model_sets_it_and_remembers_it() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "claude".into();
    script.report(models_reply("fast"));
    poll(&mut app, &ctx);
    assert!(models_shown(&app));
    assert_eq!(app.agent_chat.model, "fast");
    set_model(&mut app, "smart");
    set_model(&mut app, "nonsense");
    assert_eq!(script.calls(), ["set_model: smart"]);
    assert_eq!(app.agent_chat.model, "smart");
    assert_eq!(app.preferences.agent_models.get("claude").map(String::as_str), Some("smart"));
    assert_eq!(status(&app)["model"], "smart");
    // The agent switching its own model is shown too.
    script.report(Event::Models { current: "fast".into(), available: vec![] });
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.model, "fast");
    assert_eq!(app.agent_chat.models.len(), 2, "the list stays");
}

/// A scripted endpoint: its agent is configured, and it is running with these models.
#[cfg(not(target_arch = "wasm32"))]
fn endpoint_with_script() -> (SolveApp, Script, egui::Context) {
    let (mut app, script, ctx) = app_with_script();
    let endpoint = "http://localhost:11434/v1";
    app.agent_chat.running_id = "api-1".into();
    app.agent_chat.running_endpoint = endpoint.into();
    app.preferences.agents.push(agents::AgentConfig {
        id: "api-1".into(),
        kind: agents::Kind::Api,
        base_url: endpoint.into(),
        model: "fast".into(),
        ..Default::default()
    });
    script.report(models_reply("fast"));
    poll(&mut app, &ctx);
    (app, script, ctx)
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn new_chat_resets_the_running_service_tier_after_the_endpoint_url_changes() {
    use agents::ServiceTier;

    let (mut app, script, ctx) = endpoint_with_script();
    app.preferences.agents[0].openai_responses = true;
    app.agent_chat.agent_id = Some("api-1".into());
    set_service_tier(&mut app, ServiceTier::Fast);
    assert_eq!(*script.service_tier.lock().unwrap(), ServiceTier::Fast);

    control(
        &mut app,
        &ctx,
        &json!({"add_agent": {"id": "api-1", "kind": "api", "base_url": "http://localhost:11435/v1", "model": "fast", "openai_responses": true}}),
    )
    .unwrap();
    set_service_tier(&mut app, ServiceTier::Ultrafast);
    set_service_tier(&mut app, ServiceTier::Default);
    assert!(app.agent_chat.api_service_tier.is_none());
    assert_eq!(*script.service_tier.lock().unwrap(), ServiceTier::Fast);

    new_chat(&mut app);
    assert_eq!(*script.service_tier.lock().unwrap(), ServiceTier::Default);
}

/// A typed model goes straight to an endpoint, joins the list for the next connection and becomes
/// the agent's default.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_typed_model_goes_to_an_endpoint_and_is_remembered() {
    let (mut app, script, _ctx) = endpoint_with_script();
    assert!(custom_models_accepted(&app));
    assert!(set_custom_model(&mut app, "  openai/gpt-x "));
    assert_eq!(script.calls(), ["set_model: openai/gpt-x"]);
    assert_eq!(app.agent_chat.models.first().map(|m| m.id.as_str()), Some("openai/gpt-x"));
    assert_eq!(app.agent_chat.models_cache.get("http://localhost:11434/v1").and_then(|l| l.first()).map(|m| m.id.as_str()), Some("openai/gpt-x"));
    assert_eq!(app.preferences.agents.iter().find(|a| a.id == "api-1").unwrap().model, "openai/gpt-x");
    assert_eq!(app.preferences.agent_models.get("api-1").map(String::as_str), Some("openai/gpt-x"));
    assert_eq!(status(&app)["model"], "openai/gpt-x");
    assert_eq!(status(&app)["customModels"], true);
    let listed = app.agent_chat.models.len();
    assert!(set_custom_model(&mut app, "smart"));
    assert_eq!(app.agent_chat.models.len(), listed, "a listed id goes the usual way");
    assert_eq!(app.agent_chat.model, "smart");
}

/// A typed model is only sent when it could be a model at all, and the list stays within its cap.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_typed_model_that_cannot_be_one_is_not_sent() {
    let (mut app, script, _ctx) = endpoint_with_script();
    for text in ["", "   ", "x".repeat(MODEL_ID_CAP + 1).as_str(), "bell\u{7}", "two\nlines"] {
        assert!(!set_custom_model(&mut app, text), "{text:?}");
    }
    assert!(script.calls().is_empty());
    assert!(set_custom_model(&mut app, &"x".repeat(MODEL_ID_CAP)));
    app.agent_chat.models =
        (0..MODEL_LIST_CAP).map(|i| acp::ModelInfo { id: format!("m{i}"), name: String::new(), description: String::new() }).collect();
    assert!(set_custom_model(&mut app, "one-more"));
    assert_eq!(app.agent_chat.models.len(), MODEL_LIST_CAP);
    assert_eq!(app.agent_chat.models.first().map(|m| m.id.as_str()), Some("one-more"));
}

/// An agent with a model option gets a typed model through it. Nothing changes until it answers,
/// and a refusal leaves the old model with the agent's reason in the chat.
#[test]
fn a_typed_model_is_sent_to_a_modern_agent_and_a_rejection_keeps_the_old_one() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "modern".into();
    script.report(Event::ConfigOptions(modern_options("fast")));
    poll(&mut app, &ctx);
    assert!(custom_models_accepted(&app));
    assert!(set_custom_model(&mut app, "claude-x"));
    assert_eq!(script.calls(), ["set_config_option: some.provider.model=claude-x"]);
    assert!(app.agent_chat.config_pending);
    assert_eq!(app.agent_chat.model, "fast");
    assert!(!set_custom_model(&mut app, "claude-y"), "one request at a time");

    script.report(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Err("no such model".into()) });
    poll(&mut app, &ctx);
    assert!(!app.agent_chat.config_pending);
    assert_eq!(app.agent_chat.model, "fast");
    assert!(
        app.agent_chat
            .items
            .iter()
            .any(|i| matches!(i, Item::Notice { text, error: true, .. } if text.contains("claude-x") && text.contains("no such model"))),
        "the notice names the model and the reason"
    );
    assert!(!app.preferences.agent_models.contains_key("modern"));
    assert_eq!(app.agent_chat.typed_model, None);

    // An agent that takes it says so in its snapshot, and that is what is remembered.
    assert!(set_custom_model(&mut app, "claude-x"));
    script.report(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Ok(modern_options("claude-x")) });
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.model, "claude-x");
    assert_eq!(app.preferences.agent_models.get("modern").map(String::as_str), Some("claude-x"));
}

/// A legacy agent shows a typed model at once; a refusal puts everything back and says why.
#[test]
fn a_typed_model_is_sent_to_a_legacy_agent_and_a_rejection_reverts_it() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "claude".into();
    app.preferences.agent_models.insert("claude".into(), "fast".into());
    script.report(models_reply("fast"));
    poll(&mut app, &ctx);
    assert!(set_custom_model(&mut app, "zzz"));
    assert_eq!(script.calls(), ["set_model: zzz"]);
    assert_eq!(app.agent_chat.model, "zzz");
    assert_eq!(app.preferences.agent_models.get("claude").map(String::as_str), Some("zzz"));

    script.report(Event::ModelRejected("no such model".into()));
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.model, "fast");
    assert_eq!(app.agent_chat.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["fast", "smart"]);
    assert_eq!(app.preferences.agent_models.get("claude").map(String::as_str), Some("fast"));
    assert!(
        app.agent_chat
            .items
            .iter()
            .any(|i| matches!(i, Item::Notice { text, error: true, .. } if text.contains("zzz") && text.contains("no such model"))),
        "the notice names the model and the reason"
    );

    // A listed model the agent refuses goes back too, and nothing was remembered before it here.
    app.preferences.agent_models.remove("claude");
    set_model(&mut app, "smart");
    script.report(Event::ModelRejected("x".repeat(MODELS_NOTE_CAP * 2)));
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.model, "fast");
    assert_eq!(app.agent_chat.models.len(), 2);
    assert!(!app.preferences.agent_models.contains_key("claude"));
    let Some(Item::Notice { text, .. }) = app.agent_chat.items.last() else { panic!("no notice") };
    assert_eq!(text.chars().count(), MODELS_NOTE_CAP);

    // The agent confirming its model ends the wait: a later refusal has nothing to put back.
    assert!(set_custom_model(&mut app, "zzz"));
    script.report(Event::Models { current: "zzz".into(), available: vec![] });
    script.report(Event::ModelRejected("late".into()));
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.model, "zzz");
}

/// An agent that lists no models and has no model option cannot be sent one; a stopped one neither.
#[test]
fn an_agent_without_models_takes_no_typed_model() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "other".into();
    script.report(Event::Ready { agent: "fake".into(), images: false });
    poll(&mut app, &ctx);
    assert!(!custom_models_accepted(&app));
    assert_eq!(status(&app)["customModels"], false);
    assert!(!set_custom_model(&mut app, "zzz"));
    assert!(script.calls().is_empty());
    script.report(Event::ConfigOptions(vec![]));
    poll(&mut app, &ctx);
    assert!(!custom_models_accepted(&app), "its options name no model");

    let (mut app, script, ctx) = app_with_script();
    script.report(models_reply("fast"));
    poll(&mut app, &ctx);
    assert!(custom_models_accepted(&app));
    app.agent_chat.backend = None;
    assert!(!custom_models_accepted(&app));
    assert!(!set_custom_model(&mut app, "zzz"));
}

/// The control channel's `model`: a listed one as before, an unlisted one when the agent takes
/// typed models, otherwise ignored as before.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_control_channel_sends_an_unlisted_model_where_it_can_go() {
    let (mut app, script, ctx) = endpoint_with_script();
    let reply = control(&mut app, &ctx, &json!({"model": "smart"})).unwrap();
    assert_eq!(reply["model"], "smart");
    let reply = control(&mut app, &ctx, &json!({"model": "unlisted"})).unwrap();
    assert_eq!(reply["model"], "unlisted");
    assert_eq!(reply["customModels"], true);
    assert_eq!(reply["modelsNote"], Value::Null);
    assert_eq!(script.calls(), ["set_model: smart", "set_model: unlisted"]);

    let (mut app, script, ctx) = app_with_script();
    let reply = control(&mut app, &ctx, &json!({"model": "unlisted"})).unwrap();
    assert_eq!(reply["model"], "");
    assert_eq!(reply["customModels"], false);
    assert!(script.calls().is_empty());
}

/// The header's picker on an agent that lists models: it searches, a row chooses, and what was typed
/// can be chosen too. The control and the popup stay in a narrow chat's window.
#[test]
fn the_header_model_picker_searches_and_takes_a_typed_model() {
    use solidcraft_ui_registry::{handle_at, rect_of};
    let mut h = narrow_chat();
    let script = Script::default();
    h.app.agent_chat.backend = Some(Box::new(script.clone()));
    h.app.agent_chat.state = Some(State::Ready);
    h.app.agent_chat.running_id = "claude".into();
    script.report(models_reply("fast"));
    h.frames(4);
    let panel = rect_of("agent_chat:panel").expect("the panel");
    let control = rect_of("agent_chat:model").expect("the picker");
    assert!(control.left() >= panel.left() && control.right() <= panel.right(), "{control:?} in {panel:?}");
    assert!(handle_at("agent_chat:model:search").is_none(), "closed");

    h.step(&json!({"click": {"handle": "agent_chat:model"}})).unwrap();
    h.frames(3);
    for name in ["search", "fast", "smart"] {
        assert!(handle_at(&format!("agent_chat:model:{name}")).is_some(), "{name}");
    }
    assert!(handle_at("agent_chat:model:custom").is_none(), "nothing typed");
    let search = rect_of("agent_chat:model:search").expect("the search box");
    assert!(search.left() >= 0.0 && search.right() <= 1600.0, "inside the harness's window: {search:?}");

    h.step(&json!({"text": "SMA"})).unwrap();
    h.frames(3);
    assert!(handle_at("agent_chat:model:fast").is_none() && handle_at("agent_chat:model:smart").is_some());
    assert!(handle_at("agent_chat:model:custom").is_some(), "the typed text is not a listed model");
    h.step(&json!({"click": {"handle": "agent_chat:model:smart"}})).unwrap();
    h.frames(3);
    assert_eq!(script.calls(), ["set_model: smart"]);
    assert_eq!(h.app.agent_chat.model, "smart");
    assert!(handle_at("agent_chat:model:search").is_none(), "a choice closes it");

    h.step(&json!({"click": {"handle": "agent_chat:model"}})).unwrap();
    h.frames(3);
    h.step(&json!({"text": "zzz"})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": "agent_chat:model:custom"}})).unwrap();
    h.frames(3);
    assert_eq!(script.calls(), ["set_model: smart", "set_model: zzz"]);
    assert_eq!(h.app.agent_chat.model, "zzz");
    disconnect(&mut h.app);
}

/// The picker on an agent with a model option goes by the same names. A row and a typed model both
/// go through the option, and other options stay plain dropdowns.
#[test]
fn the_header_model_option_searches_and_takes_a_typed_model() {
    use solidcraft_ui_registry::handle_at;
    let mut h = narrow_chat();
    let script = Script::default();
    h.app.agent_chat.backend = Some(Box::new(script.clone()));
    h.app.agent_chat.state = Some(State::Ready);
    script.report(Event::ConfigOptions(modern_options("fast")));
    h.frames(4);
    assert_eq!(handle_at("agent_chat:model"), handle_at("agent_chat:config:some.provider.model"));

    h.step(&json!({"click": {"handle": "agent_chat:model"}})).unwrap();
    h.frames(3);
    for name in ["search", "fast", "smart"] {
        assert!(handle_at(&format!("agent_chat:model:{name}")).is_some(), "{name}");
        assert_eq!(handle_at(&format!("agent_chat:model:{name}")), handle_at(&format!("agent_chat:config:some.provider.model:{name}")));
    }
    h.step(&json!({"click": {"handle": "agent_chat:model:smart"}})).unwrap();
    h.frames(3);
    assert_eq!(script.calls(), ["set_config_option: some.provider.model=smart"]);
    script.report(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Ok(modern_options("smart")) });
    h.frames(3);
    assert_eq!(h.app.agent_chat.model, "smart");

    h.step(&json!({"click": {"handle": "agent_chat:model"}})).unwrap();
    h.frames(3);
    h.step(&json!({"text": "zzz"})).unwrap();
    h.frames(3);
    assert!(handle_at("agent_chat:model:custom").is_some());
    h.step(&json!({"click": {"handle": "agent_chat:model:custom"}})).unwrap();
    h.frames(3);
    assert_eq!(script.calls().last().map(String::as_str), Some("set_config_option: some.provider.model=zzz"));
    assert_eq!(h.app.agent_chat.model, "smart", "not until the agent says so");
    assert!(h.app.agent_chat.config_pending);
    disconnect(&mut h.app);
}

/// Nothing typed can be chosen where it could not be sent, and the reason a listing failed shows
/// in the popup.
#[test]
fn the_header_model_picker_offers_no_typed_model_it_cannot_send_and_shows_why_listing_failed() {
    use solidcraft_ui_registry::handle_at;
    let mut h = narrow_chat();
    h.app.agent_chat.state = Some(State::Ready);
    h.app.agent_chat.models = vec![acp::ModelInfo { id: "fast".into(), name: "fast".into(), description: String::new() }];
    h.app.agent_chat.model = "fast".into();
    h.app.agent_chat.models_note = Some("Couldn't list models: offline".into());
    h.frames(4);
    assert!(!custom_models_accepted(&h.app));
    h.step(&json!({"click": {"handle": "agent_chat:model"}})).unwrap();
    h.frames(3);
    assert!(h.widget("Couldn't list models: offline").is_some());
    h.step(&json!({"text": "zzz"})).unwrap();
    h.frames(3);
    assert!(handle_at("agent_chat:model:search").is_some());
    assert!(handle_at("agent_chat:model:custom").is_none());
}

/// A running endpoint's card uses the chat's list and changes the chat's model.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_card_of_a_running_endpoint_changes_the_chats_model() {
    use solidcraft_ui_registry::handle_at;
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.ai_features = true;
    h.app.agent_chat.detection = Some(Default::default());
    let script = Script::default();
    h.app.agent_chat.backend = Some(Box::new(script.clone()));
    h.app.agent_chat.state = Some(State::Ready);
    h.app.agent_chat.running_id = "api-1".into();
    h.app.agent_chat.running_endpoint = "http://localhost:1/v1".into();
    h.app.preferences.agents.push(agents::AgentConfig {
        id: "api-1".into(),
        name: "Endpoint".into(),
        kind: agents::Kind::Api,
        base_url: "http://localhost:1/v1".into(),
        model: "fast".into(),
        ..Default::default()
    });
    script.report(models_reply("fast"));
    h.step(&json!({"call": "ui.prefs", "params": {"open": "AI"}})).unwrap();
    h.frames(4);
    // The permission cards put endpoint controls below the fixed page's viewport.
    for _ in 0..32 {
        let at = handle_at("prefs:ai_model:api-1").unwrap();
        let body = solidcraft_ui_registry::rect_of("prefs:page_body").unwrap();
        if body.contains(at) {
            break;
        }
        h.call("ui.scroll", json!({"x":body.center().x,"y":body.center().y,"delta":if at.y < body.top() {100} else {-100}}));
        h.frames(30);
    }
    assert!(solidcraft_ui_registry::rect_of("prefs:page_body").unwrap().contains(handle_at("prefs:ai_model:api-1").unwrap()));
    h.step(&json!({"click": {"handle": "prefs:ai_model:api-1"}})).unwrap();
    h.frames(3);
    assert!(handle_at("prefs:ai_model:api-1:smart").is_some());
    h.step(&json!({"click": {"handle": "prefs:ai_model:api-1:smart"}})).unwrap();
    h.frames(3);
    assert_eq!(script.calls(), ["set_model: smart"]);
    assert_eq!(h.app.agent_chat.model, "smart");
    h.step(&json!({"click": {"handle": "prefs:ai_model:api-1"}})).unwrap();
    h.frames(3);
    h.step(&json!({"text": "zzz"})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": "prefs:ai_model:api-1:custom"}})).unwrap();
    h.frames(3);
    assert_eq!(script.calls(), ["set_model: smart", "set_model: zzz"]);
    assert_eq!(h.app.preferences.agents.iter().find(|a| a.id == "api-1").map(|a| a.model.as_str()), Some("zzz"));
    disconnect(&mut h.app);
}

/// A listing that fails says why and leaves last time's list, with the configured model in it; the
/// next connection starts without the note.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_listing_that_fails_says_why_and_keeps_the_list_of_last_time() {
    let (mut app, script, ctx) = app_with_script();
    let endpoint = "http://localhost:11434/v1";
    app.agent_chat.running_endpoint = endpoint.into();
    script.report(Event::ModelsNote(None));
    script.report(models_reply("fast"));
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.models_note, None);
    let ids = |app: &SolveApp| app.agent_chat.models.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&app), ["fast", "smart"]);

    let only = |id: &str| acp::ModelInfo { id: id.into(), name: id.into(), description: String::new() };
    script.report(Event::ModelsNote(Some("x".repeat(MODELS_NOTE_CAP + 10))));
    script.report(Event::Models { current: "local".into(), available: vec![only("local")] });
    poll(&mut app, &ctx);
    let note = app.agent_chat.models_note.clone().unwrap();
    assert!(note.starts_with(&tr!("ui.agent_chat_models_failed", error = "x")), "{note}");
    assert_eq!(note.chars().count(), MODELS_NOTE_CAP);
    assert_eq!(ids(&app), ["local", "fast", "smart"]);
    assert_eq!(app.agent_chat.model, "local");
    assert_eq!(app.agent_chat.models_cache.get(endpoint).map(Vec::len), Some(2), "the failed listing is not remembered");

    script.report(Event::ModelsNote(Some("again".into())));
    script.report(Event::Models { current: "fast".into(), available: vec![only("fast")] });
    poll(&mut app, &ctx);
    assert_eq!(ids(&app), ["local", "fast", "smart"], "a model already listed is not listed twice");

    // A real listing on an endpoint that cannot be reached.
    let mut app = app_with_endpoints();
    app.agent_chat.models_note = Some("from before".into());
    app.agent_chat.agent_id = Some("api-1".into());
    connect(&mut app, &ctx);
    assert_eq!(app.agent_chat.models_note, None);
    let start = std::time::Instant::now();
    while app.agent_chat.models.is_empty() && start.elapsed() < std::time::Duration::from_secs(10) {
        poll(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(app.agent_chat.models_note.as_deref().is_some_and(|note| note.contains("offline")), "{:?}", app.agent_chat.models_note);
    assert_eq!(ids(&app), ["m"]);
    assert!(models_shown(&app));
    disconnect(&mut app);
}

/// The next session puts back the model chosen last time, when the agent offers it.
#[test]
fn the_remembered_model_is_set_on_the_next_session() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "claude".into();
    app.preferences.agent_models.insert("claude".into(), "smart".into());
    script.report(models_reply("fast"));
    script.report(Event::Ready { agent: "fake".into(), images: false });
    poll(&mut app, &ctx);
    assert_eq!(script.calls(), ["set_model: smart"]);
    assert_eq!(app.agent_chat.model, "smart");
    // Already on it, or no longer offered: nothing is sent.
    script.report(models_reply("smart"));
    script.report(Event::Ready { agent: "fake".into(), images: false });
    poll(&mut app, &ctx);
    app.preferences.agent_models.insert("claude".into(), "gone".into());
    script.report(models_reply("fast"));
    script.report(Event::Ready { agent: "fake".into(), images: false });
    poll(&mut app, &ctx);
    assert_eq!(script.calls().len(), 1);
}

fn provider_models() -> Vec<acp::ModelInfo> {
    let m = |id: &str, name: &str, description: &str| acp::ModelInfo { id: id.into(), name: name.into(), description: description.into() };
    vec![
        m("nous:anthropic/opus", "Nous Portal · anthropic/opus", "Provider: Nous Portal"),
        m("nous:deepseek/v4", "Nous Portal · deepseek/v4", "Provider: Nous Portal"),
        m("custom:host:deepseek-v4.1-flash", "deepseek-v4.1-flash", "Provider: Host • current"),
        m("custom:host:haiku", "haiku", "Provider: Host"),
        m("plain", "plain", ""),
    ]
}

/// Models from several providers: the header picks a provider, then one of its models, listed
/// without the provider in front. Picking a provider alone leaves the agent's model as it is.
#[test]
fn models_from_several_providers_are_picked_by_provider_first() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "hermes".into();
    script.report(Event::Models { current: "custom:host:deepseek-v4.1-flash".into(), available: provider_models() });
    poll(&mut app, &ctx);
    let providers = model_providers(&app);
    assert_eq!(providers, [("Nous Portal".to_string(), 2), ("Host".to_string(), 2), ("Other".to_string(), 1)]);
    assert_eq!(shown_provider(&app).as_deref(), Some("Host"), "the current model's provider");
    let names = |app: &SolveApp| listed_models(app).into_iter().map(|(_, n)| n).collect::<Vec<_>>();
    assert_eq!(names(&app), ["deepseek-v4.1-flash", "haiku"]);
    set_model_provider(&mut app, "Nous Portal");
    set_model_provider(&mut app, "nonsense");
    assert_eq!(names(&app), ["anthropic/opus", "deepseek/v4"]);
    assert!(script.calls().is_empty(), "picking a provider sends nothing");
    assert_eq!(app.agent_chat.model, "custom:host:deepseek-v4.1-flash");
    let s = status(&app);
    assert_eq!(s["provider"], "Nous Portal");
    assert_eq!(s["providers"][0], json!({"name": "Nous Portal", "count": 2}));
    set_model(&mut app, "nous:deepseek/v4");
    assert_eq!(script.calls(), ["set_model: nous:deepseek/v4"]);
    assert_eq!(shown_provider(&app).as_deref(), Some("Nous Portal"));
    // The agent switching to another provider's model shows that provider.
    set_model_provider(&mut app, "Host");
    script.report(Event::Models { current: "plain".into(), available: vec![] });
    poll(&mut app, &ctx);
    assert_eq!(shown_provider(&app).as_deref(), Some("Other"));
    assert_eq!(names(&app), ["plain"]);
}

/// Models from one provider, or with none named: one list, every model as the agent names it.
#[test]
fn models_from_one_provider_keep_one_list() {
    let (mut app, script, ctx) = app_with_script();
    script.report(models_reply("fast"));
    poll(&mut app, &ctx);
    assert!(model_providers(&app).is_empty());
    assert_eq!(shown_provider(&app), None);
    assert_eq!(listed_models(&app).into_iter().map(|(_, n)| n).collect::<Vec<_>>(), ["FAST", "SMART"]);
    assert_eq!(status(&app)["provider"], Value::Null);
    let one = |name: &str| acp::ModelInfo { id: name.into(), name: format!("Only · {name}"), description: String::new() };
    script.report(Event::Models { current: "a".into(), available: vec![one("a"), one("b")] });
    poll(&mut app, &ctx);
    assert!(model_providers(&app).is_empty(), "a single provider needs no provider picker");
    assert_eq!(listed_models(&app)[0].1, "Only · a");
}

/// A provider name from the agent is bounded, and `·` or `Provider:` without a name is no provider.
#[test]
fn hostile_provider_names_are_bounded() {
    let m = |name: String, description: &str| acp::ModelInfo { id: "x".into(), name, description: description.into() };
    let long = "p".repeat(10_000);
    let (provider, name) = model_provider(&m(format!("{long} · model"), "")).unwrap();
    assert_eq!((provider.chars().count(), name.as_str()), (128, "model"));
    assert_eq!(model_provider(&m(" · model".into(), "")), None);
    assert_eq!(model_provider(&m("model".into(), "Provider:  ")), None);
    assert_eq!(model_provider(&m("model".into(), "Provider: A\nsecond line • current")).map(|p| p.0), Some("A".into()));
}

fn modern_options(model: &str) -> Vec<acp::ConfigOption> {
    vec![
        acp::ConfigOption {
            id: "some.provider.model".into(),
            name: "Model".into(),
            description: String::new(),
            category: "model".into(),
            current_value: model.into(),
            options: ["fast", "smart"]
                .into_iter()
                .map(|v| acp::ConfigChoice { value: v.into(), name: v.into(), description: String::new(), group: None })
                .collect(),
        },
        acp::ConfigOption {
            id: "custom-mode-key".into(),
            name: "Mode".into(),
            description: String::new(),
            category: "mode".into(),
            current_value: "ask".into(),
            options: ["ask", "plan"]
                .into_iter()
                .map(|v| acp::ConfigChoice { value: v.into(), name: v.into(), description: String::new(), group: None })
                .collect(),
        },
    ]
}

#[test]
fn modern_snapshots_replace_provider_choices_and_ignore_legacy_updates() {
    let (mut app, script, ctx) = app_with_script();
    script.report(Event::Models { current: "plain".into(), available: provider_models() });
    poll(&mut app, &ctx);
    set_model_provider(&mut app, "Host");
    script.report(Event::ConfigOptions(modern_options("smart")));
    script.report(Event::Models { current: "plain".into(), available: provider_models() });
    script.report(Event::Modes { current: "old-mode".into(), available: vec![("old-mode".into(), "Old mode".into())] });
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.model, "smart");
    assert_eq!(app.agent_chat.mode, "ask");
    assert!(app.agent_chat.model_provider.is_none());
    assert!(model_providers(&app).is_empty());
    assert_eq!(listed_models(&app).into_iter().map(|(m, _)| m.id).collect::<Vec<_>>(), ["fast", "smart"]);
    script.report(Event::ConfigOptions(vec![]));
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.config_options, Some(vec![]));
    assert!(app.agent_chat.models.is_empty() && app.agent_chat.modes.is_empty());
    set_model(&mut app, "plain");
    set_mode(&mut app, "old-mode");
    assert!(script.calls().is_empty(), "an empty modern snapshot never falls back to stale legacy choices");
}

#[test]
fn modern_acknowledgements_stay_with_their_document_and_resume_in_background() {
    let (mut app, first, ctx) = app_with_script();
    app.agent_chat.running_id = "first-modern".into();
    app.agent_chat.on_event(Event::ConfigOptions(modern_options("fast")));
    app.preferences.agent_models.insert("first-modern".into(), "smart".into());
    new_chat(&mut app);
    send(&mut app, &ctx, "first request".into());
    first.report(Event::ConfigOptions(modern_options("fast")));
    first.report(Event::Ready { agent: "first-modern".into(), images: false });
    poll(&mut app, &ctx);
    assert!(app.agent_chat.config_pending && app.agent_chat.queued.is_some());

    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert!(app.agent_chat.config_options.is_none() && !app.agent_chat.config_pending);
    let second = Script::default();
    app.agent_chat.backend = Some(Box::new(second.clone()));
    app.agent_chat.state = Some(State::Ready);
    app.agent_chat.running_id = "second-modern".into();
    app.agent_chat.on_event(Event::ConfigOptions(modern_options("fast")));
    set_model(&mut app, "smart");
    first.report(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Ok(modern_options("smart")) });
    poll(&mut app, &ctx);
    assert!(app.agent_chat.config_pending, "the hidden tab's acknowledgement cannot unlock this one");
    assert_eq!(app.agent_chat.model, "fast");
    assert!(!app.preferences.agent_models.contains_key("second-modern"));
    assert_eq!(app.preferences.agent_models.get("first-modern").map(String::as_str), Some("smart"));
    assert_eq!(first.prompts().len(), 1, "background tab sends its own queued prompt once acknowledged");
    assert!(second.prompts().is_empty());

    second.report(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Ok(modern_options("smart")) });
    poll(&mut app, &ctx);
    assert_eq!(app.preferences.agent_models.get("second-modern").map(String::as_str), Some("smart"));

    crate::documents::switch(&mut app, 0);
    assert!(!app.agent_chat.config_pending);
    assert_eq!(app.agent_chat.model, "smart");
    assert_eq!(app.agent_chat.state(), State::Busy);
    assert!(app.agent_chat.queued.is_none() && !app.agent_chat.stopped);
    assert_eq!(first.prompts().len(), 1);
    assert!(second.prompts().is_empty());
}

#[test]
fn closing_a_pending_modern_chat_preserves_the_surviving_api_endpoint_and_saved_models() {
    for close_active in [false, true] {
        let (mut app, modern, ctx) = app_with_script();
        app.agent_chat.running_id = "modern".into();
        app.agent_chat.on_event(Event::ConfigOptions(modern_options("fast")));
        app.preferences.agent_models.insert("modern".into(), "fast".into());
        set_model(&mut app, "smart");
        assert!(app.agent_chat.config_pending);

        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        let endpoint = "http://127.0.0.1:12345/v1";
        let api = Script::default();
        app.agent_chat.backend = Some(Box::new(api.clone()));
        app.agent_chat.state = Some(State::Ready);
        app.agent_chat.running_id = "endpoint-agent".into();
        app.agent_chat.running_endpoint = endpoint.into();
        app.preferences.agents.push(agents::AgentConfig {
            id: "endpoint-agent".into(),
            kind: agents::Kind::Api,
            base_url: endpoint.into(),
            model: "fast".into(),
            ..Default::default()
        });
        api.report(models_reply("fast"));
        poll(&mut app, &ctx);
        set_model(&mut app, "smart");
        let cached = app.agent_chat.models_cache.get(endpoint).cloned().unwrap();
        modern.report(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Ok(modern_options("smart")) });
        modern.report(Event::ConfigOptions(vec![]));
        if close_active {
            crate::documents::switch(&mut app, 0);
            assert!(app.agent_chat.config_pending);
        }
        crate::documents::close(&mut app, 0, true);
        poll(&mut app, &ctx);
        assert_eq!(app.agent_chat.running_id, "endpoint-agent");
        assert_eq!(app.agent_chat.running_endpoint, endpoint);
        assert!(app.agent_chat.config_options.is_none() && !app.agent_chat.config_pending);
        assert_eq!(app.agent_chat.model, "smart");
        assert_eq!(app.agent_chat.models_cache.get(endpoint), Some(&cached));
        assert_eq!(app.preferences.agent_models.get("modern").map(String::as_str), Some("fast"));
        assert_eq!(app.preferences.agent_models.get("endpoint-agent").map(String::as_str), Some("smart"));
        assert_eq!(app.preferences.agents.iter().find(|a| a.id == "endpoint-agent").unwrap().model, "smart");
        assert_eq!(api.calls(), ["set_model: smart"], "the closed chat's events cannot reach the surviving backend");

        // Reusing the same agent in a fresh design must restore only the last confirmed model.
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        assert!(app.agent_chat.config_options.is_none() && !app.agent_chat.config_pending);
        let fresh = Script::default();
        app.agent_chat.backend = Some(Box::new(fresh.clone()));
        app.agent_chat.state = Some(State::Starting);
        app.agent_chat.running_id = "modern".into();
        fresh.report(Event::ConfigOptions(modern_options("fast")));
        fresh.report(Event::Ready { agent: "modern".into(), images: false });
        poll(&mut app, &ctx);
        assert_eq!(app.agent_chat.model, "fast");
        assert!(!app.agent_chat.config_pending);
        assert!(fresh.calls().is_empty(), "an unacknowledged choice from the closed chat is not restored");
        assert_eq!(app.agent_chat.models_cache.get(endpoint), Some(&cached));
    }
}

#[test]
fn document_disconnect_paths_clear_modern_configuration_and_pending_requests() {
    let assert_cleared = |app: &SolveApp| {
        assert!(app.agent_chat.backend.is_none());
        assert!(app.agent_chat.config_options.is_none() && !app.agent_chat.config_pending);
        assert!(app.agent_chat.models.is_empty() && app.agent_chat.modes.is_empty());
        assert!(app.agent_chat.model.is_empty() && app.agent_chat.mode.is_empty());
        assert!(app.agent_chat.model_provider.is_none());
        assert_eq!(app.agent_chat.state(), State::Off);
    };
    let (mut app, _, _) = app_with_script();
    app.agent_chat.on_event(Event::ConfigOptions(modern_options("fast")));
    set_model(&mut app, "smart");
    disconnect(&mut app);
    assert_cleared(&app);

    for quitting in [false, true] {
        let (mut app, first, ctx) = app_with_script();
        app.agent_chat.on_event(Event::ConfigOptions(modern_options("fast")));
        set_model(&mut app, "smart");
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        app.agent_chat.backend = Some(Box::new(Script::default()));
        app.agent_chat.state = Some(State::Ready);
        app.agent_chat.on_event(Event::ConfigOptions(modern_options("fast")));
        set_model(&mut app, "smart");
        first.report(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Ok(modern_options("smart")) });
        if quitting {
            shutdown(&mut app);
        } else {
            app.preferences.ai_features = false;
            poll(&mut app, &ctx);
        }
        assert_cleared(&app);
        crate::documents::switch(&mut app, 0);
        assert_cleared(&app);
        assert!(app.preferences.agent_models.is_empty(), "an unpolled acknowledgement is discarded with its backend");
    }
}

#[cfg(unix)]
#[test]
fn modern_config_requests_roundtrip_success_rejection_malformed_and_retry() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-chat-config-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("requests.jsonl");
    let script = r#"
log="$1"; n=0
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"agentInfo":{"name":"fake"}}}\n' "$id" ;;
    *'"method":"session/new"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"s1","configOptions":[{"id":"vendor.model-key","name":"Model","category":"model","type":"select","currentValue":"fast","options":[{"value":"fast","name":"Fast"},{"value":"smart","name":"Smart"}]}]}}\n' "$id" ;;
    *'"method":"session/set_config_option"'*)
      n=$((n+1))
      case "$n" in
        1|4) v=smart; [ "$n" = 4 ] && v=fast; printf '{"jsonrpc":"2.0","id":%s,"result":{"configOptions":[{"id":"vendor.model-key","name":"Model","category":"model","type":"select","currentValue":"%s","options":[{"value":"fast","name":"Fast"},{"value":"smart","name":"Smart"}]}]}}\n' "$id" "$v" ;;
        2) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32001,"message":"rejected"}}\n' "$id" ;;
        3) printf '{"jsonrpc":"2.0","id":%s,"result":{"configOptions":[{"type":"select"}]}}\n' "$id" ;;
      esac ;;
  esac
done
"#;
    let argv = vec!["sh".into(), "-c".into(), script.into(), "fake".into(), log.to_string_lossy().into_owned()];
    let (wake_tx, wake_rx) = channel();
    let start = backend::StartContext {
        cwd: dir.clone(),
        bridge: None,
        tools: None,
        wake: Box::new(move || {
            let _ = wake_tx.send(());
        }),
    };
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.backend = Some(Box::new(acp_client::AcpBackend::start(&argv, start).unwrap()));
    app.agent_chat.running_id = "modern".into();
    app.agent_chat.state = Some(State::Starting);
    let ctx = crate::fonts::test_context();
    let until = |app: &mut SolveApp, done: &dyn Fn(&SolveApp) -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            poll(app, &ctx);
            if done(app) {
                return;
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!left.is_zero(), "timed out; status={}", status(app));
            wake_rx.recv_timeout(left).expect("backend wake");
        }
    };
    until(&mut app, &|a| a.agent_chat.state() == State::Ready);
    assert_eq!(app.agent_chat.model, "fast");
    for (value, expected, saved) in [("smart", "smart", "smart"), ("fast", "smart", "smart"), ("smart", "smart", "smart"), ("fast", "fast", "fast")] {
        set_model(&mut app, value);
        assert!(app.agent_chat.config_pending);
        until(&mut app, &|a| !a.agent_chat.config_pending);
        assert_eq!(app.agent_chat.model, expected);
        assert_eq!(app.preferences.agent_models.get("modern").map(String::as_str), Some(saved));
    }
    disconnect(&mut app);
    let requests: Vec<Value> = std::fs::read_to_string(&log).unwrap().lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let configs: Vec<_> = requests.iter().filter(|v| v["method"] == "session/set_config_option").collect();
    assert_eq!(configs.len(), 4);
    assert_eq!(
        configs.iter().map(|v| v["params"].clone()).collect::<Vec<_>>(),
        ["smart", "fast", "smart", "fast"].map(|value| json!({"sessionId":"s1","configId":"vendor.model-key","value":value}))
    );
    assert!(!requests.iter().any(|v| v["method"] == "session/set_model"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn modern_controls_route_by_category_and_wait_for_acknowledgement() {
    let (mut app, script, _) = app_with_script();
    app.agent_chat.running_id = "modern".into();
    app.agent_chat.on_event(Event::ConfigOptions(modern_options("fast")));
    set_model(&mut app, "smart");
    assert!(app.agent_chat.config_pending);
    assert_eq!(app.agent_chat.model, "fast");
    assert!(!app.preferences.agent_models.contains_key("modern"));
    assert_eq!(script.calls(), ["set_config_option: some.provider.model=smart"]);
    app.agent_chat.on_event(Event::ConfigOptions(modern_options("fast")));
    assert!(app.agent_chat.config_pending, "a notification does not acknowledge the request");
    app.agent_chat.on_event(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Ok(modern_options("smart")) });
    assert!(!app.agent_chat.config_pending);
    assert_eq!(app.agent_chat.model, "smart");
    app.preferences.agent_models.insert("modern".into(), app.agent_chat.model.clone());
    set_mode(&mut app, "ask");
    assert_eq!(script.calls().last().map(String::as_str), Some("set_config_option: custom-mode-key=ask"));
}

#[test]
fn modern_rejection_and_malformed_success_unlock_without_changing_confirmed_value() {
    let (mut app, script, _) = app_with_script();
    app.agent_chat.on_event(Event::ConfigOptions(modern_options("fast")));
    set_model(&mut app, "smart");
    app.agent_chat.on_event(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Err("rejected".into()) });
    assert!(!app.agent_chat.config_pending);
    assert_eq!(app.agent_chat.model, "fast");
    set_model(&mut app, "smart");
    app.agent_chat.on_event(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Err("malformed snapshot".into()) });
    assert!(!app.agent_chat.config_pending);
    assert_eq!(app.agent_chat.model, "fast");
    assert_eq!(script.calls().len(), 2);
}

#[test]
fn modern_saved_model_restore_waits_for_ack_and_manual_confirmation_persists() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "modern".into();
    app.preferences.agent_models.insert("modern".into(), "smart".into());
    script.report(Event::ConfigOptions(modern_options("fast")));
    script.report(Event::Ready { agent: "modern".into(), images: false });
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.model, "fast");
    assert_eq!(app.preferences.agent_models.get("modern").map(String::as_str), Some("smart"));
    assert_eq!(script.calls(), ["set_config_option: some.provider.model=smart"]);
    script.report(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Ok(modern_options("smart")) });
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.model, "smart");
    assert_eq!(app.preferences.agent_models.get("modern").map(String::as_str), Some("smart"));
}

#[test]
fn modern_model_restore_then_mode_restore_are_acknowledged_before_queued_prompt() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "modern".into();
    app.preferences.agent_models.insert("modern".into(), "smart".into());
    app.agent_chat.restore_mode = Some("plan".into());
    app.agent_chat.queued = Some(("describe the model".into(), false, None, Vec::new(), "describe the model".into()));
    script.report(Event::ConfigOptions(modern_options("fast")));
    script.report(Event::Ready { agent: "modern".into(), images: false });
    poll(&mut app, &ctx);
    assert_eq!(script.calls(), ["set_config_option: some.provider.model=smart"]);
    assert_eq!(app.agent_chat.model, "fast");
    assert_eq!(app.preferences.agent_models.get("modern").map(String::as_str), Some("smart"));
    script.report(Event::ConfigOptionFinished { id: "some.provider.model".into(), result: Ok(modern_options("smart")) });
    poll(&mut app, &ctx);
    assert_eq!(script.calls().get(1).map(String::as_str), Some("set_config_option: custom-mode-key=plan"));
    assert!(app.agent_chat.queued.is_some(), "prompt waits for mode confirmation");
    let mut confirmed = modern_options("smart");
    confirmed[1].current_value = "plan".into();
    script.report(Event::ConfigOptionFinished { id: "custom-mode-key".into(), result: Ok(confirmed) });
    poll(&mut app, &ctx);
    assert!(script.calls().iter().any(|s| s == "prompt: describe the model"));
    assert_eq!(app.preferences.agent_models.get("modern").map(String::as_str), Some("smart"));
}

#[test]
fn invalidated_modern_sessions_do_not_expose_stale_legacy_choices() {
    for event in [Event::AuthRequired { methods: vec![] }, Event::Exited { tail: vec![] }] {
        let (mut app, _, _) = app_with_script();
        app.agent_chat.on_event(Event::ConfigOptions(modern_options("smart")));
        app.agent_chat.config_pending = true;
        app.agent_chat.on_event(event);
        assert!(app.agent_chat.config_options.is_none() && !app.agent_chat.config_pending);
        assert!(app.agent_chat.models.is_empty() && app.agent_chat.modes.is_empty());
        assert!(app.agent_chat.model.is_empty() && app.agent_chat.mode.is_empty());
    }
    let (mut app, _, _) = app_with_script();
    app.agent_chat.on_event(Event::ConfigOptions(modern_options("smart")));
    new_chat(&mut app);
    assert_eq!(app.agent_chat.restore_mode.as_deref(), Some("ask"));
    assert!(app.agent_chat.config_options.is_none() && app.agent_chat.models.is_empty());
}

/// An agent that reports no models gets no picker; another agent's choice is not applied to it.
#[test]
fn an_agent_without_models_shows_no_picker() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "other".into();
    app.preferences.agent_models.insert("claude".into(), "smart".into());
    script.report(Event::Ready { agent: "fake".into(), images: false });
    poll(&mut app, &ctx);
    assert!(!models_shown(&app));
    assert!(script.calls().is_empty());
    assert_eq!(status(&app)["models"], json!([]));
}

/// With a real ACP agent the choice goes out as `session/set_model` with the session and model.
#[cfg(unix)]
#[test]
fn set_model_goes_to_an_acp_agent() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-model-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("received.log");
    let script = r#"
log="$1"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"agentInfo":{"name":"fake","version":"1"}}}\n' "$id" ;;
    *'"method":"session/new"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"s1","models":{"currentModelId":"fast","availableModels":[{"modelId":"fast","name":"Fast"},{"modelId":"smart","name":"Smart"}]}}}\n' "$id" ;;
    *'"method":"session/set_model"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
  esac
done
"#;
    let argv = vec!["sh".to_string(), "-c".to_string(), script.to_string(), "fake-agent".to_string(), log.to_string_lossy().into_owned()];
    let start = backend::StartContext { cwd: dir.clone(), bridge: None, tools: None, wake: Box::new(|| {}) };
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.backend = Some(Box::new(acp_client::AcpBackend::start(&argv, start).unwrap()));
    app.agent_chat.state = Some(State::Starting);
    app.agent_chat.running_id = "fake".into();
    app.preferences.agent_models.insert("fake".into(), "smart".into());
    let ctx = crate::fonts::test_context();
    let t = std::time::Instant::now();
    loop {
        poll(&mut app, &ctx);
        let logged = std::fs::read_to_string(&log).unwrap_or_default();
        if logged.contains("session/set_model") {
            break;
        }
        assert!(t.elapsed() < std::time::Duration::from_secs(20), "no set_model: {logged}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(models_shown(&app) && app.agent_chat.model == "smart", "the remembered model was put back");
    let logged = std::fs::read_to_string(&log).unwrap();
    let set: Value = logged.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| v["method"] == "session/set_model").unwrap();
    assert_eq!(set["params"], json!({"sessionId": "s1", "modelId": "smart"}));
    // A choice made in the picker goes out too.
    set_model(&mut app, "fast");
    let t = std::time::Instant::now();
    while std::fs::read_to_string(&log).unwrap_or_default().matches("session/set_model").count() < 2 {
        assert!(t.elapsed() < std::time::Duration::from_secs(20));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    disconnect(&mut app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent that lists `models` but does not serve the unstable `session/set_model` answers
/// "method not found": the choice stays and no error shows (#9970). Other errors still show, as
/// the refusal of the model they were about.
#[cfg(unix)]
#[test]
fn set_model_method_not_found_shows_no_error() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-model-unserved-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("received.log");
    let script = r#"
log="$1"; n=0
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"agentInfo":{"name":"fake","version":"1"}}}\n' "$id" ;;
    *'"method":"session/new"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"s1","models":{"currentModelId":"fast","availableModels":[{"modelId":"fast","name":"Fast"},{"modelId":"smart","name":"Smart"}]}}}\n' "$id" ;;
    *'"method":"session/set_model"'*)
      n=$((n+1))
      if [ "$n" = 1 ]; then printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"\\"Method not found\\": session/set_model"}}\n' "$id"
      else printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32001,"message":"model unavailable"}}\n' "$id"; fi ;;
  esac
done
"#;
    let argv = vec!["sh".to_string(), "-c".to_string(), script.to_string(), "fake-agent".to_string(), log.to_string_lossy().into_owned()];
    let start = backend::StartContext { cwd: dir.clone(), bridge: None, tools: None, wake: Box::new(|| {}) };
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.backend = Some(Box::new(acp_client::AcpBackend::start(&argv, start).unwrap()));
    app.agent_chat.state = Some(State::Starting);
    app.agent_chat.running_id = "fake".into();
    let ctx = crate::fonts::test_context();
    let errors = |app: &SolveApp| -> Vec<String> {
        app.agent_chat.items.iter().filter_map(|i| if let Item::Notice { text, error: true, .. } = i { Some(text.clone()) } else { None }).collect()
    };
    let t = std::time::Instant::now();
    while !(app.agent_chat.state() == State::Ready && models_shown(&app)) {
        poll(&mut app, &ctx);
        assert!(t.elapsed() < std::time::Duration::from_secs(20), "agent not ready: {}", status(&app));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    set_model(&mut app, "smart");
    set_model(&mut app, "fast");
    // Replies come in order: once the second one's error shows, the first reply was handled too.
    let t = std::time::Instant::now();
    let refused = tr!("ui.agent_chat_model_rejected", model = "fast", error = "model unavailable");
    while !errors(&app).contains(&refused) {
        poll(&mut app, &ctx);
        assert!(t.elapsed() < std::time::Duration::from_secs(20), "no error for the second choice: {:?}", errors(&app));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(errors(&app), [refused], "method not found is no error to show");
    assert!(app.agent_chat.state().running(), "the chat goes on");
    assert_eq!(std::fs::read_to_string(&log).unwrap().matches("session/set_model").count(), 2);
    disconnect(&mut app);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Files attached to a message ----

/// A folder of files to attach: a picture and a text file.
fn attachable(tag: &str) -> std::path::PathBuf {
    let d = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-chat-files-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    image::RgbaImage::from_pixel(40, 30, image::Rgba([250, 250, 250, 255])).save(d.join("target.png")).unwrap();
    std::fs::write(d.join("brief.md"), "wall 2 mm, Pi 5 inside\n").unwrap();
    d
}

fn at(d: &std::path::Path, f: &str) -> String {
    d.join(f).to_string_lossy().to_string()
}

/// Wait for the files read off the window thread to join the message.
fn settle_files(app: &mut SolveApp, ctx: &egui::Context) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !app.agent_chat.loading.is_empty() && std::time::Instant::now() < deadline {
        take_loaded(app, ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    take_loaded(app, ctx);
}

/// The same with the whole app running frames.
fn settle_chat(h: &mut crate::scenario::Harness) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !h.app.agent_chat.loading.is_empty() && std::time::Instant::now() < deadline {
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.frames(2);
}

fn text_of(parts: &[PromptPart]) -> String {
    parts.iter().filter_map(|p| if let PromptPart::Text(t) = p { Some(t.clone()) } else { None }).collect()
}

fn pictures_in(parts: &[PromptPart]) -> usize {
    parts.iter().filter(|p| matches!(p, PromptPart::Image { .. })).count()
}

/// Files attached to a message go with it: the pictures as images, the text files in its text,
/// and every file by name; the message lists them in the conversation.
#[test]
fn a_message_carries_its_files() {
    let d = attachable("carry");
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.images = true;
    control(&mut app, &ctx, &json!({"attach": at(&d, "target.png")})).unwrap();
    control(&mut app, &ctx, &json!({"attach": at(&d, "brief.md")})).unwrap();
    settle_files(&mut app, &ctx);
    assert_eq!(status(&app)["attachments"], json!(["target.png", "brief.md"]));
    assert!(control(&mut app, &ctx, &json!({"attach": at(&d, "missing.png")})).is_err());
    send(&mut app, &ctx, "make the case like this".into());
    let sent = script.prompts();
    assert_eq!(sent.len(), 1);
    let text = text_of(&sent[0]);
    assert!(text.starts_with("make the case like this"), "{text}");
    assert!(text.contains("Attached pictures: target.png.") && text.contains("wall 2 mm, Pi 5 inside"), "{text}");
    assert_eq!(sent[0].iter().filter(|p| matches!(p, PromptPart::Image { mime, .. } if mime == "image/png")).count(), 1);
    assert!(app.agent_chat.attachments.is_empty(), "the files went with the message");
    // The picture shows as a thumbnail with the viewer (its name is the note); the text file by name.
    assert_eq!(status(&app)["items"][0]["files"], json!(["brief.md"]));
    assert_eq!(status(&app)["items"][0]["pictures"], 1);
    assert!(matches!(&app.agent_chat.items[0], Item::User { pictures, .. } if pictures.first().is_some_and(|p| p.note == "target.png" && !p.view)));
    let _ = std::fs::remove_dir_all(&d);
}

/// Review of #1744: a picture was decoded on the window thread, so a large one froze the window.
/// It is read off it now: the message waits for it (Send waits too), the files keep the order they
/// were attached in, and a refused picture says why later, in the app's language.
#[test]
fn pictures_are_read_off_the_window_thread() {
    let d = attachable("worker");
    std::fs::write(d.join("fake.png"), b"not a picture at all").unwrap();
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.images = true;
    control(&mut app, &ctx, &json!({"attach": at(&d, "target.png")})).unwrap();
    control(&mut app, &ctx, &json!({"attach": at(&d, "brief.md")})).unwrap();
    assert_eq!(status(&app)["loading"], json!(["target.png"]), "the picture is still being read");
    send(&mut app, &ctx, "like this".into());
    assert!(script.prompts().is_empty(), "Send waits for the files");
    assert_eq!(app.agent_chat.input, "like this", "and keeps the words");
    settle_files(&mut app, &ctx);
    assert_eq!(status(&app)["attachments"], json!(["target.png", "brief.md"]), "in the order they were attached");
    let words = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, words);
    assert_eq!(script.prompts().len(), 1);
    {
        let _ja = solidcraft_ui_text::scope("ja");
        control(&mut app, &ctx, &json!({"attach": at(&d, "fake.png")})).unwrap();
    }
    settle_files(&mut app, &ctx);
    assert!(
        matches!(app.agent_chat.items.last(), Some(Item::Notice { text, error: true, .. }) if text == "fake.png: 読み込めない画像です"),
        "a refused picture says why, in the language it was attached in"
    );
    assert!(app.agent_chat.attachments.is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

/// Review of #1744: the prompt cap applied to the typed text only, so eight 256 KB text files
/// took a message to about 2 MB. The whole message stays within it now, every file still named.
#[test]
fn a_message_with_large_text_files_stays_within_the_prompt_cap() {
    let d = attachable("cap");
    let (mut app, script, ctx) = app_with_script();
    for i in 0..attach::MAX_FILES {
        let path = d.join(format!("notes{i}.txt"));
        std::fs::write(&path, "y".repeat(250 * 1024)).unwrap();
        control(&mut app, &ctx, &json!({"attach": path.to_string_lossy()})).unwrap();
    }
    send(&mut app, &ctx, "read these".into());
    let text = text_of(&script.prompts()[0]);
    assert!(text.chars().count() <= MAX_PROMPT, "{} characters", text.chars().count());
    assert!((0..attach::MAX_FILES).all(|i| text.contains(&format!("`notes{i}.txt`"))), "every file is named");
    let _ = std::fs::remove_dir_all(&d);
}

/// A message sent before the agent is ready keeps its files until it goes; an agent that takes
/// no pictures gets none, and the message says which were left out. Files alone make a message,
/// and its undo step is named after the first file.
#[test]
fn files_wait_with_their_message_and_pictures_skip_an_agent_that_takes_none() {
    let d = attachable("wait");
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.state = Some(State::Starting);
    attach_path(&mut app, &at(&d, "target.png")).unwrap();
    settle_files(&mut app, &ctx);
    send(&mut app, &ctx, "  ".into());
    assert!(script.prompts().is_empty(), "not sent before the agent is ready");
    assert_eq!(status(&app)["items"][0]["user"], "", "no words, just the file");
    script.report(Event::Ready { agent: "Test".into(), images: false });
    poll(&mut app, &ctx);
    let sent = script.prompts();
    assert_eq!(sent.len(), 1, "sent once the agent is ready");
    assert_eq!(pictures_in(&sent[0]), 0, "no pictures to an agent that takes none");
    assert!(text_of(&sent[0]).contains("not sent"), "{}", text_of(&sent[0]));
    assert_eq!(app.agent_chat.turn.as_ref().map(|t| t.label.as_str()), Some("target.png"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn at_most_eight_files_on_a_message() {
    let d = attachable("eight");
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    for _ in 0..attach::MAX_FILES {
        attach_path(&mut app, &at(&d, "brief.md")).unwrap();
    }
    assert!(attach_path(&mut app, &at(&d, "brief.md")).unwrap_err().contains('8'));
    assert!(attach_rgba(&mut app, 2, 2, &[9; 16]).is_err());
    assert_eq!(app.agent_chat.attachments.len(), attach::MAX_FILES);
    let ctx = egui::Context::default();
    assert!(control(&mut app, &ctx, &json!({"remove_file": 8})).is_err(), "no ninth file to take off");
    control(&mut app, &ctx, &json!({"remove_file": 0})).unwrap();
    assert_eq!(app.agent_chat.attachments.len(), attach::MAX_FILES - 1);
    let _ = std::fs::remove_dir_all(&d);
}

/// To a coding agent every file and folder goes by its path, whatever its kind and however many
/// (up to MAX_ON_MESSAGE): nothing is read, decoded or imported, and the agent reads them whole
/// with its own tools. A pasted picture has no path, so it goes with the message, at most eight.
#[test]
fn a_coding_agent_gets_every_file_and_folder_by_its_path() {
    let d = attachable("by-path");
    std::fs::write(d.join("block.stl"), b"solid x\nendsolid x\n").unwrap();
    let (mut app, script, ctx) = app_with_script();
    with_coding_agent(&mut app);
    for name in ["target.png", "brief.md", "block.stl"] {
        attach_path(&mut app, &at(&d, name)).unwrap();
    }
    attach_dropped(&mut app, [d.clone()].into_iter());
    for _ in 0..attach::MAX_FILES {
        attach_path(&mut app, &at(&d, "target.png")).unwrap();
    }
    assert!(app.agent_chat.loading.is_empty(), "nothing is read");
    assert_eq!(app.agent_chat.attachments.len(), attach::MAX_FILES + 4, "nothing refused past eight");
    assert!(app.agent_chat.attachments.iter().all(attach::Attachment::by_place), "all by path");
    assert!(matches!(app.agent_chat.attachments[2].content, attach::Content::Reference { mime: "model/stl", .. }), "not imported");
    assert!(attach_path(&mut app, &at(&d, "missing.png")).is_err(), "a missing file is still refused");
    send(&mut app, &ctx, "these".into());
    let sent = &script.prompts()[0];
    let text = text_of(sent);
    assert_eq!(pictures_in(sent), 0, "{text}");
    assert!(text.contains("Attached file `target.png` (image/png, "), "{text}");
    assert!(text.contains("Attached file `brief.md` (text/markdown, ") && !text.contains("wall 2 mm"), "its text is not in it: {text}");
    assert!(text.contains("Attached file `block.stl` (model/stl, "), "{text}");
    let folder = d.file_name().unwrap().to_string_lossy().to_string();
    assert!(text.contains(&format!("Attached folder `{folder}/` (at ")), "{text}");
    assert_eq!(text.matches("read it with your own tools").count(), attach::MAX_FILES + 4, "{text}");
    for _ in 0..attach::MAX_FILES {
        attach_rgba(&mut app, 2, 2, &[9; 16]).unwrap();
    }
    assert!(attach_rgba(&mut app, 2, 2, &[9; 16]).unwrap_err().contains("save the picture as a file"));
    new_chat(&mut app);
    for _ in 0..attach::MAX_ON_MESSAGE {
        attach_path(&mut app, &at(&d, "brief.md")).unwrap();
    }
    assert!(attach_path(&mut app, &at(&d, "brief.md")).unwrap_err().contains("200"), "a bound on files in all");
    let _ = std::fs::remove_dir_all(&d);
}

/// A folder attached through the control channel goes to a coding agent by its path, nothing in it
/// listed or read; without one (an endpoint can't open it), it is refused.
#[test]
fn an_attached_folder_tells_the_agent_where_it_is() {
    let d = attachable("folder");
    let (mut app, script, ctx) = app_with_script();
    assert!(control(&mut app, &ctx, &json!({"attach": d.to_string_lossy()})).is_err(), "no coding agent: no folders");
    with_coding_agent(&mut app);
    control(&mut app, &ctx, &json!({"attach": d.to_string_lossy()})).unwrap();
    assert!(app.agent_chat.loading.is_empty(), "nothing in it is read");
    send(&mut app, &ctx, "look in here".into());
    let text = text_of(&script.prompts()[0]);
    assert!(text.contains(&format!("Attached folder `{}/` (at ", d.file_name().unwrap().to_string_lossy())), "{text}");
    assert!(!text.contains("target.png"), "nothing in it is listed: {text}");
    let _ = std::fs::remove_dir_all(&d);
}

/// For a coding agent, where the host's dialogs choose files or folders but not both (Windows,
/// Linux), the + menu has Choose files… (any type) and Choose folders…, each taking several at
/// once; where one dialog mixes them (macOS), one Choose files or folders… takes both.
#[test]
fn the_plus_menu_chooses_several_files_and_folders() {
    use solidcraft_ui_registry::handle_at;
    let d = attachable("choose-many");
    let (one, two) = (d.join("one"), d.join("two"));
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    let mut h = narrow_chat();
    with_coding_agent(&mut h.app);
    let chosen = vec![at(&d, "brief.md"), at(&d, "target.png")];
    h.app.services.pick_files = Some(Box::new(move |_: &str, exts: &[&str]| {
        assert!(exts.is_empty(), "a coding agent reads any type: {exts:?}");
        let all = chosen.clone();
        Box::pin(async move { all })
    }));
    let folders = vec![one.to_string_lossy().to_string(), two.to_string_lossy().to_string()];
    h.app.services.pick_folders = Some(Box::new(move || {
        let all = folders.clone();
        Box::pin(async move { all })
    }));
    h.frames(2);
    let plus = handle_at("agent_chat:add").expect("a + button");
    let choose = |h: &mut crate::scenario::Harness, item: &str| {
        h.call("ui.click", json!({"x": plus.x, "y": plus.y}));
        h.frames(2);
        let at = handle_at(item).unwrap_or_else(|| panic!("{item} in the + menu"));
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(2);
        settle_chat(h);
    };
    choose(&mut h, "agent_chat:add_file");
    assert_eq!(status(&h.app)["attachments"], json!(["brief.md", "target.png"]), "both chosen files");
    assert!(handle_at("agent_chat:add_any").is_none(), "no mixed item where the dialogs don't mix");
    choose(&mut h, "agent_chat:add_folder");
    assert_eq!(status(&h.app)["attachments"], json!(["brief.md", "target.png", "one/", "two/"]), "both chosen folders");
    assert!(h.app.agent_chat.attachments.iter().all(attach::Attachment::by_place), "all by their path");
    // Cancelled: nothing more.
    h.app.services.pick_files = Some(Box::new(|_: &str, _: &[&str]| Box::pin(async { Vec::new() })));
    choose(&mut h, "agent_chat:add_file");
    assert_eq!(h.app.agent_chat.attachments.len(), 4);
    // One dialog for both.
    h.app.agent_chat.attachments.clear();
    let mixed = vec![at(&d, "brief.md"), one.to_string_lossy().to_string()];
    h.app.services.pick_files_or_folders = Some(Box::new(move || {
        let all = mixed.clone();
        Box::pin(async move { all })
    }));
    h.frames(2);
    choose(&mut h, "agent_chat:add_any");
    assert_eq!(status(&h.app)["attachments"], json!(["brief.md", "one/"]), "a file and a folder from one dialog");
    h.call("ui.click", json!({"x": plus.x, "y": plus.y}));
    h.frames(2);
    assert!(handle_at("agent_chat:add_file").is_none() && handle_at("agent_chat:add_folder").is_none(), "one item instead of two");
    assert!(handle_at("agent_chat:paste_picture").is_some());
    let _ = std::fs::remove_dir_all(&d);
}

/// While the agent works, a message queues with its files: the queue shows them, Stop keeps
/// them, and they go with the queue.
#[test]
fn a_queued_message_keeps_its_files_through_stop_and_sends_them() {
    let d = attachable("queue");
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.images = true;
    send(&mut app, &ctx, "make a box".into());
    attach_path(&mut app, &at(&d, "target.png")).unwrap();
    settle_files(&mut app, &ctx);
    send(&mut app, &ctx, "like this".into());
    attach_path(&mut app, &at(&d, "brief.md")).unwrap();
    send(&mut app, &ctx, String::new());
    assert!(app.agent_chat.attachments.is_empty(), "the files moved to the queue");
    assert_eq!(status(&app)["pending"][0]["files"], json!(["target.png"]));
    assert_eq!(status(&app)["pending"][1]["files"], json!(["brief.md"]));
    cancel(&mut app);
    ended(&script, "cancelled");
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.pending.len(), 2, "Stop keeps the queue and its files");
    send_now(&mut app, &ctx);
    let sent = script.prompts();
    let last = sent.last().expect("the queue went");
    let text = text_of(last);
    assert!(text.starts_with("like this") && !text.contains("\n\n\n\n"), "a message of files alone adds no empty paragraph: {text:?}");
    assert!(text.contains("Attached pictures: target.png.") && text.contains("wall 2 mm"), "{text}");
    assert_eq!(pictures_in(last), 1);
    let sent = status(&app)["items"].as_array().and_then(|i| i.last()).cloned().unwrap_or_default();
    assert_eq!((sent["files"].clone(), sent["pictures"].clone()), (json!(["brief.md"]), json!(1)));
    let _ = std::fs::remove_dir_all(&d);
}

/// Queued messages go as one prompt with at most eight files; the rest are named, not sent.
#[test]
fn the_queue_sends_at_most_eight_files_and_names_the_rest() {
    let d = attachable("queue-cap");
    let (mut app, script, ctx) = app_with_script();
    send(&mut app, &ctx, "first".into());
    for n in 0..3 {
        for _ in 0..4 {
            attach_path(&mut app, &at(&d, "brief.md")).unwrap();
        }
        send(&mut app, &ctx, format!("batch {n}"));
    }
    ended(&script, "");
    poll(&mut app, &ctx);
    let sent = script.prompts();
    assert_eq!(sent.len(), 2);
    assert_eq!(text_of(&sent[1]).matches("Attached file `brief.md`").count(), attach::MAX_FILES);
    let told = app.agent_chat.items.iter().any(|i| matches!(i, Item::Notice { text, .. } if text.contains("brief.md") && text.contains('8')));
    assert!(told, "the files left out are named");
    let _ = std::fs::remove_dir_all(&d);
}

/// New chat clears the files waiting on the chips too, and asks first when there are some.
#[test]
fn new_chat_clears_the_files_waiting_and_asks_first() {
    let d = attachable("new");
    let (mut app, _script, _ctx) = app_with_script();
    assert!(!new_chat_needs_confirm(&app));
    attach_path(&mut app, &at(&d, "brief.md")).unwrap();
    assert!(new_chat_needs_confirm(&app), "files would be lost");
    new_chat(&mut app);
    assert!(app.agent_chat.attachments.is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

fn resize_chat(h: &mut crate::scenario::Harness, width: f32) {
    h.frames(2);
    h.app
        .run_panel_command(
            "panel.resize",
            &json!({
                "target":{"type":"instance","id":"assistant"},"size":{"width":width,"height":400},"thickness_only":true
            }),
        )
        .unwrap();
}

/// A harness with the chat open at its narrowest and nothing to look for.
fn narrow_chat() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.agent_chat.open = true;
    h.app.agent_chat.detection = Some(Default::default());
    resize_chat(&mut h, 280.0);
    h
}

/// The rows `a_selection_held_at_the_edge_scrolls_and_keeps_its_start` draws that are in view:
/// each row's number, where its text is, and the conversation's view.
fn rows_in_view(h: &crate::scenario::Harness) -> Vec<(usize, egui::Rect, egui::Rect)> {
    let mut rows = Vec::new();
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape
                && let Some(n) = text.galley.text().strip_prefix("Parts list row ").and_then(|n| n.parse::<usize>().ok())
            {
                let at = egui::Rect::from_min_size(text.pos, text.galley.size());
                if clipped.clip_rect.intersects(at) {
                    rows.push((n, at, clipped.clip_rect));
                }
            }
        });
    }
    rows.sort_by_key(|r| r.0);
    rows
}

/// #11527: a text selection held at the conversation's edge scrolls it, and keeps its start once
/// that has scrolled out of view, so Copy takes the hidden rows too. Resting there with no button
/// down, or after letting go, scrolls nothing.
#[test]
fn a_selection_held_at_the_edge_scrolls_and_keeps_its_start() {
    let mut h = narrow_chat();
    for n in 0..80 {
        h.app.agent_chat.items.push(Item::Agent { thought: false, text: format!("Parts list row {n}") });
    }
    h.frames(4);
    let rows = rows_in_view(&h);
    let (&(top, _, view), &(last, last_at, _)) = (rows.first().expect("rows in view"), rows.last().expect("rows in view"));
    assert_eq!(last, 79, "the conversation shows its end");
    let edge = egui::pos2(last_at.left() + 10.0, view.top() + 4.0);
    let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(edge)]);
    h.frames(20);
    assert_eq!(rows_in_view(&h)[0].0, top, "no button down: the pointer at the edge scrolls nothing");

    // Start the selection at the end of the last row and hold it at the top edge.
    let start = last_at.right_center() - egui::vec2(1.0, 0.0);
    h.frame_with(vec![egui::Event::PointerMoved(start), press(start, true)]);
    h.frame_with(vec![egui::Event::PointerMoved(edge)]);
    for _ in 0..600 {
        if !rows_in_view(&h).iter().any(|r| r.0 == last) {
            break;
        }
        h.frame();
    }
    let rows = rows_in_view(&h);
    assert!(!rows.iter().any(|r| r.0 == last), "holding the selection at the top scrolls the last row out of view");
    let reached = rows[0].0;
    assert!(reached < top, "row {reached} is in view, it was {top}");
    h.frame_with(vec![press(edge, false)]);
    let after = rows_in_view(&h)[0].0;
    h.frames(20);
    assert_eq!(rows_in_view(&h)[0].0, after, "letting go stops the scrolling");
    assert!(h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection(), "the selection keeps its start out of view");

    h.frame_with(vec![egui::Event::Copy]);
    let copied = h
        .output
        .commands
        .iter()
        .find_map(|c| if let egui::OutputCommand::CopyText(text) = c { Some(text.clone()) } else { None })
        .expect("Copy takes the selection");
    // The selection's moving end is under the pointer, in the first row or two in view.
    for n in [reached + 2, 78] {
        assert!(copied.contains(&format!("Parts list row {n}\n")), "row {n} is copied whole: {copied:?}");
    }
    assert!(copied.trim_end().ends_with("Parts list row 79"), "the selection ends where it started, out of view: {copied:?}");
}

/// #11527: only a drag towards the edge scrolls. Holding a press on the line at the top edge, a
/// double click there, or a drag from there into the conversation leaves it where it is.
#[test]
fn a_press_at_the_edge_without_a_drag_towards_it_scrolls_nothing() {
    let mut h = narrow_chat();
    // One paragraph taller than the conversation: every point in view is on its text.
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "Bill of materials ".repeat(400) });
    h.frames(4);
    // Where the answer's text starts, the conversation's view, and the first line wholly in view
    // (egui itself scrolls a pressed line that is cut off at the edge into view).
    let answer = |h: &crate::scenario::Harness| {
        let mut found = None;
        for clipped in &h.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape
                    && text.galley.text().starts_with("Bill of materials")
                    && clipped.clip_rect.intersects(egui::Rect::from_min_size(text.pos, text.galley.size()))
                {
                    let line = text.galley.rows.iter().map(|r| r.rect().translate(text.pos.to_vec2())).find(|r| r.top() >= clipped.clip_rect.top());
                    found = Some((text.pos.y, clipped.clip_rect, line.expect("a line wholly in view")));
                }
            });
        }
        found.expect("the answer is in view")
    };
    let (rest, view, line) = answer(&h);
    let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let edge = egui::pos2(view.left() + 40.0, line.center().y);
    assert!(edge.y < view.top() + 32.0, "the first line in view is by the edge");
    h.frame_with(vec![egui::Event::PointerMoved(edge), press(edge, true)]);
    h.frames(30);
    assert_eq!(answer(&h).0, rest, "a press held at the edge scrolls nothing");
    h.frame_with(vec![press(edge, false)]);
    for _ in 0..2 {
        h.frame_with(vec![press(edge, true)]);
        h.frame_with(vec![press(edge, false)]);
    }
    h.frames(10);
    assert_eq!(answer(&h).0, rest, "a double click at the edge scrolls nothing");
    let inside = edge + egui::vec2(0.0, 20.0);
    h.frame_with(vec![egui::Event::PointerMoved(edge), press(edge, true)]);
    h.frame_with(vec![egui::Event::PointerMoved(inside)]);
    h.frames(30);
    assert_eq!(answer(&h).0, rest, "a drag from the edge into the conversation scrolls nothing");
    h.frame_with(vec![press(inside, false)]);
    // Towards the edge it does.
    let middle = view.center();
    h.frame_with(vec![egui::Event::PointerMoved(middle), press(middle, true)]);
    h.frame_with(vec![egui::Event::PointerMoved(edge)]);
    h.frames(30);
    assert!(answer(&h).0 > rest, "a drag to the top edge scrolls the answer down");
    h.frame_with(vec![press(edge, false)]);
}

/// #10172: before a connection, what the panel draws under the agent switcher (the Agent row
/// with Add agent and Refresh) keeps the panel's side margin, docked and floating: nothing starts
/// at the panel's edge or is cut off at the other one.
#[test]
fn the_agent_list_keeps_the_panels_side_margin() {
    use crate::ui_kit::LayoutMode;
    for layout in [LayoutMode::Docked, LayoutMode::Floating] {
        let mut h = narrow_chat();
        h.app.ui.layout = layout;
        h.frames(3);
        h.frame();
        let panel = solidcraft_ui_registry::rect_of("agent_chat:panel").expect("the panel");
        let mut texts = Vec::new();
        for clipped in &h.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |s| {
                if let egui::Shape::Text(t) = s {
                    texts.push((t.galley.text().to_string(), egui::Rect::from_min_size(t.pos, t.galley.rect.size())));
                }
            });
        }
        let at = |label: &str| texts.iter().find(|(text, r)| text == label && panel.contains(r.center())).map(|(_, r)| *r);
        let margin = solidcraft_theme::Tokens::get().space_12 - 0.5;
        let agent = at(tr_by_id("ui.agent_chat_pick")).expect("the Agent row");
        assert!(agent.left() >= panel.left() + margin, "{layout:?}: Agent at {agent:?} in {panel:?}");
        let refresh = at(tr_by_id("ui.agent_chat_refresh")).expect("Refresh");
        assert!(refresh.right() <= panel.right() - margin, "{layout:?}: Refresh at {refresh:?} in {panel:?}");
    }
}

/// #14385: Add agent and Refresh, side by side on the Agent row, are buttons of one size.
#[test]
fn add_agent_and_refresh_are_the_same_size() {
    let mut h = narrow_chat();
    h.frames(3);
    h.frame();
    let panel = solidcraft_ui_registry::rect_of("agent_chat:panel").expect("the panel");
    let (mut texts, mut boxes) = (Vec::new(), Vec::new());
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |s| match s {
            egui::Shape::Text(t) => texts.push((t.galley.text().to_string(), egui::Rect::from_min_size(t.pos, t.galley.rect.size()))),
            egui::Shape::Rect(r) => boxes.push(r.rect),
            _ => {}
        });
    }
    // A button is the smallest box around its label.
    let button = |label: &str| {
        let text = texts.iter().find(|(t, r)| t == label && panel.contains(r.center())).map(|(_, r)| *r).expect(label);
        let frame = boxes.iter().filter(|b| b.contains_rect(text)).min_by(|a, b| a.area().total_cmp(&b.area())).copied();
        (text, frame.expect(label))
    };
    let (add_text, add) = button(tr_by_id("ui.ai_add_agent"));
    let (refresh_text, refresh) = button(tr_by_id("ui.agent_chat_refresh"));
    assert!((add.height() - refresh.height()).abs() < 0.5, "Add agent {add:?}, Refresh {refresh:?}");
    assert!((add_text.height() - refresh_text.height()).abs() < 0.5, "labels: Add agent {add_text:?}, Refresh {refresh_text:?}");
}

/// Every chip and the text box sit inside the panel.
fn assert_inside_the_panel(chips: usize) {
    use solidcraft_ui_registry::rect_of;
    let panel = rect_of("agent_chat:panel").expect("the panel");
    let mut rects: Vec<(String, egui::Rect)> =
        (0..chips).map(|i| (format!("file:{i}"), rect_of(&format!("agent_chat:file:{i}")).expect("a chip"))).collect();
    rects.push(("input".into(), rect_of("agent_chat:input").expect("the text box")));
    for (name, r) in rects {
        assert!(r.left() >= panel.left() && r.right() <= panel.right(), "{name} {r:?} in {panel:?}");
    }
}

/// Many files on a message (to a coding agent, up to 200) scroll in a strip of chips about three
/// rows high, so the text box stays in the panel; eight or fewer show whole, as before.
#[test]
fn many_files_scroll_in_a_strip_of_chips() {
    use solidcraft_ui_registry::rect_of;
    let d = attachable("many-chips");
    let mut h = narrow_chat();
    with_coding_agent(&mut h.app);
    for _ in 0..attach::MAX_FILES {
        attach_path(&mut h.app, &at(&d, "brief.md")).unwrap();
    }
    h.frames(3);
    let last = rect_of(&format!("agent_chat:file:{}", attach::MAX_FILES - 1)).expect("the eighth chip");
    let input = rect_of("agent_chat:input").expect("the text box");
    assert!(last.bottom() <= input.top(), "eight chips show whole: the eighth {last:?}, text box {input:?}");
    for _ in attach::MAX_FILES..40 {
        attach_path(&mut h.app, &at(&d, "brief.md")).unwrap();
    }
    h.frames(3);
    let first = rect_of("agent_chat:file:0").expect("the first chip");
    let input = rect_of("agent_chat:input").expect("the text box");
    let panel = rect_of("agent_chat:panel").expect("the panel");
    assert!(input.top() - first.top() <= panel::CHIPS_MAX_HEIGHT + 24.0, "the chips stay in their strip: {first:?}, text box {input:?}");
    assert!(panel.contains_rect(input), "the text box stays in the panel: {input:?} in {panel:?}");
    let _ = std::fs::remove_dir_all(&d);
}

/// Files for the next message show as chips above the text box (a picture's thumbnail, the name,
/// a × that takes it off), inside the chat, and Send sends files with no text.
#[test]
fn attached_files_show_as_chips_that_can_be_taken_off_and_sent_alone() {
    use solidcraft_ui_registry::handle_at;
    let d = attachable("chips");
    let mut h = narrow_chat();
    let script = Script::default();
    h.app.agent_chat.backend = Some(Box::new(script.clone()));
    h.app.agent_chat.state = Some(State::Ready);
    h.app.agent_chat.images = true;
    h.frames(2);
    h.call("ui.agent_chat", json!({"attach": at(&d, "target.png")}));
    h.call("ui.agent_chat", json!({"attach": at(&d, "brief.md")}));
    settle_chat(&mut h);
    assert!(handle_at("agent_chat:file:0").is_some() && handle_at("agent_chat:file:1").is_some(), "a chip per file");
    assert_inside_the_panel(2);
    let x = handle_at("agent_chat:file_remove:0").expect("a × on the chip");
    h.call("ui.click", json!({"x": x.x, "y": x.y}));
    h.frames(2);
    assert_eq!(status(&h.app)["attachments"], json!(["brief.md"]));
    let send = handle_at("agent_chat:send").expect("Send");
    h.call("ui.click", json!({"x": send.x, "y": send.y}));
    h.frames(2);
    assert_eq!(script.prompts().len(), 1, "files alone make a message");
    assert!(h.app.agent_chat.attachments.is_empty() && handle_at("agent_chat:file:0").is_none());
    let _ = std::fs::remove_dir_all(&d);
}

/// Review of #1744: chips' thumbnails were cached by the picture's address, so a new picture at a
/// freed address could show an old one. Each file has an id of its own, never reused, and the
/// cache follows the files on the message.
#[test]
fn each_file_has_its_own_id_and_thumbnail() {
    let d = attachable("ids");
    image::RgbaImage::from_pixel(20, 20, image::Rgba([10, 200, 10, 255])).save(d.join("green.png")).unwrap();
    let mut h = narrow_chat();
    h.frames(2);
    h.call("ui.agent_chat", json!({"attach": at(&d, "target.png")}));
    h.call("ui.agent_chat", json!({"attach": at(&d, "green.png")}));
    settle_chat(&mut h);
    let first: Vec<u64> = h.app.agent_chat.attachments.iter().map(|f| f.id).collect();
    assert!(first.len() == 2 && first[0] != first[1], "{first:?}");
    let mut cached: Vec<u64> = h.app.agent_chat.thumbs.keys().copied().collect();
    cached.sort_unstable();
    assert_eq!(cached, first, "a thumbnail per file, by its id");
    h.call("ui.agent_chat", json!({"remove_file": 0}));
    h.call("ui.agent_chat", json!({"attach": at(&d, "target.png")}));
    settle_chat(&mut h);
    let now: Vec<u64> = h.app.agent_chat.attachments.iter().map(|f| f.id).collect();
    assert!(!now.contains(&first[0]), "a removed file's id is not used again: {now:?}");
    let mut cached: Vec<u64> = h.app.agent_chat.thumbs.keys().copied().collect();
    cached.sort_unstable();
    let mut want = now.clone();
    want.sort_unstable();
    assert_eq!(cached, want, "the cache follows the files on the message");
    let _ = std::fs::remove_dir_all(&d);
}

/// The + button: "Choose files…" asks the app's file picker for several files, the types that can
/// be attached listed (not the design types Open shows), and attaches what it answers; "Paste a
/// picture" attaches the clipboard's picture (here given as RGBA, as the system does). An endpoint
/// can't open folders, so there is no item for them, even where the host's dialog could mix them.
#[test]
fn the_plus_button_attaches_a_chosen_file_or_a_pasted_picture() {
    use solidcraft_ui_registry::handle_at;
    let d = attachable("plus");
    let mut h = narrow_chat();
    let chosen = at(&d, "brief.md");
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = asked.clone();
    h.app.services.pick_files = Some(Box::new(move |_label: &str, exts: &[&str]| {
        *seen.borrow_mut() = exts.iter().map(|e| e.to_string()).collect();
        let p = chosen.clone();
        Box::pin(async move { vec![p] })
    }));
    h.app.services.pick_files_or_folders = Some(Box::new(|| Box::pin(async { Vec::new() })));
    h.frames(2);
    let plus = handle_at("agent_chat:add").expect("a + button");
    h.call("ui.click", json!({"x": plus.x, "y": plus.y}));
    h.frames(2);
    let choose = handle_at("agent_chat:add_file").expect("Choose files… in its menu");
    assert!(handle_at("agent_chat:paste_picture").is_some(), "Paste a picture in its menu");
    assert!(handle_at("agent_chat:add_folder").is_none() && handle_at("agent_chat:add_any").is_none(), "no folders");
    h.call("ui.click", json!({"x": choose.x, "y": choose.y}));
    h.frames(4);
    assert_eq!(status(&h.app)["attachments"], json!(["brief.md"]));
    let exts = asked.borrow().clone();
    for ext in ["png", "jpg", "gif", "webp", "svg", "md", "step", "stl"] {
        assert!(exts.iter().any(|e| e == ext), "{ext} in {exts:?}");
    }
    assert!(!exts.iter().any(|e| e == "solidcraft"));
    attach_rgba(&mut h.app, 4, 3, &[200; 48]).unwrap();
    attach_rgba(&mut h.app, 4, 3, &[200; 47]).unwrap();
    settle_chat(&mut h);
    assert!(
        h.app.agent_chat.items.iter().any(|i| matches!(i, Item::Notice { text, error: true, .. } if text.starts_with("pasted picture 2.png:"))),
        "not a picture: it says so once it has been read"
    );
    assert_eq!(status(&h.app)["attachments"], json!(["brief.md", "pasted picture 1.png"]));
    let _ = std::fs::remove_dir_all(&d);
}

#[derive(Debug)]
struct DroppedPath(std::path::PathBuf);

impl egui::DroppedFile for DroppedPath {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn drop_files(h: &mut crate::scenario::Harness, at: egui::Pos2, files: &[std::path::PathBuf]) {
    h.drop_files(at, files.iter().map(|p| Arc::new(DroppedPath(p.clone())) as egui::DroppedFileHandle).collect());
}

/// A tetrahedron, as a small ASCII STL.
const TETRA_STL: &str = "solid t
facet normal 0 0 -1
 outer loop
  vertex 0 0 0
  vertex 0 10 0
  vertex 10 0 0
 endloop
endfacet
facet normal 0 -1 0
 outer loop
  vertex 0 0 0
  vertex 10 0 0
  vertex 0 0 10
 endloop
endfacet
facet normal -1 0 0
 outer loop
  vertex 0 0 0
  vertex 0 0 10
  vertex 0 10 0
 endloop
endfacet
facet normal 1 1 1
 outer loop
  vertex 10 0 0
  vertex 0 10 0
  vertex 0 0 10
 endloop
endfacet
endsolid t
";

/// Review of #1744: a CAD file's import wasn't waited on, so a failed or queued-out import still
/// told the agent "I added x to the design". The file joins the message once its import is in;
/// a failed import says why and the agent is told nothing of it.
#[test]
fn a_cad_file_joins_the_message_once_its_import_is_in() {
    let d = attachable("cad");
    std::fs::write(d.join("block.stl"), TETRA_STL).unwrap();
    std::fs::write(d.join("broken.stl"), [0u8, 1, 2]).unwrap();
    let mut h = narrow_chat();
    let script = Script::default();
    h.app.agent_chat.backend = Some(Box::new(script.clone()));
    h.app.agent_chat.state = Some(State::Ready);
    h.frames(2);
    attach_path(&mut h.app, &at(&d, "block.stl")).unwrap();
    assert_eq!(status(&h.app)["loading"], json!(["block.stl"]), "importing, not yet on the message");
    assert_eq!(status(&h.app)["attachments"], json!([]));
    settle_chat(&mut h);
    assert_eq!(status(&h.app)["attachments"], json!(["block.stl"]), "in, and on the message");
    h.call("ui.agent_chat", json!({"attach": at(&d, "broken.stl")}));
    settle_chat(&mut h);
    assert!(
        h.app.agent_chat.items.iter().any(|i| matches!(i, Item::Notice { text, error: true, .. } if text.starts_with("broken.stl:"))),
        "a failed import says why"
    );
    assert_eq!(status(&h.app)["attachments"], json!(["block.stl"]), "and is not on the message");
    h.call("ui.agent_chat", json!({"send": "fit around this"}));
    h.frames(2);
    let text = text_of(&script.prompts()[0]);
    assert!(text.contains("`block.stl` to the design") && !text.contains("broken.stl"), "{text}");
    let _ = std::fs::remove_dir_all(&d);
}

/// Review of #1744: taking an imported part's chip off leaves the part in the design, and its ×
/// says so; any other file's × just takes it off.
#[test]
fn an_imported_parts_chip_says_the_part_stays() {
    crate::i18n::install();
    assert_eq!(panel::remove_tip(&attach::Attachment::imported("motor.step".into())), tr_by_id("ui.agent_chat_remove_imported"));
    assert!(tr_by_id("ui.agent_chat_remove_imported").contains("stays in the design"));
    let picture = attach::from_rgba("a.png".into(), 2, 2, &[9; 16]).unwrap();
    assert_eq!(panel::remove_tip(&picture), tr_by_id("ui.agent_chat_remove_file"));
}

/// Files dropped on the chat attach to the next message, and the app doesn't open them as well
/// (while they are dragged over it, the chat says so); dropped on the 3D view they are not the
/// chat's (the app handles them as before), nor when the chat is closed.
#[test]
fn files_dropped_on_the_chat_attach_and_the_app_does_not_open_them() {
    use solidcraft_ui_registry::rect_of;
    let d = attachable("drop");
    let mut h = narrow_chat();
    h.call("ui.resize", json!({"width": 1600, "height": 1000}));
    h.frames(3);
    let panel = rect_of("agent_chat:panel").expect("docked");
    // While files are dragged over the chat, it says they will attach; over the 3D view, not.
    let hovered = || vec![egui::HoveredFile { path: Some(d.join("target.png")), mime: String::new() }];
    h.drag_files(panel.center(), hovered(), Vec::new());
    assert!(rect_of("agent_chat:drop_hint").is_some_and(|r| panel.contains(r.center())), "the hint over the chat");
    h.drag_files(egui::pos2(300.0, 500.0), hovered(), Vec::new());
    assert!(rect_of("agent_chat:drop_hint").is_none(), "no hint over the 3D view");
    drop_files(&mut h, panel.center(), &[d.join("target.png"), d.join("brief.md")]);
    settle_chat(&mut h);
    assert_eq!(status(&h.app)["attachments"], json!(["target.png", "brief.md"]));
    assert!(!h.app.file_load.busy(), "the app doesn't open them as well");
    drop_files(&mut h, egui::pos2(300.0, 500.0), &[d.join("brief.md")]);
    assert_eq!(status(&h.app)["attachments"].as_array().map(Vec::len), Some(2), "over the 3D view: not the chat's");
    // Collapsing and closing release the body as an attachment drop target.
    h.app.run_panel_command("panel.collapse", &json!({"target":{"type":"instance","id":"assistant"},"collapsed":true})).unwrap();
    h.frames(3);
    assert!(h.app.agent_chat.drop_rect.is_none());
    h.app.agent_chat.open = false;
    h.frames(2);
    assert!(h.app.agent_chat.drop_rect.is_none());
    let _ = std::fs::remove_dir_all(&d);
}

/// The chat popped out into its own window takes drops too, and says so while files are dragged
/// over it (#2812). Here the window floats inside the app, as it does where the system can't open
/// one: a drop on the window is the chat's, one elsewhere is not.
#[test]
fn files_dropped_on_the_popped_out_chat_attach() {
    use solidcraft_ui_registry::rect_of;
    let d = attachable("popdrop");
    let mut h = narrow_chat();
    h.call("ui.resize", json!({"width": 1600, "height": 1000}));
    h.app.preferences.agent_chat_popped = true;
    h.frames(4);
    let window = rect_of("agent_chat:window").expect("popped out");
    let hovered = || vec![egui::HoveredFile { path: Some(d.join("target.png")), mime: String::new() }];
    h.drag_files(window.center(), hovered(), Vec::new());
    assert!(rect_of("agent_chat:drop_hint").is_some_and(|r| window.contains(r.center())), "the hint over the window");
    let outside = egui::pos2(5.0, 500.0);
    assert!(!window.contains(outside));
    h.drag_files(outside, hovered(), Vec::new());
    assert!(rect_of("agent_chat:drop_hint").is_none(), "no hint away from it");
    drop_files(&mut h, window.center(), &[d.join("target.png"), d.join("brief.md")]);
    settle_chat(&mut h);
    assert_eq!(status(&h.app)["attachments"], json!(["target.png", "brief.md"]));
    assert!(!h.app.file_load.busy(), "the app doesn't open them as well");
    drop_files(&mut h, outside, &[d.join("brief.md")]);
    assert_eq!(status(&h.app)["attachments"].as_array().map(Vec::len), Some(2), "away from the window: not the chat's");
    let _ = std::fs::remove_dir_all(&d);
}

/// Many files and a long message in a narrow chat: the chips wrap onto more rows and the text box
/// keeps to the chat (a row of chips wider than the chat would widen everything under it).
#[test]
fn chips_and_a_long_message_wrap_inside_a_narrow_chat() {
    use solidcraft_ui_registry::handle_at;
    let d = attachable("wrap");
    let mut h = narrow_chat();
    for _ in 0..6 {
        h.call("ui.agent_chat", json!({"attach": at(&d, "target.png")}));
    }
    h.app.agent_chat.input = "a separate design next to the robot body, the main version, with these measures for the second one".into();
    settle_chat(&mut h);
    assert_inside_the_panel(6);
    let (first, second) = (handle_at("agent_chat:file:0").unwrap(), handle_at("agent_chat:file:1").unwrap());
    assert!(second.y > first.y + 10.0, "at 280 px the second chip goes on the next row: {first:?} {second:?}");
    let _ = std::fs::remove_dir_all(&d);
}

/// An agent's text is Markdown: a code block shows with its Copy button and a link is a button
/// of its own, instead of the raw markers.
#[test]
fn an_agents_markdown_is_drawn_as_blocks() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    h.app.agent_chat.items.push(Item::Agent {
        thought: false,
        text: "# Result\n\n- a **bold** point\n- another\n\n```\nlet x = 1;\n```\n\nSee [the docs](https://example.com/a).".into(),
    });
    h.frames(3);
    assert!(h.widget("Copy").is_some(), "the code block has its Copy button");
    assert!(h.widget("↗ example.com").is_some(), "the link is a button that names where it goes");
    // A table is drawn as a table: its cells show, not the `|---|` line.
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "| Part | Mass |\n|---|---|\n| Gearbox | 12 kg |".into() });
    h.frames(3);
    assert!(h.widget("Gearbox").is_some(), "a cell of the table is drawn");
    assert!(h.widget("|---|---|").is_none(), "the line under the header is not shown");
    // A hostile reply draws too (no panic, bounded work).
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "*".repeat(50_000) + "[".repeat(5_000).as_str() + "`a".repeat(5_000).as_str() });
    h.frames(3);
    // So does a table with 16 columns and as many rows as the input allows (#16256): it stays
    // preformatted text instead of becoming a couple of million labels.
    h.app
        .agent_chat
        .items
        .push(Item::Agent { thought: false, text: format!("{}\n{}\n{}", "| a ".repeat(16) + "|", "|---".repeat(16) + "|", "|\n".repeat(100_000)) });
    h.frames(3);
}

/// A cell with a link is still one cell of the grid (#16256): the link button sits in the cell, not
/// in a column of its own that would push the next cell under no header.
#[test]
fn a_table_cell_with_a_link_stays_in_its_column() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "| Part | Mass |\n|---|---|\n| [Gear](https://example.com) | Steel |".into() });
    h.frames(3);
    let mass = h.widget("Mass").expect("the header of the second column");
    let steel = h.widget("Steel").expect("the cell of the second column");
    assert!((steel[0] - mass[0]).abs() < 20.0, "Steel ({steel:?}) is under Mass ({mass:?}), not in a third column");
    assert!(h.widget("↗ example.com").is_some(), "the link keeps its button");
}

/// #32827: a long fenced code block keeps its Copy button inside the visible chat area at the
/// top right while scrolling through the block, instead of placing it only below the last line.
#[test]
fn a_long_code_blocks_copy_button_stays_visible_while_scrolling() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    let body: String = (1..=120).map(|i| format!("let line_{i} = {i};")).collect::<Vec<_>>().join("\n");
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: format!("Before:\n\n```rust\n{body}\n```\n\nAfter the block.") });
    h.frames(5);

    // At the bottom of the chat, Copy is visible inside the window.
    let at_bottom = h.widget("Copy").expect("Copy button visible at bottom of long block");
    assert!(at_bottom[1] >= 0.0 && at_bottom[1] <= 720.0, "Copy at bottom should be on-screen: {at_bottom:?}");

    // Scroll up into the middle of the long code block: Copy must follow into the visible area
    // rather than scrolling off the bottom.
    for _ in 0..8 {
        h.call("ui.scroll", json!({"x": at_bottom[0], "y": 300.0, "delta": 240.0}));
        h.frames(2);
    }
    let mid = h.widget("Copy").expect("Copy button visible while scrolled through the middle of the block");
    assert!(mid[1] >= 0.0 && mid[1] <= 720.0, "Copy mid-block should stay on-screen: {mid:?}");
    // Scroll all the way to the top of the block: Copy is still reachable near the top right.
    for _ in 0..16 {
        h.call("ui.scroll", json!({"x": mid[0], "y": 300.0, "delta": 300.0}));
        h.frames(2);
    }
    let at_top = h.widget("Copy").expect("Copy button visible at top of long block");
    assert!(at_top[1] >= 0.0 && at_top[1] <= 720.0, "Copy at top should stay on-screen: {at_top:?}");
}

// ---- Attach selection (#2286) ----

/// A 40 x 30 x 20 block, its first face and first edge as the selection would hold them, its body
/// and its feature.
fn box_selection(app: &mut SolveApp) -> Vec<solidcraft_engine::Sel> {
    use solidcraft_engine::Sel;
    app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).expect("a box");
    let face = app.session.execute("model.faces", &json!({"body": "Body1"})).expect("faces")["faces"][0].clone();
    let edge = app.session.execute("model.edges", &json!({"body": "Body1"})).expect("edges")["edges"][0].clone();
    let at = |v: &Value| cad_values::Vec3::new(v[0].as_f64().unwrap_or(0.0), v[1].as_f64().unwrap_or(0.0), v[2].as_f64().unwrap_or(0.0));
    vec![
        Sel::Face { body: "Body1".into(), index: face["index"].as_u64().unwrap_or(0) as usize, point: at(&face["point"]) },
        Sel::Edge { body: "Body1".into(), index: edge["index"].as_u64().unwrap_or(0) as usize, point: at(&edge["mid"]) },
        Sel::Feature { id: app.session.doc.features.first().map(|f| f.id).expect("a feature") },
        Sel::Body { name: "Body1".into() },
    ]
}

/// With Attach selection on, the message goes with what is selected: the agent gets it as text
/// after the message, the conversation shows the message as typed with the items as chips.
#[test]
fn an_attached_selection_goes_as_text_for_the_agent_and_as_chips_in_the_conversation() {
    let (mut app, script, ctx) = app_with_script();
    app.session.selection = box_selection(&mut app);
    // Off (the box starts ticked, so a person has to untick it): the message is just the message.
    *app.agent_chat.attach_selection = false;
    send(&mut app, &ctx, "plain".into());
    assert_eq!(script.calls(), ["prompt: plain"]);
    ended(&script, "");
    poll(&mut app, &ctx);

    *app.agent_chat.attach_selection = true;
    send(&mut app, &ctx, "round this".into());
    let prompt = script.calls().pop().expect("a prompt");
    assert!(prompt.starts_with("prompt: round this\n\n[Selected in SolidCraft"), "{prompt}");
    for want in ["Elements:", "- Flat face ", "planar", "area ", "- Edge ", "length ", "name ", "Features:", "feature id", "Bodies:", "- Body1"] {
        assert!(prompt.contains(want), "{want:?} missing from {prompt}");
    }
    let Some(Item::User { text, context, .. }) = app.agent_chat.items.last() else { panic!("a sent message") };
    assert_eq!(text, "round this", "the conversation shows what was typed");
    assert_eq!(context.items.len(), 4);
    let kinds: Vec<_> = context.items.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [context::Kind::Element, context::Kind::Element, context::Kind::Feature, context::Kind::Body]);
    // Nothing selected: nothing is added, and the box stays ticked.
    ended(&script, "");
    poll(&mut app, &ctx);
    app.session.selection.clear();
    send(&mut app, &ctx, "nothing".into());
    assert_eq!(script.calls().pop().as_deref(), Some("prompt: nothing"));
}

/// The owner made Attach selection on by default (2026-11-24): a new chat sends what is selected
/// with the first message, with no box ticked.
#[test]
fn attach_selection_starts_on() {
    assert!(*AgentChat::default().attach_selection);
    let (mut app, script, ctx) = app_with_script();
    app.session.selection = box_selection(&mut app);
    send(&mut app, &ctx, "round this".into());
    let prompt = script.calls().pop().expect("a prompt");
    assert!(prompt.starts_with("prompt: round this\n\n[Selected in SolidCraft"), "{prompt}");
}

/// A queued message keeps the selection of the moment it was typed; queued messages go as one
/// prompt with all their items.
#[test]
fn queued_messages_keep_the_selection_they_were_typed_with() {
    use solidcraft_engine::Sel;
    let (mut app, script, ctx) = app_with_script();
    *app.agent_chat.attach_selection = true;
    send(&mut app, &ctx, "first".into());
    app.session.selection = vec![Sel::Body { name: "Alpha".into() }];
    send(&mut app, &ctx, "second".into());
    app.session.selection = vec![Sel::Body { name: "Beta".into() }];
    send(&mut app, &ctx, "third".into());
    assert_eq!(app.agent_chat.pending.iter().map(|p| p.context.total()).collect::<Vec<_>>(), [1, 1]);
    ended(&script, "");
    poll(&mut app, &ctx);
    let prompt = script.calls().pop().expect("the queue went");
    assert!(prompt.starts_with("prompt: second\n\nthird\n\n[Selected"), "{prompt}");
    assert!(prompt.contains("- Alpha") && prompt.contains("- Beta"), "{prompt}");
    let Some(Item::User { context, .. }) = app.agent_chat.items.last() else { panic!("a sent message") };
    assert_eq!(context.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Alpha", "Beta"]);
}

/// A large selection is capped and says how much is left out; nothing in it can break the prompt.
#[test]
fn a_huge_selection_is_counted_not_dropped_silently() {
    use solidcraft_engine::Sel;
    let mut session = solidcraft_engine_app::session();
    let selection: Vec<Sel> = (0..100).map(|i| Sel::Body { name: format!("Body{i}") }).collect();
    let context = context::describe(&mut session, &selection);
    assert_eq!((context.items.len(), context.omitted, context.total()), (context::MAX_ITEMS, 100 - context::MAX_ITEMS, 100));
    assert!(context.prompt_block().contains("and 36 more, not listed"));
    // Two such messages together stay capped.
    let mut both = context.clone();
    both.merge(context);
    assert_eq!((both.items.len(), both.total()), (context::MAX_ITEMS, 200));
    // Unknown bodies, faces and features are described by what is known, without panicking.
    let odd = [
        Sel::Face { body: "Nope".into(), index: usize::MAX, point: cad_values::Vec3::new(f64::NAN, f64::INFINITY, 0.0) },
        Sel::Edge { body: "Nope".into(), index: 7, point: cad_values::Vec3::new(0.0, 0.0, 0.0) },
        Sel::Feature { id: u64::MAX },
        Sel::Plane { name: "XY".into(), feature: None },
        Sel::SketchCurve { id: "c1".into(), sketch: None },
    ];
    let described = context::describe(&mut session, &odd);
    assert_eq!(described.items.len(), 5);
    assert!(described.prompt_block().contains("Other:"));
}

/// The checkbox shows the number selected, and the chips of a sent message are drawn grouped.
#[test]
fn the_selection_checkbox_and_the_chips_are_drawn() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    assert!(h.widget("Attach selection").is_some(), "the checkbox is there, with nothing selected");
    h.app.session.selection = box_selection(&mut h.app);
    h.frames(3);
    assert!(h.widget("Attach selection (4)").is_some(), "it counts what is selected");
    let context = context::describe_selection(&mut h.app.session);
    h.app.agent_chat.items.push(Item::User {
        text: "look".into(),
        image: false,
        pictures: Vec::new(),
        context,
        files: Vec::new(),
        quotes: Vec::new(),
    });
    h.frames(3);
    for heading in ["Elements 2", "Features 1", "Bodies 1"] {
        assert!(h.widget(heading).is_some(), "{heading} is drawn");
    }
}

#[test]
fn assistant_marks_follow_chat_login_turns_and_approvals() {
    use AssistantMark::*;
    let mark = |state, login, configured| assistant_mark_for(state, login, configured, 0, false, false);
    assert_eq!(mark(State::Off, "", false), Quiet);
    assert_eq!(mark(State::Off, "signed_in", false), Quiet);
    for login in ["", "unknown"] {
        assert_eq!(mark(State::Off, login, true), Quiet);
    }
    for login in ["signed_in", "key"] {
        assert_eq!(mark(State::Off, login, true), Ready);
    }
    assert_eq!(mark(State::Off, "signed_out", true), NeedsAuth);
    for login in ["", "signed_out", "unknown", "signed_in"] {
        for (state, expected) in [
            (State::Ready, Ready),
            (State::Busy, Busy),
            (State::Starting, Busy),
            (State::NeedsAuth, NeedsAuth),
            (State::Exited, Stopped),
            (State::Failed, Stopped),
        ] {
            assert_eq!(mark(state, login, true), expected);
            assert_eq!(assistant_mark_for(state, login, true, 12, false, false), Waiting(12));
        }
    }
    assert_eq!(assistant_mark_for(State::Ready, "signed_in", true, 0, true, false), Stopped);
    assert_eq!(assistant_mark_for(State::Ready, "signed_in", true, 0, false, true), Stopped);
}

/// #12283: an agent started without SolidCraft's tools (no solidcraft-cli beside the app) can't
/// reach the design. The panel's badge and the application bar's mark say so, not Ready; the
/// badge's hover text says how to get the tools.
#[test]
fn an_agent_without_the_design_tools_is_not_shown_as_ready() {
    let mut h = crate::scenario::Harness::new();
    // The status badge belongs to the independent Assistant window.
    h.app.preferences.agent_chat_popped = true;
    h.call("ui.agent_chat", json!({"open": true}));
    h.app.agent_chat.set_state(State::Ready);
    h.app.agent_chat.tools_available = Some(true);
    h.frames(3);
    assert_eq!(assistant_mark(&h.app), AssistantMark::Ready);
    assert!(h.widget(tr_by_id("ui.agent_chat_state_ready")).is_some(), "with the tools, the badge says Ready");

    h.app.agent_chat.tools_available = Some(false);
    h.frames(3);
    assert_eq!(assistant_mark(&h.app), AssistantMark::NoDesign);
    assert!(h.widget(tr_by_id("ui.agent_chat_state_no_design")).is_some(), "the badge says the design can't be reached");
    assert!(h.widget(tr_by_id("ui.agent_chat_state_ready")).is_none(), "and not Ready");
    let tip = assistant_tip(&h.app, AssistantMark::NoDesign);
    assert!(tip.contains(tr_by_id("ui.agent_chat_state_no_design")), "{tip}");
    assert!(tr_by_id("ui.agent_chat_no_design_hint").contains("SOLIDCRAFT_CLI"));
    // The hint names the cause: the chat's endpoint that did not start, or the missing CLI;
    // the application bar's tooltip carries it too.
    h.app.agent_chat.tools_port = None;
    assert_eq!(h.app.agent_chat.no_design_hint(), tr_by_id("ui.agent_chat_no_control"));
    assert!(assistant_tip(&h.app, AssistantMark::NoDesign).contains(tr_by_id("ui.agent_chat_no_control")));
    h.app.agent_chat.tools_port = Some(12345);
    assert_eq!(h.app.agent_chat.no_design_hint(), tr_by_id("ui.agent_chat_no_design_hint"));
    assert!(assistant_tip(&h.app, AssistantMark::NoDesign).contains(tr_by_id("ui.agent_chat_no_design_hint")));
    // solidcraft-cli was found and handed to the agent, but its tools did not start (an endpoint
    // agent whose MCP start failed): the hint does not say the CLI is missing.
    h.app.agent_chat.tools_bridged = true;
    assert_eq!(h.app.agent_chat.no_design_hint(), tr_by_id("ui.agent_chat_tools_not_started"));
    assert!(!tr_by_id("ui.agent_chat_tools_not_started").contains("not found"));
    assert!(assistant_tip(&h.app, AssistantMark::NoDesign).contains(tr_by_id("ui.agent_chat_tools_not_started")));
    h.app.agent_chat.tools_bridged = false;
    assert!(!assistant_tip(&h.app, AssistantMark::Ready).contains(tr_by_id("ui.agent_chat_no_design_hint")));

    // A turn in progress, or one waiting for approval, still shows what it is doing.
    h.app.agent_chat.set_state(State::Busy);
    assert_eq!(assistant_mark(&h.app), AssistantMark::Busy);
}

/// An app whose endpoint agents answer at once (offline), with `api-1` and `api-2` added.
#[cfg(not(target_arch = "wasm32"))]
fn app_with_endpoints() -> SolveApp {
    let http: backend::HttpFn = Arc::new(|_| Err("offline".into()));
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services { agent_http: Some(http), ..Default::default() });
    for id in ["api-1", "api-2"] {
        app.preferences.agents.push(agents::AgentConfig {
            id: id.into(),
            kind: agents::Kind::Api,
            base_url: "http://localhost:11434/v1".into(),
            model: "m".into(),
            ..Default::default()
        });
    }
    app
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_agent_started_last_connects_at_start_once_the_agents_are_known() {
    let ctx = crate::fonts::test_context();
    let mut app = app_with_endpoints();
    // Off by default: a launch starts nothing and leaves the panel closed.
    begin(&mut app);
    poll(&mut app, &ctx);
    assert!(!app.agent_chat.open && app.agent_chat.backend.is_none() && app.agent_chat.detecting.is_none());

    app.preferences.agent_connect_at_start = true;
    app.preferences.agent_chat_open_at_start = true;
    app.preferences.agent_last = "api-2".into();
    begin(&mut app);
    assert!(app.agent_chat.open);
    // Nothing waits for discovery: the agent starts when it is in, in whichever tab is shown.
    let (found, detecting) = channel();
    app.agent_chat.detecting = Some(detecting);
    poll(&mut app, &ctx);
    assert!(app.agent_chat.backend.is_none());
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    found.send(discover::Detection::default()).unwrap();
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.agent_id.as_deref(), Some("api-2"), "the agent started last, not the default");
    assert_eq!(app.agent_chat.state(), State::Starting);
    assert!(app.agent_chat.backend.is_some());
    // A design opened over the launch's blank one keeps the agent: nothing was asked yet.
    crate::documents::adopt(&mut app, solidcraft_engine_app::session());
    assert!(app.agent_chat.backend.is_some() && app.agent_chat.items.is_empty());
    assert_eq!(app.docs.count(), 2);
    // Once per launch.
    disconnect(&mut app);
    poll(&mut app, &ctx);
    assert!(app.agent_chat.backend.is_none());
    // Connecting another agent makes it the one started last.
    app.agent_chat.agent_id = Some("api-1".into());
    connect(&mut app, &ctx);
    assert_eq!(app.preferences.agent_last, "api-1");
    assert!(status(&app)["lastAgent"] == "api-1" && status(&app)["connectAtStart"] == true);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_connection_that_never_gets_ready_says_connection_failed_and_offers_retry() {
    let ctx = crate::fonts::test_context();
    // The agent started last is gone: the chat says so, and no other agent starts by itself.
    let mut app = app_with_endpoints();
    app.preferences.agent_connect_at_start = true;
    app.preferences.agent_last = "claude".into();
    app.agent_chat.detection = Some(discover::Detection::default());
    begin(&mut app);
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.state(), State::Failed);
    assert!(app.agent_chat.backend.is_none() && app.agent_chat.agent_id.is_none());
    assert!(matches!(app.agent_chat.items.last(), Some(Item::Notice { text, error: true, .. }) if text.contains("claude")));
    assert!(!State::Failed.running(), "the Connect button reads Retry, not Stop");
    assert_eq!(status(&app)["state"], "failed");

    // An agent that cannot start.
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.preferences.agents.push(agents::AgentConfig { id: "custom-1".into(), command: "solidcraft-no-such-agent-7009".into(), ..Default::default() });
    connect(&mut app, &ctx);
    assert_eq!(app.agent_chat.state(), State::Failed);
    assert!(app.preferences.agent_last.is_empty(), "only an agent that started is remembered");

    // A found agent that failed its version check (#9034): the picker says it doesn't start, and
    // connecting says why and how to install it again, besides the system's own message.
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let reason = "This version of opencode.exe is not compatible with the version of Windows you're running.";
    app.agent_chat.detection = Some(discover::Detection {
        found: vec![discover::Found {
            id: "opencode",
            name: "OpenCode",
            argv: vec!["solidcraft-no-such-agent-9034".into(), "acp".into()],
            version: None,
            login: discover::Login::Unknown,
            problem: Some(reason.into()),
            install: "npm install -g opencode-ai",
        }],
        ..Default::default()
    });
    let entry = agents::current(&app).unwrap();
    assert!(entry.detail().contains(reason), "{}", entry.detail());
    connect(&mut app, &ctx);
    assert_eq!(app.agent_chat.state(), State::Failed);
    let told = |needle: &str| app.agent_chat.items.iter().any(|i| matches!(i, Item::Notice { text, error: true, .. } if text.contains(needle)));
    assert!(told(reason) && told("npm install -g opencode-ai") && told("OpenCode"), "{:?}", app.agent_chat.items);
    assert_eq!(status(&app)["agents"][0]["problem"], reason);
    // One that answered has nothing to say.
    let mut fine = entry.clone();
    fine.problem = None;
    assert_eq!(fine.problem_hint(), None);

    // No agent at all: the picker opens on what to install.
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.detection = Some(discover::Detection::default());
    connect(&mut app, &ctx);
    assert_eq!((app.agent_chat.state(), app.agent_chat.picking), (State::Failed, Some(true)));

    // An agent that ends while starting failed to connect; one that ends later stopped.
    let mut c = chat();
    c.state = Some(State::Starting);
    c.on_event(Event::Error("initialize failed".into()));
    c.on_event(Event::Exited { tail: Vec::new() });
    assert_eq!(c.state(), State::Failed);
    let mut c = chat();
    c.on_event(Event::Exited { tail: Vec::new() });
    assert_eq!(c.state(), State::Exited);
}

#[test]
fn assistant_click_and_shortcut_toggle_the_same_panel_without_a_connection() {
    let mut h = crate::scenario::Harness::new();
    h.frames(3);
    assert_eq!(assistant_mark(&h.app), AssistantMark::Quiet);
    assert!(solidcraft_ui_registry::handle_at("toolbar:ai").is_none());
    h.step(&json!({"click":{"handle":"titlebar:assistant"}})).unwrap();
    assert!(h.app.agent_chat.open);
    h.step(&json!({"key":"A", "shift":true,"cmd":true})).unwrap();
    assert!(!h.app.agent_chat.open);
    assert!(h.app.agent_chat.backend.is_none());
}

/// A long message scrolls inside its box: the buttons under the box stay in the window (#2224).
/// Measured against the panel's bottom once the agents on this machine have been looked for:
/// what that finds (and the status it reports) arrives in its own time and may change what is
/// around the panel, which is not what this checks.
#[test]
fn a_long_message_keeps_the_buttons_in_the_window() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.resize", json!({"width": 1600.0, "height": 1000.0}));
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(8);
    let began = std::time::Instant::now();
    while h.app.agent_chat.detecting.is_some() && began.elapsed() < std::time::Duration::from_secs(30) {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.frames(4);
    let bottom = |h: &crate::scenario::Harness| f64::from(h.app.agent_chat.panel_rect.map(|r| r.bottom()).expect("the panel is drawn"));
    let resting: Vec<_> = ["Send", "Attach view"]
        .into_iter()
        .map(|name| {
            let [_, y] = h.widget(name).unwrap_or_else(|| panic!("{name} is drawn"));
            (name, bottom(&h) - y)
        })
        .collect();
    h.app.agent_chat.input = "Please make the plate thicker and then add a fillet on every outside edge.\n".repeat(60);
    h.frames(8);
    let window = 1000.0;
    for (name, rest) in resting {
        let [_, y] = h.widget(name).unwrap_or_else(|| panic!("{name} is drawn"));
        assert!(y < window, "{name} is at {y}, below the window's bottom at {window}");
        // The box is pinned to the bottom and grows upwards: the buttons stay where they were
        // above the panel's bottom.
        let above = bottom(&h) - y;
        assert!((above - rest).abs() < 1.0, "{name} moved from {rest} to {above} above the panel's bottom");
    }
}

fn test_png(colour: [u8; 4], width: u32) -> Vec<u8> {
    let mut png = Vec::new();
    let image = image::RgbaImage::from_pixel(width, 4, image::Rgba(colour));
    image::DynamicImage::ImageRgba8(image).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).expect("a PNG");
    png
}

/// A message's pictures show as thumbnails; a click opens the viewer on that one, where Next, the
/// arrow keys and Esc work (#2224). A message whose picture is not taken yet keeps a plain caption.
#[test]
fn a_messages_pictures_open_in_a_viewer() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.app.agent_chat.items.push(Item::User {
        text: "waiting".into(),
        image: true,
        pictures: Vec::new(),
        files: Vec::new(),
        context: Context::default(),
        quotes: Vec::new(),
    });
    h.frames(3);
    let [x, y] = h.widget("View attached").expect("the plain caption is drawn");
    h.call("ui.click", json!({"x": x, "y": y}));
    h.frames(3);
    assert!(h.app.agent_chat.gallery.is_none(), "no picture yet: nothing opens");

    h.app.agent_chat.items.clear();
    let pictures = vec![Picture::new(test_png([200, 30, 30, 255], 8), "first view"), Picture::new(test_png([30, 30, 200, 255], 16), "")];
    let ours = pictures.clone();
    h.app.agent_chat.items.push(Item::User {
        text: "look".into(),
        image: true,
        pictures,
        files: Vec::new(),
        context: Context::default(),
        quotes: Vec::new(),
    });
    h.frames(2);
    // Decoded in the background: let both finish before looking for thumbnails.
    for picture in &ours {
        assert!(until_decoded(&mut h, picture), "the picture was decoded");
    }
    assert!(h.widget("View attached").is_none(), "thumbnails replace the caption");
    let point = |name: &str| {
        let p = solidcraft_ui_registry::handle_at(name).unwrap_or_else(|| panic!("{name} is drawn"));
        json!({"x": p.x, "y": p.y})
    };
    // Hovering is not clicking.
    let second = point("agent_chat:picture:0:1");
    h.call("ui.move", second.clone());
    h.frames(3);
    assert!(h.app.agent_chat.gallery.is_none());
    h.call("ui.click", second);
    h.frames(4);
    assert_eq!(h.app.agent_chat.gallery.as_ref().map(|g| g.at), Some(1), "the click opens the viewer on that picture");
    assert!(solidcraft_ui_registry::rect_of("agent_chat:gallery_picture").is_some(), "the picture is drawn big");
    // Next wraps round; the arrow keys step too.
    let next = point("agent_chat:gallery_next");
    h.call("ui.click", next);
    h.frames(3);
    assert_eq!(h.app.agent_chat.gallery.as_ref().map(|g| g.at), Some(0));
    h.call("ui.key", json!({"key": "ArrowRight"}));
    h.frames(3);
    assert_eq!(h.app.agent_chat.gallery.as_ref().map(|g| g.at), Some(1));
    let state = h.call("ui.agent_chat", json!({}));
    assert_eq!(state["result"]["items"][0]["pictures"], 2);
    h.call("ui.key", json!({"key": "Escape"}));
    h.frames(3);
    assert!(h.app.agent_chat.gallery.is_none(), "Esc closes the viewer");
    // New chat closes it with the conversation.
    h.app.agent_chat.gallery = Some(Gallery { pictures: vec![Picture::new(test_png([0, 0, 0, 255], 4), "")], at: 0 });
    super::new_chat(&mut h.app);
    assert!(h.app.agent_chat.gallery.is_none());
}

/// A message's picture is kept on exactly the message it was taken for: not an earlier one that
/// also wanted a picture, not one that has it already, and nothing that isn't such a message.
#[test]
fn the_picture_goes_to_the_message_it_was_taken_for() {
    let mut chat = AgentChat::default();
    chat.push(Item::User {
        text: "no picture".into(),
        image: false,
        pictures: Vec::new(),
        files: Vec::new(),
        context: Context::default(),
        quotes: Vec::new(),
    });
    chat.push(Item::User {
        text: "first".into(),
        image: true,
        pictures: vec![Picture::new(vec![1], "")],
        files: Vec::new(),
        context: Context::default(),
        quotes: Vec::new(),
    });
    chat.push(Item::User {
        text: "second".into(),
        image: true,
        pictures: Vec::new(),
        files: Vec::new(),
        context: Context::default(),
        quotes: Vec::new(),
    });
    chat.push(Item::User {
        text: "third".into(),
        image: true,
        pictures: Vec::new(),
        files: Vec::new(),
        context: Context::default(),
        quotes: Vec::new(),
    });
    let sizes = |chat: &AgentChat| -> Vec<usize> {
        chat.items
            .iter()
            .filter_map(|i| match i {
                Item::User { pictures, .. } => Some(pictures.iter().map(|p| p.bytes.len()).sum()),
                _ => None,
            })
            .collect()
    };
    // The picture of the third message goes to the third, though the second still waits for one.
    chat.keep_picture(Some(3), vec![2, 3]);
    assert_eq!(sizes(&chat), [0, 1, 0, 2]);
    // The same message again (it was sent again): nothing is added, nor moved to an older message.
    chat.keep_picture(Some(3), vec![9; 5]);
    assert_eq!(sizes(&chat), [0, 1, 0, 2]);
    // A message that did not want one, no message, or a place that is gone.
    chat.keep_picture(Some(0), vec![1]);
    chat.keep_picture(None, vec![1]);
    chat.keep_picture(Some(99), vec![1]);
    assert_eq!(sizes(&chat), [0, 1, 0, 2]);
    chat.keep_picture(Some(2), vec![0; super::MAX_PICTURE_BYTES + 1]);
    assert_eq!(sizes(&chat), [0, 1, 0, 2], "an oversized picture is not kept");
}

/// A message sent again after a sign-in is still the message it was: its turn points at its own
/// place in the conversation, so its picture is kept there, once, and never on an older message that
/// wanted one (#2224 review). The picture itself can't be drawn without a renderer in a test, so the
/// place a turn is started for is what is checked.
#[test]
fn a_message_sent_again_after_sign_in_stays_the_message_it_was() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.images = true;
    // An older message that wanted a picture and has none.
    app.agent_chat.push(Item::User {
        text: "older".into(),
        image: true,
        pictures: Vec::new(),
        files: Vec::new(),
        context: Context::default(),
        quotes: Vec::new(),
    });
    app.agent_chat.attach_view = true;
    send(&mut app, &ctx, "the new one".into());
    let place = app.agent_chat.items.len() - 1;
    assert_eq!(app.agent_chat.last, Some(("the new one".into(), true, Some(place), Vec::new(), "the new one".into())), "the turn knows its message");
    // The agent asked for a sign-in; after it the message goes again, as it is done on a sign-in.
    ended(&script, "");
    poll(&mut app, &ctx);
    app.agent_chat.queued = app.agent_chat.last.take();
    script.report(Event::Ready { agent: "fake".into(), images: true });
    poll(&mut app, &ctx);
    assert_eq!(
        app.agent_chat.last,
        Some(("the new one".into(), true, Some(place), Vec::new(), "the new one".into())),
        "sent again, still for the same message"
    );
    assert_eq!(app.agent_chat.items.iter().filter(|i| matches!(i, Item::User { .. })).count(), 2, "not a new message");
    // Its picture goes there, once; the older message gets none.
    app.agent_chat.keep_picture(Some(place), test_png([1, 2, 3, 255], 4));
    app.agent_chat.keep_picture(Some(place), test_png([1, 2, 3, 255], 4));
    let counts: Vec<usize> =
        app.agent_chat.items.iter().filter_map(|i| if let Item::User { pictures, .. } = i { Some(pictures.len()) } else { None }).collect();
    assert_eq!(counts, [0, 1]);
}

/// The picture viewer opens over the chat's own window too, not only over the docked panel (#1745).
#[test]
fn the_viewer_opens_in_the_popped_out_window() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.app.preferences.agent_chat_popped = true;
    h.app.agent_chat.items.push(Item::User {
        text: "look".into(),
        image: true,
        pictures: vec![Picture::new(test_png([200, 30, 30, 255], 8), "first view")],
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    h.frames(2);
    let Item::User { pictures, .. } = &h.app.agent_chat.items[0] else { panic!("the message") };
    let first = pictures[0].clone();
    assert!(until_decoded(&mut h, &first), "the picture was decoded");
    let at = solidcraft_ui_registry::handle_at("agent_chat:picture:0:0").expect("the thumbnail is drawn in the window");
    h.call("ui.click", json!({"x": at.x, "y": at.y}));
    h.frames(4);
    assert!(h.app.agent_chat.gallery.is_some(), "the click opened the viewer");
    assert!(solidcraft_ui_registry::rect_of("agent_chat:gallery_picture").is_some(), "and it is drawn");
}

// ---- Pick context (#2286) ----

/// Put `sels` into the open picker's inputs the way clicks would: each in the input that takes it.
fn pick_into_dialog(app: &mut SolveApp, sels: &[solidcraft_engine::Sel]) {
    use solidcraft_engine::Sel;
    let mut d = app.dialog.take().expect("the picker is open");
    for sel in sels {
        d.active = match sel {
            Sel::Face { .. } | Sel::Edge { .. } | Sel::Vertex { .. } => 0,
            Sel::Feature { .. } => 1,
            _ => 2,
        };
        d.pick(&app.session, sel.clone());
    }
    app.dialog = Some(d);
}

/// Pick context opens the picker with Elements, Features and Bodies; OK puts a pill into the message
/// box, at the caret; Cancel, and OK with nothing picked, add nothing.
#[test]
fn the_picker_puts_a_pill_into_the_text_where_the_caret_is() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    let sels = box_selection(&mut h.app);
    h.app.agent_chat.input = "make to match".into();
    h.frames(3);
    let [x, y] = h.widget("Pick context").expect("the button is there");
    h.call("ui.click", json!({"x": x, "y": y}));
    h.frames(3);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::ChatContext)), "the picker opened");
    assert_eq!(h.app.dialog.as_ref().map(|d| d.inputs.iter().map(|i| i.label).collect::<Vec<_>>()), Some(vec!["Elements", "Features", "Bodies"]));
    pick_into_dialog(&mut h.app, &sels);
    h.frames(3);
    let [x, y] = h.widget("OK").expect("OK is offered");
    h.call("ui.click", json!({"x": x, "y": y}));
    h.frames(4);
    assert!(h.app.dialog.is_none(), "OK closed the picker");
    assert_eq!(h.app.agent_chat.pills.len(), 1);
    let pill = &h.app.agent_chat.pills[0];
    assert_eq!(pill.context.items.len(), 4);
    assert_eq!(pill.label, "1 face + 1 edge + 1 feature + 1 body");
    let text = h.app.agent_chat.input.clone();
    assert_eq!(text, format!("make to match {} ", pills::marker(pill.id, &pill.label)), "at the end: nothing was typed after it");
    // Cancel adds nothing, and nor does OK with nothing picked.
    start_pick(&mut h.app, Some(0));
    pick_into_dialog(&mut h.app, &sels[3..]);
    crate::dialogs::cancel(&mut h.app);
    assert!(h.app.dialog.is_none() && h.app.agent_chat.pills.len() == 1);
    start_pick(&mut h.app, Some(0));
    let d = h.app.dialog.take().expect("the picker");
    pick_done(&mut h.app, &d).expect("OK");
    assert_eq!(h.app.agent_chat.pills.len(), 1);
    assert_eq!(h.app.agent_chat.input, text);
    // The control channel opens it too, with a place in the box, and reports the pills.
    let reply = h.call("ui.agent_chat", json!({"pick": true, "pick_at": 4}));
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::ChatContext)));
    assert_eq!(reply["result"]["pills"].as_array().map(Vec::len), Some(1));
    // `picked` still lists what the box carries, one item after another, as before the pills.
    let items: Vec<Value> =
        h.app.agent_chat.pills.iter().flat_map(|p| &p.context.items).map(|i| json!({"label": i.label, "detail": i.detail})).collect();
    assert!(!items.is_empty());
    assert_eq!(reply["result"]["picked"], Value::Array(items));
    assert_eq!(h.app.agent_chat.pick_at, Some(4));
    crate::dialogs::cancel(&mut h.app);
    // While another dialog is open, the button does nothing.
    h.app.start("solid.box");
    let before = h.app.dialog.is_some();
    start_pick(&mut h.app, None);
    assert!(before && !matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::ChatContext)));
}

/// Make a pick of `sels` and put its pill at character `at` of the box.
fn pick_pill(app: &mut SolveApp, at: usize, sels: &[solidcraft_engine::Sel]) {
    start_pick(app, Some(at));
    pick_into_dialog(app, sels);
    let d = app.dialog.take().expect("the picker");
    pick_done(app, &d).expect("OK");
}

/// A pick goes to the agent where it was made: the marks in the text are numbered in reading order
/// whichever was picked first, and the groups follow the message under the same numbers, with what
/// an attached selection adds listed apart.
#[test]
fn picks_reach_the_agent_at_the_place_they_were_made() {
    let (mut app, script, ctx) = app_with_script();
    let sels = box_selection(&mut app);
    app.agent_chat.input = "make  match ".into();
    // The body is picked first and goes at the end; the face picked second goes in front of it.
    pick_pill(&mut app, 12, &sels[3..]);
    pick_pill(&mut app, 5, &sels[..1]);
    assert_eq!(app.agent_chat.pills.len(), 2);
    app.session.selection = vec![sels[1].clone()];
    *app.agent_chat.attach_selection = true;
    let text = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, text);
    let prompt = script.calls().pop().expect("a prompt");
    assert!(prompt.starts_with("prompt: make «1: Flat face"), "the face picked second stands first and is 1: {prompt}");
    assert!(prompt.contains(" match «2: Body1» \n\n[Selected"), "the body's mark follows 'match': {prompt}");
    let block = &prompt[prompt.find("[Selected in SolidCraft").expect("the block")..];
    assert!(block.contains("stands for the numbered group below"), "{block}");
    let g1 = block.find("\n«1: ").expect("group 1");
    let g2 = block.find("\n«2: Body1»\nBodies:\n- Body1").expect("group 2");
    let rest = block.find("Selected as well, not placed in the message:").expect("the selection that is not placed");
    assert!(g1 < g2 && g2 < rest, "{block}");
    assert!(block.contains("Elements:") && block[rest..].contains("Elements:"), "{block}");
    let Some(Item::User { text, context, .. }) = app.agent_chat.items.last() else { panic!("a sent message") };
    assert!(text.contains("«1: ") && text.contains("«2: Body1»"), "{text}");
    assert_eq!(context.groups.iter().map(|(n, _)| *n).collect::<Vec<_>>(), vec![1, 2]);
    assert!(app.agent_chat.pills.is_empty(), "nothing is left to carry");
    // The next message carries nothing of it.
    ended(&script, "");
    poll(&mut app, &ctx);
    *app.agent_chat.attach_selection = false;
    send(&mut app, &ctx, "and now?".into());
    assert_eq!(script.calls().pop().as_deref(), Some("prompt: and now?"));
}

/// A pill whose mark was taken out of the text is not sent; a mark nobody picked is plain text.
#[test]
fn a_deleted_mark_drops_its_pick() {
    let (mut app, script, ctx) = app_with_script();
    let sels = box_selection(&mut app);
    pick_pill(&mut app, 0, &sels[3..]);
    pick_pill(&mut app, 0, &sels[2..3]);
    // Take the first pick's mark out and type one that stands for nothing.
    let first = pills::spans(&app.agent_chat.input)
        .into_iter()
        .find(|s| app.agent_chat.pills.iter().any(|p| p.id == s.id && p.context.items.iter().any(|i| i.kind == context::Kind::Body)))
        .expect("the body's mark");
    let text = pills::remove(&app.agent_chat.input, first.start, first.end) + " «9: nothing»";
    send(&mut app, &ctx, text);
    let prompt = script.calls().pop().expect("a prompt");
    assert!(prompt.contains("1 item(s)") && !prompt.contains("- Body1") && prompt.contains("‹9: nothing›") && !prompt.contains("«9:"), "{prompt}");
    let Some(Item::User { context, .. }) = app.agent_chat.items.last() else { panic!("a sent message") };
    assert_eq!(context.items.len(), 1);
}

/// The agent replaced the design: the pills stood for the old one's geometry, so they and their
/// marks leave the box, and the words around them stay.
#[test]
fn replacing_the_design_takes_the_pills_out_of_the_box() {
    let (mut app, _script, _ctx) = app_with_script();
    let sels = box_selection(&mut app);
    app.agent_chat.input = "make  round".into();
    pick_pill(&mut app, 5, &sels[3..]);
    assert_eq!(app.agent_chat.pills.len(), 1);
    continue_in_document(&mut app);
    assert!(app.agent_chat.pills.is_empty());
    assert_eq!(app.agent_chat.input, "make  round");
}

/// Queued messages that go as one prompt keep their picks apart: the second message's marks follow
/// the first one's numbers.
#[test]
fn queued_messages_number_their_picks_on() {
    let (mut app, script, ctx) = app_with_script();
    let sels = box_selection(&mut app);
    app.agent_chat.state = Some(State::Busy);
    for pick in [&sels[3..], &sels[2..3]] {
        app.agent_chat.input = "see ".into();
        pick_pill(&mut app, 4, pick);
        let text = std::mem::take(&mut app.agent_chat.input);
        send(&mut app, &ctx, text);
    }
    assert_eq!(app.agent_chat.pending.len(), 2);
    app.agent_chat.state = Some(State::Ready);
    send_queue(&mut app, &ctx, false);
    let prompt = script.calls().pop().expect("a prompt");
    assert!(prompt.starts_with("prompt: see «1: Body1» \n\nsee «2: "), "the second message's mark follows the first one's number: {prompt}");
    assert!(prompt.contains("\n«1: Body1»\nBodies:\n- Body1") && prompt.contains("\n«2: "), "{prompt}");
}

/// Backspace right after a pill takes it whole; Delete right before one does too.
#[test]
fn backspace_and_delete_take_a_pill_whole() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    let sels = box_selection(&mut h.app);
    h.app.agent_chat.input = "a b".into();
    pick_pill(&mut h.app, 2, &sels[3..]);
    h.frames(3);
    let marker_end = pills::spans(&h.app.agent_chat.input)[0].end;
    place_caret_for_test(&mut h, marker_end);
    h.step(&json!({"key": "Backspace"})).expect("key");
    h.frames(2);
    assert!(pills::spans(&h.app.agent_chat.input).is_empty(), "the whole mark went: {:?}", h.app.agent_chat.input);
    assert_eq!(h.app.agent_chat.input, "a  b", "only the mark went: {:?}", h.app.agent_chat.input);
    // Delete from in front of a fresh one.
    h.app.agent_chat.input = "a b".into();
    h.app.agent_chat.pills.clear();
    pick_pill(&mut h.app, 2, &sels[3..]);
    h.frames(3);
    let start = pills::spans(&h.app.agent_chat.input)[0].start;
    place_caret_for_test(&mut h, start);
    h.step(&json!({"key": "Delete"})).expect("key");
    h.frames(2);
    assert!(pills::spans(&h.app.agent_chat.input).is_empty(), "{:?}", h.app.agent_chat.input);
}

/// The word-delete key (Alt+Backspace) next to a pill takes it whole too, not a part of its mark.
#[test]
fn a_word_delete_next_to_a_pill_takes_it_whole() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    let sels = box_selection(&mut h.app);
    h.app.agent_chat.input = "a ".into();
    pick_pill(&mut h.app, 2, &sels[3..]);
    h.frames(3);
    let end = pills::spans(&h.app.agent_chat.input)[0].end;
    place_caret_for_test(&mut h, end);
    h.step(&json!({"key": "Backspace", "alt": true})).expect("key");
    h.frames(2);
    assert!(!h.app.agent_chat.input.contains(pills::OPEN) && !h.app.agent_chat.input.contains(pills::CLOSE), "{:?}", h.app.agent_chat.input);
}

/// A pick made with the caret inside an earlier pill goes after it and leaves it whole.
#[test]
fn a_pick_made_inside_a_pill_does_not_break_it() {
    let (mut app, script, ctx) = app_with_script();
    let sels = box_selection(&mut app);
    app.agent_chat.input = "see ".into();
    pick_pill(&mut app, 4, &sels[3..]);
    let first = pills::spans(&app.agent_chat.input)[0].clone();
    pick_pill(&mut app, first.start + 3, &sels[2..3]);
    let spans = pills::spans(&app.agent_chat.input);
    assert_eq!(spans.len(), 2, "both marks are whole: {:?}", app.agent_chat.input);
    assert!(spans[0].end <= spans[1].start);
    let text = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, text);
    let prompt = script.calls().pop().expect("a prompt");
    assert!(prompt.contains("«1: Body1»\nBodies:") && prompt.contains("«2: "), "both picks arrive: {prompt}");
}

/// What is picked and also selected is listed once, under the pick.
#[test]
fn a_picked_thing_that_is_also_selected_is_listed_once() {
    let (mut app, script, ctx) = app_with_script();
    let sels = box_selection(&mut app);
    pick_pill(&mut app, 0, &sels[3..]);
    app.session.selection = vec![sels[3].clone(), sels[1].clone()];
    *app.agent_chat.attach_selection = true;
    let text = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, text);
    let prompt = script.calls().pop().expect("a prompt");
    assert_eq!(prompt.matches("- Body1").count(), 1, "{prompt}");
    assert!(prompt.contains("2 item(s)") && prompt.contains("not placed in the message"), "the edge is the only one not placed: {prompt}");
}

/// A face picked as a pill and selected again at another point is still one face: it is listed
/// once, under its pill.
#[test]
fn a_face_picked_and_selected_at_another_point_is_listed_once() {
    use solidcraft_engine::Sel;
    let (mut app, _script, ctx) = app_with_script();
    let sels = box_selection(&mut app);
    let Sel::Face { body, index, point } = sels[0].clone() else { panic!("a face") };
    let elsewhere = Sel::Face { body, index, point: cad_values::Vec3::new(point.x + 1.0, point.y + 1.0, point.z) };
    app.agent_chat.state = Some(State::Busy);
    app.agent_chat.input = "see ".into();
    pick_pill(&mut app, 4, &sels[..1]);
    app.session.selection = vec![elsewhere];
    *app.agent_chat.attach_selection = true;
    let text = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, text);
    let queued = app.agent_chat.pending.last().expect("queued");
    let faces: Vec<_> = queued.context.items.iter().filter(|i| i.kind == context::Kind::Element).map(|i| (i.group, i.attached)).collect();
    assert_eq!(faces, [(1, true)], "one face, under its pill, attached too");
}

/// A pick that was also selected with Attach selection on is one item under its pill; taking the
/// pill out of the queued message keeps it, once, as not placed: it was attached too.
#[test]
fn a_pick_that_was_also_attached_stays_once_when_its_pill_is_taken_out() {
    let (mut app, _script, ctx) = app_with_script();
    let sels = box_selection(&mut app);
    app.agent_chat.state = Some(State::Busy);
    app.agent_chat.input = "see ".into();
    pick_pill(&mut app, 4, &sels[3..]);
    app.session.selection = vec![sels[3].clone()];
    *app.agent_chat.attach_selection = true;
    let text = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, text);
    let bodies = |p: &Pending| p.context.items.iter().filter(|i| i.kind == context::Kind::Body).map(|i| i.group).collect::<Vec<_>>();
    let queued = app.agent_chat.pending.last_mut().expect("queued");
    assert_eq!(bodies(queued), [1], "listed once, under the pill");
    queued.text = "see".into();
    queued.regroup();
    assert_eq!(bodies(queued), [0], "kept once, as not placed");
}

/// A mark pasted from an earlier message stands for nothing: it is sent as plain brackets, so it is
/// not read as one of the numbered groups.
#[test]
fn a_pasted_mark_is_not_read_as_a_group() {
    let (mut app, script, ctx) = app_with_script();
    let sels = box_selection(&mut app);
    // Numbers keep counting up across a session, so a mark from an earlier message (they are
    // numbered from 1 when sent) is never the number of a pick being made.
    app.agent_chat.next_pill = 4;
    app.agent_chat.input = "old «1: Plate · 3 faces» new ".into();
    pick_pill(&mut app, 29, &sels[3..]);
    let text = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, text);
    let prompt = script.calls().pop().expect("a prompt");
    assert!(prompt.starts_with("prompt: old ‹1: Plate · 3 faces› new «1: Body1»"), "{prompt}");
    assert_eq!(prompt.matches("«1: Body1»").count(), 2, "the mark in the text and its group, and no other: {prompt}");
    assert!(!prompt.contains("«1: Plate"), "{prompt}");
}

/// With no room in the queue the words and their picks stay in the box; nothing is lost.
#[test]
fn a_full_queue_keeps_the_words_and_their_picks() {
    let (mut app, _script, ctx) = app_with_script();
    let sels = box_selection(&mut app);
    app.agent_chat.state = Some(State::Busy);
    app.agent_chat.pending = (0..MAX_PENDING)
        .map(|_| Pending {
            text: "x".into(),
            image: false,
            context: Context::default(),
            files: Vec::new(),
            quotes: Vec::new(),
            request: None,
            from_control: false,
            control_tab: None,
        })
        .collect();
    app.agent_chat.input = "see ".into();
    pick_pill(&mut app, 4, &sels[3..]);
    let text = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, text.clone());
    assert_eq!(app.agent_chat.pending.len(), MAX_PENDING, "nothing was added");
    assert_eq!(app.agent_chat.input, text, "the words are back in the box");
    assert_eq!(app.agent_chat.pills.len(), 1, "and so is the pick");
}

/// Sending text through the control channel does not take the picks of what is in the box.
#[test]
fn a_message_sent_from_elsewhere_leaves_the_boxs_picks() {
    let (mut app, _script, ctx) = app_with_script();
    let sels = box_selection(&mut app);
    app.agent_chat.input = "draft ".into();
    pick_pill(&mut app, 6, &sels[3..]);
    send(&mut app, &ctx, "something else".into());
    assert_eq!(app.agent_chat.pills.len(), 1, "the box still has its mark and its pick");
    assert!(pills::spans(&app.agent_chat.input).len() == 1);
}

/// `@` while another tool's dialog is open is only a character: the picker cannot open.
#[test]
fn an_at_sign_stays_while_another_dialog_is_open() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.app.start("solid.box");
    assert!(h.app.dialog.is_some());
    h.app.agent_chat.input = "5 ".into();
    h.app.agent_chat.caret_to = Some(2);
    h.frames(3);
    h.step(&json!({"text": "@"})).expect("typed");
    h.frames(3);
    assert_eq!(h.app.agent_chat.input, "5 @", "the @ is kept");
}

/// The group headers use the same safe mark as the text, and a group whose items were all past the
/// limit says so instead of standing empty.
#[test]
fn the_group_headers_are_safe_and_never_empty() {
    let (mut app, _script, _ctx) = app_with_script();
    let sels = box_selection(&mut app);
    let mut context = context::describe(&mut app.session, &sels[3..]).in_group(1, "bad » name\nnext");
    context.groups.push((2, "Gone".into()));
    let block = context.prompt_block();
    assert!(block.contains("\n«1: bad name next»\nBodies:"), "{block}");
    assert!(block.contains("\n«2: Gone»\n(none listed: past the limit)"), "{block}");
    assert!(!block.contains("bad »"), "{block}");
}

/// Put the caret of the message box at a character in a test harness and give the box the focus.
fn place_caret_for_test(h: &mut crate::scenario::Harness, at: usize) {
    h.app.agent_chat.caret_to = Some(at);
    h.frames(3);
}

/// Typing `@` where a word starts opens the picker and leaves no `@` in the text; inside a word
/// (an address) it is just a character.
#[test]
fn typing_an_at_sign_opens_the_picker_where_it_was_typed() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.app.agent_chat.input = "match ".into();
    h.app.agent_chat.caret_to = Some(6);
    h.frames(3);
    h.step(&json!({"text": "@"})).expect("typed");
    h.frames(3);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::ChatContext)), "the picker opened");
    assert_eq!(h.app.agent_chat.input, "match ", "the @ is not left in the text");
    assert_eq!(h.app.agent_chat.pick_at, Some(6));
    crate::dialogs::cancel(&mut h.app);
    h.app.agent_chat.input = "mail me".into();
    h.app.agent_chat.caret_to = Some(4);
    h.frames(3);
    h.step(&json!({"text": "@"})).expect("typed");
    h.frames(3);
    assert!(h.app.dialog.is_none(), "inside a word it is just a character");
    assert_eq!(h.app.agent_chat.input, "mail@ me");
}

/// Two clicks on two rims are two things (the chat counts and describes what was clicked). The
/// cylinder is a circle drawn as two half arcs, extruded: one wall, each rim one closed edge.
#[test]
fn a_rim_clicked_once_is_one_item_not_its_pieces() {
    use solidcraft_engine::Sel;
    let (mut app, script, ctx) = app_with_script();
    app.run("sketch.create", json!({"plane": "XY"})).expect("a sketch");
    app.run("sketch.arc.three_point", json!({"start": [10, 0], "end": [-10, 0], "through": [0, 10]})).expect("an arc");
    app.run("sketch.arc.three_point", json!({"start": [-10, 0], "end": [10, 0], "through": [0, -10]})).expect("an arc");
    app.run("sketch.finish", json!({})).expect("the sketch");
    app.run("solid.extrude", json!({"distance": 20})).expect("a cylinder");
    let (name, top, bottom, mid_top, mid_bottom) = {
        let st = crate::open_meshing::session_world(&app.session);
        let body = &st.bodies[0];
        let mesh = body.mesh();
        let rim_at = |z: f64| mesh.edges.iter().position(|e| e.len() > 3 && e.iter().all(|p| (p.z - z).abs() < 1e-6)).expect("a rim");
        let (top, bottom) = (rim_at(20.0), rim_at(0.0));
        (body.name.clone(), top, bottom, crate::viewport::polyline_mid(&mesh.edges[top]), crate::viewport::polyline_mid(&mesh.edges[bottom]))
    };
    crate::viewport::select(&mut app, Some(Sel::Edge { body: name.clone(), index: top, point: mid_top }), false, false);
    crate::viewport::select(&mut app, Some(Sel::Edge { body: name, index: bottom, point: mid_bottom }), true, false);
    assert_eq!(app.session.selection.len(), 2, "two clicks selected the two rims");
    assert_eq!(selected_count(&mut app), 2, "the checkbox counts the two clicks");

    *app.agent_chat.attach_selection = true;
    send(&mut app, &ctx, "these two rims".into());
    let prompt = script.calls().pop().expect("a prompt");
    assert!(prompt.contains("2 item(s)"), "{prompt}");
    assert!(!prompt.contains("pieces)"), "{prompt}");
    // A rim of radius 10 is about 62.8 mm round (the kernel's own figure), the whole circle.
    assert_eq!(prompt.matches("Edge 62.").count(), 2, "{prompt}");
    let Some(Item::User { context, .. }) = app.agent_chat.items.last() else { panic!("a sent message") };
    assert_eq!(context.items.len(), 2);
    assert_eq!(context.total(), 2);
    // The detail names the index the tools take.
    let indices = [top, bottom].map(|i| format!("index {i}, "));
    assert!(context.items.iter().zip(&indices).all(|(item, index)| item.detail.contains(index)), "{:?}", context.items);
}

/// The same for a surface the kernel splits at a seam: one click on the cylinder's wall is one item.
#[test]
fn a_split_wall_clicked_once_is_one_item() {
    use solidcraft_engine::Sel;
    let (mut app, script, ctx) = app_with_script();
    app.run("solid.cylinder", json!({"radius": 10, "height": 20})).expect("a cylinder");
    let wall = app.session.execute("model.faces", &json!({"body": "Body1"})).expect("faces")["faces"]
        .as_array()
        .and_then(|faces| faces.iter().find(|f| f["cylinder"]["radius"].is_number()).cloned())
        .expect("the wall");
    let at = &wall["point"];
    let point = cad_values::Vec3::new(at[0].as_f64().unwrap_or(0.0), at[1].as_f64().unwrap_or(0.0), at[2].as_f64().unwrap_or(0.0));
    crate::viewport::select(
        &mut app,
        Some(Sel::Face { body: "Body1".into(), index: wall["index"].as_u64().unwrap_or(0) as usize, point }),
        false,
        false,
    );
    assert!(app.session.has_selection());
    assert_eq!(selected_count(&mut app), 1, "one click, however many patches it selected: {:?}", app.session.selection);
    *app.agent_chat.attach_selection = true;
    send(&mut app, &ctx, "this wall".into());
    let prompt = script.calls().pop().expect("a prompt");
    assert!(prompt.contains("1 item(s)") && prompt.contains("Round face r10"), "{prompt}");
}

/// The chat open over `boxes` boxes, and the picker open with Elements active: the harness and the
/// boxes' feature ids and names, in order.
fn picker_over_boxes(boxes: usize, timeline_left: bool) -> (crate::scenario::Harness, Vec<(u64, String)>) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("view.history_layout", json!({"dock":if timeline_left { "left" } else { "bottom" }})).unwrap();
    h.call("ui.agent_chat", json!({"open": true}));
    for i in 0..boxes {
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": format!("Body{}", i + 1)})).expect("a box");
    }
    let features = h.app.session.doc.features.iter().map(|f| (f.id, f.name.clone())).collect();
    start_pick(&mut h.app, None);
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().map(|d| d.active), Some(0), "the picker opens with Elements active");
    (h, features)
}

fn click_handle(h: &mut crate::scenario::Harness, handle: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
    h.frames(3);
}

/// What the picker's inputs hold: Elements, Features, Bodies.
fn picked(h: &crate::scenario::Harness) -> Vec<Vec<solidcraft_engine::Sel>> {
    h.app.dialog.as_ref().map(|d| d.inputs.iter().map(|i| i.items.clone()).collect()).unwrap_or_default()
}

/// OK makes one pill that holds what is named here, and nothing else.
fn ok_makes_one_pill_of(h: &mut crate::scenario::Harness, kind: context::Kind, label: &str) {
    click_handle(h, "dialog:ok");
    assert!(h.app.dialog.is_none(), "OK closed the picker");
    assert_eq!(h.app.agent_chat.pills.len(), 1);
    let items: Vec<_> = h.app.agent_chat.pills[0].context.items.iter().map(|e| (e.kind, e.label.clone())).collect();
    assert_eq!(items, [(kind, label.to_string())]);
}

/// A step clicked in either History bar goes into Features while Elements is active, and the edit
/// selection is left alone (#11318).
#[test]
fn a_history_step_clicked_while_picking_lands_in_features_and_leaves_the_selection_alone() {
    use solidcraft_engine::Sel;
    for left in [false, true] {
        let (mut h, features) = picker_over_boxes(1, left);
        let (id, name) = features[0].clone();
        let selection = h.app.session.selection.clone();
        click_handle(&mut h, &format!("timeline:{name}"));
        assert_eq!(picked(&h), [vec![], vec![Sel::Feature { id }], vec![]], "left={left}");
        assert_eq!(h.app.dialog.as_ref().map(|d| d.active), Some(1), "Features is the active list now; left={left}");
        assert_eq!(h.app.session.selection, selection, "the edit selection is unchanged; left={left}");
        // A second click takes the step out again (after the double-click time: a double click edits).
        h.frames(30);
        click_handle(&mut h, &format!("timeline:{name}"));
        assert_eq!(picked(&h), [vec![], vec![], vec![]], "a second click takes it out; left={left}");
        assert_eq!(h.app.session.selection, selection, "the edit selection is unchanged; left={left}");
        h.frames(30);
        click_handle(&mut h, &format!("timeline:{name}"));
        ok_makes_one_pill_of(&mut h, context::Kind::Feature, &name);
    }
}

/// The same for a step in the Browser's Features folder, and a body in its Bodies folder goes into
/// Bodies (#11318).
#[test]
fn a_browser_row_clicked_while_picking_lands_in_the_list_that_takes_it() {
    use solidcraft_engine::Sel;
    let (mut h, features) = picker_over_boxes(1, false);
    let (id, name) = features[0].clone();
    h.app.tree.expanded.insert("c0/features".into());
    h.frames(3);
    let selection = h.app.session.selection.clone();
    let row = format!("row:browser-feature:c0:{id}");
    click_handle(&mut h, &row);
    assert_eq!(picked(&h), [vec![], vec![Sel::Feature { id }], vec![]]);
    assert_eq!(h.app.session.selection, selection, "the edit selection is unchanged");
    h.frames(30);
    click_handle(&mut h, &row);
    assert_eq!(picked(&h), [vec![], vec![], vec![]], "a second click takes it out");
    assert_eq!(h.app.session.selection, selection, "the edit selection is unchanged");
    h.frames(30);
    click_handle(&mut h, &row);
    ok_makes_one_pill_of(&mut h, context::Kind::Feature, &name);

    h.app.agent_chat.pills.clear();
    start_pick(&mut h.app, None);
    h.frames(3);
    click_handle(&mut h, "row:Body1");
    assert_eq!(picked(&h), [vec![], vec![], vec![Sel::Body { name: "Body1".into() }]]);
    assert_eq!(h.app.session.selection, selection, "the edit selection is unchanged");
    ok_makes_one_pill_of(&mut h, context::Kind::Body, "Body1");
}

/// The Features field says to click steps, not faces (#11318).
#[test]
fn the_features_field_says_what_to_click() {
    let d = crate::dialogs::Dialog::chat_context();
    let hints: Vec<_> = d.inputs.iter().map(|i| (i.label, crate::dialogs::hint(i))).collect();
    let features = hints.iter().find(|(label, _)| *label == "Features").map(|(_, hint)| *hint).unwrap_or_default();
    assert!(!features.contains("click faces") && features.contains("History"), "{hints:?}");
}

/// The picker lists each picked step under its field, and the × on one takes it out (#11318).
#[test]
fn the_picker_lists_what_was_picked_and_takes_one_out() {
    use solidcraft_engine::Sel;
    let (mut h, features) = picker_over_boxes(2, false);
    click_handle(&mut h, "dialog:Features");
    assert_eq!(h.app.dialog.as_ref().map(|d| d.active), Some(1), "a click on the field makes it active");
    for (_, name) in &features {
        click_handle(&mut h, &format!("timeline:{name}"));
    }
    let ids: Vec<Sel> = features.iter().map(|(id, _)| Sel::Feature { id: *id }).collect();
    assert_eq!(picked(&h).get(1), Some(&ids));
    // Each listed item is a row with a × of its own (`ui_kit::list_row`). The list starts folded,
    // as in every dialog (#3683); the arrow beside the field opens it.
    let rows = || {
        let mut rows: Vec<_> = solidcraft_ui_registry::handles("dialog:list:Features:").into_iter().map(|(name, _)| name).collect();
        rows.sort();
        rows.dedup();
        rows
    };
    assert!(rows().is_empty(), "the list starts folded");
    click_handle(&mut h, "dialog:list_toggle:Features");
    assert_eq!(rows(), ["dialog:list:Features:0:remove", "dialog:list:Features:1:remove"], "one row per picked step");
    assert!(solidcraft_ui_registry::rect_of("dialog:list:Features:1").is_some());
    click_handle(&mut h, "dialog:list:Features:0:remove");
    assert_eq!(picked(&h).get(1).map(Vec::as_slice), ids.get(1..), "the first step was taken out");
    assert_eq!(rows(), ["dialog:list:Features:0:remove"], "one row is left");
}

// ---- Chips: hover and things that are gone (#2286) ----

/// The chip under the pointer lights its target in the model for as long as the pointer is on it.
#[test]
fn hovering_a_chip_lights_what_it_stands_for() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    let sels = box_selection(&mut h.app);
    let context = context::describe(&mut h.app.session, &sels);
    h.app.agent_chat.items.push(Item::User {
        text: "look".into(),
        image: false,
        pictures: Vec::new(),
        context: context.clone(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    h.frames(4);
    assert!(h.app.highlighted().iter().all(|s| !sels.contains(s)), "nothing is lit without the pointer");
    // The feature's chip is the third item.
    let at = solidcraft_ui_registry::handle_at("agent_chat:sent:0:chip:2").expect("the chip is drawn");
    h.call("ui.move", json!({"x": at.x, "y": at.y}));
    h.call("ui.move", json!({"x": at.x + 1.0, "y": at.y}));
    h.frames(3);
    assert!(h.app.highlighted().contains(&sels[2]), "the feature is lit: {:?}", h.app.highlighted());
    assert!(!h.app.highlighted().contains(&sels[3]), "only the chip's own item");
    h.call("ui.move", json!({"x": 5.0, "y": 5.0}));
    h.frames(3);
    assert!(h.app.highlighted().iter().all(|s| !sels.contains(s)), "lit no longer once the pointer is away");
}

/// The pill in a sent message lights what it stands for while the pointer is on it, and the chips
/// below the message are only for what is not in a pill.
#[test]
fn hovering_a_pill_in_a_sent_message_lights_its_group() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    let sels = box_selection(&mut h.app);
    let in_pill = context::describe(&mut h.app.session, &sels[2..3]).in_group(1, "the feature");
    let mut context = in_pill;
    context.merge(context::describe(&mut h.app.session, &sels[3..]));
    let text = format!("check {} against the body", pills::marker(1, "the feature"));
    h.app.agent_chat.items.push(Item::User { text, image: false, pictures: Vec::new(), context, files: Vec::new(), quotes: Vec::new() });
    h.frames(4);
    let at = solidcraft_ui_registry::handle_at("agent_chat:sent:0:pill:1").expect("the pill is drawn in the message");
    h.call("ui.move", json!({"x": at.x, "y": at.y}));
    h.call("ui.move", json!({"x": at.x + 1.0, "y": at.y}));
    h.frames(3);
    assert!(h.app.highlighted().contains(&sels[2]), "the pill's feature is lit: {:?}", h.app.highlighted());
    assert!(!h.app.highlighted().contains(&sels[3]), "only the pill's own group");
    h.call("ui.move", json!({"x": 5.0, "y": 5.0}));
    h.frames(3);
    assert!(h.app.highlighted().iter().all(|s| !sels.contains(s)), "lit no longer once the pointer is away");
    // The feature is in the pill, so it has no chip; the body (from Attach selection) has one.
    assert!(solidcraft_ui_registry::handle_at("agent_chat:sent:0:chip:0").is_some(), "the unplaced body has a chip");
    assert!(solidcraft_ui_registry::handle_at("agent_chat:sent:0:chip:1").is_none(), "the feature has none: it is a pill");
}

/// In the shared panel layout the model is drawn before the panels: a chip still lights its target
/// while the pointer is on it, and no longer once the pointer is away.
#[test]
fn hovering_a_chip_in_the_shared_layout_lights_its_target_until_the_pointer_leaves() {
    use solidcraft_engine::Sel;
    let (mut h, _script) = shared_assistant_harness();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Plate"})).expect("a box");
    let body = Sel::Body { name: "Plate".into() };
    let context = context::describe(&mut h.app.session, std::slice::from_ref(&body));
    let at = h.app.agent_chat.items.len();
    h.app.agent_chat.items.push(Item::User {
        text: "look".into(),
        image: false,
        pictures: Vec::new(),
        context,
        files: Vec::new(),
        quotes: Vec::new(),
    });
    h.frames(4);
    assert!(!h.app.highlighted().contains(&body), "nothing is lit without the pointer");
    let chip = solidcraft_ui_registry::handle_at(&format!("agent_chat:sent:{at}:chip:0")).expect("the chip is drawn");
    h.call("ui.move", json!({"x": chip.x, "y": chip.y}));
    h.call("ui.move", json!({"x": chip.x + 1.0, "y": chip.y}));
    h.frames(3);
    assert!(h.app.highlighted().contains(&body), "the body is lit: {:?}", h.app.highlighted());
    h.call("ui.move", json!({"x": 5.0, "y": 5.0}));
    h.frames(3);
    assert!(!h.app.highlighted().contains(&body), "lit no longer once the pointer is away");
}

/// A chip or pill whose body, feature, face or edge has left the design is struck through (flagged), in the
/// pill and on a sent message; undoing that leaves them as they were.
#[test]
fn chips_of_things_that_are_gone_are_flagged() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    let sels = box_selection(&mut h.app);
    let context = context::describe(&mut h.app.session, &sels);
    h.app.agent_chat.items.push(Item::User {
        text: "look".into(),
        image: false,
        pictures: Vec::new(),
        context: context.clone(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    h.app.agent_chat.pills = vec![Pill { id: 1, label: "all".into(), context: context.clone().in_group(1, "all") }];
    h.app.agent_chat.input = pills::marker(1, "all");
    h.app.agent_chat.chips_version += 1;
    h.frames(4);
    assert_eq!(h.app.agent_chat.gone.sent.get(&0), Some(&vec![false; 4]), "everything is still there");
    assert_eq!(h.app.agent_chat.gone.pills, vec![false], "the pill is as it was");
    // The box is undone: its body, feature, face and edge are gone.
    h.app.run("edit.undo", json!({})).expect("undo");
    h.frames(4);
    assert_eq!(h.app.agent_chat.gone.sent.get(&0), Some(&vec![true; 4]), "all four are gone");
    assert_eq!(h.app.agent_chat.gone.pills, vec![true], "and flagged once something in it has gone");
    h.app.run("edit.redo", json!({})).expect("redo");
    h.frames(4);
    assert_eq!(h.app.agent_chat.gone.sent.get(&0), Some(&vec![false; 4]), "back after a redo");
}

// ---- Attached pictures in the shared viewer ----

/// A small picture encoded as `format`.
fn encoded(format: image::ImageFormat, width: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let image = image::RgbaImage::from_pixel(width, 4, image::Rgba([40, 160, 90, 255]));
    let image = if format == image::ImageFormat::Jpeg {
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(image).to_rgb8())
    } else {
        image::DynamicImage::ImageRgba8(image)
    };
    image.write_to(&mut std::io::Cursor::new(&mut out), format).expect("encoded");
    out
}

/// Frames until a picture is decoded (it is, in the background, on first draw), at most two seconds.
fn until_decoded(h: &mut crate::scenario::Harness, picture: &Picture) -> bool {
    for _ in 0..200 {
        h.frames(1);
        if picture.decode.texture.get().is_some() {
            h.frames(2);
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// Pictures in any format the attachments take are drawn: JPEG and GIF as well as PNG, decoded off
/// the window thread (the first frames show a spinner), one that isn't a picture says so.
#[test]
fn attached_pictures_of_any_format_are_decoded_in_the_background() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    for (format, width) in [(image::ImageFormat::Png, 8), (image::ImageFormat::Jpeg, 16), (image::ImageFormat::Gif, 12)] {
        let picture = Picture::new(encoded(format, width), format!("photo.{format:?}"));
        h.app.agent_chat.items.clear();
        h.app.agent_chat.items.push(Item::User {
            text: "look".into(),
            image: false,
            pictures: vec![picture.clone()],
            files: Vec::new(),
            context: Context::default(),
            quotes: Vec::new(),
        });
        h.frames(2);
        assert!(until_decoded(&mut h, &picture), "{format:?} was decoded");
        let texture = picture.decode.texture.get().and_then(|t| t.as_ref()).unwrap_or_else(|| panic!("{format:?} is a texture"));
        assert_eq!(texture.resolution()[0], width as usize, "{format:?} keeps its width");
        assert!(solidcraft_ui_registry::handle_at("agent_chat:picture:0:0").is_some(), "{format:?} has its thumbnail");
    }
    // Bytes that are no picture: the name where the thumbnail would be, and nothing breaks.
    let broken = Picture::new(b"not a picture at all".to_vec(), "fake.png");
    h.app.agent_chat.items.clear();
    h.app.agent_chat.items.push(Item::User {
        text: "look".into(),
        image: false,
        pictures: vec![broken.clone()],
        files: Vec::new(),
        context: Context::default(),
        quotes: Vec::new(),
    });
    assert!(until_decoded(&mut h, &broken));
    assert!(matches!(broken.decode.texture.get(), Some(None)), "it could not be read");
    assert!(h.widget("fake.png").is_some(), "its name stands in for the thumbnail");
}

/// A picture attached as a file goes to the viewer like the view's own picture, named in it, and
/// the view's picture is added beside it rather than replacing it, once.
#[test]
fn an_attached_picture_and_the_views_picture_share_the_viewer() {
    let mut chat = AgentChat::default();
    let attached = Picture::shared(Arc::new(encoded(image::ImageFormat::Jpeg, 16)), "photo.jpg", false);
    chat.push(Item::User {
        text: "see".into(),
        image: true,
        pictures: vec![attached],
        files: Vec::new(),
        context: Context::default(),
        quotes: Vec::new(),
    });
    chat.keep_picture(Some(0), encoded(image::ImageFormat::Png, 8));
    let Some(Item::User { pictures, .. }) = chat.items.last() else { panic!("a sent message") };
    assert_eq!(pictures.iter().map(|p| (p.note.as_str(), p.view)).collect::<Vec<_>>(), [("photo.jpg", false), ("", true)]);
    // A second view picture is not added to the same message.
    chat.keep_picture(Some(0), encoded(image::ImageFormat::Png, 8));
    let Some(Item::User { pictures, .. }) = chat.items.last() else { panic!("a sent message") };
    assert_eq!(pictures.len(), 2);
}

/// Settings › AI › Add agent opens its dialog from the Home tab too (#3483, #3513).
#[test]
fn add_agent_opens_its_dialog_from_home() {
    use solidcraft_ui_registry::handle_at;
    let mut h = crate::scenario::Harness::new();
    // The search for installed agents counts as done, so it doesn't start when the page opens
    // (#14384): finishing between the frame that drew Add agent and the click, it replaced the
    // "Detecting…" line above the button, which moved, and the click missed it.
    h.app.agent_chat.detection = Some(Default::default());
    h.call("ui.resize", json!({"width": 1600.0, "height": 1000.0}));
    h.call("ui.home", json!({"open": true}));
    h.call("ui.prefs", json!({"open": "AI"}));
    h.frames(4);
    assert!(h.app.home.open, "Home is showing");
    let add = handle_at("prefs:ai_add").expect("Add agent is drawn");
    h.call("ui.click", json!({"x": add.x, "y": add.y}));
    h.frames(4);
    assert!(h.app.agent_chat.settings.add.is_some(), "Add agent opened its dialog");
    assert!(handle_at("ai_add:add").is_some(), "the dialog is drawn over Home");
}

/// `ui.agent_chat` `add_agent` takes an endpoint's request timeout (rounded and clamped to 30 s
/// ..= 1 h, 300 s when left out) and the state reports it.
#[test]
fn add_agent_takes_a_request_timeout_and_the_state_reports_it() {
    let ctx = egui::Context::default();
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let timeout = |app: &mut SolveApp, id: &str| {
        let state = control(app, &ctx, &json!({})).unwrap();
        state["agents"].as_array().unwrap().iter().find(|a| a["id"] == id).map(|a| a["request_timeout_s"].clone())
    };
    let add = |app: &mut SolveApp, t: Value| {
        let mut a = json!({"id": "slow", "name": "Slow", "kind": "api", "base_url": "http://localhost:11434/v1", "model": "m"});
        if !t.is_null() {
            a["request_timeout_s"] = t;
        }
        control(app, &ctx, &json!({"add_agent": a}))
    };
    add(&mut app, json!(1200)).unwrap();
    assert_eq!(timeout(&mut app, "slow"), Some(json!(1200)));
    assert_eq!(app.preferences.agents.iter().find(|a| a.id == "slow").unwrap().request_timeout_s, 1200);
    add(&mut app, json!(7200)).unwrap();
    assert_eq!(timeout(&mut app, "slow"), Some(json!(7200)));
    add(&mut app, json!(999999.7)).unwrap();
    assert_eq!(timeout(&mut app, "slow"), Some(json!(86400)));
    add(&mut app, json!(-3)).unwrap();
    assert_eq!(timeout(&mut app, "slow"), Some(json!(30)));
    add(&mut app, Value::Null).unwrap();
    assert_eq!(timeout(&mut app, "slow"), Some(json!(300)));
    assert!(add(&mut app, json!("long")).is_err());
    control(&mut app, &ctx, &json!({"add_agent": {"id": "acp", "name": "A", "command": "x --acp"}})).unwrap();
    assert_eq!(timeout(&mut app, "acp"), Some(Value::Null), "only endpoints have a request timeout");
}

#[test]
fn no_tool_turn_reports_empty_reply_and_unperformed_edit() {
    for (prompt, reply) in [
        ("Hello", ""),
        ("Hello", "   "),
        ("Make a box", "Here is how to make a box."),
        ("Can you rename the body?", "I cannot rename bodies."),
        ("Could you please make a change to the current shape", "Here is the command."),
        ("Sketch a rectangle", r#"{"name":"batch","arguments":{"commands":[]}}"#),
    ] {
        let (mut app, _, _) = app_with_script();
        app.agent_chat.tools_port = Some(12345);
        start_turn(&mut app, prompt.into(), false, None, vec![]);
        if !reply.is_empty() {
            app.agent_chat.on_event(Event::Text { thought: false, text: reply.into() });
        }
        app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
        end_turn(&mut app);
        let expected = tr_by_id("ui.agent_chat_no_tool_call");
        assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::Notice { text, error: false, .. } if text == expected)), "{prompt}");
        assert_eq!(status(&app)["turnWarning"], expected);
        assert!(app.session.undo.is_empty());
        start_turn(&mut app, "What is a fillet?".into(), false, None, vec![]);
        assert!(status(&app)["turnWarning"].is_null());
        assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::Notice { text, .. } if text == expected)));
        new_chat(&mut app);
        assert!(status(&app)["turnWarning"].is_null());
        assert!(app.agent_chat.items.is_empty());
    }
}

#[test]
fn no_tool_turn_warning_does_not_follow_a_tool_call() {
    let (mut app, _, _) = app_with_script();
    app.agent_chat.tools_port = Some(12345);
    start_turn(&mut app, "Make a box".into(), false, None, vec![]);
    app.agent_chat.on_event(Event::Tool {
        id: "t".into(),
        title: Some("batch".into()),
        kind: None,
        status: Some(ToolStatus::Failed),
        input: None,
        output: None,
    });
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);
    assert!(status(&app).get("turnWarning").is_some());
    assert!(status(&app)["turnWarning"].is_null());
    assert!(!app.agent_chat.items.iter().any(|i| matches!(i, Item::Notice { .. })));
}

#[test]
fn no_tool_turn_warning_leaves_answers_and_incomplete_turns_quiet() {
    for (prompt, reply, reason, tools) in [
        ("What is a fillet?", "A fillet rounds an edge.", "", true),
        ("How do I make a box?", "Use the Box command.", "", true),
        ("Make a box", "", "cancelled", true),
        ("Make a box", "", "error", true),
        ("Make a box", "", "", false),
    ] {
        let (mut app, _, _) = app_with_script();
        app.agent_chat.tools_port = tools.then_some(12345);
        start_turn(&mut app, prompt.into(), false, None, vec![]);
        app.agent_chat.on_event(Event::Text { thought: false, text: reply.into() });
        app.agent_chat.on_event(Event::TurnEnded { reason: reason.into() });
        end_turn(&mut app);
        assert!(status(&app).get("turnWarning").is_some());
        assert!(status(&app)["turnWarning"].is_null(), "{prompt}: {reason}");
        assert!(!app.agent_chat.items.iter().any(|i| matches!(i, Item::Notice { text, .. } if text == tr_by_id("ui.agent_chat_no_tool_call"))));
    }
}

/// A turn that ends with nothing shown because the reply hit its length limit, or the model
/// declined, says so instead of blaming tool support (#9495).
#[test]
fn a_cut_off_or_declined_reply_says_so_instead_of_blaming_tools() {
    for (reason, said) in [("max_tokens", "ui.agent_chat_reply_cut_off"), ("refusal", "ui.agent_chat_reply_declined")] {
        let (mut app, _, _) = app_with_script();
        app.agent_chat.tools_port = Some(12345);
        start_turn(&mut app, "Make a box".into(), false, None, vec![]);
        app.agent_chat.on_event(Event::TurnEnded { reason: reason.into() });
        end_turn(&mut app);
        assert!(status(&app)["turnWarning"].is_null(), "{reason}");
        let notices: Vec<&str> = app
            .agent_chat
            .items
            .iter()
            .filter_map(|i| if let Item::Notice { text, error: false, .. } = i { Some(text.as_str()) } else { None })
            .collect();
        assert_eq!(notices, [tr_by_id(said)], "{reason}");
    }
}

// ---- Tool calls in words (#1457) ----

fn in_mm() -> summary::Units<'static> {
    summary::Units { units: "mm", decimals: 2 }
}

fn said(title: &str, input: Value, output: Option<&str>) -> Option<String> {
    solidcraft_engine_app::install();
    summary::summary(title, Some(&input), output, true, in_mm())
}

/// The issue's examples: a card says what the call did, from the command's label, its main
/// parameters and what it returned.
#[test]
fn tool_calls_read_as_what_they_did() {
    crate::i18n::install();
    let extrude = json!({"command": "solid.extrude", "params": {"sketch": "Sketch1", "distance": 10}});
    assert_eq!(said("execute: solid.extrude", extrude.clone(), None).as_deref(), Some("Extrude Sketch1 by 10 mm"));
    // As an ACP agent names the bridged tool, with the body the result made.
    let made = r#"{"feature": 4, "name": "Extrude1", "created_bodies": ["Body2"], "changed_bodies": []}"#;
    assert_eq!(said("mcp__solidcraft-app__execute", extrude, Some(made)).as_deref(), Some("Extrude Sketch1 by 10 mm → Body2"));
    let edges = json!([[20, 0, 20], [20, 30, 20], [0, 15, 20], [40, 15, 20]]);
    let batch = json!({"commands": [
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}},
        {"command": "solid.fillet", "params": {"edges": edges, "radius": 4}},
    ]});
    assert_eq!(said("batch: solid.box, solid.fillet", batch, None).as_deref(), Some("Box 40 × 30 × 20 mm, then Fillet 4 edges (r 4 mm)"));
    let measured = r#"{"body_count": 1, "bodies": [{"name": "Block", "volume_mm3": 23620.4, "bbox": {"min": [0, 0, 0], "max": [40, 30, 20]}}]}"#;
    assert_eq!(said("measure", json!({"body": "Block"}), Some(measured)).as_deref(), Some("Measured Block: 40 × 30 × 20 mm, 23.6 cm³"));
    assert_eq!(said("save", json!({"path": "C:\\designs\\block.solidcraft"}), None).as_deref(), Some("Saved block.solidcraft"));
    // Still running, or failed: what it does, not what it did.
    let running = summary::summary("save", Some(&json!({"path": "/home/me/block.solidcraft"})), None, false, in_mm());
    assert_eq!(running.as_deref(), Some("Save block.solidcraft"));
    // Lengths in the design's units; an expression as written; one edge is one.
    let inches = summary::Units { units: "in", decimals: 3 };
    let one = json!({"command": "solid.fillet", "params": {"edges": [[0, 0, 0]], "radius": 2.54}});
    assert_eq!(summary::summary("execute: solid.fillet", Some(&one), None, true, inches).as_deref(), Some("Fillet 1 edge (r 0.1 in)"));
    let expr = json!({"command": "solid.extrude", "params": {"sketch": "Sketch1", "distance": "2 * depth"}});
    assert_eq!(said("execute: solid.extrude", expr, None).as_deref(), Some("Extrude Sketch1 by 2 * depth"));
    // A long batch names its first steps and counts the rest.
    let steps: Vec<Value> = (0..6).map(|_| json!({"command": "edit.undo"})).collect();
    assert_eq!(said("batch: edit.undo", json!({"commands": steps}), None).as_deref(), Some("Undo, then Undo, then Undo, then Undo, and 2 more"));
}

/// Paths in a card never show their folders (the owner's "way too much"): the screenshot is just
/// "Screenshot", files are their names, temporary files are not named, and the full text stays in
/// Details and the tooltip.
#[test]
fn tool_cards_show_file_names_never_paths() {
    crate::i18n::install();
    let shot = r"ui.screenshot: C:\Users\bherbruck\AppData\Local\Temp\solidcraft-mcp-8608-b4c7b64\shot-0.png";
    assert_eq!(said(shot, json!({}), None).as_deref(), Some("Screenshot"));
    assert_eq!(said("mcp__solidcraft-app__ui.screenshot", json!({}), None).as_deref(), Some("Screenshot"));
    // The fallback title (another agent's tools) is cut to file names; temp files drop out.
    assert_eq!(summary::plain_title(shot), "ui.screenshot");
    assert_eq!(summary::plain_title(r"Read C:\Users\Jane Doe\Documents\part.step"), "Read part.step");
    assert_eq!(summary::plain_title(r"Write D:/work/out/block.solidcraft now"), "Write block.solidcraft now");
    assert_eq!(summary::plain_title(r"Open \\nas\share\parts\bracket.step"), "Open bracket.step");
    assert_eq!(summary::plain_title("Read /home/bherbruck/designs/part.step"), "Read part.step");
    assert_eq!(summary::plain_title("Edit ~/designs/part.step."), "Edit part.step.");
    assert_eq!(summary::plain_title("cat \"/home/me/a b.txt\" | head"), "cat \"a b.txt\" | head");
    assert_eq!(summary::plain_title("Read /tmp/claude-1000/scratch/out.txt"), "Read");
    assert_eq!(summary::plain_title("ui.render: /var/folders/xy/T/shot.png"), "ui.render");
    assert_eq!(summary::plain_title("Run mcp__x__y with a/b and /"), "Run mcp__x__y with a/b and /");
    // SolidCraft's own file tools: the name alone; a temp file has none.
    assert_eq!(
        said("export", json!({"path": "/home/me/cad/part.step"}), None).as_deref().map(|s| s.ends_with("part.step") && !s.contains('/')),
        Some(true)
    );
    assert_eq!(
        said("open", json!({"path": r"C:\cad\block.solidcraft"}), None).as_deref().map(|s| s.ends_with(" block.solidcraft") && !s.contains('\\')),
        Some(true)
    );
    assert_eq!(said("save", json!({"path": "/tmp/x/block.solidcraft"}), None).as_deref(), Some("Save"));
    assert_eq!(said("save", json!({"path": r"C:\Users\me\AppData\Local\Temp\a.solidcraft"}), Some("")).as_deref(), Some("Save"));
}

/// Another agent's own tools, an unknown command and malformed or hostile calls keep the card's
/// title (no words), and nothing panics or grows without bound.
#[test]
fn unknown_or_malformed_tool_calls_keep_their_title_and_never_panic() {
    for title in ["Read /etc/hosts", "mcp__github__create_issue", "mcp__github__save", "save /tmp/x.txt", "", "  ", "__", "mcp____"] {
        assert_eq!(said(title, json!({"path": "x.solidcraft", "command": "solid.box"}), None), None, "{title}");
    }
    assert_eq!(said("execute: solid.nope", json!({"command": "solid.nope"}), None), None, "an unknown command");
    assert_eq!(summary::summary("execute: solid.box", None, None, true, in_mm()), None, "arguments that did not parse");
    let long = "x".repeat(100_000);
    let many: Vec<Value> = (0..10_000).map(|i| json!({"command": format!("solid.{i}"), "params": {"distance": i}})).collect();
    let hostile = [
        json!(null),
        json!([1, 2, 3]),
        json!("text"),
        json!({"command": 5, "params": "x"}),
        json!({"command": "solid.box", "params": {"length": "", "width": [], "height": {"a": 1}}}),
        json!({"command": "solid.box", "params": {"length": 1e308, "width": -1e308, "height": 0}}),
        json!({"command": "solid.extrude", "params": {"sketch": long, "distance": long, "edges": [long], "angle": 1e300}}),
        json!({"command": "solid.extrude", "params": {"sketch": "a\nb\u{0}\u{202e}c", "distance": -0.0}}),
        json!({"commands": many}),
        json!({"commands": [null, 1, {"command": "batch", "params": {"commands": [{"command": "solid.box"}]}}, {"id": "save"}]}),
        json!({"body": ["Block"], "path": {"x": 1}, "name": 3, "value": null}),
    ];
    let outputs = [
        None,
        Some(""),
        Some("{"),
        Some("[]"),
        Some(r#"{"bodies": [{"bbox": {"min": [1], "max": "x"}}]}"#),
        Some(r#"{"created_bodies": [1, null, "B"]}"#),
    ];
    for tool in ["execute", "batch", "measure", "save", "export", "open", "new_design", "set_parameter", "mcp__solidcraft__batch"] {
        for input in &hostile {
            for output in outputs {
                for done in [true, false] {
                    if let Some(s) = summary::summary(tool, Some(input), output, done, in_mm()) {
                        assert!(s.chars().count() <= 240 && !s.contains('\n'), "{tool}: {s}");
                    }
                }
            }
        }
    }
    let huge = format!("{{\"bodies\": [{}]}}", "{\"name\": \"B\"},".repeat(20_000));
    assert_eq!(said("measure", json!({}), Some(&huge)).as_deref(), Some("Measure"), "a result too large is not read");
}

/// The card's title is the summary; the raw arguments and result wait behind Details until it is
/// opened. A call with no words keeps its title.
#[test]
fn a_tool_card_shows_its_summary_and_keeps_the_json_behind_details() {
    use solidcraft_ui_registry::handle_at;
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    let input = json!({"command": "solid.extrude", "params": {"sketch": "Sketch1", "distance": 10}});
    let output = r#"{"feature": 4, "name": "Extrude1", "created_bodies": []}"#;
    let n = h.app.agent_chat.items.len();
    h.app.agent_chat.items.push(Item::Tool {
        id: "t".into(),
        title: "execute: solid.extrude".into(),
        kind: String::new(),
        status: Some(ToolStatus::Completed),
        input: Some(input.clone()),
        output: Some(output.into()),
    });
    h.app.agent_chat.items.push(Item::Tool {
        id: "u".into(),
        title: "mcp__github__create_issue".into(),
        kind: String::new(),
        status: Some(ToolStatus::InProgress),
        input: None,
        output: None,
    });
    h.frames(3);
    let group = handle_at(&format!("agent_chat:tools:{n}")).expect("tool group header");
    h.call("ui.click", json!({"x": group.x, "y": group.y}));
    h.frames(3);
    assert!(h.widget("Extrude Sketch1 by 10 mm").is_some(), "the summary is the card's title");
    assert!(h.widget("execute: solid.extrude").is_none(), "the raw title is not shown");
    assert!(h.widget("mcp__github__create_issue").is_some(), "a call with no words keeps its title");
    assert!(h.widget("Details").is_some(), "the expander is named");
    let pretty = serde_json::to_string_pretty(&input).unwrap();
    assert!(h.widget("Arguments").is_none() && h.widget(&pretty).is_none() && h.widget(output).is_none(), "the JSON waits behind Details");
    let card = handle_at(&format!("agent_chat:tool:{n}")).expect("the card");
    h.call("ui.click", json!({"x": card.x, "y": card.y}));
    h.frames(3);
    assert!(h.widget("Arguments").is_some() && h.widget(&pretty).is_some(), "the arguments unfold");
    assert!(h.widget("Result").is_some() && h.widget(output).is_some(), "and what it returned");
}

#[test]
fn tool_details_copy_complete_arguments_and_results() {
    use solidcraft_ui_registry::handle_at;
    for status in [ToolStatus::Completed, ToolStatus::Failed] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 1100}));
        h.call("ui.agent_chat", json!({"features": true, "open": true, "picker": false, "width": 400}));
        h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"})).unwrap();
        h.app.run("select.set", json!({"items": [{"type": "body", "name": "Cube"}]})).unwrap();
        let input = json!({"notes": format!("{}ARGUMENT_END", "日本語 dimensions\n".repeat(700))});
        let pretty = serde_json::to_string_pretty(&input).unwrap();
        let output = format!("{}RESULT_END", "Measured: 20 mm³\n".repeat(700));
        h.app.agent_chat.items = vec![Item::Tool {
            id: "copy-details".into(),
            title: "inspect_design".into(),
            kind: String::new(),
            status: Some(status),
            input: Some(input),
            output: Some(output.clone()),
        }];
        h.frames(4);
        assert!(handle_at("agent_chat:tool:0:copy:arguments").is_none(), "collapsed details have no Copy action");
        let card = handle_at("agent_chat:tool:0").expect("tool card");
        click_at(&mut h, card, egui::PointerButton::Primary);
        h.frames(4);
        let undo = h.app.session.undo.len();
        for (field, expected) in [("arguments", &pretty), ("result", &output)] {
            let at = handle_at(&format!("agent_chat:tool:0:copy:{field}")).expect("each tool field has a Copy action");
            assert!(solidcraft_ui_registry::rect_of("agent_chat:conversation").unwrap().contains(at), "Copy remains visible");
            click_at(&mut h, at, egui::PointerButton::Primary);
            assert_eq!(copied_text(&h).as_ref(), Some(expected), "copy the full field, including its undisplayed Unicode tail");
        }
        assert!(h.app.copied_bodies.is_empty(), "copying tool text does not copy the selected CAD body");
        assert_eq!(h.app.session.model.state().bodies.len(), 1);
        assert_eq!(h.app.session.undo.len(), undo);
    }
}

#[test]
fn tool_details_copy_only_present_fields_including_an_empty_result() {
    use solidcraft_ui_registry::handle_at;
    for (input, output, field, expected) in [(Some(json!(null)), None, "arguments", "null"), (None, Some(String::new()), "result", "")] {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.agent_chat", json!({"features": true, "open": true}));
        h.app.agent_chat.items = vec![Item::Tool {
            id: "optional-details".into(),
            title: "inspect_design".into(),
            kind: String::new(),
            status: Some(ToolStatus::InProgress),
            input,
            output,
        }];
        h.frames(4);
        let card = handle_at("agent_chat:tool:0").expect("tool card");
        click_at(&mut h, card, egui::PointerButton::Primary);
        h.frames(4);
        let absent = if field == "arguments" { "result" } else { "arguments" };
        assert!(handle_at(&format!("agent_chat:tool:0:copy:{absent}")).is_none(), "an absent field has no Copy action");
        let at = handle_at(&format!("agent_chat:tool:0:copy:{field}")).expect("a present field has a Copy action");
        click_at(&mut h, at, egui::PointerButton::Primary);
        assert_eq!(copied_text(&h).as_deref(), Some(expected));
    }
}

/// The card says "Screenshot"; the full temp path is only under Details.
#[test]
fn a_screenshot_card_hides_the_path_until_details() {
    use solidcraft_ui_registry::handle_at;
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    let path = r"C:\Users\bherbruck\AppData\Local\Temp\solidcraft-mcp-8608-b4c7b64\shot-0.png";
    let n = h.app.agent_chat.items.len();
    h.app.agent_chat.items.push(Item::Tool {
        id: "s".into(),
        title: format!("ui.screenshot: {path}"),
        kind: String::new(),
        status: Some(ToolStatus::Completed),
        input: Some(json!({"path": path})),
        output: Some(path.into()),
    });
    h.frames(3);
    assert!(h.widget("Screenshot").is_some(), "the card says what it did");
    assert!(h.widget(path).is_none() && h.widget(&format!("ui.screenshot: {path}")).is_none(), "no path in the card");
    let card = handle_at(&format!("agent_chat:tool:{n}")).expect("the card");
    h.call("ui.click", json!({"x": card.x, "y": card.y}));
    h.frames(3);
    assert!(h.widget("Result").is_some() && h.widget(path).is_some(), "Details holds the full path");
}

/// A single standalone `Item::Tool` stays flat without a group toggle header.
#[test]
fn a_single_tool_call_stays_flat_without_a_group_header() {
    use solidcraft_ui_registry::handle_at;
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.language = "en".into();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    let n = h.app.agent_chat.items.len();
    h.app.agent_chat.items.push(Item::Tool {
        id: "solo".into(),
        title: "execute: solid.extrude".into(),
        kind: String::new(),
        status: Some(ToolStatus::Completed),
        input: Some(json!({"command": "solid.extrude", "params": {"sketch": "Sketch1", "distance": 10}})),
        output: None,
    });
    h.frames(3);
    assert!(handle_at(&format!("agent_chat:tools:{n}")).is_none(), "single tool call has no group toggle");
    assert!(h.widget("1 command").is_none(), "single tool call shows no group count header");
    assert!(handle_at(&format!("agent_chat:tool:{n}")).is_some(), "the standalone card is shown");
    assert!(h.widget("Extrude Sketch1 by 10 mm").is_some());
}

/// A run of two or more consecutive `Item::Tool` calls starts collapsed by default with a group
/// header showing the live count, failure badge, and active command hint, keeps its collapsed state
/// as more streamed tools arrive, expands on a single click, and re-collapses on click.
#[test]
fn consecutive_tool_calls_collapse_with_live_count_failures_and_active_command() {
    use solidcraft_ui_registry::handle_at;
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.language = "en".into();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    let n = h.app.agent_chat.items.len();
    h.app.agent_chat.items.push(Item::Tool {
        id: "t1".into(),
        title: "execute: solid.extrude".into(),
        kind: String::new(),
        status: Some(ToolStatus::Completed),
        input: Some(json!({"command": "solid.extrude", "params": {"sketch": "Sketch1", "distance": 10}})),
        output: None,
    });
    h.app.agent_chat.items.push(Item::Tool {
        id: "t2".into(),
        title: "save".into(),
        kind: String::new(),
        status: Some(ToolStatus::Failed),
        input: Some(json!({"path": "/home/me/block.solidcraft"})),
        output: None,
    });
    h.app.agent_chat.items.push(Item::Tool {
        id: "t3".into(),
        title: "mcp__github__create_issue".into(),
        kind: String::new(),
        status: Some(ToolStatus::InProgress),
        input: None,
        output: None,
    });
    h.frames(3);

    // Default collapsed: header shows total count, failure badge, and active command hint; failed cards stay visible while routine cards stay hidden.
    let toggle = handle_at(&format!("agent_chat:tools:{n}")).expect("tool group toggle handle");
    assert!(handle_at(&format!("agent_chat:tool:{n}")).is_none(), "routine completed cards start collapsed by default");
    assert!(handle_at(&format!("agent_chat:tool:{}", n + 1)).is_some(), "failed tool card stays visible when collapsed");
    assert!(handle_at(&format!("agent_chat:tool:{}", n + 2)).is_none());
    assert!(h.widget("Extrude Sketch1 by 10 mm").is_none());
    assert!(h.widget("Save block.solidcraft").is_some());
    assert!(h.widget("3 commands").is_some(), "collapsed header keeps total command count");
    assert!(h.widget("1 failed").is_some(), "collapsed header keeps failure badge");
    assert!(h.widget("mcp__github__create_issue").is_some(), "collapsed header shows active command hint");

    // Streaming another tool item at the end of the run preserves the collapsed state and updates live.
    if let Item::Tool { status, .. } = &mut h.app.agent_chat.items[n + 2] {
        *status = Some(ToolStatus::Completed);
    }
    h.app.agent_chat.items.push(Item::Tool {
        id: "t4".into(),
        title: "execute: solid.fillet".into(),
        kind: String::new(),
        status: Some(ToolStatus::InProgress),
        input: Some(json!({"command": "solid.fillet", "params": {"edges": [[0, 0, 0]], "radius": 2}})),
        output: None,
    });
    h.frames(3);
    assert!(handle_at(&format!("agent_chat:tool:{n}")).is_none(), "collapsed state survives streamed tool additions");
    assert!(handle_at(&format!("agent_chat:tool:{}", n + 1)).is_some(), "failed card stays visible across updates");
    assert!(h.widget("mcp__github__create_issue").is_none(), "finished tool leaves active hint");
    assert!(h.widget("4 commands").is_some(), "live command count updates");
    assert!(h.widget("1 failed").is_some(), "failure count remains");
    assert!(h.widget("Fillet 1 edge (r 2 mm)").is_some(), "new active tool summary appears in collapsed header");

    // Clicking the header summary text expands all tool cards.
    let header_label = h.widget("4 commands").expect("clickable header count label");
    h.call("ui.click", json!({"x": header_label[0], "y": header_label[1]}));
    h.frames(3);
    assert!(handle_at(&format!("agent_chat:tool:{n}")).is_some());
    assert!(handle_at(&format!("agent_chat:tool:{}", n + 1)).is_some());
    assert!(handle_at(&format!("agent_chat:tool:{}", n + 2)).is_some());
    assert!(handle_at(&format!("agent_chat:tool:{}", n + 3)).is_some());
    assert!(h.widget("Extrude Sketch1 by 10 mm").is_some());
    assert!(h.widget("Save block.solidcraft").is_some());
    assert!(h.widget("mcp__github__create_issue").is_some());
    assert!(h.widget("Fillet 1 edge (r 2 mm)").is_some());

    // Single click on the disclosure toggle re-collapses routine cards while keeping the failed card and header hints visible.
    h.call("ui.click", json!({"x": toggle.x, "y": toggle.y}));
    h.frames(3);
    assert!(handle_at(&format!("agent_chat:tool:{n}")).is_none(), "routine cards hide when re-collapsed");
    assert!(handle_at(&format!("agent_chat:tool:{}", n + 1)).is_some(), "failed card stays visible when re-collapsed");
    assert!(handle_at(&format!("agent_chat:tool:{}", n + 2)).is_none());
    assert!(handle_at(&format!("agent_chat:tool:{}", n + 3)).is_none());
    assert!(h.widget("4 commands").is_some());
    assert!(h.widget("1 failed").is_some());
    assert!(h.widget("Fillet 1 edge (r 2 mm)").is_some());
}

/// Tool calls waiting for approval (`ToolStatus::Pending`) stay visible even when their run is collapsed.
#[test]
fn pending_tool_call_stays_visible_when_run_is_collapsed() {
    use solidcraft_ui_registry::handle_at;
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.language = "en".into();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    let n = h.app.agent_chat.items.len();
    h.app.agent_chat.items.push(Item::Tool {
        id: "done".into(),
        title: "execute: solid.extrude".into(),
        kind: String::new(),
        status: Some(ToolStatus::Completed),
        input: Some(json!({"command": "solid.extrude", "params": {"sketch": "Sketch1", "distance": 10}})),
        output: None,
    });
    h.app.agent_chat.items.push(Item::Tool {
        id: "wait".into(),
        title: "save".into(),
        kind: String::new(),
        status: Some(ToolStatus::Pending),
        input: Some(json!({"path": "/home/me/block.solidcraft"})),
        output: None,
    });
    h.frames(3);

    assert!(handle_at(&format!("agent_chat:tools:{n}")).is_some(), "collapsed header exists");
    assert!(handle_at(&format!("agent_chat:tool:{n}")).is_none(), "completed card stays hidden when collapsed");
    assert!(handle_at(&format!("agent_chat:tool:{}", n + 1)).is_some(), "pending card stays visible when collapsed");
    assert!(h.widget("Save block.solidcraft").is_some());
}

/// The composer's input box fills its parent composer area on all four sides, in every layout:
/// the only inset left is the text's own padding inside the box (no second margin around it).
#[test]
fn the_composer_box_fills_its_parent_in_every_layout() {
    use solidcraft_ui_registry::rect_of;
    for (layout, popped) in [("floating", false), ("docked", false), ("floating", true), ("docked", true)] {
        let mut h = narrow_chat();
        h.call("ui.resize", json!({"width": 1600, "height": 1000}));
        h.call("ui.set", json!({"layout": layout}));
        h.app.preferences.agent_chat_popped = popped;
        h.app.agent_chat.state = Some(State::Ready);
        h.frames(4);
        let footer = rect_of("agent_chat:composer_footer").unwrap_or_else(|| panic!("{layout} popped={popped}: the composer area"));
        let boxed = rect_of("agent_chat:composer_box").expect("the input box");
        let t = solidcraft_theme::Tokens::get();
        let (l, r, top) = (boxed.left() - footer.left(), footer.right() - boxed.right(), boxed.top() - footer.top());
        for (edge, actual, expected) in [("left", l, t.space_10), ("right", r, t.space_10), ("top", top, t.space_4)] {
            assert!(
                (actual - expected).abs() <= 1.0,
                "{layout} popped={popped}: box {edge} inset is {actual}, expected {expected} ({boxed:?} in {footer:?})"
            );
        }
        assert!(
            footer.bottom() >= boxed.bottom(),
            "{layout} popped={popped}: metadata row sits cleanly below box inside footer ({boxed:?} in {footer:?})"
        );
        let input = rect_of("agent_chat:input").expect("the text");
        assert!(input.left() > boxed.left() + 2.0, "{layout} popped={popped}: the text keeps its own padding");
        let send = rect_of("agent_chat:send").expect("Send");
        let add = solidcraft_ui_registry::handle_at("agent_chat:add").expect("+");
        assert!(boxed.contains_rect(send), "{layout} popped={popped}: Send stays inside the box");
        assert!(boxed.contains(add), "{layout} popped={popped}: + stays inside the box");
    }
}

/// The composer hint (idle and busy, in every language) stays on one row, even at the narrowest
/// panel, and is cut with an ellipsis instead of wrapping.
#[test]
fn the_composer_hint_stays_on_one_row_at_the_narrowest_width() {
    let mut h = narrow_chat();
    h.app.agent_chat.state = Some(State::Ready);
    h.frames(4);
    let width = solidcraft_ui_registry::rect_of("agent_chat:input").expect("the text box").width();
    let ctx = crate::fonts::test_context();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/locales");
    let mut checked = 0;
    for entry in std::fs::read_dir(dir).unwrap().filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let language = path.file_stem().unwrap().to_string_lossy().into_owned();
        let _scope = solidcraft_ui_text::scope(&language);
        for key in ["ui.agent_chat_placeholder", "ui.agent_chat_placeholder_busy"] {
            let hint = solidcraft_ui_text::tr_by_id(key).to_owned();
            let mut rows = 0;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                rows = crate::ui_kit::assistant_hint_galley(ui, &hint, width - 2.0 * solidcraft_theme::Tokens::get().form_inset).rows.len();
            });
            output.textures_delta.clear();
            assert_eq!(rows, 1, "{language} {key} at {width} wide: {hint}");
            checked += 1;
        }
    }
    assert!(checked >= 20, "every language was checked");
}

/// The room tool windows get beside the docked Assistant, in a view that came out inside out
/// (the window of #9492): the Assistant's side gives way instead of panicking in `f32::clamp`.
#[test]
fn tool_room_beside_the_docked_assistant_survives_an_inside_out_view() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.ui.layout = crate::ui_kit::LayoutMode::Floating;
    app.preferences.ai_features = true;
    app.agent_chat.open = true;
    app.preferences.agent_chat_popped = false;
    app.agent_chat.panel_rect = Some(egui::Rect::from_min_max(egui::pos2(100.0, 40.0), egui::pos2(150.0, 600.0)));
    let inside_out = egui::Rect::from_min_max(egui::pos2(264.1875, 40.0), egui::pos2(159.0, 600.0));
    for side in ["right", "left"] {
        app.preferences.agent_chat_side = side.into();
        let free = tool_space(&app, inside_out);
        assert!(free.min.x.is_finite() && free.max.x.is_finite(), "{side}: {free:?}");
    }
}

// ---- Copy message (#10675) ----

/// A chat with a multi-paragraph prompt and a Markdown reply, both drawn.
fn chat_with_copiable_messages() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    h.app.agent_chat.items.push(Item::User {
        text: "make a plate\n\nwith two holes:\n- 6 mm\n- 8 mm".into(),
        image: false,
        pictures: Vec::new(),
        files: Vec::new(),
        context: Context::default(),
        quotes: Vec::new(),
    });
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "# Result\n\nA plate with holes.\n\n```rust\nlet x = 1;\n```".into() });
    h.frames(3);
    h
}

/// The text the last frame copied to the clipboard, if any.
fn copied_text(h: &crate::scenario::Harness) -> Option<String> {
    h.output.commands.iter().rev().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    })
}

fn click_at(h: &mut crate::scenario::Harness, at: egui::Pos2, button: egui::PointerButton) {
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    h.frame_with(vec![egui::Event::PointerButton { pos: at, button, pressed: true, modifiers: egui::Modifiers::NONE }]);
    h.frame_with(vec![egui::Event::PointerButton { pos: at, button, pressed: false, modifiers: egui::Modifiers::NONE }]);
}

/// The visible button on a sent prompt copies the whole prompt, as entered.
#[test]
fn the_copy_message_button_copies_the_prompt_as_entered() {
    let mut h = chat_with_copiable_messages();
    let at = solidcraft_ui_registry::handle_at("agent_chat:copy:0").expect("the prompt's Copy message button");
    click_at(&mut h, at, egui::PointerButton::Primary);
    assert_eq!(copied_text(&h).as_deref(), Some("make a plate\n\nwith two holes:\n- 6 mm\n- 8 mm"), "the whole prompt, paragraphs and list items");
}

/// A prompt at the top of a short conversation is as tall as its text and its Copy message
/// button: the button sits at the bubble's foot and the reply follows straight after, instead of
/// the bubble stretching over the empty view below it.
#[test]
fn a_prompt_at_the_top_of_the_conversation_is_as_tall_as_its_content() {
    // Kept to the end: the published handles and rects are its last frame's.
    let _h = chat_with_copiable_messages();
    let button = solidcraft_ui_registry::handle_at("agent_chat:copy:0").expect("the prompt's Copy message button");
    let prompt = solidcraft_ui_registry::rect_of("agent_chat:msg:0").expect("the prompt's message area");
    let reply = solidcraft_ui_registry::rect_of("agent_chat:msg:1").expect("the reply's message area");
    let row = solidcraft_theme::Tokens::get().control_height;
    assert!(prompt.bottom() - button.y < row, "the bubble ends {} below its button", prompt.bottom() - button.y);
    assert!(reply.top() - button.y < 2.0 * row, "the reply starts {} below the prompt's button", reply.top() - button.y);
}

/// A short prompt's bubble is as wide as its lines and its Copy message button, at the right
/// edge of the conversation, instead of spanning most of the panel (#14738).
#[test]
fn a_short_prompt_has_a_bubble_as_wide_as_its_content() {
    // Kept to the end: the published handles and rects are its last frame's.
    let _h = chat_with_copiable_messages();
    let bubble = solidcraft_ui_registry::rect_of("agent_chat:bubble:0").expect("the prompt's bubble");
    let button = solidcraft_ui_registry::handle_at("agent_chat:copy:0").expect("the prompt's Copy message button");
    let reply = solidcraft_ui_registry::rect_of("agent_chat:msg:1").expect("the reply's message area");
    assert!(bubble.width() < 0.5 * reply.width(), "the bubble is {} wide in a conversation {} wide", bubble.width(), reply.width());
    assert!((bubble.right() - reply.right()).abs() < 1.0, "the bubble ends at {}, the conversation at {}", bubble.right(), reply.right());
    assert!(bubble.contains(button), "the Copy message button {button:?} is in the bubble {bubble:?}");
}

/// The visible button on a reply copies its original Markdown: heading, paragraphs, list and
/// fenced code, not the laid-out text.
#[test]
fn the_copy_message_button_copies_the_reply_as_original_markdown() {
    let mut h = chat_with_copiable_messages();
    let at = solidcraft_ui_registry::handle_at("agent_chat:copy:1").expect("the reply's Copy message button");
    click_at(&mut h, at, egui::PointerButton::Primary);
    assert_eq!(copied_text(&h).as_deref(), Some("# Result\n\nA plate with holes.\n\n```rust\nlet x = 1;\n```"));
}

/// Right-clicking a message opens its menu, and its row copies the same whole reply.
#[test]
fn right_clicking_a_message_offers_copy_message() {
    let mut h = chat_with_copiable_messages();
    let msg = solidcraft_ui_registry::rect_of("agent_chat:msg:1").expect("the reply's message area");
    click_at(&mut h, msg.center(), egui::PointerButton::Secondary);
    h.frames(1); // let the popup settle at its final place before clicking its row
    let item = solidcraft_ui_registry::handle_at("agent_chat:copy_menu:1").expect("the right-click menu's Copy message row");
    click_at(&mut h, item, egui::PointerButton::Primary);
    assert_eq!(copied_text(&h).as_deref(), Some("# Result\n\nA plate with holes.\n\n```rust\nlet x = 1;\n```"));
}

/// Right-clicking selected reply text keeps the selection, and the menu's Copy row copies just
/// that text, not the whole reply and not the selected CAD body (#10882). Without a selection the
/// menu offers only Copy message.
#[test]
fn right_clicking_selected_reply_text_keeps_it_and_copies_only_it() {
    let mut h = transcript_clipboard_harness(crate::ui_kit::LayoutMode::Docked);
    let at = transcript_text_position(&h);
    // A double click selects the word "Transcript".
    transcript_click(&mut h, at);
    transcript_click(&mut h, at);
    h.frames(1);
    assert_eq!(crate::ui_kit::selected_label_text(&h.ctx).as_deref(), Some("Transcript"), "the double click selects one word");

    click_at(&mut h, at, egui::PointerButton::Secondary);
    h.frames(1); // let the popup settle at its final place before clicking its row
    assert_eq!(crate::ui_kit::selected_label_text(&h.ctx).as_deref(), Some("Transcript"), "the right-click keeps the selection");
    let item = solidcraft_ui_registry::handle_at("agent_chat:copy_selection_menu:0").expect("the menu's Copy row for the selection");
    assert!(solidcraft_ui_registry::handle_at("agent_chat:copy_menu:0").is_some(), "Copy message stays in the menu");
    click_at(&mut h, item, egui::PointerButton::Primary);
    assert_eq!(copied_text(&h).as_deref(), Some("Transcript"), "only the selected word");
    assert!(h.app.copied_bodies.is_empty(), "copying text must not copy a CAD body");

    // The click on the row ended the selection: the next menu has no Copy row.
    let msg = solidcraft_ui_registry::rect_of("agent_chat:msg:0").expect("the reply's message area");
    click_at(&mut h, msg.center(), egui::PointerButton::Secondary);
    h.frames(1);
    assert!(solidcraft_ui_registry::handle_at("agent_chat:copy_menu:0").is_some(), "the menu is open");
    assert!(solidcraft_ui_registry::handle_at("agent_chat:copy_selection_menu:0").is_none(), "no selection, no Copy row");
}

/// A reply that is still streaming copies the stable text received so far.
#[test]
fn a_streaming_reply_copies_the_text_received_so_far() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "half a repl".into() });
    h.frames(3);
    let at = solidcraft_ui_registry::handle_at("agent_chat:copy:0").expect("the streaming reply's button");
    click_at(&mut h, at, egui::PointerButton::Primary);
    assert_eq!(copied_text(&h).as_deref(), Some("half a repl"));
}

/// A picture-only prompt has no text to copy: no button, no menu, and a thought has none
/// either — the clipboard is never overwritten with an empty string.
#[test]
fn a_picture_only_prompt_and_a_thought_have_no_copy_message_action() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    h.app.agent_chat.items.push(Item::User {
        text: String::new(),
        image: true,
        pictures: Vec::new(),
        files: Vec::new(),
        context: Context::default(),
        quotes: Vec::new(),
    });
    h.app.agent_chat.items.push(Item::Agent { thought: true, text: "pondering".into() });
    h.frames(3);
    assert!(solidcraft_ui_registry::handle_at("agent_chat:copy:0").is_none(), "a picture-only prompt hides the text-copy action");
    assert!(solidcraft_ui_registry::handle_at("agent_chat:copy:1").is_none(), "a thought has no copy action");
    assert!(h.widget("Copy message").is_none(), "nothing to click");
}

/// #17072: a reply's thinking starts folded under a Thinking header, and its arrow opens it;
/// with `agent_thinking_folded` off it is shown open, as before.
#[test]
fn a_thought_starts_folded_and_its_arrow_opens_it() {
    for folded in [true, false] {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.preferences.agent_thinking_folded = folded;
        h.call("ui.agent_chat", json!({"open": true}));
        h.frames(3);
        h.app.agent_chat.items.push(Item::Agent { thought: true, text: "pondering the plate".into() });
        h.frames(3);
        assert!(h.widget("Thinking").is_some(), "the header, folded = {folded}");
        assert_eq!(h.widget("pondering the plate").is_some(), !folded, "the thinking shows only when open");
        let arrow = solidcraft_ui_registry::handle_at("agent_chat:thought:0").expect("the thought's arrow");
        h.call("ui.click", json!({"x": arrow.x, "y": arrow.y}));
        h.frames(3);
        assert_eq!(h.widget("pondering the plate").is_some(), folded, "the arrow turns it over");
    }
}

fn shared_assistant_harness() -> (crate::scenario::Harness, Script) {
    let mut h = narrow_chat();
    h.app.home.open = false;
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.app.preferences.ai_features = true;
    h.app.preferences.agent_chat_popped = false;
    h.app.preferences.language = "en".into();
    let script = Script::default();
    h.app.agent_chat.backend = Some(Box::new(script.clone()));
    h.app.agent_chat.state = Some(State::Ready);
    h.app.agent_chat.input = "Retained responsive composer draft".into();
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "A retained conversation".into() });
    h.app.run("sketch.create", json!({"plane":"XY","name":"Retained profile"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let feature = h.app.session.doc.features[0].id;
    h.app.run("select.set", json!({"items":[solidcraft_engine::Sel::Feature { id: feature }]})).unwrap();
    h.frames(6);
    assert!(h.app.panel_runtime().is_some());
    assert!(h.app.agent_chat.detecting.is_none(), "the deterministic discovery fixture starts no worker");
    assert!(script.calls().is_empty());
    (h, script)
}

#[test]
fn add_agent_copies_an_install_command_without_interrupting_the_chat() {
    use solidcraft_ui_registry::handle_at;

    const INSTALL: &str = "npm install -g @agentclientprotocol/codex-acp";
    let (mut h, script) = shared_assistant_harness();
    h.app.agent_chat.running_id = "claude".into();
    h.app.agent_chat.agent_id = Some("claude".into());
    h.app.agent_chat.picking = Some(false);
    h.app.agent_chat.detection = Some(discover::Detection {
        found: vec![discover::Found {
            id: "claude",
            name: "Claude Code",
            argv: vec!["claude-agent-acp".into()],
            version: Some("1.0".into()),
            login: discover::Login::Unknown,
            problem: None,
            install: "",
        }],
        missing: vec![discover::Missing { id: "codex", name: "Codex", install: INSTALL }],
        ..Default::default()
    });
    h.frames(3);

    let switcher = handle_at("agent_chat:switcher").expect("the connected agent switcher");
    click_at(&mut h, switcher, egui::PointerButton::Primary);
    h.frames(2);
    let add = handle_at("dialog:list:add").expect("Add agent in the switcher");
    click_at(&mut h, add, egui::PointerButton::Primary);
    h.frames(3);
    assert!(h.app.agent_chat.settings.add.is_some(), "the switcher opens Add agent");

    let missing = handle_at("dialog:section:Not installed").expect("Add agent lists installation instructions");
    click_at(&mut h, missing, egui::PointerButton::Primary);
    h.frames(3);
    assert!(h.widget(INSTALL).is_some(), "the complete Codex installation command is visible");
    let copy = handle_at("sc_ai_add_missing:copy:codex").expect("the Codex Copy button");
    click_at(&mut h, copy, egui::PointerButton::Primary);
    assert_eq!(copied_text(&h).as_deref(), Some(INSTALL));

    let cancel = handle_at("dialog:cancel").expect("the Add agent Cancel button");
    click_at(&mut h, cancel, egui::PointerButton::Primary);
    h.frames(2);
    assert!(h.app.agent_chat.settings.add.is_none());
    assert_eq!(h.app.agent_chat.state(), State::Ready);
    assert_eq!(h.app.agent_chat.running_id, "claude");
    assert!(h.app.agent_chat.backend.is_some());
    assert!(matches!(h.app.agent_chat.items.as_slice(), [Item::Agent { text, .. }] if text == "A retained conversation"));
    assert_eq!(h.app.agent_chat.input, "Retained responsive composer draft");
    assert!(script.calls().is_empty(), "no action was sent to the current agent");
}

fn shared_assistant_float(h: &mut crate::scenario::Harness, width: f32, height: f32) {
    use solidcraft_engine::panels::{Destination, InstanceId, LayoutAction, Mutation, Point, SectionId, SectionLocation, Size};
    let instance = InstanceId::new("assistant").unwrap();
    let source = h.app.panel_runtime().unwrap().layout().layout().containing(&instance).unwrap();
    let origin = Point { x: 300.0, y: 200.0 };
    let size = Size { width, height };
    let mutation = if matches!(source.location, SectionLocation::Floating { .. }) {
        Mutation::SetFloatingRect { section: source.id.clone(), origin, size }
    } else {
        Mutation::Move {
            instance,
            destination: Destination::NewSection {
                section: SectionId::new("responsive-assistant").unwrap(),
                index: 0,
                location: SectionLocation::Floating { origin },
                size,
            },
        }
    };
    h.app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations: vec![mutation] }).unwrap();
    h.frames(6);
}

fn shared_assistant_body(h: &crate::scenario::Harness) -> egui::Rect {
    let body = h.app.universal_panel_frame().unwrap().layout.sections.iter().find(|panel| panel.instance.0 == "assistant").unwrap().body.unwrap();
    egui::Rect::from_min_size(egui::pos2(body.origin.x, body.origin.y), egui::vec2(body.size.width, body.size.height))
}

/// #15087: in a short docked Assistant, the sign-in box scrolls above the message box.
#[test]
fn a_long_sign_in_box_scrolls_inside_a_short_docked_assistant() {
    use solidcraft_ui_registry::{handle_at, rect_of};
    let (mut h, _script) = shared_assistant_harness();
    h.app.ui.show_browser = true;
    h.app.ui.show_timeline = true;
    h.call("ui.resize", json!({"width":960,"height":600}));
    let terminal = |id: &str, name: &str, flag: &str| acp::AuthMethod {
        id: id.into(),
        name: name.into(),
        description: format!("Sign in with {name}"),
        kind: acp::AuthKind::Terminal { args: vec!["--cli".into(), "auth".into(), "login".into(), flag.into()], command: None },
    };
    h.app.agent_chat.argv = vec!["standin-agent".into()];
    h.app.agent_chat.auth = vec![terminal("console", "Console", "--console"), terminal("subscription", "Subscription", "--claudeai")];
    // A new chat: its tip is drawn below the sign-in box, where the conversation goes.
    h.app.agent_chat.items.clear();
    h.app.agent_chat.input.clear();
    h.app.agent_chat.state = Some(State::NeedsAuth);
    h.frames(8);
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 600.0));
    let body = shared_assistant_body(&h);
    let composer = rect_of("agent_chat:composer_footer").expect("the message box");
    let providers = rect_of("agent_chat:providers").expect("the sign-in box's scroll area");
    let conversation = rect_of("agent_chat:conversation").expect("the conversation");
    assert!(window.expand(1.0).contains_rect(body), "the Assistant {body:?} fits the window");
    assert!(body.expand(1.0).contains_rect(composer), "the message box {composer:?} stays inside {body:?}");
    assert!(providers.bottom() <= composer.top() + 1.0, "the sign-in box {providers:?} ends above the message box {composer:?}");
    assert!(conversation.bottom() <= composer.top() + 1.0, "the conversation {conversation:?} ends above the message box {composer:?}");
    for _ in 0..10 {
        if handle_at("agent_chat:auth_retry").is_some_and(|at| providers.contains(at)) {
            break;
        }
        h.call("ui.scroll", json!({"x":providers.center().x,"y":providers.center().y,"delta":-300}));
        h.frames(4);
    }
    let at = handle_at("agent_chat:auth_retry").expect("the I've signed in button is drawn");
    assert!(providers.contains(at), "scrolling the sign-in box brings I've signed in: connect again {at:?} into view {providers:?}");
}

/// #21643: in a short docked Assistant, the card that waits for Allow or Deny stays in view
/// above the message box, with its buttons: the agent list above gives up its room first.
#[test]
fn a_waiting_allow_card_stays_in_view_in_a_short_docked_assistant() {
    use solidcraft_ui_registry::{handle_at, rect_of};
    let (mut h, _script) = shared_assistant_harness();
    h.app.ui.show_browser = true;
    h.app.ui.show_timeline = true;
    h.app.agent_chat.state = Some(State::Busy);
    h.app.agent_chat.items.push(Item::Approval {
        id: 1,
        title: "Save a copy of the design to /tmp/copy.solidcraft".into(),
        tool: "file.save".into(),
        answer: None,
    });
    // The report's 1280x720 and 1000x625 at 125 %, and 800x500 at 100 %. Its 800x500 at 125 %
    // (640x400 points) leaves the docked Assistant less height than the message box needs.
    for (width, height) in [(1280.0, 720.0), (1024.0, 576.0), (800.0, 500.0)] {
        h.call("ui.resize", json!({"width": width, "height": height}));
        h.frames(8);
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
        let body = shared_assistant_body(&h);
        let composer = rect_of("agent_chat:composer_footer").expect("the message box");
        let conversation = rect_of("agent_chat:conversation").expect("the conversation");
        assert!(window.expand(1.0).contains_rect(body), "{width}x{height}: the Assistant {body:?} fits the window");
        assert!(body.expand(1.0).contains_rect(composer), "{width}x{height}: the message box {composer:?} stays inside {body:?}");
        assert!(
            conversation.bottom() <= composer.top() + 1.0,
            "{width}x{height}: the conversation {conversation:?} ends above the message box {composer:?}"
        );
        for button in ["agent_chat:allow", "agent_chat:always", "agent_chat:deny"] {
            let at = handle_at(button).expect("the card's buttons are drawn");
            assert!(conversation.contains(at), "{width}x{height}: {button} {at:?} shows in the conversation {conversation:?}");
        }
    }
    // Answered, the card no longer claims room: the agent list gets its share back.
    if let Some(Item::Approval { answer, .. }) = h.app.agent_chat.items.last_mut() {
        *answer = Some(false);
    }
    h.frames(8);
    let free = rect_of("agent_chat:providers").expect("the agent list").height();
    h.app.agent_chat.items.push(Item::Approval { id: 2, title: "Save again".into(), tool: "file.save".into(), answer: None });
    h.frames(8);
    let waiting = rect_of("agent_chat:providers").expect("the agent list").height();
    h.app.agent_chat.items.pop();
    h.frames(8);
    let back = rect_of("agent_chat:providers").expect("the agent list").height();
    assert!(waiting < free, "a waiting card takes room from the agent list ({waiting} vs {free})");
    assert!((back - free).abs() < 1.0, "with no card waiting the agent list has its room back ({back} vs {free})");
}

#[test]
fn shared_assistant_wide_and_compact_present_real_regions_without_losing_the_composer_selection() {
    use solidcraft_engine::panels::{Destination, InstanceId, LayoutAction, Mutation, SectionId, SectionLocation, Size, Zone};
    let (mut h, script) = shared_assistant_harness();
    let input = egui::Id::unique("sc_agent_chat_input");
    h.ctx.memory_mut(|memory| memory.request_focus(input));
    h.frames(2);
    let mut editor = egui::TextEdit::load_state(&h.ctx, input).unwrap();
    editor.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(2), egui::text::CCursor::new(10))));
    editor.store(&h.ctx, input);
    h.frame();
    let caret = egui::TextEdit::load_state(&h.ctx, input).unwrap().cursor.char_range();
    assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(input), "the docked composer starts focused");
    let response = h.ctx.read_response(input).unwrap();
    assert!(response.enabled() && response.interact_rect.is_positive(), "the focused composer is live and interactable");
    assert!(!caret.unwrap().is_empty(), "exercise a real selection before moving the panel");
    let draft = h.app.agent_chat.input.clone();
    let document = h.app.session.doc.clone();
    let model = h.app.session.model.state();
    let selection = h.app.session.selection.clone();
    let camera = h.app.cam;
    let session = h.app.session.uid;
    let revision = h.app.session.revision;
    let undo = h.app.session.undo.len();
    let dirty = h.app.session.is_dirty();
    let controllers = h.app.panel_runtime().unwrap().controller_count();
    for (width, height, wide) in [(900.0, 420.0, true), (500.0, 340.0, false)] {
        shared_assistant_float(&mut h, width, height);
        let body = shared_assistant_body(&h);
        assert!(body.width() > body.height(), "both cases exercise the Wide host flow");
        let conversation = solidcraft_ui_registry::rect_of("agent_chat:conversation").unwrap();
        let composer = solidcraft_ui_registry::rect_of("agent_chat:composer_footer").unwrap();
        let switcher = solidcraft_ui_registry::rect_of("agent_chat:switcher").unwrap();
        assert!(body.expand(1.0).contains_rect(conversation));
        assert!(body.expand(1.0).contains_rect(composer));
        assert!(body.expand(1.0).contains_rect(switcher));
        if wide {
            assert!(conversation.right() <= composer.left(), "a viable Wide body puts the real transcript beside its composer");
            assert!(conversation.right() <= switcher.left(), "provider controls share the composer's column");
            assert!(conversation.height() > composer.height(), "the transcript can use the full height of its own column");
        } else {
            assert!(conversation.bottom() <= composer.top() + 1.0, "a compact Wide body falls back to the existing vertical composition");
            assert!(conversation.left() < composer.right() && composer.left() < conversation.right());
        }
        assert_eq!(h.app.agent_chat.input, draft);
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(input));
        assert_eq!(egui::TextEdit::load_state(&h.ctx, input).unwrap().cursor.char_range(), caret);
    }
    h.app.preferences.language = "ar".into();
    shared_assistant_float(&mut h, 900.0, 420.0);
    let conversation = solidcraft_ui_registry::rect_of("agent_chat:conversation").unwrap();
    let composer = solidcraft_ui_registry::rect_of("agent_chat:composer_footer").unwrap();
    assert!(composer.right() <= conversation.left(), "Wide mirrors the two real regions in RTL");
    assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(input), "RTL keeps the composer focused");
    assert_eq!(egui::TextEdit::load_state(&h.ctx, input).unwrap().cursor.char_range(), caret);
    h.app.preferences.language = "en".into();
    h.app
        .dispatch_panel_layout(LayoutAction::Apply {
            expected_revision: None,
            mutations: vec![Mutation::Move {
                instance: InstanceId::new("assistant").unwrap(),
                destination: Destination::NewSection {
                    section: SectionId::new("responsive-assistant-side").unwrap(),
                    index: 0,
                    location: SectionLocation::Dock { zone: Zone::Right },
                    size: Size { width: 360.0, height: 420.0 },
                },
            }],
        })
        .unwrap();
    h.frames(6);
    let conversation = solidcraft_ui_registry::rect_of("agent_chat:conversation").unwrap();
    let composer = solidcraft_ui_registry::rect_of("agent_chat:composer_footer").unwrap();
    assert!(conversation.bottom() <= composer.top() + 1.0);
    assert_eq!(h.app.agent_chat.input, draft);
    assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(input));
    assert_eq!(egui::TextEdit::load_state(&h.ctx, input).unwrap().cursor.char_range(), caret);
    assert_eq!(h.app.session.uid, session);
    assert!(Arc::ptr_eq(&h.app.session.doc, &document));
    assert!(Arc::ptr_eq(&h.app.session.model.state(), &model));
    assert_eq!(h.app.session.selection, selection);
    assert_eq!(h.app.cam, camera);
    assert_eq!(h.app.session.revision, revision);
    assert_eq!(h.app.session.undo.len(), undo);
    assert_eq!(h.app.session.is_dirty(), dirty);
    assert_eq!(h.app.panel_runtime().unwrap().controller_count(), controllers);
    assert!(script.calls().is_empty(), "changing presentation must not submit, cancel or restart the retained service");
}

#[test]
fn shared_assistant_transcript_keeps_its_scroll_position_through_responsive_width_changes() {
    use solidcraft_engine::panels::{Destination, InstanceId, LayoutAction, Mutation, SectionId, SectionLocation, Size, Zone};
    let (mut h, script) = shared_assistant_harness();
    h.app.agent_chat.items = (0..80).map(|n| Item::Agent { thought: false, text: format!("Parts list row {n}") }).collect();
    shared_assistant_float(&mut h, 900.0, 420.0);
    assert_eq!(rows_in_view(&h).last().unwrap().0, 79);
    let conversation = solidcraft_ui_registry::rect_of("agent_chat:conversation").unwrap();
    h.call("ui.scroll", json!({"x":conversation.center().x,"y":conversation.center().y,"delta":1200}));
    h.frames(30);
    let before = rows_in_view(&h).first().unwrap().0;
    assert!(before > 0 && before < 70, "exercise a middle position, not an automatic endpoint");
    for width in [1040.0, 900.0] {
        shared_assistant_float(&mut h, width, 420.0);
        let after = rows_in_view(&h).first().unwrap().0;
        assert!(before.abs_diff(after) <= 1, "fixed-height short messages keep their scroll anchor across a width change: {before} → {after}");
        assert!(!rows_in_view(&h).iter().any(|row| row.0 == 79), "a reparent must not reset stick-to-bottom");
    }
    h.app
        .dispatch_panel_layout(LayoutAction::Apply {
            expected_revision: None,
            mutations: vec![Mutation::Move {
                instance: InstanceId::new("assistant").unwrap(),
                destination: Destination::NewSection {
                    section: SectionId::new("scrolled-assistant-side").unwrap(),
                    index: 0,
                    location: SectionLocation::Dock { zone: Zone::Right },
                    size: Size { width: 360.0, height: 420.0 },
                },
            }],
        })
        .unwrap();
    h.frames(6);
    let after = rows_in_view(&h).first().unwrap().0;
    assert!(before.abs_diff(after) <= 1, "returning to Tall retains the same transcript scroll anchor: {before} → {after}");
    assert!(script.calls().is_empty());
    assert!(h.app.agent_chat.backend.is_some());
}

#[test]
fn shared_assistant_header_uses_live_status_and_one_click_starts_one_new_chat() {
    use crate::panel_runtime::{HostControlTarget, HostPointerTarget};
    use solidcraft_engine::panels::{ControlId, InstanceId};
    let (mut h, script) = shared_assistant_harness();
    shared_assistant_float(&mut h, 900.0, 420.0);
    let assistant = InstanceId::new("assistant").unwrap();
    for state in [State::Ready, State::Busy, State::NeedsAuth, State::Exited, State::Failed] {
        h.app.agent_chat.state = Some(state);
        h.frames(2);
        let presentation = h.app.panel_runtime().unwrap().instance_presentation(&assistant).unwrap();
        assert_eq!(presentation.status.as_deref(), Some(state.label()));
        assert_eq!(presentation.attention, matches!(state, State::NeedsAuth | State::Exited | State::Failed));
    }
    h.app.agent_chat.state = Some(State::Ready);
    h.app.agent_chat.items.push(Item::Permission {
        key: 42,
        title: "Review this local request".into(),
        options: Vec::new(),
        answer: None,
        plan: None,
    });
    h.frames(2);
    let presentation = h.app.panel_runtime().unwrap().instance_presentation(&assistant).unwrap();
    assert_eq!(presentation.status.as_deref(), Some(tr!("ui.assistant_waiting", count = "1").as_str()));
    assert!(presentation.attention);
    assert_eq!(h.app.agent_chat.waiting(), 1, "rendering status never answers the pending request");
    h.app.agent_chat.items.pop();
    h.app.agent_chat.pending.push(Pending {
        text: "Keep this queued request until confirmation".into(),
        image: false,
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
        request: None,
        from_control: false,
        control_tab: None,
    });
    h.app.preferences.agents =
        (0..24).map(|n| agents::AgentConfig { id: format!("review-{n}"), name: format!("Review provider {n}"), ..Default::default() }).collect();
    h.app.agent_chat.picking = Some(true);
    h.frames(4);
    let providers = solidcraft_ui_registry::rect_of("agent_chat:providers").unwrap();
    assert!(providers.contains(solidcraft_ui_registry::handle_at("agent_chat:pick:review-0").unwrap()));
    h.call("ui.scroll", json!({"x":providers.center().x,"y":providers.center().y,"delta":-900}));
    h.frames(30);
    let providers = solidcraft_ui_registry::rect_of("agent_chat:providers").unwrap();
    let switcher = solidcraft_ui_registry::rect_of("agent_chat:switcher").unwrap();
    assert!(
        switcher.bottom() < providers.top() - solidcraft_theme::Tokens::get().control_height * 4.0,
        "the real provider scroller is far from its top before New Chat"
    );
    assert!(script.calls().is_empty(), "scrolling the deterministic provider list starts no agent");
    let target = HostControlTarget::Pointer(HostPointerTarget::HeaderAction { instance: assistant, action: ControlId::new("new-chat").unwrap() });
    let control = h.app.universal_panel_frame().unwrap().controls.iter().find(|control| control.target == target).unwrap();
    let at = egui::pos2(control.bounds.origin.x + control.bounds.size.width / 2.0, control.bounds.origin.y + control.bounds.size.height / 2.0);
    click_at(&mut h, at, egui::PointerButton::Primary);
    h.frames(4);
    assert!(h.app.agent_chat.confirm_new);
    assert_eq!(h.app.agent_chat.pending.len(), 1);
    assert!(script.calls().is_empty(), "opening confirmation cannot invoke New Chat early");
    let confirm = solidcraft_ui_registry::rect_of("agent_chat:new_confirm").unwrap();
    let providers = solidcraft_ui_registry::rect_of("agent_chat:providers").unwrap();
    let composer = solidcraft_ui_registry::rect_of("agent_chat:composer_footer").unwrap();
    assert!(providers.expand(1.0).contains_rect(confirm), "a newly requested confirmation is fully visible inside the actual provider clip");
    assert!(shared_assistant_body(&h).contains_rect(confirm));
    assert!(confirm.left() >= composer.left(), "the real confirmation remains reachable in the interaction column");
    click_at(&mut h, confirm.center(), egui::PointerButton::Primary);
    h.frames(4);
    assert_eq!(script.calls().iter().filter(|call| call.as_str() == "new_session").count(), 1);
    assert!(!script.calls().iter().any(|call| call.starts_with("prompt:") || call == "cancel"));
    assert_eq!(h.app.agent_chat.input, "Retained responsive composer draft");
    assert!(h.app.agent_chat.items.is_empty());
}

/// A picker that takes a typed model id says so in its search hint; one that doesn't keeps the
/// plain hint (#14369).
#[test]
fn the_model_search_hint_says_when_an_id_can_be_typed() {
    crate::i18n::install();
    assert_eq!(model_search_hint(false), "Search models…");
    assert_eq!(model_search_hint(true), "Search, or type any model id…");
}

/// Enter sends the box's text with its picks, wherever the caret is; so does `send_input` on the
/// control channel (the box is emptied, the picks go with the message).
#[test]
fn enter_and_the_control_channel_send_the_box_with_its_pills() {
    let mut h = crate::scenario::Harness::new();
    // This test exercises sending and its context; an agent is configured. The separate
    // empty-installation test covers the deliberately disabled Send action (#18763).
    h.app.preferences.agents.push(agents::AgentConfig { id: "test-agent".into(), name: "Test agent".into(), ..Default::default() });
    h.call("ui.agent_chat", json!({"open": true}));
    let sels = box_selection(&mut h.app);
    h.app.agent_chat.input = "put it ".into();
    pick_pill(&mut h.app, 7, &sels[3..]);
    h.app.agent_chat.input.push_str("here");
    h.app.agent_chat.caret_to = Some(3);
    h.frames(4);
    h.step(&json!({"key": "Enter"})).expect("key");
    h.frames(4);
    let last_user = |h: &crate::scenario::Harness| h.app.agent_chat.items.iter().rev().find(|i| matches!(i, Item::User { .. })).cloned();
    let Some(Item::User { text, context, .. }) = last_user(&h) else { panic!("Enter sent it: {:?}", h.app.agent_chat.input) };
    assert!(text.contains("«1: Body1»") && context.groups.len() == 1, "{text}");
    assert!(h.app.agent_chat.input.is_empty() && h.app.agent_chat.pills.is_empty());
    // The same through the control channel.
    h.app.agent_chat.items.clear();
    h.app.agent_chat.input = "again ".into();
    pick_pill(&mut h.app, 6, &sels[3..]);
    let reply = h.call("ui.agent_chat", json!({}));
    assert!(reply["result"]["input"].as_str().is_some_and(|t| t.contains("«")), "the status shows the box");
    h.call("ui.agent_chat", json!({"send_input": true}));
    assert!(matches!(last_user(&h), Some(Item::User { context, .. }) if context.groups.len() == 1), "the control channel sent it");
    assert!(h.app.agent_chat.input.is_empty());
    assert!(h.app.agent_chat.pills.is_empty(), "the picks went with the message");
}

/// Two entries that read the same but stand for different things light their own things: what
/// was lit last is kept only for the very same entries.
#[test]
fn entries_that_read_the_same_light_their_own_things() {
    use solidcraft_engine::Sel;
    let (mut app, _script, _ctx) = app_with_script();
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).expect("Body1");
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).expect("Body2");
    let bodies = app.session.world_state().map(|s| s.bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(bodies, ["Body1", "Body2"]);
    // One cache for both, as the chat keeps one.
    let mut cache = None;
    let entry = |name: &str| context::Entry {
        kind: context::Kind::Body,
        label: "Body".into(),
        detail: String::new(),
        sels: vec![Sel::Body { name: name.into() }],
        names: Vec::new(),
        vertex_document: None,
        group: 1,
        cut: None,
        attached: false,
    };
    let (first, second) = (entry("Body1"), entry("Body2"));
    assert_eq!(lit(&mut cache, &app.session, std::iter::once(&first)), first.sels);
    assert_eq!(lit(&mut cache, &app.session, std::iter::once(&second)), second.sels, "not the first one's");
}

/// A pill (or chip) lights the face it was made for even after an edit has renumbered the faces:
/// the face is found by its persistent name, not by the number it had; one that has gone lights
/// nothing.
#[test]
fn a_chip_lights_its_face_by_name_after_the_faces_are_renumbered() {
    use solidcraft_engine::Sel;
    let (mut app, _script, _ctx) = app_with_script();
    app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).expect("a box");
    let faces = app.session.execute("model.faces", &json!({"body": "Body1"})).expect("faces")["faces"].as_array().cloned().unwrap_or_default();
    let at = |v: &Value| cad_values::Vec3::new(v[0].as_f64().unwrap_or(0.0), v[1].as_f64().unwrap_or(0.0), v[2].as_f64().unwrap_or(0.0));
    let pick = |f: &Value| Sel::Face { body: "Body1".into(), index: f["index"].as_u64().unwrap_or(0) as usize, point: at(&f["point"]) };
    let (first, last) = (faces.first().expect("faces").clone(), faces.last().expect("faces").clone());
    assert_ne!(first["index"], last["index"]);
    let sel = pick(&last);
    let mut entry = context::describe(&mut app.session, std::slice::from_ref(&sel)).items[0].clone();
    let mut names = context::NameCache::new();
    assert_eq!(context::current_sels(&app.session, &entry, &mut names), vec![sel.clone()], "untouched: as picked");
    // An edit has renumbered the faces: the chip still holds the number it was made with (here the
    // number of another face), and the name of the face it stands for.
    let was = entry.sels.clone();
    entry.sels = vec![pick(&first)];
    entry.names = context::describe(&mut app.session, &was).items[0].names.clone();
    let lit = context::current_sels(&app.session, &entry, &mut names);
    assert!(
        matches!(lit.as_slice(), [Sel::Face { index, .. }] if Some(*index as u64) == last["index"].as_u64()),
        "the face of the name is lit, not the one of the stale number: {lit:?}"
    );
    // A name no face has any more: gone, lights nothing.
    entry.names = vec!["F99:nowhere".into()];
    assert!(context::current_sels(&app.session, &entry, &mut names).is_empty());
}

/// #43290: a cut keeps the body and one corner, but removes the other.
#[test]
fn vertex_pills_follow_the_cut_in_the_box_queue_and_transcript() {
    use cad_values::Vec3;
    use solidcraft_engine::{Sel, Session};
    let (mut app, script, ctx) = app_with_script();
    app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    *app.agent_chat.attach_selection = false;
    let corners = [Vec3::new(40.0, 30.0, 20.0), Vec3::ZERO].map(|point| Sel::Vertex { body: "Body1".into(), point });
    control(&mut app, &ctx, &json!({"open": true})).unwrap();
    // The first message is sent, the second waits behind it and the third is still being typed.
    for n in 0..3 {
        app.agent_chat.input = "Compare ".into();
        for corner in &corners {
            let at = app.agent_chat.input.chars().count();
            pick_pill(&mut app, at, std::slice::from_ref(corner));
            app.agent_chat.input.push(' ');
        }
        if n < 2 {
            let text = std::mem::take(&mut app.agent_chat.input);
            send(&mut app, &ctx, text);
        }
    }
    let at = app.agent_chat.items.iter().position(|i| matches!(i, Item::User { .. })).unwrap();
    let Item::User { text, context: original, .. } = &app.agent_chat.items[at] else { panic!("sent item") };
    let (text, original) = (text.clone(), original.clone());
    let check = |app: &mut SolveApp, flags: [bool; 2]| {
        refresh_gone(app);
        assert_eq!(app.agent_chat.gone.sent[&at], flags);
        assert_eq!(app.agent_chat.gone.pending[0], flags);
        assert_eq!(app.agent_chat.gone.pills, flags);
        assert_eq!(app.agent_chat.gone.historical, flags);
        let picked = composer_context_json(app);
        for (i, corner) in corners.iter().enumerate() {
            let item = &picked[i]["items"][0];
            assert_eq!(item["names"] == json!([]), flags[i]);
            assert_eq!(item["detail"].as_str().unwrap().contains("historical point only"), flags[i]);
            let group = (i + 1) as u32;
            for hover in [
                panel::Hovered::Pill(app.agent_chat.pills[i].id),
                panel::Hovered::Group { sent: true, at, group },
                panel::Hovered::Group { sent: false, at: 0, group },
            ] {
                app.agent_chat.hovered = Some(hover);
                light_hovered(app);
                let expected = if flags[i] { &[][..] } else { std::slice::from_ref(corner) };
                assert_eq!(hovered_chip(app), expected);
            }
        }
        let Item::User { text: shown, context: saved, .. } = &app.agent_chat.items[at] else { panic!("sent item") };
        assert_eq!((shown, saved), (&text, &original));
    };
    let document_id = app.session.document_id.clone();
    let check_original = |app: &mut SolveApp, cut: bool| {
        assert_eq!(app.session.document_id, document_id);
        check(app, [cut, false]);
    };
    check_original(&mut app, false);
    app.run("solid.box", json!({"operation":"cut","targets":["Body1"],"length":10,"width":10,"height":10,"corner":[35,25,15]})).unwrap();
    check_original(&mut app, true);
    app.run("edit.undo", json!({})).unwrap();
    check_original(&mut app, false);
    app.run("edit.redo", json!({})).unwrap();
    check_original(&mut app, true);

    // A close and reopen of the panel leaves both markers and their message intact.
    control(&mut app, &ctx, &json!({"open": false})).unwrap();
    control(&mut app, &ctx, &json!({"open": true})).unwrap();
    check_original(&mut app, true);
    // Reopening the same bytes creates a different open document, even with cached geometry.
    let bytes = app.session.design_container(solidcraft_engine::io::DesignCompression::Fast, false, true).unwrap();
    for reuse in [false, true] {
        let reopened = Session::opened_container_at(&bytes, "corners.sc", Default::default(), reuse).unwrap().0;
        let running = std::mem::replace(&mut app.session, reopened);
        assert_ne!(app.session.document_id, running.document_id);
        check(&mut app, [true, true]);
        // A fresh pick still finds the surviving corner in the reopened document.
        let fresh = context::describe(&mut app.session, &corners[1..]);
        assert_eq!(lit(&mut None, &app.session, fresh.items.iter()), corners[1..]);
        app.session = running;
        check_original(&mut app, true);
    }
    ended(&script, "");
    poll(&mut app, &ctx);
    let prompt = script.calls().pop().expect("queued follow-up");
    assert_eq!(prompt.matches("historical point only").count(), 1, "{prompt}");
}

/// A shared transcript keeps the original picks while the active design changes.
#[test]
fn vertex_pills_in_shared_chat_only_light_in_their_original_document() {
    use cad_values::Vec3;
    use solidcraft_engine::{Sel, doc::naming};
    let (mut app, script, ctx) = app_with_script();
    app.preferences.agent_shared_session = true;
    *app.agent_chat.attach_selection = false;
    app.agent_chat.attach_view = false;
    app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    let point = Vec3::new(40.0, 30.0, 20.0);
    let pick = Sel::Vertex { body: "Body1".into(), point };
    pick_pill(&mut app, 0, std::slice::from_ref(&pick));
    let text = std::mem::take(&mut app.agent_chat.input);
    send(&mut app, &ctx, text);
    ended(&script, "");
    poll(&mut app, &ctx);
    let at = app.agent_chat.items.iter().position(|i| matches!(i, Item::User { .. })).unwrap();
    let Item::User { context, .. } = &app.agent_chat.items[at] else { panic!("sent item") };
    let original = context.clone();
    let check = |app: &mut SolveApp, gone: bool| {
        refresh_gone(app);
        assert_eq!(app.agent_chat.gone.sent[&at], [gone]);
        app.agent_chat.hovered = Some(panel::Hovered::Group { sent: true, at, group: 1 });
        light_hovered(app);
        let expected = if gone { &[][..] } else { std::slice::from_ref(&pick) };
        assert_eq!(hovered_chip(app), expected);
        let Item::User { context, .. } = &app.agent_chat.items[at] else { panic!("sent item") };
        assert_eq!(context, &original);
    };
    check(&mut app, false);
    let origin = [Sel::Vertex { body: "Body1".into(), point: Vec3::ZERO }];
    let first = context::describe(&mut app.session, &origin);
    let mut other = solidcraft_engine_app::session();
    other.execute("solid.box", &json!({"length":60,"width":30,"height":20})).unwrap();
    crate::documents::open_tab(&mut app, other).unwrap();
    // The local name really does resolve in the second box, even at a different point.
    let world = app.session.world_state().unwrap();
    let hit = naming::locate_vertex(world.body("Body1").unwrap(), &original.items[0].names[0], point).unwrap();
    assert!(hit.verified);
    assert_eq!(hit.point, Vec3::new(60.0, 30.0, 20.0));
    check(&mut app, true);
    // At the origin even the coordinates match. The two picks must stay distinct
    // and hovering one must not reuse the other's cached highlight.
    let second = context::describe(&mut app.session, &origin);
    assert_eq!(first.items[0].names, second.items[0].names);
    assert!(!first.items[0].same_item(&second.items[0]));
    let mut cache = None;
    assert_eq!(lit(&mut cache, &app.session, second.items.iter()), origin);
    assert!(lit(&mut cache, &app.session, first.items.iter()).is_empty());
    crate::documents::switch(&mut app, 0);
    check(&mut app, false);
}

/// The two top corners of a shaft with a flat share all their faces. Their
/// numbers tell them apart at the picked points, but cannot prove a move.
#[test]
fn vertex_pills_light_a_numbered_shaft_corner_until_it_is_cut_away() {
    use solidcraft_engine::{Sel, doc::naming};
    let (mut app, _script, _ctx) = app_with_script();
    app.run("solid.cylinder", json!({"radius":10,"height":20,"body_name":"Shaft"})).unwrap();
    let flat = |app: &mut SolveApp, x: i32| {
        app.run("solid.box", json!({"operation":"cut","targets":["Shaft"],"corner":[x,-12,-1],"length":8,"width":24,"height":22})).unwrap();
    };
    flat(&mut app, 6);
    let state = app.session.world_state().unwrap();
    let shaft = state.body("Shaft").unwrap();
    // Use the actual B-rep point as picking does. At x = 6 the top rim meets the flat at y = ±8.
    let point = (0..shaft.body.vertex_count())
        .filter_map(|i| shaft.body.vertex_point(i))
        .find(|p| (p.x - 6.0).abs() < 1e-8 && (p.y - 8.0).abs() < 1e-8 && (p.z - 20.0).abs() < 1e-8)
        .unwrap();
    let pick = Sel::Vertex { body: "Shaft".into(), point };
    pick_pill(&mut app, 0, std::slice::from_ref(&pick));
    let entry = &app.agent_chat.pills[0].context.items[0];
    let name = &entry.names[0];
    assert!(name.contains('~'), "{name}");
    assert!(!naming::locate_vertex(shaft, name, point).unwrap().verified);
    let mut displaced = entry.clone();
    let Sel::Vertex { point: saved, .. } = &mut displaced.sels[0] else { panic!("expected a vertex") };
    saved.x += 1e-8;
    assert!(lit(&mut None, &app.session, std::iter::once(&displaced)).is_empty(), "a nearby point is not enough");
    let check = |app: &mut SolveApp, gone: bool| {
        refresh_gone(app);
        assert_eq!(app.agent_chat.gone.historical, [gone]);
        let detail = composer_context_json(app);
        assert_eq!(detail[0]["items"][0]["detail"].as_str().unwrap().contains("historical point only"), gone);
        app.agent_chat.hovered = Some(panel::Hovered::Pill(app.agent_chat.pills[0].id));
        light_hovered(app);
        let expected = if gone { &[][..] } else { std::slice::from_ref(&pick) };
        assert_eq!(hovered_chip(app), expected);
    };
    check(&mut app, false);
    flat(&mut app, 4);
    check(&mut app, true);
    app.run("edit.undo", json!({})).unwrap();
    check(&mut app, false);
}

#[test]
fn vertex_pills_resolve_at_dispatch_after_startup_or_sign_in() {
    use solidcraft_engine::Sel;
    for (state, restore) in [(State::Starting, false), (State::NeedsAuth, true)] {
        let (mut app, script, ctx) = app_with_script();
        app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        *app.agent_chat.attach_selection = false;
        app.agent_chat.attach_view = false;
        let pick = Sel::Vertex { body: "Body1".into(), point: cad_values::Vec3::new(40.0, 30.0, 20.0) };
        pick_pill(&mut app, 0, &[pick]);
        let cut = |app: &mut SolveApp| {
            app.run("solid.box", json!({"operation":"cut","targets":["Body1"],"length":10,"width":10,"height":10,"corner":[35,25,15]})).unwrap();
        };
        if restore {
            cut(&mut app);
        }
        app.agent_chat.state = Some(state);
        let text = std::mem::take(&mut app.agent_chat.input);
        send(&mut app, &ctx, text);
        assert!(app.agent_chat.queued.is_some() && script.prompts().is_empty());
        if restore {
            app.run("edit.undo", json!({})).unwrap();
        } else {
            cut(&mut app);
        }
        // Dispatch must not depend on a transcript position or today's selection.
        app.agent_chat.items.clear();
        app.session.selection.clear();
        script.report(Event::Ready { agent: "fake".into(), images: false });
        if restore {
            let entries = agents::entries(&app);
            poll_background_events(&mut app.agent_chat, &mut app.session, &app.cam, &mut app.preferences, &app.policy, &entries, false, false);
        } else {
            poll(&mut app, &ctx);
        }
        let prompts = script.prompts();
        assert_eq!(prompts.len(), 1);
        let sent = text_of(&prompts[0]);
        assert!(sent.contains("Vertex of Body1"), "{sent}");
        assert_eq!(sent.matches("Selected in SolidCraft").count(), 1, "{sent}");
        assert_eq!(sent.contains("historical point only"), !restore, "{sent}");
    }
}

#[test]
fn vertex_pills_reject_coincident_replacements_and_legacy_points() {
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let (mut app, _script, _ctx) = app_with_script();
    app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    let pick = Sel::Vertex { body: "Body1".into(), point: Vec3::new(40.0, 30.0, 20.0) };
    let capture = |app: &mut SolveApp| context::describe(&mut app.session, std::slice::from_ref(&pick)).items.remove(0);
    let original = capture(&mut app);
    let almost = Sel::Vertex { body: "Body1".into(), point: Vec3::new(39.999, 30.0, 20.0) };
    let near = context::describe(&mut app.session, &[almost]);
    assert!(near.items[0].names.is_empty(), "a nearby point is not a vertex");
    let mut legacy = original.clone();
    legacy.names.clear();
    let mut cache = None;
    let mut hover = |app: &SolveApp, item: &context::Entry| lit(&mut cache, &app.session, std::iter::once(item));
    assert_eq!(hover(&app, &original).as_slice(), std::slice::from_ref(&pick));
    assert!(hover(&app, &legacy).is_empty(), "a saved coordinate alone proves nothing");
    // A narrower extension reaches the same point from inside the notch. Its end face is new.
    app.run("solid.box", json!({"operation":"cut","targets":["Body1"],"length":10,"width":10,"height":10,"corner":[35,25,15]})).unwrap();
    app.run("solid.box", json!({"operation":"join","targets":["Body1"],"length":6,"width":3,"height":3,"corner":[34,27,17]})).unwrap();
    let replacement = capture(&mut app);
    assert_eq!(hover(&app, &replacement).as_slice(), std::slice::from_ref(&pick), "fresh pick");
    assert!(!original.same_item(&replacement));
    assert!(hover(&app, &original).is_empty());
    assert!(hover(&app, &legacy).is_empty());
}

/// Editing a queued message: the marks that are left keep their groups (numbered 1, 2, ... again), a
/// mark that was taken out drops its picks as in the message box, a mark typed by hand stands for
/// nothing, and what Attach selection added (never placed) stays.
#[test]
fn editing_a_queued_message_keeps_its_marks_and_groups_together() {
    let (mut app, _script, _ctx) = app_with_script();
    let sels = box_selection(&mut app);
    let mut context = context::describe(&mut app.session, &sels[3..]).in_group(1, "Body1");
    context.merge(context::describe(&mut app.session, &sels[2..3]).in_group(2, "the feature"));
    context.merge(context::describe(&mut app.session, &sels[..1]));
    let mut queued = Pending {
        text: "fit «1: Body1» to «2: the feature» now".into(),
        image: false,
        context,
        files: Vec::new(),
        quotes: Vec::new(),
        request: None,
        from_control: false,
        control_tab: None,
    };
    queued.text = "fit «2: the feature» to «9: typed» now".into();
    queued.regroup();
    assert_eq!(queued.text, "fit «1: the feature» to ‹9: typed› now");
    assert_eq!(queued.context.groups, vec![(1, "the feature".to_string())]);
    let group_of = |kind: context::Kind| queued.context.items.iter().find(|i| i.kind == kind).map(|i| i.group);
    assert_eq!(group_of(context::Kind::Feature), Some(1), "the feature is the first mark now");
    assert_eq!(group_of(context::Kind::Body), None, "the body's mark was taken out: its pick is dropped");
    let unplaced: Vec<_> = queued.context.items.iter().filter(|i| i.group == 0).map(|i| i.kind).collect();
    assert_eq!(unplaced, [context::Kind::Element], "the face Attach selection added stays");
}

/// New chat keeps the box as it is, with the picks its marks stand for.
#[test]
fn new_chat_keeps_the_draft_and_its_picks() {
    let (mut app, _script, _ctx) = app_with_script();
    let sels = box_selection(&mut app);
    app.agent_chat.input = "see ".into();
    pick_pill(&mut app, 4, &sels[3..]);
    new_chat(&mut app);
    assert_eq!(app.agent_chat.pills.len(), 1, "the mark is still in the box, and so is what it stands for");
    assert_eq!(pills::spans(&app.agent_chat.input).len(), 1);
}

/// How many times the last frame drew `text` (#11986).
fn drawn(h: &crate::scenario::Harness, text: &str) -> usize {
    let mut n = 0;
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(t) = shape
                && t.galley.text() == text
            {
                n += 1;
            }
        });
    }
    n
}

/// A chat with a scripted agent, open and wide enough for a tool card's whole row (#11986).
fn timed_chat() -> (crate::scenario::Harness, Script) {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    resize_chat(&mut h, 520.0);
    let script = Script::default();
    h.app.agent_chat.backend = Some(Box::new(script.clone()));
    h.app.agent_chat.state = Some(State::Ready);
    h.frames(2);
    (h, script)
}

#[test]
fn current_stage_follows_the_active_plan_above_the_conversation() {
    let (mut h, script) = timed_chat();
    let ctx = h.ctx.clone();
    let stage_rect = || crate::scenario::rect_of("agent_chat:current_stage");
    let report_plan = |steps: &[(&str, &str)]| {
        script.report(Event::Plan(steps.iter().map(|(name, status)| (name.to_string(), status.to_string())).collect()));
    };
    send(&mut h.app, &ctx, "make a mounting plate".into());
    h.frames(2);
    assert!(stage_rect().is_none(), "a turn can run without a plan");

    report_plan(&[("Set the hole diameter", "pending"), ("\n Inspect the mounting face\nMore detail", "in_progress")]);
    h.frames(2);
    assert_eq!(drawn(&h, "Current step · Inspect the mounting face"), 1);
    assert!(stage_rect().unwrap().bottom() <= crate::scenario::rect_of("agent_chat:conversation").unwrap().top());

    report_plan(&[("Inspect the mounting face", "completed"), ("Drill the holes", "in_progress")]);
    h.frames(2);
    assert_eq!(drawn(&h, "Current step · Drill the holes"), 1);
    assert_eq!(drawn(&h, "Current step · Inspect the mounting face"), 0);

    report_plan(&[("Drill the holes", "completed"), ("Measure the diameter", "pending"), (" ", "in_progress")]);
    h.frames(2);
    assert!(stage_rect().is_none(), "no named running step");
    report_plan(&[("Measure the diameter", "in_progress")]);
    h.frames(2);
    assert!(stage_rect().is_some());
    report_plan(&[]);
    h.frames(2);
    assert!(stage_rect().is_none(), "an empty plan clears the line");

    report_plan(&[("Measure the diameter", "in_progress")]);
    ended(&script, "");
    h.frames(2);
    assert!(stage_rect().is_none(), "the turn ended");
    assert!(h.app.agent_chat.items.iter().any(|i| matches!(i, Item::Plan(steps) if steps.iter().any(|(name, _)| name == "Measure the diameter"))));

    send(&mut h.app, &ctx, "add a second plate".into());
    h.frames(2);
    assert!(stage_rect().is_none(), "the next turn starts without the old plan");
    report_plan(&[("Make the second plate", "in_progress")]);
    h.frames(2);
    assert!(stage_rect().is_some());
    cancel(&mut h.app);
    h.frames(2);
    assert!(stage_rect().is_none(), "Stop hides the line before the agent acknowledges it");
}

/// Move everything in the conversation `ms` into the past, as if that long had gone by.
fn age(chat: &mut AgentChat, ms: f64) {
    for stamp in &mut chat.times {
        stamp.at -= ms;
    }
    if let Some(turn) = chat.turn.as_mut() {
        turn.began -= ms;
        turn.heard -= ms;
    }
}

/// #11986: each message and tool card says when it came in ("4 min ago", its exact time on
/// hover), and a running call counts how long it has run.
#[test]
fn each_message_and_tool_card_shows_when_it_came_in() {
    let (mut h, script) = timed_chat();
    let ctx = h.ctx.clone();
    send(&mut h.app, &ctx, "make a dodecahedron".into());
    script.report(Event::Text { thought: false, text: "Starting with a sketch.".into() });
    script.report(Event::Tool {
        id: "t1".into(),
        title: Some("sketch.inspect".into()),
        kind: None,
        status: Some(ToolStatus::InProgress),
        input: None,
        output: None,
    });
    h.frames(2);
    assert_eq!(h.app.agent_chat.times.len(), h.app.agent_chat.items.len(), "every item has its time");
    assert!(h.app.agent_chat.times.iter().all(times::Stamp::known));
    age(&mut h.app.agent_chat, 4.0 * 60_000.0 + 5_000.0);
    h.frames(2);
    assert!(drawn(&h, "4 min ago") >= 2, "the prompt and the reply say when they came");
    assert!(drawn(&h, "running for 4 min") > 0, "the running call counts how long it has run");
    assert!(crate::scenario::rect_of("agent_chat:thinking").is_none(), "a running call counts for itself");
    let exact = times::exact(&h.app.agent_chat.stamp(0)).unwrap();
    assert!(exact.ends_with(" UTC") && exact.len() == "2026-11-04 14:17:05 UTC".len(), "{exact}");
    // Once done, the card says when it came instead.
    script.report(Event::Tool { id: "t1".into(), title: None, kind: None, status: Some(ToolStatus::Completed), input: None, output: None });
    h.frames(2);
    assert!(drawn(&h, "running for 4 min") == 0);
    assert!(drawn(&h, "4 min ago") >= 3, "the done card says when it came in");
}

/// #11986: while the agent works with nothing running, the conversation counts how long since it
/// last said or did something, so a long think is visibly still running; anything it does starts
/// the count again.
#[test]
fn a_working_agent_shows_how_long_it_has_been_thinking() {
    let (mut h, script) = timed_chat();
    let ctx = h.ctx.clone();
    send(&mut h.app, &ctx, "make a dodecahedron".into());
    h.frames(2);
    assert!(drawn(&h, "Thinking for 0 s") > 0, "the count starts with the message");
    age(&mut h.app.agent_chat, 12.0 * 60_000.0);
    h.frames(2);
    assert!(drawn(&h, "Thinking for 12 min") > 0);
    script.report(Event::Text { thought: true, text: "Placing the faces".into() });
    h.frames(2);
    assert!(drawn(&h, "Thinking for 0 s") > 0, "the agent did something: the count starts again");
    age(&mut h.app.agent_chat, 2.0 * 3_600_000.0 + 5.0 * 60_000.0);
    h.frames(2);
    assert!(drawn(&h, "Thinking for 2 h 5 min") > 0);
    // Waiting for the user is not thinking.
    h.app.agent_chat.push(Item::Permission { key: 1, title: "Write a file".into(), options: Vec::new(), answer: None, plan: None });
    h.frames(2);
    assert!(crate::scenario::rect_of("agent_chat:thinking").is_none(), "an open question is the user's turn");
    ended(&script, "");
    h.frames(2);
    assert!(h.app.agent_chat.heard_at().is_none() && crate::scenario::rect_of("agent_chat:thinking").is_none(), "no count once it answered");
}

/// #11986: an answer says how long it took under its last item, and a stopped one says it ended.
#[test]
fn an_answer_says_how_long_it_took() {
    let (mut h, script) = timed_chat();
    let ctx = h.ctx.clone();
    send(&mut h.app, &ctx, "make a dodecahedron".into());
    script.report(Event::Text { thought: false, text: "Done: twelve faces.".into() });
    h.frames(2);
    age(&mut h.app.agent_chat, 23.0 * 60_000.0 + 30_000.0);
    ended(&script, "");
    h.frames(2);
    assert!(drawn(&h, "Answered in 23 min") > 0);
    let last = h.app.agent_chat.items.len() - 1;
    assert!(h.app.agent_chat.stamp(last).took.is_some_and(|(_, answered)| answered), "on the answer's last item");
    send(&mut h.app, &ctx, "and a cube".into());
    h.frames(2);
    age(&mut h.app.agent_chat, 90_000.0);
    cancel(&mut h.app);
    end_turn(&mut h.app);
    h.frames(2);
    assert!(drawn(&h, "Ended after 1 min") > 0, "a stopped answer did not answer");
}

/// #11986: the times stay beside their items when old ones go and when a waiting prompt is taken
/// back, and a conversation emptied by New chat starts with none.
#[test]
fn item_times_stay_beside_their_items() {
    let mut chat = AgentChat::default();
    for i in 0..MAX_ITEMS {
        chat.push(Item::Notice { text: format!("n{i}"), error: false });
        if let Some(s) = chat.times.last_mut() {
            s.at = i as f64 + 1.0;
        }
    }
    chat.push(Item::Notice { text: "last".into(), error: false });
    assert_eq!(chat.times.len(), chat.items.len());
    assert!(matches!(chat.items.first(), Some(Item::Notice { text, .. }) if text == &format!("n{}", MAX_ITEMS / 10)));
    assert_eq!(chat.stamp(0).at, (MAX_ITEMS / 10) as f64 + 1.0, "the first item kept its own time");
    // An item added without a time shows none, and the next one is still in its place.
    chat.items.push(Item::Notice { text: "untimed".into(), error: false });
    chat.push(Item::Notice { text: "timed".into(), error: false });
    let n = chat.items.len();
    assert!(!chat.stamp(n - 2).known() && chat.stamp(n - 1).known());
    chat.remove_item(0);
    assert_eq!(chat.times.len(), chat.items.len());
    assert_eq!(chat.stamp(0).at, (MAX_ITEMS / 10) as f64 + 2.0);
}

/// #11986: lengths of time read in whole seconds, minutes, then hours and minutes; a clock that
/// went back reads as none, never as a negative time.
#[test]
fn lengths_of_time_read_in_seconds_minutes_and_hours() {
    // The English catalog: under nextest no other test has installed it in this process.
    crate::i18n::install();
    assert_eq!(times::span(0.0), "0 s");
    assert_eq!(times::span(59_999.0), "59 s");
    assert_eq!(times::span(60_000.0), "1 min");
    assert_eq!(times::span(23.0 * 60_000.0 + 59_000.0), "23 min");
    assert_eq!(times::span(3_600_000.0), "1 h 0 min");
    assert_eq!(times::span(2.0 * 3_600_000.0 + 5.0 * 60_000.0), "2 h 5 min");
    assert_eq!(times::span(-5_000.0), "0 s");
    assert_eq!(times::span(f64::NAN), "0 s");
    assert!(times::exact(&times::Stamp::default()).is_none() && times::ago(&times::Stamp::default(), 1.0).is_none());
    let noon = times::Stamp { at: 1_793_793_600_000.0, took: None };
    assert_eq!(times::exact(&noon).as_deref(), Some("2026-11-04 12:00:00 UTC"));
    assert_eq!(times::running(&noon, noon.at + 30_000.0).as_deref(), Some("running for 30 s"));
    assert_eq!(times::took(&times::Stamp { at: 1.0, took: Some((61_000.0, true)) }).as_deref(), Some("Answered in 1 min"));
}

/// A task the agent could not finish (the provider's usage limit, or any other error) is kept,
/// so the user can continue it when the agent can work again (#16318).
#[test]
fn a_task_interrupted_by_the_providers_usage_limit_can_be_continued() {
    let (mut app, script, ctx) = app_with_script();
    send(&mut app, &ctx, "make a gearbox".into());
    script.report(Event::Error("usage limit reached, try again later".into()));
    script.report(Event::TurnEnded { reason: "error".into() });
    poll(&mut app, &ctx);
    assert_eq!(app.agent_chat.state(), State::Ready);
    assert!(app.agent_chat.unfinished.is_some(), "the task waits to be continued");
    // The user continues it: the task goes again, with a note that says it was cut short.
    continue_task(&mut app);
    assert_eq!(script.calls(), ["prompt: make a gearbox".to_string(), format!("prompt: {CONTINUE_NOTE}\n\nmake a gearbox")]);
    assert!(app.agent_chat.unfinished.is_none(), "the task is under way again");
    assert_eq!(app.agent_chat.state(), State::Busy);
    let users = app.agent_chat.items.iter().filter(|i| matches!(i, Item::User { .. })).count();
    assert_eq!(users, 1, "the conversation does not repeat the task");
}

/// A turn that ends badly leaves the task to be continued; a turn that ends well leaves nothing
/// to continue, and a task the user sends in between replaces the one that waits.
#[test]
fn only_a_failed_turn_leaves_a_task_to_continue() {
    let (mut app, script, ctx) = app_with_script();
    send(&mut app, &ctx, "make a gearbox".into());
    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(app.agent_chat.unfinished.is_none(), "a turn that ended well has nothing to continue");
    send(&mut app, &ctx, "make a gearbox".into());
    script.report(Event::TurnEnded { reason: "error".into() });
    poll(&mut app, &ctx);
    assert!(app.agent_chat.unfinished.is_some());
    // Another task replaces the one that waits.
    send(&mut app, &ctx, "make a lid".into());
    assert!(app.agent_chat.unfinished.is_none(), "the new task replaces the one that waited");
    // New chat throws it away.
    script.report(Event::TurnEnded { reason: "error".into() });
    poll(&mut app, &ctx);
    assert!(app.agent_chat.unfinished.is_some());
    new_chat(&mut app);
    assert!(app.agent_chat.unfinished.is_none(), "a new chat keeps nothing to continue");
}

#[test]
fn plugin_runs_always_keep_per_run_consent() {
    for mode in [agents::Mode::All, agents::Mode::Edits, agents::Mode::Ask] {
        for command in ["plugin.run", "PLUGIN.RUN"] {
            let (mut app, tx) = app_in_a_turn();
            app.agent_chat.running_id = "claude".into();
            app.preferences.ai_permissions = mode;
            agents::remember(&mut app.preferences, "claude", command);
            let reply = ask(&tx, "engine.execute", json!({"command":command,"params":{"path":"sample","entry":"make"}}));
            pump_tools(&mut app);
            assert_eq!(app.agent_chat.waiting(), 1, "{mode:?}: {command}");
            assert!(reply.try_recv().is_err(), "consent must precede dispatch");
        }
    }
}

/// A plugin tool the agent calls by name (`<plugin>.<entry>`) waits for the user's answer in
/// every mode, even one that allows everything or remembers the tool; listing the plugin tools
/// asks nothing; legacy named calls pass undeclared arguments through after approval.
#[test]
fn plugin_tools_go_through_the_chats_approval_and_never_skip_it() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-plugin-tool-{}", std::process::id()));
    let folder = dir.join("gears");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = json!({"id":"gears","name":"Gears","version":"1","capabilities":["commands@0.1"],"runtime":{
        "module":"plugin.wasm","commands":["solid.box"],"limits":{"fuel":100000,"memory_mib":1,"deadline_ms":5000},
        "entries":[{"name":"make","effect":"edit","input_schema":{"type":"object","properties":{"teeth":{"type":"integer"}}}}]}});
    std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
    for mode in [agents::Mode::All, agents::Mode::Edits, agents::Mode::Ask] {
        let (mut app, tx) = app_in_a_turn();
        app.session.plugin_state.packages.insert("gears".into(), folder.to_string_lossy().into_owned());
        app.agent_chat.running_id = "claude".into();
        app.preferences.ai_permissions = mode;
        agents::remember(&mut app.preferences, "claude", "gears.make");
        agents::remember(&mut app.preferences, "claude", "plugin.run");
        let call = ask(&tx, "engine.execute", json!({"command":"gears.make","params":{"approval":"hash","params":{"teeth":20}}}));
        pump_tools(&mut app);
        assert_eq!(app.agent_chat.waiting(), 1, "{mode:?}: an edit entry asks first");
        assert!(call.try_recv().is_err(), "{mode:?}: nothing runs before the answer");
        let undeclared = ask(&tx, "engine.execute", json!({"command":"gears.make","params":{"approval":"hash","params":{"colour":"red"}}}));
        pump_tools(&mut app);
        assert!(undeclared.try_recv().is_err(), "legacy named inputs still wait for approval");
        assert_eq!(app.agent_chat.waiting(), 2, "{mode:?}: undeclared inputs pass through the legacy call");
        let list = ask(&tx, "engine.execute", json!({"command":"plugin.tools"}));
        pump_tools(&mut app);
        assert_eq!(app.agent_chat.waiting(), 2, "{mode:?}: listing asks nothing");
        drop(list);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An importer plugin's code runs only after the user's answer, in every mode and after "always
/// allow": a plugin importer tool (`file.import`), and `doc.open` of a file an installed importer
/// opens, and `file.export` through an exporter, alone or in a batch. A file SolidCraft reads or
/// writes itself keeps the mode's answer.
#[test]
fn importer_plugins_always_ask_like_plugin_runs() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-chat-importer-tool-{}", std::process::id()));
    let folder = dir.join("plugins").join("smp");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = json!({"id":"smp","name":"Sample importer","version":"1","capabilities":["formats@0.1"],
        "runtime":{"module":"plugin.wasm","commands":[],"entries":[{"name":"convert","kind":"importer","extensions":["smp"]}]}});
    std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
    let exporter = dir.join("plugins").join("out");
    std::fs::create_dir_all(&exporter).unwrap();
    let manifest = json!({"id":"out","name":"Sample exporter","version":"1","capabilities":["formats@0.1"],
        "runtime":{"module":"plugin.wasm","commands":[],"entries":[{"name":"convert","kind":"exporter","extensions":["smp"]}]}});
    std::fs::write(exporter.join("plugin.json"), manifest.to_string()).unwrap();
    let file = dir.join("part.smp").to_string_lossy().into_owned();
    let (mut app, tx) = app_in_a_turn();
    app.session.plugin_state.plugins_dir = Some(dir.join("plugins"));
    app.agent_chat.running_id = "claude".into();
    app.preferences.ai_permissions = agents::Mode::All;
    for command in ["file.import", "doc.open", "file.export", "batch"] {
        agents::remember(&mut app.preferences, "claude", command);
    }
    let calls = [
        ask(&tx, "engine.execute", json!({"command":"file.import","params":{"path":file,"format":"smp.convert","options":{}}})),
        ask(&tx, "engine.execute", json!({"command":"doc.open","params":{"path":file}})),
        ask(&tx, "engine.batch", json!({"commands":[{"command":"solid.box","params":{}},{"command":"file.import","params":{"path":file}}]})),
        ask(&tx, "engine.execute", json!({"command":"file.export","params":{"path":file}})),
        ask(&tx, "engine.execute", json!({"command":"file.export","params":{"path":"/tmp/part.step","format":"out.convert"}})),
        ask(&tx, "engine.batch", json!({"commands":[{"command":"file.export","params":{"path":file}}]})),
    ];
    pump_tools(&mut app);
    assert_eq!(app.agent_chat.waiting(), 6, "each plugin import or export waits for an answer");
    assert!(calls.iter().all(|c| c.try_recv().is_err()), "nothing runs before the answer");
    let session = &app.session;
    assert!(crate::plugins::runs_plugin_code(session, "engine.execute", &json!({"command":"doc.open","params":{"path":file}})));
    assert!(!crate::plugins::runs_plugin_code(session, "engine.execute", &json!({"command":"doc.open","params":{"path":"/tmp/part.step"}})));
    assert!(crate::plugins::runs_plugin_code(session, "engine.execute", &json!({"command":"file.export","params":{"path":file}})));
    assert!(crate::plugins::runs_plugin_code(
        session,
        "engine.execute",
        &json!({"command":"file.export","params":{"path":"/tmp/part.step","format":"out.convert"}})
    ));
    assert!(!crate::plugins::runs_plugin_code(session, "engine.execute", &json!({"command":"file.export","params":{"path":"/tmp/part.step"}})));
    assert!(!crate::plugins::runs_plugin_code(session, "engine.execute", &json!({"command":"file.export","params":{"path":file,"format":"step"}})));
    assert!(!crate::plugins::runs_plugin_code(session, "engine.execute", &json!({"command":"solid.box","params":{}})));
    let _ = std::fs::remove_dir_all(&dir);
}

/// #20326: folders configured under Assistant preferences (`agent_allowed_paths`) appear as chips
/// that can be added, removed and cleared, and are appended to `allow_paths` on chat tool requests.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn allowed_folders_preference_manages_chips_and_extends_chat_scope() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-chat-allow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let sub_a = dir.join("proj_a");
    let sub_b = dir.join("proj_b");
    std::fs::create_dir_all(&sub_a).unwrap();
    std::fs::create_dir_all(&sub_b).unwrap();
    let a_str = sub_a.to_string_lossy().into_owned();
    let b_str = sub_b.to_string_lossy().into_owned();

    // UI flow: pick folder, verify chip, add second folder, remove first chip, then clear all.
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    // Which agents are installed is found on a background thread, and the cards it adds push the
    // Allowed folders section down on whichever frame the answer lands. Fix the answer (none
    // installed) so the page stays still while the test clicks on it.
    h.app.agent_chat.detection = Some(Default::default());
    let picked = std::sync::Arc::new(std::sync::Mutex::new(Some(a_str.clone())));
    let p_clone = std::sync::Arc::clone(&picked);
    h.app.services.pick_folder = Some(Box::new(move |_| {
        let v = p_clone.lock().ok().and_then(|g| g.clone());
        Box::pin(std::future::ready(v))
    }));
    crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_ASSISTANT);
    h.frames(4);
    crate::prefs::reveal_preference(&mut h, "prefs:agent_allowed_folders:add");
    h.step(&json!({"click": {"handle": "prefs:agent_allowed_folders:add"}})).unwrap();
    crate::file_picker::tick(&mut h.app, &h.ctx);
    h.frames(3);
    assert_eq!(h.app.preferences.agent_allowed_paths, vec![a_str.clone()]);
    *picked.lock().unwrap() = Some(b_str.clone());
    crate::prefs::reveal_preference(&mut h, "prefs:agent_allowed_folders:add");
    h.step(&json!({"click": {"handle": "prefs:agent_allowed_folders:add"}})).unwrap();
    crate::file_picker::tick(&mut h.app, &h.ctx);
    h.frames(3);
    assert_eq!(h.app.preferences.agent_allowed_paths, vec![a_str.clone(), b_str.clone()]);
    crate::prefs::reveal_preference(&mut h, "prefs:agent_allowed_folder:0:remove");
    h.step(&json!({"click": {"handle": "prefs:agent_allowed_folder:0:remove"}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.preferences.agent_allowed_paths, vec![b_str.clone()]);
    crate::prefs::reveal_preference(&mut h, "prefs:agent_allowed_folders:clear");
    h.step(&json!({"click": {"handle": "prefs:agent_allowed_folders:clear"}})).unwrap();
    h.frames(2);
    assert!(h.app.preferences.agent_allowed_paths.is_empty());

    // Runtime scope: `pump_tools` appends `agent_allowed_paths` to requests that carry `allow_paths`
    // as well as requests without one, letting `doc.open` reach them.
    let design = sub_a.join("part.sc");
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    s.execute("file.save", &json!({"path": design.to_string_lossy()})).unwrap();
    let design_str = design.to_string_lossy().into_owned();

    let (mut app, _script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    send(&mut app, &ctx, "open a design in an allowed folder".into());

    // Without `sub_a` in `agent_allowed_paths`, a request confined to `sub_b` refuses `sub_a`.
    let denied_reply =
        chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "doc.open", "params": {"path": design_str}, "allow_paths": [b_str]}));
    assert_eq!(denied_reply["ok"], false, "unconfigured folder stays refused: {denied_reply}");

    // With `sub_a` configured, the same request succeeds.
    app.preferences.agent_allowed_paths = vec![a_str.clone()];
    let allowed_reply = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "doc.open", "params": {"path": design_str}, "allow_paths": [b_str.clone()]}),
    );
    assert_eq!(allowed_reply["ok"], true, "configured allowed folder succeeds: {allowed_reply}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Denying a held call tells the agent plainly that nothing ran.
#[test]
fn a_denied_call_says_it_was_not_run() {
    let (mut app, tx) = app_in_a_turn();
    let denied = ask(&tx, "engine.execute", json!({"command": "file.save", "params": {"path": "/tmp/never.solidcraft"}, "allow_paths": ["/tmp"]}));
    frame(&mut app);
    let id = app.agent_chat.held[0].id;
    approve(&mut app, id, false);
    let r = denied.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(r["error"], "not run: the user declined this call", "{r}");
    assert!(!r["error"].as_str().unwrap().contains("may have run"), "{r}");
}

/// The header offers Stop only while a turn (or the start) can be stopped, and the agent's own
/// sign-in label only while it needs a login.
#[test]
fn the_header_shows_stop_and_login_only_when_they_apply() {
    for state in [State::Off, State::Ready, State::NeedsAuth, State::Exited, State::Failed] {
        assert!(!state.shows_stop(), "{state:?} has nothing to stop");
    }
    assert!(State::Busy.shows_stop() && State::Starting.shows_stop());
    for state in [State::Off, State::Starting, State::Ready, State::Busy, State::Exited, State::Failed] {
        assert!(!state.shows_auth_status(), "{state:?} is not asking for a login");
    }
    assert!(State::NeedsAuth.shows_auth_status());
}

#[test]
fn markdown_snapshot_preserves_retained_message_bodies_in_order() {
    let prompt = "図面を確認  \r\n\r\n- First\r\n- Second  \r\n";
    let reply = "### Result\n\nCheck the numbers.\n\n```rust\nlet radius = 4;  \n```\n\t ";
    let items = [
        Item::User { text: prompt.into(), image: false, pictures: Vec::new(), context: Context::default(), files: Vec::new(), quotes: Vec::new() },
        Item::Agent { thought: false, text: reply.into() },
        Item::Agent { thought: false, text: " \t\n  ".into() },
        Item::User { text: String::new(), image: false, pictures: Vec::new(), context: Context::default(), files: Vec::new(), quotes: Vec::new() },
    ];

    let snapshot = export::markdown_snapshot(&items, false);
    assert_eq!(
        snapshot,
        format!(
            "# SolidCraft Assistant conversation\n\n> Snapshot of the retained conversation. Earlier messages may have been discarded.\n\n\
             ## User\n\n{prompt}\n\n## Assistant\n\n{reply}\n\n## Assistant\n\n \t\n  \n\n## User\n\n\n\n"
        )
    );
}

#[test]
fn markdown_snapshot_keeps_attachments_and_filters_chat_cards() {
    let revision = Revision::of(&Arc::new(()));
    let items = [
        Item::User {
            text: "Use these references".into(),
            image: true,
            pictures: vec![
                Picture::new(b"secret-picture-bytes".to_vec(), "reference [front].png"),
                Picture::shared(Arc::new(b"secret-view-bytes".to_vec()), "", true),
            ],
            files: vec!["- draft.step".into(), "1. part.step".into(), "2) alternate.step".into()],
            context: Context { groups: vec![(1, "secret-context".into())], ..Context::default() },
            quotes: Vec::new(),
        },
        Item::Agent { thought: true, text: "secret-thought".into() },
        Item::Plan(vec![("secret-plan".into(), "pending".into())]),
        Item::Permission { key: 1, title: "secret-permission".into(), options: Vec::new(), answer: Some("Allow".into()), plan: None },
        Item::Approval { id: 2, title: "secret-approval".into(), tool: "file.save".into(), answer: None },
        Item::Changes { steps: 4, summary: Vec::new(), features: Vec::new(), revision: revision.clone(), history: revision, undone: false },
        Item::Tool {
            id: "tool-id".into(),
            title: "Read dimensions".into(),
            kind: "read".into(),
            status: Some(ToolStatus::Completed),
            input: None,
            output: Some("tool-result".into()),
        },
        Item::Notice { text: "The agent stopped.".into(), error: true },
        Item::Agent { thought: false, text: "The plate fits.".into() },
    ];

    for include_tools in [false, true] {
        let snapshot = export::markdown_snapshot(&items, include_tools);
        assert!(snapshot.contains(
            "Attachments:\n\n- File: - draft.step\n- File: 1. part.step\n- File: 2) alternate.step\n- Image: reference \\[front\\].png\n- Image: Model view\n"
        ));
        assert!(!snapshot.contains("secret-"), "picture bytes, selected model context and hidden cards stay out");
        assert!(!snapshot.contains("file.save"), "held operations stay out");
        assert_eq!(snapshot.contains("tool-result"), include_tools);
        assert_eq!(snapshot.contains("The agent stopped."), include_tools);
        if include_tools {
            let call = snapshot.find("## Tool call: Read dimensions").expect("the labelled tool");
            let notice = snapshot.find("## Notice (error)").expect("the labelled notice");
            let reply = snapshot.find("## Assistant").expect("the reply");
            assert!(call < notice && notice < reply);
        }
    }
}

#[test]
fn markdown_snapshot_keeps_complete_tools_and_distinguishes_unavailable_fields() {
    let input = json!({"description": "計測\n".repeat(4_000) + "input end"});
    let result = format!("{}\n`````\n## A heading inside the result\nResult end  \n\n", "Measured: 20 mm³\n".repeat(4_000));
    let items = [
        Item::Tool {
            id: "first".into(),
            title: "Measure\n## Another heading".into(),
            kind: "read`".into(),
            status: Some(ToolStatus::Completed),
            input: Some(input.clone()),
            output: Some(result.clone()),
        },
        Item::Tool { id: "second".into(), title: String::new(), kind: String::new(), status: None, input: None, output: Some(String::new()) },
        Item::Tool {
            id: "third".into(),
            title: String::new(),
            kind: String::new(),
            status: Some(ToolStatus::InProgress),
            input: Some(Value::Null),
            output: None,
        },
    ];

    let snapshot = export::markdown_snapshot(&items, true);
    assert!(snapshot.contains("Review it for paths and other sensitive data before sharing."));
    assert!(snapshot.contains("## Tool call: Measure\\n\\#\\# Another heading\n\n- Call ID: first\n- Kind: read\\`\n- Status: Completed"));
    assert!(snapshot.contains(&format!("Input:\n\n```json\n{input}\n```\n\n")));
    assert!(snapshot.contains(&format!("Output:\n\n``````\n{result}``````\n\n")));
    assert!(snapshot.contains("Input: not retained.\n\nOutput:\n\n```\n```\n"));
    assert!(snapshot.contains("Input:\n\n```json\nnull\n```\n\nOutput: not retained."));
}

#[test]
fn markdown_snapshot_keeps_later_sections_out_of_an_unfinished_code_block() {
    for (lead, indent, fence) in [("The code is streaming:", "", "```"), ("- Streaming code:", "  ", "~~~~")] {
        let partial_reply = format!("{lead}\n\n{indent}{fence}rust\n{indent}let height = 10;  ");
        let items = [
            Item::Agent { thought: false, text: partial_reply.clone() },
            Item::User {
                text: "Continue".into(),
                image: false,
                pictures: Vec::new(),
                files: Vec::new(),
                context: Context::default(),
                quotes: Vec::new(),
            },
        ];

        let snapshot = export::markdown_snapshot(&items, true);
        assert!(snapshot.contains(&format!("## Assistant\n\n{partial_reply}\n{indent}{fence}\n\n## User\n\nContinue")));
    }
}

fn finish_markdown_snapshot_save(h: &mut crate::scenario::Harness) {
    let began = std::time::Instant::now();
    while h.app.file_picker_busy() {
        crate::file_picker::tick(&mut h.app, &h.ctx);
        if h.app.file_picker_busy() {
            assert!(began.elapsed().as_secs() < 10, "the conversation export did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

#[test]
fn markdown_snapshot_save_keeps_the_reply_from_before_the_picker_answer() {
    use crate::picker_test_support::{Slot, save};

    let mut h = crate::scenario::Harness::new();
    let path = h.dir.join("conversation.md");
    std::fs::write(&path, b"Old file contents").unwrap();
    h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2})).unwrap();
    h.app.session.mark_saved();
    let document = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "Retained reply  ".into() });
    h.app.agent_chat.input = "Unsent draft".into();

    let slot: Slot = Default::default();
    save(&mut h.app, &slot);
    panel::run(&mut h.app, &h.ctx, panel::PanelAction::ExportConversation { include_tools: false });
    crate::file_picker::tick(&mut h.app, &h.ctx);
    assert!(h.app.file_picker_busy());
    assert_eq!(std::fs::read(&path).unwrap(), b"Old file contents", "the target stays intact until the picker answers");

    let Some(Item::Agent { text, .. }) = h.app.agent_chat.items.last_mut() else { panic!("the retained reply") };
    text.push_str("Later streamed text");
    *slot.borrow_mut() = Some(Some(path.to_string_lossy().into_owned()));
    finish_markdown_snapshot_save(&mut h);

    let transcript = std::fs::read_to_string(&path).unwrap();
    assert!(transcript.contains("## Assistant\n\nRetained reply  \n\n"));
    assert!(!transcript.contains("Later streamed text") && !transcript.contains("Unsent draft"));
    assert!(matches!(&h.app.agent_chat.items[..], [Item::Agent { text, .. }] if text == "Retained reply  Later streamed text"));
    assert_eq!(h.app.agent_chat.input, "Unsent draft");
    assert!(Arc::ptr_eq(&h.app.session.doc, &document));
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(!h.app.session.is_dirty());
    assert!(matches!(&h.app.status, Some((message, _, false)) if message == tr!("ui.agent_chat_export_saved")));
}

#[test]
fn markdown_snapshot_save_cancel_and_failure_preserve_the_conversation_and_design() {
    use crate::picker_test_support::{Slot, save};

    let mut h = crate::scenario::Harness::new();
    let path = h.dir.join("occupied.md");
    std::fs::create_dir(&path).unwrap();
    let existing = path.join("keep.txt");
    std::fs::write(&existing, b"Existing contents").unwrap();
    h.app.session.mark_saved();
    let document = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "Retained reply".into() });
    h.app.set_status("Earlier status", false);
    let earlier_status = h.app.status.clone();

    for destination in [None, Some(path.to_string_lossy().into_owned())] {
        let cancelled = destination.is_none();
        let slot: Slot = Default::default();
        save(&mut h.app, &slot);
        panel::run(&mut h.app, &h.ctx, panel::PanelAction::ExportConversation { include_tools: false });
        assert!(h.app.file_picker_busy());
        *slot.borrow_mut() = Some(destination);
        finish_markdown_snapshot_save(&mut h);

        assert_eq!(std::fs::read(&existing).unwrap(), b"Existing contents");
        assert!(Arc::ptr_eq(&h.app.session.doc, &document));
        assert_eq!(h.app.session.undo.len(), undo);
        assert!(!h.app.session.is_dirty());
        assert!(matches!(&h.app.agent_chat.items[..], [Item::Agent { text, .. }] if text == "Retained reply"));
        if cancelled {
            assert_eq!(h.app.status, earlier_status);
        } else {
            let prefix = tr!("ui.agent_chat_export_failed", error = "");
            assert!(matches!(&h.app.status, Some((message, _, true)) if message.starts_with(&prefix)));
        }
    }
}

#[test]
fn markdown_snapshot_empty_assistant_stays_visible_with_export_disabled() {
    let (mut h, script) = shared_assistant_harness();
    h.app.agent_chat.items.clear();
    h.frames(3);

    let instance = solidcraft_engine::panels::InstanceId::new("assistant").unwrap();
    let presentation = h.app.panel_runtime().unwrap().instance_presentation(&instance).unwrap();
    let action = presentation.actions.iter().find(|action| action.id.0 == "export-chat").unwrap();
    assert!(!action.enabled);
    assert_eq!(action.disabled_reason.as_deref(), Some(tr!("ui.agent_chat_export_empty")));
    assert!(solidcraft_ui_registry::rect_of("agent_chat:composer_footer").is_some());
    assert!(script.calls().is_empty());
}

#[test]
fn markdown_snapshot_shared_headers_open_export_without_clearing_chat() {
    use crate::panel_runtime::{HostControlTarget, HostPointerTarget};
    use solidcraft_engine::panels::{ControlId, InstanceId};

    let (mut h, script) = shared_assistant_harness();
    let target = HostControlTarget::Pointer(HostPointerTarget::HeaderAction {
        instance: InstanceId::new("assistant").unwrap(),
        action: ControlId::new("export-chat").unwrap(),
    });
    for floating in [false, true] {
        if floating {
            shared_assistant_float(&mut h, 700.0, 380.0);
        }
        let control = h.app.universal_panel_frame().unwrap().controls.iter().find(|control| control.target == target).unwrap();
        let at = egui::pos2(control.bounds.origin.x + control.bounds.size.width / 2.0, control.bounds.origin.y + control.bounds.size.height / 2.0);
        click_at(&mut h, at, egui::PointerButton::Primary);
        h.frames(3);
        assert_eq!(h.app.agent_chat.export_tools, Some(false), "the actual header opens the export choices with tools off");
        assert!(h.widget(tr!("ui.agent_chat_export_tools")).is_some(), "the dialog shows the opt-in");
        assert!(!h.app.file_picker_busy(), "the file picker waits for the user's Save choice");
        assert!(matches!(&h.app.agent_chat.items[..], [Item::Agent { text, .. }] if text == "A retained conversation"));
        assert_eq!(h.app.agent_chat.input, "Retained responsive composer draft");
        assert!(script.calls().is_empty());
        click_handle(&mut h, "agent_chat:export_cancel");
        h.frames(3);
        assert_eq!(h.app.agent_chat.export_tools, None);
    }
}

#[test]
fn markdown_snapshot_collapsed_assistant_can_export_from_its_overflow() {
    use crate::panel_runtime::{HostControlTarget, HostPointerTarget};
    use solidcraft_engine::panels::{ControlId, InstanceId};

    let (mut h, script) = shared_assistant_harness();
    let instance = InstanceId::new("assistant").unwrap();
    let action = ControlId::new("export-chat").unwrap();
    let params = json!({"target":{"type":"instance","id":"assistant"},"action":"export-chat"});
    h.app.run_panel_command("panel.action", &params).unwrap();
    h.app.panel_content_action(&instance, &action).unwrap();
    h.frames(3);
    assert_eq!(h.app.agent_chat.export_tools, None, "programmatic panel actions do not open the export dialog");
    assert!(!h.app.file_picker_busy());

    h.app.run_panel_command("panel.collapse", &json!({"target":{"type":"instance","id":"assistant"},"collapsed":true})).unwrap();
    // Keep Export registered and available, but leave it out of the header so
    // the host exposes it through its normal overflow menu.
    h.app.panel_runtime_mut().unwrap().host_mut().unwrap().set_header_action_visible(instance.clone(), action.clone(), false);
    h.frames(3);
    let header = HostControlTarget::Pointer(HostPointerTarget::HeaderAction { instance: instance.clone(), action: action.clone() });
    let position = |h: &crate::scenario::Harness, target: HostControlTarget| {
        let control = h.app.universal_panel_frame()?.controls.iter().find(|control| control.target == target)?;
        Some(egui::pos2(control.bounds.origin.x + control.bounds.size.width / 2.0, control.bounds.origin.y + control.bounds.size.height / 2.0))
    };
    assert!(position(&h, header).is_none());
    let menu = HostControlTarget::Pointer(HostPointerTarget::Menu { instance: instance.clone() });
    let at = position(&h, menu).expect("the collapsed panel's menu");
    click_at(&mut h, at, egui::PointerButton::Primary);
    h.frames(3);
    let at = position(&h, HostControlTarget::Content { instance, action }).expect("the menu offers the overflow export action");
    click_at(&mut h, at, egui::PointerButton::Primary);
    h.frames(3);
    assert!(h.widget(tr!("ui.agent_chat_export_tools")).is_some(), "export still opens when the Assistant body is collapsed");
    assert!(!h.app.file_picker_busy(), "the choice dialog shows before the file picker");
    assert!(script.calls().is_empty());
}

#[test]
fn markdown_snapshot_popped_out_header_saves_with_chosen_tool_details() {
    use solidcraft_ui_registry::{handle_at, rect_of};

    let (mut h, script) = shared_assistant_harness();
    h.app.agent_chat.items.push(Item::Tool {
        id: "detached-tool".into(),
        title: "Measure".into(),
        kind: "read".into(),
        status: Some(ToolStatus::Completed),
        input: None,
        output: Some("Detached tool result".into()),
    });
    let path = h.dir.join("detached.md");
    let destination = path.to_string_lossy().into_owned();
    h.app.services.pick_save = Some(Box::new(move |name, extensions| {
        assert_eq!(name, "assistant-conversation.md");
        assert_eq!(extensions, &["md"]);
        Box::pin(std::future::ready(Some(destination.clone())))
    }));
    h.call("ui.agent_chat", json!({"popped": true}));
    h.frames(4);

    // As in the existing pop-out tests, the harness embeds the Assistant's own viewport.
    let window = rect_of("agent_chat:window").expect("the popped-out Assistant");
    let at = handle_at("agent_chat:export-chat").expect("the popped-out header action");
    assert!(window.contains(at));
    click_at(&mut h, at, egui::PointerButton::Primary);
    h.frames(3);
    assert_eq!(h.app.agent_chat.export_tools, Some(false));
    assert!(!h.app.file_picker_busy() && !path.exists());
    click_handle(&mut h, "agent_chat:export_tools");
    assert_eq!(h.app.agent_chat.export_tools, Some(true));
    click_handle(&mut h, "agent_chat:export_save");
    finish_markdown_snapshot_save(&mut h);

    let transcript = std::fs::read_to_string(path).unwrap();
    assert!(transcript.contains("A retained conversation"));
    assert!(transcript.contains("Detached tool result"));
    assert!(h.app.preferences.agent_chat_popped);
    assert_eq!(h.app.agent_chat.export_tools, None);
    assert!(script.calls().is_empty());
}

/// The shared document diff produces accurate per-turn Undo card summaries (added/edited/removed
/// features with names and types, parameter `old -> new` edits, History marker moves, and empty
/// output when nothing changed) while preserving `changed_note` verbatim.
#[test]
fn turn_diff_summary_reports_features_parameters_and_marker() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let empty = app.session.doc.as_ref().clone();
    assert!(turn_diff_summary(&empty, &empty).is_empty());
    assert!(changed_note(&empty, &empty).is_none());

    app.run("parameters.add", json!({"name": "w", "expression": "10", "unit": "mm"})).unwrap();
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let box_name = app.session.doc.features[0].name.clone();
    let w_expr = app.session.doc.params.iter().find(|p| p.name == "w").unwrap().expr.clone();
    assert_eq!(turn_diff_summary(&empty, &app.session.doc), [format!("+ {box_name}"), format!("+ w = {w_expr}")]);

    let base = app.session.doc.as_ref().clone();
    let mut edited = base.clone();
    edited.features[0].name = "MainPlate".into();
    edited.params.iter_mut().find(|p| p.name == "w").unwrap().expr = "25".into();
    edited.marker = Some(0);
    assert_eq!(
        turn_diff_summary(&base, &edited),
        ["~ MainPlate (Box)".to_string(), format!("~ w: {w_expr} -> 25"), "~ History marker before MainPlate".to_string()]
    );
    let edited_note = changed_note(&base, &edited).unwrap();
    assert!(edited_note.contains(&format!("parameters: w {w_expr} -> 25")), "{edited_note}");
    assert!(edited_note.contains("features: MainPlate (edited)"), "{edited_note}");
    assert!(edited_note.contains("the History marker is now before MainPlate, so it"), "{edited_note}");

    let mut removed = edited.clone();
    removed.features.clear();
    removed.params.retain(|p| p.name != "w");
    removed.marker = None;
    assert_eq!(turn_diff_summary(&edited, &removed), ["- MainPlate (Box)", "- w", "~ History marker at end"]);
    let removed_note = changed_note(&edited, &removed).unwrap();
    assert!(removed_note.contains("w (removed)"), "{removed_note}");
    assert!(removed_note.contains("MainPlate (removed)"), "{removed_note}");
    assert!(removed_note.contains("the History marker is now at the end"), "{removed_note}");
}

/// Large turns cap their Undo card diff summary cleanly with a "+N more" overflow line without
/// altering `changed_note`'s own item cap.
#[test]
fn turn_diff_summary_caps_large_turns_with_overflow_indicator() {
    use solidcraft_engine::doc::Param;
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.run("parameters.add", json!({"name": "seed", "expression": "10", "unit": "mm"})).unwrap();
    let before = app.session.doc.as_ref().clone();
    let seed = before.params.iter().find(|p| p.name == "seed").cloned().unwrap();

    let mut exact = before.clone();
    exact.params.extend((0..MAX_CHANGES_SUMMARY).map(|i| Param { name: format!("q{i}"), ..seed.clone() }));
    let exact_lines = turn_diff_summary(&before, &exact);
    assert_eq!(exact_lines.len(), MAX_CHANGES_SUMMARY);
    assert_eq!(exact_lines[MAX_CHANGES_SUMMARY - 1], format!("+ q{} = {}", MAX_CHANGES_SUMMARY - 1, seed.expr));

    let mut many = before.clone();
    many.params.extend((0..20).map(|i| Param { name: format!("p{i}"), ..seed.clone() }));
    let capped = turn_diff_summary(&before, &many);
    let expected_more = 20 - (MAX_CHANGES_SUMMARY - 1);
    assert_eq!(capped.len(), MAX_CHANGES_SUMMARY);
    assert_eq!(capped[0], format!("+ p0 = {}", seed.expr));
    assert_eq!(capped[MAX_CHANGES_SUMMARY - 1], format!("+{expected_more} more"));
    assert!(changed_note(&before, &many).unwrap().contains(&format!(", p11 = {} (new) and 8 more)", seed.expr)));
}

/// Completing a turn populates `Item::Changes::summary` and exposes it in `ui.agent_chat` status;
/// undoing marks the card undone while preserving its diff summary, and a no-change turn adds none.
#[test]
fn undo_card_records_turn_diff_summary_and_exposes_it_in_status() {
    let (mut app, tx) = app_in_a_turn();
    let replies = [
        ask(&tx, "engine.execute", json!({"command": "parameters.add", "params": {"name": "w", "expression": "10", "unit": "mm"}})),
        ask(&tx, "engine.execute", boxed(0.0)),
    ];
    frame(&mut app);
    for r in replies {
        assert_eq!(r.recv_timeout(std::time::Duration::from_secs(30)).unwrap()["ok"], true);
    }
    app.agent_chat.on_event(Event::TurnEnded { reason: String::new() });
    end_turn(&mut app);

    let (n, summary) = app
        .agent_chat
        .items
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, item)| match item {
            Item::Changes { steps: 2, summary, .. } => Some((i, summary.clone())),
            _ => None,
        })
        .expect("the turn's changes item is present");
    let box_name = app.session.doc.features[0].name.clone();
    let w_expr = app.session.doc.params.iter().find(|p| p.name == "w").unwrap().expr.clone();
    assert_eq!(summary, [format!("+ {box_name}"), format!("+ w = {w_expr}")]);

    let state = status(&app);
    assert_eq!(state["items"][n]["changes"], json!(2));
    assert_eq!(state["items"][n]["features"], json!(1));
    assert_eq!(state["items"][n]["undone"], json!(false));
    assert_eq!(state["items"][n]["summary"], json!(summary));

    undo_changes(&mut app, n);
    let after_undo = status(&app);
    assert_eq!(after_undo["items"][n]["undone"], json!(true));
    assert_eq!(after_undo["items"][n]["summary"], json!(summary));

    // A no-change turn records no `Item::Changes`.
    let before_count = app.agent_chat.items.len();
    app.agent_chat.state = Some(State::Busy);
    start_turn(&mut app, "inspect".into(), false, None, Vec::new());
    end_turn(&mut app);
    assert!(!app.agent_chat.items[before_count..].iter().any(|i| matches!(i, Item::Changes { .. })));
}

/// Switching from Tab A to Tab B during a running turn keeps Tab A's turn alive, streams its
/// response, executes its tool calls against Tab A's design in the background, and merges its
/// undo cleanly on `TurnEnded` without touching Tab B (#17073).
#[test]
fn switching_tabs_keeps_running_turn_and_executes_tools_on_originating_design() {
    let (mut app, first, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.session.doc_mut().name = "PartA".into();
    send(&mut app, &ctx, "build two boxes".into());
    assert_eq!(app.agent_chat.state(), State::Busy);

    let mut second_session = solidcraft_engine_app::session();
    second_session.doc_mut().name = "PartB".into();
    crate::documents::open_tab(&mut app, second_session).unwrap();
    assert_eq!(app.docs.active, 1);
    assert!(!first.calls().iter().any(|c| c == "cancel"));

    // Stream tokens and execute tool calls on Tab A while Tab B is active.
    first.report(Event::Text { thought: false, text: "Building in PartA.".into() });
    let r1 = ask(&tx, "engine.execute", boxed(0.0));
    let r2 = ask(&tx, "engine.execute", boxed(20.0));
    frame(&mut app);
    assert_eq!(r1.try_recv().unwrap()["ok"], true);
    assert_eq!(r2.try_recv().unwrap()["ok"], true);
    assert!(app.session.doc.features.is_empty(), "Tab B must remain untouched");
    assert!(app.session.undo.is_empty());
    assert!(app.agent_chat.items.is_empty(), "Tab B's chat stays clean");

    // End Tab A's turn while still on Tab B.
    ended(&first, "");
    frame(&mut app);
    assert!(app.session.doc.features.is_empty());

    // Return to Tab A: finished transcript, geometry, and merged single-step undo are all present.
    crate::documents::switch(&mut app, 0);
    assert_eq!(app.agent_chat.state(), State::Ready);
    assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::Agent { text, .. } if text == "Building in PartA.")));
    assert_eq!(app.session.doc.features.len(), 2);
    assert_eq!(app.session.undo.len(), 1, "background turn merged its own edits into one undo step");
    let changes = app.agent_chat.items.iter().position(|i| matches!(i, Item::Changes { steps: 2, .. })).unwrap();
    undo_changes(&mut app, changes);
    assert!(app.session.doc.features.is_empty());
}

/// Multiple tabs can run independent Assistant turns simultaneously, including concurrent
/// off-thread `Work::Ahead` modeling jobs and `Work::Answer` reads, with strictly isolated
/// geometry and undo stacks (#17073).
#[test]
fn simultaneous_turns_in_multiple_tabs_run_independently_including_off_thread_ahead() {
    let (mut app, script_a, ctx) = app_with_script();
    app.apply_off_thread = Some(std::time::Duration::ZERO);
    app.preferences.agent_off_thread = true;
    app.preferences.ai_permissions = agents::Mode::All;
    let (tx_a, rx_a) = channel();
    app.agent_chat.tools_rx = Some(rx_a);
    send(&mut app, &ctx, "make tab A box".into());

    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    let script_b = Script::default();
    app.agent_chat.backend = Some(Box::new(script_b.clone()));
    app.agent_chat.state = Some(State::Ready);
    let (tx_b, rx_b) = channel();
    app.agent_chat.tools_rx = Some(rx_b);
    send(&mut app, &ctx, "make tab B boxes".into());

    let box_a = ask(&tx_a, "engine.execute", boxed(0.0));
    let inspect_a = ask(&tx_a, "document.inspect", json!({}));
    let box_b1 = ask(&tx_b, "engine.execute", boxed(50.0));
    let box_b2 = ask(&tx_b, "engine.execute", boxed(80.0));
    let inspect_b = ask(&tx_b, "document.inspect", json!({}));

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut results: [Option<Value>; 5] = Default::default();
    let rxs = [&box_a, &inspect_a, &box_b1, &box_b2, &inspect_b];
    loop {
        poll(&mut app, &ctx);
        app.drain_control(&ctx);
        app.poll_control_jobs(&ctx);
        for (slot, rx) in results.iter_mut().zip(rxs) {
            if slot.is_none()
                && let Ok(v) = rx.try_recv()
            {
                *slot = Some(v);
            }
        }
        if results.iter().all(Option::is_some) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "concurrent tab jobs did not finish: {results:?}");
        std::thread::yield_now();
    }
    for reply in results.iter().flatten() {
        assert_eq!(reply["ok"], true, "{reply}");
    }

    ended(&script_a, "");
    ended(&script_b, "");
    poll(&mut app, &ctx);

    // Tab B has its 2 boxes and 1 merged undo step.
    assert_eq!(app.session.doc.features.len(), 2);
    assert_eq!(app.session.undo.len(), 1);
    assert_eq!(app.agent_chat.state(), State::Ready);

    // Tab A has its 1 box and 1 merged undo step.
    crate::documents::switch(&mut app, 0);
    assert_eq!(app.session.doc.features.len(), 1);
    assert_eq!(app.session.undo.len(), 1);
    assert_eq!(app.agent_chat.state(), State::Ready);

    // Undoing Tab A does not affect Tab B.
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.features.is_empty());
    crate::documents::switch(&mut app, 1);
    assert_eq!(app.session.doc.features.len(), 2);
}

/// A tool call requiring approval (`Verdict::Ask`) on a background tab stays queued on that tab
/// without auto-declining or leaking to the active tab, and runs once approved on return (#17073).
#[test]
fn background_approval_waits_on_originating_tab_and_can_be_approved_on_return() {
    let (mut app, script_a, ctx) = app_with_script();
    let (tx_a, rx_a) = channel();
    app.agent_chat.tools_rx = Some(rx_a);
    app.preferences.ai_permissions = agents::Mode::Ask;
    send(&mut app, &ctx, "ask before boxing".into());

    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    let reply = ask(&tx_a, "engine.execute", boxed(10.0));
    frame(&mut app);

    assert_eq!(app.agent_chat.waiting(), 0, "approval must not leak into Tab B");
    assert!(app.session.doc.features.is_empty());
    assert!(matches!(reply.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)), "background approval must not auto-decline");

    crate::documents::switch(&mut app, 0);
    assert_eq!(app.agent_chat.waiting(), 1);
    let id = app.agent_chat.held[0].id;
    approve(&mut app, id, true);
    frame(&mut app);
    assert_eq!(reply.try_recv().unwrap()["ok"], true);
    assert_eq!(app.session.doc.features.len(), 1);
    ended(&script_a, "");
    frame(&mut app);

    crate::documents::switch(&mut app, 1);
    assert!(app.session.doc.features.is_empty(), "Tab B stayed empty");
}

/// Closing a running tab — whether it is in the background or active — cancels its turn,
/// declines held approvals, refuses queued `chat_jobs`, and stops its backend cleanly (#17073).
#[test]
fn closing_running_background_or_active_tab_cancels_turn_approvals_and_jobs() {
    for close_active in [false, true] {
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        send(&mut app, &ctx, "long job".into());
        let turn_active = app.agent_chat.active_turn().expect("turn is active");

        // Queue one admitted request in `chat_jobs.held` and one approval in `agent_chat.held`.
        let queued_reply = ask(&tx, "engine.execute", boxed(0.0));
        pump_tools(&mut app);
        assert_eq!(app.chat_jobs.held.len(), 1);

        app.preferences.ai_permissions = agents::Mode::Ask;
        let approval_reply = ask(&tx, "engine.execute", boxed(20.0));
        pump_tools(&mut app);
        assert_eq!(app.agent_chat.waiting(), 1);

        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        if close_active {
            crate::documents::switch(&mut app, 0);
        }
        crate::documents::close(&mut app, 0, true);

        assert!(!turn_active.load(std::sync::atomic::Ordering::Relaxed), "closing tab must clear turn.active");
        assert!(script.calls().iter().any(|c| c == "cancel"), "closing tab must cancel its backend");
        assert_eq!(approval_reply.try_recv().expect("approval declined on close")["ok"], false);
        assert_eq!(queued_reply.try_recv().expect("queued chat job refused on close")["ok"], false);
        assert_eq!(app.docs.count(), 1);
        assert!(app.session.doc.features.is_empty());
        assert!(app.agent_chat.items.is_empty() && app.agent_chat.waiting() == 0);
    }
}

/// Foreground-only commands and `ui.screenshot` from a background tab are cleanly refused without
/// capturing or switching the active tab, while `ui.render` and `ui.view` still succeed on the
/// background tab's own session and camera (#17073).
#[test]
fn background_foreground_only_commands_and_screenshots_refuse_without_touching_active_tab() {
    let (mut app, _script_a, ctx) = app_with_script();
    let (tx_a, rx_a) = channel();
    app.agent_chat.tools_rx = Some(rx_a);
    app.preferences.ai_permissions = agents::Mode::All;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    send(&mut app, &ctx, "inspect view".into());

    let mut tab_b = solidcraft_engine_app::session();
    tab_b.execute("solid.box", &boxed(100.0)["params"]).unwrap();
    crate::documents::open_tab(&mut app, tab_b).unwrap();
    let active_cam_before = app.cam;

    let shot = ask(&tx_a, "ui.screenshot", json!({}));
    let pick = ask(&tx_a, "engine.execute", json!({"command": "view.pick", "params": {}}));
    let play = ask(&tx_a, "engine.execute", json!({"command": "timeline.play", "params": {}}));
    let new_tab = ask(&tx_a, "engine.execute", json!({"command": "file.new", "params": {"new_tab": true}}));
    let view = ask(&tx_a, "ui.view", json!({"view": "top"}));
    let render = ask(&tx_a, "ui.render", json!({"width": 64, "height": 64}));
    frame(&mut app);

    for (name, rx) in [("ui.screenshot", shot), ("view.pick", pick), ("timeline.play", play), ("file.new", new_tab)] {
        let r = rx.try_recv().unwrap_or_else(|_| panic!("{name} did not answer"));
        assert_eq!(r["ok"], false, "{name} should be refused in background: {r}");
        assert!(r["error"].as_str().is_some_and(|e| e.contains("active")), "{name}: {r}");
    }
    assert_eq!(app.docs.count(), 2, "background file.new must not open a tab");
    assert_eq!(app.docs.active, 1, "active tab must not change");
    assert!(app.shots.pending.is_empty() && app.shots.queued.is_empty(), "background screenshot must not touch active shots");
    assert_eq!(app.cam, active_cam_before, "background ui.view must not move active tab's camera");

    let view_reply = view.try_recv().unwrap();
    assert_eq!(view_reply["ok"], true, "{view_reply}");
    let render_reply = render.try_recv().unwrap();
    // In unit tests without an installed headless renderer, `ui.render` still reaches the
    // background renderer path instead of being refused as foreground-only.
    if render_reply["ok"] == true {
        assert!(render_reply["result"]["bytes"].as_u64().is_some_and(|n| n > 0));
    } else {
        let err = render_reply["error"].as_str().unwrap_or_default();
        assert!(err.contains("no renderer is installed"), "unexpected ui.render error: {render_reply}");
    }
}

/// Revoking a plugin grant in Preferences while a background tab job is in flight must stay
/// revoked when the job finishes (including pre-`apply_policy` refusals and `document.list`),
/// while a successful `plugin.revoke` on a background tab removes only the revoked plugin id.
#[test]
fn background_tab_never_restores_revoked_plugin_grants_and_only_propagates_revoke() {
    let (mut app, _script_a, ctx) = app_with_script();
    let (tx_a, rx_a) = channel();
    app.agent_chat.tools_rx = Some(rx_a);
    app.preferences.ai_permissions = agents::Mode::All;

    let grant = solidcraft_engine::plugin::Grants { command_groups: std::collections::BTreeSet::from(["file".to_owned()]), ..Default::default() };
    app.preferences.plugin_grants.insert("sample".into(), grant.clone());
    app.preferences.plugin_grants.insert("keeper".into(), grant);
    app.session.plugin_state.grants.clone_from(&app.preferences.plugin_grants);

    let (block_tx, block_rx) = std::sync::mpsc::channel::<()>();
    app.apply_off_thread = Some(std::time::Duration::ZERO);
    app.preferences.agent_off_thread = true;
    app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(block_rx)));

    send(&mut app, &ctx, "build in background".into());
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();

    // Queue an off-thread `Ahead` job plus pre-`apply_policy` requests (`document.list`,
    // `engine.commands`, and a foreground-only refusal) on the background tab.
    let ahead = ask(&tx_a, "engine.execute", boxed(0.0));
    frame(&mut app);
    assert!(app.docs.background_mut().next().is_some_and(|slot| slot.jobs.chat_jobs.job.is_some()), "Ahead job should be in flight");

    // Revoke `"sample"` in Preferences while the background tab still holds the stale grant map.
    crate::prefs::set(&mut app, &json!({"plugin_grants": {"keeper": {"command_groups": ["file"]}}})).unwrap();
    assert!(!app.preferences.plugin_grants.contains_key("sample"));
    assert!(app.preferences.plugin_grants.contains_key("keeper"));

    // Release the off-thread job and also run pre-`apply_policy` requests on the background tab.
    drop(block_tx);
    let list_reply = ask(&tx_a, "engine.execute", json!({"command": "document.list", "params": {}}));
    let cmds_reply = ask(&tx_a, "engine.execute", json!({"command": "engine.commands", "params": {}}));
    let refused_reply = ask(&tx_a, "engine.execute", json!({"command": "view.pick", "params": {}}));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut replies = [None, None, None, None];
    while replies.iter().any(Option::is_none) && std::time::Instant::now() < deadline {
        frame(&mut app);
        app.poll_control_jobs(&ctx);
        for (slot, rx) in replies.iter_mut().zip([&ahead, &list_reply, &cmds_reply, &refused_reply]) {
            if slot.is_none()
                && let Ok(v) = rx.try_recv()
            {
                *slot = Some(v);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(replies[0].as_ref().unwrap()["ok"], true, "{:?}", replies[0]);
    assert_eq!(replies[1].as_ref().unwrap()["ok"], true, "{:?}", replies[1]);
    assert_eq!(replies[2].as_ref().unwrap()["ok"], true, "{:?}", replies[2]);
    assert_eq!(replies[3].as_ref().unwrap()["ok"], false, "{:?}", replies[3]);

    // The revoke in Preferences must still hold across both Preferences and the active session.
    assert!(!app.preferences.plugin_grants.contains_key("sample"), "stale background map must not restore revoked grant");
    assert!(!app.session.plugin_state.grants.contains_key("sample"), "active session must not regain revoked grant");
    assert!(app.preferences.plugin_grants.contains_key("keeper"), "unrelated grants must stay intact");

    // A successful `plugin.revoke` on the background tab propagates as a removal of that id only.
    let revoke = ask(&tx_a, "engine.execute", json!({"command": "plugin.revoke", "params": {"id": "keeper"}}));
    frame(&mut app);
    let revoke_reply = revoke.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(revoke_reply["ok"], true, "{revoke_reply}");
    assert_eq!(revoke_reply["result"]["revoked"], true, "{revoke_reply}");
    assert!(!app.preferences.plugin_grants.contains_key("keeper"), "background plugin.revoke must remove the revoked grant");
    assert!(!app.session.plugin_state.grants.contains_key("keeper"));
}

// ---- Tab status marks ----

use tab_status::{TabStatus, assistant_overview, tab_status, tab_status_for, tab_statuses};

#[test]
fn tab_status_follows_its_priority() {
    use TabStatus::{Done, Error, NeedsAuth, Waiting, Working};
    assert_eq!(tab_status_for(State::Busy, 2, true, true, true), Some(Waiting(2)), "approvals first");
    assert_eq!(tab_status_for(State::Ready, 1, false, false, false), Some(Waiting(1)));
    assert_eq!(tab_status_for(State::Busy, 0, true, true, true), Some(Working));
    assert_eq!(tab_status_for(State::Starting, 0, false, false, false), Some(Working));
    assert_eq!(tab_status_for(State::Failed, 0, false, false, true), Some(Error));
    assert_eq!(tab_status_for(State::Exited, 0, false, false, true), Some(Error));
    assert_eq!(tab_status_for(State::Ready, 0, true, false, true), Some(Error), "a stopped turn");
    assert_eq!(tab_status_for(State::Ready, 0, false, true, true), Some(Error), "a turn that ended with an error");
    assert_eq!(tab_status_for(State::NeedsAuth, 0, false, false, true), Some(NeedsAuth));
    assert_eq!(tab_status_for(State::Ready, 0, false, false, true), Some(Done));
    assert_eq!(tab_status_for(State::Off, 0, false, false, true), Some(Done));
    assert_eq!(tab_status_for(State::Ready, 0, false, false, false), None);
    assert_eq!(tab_status_for(State::Off, 0, false, false, false), None);
}

/// A tab whose agent was asked once, with the panel closed.
fn tab_that_asked() -> (SolveApp, Script, egui::Context) {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.open = false;
    send(&mut app, &ctx, "first request".into());
    (app, script, ctx)
}

#[test]
fn a_turn_ending_behind_leaves_a_done_mark_until_the_tab_is_shown() {
    let (mut app, first, ctx) = tab_that_asked();
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert_eq!(app.docs.active, 1);
    assert_eq!(tab_statuses(&app), vec![Some(TabStatus::Working), None]);
    ended(&first, "");
    poll(&mut app, &ctx);
    assert!(app.docs.slot(0).unwrap().agent_chat.unread_done);
    assert!(!app.agent_chat.unread_done);
    assert_eq!(tab_statuses(&app), vec![Some(TabStatus::Done), None]);
    crate::documents::switch(&mut app, 0);
    assert!(!app.agent_chat.unread_done, "showing the tab is seeing it");
    assert_eq!(tab_statuses(&app), vec![None, None]);
}

#[test]
fn clicking_the_shown_tab_over_the_start_page_clears_its_done_mark() {
    let (mut app, script, ctx) = tab_that_asked();
    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(app.agent_chat.unread_done, "the panel was closed");
    let active = app.docs.active;

    // The design is already in view: its tab clicked again, or the control channel's `switch` (as a
    // save prompt shows the tab it asks about), shows nothing new and keeps the mark.
    app.home.open = false;
    crate::documents::switch(&mut app, active);
    assert!(app.agent_chat.unread_done, "a click on the tab already shown keeps the mark");
    crate::documents::control(&mut app, &json!({"action": "switch"}));
    assert_eq!(app.docs.active, active);
    assert!(app.agent_chat.unread_done, "switching to the design in view keeps the mark");

    // A file dialog holds the tabs as they are: nothing is shown, nothing is seen.
    app.home.open = true;
    app.disk_prompt = true;
    crate::documents::switch(&mut app, active);
    assert!(app.home.open && app.agent_chat.unread_done, "the file dialog keeps the start page and the mark");
    app.disk_prompt = false;

    // A tab that does not exist shows nothing.
    let past = app.docs.count();
    crate::documents::switch(&mut app, past);
    assert!(app.agent_chat.unread_done, "no tab, nothing seen");

    // The only design's tab over the start page shows it again.
    app.home.open = true;
    crate::documents::switch(&mut app, active);
    assert_eq!(app.docs.active, active);
    assert!(!app.home.open, "the tab takes the start page away");
    assert!(!app.agent_chat.unread_done, "showing the tab again is seeing what it finished");
    assert_eq!(tab_status(&app.agent_chat), None);

    // The same with several designs: the shown one's tab, clicked without and then over the start page.
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    let active = app.docs.active;
    app.agent_chat.unread_done = true;
    app.home.open = false;
    crate::documents::switch(&mut app, active);
    assert!(app.agent_chat.unread_done, "the tab already shown keeps the mark");
    app.home.open = true;
    crate::documents::switch(&mut app, active);
    assert_eq!(app.docs.active, active);
    assert!(!app.home.open && !app.agent_chat.unread_done, "its tab shows the design and what it finished");
}

#[test]
fn a_turn_ending_in_the_shown_tab_is_unread_only_while_the_panel_is_closed() {
    let (mut app, script, ctx) = tab_that_asked();
    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(app.agent_chat.unread_done, "the panel was closed");
    assert_eq!(tab_status(&app.agent_chat), Some(TabStatus::Done));
    app.agent_chat.open = true;
    poll(&mut app, &ctx);
    assert!(!app.agent_chat.unread_done, "opening the panel is seeing it");

    send(&mut app, &ctx, "second request".into());
    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(!app.agent_chat.unread_done, "the panel was open as the turn ended");
    assert_eq!(tab_status(&app.agent_chat), None);
}

#[test]
fn a_new_turn_and_new_chat_clear_the_done_mark() {
    let (mut app, script, ctx) = tab_that_asked();
    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(app.agent_chat.unread_done);
    send(&mut app, &ctx, "second request".into());
    assert!(!app.agent_chat.unread_done, "a new turn starts");
    assert_eq!(tab_status(&app.agent_chat), Some(TabStatus::Working));

    app.agent_chat.unread_done = true;
    new_chat(&mut app);
    assert!(!app.agent_chat.unread_done);
}

#[test]
fn a_stopped_failed_or_discarded_end_is_not_a_done_mark() {
    for reason in ["cancelled", "error", "auth"] {
        let (mut app, script, ctx) = tab_that_asked();
        ended(&script, reason);
        poll(&mut app, &ctx);
        assert!(!app.agent_chat.unread_done, "{reason}");
    }
    // An error end is shown as an error until the task is continued.
    let (mut app, script, ctx) = tab_that_asked();
    ended(&script, "error");
    poll(&mut app, &ctx);
    assert_eq!(tab_status(&app.agent_chat), Some(TabStatus::Error));

    // New chat while a message runs: the late end of the old one is not reported.
    let (mut app, script, ctx) = tab_that_asked();
    new_chat(&mut app);
    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(!app.agent_chat.unread_done, "discarded end");
}

#[test]
fn disconnecting_a_tab_clears_its_done_mark() {
    let mut chat = chat();
    chat.unread_done = true;
    let mut session = solidcraft_engine_app::session();
    chat.disconnect_document(&mut session, false);
    assert!(!chat.unread_done);
}

#[test]
fn the_done_mark_travels_with_the_conversation() {
    let mut a = chat();
    a.unread_done = true;
    let mut b = chat();
    a.swap_document(&mut b);
    assert!(!a.unread_done && b.unread_done);
    a.swap_document(&mut b);
    assert!(a.unread_done && !b.unread_done);
}

#[test]
fn a_shared_conversation_marks_only_the_shown_tab() {
    let (mut app, _script, _ctx) = app_with_script();
    app.preferences.agent_shared_session = true;
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    app.agent_chat.unread_done = true;
    app.docs.slot_mut(0).unwrap().agent_chat.unread_done = true;
    assert_eq!(tab_statuses(&app), vec![None, Some(TabStatus::Done)], "the other tab's dot would repeat the shared one");
    app.preferences.agent_shared_session = false;
    assert_eq!(tab_statuses(&app), vec![Some(TabStatus::Done), Some(TabStatus::Done)]);
    app.preferences.ai_features = false;
    assert_eq!(tab_statuses(&app), vec![None, None], "the Assistant is off");
    assert!(assistant_overview(&app).entries.is_empty());
}

#[test]
fn the_overview_counts_and_sorts_the_tabs_by_urgency() {
    let (mut app, _script, _ctx) = app_with_script();
    for _ in 0..3 {
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    }
    assert_eq!((app.docs.count(), app.docs.active), (4, 3));
    app.docs.slot_mut(0).unwrap().agent_chat.state = Some(State::Busy);
    app.docs.slot_mut(1).unwrap().agent_chat.unread_done = true;
    app.docs.slot_mut(2).unwrap().agent_chat.state = Some(State::Failed);
    app.agent_chat.items.push(Item::Permission { key: 1, title: "batch".into(), options: Vec::new(), answer: None, plan: None });

    let overview = assistant_overview(&app);
    let order: Vec<(usize, Option<TabStatus>, bool)> = overview.entries.iter().map(|e| (e.index, e.status, e.active)).collect();
    assert_eq!(
        order,
        vec![
            (3, Some(TabStatus::Waiting(1)), true),
            (0, Some(TabStatus::Working), false),
            (2, Some(TabStatus::Error), false),
            (1, Some(TabStatus::Done), false),
        ]
    );
    assert_eq!((overview.busy_tabs, overview.waiting_total, overview.unread_done_tabs), (1, 1, 1));
    assert!(overview.background_active);

    // The shown tab is listed even without a status, after the others.
    app.agent_chat.items.clear();
    let overview = assistant_overview(&app);
    let order: Vec<(usize, Option<TabStatus>)> = overview.entries.iter().map(|e| (e.index, e.status)).collect();
    assert_eq!(order, vec![(0, Some(TabStatus::Working)), (2, Some(TabStatus::Error)), (1, Some(TabStatus::Done)), (3, None)]);
    assert_eq!(overview.waiting_total, 0);

    // Nothing behind: nothing to look at.
    app.docs.slot_mut(0).unwrap().agent_chat.state = None;
    app.docs.slot_mut(1).unwrap().agent_chat.unread_done = false;
    app.docs.slot_mut(2).unwrap().agent_chat.state = None;
    let overview = assistant_overview(&app);
    assert!(!overview.background_active);
    assert_eq!(overview.entries.len(), 1);
    assert!(overview.entries[0].active && overview.entries[0].status.is_none());
}

// ---- The Assistant button's mark and overview card ----

#[test]
fn the_assistant_button_mark_follows_its_priority() {
    use crate::ui_kit::AssistantEntryState as Mark;
    use overview::state_for;
    assert_eq!(state_for(AssistantMark::Busy, 2, 3, true, 1, true, true), Mark::Waiting(2), "approvals first, in every design");
    assert_eq!(state_for(AssistantMark::Busy, 0, 2, false, 1, true, true), Mark::BusyCount(2), "several work");
    assert_eq!(state_for(AssistantMark::Ready, 0, 1, true, 0, false, false), Mark::BusyCount(1), "one works in another design");
    assert_eq!(state_for(AssistantMark::Busy, 0, 1, false, 0, false, false), Mark::Busy, "only the shown design works: the spinner stays");
    assert_eq!(state_for(AssistantMark::Busy, 0, 1, false, 1, false, false), Mark::Busy, "the spinner wins over a finished turn elsewhere");
    assert_eq!(state_for(AssistantMark::Ready, 0, 0, false, 0, true, true), Mark::Stopped, "a failure in any design");
    assert_eq!(state_for(AssistantMark::Ready, 0, 0, false, 0, false, true), Mark::NeedsAuth, "a sign-in any design needs");
    assert_eq!(state_for(AssistantMark::Ready, 0, 0, false, 2, true, true), Mark::Stopped, "a failure wins over a finished turn");
    assert_eq!(state_for(AssistantMark::Ready, 0, 0, false, 2, false, true), Mark::NeedsAuth, "a sign-in wins over a finished turn");
    assert_eq!(state_for(AssistantMark::Ready, 0, 0, false, 2, false, false), Mark::UnreadDone, "a finished turn nobody saw");
    for (mark, expected) in [
        (AssistantMark::Quiet, Mark::Quiet),
        (AssistantMark::Ready, Mark::Ready),
        (AssistantMark::Busy, Mark::Busy),
        (AssistantMark::NeedsAuth, Mark::NeedsAuth),
        (AssistantMark::NoDesign, Mark::NeedsAuth),
        (AssistantMark::Stopped, Mark::Stopped),
        (AssistantMark::Waiting(3), Mark::Waiting(3)),
    ] {
        assert_eq!(state_for(mark, 0, 0, false, 0, false, false), expected, "{mark:?}");
    }
}

#[test]
fn the_assistant_button_counts_the_designs_that_work() {
    use crate::ui_kit::AssistantEntryState as Mark;
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    assert_eq!(crate::toolbar::assistant_state(&h.app), Mark::Quiet);
    h.app.agent_chat.state = Some(State::Busy);
    assert_eq!(crate::toolbar::assistant_state(&h.app), Mark::Busy, "the shown design alone: the spinner");
    h.app.docs.slot_mut(0).unwrap().agent_chat.state = Some(State::Busy);
    assert_eq!(crate::toolbar::assistant_state(&h.app), Mark::BusyCount(2));
    h.app.agent_chat.state = None;
    assert_eq!(crate::toolbar::assistant_state(&h.app), Mark::BusyCount(1), "one works behind");
    h.app.docs.slot_mut(0).unwrap().agent_chat.state = None;
    h.app.docs.slot_mut(0).unwrap().agent_chat.unread_done = true;
    assert_eq!(crate::toolbar::assistant_state(&h.app), Mark::UnreadDone);
    // A failure or a sign-in in any design shows on the button, before a finished turn nobody saw.
    h.app.docs.slot_mut(0).unwrap().agent_chat.unread_done = false;
    assert_eq!(crate::toolbar::assistant_state(&h.app), Mark::Quiet);
    h.app.docs.slot_mut(0).unwrap().agent_chat.state = Some(State::Failed);
    assert_eq!(crate::toolbar::assistant_state(&h.app), Mark::Stopped, "one design's agent failed");
    h.app.docs.slot_mut(0).unwrap().agent_chat.state = Some(State::NeedsAuth);
    assert_eq!(crate::toolbar::assistant_state(&h.app), Mark::NeedsAuth, "one design's agent needs a sign-in");
    h.app.agent_chat.unread_done = true;
    assert_eq!(crate::toolbar::assistant_state(&h.app), Mark::NeedsAuth, "the sign-in behind wins over the shown design's finished turn");
    h.app.docs.slot_mut(0).unwrap().agent_chat.state = Some(State::Failed);
    assert_eq!(crate::toolbar::assistant_state(&h.app), Mark::Stopped, "the failure behind wins over the shown design's finished turn");
    h.app.docs.slot_mut(0).unwrap().agent_chat.state = Some(State::NeedsAuth);
    h.app.agent_chat.unread_done = false;
    h.app.agent_chat.unfinished = Some(("make a plate".into(), false, None, Vec::new(), "make a plate".into()));
    assert_eq!(crate::toolbar::assistant_state(&h.app), Mark::Stopped, "the shown design's turn ended with an error");
}

/// The pointer rests on `at` for a few frames.
fn hover_at(h: &mut crate::scenario::Harness, at: egui::Pos2) {
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    h.frames(2);
}

#[test]
fn hovering_the_assistant_button_lists_the_designs_and_a_row_opens_that_design() {
    use solidcraft_ui_registry::{handle_at, rect_of};
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    assert_eq!((h.app.docs.count(), h.app.docs.active), (2, 1));
    h.app.docs.slot_mut(0).unwrap().agent_chat.unread_done = true;
    h.app.agent_chat.open = false;
    h.frames(3);
    assert!(rect_of("assistant:popover").is_none(), "no card before the pointer comes");
    let button = handle_at("titlebar:assistant").expect("the Assistant button");
    hover_at(&mut h, button);
    let card = rect_of("assistant:popover").expect("a finished turn behind: resting on the button opens the overview");
    assert!(card.width() <= 260.0 + 0.5, "{card:?}");
    assert!(!h.app.agent_chat.open, "the panel is left alone");
    for index in 0..2 {
        let row = rect_of(&format!("assistant:popover:tab:{index}")).unwrap_or_else(|| panic!("a row for design {index}"));
        assert!(card.contains_rect(row), "row {index} {row:?} is in the card {card:?}");
    }
    let row = handle_at("assistant:popover:tab:0").unwrap();
    click_at(&mut h, row, egui::PointerButton::Primary);
    h.frames(2);
    assert_eq!(h.app.docs.active, 0, "the row shows its design");
    assert!(h.app.agent_chat.open, "and opens the Assistant there");
    assert!(!h.app.agent_chat.unread_done && tab_statuses(&h.app) == vec![None, None], "what it finished is seen");
    assert!(rect_of("assistant:popover").is_none(), "the card closes");
}

#[test]
fn right_clicking_the_assistant_button_still_opens_the_app_bar_item_menu() {
    use crate::context_menu::Target;
    use solidcraft_ui_registry::{handle_at, rect_of};
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.agent_chat.open = false;
    h.frames(3);
    let button = handle_at("titlebar:assistant").expect("the Assistant button");
    click_at(&mut h, button, egui::PointerButton::Secondary);
    h.frames(2);
    assert!(h.app.viewport.context_menu.is_some(), "a right click opens the bar's item menu");
    assert_eq!(h.app.menu.target, Target::AppBar { id: Some("assistant".into()) });
    assert!(!h.app.agent_chat.open, "the panel is left alone");
    crate::context_menu::close(&mut h.app);
    h.app.menu.target = Target::default();

    // Also while the overview card shows: the card gives way to the menu.
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    h.app.docs.slot_mut(0).unwrap().agent_chat.state = Some(State::Busy);
    hover_at(&mut h, egui::pos2(5.0, 200.0));
    hover_at(&mut h, button);
    assert!(rect_of("assistant:popover").is_some(), "a design works behind: the card shows on hover");
    click_at(&mut h, button, egui::PointerButton::Secondary);
    h.frames(2);
    assert!(h.app.viewport.context_menu.is_some(), "the right click still opens the bar's item menu");
    assert_eq!(h.app.menu.target, Target::AppBar { id: Some("assistant".into()) });
    assert!(rect_of("assistant:popover").is_none(), "and the card gives way");
    assert!(!h.app.agent_chat.open, "the panel is left alone");
    // While the menu is open, the pointer leaving and coming back does not bring the card over it.
    hover_at(&mut h, egui::pos2(5.0, 200.0));
    hover_at(&mut h, button);
    assert!(h.app.viewport.context_menu.is_some(), "the menu is still open");
    assert!(rect_of("assistant:popover").is_none(), "the card stays away while the menu is open");
}

#[test]
fn hovering_the_assistant_button_shows_the_overview_only_when_there_is_something_to_see() {
    use solidcraft_ui_registry::{handle_at, rect_of};
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.agent_chat.open = false;
    h.frames(3);
    let button = handle_at("titlebar:assistant").expect("the Assistant button");
    hover_at(&mut h, button);
    assert!(rect_of("assistant:popover").is_none(), "one quiet design has nothing to list");

    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    h.app.docs.slot_mut(0).unwrap().agent_chat.state = Some(State::Busy);
    hover_at(&mut h, egui::pos2(5.0, 200.0));
    hover_at(&mut h, button);
    let card = rect_of("assistant:popover").expect("a design works behind: the card opens on hover");
    let row = handle_at("assistant:popover:tab:0").expect("the working design's row");
    // The card stays while the pointer crosses the gap and rests on it.
    hover_at(&mut h, egui::pos2(button.x, card.top() - 2.0));
    assert!(rect_of("assistant:popover").is_some(), "the gap between button and card keeps it open");
    hover_at(&mut h, row);
    assert!(rect_of("assistant:popover").is_some(), "the card keeps itself open under the pointer");
    hover_at(&mut h, egui::pos2(5.0, 200.0));
    assert!(rect_of("assistant:popover").is_none(), "it closes when the pointer leaves");

    // A left click is still the instant toggle.
    hover_at(&mut h, button);
    assert!(rect_of("assistant:popover").is_some());
    click_at(&mut h, button, egui::PointerButton::Primary);
    h.frames(1);
    assert!(h.app.agent_chat.open, "the click opened the panel");
    assert!(rect_of("assistant:popover").is_none(), "and the card gave way");
}

#[test]
fn a_row_for_the_shown_design_leaves_the_start_page_and_opens_the_assistant() {
    use solidcraft_ui_registry::{handle_at, rect_of};
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    assert_eq!((h.app.docs.count(), h.app.docs.active), (2, 1));
    h.app.agent_chat.open = false;
    // A finished turn behind makes the card worth showing.
    h.app.docs.slot_mut(0).unwrap().agent_chat.unread_done = true;
    h.frames(3);
    h.app.home.open = true;
    h.frames(2);
    let button = handle_at("titlebar:assistant").expect("the Assistant button");
    hover_at(&mut h, button);
    assert!(rect_of("assistant:popover").is_some(), "the card opens over the start page");
    let row = handle_at("assistant:popover:tab:1").expect("the shown design is listed");
    click_at(&mut h, row, egui::PointerButton::Primary);
    h.frames(2);
    assert_eq!(h.app.docs.active, 1, "the design stays the shown one");
    assert!(!h.app.home.open, "its row takes the start page away, as its tab does");
    assert!(h.app.agent_chat.open, "and opens the Assistant");
}

/// In shared-session mode (`agent_shared_session == true`), opening a STEP/design with
/// `doc.open {new_tab: true}`, inspecting the newly opened tab, returning to the original tab via
/// `document.activate`, and editing there keeps one active turn with intact per-tab undo.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn shared_session_doc_open_new_tab_inspect_and_document_activate_back_keeps_undo() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-shared-newtab-return-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let first_path = dir.join("first.solidcraft");
    let step_path = dir.join("imported.step");

    let mut step_source = solidcraft_engine_app::session();
    step_source.execute("solid.box", &boxed(100.0)["params"]).unwrap();
    step_source.execute("file.export_step", &json!({"path": step_path})).unwrap();

    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = true;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    app.run("file.save_as", json!({"path": first_path})).unwrap();
    let first_id = app.session.document_id.clone();

    send(&mut app, &ctx, "open step in new tab then edit original".into());
    let turn_active = app.agent_chat.active_turn().expect("turn is active");
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(20.0))["ok"], true);
    assert_eq!(app.session.doc.features.len(), 2);

    let opened = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "doc.open", "params": {"path": step_path, "new_tab": true}, "allow_paths": [&dir]}),
    );
    assert_eq!(opened["ok"], true, "{opened}");
    assert_eq!(app.docs.count(), 2);
    assert_eq!(app.docs.active, 1);
    assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed));
    assert!(!script.calls().iter().any(|c| matches!(c.as_str(), "cancel" | "new_session")));

    let inspected = chat_tool(&mut app, &tx, &ctx, "document.inspect", json!({}));
    assert_eq!(inspected["ok"], true, "{inspected}");

    let activated = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "document.activate", "params": {"document_id": first_id}, "allow_paths": [&dir]}),
    );
    assert_eq!(activated["ok"], true, "{activated}");
    assert_eq!((app.docs.active, app.session.document_id.as_str()), (0, first_id.as_str()));
    assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed));

    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(40.0))["ok"], true);
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(60.0))["ok"], true);
    assert_eq!(app.session.doc.features.len(), 4);

    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(!script.calls().iter().any(|c| matches!(c.as_str(), "cancel" | "new_session")));
    assert!(app.agent_chat.turn.is_none());

    // Both post-return edits merge into one undo step; undoing again rolls back the pre-switch edit.
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.features.len(), 2);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.features.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// In shared-session mode (`agent_shared_session == true`), browsing to another tab while a turn
/// is busy keeps the turn running on its target tab, routes tools to that background tab without
/// mutating the browsed tab, locks composer input/queue controls with a jump-back banner, and
/// unlocks immediately when the turn ends.
#[test]
fn shared_session_user_browse_while_busy_routes_to_target_tab_and_locks_composer() {
    use solidcraft_ui_registry::{handle_at, rect_of};

    let mut h = narrow_chat();
    h.app.home.open = false;
    h.app.preferences.ai_features = true;
    h.app.preferences.agent_shared_session = true;
    h.app.preferences.ai_permissions = agents::Mode::All;
    let script = Script::default();
    h.app.agent_chat.backend = Some(Box::new(script.clone()));
    h.app.agent_chat.state = Some(State::Ready);
    let (tx, rx) = channel();
    h.app.agent_chat.tools_rx = Some(rx);
    h.app.session.doc_mut().name = "TabZero".into();

    let mut tab_one = solidcraft_engine_app::session();
    tab_one.doc_mut().name = "TabOne".into();
    crate::documents::open_tab_behind(&mut h.app, tab_one).unwrap();
    assert_eq!((h.app.docs.count(), h.app.docs.active), (2, 0));

    let ctx = h.ctx.clone();
    send(&mut h.app, &ctx, "build on tab zero".into());
    let turn_active = h.app.agent_chat.active_turn().expect("turn is active");
    assert!(busy_other_tab(&h.app).is_none());

    // User browses to Tab 1 while the Assistant is busy on Tab 0.
    crate::documents::switch(&mut h.app, 1);
    assert_eq!(h.app.docs.active, 1);
    assert!(h.app.agent_chat.turn.is_some(), "switching tabs must not end a busy shared turn");
    assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed));
    assert!(!script.calls().iter().any(|c| c == "cancel"), "switching tabs must not cancel the backend");
    assert_eq!(busy_other_tab(&h.app), Some((0, "TabZero".to_string())));

    // Tool calls execute against Tab 0 in the background; Tab 1 stays untouched.
    let built = chat_tool(&mut h.app, &tx, &ctx, "engine.execute", boxed(20.0));
    assert_eq!(built["ok"], true, "{built}");
    assert!(h.app.session.doc.features.is_empty(), "browsed Tab 1 must stay untouched");
    assert_eq!(h.app.docs.slot(0).expect("Tab 0 in background").session.doc.features.len(), 1);

    // Foreground-only screenshots are refused instead of capturing Tab 1.
    let shot = chat_tool(&mut h.app, &tx, &ctx, "ui.screenshot", json!({}));
    assert_eq!(shot["ok"], false, "background screenshot must be refused: {shot}");

    // The panel shows the working-tab banner + jump button and keeps input/send locked.
    h.app.agent_chat.input = "queued while browsing".into();
    h.frames(2);
    assert!(rect_of("agent_chat:other_tab_banner").is_some(), "working-tab banner must be drawn");
    assert!(handle_at("agent_chat:switch_to_tab").is_some(), "jump-to-tab button must be drawn");
    h.step(&json!({"click": {"handle": "agent_chat:send"}})).unwrap();
    h.frames(1);
    assert!(h.app.agent_chat.pending.is_empty(), "disabled queue button must not enqueue while locked");
    assert_eq!(h.app.agent_chat.input, "queued while browsing");

    // Turn finishes while still viewing Tab 1: composer immediately unlocks.
    ended(&script, "");
    poll(&mut h.app, &ctx);
    assert!(h.app.agent_chat.turn.is_none());
    assert!(busy_other_tab(&h.app).is_none());

    // Start a second turn on Tab 0, browse to Tab 1, and verify the banner's jump button returns to Tab 0.
    crate::documents::switch(&mut h.app, 0);
    assert_eq!(h.app.session.doc.features.len(), 1);
    assert_eq!(h.app.session.undo.len(), 1);
    h.app.session.doc_mut().features.clear();
    send(&mut h.app, &ctx, "second turn on tab zero".into());
    crate::documents::switch(&mut h.app, 1);
    h.frames(2);
    assert_eq!(busy_other_tab(&h.app), Some((0, "TabZero".to_string())));
    h.step(&json!({"click": {"handle": "agent_chat:switch_to_tab"}})).unwrap();
    h.frames(1);
    assert_eq!(h.app.docs.active, 0, "clicking the banner button must switch back to Tab 0");
    assert!(busy_other_tab(&h.app).is_none());

    // Closing the busy target tab while browsing another tab cancels the turn cleanly.
    crate::documents::switch(&mut h.app, 1);
    crate::documents::close(&mut h.app, 0, true);
    assert!(h.app.agent_chat.turn.is_none(), "closing the target tab must end the busy shared turn");
    assert!(script.calls().iter().any(|c| c == "cancel"));
}

/// A request that names its `document` runs on that design once allowed, as it does without a
/// question, even while the turn works on another tab in the background.
#[test]
fn an_allowed_request_follows_its_document_not_the_turns_tab() {
    fn until_reply(app: &mut SolveApp, ctx: &egui::Context, reply: &Receiver<Value>) -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            app.drain_control(ctx);
            app.now += 1.0;
            crate::agent_cursor::step(app, ctx);
            crate::file_load::tick(app, ctx);
            app.poll_control_jobs(ctx);
            if let Ok(response) = reply.try_recv() {
                return response;
            }
            assert!(std::time::Instant::now() < deadline, "the allowed request did not finish");
            std::thread::yield_now();
        }
    }

    let mut h = narrow_chat();
    h.app.home.open = false;
    h.app.preferences.ai_features = true;
    h.app.preferences.agent_shared_session = true;
    h.app.preferences.ai_permissions = agents::Mode::All;
    h.app.agent_chat.backend = Some(Box::new(Script::default()));
    h.app.agent_chat.state = Some(State::Ready);
    let (tx, rx) = channel();
    h.app.agent_chat.tools_rx = Some(rx);
    h.app.session.doc_mut().name = "TabZero".into();
    let mut tab_one = solidcraft_engine_app::session();
    tab_one.doc_mut().name = "TabOne".into();
    crate::documents::open_tab_behind(&mut h.app, tab_one).unwrap();

    // The turn works on Tab 0; the user shows Tab 1.
    let ctx = h.ctx.clone();
    send(&mut h.app, &ctx, "build on tab zero".into());
    crate::documents::switch(&mut h.app, 1);
    assert_eq!(h.app.agent_chat.target_tab(), h.app.docs.slot(0).map(|s| s.tab));

    // Without a question, a request naming Tab 1 runs on Tab 1.
    let mut step = boxed(0.0);
    step["document"] = json!("TabOne");
    let direct = chat_tool(&mut h.app, &tx, &ctx, "engine.execute", step);
    assert_eq!(direct["ok"], true, "{direct}");
    assert_eq!(h.app.session.doc.features.len(), 1);
    assert!(h.app.docs.slot(0).expect("Tab 0 in background").session.doc.features.is_empty());

    // Asked and allowed, the same request goes to the same design.
    h.app.preferences.ai_permissions = agents::Mode::Ask;
    let mut step = boxed(20.0);
    step["document"] = json!("TabOne");
    let reply = ask(&tx, "engine.execute", step);
    pump_tools(&mut h.app);
    assert_eq!(h.app.agent_chat.waiting(), 1, "a modelling command asks");
    let id = h.app.agent_chat.held[0].id;
    approve(&mut h.app, id, true);
    let allowed = until_reply(&mut h.app, &ctx, &reply);
    assert_eq!(allowed["ok"], true, "{allowed}");
    assert_eq!(h.app.session.doc.features.len(), 2, "the allowed request runs on the tab its `document` names");
    assert!(h.app.docs.slot(0).expect("Tab 0 in background").session.doc.features.is_empty(), "the turn's own tab stays untouched");
}

/// In per-tab mode (`agent_shared_session == false`), `view.next_tab` and `view.previous_tab`
/// are refused cleanly during an assistant turn instead of stranding the Assistant in a background tab.
#[test]
fn per_tab_mode_refuses_view_tab_cycling_without_stranding_assistant() {
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = false;

    let mut second = solidcraft_engine_app::session();
    second.execute("solid.box", &boxed(100.0)["params"]).unwrap();
    let second_id = second.document_id.clone();
    crate::documents::open_tab_behind(&mut app, second).unwrap();
    assert_eq!((app.docs.count(), app.docs.active), (2, 0));

    send(&mut app, &ctx, "try cycling tabs in per-tab mode".into());
    for cmd in ["view.next_tab", "view.previous_tab"] {
        let r = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": cmd, "params": {}}));
        assert_eq!(r["ok"], false, "per-tab mode must refuse {cmd}: {r}");
        assert!(
            r["error"].as_str().is_some_and(|e| e.contains("Keep one chat across design tabs")),
            "{cmd} refusal should guide to shared-session setting: {r}"
        );
        assert_eq!(app.docs.active, 0, "{cmd} must not switch tabs");
        assert!(app.agent_chat.backend.is_some(), "{cmd} must not strand the Assistant in a background slot");
    }

    let activate = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "document.activate", "params": {"document_id": second_id}}));
    assert_eq!(activate["ok"], false, "per-tab mode must refuse document.activate: {activate}");
    assert!(
        activate["error"]
            .as_str()
            .is_some_and(|e| e.contains("the design is already open in another tab") && e.contains("Keep one chat across design tabs")),
        "{activate}"
    );
    ended(&script, "");
    poll(&mut app, &ctx);
}

fn entity_link_pos(h: &crate::scenario::Harness, sentence_substring: &str, target: &str) -> egui::Pos2 {
    let mut at = None;
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape
                && text.galley.text().contains(sentence_substring)
                && let Some(byte_start) = text.galley.text().find(target)
            {
                let char_start = text.galley.text()[..byte_start].chars().count();
                let char_mid = char_start + target.chars().count() / 2;
                let rect = text.galley.pos_from_cursor(egui::text::CCursor::new(char_mid));
                at = Some(text.pos + rect.center().to_vec2());
            }
        });
    }
    at.expect("entity link text is visible")
}

#[test]
fn assistant_clickable_body_link_hovers_selects_reveals_frames_and_ignores_drag_select() {
    let mut h = narrow_chat();
    h.app.home.open = false;
    h.app.ui.layout = crate::ui_kit::LayoutMode::Docked;
    resize_chat(&mut h, 420.0);
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 20, 0], "body_name": "BracketPlate"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.ui.show_browser = false;
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "Check `BracketPlate` next.".into() });
    h.frames(4);

    let at = entity_link_pos(&h, "Check BracketPlate", "BracketPlate");

    // Hovering populates viewport preview highlight and moving away clears it.
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    assert_eq!(h.app.viewport.hover_bodies, vec!["BracketPlate".to_string()]);
    h.frame_with(vec![egui::Event::PointerMoved(egui::pos2(5.0, 5.0))]);
    assert!(h.app.viewport.hover_bodies.is_empty());

    // Drag-selecting across the link selects text without navigating.
    let drag_end = at + egui::vec2(45.0, 0.0);
    h.frame_with(vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
    ]);
    h.frame_with(vec![egui::Event::PointerMoved(drag_end)]);
    h.frame_with(vec![egui::Event::PointerButton {
        pos: drag_end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection());
    assert!(h.app.session.selection.is_empty(), "drag-select must not navigate");

    // Clear text selection, then single-click the link to select, reveal, and frame.
    h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().clear_selection();
    h.frames(2);
    let cam_before = h.app.cam;
    transcript_click(&mut h, at);
    assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Body { name: "BracketPlate".into() }]);
    assert!(h.app.ui.show_browser);
    assert_eq!(h.app.tree.reveal.as_deref(), Some("BracketPlate"));
    assert!(h.app.cam != cam_before || h.app.cam_anim.is_some(), "clicking body link frames bounds");
}

#[test]
fn assistant_clickable_occurrence_link_hovers_selects_reveals_and_frames() {
    let mut h = narrow_chat();
    h.app.home.open = false;
    h.app.ui.layout = crate::ui_kit::LayoutMode::Docked;
    resize_chat(&mut h, 420.0);
    let occ = h.app.run("component.create", json!({"name": "Cartridge"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [80, 0, 0], "body_name": "Shell"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.ui.show_browser = false;
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "Inspect Cartridge for clearance.".into() });
    h.frames(4);

    let at = entity_link_pos(&h, "Inspect Cartridge", "Cartridge");

    // Hovering an occurrence lights all of its bodies in the viewport.
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    assert_eq!(h.app.viewport.hover_bodies, vec!["Shell".to_string()]);
    h.frame_with(vec![egui::Event::PointerMoved(egui::pos2(5.0, 5.0))]);
    assert!(h.app.viewport.hover_bodies.is_empty());

    let cam_before = h.app.cam;
    transcript_click(&mut h, at);
    assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Occurrence { path: vec![occ] }]);
    assert!(h.app.ui.show_browser);
    assert_eq!(h.app.tree.reveal_occurrence, Some(vec![occ]));
    assert!(h.app.cam != cam_before || h.app.cam_anim.is_some(), "clicking occurrence link frames bounds");
}

#[test]
fn assistant_clickable_open_tab_fallback_activates_target_tab() {
    let mut h = narrow_chat();
    h.app.home.open = false;
    h.app.ui.layout = crate::ui_kit::LayoutMode::Docked;
    resize_chat(&mut h, 420.0);
    h.app.session.doc_mut().name = "MainDesign".into();
    crate::documents::new_tab(&mut h.app);
    h.app.session.doc_mut().name = "SpareWheel".into();
    crate::documents::switch(&mut h.app, 0);
    assert_eq!((h.app.docs.count(), h.app.docs.active), (2, 0));

    h.app.agent_chat.open = true;
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "Compare against `SpareWheel`.".into() });
    h.frames(4);

    let at = entity_link_pos(&h, "Compare against SpareWheel", "SpareWheel");
    transcript_click(&mut h, at);
    assert_eq!(h.app.docs.active, 1);
    assert_eq!(h.app.session.doc.name, "SpareWheel");
}

#[test]
fn assistant_ignores_untitled_background_tabs_for_entity_links() {
    let mut h = narrow_chat();
    h.app.home.open = false;
    h.app.ui.layout = crate::ui_kit::LayoutMode::Docked;
    resize_chat(&mut h, 420.0);
    h.app.session.doc_mut().name = "MainDesign".into();
    crate::documents::new_tab(&mut h.app);
    assert_eq!(h.app.session.doc.name, "Untitled");
    crate::documents::new_tab(&mut h.app);
    h.app.session.doc_mut().name = "SpareWheel".into();
    crate::documents::switch(&mut h.app, 0);
    assert_eq!((h.app.docs.count(), h.app.docs.active), (3, 0));

    let index = super::entity_links::EntityIndex::from_app(&h.app);
    assert!(index.exact("Untitled").is_none());
    assert!(index.exact("SpareWheel").is_some());
    let spans = index.find_in_prose("Check Untitled and SpareWheel.");
    assert!(spans.iter().all(|(_, _, entry)| entry.name != "Untitled"));
    assert!(spans.iter().any(|(_, _, entry)| entry.name == "SpareWheel"));

    h.app.preferences.language = "fr".into();
    let fr_index = super::entity_links::EntityIndex::from_app(&h.app);
    assert!(fr_index.exact("Untitled").is_none());
    assert!(fr_index.exact("Sans titre").is_none());
    assert!(fr_index.exact("SpareWheel").is_some());
}

#[test]
fn assistant_clickable_link_navigates_with_small_pointer_jitter_and_existing_selection() {
    let mut h = narrow_chat();
    h.app.home.open = false;
    h.app.ui.layout = crate::ui_kit::LayoutMode::Docked;
    resize_chat(&mut h, 420.0);
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [90, 30, 0], "body_name": "JitterPart"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "Check JitterPart carefully.".into() });
    h.frames(4);

    // First make an existing text selection elsewhere in the reply.
    let start = entity_link_pos(&h, "Check JitterPart", "Check");
    let end = start + egui::vec2(25.0, 0.0);
    h.frame_with(vec![
        egui::Event::PointerMoved(start),
        egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
    ]);
    h.frame_with(vec![egui::Event::PointerMoved(end)]);
    h.frame_with(vec![egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection());

    // Now click the link with a 3px micro-jitter between press and release: must clear selection and navigate.
    let at = entity_link_pos(&h, "Check JitterPart", "JitterPart");
    let cam_before = h.app.cam;
    h.frame_with(vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
    ]);
    let jittered = at + egui::vec2(3.0, 1.0);
    h.frame_with(vec![egui::Event::PointerMoved(jittered)]);
    h.frame_with(vec![egui::Event::PointerButton {
        pos: jittered,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    h.frames(1);

    assert!(!h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection(), "entity link click clears stale text selection");
    assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Body { name: "JitterPart".into() }]);
    assert!(h.app.cam != cam_before || h.app.cam_anim.is_some(), "jittered click still frames camera");
}

// ---- Assistant reply quote selection ----

fn text_pos_matching(h: &crate::scenario::Harness, needle: &str) -> egui::Pos2 {
    let mut at = None;
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape
                && text.galley.text().contains(needle)
            {
                at = Some(text.pos + egui::vec2(12.0, 7.0));
            }
        });
    }
    at.unwrap_or_else(|| panic!("text containing {needle:?} is visible"))
}

fn any_drawn_contains(h: &crate::scenario::Harness, needle: &str) -> bool {
    let mut found = false;
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape
                && text.galley.text().contains(needle)
            {
                found = true;
            }
        });
    }
    found
}

fn drag_select(h: &mut crate::scenario::Harness, from: egui::Pos2, to: egui::Pos2) {
    h.frame_with(vec![egui::Event::PointerMoved(from)]);
    h.frame_with(vec![egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    }]);
    h.frame_with(vec![egui::Event::PointerMoved(to)]);
    h.frame_with(vec![egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    h.frames(1);
}

#[test]
fn quoting_selected_assistant_text_via_right_click_menu_inserts_pill_and_focuses_composer() {
    let mut h = transcript_clipboard_harness(crate::ui_kit::LayoutMode::Docked);
    let at = transcript_text_position(&h);
    transcript_click(&mut h, at);
    transcript_click(&mut h, at);
    h.frames(1);
    assert_eq!(crate::ui_kit::selected_label_text(&h.ctx).as_deref(), Some("Transcript"));

    click_at(&mut h, at, egui::PointerButton::Secondary);
    h.frames(1);
    let quote_item = solidcraft_ui_registry::handle_at("agent_chat:quote_selection_menu:0").expect("Quote item in right-click menu");
    assert!(solidcraft_ui_registry::handle_at("agent_chat:copy_selection_menu:0").is_some());
    assert!(solidcraft_ui_registry::handle_at("agent_chat:copy_menu:0").is_some());

    click_at(&mut h, quote_item, egui::PointerButton::Primary);
    h.frames(2);
    assert_eq!(h.app.agent_chat.quotes.len(), 1);
    assert_eq!(h.app.agent_chat.quotes[0].full_text, "Transcript");
    assert_eq!(h.app.agent_chat.input, "“1: Transcript” ");
    assert!(!h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection(), "selection cleared after quoting");
    assert!(h.ctx.memory(|m| m.has_focus(panel::input_id())), "composer focused after quoting");

    h.step(&json!({"text": "why?"})).expect("type after quote");
    h.frames(1);
    assert_eq!(h.app.agent_chat.input, "“1: Transcript” why?");
}

#[test]
fn floating_quote_button_appears_for_assistant_reply_only_and_quotes_selection() {
    let mut h = narrow_chat();
    resize_chat(&mut h, 500.0);
    h.app.agent_chat.items.push(Item::User {
        text: "User prompt sentinel".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "Assistant reply sentinel with extra details".into() });
    h.frames(4);

    // Selecting inside a User bubble does not trigger the floating Quote button or Quote menu item.
    let user_at = text_pos_matching(&h, "User prompt sentinel");
    transcript_click(&mut h, user_at);
    transcript_click(&mut h, user_at);
    h.frames(1);
    assert!(crate::ui_kit::selected_label_text(&h.ctx).is_some());
    assert!(solidcraft_ui_registry::handle_at("agent_chat:quote_selection").is_none(), "no floating Quote on user message");
    click_at(&mut h, user_at, egui::PointerButton::Secondary);
    h.frames(1);
    assert!(solidcraft_ui_registry::handle_at("agent_chat:quote_selection_menu:0").is_none(), "no Quote menu on user message");
    h.call("ui.key", json!({"key": "Escape"}));
    h.frames(1);

    // Drag-selecting inside the Assistant reply shows the floating Quote button clamped in the panel.
    let reply_start = text_pos_matching(&h, "Assistant reply sentinel");
    drag_select(&mut h, reply_start, reply_start + egui::vec2(140.0, 0.0));
    let selected = crate::ui_kit::selected_label_text(&h.ctx).expect("selected assistant text");
    assert!(!selected.trim().is_empty());
    let quote_rect = solidcraft_ui_registry::rect_of("agent_chat:quote_selection").expect("floating Quote button visible");
    let panel_rect = h.app.agent_chat.panel_rect.expect("panel rect");
    assert!(panel_rect.expand(1.0).contains_rect(quote_rect), "floating Quote button clamped inside panel: {quote_rect:?} vs {panel_rect:?}");

    let quote_btn = solidcraft_ui_registry::handle_at("agent_chat:quote_selection").expect("floating Quote handle");
    click_at(&mut h, quote_btn, egui::PointerButton::Primary);
    h.frames(2);
    assert_eq!(h.app.agent_chat.quotes.len(), 1);
    assert_eq!(h.app.agent_chat.quotes[0].full_text, selected.trim());
    assert!(h.app.agent_chat.input.starts_with(&format!("{}1: ", pills::QUOTE_OPEN)));
    assert!(!h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection());
    assert!(h.ctx.memory(|m| m.has_focus(panel::input_id())));
    assert!(solidcraft_ui_registry::handle_at("agent_chat:quote_selection").is_none(), "floating button hides after click");
}

#[test]
fn backspace_and_delete_take_a_quote_pill_whole_and_hover_shows_full_text() {
    let mut h = crate::scenario::Harness::new();
    h.ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    h.call("ui.agent_chat", json!({"open": true}));
    resize_chat(&mut h, 500.0);
    let long = "First line of the assistant reply\nSecond line with extra detail beyond thirty chars";
    quote_selection(&mut h.app, &h.ctx, long);
    h.frames(3);

    assert_eq!(h.app.agent_chat.quotes.len(), 1);
    assert!(h.app.agent_chat.quotes[0].label.ends_with('…'));
    assert_eq!(h.app.agent_chat.quotes[0].full_text, long);
    let at = solidcraft_ui_registry::handle_at("agent_chat:input:quote:1").expect("quote pill drawn in composer");
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    h.frames(4);
    assert!(any_drawn_contains(&h, "beyond thirty chars"), "composer hover tooltip shows full quoted text");

    // Backspace right after the quote pill deletes the entire marker in one keypress.
    let marker_end = pills::quote_spans(&h.app.agent_chat.input)[0].end;
    place_caret_for_test(&mut h, marker_end);
    h.step(&json!({"key": "Backspace"})).expect("backspace");
    h.frames(2);
    assert!(pills::quote_spans(&h.app.agent_chat.input).is_empty(), "whole quote pill deleted: {:?}", h.app.agent_chat.input);

    // Delete right before a fresh quote pill deletes it in one keypress too.
    h.app.agent_chat.input.clear();
    h.app.agent_chat.quotes.clear();
    quote_selection(&mut h.app, &h.ctx, long);
    h.frames(3);
    let marker_start = pills::quote_spans(&h.app.agent_chat.input)[0].start;
    place_caret_for_test(&mut h, marker_start);
    h.step(&json!({"key": "Delete"})).expect("delete");
    h.frames(2);
    assert!(pills::quote_spans(&h.app.agent_chat.input).is_empty(), "whole quote pill deleted: {:?}", h.app.agent_chat.input);
}

#[test]
fn sending_and_queueing_quotes_expand_blockquotes_and_preserve_selection_pills() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.agents.push(agents::AgentConfig { id: "test-agent".into(), name: "Test agent".into(), ..Default::default() });
    let script = Script::default();
    h.app.agent_chat.backend = Some(Box::new(script.clone()));
    h.app.agent_chat.state = Some(State::Ready);
    h.call("ui.agent_chat", json!({"open": true}));
    resize_chat(&mut h, 500.0);

    let sels = box_selection(&mut h.app);
    let first_quote = "First quoted paragraph\nwith two lines";
    let second_quote = "Second quoted passage with extra detail";
    quote_selection(&mut h.app, &h.ctx, first_quote);
    quote_selection(&mut h.app, &h.ctx, second_quote);
    let end = h.app.agent_chat.input.chars().count();
    pick_pill(&mut h.app, end, &sels[3..]);
    h.app.agent_chat.input.push_str("compare them");
    h.frames(4);

    h.step(&json!({"key": "Enter"})).expect("send via Enter");
    h.frames(4);
    assert!(h.app.agent_chat.input.is_empty() && h.app.agent_chat.quotes.is_empty() && h.app.agent_chat.pills.is_empty());

    let prompt = script.calls().pop().expect("backend received prompt");
    assert!(prompt.contains("> First quoted paragraph\n> with two lines"), "{prompt}");
    assert!(prompt.contains("> Second quoted passage with extra detail"), "{prompt}");
    assert!(prompt.contains("compare them"), "{prompt}");
    assert!(prompt.contains("«1: Body1»") && prompt.contains("[Selected in SolidCraft"), "{prompt}");

    let Some(Item::User { text, quotes, context, .. }) = h.app.agent_chat.items.last() else {
        panic!("expected sent Item::User");
    };
    assert_eq!(quotes.len(), 2);
    assert_eq!(context.groups.len(), 1);
    assert_eq!(pills::quote_spans(text).len(), 2, "sent item keeps compact quote pills: {text}");
    assert_eq!(pills::spans(text).len(), 1, "sent item keeps selection pill: {text}");

    // Hovering a quote pill inside the sent User bubble displays the full quoted text tooltip.
    h.ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    let sent_quote = solidcraft_ui_registry::handle_at("agent_chat:sent:0:quote:1").expect("quote pill drawn in sent bubble");
    h.frame_with(vec![egui::Event::PointerMoved(sent_quote)]);
    h.frames(4);
    assert!(any_drawn_contains(&h, "with two lines"), "sent bubble hover tooltip shows full quoted text");

    // Queueing two messages with quotes and selection pills shifts both independently.
    h.app.agent_chat.state = Some(State::Busy);
    for (q, pick) in [("Queued alpha quote", &sels[3..]), ("Queued beta quote", &sels[2..3])] {
        quote_selection(&mut h.app, &h.ctx, q);
        let at = h.app.agent_chat.input.chars().count();
        pick_pill(&mut h.app, at, pick);
        let msg = std::mem::take(&mut h.app.agent_chat.input);
        send(&mut h.app, &h.ctx, msg);
    }
    assert_eq!(h.app.agent_chat.pending.len(), 2);
    h.app.agent_chat.state = Some(State::Ready);
    send_queue(&mut h.app, &h.ctx, false);
    let queued_prompt = script.calls().pop().expect("queued prompt sent");
    assert!(queued_prompt.contains("> Queued alpha quote"), "{queued_prompt}");
    assert!(queued_prompt.contains("> Queued beta quote"), "{queued_prompt}");
    assert!(queued_prompt.contains("«1: Body1»") && queued_prompt.contains("«2: "), "{queued_prompt}");
}

#[cfg(not(target_arch = "wasm32"))]
fn pump_open_file(app: &mut SolveApp, ctx: &egui::Context, path: &std::path::Path) {
    let path_str = path.to_string_lossy().into_owned();
    app.open_chosen_file(&path_str);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.file_load.idle() {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for file open: {path_str}");
        crate::file_load::tick(app, ctx);
        std::thread::yield_now();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn save_box_design(path: &std::path::Path, x: f64) {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &boxed(x)["params"]).unwrap();
    s.execute("file.save_as", &json!({"path": path})).unwrap();
}

/// Opening a document while a blank tab has a busy or starting Assistant turn must open in a new
/// tab rather than replacing the blank tab and cancelling or wiping the active turn (both per-tab
/// and shared-session modes).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn user_open_document_on_blank_tab_keeps_busy_or_starting_assistant_alive() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-open-blank-keep-chat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let doc_path = dir.join("opened_part.solidcraft");
    save_box_design(&doc_path, 90.0);

    for shared in [false, true] {
        // Case 1: Active busy turn on a blank tab.
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        app.preferences.ai_permissions = agents::Mode::All;
        app.preferences.agent_shared_session = shared;
        assert!(crate::documents::active_is_blank(&app));

        send(&mut app, &ctx, "build on blank".into());
        assert_eq!(app.agent_chat.state(), State::Busy);
        let turn_active = app.agent_chat.active_turn().expect("turn is active");

        pump_open_file(&mut app, &ctx, &doc_path);
        assert_eq!((app.docs.count(), app.docs.active), (2, 1), "must open in a new tab (shared={shared})");
        assert_eq!(app.session.doc.features.len(), 1, "new tab shows the opened design");
        assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed), "assistant turn must stay alive (shared={shared})");
        assert!(!script.calls().iter().any(|c| c == "cancel"), "opening doc must not cancel assistant (shared={shared})");

        script.report(Event::Text { thought: false, text: "built box".into() });
        let built = ask(&tx, "engine.execute", boxed(30.0));
        frame(&mut app);
        assert_eq!(built.try_recv().unwrap()["ok"], true);
        assert_eq!(app.session.doc.features.len(), 1, "opened Tab 1 must stay untouched by Tab 0 tool");
        assert_eq!(app.docs.slot(0).expect("Tab 0 parked").session.doc.features.len(), 1, "Tab 0 received the box (shared={shared})");

        ended(&script, "");
        frame(&mut app);
        assert!(!script.calls().iter().any(|c| c == "cancel"));
        assert!(!turn_active.load(std::sync::atomic::Ordering::Relaxed));
        if shared {
            assert!(app.agent_chat.turn.is_none());
            assert_eq!(app.docs.slot(0).unwrap().session.undo.len(), 1);
        } else {
            crate::documents::switch(&mut app, 0);
            assert_eq!(app.agent_chat.state(), State::Ready);
            assert_eq!(app.session.doc.features.len(), 1);
            assert_eq!(app.session.undo.len(), 1);
            assert!(app.agent_chat.items.iter().any(|i| matches!(i, Item::Agent { text, .. } if text == "built box")));
        }

        // Case 2: Queued prompt while Starting on a blank tab.
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        app.preferences.ai_permissions = agents::Mode::All;
        app.preferences.agent_shared_session = shared;
        app.agent_chat.state = Some(State::Starting);
        assert!(crate::documents::active_is_blank(&app));

        send(&mut app, &ctx, "queued on starting blank tab".into());
        assert!(app.agent_chat.queued.is_some());

        pump_open_file(&mut app, &ctx, &doc_path);
        assert_eq!((app.docs.count(), app.docs.active), (2, 1), "must open in a new tab while Starting (shared={shared})");
        assert!(!script.calls().iter().any(|c| c == "cancel"));

        if shared {
            assert_eq!(app.agent_chat.pending.len(), 1, "shared starting prompt stays preserved");
            assert!(app.agent_chat.stopped);
        } else {
            script.report(Event::Ready { agent: "fake".into(), images: false });
            poll(&mut app, &ctx);
            assert!(script.calls().iter().any(|c| c.starts_with("prompt:")), "Tab 0 must start once Ready");
            let built = ask(&tx, "engine.execute", boxed(40.0));
            frame(&mut app);
            assert_eq!(built.try_recv().unwrap()["ok"], true);
            ended(&script, "");
            frame(&mut app);
            crate::documents::switch(&mut app, 0);
            assert_eq!(app.agent_chat.state(), State::Ready);
            assert_eq!(app.session.doc.features.len(), 1);
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Opening a document while a non-blank tab has a busy or starting Assistant turn opens a new
/// tab and lets the originating tab's Assistant finish cleanly without cutting it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn user_open_document_on_non_blank_tab_keeps_busy_or_starting_assistant_alive() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-open-nonblank-keep-chat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let doc_path = dir.join("other_part.solidcraft");
    save_box_design(&doc_path, 90.0);

    for shared in [false, true] {
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        app.preferences.ai_permissions = agents::Mode::All;
        app.preferences.agent_shared_session = shared;
        app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
        assert!(!crate::documents::active_is_blank(&app));

        send(&mut app, &ctx, "modify existing part".into());
        let turn_active = app.agent_chat.active_turn().expect("turn is active");

        pump_open_file(&mut app, &ctx, &doc_path);
        assert_eq!((app.docs.count(), app.docs.active), (2, 1));
        assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed));
        assert!(!script.calls().iter().any(|c| c == "cancel"));

        let added = ask(&tx, "engine.execute", boxed(30.0));
        frame(&mut app);
        assert_eq!(added.try_recv().unwrap()["ok"], true);
        assert_eq!(app.session.doc.features.len(), 1);
        assert_eq!(app.docs.slot(0).unwrap().session.doc.features.len(), 2);

        ended(&script, "");
        frame(&mut app);
        assert!(!script.calls().iter().any(|c| c == "cancel"));
        assert!(!turn_active.load(std::sync::atomic::Ordering::Relaxed));
    }

    // Also verify queued Starting turn on non-blank Tab 0 completes in per-tab background.
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = false;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    app.agent_chat.state = Some(State::Starting);
    send(&mut app, &ctx, "queued on non-blank".into());

    pump_open_file(&mut app, &ctx, &doc_path);
    assert_eq!((app.docs.count(), app.docs.active), (2, 1));
    script.report(Event::Ready { agent: "fake".into(), images: false });
    poll(&mut app, &ctx);
    assert!(script.calls().iter().any(|c| c.starts_with("prompt:")));
    let added = ask(&tx, "engine.execute", boxed(50.0));
    frame(&mut app);
    assert_eq!(added.try_recv().unwrap()["ok"], true);
    ended(&script, "");
    frame(&mut app);
    crate::documents::switch(&mut app, 0);
    assert_eq!(app.session.doc.features.len(), 2);
    assert_eq!(app.agent_chat.state(), State::Ready);

    let _ = std::fs::remove_dir_all(&dir);
}

/// In shared-session mode, opening a document while viewing a separate blank Tab 1 must preserve
/// the busy shared turn running on Tab 0 (`reset_chat` must not cancel it).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn shared_session_open_document_on_blank_other_tab_preserves_busy_turn() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-shared-open-blank-tab2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let doc_path = dir.join("tab1_part.solidcraft");
    save_box_design(&doc_path, 90.0);

    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = true;
    app.session.doc_mut().name = "Origin".into();
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();

    crate::documents::open_tab_behind(&mut app, solidcraft_engine_app::session()).unwrap();
    assert_eq!((app.docs.count(), app.docs.active), (2, 0));

    send(&mut app, &ctx, "keep working on origin".into());
    let turn_active = app.agent_chat.active_turn().expect("turn is active");

    // User switches to blank Tab 1 and opens a document into it.
    crate::documents::switch(&mut app, 1);
    assert!(crate::documents::active_is_blank(&app));
    assert_eq!(busy_other_tab(&app), Some((0, "Origin".to_string())));

    pump_open_file(&mut app, &ctx, &doc_path);
    assert_eq!(app.session.doc.features.len(), 1, "opened file replaced blank Tab 1");
    assert!(app.agent_chat.has_active_turn(), "reset_chat must not drop busy shared turn");
    assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed));
    assert!(!script.calls().iter().any(|c| c == "cancel"));
    assert_eq!(busy_other_tab(&app), Some((0, "Origin".to_string())));

    let added = ask(&tx, "engine.execute", boxed(30.0));
    frame(&mut app);
    assert_eq!(added.try_recv().unwrap()["ok"], true);
    assert_eq!(app.session.doc.features.len(), 1, "Tab 1 stays untouched");
    assert_eq!(app.docs.slot(0).unwrap().session.doc.features.len(), 2, "Tab 0 received the edit");

    ended(&script, "");
    frame(&mut app);
    assert!(app.agent_chat.turn.is_none());
    assert!(busy_other_tab(&app).is_none());
    crate::documents::switch(&mut app, 0);
    assert_eq!(app.session.doc.features.len(), 2);
    assert_eq!(app.session.undo.len(), 2);

    let _ = std::fs::remove_dir_all(&dir);
}

/// External MCP `doc.open` (`new_tab: true`) and `document.activate` while the built-in Assistant
/// has an active turn must complete cleanly without cancelling or dropping that Assistant turn.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn external_mcp_doc_open_and_document_activate_keep_busy_assistant_turn_alive() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-mcp-open-activate-keep-chat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let doc_path = dir.join("mcp_part.solidcraft");
    save_box_design(&doc_path, 90.0);

    for shared in [false, true] {
        let (mut app, script, ctx) = app_with_script();
        let (agent_tx, agent_rx) = channel();
        let (mcp_tx, mcp_rx) = channel();
        app.agent_chat.tools_rx = Some(agent_rx);
        app.control_rx = Some(mcp_rx);
        app.preferences.ai_permissions = agents::Mode::All;
        app.preferences.agent_shared_session = shared;

        let origin_id = app.session.document_id.clone();
        send(&mut app, &ctx, "keep working during external mcp".into());
        assert_eq!(app.agent_chat.state(), State::Busy);
        let turn_active = app.agent_chat.active_turn().expect("turn is active");

        let path_str = doc_path.to_string_lossy().into_owned();
        let open_reply = ask(&mcp_tx, "engine.execute", json!({"command": "doc.open", "params": {"path": path_str, "new_tab": true}}));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let opened = loop {
            crate::file_load::tick(&mut app, &ctx);
            app.poll_control_jobs(&ctx);
            app.drain_control(&ctx);
            poll(&mut app, &ctx);
            if let Ok(v) = open_reply.try_recv() {
                break v;
            }
            assert!(std::time::Instant::now() < deadline, "MCP doc.open timed out (shared={shared})");
            std::thread::yield_now();
        };
        assert_eq!(opened["ok"], true, "{opened}");
        assert_eq!((app.docs.count(), app.docs.active), (2, 1), "opened in new tab (shared={shared})");
        assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed), "Assistant turn must remain alive (shared={shared})");
        assert!(!script.calls().iter().any(|c| c == "cancel"));

        // Assistant tool mutation lands on Tab 0 cleanly even while Tab 1 is foreground.
        let added = ask(&agent_tx, "engine.execute", boxed(30.0));
        frame(&mut app);
        assert_eq!(added.try_recv().unwrap()["ok"], true);
        assert_eq!(app.docs.slot(0).unwrap().session.doc.features.len(), 1);
        assert_eq!(app.session.doc.features.len(), 1);

        // External MCP activates Tab 0 again; turn still must not be cancelled.
        let activate_reply = ask(&mcp_tx, "engine.execute", json!({"command": "document.activate", "params": {"document_id": origin_id}}));
        frame(&mut app);
        assert_eq!(activate_reply.try_recv().unwrap()["ok"], true);
        assert_eq!(app.docs.active, 0);
        assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed));
        assert!(!script.calls().iter().any(|c| c == "cancel"));

        ended(&script, "");
        frame(&mut app);
        assert!(!turn_active.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(app.session.doc.features.len(), 1);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_arch = "wasm32"))]
fn populate_transcript(h: &mut crate::scenario::Harness, total_items: usize) {
    for n in 0..total_items {
        let item = match n % 3 {
            0 => Item::User {
                text: format!("Prompt #{n}: check flange bolt circle spacing"),
                image: false,
                pictures: Vec::new(),
                context: Context::default(),
                files: Vec::new(),
                quotes: Vec::new(),
            },
            1 => Item::Tool {
                id: format!("tool_{n}"),
                title: "solid.hole".into(),
                kind: "other".into(),
                status: Some(ToolStatus::Completed),
                input: Some(json!({"diameter": 6.6, "depth": 12.0})),
                output: Some(format!("Hole pattern item {n} complete")),
            },
            _ => Item::Agent { thought: false, text: format!("Completed step #{n} with **bold** status and summary line for viewport test.") },
        };
        h.app.agent_chat.items.push(item);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn transcript_virtualization_bounds_layout_and_remeasures_new_offscreen_item() {
    let mut h_small = narrow_chat();
    resize_chat(&mut h_small, 420.0);
    h_small.ctx.all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    populate_transcript(&mut h_small, 200);
    h_small.frame();
    assert_eq!(h_small.app.agent_chat.transcript_cache.measured(), 200, "cold frame must measure all 200 blocks for real");
    h_small.frames(4);
    let warm_200 = h_small.app.agent_chat.transcript_cache.last_laid_out_blocks;
    assert!(warm_200 > 0 && warm_200 <= 35, "warm 200-item chat should lay out only visible blocks: {warm_200}");

    let mut h_large = narrow_chat();
    resize_chat(&mut h_large, 420.0);
    h_large.ctx.all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    populate_transcript(&mut h_large, 1700);
    h_large.frame();
    assert_eq!(h_large.app.agent_chat.transcript_cache.measured(), 1700, "cold frame must measure all 1700 blocks for real");
    h_large.frames(4);
    let warm_1700 = h_large.app.agent_chat.transcript_cache.last_laid_out_blocks;
    assert!(warm_1700 > 0 && warm_1700 <= 35, "warm 1700-item chat must stay bounded in O(viewport): {warm_1700}");
    assert!(
        (warm_1700 as isize - warm_200 as isize).abs() <= 6,
        "visible block count must not scale with items.len() (200->{warm_200}, 1700->{warm_1700})"
    );

    // Scroll to the top so item 1700 is completely off-screen, then append one new item at the bottom.
    h_large.app.agent_chat.transcript_cache.scroll_to_slot = Some(0);
    h_large.frames(6);
    let warm_top = h_large.app.agent_chat.transcript_cache.last_laid_out_blocks;
    assert!(warm_top <= 35, "top viewport remains bounded: {warm_top}");

    h_large.app.agent_chat.items.push(Item::Agent { thought: false, text: "New appended off-screen message".into() });
    h_large.frame();
    assert_eq!(h_large.app.agent_chat.transcript_cache.measured(), 1701, "new off-screen block is measured for real");
    assert_eq!(h_large.app.agent_chat.transcript_cache.last_laid_out_blocks, warm_top + 1, "first measure pass includes the new off-screen block");
    h_large.frames(3);
    let settled = h_large.app.agent_chat.transcript_cache.last_laid_out_blocks;
    assert_eq!(settled, warm_top, "settled new off-screen block is culled cleanly");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn tool_details_selection_and_open_state_survive_offscreen_scroll() {
    use solidcraft_ui_registry::{handle_at, rect_of};

    let mut h = narrow_chat();
    resize_chat(&mut h, 420.0);
    h.ctx.all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    h.app.agent_chat.items.push(Item::User {
        text: "Start check".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    h.app.agent_chat.items.push(Item::Tool {
        id: "t_detail_1".into(),
        title: "inspect.measure".into(),
        kind: "other".into(),
        status: Some(ToolStatus::Completed),
        input: None,
        output: Some("Selectable tool output alpha_bravo_charlie".into()),
    });
    for n in 2..120 {
        h.app.agent_chat.items.push(Item::Agent { thought: false, text: format!("Spacer reply line {n}") });
    }
    h.frames(5);

    // Scroll to slot 1 so the tool card is in view and open its Details.
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(1);
    h.frames(6);
    h.step(&json!({"click": {"handle": "agent_chat:tool:1"}})).unwrap();
    h.frames(12);
    assert!(handle_at("agent_chat:tool:1:copy:result").is_some(), "tool details opened");

    let detail_rect = h
        .shapes
        .iter()
        .find_map(|clipped| {
            if let egui::Shape::Text(t) = &clipped.shape
                && t.galley.text().contains("alpha_bravo_charlie")
            {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
            } else {
                None
            }
        })
        .expect("detail text rect");
    let start = egui::pos2(detail_rect.left() + 4.0, detail_rect.center().y);
    let end = egui::pos2(detail_rect.right() - 1.0, detail_rect.center().y);
    let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(start), press(start, true)]);
    h.frame_with(vec![egui::Event::PointerMoved(end)]);
    h.frame_with(vec![press(end, false)]);
    h.frames(2);
    assert!(h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection(), "selection must start inside open tool detail");

    // Scroll far away to the bottom so item 1 leaves the viewport.
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(119);
    h.frames(6);
    let conv = rect_of("agent_chat:conversation").expect("conversation rect");
    if let Some(copy_pos) = handle_at("agent_chat:tool:1:copy:result") {
        assert!(!conv.contains(copy_pos), "tool 1 must be off-screen at the bottom: {copy_pos:?} in {conv:?}");
    }
    assert!(
        h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection(),
        "selection inside tool detail survives off-screen scroll"
    );

    // Scroll back up: same card stays open and Copy still copies the selected detail text.
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(1);
    h.frames(6);
    assert!(handle_at("agent_chat:tool:1:copy:result").is_some(), "tool card remains open on return");
    h.frame_with(vec![egui::Event::Copy]);
    let copied = h
        .output
        .commands
        .iter()
        .find_map(|c| if let egui::OutputCommand::CopyText(text) = c { Some(text.clone()) } else { None })
        .expect("Copy retrieves preserved selection");
    assert!(copied.contains("alpha_bravo_charlie"), "copied selection mismatch: {copied:?}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn streaming_message_at_bottom_remeasures_and_stays_stuck_to_bottom() {
    let mut h = narrow_chat();
    resize_chat(&mut h, 420.0);
    populate_transcript(&mut h, 80);
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "Streaming line 0".into() });
    h.frames(5);

    let find_last_text_rect = |h: &crate::scenario::Harness, needle: &str| {
        h.shapes.iter().find_map(|clipped| {
            if let egui::Shape::Text(t) = &clipped.shape
                && t.galley.text().contains(needle)
            {
                Some(clipped.clip_rect.intersect(egui::Rect::from_min_size(t.pos, t.galley.size())))
            } else {
                None
            }
        })
    };

    for step in 1..=6 {
        if let Some(Item::Agent { text, .. }) = h.app.agent_chat.items.last_mut() {
            text.push_str(&format!("\nStreaming line {step} continues cleanly at the end of the reply."));
        }
        h.frames(3);
        let tail = find_last_text_rect(&h, &format!("Streaming line {step}")).expect("grown bottom line must remain visible");
        assert!(tail.is_positive(), "stick_to_bottom keeps new streamed line visible at step {step}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn eviction_while_scrolled_up_preserves_open_tool_state_and_cached_heights() {
    let mut h = narrow_chat();
    resize_chat(&mut h, 420.0);
    h.ctx.all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    for n in 0..320 {
        if n == 300 {
            h.app.agent_chat.items.push(Item::Tool {
                id: "target_300".into(),
                title: "solid.extrude".into(),
                kind: "other".into(),
                status: Some(ToolStatus::Completed),
                input: None,
                output: Some("eviction-stable-detail-payload".into()),
            });
        } else {
            h.app.agent_chat.items.push(Item::Agent { thought: false, text: format!("Row {n}") });
        }
    }
    h.frames(5);
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(300);
    h.frames(6);
    h.step(&json!({"click": {"handle": "agent_chat:tool:300"}})).unwrap();
    h.frames(12);
    assert!(solidcraft_ui_registry::handle_at("agent_chat:tool:300:copy:result").is_some(), "slot 300 starts open");

    // Push past MAX_ITEMS (2000) so front eviction removes 200 items while slot 300 moves to index 100.
    for n in 320..2020 {
        h.app.agent_chat.push(Item::Agent { thought: false, text: format!("Post row {n}") });
    }
    let evicted = h.app.agent_chat.evicted_items;
    assert_eq!(evicted, 200, "expected single front eviction batch of 200 items");
    let new_idx = (300 - evicted) as usize;
    assert!(matches!(&h.app.agent_chat.items[new_idx], Item::Tool { id, .. } if id == "target_300"));

    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(300);
    h.frames(6);
    assert!(
        solidcraft_ui_registry::handle_at(&format!("agent_chat:tool:{new_idx}:copy:result")).is_some(),
        "open CollapsingState stays bound to lifetime slot 300 after eviction"
    );
    h.frames(4);
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 40, "post-eviction layout stays O(viewport)");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn toggling_tool_group_and_card_remeasures_cleanly_without_overlap() {
    let mut h = narrow_chat();
    resize_chat(&mut h, 420.0);
    for n in 0..3 {
        h.app.agent_chat.items.push(Item::Tool {
            id: format!("grp_{n}"),
            title: "sketch.line".into(),
            kind: "other".into(),
            status: Some(ToolStatus::Completed),
            input: None,
            output: Some(format!("Group tool {n} output")),
        });
    }
    h.app.agent_chat.items.push(Item::Agent { thought: false, text: "Anchor reply after tool group".into() });
    h.frames(5);

    let anchor_top = |h: &crate::scenario::Harness| {
        h.shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(t) if t.galley.text().contains("Anchor reply after tool group") => Some(t.pos.y),
                _ => None,
            })
            .expect("anchor reply drawn")
    };
    let collapsed_y = anchor_top(&h);
    h.step(&json!({"click": {"handle": "agent_chat:tools:0"}})).unwrap();
    h.frames(5);
    let expanded_y = anchor_top(&h);
    assert!(expanded_y > collapsed_y + 20.0, "expanding tool group pushes following item down ({collapsed_y} -> {expanded_y})");

    h.step(&json!({"click": {"handle": "agent_chat:tools:0"}})).unwrap();
    h.frames(5);
    let recollapsed_y = anchor_top(&h);
    assert!((recollapsed_y - collapsed_y).abs() < 2.0, "collapsing restores prior height ({collapsed_y} vs {recollapsed_y})");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn scale_and_width_changes_invalidate_cached_heights_once() {
    let mut h = narrow_chat();
    // Twice the scale halves the window in points: at 800 x 500 the chat gives way to the view.
    h.call("ui.resize", json!({"width": 3200, "height": 2000}));
    resize_chat(&mut h, 420.0);
    for n in 0..80 {
        h.app
            .agent_chat
            .items
            .push(Item::Agent { thought: false, text: format!("Wrapping test paragraph {n}: one two three four five six seven eight nine ten.") });
    }
    h.frames(5);
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35);

    h.ctx.set_pixels_per_point(2.0);
    let peak = (0..3)
        .map(|_| {
            h.frame();
            h.app.agent_chat.transcript_cache.last_laid_out_blocks
        })
        .max();
    assert_eq!(peak, Some(80), "scale change must remeasure every block");
    h.frames(3);
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35, "warm frame after scale change returns to O(viewport)");

    resize_chat(&mut h, 280.0);
    let peak = (0..3)
        .map(|_| {
            h.frame();
            h.app.agent_chat.transcript_cache.last_laid_out_blocks
        })
        .max();
    assert_eq!(peak, Some(80), "width change must remeasure every block");
    h.frames(3);
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35, "warm frame after width change returns to O(viewport)");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn offscreen_keyboard_focus_and_scroll_to_slot_stay_laid_out_and_reachable() {
    let mut h = narrow_chat();
    resize_chat(&mut h, 420.0);
    h.ctx.all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    populate_transcript(&mut h, 120);
    h.frames(5);

    // Scroll to the top, then walk focus with Tab past the bottom edge of the viewport.
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(0);
    h.frames(6);
    // One Tab, then two frames: the cache reads which widget has the focus as a frame starts.
    let tab = |h: &mut crate::scenario::Harness, modifiers| {
        h.frame_with(vec![egui::Event::Key { key: egui::Key::Tab, physical_key: Some(egui::Key::Tab), pressed: true, repeat: false, modifiers }]);
        h.frames(2);
    };
    // Start on the copy button of the last block in view.
    let conv = solidcraft_ui_registry::rect_of("agent_chat:conversation").expect("conversation rect");
    let at = (0..120)
        .rev()
        .find_map(|n| solidcraft_ui_registry::handle_at(&format!("agent_chat:copy:{n}")).filter(|at| conv.contains(*at)))
        .expect("a copy button in view");
    let button = h
        .ctx
        .viewport(|v| {
            let widgets = v.prev_pass.widgets.layers().flat_map(|(_, widgets)| widgets.iter());
            let under = widgets.filter(|w| w.enabled && w.sense.is_focusable() && w.interact_rect.contains(at));
            under.min_by(|a, b| a.interact_rect.area().total_cmp(&b.interact_rect.area())).map(|w| w.id)
        })
        .expect("the copy button takes the keyboard");
    h.ctx.memory_mut(|m| m.request_focus(button));
    h.frames(2);
    let (_, edge) = h.app.agent_chat.transcript_cache.focused_slot.expect("the cache knows the block that has the keyboard");
    // Tab goes on past the edge of the view, through prompts, tool cards and replies.
    let (mut next_fid, mut next_slot) = (egui::Id::NULL, edge);
    for _ in 0..8 {
        tab(&mut h, egui::Modifiers::NONE);
        let (fid, slot) = h.app.agent_chat.transcript_cache.focused_slot.expect("Tab stays in the transcript past the edge of the view");
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(fid));
        assert!(slot >= next_slot, "Tab goes down: {slot} after {next_slot}");
        (next_fid, next_slot) = (fid, slot);
    }
    assert!(next_slot >= edge + 4, "eight Tabs cross several blocks: {edge} to {next_slot}");

    // Scroll to the bottom while focus stays held: that early block stays laid out off-screen so focus never drops.
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(119);
    h.frames(6);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(next_fid), "off-screen focused widget retains focus");
    assert_eq!(h.app.agent_chat.transcript_cache.focused_slot, Some((next_fid, next_slot)));

    // Clear focus and verify explicit scroll_to_slot brings item 3 back into viewport.
    h.ctx.memory_mut(|m| m.surrender_focus(next_fid));
    h.frames(2);
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(3);
    h.frames(6);
    assert_eq!(h.app.agent_chat.transcript_cache.scroll_to_slot, None, "scroll_to_slot clears once reached");
    let conv = solidcraft_ui_registry::rect_of("agent_chat:conversation").expect("conversation rect");
    let copy_pos = solidcraft_ui_registry::handle_at("agent_chat:copy:3").expect("copy button for item 3");
    assert!(conv.contains(copy_pos), "scroll_to_slot brings item 3 into viewport: {copy_pos:?} vs {conv:?}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn virtualization_matches_full_layout_geometry_on_every_block_type() {
    let mut h = narrow_chat();
    resize_chat(&mut h, 420.0);
    h.ctx.all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    let reply = |text: &str| Item::Agent { thought: false, text: text.into() };
    let tool = |id: String, status| Item::Tool {
        id,
        title: "solid.box".into(),
        kind: "other".into(),
        status: Some(status),
        input: Some(json!({"length": 10})),
        output: Some("Built".into()),
    };
    let mut items = vec![
        Item::User {
            text: "Inspect the bracket assembly".into(),
            image: false,
            pictures: Vec::new(),
            context: Context::default(),
            files: vec!["bracket.sc".into()],
            quotes: Vec::new(),
        },
        Item::Agent { thought: true, text: "Checking dimensions and tolerances.".into() },
        reply(
            "Summary:\n\n| Feature | Links |\n|---|---|\n| Hole | [a](https://example.com/a) [b](https://example.org/b) |\n\n```rust\nlet hole = 6.6;\n```\n\n- Check edge\n- Verify clearance",
        ),
        // Slots 3 to 5: a run left open; slots 7 to 9: a folded run with a failed call.
        tool("a".into(), ToolStatus::Completed),
        tool("b".into(), ToolStatus::Completed),
        tool("c".into(), ToolStatus::Completed),
        Item::Plan(vec![("Step one".into(), "completed".into()), ("Step two".into(), "in_progress".into())]),
        tool("d".into(), ToolStatus::Completed),
        tool("e".into(), ToolStatus::Failed),
        tool("f".into(), ToolStatus::Completed),
        Item::Notice { text: "Transient info banner".into(), error: false },
    ];
    items.extend((0..50).map(|n| reply(&format!("Spacer reply {n}"))));
    let last = items.len() as u64 - 1;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("agent_chat_tools", 3u64)), true));
    h.app.agent_chat.items = items;
    h.frames(5);
    for target in [0, last / 2, last] {
        h.app.agent_chat.transcript_cache.scroll_to_slot = Some(target);
        h.frames(6);
        assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35, "bounded at slot {target}");
        let culled = h.app.agent_chat.transcript_cache.heights();
        let shown = solidcraft_ui_registry::rects("agent_chat:msg:");
        assert!(!shown.is_empty(), "messages are drawn at slot {target}");

        h.app.agent_chat.transcript_cache.full_layout = true;
        h.frames(3);
        let full = h.app.agent_chat.transcript_cache.heights();
        assert_eq!(culled.len(), full.len());
        for (slot, height) in &full {
            assert!((culled[slot] - height).abs() < 0.5, "block {slot}: kept {} for a real {height}", culled[slot]);
        }
        for (name, rect) in shown {
            let real = solidcraft_ui_registry::rect_of(&name).expect("the same message without culling");
            assert!((real.top() - rect.top()).abs() < 1.0, "{name} at {rect:?}, without culling {real:?}");
        }
        h.app.agent_chat.transcript_cache.full_layout = false;
        h.frames(3);
    }
}
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn click_then_long_scroll_keeps_layout_bounded_and_tabs_keep_own_cache() {
    let mut h = narrow_chat();
    resize_chat(&mut h, 420.0);
    populate_transcript(&mut h, 200);
    h.frames(5);

    // Click once in a visible text block (sets cursor/selection state), then wheel-scroll long distances.
    let conv = solidcraft_ui_registry::rect_of("agent_chat:conversation").expect("conversation rect");
    let text_pos = h
        .shapes
        .iter()
        .find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text().contains("Completed step #") => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()).center()).filter(|at| conv.contains(*at))
            }
            _ => None,
        })
        .expect("visible text to click");
    let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(text_pos), press(text_pos, true)]);
    h.frame_with(vec![press(text_pos, false)]);
    h.frames(2);
    assert!(h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection(), "the click lands on a reply");
    for _ in 0..40 {
        h.frame_with(vec![
            egui::Event::PointerMoved(conv.center()),
            egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 90.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    assert!(
        h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 45,
        "simple click + long scroll must not accumulate hovered blocks: {}",
        h.app.agent_chat.transcript_cache.last_laid_out_blocks
    );

    // Tab switch preserves each document's own transcript_cache independently.
    let sess_b = solidcraft_engine::Session::default();
    crate::documents::open_tab(&mut h.app, sess_b).unwrap();
    assert_eq!(h.app.agent_chat.transcript_cache.measured(), 0, "Tab B starts with its own empty cache");
    for n in 0..4 {
        h.app.agent_chat.items.push(Item::Agent { thought: false, text: format!("Tab B message {n}") });
    }
    h.frames(4);
    assert_eq!(h.app.agent_chat.transcript_cache.measured(), 4, "Tab B builds its own cache");
    crate::documents::switch(&mut h.app, 0);
    assert_eq!(h.app.agent_chat.transcript_cache.measured(), 200, "Tab A brings its own cache back");
    h.frames(4);
    assert_eq!(h.app.agent_chat.transcript_cache.measured(), 200, "Tab A restores its own 200-item cache cleanly");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn scrollbar_drag_across_1700_items_keeps_layout_bounded() {
    let mut h = narrow_chat();
    resize_chat(&mut h, 420.0);
    h.ctx.all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    populate_transcript(&mut h, 1700);
    h.frames(5);
    assert!(
        h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35,
        "warm 1700-item chat starts bounded: {}",
        h.app.agent_chat.transcript_cache.last_laid_out_blocks
    );

    let scroll_id = h.app.agent_chat.transcript_cache.scroll_id.expect("conversation scroll area id");
    let scroll_offset_y = |ctx: &egui::Context| egui::scroll_area::State::load(ctx, scroll_id).expect("scroll state").clamped_offset().y;
    let start_offset = scroll_offset_y(&h.ctx);
    assert!(start_offset > 10_000.0, "1700-item chat starts scrolled near bottom: {start_offset}");

    let bar_rect =
        h.ctx.viewport(|v| v.prev_pass.widgets.get(scroll_id.with(1usize)).map(|w| w.interact_rect)).expect("vertical scrollbar interact rect");
    let inset = 4.0_f32.min(bar_rect.height() * 0.1);
    let thumb_bottom = egui::pos2(bar_rect.center().x, bar_rect.bottom() - inset);
    let thumb_top = egui::pos2(bar_rect.center().x, bar_rect.top() + inset);
    let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };

    // Drag the scrollbar thumb from bottom to top while holding primary button down.
    h.frame_with(vec![egui::Event::PointerMoved(thumb_bottom)]);
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35);
    h.frame_with(vec![egui::Event::PointerMoved(thumb_bottom), press(thumb_bottom, true)]);
    assert!(
        h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35,
        "pressing scrollbar thumb must stay bounded: {}",
        h.app.agent_chat.transcript_cache.last_laid_out_blocks
    );
    assert_eq!(h.app.agent_chat.transcript_cache.selected_slots, None, "pressing scrollbar must not pin selected_slots");

    for step in 1..=30 {
        let t = step as f32 / 30.0;
        let pos = egui::pos2(bar_rect.center().x, egui::lerp(thumb_bottom.y..=thumb_top.y, t));
        h.frame_with(vec![egui::Event::PointerMoved(pos)]);
        assert!(
            h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35,
            "scrollbar drag frame {step} pinned too many blocks: {}",
            h.app.agent_chat.transcript_cache.last_laid_out_blocks
        );
        assert_eq!(h.app.agent_chat.transcript_cache.selected_slots, None, "scrollbar drag frame {step} must not grow selected_slots");
    }
    let top_offset = scroll_offset_y(&h.ctx);
    assert!(top_offset < start_offset * 0.1, "scrollbar drag must reach near top: {start_offset} -> {top_offset}");
    h.frame_with(vec![press(thumb_top, false)]);
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35);

    // Click transcript text to activate a selection, then grab the scrollbar thumb and drag back to bottom.
    let conv = solidcraft_ui_registry::rect_of("agent_chat:conversation").expect("conversation rect");
    let text_pos = h
        .shapes
        .iter()
        .find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text().contains("Completed step #") => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()).center()).filter(|at| conv.contains(*at))
            }
            _ => None,
        })
        .expect("visible text near top");
    h.frame_with(vec![egui::Event::PointerMoved(text_pos), press(text_pos, true)]);
    h.frame_with(vec![press(text_pos, false)]);
    h.frames(2);
    assert!(h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection(), "click activates label selection");

    h.frame_with(vec![egui::Event::PointerMoved(thumb_top)]);
    h.frame_with(vec![egui::Event::PointerMoved(thumb_top), press(thumb_top, true)]);
    assert!(
        h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35,
        "pressing scrollbar with prior selection must stay bounded: {}",
        h.app.agent_chat.transcript_cache.last_laid_out_blocks
    );
    assert_eq!(h.app.agent_chat.transcript_cache.selected_slots, None, "pressing scrollbar with prior selection must clear selected_slots");
    for step in 1..=30 {
        let t = step as f32 / 30.0;
        let pos = egui::pos2(bar_rect.center().x, egui::lerp(thumb_top.y..=thumb_bottom.y, t));
        h.frame_with(vec![egui::Event::PointerMoved(pos)]);
        assert!(
            h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35,
            "downward scrollbar drag frame {step} pinned too many blocks: {}",
            h.app.agent_chat.transcript_cache.last_laid_out_blocks
        );
        assert_eq!(h.app.agent_chat.transcript_cache.selected_slots, None, "downward scrollbar drag frame {step} must not grow selected_slots");
    }
    let bottom_offset = scroll_offset_y(&h.ctx);
    assert!(bottom_offset > start_offset * 0.9, "downward scrollbar drag must return near bottom: {bottom_offset} vs {start_offset}");
    h.frame_with(vec![press(thumb_bottom, false)]);
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn tab_and_shift_tab_cross_settled_non_focusable_blocks_when_culled() {
    let mut h = narrow_chat();
    resize_chat(&mut h, 420.0);
    h.ctx.all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    assert!(!h.ctx.memory(|m| m.options.screen_reader), "test exercises non-screen-reader Tab stops");

    for n in 0..120 {
        let item = match n {
            51 => Item::Notice { text: "Settled notice with no tab stop".into(), error: false },
            53 => Item::Plan(vec![("Verify bolt spacing".into(), "completed".into())]),
            _ => Item::Agent { thought: false, text: format!("Interactive message {n}") },
        };
        h.app.agent_chat.items.push(item);
    }
    h.frames(5);
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35, "long transcript is culled");

    let tab = |h: &mut crate::scenario::Harness, modifiers| {
        h.frame_with(vec![egui::Event::Key { key: egui::Key::Tab, physical_key: Some(egui::Key::Tab), pressed: true, repeat: false, modifiers }]);
        h.frames(2);
    };

    // Bring slot 50 into view and focus its Copy message button.
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(50);
    h.frames(6);
    let at = solidcraft_ui_registry::handle_at("agent_chat:copy:50").expect("copy button for slot 50");
    let button = h
        .ctx
        .viewport(|v| {
            let widgets = v.prev_pass.widgets.layers().flat_map(|(_, widgets)| widgets.iter());
            let under = widgets.filter(|w| w.enabled && w.sense.is_focusable() && w.interact_rect.contains(at));
            under.min_by(|a, b| a.interact_rect.area().total_cmp(&b.interact_rect.area())).map(|w| w.id)
        })
        .expect("focusable copy button at slot 50");
    h.ctx.memory_mut(|m| m.request_focus(button));
    h.frames(2);
    assert_eq!(h.app.agent_chat.transcript_cache.focused_slot.map(|(_, s)| s), Some(50));

    // Scroll to the bottom so slots 50..=54 are completely off-screen while culling is active.
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(119);
    h.frames(6);
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35);
    assert_eq!(h.app.agent_chat.transcript_cache.focused_slot.map(|(_, s)| s), Some(50));

    // Tab forward from 50 across settled off-screen Notice (51) must land on 52 instead of escaping.
    tab(&mut h, egui::Modifiers::NONE);
    assert_eq!(
        h.app.agent_chat.transcript_cache.focused_slot.map(|(_, s)| s),
        Some(52),
        "Tab must cross settled Notice without escaping to composer"
    );

    // Scroll off-screen again and Shift+Tab backward from 52 across Notice (51) back to 50.
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(119);
    h.frames(6);
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35);
    tab(&mut h, egui::Modifiers::SHIFT);
    assert_eq!(
        h.app.agent_chat.transcript_cache.focused_slot.map(|(_, s)| s),
        Some(50),
        "Shift+Tab must cross settled Notice back to previous interactive block"
    );

    // Also verify Tab and Shift+Tab across settled Plan (53) between 52 and 54 while off-screen.
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(119);
    h.frames(6);
    tab(&mut h, egui::Modifiers::NONE);
    assert_eq!(h.app.agent_chat.transcript_cache.focused_slot.map(|(_, s)| s), Some(52));
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(119);
    h.frames(6);
    tab(&mut h, egui::Modifiers::NONE);
    assert_eq!(h.app.agent_chat.transcript_cache.focused_slot.map(|(_, s)| s), Some(54), "Tab must cross settled Plan without escaping to composer");
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(119);
    h.frames(6);
    tab(&mut h, egui::Modifiers::SHIFT);
    assert_eq!(
        h.app.agent_chat.transcript_cache.focused_slot.map(|(_, s)| s),
        Some(52),
        "Shift+Tab must cross settled Plan back to previous interactive block"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn open_offscreen_tool_details_remeasures_on_payload_update_via_revision() {
    let mut h = narrow_chat();
    resize_chat(&mut h, 420.0);
    h.ctx.all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    h.app.agent_chat.items.push(Item::User {
        text: "Run tool".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    h.app.agent_chat.items.push(Item::Tool {
        id: "rev_tool".into(),
        title: "inspect.measure".into(),
        kind: "other".into(),
        status: Some(ToolStatus::Completed),
        input: Some(json!({"step": 1})),
        output: Some("1234567890".into()),
    });
    for n in 2..120 {
        h.app.agent_chat.items.push(Item::Agent { thought: false, text: format!("Spacer reply {n}") });
    }
    h.frames(5);

    // Open slot 1's Details, let it settle, then scroll far away so it is culled off-screen.
    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(1);
    h.frames(6);
    h.step(&json!({"click": {"handle": "agent_chat:tool:1"}})).unwrap();
    h.frames(12);
    assert!(solidcraft_ui_registry::handle_at("agent_chat:tool:1:copy:result").is_some(), "tool details opened");

    h.app.agent_chat.transcript_cache.scroll_to_slot = Some(119);
    h.frames(6);
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35, "open off-screen tool card stays culled");
    let before_height = h.app.agent_chat.transcript_cache.heights()[&1];

    // Replace output with same byte length (10 bytes) but 5 lines via Event::Tool: only payload_rev changes.
    h.app.agent_chat.on_event(Event::Tool {
        id: "rev_tool".into(),
        title: None,
        kind: None,
        status: None,
        input: None,
        output: Some("1\n2\n3\n4\n5\n".into()),
    });
    h.frames(3);
    let after_height = h.app.agent_chat.transcript_cache.heights()[&1];
    assert!(after_height > before_height + 20.0, "payload_rev bump must remeasure open off-screen Details ({before_height} -> {after_height})");
    assert!(h.app.agent_chat.transcript_cache.last_laid_out_blocks <= 35, "remeasured off-screen tool settles back to culled");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "RT A/B scroll frame benchmark for perf/gel-chatscroll-visible"]
fn bench_assistant_chat_scroll_frames() {
    let run_scroll = |h: &mut crate::scenario::Harness, click_first: bool| -> (f64, f64, usize) {
        let conv = solidcraft_ui_registry::rect_of("agent_chat:conversation").expect("conversation rect");
        let center = conv.center();
        if click_first
            && let Some(pos) = h.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().contains("Completed step #") => {
                    Some(egui::Rect::from_min_size(t.pos, t.galley.size()).center()).filter(|at| conv.contains(*at))
                }
                _ => None,
            })
        {
            let button =
                |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            h.frame_with(vec![egui::Event::PointerMoved(pos), button(true)]);
            h.frame_with(vec![button(false)]);
            h.frames(2);
            assert!(h.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection(), "the click lands on a reply");
        }
        let before = solidcraft_ui_registry::rects("agent_chat:msg:").into_iter().next();
        let mut times_ms = Vec::with_capacity(60);
        for _ in 0..60 {
            let t0 = std::time::Instant::now();
            h.frame_with(vec![
                egui::Event::PointerMoved(center),
                egui::Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 90.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            times_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        assert_ne!(before, solidcraft_ui_registry::rects("agent_chat:msg:").into_iter().next(), "wheel frames must scroll the conversation");
        times_ms.sort_by(|a, b| a.total_cmp(b));
        let mean = times_ms.iter().sum::<f64>() / times_ms.len() as f64;
        let p95 = times_ms[(times_ms.len() * 95) / 100];
        (mean, p95, h.shapes.len())
    };

    for &n in &[200usize, 500, 1700] {
        let mut h = narrow_chat();
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        resize_chat(&mut h, 360.0);
        populate_transcript(&mut h, n);
        h.frames(6);
        let (mean, p95, shapes) = run_scroll(&mut h, false);
        println!("CASE=isolated_{n} MEAN_MS={mean:.3} P95_MS={p95:.3} SHAPES={shapes}");
    }

    for (label, out_kb) in [("grouped_800_tools_2kb", 2usize), ("grouped_800_tools_20kb", 20usize)] {
        let mut h = narrow_chat();
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        resize_chat(&mut h, 360.0);
        let big_in = json!({"payload": "x".repeat(1024)});
        let big_out = "y".repeat(out_kb * 1024);
        for block in 0..100 {
            h.app.agent_chat.items.push(Item::User {
                text: format!("Run batch {block}"),
                image: false,
                pictures: Vec::new(),
                context: Context::default(),
                files: Vec::new(),
                quotes: Vec::new(),
            });
            for t in 0..8 {
                h.app.agent_chat.items.push(Item::Tool {
                    id: format!("bt_{block}_{t}"),
                    title: "solid.box".into(),
                    kind: "other".into(),
                    status: Some(ToolStatus::Completed),
                    input: Some(big_in.clone()),
                    output: Some(big_out.clone()),
                });
            }
        }
        h.frames(6);
        let (mean, p95, shapes) = run_scroll(&mut h, false);
        println!("CASE={label} MEAN_MS={mean:.3} P95_MS={p95:.3} SHAPES={shapes}");
    }

    let mut h = narrow_chat();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    resize_chat(&mut h, 360.0);
    populate_transcript(&mut h, 1700);
    h.frames(6);
    let (mean, p95, shapes) = run_scroll(&mut h, true);
    println!("CASE=click_then_scroll_1700 MEAN_MS={mean:.3} P95_MS={p95:.3} SHAPES={shapes}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn shutdown_stops_all_tab_agents_in_parallel() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Condvar, Mutex};
    use std::time::{Duration, Instant};

    struct ParallelState {
        in_flight: Mutex<usize>,
        cv: Condvar,
        expected: usize,
        saw_parallel: AtomicBool,
    }

    struct ParallelBackend {
        state: Arc<ParallelState>,
    }

    impl ChatBackend for ParallelBackend {
        fn poll(&mut self) -> Vec<Event> {
            Vec::new()
        }
        fn prompt(&mut self, _: &[PromptPart]) {}
        fn cancel(&mut self) {}
        fn new_session(&mut self) {}
        fn answer_permission(&mut self, _: u64, _: Option<&str>) {}
        fn authenticate(&mut self, _: &str) {}
        fn shutdown(&mut self, _: bool) {}
        fn shutdown_async(&mut self) -> Option<std::thread::JoinHandle<()>> {
            let state = Arc::clone(&self.state);
            Some(std::thread::spawn(move || {
                let mut count = state.in_flight.lock().unwrap();
                *count += 1;
                if *count >= state.expected {
                    state.saw_parallel.store(true, Ordering::Release);
                }
                state.cv.notify_all();
                let deadline = Instant::now() + Duration::from_secs(2);
                while *count < state.expected {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    let (next, _) = state.cv.wait_timeout(count, left).unwrap();
                    count = next;
                }
            }))
        }
    }

    let state = Arc::new(ParallelState { in_flight: Mutex::new(0), cv: Condvar::new(), expected: 3, saw_parallel: AtomicBool::new(false) });
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.preferences.agent_shared_session = false;
    app.agent_chat.backend = Some(Box::new(ParallelBackend { state: Arc::clone(&state) }));
    app.agent_chat.state = Some(State::Ready);

    let sess_b = solidcraft_engine_app::session();
    crate::documents::open_tab(&mut app, sess_b).unwrap();
    app.agent_chat.backend = Some(Box::new(ParallelBackend { state: Arc::clone(&state) }));
    app.agent_chat.state = Some(State::Ready);

    // An agent asked for its models ends with the rest.
    app.agent_chat.active_model_probe = Some(ModelProbe {
        agent_id: String::new(),
        is_acp: true,
        backend: Box::new(ParallelBackend { state: Arc::clone(&state) }),
        started: Instant::now(),
        models_cached_at: None,
        configs_cached: false,
    });

    shutdown(&mut app);

    assert!(state.saw_parallel.load(Ordering::Acquire), "all tab backends must shut down concurrently");
    assert_eq!(app.agent_chat.state(), State::Off);
    assert_eq!(app.docs.slot(0).unwrap().agent_chat.state(), State::Off);
}

/// `sort` stands in for an agent's program: every system has it, and it runs until its input
/// closes, as an agent does.
#[cfg(not(target_arch = "wasm32"))]
fn stand_in_agent() -> [String; 1] {
    ["sort".to_string()]
}

/// The operating system gives no more threads (its thread limit is reached, #26214). An agent
/// nobody can write to or read from is not started: the start fails with the system's reason, as
/// when the program can't be run, and the app goes on.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_agent_whose_threads_the_system_refuses_does_not_start_and_says_why() {
    let start = crate::worker::refused(|| process::AgentProcess::spawn(&stand_in_agent(), &solidcraft_engine::io::vfs::temp_dir(), &[], || {}));
    assert_eq!(start.err().as_deref(), Some("sort: failed to spawn thread"));
}

/// Stopping an agent ends its process on a thread of its own. Without a thread to spare (#26214)
/// the process is ended in place, before the call returns: there is nothing left to wait for,
/// and no agent is left running without an owner.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_agent_stopped_without_a_spare_thread_is_ended_in_place() {
    use process::{AgentProcess, FromAgent};
    let agent = AgentProcess::spawn(&stand_in_agent(), &solidcraft_engine::io::vfs::temp_dir(), &[], || {}).unwrap();
    // Its input stays open, so it does not end by itself: ending it is the stop's own work.
    let waiting = crate::worker::refused(|| agent.handle().shutdown_async());
    assert!(waiting.is_none(), "no thread ends the agent, so no handle waits for one");
    let ended = std::iter::repeat_with(|| agent.from_agent.recv_timeout(std::time::Duration::from_secs(20)))
        .find(|line| !matches!(line, Ok(FromAgent::Line(_))));
    assert!(matches!(ended, Some(Ok(FromAgent::Exited(_)))), "the agent's process has ended");

    // The same for a whole backend, which stops its agent the same way when the app quits.
    let start = backend::StartContext { cwd: solidcraft_engine::io::vfs::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
    let mut backend = acp_client::AcpBackend::start(&stand_in_agent(), start).unwrap();
    assert!(backend.pid().is_some());
    let waiting = crate::worker::refused(|| backend.shutdown_async());
    assert!(waiting.is_none() && backend.pid().is_none(), "the backend's agent was ended in place too");
}

/// Looking for installed agents runs on a thread too. Without one (#26214) no search is running,
/// so the panel can ask again, instead of waiting for an answer that never comes.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn looking_for_agents_without_a_spare_thread_leaves_no_search_running() {
    let ctx = crate::fonts::test_context();
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    crate::worker::refused(|| refresh(&mut app, &ctx));
    assert!(app.agent_chat.detecting.is_none(), "no search was started, so none is waited for");
}

#[test]
fn startup_probe_targets_skips_primary_and_already_cached_harnesses() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.preferences.agents.push(agents::AgentConfig {
        id: "acp-primary".into(),
        name: "Primary".into(),
        kind: agents::Kind::Acp,
        command: "primary-acp".into(),
        ..Default::default()
    });
    app.preferences.agents.push(agents::AgentConfig {
        id: "acp-cached".into(),
        name: "Cached ACP".into(),
        kind: agents::Kind::Acp,
        command: "cached-acp".into(),
        ..Default::default()
    });
    app.preferences.agents.push(agents::AgentConfig {
        id: "acp-needs-configs".into(),
        name: "Antigravity".into(),
        kind: agents::Kind::Acp,
        command: "antigravity-acp".into(),
        ..Default::default()
    });
    app.preferences.agents.push(agents::AgentConfig {
        id: "api-needs-models".into(),
        name: "OpenAI".into(),
        kind: agents::Kind::Api,
        base_url: "https://api.openai.com/v1".into(),
        ..Default::default()
    });
    app.preferences.agents.push(agents::AgentConfig {
        id: "api-empty-url".into(),
        name: "Blank API".into(),
        kind: agents::Kind::Api,
        base_url: "   ".into(),
        ..Default::default()
    });
    app.preferences
        .agent_model_cache
        .insert("acp-cached".into(), vec![agents::CachedAgentModel { id: "m1".into(), name: "M1".into(), description: String::new() }]);
    app.preferences.agent_config_cache.insert(
        "acp-cached".into(),
        vec![acp::ConfigOption {
            id: "mode".into(),
            name: "Mode".into(),
            description: String::new(),
            category: "mode".into(),
            current_value: "default".into(),
            options: vec![acp::ConfigChoice { value: "default".into(), name: "Default".into(), description: String::new(), group: None }],
        }],
    );
    app.preferences.agent_model_cache.insert(
        "acp-needs-configs".into(),
        vec![agents::CachedAgentModel { id: "gemini".into(), name: "Gemini".into(), description: String::new() }],
    );

    let entries = agents::entries(&app);
    assert!(startup_probe_targets(&entries, "acp-primary", &app.preferences).is_empty(), "disabled when connect_at_start is off");

    app.preferences.agent_connect_at_start = true;
    let ids: Vec<String> = startup_probe_targets(&entries, "acp-primary", &app.preferences).into_iter().map(|e| e.id).collect();
    assert_eq!(ids, vec!["acp-needs-configs", "api-needs-models"]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_follow_opened_tabs_controls_background_opening_without_stealing_active_tab() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-follow-opened-tabs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let first_path = dir.join("first.solidcraft");
    let next_path = dir.join("next.solidcraft");
    save_box_design(&first_path, 20.0);
    save_box_design(&next_path, 90.0);

    for shared in [false, true] {
        // Default (`agent_follow_opened_tabs == true`): opening switches active tab as before.
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        app.preferences.ai_permissions = agents::Mode::All;
        app.preferences.agent_shared_session = shared;
        assert!(app.preferences.agent_follow_opened_tabs);
        app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
        send(&mut app, &ctx, "open next with default follow".into());
        let resp =
            chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "doc.open", "params": {"path": next_path}, "allow_paths": [dir]}));
        assert_eq!(resp["ok"], true, "{resp}");
        assert_eq!((app.docs.count(), app.docs.active), (2, 1), "default follows newly opened tab (shared={shared})");
        ended(&script, "");
        frame(&mut app);

        // Toggled OFF (`agent_follow_opened_tabs == false`): stays on user's non-blank active tab,
        // opens new tab in background, and routes the turn's subsequent tools + undo there.
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        app.preferences.ai_permissions = agents::Mode::All;
        app.preferences.agent_shared_session = shared;
        app.preferences.agent_follow_opened_tabs = false;
        app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
        app.run("file.save_as", json!({"path": first_path})).unwrap();
        let origin_doc = app.session.document_id.clone();

        send(&mut app, &ctx, "open next in background and edit it".into());
        let resp =
            chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "doc.open", "params": {"path": next_path}, "allow_paths": [dir]}));
        assert_eq!(resp["ok"], true, "{resp}");
        assert_eq!(app.docs.count(), 2, "next opened in a new tab (shared={shared})");
        assert_eq!(app.docs.active, 0, "user stays uninterrupted on active tab 0 (shared={shared})");
        assert_eq!(app.session.document_id, origin_doc);
        assert!(busy_other_tab(&app).is_some(), "banner shows background working tab (shared={shared})");

        let built = chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(130.0));
        assert_eq!(built["ok"], true, "{built}");
        assert_eq!(app.session.doc.features.len(), 1, "active tab 0 must remain untouched (shared={shared})");
        assert_eq!(app.docs.slot(1).unwrap().session.doc.features.len(), 2, "background tab 1 received the box (shared={shared})");

        ended(&script, "");
        frame(&mut app);
        assert!(busy_other_tab(&app).is_none());
        assert_eq!(app.session.undo.len(), 1, "active tab 0 undo stays untouched (shared={shared})");
        crate::documents::switch(&mut app, 1);
        assert_eq!(app.session.doc.features.len(), 2);
        assert_eq!(app.session.undo.len(), 1, "background tab owns the grouped turn undo (shared={shared})");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_follow_opened_tabs_off_keeps_active_tab_on_document_activate_and_tab_cycle() {
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = true;
    app.preferences.agent_follow_opened_tabs = false;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    let doc_a = app.session.document_id.clone();

    let mut second = solidcraft_engine::Session::default();
    second.execute("solid.box", &boxed(50.0)["params"]).unwrap();
    let doc_b = second.document_id.clone();
    crate::documents::open_tab(&mut app, second).unwrap();
    crate::documents::switch(&mut app, 0);
    assert_eq!(app.docs.active, 0);

    send(&mut app, &ctx, "activate and cycle in background".into());
    let activated = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "document.activate", "params": {"document_id": doc_b}}));
    assert_eq!(activated["ok"], true, "{activated}");
    assert_eq!(activated["result"]["document_id"], json!(doc_b));
    assert_eq!(app.docs.active, 0, "document.activate must keep the active tab when follow-opened-tabs is off");
    assert_eq!(app.session.document_id, doc_a);
    assert!(busy_other_tab(&app).is_some());

    let built = chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(120.0));
    assert_eq!(built["ok"], true, "{built}");
    assert_eq!(app.session.doc.features.len(), 1, "active tab 0 stays untouched");
    assert_eq!(app.docs.slot(1).unwrap().session.doc.features.len(), 2, "background tab 1 received the box");

    let cycled = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "view.next_tab", "params": {}}));
    assert_eq!(cycled["ok"], true, "{cycled}");
    assert_eq!(app.docs.active, 0, "view.next_tab must not steal the active tab");
    assert!(busy_other_tab(&app).is_none(), "target wrapped back to tab 0");

    let back = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "view.previous_tab", "params": {}}));
    assert_eq!(back["ok"], true, "{back}");
    assert_eq!(app.docs.active, 0, "view.previous_tab must not steal the active tab");
    assert!(busy_other_tab(&app).is_some(), "target wrapped back to tab 1");

    ended(&script, "");
    frame(&mut app);
    crate::documents::switch(&mut app, 1);
    assert_eq!(app.session.doc.features.len(), 2);
    assert_eq!(app.session.undo.len(), 2, "pre-turn box plus one merged Assistant turn entry");
}

/// `document.activate` that leaves the design behind (Follow tabs opened by the Assistant off) says
/// so: a plain ok made a later foreground-only command's refusal look like a contradiction.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_follow_opened_tabs_off_activate_reply_says_the_design_stays_behind() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-follow-off-activate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mesh = dir.join("plate.stl");
    std::fs::write(&mesh, "solid p\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 20 0 0\nvertex 0 20 0\nendloop\nendfacet\nendsolid p\n")
        .unwrap();

    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = true;
    app.preferences.agent_follow_opened_tabs = false;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    let doc_a = app.session.document_id.clone();
    let mut second = solidcraft_engine::Session::default();
    second.execute("solid.box", &boxed(50.0)["params"]).unwrap();
    let doc_b = second.document_id.clone();
    crate::documents::open_tab(&mut app, second).unwrap();
    crate::documents::switch(&mut app, 0);

    send(&mut app, &ctx, "insert a mesh into the other design".into());
    let activated = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "document.activate", "params": {"document_id": doc_b}}));
    assert_eq!(activated["ok"], true, "{activated}");
    assert_eq!(app.session.document_id, doc_a, "the design shown stays shown");
    assert_eq!(activated["result"]["document_id"], json!(doc_b), "{activated}");
    assert_eq!(activated["result"]["background"], true, "the reply must say the design was not brought to the front: {activated}");
    let note = activated["result"]["note"].as_str().unwrap_or_default();
    assert!(
        note.contains("Follow tabs opened by the Assistant")
            && !note.contains("component.insert_design")
            && note.contains("inserting a file")
            && note.contains("turn that setting on and then send document.activate again"),
        "{activated}"
    );

    // What the note announces: inserting a mesh file still needs the design on screen.
    let inserted =
        chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.insert_mesh", "params": {"path": mesh}, "allow_paths": [&dir]}));
    assert_eq!(inserted["ok"], false, "{inserted}");
    assert!(inserted["error"].as_str().is_some_and(|e| e.contains("requires the design tab to be active")), "{inserted}");
    assert_eq!(app.docs.slot(1).unwrap().session.doc.features.len(), 1, "nothing was inserted");

    // Turning the setting on alone leaves the turn on the background tab: the file insert is still
    // refused until `document.activate` is sent again.
    app.preferences.agent_follow_opened_tabs = true;
    let still_refused =
        chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.insert_mesh", "params": {"path": mesh}, "allow_paths": [&dir]}));
    assert_eq!(still_refused["ok"], false, "{still_refused}");
    assert!(still_refused["error"].as_str().is_some_and(|e| e.contains("requires the design tab to be active")), "{still_refused}");

    // Re-activated with the setting on: brought to the front, plain reply, and the insert succeeds.
    let shown = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "document.activate", "params": {"document_id": doc_b}}));
    assert_eq!(shown["ok"], true, "{shown}");
    assert_eq!(app.session.document_id, doc_b);
    assert!(shown["result"].get("background").is_none() && shown["result"].get("note").is_none(), "{shown}");

    let inserted =
        chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.insert_mesh", "params": {"path": mesh}, "allow_paths": [&dir]}));
    assert_eq!(inserted["ok"], true, "{inserted}");
    assert!(app.session.doc.features.len() > 1, "the mesh was inserted into the now-active design");

    ended(&script, "");
    frame(&mut app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// With Follow tabs opened by the Assistant off, `component.insert_design` (standalone, including
/// off-thread ahead evaluation, and inside `engine.batch`) runs directly on the Assistant's
/// background tab, keeping links, dirty state, and turn undo coalescing strictly inside that tab
/// while leaving the shown tab untouched.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_follow_opened_tabs_off_insert_design_runs_on_activated_background_tab() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-follow-off-insert-bg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("part.solidcraft");
    save_box_design(&part, 10.0);

    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = true;
    app.preferences.agent_follow_opened_tabs = false;
    app.preferences.agent_off_thread = true;
    app.apply_off_thread = Some(std::time::Duration::ZERO);
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    let doc_a = app.session.document_id.clone();
    let cam_a = app.cam;
    let undo_a = app.session.undo.len();

    let mut second = solidcraft_engine::Session::default();
    second.execute("solid.box", &boxed(50.0)["params"]).unwrap();
    let doc_b = second.document_id.clone();
    let undo_b_before = second.undo.len();
    crate::documents::open_tab(&mut app, second).unwrap();
    crate::documents::switch(&mut app, 0);

    send(&mut app, &ctx, "insert a part into the background assembly".into());
    let activated = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "document.activate", "params": {"document_id": doc_b}}));
    assert_eq!(activated["ok"], true, "{activated}");
    assert_eq!(activated["result"]["background"], true, "{activated}");
    let note = activated["result"]["note"].as_str().unwrap_or_default();
    assert!(!note.contains("component.insert_design"), "background note should no longer refuse component.insert_design: {activated}");

    let inserted = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "component.insert_design", "params": {"path": part, "translate": [25, 0, 0]}, "allow_paths": [&dir]}),
    );
    assert_eq!(inserted["ok"], true, "{inserted}");
    assert!(inserted["result"]["component"].as_u64().is_some(), "{inserted}");

    // Also succeeds inside `engine.batch` on the same background tab.
    let batched = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.batch",
        json!({
            "commands": [{"command": "component.insert_design", "params": {"path": part, "translate": [60, 0, 0]}}],
            "allow_paths": [&dir]
        }),
    );
    assert_eq!(batched["ok"], true, "{batched}");
    assert_eq!(batched["result"]["completed"], 1, "{batched}");

    // Shown Tab 0 stays active and completely untouched.
    assert_eq!(app.docs.active, 0);
    assert_eq!(app.session.document_id, doc_a);
    assert_eq!(app.session.doc.features.len(), 1);
    assert!(app.session.doc.links.is_empty());
    assert_eq!(app.session.undo.len(), undo_a);
    assert_eq!(app.cam, cam_a);

    // Background Tab 1 holds the inserted links and dirty state.
    {
        let bg = &app.docs.slot(1).unwrap().session;
        assert_eq!(bg.document_id, doc_b);
        assert!(!bg.doc.links.is_empty(), "linked component recorded in background tab");
        assert!(bg.doc.features.len() >= 3, "both inserts landed in background tab");
        assert!(bg.is_dirty(), "background tab marked dirty");
    }

    ended(&script, "");
    frame(&mut app);
    assert_eq!(app.session.undo.len(), undo_a, "foreground tab undo remains untouched after turn end");
    assert_eq!(app.docs.slot(1).unwrap().session.undo.len(), undo_b_before + 1, "turn inserts coalesce into one undo entry on the background tab");

    // Undoing once on the background tab reverts the entire Assistant turn back to its pre-turn state.
    crate::documents::switch(&mut app, 1);
    assert_eq!(app.session.document_id, doc_b);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.features.len(), 1, "single undo reverts both background inserts");
    assert!(app.session.doc.links.is_empty(), "single undo removes the inserted links");
    assert_eq!(app.session.undo.len(), undo_b_before, "undo stack returns to pre-turn depth");
    let _ = std::fs::remove_dir_all(&dir);
}

/// With Follow tabs off, creating a new unsaved assembly tab (`file.new {new_tab: true}`, no file
/// path yet) and inserting a saved part into it via `component.insert_design` succeeds in the
/// background without switching tabs.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_follow_opened_tabs_off_insert_design_runs_on_new_unsaved_background_tab() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-follow-off-new-insert-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("part.solidcraft");
    save_box_design(&part, 10.0);

    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = true;
    app.preferences.agent_follow_opened_tabs = false;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    let doc_a = app.session.document_id.clone();
    let cam_a = app.cam;

    send(&mut app, &ctx, "create a new assembly tab and insert a part".into());
    let created = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "file.new", "params": {"new_tab": true}}));
    assert_eq!(created["ok"], true, "{created}");
    assert_eq!((app.docs.count(), app.docs.active), (2, 0));
    assert_eq!(app.session.document_id, doc_a);
    assert!(app.docs.slot(1).unwrap().session.path.is_none());

    let inserted = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "component.insert_design", "params": {"path": part}, "allow_paths": [&dir]}),
    );
    assert_eq!(inserted["ok"], true, "{inserted}");
    assert!(inserted["result"]["component"].as_u64().is_some(), "{inserted}");

    assert_eq!(app.docs.active, 0);
    assert_eq!(app.session.document_id, doc_a);
    assert_eq!(app.session.doc.features.len(), 1);
    assert!(app.session.doc.links.is_empty());
    assert_eq!(app.cam, cam_a);

    let bg = &app.docs.slot(1).unwrap().session;
    assert!(bg.path.is_none(), "unsaved background tab still has no saved path");
    assert_eq!(bg.doc.links.len(), 1, "absolute link recorded in unsaved background tab");
    assert!(bg.is_dirty());

    ended(&script, "");
    frame(&mut app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Targeting a background tab via an explicit `document:` selector executes `component.insert_design`
/// directly on that background tab without switching focus away from the shown tab.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_insert_design_with_explicit_document_selector_runs_on_background_tab() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-explicit-doc-insert-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("part.solidcraft");
    save_box_design(&part, 10.0);

    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = true;
    app.preferences.agent_follow_opened_tabs = false;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    let doc_a = app.session.document_id.clone();

    let mut second = solidcraft_engine::Session::default();
    second.execute("solid.box", &boxed(50.0)["params"]).unwrap();
    let doc_b = second.document_id.clone();
    crate::documents::open_tab(&mut app, second).unwrap();
    crate::documents::switch(&mut app, 0);

    send(&mut app, &ctx, "insert a part into the targeted background document".into());
    let inserted = chat_tool(
        &mut app,
        &tx,
        &ctx,
        "engine.execute",
        json!({"command": "component.insert_design", "params": {"path": part}, "document": doc_b, "allow_paths": [&dir]}),
    );
    assert_eq!(inserted["ok"], true, "{inserted}");
    assert!(inserted["result"]["component"].as_u64().is_some(), "{inserted}");

    assert_eq!(app.docs.active, 0);
    assert_eq!(app.session.document_id, doc_a);
    assert_eq!(app.session.doc.features.len(), 1);
    assert!(app.session.doc.links.is_empty());

    let bg = &app.docs.slot(1).unwrap().session;
    assert_eq!(bg.document_id, doc_b);
    assert_eq!(bg.doc.links.len(), 1);
    assert!(bg.doc.features.len() > 1);
    assert!(bg.is_dirty());

    ended(&script, "");
    frame(&mut app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// With Follow tabs off and an Assistant turn working in a background tab, `file.import` (both
/// plain and with an explicit `document:` selector) routes through the window's background-open
/// file loader rather than failing in `execute_background` with `requires the design tab to be active`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_follow_opened_tabs_off_file_import_routes_to_background_open_instead_of_refusal() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-follow-off-file-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sample = dir.join("sample.unknownfmt");
    std::fs::write(&sample, "placeholder").unwrap();

    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.agent_chat.running_kind = Some(agents::Kind::Acp);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = true;
    app.preferences.agent_follow_opened_tabs = false;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    let doc_a = app.session.document_id.clone();

    let mut second = solidcraft_engine::Session::default();
    second.execute("solid.box", &boxed(50.0)["params"]).unwrap();
    let doc_b = second.document_id.clone();
    crate::documents::open_tab(&mut app, second).unwrap();
    crate::documents::switch(&mut app, 0);

    send(&mut app, &ctx, "import a file while working on the background tab".into());
    let activated = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "document.activate", "params": {"document_id": doc_b}}));
    assert_eq!(activated["ok"], true, "{activated}");
    assert_eq!(app.session.document_id, doc_a);

    for params in [
        json!({"command": "file.import", "params": {"path": sample}, "allow_paths": [&dir]}),
        json!({"command": "file.import", "params": {"path": sample}, "document": doc_b, "allow_paths": [&dir]}),
    ] {
        let imported = chat_tool(&mut app, &tx, &ctx, "engine.execute", params.clone());
        let err = imported["error"].as_str().unwrap_or_default();
        assert!(!err.contains("requires the design tab to be active"), "file.import must not hit background_only_refusal ({params}): {imported}");
        assert!(
            err.contains("no installed, enabled importer plugin reads this file"),
            "expected file_load/engine importer reply ({params}): {imported}"
        );
        assert_eq!(app.docs.active, 0);
        assert_eq!(app.session.document_id, doc_a);
    }

    ended(&script, "");
    frame(&mut app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Rebinding an Assistant turn to a background tab (`document.activate` with Follow tabs off)
/// preserves the background tab's `turn.start` / `turn.start_undo` boundary in `with_tool_request`,
/// so multiple edits during the turn coalesce into one undo step that reverts the whole turn.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_follow_opened_tabs_off_background_turn_undo_coalesces_and_reverts_in_one_step() {
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_shared_session = true;
    app.preferences.agent_follow_opened_tabs = false;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    let doc_a = app.session.document_id.clone();

    let mut second = solidcraft_engine::Session::default();
    second.execute("solid.box", &boxed(50.0)["params"]).unwrap();
    let doc_b = second.document_id.clone();
    let undo_b_before = second.undo.len();
    crate::documents::open_tab(&mut app, second).unwrap();
    crate::documents::switch(&mut app, 0);

    send(&mut app, &ctx, "add two boxes on the background tab".into());
    let activated = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "document.activate", "params": {"document_id": doc_b}}));
    assert_eq!(activated["ok"], true, "{activated}");
    assert_eq!(app.session.document_id, doc_a);

    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(110.0))["ok"], true);
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(170.0))["ok"], true);
    assert_eq!(app.session.doc.features.len(), 1);
    assert_eq!(app.docs.slot(1).unwrap().session.doc.features.len(), 3);

    ended(&script, "");
    frame(&mut app);
    assert_eq!(app.docs.slot(1).unwrap().session.undo.len(), undo_b_before + 1, "both background edits coalesce into one turn undo entry");

    crate::documents::switch(&mut app, 1);
    assert_eq!(app.session.document_id, doc_b);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.features.len(), 1, "one undo restores the background design to its pre-turn state");
    assert_eq!(app.session.undo.len(), undo_b_before);
}

/// An Assistant turn working in a tab behind the shown one asks `document.list`: it names the
/// design the turn's commands act on as active, as `document.revision` does, and the shown design
/// as `shown_document_id`. A client at the window still gets the shown design as active.
#[test]
fn document_list_from_a_turn_in_a_background_tab_names_the_design_its_commands_act_on() {
    // Follow-opened-tabs off: `document.activate` leaves the asked design behind. Else the person
    // shows another tab while the turn runs, and the turn stays on its own.
    for person_switches in [false, true] {
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        app.preferences.ai_permissions = agents::Mode::All;
        app.preferences.agent_shared_session = true;
        app.preferences.agent_follow_opened_tabs = false;
        app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
        let doc_a = app.session.document_id.clone();
        let mut second = solidcraft_engine::Session::default();
        second.execute("solid.box", &boxed(50.0)["params"]).unwrap();
        let doc_b = second.document_id.clone();
        crate::documents::open_tab(&mut app, second).unwrap();
        crate::documents::switch(&mut app, 0);

        send(&mut app, &ctx, "work behind the shown tab".into());
        let (worked, shown) = if person_switches {
            crate::documents::switch(&mut app, 1);
            (doc_a.clone(), doc_b.clone())
        } else {
            let activated =
                chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "document.activate", "params": {"document_id": doc_b}}));
            assert_eq!(activated["ok"], true, "{activated}");
            (doc_b.clone(), doc_a.clone())
        };
        assert_eq!(app.session.document_id, shown, "person_switches={person_switches}");
        assert!(busy_other_tab(&app).is_some(), "person_switches={person_switches}");

        let revision = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "document.revision", "params": {}}));
        assert_eq!(revision["result"]["document_id"], json!(worked), "{revision}");
        // Asked plainly (answered with the background tab), and with a `document` selector
        // (answered by the window, as a command that lists every tab).
        for request in [json!({"command": "document.list", "params": {}}), json!({"command": "document.list", "params": {}, "document": worked})] {
            let listed = chat_tool(&mut app, &tx, &ctx, "engine.execute", request.clone());
            assert_eq!(listed["ok"], true, "{request} {listed}");
            let listed = &listed["result"];
            assert_eq!(listed["active_document_id"], json!(worked), "person_switches={person_switches} {request} {listed}");
            assert_eq!(listed["shown_document_id"], json!(shown), "{request} {listed}");
            let active: Vec<&Value> =
                listed["documents"].as_array().unwrap().iter().filter(|d| d["active"] == true).map(|d| &d["document_id"]).collect();
            assert_eq!(active, vec![&json!(worked)], "{request} {listed}");
        }

        // A client at the window, outside the turn: the shown design is active, and nothing else is said.
        let outside = app.run("document.list", json!({})).unwrap();
        assert_eq!(outside["active_document_id"], json!(shown), "{outside}");
        assert!(outside.get("shown_document_id").is_none(), "{outside}");

        ended(&script, "");
        frame(&mut app);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_follow_opened_tabs_off_opens_in_background_with_file_operations_wait_and_on_blank_tab() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-follow-off-wait-blank-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let first_path = dir.join("first.solidcraft");
    let next_path = dir.join("next.solidcraft");
    save_box_design(&first_path, 20.0);
    save_box_design(&next_path, 90.0);

    // 1. `file_operations_wait = true` must not pull Assistant-opened designs to the foreground.
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_follow_opened_tabs = false;
    app.preferences.file_operations_wait = true;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    app.run("file.save_as", json!({"path": first_path})).unwrap();
    let origin_doc = app.session.document_id.clone();

    send(&mut app, &ctx, "open next while file_operations_wait is on".into());
    let resp = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "doc.open", "params": {"path": next_path}, "allow_paths": [dir]}));
    assert_eq!(resp["ok"], true, "{resp}");
    assert_eq!((app.docs.count(), app.docs.active), (2, 0));
    assert_eq!(app.session.document_id, origin_doc);
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(130.0))["ok"], true);
    assert_eq!(app.session.doc.features.len(), 1);
    assert_eq!(app.docs.slot(1).unwrap().session.doc.features.len(), 2);
    ended(&script, "");
    frame(&mut app);

    // 2. Even on a blank active tab, `agent_follow_opened_tabs = false` opens the design behind.
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_follow_opened_tabs = false;
    let blank_doc = app.session.document_id.clone();

    send(&mut app, &ctx, "open next behind blank tab".into());
    let resp = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "doc.open", "params": {"path": next_path}, "allow_paths": [dir]}));
    assert_eq!(resp["ok"], true, "{resp}");
    assert_eq!((app.docs.count(), app.docs.active), (2, 0));
    assert_eq!(app.session.document_id, blank_doc);
    assert!(app.session.doc.features.is_empty(), "blank active tab stays blank");
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(150.0))["ok"], true);
    assert_eq!(app.docs.slot(1).unwrap().session.doc.features.len(), 2);
    ended(&script, "");
    frame(&mut app);

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_follow_opened_tabs_off_background_chat_opens_without_stealing_active_tab() {
    let (mut app, _script_a, ctx) = app_with_script();
    let (tx_a, rx_a) = channel();
    app.agent_chat.tools_rx = Some(rx_a);
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_follow_opened_tabs = false;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    send(&mut app, &ctx, "open new tab from background".into());

    let mut tab_b = solidcraft_engine::Session::default();
    tab_b.execute("solid.box", &boxed(50.0)["params"]).unwrap();
    let doc_b = tab_b.document_id.clone();
    crate::documents::open_tab(&mut app, tab_b).unwrap();
    assert_eq!(app.docs.active, 1);

    let new_tab = ask(&tx_a, "engine.execute", json!({"command": "file.new", "params": {"new_tab": true}}));
    let mut reply = None;
    for _ in 0..10 {
        frame(&mut app);
        if let Ok(r) = new_tab.try_recv() {
            reply = Some(r);
            break;
        }
    }
    let reply = reply.expect("background file.new replied");
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(app.docs.count(), 3);
    assert_eq!(app.docs.active, 1, "active tab index stays on user's tab");
    assert_eq!(app.session.document_id, doc_b, "user's active design remains shown and undisturbed");
}

/// `doc.open {new_tab: true}` that opens the design behind the shown one (Follow tabs opened by
/// the Assistant off) says so: a plain ok let the agent take the new design for the shown one, and
/// read a later `document.close` refusal as the save before it having changed the tab.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn assistant_follow_opened_tabs_off_open_reply_says_the_design_opened_behind() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-follow-off-open-reply-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let first_path = dir.join("first.solidcraft");
    let next_path = dir.join("next.solidcraft");
    save_box_design(&first_path, 20.0);
    save_box_design(&next_path, 90.0);

    for (shared, follow) in [(false, false), (true, false), (false, true), (true, true)] {
        let (mut app, script, ctx) = app_with_script();
        let (tx, rx) = channel();
        app.agent_chat.tools_rx = Some(rx);
        app.preferences.ai_permissions = agents::Mode::All;
        app.preferences.agent_shared_session = shared;
        app.preferences.agent_follow_opened_tabs = follow;
        app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
        app.run("file.save_as", json!({"path": first_path})).unwrap();
        let origin_doc = app.session.document_id.clone();

        send(&mut app, &ctx, "open next in a new tab".into());
        let resp = chat_tool(
            &mut app,
            &tx,
            &ctx,
            "engine.execute",
            json!({"command": "doc.open", "params": {"path": next_path, "new_tab": true}, "allow_paths": [&dir]}),
        );
        assert_eq!(resp["ok"], true, "{resp}");
        assert_eq!(app.docs.count(), 2, "shared={shared} follow={follow}");
        assert_eq!(resp["result"]["features"], 1, "the reply still says what opened: {resp}");
        if follow {
            assert_eq!(app.docs.active, 1, "the opened design is shown (shared={shared})");
            assert!(
                resp["result"].get("background").is_none() && resp["result"].get("note").is_none(),
                "a design shown gets the reply it always got (shared={shared}): {resp}"
            );
        } else {
            assert_eq!((app.docs.active, &app.session.document_id), (0, &origin_doc), "the shown design stays shown (shared={shared})");
            assert_eq!(resp["result"]["background"], true, "the reply must say the design opened behind (shared={shared}): {resp}");
            let note = resp["result"]["note"].as_str().unwrap_or_default();
            assert!(
                note.contains("Follow tabs opened by the Assistant")
                    && !note.contains("component.insert_design")
                    && note.contains("inserting a file"),
                "{resp}"
            );
            // What the note says: the turn goes on with the opened design, behind.
            assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(130.0))["ok"], true);
            assert_eq!(app.session.doc.features.len(), 1, "the shown design is untouched (shared={shared})");
            assert_eq!(app.docs.slot(1).unwrap().session.doc.features.len(), 2, "the opened design got the box (shared={shared})");
        }
        ended(&script, "");
        frame(&mut app);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn probe_missing_agents_queues_uncached_entries_and_respects_active_probe() {
    let mut app = app_with_endpoints();
    app.preferences.agents.push(agents::AgentConfig {
        id: "acp-antigravity".into(),
        name: "Google Antigravity".into(),
        kind: agents::Kind::Acp,
        command: "antigravity-acp".into(),
        ..Default::default()
    });
    app.preferences
        .agent_model_cache
        .insert("api-1".into(), vec![agents::CachedAgentModel { id: "m1".into(), name: "m1".into(), description: String::new() }]);
    app.agent_chat.running_id = "api-2".into();
    app.agent_chat.state = Some(State::Ready);
    app.agent_chat.models = vec![acp::ModelInfo { id: "m".into(), name: "m".into(), description: String::new() }];

    probe_missing_agents(&mut app);
    let queued: Vec<String> = app.agent_chat.pending_model_probes.iter().map(|e| e.id.clone()).collect();
    assert_eq!(queued, vec!["acp-antigravity"], "skips cached api-1 and running api-2 with models");

    // Calling again while pending probes are queued does not overwrite/duplicate them.
    app.preferences.agent_model_cache.clear();
    probe_missing_agents(&mut app);
    assert_eq!(app.agent_chat.pending_model_probes.len(), 1);
}

#[test]
fn config_option_with_id_model_extracts_models_and_excludes_from_config_cache() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "antigravity".into();
    script.report(Event::ConfigOptions(vec![
        acp::ConfigOption {
            id: "model".into(),
            name: "Model".into(),
            description: String::new(),
            category: String::new(),
            current_value: "gemini-2.5-pro".into(),
            options: vec![
                acp::ConfigChoice { value: "gemini-2.5-pro".into(), name: "Gemini 2.5 Pro".into(), description: String::new(), group: None },
                acp::ConfigChoice { value: "claude-sonnet-4".into(), name: "Claude Sonnet 4".into(), description: String::new(), group: None },
            ],
        },
        acp::ConfigOption {
            id: "effort".into(),
            name: "Effort".into(),
            description: String::new(),
            category: "thought_level".into(),
            current_value: "medium".into(),
            options: vec![
                acp::ConfigChoice { value: "medium".into(), name: "Medium".into(), description: String::new(), group: None },
                acp::ConfigChoice { value: "max".into(), name: "Max".into(), description: String::new(), group: None },
            ],
        },
    ]));
    poll(&mut app, &ctx);

    assert_eq!(app.agent_chat.model, "gemini-2.5-pro");
    assert_eq!(app.agent_chat.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["gemini-2.5-pro", "claude-sonnet-4"]);
    assert!(custom_models_accepted(&app));
    assert_eq!(
        app.preferences.agent_model_cache.get("antigravity").map(|ms| ms.iter().map(|m| m.id.as_str()).collect::<Vec<_>>()),
        Some(vec!["gemini-2.5-pro", "claude-sonnet-4"])
    );
    assert_eq!(
        app.preferences.agent_config_cache.get("antigravity").map(|os| os.iter().map(|o| o.id.as_str()).collect::<Vec<_>>()),
        Some(vec!["effort"]),
        "id == model must not be duplicated into non-model config cache"
    );

    set_model(&mut app, "claude-sonnet-4");
    assert!(script.calls().iter().any(|c| c == "set_config_option: model=claude-sonnet-4"), "{:?}", script.calls());
}

#[test]
fn saved_agent_config_values_persist_and_restore_on_connect() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "claude-custom".into();
    app.preferences.agent_config_cache.insert(
        "claude-custom".into(),
        vec![
            acp::ConfigOption {
                id: "mode".into(),
                name: "Session mode".into(),
                description: String::new(),
                category: "mode".into(),
                current_value: "default".into(),
                options: vec![
                    acp::ConfigChoice { value: "default".into(), name: "Default".into(), description: String::new(), group: None },
                    acp::ConfigChoice { value: "bypassPermissions".into(), name: "YOLO".into(), description: String::new(), group: None },
                ],
            },
            acp::ConfigOption {
                id: "effort".into(),
                name: "Effort".into(),
                description: String::new(),
                category: "thought_level".into(),
                current_value: "medium".into(),
                options: vec![
                    acp::ConfigChoice { value: "medium".into(), name: "Medium".into(), description: String::new(), group: None },
                    acp::ConfigChoice { value: "max".into(), name: "Max".into(), description: String::new(), group: None },
                ],
            },
        ],
    );

    // Persisting while disconnected stores both overrides and updates cached current_value.
    app.agent_chat.state = Some(State::Off);
    set_agent_config_option(&mut app, "claude-custom", "mode", "bypassPermissions");
    set_agent_config_option(&mut app, "claude-custom", "effort", "max");
    let effective = effective_config_options(&app, "claude-custom");
    assert_eq!(effective[0].current_value, "bypassPermissions");
    assert_eq!(effective[1].current_value, "max");

    // Reconnecting and receiving the backend's default snapshot restores each saved option in turn.
    app.agent_chat.state = Some(State::Ready);
    let snapshot = vec![
        acp::ConfigOption {
            id: "mode".into(),
            name: "Session mode".into(),
            description: String::new(),
            category: "mode".into(),
            current_value: "default".into(),
            options: vec![
                acp::ConfigChoice { value: "default".into(), name: "Default".into(), description: String::new(), group: None },
                acp::ConfigChoice { value: "bypassPermissions".into(), name: "YOLO".into(), description: String::new(), group: None },
            ],
        },
        acp::ConfigOption {
            id: "effort".into(),
            name: "Effort".into(),
            description: String::new(),
            category: "thought_level".into(),
            current_value: "medium".into(),
            options: vec![
                acp::ConfigChoice { value: "medium".into(), name: "Medium".into(), description: String::new(), group: None },
                acp::ConfigChoice { value: "max".into(), name: "Max".into(), description: String::new(), group: None },
            ],
        },
    ];
    script.report(Event::ConfigOptions(snapshot.clone()));
    poll(&mut app, &ctx);
    assert!(script.calls().iter().any(|c| c == "set_config_option: mode=bypassPermissions"), "{:?}", script.calls());

    let mut second_snap = snapshot;
    second_snap[0].current_value = "bypassPermissions".into();
    script.report(Event::ConfigOptionFinished { id: "mode".into(), result: Ok(second_snap) });
    poll(&mut app, &ctx);
    assert!(script.calls().iter().any(|c| c == "set_config_option: effort=max"), "{:?}", script.calls());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn external_mcp_document_selector_targets_background_tab_without_switching_active_tab() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-bg-doc-selector-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let other_dir = dir.join("outside");
    std::fs::create_dir_all(&other_dir).unwrap();
    let part_path = dir.join("bg_part.solidcraft");
    let out_path = other_dir.join("outside_part.solidcraft");
    save_box_design(&part_path, 40.0);
    save_box_design(&out_path, 60.0);

    let (mut app, _script, ctx) = app_with_script();
    let (mcp_tx, mcp_rx) = channel();
    app.control_rx = Some(mcp_rx);
    app.session.doc_mut().name = "FrontPart".into();
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();

    let mut bg = solidcraft_engine_app::session();
    bg.execute("doc.open", &json!({"path": part_path})).unwrap();
    bg.doc_mut().name = "BackPart".into();
    let bg_doc_id = bg.document_id.clone();
    crate::documents::open_tab_behind(&mut app, bg).unwrap();
    assert_eq!((app.docs.count(), app.docs.active), (2, 0));

    let pump = |app: &mut SolveApp, rx: Receiver<Value>| -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            app.poll_control_jobs(&ctx);
            app.drain_control(&ctx);
            if let Ok(v) = rx.try_recv() {
                return v;
            }
            assert!(std::time::Instant::now() < deadline, "timed out waiting for control reply");
            std::thread::yield_now();
        }
    };

    // Inspect background tab by document_id.
    let inspected = pump(&mut app, ask(&mcp_tx, "document.inspect", json!({"document": bg_doc_id, "measure": false})));
    assert_eq!(inspected["ok"], true, "{inspected}");
    assert_eq!(inspected["result"]["name"], "BackPart");
    let rev = pump(&mut app, ask(&mcp_tx, "document.revision", json!({"document": bg_doc_id})));
    assert_eq!(rev["ok"], true, "{rev}");
    assert_eq!(rev["result"]["document_id"], bg_doc_id);
    assert_eq!(app.docs.active, 0);

    // Mutate background tab by title without switching tabs.
    let mut_step = boxed(80.0);
    let added =
        pump(&mut app, ask(&mcp_tx, "engine.execute", json!({"document": "BackPart", "command": mut_step["command"], "params": mut_step["params"]})));
    assert_eq!(added["ok"], true, "{added}");
    assert_eq!(app.docs.active, 0, "active tab must stay on FrontPart");
    assert_eq!(app.session.doc.features.len(), 1, "FrontPart unchanged");
    assert_eq!(app.docs.slot(1).unwrap().session.doc.features.len(), 2, "BackPart updated in background");

    // Batch on background tab by file path.
    let batched = pump(&mut app, ask(&mcp_tx, "engine.batch", json!({"document": part_path, "commands": [boxed(120.0)]})));
    assert_eq!(batched["ok"], true, "{batched}");
    assert_eq!(app.docs.slot(1).unwrap().session.doc.features.len(), 3);
    assert_eq!(app.docs.active, 0);

    // Scoped caller cannot inspect or target a tab outside its allowed paths.
    let mut outside = solidcraft_engine_app::session();
    outside.execute("doc.open", &json!({"path": out_path})).unwrap();
    let out_doc_id = outside.document_id.clone();
    crate::documents::open_tab_behind(&mut app, outside).unwrap();
    let denied = pump(
        &mut app,
        ask(&mcp_tx, "document.inspect", json!({"document": out_doc_id, "allow_paths": [part_path.parent().unwrap().join("nonexistent")]})),
    );
    assert_eq!(denied["ok"], false, "{denied}");

    // Unknown document returns error without crashing.
    let missing = pump(&mut app, ask(&mcp_tx, "document.inspect", json!({"document": "DoesNotExist"})));
    assert_eq!(missing["ok"], false, "{missing}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn in_app_assistant_document_selector_targets_background_tab_without_switching_active_tab() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-in-app-doc-selector-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let part_path = dir.join("bg_part.solidcraft");
    save_box_design(&part_path, 40.0);

    let (mut app, tools_tx) = app_in_a_turn();
    let ctx = egui::Context::default();
    app.agent_chat.running_kind = Some(agents::Kind::Acp);
    app.preferences.agent_allowed_paths = vec![dir.to_string_lossy().into_owned()];
    app.session.doc_mut().name = "FrontPart".into();
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();

    let mut bg = solidcraft_engine_app::session();
    bg.execute("doc.open", &json!({"path": part_path})).unwrap();
    bg.doc_mut().name = "BackPart".into();
    let bg_doc_id = bg.document_id.clone();
    crate::documents::open_tab_behind(&mut app, bg).unwrap();
    assert_eq!((app.docs.count(), app.docs.active), (2, 0));

    let pump = |app: &mut SolveApp, rx: Receiver<Value>| -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            pump_tools(app);
            app.poll_control_jobs(&ctx);
            app.drain_control(&ctx);
            if let Ok(v) = rx.try_recv() {
                return v;
            }
            assert!(std::time::Instant::now() < deadline, "timed out waiting for assistant tool reply");
            std::thread::yield_now();
        }
    };

    // Inspect background tab by document_id through the Assistant's own tool channel.
    let inspected = pump(&mut app, ask(&tools_tx, "document.inspect", json!({"document": bg_doc_id, "measure": false})));
    assert_eq!(inspected["ok"], true, "{inspected}");
    assert_eq!(inspected["result"]["name"], "BackPart", "{inspected}");
    assert_eq!(app.docs.active, 0);

    // Execute modeling command on background tab by title without mutating active tab.
    let mut_step = boxed(80.0);
    let added = pump(
        &mut app,
        ask(&tools_tx, "engine.execute", json!({"document": "BackPart", "command": mut_step["command"], "params": mut_step["params"]})),
    );
    assert_eq!(added["ok"], true, "{added}");
    assert_eq!(app.docs.active, 0, "active tab must stay on FrontPart");
    assert_eq!(app.session.doc.features.len(), 1, "FrontPart unchanged");
    assert_eq!(app.docs.slot(1).unwrap().session.doc.features.len(), 2, "BackPart updated in background");

    // Batch on background tab by file path.
    let batched = pump(&mut app, ask(&tools_tx, "engine.batch", json!({"document": part_path, "commands": [boxed(120.0)]})));
    assert_eq!(batched["ok"], true, "{batched}");
    assert_eq!(app.docs.slot(1).unwrap().session.doc.features.len(), 3);
    assert_eq!(app.session.doc.features.len(), 1, "FrontPart still unchanged");
    assert_eq!(app.docs.active, 0);

    // Unknown document returns an error without running on the active tab.
    let missing = pump(
        &mut app,
        ask(&tools_tx, "engine.execute", json!({"document": "DoesNotExist", "command": mut_step["command"], "params": mut_step["params"]})),
    );
    assert_eq!(missing["ok"], false, "{missing}");
    assert_eq!(app.session.doc.features.len(), 1, "FrontPart must not receive misrouted write");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn linked_assembly_hierarchy_reservation_protects_open_linked_tabs() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-linked-hierarchy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let plate_path = dir.join("plate.solidcraft");
    let assy_path = dir.join("assembly.solidcraft");
    save_box_design(&plate_path, 30.0);

    let mut assy = solidcraft_engine_app::session();
    assy.execute("component.insert_design", &json!({"path": plate_path})).unwrap();
    let assy_feature_id = assy.doc.features.first().expect("insert_design adds a timeline feature").id;
    assy.doc_mut().name = "MasterAssy".into();
    assy.execute("file.save_as", &json!({"path": assy_path})).unwrap();
    let assy_doc_id = assy.document_id.clone();

    let (mut app, _script, ctx) = app_with_script();
    let (mcp_tx, mcp_rx) = channel();
    app.control_rx = Some(mcp_rx);
    app.session = assy;

    let mut plate = solidcraft_engine_app::session();
    plate.execute("doc.open", &json!({"path": plate_path})).unwrap();
    plate.doc_mut().name = "ChildPlate".into();
    crate::documents::open_tab(&mut app, plate).unwrap();
    assert_eq!((app.docs.count(), app.docs.active), (2, 1));

    // User opens an interactive sketch in ChildPlate (active tab 1).
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    assert!(app.session.active_sketch.is_some());

    let pump = |app: &mut SolveApp, rx: Receiver<Value>| -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            app.poll_control_jobs(&ctx);
            app.drain_control(&ctx);
            if let Ok(v) = rx.try_recv() {
                return v;
            }
            assert!(std::time::Instant::now() < deadline, "timed out waiting for control reply");
            std::thread::yield_now();
        }
    };

    // Mutating linked parent MasterAssy over MCP while ChildPlate has an active sketch is prevented.
    let mut_step = boxed(50.0);
    let refused = pump(
        &mut app,
        ask(&mcp_tx, "engine.execute", json!({"document": assy_doc_id, "command": mut_step["command"], "params": mut_step["params"]})),
    );
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(refused["error"].as_str().unwrap_or_default().contains("Linked design"), "{refused}");

    // Read-only inspection of MasterAssy still succeeds while reserved (including #35341:
    // `timeline.inspect` and the other pure record-read engine commands).
    let read_ok = pump(&mut app, ask(&mcp_tx, "document.inspect", json!({"document": assy_doc_id, "measure": false})));
    assert_eq!(read_ok["ok"], true, "{read_ok}");
    for (command, params) in [
        ("timeline.inspect", json!({"feature": assy_feature_id})),
        ("parameters.list", json!({})),
        ("material.inspect", json!({"material": "Steel"})),
        ("browser.find", json!({"text": "plate"})),
        ("model.body_features", json!({})),
        ("model.threads", json!({})),
    ] {
        let ok = pump(&mut app, ask(&mcp_tx, "engine.execute", json!({"document": assy_doc_id, "command": command, "params": params})));
        assert_eq!(ok["ok"], true, "{command}: {ok}");
    }

    // Finish the sketch; MasterAssy is now unreserved and mutating succeeds.
    app.run("sketch.finish", json!({})).unwrap();
    let after = pump(
        &mut app,
        ask(&mcp_tx, "engine.execute", json!({"document": assy_doc_id, "command": mut_step["command"], "params": mut_step["params"]})),
    );
    assert_eq!(after["ok"], true, "{after}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn linked_hierarchy_reservation_allows_checkpoints_in_foreground_and_background() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-linked-checkpoint-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let plate_path = dir.join("plate.solidcraft");
    let assy_path = dir.join("assembly.solidcraft");
    save_box_design(&plate_path, 30.0);

    let mut assy = solidcraft_engine_app::session();
    assy.execute("component.insert_design", &json!({"path": plate_path})).unwrap();
    assy.doc_mut().name = "MasterAssy".into();
    assy.execute("file.save_as", &json!({"path": assy_path})).unwrap();
    let assy_doc_id = assy.document_id.clone();

    let (mut app, _script, ctx) = app_with_script();
    let (mcp_tx, mcp_rx) = channel();
    app.control_rx = Some(mcp_rx);
    app.session = assy;

    let mut plate = solidcraft_engine_app::session();
    plate.execute("doc.open", &json!({"path": plate_path})).unwrap();
    plate.doc_mut().name = "ChildPlate".into();
    crate::documents::open_tab(&mut app, plate).unwrap();
    assert_eq!((app.docs.count(), app.docs.active), (2, 1));

    // User opens an interactive sketch in ChildPlate (tab 1), reserving linked MasterAssy (tab 0).
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    assert!(app.session.active_sketch.is_some());

    // Checkpoint commands remain classified as non-read-only (they mutate this tab's session).
    let (ckpt_req, _) = ControlRequest::new("engine.execute", json!({"command": "edit.checkpoint", "params": {}}));
    let (restore_req, _) = ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": 0}}));
    assert!(!crate::control_job::is_read_only_request(&ckpt_req));
    assert!(!crate::control_job::is_read_only_request(&restore_req));

    // A batch mixing edit.restore_checkpoint with a mutating command stays guarded.
    let (batch_req, _) = ControlRequest::new(
        "engine.batch",
        json!({"commands": [{"command": "edit.checkpoint", "params": {}}, boxed(50.0), {"command": "edit.restore_checkpoint", "params": {"checkpoint": 0}}]}),
    );
    assert!(SolveApp::is_mutating_existing_tab(&batch_req));

    let pump = |app: &mut SolveApp, rx: Receiver<Value>| -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            app.poll_control_jobs(&ctx);
            app.drain_control(&ctx);
            if let Ok(v) = rx.try_recv() {
                return v;
            }
            assert!(std::time::Instant::now() < deadline, "timed out waiting for control reply");
            std::thread::yield_now();
        }
    };

    let mut_step = boxed(50.0);
    let initial_features = app.docs.slot(0).unwrap().session.doc.features.len();

    // Seed a checkpoint and an extra edit in background MasterAssy before testing rollback.
    let bg_ckpt = app.docs.slot_mut(0).unwrap().session.execute("edit.checkpoint", &json!({})).unwrap()["checkpoint"].as_u64().unwrap();
    app.docs.slot_mut(0).unwrap().session.execute("solid.box", &mut_step["params"]).unwrap();
    assert_eq!(app.docs.slot(0).unwrap().session.doc.features.len(), initial_features + 1);

    // Background path: normal mutating command and batch remain refused while ChildPlate has an active sketch.
    let refused_bg = pump(
        &mut app,
        ask(&mcp_tx, "engine.execute", json!({"document": assy_doc_id, "command": mut_step["command"], "params": mut_step["params"]})),
    );
    assert_eq!(refused_bg["ok"], false, "{refused_bg}");
    assert!(refused_bg["error"].as_str().unwrap_or_default().contains("Linked design"), "{refused_bg}");
    let refused_batch_bg = pump(
        &mut app,
        ask(
            &mcp_tx,
            "engine.batch",
            json!({
                "document": assy_doc_id,
                "commands": [
                    {"command": "edit.checkpoint", "params": {}},
                    mut_step.clone(),
                    {"command": "edit.restore_checkpoint", "params": {"checkpoint": bg_ckpt}},
                ]
            }),
        ),
    );
    assert_eq!(refused_batch_bg["ok"], false, "{refused_batch_bg}");
    assert!(refused_batch_bg["error"].as_str().unwrap_or_default().contains("Linked design"), "{refused_batch_bg}");

    // Background path: edit.checkpoint (uppercase) succeeds while reserved.
    let bg_ckpt_upper = pump(&mut app, ask(&mcp_tx, "engine.execute", json!({"document": assy_doc_id, "command": "EDIT.CHECKPOINT", "params": {}})));
    assert_eq!(bg_ckpt_upper["ok"], true, "{bg_ckpt_upper}");
    assert!(bg_ckpt_upper["result"]["checkpoint"].as_u64().is_some(), "{bg_ckpt_upper}");

    // Background path: edit.restore_checkpoint (uppercase) succeeds and restores MasterAssy cleanly.
    let bg_restored = pump(
        &mut app,
        ask(&mcp_tx, "engine.execute", json!({"document": assy_doc_id, "command": "EDIT.RESTORE_CHECKPOINT", "params": {"checkpoint": bg_ckpt}})),
    );
    assert_eq!(bg_restored["ok"], true, "{bg_restored}");
    assert_eq!(bg_restored["result"]["restored"], true, "{bg_restored}");
    assert_eq!(app.docs.slot(0).unwrap().session.doc.features.len(), initial_features);

    // Background drain queue: a mutating command queued behind edit.restore_checkpoint in the same frame is still refused.
    let queued_ckpt = app.docs.slot_mut(0).unwrap().session.execute("edit.checkpoint", &json!({})).unwrap()["checkpoint"].as_u64().unwrap();
    app.docs.slot_mut(0).unwrap().session.execute("solid.box", &mut_step["params"]).unwrap();
    assert_eq!(app.docs.slot(0).unwrap().session.doc.features.len(), initial_features + 1);
    let (queued_restore, queued_restore_rx) =
        ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": queued_ckpt}}));
    let (queued_box, queued_box_rx) = ControlRequest::new("engine.execute", json!({"command": mut_step["command"], "params": mut_step["params"]}));
    {
        let held = &mut app.docs.slot_mut(0).unwrap().jobs.chat_jobs.held;
        held.push_back(queued_restore);
        held.push_back(queued_box);
    }
    let queued_restore_reply = pump(&mut app, queued_restore_rx);
    let queued_box_reply = pump(&mut app, queued_box_rx);
    assert_eq!(queued_restore_reply["ok"], true, "{queued_restore_reply}");
    assert_eq!(queued_restore_reply["result"]["restored"], true, "{queued_restore_reply}");
    assert_eq!(queued_box_reply["ok"], false, "{queued_box_reply}");
    assert!(queued_box_reply["error"].as_str().unwrap_or_default().contains("Linked design"), "{queued_box_reply}");
    assert_eq!(app.docs.slot(0).unwrap().session.doc.features.len(), initial_features);

    // Foreground path: switch to MasterAssy (tab 0) while linked background ChildPlate (tab 1) keeps its active sketch.
    crate::documents::switch(&mut app, 0);
    assert_eq!(app.docs.active, 0);
    assert!(app.docs.slot(1).unwrap().session.active_sketch.is_some());

    let fg_ckpt = app.session.execute("edit.checkpoint", &json!({})).unwrap()["checkpoint"].as_u64().unwrap();
    app.session.execute("solid.box", &mut_step["params"]).unwrap();
    assert_eq!(app.session.doc.features.len(), initial_features + 1);

    // Foreground path: normal mutating command and batch remain refused while ChildPlate has an active sketch.
    let refused_fg = pump(&mut app, ask(&mcp_tx, "engine.execute", mut_step.clone()));
    assert_eq!(refused_fg["ok"], false, "{refused_fg}");
    assert!(refused_fg["error"].as_str().unwrap_or_default().contains("Linked design"), "{refused_fg}");
    let refused_batch_fg = pump(
        &mut app,
        ask(
            &mcp_tx,
            "engine.batch",
            json!({
                "commands": [
                    {"command": "edit.checkpoint", "params": {}},
                    mut_step,
                    {"command": "edit.restore_checkpoint", "params": {"checkpoint": fg_ckpt}},
                ]
            }),
        ),
    );
    assert_eq!(refused_batch_fg["ok"], false, "{refused_batch_fg}");
    assert!(refused_batch_fg["error"].as_str().unwrap_or_default().contains("Linked design"), "{refused_batch_fg}");

    // Foreground path: edit.checkpoint (uppercase) succeeds while reserved.
    let fg_ckpt_upper = pump(&mut app, ask(&mcp_tx, "engine.execute", json!({"command": "EDIT.CHECKPOINT", "params": {}})));
    assert_eq!(fg_ckpt_upper["ok"], true, "{fg_ckpt_upper}");
    assert!(fg_ckpt_upper["result"]["checkpoint"].as_u64().is_some(), "{fg_ckpt_upper}");

    // Foreground path: edit.restore_checkpoint (uppercase) succeeds and restores MasterAssy cleanly.
    let fg_restored =
        pump(&mut app, ask(&mcp_tx, "engine.execute", json!({"command": "EDIT.RESTORE_CHECKPOINT", "params": {"checkpoint": fg_ckpt}})));
    assert_eq!(fg_restored["ok"], true, "{fg_restored}");
    assert_eq!(fg_restored["result"]["restored"], true, "{fg_restored}");
    assert_eq!(app.session.doc.features.len(), initial_features);

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn background_restore_checkpoint_recomputes_linked_reservation_next_frame() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-linked-checkpoint-relink-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let plate_path = dir.join("plate.solidcraft");
    let assy_path = dir.join("assembly.solidcraft");
    save_box_design(&plate_path, 30.0);
    let plate_path_str = plate_path.to_string_lossy().into_owned();

    let mut assy = solidcraft_engine_app::session();
    assy.execute("component.insert_design", &json!({"path": plate_path})).unwrap();
    assy.doc_mut().name = "MasterAssy".into();
    assy.execute("file.save_as", &json!({"path": assy_path})).unwrap();
    let linked_features = assy.doc.features.len();
    assert!(solidcraft_engine::session_uses_file(&assy, &plate_path_str));
    // Take checkpoint C0 while linked to plate.solidcraft, then remove the link with undo.
    let relink_ckpt = assy.execute("edit.checkpoint", &json!({})).unwrap()["checkpoint"].as_u64().unwrap();
    assy.execute("edit.undo", &json!({})).unwrap();
    assert!(!solidcraft_engine::session_uses_file(&assy, &plate_path_str));

    let (mut app, _script, ctx) = app_with_script();
    app.session = assy;

    let mut plate = solidcraft_engine_app::session();
    plate.execute("doc.open", &json!({"path": plate_path})).unwrap();
    plate.doc_mut().name = "ChildPlate".into();
    crate::documents::open_tab(&mut app, plate).unwrap();
    assert_eq!((app.docs.count(), app.docs.active), (2, 1));

    // User opens an interactive sketch in ChildPlate (active tab 1). MasterAssy (slot 0) is currently unlinked.
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    assert!(app.session.active_sketch.is_some());
    assert!(crate::documents::linked_hierarchy_reserved(&app, app.docs.slot(0).unwrap().tab, None).is_none());

    let mut_step = boxed(50.0);
    let (restore_req, restore_rx) =
        ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": relink_ckpt}}));
    let (box_req, box_rx) = ControlRequest::new("engine.execute", json!({"command": mut_step["command"], "params": mut_step["params"]}));
    {
        let held = &mut app.docs.slot_mut(0).unwrap().jobs.chat_jobs.held;
        held.push_back(restore_req);
        held.push_back(box_req);
    }

    // Frame 1: restore runs and brings back the link, then stops draining so stale reservations are never reused.
    app.drain_background_chat_jobs(&ctx);
    let restored = restore_rx.try_recv().expect("restore_checkpoint replies on frame 1");
    assert_eq!(restored["ok"], true, "{restored}");
    assert_eq!(restored["result"]["restored"], true, "{restored}");
    assert!(solidcraft_engine::session_uses_file(&app.docs.slot(0).unwrap().session, &plate_path_str));
    assert_eq!(app.docs.slot(0).unwrap().session.doc.features.len(), linked_features);
    assert!(matches!(box_rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)), "queued solid.box must not run on the same frame");
    assert_eq!(app.docs.slot(0).unwrap().jobs.chat_jobs.held.len(), 1);

    // Frame 2: reservations are recomputed against the restored link, so solid.box is refused.
    app.drain_background_chat_jobs(&ctx);
    let refused = box_rx.try_recv().expect("queued solid.box is answered on frame 2");
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(refused["error"].as_str().unwrap_or_default().contains("Linked design"), "{refused}");
    assert!(app.docs.slot(0).unwrap().jobs.chat_jobs.held.is_empty());
    assert_eq!(app.docs.slot(0).unwrap().session.doc.features.len(), linked_features);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn visible_models_switches_active_session_on_restore_and_settings_sync() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "antigravity".into();
    let model_option = |current: &str| acp::ConfigOption {
        id: "model".into(),
        name: "Model".into(),
        description: String::new(),
        category: "model".into(),
        current_value: current.into(),
        options: vec![
            acp::ConfigChoice { value: "carbon".into(), name: "Carbon".into(), description: String::new(), group: None },
            acp::ConfigChoice { value: "hydrogen".into(), name: "Hydrogen".into(), description: String::new(), group: None },
            acp::ConfigChoice { value: "neon".into(), name: "Neon".into(), description: String::new(), group: None },
        ],
    };

    // Restricting visible models to `neon` before connect switches away from the default `carbon`.
    app.preferences.agent_visible_models.insert("antigravity".into(), vec!["neon".into()]);
    script.report(Event::ConfigOptions(vec![model_option("carbon")]));
    script.report(Event::Ready { agent: "scripted".into(), images: false });
    poll(&mut app, &ctx);
    assert!(script.calls().iter().any(|c| c == "set_config_option: model=neon"), "expected auto-switch to allowed model: {:?}", script.calls());

    // Confirm the switch to `neon` and broaden visible models while keeping `neon` allowed -> stays on `neon`.
    script.report(Event::ConfigOptionFinished { id: "model".into(), result: Ok(vec![model_option("neon")]) });
    poll(&mut app, &ctx);
    let calls_before = script.calls().len();
    app.preferences.agent_visible_models.insert("antigravity".into(), vec!["carbon".into(), "neon".into()]);
    sync_visible_model_selection(&mut app, "antigravity");
    assert_eq!(script.calls().len(), calls_before, "already-allowed active model must not switch");

    // Switching visible models away from `neon` does not interrupt an active turn (`Busy`),
    // then applies once `Ready`.
    app.preferences.agent_visible_models.insert("antigravity".into(), vec!["hydrogen".into()]);
    app.agent_chat.state = Some(State::Busy);
    sync_visible_model_selection(&mut app, "antigravity");
    assert_eq!(script.calls().len(), calls_before, "must not switch mid-turn while Busy");

    app.agent_chat.state = Some(State::Ready);
    sync_visible_model_selection(&mut app, "antigravity");
    assert!(
        script.calls().iter().skip(calls_before).any(|c| c == "set_config_option: model=hydrogen"),
        "expected immediate switch to first allowed model when Ready: {:?}",
        script.calls()
    );

    // Confirm hydrogen, then narrow visibility while a config request is pending (`config_pending`);
    // reconciliation runs as soon as `ConfigOptionFinished` clears `config_pending`.
    script.report(Event::ConfigOptionFinished { id: "model".into(), result: Ok(vec![model_option("hydrogen")]) });
    poll(&mut app, &ctx);
    let calls_pending = script.calls().len();
    app.agent_chat.config_pending = true;
    app.preferences.agent_visible_models.insert("antigravity".into(), vec!["neon".into()]);
    sync_visible_model_selection(&mut app, "antigravity");
    assert_eq!(script.calls().len(), calls_pending, "must wait while config_pending is true");
    script.report(Event::ConfigOptionFinished { id: "other".into(), result: Ok(vec![model_option("hydrogen")]) });
    poll(&mut app, &ctx);
    assert!(
        script.calls().iter().skip(calls_pending).any(|c| c == "set_config_option: model=neon"),
        "expected reconciliation after ConfigOptionFinished clears config_pending: {:?}",
        script.calls()
    );

    // In legacy mode, late `Event::Models` listing must also reconcile a hidden active model.
    app.agent_chat.config_pending = false;
    app.agent_chat.config_options = None;
    app.agent_chat.model = "carbon".into();
    let calls_legacy = script.calls().len();
    script.report(Event::Models {
        available: vec![
            acp::ModelInfo { id: "carbon".into(), name: "Carbon".into(), description: String::new() },
            acp::ModelInfo { id: "neon".into(), name: "Neon".into(), description: String::new() },
        ],
        current: "carbon".into(),
    });
    poll(&mut app, &ctx);
    assert!(
        script.calls().iter().skip(calls_legacy).any(|c| c == "set_model: neon"),
        "expected legacy Models arrival to switch off hidden active model: {:?}",
        script.calls()
    );
}

#[test]
fn background_tab_releases_kernel_forms_only_after_assistant_turn_and_jobs_finish() {
    // 1. Per-tab session: switching away during an active turn keeps forms; `poll` releases them
    //    when the background turn ends.
    let (mut app, script, ctx) = app_with_script();
    app.preferences.agent_shared_session = false;
    app.home.open = false;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    assert!(app.session.model.state().bodies[0].body.holds_kernel_form());

    send(&mut app, &ctx, "keep working".into());
    crate::documents::open_tab(&mut app, solidcraft_engine::Session::default()).unwrap();
    app.run("solid.box", boxed(20.0)["params"].clone()).unwrap();
    assert!(app.docs.slot(0).unwrap().session.model.state().bodies[0].body.holds_kernel_form(), "active background turn prevents release on switch");
    assert!(app.session.model.state().bodies[0].body.holds_kernel_form());

    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(
        app.docs.slot(0).unwrap().session.model.state().bodies.iter().all(|b| !b.body.holds_kernel_form()),
        "background tab forms are released once per-tab turn ends"
    );
    assert!(app.session.model.state().bodies[0].body.holds_kernel_form(), "active tab forms must stay intact");

    // 2. Shared session: switching away while a turn targets tab 0 keeps tab 0's forms until
    //    `poll` receives `TurnEnded`.
    let (mut app, script, ctx) = app_with_script();
    app.preferences.agent_shared_session = true;
    app.home.open = false;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    send(&mut app, &ctx, "shared turn".into());
    crate::documents::open_tab(&mut app, solidcraft_engine::Session::default()).unwrap();
    app.run("solid.box", boxed(20.0)["params"].clone()).unwrap();
    assert!(app.docs.slot(0).unwrap().session.model.state().bodies[0].body.holds_kernel_form(), "busy shared turn keeps forms on switch");

    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(
        app.docs.slot(0).unwrap().session.model.state().bodies.iter().all(|b| !b.body.holds_kernel_form()),
        "background tab forms are released once shared turn ends"
    );
    assert!(app.session.model.state().bodies[0].body.holds_kernel_form(), "active tab forms must stay intact");

    // 3. Background job outliving the turn: forms stay held until BOTH the turn and the job finish.
    let (mut app, script, ctx) = app_with_script();
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    app.preferences.agent_shared_session = false;
    app.preferences.ai_permissions = agents::Mode::All;
    app.apply_off_thread = Some(std::time::Duration::ZERO);
    app.preferences.agent_off_thread = true;
    app.home.open = false;
    app.run("solid.box", boxed(0.0)["params"].clone()).unwrap();

    send(&mut app, &ctx, "add second box".into());
    crate::documents::open_tab(&mut app, solidcraft_engine::Session::default()).unwrap();
    app.run("solid.box", boxed(40.0)["params"].clone()).unwrap();

    let reply = ask(&tx, "engine.execute", boxed(20.0));
    frame(&mut app);
    assert!(app.docs.slot(0).unwrap().jobs.chat_jobs.job.is_some(), "off-thread job should be queued in background slot");

    // End the turn while the background job is still in flight.
    ended(&script, "");
    poll(&mut app, &ctx);
    assert!(!app.docs.slot(0).unwrap().agent_chat.has_active_turn());
    assert!(app.docs.slot(0).unwrap().jobs.chat_jobs.job.is_some());
    assert!(
        app.docs.slot(0).unwrap().session.model.state().bodies[0].body.holds_kernel_form(),
        "forms must not release while background job is still active"
    );

    // Finish the background job via `poll_control_jobs`; now tab 0 is idle and releases forms.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let done = loop {
        if let Ok(v) = reply.try_recv() {
            break v;
        }
        app.poll_control_jobs(&ctx);
        assert!(std::time::Instant::now() < deadline, "background job did not finish");
        std::thread::yield_now();
    };
    assert_eq!(done["ok"], false, "ending the turn cancels its in-flight chat job: {done}");
    assert!(app.docs.slot(0).unwrap().jobs.is_idle());
    assert!(
        app.docs.slot(0).unwrap().session.model.state().bodies.iter().all(|b| !b.body.holds_kernel_form()),
        "background tab forms are released once the last background job completes"
    );
    assert!(app.session.model.state().bodies[0].body.holds_kernel_form(), "active tab forms must never be released");
}

#[test]
fn format_usage_reflects_claude_auto_compact_window_and_keeps_model_window_in_tooltip() {
    let uncapped = backend::Usage { input_tokens: Some(570_000), output_tokens: None, context_window: Some(1_000_000), compact_window: None };
    let (short, tip) = panel::format_usage(uncapped);
    assert_eq!(short, "570k / 1M (57%)");
    assert!(tip.contains("Context window: 1000000"), "{tip}");

    let capped = backend::Usage { compact_window: Some(600_000), ..uncapped };
    let (short, tip) = panel::format_usage(capped);
    assert_eq!(short, "570k / 600k (95%)");
    assert!(tip.contains("Auto-compact window: 600000"), "{tip}");
    assert!(tip.contains("Model context window: 1000000"), "{tip}");

    // A compact window larger than or equal to the model's context window is ignored.
    let smaller_model =
        backend::Usage { input_tokens: Some(100_000), output_tokens: None, context_window: Some(200_000), compact_window: Some(600_000) };
    let (short, tip) = panel::format_usage(smaller_model);
    assert_eq!(short, "100k / 200k (50%)");
    assert!(tip.contains("Context window: 200000"), "{tip}");
}

#[test]
fn persistence_round_trip_on_reopen_clears_file_read_permissions_and_keeps_draft() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-persist-reopen-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let design_path = dir.join("opener-v1.sc").to_string_lossy().into_owned();

    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(dir.join("store"));
    app.session.path = Some(design_path.clone());
    app.agent_chat.agent_id = Some("antigravity".into());
    app.agent_chat.model = "gemini-4-neon".into();
    app.agent_chat.push(Item::User {
        text: "Design a jar opener for my mom".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: vec!["brief.txt".into()],
        quotes: Vec::new(),
    });
    app.agent_chat.push(Item::Agent { thought: false, text: "Sure, let's sketch the handle.".into() });
    app.agent_chat.input = "Make the grip 28mm wide".into();
    app.agent_chat.pending.push(Pending {
        text: "Also add fillets".into(),
        image: false,
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
        request: None,
        from_control: false,
        control_tab: None,
    });
    app.agent_chat.by_path.push(dir.join("secret.txt"));

    flush_all_chats(&mut app);

    // Reopen the design in a fresh app instance (e.g. after closing or updating SolidCraft).
    let mut reopened = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    reopened.agent_chat.store_root = Some(dir.join("store"));
    reopened.session.path = Some(design_path.clone());
    restore_for_path(&mut reopened, &design_path);

    assert_eq!(reopened.agent_chat.items.len(), 2);
    assert_eq!(reopened.agent_chat.input, "Make the grip 28mm wide");
    assert_eq!(reopened.agent_chat.pending.len(), 1);
    assert!(reopened.agent_chat.stopped, "restored queued messages wait for explicit Send");
    assert_eq!(reopened.agent_chat.agent_id.as_deref(), Some("antigravity"));
    assert_eq!(reopened.agent_chat.model, "gemini-4-neon");
    assert!(reopened.agent_chat.by_path.is_empty(), "restored chats must never bring back file-read access (#16458)");
    assert!(reopened.agent_chat.restored_from_store);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_save_as_copies_active_chat_and_preserves_original_and_archives() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-persist-saveas-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let v1 = dir.join("opener-v1.sc").to_string_lossy().into_owned();
    let v2 = dir.join("opener-v2.sc").to_string_lossy().into_owned();

    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(dir.join("store"));
    app.session.path = Some(v1.clone());
    app.agent_chat.push(Item::User {
        text: "First prototype chat".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    // Starting a new chat archives the first one on v1.
    new_chat(&mut app);
    assert!(app.agent_chat.items.is_empty());

    app.agent_chat.push(Item::User {
        text: "Second prototype chat".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    let doc_id = app.session.document_id.clone();
    app.session.path = Some(v2.clone());
    on_design_saved(&mut app, &doc_id, Some(&v2), Some(&v1));

    let store = store::Store::new(dir.join("store"));
    let k1 = store::StoreKey::design(&v1).unwrap();
    let k2 = store::StoreKey::design(&v2).unwrap();
    assert_eq!(store.list_archives(&k1).len(), 1, "v1 keeps its archived chat");
    assert!(store.list_archives(&k2).is_empty(), "Save As does not duplicate archived history onto v2");
    assert_eq!(store.load_active(&k1).unwrap().unwrap().items.len(), 1, "v1 retains its active chat");
    assert_eq!(store.load_active(&k2).unwrap().unwrap().items.len(), 1, "v2 receives a copy of the active chat");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_history_switch_archives_current_and_deletes_selected() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-persist-history-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("part.sc").to_string_lossy().into_owned();

    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(dir.join("store"));
    app.session.path = Some(path.clone());
    app.agent_chat.push(Item::User {
        text: "Chat one".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    new_chat(&mut app);

    app.agent_chat.push(Item::User {
        text: "Chat two".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    persist_active_now(&mut app);

    request_history(&mut app);
    assert!(app.agent_chat.history_open);
    assert_eq!(app.agent_chat.history_entries.len(), 1);
    let first_id = app.agent_chat.history_entries[0].id.clone();

    // Switching back to Chat one archives Chat two automatically so nothing is lost.
    restore_archive(&mut app, &first_id);
    assert!(!app.agent_chat.history_open);
    assert!(matches!(&app.agent_chat.items[..], [Item::User { text, .. }] if text == "Chat one"));
    assert_eq!(app.agent_chat.history_entries.len(), 1);
    assert_eq!(app.agent_chat.history_entries[0].title, "Chat two");

    let second_id = app.agent_chat.history_entries[0].id.clone();
    delete_archive(&mut app, &second_id);
    assert!(app.agent_chat.history_entries.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_unsaved_recovery_promotion_and_shared_session_round_trip() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-persist-unsaved-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");

    // 1. Unsaved tab flushed with a recovery id (e.g. app update / crash restart).
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(store_dir.clone());
    app.agent_chat.push(Item::User {
        text: "Unsaved sketch chat".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    flush_chat_with_key(Some(&store_dir), false, None, Some("rec-old"), &mut app.agent_chat);

    // 2. Recover into a fresh app under a new recovery id, then first-save to a real path.
    let mut recovered_app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    recovered_app.agent_chat.store_root = Some(store_dir.clone());
    let uid = recovered_app.session.uid;
    on_design_recovered(&mut recovered_app, uid, "rec-old", Some("rec-new"));
    assert!(matches!(&recovered_app.agent_chat.items[..], [Item::User { text, .. }] if text == "Unsaved sketch chat"));

    // 3. Shared-session mode saves & restores under the dedicated `shared/` key.
    let mut shared = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    shared.agent_chat.store_root = Some(store_dir.clone());
    shared.preferences.agent_shared_session = true;
    shared.agent_chat.push(Item::User {
        text: "Shared cross-tab chat".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    persist_active_now(&mut shared);

    let mut shared_restarted = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    shared_restarted.agent_chat.store_root = Some(store_dir.clone());
    shared_restarted.preferences.agent_shared_session = true;
    begin(&mut shared_restarted);
    assert!(matches!(&shared_restarted.agent_chat.items[..], [Item::User { text, .. }] if text == "Shared cross-tab chat"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_adopting_saved_design_over_blank_tab_restores_without_wiping_disk() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-adopt-reopen-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let design_path = dir.join("adopted.sc").to_string_lossy().into_owned();

    // Launch 1: save conversation for `adopted.sc`.
    let mut app1 = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app1.agent_chat.store_root = Some(dir.join("store"));
    app1.session.path = Some(design_path.clone());
    app1.agent_chat.push(Item::User {
        text: "Keep me across adopt!".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    persist_active_now(&mut app1);

    // Launch 2: fresh blank startup tab adopts `adopted.sc` via `documents::adopt` + `design_opened`.
    let mut app2 = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app2.agent_chat.store_root = Some(dir.join("store"));
    let mut opened = solidcraft_engine::Session::default();
    opened.path = Some(design_path.clone());
    assert!(crate::documents::adopt(&mut app2, opened));
    crate::documents::design_opened(&mut app2, &design_path);

    assert!(
        matches!(&app2.agent_chat.items[..], [Item::User { text, .. }] if text == "Keep me across adopt!"),
        "adopting a saved design over a blank tab must not wipe its persisted chat: {:?}",
        app2.agent_chat.items
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_unsaved_without_autosaver_archives_promotes_and_clears_draft() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-no-autosave-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");

    // 1. Unsaved tab with no autosaver (`app.autosave == None`) still archives on New chat.
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(store_dir.clone());
    app.agent_chat.push(Item::User {
        text: "Chat before first CAD edit".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    new_chat(&mut app);
    request_history(&mut app);
    assert_eq!(app.agent_chat.history_entries.len(), 1);
    assert_eq!(app.agent_chat.history_entries[0].title, "Chat before first CAD edit");

    // 2. First save promotes the fallback unsaved bucket (including its archives) to the saved design.
    let saved_path = dir.join("promoted.sc").to_string_lossy().into_owned();
    app.session.path = Some(saved_path.clone());
    let doc_id = app.session.document_id.clone();
    on_design_saved(&mut app, &doc_id, Some(&saved_path), None);
    request_history(&mut app);
    assert_eq!(app.agent_chat.history_entries.len(), 1);

    // 3. Draft-only save followed by explicit draft clear removes draft.json on disk.
    app.agent_chat.input = "temporary draft".into();
    persist_active_now(&mut app);
    app.agent_chat.input.clear();
    persist_active_now(&mut app);

    let mut reopened = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    reopened.agent_chat.store_root = Some(store_dir.clone());
    reopened.session.path = Some(saved_path.clone());
    restore_for_path(&mut reopened, &saved_path);
    assert!(reopened.agent_chat.input.is_empty(), "cleared draft must not reappear on reopen");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_restore_archive_retires_outgoing_queued_and_preserves_pending_metadata() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-queue-meta-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let design_path = dir.join("queued.sc").to_string_lossy().into_owned();

    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(dir.join("store"));
    app.session.path = Some(design_path.clone());
    app.agent_chat.push(Item::User {
        text: "Original thread".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    app.agent_chat.pending.push(Pending {
        text: "Follow up on [q1]".into(),
        image: true,
        context: Context {
            items: vec![context::Entry {
                kind: context::Kind::Element,
                label: "Top face".into(),
                detail: "Planar".into(),
                sels: Vec::new(),
                names: vec!["face:1".into()],
                vertex_document: None,
                group: 1,
                cut: None,
                attached: true,
            }],
            omitted: 0,
            groups: vec![(1, "Top face".into())],
        },
        files: Vec::new(),
        quotes: vec![QuotePill { id: 1, label: "q1".into(), full_text: "quoted reply".into() }],
        request: None,
        from_control: false,
        control_tab: None,
    });
    new_chat(&mut app);
    request_history(&mut app);
    let archive_id = app.agent_chat.history_entries[0].id.clone();

    // Simulate an outgoing queued prompt before restoring the archive.
    app.agent_chat.queued = Some(("stale prompt".into(), false, None, Vec::new(), "stale prompt".into()));
    restore_archive(&mut app, &archive_id);

    assert!(app.agent_chat.queued.is_none(), "restoring an archive must retire any outgoing queued prompt");
    assert_eq!(app.agent_chat.pending.len(), 1);
    assert!(app.agent_chat.pending[0].image);
    assert_eq!(app.agent_chat.pending[0].context.items.len(), 1);
    assert_eq!(app.agent_chat.pending[0].context.items[0].label, "Top face");
    assert_eq!(app.agent_chat.pending[0].quotes.len(), 1);
    assert_eq!(app.agent_chat.pending[0].quotes[0].full_text, "quoted reply");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_shared_session_toggle_flushes_old_bucket_before_loading_new_bucket() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-shared-toggle-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");
    let design_path = dir.join("part.sc").to_string_lossy().into_owned();

    // Seed shared bucket with its own conversation.
    let mut seed = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    seed.agent_chat.store_root = Some(store_dir.clone());
    seed.preferences.agent_shared_session = true;
    seed.agent_chat.push(Item::User {
        text: "Shared conversation".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    persist_active_now(&mut seed);

    // Active per-design chat switches to shared mode: per-design chat is flushed first and shared chat loads.
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(store_dir.clone());
    app.session.path = Some(design_path.clone());
    app.agent_chat.push(Item::User {
        text: "Per-design conversation".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    app.preferences.agent_shared_session = true;
    on_shared_session_changed(&mut app, false);
    assert!(matches!(&app.agent_chat.items[..], [Item::User { text, .. }] if text == "Shared conversation"));

    // Toggle back to per-design mode: the per-design conversation reloads intact.
    app.preferences.agent_shared_session = false;
    on_shared_session_changed(&mut app, true);
    assert!(matches!(&app.agent_chat.items[..], [Item::User { text, .. }] if text == "Per-design conversation"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_unsaved_bucket_survives_autosaver_drop_and_close_suppresses_recreation() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-unsaved-drop-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");
    let store = store::Store::new(store_dir.clone());

    // 1. Autosaver `rec-a` starts, chat persists, then autosaver drops on clean undo (`None`).
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(store_dir.clone());
    app.agent_chat.push(Item::User {
        text: "Unsaved conversation".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    let key_a = resolve_unsaved_key(&store, Some("rec-a"), &mut app.agent_chat, true).expect("key a");
    persist_chat(&store, &key_a, &mut app.agent_chat).unwrap();
    assert_eq!(app.agent_chat.fallback_unsaved_id.as_deref(), Some("rec-a"));

    // Clean-design undo drops autosaver -> `fallback_unsaved_id` keeps `rec-a` so New chat archives under it.
    new_chat(&mut app);
    request_history(&mut app);
    assert_eq!(app.agent_chat.history_entries.len(), 1);
    assert_eq!(app.agent_chat.history_entries[0].title, "Unsaved conversation");

    // Later autosaver `rec-b` seamlessly migrates `rec-a` archives to `rec-b`.
    let key_b = resolve_unsaved_key(&store, Some("rec-b"), &mut app.agent_chat, true).expect("key b");
    assert_eq!(store.list_archives(&key_b).len(), 1);

    // 2. Closing a tab suppresses outgoing flush so `persist_active_now` does not recreate unsaved storage,
    //    and resetting for a replacement design clears `discarding_for_close` so new chats still persist.
    app.agent_chat.input = "closing draft".into();
    let active = app.docs.active;
    on_tab_closing(&mut app, active, false);
    assert!(app.agent_chat.discarding_for_close);
    persist_active_now(&mut app);
    assert!(store.load_active(&key_b).unwrap().is_none());
    reset_empty_in_place(&mut app);
    assert!(!app.agent_chat.discarding_for_close, "replacement design must clear discarding_for_close");

    // 3. History switch discard confirmation triggers only for unarchived draft-only work or attachments.
    let mut c = AgentChat::default();
    assert!(!c.has_unarchived_unsent_work());
    c.input = "unsent draft".into();
    assert!(c.has_unarchived_unsent_work());
    c.items.push(Item::User {
        text: "saved message".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    assert!(!c.has_unarchived_unsent_work(), "transcript-backed draft is preserved inside archive");
    // A queued message with an attached file must still require confirmation even with a transcript.
    c.pending.push(Pending {
        text: "check attached spec".into(),
        image: false,
        context: Context::default(),
        files: vec![attach::Attachment::imported("spec.txt".into())],
        quotes: Vec::new(),
        request: None,
        from_control: false,
        control_tab: None,
    });
    assert!(c.has_unarchived_unsent_work(), "queued file attachment must require history discard confirmation");

    // 4. Toggling shared-session mode on an unsaved tab with a composer draft keeps its unsaved key
    //    and clears the outgoing composer so the destination bucket loads cleanly.
    let mut unsaved_toggle = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    unsaved_toggle.agent_chat.store_root = Some(store_dir.clone());
    unsaved_toggle.agent_chat.push(Item::User {
        text: "Unsaved per-tab message".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    unsaved_toggle.agent_chat.input = "unsaved composer draft".into();
    unsaved_toggle.preferences.agent_shared_session = true;
    on_shared_session_changed(&mut unsaved_toggle, false);
    assert!(unsaved_toggle.agent_chat.input.is_empty(), "outgoing draft must clear when switching buckets");
    assert!(unsaved_toggle.agent_chat.fallback_unsaved_id.is_some(), "unsaved bucket identity must survive shared mode");
    unsaved_toggle.preferences.agent_shared_session = false;
    on_shared_session_changed(&mut unsaved_toggle, true);
    assert!(matches!(&unsaved_toggle.agent_chat.items[..], [Item::User { text, .. }] if text == "Unsaved per-tab message"));
    assert_eq!(unsaved_toggle.agent_chat.input, "unsaved composer draft");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_debounced_save_skips_transcript_during_streaming_and_writes_only_draft() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-debounce-draft-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");
    let design_path = dir.join("stream.sc").to_string_lossy().into_owned();

    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(store_dir.clone());
    app.session.path = Some(design_path.clone());
    app.agent_chat.push(Item::User {
        text: "Initial prompt".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    persist_active_now(&mut app);

    let key = store::StoreKey::design(&design_path).expect("key");
    let active_dir = key.dir(&store_dir).join("active");
    let transcript_path = active_dir.join("transcript.jsonl");
    let transcript_before = std::fs::read(&transcript_path).unwrap();

    // Simulate an active streaming turn pushing incremental events.
    app.agent_chat.start_test_turn(&app.session, None);
    app.agent_chat.push(Item::Agent { thought: false, text: "Streaming chunk...".into() });
    assert!(app.agent_chat.persist_dirty);
    app.agent_chat.last_persisted_at = Some(crate::now_ms() - 5_000.0);

    // Debounced poll during streaming with unchanged draft must not rewrite transcript.jsonl.
    persist_active_debounced(&mut app);
    assert!(app.agent_chat.persist_dirty, "streaming debounced poll must defer full transcript write");
    assert_eq!(std::fs::read(&transcript_path).unwrap(), transcript_before);

    // Typing a draft during streaming updates draft.json only and still leaves transcript.jsonl alone.
    app.agent_chat.input = "follow-up draft while streaming".into();
    app.agent_chat.last_persisted_at = Some(crate::now_ms() - 5_000.0);
    persist_active_debounced(&mut app);
    assert!(app.agent_chat.persist_dirty, "draft-only save must keep transcript dirty until turn end");
    assert_eq!(std::fs::read(&transcript_path).unwrap(), transcript_before);
    let store = store::Store::new(store_dir.clone());
    let loaded = store.load_active(&key).unwrap().unwrap();
    assert_eq!(loaded.draft.input, "follow-up draft while streaming");
    assert_eq!(loaded.items.len(), 1, "streaming item not written until turn ends");

    // Ending the turn and flushing writes the completed transcript once.
    app.agent_chat.turn = None;
    persist_active_now(&mut app);
    assert!(!app.agent_chat.persist_dirty);
    let loaded = store.load_active(&key).unwrap().unwrap();
    assert_eq!(loaded.items.len(), 2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_failed_save_backs_off_instead_of_retrying_every_frame() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-fail-backoff-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // A regular file in place of the store root makes directory creation fail deterministically on every OS.
    let blocked_root = dir.join("not-a-dir");
    std::fs::write(&blocked_root, b"blocked").unwrap();
    let design_path = dir.join("blocked.sc").to_string_lossy().into_owned();

    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(blocked_root.clone());
    app.session.path = Some(design_path.clone());
    app.agent_chat.push(Item::User {
        text: "Prompt on unwritable disk".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });

    persist_active_debounced(&mut app);
    assert_eq!(app.agent_chat.persist_failures, 1);
    assert!(app.agent_chat.last_persisted_at.is_some());
    assert_eq!(persist_backoff_ms(&app.agent_chat), 3_000.0);

    // Subsequent frame inside the backoff window must not retry.
    persist_active_debounced(&mut app);
    assert_eq!(app.agent_chat.persist_failures, 1, "must not retry on every frame after failure");

    // Once the backoff window elapses, a second failure doubles the backoff.
    app.agent_chat.last_persisted_at = Some(crate::now_ms() - 4_000.0);
    persist_active_debounced(&mut app);
    assert_eq!(app.agent_chat.persist_failures, 2);
    assert_eq!(persist_backoff_ms(&app.agent_chat), 6_000.0);

    // Restoring a writable store lets the next retry succeed and resets backoff to zero.
    std::fs::remove_file(&blocked_root).unwrap();
    app.agent_chat.last_persisted_at = Some(crate::now_ms() - 7_000.0);
    persist_active_debounced(&mut app);
    assert_eq!(app.agent_chat.persist_failures, 0);
    assert!(!app.agent_chat.persist_dirty);
    assert_eq!(persist_backoff_ms(&app.agent_chat), PERSIST_DEBOUNCE_MS);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_following_chat_opening_design_archives_designs_existing_chat() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-follow-open-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");
    let bracket_path = dir.join("bracket.sc").to_string_lossy().into_owned();

    // Pre-populate `bracket.sc` with its own saved chat.
    {
        let mut setup = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        setup.agent_chat.store_root = Some(store_dir.clone());
        setup.session.path = Some(bracket_path.clone());
        setup.agent_chat.push(Item::User {
            text: "Bracket original chat".into(),
            image: false,
            pictures: Vec::new(),
            context: Context::default(),
            files: Vec::new(),
            quotes: Vec::new(),
        });
        persist_active_now(&mut setup);
    }

    // Assistant conversation follows into `bracket.sc`: `restore_for_path` keeps the active
    // conversation because it is non-empty, and saving must archive `bracket.sc`'s prior chat.
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(store_dir.clone());
    app.agent_chat.following_document = true;
    app.agent_chat.push(Item::User {
        text: "Open bracket.sc and make the hole bigger".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    app.session.path = Some(bracket_path.clone());
    restore_for_path(&mut app, &bracket_path);
    assert_eq!(app.agent_chat.items.len(), 1);
    persist_active_now(&mut app);

    let store = store::Store::new(store_dir.clone());
    let key = store::StoreKey::design(&bracket_path).unwrap();
    let archives = store.list_archives(&key);
    assert_eq!(archives.len(), 1, "bracket.sc's original chat must be archived, not lost");
    assert_eq!(archives[0].title, "Bracket original chat");

    // Restoring that archived chat resets the scroll state so it starts cleanly at its own view.
    app.agent_chat.conversation_scroll_id = 42;
    restore_archive(&mut app, &archives[0].id);
    assert_eq!(app.agent_chat.conversation_scroll_id, 0, "restore_archive must reset scroll state");
    assert!(matches!(&app.agent_chat.items[0], Item::User { text, .. } if text == "Bracket original chat"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_second_instance_typing_archives_first_instances_chat() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-two-instances-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");
    let design_path = dir.join("shared.sc").to_string_lossy().into_owned();

    // Instance 1 opens the design and saves a conversation.
    let mut inst1 = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    inst1.agent_chat.store_root = Some(store_dir.clone());
    inst1.session.path = Some(design_path.clone());
    inst1.agent_chat.push(Item::User {
        text: "Instance 1 conversation".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    persist_active_now(&mut inst1);

    // Instance 2 had the same design open with a different conversation id and types a letter.
    let mut inst2 = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    inst2.agent_chat.store_root = Some(store_dir.clone());
    inst2.session.path = Some(design_path.clone());
    inst2.agent_chat.conv_id = "conv-instance-2".into();
    inst2.agent_chat.has_saved_on_disk = true;
    inst2.agent_chat.input = "a".into();
    persist_active_now(&mut inst2);

    let store = store::Store::new(store_dir.clone());
    let key = store::StoreKey::design(&design_path).unwrap();
    let archives = store.list_archives(&key);
    assert_eq!(archives.len(), 1, "instance 1's saved chat must be archived instead of overwritten");
    assert_eq!(archives[0].title, "Instance 1 conversation");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_empty_meta_json_is_archived_on_typing_or_new_chat() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-empty-meta-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");
    let design_path = dir.join("powercut.sc").to_string_lossy().into_owned();
    let key = store::StoreKey::design(&design_path).unwrap();

    // Save a chat, then empty `meta.json` to simulate a truncated metadata file.
    {
        let mut setup = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        setup.agent_chat.store_root = Some(store_dir.clone());
        setup.session.path = Some(design_path.clone());
        setup.agent_chat.push(Item::User {
            text: "Survives truncated meta.json".into(),
            image: false,
            pictures: Vec::new(),
            context: Context::default(),
            files: Vec::new(),
            quotes: Vec::new(),
        });
        persist_active_now(&mut setup);
    }
    std::fs::write(key.dir(&store_dir).join("active").join("meta.json"), b"").unwrap();

    // Reopen -> `restore_for_path` logs warning and leaves blank chat; typing one letter saves
    // without losing the intact transcript.
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(store_dir.clone());
    app.session.path = Some(design_path.clone());
    restore_for_path(&mut app, &design_path);
    assert!(app.agent_chat.items.is_empty());
    app.agent_chat.input = "x".into();
    persist_active_now(&mut app);

    let store = store::Store::new(store_dir.clone());
    let archives = store.list_archives(&key);
    assert_eq!(archives.len(), 1);
    assert_eq!(archives[0].title, "Survives truncated meta.json");

    // Re-corrupt and verify clicking New chat also preserves rather than deletes.
    restore_archive(&mut app, &archives[0].id);
    std::fs::write(key.dir(&store_dir).join("active").join("meta.json"), b"").unwrap();
    let mut app2 = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app2.agent_chat.store_root = Some(store_dir.clone());
    app2.session.path = Some(design_path.clone());
    restore_for_path(&mut app2, &design_path);
    new_chat(&mut app2);
    let archives2 = store.list_archives(&key);
    assert!(archives2.iter().any(|a| a.title == "Survives truncated meta.json"));

    let _ = std::fs::remove_dir_all(&dir);
}

fn persistence_user_item(text: &str) -> Item {
    Item::User { text: text.into(), image: false, pictures: Vec::new(), context: Context::default(), files: Vec::new(), quotes: Vec::new() }
}

fn persistence_program(root: &std::path::Path, path: Option<&str>) -> SolveApp {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(root.to_path_buf());
    app.session.path = path.map(str::to_owned);
    app.preferences.agent_shared_session = path.is_none();
    restore_for_active(&mut app);
    app
}

fn persistence_transcripts_on_disk(root: &std::path::Path, key: &store::StoreKey) -> String {
    let dir = key.dir(root);
    let mut folders = vec![dir.join("active")];
    if let Ok(entries) = std::fs::read_dir(dir.join("archive")) {
        folders.extend(entries.flatten().map(|e| e.path()));
    }
    folders.iter().map(|f| std::fs::read_to_string(f.join("transcript.jsonl")).unwrap_or_default()).collect()
}

fn second_program_keeps_the_firsts_message(tag: &str, shared: bool, second: impl Fn(&mut SolveApp)) {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-{tag}-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let part = dir.join("part.sc").to_string_lossy().into_owned();
    let path = (!shared).then_some(part.as_str());
    let key = path.map_or(store::StoreKey::Shared, |p| store::StoreKey::design(p).unwrap());

    let mut seed = persistence_program(&dir, path);
    seed.agent_chat.push(persistence_user_item("before"));
    persist_active_now(&mut seed);

    let (mut a, mut b) = (persistence_program(&dir, path), persistence_program(&dir, path));
    assert_eq!((a.agent_chat.items.len(), b.agent_chat.items.len()), (1, 1));
    assert_eq!(a.agent_chat.conv_id, b.agent_chat.conv_id);

    a.agent_chat.push(persistence_user_item("only in a"));
    persist_active_now(&mut a);
    second(&mut b);
    flush_all_chats(&mut a);

    let all_on_disk = persistence_transcripts_on_disk(&dir, &key);
    assert!(all_on_disk.contains("only in a"), "first program's message must remain on disk (active or archived)");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_second_program_with_the_same_chat_sends_a_message() {
    let send = |b: &mut SolveApp| {
        b.agent_chat.push(persistence_user_item("only in b"));
        persist_active_now(b);
    };
    second_program_keeps_the_firsts_message("same-send", false, send);
}

#[test]
fn persistence_second_program_with_the_shared_chat_sends_a_message() {
    let send = |b: &mut SolveApp| {
        b.agent_chat.push(persistence_user_item("only in b"));
        persist_active_now(b);
    };
    second_program_keeps_the_firsts_message("same-shared", true, send);
}

#[test]
fn persistence_second_program_with_the_same_chat_starts_a_new_one() {
    second_program_keeps_the_firsts_message("same-new", false, new_chat);
}

#[test]
fn persistence_two_programs_taking_turns_fork_ids_and_keep_archive_concise() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-turns-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let part = dir.join("part.sc").to_string_lossy().into_owned();
    let key = store::StoreKey::design(&part).unwrap();

    let mut seed = persistence_program(&dir, Some(&part));
    seed.agent_chat.push(persistence_user_item("initial"));
    persist_active_now(&mut seed);

    let (mut a, mut b) = (persistence_program(&dir, Some(&part)), persistence_program(&dir, Some(&part)));
    for round in 1..=4 {
        a.agent_chat.push(persistence_user_item(&format!("from a #{round}")));
        persist_active_now(&mut a);
        b.agent_chat.push(persistence_user_item(&format!("from b #{round}")));
        persist_active_now(&mut b);
    }
    assert_ne!(a.agent_chat.conv_id, b.agent_chat.conv_id, "conflicting writer must fork to its own conversation id");
    let store = store::Store::new(dir.clone());
    let archives = store.list_archives(&key);
    assert_eq!(archives.len(), 1, "alternating writers should replace their own archived version instead of accumulating copies");
    let all_on_disk = persistence_transcripts_on_disk(&dir, &key);
    assert!(all_on_disk.contains("from a #4"));
    assert!(all_on_disk.contains("from b #4"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_failed_save_retries_do_not_duplicate_archived_active_chat() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-fail-retry-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = store::Store::new(dir.clone());
    let key = store::StoreKey::design(dir.join("part.sc").to_string_lossy().as_ref()).unwrap();

    // Save an initial active conversation on disk.
    let mut seed = persistence_program(&dir, Some(dir.join("part.sc").to_string_lossy().as_ref()));
    seed.agent_chat.push(persistence_user_item("keep once"));
    persist_active_now(&mut seed);

    // Build an oversized draft snapshot from a foreign conversation so `save_active` fails after
    // preserving the existing `active/` folder, and retry 4 times.
    let oversized_draft = store::StoredDraft { input: "x".repeat(17 << 20), ..Default::default() };
    let failing = store::ConversationSnapshot {
        id: "conv-failing".into(),
        expected_active: None,
        created_at: 1_000,
        updated_at: 2_000,
        agent_id: None,
        model: String::new(),
        mode: String::new(),
        config_choices: std::collections::BTreeMap::new(),
        session_id: None,
        session_cwd: None,
        session_agent_id: None,
        agent_base_url: None,
        design_fingerprint: None,
        items: Vec::new(),
        times: Vec::new(),
        draft: oversized_draft,
    };
    for _ in 0..4 {
        assert!(store.save_active(&key, &failing).is_err());
    }
    let archives = store.list_archives(&key);
    assert_eq!(archives.len(), 1, "moving active/ to archive/ prevents repeated retries from creating duplicate copies");
    assert_eq!(archives[0].title, "keep once");

    let _ = std::fs::remove_dir_all(&dir);
}

/// The first program sends a message and starts a new chat, so its chat is in Previous chats. Then
/// the second one, which had loaded the same chat before, does `second`.
fn second_program_keeps_the_firsts_archived_chat(tag: &str, second: impl Fn(&mut SolveApp)) {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-{tag}-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let part = dir.join("part.sc").to_string_lossy().into_owned();
    let key = store::StoreKey::design(&part).unwrap();
    let mut seed = persistence_program(&dir, Some(&part));
    seed.agent_chat.push(persistence_user_item("before"));
    persist_active_now(&mut seed);
    let (mut a, mut b) = (persistence_program(&dir, Some(&part)), persistence_program(&dir, Some(&part)));
    a.agent_chat.push(persistence_user_item("only in a"));
    persist_active_now(&mut a);
    new_chat(&mut a);
    assert!(persistence_transcripts_on_disk(&dir, &key).contains("only in a"), "archived by the first program");
    second(&mut b);
    flush_all_chats(&mut a);
    flush_all_chats(&mut b);
    assert!(persistence_transcripts_on_disk(&dir, &key).contains("only in a"), "still there after the second program");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistence_second_program_sends_after_the_first_started_a_new_chat() {
    second_program_keeps_the_firsts_archived_chat("archived-send", |b| {
        b.agent_chat.push(persistence_user_item("only in b"));
        persist_active_now(b);
    });
}

#[test]
fn persistence_second_program_starts_a_new_chat_after_the_first_did() {
    second_program_keeps_the_firsts_archived_chat("archived-new", new_chat);
}

#[test]
fn persistence_second_program_reopens_the_chat_the_first_archived() {
    second_program_keeps_the_firsts_archived_chat("archived-open", |b| {
        let id = b.agent_chat.conv_id.clone();
        restore_archive(b, &id);
    });
}

/// Three programs with the same chat, each sends one message.
#[test]
fn persistence_three_programs_with_the_same_chat_keep_every_message() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-three-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let part = dir.join("part.sc").to_string_lossy().into_owned();
    let key = store::StoreKey::design(&part).unwrap();
    let mut seed = persistence_program(&dir, Some(&part));
    seed.agent_chat.push(persistence_user_item("before"));
    persist_active_now(&mut seed);
    let mut programs: Vec<SolveApp> = (0..3).map(|_| persistence_program(&dir, Some(&part))).collect();
    for (i, p) in programs.iter_mut().enumerate() {
        p.agent_chat.push(persistence_user_item(&format!("only in {i}")));
        persist_active_now(p);
    }
    for p in &mut programs {
        flush_all_chats(p);
    }
    let all = persistence_transcripts_on_disk(&dir, &key);
    for i in 0..3 {
        assert!(all.contains(&format!("only in {i}")), "message {i} is gone");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A chat went on in v2 after Save As. v1 is then saved over v2 twice, with nothing sent between.
#[test]
fn persistence_saving_over_the_same_design_twice_keeps_its_own_chat() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-twice-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let v1 = dir.join("v1.sc").to_string_lossy().into_owned();
    let v2 = dir.join("v2.sc").to_string_lossy().into_owned();
    let key = store::StoreKey::design(&v2).unwrap();
    let save_as = |app: &mut SolveApp| {
        let id = app.session.document_id.clone();
        app.session.path = Some(v2.clone());
        on_design_saved(app, &id, Some(&v2), Some(&v1));
    };
    let mut app = persistence_program(&dir, Some(&v1));
    app.agent_chat.push(persistence_user_item("before"));
    persist_active_now(&mut app);
    save_as(&mut app);
    app.agent_chat.push(persistence_user_item("only in v2"));
    persist_active_now(&mut app);
    assert!(persistence_transcripts_on_disk(&dir, &key).contains("only in v2"), "saved in v2");
    save_as(&mut persistence_program(&dir, Some(&v1)));
    assert!(persistence_transcripts_on_disk(&dir, &key).contains("only in v2"), "kept after saving over v2 once");
    save_as(&mut persistence_program(&dir, Some(&v1)));
    assert!(persistence_transcripts_on_disk(&dir, &key).contains("only in v2"), "kept after saving over v2 twice");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resume_fallback_seeds_first_turn_with_plan_and_transcript_and_shows_notice() {
    let (mut app, script, ctx) = app_with_script();
    app.agent_chat.running_id = "antigravity".into();
    app.agent_chat.push(Item::User {
        text: "Build an ergonomic water bottle opener".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    app.agent_chat.push(Item::Plan(vec![("Sketch handle".into(), "completed".into()), ("Fillet grip".into(), "in_progress".into())]));
    app.agent_chat.push(Item::Agent { thought: false, text: "Handle sketched with 28mm width.".into() });

    // Backend reports native resume fell back to a fresh session, then reaches Ready.
    app.agent_chat.on_event(Event::Resumed(backend::ResumeOutcome::Fallback("session expired".into())));
    app.agent_chat.on_event(Event::Ready { agent: "Antigravity".into(), images: false });
    assert!(app.agent_chat.pending_resume_seed);
    assert!(
        app.agent_chat.items.iter().any(|i| matches!(i, Item::Notice { text, error: false } if text == tr!("ui.agent_chat_resumed_transcript"))),
        "fallback should show a subtle non-error notice"
    );

    // First prompt carries hidden saved plan + recent transcript context.
    send(&mut app, &ctx, "Now add 3mm fillets".into());
    let prompts = script.prompts();
    assert_eq!(prompts.len(), 1);
    let first = match &prompts[0][0] {
        PromptPart::Text(t) => t.as_str(),
        other => panic!("expected text prompt, got {other:?}"),
    };
    assert!(first.contains("Saved plan:"), "{first}");
    assert!(first.contains("Fillet grip"), "{first}");
    assert!(first.contains("Build an ergonomic water bottle opener"), "{first}");
    assert!(first.contains("Handle sketched with 28mm width."), "{first}");
    assert!(first.contains("Now add 3mm fillets"), "{first}");
    assert!(!app.agent_chat.pending_resume_seed, "seed note is injected once only");

    // Second prompt after turn finishes must NOT repeat the seed block.
    ended(&script, "");
    poll(&mut app, &ctx);
    send(&mut app, &ctx, "Export STL".into());
    let prompts = script.prompts();
    assert_eq!(prompts.len(), 2);
    let second = match &prompts[1][0] {
        PromptPart::Text(t) => t.as_str(),
        other => panic!("expected text prompt, got {other:?}"),
    };
    assert!(!second.contains("Saved plan:"), "must not repeat resume seed: {second}");
    assert!(second.contains("Export STL"), "{second}");
}

#[test]
fn resume_stale_design_guard_only_injects_note_when_design_changed() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-resume-fp-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let design_path = dir.join("bracket.sc").to_string_lossy().into_owned();

    // 1. Save a conversation alongside a design's fingerprint and ACP session id.
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(dir.join("store"));
    app.session.path = Some(design_path.clone());
    app.agent_chat.running_id = "antigravity".into();
    app.agent_chat.on_event(Event::SessionId { id: "sess-neon-1".into(), cwd: "/work".into() });
    app.agent_chat.push(Item::User {
        text: "Check dimensions".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    app.agent_chat.saved_fingerprint = Some(design_fingerprint(&app.session.doc));
    persist_active_now(&mut app);

    // 2. Reopen with UNCHANGED design -> no stale-design note injected.
    let mut unchanged = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    unchanged.agent_chat.store_root = Some(dir.join("store"));
    unchanged.session.path = Some(design_path.clone());
    restore_for_path(&mut unchanged, &design_path);
    assert_eq!(unchanged.agent_chat.saved_session_id.as_deref(), Some("sess-neon-1"));
    assert!(unchanged.agent_chat.check_stale_design);
    let (script_same, ctx) = attach_script(&mut unchanged);
    send(&mut unchanged, &ctx, "Looks good?".into());
    let first_same = match &script_same.prompts()[0][0] {
        PromptPart::Text(t) => t.clone(),
        other => panic!("expected text, got {other:?}"),
    };
    assert!(!first_same.contains("modified outside this conversation"), "unchanged design must not inject stale note: {first_same}");

    // 3. Reopen with MODIFIED design (parameter added) -> stale-design note IS injected once.
    let mut modified = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    modified.agent_chat.store_root = Some(dir.join("store"));
    modified.session.path = Some(design_path.clone());
    modified.run("solid.box", boxed(0.0)["params"].clone()).unwrap();
    restore_for_path(&mut modified, &design_path);
    assert!(modified.agent_chat.check_stale_design);
    let (script_mod, ctx) = attach_script(&mut modified);
    send(&mut modified, &ctx, "Fillet the top edge".into());
    let first_mod = match &script_mod.prompts()[0][0] {
        PromptPart::Text(t) => t.clone(),
        other => panic!("expected text, got {other:?}"),
    };
    assert!(first_mod.contains("modified outside this conversation"), "modified design must inject stale-CAD note: {first_mod}");
    assert!(!modified.agent_chat.check_stale_design);

    let _ = std::fs::remove_dir_all(&dir);
}

fn attach_script(app: &mut SolveApp) -> (Script, egui::Context) {
    let script = Script::default();
    app.agent_chat.backend = Some(Box::new(script.clone()));
    app.agent_chat.state = Some(State::Ready);
    (script, crate::fonts::test_context())
}

#[test]
fn resume_api_history_extracts_user_assistant_and_change_summaries() {
    let items = vec![
        Item::User {
            text: "Create a cylinder".into(),
            image: false,
            pictures: Vec::new(),
            context: Context::default(),
            files: vec!["dims.csv".into()],
            quotes: Vec::new(),
        },
        Item::Agent { thought: true, text: "private reasoning".into() },
        Item::Agent { thought: false, text: "Created the 20mm cylinder.".into() },
        Item::Changes {
            steps: 1,
            summary: vec!["Added Extrude 1".into()],
            features: vec![1],
            revision: Revision::of(&Arc::new(())),
            history: Revision::of(&Arc::new(())),
            undone: false,
        },
        Item::User {
            text: "Live queued message".into(),
            image: false,
            pictures: Vec::new(),
            context: Context::default(),
            files: Vec::new(),
            quotes: Vec::new(),
        },
    ];
    // Excluding the live queued user message at index 4 prevents duplicating it in the first resumed turn.
    let turns = api_resume_history(&items, Some(4));
    assert_eq!(turns.len(), 3);
    assert!(turns[0].user && turns[0].text.contains("Create a cylinder") && turns[0].text.contains("dims.csv"));
    assert!(!turns[1].user && turns[1].text == "Created the 20mm cylinder.");
    assert!(!turns[2].user && turns[2].text.contains("Added Extrude 1"));

    let note = build_resume_context_note(&items, Some(4)).expect("context note");
    assert!(!note.contains("Live queued message"), "fallback seed must exclude the live queued prompt: {note}");
}

#[test]
fn resume_preserves_restored_state_across_startup_exit_and_tracks_session_owner() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-resume-owner-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let design_path = dir.join("owner.sc").to_string_lossy().into_owned();

    // 1. Conversation runs on `antigravity` and records its session id + owner.
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(dir.join("store"));
    app.session.path = Some(design_path.clone());
    app.agent_chat.agent_id = Some("antigravity".into());
    app.agent_chat.running_id = "antigravity".into();
    app.agent_chat.on_event(Event::SessionId { id: "sess-ag-1".into(), cwd: "/work".into() });
    app.agent_chat.push(Item::User {
        text: "Design a bracket".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    // User switches selected agent BEFORE saving: session owner must remain `antigravity`.
    app.agent_chat.agent_id = Some("claude".into());
    persist_active_now(&mut app);

    // 2. Reopen: selected agent is `claude`, but session owner stays `antigravity`.
    let mut reopened = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    reopened.agent_chat.store_root = Some(dir.join("store"));
    reopened.session.path = Some(design_path.clone());
    restore_for_path(&mut reopened, &design_path);
    assert_eq!(reopened.agent_chat.agent_id.as_deref(), Some("claude"));
    assert_eq!(reopened.agent_chat.saved_session_id.as_deref(), Some("sess-ag-1"));
    assert_eq!(reopened.agent_chat.saved_session_agent_id.as_deref(), Some("antigravity"));
    assert!(reopened.agent_chat.restored_from_store);

    // 3. Startup failure (`Event::Resumed(Fallback)` followed by `Event::Exited` before `Ready`)
    //    must preserve `restored_from_store` for the next retry without emitting the notice yet.
    reopened.agent_chat.state = Some(State::Starting);
    reopened.agent_chat.on_event(Event::Resumed(backend::ResumeOutcome::Fallback("expired".into())));
    assert!(reopened.agent_chat.restored_from_store, "Fallback before Ready must keep restored_from_store");
    assert!(!reopened.agent_chat.pending_resume_seed, "Fallback before Ready must defer seeding until Ready");
    reopened.agent_chat.on_event(Event::Exited { tail: vec!["boom".into()] });
    assert!(reopened.agent_chat.restored_from_store, "startup crash after Fallback must keep restored_from_store for retry");
    assert!(!reopened.agent_chat.pending_fallback_on_ready);

    // 4. Subsequent Fallback + SessionId + Ready resolves restoration and activates seeding;
    //    persisting BEFORE the first prompt must withhold the empty replacement `session_id`.
    reopened.agent_chat.on_event(Event::Resumed(backend::ResumeOutcome::Fallback("expired".into())));
    reopened.agent_chat.running_id = "claude".into();
    reopened.agent_chat.on_event(Event::SessionId { id: "sess-empty-replacement".into(), cwd: "/work".into() });
    reopened.agent_chat.on_event(Event::Ready { agent: "Claude".into(), images: false });
    assert!(!reopened.agent_chat.restored_from_store);
    assert!(reopened.agent_chat.pending_resume_seed);
    persist_active_now(&mut reopened);

    let store = store::Store::new(dir.join("store"));
    let saved_before_prompt = store.load_active(&store::StoreKey::design(&design_path).unwrap()).unwrap().expect("saved");
    assert!(saved_before_prompt.session_id.is_none(), "empty replacement session_id must not be saved until the handoff prompt reaches it");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resume_save_as_detaches_original_design_session_id() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-saveas-sid-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let v1 = dir.join("v1.sc").to_string_lossy().into_owned();
    let v2 = dir.join("v2.sc").to_string_lossy().into_owned();

    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(dir.join("store"));
    app.session.path = Some(v1.clone());
    app.agent_chat.running_id = "antigravity".into();
    app.agent_chat.on_event(Event::SessionId { id: "sess-live-1".into(), cwd: "/work".into() });
    app.agent_chat.push(Item::User {
        text: "Start v1".into(),
        image: false,
        pictures: Vec::new(),
        context: Context::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    let doc_id = app.session.document_id.clone();
    app.session.path = Some(v2.clone());
    on_design_saved(&mut app, &doc_id, Some(&v2), Some(&v1));

    let store = store::Store::new(dir.join("store"));
    let v1_loaded = store.load_active(&store::StoreKey::design(&v1).unwrap()).unwrap().expect("v1 kept");
    let v2_loaded = store.load_active(&store::StoreKey::design(&v2).unwrap()).unwrap().expect("v2 copied");
    assert_eq!(v1_loaded.items.len(), 1);
    assert!(v1_loaded.session_id.is_none(), "original v1 must detach live ACP session id after Save As");
    assert_eq!(v2_loaded.session_id.as_deref(), Some("sess-live-1"), "new v2 continues the live ACP session");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resume_context_note_stays_strictly_within_char_budget_with_large_plan() {
    let big_plan: Vec<(String, String)> = (0..64).map(|i| (format!("Step {i}: {}", "x".repeat(250)), "in_progress".into())).collect();
    let items = vec![
        Item::Plan(big_plan),
        Item::User {
            text: "a".repeat(2_000),
            image: false,
            pictures: Vec::new(),
            context: Context::default(),
            files: Vec::new(),
            quotes: Vec::new(),
        },
        Item::Agent { thought: false, text: "b".repeat(2_000) },
    ];
    let note = build_resume_context_note(&items, None).expect("note");
    assert!(
        note.chars().count() <= MAX_RESUME_SEED_CHARS,
        "resume seed note ({} chars) exceeded MAX_RESUME_SEED_CHARS ({MAX_RESUME_SEED_CHARS})",
        note.chars().count()
    );
    assert!(note.contains("Saved plan:"));
    assert!(note.contains("Recent conversation:"));
}

fn test_api_agent_pref(id: &str, name: &str, base_url: &str) -> agents::AgentConfig {
    agents::AgentConfig {
        id: id.into(),
        name: name.into(),
        kind: agents::Kind::Api,
        base_url: base_url.into(),
        model: "gpt-4o-mini".into(),
        allow_insecure_http: true,
        ..Default::default()
    }
}

fn save_api_conversation(store_dir: &std::path::Path, design_path: &str, id: &str, name: &str, base_url: &str) {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.agent_chat.store_root = Some(store_dir.to_path_buf());
    app.session.path = Some(design_path.to_string());
    app.preferences.agents.push(test_api_agent_pref(id, name, base_url));
    app.agent_chat.agent_id = Some(id.into());
    app.agent_chat.running_id = id.into();
    app.agent_chat.running_kind = Some(agents::Kind::Api);
    app.agent_chat.running_endpoint = base_url.into();
    let (_script, ctx) = attach_script(&mut app);
    send(&mut app, &ctx, "Design a mounting bracket".into());
    finish_turn(&mut app.agent_chat, &mut app.session);
    persist_active_now(&mut app);
}

#[test]
fn resume_same_api_endpoint_shows_no_endpoint_notice() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-api-same-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");
    let design_path = dir.join("same-api.sc").to_string_lossy().into_owned();
    save_api_conversation(&store_dir, &design_path, "api-a", "Studio API", "https://api-a.example/v1/");

    let mut reopened = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    reopened.agent_chat.store_root = Some(store_dir);
    reopened.session.path = Some(design_path.clone());
    reopened.preferences.agents.push(test_api_agent_pref("api-a", "Studio API", "https://api-a.example/v1"));
    reopened.agent_chat.detection = Some(discover::Detection::default());
    restore_for_path(&mut reopened, &design_path);

    let entry = agents::current(&reopened).expect("same api agent");
    assert_eq!(entry.id, "api-a");
    assert!(!api_endpoint_differs(&reopened.agent_chat, &entry));
    assert!(api_resume_endpoint_notice(&reopened.agent_chat, Some(&entry)).is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resume_different_api_endpoint_shows_pre_send_notice_naming_service() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-api-diff-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");
    let design_path = dir.join("diff-api.sc").to_string_lossy().into_owned();
    save_api_conversation(&store_dir, &design_path, "api-a", "Studio API", "https://api-a.example/v1");

    let mut reopened = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    reopened.agent_chat.store_root = Some(store_dir);
    reopened.session.path = Some(design_path.clone());
    reopened.preferences.agents.push(test_api_agent_pref("api-a", "Studio API", "https://api-a.example/v1"));
    reopened.preferences.agents.push(test_api_agent_pref("api-b", "External Proxy", "https://api-b.example/v1"));
    reopened.agent_chat.detection = Some(discover::Detection::default());
    restore_for_path(&mut reopened, &design_path);

    // Switch to a different API endpoint before connecting or sending.
    reopened.agent_chat.agent_id = Some("api-b".into());
    let entry_b = agents::current(&reopened).expect("api-b");
    let notice = api_resume_endpoint_notice(&reopened.agent_chat, Some(&entry_b)).expect("pre-send notice");
    assert!(notice.contains("External Proxy"), "notice must name target service: {notice}");

    // Switching back to the original endpoint clears the warning; starting New chat clears it too.
    reopened.agent_chat.agent_id = Some("api-a".into());
    let entry_a = agents::current(&reopened).expect("api-a");
    assert!(api_resume_endpoint_notice(&reopened.agent_chat, Some(&entry_a)).is_none());

    reopened.agent_chat.agent_id = Some("api-b".into());
    reopened.agent_chat.pending_api_endpoint_notice = Some(entry_b.name.clone());
    reopened.agent_chat.on_event(Event::Ready { agent: entry_b.name.clone(), images: false });
    assert!(
        reopened.agent_chat.items.iter().any(|item| matches!(item, Item::Notice { text, error: false } if text.contains("External Proxy"))),
        "Event::Ready should record the pre-send notice in the transcript"
    );
    // Until the user actually sends a message, the panel notice remains visible so they can still start a New chat.
    assert!(api_resume_endpoint_notice(&reopened.agent_chat, Some(&entry_b)).is_some());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resume_edited_api_base_url_shows_pre_send_notice_naming_service() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-api-url-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");
    let design_path = dir.join("edited-url.sc").to_string_lossy().into_owned();
    save_api_conversation(&store_dir, &design_path, "api-a", "Local Relay", "https://old-host.example/v1");

    // Reopen with the same agent id, but its endpoint URL was edited in Preferences.
    let mut reopened = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    reopened.agent_chat.store_root = Some(store_dir);
    reopened.session.path = Some(design_path.clone());
    reopened.preferences.agents.push(test_api_agent_pref("api-a", "Local Relay", "https://new-host.example/v1"));
    reopened.agent_chat.detection = Some(discover::Detection::default());
    restore_for_path(&mut reopened, &design_path);

    let entry = agents::current(&reopened).expect("api-a");
    let notice = api_resume_endpoint_notice(&reopened.agent_chat, Some(&entry)).expect("edited URL notice");
    assert!(notice.contains("Local Relay"), "notice must name target service: {notice}");

    // Sending a turn accepts the edited endpoint and clears the warning for subsequent restores.
    reopened.agent_chat.running_id = "api-a".into();
    reopened.agent_chat.running_kind = Some(agents::Kind::Api);
    reopened.agent_chat.running_endpoint = "https://new-host.example/v1".into();
    let (_script, ctx) = attach_script(&mut reopened);
    send(&mut reopened, &ctx, "Continue on new relay".into());
    assert!(api_resume_endpoint_notice(&reopened.agent_chat, Some(&entry)).is_none());
    assert_eq!(reopened.agent_chat.saved_agent_base_url.as_deref(), Some("https://new-host.example/v1"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resume_two_owners_save_as_and_clear_session_id_respect_active_stamp() {
    let dir = std::env::temp_dir().join(format!("solidcraft-chat-two-owners-{}-{}", std::process::id(), store::new_conversation_id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store_dir = dir.join("store");
    let v1 = dir.join("v1.sc").to_string_lossy().into_owned();
    let v2 = dir.join("v2.sc").to_string_lossy().into_owned();
    let v1_key = store::StoreKey::design(&v1).unwrap();
    let v2_key = store::StoreKey::design(&v2).unwrap();

    // Seed v1.sc with an initial conversation and live ACP session.
    {
        let mut seed = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        seed.agent_chat.store_root = Some(store_dir.clone());
        seed.session.path = Some(v1.clone());
        seed.agent_chat.running_id = "antigravity".into();
        seed.agent_chat.on_event(Event::SessionId { id: "sess-initial".into(), cwd: "/work".into() });
        seed.agent_chat.push(persistence_user_item("Shared starting prompt"));
        persist_active_now(&mut seed);
    }

    // Two SolidCraft windows both open v1.sc and hold the initial ownership stamp.
    let mut win1 = persistence_program(&store_dir, Some(&v1));
    let mut win2 = persistence_program(&store_dir, Some(&v1));
    let stale_stamp = win1.agent_chat.disk_stamp.clone().expect("win1 stamp");

    // Window 2 starts a new live ACP session on v1.sc and saves its own turn to v1.sc/active/.
    win2.agent_chat.running_id = "antigravity".into();
    win2.agent_chat.on_event(Event::SessionId { id: "sess-win2-live".into(), cwd: "/work".into() });
    win2.agent_chat.push(persistence_user_item("Window 2 active work"));
    persist_active_now(&mut win2);

    let store = store::Store::new(store_dir.clone());
    // Stale ownership checks must refuse to detach or steal Window 2's live v1.sc session.
    assert!(!store.clear_session_id(&v1_key, Some(&stale_stamp)).unwrap());
    assert!(!store.copy_active_detaching_source_session(&v1_key, Some(&stale_stamp), &v2_key).unwrap());
    let v1_after_guard = store.load_active(&v1_key).unwrap().expect("v1 still intact");
    assert_eq!(v1_after_guard.session_id.as_deref(), Some("sess-win2-live"));
    assert!(store.load_active(&v2_key).unwrap().is_none());

    // Now Window 1 makes a local edit and clicks Save As -> v2.sc.
    // Window 2's v1.sc/active/ and live session id must stay completely untouched, while v2.sc
    // receives Window 1's own conversation.
    win1.agent_chat.push(persistence_user_item("Window 1 forked to v2"));
    let doc_id = win1.session.document_id.clone();
    win1.session.path = Some(v2.clone());
    on_design_saved(&mut win1, &doc_id, Some(&v2), Some(&v1));

    let v1_final = store.load_active(&v1_key).unwrap().expect("v1 kept");
    assert_eq!(v1_final.session_id.as_deref(), Some("sess-win2-live"), "Window 2's live ACP session on v1 must not be cleared");
    assert!(
        v1_final.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "Window 2 active work")),
        "Window 2's v1 conversation must remain active on v1"
    );
    let v2_final = store.load_active(&v2_key).unwrap().expect("v2 saved");
    assert!(
        v2_final.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "Window 1 forked to v2")),
        "Window 1's own conversation must be saved to v2"
    );
    assert!(
        !v2_final.items.iter().any(|i| matches!(i, Item::User { text, .. } if text == "Window 2 active work")),
        "v2 must not steal Window 2's v1 conversation"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent program's New Design waits for the user while the design has unsaved changes, and a
/// denied one leaves the design as it was; without changes it runs at once (#37034).
#[test]
fn an_agent_program_asks_before_replacing_unsaved_changes() {
    let (mut app, _script, ctx) = app_with_script();
    with_coding_agent(&mut app);
    app.agent_chat.running_kind = Some(agents::Kind::Acp);
    let (tx, rx) = channel();
    app.agent_chat.tools_rx = Some(rx);
    send(&mut app, &ctx, "start a new design".into());
    let new_design = json!({"command": "file.new"});
    // An empty design has nothing to lose, and a new one opens beside unsaved work.
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", new_design.clone())["ok"], true);
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(0.0))["ok"], true);
    let first = app.session.document_id.clone();
    let beside = chat_tool(&mut app, &tx, &ctx, "engine.execute", new_design);
    assert_eq!((&beside["ok"], &beside["result"]["kept_open"]["document_id"]), (&json!(true), &json!(first)), "{beside}");
    assert!(app.agent_chat.held.is_empty());
    assert_eq!(chat_tool(&mut app, &tx, &ctx, "engine.execute", boxed(0.0))["ok"], true);
    let reply = ask(&tx, "engine.execute", json!({"command": "file.revert_saved"}));
    pump_tools(&mut app);
    app.drain_control(&ctx);
    assert_eq!(app.agent_chat.held.len(), 1, "one question");
    assert!(reply.try_recv().is_err(), "nothing runs until the user answers");
    let id = app.agent_chat.held[0].id;
    approve_with(&mut app, id, false, "");
    app.drain_control(&ctx);
    assert_eq!(reply.try_recv().unwrap()["ok"], false);
    assert_eq!(app.session.doc.features.len(), 1, "the box is still there");
}

/// With "follow tabs" off the Assistant's new design opens behind the design shown, and what the
/// person has not saved there stays in front (#42238). A batch can't turn to a tab behind, so one that
/// starts with a new design is not run and says what to send instead.
#[test]
fn an_assistants_new_design_leaves_unsaved_work_in_front() {
    let (mut app, tx) = app_in_a_turn();
    let ctx = crate::fonts::test_context();
    // Without a question of its own for each new design.
    app.preferences.ai_permissions = agents::Mode::All;
    app.preferences.agent_follow_opened_tabs = false;
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
    let front = app.session.document_id.clone();
    let new = json!({"command": "file.new", "params": {}});
    let batch = chat_tool(&mut app, &tx, &ctx, "engine.batch", json!({"commands": [new]}));
    assert!(batch["error"].as_str().is_some_and(|e| e.starts_with("not run") && e.contains("on its own")), "{batch}");
    assert_eq!(app.docs.count(), 1, "{batch}");
    let reply = chat_tool(&mut app, &tx, &ctx, "engine.execute", new);
    assert_eq!(reply["result"]["kept_open"]["document_id"], json!(front), "{reply}");
    assert_ne!(reply["result"]["document_id"], json!(front), "{reply}");
    assert_eq!((app.docs.count(), &app.session.document_id), (2, &front), "{reply}");
    assert!(app.session.is_dirty() && app.session.doc.features.len() == 1);
    // One that can't be recovered leaves no empty tab behind.
    let failed = chat_tool(&mut app, &tx, &ctx, "engine.execute", json!({"command": "doc.recover", "params": {"id": "none"}}));
    assert_eq!((&failed["ok"], app.docs.count(), &app.session.document_id), (&json!(false), 2, &front), "{failed}");
}
