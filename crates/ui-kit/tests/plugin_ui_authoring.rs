//! The frozen UI version 2 plugin-author builders and `panel!` macro (plugin-ui/solidcraft_ui.rs)
//! still compile, and the trees they make are still taken: through `legacy::upgrade`, as the app
//! reads a `ui_version` 2 panel. Plugins that copied the file keep building and drawing.

use serde_json::{Value, json};
use solidcraft_ui_kit::plugin_ui::{check, legacy};

#[allow(dead_code)]
#[macro_use]
mod author_types {
    include!("../plugin-ui/solidcraft_ui.rs");
}
use author_types::*;

fn declared(name: &str) -> bool {
    ["post", "set-peck", "set-depth"].contains(&name)
}

/// A version 2 tree checked as the app checks it before drawing.
fn check_v2(tree: &Value) -> Result<(), solidcraft_ui_kit::plugin_ui::Refusal> {
    check(&legacy::upgrade(tree, "plugin-panel:drill:main"), &declared)
}

#[test]
fn the_generated_builders_make_a_tree_the_vocabulary_takes() {
    let tree = Column::new("drill")
        .child(Label::new("title").text("Peck drilling").role("heading").into_json())
        .child(Checkbox::new("peck").label("Peck").value(Bind("/peck")).on_change("set-peck").into_json())
        .child(Button::new("post").label("Post").tone("primary").on_press("post").into_json())
        .into_json();
    assert_eq!(check_v2(&tree), Ok(()));
}

#[test]
fn the_panel_macro_writes_the_same_tree_as_the_json() {
    let tree: Value = panel! {
        column(id = "drill") {
            label(id = "title", text = "Peck drilling", role = "heading")
            checkbox(id = "peck", label = "Peck", value = Bind("/peck"), on_change = "set-peck")
            slider(id = "depth", label = "Peck depth", min = 0.5, max = 10, step = 0.5, value = Bind("/depth"), on_change = "set-depth")
            line(id = "actions") {
                button(id = "post", label = "Post", tone = "primary", on_press = "post")
            }
        }
    };
    let json = json!({"control": "column", "id": "drill", "children": [
        {"control": "label", "id": "title", "text": "Peck drilling", "role": "heading"},
        {"control": "checkbox", "id": "peck", "label": "Peck", "value": {"bind": "/peck"}, "on_change": "set-peck"},
        {"control": "slider", "id": "depth", "label": "Peck depth", "min": 0.5, "max": 10, "step": 0.5,
         "value": {"bind": "/depth"}, "on_change": "set-depth"},
        {"control": "line", "id": "actions", "children": [
            {"control": "button", "id": "post", "label": "Post", "tone": "primary", "on_press": "post"}
        ]}
    ]});
    assert_eq!(tree, json);
    assert_eq!(check_v2(&tree), Ok(()));
}
