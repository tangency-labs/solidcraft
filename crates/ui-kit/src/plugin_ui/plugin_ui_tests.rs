use serde_json::{Value, json};

use super::*;
use crate::test_support::{context, frame, pointer};

const ENTRIES: &[&str] = &["post", "set-peck", "set-depth"];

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
    let host = Host { prefix: "plugin-panel:drill:main", data: &data };
    let mut fired = Vec::new();
    let mut step = |events: Vec<egui::Event>| {
        frame(&ctx, events, |ui| fired.extend(draw(ui, &tree, &host, &declared).unwrap()));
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
    let host = Host { prefix: "plugin-panel:x:y", data: &data };
    let mut result = None;
    frame(&ctx, Vec::new(), |ui| result = Some(draw(ui, &tree, &host, &declared)));
    assert_eq!(result, Some(Err(Refusal::UnknownControl { control: "iframe".into() })));
    assert!(solidcraft_ui_registry::rect_of("plugin-panel:x:y:a").is_none());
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
