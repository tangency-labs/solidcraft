//! Surviving a lost graphics device on our own runner (the driver was reset, Windows' TDR among
//! others, or the GPU went away): the windows stay open and the app keeps everything it holds.
//!
//! A lost device can't be used again, and everything made on it goes with it. So the painter
//! makes a new device for the same windows ([`crate::painter::Painter::reset_device`]), puts
//! egui's textures back from the copy it keeps of them ([`TextureShadow`]), and the runner hands
//! the new device to the app ([`crate::runner::App::device_recreated`]), which builds its own GPU
//! resources again. The app asks for it ([`DeviceReset::request`]) when it sees the loss, and
//! after [`SOFTWARE_AFTER`] losses in one session asks for the software renderer instead
//! ([`after_loss`]), which doesn't depend on the graphics driver.
//!
//! The old device and everything made on it, the window surfaces first (a window takes one swap
//! chain at a time), are dropped on a thread of their own: on a lost NVIDIA device dropping a swap
//! chain busy-waits in the driver and never returns (#9044). They are waited for
//! [`SURFACE_RELEASE`]; when that runs out, the app closes and starts again as it did before.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use egui::TextureId;
use egui::epaint::textures::TextureOptions;
use egui::epaint::{ColorImage, ImageData, ImageDelta};
use egui_wgpu::WgpuConfiguration;

/// Losses in one session after which the next device is the software renderer's.
pub const SOFTWARE_AFTER: u32 = 3;

/// How long the lost device's window surfaces (and the device, which is polled until it has
/// finished its work) may take to be released before the new device gives up on them
/// (`Painter::reset_device`). The software renderer (WARP, llvmpipe) on a busy machine can take
/// more than 3 s to finish the frames in flight: 3 s made one in-place recovery in a few on CI's
/// Windows runner fall back to the restart. This only bounds a driver that never returns (#9044).
pub const SURFACE_RELEASE: std::time::Duration = std::time::Duration::from_secs(10);

/// What the app does about its `losses`-th lost device this session (counting this one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterLoss {
    /// Make a new device the way the window's first one was made.
    Recreate,
    /// Make the new device on the software renderer, for the rest of the session.
    Software,
}

/// [`AfterLoss`] for the `losses`-th loss this session; `software` when the session already
/// chose the software renderer at launch (its normal setup already requests it).
pub fn after_loss(losses: u32, software: bool) -> AfterLoss {
    if losses >= SOFTWARE_AFTER && !software { AfterLoss::Software } else { AfterLoss::Recreate }
}

/// After a hardware device was lost, a driver reset can leave just the software adapter
/// visible on the old instance (#32896). Try a fresh instance once, before configuring the
/// first surface. Keep a working device if the second attempt fails or also gives software.
pub(crate) async fn prefer_hardware<T, E>(
    retry: bool,
    first: Result<T, E>,
    adapter: impl Fn(&T) -> wgpu::DeviceType,
    fresh: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    if !retry || first.as_ref().is_ok_and(|device| adapter(device) != wgpu::DeviceType::Cpu) {
        return first;
    }
    log::info!("graphics: no hardware device after a loss; trying a fresh instance");
    match fresh.await {
        Ok(device) if first.is_err() || adapter(&device) != wgpu::DeviceType::Cpu => Ok(device),
        _ => first,
    }
}

/// A new device asked for: made with `config` (`None`: the painter's own), else, when that makes
/// none, with `fallback` (the software renderer's).
pub struct Request {
    pub config: Option<WgpuConfiguration>,
    pub fallback: Option<WgpuConfiguration>,
}

/// The app's way to ask the runner for a new device (any thread); the runner takes the request
/// between frames.
#[derive(Clone, Default)]
pub struct DeviceReset {
    request: Arc<Mutex<Option<Request>>>,
    /// The painter can't draw on the device any more, though wgpu doesn't count it as lost.
    unusable: Arc<AtomicBool>,
}

