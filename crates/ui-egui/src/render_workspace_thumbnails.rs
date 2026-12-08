//! Ephemeral shot previews. A completed result can replace a CAD placeholder; no document edits.
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

use crate::SolveApp;
use solidcraft_engine::render::job::CancelToken;
use solidcraft_viewport::Camera;

pub(super) const LIMIT: usize = 16;
#[cfg(not(target_arch = "wasm32"))]
const SIZE: [u32; 2] = [104, 60];

// Cancellation is cooperative. Keep a single process-wide worker permit so rapid tab/document
// changes cannot accumulate detached workers while the previous task finishes its bounded step.
#[cfg(not(target_arch = "wasm32"))]
static WORKER_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(not(target_arch = "wasm32"))]
struct WorkerPermit;
#[cfg(not(target_arch = "wasm32"))]
impl Drop for WorkerPermit {
    fn drop(&mut self) {
        WORKER_ACTIVE.store(false, std::sync::atomic::Ordering::Release);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Key {
    pub name: String,
    revision: u64,
    scene: u64,
    camera: u64,
    result: Option<String>,
}

impl Key {
    pub(super) fn new(name: String, revision: u64, scene: u64, camera: Camera) -> Self {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        // Camera's complete serialized numerical intent, including roll, projection and up axis.
        if let Ok(bytes) = serde_json::to_vec(&camera) {
            bytes.hash(&mut hash);
        }
        Self { name, revision, scene, camera: hash.finish(), result: None }
    }
}

#[derive(Default)]
pub(super) struct Cache {
    pub entries: BTreeMap<Key, Option<egui::TextureHandle>>,
    visible: Vec<String>,
    pending: Option<Pending>,
    provisional: BTreeMap<(u64, String), Provisional>,
    provisional_order: u64,
    deleted_through: BTreeMap<(u64, String), u64>,
}
#[derive(Clone)]
struct Provisional {
    png: std::sync::Arc<[u8]>,
    info: solidcraft_engine::render::job::FrameInfo,
    order: u64,
}

struct Pending {
    key: Key,
    cancel: CancelToken,
    result: std::sync::mpsc::Receiver<Option<egui::ColorImage>>,
}
impl Drop for Cache {
    fn drop(&mut self) {
        if let Some(pending) = &self.pending {
            pending.cancel.cancel();
        }
    }
}
impl Cache {
    pub(super) fn has_provisional(&self, owner: u64, name: &str) -> bool {
        self.provisional.contains_key(&(owner, name.to_owned()))
    }

    pub(super) fn remember_provisional(&mut self, owner: u64, name: String, preview: &solidcraft_engine::render::job::RenderPreview) {
        const MAX_ONE: usize = 6 << 20;
        const MAX_ALL: usize = 24 << 20;
        let bytes = preview.png();
        if bytes.is_empty() || bytes.len() > MAX_ONE {
            return;
        }
        self.provisional_order = self.provisional_order.saturating_add(1);
        // Own a small bounded copy instead of pinning one of the renderer's
        // reusable checkpoint credits after it has moved on.
        self.provisional.insert((owner, name), Provisional { png: bytes.into(), info: preview.info.frame.clone(), order: self.provisional_order });
        while self.provisional.len() > LIMIT || self.provisional.values().map(|p| p.png.len()).sum::<usize>() > MAX_ALL {
            let Some(key) = self.provisional.iter().min_by_key(|(_, value)| value.order).map(|(key, _)| key.clone()) else {
                break;
            };
            self.provisional.remove(&key);
        }
    }

    pub(super) fn forget_shot(&mut self, owner: u64, name: &str, through: u64) {
        let key = (owner, name.to_owned());
        self.provisional.remove(&key);
        let boundary = self.deleted_through.entry(key).or_default();
        *boundary = (*boundary).max(through);
    }

    pub(super) fn completed_after_delete(&self, owner: u64, shot: &str, serial: u64) -> bool {
        self.deleted_through.get(&(owner, shot.to_owned())).is_none_or(|through| serial > *through)
    }

    pub fn show(&mut self, names: Vec<String>, ctx: &egui::Context) {
        let names = names.into_iter().take(LIMIT).collect::<Vec<_>>();
        if self.visible != names {
            self.visible = names;
            ctx.request_repaint();
        }
    }

    pub fn texture(&self, name: &str) -> Option<egui::TextureId> {
        self.entries.iter().find(|(key, _)| key.name == name).and_then(|(_, value)| value.as_ref().map(egui::TextureHandle::id))
    }

    pub fn retain(&mut self, keys: &[Key]) {
        self.entries.retain(|key, _| keys.iter().take(LIMIT).any(|wanted| wanted == key));
        if let Some(pending) = &self.pending
            && !keys.iter().take(LIMIT).any(|key| key == &pending.key)
        {
            // Keep the receiver until the worker exits: invalidation cannot spawn extra workers.
            pending.cancel.cancel();
        }
    }

    fn poll(&mut self, ctx: &egui::Context, keys: &[Key]) {
        let Some(pending) = &self.pending else { return };
        let image = match pending.result.try_recv() {
            Ok(image) => image,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        };
        if let Some(pending) = self.pending.take()
            && keys.iter().take(LIMIT).any(|key| key == &pending.key)
            && !pending.cancel.is_cancelled()
        {
            self.entries.insert(pending.key, image.map(|image| ctx.load_texture("shot_thumbnail", image, egui::TextureOptions::LINEAR)));
        }
    }
}

pub(super) fn export_provisional(app: &mut SolveApp, name: &str) {
    let owner = app.session.uid;
    let Some(captured) = app.render_workspace.thumbnails.provisional.get(&(owner, name.to_owned())).cloned() else { return };
    app.pick_save("render-provisional.png", &["png"], move |app, path| {
        let Some(path) = path else { return };
        if app.session.uid != owner {
            app.set_status(tr!(app, "render.error_export_document").to_string(), true);
            return;
        }
        match solidcraft_io::safe_write::create_atomic(std::path::Path::new(&path), &captured.png) {
            Ok(()) => app.set_localized_status(tr!("ui.saved_to", path = crate::display_user_path(&path)), false),
            Err(error) => app.set_status(error.to_string(), true),
        }
    });
}

pub(super) fn refresh(app: &mut SolveApp, ctx: &egui::Context) {
    let mut scene = std::collections::hash_map::DefaultHasher::new();
    app.session.visibility.hidden_bodies.hash(&mut scene);
    app.session.visibility.hidden_occurrences.hash(&mut scene);
    (std::sync::Arc::as_ptr(&crate::open_meshing::session_world(&app.session)) as usize).hash(&mut scene);
    let scene = scene.finish();
    let owner = app.session.uid;
    app.render_workspace.thumbnails.provisional.retain(|(uid, name), _| *uid != owner || app.session.doc.render.setups.contains_key(name));
    let mut keys = Vec::new();
    for name in std::iter::once(&app.render_workspace.view.name)
        .chain(app.render_workspace.thumbnails.visible.iter())
        .chain(app.session.doc.render.setups.keys())
    {
        if keys.len() == LIMIT {
            break;
        }
        if keys.iter().any(|key: &Key| &key.name == name) {
            continue;
        }
        if let Some(setup) = app.session.doc.render.setups.get(name) {
            let mut key = Key::new(name.clone(), app.session.revision, scene, setup.camera);
            // Deleting or renaming a shot cannot leave an image for a
            // different setup under that label. Only use a result captured
            // from the saved camera; CAD fill remains the empty-take state.
            let result = super::shots::completed_shot_job(app, name)
                .and_then(|job| app.render_workspace.view.retained.iter().find(|image| image.frame.job == job));
            if let Some(result) = result {
                key.revision = 0;
                key.scene = 0;
                key.result = Some(result.frame.png_sha256.clone());
            } else if let Some(provisional) = app.render_workspace.thumbnails.provisional.get(&(owner, name.to_owned())) {
                key.revision = 0;
                key.scene = 0;
                key.result = Some(provisional.info.png_sha256.clone());
            }
            keys.push(key);
        }
    }
    let cache = &mut app.render_workspace.thumbnails;
    cache.retain(&keys);
    cache.poll(ctx, &keys);
    if cache.pending.is_some() {
        return;
    }
    let Some(key) = keys.into_iter().find(|key| !cache.entries.contains_key(key)) else { return };
    #[cfg(not(target_arch = "wasm32"))]
    {
        if WORKER_ACTIVE.compare_exchange(false, true, std::sync::atomic::Ordering::Acquire, std::sync::atomic::Ordering::Relaxed).is_err() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        let permit = WorkerPermit;
        let Some(setup) = app.session.doc.render.setups.get(&key.name) else { return };
        let request = solidcraft_engine::render::job::ImageRequest {
            studio_weights: None,
            camera: setup.camera,
            width: SIZE[0],
            height: SIZE[1],
            background: setup.background,
            transparent_background: false,
            integrator: Default::default(),
            raytrace: None,
            environment: None,
            textures: None,
        };
        let complete = key.result.as_ref().and_then(|digest| {
            app.render_workspace
                .view
                .retained
                .iter()
                .find(|r| r.shot.as_ref() == Some(&key.name) && &r.frame.png_sha256 == digest)
                .and_then(|r| app.session.render_job_handle(r.frame.job).ok())
                .and_then(|handle| handle.frame().ok().flatten())
        });
        let provisional = key.result.as_ref().and_then(|digest| {
            app.render_workspace.thumbnails.provisional.get(&(owner, key.name.clone())).filter(|record| &record.info.png_sha256 == digest).cloned()
        });
        let scene = (complete.is_none() && provisional.is_none()).then(|| solidcraft_engine::product_scene::extract(&app.session));
        let cancel = CancelToken::default();
        let worker_cancel = cancel.clone();
        let (send, result) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::Builder::new().name("shot-thumbnail".into()).spawn(move || {
            let _permit = permit;
            let image = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Some(frame) = complete {
                    worker_cancel.check().ok()?;
                    return render_pixels(frame.png(), frame.info.width, frame.info.height);
                }
                if let Some(captured) = provisional {
                    worker_cancel.check().ok()?;
                    return render_pixels(&captured.png, captured.info.width, captured.info.height);
                }
                let scene = scene?.ok()?;
                let mut task = solidcraft_engine::render::job::ImageTask::new(scene, request, worker_cancel).ok()?;
                loop {
                    match task.step(1024).ok()? {
                        solidcraft_engine::render::job::TaskPoll::Pending(_) => {}
                        solidcraft_engine::render::job::TaskPoll::Complete(png) => {
                            let image = image::load_from_memory(&png).ok()?.to_rgba8();
                            return Some(egui::ColorImage::from_rgba_unmultiplied([SIZE[0] as usize, SIZE[1] as usize], image.as_raw()));
                        }
                    }
                }
            }))
            .ok()
            .flatten();
            let _ = send.send(image);
        });
        if worker.is_ok() {
            app.render_workspace.thumbnails.pending = Some(Pending { key, cancel, result });
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else {
            app.render_workspace.thumbnails.entries.insert(key, None);
        }
    }
    #[cfg(target_arch = "wasm32")]
    cache.entries.insert(key, None);
}

#[cfg(not(target_arch = "wasm32"))]
fn render_pixels(png: &[u8], width: u32, height: u32) -> Option<egui::ColorImage> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > solidcraft_engine::render::job::MAX_OUTPUT_PIXELS || width > 8192 || height > 8192 {
        return None;
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some(pixels * 8 + (8 << 20));
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    if decoded.width() != width || decoded.height() != height {
        return None;
    }
    let fitted = decoded.resize(SIZE[0], SIZE[1], image::imageops::FilterType::Triangle).into_rgba8();
    let mut thumbnail = image::RgbaImage::from_pixel(SIZE[0], SIZE[1], image::Rgba([36, 39, 45, 255]));
    image::imageops::overlay(&mut thumbnail, &fitted, i64::from((SIZE[0] - fitted.width()) / 2), i64::from((SIZE[1] - fitted.height()) / 2));
    Some(egui::ColorImage::from_rgba_unmultiplied([SIZE[0] as usize, SIZE[1] as usize], thumbnail.as_raw()))
}
