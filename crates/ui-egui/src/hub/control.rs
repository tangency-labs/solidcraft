//! `ui.hub`: the Hub panel from the control channel. It reads the hub (its projects, which one is
//! shown, how each is synchronised) and changes it the way the settings window does, but never opens
//! a window: a script adds, removes and synchronises projects with its parameters alone.
//! Documented in `docs/control-protocol.md`.

use serde_json::{Value, json};

use super::config::{ProjectConfig, SyncMode, fresh_id_beside};
use super::source::{FieldKind, source_type};
use crate::SolveApp;

/// The longest name or setting value a script may give.
const MAX_TEXT: usize = 4096;

/// Run `ui.hub` with `p`; the hub as it is afterwards, or why `p` was refused. Nothing changes when
/// any part of `p` is refused.
pub(crate) fn control(app: &mut SolveApp, p: &Value) -> Result<Value, String> {
    let p = p.as_object().ok_or("ui.hub: parameters must be an object")?;
    const KEYS: [&str; 6] = ["open", "add", "remove", "sync", "project", "refresh"];
    if let Some(key) = p.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(format!("ui.hub: unknown parameter: {key}"));
    }
    let open = match p.get("open") {
        None => None,
        Some(v) => Some(v.as_bool().ok_or("ui.hub: open must be a boolean")?),
    };
    let project = match p.get("project") {
        None => None,
        Some(v) => Some(known(app, v.as_str().ok_or("ui.hub: project must be a project id")?)?),
    };
    let added = p.get("add").map(|v| added(app, v)).transpose()?;
    let removed = match p.get("remove") {
        None => None,
        Some(v) => Some(known(app, v.as_str().ok_or("ui.hub: remove must be a project id")?)?),
    };
    let sync = match p.get("sync") {
        None => None,
        Some(v) => {
            let mode = v.as_str().ok_or("ui.hub: sync must be manual, 15s, 30s, 1m, 5m, 15m, 1h or hub")?;
            Some(sync_mode(mode, project.is_some())?)
        }
    };
    let refresh = match p.get("refresh") {
        None => false,
        Some(v) => v.as_bool().ok_or("ui.hub: refresh must be a boolean")?,
    };

    // Every part was checked: now the changes, in a fixed order.
    let mut changed = false;
    if let Some(config) = added {
        app.preferences.hub_projects.push(config);
        changed = true;
    }
    if let Some(id) = &removed {
        app.preferences.hub_projects.retain(|c| &c.id != id);
        changed = true;
    }
    match (sync, &project) {
        (Some(mode), Some(id)) => {
            if let Some(config) = app.preferences.hub_projects.iter_mut().find(|c| &c.id == id) {
                config.sync = mode;
            }
            changed = true;
        }
        (Some(Some(mode)), None) => app.preferences.hub_sync = mode,
        _ => {}
    }
    if changed {
        app.hub.reload = true;
    }
    if let Some(open) = open {
        app.hub.open = open;
    }
    if let Some(id) = project.as_deref().filter(|_| sync.is_none()) {
        app.hub.show_project = Some(id.to_string());
    }
    if refresh {
        app.hub.refresh_all = true;
    }
    Ok(state(app))
}

/// `id` when a project the caller may reach has it.
fn known(app: &SolveApp, id: &str) -> Result<String, String> {
    if app.preferences.hub_projects.iter().any(|c| c.id == id && reachable(c)) { Ok(id.to_string()) } else { Err(format!("ui.hub: no project {id}")) }
}

/// Whether a caller confined to some folders (`vfs::current_scope`) may see or add `project`:
/// each of its folder settings is inside them. A caller with no scope sees every project; one with
/// a scope never learns a folder outside it, not even that a project reads it.
fn reachable(project: &ProjectConfig) -> bool {
    let Some(scope) = solidcraft_engine::io::vfs::current_scope() else { return true };
    let Some(kind) = source_type(&project.source) else { return false };
    kind.fields().iter().filter(|f| f.kind == FieldKind::Folder).all(|f| scope.check(project.setting(f.key)).is_ok())
}

/// The project `add` describes, checked: a source this build has, its required settings given and
/// no secret among them, a name and settings of sane length.
fn added(app: &SolveApp, v: &Value) -> Result<ProjectConfig, String> {
    let v = v.as_object().ok_or("ui.hub: add must be an object with source, and name, settings, sync if wanted")?;
    if let Some(key) = v.keys().find(|k| !["source", "name", "settings", "sync"].contains(&k.as_str())) {
        return Err(format!("ui.hub: add: unknown key: {key}"));
    }
    let source = v.get("source").and_then(Value::as_str).ok_or("ui.hub: add needs a source (folder)")?;
    let kind = source_type(source).filter(|t| t.available()).ok_or_else(|| format!("ui.hub: add: no source {source} in this build"))?;
    let mut settings = std::collections::BTreeMap::new();
    if let Some(given) = v.get("settings") {
        for (key, value) in given.as_object().ok_or("ui.hub: add: settings must be an object of texts")? {
            let field = kind.fields().iter().find(|f| f.key == key).ok_or_else(|| format!("ui.hub: add: {source} has no setting {key}"))?;
            if field.kind == FieldKind::Secret {
                return Err(format!("ui.hub: add: {key} is a secret: type it in the hub's settings"));
            }
            let text = value.as_str().filter(|t| t.len() <= MAX_TEXT && !t.chars().any(char::is_control));
            settings.insert(key.clone(), text.ok_or_else(|| format!("ui.hub: add: {key} must be a short text"))?.to_string());
        }
    }
    if let Some(field) = kind.fields().iter().find(|f| f.required && settings.get(f.key).is_none_or(|v| v.trim().is_empty())) {
        return Err(format!("ui.hub: add: {source} needs the setting {}", field.key));
    }
    let name = match v.get("name") {
        None => kind.default_name(&settings),
        Some(n) => n
            .as_str()
            .filter(|t| t.len() <= MAX_TEXT && !t.chars().any(char::is_control))
            .ok_or("ui.hub: add: name must be a short text")?
            .trim()
            .to_string(),
    };
    let sync = match v.get("sync") {
        None => None,
        Some(s) => sync_mode(s.as_str().ok_or("ui.hub: add: sync must be a text")?, true)?,
    };
    let live: Vec<&str> = app.hub.projects.iter().map(|p| p.config.id.as_str()).collect();
    let id = fresh_id_beside(&app.preferences.hub_projects, &live);
    let project = ProjectConfig { id, name, source: source.to_string(), settings, sync };
    if !reachable(&project) {
        return Err("ui.hub: add: the folder is outside the folders this caller may use".into());
    }
    Ok(project)
}

