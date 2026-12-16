//! Managed navigator assets use the same snapshot and preferences as Preferences.
use crate::{SolveApp, policy::document::*};
use serde_json::Value;

type Prepared = Result<(Value, crate::prefs::NavigatorTexture, Option<String>), String>;

#[derive(Default)]
pub(crate) struct State {
    pending: Option<std::sync::mpsc::Receiver<Prepared>>,
    snapshot: Option<Value>,
    own: Option<(Value, crate::prefs::NavigatorStyle, crate::prefs::NavigatorTexture)>,
    mandatory: bool,
    pending_mandatory: bool,
    texture: crate::prefs::NavigatorTexture,
}

pub fn apply_view_navigator(app: &mut SolveApp, section: &Value) {
    apply_view_navigator_with_lock(app, section, false);
}

/// Apply an administrator-selected navigator, optionally locking it by mandatory policy.
pub fn apply_view_navigator_with_lock(app: &mut SolveApp, section: &Value, mandatory: bool) {
    app.managed_navigator.pending_mandatory = mandatory;
    let section = section.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    app.managed_navigator.pending = Some(rx);
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(move || {
        let _ = tx.send(prepare(&section));
    });
    #[cfg(target_arch = "wasm32")]
    {
        let _ = section;
        let _ = tx.send(Err("managed navigator requires the desktop app".into()));
    }
}

fn prepare(section: &Value) -> Prepared {
    let field = |key| section.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| format!("missing navigator {key}"));
    let (url, hash, body, texture) = (field(URL)?, field(SHA256)?, field(BODY)?, field(TEXTURE)?);
    let texture = match texture {
        "Modeled" | "modeled" => crate::prefs::NavigatorTexture::Modeled,
        "Themed" | "themed" => crate::prefs::NavigatorTexture::Themed,
        _ => return Err("unknown navigator texture".into()),
    };
    let path = crate::managed_fetch::cache_path("view-navigator", hash).ok_or("navigator cache unavailable")?;
    prepare_cached(&path, hash, body, texture, crate::managed_fetch::fetch_pinned(url, hash, MAX_DOCUMENT_BYTES))
}

pub(crate) fn prepare_cached(
    path: &std::path::Path,
    hash: &str,
    body: &str,
    texture: crate::prefs::NavigatorTexture,
    transfer: Result<Vec<u8>, String>,
) -> Prepared {
    let (bytes, warning) = match transfer {
        Ok(bytes) => (bytes, None),
        Err(error) => {
            use std::io::Read;
            let mut bytes = Vec::new();
            let cached = std::fs::File::open(path).and_then(|file| file.take((MAX_DOCUMENT_BYTES + 1) as u64).read_to_end(&mut bytes));
            if cached.is_err() || crate::managed_fetch::verify(&bytes, hash, MAX_DOCUMENT_BYTES).is_err() {
                return Err(error);
            }
            (bytes, Some(error))
        }
    };
    let snapshot = snapshot(&bytes, body)?;
    if warning.is_none() {
        let parent = path.parent().ok_or("navigator cache unavailable")?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        solidcraft_engine::io::write_atomic(path, &bytes, false).map_err(|e| e.to_string())?;
    }
    Ok((snapshot, texture, warning))
}

pub(crate) fn snapshot(bytes: &[u8], body: &str) -> Result<Value, String> {
    if bytes.len() > MAX_DOCUMENT_BYTES || body.len() > 256 {
        return Err("navigator design too large".into());
    }
    let doc = solidcraft_engine::io::read_design(bytes).map_err(|e| e.to_string())?;
    let session = solidcraft_engine::Session::opened(doc, None);
    crate::view_gizmo::Shape::of_body(&session, body).map(|shape| shape.to_json()).ok_or_else(|| "navigator body is missing or unsuitable".into())
}

pub(crate) fn locked(app: &SolveApp) -> bool {
    app.managed_navigator.snapshot.is_some() && app.managed_navigator.mandatory
}

pub(crate) fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(rx) = &app.managed_navigator.pending {
        match rx.try_recv() {
            Ok(result) => {
                app.managed_navigator.pending = None;
                match result {
                    Ok((snapshot, texture, warning)) => {
                        if app.managed_navigator.own.is_none() {
                            app.managed_navigator.own = Some((app.view_gizmo.stored(), app.preferences.navigator_style, app.preferences.navigator_texture));
                        }
                        app.managed_navigator.mandatory = app.managed_navigator.pending_mandatory;
                        app.view_gizmo.load(Some(&snapshot));
                        app.preferences.navigator_style = crate::prefs::NavigatorStyle::Custom;
                        app.preferences.navigator_texture = texture;
                        app.managed_navigator.snapshot = Some(snapshot);
                        app.managed_navigator.texture = texture;
                        crate::policy::enforce(app);
                        if let Some(reason) = warning {
                            crate::managed_fetch::notify_managed_failure(app, reason);
                        }
                    }
                    Err(reason) => crate::managed_fetch::notify_managed_failure(app, reason),
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Err(_) => {
                app.managed_navigator.pending = None;
                crate::managed_fetch::notify_managed_failure(app, "navigator worker stopped");
            }
        }
    }
    if !app.managed_navigator.mandatory
        && app.managed_navigator.snapshot.is_some()
        && (app.preferences.navigator_style != crate::prefs::NavigatorStyle::Custom
            || app.preferences.navigator_texture != app.managed_navigator.texture)
    {
        let style = app.preferences.navigator_style;
        let texture = app.preferences.navigator_texture;
        clear(app);
        app.preferences.navigator_style = style;
        app.preferences.navigator_texture = texture;
    }
    if locked(app) && let Some(snapshot) = &app.managed_navigator.snapshot {
        if app.view_gizmo.stored() != *snapshot {
            app.view_gizmo.load(Some(snapshot));
        }
        app.preferences.navigator_style = crate::prefs::NavigatorStyle::Custom;
        app.preferences.navigator_texture = app.managed_navigator.texture;
    }
}

#[cfg(test)]
impl State {
    pub(crate) fn lock_for_test(&mut self) {
        self.pending_mandatory = true;
    }

    pub(crate) fn pending_for_test(&mut self, rx: std::sync::mpsc::Receiver<Prepared>) {
        self.pending = Some(rx);
    }
}

/// Remove the managed override and return the person's navigator.
pub fn clear(app: &mut SolveApp) {
    if let Some((snapshot, style, texture)) = app.managed_navigator.own.take() {
        app.view_gizmo.load(Some(&snapshot));
        app.preferences.navigator_style = style;
        app.preferences.navigator_texture = texture;
    }
    app.managed_navigator = State::default();
}

pub(crate) fn stored(app: &SolveApp) -> Value {
    app.managed_navigator.own.as_ref().map_or_else(|| app.view_gizmo.stored(), |own| own.0.clone())
}

pub(crate) fn keep_own(app: &SolveApp, saved: &mut Value) {
    if let Some((_, style, texture)) = &app.managed_navigator.own {
        saved["preferences"]["navigator_style"] = serde_json::json!(style);
        saved["preferences"]["navigator_texture"] = serde_json::json!(texture);
    }
}
