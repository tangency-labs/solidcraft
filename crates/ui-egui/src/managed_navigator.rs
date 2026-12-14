//! Managed navigator assets use the same snapshot and preferences as Preferences.
use crate::{SolveApp, policy::document::*};
use serde_json::Value;

type Prepared = Result<(Value, crate::prefs::NavigatorTexture, Option<String>), String>;

#[derive(Default)]
pub(crate) struct State {
    pending: Option<std::sync::mpsc::Receiver<Prepared>>,
    snapshot: Option<Value>,
    texture: crate::prefs::NavigatorTexture,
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
        "Modeled" | "modeled" => crate::prefs::NavigatorTexture::Modeled,
        "Themed" | "themed" => crate::prefs::NavigatorTexture::Themed,
        _ => return Err("unknown navigator texture".into()),
    };
    let path = crate::managed_fetch::cache_path("view-navigator", hash).ok_or("navigator cache unavailable")?;
    let (bytes, warning) = match crate::managed_fetch::fetch_pinned(url, hash, MAX_DOCUMENT_BYTES) {
        Ok(bytes) => (bytes, None),
        Err(error) => {
            use std::io::Read;
            let mut bytes = Vec::new();
            let cached = std::fs::File::open(&path).and_then(|file| file.take((MAX_DOCUMENT_BYTES + 1) as u64).read_to_end(&mut bytes));
            if cached.is_err() || crate::managed_fetch::verify(&bytes, hash, MAX_DOCUMENT_BYTES).is_err() {
                return Err(error);
            }
            (bytes, Some(error))
        }
    };
    let snapshot = snapshot(&bytes, body)?;
    let parent = path.parent().ok_or("navigator cache unavailable")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    solidcraft_engine::io::write_atomic(&path, &bytes, false).map_err(|e| e.to_string())?;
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
    app.managed_navigator.snapshot.is_some()
}

pub(crate) fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(rx) = &app.managed_navigator.pending {
        match rx.try_recv() {
            Ok(result) => {
                app.managed_navigator.pending = None;
                match result {
                    Ok((snapshot, texture, warning)) => {
                        app.policy.mandatory.settings.insert("navigator_style", crate::policy::Setting::Text("custom".into()));
                        app.policy.mandatory.settings.insert(
                            "navigator_texture",
                            crate::policy::Setting::Text(
                                if texture == crate::prefs::NavigatorTexture::Modeled { "modeled" } else { "themed" }.into(),
                            ),
                        );
                        crate::policy::enforce(app);
                        app.managed_navigator.snapshot = Some(snapshot);
                        app.managed_navigator.texture = texture;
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
    if let Some(snapshot) = &app.managed_navigator.snapshot {
        if app.view_gizmo.stored() != *snapshot {
            app.view_gizmo.load(Some(snapshot));
        }
        app.preferences.navigator_style = crate::prefs::NavigatorStyle::Custom;
        app.preferences.navigator_texture = app.managed_navigator.texture;
    }
}

#[cfg(test)]
impl State {
    pub(crate) fn pending_for_test(&mut self, rx: std::sync::mpsc::Receiver<Prepared>) {
        self.pending = Some(rx);
    }
}
