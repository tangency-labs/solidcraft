//! SolidCraft's own window painter and runner on a stock egui-wgpu and egui-winit (no eframe).
//!
//! eframe paints every window through egui-wgpu's `winit::Painter`, configured from one setting and
//! with no way to take over a frame. Two things SolidCraft needs don't fit that: a window other
//! than the main one (a pop-out) presenting without waiting for vsync, so it can't halve the main
//! window's frame rate (#9118), and the blur behind panels, which composes the frame itself
//! (#8876). [`painter::Painter`] is egui-wgpu 0.37's painter with those (and two small fixes, its
//! docs list them), and [`runner`] runs the windows on it, in every graphics mode of the desktop app.

pub use egui_wgpu;
pub use egui_wgpu::wgpu;
#[cfg(not(target_arch = "wasm32"))]
pub use egui_winit;

pub mod painter;
pub mod recovery;
#[cfg(not(target_arch = "wasm32"))]
pub mod runner;

/// Optional platform-provided presentation target for a native window's [`wgpu::Surface`].
///
/// On Windows with OpenGL, hosting the WGL surface inside a borderless child `HWND` prevents
/// drivers that ignore `WM_NCCALCSIZE` on `WS_CAPTION` windows from offsetting the image by a
/// system title bar's height. Returning `None` attaches the surface directly to the window.
pub trait SurfaceHost: Send + Sync {
    /// Returns the [`wgpu::SurfaceTarget`] to attach a [`wgpu::Surface`] to for `window` on
    /// `backend`, or `None` to present directly on `window`.
    fn create_target(
        &self,
        viewport_id: egui::ViewportId,
        window: &std::sync::Arc<winit::window::Window>,
        backend: wgpu::Backend,
    ) -> Option<wgpu::SurfaceTarget<'static>>;

    /// Synchronises the host target's geometry after `window` resized to `width` x `height` physical pixels.
    fn resize(&self, _viewport_id: egui::ViewportId, _width: u32, _height: u32) {}

    /// Releases any host target for `viewport_id` after its [`wgpu::Surface`] has been dropped.
    fn release(&self, _viewport_id: egui::ViewportId) {}

    /// Releases every host target after all [`wgpu::Surface`]s have been dropped.
    /// `surfaces_released` is `false` when dropping a lost device's surfaces timed out, so the
    /// host must not destroy native handles that the background release thread may still touch.
    fn release_all(&self, _surfaces_released: bool) {}

    /// Whether this host currently owns any active hosted surface target.
    /// Used so non-hosted paths keep [`painter::Painter::destroy`] and surface recreation order
    /// identical to `SurfaceHost`-free builds.
    fn has_targets(&self) -> bool {
        false
    }

    /// Called when [`painter::Painter`] falls back to presenting directly on `window` for
    /// `backend` because no hosted target could be created or attached, before configuring or
    /// presenting the fallback surface. Returns `true` if the host changed window chrome and the
    /// viewport should repaint.
    fn on_direct_fallback(&self, _viewport_id: egui::ViewportId, _window: &std::sync::Arc<winit::window::Window>, _backend: wgpu::Backend) -> bool {
        false
    }
}

/// The [`FrameCompositor`] the painter hands whole frames to, kept in egui's renderer's callback
/// resources by whatever composes them (`renderer.callback_resources.insert(Compositor(..))`, and
/// `remove` to take frames back).
pub struct Compositor(pub std::sync::Arc<dyn FrameCompositor>);

/// Draw `jobs`, a run of a frame whose meshes were all uploaded with one `update_buffers`, into
/// `pass`: `mesh_offset` counts every mesh of the frame before the run (also those with an empty
/// clip rectangle; callbacks take no mesh). Stock egui-wgpu draws a frame from its first mesh, so
/// the run is led by `mesh_offset` empty meshes clipped to nothing, which only advance its place
/// in the uploaded buffers.
pub fn render_run(
    renderer: &egui_wgpu::Renderer,
    pass: &mut wgpu::RenderPass<'static>,
    jobs: &[egui::ClippedPrimitive],
    screen: &egui_wgpu::ScreenDescriptor,
    mesh_offset: usize,
) {
    let skipped = || egui::ClippedPrimitive { clip_rect: egui::Rect::ZERO, primitive: egui::epaint::Primitive::Mesh(egui::Mesh::default()) };
    let mut run = Vec::with_capacity(mesh_offset + jobs.len());
    run.extend(std::iter::repeat_with(skipped).take(mesh_offset));
    run.extend(jobs.iter().cloned());
    renderer.render(pass, &run, screen);
}

