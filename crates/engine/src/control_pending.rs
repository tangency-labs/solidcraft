//! What SolidCraft's requests do when they outlast their wait (docs/control-protocol.md, #1618), as
//! a [`solidcraft_control::Effect`]: nothing (it only reads), write a file (an export or a save),
//! or change the design. The app's control server and the bridged MCP server both say it.

use serde_json::Value;
use solidcraft_control::Effect;

/// Control methods that only read: a timed-out one changes nothing when it finishes.
/// (`ui.screenshot` with a `path`, and `ui.render`, write a file: see [`effect`].)
const READ_METHODS: &[&str] = &[
    "assistant.list",
    "assistant.read",
    "assistant.wait",
    "control.pending",
    "control.subscribe",
    "document.export",
    "document.inspect",
    "document.revision",
    "engine.commands",
    "ui.at",
    "ui.describe",
    "ui.handles",
    "ui.inspect",
    "ui.selection",
    "ui.sketchToScreen",
    "ui.triad",
    "ui.worldToScreen",
];

/// Commands that write a file and leave the design as it is. `file.save` and `file.save_as`
/// count: they mark the design saved, but change nothing in it. The library ones write a library's
/// files.
const FILE_COMMANDS: &[&str] = &[
    "assembly.propagate",
    "file.copy_with_links",
    "file.export",
    "file.save",
    "file.save_all",
    "file.save_as",
    "file.save_mesh",
    "library.create",
    "library.entry.add",
    "library.entry.copy",
    "library.entry.edit",
    "library.entry.remove",
];

/// Commands that write a file only when given an `output_path`.
#[rustfmt::skip]
const OUTPUT_PATH_COMMANDS: &[&str] = &[
    "motion.load_case",
    "motion.motor_check",
    "motion.simulate",
];

/// Commands that only read the design (inspection, lists, measurements, a search of the
/// Browser by name, the list of links).
pub fn command_reads_only(id: &str) -> bool {
    let id = crate::find_command(id).map_or(id, |c| c.id);
    id.starts_with("inspect.")
        || id.starts_with("model.")
        || id.ends_with(".inspect")
        || id.ends_with(".list")
        || id == "document.revision"
        || id == "view.status_items"
        || matches!(
            id,
            "doc.info"
                | "document.inspect"
                | "engine.commands"
                | "engine.describe"
                | "browser.find"
                | "annotation.graphics.read"
                | "component.links"
                | "pointcloud.deviation"
                | "render.status"
                | "render.backends"
                | "render.settings.get"
                | "file.slicers"
                | "file.apps"
                | "tolerance.study.evaluate"
                | "tolerance.study.simulate"
                | "timeline.inspect_pick"
        )
}

/// What the command `id` with `params` does: an export that is given a `path` (`*.export*`, as
/// `sketch.export_dxf` or `parameters.export`) or a save writes a file; without a path an export
/// only answers with its contents. `file.locks` lists lock files, and deletes the stale ones only
/// when `prune_stale` is true: a write of files, never a change to the design. `motion.simulate`,
/// `motion.load_case` and `motion.motor_check` given an `output_path` write their result there.
pub fn command_effect(id: &str, params: &Value) -> Effect {
    let id = crate::find_command(id).map_or(id, |c| c.id);
    if id == "file.locks" {
        return if params.get("prune_stale").and_then(Value::as_bool) == Some(true) { Effect::WritesFile } else { Effect::ReadsOnly };
    }
    if id == "inspect.compare" && params.get("color").is_some_and(|c| !matches!(c, Value::Null | Value::Bool(false))) {
        return Effect::Changes;
    }
    // One file for each part, into a `folder`.
    if id == "file.export_parts" {
        return if params.get("dry_run").and_then(Value::as_bool) == Some(true) { Effect::ReadsOnly } else { Effect::WritesFile };
    }
    let exports = id.split('.').skip(1).any(|part| part.starts_with("export"));
    let given = |key: &str| params.get(key).is_some_and(|p| !p.is_null());
    if FILE_COMMANDS.contains(&id) || (exports && given("path")) || (OUTPUT_PATH_COMMANDS.contains(&id) && given("output_path")) {
        Effect::WritesFile
    } else if command_reads_only(id) || exports {
        Effect::ReadsOnly
    } else {
        Effect::Changes
    }
}

