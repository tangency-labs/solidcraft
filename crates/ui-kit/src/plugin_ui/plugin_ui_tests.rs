use serde_json::{Value, json};

use super::*;
use crate::test_support::{context, frame, pointer};

const ENTRIES: &[&str] = &["post", "set-peck", "set-depth", "set-notes"];

fn declared(name: &str) -> bool {
    ENTRIES.contains(&name)
}

/// A UI version 2 panel, in the old hand-written vocabulary.
fn v2_panel() -> Value {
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

/// The same panel as kit calls, plus what #35913 asked for (a paragraph, a heading, a picture)
/// and a control nobody wrote a plugin mapping for (`text_area`).
fn kit_panel() -> Value {
    json!({"control": "column", "id": "drill", "children": [
        {"control": "text", "id": "title", "text": "Peck drilling", "style": {"heading": "title"}},
        {"control": "text", "id": "lesson", "style": {"note": "lesson"},
         "text": "Peck drilling backs the drill out every few millimetres to clear chips. Use it for holes deeper than three diameters."},
        {"control": "image", "id": "figure", "source": "pictures/peck.png", "alt": "A drill pecking"},
        {"control": "checkbox", "id": "peck", "label": "Peck", "value": {"bind": "/peck"}, "on_change": "set-peck"},
        {"control": "row", "id": "depth-row", "text": "Peck depth", "children": [
            {"control": "slider", "id": "depth", "value": {"bind": "/depth"}, "range": {"start": 0.5, "end": 10.0},
             "options": {"step": 0.5}, "on_change": "set-depth", "enabled": {"bind": "/peck"}}
        ]},
        {"control": "text_area", "id": "notes", "label": "Notes", "value": "", "rows": 3, "limit": 400, "on_change": "set-notes"},
        {"control": "line", "id": "actions", "children": [
            {"control": "button", "id": "post", "label": "Post", "options": "primary", "on_press": "post"}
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

fn host<'a>(prefix: &'a str, data: &'a dyn Fn(&str) -> Option<Value>) -> Host<'a> {
    Host { prefix, data, files: None }
}

/// The schema and control list come from the `#[plugin]` signatures.
/// `SOLIDCRAFT_WRITE_PLUGIN_UI=1` (what `cargo xtask plugin-ui` sets) rewrites them.
#[test]
fn generated_plugin_ui_files_are_current() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin-ui");
    let mut list = String::from(
        "# Plugin UI controls\n\nGenerated from the kit's `#[plugin]` functions by `cargo xtask plugin-ui`. Each control is the kit function of its name; its args are the function's parameters.\n\n",
    );
    for export in KIT {
        let args: Vec<String> = export
            .params
            .iter()
            .filter_map(|param| match param.kind {
                Kind::Prop if (param.optional)() => Some(format!("`{}`?", param.name)),
                Kind::Prop => Some(format!("`{}`", param.name)),
                Kind::Value => Some(format!("`{}` (value, `on_change`)", param.name)),
                Kind::Children => Some("`children`".into()),
                Kind::Id => None,
            })
            .collect();
        list.push_str(&format!("- **`{}`**({}): {}\n", export.name, args.join(", "), export.doc));
    }
    let files = [("solidcraft-ui.schema.json", serde_json::to_string_pretty(&schema()).unwrap() + "\n"), ("controls.md", list)];
    let write = std::env::var_os("SOLIDCRAFT_WRITE_PLUGIN_UI").is_some();
    let mut stale = Vec::new();
    for (name, contents) in files {
        let path = dir.join(name);
        if write {
            std::fs::write(&path, &contents).unwrap();
        } else if std::fs::read_to_string(&path).ok().as_deref() != Some(contents.as_str()) {
            stale.push(name);
        }
    }
    assert!(stale.is_empty(), "stale plugin UI files {stale:?}: run `cargo xtask plugin-ui`");
}

#[test]
fn a_tree_outside_the_kit_is_refused_by_name() {
    assert_eq!(check(&kit_panel(), &declared), Ok(()));
    assert_eq!(check(&legacy::upgrade(&v2_panel()), &declared), Ok(()));
    let refused = |tree: Value| check(&tree, &declared).unwrap_err();
    assert_eq!(refused(json!({"control": "webview", "id": "a"})), Refusal::UnknownControl { control: "webview".into() });
    assert_eq!(
        refused(json!({"control": "button", "id": "a", "label": "Go", "options": "normal", "color": "red"})),
        Refusal::UnknownProp { control: "button".into(), prop: "color".into() }
    );
    assert_eq!(
        refused(json!({"control": "button", "id": "a", "options": "normal"})),
        Refusal::MissingProp { control: "button".into(), prop: "label".into() }
    );
    assert_eq!(
        refused(json!({"control": "button", "id": "a", "label": "Go", "options": "normal", "on_press": "format_disk"})),
        Refusal::UnknownEntry { id: "a".into(), entry: "on_press=format_disk".into() }
    );
    assert_eq!(
        refused(json!({"control": "button", "id": "a", "label": "Go", "options": "normal", "children": []})),
        Refusal::NoChildren { control: "button".into() }
    );
    assert_eq!(refused(json!({"control": "line", "id": "a", "children": [{"control": "line", "id": "a"}]})), Refusal::DuplicateId { id: "a".into() });
    let mut deep = json!({"control": "line", "id": "leaf"});
    for level in 0..MAX_DEPTH {
        deep = json!({"control": "column", "id": format!("c{level}"), "children": [deep]});
    }
    assert_eq!(refused(deep), Refusal::TooDeep);
}

#[test]
fn a_bad_value_is_refused_by_the_kit_type_itself() {
    let ctx = context();
    let tree = json!({"control": "button", "id": "a", "label": "Go", "options": "danger"});
    let mut result = None;
    frame(&ctx, Vec::new(), |ui| result = Some(draw(ui, &tree, VERSION, &host("plugin-panel:x:y", &data), &declared)));
    let Some(Err(Refusal::BadValue { control, prop, why })) = result else { panic!("{result:?}") };
    assert_eq!((control.as_str(), prop.as_str()), ("button", "options"));
    assert!(why.contains("unknown variant `danger`"), "{why}");
}

fn presses_and_changes(tree: &Value, version: u32) -> Vec<Fired> {
    let ctx = context();
    let host = host("plugin-panel:drill:main", &data);
    let mut fired = Vec::new();
    let mut step = |events: Vec<egui::Event>| {
        frame(&ctx, events, |ui| fired.extend(draw(ui, tree, version, &host, &declared).unwrap()));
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
    step(Vec::new());
    fired
}

#[test]
fn a_version_2_tree_draws_with_the_kit_and_sends_the_same_events() {
    let expected = vec![
        Fired { id: "post".into(), kind: EventKind::Press, entry: "post".into(), value: None },
        Fired { id: "peck".into(), kind: EventKind::Change, entry: "set-peck".into(), value: Some(json!(true)) },
    ];
    assert_eq!(presses_and_changes(&v2_panel(), 2), expected);
    assert_eq!(presses_and_changes(&kit_panel(), VERSION), expected);
}

#[test]
fn a_refused_tree_draws_nothing_and_sends_nothing() {
    let ctx = context();
    let tree = json!({"control": "column", "id": "a", "children": [{"control": "iframe", "id": "b"}]});
    let mut result = None;
    frame(&ctx, Vec::new(), |ui| result = Some(draw(ui, &tree, VERSION, &host("plugin-panel:x:y", &data), &declared)));
    assert_eq!(result, Some(Err(Refusal::UnknownControl { control: "iframe".into() })));
    assert!(solidcraft_ui_registry::rect_of("plugin-panel:x:y:a").is_none());
}

#[test]
fn toolbar_flags_resolve_with_disabled_missing_data() {
    let data = |path: &str| match path {
        "/yes" => Some(json!(true)),
        "/no" => Some(json!(false)),
        "/text" => Some(json!("true")),
        _ => None,
    };
    for (value, expected) in [
        (json!({"bind": "/yes"}), true),
        (json!({"bind": "/no"}), false),
        (json!({"bind": "/missing"}), false),
        (json!({"bind": "/text"}), false),
        (json!({"bind": "bad"}), false),
        (json!(false), false),
        (json!(true), true),
    ] {
        assert_eq!(super::resolve_flag(Some(&value), &data, true, false), expected, "{value}");
    }
    assert!(super::resolve_flag(None, &data, true, false));
}