impl DeviceReset {
    /// Ask for a new device, made with `config` (`None`: as before). A later request before the
    /// runner takes it replaces an earlier one, except that the software renderer once asked for
    /// stays asked for.
    pub fn request(&self, config: Option<WgpuConfiguration>, fallback: Option<WgpuConfiguration>) {
        if let Ok(mut pending) = self.request.lock() {
            let keep = pending.as_ref().is_some_and(|p| p.config.is_some()) && config.is_none();
            if !keep {
                *pending = Some(Request { config, fallback });
            }
        }
    }

    /// The painter's word that no frame can be drawn on the device any more though it isn't lost.
    pub(crate) fn mark_unusable(&self) {
        self.unusable.store(true, Ordering::Release);
    }

    /// The painter said so, and the app hasn't taken it yet ([`Self::take_unusable`]).
    pub(crate) fn unusable(&self) -> bool {
        self.unusable.load(Ordering::Acquire)
    }

    /// Whether the painter said so ([`Self::mark_unusable`]) since this was last asked: the app
    /// then takes the device for lost.
    pub fn take_unusable(&self) -> bool {
        self.unusable.swap(false, Ordering::AcqRel)
    }

    /// The request to act on now, if there is one.
    pub fn take(&self) -> Option<Request> {
        self.request.lock().ok().and_then(|mut pending| pending.take())
    }

    /// A request is waiting.
    pub fn pending(&self) -> bool {
        self.request.lock().is_ok_and(|pending| pending.is_some())
    }
}

/// egui's textures as the device was last given them: a new device starts empty, and egui only
/// ever sends changes, so the painter keeps this copy to give a new device everything at once.
/// Native textures the app registers itself are the app's to register again.
#[derive(Default)]
pub struct TextureShadow {
    textures: std::collections::HashMap<TextureId, (Arc<ColorImage>, TextureOptions)>,
}

impl TextureShadow {
    /// `delta` was applied to the device's texture `id`.
    pub fn set(&mut self, id: TextureId, delta: &ImageDelta) {
        let ImageData::Color(image) = &delta.image;
        match delta.pos {
            None => {
                self.textures.insert(id, (Arc::clone(image), delta.options));
            }
            Some([x, y]) => {
                // A patch of a texture this copy has; one it lacks (sent before the copy was
                // kept) can't be completed and is left to the next whole update.
                let Some((whole, options)) = self.textures.get_mut(&id) else { return };
                *options = delta.options;
                let whole = Arc::make_mut(whole);
                let [width, height] = whole.resolution();
                let [patch_width, patch_height] = image.resolution();
                for row in 0..patch_height {
                    let to_y = y + row;
                    if to_y >= height || x >= width {
                        break;
                    }
                    let count = patch_width.min(width - x);
                    let from = row * patch_width;
                    let to = to_y * width + x;
                    if let (Some(src), Some(dst)) = (image.pixels().get(from..from + count), whole.pixels_mut().get_mut(to..to + count)) {
                        dst.copy_from_slice(src);
                    }
                }
            }
        }
    }

    /// The device's texture `id` was freed.
    pub fn free(&mut self, id: &TextureId) {
        self.textures.remove(id);
    }

    /// Every texture whole, for a new device.
    pub fn full(&self) -> Vec<(TextureId, ImageDelta)> {
        self.textures.iter().map(|(id, (image, options))| (*id, ImageDelta::full(Arc::clone(image), *options))).collect()
    }

    /// How many textures are kept.
    pub fn len(&self) -> usize {
        self.textures.len()
    }