/// What the request `method` with `params` does when it finishes. Renders and screenshots
/// change nothing in the design; given a `path` they write it.
pub fn effect(method: &str, params: &Value) -> Effect {
    match method {
        "engine.execute" | "command" => match params.get("command").or_else(|| params.get("id")).and_then(Value::as_str) {
            Some(id) => command_effect(id, params.get("params").unwrap_or(&Value::Null)),
            None => Effect::Changes,
        },
        "ui.render" => Effect::WritesFile,
        "ui.screenshot" if params.get("path").is_some_and(|p| !p.is_null()) => Effect::WritesFile,
        "ui.screenshot" => Effect::ReadsOnly,
        "ui.help" if params.get("item").is_none_or(Value::is_null) => Effect::ReadsOnly,
        "control.joint_drive" if params.get("action").and_then(Value::as_str) != Some("finish") => Effect::ReadsOnly,
        m if READ_METHODS.contains(&m) => Effect::ReadsOnly,
        _ => Effect::Changes,
    }
}

/// Whether the request `method` with `params` only reads.
pub fn reads_only(method: &str, params: &Value) -> bool {
    effect(method, params) == Effect::ReadsOnly
}

/// The request in a message: "`engine.execute` (solid.fillet)", or just "`ui.inspect`".
pub fn describe(method: &str, params: &Value) -> String {
    let command = matches!(method, "engine.execute" | "command")
        .then(|| params.get("command").or_else(|| params.get("id")).and_then(Value::as_str))
        .flatten()
        .filter(|c| c.len() <= 128);
    match command {
        Some(c) => format!("`{method}` ({c})"),
        None => format!("`{}`", method.chars().take(128).collect::<String>()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_finishing_an_interactive_joint_drive_changes_the_design() {
        for action in ["begin", "update", "cancel"] {
            assert_eq!(effect("control.joint_drive", &json!({"action": action})), Effect::ReadsOnly);
        }
        assert_eq!(effect("control.joint_drive", &json!({"action": "finish"})), Effect::Changes);
    }

    #[test]
    fn reads_are_told_from_changes() {
        for (m, p) in [
            ("ui.inspect", json!({})),
            ("ui.describe", json!({"all":true})),
            ("ui.screenshot", json!({})),
            ("ui.help", json!({})),
            ("ui.help", json!({"item": null})),
            ("document.export", json!({})),
            ("document.inspect", json!({"measure": true})),
            ("engine.execute", json!({"command": "sketch.inspect"})),
            ("engine.execute", json!({"command": "view.status_items", "params": {}})),
            ("engine.execute", json!({"command": "inspect.measure"})),
            ("engine.execute", json!({"command": "model.edges", "params": {"body": "Body1"}})),
            ("engine.execute", json!({"command": "doc.info"})),
            ("engine.execute", json!({"command": "engine.describe", "params": {"command": "solid.box"}})),
            ("engine.execute", json!({"command": "browser.find", "params": {"text": "Plate"}})),
            ("engine.execute", json!({"command": "annotation.graphics.read", "params": {"feature": 7}})),
            ("engine.execute", json!({"command": "component.links", "params": {}})),
            ("engine.execute", json!({"command": "pointcloud.deviation", "params": {"mesh": "Scan", "body": "Box"}})),
            ("engine.execute", json!({"command": "parameters.export", "params": {"format": "csv"}})),
            ("engine.execute", json!({"command": "tolerance.study.evaluate"})),
            ("engine.execute", json!({"command": "file.export_parts", "params": {"folder": "/tmp/parts", "dry_run": true}})),
        ] {
            assert!(reads_only(m, &p), "{m} {p}");
            assert_eq!(effect(m, &p), Effect::ReadsOnly, "{m} {p}");
        }
        for (m, p) in [
            ("engine.execute", json!({"command": "solid.fillet"})),
            // Evaluating a study reads; a command that saves one would not.
            ("engine.execute", json!({"command": "tolerance.study.create"})),
            ("engine.execute", json!({})),
            ("engine.batch", json!({"commands": []})),
            ("ui.click", json!({"x": 1, "y": 2})),
            ("ui.intent", json!({"intents":[]})),
            ("ui.help", json!({"item": "about"})),
            ("ui.help", json!({"item": "report"})),
            ("ui.help", json!({"item": "updates"})),
            ("ui.help", json!({"item": "install_cli"})),
            ("ui.help", json!({"item": ""})),
            ("ui.help", json!({"item": false})),
            ("ui.help", json!({"item": 0})),
            ("ui.help", json!({"item": []})),
            ("ui.help", json!({"item": {}})),
            ("app.quit", json!({})),
            ("document.import", json!({"text": "{}"})),
            ("document.saved", json!({"revision": 1})),
            ("document.close", json!({"document_id": "current"})),
        ] {
            assert!(!reads_only(m, &p), "{m} {p}");
            assert_eq!(effect(m, &p), Effect::Changes, "{m} {p}");
        }
        assert_eq!(describe("engine.execute", &json!({"command": "solid.fillet"})), "`engine.execute` (solid.fillet)");
        assert_eq!(describe("ui.inspect", &json!({})), "`ui.inspect`");
    }

    /// An export or a save writes a file and leaves the design as it is (#1989: a STEP export
    /// is not said to "still apply").
    #[test]
    fn file_writers_are_told_apart() {
        for (m, p) in [
            ("engine.execute", json!({"command": "file.export", "params": {"path": "/tmp/a.step"}})),
            ("engine.execute", json!({"command": "file.export_parts", "params": {"folder": "/tmp/parts"}})),
            ("engine.execute", json!({"command": "file.save", "params": {}})),
            ("engine.execute", json!({"command": "file.save_as", "params": {"path": "/tmp/a.solidcraft"}})),
            ("engine.execute", json!({"command": "file.save_mesh", "params": {"path": "/tmp/a.stl"}})),
            ("engine.execute", json!({"command": "file.copy_with_links", "params": {"folder": "/tmp/copies", "copy": []}})),
            ("engine.execute", json!({"command": "sketch.export_dxf", "params": {"path": "/tmp/a.dxf"}})),
            ("engine.execute", json!({"command": "library.create", "params": {"place": "/tmp/shop", "name": "Shop"}})),
            ("engine.execute", json!({"command": "library.entry.add", "params": {"library": "user.shop"}})),
            ("engine.execute", json!({"command": "library.entry.copy", "params": {"entry": "user.shop/material-steel", "to": "user.shop"}})),
            ("engine.execute", json!({"command": "library.entry.edit", "params": {"entry": "user.shop/material-steel"}})),
            ("engine.execute", json!({"command": "library.entry.remove", "params": {"entry": "user.shop/material-steel"}})),
            ("engine.execute", json!({"command": "motion.simulate", "params": {"duration": 1, "output_path": "/tmp/run.json"}})),
            ("ui.render", json!({"path": "/tmp/a.png"})),
            ("ui.screenshot", json!({"path": "/tmp/a.png"})),
        ] {
            assert_eq!(effect(m, &p), Effect::WritesFile, "{m} {p}");
            assert!(!reads_only(m, &p), "{m} {p}");
        }
        // Listing what Copy Design with Links would copy only reads.
        assert_eq!(effect("engine.execute", &json!({"command": "file.copy_with_links.list", "params": {}})), Effect::ReadsOnly);
        // A simulation given no output path writes no file.
        for params in [json!({"duration": 1}), json!({"duration": 1, "output_path": null})] {
            let p = json!({"command": "motion.simulate", "params": params});
            assert_ne!(effect("engine.execute", &p), Effect::WritesFile, "{p}");
        }
        assert!(
            Effect::WritesFile.when_done("design").contains("will still write the file") && !Effect::WritesFile.when_done("design").contains("apply")
        );
        assert!(Effect::Changes.when_done("design").contains("will still apply"));
        assert!(Effect::ReadsOnly.when_done("design").contains("nothing changes"));
    }

    /// `file.locks` only looks until it is told to prune: then it deletes lock files (#24214),
    /// which is a write of files, never a change to the design, and never a plain read.
    #[test]
    fn file_locks_writes_files_only_when_it_prunes() {
        let call = |params: Value| json!({"command": "file.locks", "params": params});
        for params in [json!({"folder": "/work"}), json!({"folder": "/work", "prune_stale": false}), json!({"folder": "/work", "prune_stale": null})]
        {
            let p = call(params);
            assert_eq!(effect("engine.execute", &p), Effect::ReadsOnly, "{p}");
            assert!(reads_only("engine.execute", &p), "{p}");
        }
        let p = call(json!({"folder": "/work", "prune_stale": true}));
        assert_eq!(effect("engine.execute", &p), Effect::WritesFile, "{p}");
        assert!(!reads_only("engine.execute", &p), "{p}");
        // A value that is not a switch is refused by the command and never counts as a prune.
        assert_eq!(command_effect("file.locks", &json!({"prune_stale": "true"})), Effect::ReadsOnly);
        assert_eq!(command_effect("file.locks", &Value::Null), Effect::ReadsOnly);
    }

    /// A part load case given an `output_path` writes its file; without one, or with a null one, it
    /// writes nothing (#24244).
    #[test]
    fn a_load_case_with_an_output_path_is_a_file_write() {
        let run = |params: Value| json!({"command": "motion.load_case", "params": params});
        for path in ["/tmp/case.json", "/tmp/case.csv", "case.csv"] {
            let p = run(json!({"occurrence": "Arm", "simulation": {"duration": 1}, "output_path": path}));
            assert_eq!(effect("engine.execute", &p), Effect::WritesFile, "{p}");
            assert!(!reads_only("engine.execute", &p), "{p}");
        }
        for params in [
            json!({"occurrence": "Arm", "simulation": {"duration": 1}}),
            json!({"occurrence": "Arm", "simulation": {"duration": 1}, "output_path": null}),
        ] {
            let p = run(params);
            assert_ne!(effect("engine.execute", &p), Effect::WritesFile, "{p}");
        }
        // The simulation's own output path is not what a load case writes to.
        let p = run(json!({"occurrence": "Arm", "simulation": {"duration": 1, "output_path": "/tmp/run.json"}}));
        assert_ne!(effect("engine.execute", &p), Effect::WritesFile, "{p}");
        // A motor check writes and reads by the same rule (#44185).
        let check = |params: Value| json!({"command": "motion.motor_check", "params": params});
        assert_eq!(effect("engine.execute", &check(json!({"output_path": "check.csv"}))), Effect::WritesFile);
        assert_ne!(effect("engine.execute", &check(json!({"simulation": {"duration": 1}}))), Effect::WritesFile);
    }

    /// The Assistant bridge (#23624): listing and reading only look; sending and stopping change
    /// the app, so a timed-out one is never said to be harmless.
    #[test]
    fn assistant_bridge_reads_are_told_from_its_changes() {
        for m in ["assistant.list", "assistant.read", "assistant.wait"] {
            assert!(reads_only(m, &json!({})), "{m}");
            assert_eq!(effect(m, &json!({"document": "a"})), Effect::ReadsOnly, "{m}");
        }
        for m in ["assistant.send", "assistant.stop", "assistant.reset"] {
            assert!(!reads_only(m, &json!({})), "{m}");
            assert_eq!(effect(m, &json!({"prompt": "x"})), Effect::Changes, "{m}");
        }
        // Never an approval method: nothing here lets a client answer for the person.
        for m in ["assistant.approve", "assistant.permission"] {
            assert_eq!(effect(m, &json!({})), Effect::Changes, "{m}");
        }
        assert_eq!(describe("assistant.send", &json!({"prompt": "secret words"})), "`assistant.send`");
    }
}