/// Optional ownership of a complete frame, outside the egui primitive loop (the blur behind
/// panels). [`FrameCompositor::render`] returning false keeps the ordinary pass.
pub trait FrameCompositor: Send + Sync {
    /// select the native viewport before any effect preparation/painting.
    fn begin_viewport(&self, _viewport: u64) {}
    /// actual acquired target geometry, before callback preparation.
    fn screen(&self, _screen: &egui_wgpu::ScreenDescriptor, _resources: &mut egui_wgpu::CallbackResources) {}
    /// release target-dependent state on zero size or a lost device.
    fn suspend(&self) {}
    fn render(
        &self,
        renderer: &egui_wgpu::Renderer,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        jobs: &[egui::ClippedPrimitive],
        screen: &egui_wgpu::ScreenDescriptor,
        clear: [f32; 4],
    ) -> bool;

    /// Called only after the commands producing cached pixels have been submitted.
    fn submitted(&self) {}
}

/// the present mode a viewport's surface is configured with. The main window keeps
/// `configured`. Another window (the agent chat popped out into its own window) is an immediate
/// viewport: eframe draws and presents it inside the main window's frame, one surface after the
/// other. With vsync on both, every frame waited for the display twice, and on a compositor that
/// sends no frame callbacks to a window it isn't showing (Wayland: on another workspace, scrolled
/// away, covered) the main window stalled behind the other one's present. So another window
/// presents without waiting where its surface can (Mailbox, which doesn't tear, before
/// Immediate); the main window's vsync still paces both. A `configured` mode without vsync is
/// kept everywhere.
pub fn viewport_present_mode(root: bool, configured: wgpu::PresentMode, supported: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    use wgpu::PresentMode;
    let waits = matches!(configured, PresentMode::AutoVsync | PresentMode::Fifo | PresentMode::FifoRelaxed);
    if root || !waits {
        return configured;
    }
    [PresentMode::Mailbox, PresentMode::Immediate].into_iter().find(|mode| supported.contains(mode)).unwrap_or(configured)
}

/// the surface size for a window of `width` x `height` pixels on a device whose
/// textures are at most `max_side` on a side, and the scale it is drawn at. A window that fits is
/// unchanged (scale 1); a larger one shrinks uniformly, keeping its aspect ratio, so the image
/// the compositor stretches back over the window is not distorted. Never zero on a side.
pub fn clamp_surface_extent(width: u32, height: u32, max_side: u32) -> (u32, u32, f32) {
    let max_side = max_side.max(1);
    let (width, height) = (width.max(1), height.max(1));
    let longest = width.max(height);
    if longest <= max_side {
        return (width, height, 1.0);
    }
    let scale = f64::from(max_side) / f64::from(longest);
    let fit = |side: u32| -> u32 {
        let scaled = (f64::from(side) * scale).floor() as u32;
        scaled.clamp(1, max_side)
    };
    let scale_f32 = scale as f32;
    (fit(width), fit(height), scale_f32)
}

#[cfg(test)]
mod tests {
    use super::{clamp_surface_extent, viewport_present_mode};
    use crate::wgpu::PresentMode;

    #[test]
    fn a_window_that_fits_is_unchanged() {
        assert_eq!(clamp_surface_extent(3840, 2160, 8192), (3840, 2160, 1.0));
        assert_eq!(clamp_surface_extent(8192, 8192, 8192), (8192, 8192, 1.0));
    }

