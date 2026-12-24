use serde_json::{Value, json};

use super::*;
use crate::test_support::{context, frame, key, pointer};

const ENTRIES: &[&str] = &["post", "set-peck", "set-depth", "set-mesh"];

fn declared(name: &str) -> bool {
    ENTRIES.contains(&name)
}

fn panel() -> Value {
    json!({"control": "column", "id": "drill", "children": [
        {"control": "label", "id": "title", "text": "Peck drilling", "role": "heading"},
        {"control": "checkbox", "id": "peck", "label": "Peck", "value": {"bind": "/peck"}, "on_change": "set-peck"},
        {"control": "slider", "id": "depth", "label": "Peck depth", "min": 0.5, "max": 10, "step": 0.5,
         "value": {"bind": "/depth"}, "on_change": "set-depth"},
        {"control": "line", "id": "actions", "children": [
            {"control": "button", "id": "post", "label": "Post", "tone": "primary", "on_press": "post"}
        ]}
    ]})
}

fn data(path: &str) -> Option<Value> {
    match path {
        "/peck" => Some(json!(false)),
        "/depth" => Some(json!(2.0)),
        _ => None,
    }
}

/// `SOLIDCRAFT_WRITE_PLUGIN_UI=1` (what `cargo xtask plugin-ui` sets) rewrites the files.
#[test]
fn generated_plugin_ui_files_are_current() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin-ui");
    let write = std::env::var_os("SOLIDCRAFT_WRITE_PLUGIN_UI").is_some();
    if write {
        std::fs::create_dir_all(&dir).unwrap();
    }
    let mut stale = Vec::new();
    for (name, contents) in generate::files() {
        let path = dir.join(&name);
        if write {
            std::fs::write(&path, &contents).unwrap();
        } else if std::fs::read_to_string(&path).ok().as_deref() != Some(contents.as_str()) {
            stale.push(name);
        }
    }
    assert!(stale.is_empty(), "stale plugin UI files {stale:?}: run `cargo xtask plugin-ui`");
}

#[test]
fn a_tree_outside_the_vocabulary_is_refused_by_name() {
    assert_eq!(check(&panel(), &declared), Ok(()));
    let refused = |tree: Value| check(&tree, &declared).unwrap_err();
    assert_eq!(refused(json!({"control": "webview", "id": "a"})), Refusal::UnknownControl { control: "webview".into() });
    assert_eq!(
        refused(json!({"control": "button", "id": "a", "label": "Go", "color": "red"})),
        Refusal::UnknownProp { control: "button".into(), prop: "color".into() }
    );
    assert_eq!(
        refused(json!({"control": "button", "id": "a", "label": "Go", "tone": "danger"})),
        Refusal::UnknownValue { control: "button".into(), prop: "tone".into(), value: "danger".into() }
    );
    assert_eq!(refused(json!({"control": "button", "id": "a"})), Refusal::MissingProp { id: "a".into(), prop: "label".into() });
    assert!(matches!(refused(json!({"control": "button", "id": "a", "label": 3})), Refusal::BadValue { .. }));
    // A fixed prop shapes the control, so it can't come from data.
    assert!(matches!(refused(json!({"control": "button", "id": "a", "label": "Go", "tone": {"bind": "/tone"}})), Refusal::BadValue { .. }));
    assert_eq!(
        refused(json!({"control": "button", "id": "a", "label": "Go", "on_press": "format_disk"})),
        Refusal::UnknownEntry { id: "a".into(), entry: "on_press=format_disk".into() }
    );
    assert_eq!(refused(json!({"control": "button", "id": "a", "label": "Go", "children": []})), Refusal::NoChildren { control: "button".into() });
    assert_eq!(refused(json!({"control": "line", "id": "a", "children": [{"control": "line", "id": "a"}]})), Refusal::DuplicateId { id: "a".into() });
    let mut deep = json!({"control": "label", "id": "leaf", "text": "x"});
    for level in 0..MAX_DEPTH {
        deep = json!({"control": "column", "id": format!("c{level}"), "children": [deep]});
    }
    assert_eq!(refused(deep), Refusal::TooDeep);
    let many: Vec<Value> = (0..MAX_NODES).map(|index| json!({"control": "label", "id": format!("l{index}"), "text": "x"})).collect();
    assert_eq!(refused(json!({"control": "column", "id": "all", "children": many})), Refusal::TooMany);
}

