//! The viewport's GPU pictures as egui paint callbacks, and a way back from such a callback to the
//! picture in it.
//!
//! egui-wgpu keeps a callback's contents private: a [`egui::PaintCallback`] holds an
//! `egui_wgpu::Callback` that boxes our [`CallbackTrait`] away. A rounded card still has to find
//! the tile and highlight pictures among the shapes painted inside it, to clip their composition
//! (`rounded`), and tests count the kinds of picture a frame emitted. So each picture made with
//! [`paint_callback`] is noted here by the `Arc` egui keeps it in, and [`picture`] finds it again.
//! Stock egui-wgpu, no reach into its box.

use std::any::Any;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use egui_wgpu::CallbackTrait;

use crate::{ProductHighlightCallback, TileCallback, ViewportCallback};

/// Which of the viewport's pictures a paint callback draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureKind {
    /// [`ViewportCallback`]: the single view's frame.
    Viewport,
    /// [`TileCallback`]: one view of several in the window.
    Tile,
    /// [`ProductHighlightCallback`]: the selection and hover layer over a frame.
    ProductHighlight,
}

/// One of the viewport's pictures, to paint with [`paint_callback`].
pub enum Picture {
    Viewport(ViewportCallback),
    Tile(TileCallback),
    ProductHighlight(ProductHighlightCallback),
}

impl From<ViewportCallback> for Picture {
    fn from(callback: ViewportCallback) -> Self {
        Self::Viewport(callback)
    }
}

impl From<TileCallback> for Picture {
    fn from(callback: TileCallback) -> Self {
        Self::Tile(callback)
    }
}

impl From<ProductHighlightCallback> for Picture {
    fn from(callback: ProductHighlightCallback) -> Self {
        Self::ProductHighlight(callback)
    }
}

/// A picture egui is painting, as [`picture`] finds it.
#[derive(Clone)]
pub struct Painted {
    pub kind: PictureKind,
    pub callback: Arc<dyn CallbackTrait>,
    /// The same picture as its own type, for [`Painted::get`].
    typed: Arc<dyn Any + Send + Sync>,
}

impl Painted {
    /// The picture as `T` (such as [`ProductHighlightCallback`]), when it is one.
    pub fn get<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        Arc::clone(&self.typed).downcast::<T>().ok()
    }
}

/// `callback` as both a callback and its own type.
fn shared<T: CallbackTrait + Any>(callback: T) -> (Arc<dyn CallbackTrait>, Arc<dyn Any + Send + Sync>) {
    let callback = Arc::new(callback);
    (Arc::clone(&callback) as Arc<dyn CallbackTrait>, callback as Arc<dyn Any + Send + Sync>)
}

/// The pictures made by [`paint_callback`] whose egui callback still exists. The `Weak` keeps the
/// callback's allocation, so its address is not reused while it is listed here.
struct Entry {
    egui: Weak<dyn Any + Send + Sync>,
    painted: Painted,
}

static PAINTED: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

/// `picture` as an egui paint callback over `rect`, which [`picture`] recognises later.
pub fn paint_callback(rect: egui::Rect, picture: impl Into<Picture>) -> egui::PaintCallback {
    let (kind, (callback, typed)) = match picture.into() {
        Picture::Viewport(c) => (PictureKind::Viewport, shared(c)),
        Picture::Tile(c) => (PictureKind::Tile, shared(c)),
        Picture::ProductHighlight(c) => (PictureKind::ProductHighlight, shared(c)),
    };
    painted_callback(rect, kind, callback, typed)
}

/// [`paint_callback`] for a picture of `kind` already shared.
fn painted_callback(rect: egui::Rect, kind: PictureKind, callback: Arc<dyn CallbackTrait>, typed: Arc<dyn Any + Send + Sync>) -> egui::PaintCallback {
    let paint = egui_wgpu::Callback::new_paint_callback(rect, Shared(Arc::clone(&callback)));
    let mut painted = PAINTED.lock().unwrap_or_else(PoisonError::into_inner);
    // Callbacks live a frame or two; forget those egui has dropped.
    painted.retain(|entry| entry.egui.strong_count() > 0);
    painted.push(Entry { egui: Arc::downgrade(&paint.callback), painted: Painted { kind, callback, typed } });
    paint
}

/// The picture `callback` (a [`egui::PaintCallback`]'s `callback`) draws, when [`paint_callback`]
/// made it.
pub fn picture(callback: &Arc<dyn Any + Send + Sync>) -> Option<Painted> {
    let address = Arc::as_ptr(callback).cast::<()>();
    let painted = PAINTED.lock().unwrap_or_else(PoisonError::into_inner);
    painted.iter().find(|entry| entry.egui.as_ptr().cast::<()>() == address).map(|entry| entry.painted.clone())
}

/// A picture shared between egui's callback and the list above.
struct Shared(Arc<dyn CallbackTrait>);

impl CallbackTrait for Shared {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        self.0.prepare(device, queue, screen, encoder, resources)
    }

    fn finish_prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        self.0.finish_prepare(device, queue, encoder, resources)
    }

    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        self.0.paint(info, pass, resources);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{PictureKind, painted_callback, picture, shared};
    use egui::{Rect, pos2, vec2};

    struct Dummy;
    impl egui_wgpu::CallbackTrait for Dummy {
        fn paint(&self, _: egui::PaintCallbackInfo, _: &mut wgpu::RenderPass<'static>, _: &egui_wgpu::CallbackResources) {}
    }

    /// A picture made here is found again from the callback egui keeps, as its own kind, for as
    /// long as egui holds that callback; a callback made elsewhere is not.
    #[test]
    fn a_painted_picture_is_found_by_its_egui_callback() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(10.0, 10.0));
        let tile = {
            let (c, t) = shared(Dummy);
            painted_callback(rect, PictureKind::Tile, c, t)
        };
        let highlight = {
            let (c, t) = shared(Dummy);
            painted_callback(rect, PictureKind::ProductHighlight, c, t)
        };
        let view = {
            let (c, t) = shared(Dummy);
            painted_callback(rect, PictureKind::Viewport, c, t)
        };
        assert_eq!(picture(&tile.callback).map(|p| p.kind), Some(PictureKind::Tile));
        assert_eq!(picture(&highlight.callback).map(|p| p.kind), Some(PictureKind::ProductHighlight));
        assert_eq!(picture(&view.callback).map(|p| p.kind), Some(PictureKind::Viewport));
        assert!(picture(&view.callback).and_then(|p| p.get::<Dummy>()).is_some(), "found as its own type");

        let other = egui_wgpu::Callback::new_paint_callback(rect, Dummy);
        assert!(picture(&other.callback).is_none(), "made without paint_callback");

        let kept = Arc::clone(&tile.callback);
        drop(tile);
        assert_eq!(picture(&kept).map(|p| p.kind), Some(PictureKind::Tile), "alive while egui holds it");
        drop(kept);
        let _next = {
            let (c, t) = shared(Dummy);
            painted_callback(rect, PictureKind::Viewport, c, t)
        };
        let listed = super::PAINTED.lock().unwrap().iter().filter(|e| e.painted.kind == PictureKind::Tile && e.egui.strong_count() == 0).count();
        assert_eq!(listed, 0, "a dropped callback is forgotten at the next paint");
    }
}
