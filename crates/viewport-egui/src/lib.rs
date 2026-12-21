//! The viewport in egui: its pipelines ([`solidcraft_viewport_gpu::view`]) drawn in `egui_wgpu` paint
//! callbacks, on the host's device and render pass, over a background the host paints first. The
//! same pipelines draw headless pictures ([`solidcraft_viewport_gpu::capture`]), so a window and a picture
//! shade alike.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod rounded;

pub use rounded::clip_card;

use std::sync::Arc;

use solidcraft_viewport_gpu::view::{DrawStatsHandle, Frame, GpuTarget, Renderer};

/// The overlay glyph under the pointer, preferring the nearest centre when they overlap.
/// Coordinates and reach are in egui's screen points.
pub fn nearest_glyph<K>(glyphs: impl IntoIterator<Item = (K, egui::Pos2)>, pos: egui::Pos2, reach: f32) -> Option<(K, egui::Pos2)> {
    glyphs.into_iter().filter(|(_, centre)| centre.distance(pos) <= reach).min_by(|a, b| a.1.distance(pos).total_cmp(&b.1.distance(pos)))
}

/// A frame of the viewport as an egui paint callback.
pub struct ViewportCallback(pub Frame);
/// A frame of one of several views drawn in the same window (tiles): the view `.0` keeps its own
/// picture on the GPU, so the tiles of one egui frame do not draw over each other
/// ([`Renderer::prepare_view`]).
pub struct TileCallback(pub u64, pub Frame);
/// A transparent, depth-correct selection/hover layer over live product pixels.
pub struct ProductHighlightCallback(pub Frame, pub Option<u64>);