#[test]
fn a_drawn_tree_sends_presses_and_changes_by_node_id() {
    let ctx = context();
    let tree = panel();
    let host = Host { prefix: "plugin-panel:drill:main", data: &data, browse: Some("Browse…"), read_once: "Read once." };
    let mut fired = Vec::new();
    let mut step = |events: Vec<egui::Event>| {
        frame(&ctx, events, |ui| fired.extend(draw(ui, &tree, &host, &declared).unwrap().fired));
    };
    step(Vec::new());
    for id in ["title", "peck", "depth", "post"] {
        assert!(solidcraft_ui_registry::rect_of(&format!("plugin-panel:drill:main:{id}")).is_some(), "{id} publishes its handle");
    }
    let post = solidcraft_ui_registry::rect_of("plugin-panel:drill:main:post").unwrap().center();
    step(pointer(post, true));
    step(pointer(post, false));
    step(Vec::new());
    let peck = solidcraft_ui_registry::rect_of("plugin-panel:drill:main:peck").unwrap().left_center() + egui::vec2(6.0, 0.0);
    step(pointer(peck, true));
    step(pointer(peck, false));
    assert_eq!(
        fired,
        vec![
            Fired { id: "post".into(), kind: EventKind::Press, entry: "post".into(), value: None },
            Fired { id: "peck".into(), kind: EventKind::Change, entry: "set-peck".into(), value: Some(json!(true)) },
        ]
    );
}

#[test]
fn a_refused_tree_draws_nothing_and_sends_nothing() {
    let ctx = context();
    let tree = json!({"control": "column", "id": "a", "children": [{"control": "iframe", "id": "b"}]});
    let host = Host { prefix: "plugin-panel:x:y", data: &data, browse: Some("Browse…"), read_once: "Read once." };
    let mut result = None;
    frame(&ctx, Vec::new(), |ui| result = Some(draw(ui, &tree, &host, &declared)));
    assert_eq!(result, Some(Err(Refusal::UnknownControl { control: "iframe".into() })));
    assert!(solidcraft_ui_registry::rect_of("plugin-panel:x:y:a").is_none());
}

fn file(props: Value) -> Value {
    let mut node = json!({"control": "file", "id": "mesh", "label": "Mesh", "on_change": "set-mesh"});
    if let (Some(node), Some(props)) = (node.as_object_mut(), props.as_object()) {
        node.extend(props.clone());
    }
    node
}

#[test]
fn a_file_control_lists_its_extensions_and_asks_for_read_access_only_by_name() {
    assert_eq!(check(&file(json!({})), &declared), Ok(()));
    let thirty_two = (0..32).map(|i| format!("e{i}")).collect::<Vec<_>>().join(",");
    for good in [
        json!({"extensions": "stl"}),
        json!({"extensions": "STL,obj,3mf"}),
        json!({"extensions": "a".repeat(16)}),
        json!({"extensions": thirty_two}),
        json!({"grant": "read"}),
        json!({"grant": "none"}),
    ] {
        assert_eq!(check(&file(good.clone()), &declared), Ok(()), "{good}");
    }
    assert_eq!(extensions("STL,obj"), Some(vec!["stl".into(), "obj".into()]), "lower case, without dots");
    let thirty_three = (0..33).map(|i| format!("e{i}")).collect::<Vec<_>>().join(",");
    for bad in ["", ".stl", "stl,", ",stl", "st l", "a/b", "stl;obj", "é", &"a".repeat(17), &thirty_three] {
        let refused = check(&file(json!({"extensions": bad})), &declared);
        assert!(matches!(refused, Err(Refusal::BadValue { ref prop, .. }) if prop == "extensions"), "{bad:?}: {refused:?}");
        assert_eq!(extensions(bad), None, "{bad:?}");
    }
    assert_eq!(
        check(&file(json!({"grant": "write"})), &declared),
        Err(Refusal::UnknownValue { control: "file".into(), prop: "grant".into(), value: "write".into() })
    );
    // What the file grants and what Browse offers shape the control, so neither comes from data.
    for fixed in ["grant", "extensions"] {
        let refused = check(&file(json!({fixed: {"bind": "/x"}})), &declared);
        assert!(matches!(refused, Err(Refusal::BadValue { .. })), "{fixed}: {refused:?}");
    }
    assert!(check(&file(json!({"label": null})), &declared).is_err());
    assert_eq!(control("file").map(|control| control.since), Some(3));
}

