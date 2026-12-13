//! A plugin's last failed run where the user looks: a banner at the top of its panels (#30451).
//! The window keeps the record itself, because a run computes on a copy of the session whose
//! plugin state the window never takes back.
use serde_json::Value;
use solidcraft_engine::Session;
use solidcraft_engine::plugin::run_failures::RunFailure;

/// Keep or forget a plugin's last failure after its `plugin.run` request finished with `reply`.
/// `request` is the control request's parameters (`{command, params}`). A live preview, a form
/// check that did not run the entry and a run refused only because the design moved on change
/// nothing.
pub(crate) fn note(session: &mut Session, request: &Value, reply: &Value) {
    let Some(params) = request.get("params") else { return };
    // A dialog's run that only checked its form against a changed design did not run the entry.
    let checked_only = reply.pointer("/result/form_validation").is_some_and(|check| !check.is_null());
    if params.get("preview") == Some(&Value::Bool(true)) || checked_only {
        return;
    }
    let Some(plugin) = params
        .get("path")
        .and_then(Value::as_str)
        .and_then(|path| std::path::Path::new(path).file_name())
        .and_then(|name| name.to_str())
        .filter(|id| solidcraft_engine::plugin::valid_id(id))
    else {
        return;
    };
    let entry = params.get("entry").and_then(Value::as_str).unwrap_or_default();
    if reply.get("ok") == Some(&Value::Bool(true)) {
        session.plugin_state.run_failures.clear(plugin);
        return;
    }
    if reply.get("kind").and_then(Value::as_str) == Some("stale_revision") {
        return;
    }
    let error = reply.get("error").and_then(Value::as_str).unwrap_or_default();
    let error = error.strip_prefix("plugin: ").unwrap_or(error).trim();
    if !error.is_empty() {
        session.plugin_state.run_failures.record(plugin, entry, error);
    }
}

/// Draw `failure` as a banner: the reason, Copy and a close (×). True when the user closed it.
pub(crate) fn banner(ui: &mut egui::Ui, plugin: &str, panel: &str, failure: &RunFailure) -> bool {
    let text = tr!("ui.plugin_run_failed", entry = &failure.entry, error = &failure.message);
    let handle = format!("plugin-run-failed:{plugin}:{panel}");
    let mut closed = false;
    ui.push_id(&handle, |ui| {
        crate::ui_kit::text(ui, &text, crate::ui_kit::Text::Error(&handle));
        ui.horizontal(|ui| {
            let copy = crate::ui_kit::button(ui, tr!("ui.copy"), crate::ui_kit::Button::Small);
            crate::scenario::publish_rect(&format!("{handle}:copy"), copy.rect);
            if copy.clicked() {
                ui.ctx().copy_text(failure.message.clone());
            }
            let close = crate::ui_kit::compact_button(ui, "×", tr!("ui.close"), true, false);
            crate::scenario::publish_rect(&format!("{handle}:close"), close.rect);
            closed = close.clicked();
        });
    });
    closed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(extra: Value) -> Value {
        let mut params = json!({"path": "/plugins/gears", "approval": "a", "entry": "pocket", "params": {}});
        if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
            params.extend(extra.clone());
        }
        json!({"command": "plugin.run", "params": params})
    }

    #[test]
    fn a_failed_reply_is_kept_and_a_successful_one_forgets_it() {
        let mut s = Session::default();
        note(&mut s, &request(json!({})), &json!({"ok": false, "error": "plugin: Gears used all 10 fuel it asks for and was stopped"}));
        let failure = s.plugin_state.run_failures.get("gears").cloned().unwrap();
        assert_eq!(failure.entry, "pocket");
        assert_eq!(failure.message, "Gears used all 10 fuel it asks for and was stopped");
        // A preview, a form check and a stale design neither keep nor forget it.
        note(&mut s, &request(json!({"preview": true})), &json!({"ok": true, "result": {}}));
        let checked = json!({"ok": true, "result": {"form_validation": {"revision": 2, "changed": true, "errors": {}}}});
        note(&mut s, &request(json!({"form_guard": {"document_id": "d", "revision": 1}})), &checked);
        note(&mut s, &request(json!({})), &json!({"ok": false, "error": "moved on", "kind": "stale_revision"}));
        assert_eq!(s.plugin_state.run_failures.get("gears"), Some(&failure));
        note(&mut s, &request(json!({})), &json!({"ok": true, "result": {}}));
        assert!(s.plugin_state.run_failures.is_empty());
    }

    #[test]
    fn a_request_without_a_plugin_folder_changes_nothing() {
        let mut s = Session::default();
        for request in [json!({}), json!({"params": {"path": "/"}}), json!({"params": {"path": "/plugins/Not An Id"}})] {
            note(&mut s, &request, &json!({"ok": false, "error": "x"}));
        }
        assert!(s.plugin_state.run_failures.is_empty());
    }
}
