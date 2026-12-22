//! A section view's label can now hide its cutting line on the parent view, apart from its letter
//! (#32740): `"show_cutting_line": false`, saved only when the line is hidden. A section whose letter
//! is hidden now keeps its cutting line and arrows, where the last release (v0.69.0) drew neither. So
//! an older drawing's shown labels with a hidden letter are marked as it opens, and it draws and
//! prints as it did until the line is shown. v0.69.0 doesn't know the key: it warns about the newer
//! format, sets aside only the marked section views and what is on them, keeps them through a save,
//! and opens the rest.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(views) = v.get_mut("views").and_then(Value::as_array_mut) else { return Ok(()) };
    for view in views {
        if view.get("kind").and_then(|kind| kind.get("section")).is_none() {
            continue;
        }
        let Some(label) = view.get_mut("label").and_then(Value::as_object_mut) else { continue };
        let is_off = |key: &str| label.get(key) == Some(&Value::Bool(false));
        if is_off("show_letter") && !is_off("shown") {
            label.insert("show_cutting_line".into(), Value::Bool(false));
        }
    }
    Ok(())
}