/// A synchronisation as a script names it. `hub` (only for a project) follows the hub's.
fn sync_mode(mode: &str, project: bool) -> Result<Option<SyncMode>, String> {
    if project && mode == "hub" {
        return Ok(None);
    }
    SyncMode::from_id(mode).map(Some).ok_or_else(|| format!("ui.hub: no synchronisation {mode}"))
}

/// The hub as a script reads it.
fn state(app: &SolveApp) -> Value {
    let hub = &app.hub;
    let projects: Vec<Value> = app
        .preferences
        .hub_projects
        .iter()
        .filter(|c| reachable(c))
        .map(|c| {
            let live = hub.projects.iter().find(|p| p.config.id == c.id);
            json!({
                "id": c.id,
                "name": c.name,
                "source": c.source,
                "settings": c.settings,
                "sync": c.sync.map_or("hub", SyncMode::id),
                "files": live.map(|p| p.tree.nodes.iter().filter(|n| !n.is_folder()).count()),
                "reading": live.is_some_and(|p| p.scanning.is_some()),
                "error": live.and_then(|p| p.error.clone()),
            })
        })
        .collect();
    let shown = hub.projects.get(hub.active).filter(|p| reachable(&p.config)).map(|p| p.config.id.clone());
    json!({ "open": hub.open, "sync": app.preferences.hub_sync.id(), "shown": shown, "projects": projects })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> SolveApp {
        SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default())
    }

    #[test]
    fn a_folder_project_is_added_synchronised_and_removed_without_a_window() {
        let mut app = app();
        let state = control(&mut app, &json!({"add": {"source": "folder", "settings": {"path": "D:/Parts/Fasteners"}}, "open": true})).unwrap();
        assert_eq!(state["projects"][0]["name"], "Fasteners");
        assert!(app.hub.open && app.hub.reload && app.hub.settings.is_none());
        let id = state["projects"][0]["id"].as_str().unwrap().to_string();
        control(&mut app, &json!({"sync": "5m", "project": id})).unwrap();
        assert_eq!(app.preferences.hub_projects[0].sync, Some(SyncMode::from_id("5m").unwrap()));
        control(&mut app, &json!({"sync": "15s"})).unwrap();
        assert_eq!(app.preferences.hub_sync.id(), "15s");
        let state = control(&mut app, &json!({"sync": "hub", "project": id})).unwrap();
        assert_eq!(state["projects"][0]["sync"], "hub");
        control(&mut app, &json!({"remove": id})).unwrap();
        assert!(app.preferences.hub_projects.is_empty());
    }

    /// A caller confined to some folders sees and adds only projects inside them.
    #[test]
    fn a_confined_caller_sees_and_adds_only_projects_inside_its_folders() {
        let mut app = app();
        let base = std::env::temp_dir().join(format!("solidcraft-hub-scope-{}", std::process::id()));
        let (inside, outside) = (base.join("inside"), base.join("outside"));
        for dir in [&inside, &outside] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
        control(&mut app, &json!({"add": {"source": "folder", "settings": {"path": path(&outside)}}})).unwrap();
        let scope = solidcraft_engine::io::vfs::PathScope::new([inside.clone()]);
        solidcraft_engine::io::vfs::scoped(Some(scope), || {
            let state = control(&mut app, &json!({})).unwrap();
            assert_eq!(state["projects"], json!([]), "the outside folder is not told");
            assert!(control(&mut app, &json!({"remove": "p1"})).is_err());
            assert!(control(&mut app, &json!({"add": {"source": "folder", "settings": {"path": path(&outside)}}})).is_err());
            let state = control(&mut app, &json!({"add": {"source": "folder", "settings": {"path": path(&inside)}}})).unwrap();
            assert_eq!(state["projects"].as_array().map(Vec::len), Some(1));
        });
        assert_eq!(app.preferences.hub_projects.len(), 2);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn hostile_parameters_change_nothing() {
        let mut app = app();
        for p in [
            json!(null),
            json!([]),
            json!({"nope": 1}),
            json!({"open": "yes"}),
            json!({"add": {"source": "folder"}}),
            json!({"add": {"source": "folder", "settings": {"path": "  "}}}),
            json!({"add": {"source": "ftp", "settings": {"path": "x"}}}),
            json!({"add": {"source": "folder", "settings": {"path": "x", "token": "y"}}}),
            json!({"add": {"source": "folder", "settings": {"path": "a\u{0}b"}}}),
            json!({"add": {"source": "folder", "settings": {"path": "x"}}, "remove": "p9"}),
            json!({"sync": "2d"}),
            json!({"sync": "hub"}),
            json!({"project": 3}),
        ] {
            assert!(control(&mut app, &p).is_err(), "{p}");
            assert!(app.preferences.hub_projects.is_empty() && !app.hub.reload, "{p}");
        }
    }
}
