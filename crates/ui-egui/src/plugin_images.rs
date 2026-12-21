//! Vector images a plugin package ships: an entry's icon, ribbon group icons, panel button icons
//! and pictures for a choice's options.
//!
//! An entry's `input_schema` names them with [`KEY`]: at its top, the command or importer's icon (its ribbon
//! button, its menu rows and its dialog's header); on a `oneOf` option, that option's picture in
//! the dropdown. Each names an `.svg` file inside the package by a relative path.
//!
//! The file is read once, when the plugins are listed, from the package folder only: no network,
//! no path outside the folder, no link, at most 64 KiB. It must be an icon in the app's own SVG
//! subset (`solidcraft_ui_kit::icons`), the check the built-in icons pass: a 64 by 64 view box,
//! absolute paths, circles, groups, masks and clips, and colours that name the icon palette's
//! roles (or `currentColor`), so it is drawn in the theme's colours like the app's icons. Text,
//! images, scripts, styles, links and references to other files are not in the subset, so such a
//! file is refused. A refused or missing image is left out (an entry keeps the generic plugin
//! icon) and logged; it never stops the plugin from working.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::Path;

use serde_json::Value;
use solidcraft_engine::plugin::images;

pub(crate) use images::{KEY, referenced, valid_path};

/// The icon every plugin entry has when it names none of its own.
pub(crate) const GENERIC: &str = "prefs_plugins";

/// The largest image file read.
const MAX_BYTES: u64 = images::MAX_BYTES as u64;

/// The most images one package may name.
const MAX_IMAGES: usize = images::MAX_IMAGES;

/// Every image the entries' schemas name, read from the package at `dir`: each relative path
/// with the icon name it is drawn by. Paths that are not usable are left out.
#[cfg(test)]
pub(crate) fn load(dir: &Path, plugin_id: &str, entries: &[solidcraft_engine::plugin::Entry]) -> BTreeMap<String, String> {
    load_all(dir, plugin_id, entries, &[], None)
}

/// Load entry images, explicit ribbon group icons and panel button `.svg` icons through the same
/// package and SVG checks.
pub(crate) fn load_all(
    dir: &Path,
    plugin_id: &str,
    entries: &[solidcraft_engine::plugin::Entry],
    groups: &[solidcraft_engine::plugin::RibbonGroup],
    ui: Option<&solidcraft_engine::plugin::ui::Declarations>,
) -> BTreeMap<String, String> {
    let mut named = Vec::new();
    named.extend(groups.iter().filter_map(|group| group.icon.clone()));
    for entry in entries {
        named.extend(referenced(&entry.input_schema));
    }
    if let Some(ui) = ui {
        named.extend(ui.panel_icons().into_iter().map(|(_, icon)| icon));
    }
    named.sort();
    named.dedup();
    for rel in named.iter().skip(MAX_IMAGES) {
        log::warn!("plugin {plugin_id}: image {rel}: the package names more than {MAX_IMAGES} images");
    }
    let mut images = BTreeMap::new();
    for rel in named.into_iter().take(MAX_IMAGES) {
        match read(dir, plugin_id, &rel) {
            Ok(name) => {
                images.insert(rel, name);
            }
            Err(why) => log::warn!("plugin {plugin_id}: image {rel}: {why}"),
        }
    }
    images
}

/// Shared across the inventory and open dialogs. Files and decoding stay off the window thread.
pub(crate) type Swatches = std::sync::Arc<PendingArtwork>;

#[derive(Debug, Default)]
pub(crate) struct PendingArtwork {
    ready: std::sync::OnceLock<Artwork>,
    contexts: std::sync::Mutex<Vec<egui::Context>>,
}

#[cfg(test)]
impl From<Artwork> for PendingArtwork {
    fn from(artwork: Artwork) -> Self {
        Self { ready: std::sync::OnceLock::from(artwork), contexts: Default::default() }
    }
}

impl PendingArtwork {
    pub(crate) fn get(&self) -> Option<&Artwork> {
        self.ready.get()
    }

    pub(crate) fn set(&self, artwork: Artwork) -> Result<(), Artwork> {
        self.ready.set(artwork)?;
        if let Ok(mut contexts) = self.contexts.lock() {
            for ctx in contexts.drain(..) {
                ctx.request_repaint();
            }
        }
        Ok(())
    }

    fn watch(&self, ctx: &egui::Context) {
        if let Ok(mut contexts) = self.contexts.lock() {
            if self.ready.get().is_some() {
                return;
            }
            if !contexts.iter().any(|known| known == ctx) {
                contexts.push(ctx.clone());
            }
        }
    }
}

/// Replace registrations as soon as a new artwork generation is observed, even while pending.
pub(crate) fn register_panel(ctx: &egui::Context, prefix: &str, artwork: Option<&Swatches>) {
    type Registration = (Option<Swatches>, Vec<String>);
    let key = egui::Id::unique(("plugin-panel-artwork", prefix));
    let (previous, paths) = ctx.data_mut(|data| data.get_temp::<Registration>(key)).unwrap_or_default();
    let same = match (&previous, artwork) {
        (Some(previous), Some(current)) => std::sync::Arc::ptr_eq(previous, current),
        (None, None) => true,
        _ => false,
    };
    if !same {
        for path in paths {
            crate::ui_kit::plugin_ui::set_image(ctx, prefix, &path, None);
        }
    }
    let mut paths = Vec::new();
    if let Some(artwork) = artwork {
        artwork.watch(ctx);
        if let Some(ready) = artwork.get() {
            for (path, picture) in &ready.pictures {
                crate::ui_kit::plugin_ui::set_image(ctx, prefix, path, Some(picture.texture(ctx)));
                paths.push(path.clone());
            }
        }
    }
    ctx.data_mut(|data| data.insert_temp(key, (artwork.cloned(), paths)));
}