    #[test]
    fn the_reported_window_is_clamped_to_the_device_limit() {
        // #869: 11512 x 6808 requested against a maximum of 8192.
        let (w, h, s) = clamp_surface_extent(11512, 6808, 8192);
        assert_eq!(w, 8192);
        assert!((s - 8192.0 / 11512.0).abs() < 1e-6);
        let expected_h = 6808.0 * 8192.0 / 11512.0;
        assert!((f64::from(h) - expected_h).abs() <= 1.0, "{h} vs {expected_h}");
    }

    #[test]
    fn a_tall_window_is_clamped_on_its_height() {
        let (w, h, s) = clamp_surface_extent(2000, 20000, 8192);
        assert_eq!((w, h), (819, 8192));
        assert!(s < 1.0);
    }

    #[test]
    fn extreme_sizes_never_give_zero_or_exceed_the_limit() {
        for (w, h, m) in [(u32::MAX, 1, 8192), (1, u32::MAX, 8192), (u32::MAX, u32::MAX, 16384), (0, 0, 8192), (5000, 3000, 0), (100_000, 3, 2048)] {
            let (cw, ch, s) = clamp_surface_extent(w, h, m);
            assert!(cw >= 1 && ch >= 1, "{w}x{h} max {m} gave {cw}x{ch}");
            assert!(cw <= m.max(1) && ch <= m.max(1), "{w}x{h} max {m} gave {cw}x{ch}");
            assert!(s > 0.0 && s <= 1.0);
        }
    }

    #[test]
    fn a_popped_out_window_presents_without_waiting_for_the_display() {
        let wayland = [PresentMode::Fifo, PresentMode::Mailbox, PresentMode::Immediate];
        assert_eq!(viewport_present_mode(false, PresentMode::AutoVsync, &wayland), PresentMode::Mailbox);
        assert_eq!(viewport_present_mode(false, PresentMode::Fifo, &[PresentMode::Fifo, PresentMode::Immediate]), PresentMode::Immediate);
        // The main window keeps its vsync: it paces both.
        assert_eq!(viewport_present_mode(true, PresentMode::AutoVsync, &wayland), PresentMode::AutoVsync);
    }

    /// #36882: a panel dragged out of the main window gets its window made again on release. That
    /// let go of every window's surface, so the main window, which stayed open, never painted
    /// again. The surface host hears what is let go: that one window, not all of them.
    #[test]
    fn a_window_made_again_lets_go_of_its_own_surface_only() {
        use crate::{SurfaceHost, egui_wgpu, painter::Painter, wgpu};
        use egui::ViewportId;
        use std::sync::{Arc, Mutex};

        #[derive(Debug, PartialEq, Eq)]
        enum Released {
            One(ViewportId),
            All,
        }

        #[derive(Default)]
        struct RecordingHost(Mutex<Vec<Released>>);
        impl SurfaceHost for RecordingHost {
            fn create_target(
                &self,
                _viewport_id: ViewportId,
                _window: &Arc<winit::window::Window>,
                _backend: wgpu::Backend,
            ) -> Option<wgpu::SurfaceTarget<'static>> {
                None
            }
            fn release(&self, viewport_id: ViewportId) {
                self.0.lock().unwrap().push(Released::One(viewport_id));
            }
            fn release_all(&self, _surfaces_released: bool) {
                self.0.lock().unwrap().push(Released::All);
            }
        }