    pub fn is_empty(&self) -> bool {
        self.textures.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Color32;

    fn image(width: usize, height: usize, colour: Color32) -> Arc<ColorImage> {
        Arc::new(ColorImage::new([width, height], vec![colour; width * height]))
    }

    #[test]
    fn three_losses_switch_to_software_and_software_is_made_again() {
        assert_eq!(after_loss(1, false), AfterLoss::Recreate);
        assert_eq!(after_loss(2, false), AfterLoss::Recreate);
        assert_eq!(after_loss(3, false), AfterLoss::Software);
        assert_eq!(after_loss(7, false), AfterLoss::Software);
        assert_eq!(after_loss(3, true), AfterLoss::Recreate, "already on software");
    }

    #[test]
    fn a_temporary_software_adapter_gets_one_more_hardware_attempt() {
        use wgpu::DeviceType::{Cpu, IntegratedGpu};
        let choose = |first, second| pollster::block_on(prefer_hardware(true, first, |d: &(_, u8)| d.0, std::future::ready(second)));
        let cpu = Ok((Cpu, 1));
        let gpu = Ok((IntegratedGpu, 2));
        let failed = Err("no device");
        assert_eq!(choose(cpu, gpu), gpu);
        assert_eq!(choose(cpu, Ok((Cpu, 2))), cpu);
        assert_eq!(choose(cpu, failed), cpu);
        assert_eq!(choose(failed, gpu), gpu);
        assert_eq!(choose(failed, failed), failed);
        for (retry, first) in [(true, gpu), (false, cpu), (false, failed)] {
            let got = pollster::block_on(prefer_hardware(retry, first, |d| d.0, async { panic!("unexpected adapter retry") }));
            assert_eq!(got, first);
        }
    }

    #[test]
    fn surface_changes_survive_a_return_from_software() {
        use crate::painter::Painter;
        let config = WgpuConfiguration::default();
        let mut changed = config.surface;
        changed.present_mode = wgpu::PresentMode::AutoNoVsync;
        changed.desired_maximum_frame_latency = Some(3);
        assert_ne!(config.surface, changed);
        let mut painter = pollster::block_on(Painter::new(egui::Context::default(), config.clone(), false, Default::default()));
        // No window or device needed. Include a setting already active on the fallback.
        for surface in [config.surface, changed] {
            painter.set_surface_config(config.surface);
            painter.reset_device(Some(WgpuConfiguration { surface, ..config.clone() }));
            painter.set_surface_config(changed);
            painter.reset_device(None);
            assert_eq!(painter.surface_config(), changed);
        }
    }

    #[test]
    fn a_software_request_is_not_replaced_by_a_plain_one() {
        let reset = DeviceReset::default();
        assert!(reset.take().is_none() && !reset.pending());
        reset.request(None, None);
        assert!(reset.pending());
        reset.request(Some(WgpuConfiguration::default()), None);
        reset.request(None, Some(WgpuConfiguration::default()));
        assert!(reset.take().is_some_and(|r| r.config.is_some()));
        assert!(reset.take().is_none(), "taken once");
    }

    #[test]
    fn the_shadow_holds_whole_textures_their_patches_and_forgets_freed_ones() {
        let mut shadow = TextureShadow::default();
        let font = TextureId::Managed(0);
        let icon = TextureId::Managed(7);
        shadow.set(font, &ImageDelta::full(image(4, 3, Color32::BLACK), TextureOptions::LINEAR));
        shadow.set(icon, &ImageDelta::full(image(2, 2, Color32::RED), TextureOptions::NEAREST));
        // A 2x2 patch at (3, 1): its right column falls outside the 4-wide texture.
        shadow.set(font, &ImageDelta::partial([3, 1], image(2, 2, Color32::WHITE), TextureOptions::LINEAR));
        // A patch of a texture it never saw is ignored.
        shadow.set(TextureId::Managed(9), &ImageDelta::partial([0, 0], image(1, 1, Color32::WHITE), TextureOptions::LINEAR));
        shadow.free(&icon);
        let full = shadow.full();
        let [(id, delta)] = full.as_slice() else { panic!("one whole delta, not {}", full.len()) };
        assert_eq!(*id, font);
        assert!(delta.is_whole());
        let ImageData::Color(got) = &delta.image;
        let white: Vec<usize> = got.pixels().iter().enumerate().filter(|(_, p)| **p == Color32::WHITE).map(|(i, _)| i).collect();
        // (3, 1) and (3, 2) in a 4-wide image.
        assert_eq!(white, vec![7, 11]);
    }

    #[test]
    fn surface_configuration_rejects_validation_errors() {
        use crate::painter::surface_configuration_succeeded;

        assert!(surface_configuration_succeeded(None));
        let description = "Failed to wait for GPU to come idle before reconfiguring the Surface";
        let error = crate::wgpu::Error::Validation { source: description.into(), description: description.into() };
        assert!(!surface_configuration_succeeded(Some(error)));
        assert!(surface_configuration_succeeded(None), "a later successful configure can draw again");
    }

    /// #25281: a refused configure sets the surface's flag and keeps frames from being taken;
    /// the next successful configure clears it and drawing resumes.
    #[test]
    fn a_refused_configure_skips_frames_until_one_succeeds() {
        use crate::painter::{record_configure, surface_configuration_succeeded};

        let mut config_failed = false;
        let description = "Failed to wait for GPU to come idle before reconfiguring the Surface";
        let error = crate::wgpu::Error::Validation { source: description.into(), description: description.into() };
        assert!(!record_configure(&mut config_failed, surface_configuration_succeeded(Some(error))), "no frame after a refusal");
        assert!(config_failed, "the refusal is remembered, so the next frame configures again first");
        assert!(record_configure(&mut config_failed, surface_configuration_succeeded(None)), "a frame after success");
        assert!(!config_failed, "success clears the flag");
    }

    /// #25217: the UI's frame uploaded on a lost device skips the frame instead of ending the app
    /// with egui-wgpu's "Failed to create staging buffer". Needs a graphics adapter; skipped
    /// without one.
    #[test]
    fn the_ui_frame_uploaded_on_a_lost_device_is_skipped_without_a_panic() {
        use crate::wgpu;
        use egui::epaint::{ClippedPrimitive, Mesh, Primitive, Rect, pos2};
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no graphics adapter: skipped");
            return;
        };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) else {
            eprintln!("no graphics device: skipped");
            return;
        };
        let mut renderer = egui_wgpu::Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm, egui_wgpu::RendererOptions::default());
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(Rect::from_min_max(pos2(0.0, 0.0), pos2(10.0, 10.0)), Color32::RED);
        let primitives = vec![ClippedPrimitive { clip_rect: Rect::EVERYTHING, primitive: Primitive::Mesh(mesh) }; 4];
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [64, 64], pixels_per_point: 1.0 };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        assert!(
            crate::painter::upload_buffers(&mut renderer, &device, &queue, &mut encoder, &primitives, &screen, &Default::default()).is_some(),
            "a working device uploads"
        );
        device.destroy();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        // egui-wgpu gets no staging buffer on it and panics (renderer.rs, as reported): caught.
        assert!(crate::painter::upload_buffers(&mut renderer, &device, &queue, &mut encoder, &primitives, &screen, &Default::default()).is_none());
    }

    /// #42766: a buffer of the UI that couldn't be made larger (here past the device's limit, for a
    /// user when graphics memory runs out) stays unusable, and the renderer doesn't make it again:
    /// the smallest frame fails too, on a device that isn't lost. The app is told, and asks for a
    /// new one. Another panic while the frame is prepared says nothing of the device. Needs a
    /// graphics adapter; skipped without.
    #[test]
    fn a_device_whose_ui_buffers_cannot_grow_is_reported_unusable() {
        use crate::wgpu;
        use egui::epaint::{ClippedPrimitive, Mesh, Primitive, Rect, pos2};
        struct Panics;
        impl egui_wgpu::CallbackTrait for Panics {
            fn prepare(
                &self,
                _: &wgpu::Device,
                _: &wgpu::Queue,
                _: &egui_wgpu::ScreenDescriptor,
                _: &mut wgpu::CommandEncoder,
                _: &mut egui_wgpu::CallbackResources,
            ) -> Vec<wgpu::CommandBuffer> {
                panic!("a bug in a picture")
            }
            fn paint(&self, _: egui::PaintCallbackInfo, _: &mut wgpu::RenderPass<'static>, _: &egui_wgpu::CallbackResources) {}
        }
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no graphics adapter: skipped");
            return;
        };
        // Room for the renderer's first buffers (20 KiB of vertices, 12 KiB of indices) and for what
        // the frames below need, not for the doubled buffers they ask for.
        let limits = wgpu::Limits { max_buffer_size: 30_000, ..wgpu::Limits::downlevel_defaults() };
        let descriptor = wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() };
        let (device, queue) = match pollster::block_on(adapter.request_device(&descriptor)) {
            Ok(made) => made,
            Err(e) => {
                eprintln!("no graphics device: skipped ({e})");
                return;
            }
        };
        device.on_uncaptured_error(Arc::new(|e: wgpu::Error| eprintln!("GPU: {e}")));
        let lost = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&lost);
        device.set_device_lost_callback(move |_, _| seen.store(true, Ordering::Release));
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(Rect::from_min_max(pos2(0.0, 0.0), pos2(10.0, 10.0)), Color32::RED);
        let frame = |rects: usize| vec![ClippedPrimitive { clip_rect: Rect::EVERYTHING, primitive: Primitive::Mesh(mesh.clone()) }; rects];
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [64, 64], pixels_per_point: 1.0 };
        let reset = DeviceReset::default();
        let made = || egui_wgpu::Renderer::new(&device, wgpu::TextureFormat::Rgba8Unorm, egui_wgpu::RendererOptions::default());
        let upload_with = |renderer: &mut egui_wgpu::Renderer, primitives: Vec<ClippedPrimitive>| {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            crate::painter::upload_buffers(renderer, &device, &queue, &mut encoder, &primitives, &screen, &reset).is_some()
        };
        let mut renderer = made();
        let mut upload = |primitives| upload_with(&mut renderer, primitives);
        assert!(upload(frame(4)), "a small frame uploads");
        let callback = egui_wgpu::Callback::new_paint_callback(Rect::EVERYTHING, Panics);
        assert!(!upload(vec![ClippedPrimitive { clip_rect: Rect::EVERYTHING, primitive: Primitive::Callback(callback) }]));
        assert!(!reset.unusable(), "another panic: no new device, and no repaint for one");
        assert!(upload(frame(4)), "as it is");
        // 300 rectangles: 24,000 bytes of vertices, for which 40,960 are asked.
        assert!(!upload(frame(300)), "the larger buffer is refused");
        assert!(reset.unusable(), "a repaint lets the app hear of it");
        assert!(reset.take_unusable(), "the app is told, so it asks for a new device");
        assert!(!upload(frame(4)), "the small frame fails from then on");
        assert!(reset.clone().take_unusable() && !reset.take_unusable(), "told again, and once each time");
        // The index buffer, with the same four corners throughout. 5,000 indices are 20,000 bytes, for
        // which the first 12,288 are doubled to 24,576; 6,300 are 25,200 bytes, for which 49,152 are
        // asked. A later frame that needs less than half of those fails as well.
        let mut renderer = made();
        let mut upload = |indices: usize| {
            let mesh = Mesh { indices: mesh.indices.iter().copied().cycle().take(indices).collect(), ..mesh.clone() };
            upload_with(&mut renderer, vec![ClippedPrimitive { clip_rect: Rect::EVERYTHING, primitive: Primitive::Mesh(mesh) }])
        };
        assert!(upload(5_000), "a buffer that can grow does");
        assert!(!reset.unusable(), "and nothing is reported");
        assert!(!upload(6_300), "the larger index buffer is refused");
        assert!(reset.take_unusable(), "the app is told");
        assert!(!upload(6_000), "a frame that would have fitted before fails from then on");
        assert!(reset.take_unusable(), "told again");
        assert!(!lost.load(Ordering::Acquire), "wgpu doesn't count it as lost");
        eprintln!("ran on {:?}", adapter.get_info().name);
    }

    /// #27752: the thread that releases a lost device polls it first. wgpu panics where that poll
    /// fails with the device lost (Vulkan on Mesa), which ended the thread before it released the
    /// rest, so no new device was made and the app closed. The panic is survived and the release
    /// goes on. A driver's loss can't be made in a test (`destroy` loses the device inside wgpu,
    /// whose poll then returns), so the poll panics as wgpu does.
    #[test]
    fn a_lost_device_whose_poll_panics_is_still_released() {
        use crate::painter::survive_lost_poll;
        assert!(survive_lost_poll(|| {}), "a poll that returns");
        let lost = || panic!("Error in Device::poll: Validation Error\n\nCaused by:\n  Parent device is lost\n");
        let survived = std::panic::catch_unwind(|| survive_lost_poll(lost));
        assert_eq!(survived.ok(), Some(false), "the panic stays in the poll and the release goes on");
    }

    /// #28986: the thread that releases a lost device drops its surfaces first. wgpu-hal's Vulkan
    /// swap chain panics in its destructor while a frame it handed out is still taken (Windows,
    /// NVIDIA, after a driver reset), which ended the thread as the poll's panic did. The panic is
    /// survived and the release goes on. A swap chain with a frame still taken can't be made
    /// without a window, so the drop panics as wgpu-hal does.
    #[test]
    fn lost_surfaces_whose_drop_panics_are_still_released() {
        use crate::painter::survive_lost_release;
        assert!(survive_lost_release(|| {}), "a release that returns");
        struct Taken;
        impl Drop for Taken {
            fn drop(&mut self) {
                panic!("Trying to destroy a SwapchainAcquireSemaphore that is still in use by a SurfaceTexture");
            }
        }
        let surfaces = vec![Taken];
        let survived = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| survive_lost_release(move || drop(surfaces))));
        assert_eq!(survived.ok(), Some(false), "the panic stays in the release and the rest goes on");
        // Each surface goes by itself: the ones after a panicking one are still released.
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        enum Surface {
            Taken(Taken),
            Free(Arc<AtomicUsize>),
        }
        impl Drop for Surface {
            fn drop(&mut self) {
                if let Surface::Free(released) = self {
                    released.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
        let released = Arc::new(AtomicUsize::new(0));
        let surfaces = vec![Surface::Free(released.clone()), Surface::Taken(Taken), Surface::Free(released.clone()), Surface::Free(released.clone())];
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::painter::release_lost_surfaces(surfaces)));
        assert_eq!(failed.ok(), Some(1), "one drop panicked, inside the release");
        assert_eq!(released.load(Ordering::SeqCst), 3, "the surfaces after it are released too");
    }

    /// #14544: a driver reset during a frame is met by a texture upload or the present, where
    /// wgpu-core unwraps the driver's `Lost` (`PendingWrites::activate`), which ended the app. The
    /// frame is skipped instead; any other panic still carries on. A driver reset can't be made in
    /// a test (`destroy` loses the device inside wgpu, which then refuses the write without the
    /// unwrap), so the frame panics as wgpu-core does.
    #[test]
    fn a_frame_that_meets_a_driver_reset_is_skipped_and_other_panics_carry_on() {
        use crate::painter::survive_device_loss;
        #[derive(Debug)]
        struct Lost;
        #[derive(Debug)]
        struct OutOfMemory;
        assert_eq!(survive_device_loss(|| 0.5), Some(0.5));
        let reset = || -> f32 { std::hint::black_box(Err::<f32, _>(Lost)).unwrap() };
        assert_eq!(survive_device_loss(reset), None, "the driver reset skips the frame");
        let other = || -> f32 { std::hint::black_box(Err::<f32, _>(OutOfMemory)).unwrap() };
        assert!(std::panic::catch_unwind(|| survive_device_loss(other)).is_err(), "another panic carries on");
        let bug = || -> f32 { panic!("a bug: Lost") };
        assert!(std::panic::catch_unwind(|| survive_device_loss(bug)).is_err(), "only wgpu's unwrap of Lost is the loss");
    }
}