#[test]
fn a_file_control_sends_a_typed_path_and_asks_the_host_to_browse() {
    let ctx = context();
    let tree = file(json!({"extensions": "STL,obj", "grant": "read", "value": {"bind": "/mesh"}}));
    let mesh = |path: &str| -> Option<Value> { (path == "/mesh").then(|| json!("/old/part.stl")) };
    let host = Host { prefix: "plugin-panel:mesher:main", data: &mesh, browse: Some("Browse…"), read_once: "Read once." };
    let step = |events: Vec<egui::Event>| {
        let mut drawn = Drawn::default();
        frame(&ctx, events, |ui| drawn = draw(ui, &tree, &host, &declared).unwrap());
        drawn
    };
    step(Vec::new());
    let field = solidcraft_ui_registry::rect_of("plugin-panel:mesher:main:mesh").expect("the field publishes its handle");
    let browse = solidcraft_ui_registry::rect_of("plugin-panel:mesher:main:mesh:browse").expect("Browse publishes its handle");
    let note = solidcraft_ui_registry::rect_of("plugin-panel:mesher:main:mesh:read-once").expect("the read-once note is shown");
    assert!(browse.left() >= field.right() - 1.0 && (browse.center().y - field.center().y).abs() < 2.0, "Browse sits right of the field");
    assert!(note.top() >= field.bottom() - 1.0, "the note sits under the field");
    assert_eq!(step(pointer(browse.center(), true)), Drawn::default());
    let browsed = Browse { id: "mesh".into(), label: "Mesh".into(), extensions: vec!["stl".into(), "obj".into()] };
    assert_eq!(step(pointer(browse.center(), false)), Drawn { fired: Vec::new(), browse: Some(browsed) }, "nothing is sent until a file is chosen");
    // Typing sends nothing until Enter; then one change with the path.
    let click = field.left_center() + egui::vec2(8.0, 0.0);
    let mut typing = Drawn::default();
    for events in [pointer(click, true), pointer(click, false), key(egui::Key::End), vec![egui::Event::Text("x".into())]] {
        let drawn = step(events);
        typing.fired.extend(drawn.fired);
        typing.browse = typing.browse.or(drawn.browse);
    }
    assert_eq!(typing, Drawn::default(), "no change while typing");
    let entered = step(key(egui::Key::Enter));
    assert_eq!(
        entered.fired,
        vec![Fired { id: "mesh".into(), kind: EventKind::Change, entry: "set-mesh".into(), value: Some(json!("/old/part.stlx")) }]
    );
}

#[test]
fn two_file_controls_side_by_side_each_keep_their_own_typing() {
    let ctx = context();
    let mut second = file(json!({}));
    second["id"] = json!("other");
    let tree = json!({"control": "column", "id": "files", "children": [file(json!({})), second]});
    let host = Host { prefix: "plugin-panel:two:main", data: &data, browse: None, read_once: "Read once." };
    let step = |events: Vec<egui::Event>| {
        let mut drawn = Drawn::default();
        frame(&ctx, events, |ui| drawn = draw(ui, &tree, &host, &declared).unwrap());
        drawn
    };
    step(Vec::new());
    let click = solidcraft_ui_registry::rect_of("plugin-panel:two:main:mesh").expect("the first field").left_center() + egui::vec2(8.0, 0.0);
    // The second control, drawn after the first, must not clear what is typed in the first.
    for events in [pointer(click, true), pointer(click, false), vec![egui::Event::Text("a".into())], vec![egui::Event::Text("b".into())]] {
        assert_eq!(step(events), Drawn::default());
    }
    let entered = step(key(egui::Key::Enter));
    assert_eq!(entered.fired, vec![Fired { id: "mesh".into(), kind: EventKind::Change, entry: "set-mesh".into(), value: Some(json!("ab")) }]);
}