        let host = Arc::new(RecordingHost::default());
        let config = egui_wgpu::WgpuConfiguration::default();
        let mut painter = pollster::block_on(Painter::new(egui::Context::default(), config, false, egui_wgpu::RendererOptions::default()))
            .with_surface_host(Some(Arc::clone(&host) as Arc<dyn SurfaceHost>));
        let panel = ViewportId::from_hash_of("panel window");
        pollster::block_on(painter.set_window(panel, None)).unwrap();
        assert_eq!(*host.0.lock().unwrap(), vec![Released::One(panel)], "the main window keeps its surface");
    }

    #[test]
    fn a_surface_that_only_waits_and_a_chosen_mode_without_vsync_are_kept() {
        assert_eq!(viewport_present_mode(false, PresentMode::AutoVsync, &[PresentMode::Fifo]), PresentMode::AutoVsync);
        assert_eq!(viewport_present_mode(false, PresentMode::Fifo, &[]), PresentMode::Fifo);
        for configured in [PresentMode::AutoNoVsync, PresentMode::Immediate, PresentMode::Mailbox] {
            assert_eq!(viewport_present_mode(false, configured, &[PresentMode::Fifo, PresentMode::Mailbox]), configured);
            assert_eq!(viewport_present_mode(true, configured, &[PresentMode::Fifo]), configured);
        }
    }

    #[test]
    fn a_minimized_or_zero_sized_window_does_not_present() {
        use crate::painter::window_can_present;
        assert!(window_can_present(1280, 720, Some(false)));
        assert!(window_can_present(1280, 720, None), "platforms without minimized state keep presenting when sized");
        assert!(!window_can_present(0, 0, Some(true)));
        assert!(!window_can_present(0, 720, Some(false)));
        assert!(!window_can_present(1280, 0, None));
        assert!(!window_can_present(1280, 720, Some(true)), "minimized window must skip present even if size is stale");
    }

    #[test]
    fn stale_surface_extent_reconciles_to_live_window_size() {
        use crate::painter::reconcile_extent;
        use core::num::NonZeroU32;

        // Stale surface after a missed resize reconciles to the live client size.
        assert_eq!(reconcile_extent(true, (1920, 1080), (1900, 1060)), Some((NonZeroU32::new(1900).unwrap(), NonZeroU32::new(1060).unwrap())));
        // Zero-size surface installed while minimized reconciles once presentable.
        assert_eq!(reconcile_extent(true, (0, 0), (1280, 720)), Some((NonZeroU32::new(1280).unwrap(), NonZeroU32::new(720).unwrap())));
        // Matching requested size (including device-clamped oversized windows) does not reconfigure.
        assert_eq!(reconcile_extent(true, (1920, 1080), (1920, 1080)), None);
        assert_eq!(reconcile_extent(true, (11512, 6808), (11512, 6808)), None);
        // Minimized or zero-sized windows do not reconcile.
        assert_eq!(reconcile_extent(false, (1920, 1080), (1900, 1060)), None);
        assert_eq!(reconcile_extent(true, (1920, 1080), (0, 1060)), None);
        assert_eq!(reconcile_extent(true, (1920, 1080), (1900, 0)), None);
    }

    #[test]
    fn recreated_surface_prefers_live_window_size_over_stale_requested() {
        use crate::painter::recreate_extent;

        assert_eq!(recreate_extent((1920, 1080), (1600, 900)), (1600, 900));
        assert_eq!(recreate_extent((0, 0), (1280, 720)), (1280, 720));
        assert_eq!(recreate_extent((1920, 1080), (0, 0)), (1920, 1080));
        assert_eq!(recreate_extent((1920, 1080), (1600, 0)), (1920, 1080));
        assert_eq!(recreate_extent((1920, 1080), (0, 900)), (1920, 1080));
    }

    #[test]
    fn a_skipped_minimized_viewport_syncs_shared_textures_before_skipping() {
        use crate::painter::sync_textures_and_skip_present_with;
        use crate::recovery::TextureShadow;
        use crate::{FrameCompositor, egui_wgpu, wgpu};
        use egui::TextureId;
        use egui::epaint::textures::{TextureOptions, TexturesDelta};
        use egui::epaint::{Color32, ColorImage, ImageData, ImageDelta};
        use std::sync::{Arc, Mutex};

        #[derive(Debug, PartialEq, Eq)]
        enum Event {
            Upload(TextureId, bool),
            Suspend,
            Submit,
            Free(TextureId),
        }

        struct RecordingCompositor(Arc<Mutex<Vec<Event>>>);
        impl FrameCompositor for RecordingCompositor {
            fn suspend(&self) {
                if let Ok(mut events) = self.0.lock() {
                    events.push(Event::Suspend);
                }
            }
            fn render(
                &self,
                _renderer: &egui_wgpu::Renderer,
                _encoder: &mut wgpu::CommandEncoder,
                _target: &wgpu::TextureView,
                _jobs: &[egui::ClippedPrimitive],
                _screen: &egui_wgpu::ScreenDescriptor,
                _clear: [f32; 4],
            ) -> bool {
                false
            }
        }

        let image = |w: usize, h: usize, colour: Color32| Arc::new(ColorImage::new([w, h], vec![colour; w * h]));
        let font = TextureId::Managed(0);
        let dropped = TextureId::Managed(5);
        let events = Arc::new(Mutex::new(Vec::new()));
        let compositor: Arc<dyn FrameCompositor> = Arc::new(RecordingCompositor(Arc::clone(&events)));

        // Simulate a device reset followed by a partial glyph update arriving on a minimized viewport.
        let mut shadow = TextureShadow::default();
        shadow.set(font, &ImageDelta::full(image(4, 4, Color32::BLACK), TextureOptions::LINEAR));
        let mut restore_textures = true;

        let mut delta = TexturesDelta::default();
        delta.push(font, ImageDelta::partial([1, 1], image(2, 2, Color32::WHITE), TextureOptions::LINEAR));
        delta.free(dropped);

        let skipped = sync_textures_and_skip_present_with(
            &mut shadow,
            &mut restore_textures,
            &mut delta,
            Some(&compositor),
            false,
            false,
            |id, d| events.lock().unwrap().push(Event::Upload(id, d.is_whole())),
            || events.lock().unwrap().push(Event::Submit),
            |id| events.lock().unwrap().push(Event::Free(*id)),
        );
        assert!(skipped, "minimized viewport without capture skips surface acquisition and presentation");
        assert!(!restore_textures, "restored shadow textures before applying partial font delta");
        assert!(delta.is_empty(), "minimized viewport drains both uploaded and freed texture deltas");
        assert_eq!(
            *events.lock().unwrap(),
            vec![Event::Upload(font, true), Event::Upload(font, false), Event::Suspend, Event::Submit, Event::Free(dropped)],
            "restore and partial font upload run before suspend; queue submit runs before free"
        );
        let full = shadow.full();
        let [(id, whole)] = full.as_slice() else { panic!("expected only font texture in shadow, got {}", full.len()) };
        assert_eq!(*id, font);
        let ImageData::Color(pixels) = &whole.image;
        assert_eq!(pixels.pixels().iter().filter(|p| **p == Color32::WHITE).count(), 4, "partial glyph patch reached shadow");

        // Minimized viewport with offscreen capture uploads set, suspends, and defers frees.
        events.lock().unwrap().clear();
        let temp = TextureId::Managed(8);
        let mut capture_delta = TexturesDelta::default();
        capture_delta.push(temp, ImageDelta::full(image(2, 2, Color32::GREEN), TextureOptions::NEAREST));
        capture_delta.free(temp);
        let skipped = sync_textures_and_skip_present_with(
            &mut shadow,
            &mut restore_textures,
            &mut capture_delta,
            Some(&compositor),
            false,
            true,
            |id, d| events.lock().unwrap().push(Event::Upload(id, d.is_whole())),
            || events.lock().unwrap().push(Event::Submit),
            |id| events.lock().unwrap().push(Event::Free(*id)),
        );
        assert!(!skipped, "offscreen capture continues past minimized skip");
        assert!(capture_delta.set.is_empty(), "capture path uploads textures");
        assert!(capture_delta.free.contains(&temp), "capture path defers frees until after render submit");
        assert_eq!(*events.lock().unwrap(), vec![Event::Upload(temp, true), Event::Suspend]);

        // Visible viewport uploads textures without suspending compositor or skipping present.
        events.lock().unwrap().clear();
        let mut visible_delta = TexturesDelta::default();
        visible_delta.push(font, ImageDelta::partial([0, 0], image(1, 1, Color32::BLUE), TextureOptions::LINEAR));
        visible_delta.free(temp);
        let skipped = sync_textures_and_skip_present_with(
            &mut shadow,
            &mut restore_textures,
            &mut visible_delta,
            Some(&compositor),
            true,
            false,
            |id, d| events.lock().unwrap().push(Event::Upload(id, d.is_whole())),
            || events.lock().unwrap().push(Event::Submit),
            |id| events.lock().unwrap().push(Event::Free(*id)),
        );
        assert!(!skipped, "visible viewport proceeds to present");
        assert!(visible_delta.set.is_empty());
        assert!(visible_delta.free.contains(&temp));
        assert_eq!(*events.lock().unwrap(), vec![Event::Upload(font, false)]);
        capture_delta.clear();
        visible_delta.clear();
    }

    #[test]
    fn a_skipped_minimized_viewport_still_uploads_shared_textures_and_frees_dropped_ones() {
        use crate::painter::sync_textures_and_skip_present;
        use crate::recovery::TextureShadow;
        use crate::{FrameCompositor, egui_wgpu, wgpu};
        use egui::TextureId;
        use egui::epaint::textures::{TextureOptions, TexturesDelta};
        use egui::epaint::{Color32, ColorImage, ImageData, ImageDelta};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct SuspendCounter(AtomicUsize);
        impl FrameCompositor for SuspendCounter {
            fn suspend(&self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
            fn render(
                &self,
                _renderer: &egui_wgpu::Renderer,
                _encoder: &mut wgpu::CommandEncoder,
                _target: &wgpu::TextureView,
                _jobs: &[egui::ClippedPrimitive],
                _screen: &egui_wgpu::ScreenDescriptor,
                _clear: [f32; 4],
            ) -> bool {
                false
            }
        }

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).or_else(|_| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { force_fallback_adapter: true, ..Default::default() }))
        });
        let Ok(adapter) = adapter else {
            eprintln!("no graphics adapter: skipped");
            return;
        };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) else {
            eprintln!("no graphics device: skipped");
            return;
        };
        let config = egui_wgpu::WgpuConfiguration {
            wgpu_setup: egui_wgpu::WgpuSetup::Existing(egui_wgpu::WgpuSetupExisting { instance: instance.clone(), adapter, device, queue }),
            ..Default::default()
        };
        let Ok(render_state) = pollster::block_on(egui_wgpu::RenderState::create(&config, &instance, None, egui_wgpu::RendererOptions::default()))
        else {
            eprintln!("no render state: skipped");
            return;
        };

        let image = |w: usize, h: usize, colour: Color32| Arc::new(ColorImage::new([w, h], vec![colour; w * h]));
        let font = TextureId::Managed(0);
        let dropped = TextureId::Managed(5);
        let counter = Arc::new(SuspendCounter(AtomicUsize::new(0)));
        let compositor: Arc<dyn FrameCompositor> = Arc::clone(&counter) as Arc<dyn FrameCompositor>;

        // Pre-populate shadow to simulate a device reset followed by a partial glyph delta
        // arriving on a minimized viewport.
        let mut shadow = TextureShadow::default();
        shadow.set(font, &ImageDelta::full(image(4, 4, Color32::BLACK), TextureOptions::LINEAR));
        shadow.set(dropped, &ImageDelta::full(image(2, 2, Color32::RED), TextureOptions::NEAREST));
        let mut restore_textures = true;

        let mut delta = TexturesDelta::default();
        delta.push(font, ImageDelta::partial([1, 1], image(2, 2, Color32::WHITE), TextureOptions::LINEAR));
        delta.free(dropped);

        let skipped = sync_textures_and_skip_present(&render_state, &mut shadow, &mut restore_textures, &mut delta, Some(&compositor), false, false);
        assert!(skipped, "minimized viewport without capture skips surface acquisition and presentation");
        assert!(!restore_textures, "restored shadow textures before applying partial font delta");
        assert!(delta.is_empty(), "minimized viewport drains both uploaded and freed texture deltas");
        assert_eq!(counter.0.load(Ordering::SeqCst), 1, "minimized viewport suspends compositor");
        {
            let renderer = render_state.renderer.read();
            assert!(renderer.texture(&font).is_some(), "shared font atlas is uploaded to the renderer");
            assert!(renderer.texture(&dropped).is_none(), "freed texture is removed from the renderer");
        }
        let full = shadow.full();
        let [(id, whole)] = full.as_slice() else { panic!("expected only font texture in shadow, got {}", full.len()) };
        assert_eq!(*id, font);
        let ImageData::Color(pixels) = &whole.image;
        assert_eq!(pixels.pixels().iter().filter(|p| **p == Color32::WHITE).count(), 4, "partial glyph patch reached shadow");

        // Minimized viewport with offscreen capture still runs the render pass and defers frees.
        let temp = TextureId::Managed(8);
        let mut capture_delta = TexturesDelta::default();
        capture_delta.push(temp, ImageDelta::full(image(2, 2, Color32::GREEN), TextureOptions::NEAREST));
        capture_delta.free(temp);
        let skipped =
            sync_textures_and_skip_present(&render_state, &mut shadow, &mut restore_textures, &mut capture_delta, Some(&compositor), false, true);
        assert!(!skipped, "offscreen capture continues past minimized skip");
        assert!(capture_delta.set.is_empty(), "capture path uploads textures");
        assert!(capture_delta.free.contains(&temp), "capture path keeps frees until after render submit");
        assert_eq!(counter.0.load(Ordering::SeqCst), 2, "minimized capture still suspends compositor");
        assert!(render_state.renderer.read().texture(&temp).is_some(), "texture stays alive for capture render");

        // Visible viewport uploads textures without suspending compositor or skipping present.
        let mut visible_delta = TexturesDelta::default();
        visible_delta.free(temp);
        let skipped =
            sync_textures_and_skip_present(&render_state, &mut shadow, &mut restore_textures, &mut visible_delta, Some(&compositor), true, false);
        assert!(!skipped, "visible viewport proceeds to present");
        assert_eq!(counter.0.load(Ordering::SeqCst), 2, "visible viewport does not suspend compositor");
        assert!(visible_delta.free.contains(&temp), "visible viewport defers frees until after render submit");
        visible_delta.clear();
        capture_delta.clear();
    }

    /// A device that refuses a part of egui's renderer is an error the app can fall back from, not
    /// wgpu's panic (#26819: Direct3D 12 on an Intel Arc refused the pipeline 3 ms after the start).
    /// Three samples per pixel is a count no device has, so any adapter refuses the same pipeline.
    #[test]
    fn a_device_that_refuses_the_interfaces_pipeline_is_an_error_and_not_a_crash() {
        use crate::painter::{OpenError, open_render_state};
        use crate::{egui_wgpu, wgpu};
        use std::sync::Arc;

        let pick_first: egui_wgpu::NativeAdapterSelectorMethod =
            Arc::new(|adapters, _| adapters.first().cloned().ok_or_else(|| "no graphics adapter".to_owned()));
        // With Graphics on Automatic wgpu picks the adapter; a chosen one goes through a selector.
        for selector in [None, Some(pick_first)] {
            let route = if selector.is_some() { "chosen" } else { "automatic" };
            let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
            setup.native_adapter_selector = selector;
            setup.device_descriptor = Arc::new(|adapter| wgpu::DeviceDescriptor {
                required_limits: wgpu::Limits { max_texture_dimension_2d: 2048, ..wgpu::Limits::downlevel_webgl2_defaults() }
                    .using_alignment(adapter.limits()),
                ..Default::default()
            });
            let config = egui_wgpu::WgpuConfiguration { wgpu_setup: setup.into(), ..Default::default() };
            let instance = pollster::block_on(config.wgpu_setup.new_instance());
            let open = |msaa_samples| {
                let options = egui_wgpu::RendererOptions { msaa_samples, ..Default::default() };
                pollster::block_on(open_render_state(&config, &instance, None, options))
            };
            let made = match open(1) {
                Ok(made) => made,
                Err(OpenError::Wgpu(error)) if std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none() => {
                    eprintln!("{route}: no graphics device: skipped ({error})");
                    continue;
                }
                Err(error) => panic!("{route}: a renderer every device can make: {error}"),
            };
            eprintln!("{route}: {:?}", made.adapter.get_info());
            assert_eq!(made.device.limits().max_texture_dimension_2d, 2048, "{route}: the device the configuration asks for");
            match open(3) {
                Err(OpenError::Renderer(error)) => assert!(error.to_string().contains("egui_pipeline"), "{route}: {error}"),
                Err(error) => panic!("{route}: another error: {error}"),
                Ok(_) => panic!("{route}: three samples per pixel were accepted"),
            }
        }
    }
}