/// The decoded package rasters, kept apart by the annotation that named them: a file accepted as
/// a larger `x-solidcraft-image` picture may still have failed the swatch limits.
#[derive(Debug, Default)]
pub(crate) struct Artwork {
    pub(crate) swatches: BTreeMap<String, Swatch>,
    pub(crate) pictures: BTreeMap<String, Swatch>,
}

#[derive(Debug)]
pub(crate) struct Swatch {
    image: egui::ColorImage,
    key: egui::Id,
}

impl Swatch {
    /// Upload once in each egui context. A content key prevents stale textures after a reload.
    pub(crate) fn texture(&self, ctx: &egui::Context) -> egui::load::SizedTexture {
        let cached = ctx.data(|data| data.get_temp::<egui::TextureHandle>(self.key));
        let texture = match cached {
            Some(texture) => texture,
            None => {
                let texture = ctx.load_texture("plugin swatch", self.image.clone(), egui::TextureOptions::LINEAR);
                ctx.data_mut(|data| data.insert_temp(self.key, texture.clone()));
                texture
            }
        };
        egui::load::SizedTexture::new(texture.id(), texture.size_vec2())
    }
}

pub(crate) fn read_swatches(dir: &Path, entries: &[solidcraft_engine::plugin::Entry]) -> Artwork {
    let report = solidcraft_engine::plugin::swatches::check(entries, |rel| solidcraft_engine::plugin::swatches::read_artwork(dir, rel));
    for warning in &report.warnings {
        log::warn!("plugin {}: {warning}", dir.display());
    }
    artwork(report)
}

fn artwork(report: solidcraft_engine::plugin::swatches::Report) -> Artwork {
    let texture = |(path, image): (String, solidcraft_engine::plugin::swatches::Swatch)| {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        image.size.hash(&mut hash);
        image.rgba.hash(&mut hash);
        let key = egui::Id::unique(("plugin_swatch", hash.finish()));
        (path, Swatch { image: egui::ColorImage::from_rgba_unmultiplied(image.size, &image.rgba), key })
    };
    Artwork { swatches: report.images.into_iter().map(texture).collect(), pictures: report.pictures.into_iter().map(texture).collect() }
}

pub(crate) fn load_panel_artwork(
    dir: &Path,
    entries: &[solidcraft_engine::plugin::Entry],
    declarations: &solidcraft_engine::plugin::ui::Declarations,
) -> Swatches {
    let swatches = Swatches::default();
    let referenced = entries.iter().any(|entry| {
        entry.input_schema.get("properties").and_then(Value::as_object).into_iter().flat_map(|p| p.values()).any(|property| {
            property.get("oneOf").and_then(Value::as_array).into_iter().flatten().any(|option| {
                option.get(solidcraft_engine::plugin::swatches::KEY).is_some() || option.get(solidcraft_engine::plugin::swatches::IMAGE_KEY).is_some()
            })
        })
    });
    if !referenced && declarations.panel_images().is_empty() {
        let _ = swatches.set(Artwork::default());
        return swatches;
    }
    let (dir, entries, result) = (dir.to_path_buf(), entries.to_vec(), swatches.clone());
    let declarations = declarations.clone();
    if let Err(error) = std::thread::Builder::new().name("plugin-swatches".into()).spawn(move || {
        let mut loaded = read_swatches(&dir, &entries);
        let report =
            solidcraft_engine::plugin::swatches::load_panel_images(&declarations, |rel| solidcraft_engine::plugin::swatches::read_artwork(&dir, rel));
        for warning in &report.warnings {
            log::warn!("plugin panel image: {warning}");
        }
        loaded.pictures.extend(artwork(report).pictures);
        let _ = result.set(loaded);
    }) {
        log::warn!("could not load plugin swatches: {error}");
        let _ = swatches.set(Artwork::default());
    }
    swatches
}

/// Read, check and add the image `rel` of the package at `dir`: the icon name it is drawn by.
fn read(dir: &Path, plugin_id: &str, rel: &str) -> Result<String, String> {
    if !valid_path(rel) {
        return Err("not a relative .svg path inside the package".into());
    }
    let path = dir.join(rel);
    // Every component a plain folder or file: no link leads out of the package.
    let mut at = dir.to_path_buf();
    for part in rel.split('/') {
        at.push(part);
        let meta = std::fs::symlink_metadata(&at).map_err(|_| "not found in the package".to_string())?;
        if meta.file_type().is_symlink() {
            return Err("a link".into());
        }
    }
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(format!("not a file of at most {} KiB", MAX_BYTES / 1024));
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let src = images::source(&bytes)?;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut hash);
    let name = format!("plugin:{plugin_id}:{rel}:{:016x}", hash.finish());
    solidcraft_ui_kit::icons::add(&name, src)?;
    Ok(name)
}

#[cfg(test)]
#[path = "plugin_images_tests.rs"]
mod tests;