/// The plugin changes the path while the user only has the cursor in the field. The old path was
/// never the user's choice, so it isn't sent, by leaving the field or by Enter, and with
/// `grant: read` the plugin gets no read of it.
#[test]
fn a_file_control_sends_nothing_when_only_the_plugin_changed_the_path() {
    let tree = file(json!({"grant": "read", "value": {"bind": "/mesh"}}));
    for enter in [false, true] {
        let ctx = context();
        let shown = std::cell::Cell::new("/old/part.stl");
        let mesh = |path: &str| -> Option<Value> { (path == "/mesh").then(|| json!(shown.get())) };
        let host = Host { prefix: "plugin-panel:follow:main", data: &mesh, browse: None, read_once: "Read once." };
        let step = |events: Vec<egui::Event>| {
            let mut drawn = Drawn::default();
            frame(&ctx, events, |ui| drawn = draw(ui, &tree, &host, &declared).unwrap());
            drawn
        };
        step(Vec::new());
        let field = solidcraft_ui_registry::rect_of("plugin-panel:follow:main:mesh").expect("the field publishes its handle");
        let click = field.left_center() + egui::vec2(8.0, 0.0);
        let mut fired = Vec::new();
        for events in [pointer(click, true), pointer(click, false), Vec::new()] {
            fired.extend(step(events).fired);
        }
        assert!(ctx.memory(|memory| memory.focused()).is_some(), "the cursor is in the field");
        shown.set("/new/part.stl");
        fired.extend(step(Vec::new()).fired);
        if enter {
            fired.extend(step(key(egui::Key::Enter)).fired);
        } else {
            let away = field.center_bottom() + egui::vec2(0.0, 200.0);
            fired.extend(step(pointer(away, true)).fired);
            fired.extend(step(pointer(away, false)).fired);
        }
        fired.extend(step(Vec::new()).fired);
        assert!(ctx.memory(|memory| memory.focused()).is_none(), "the field was left");
        assert_eq!(fired, Vec::new(), "enter: {enter}");
    }
}

#[test]
fn a_file_control_without_a_file_dialog_or_grant_has_no_browse_and_no_note() {
    let ctx = context();
    let tree = file(json!({}));
    let host = Host { prefix: "plugin-panel:plain:main", data: &data, browse: None, read_once: "Read once." };
    frame(&ctx, Vec::new(), |ui| assert_eq!(draw(ui, &tree, &host, &declared), Ok(Drawn::default())));
    assert!(solidcraft_ui_registry::rect_of("plugin-panel:plain:main:mesh").is_some());
    assert!(solidcraft_ui_registry::rect_of("plugin-panel:plain:main:mesh:browse").is_none());
    assert!(solidcraft_ui_registry::rect_of("plugin-panel:plain:main:mesh:read-once").is_none());
}

#[test]
fn toolbar_flags_resolve_with_disabled_missing_data() {
    let data = |path: &str| match path {
        "/yes" => Some(serde_json::json!(true)),
        "/no" => Some(serde_json::json!(false)),
        "/text" => Some(serde_json::json!("true")),
        _ => None,
    };
    for (value, expected) in [
        (serde_json::json!({"bind": "/yes"}), true),
        (serde_json::json!({"bind": "/no"}), false),
        (serde_json::json!({"bind": "/missing"}), false),
        (serde_json::json!({"bind": "/text"}), false),
        (serde_json::json!({"bind": "bad"}), false),
        (serde_json::json!(false), false),
        (serde_json::json!(true), true),
    ] {
        assert_eq!(super::resolve_flag(Some(&value), &data, true, false), expected, "{value}");
    }
    assert!(super::resolve_flag(None, &data, true, false));
}

#[test]
fn rich_controls_draw_through_the_kit_and_stay_within_the_panel() {
    let ctx = context();
    let texture = ctx.load_texture("package-picture", egui::ColorImage::filled([400, 20], egui::Color32::WHITE), Default::default());
    let prefix = "plugin-panel:guide:main";
    set_image(&ctx, prefix, "step.png", Some(egui::load::SizedTexture::from_handle(&texture)));
    let tree = json!({"control":"column", "id":"guide", "children":[
        {"control":"heading", "id":"title", "text":"A guided operation"},
        {"control":"paragraph", "id":"words", "text":"https://example.invalid is plain text. These words wrap within the panel. ".repeat(8)},
        {"control":"image", "id":"picture", "file":"step.png", "alt":"A step"}
    ]});
    let host = Host { prefix, data: &data, browse: None, read_once: "Read once." };
    frame(&ctx, Vec::new(), |ui| {
        ui.set_max_width(180.0);
        assert!(draw(ui, &tree, &host, &declared).unwrap().fired.is_empty());
    });
    for id in ["title", "words", "picture"] {
        let rect = solidcraft_ui_registry::rect_of(&format!("{prefix}:{id}")).unwrap();
        assert!(rect.width() <= 180.0, "{id}: {rect:?}");
    }
    let words = solidcraft_ui_registry::rect_of(&format!("{prefix}:words")).unwrap();
    assert!(words.height() > 40.0);
    set_image(&ctx, prefix, "step.png", None);
}