/// The view's background: a vertical gradient from `top` at the top edge to `bottom` at the
/// bottom edge, through `middle` halfway down when given (#9230). The viewport callback composites transparently onto this egui mesh, so the host
/// passes the colours it shows (its theme's, as they animate); no background colour belongs to a
/// cached model scene or GPU upload.
pub fn paint_background(painter: &egui::Painter, rect: egui::Rect, top: egui::Color32, middle: Option<egui::Color32>, bottom: egui::Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    // A colour of the user's halfway down (#9230): two bands, top to middle and middle to bottom.
    if let Some(middle) = middle {
        mesh.indices.clear();
        mesh.colored_vertex(egui::pos2(rect.right(), rect.center().y), middle);
        mesh.colored_vertex(egui::pos2(rect.left(), rect.center().y), middle);
        mesh.add_triangle(0, 1, 4);
        mesh.add_triangle(0, 4, 5);
        mesh.add_triangle(5, 4, 2);
        mesh.add_triangle(5, 2, 3);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The GPU plan evaluation compiling beside the window: there once it is ready ([`install`]).
pub type TessReady = Arc<std::sync::OnceLock<solidcraft_viewport_gpu::TessGpu>>;

/// Create the pipelines in `rs`'s callback resources. Call once with the host's render state, the
/// scene target's depth/stencil/MSAA settings, and the target of the pass the picture is shown in.
/// Without a stencil the section cap does not hide the inside of cut bodies. Without
/// `gpu_meshing` (safe mode) bodies are meshed on the CPU, and with `force_cpu` (the host's
/// choice) they are on any device. When the two targets differ, the scene is drawn offscreen and
/// blitted. GPU errors no error scope catches go to the log and to `report`
/// ([`log_uncaptured_errors`]). Also returns the handle to what each frame drew, and the GPU plan
/// evaluation still compiling (native: the target says `tess: false` until it is ready).
/// [`build`] and [`adopt`] are its two halves, for a host that compiles beside its window.
pub fn install(
    rs: &egui_wgpu::RenderState,
    scene: GpuTarget,
    window: GpuTarget,
    gpu_meshing: bool,
    force_cpu: bool,
    report: impl Fn(&wgpu::Error) + Send + Sync + 'static,
) -> (GpuTarget, DrawStatsHandle, Option<TessReady>) {
    adopt(rs, build(rs, scene, window, gpu_meshing, force_cpu, report))
}

/// The viewport's pipelines, compiled but not yet in a render state's callback resources
/// ([`build`], [`adopt`]).
pub struct Built {
    /// The scene's target as the renderer draws it (order-independent transparency where it can).
    pub target: GpuTarget,
    /// The pipelines, for checks a host runs before [`adopt`] (the anti-aliasing readback).
    pub renderer: Renderer,
    stats: DrawStatsHandle,
    ready: Option<TessReady>,
}

/// The window device's lost flag and the sample count egui's own pass draws with, kept in the egui
/// renderer's callback resources by the host ([`watch_window`]) so anything holding the render
/// state reads them ([`window_device`]). Stock egui-wgpu keeps neither.
#[derive(Clone, Debug)]
pub struct WindowDevice {
    pub lost: solidcraft_viewport_gpu::DeviceLost,
    /// `NativeOptions::multisampling` (egui's pass, not the scene's).
    pub msaa_samples: u32,
}

impl Default for WindowDevice {
    fn default() -> Self {
        Self { lost: Default::default(), msaa_samples: 1 }
    }
}

/// Watch the window's device for a loss (its one lost callback) and keep that, with egui's sample
/// count `msaa_samples`, for [`window_device`]. The host calls it once, where it gets the render
/// state.
pub fn watch_window(rs: &egui_wgpu::RenderState, msaa_samples: u32) -> WindowDevice {
    let window = WindowDevice { lost: solidcraft_viewport_gpu::DeviceLost::watch(&rs.device), msaa_samples: msaa_samples.max(1) };
    rs.renderer.write().callback_resources.insert(window.clone());
    window
}

/// The window device's state [`watch_window`] kept; never lost and 1x if the host didn't watch it.
pub fn window_device(rs: &egui_wgpu::RenderState) -> WindowDevice {
    rs.renderer.read().callback_resources.get::<WindowDevice>().cloned().unwrap_or_default()
}

/// [`install`]'s slow half, the shader compile (seconds on some devices): it only needs the
/// device, so a host can run it on a thread of its own while its window keeps drawing (#1210).
pub fn build(
    rs: &egui_wgpu::RenderState,
    scene: GpuTarget,
    window: GpuTarget,
    gpu_meshing: bool,
    force_cpu: bool,
    report: impl Fn(&wgpu::Error) + Send + Sync + 'static,
) -> Built {
    log_uncaptured_errors(&rs.device, report);
    // The evaluation shader compiles beside the window, which does not wait for it: on D3D12 it
    // takes seconds, most of the start (#4860). Bodies are built on the CPU until it is ready.
    #[cfg(not(target_arch = "wasm32"))]
    let later = gpu_meshing
        .then(|| solidcraft_viewport_gpu::view::TessLater::start(&rs.adapter, &rs.device, &rs.queue, solidcraft_viewport_gpu::SHADER, force_cpu));
    #[cfg(target_arch = "wasm32")]
    let tess = if gpu_meshing {
        solidcraft_viewport_gpu::view::tessellation(&rs.adapter, &rs.device, &rs.queue, solidcraft_viewport_gpu::SHADER, force_cpu)
    } else {
        None
    };
    #[cfg(not(target_arch = "wasm32"))]
    let tess = None;
    let (scene, window) = (GpuTarget { tess: tess.is_some(), ..scene }, GpuTarget { tess: tess.is_some(), ..window });
    #[allow(unused_mut)] // Only native hosts hand the renderer a later evaluation.
    let mut res = Renderer::with_window_target(&rs.device, scene, window, tess);
    #[cfg(not(target_arch = "wasm32"))]
    let ready = later.map(|later| {
        let ready = later.ready();
        res.tessellate_later(later);
        ready
    });
    #[cfg(target_arch = "wasm32")]
    let ready = None;
    // What the renderer can do (order-independent transparency), not only what was asked for.
    let target = res.target();
    let stats = res.stats();
    Built { target, renderer: res, stats, ready }
}

/// [`install`]'s other half, on the window's thread: the pipelines [`build`] made go into `rs`'s
/// callback resources. Returns the scene's target, the handle to what each frame draws, and the
/// GPU plan evaluation still compiling.
pub fn adopt(rs: &egui_wgpu::RenderState, built: Built) -> (GpuTarget, DrawStatsHandle, Option<TessReady>) {
    rs.renderer.write().callback_resources.insert(built.renderer);
    (built.target, built.stats, built.ready)
}

/// The pipelines of `scene`, shown in a pass like `window`, with long faces' textures, for a
/// renderer [`build`] started without them (D3D12 with FXC,
/// `solidcraft_viewport_gpu::view::strip_textures_at_start`). Built beside the window and put in
/// use with [`upgrade`]; the GPU plan evaluation is the running renderer's, so none is compiled here.
#[cfg(not(target_arch = "wasm32"))]
pub fn build_textured(rs: &egui_wgpu::RenderState, scene: GpuTarget, window: GpuTarget) -> Renderer {
    Renderer::with_strip_textures(&rs.device, scene, window, None, true)
}

/// Put `renderer` ([`build_textured`]) in use in place of the one in `rs`, keeping that one's GPU
/// plan evaluation. Returns the handle to what each frame draws now. The views' scenes must be
/// uploaded again: what the old renderer held goes with it.
#[cfg(not(target_arch = "wasm32"))]
pub fn upgrade(rs: &egui_wgpu::RenderState, mut renderer: Renderer) -> DrawStatsHandle {
    let mut egui_renderer = rs.renderer.write();
    if let Some(old) = egui_renderer.callback_resources.get_mut::<Renderer>() {
        renderer.take_tessellation_from(old);
    }
    let stats = renderer.stats();
    egui_renderer.callback_resources.insert(renderer);
    stats
}

/// For a host about to end the process: wait up to `within` for the GPU plan evaluation still
/// compiling, if any; whether it has ended. A driver's compile cut off can crash it.
#[cfg(not(target_arch = "wasm32"))]
pub fn finish_tessellation(rs: &egui_wgpu::RenderState, within: std::time::Duration) -> bool {
    // The renderer is not kept locked while this waits.
    let later = rs.renderer.write().callback_resources.get_mut::<Renderer>().and_then(Renderer::take_tessellation);
    later.is_none_or(|later| later.finish(within))
}

/// A GPU error no error scope caught is logged and handed to `report`, never a panic: a device's
/// default handler panics with "wgpu error: ...", which would close the app with the open design
/// (#5486 reported "wgpu error: Out of Memory" from such a panic). The headless picture devices do
/// the same (`Capturer::headless`). Errors the code expects are caught under error scopes where
/// they happen, and those take priority over this handler. The desktop host installs it as soon
/// as it has the window's device (`gpu::log_window_errors` in the UI crate); only egui's own
/// pipelines, made before that, reach the default handler. Only the first few are reported: an
/// invalid resource repeats its error on every frame.
pub fn log_uncaptured_errors(device: &wgpu::Device, report: impl Fn(&wgpu::Error) + Send + Sync + 'static) {
    use std::sync::atomic::{AtomicU32, Ordering};
    let reported = Arc::new(AtomicU32::new(0));
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if reported.fetch_add(1, Ordering::Relaxed) < 8 {
            log::error!("GPU: {e}");
            report(&e);
        }
    }));
}

