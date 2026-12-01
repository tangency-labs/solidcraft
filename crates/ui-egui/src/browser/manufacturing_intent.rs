//! The Manufacturing intent group of the Browser (#21070, RFC 0023): the design's intent items,
//! apart from the Bodies and the timeline, because they are not geometry and not features. The
//! group's eye is the View menu's Show manufacturing intent; each item has an eye of its own
//! (`intent.set` `visible`), separate from what it does (auto, on or off). The group is listed
//! only while the active setup's process has something to say.

use serde_json::json;

use super::{Actions, Row, Rows, Spec, is_open, node_row, rows_start_open, toggle};
use crate::SolveApp;

/// What the Browser calls a kind.
fn kind_label(app: &SolveApp, kind: &str) -> String {
    match kind {
        "print_bridge" => tr!(app, "ui.intent.kind_print_bridge").to_string(),
        other => other.replace('_', " "),
    }
}

pub(super) fn rows(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, _acts: &mut Actions) {
    let mode = app.session.doc.fabrication_mode();
    if mode.is_none() {
        return;
    }
    let entries = crate::dialogs_intent::computed(app).entries.clone();
    if entries.is_empty() {
        return;
    }
    let key = "manufacturing_intent";
    // Like the other folders, it starts closed while the Browser's rows do (Preferences › Layout).
    let start_open = rows_start_open(app);
    let open = is_open(app, key, start_open);
    let shown = app.intent_shown.get();
    let label = tr!(app, "ui.intent.folder").to_string();
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row { depth, fold: Some(open), eye: Some(shown), icon: "folder", label: &label, dim: !shown, ..Default::default() },
    );
    if r.fold || r.clicked {
        toggle(app, key, start_open);
    }
    if r.eye {
        let _ = app.run("intent.show", json!({"visible": !shown}));
    }
    if !open {
        return;
    }
    for e in entries {
        let first = e.target.first().cloned().unwrap_or_default();
        let item_key = format!("intent_item:{}:{}:{first}", e.kind, e.body);
        let text = format!("{} · {}{}", kind_label(app, &e.kind), e.instance, if e.detected { "" } else { " ⚠" });
        let r = node_row(
            rows,
            Spec { key: &item_key, ..Default::default() },
            Row { depth: depth + 1, eye: Some(e.visible), icon: "point", label: &text, dim: !e.visible || !shown || !e.active, ..Default::default() },
        );
        if r.eye {
            let _ = app.run("intent.set", json!({"body": e.instance, "kind": e.kind, "face": first, "visible": !e.visible}));
        }
    }
}
