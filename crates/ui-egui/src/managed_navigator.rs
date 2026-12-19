//! An organization's view navigator (#32280): a design named by the managed configuration, shown
//! through the same snapshot and preferences as a navigator chosen in Preferences.
//!
//! It is a default. A person who has a navigator of their own, or who changes the one shown here,
//! keeps their choice; only the `NavigatorStyle` policy locks it.
use crate::{
    SolveApp,
    policy::document::*,
    prefs::{NavigatorStyle, NavigatorTexture},
};
use serde_json::Value;

type Prepared = Result<(Value, NavigatorTexture, Option<String>), String>;

/// The preferences file's flag for a person who changed the organization's navigator.
const CHOSEN: &str = "navigator_chosen";

#[derive(Default)]
pub(crate) struct State {
    pending: Option<std::sync::mpsc::Receiver<Prepared>>,
    /// The last navigator that was downloaded, checked and read.
    offered: Option<(Value, NavigatorTexture)>,
    shown: Option<Shown>,
    /// The person changed the organization's navigator, so it is not shown again.
    chosen: bool,
}

/// What the organization's navigator stands in for while it shows.
struct Shown {
    gizmo: Value,
    /// `None` while a policy sets the style: the policy keeps the person's own.
    style: Option<NavigatorStyle>,
    texture: NavigatorTexture,
    /// The shown snapshot's [`crate::view_gizmo::Shape::id`].
    shape: Option<u64>,
    locked: bool,
}

pub fn apply_view_navigator(app: &mut SolveApp, section: &Value) {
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
        "Modeled" | "modeled" => NavigatorTexture::Modeled,
        "Themed" | "themed" => NavigatorTexture::Themed,
        _ => return Err("unknown navigator texture".into()),
    };
    let path = crate::managed_fetch::cache_path("view-navigator", hash).ok_or("navigator cache unavailable")?;
    prepare_cached(&path, hash, body, texture, crate::managed_fetch::fetch_pinned(url, hash, MAX_DOCUMENT_BYTES))
}

pub(crate) fn prepare_cached(
    path: &std::path::Path,
    hash: &str,
    body: &str,
    texture: NavigatorTexture,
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

/// Whether the organization's policy sets the navigator, so the person cannot change it.
pub(crate) fn locked(app: &SolveApp) -> bool {
    app.policy.locks("navigator_style")
}

pub(crate) fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(rx) = &app.managed_navigator.pending {
        match rx.try_recv() {
            Ok(result) => {
                app.managed_navigator.pending = None;
                match result {
                    Ok((snapshot, texture, warning)) => {
                        // Settled first: a change made since the last frame is the person's.
                        settle(app);
                        put_back(app);
                        app.managed_navigator.offered = Some((snapshot, texture));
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
    settle(app);
}

/// Show the organization's navigator where nothing else was chosen, and stop showing it once the
/// person changes it.
fn settle(app: &mut SolveApp) {
    let locked = locked(app);
    let custom = app.preferences.navigator_style == NavigatorStyle::Custom;
    if let Some(shown) = &app.managed_navigator.shown {
        let shape_kept = shape_id(app) == shown.shape;
        let texture_kept = app.managed_navigator.offered.as_ref().is_some_and(|(_, texture)| *texture == app.preferences.navigator_texture);
        if locked != shown.locked || (locked && !custom) {
            put_back(app);
            return;
        }
        if custom && shape_kept && texture_kept {
            return;
        }
        if !locked {
            // The person's change. A body they keep showing stays; otherwise their own returns.
            if let Some(shown) = app.managed_navigator.shown.take()
                && !custom
                && shape_kept
            {
                app.view_gizmo.load(Some(&shown.gizmo));
            }
            app.managed_navigator.chosen = true;
            return;
        }
        put_back(app);
    }
    let wanted = if locked { custom } else { !custom && !app.managed_navigator.chosen && app.view_gizmo.shape.is_none() };
    if wanted && let Some((snapshot, texture)) = &app.managed_navigator.offered {
        let gizmo = app.view_gizmo.stored();
        app.view_gizmo.load(Some(snapshot));
        let shown = Shown {
            gizmo,
            style: (!locked).then_some(app.preferences.navigator_style),
            texture: app.preferences.navigator_texture,
            shape: shape_id(app),
            locked,
        };
        app.preferences.navigator_style = NavigatorStyle::Custom;
        app.preferences.navigator_texture = *texture;
        app.managed_navigator.shown = Some(shown);
    }
}

fn shape_id(app: &SolveApp) -> Option<u64> {
    app.view_gizmo.shape.as_ref().map(|shape| shape.id)
}

/// Return what the organization's navigator stood in for.
fn put_back(app: &mut SolveApp) {
    if let Some(shown) = app.managed_navigator.shown.take() {
        app.view_gizmo.load(Some(&shown.gizmo));
        app.preferences.navigator_texture = shown.texture;
        if let Some(style) = shown.style {
            app.preferences.navigator_style = style;
            crate::policy::keep_choice(app, "navigator_style");
        }
    }
}

/// After Restore defaults: the default is not a choice, so the organization's navigator returns.
pub(crate) fn after_reset(app: &mut SolveApp) {
    if let Some(shown) = app.managed_navigator.shown.take() {
        app.view_gizmo.load(Some(&shown.gizmo));
    }
    app.managed_navigator.chosen = false;
}

/// After the preferences file was read: its navigator is the person's own.
pub(crate) fn loaded(app: &mut SolveApp, saved: &Value) {
    app.managed_navigator.shown = None;
    app.managed_navigator.chosen = saved.get(CHOSEN).and_then(Value::as_bool).unwrap_or(false);
}

/// Save the person's own navigator, not the organization's shown in its place.
pub(crate) fn keep_own(app: &SolveApp, saved: &mut Value) {
    if app.managed_navigator.chosen
        && let Some(saved) = saved.as_object_mut()
    {
        saved.insert(CHOSEN.into(), Value::Bool(true));
    }
    let Some(shown) = &app.managed_navigator.shown else { return };
    // Changed since the last frame: what is there now is already the person's choice.
    if !shown.locked && app.preferences.navigator_style == NavigatorStyle::Custom && shape_id(app) != shown.shape {
        return;
    }
    saved["view_gizmo"] = shown.gizmo.clone();
    if let Some(preferences) = saved.get_mut("preferences").and_then(Value::as_object_mut) {
        preferences.insert("navigator_texture".into(), serde_json::json!(shown.texture));
        if let Some(style) = shown.style {
            preferences.insert("navigator_style".into(), serde_json::json!(style));
        }
    }
}

#[cfg(test)]
impl State {
    pub(crate) fn pending_for_test(&mut self, rx: std::sync::mpsc::Receiver<Prepared>) {
        self.pending = Some(rx);
    }
}