impl egui_wgpu::CallbackTrait for ViewportCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(res) = resources.get_mut::<Renderer>() {
            res.prepare(device, queue, encoder, &self.0);
        }
        Vec::new()
    }

    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        let Some(res) = resources.get::<Renderer>() else { return };
        let vp = info.viewport_in_pixels();
        res.paint(&self.0, pass, [vp.left_px as f32, vp.top_px as f32, vp.width_px as f32, vp.height_px as f32]);
    }
}

impl egui_wgpu::CallbackTrait for TileCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(res) = resources.get_mut::<Renderer>() {
            res.prepare_view(self.0, device, queue, &self.1);
        }
        Vec::new()
    }

    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        let Some(res) = resources.get::<Renderer>() else { return };
        let vp = info.viewport_in_pixels();
        res.paint_view(self.0, &self.1, pass, [vp.left_px as f32, vp.top_px as f32, vp.width_px as f32, vp.height_px as f32]);
    }
}

impl egui_wgpu::CallbackTrait for ProductHighlightCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(renderer) = resources.get_mut::<Renderer>() {
            if let Some(tile) = self.1 {
                renderer.prepare_product_highlights_view(tile, device, queue, &self.0);
            } else {
                renderer.prepare_product_highlights(device, queue, encoder, &self.0);
            }
        }
        Vec::new()
    }
    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        let Some(renderer) = resources.get::<Renderer>() else { return };
        let viewport = info.viewport_in_pixels();
        let pixels = [viewport.left_px as f32, viewport.top_px as f32, viewport.width_px as f32, viewport.height_px as f32];
        if let Some(tile) = self.1 {
            renderer.paint_product_highlights_view(tile, &self.0, pass, pixels);
        } else {
            renderer.paint_product_highlights(&self.0, pass, pixels);
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::{Rect, pos2, vec2};

    #[test]
    fn card_paint_clips_rounded_corners_without_covering_the_picture_behind_it() {
        for scale in [1.0, 1.1, 1.1458334, 1.25, 1.75, 2.0] {
            for origin in [pos2(0.0, 0.0), pos2(12.3, 18.7), pos2(7.0, 31.0)] {
                for header in [false, true] {
                    let ctx = egui::Context::default();
                    ctx.set_pixels_per_point(scale);
                    let card = Rect::from_min_size(origin, vec2(240.0, 160.0));
                    let radius = egui::CornerRadius { nw: if header { 0 } else { 8 }, ne: if header { 0 } else { 8 }, sw: 8, se: 8 };
                    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                        let ctx = ui.ctx();
                        let painter = ctx.layer_painter(egui::LayerId::background());
                        let start = painter.add(egui::Shape::Noop);
                        painter.rect_filled(card, 0, egui::Color32::RED);
                        super::clip_card(&painter, start, card, radius);
                    });
                    output.textures_delta.clear();
                    let clips: Vec<_> =
                        output.shapes.iter().filter(|entry| matches!(entry.shape, egui::Shape::Rect(_))).map(|entry| entry.clip_rect).collect();
                    assert!(!clips.is_empty());
                    assert!(clips.len() <= 35, "only corner rows need separate scissors");
                    assert_eq!(clips.first().unwrap().top(), card.top());
                    assert_eq!(clips.last().unwrap().bottom(), card.bottom());
                    assert!(clips.iter().any(|clip| clip.left() == card.left() && clip.right() == card.right() && clip.height() > 100.0));
                    for pair in clips.windows(2) {
                        assert_eq!(pair[0].bottom(), pair[1].top(), "no seam or double-painted row");
                    }
                    if !header {
                        assert!(clips.first().unwrap().left() > card.left(), "a hidden header exposes rounded top corners");
                    }
                    assert!(clips.last().unwrap().left() > card.left(), "the bottom corner contains no card pixels");
                }
            }
        }
    }

    /// The background is drawn from the two colours it is given, top edge then bottom edge, on a
    /// bare context: no theme is published or read.
    #[test]
    fn the_background_is_a_gradient_of_the_colours_given() {
        let (top, bottom) = (egui::Color32::from_rgb(10, 20, 30), egui::Color32::from_rgb(200, 150, 100));
        let rect = Rect::from_min_size(pos2(5.0, 7.0), vec2(300.0, 200.0));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| super::paint_background(ui.painter(), rect, top, None, bottom));
        // The first frame of a bare context uploads the font atlas; nothing displays it here.
        out.textures_delta.clear();
        let meshes: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) => Some(mesh),
                _ => None,
            })
            .collect();
        assert_eq!(meshes.len(), 1);
        let corners: Vec<_> = meshes[0].vertices.iter().map(|v| (v.pos, v.color)).collect();
        let want = [(rect.left_top(), top), (rect.right_top(), top), (rect.right_bottom(), bottom), (rect.left_bottom(), bottom)];
        assert_eq!(corners, want);
        assert_eq!(meshes[0].indices, [0, 1, 2, 0, 2, 3]);
    }
}
