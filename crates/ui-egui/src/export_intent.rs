//! What an export says about manufacturing intent (#21070, RFC 0023): the file matches the screen.
//! With an active setup and the view's "Show manufacturing intent" on, the exports write that
//! setup's intent on their own copy (`manufacturing_intent: true`, as `intent.setup.export` does);
//! otherwise they write the plain design. The export dialogs say so in one line and offer "Export
//! the plain design instead" for that export alone, which is not remembered.

use serde_json::{Value, json};

use crate::SolveApp;

/// The active setup, when the view shows its intent and it has a process to apply.
fn shown_setup(app: &SolveApp) -> Option<&solidcraft_engine::doc::IntentSetup> {
    app.intent_shown.get().then(|| app.session.doc.active_setup()).flatten().filter(|setup| !setup.process.is_none())
}

/// Whether an export writes the active setup's intent now.
pub(crate) fn applies(app: &SolveApp) -> bool {
    shown_setup(app).is_some()
}

/// How many of a kind, as the line says it.
fn items(app: &SolveApp, kind: &str, count: usize) -> String {
    match kind {
        "print_bridge" if count == 1 => tr!(app, "ui.intent.export_print_bridge_one", count = &count.to_string()).to_string(),
        "print_bridge" => tr!(app, "ui.intent.export_print_bridge_other", count = &count.to_string()).to_string(),
        other => format!("{count} {}", other.replace('_', " ")),
    }
}

/// The one line an export dialog shows when the intent is included, such as "Includes manufacturing
/// intent from setup Print, FDM: 1 print bridge".
pub(crate) fn line(app: &SolveApp) -> Option<String> {
    let setup = shown_setup(app)?;
    let mut counts: Vec<(String, usize)> = Vec::new();
    for entry in crate::dialogs_intent::computed(app).entries.iter().filter(|e| e.active && e.suggestion.is_some()) {
        match counts.iter_mut().find(|(kind, _)| *kind == entry.kind) {
            Some((_, n)) => *n += 1,
            None => counts.push((entry.kind.clone(), 1)),
        }
    }
    let summary = if counts.is_empty() {
        tr!(app, "ui.intent.export_none").to_string()
    } else {
        counts.iter().map(|(kind, n)| items(app, kind, *n)).collect::<Vec<_>>().join(", ")
    };
    let process = setup.process.name().to_uppercase();
    Some(tr!(app, "ui.intent.export_includes", name = &setup.name, process = &process, items = &summary).to_string())
}

/// `file.export`'s `manufacturing_intent` for a file `name` (a path or a format): true when the view
/// shows the active setup's intent and the format carries it (STL, 3MF and STEP), else left out so
/// the plain design is written.
pub(crate) fn with_export_intent(app: &SolveApp, name: &str, params: &mut Value) {
    let carries = matches!(
        solidcraft_engine::io::Format::from_name(name),
        Ok(solidcraft_engine::io::Format::StlBinary
            | solidcraft_engine::io::Format::StlAscii
            | solidcraft_engine::io::Format::ThreeMf
            | solidcraft_engine::io::Format::ThreeMfTagged
            | solidcraft_engine::io::Format::Step)
    );
    if carries && applies(app) {
        params["manufacturing_intent"] = json!(true);
    }
}

/// After an export that asked for the intent: the same line the dialogs show, kept in Messages.
pub(crate) fn noted(app: &mut SolveApp, params: &Value) {
    if params.get("manufacturing_intent") == Some(&json!(true))
        && let Some(line) = line(app)
    {
        app.messages.push(&line, false, crate::now_ms());
    }
}
