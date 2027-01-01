//! egui-wgpu 0.37's `winit::Painter`, drawn on its public API, with four targeted changes (the
//! crate docs say why): windows other than the main one present without waiting for vsync where
//! their surface can ([`crate::viewport_present_mode`]), a frame can be taken over by a
//! [`crate::FrameCompositor`] (the blur behind panels), the frame is acquired before paint
//! callbacks are prepared, and a window larger than the device's largest texture gets a clamped
//! surface ([`crate::clamp_surface_extent`]). Left out of the copy: `set_window_unsafe`, and the
//! macOS live-resize transaction presentation behind egui-wgpu's off-by-default
//! `macos-window-resize-jitter-fix` feature; and its `expect`s are warnings instead. A frame that
//! meets a driver reset is skipped instead of ending the app ([`survive_device_loss`], #14544), and
//! a device that refuses egui's renderer is an error instead of a crash ([`OpenError`], #26819).

use crate::recovery::DeviceReset;
use core::num::NonZeroU32;
use egui::epaint;
use egui::{Context, ViewportId, ViewportIdMap, ViewportIdSet};
use egui_wgpu::capture::CaptureState;
use egui_wgpu::{
    RenderState, RendererOptions, SurfaceConfig, SurfaceErrorAction, WgpuConfiguration, WgpuError, WgpuSetup, WgpuSetupCreateNew, WgpuSetupExisting,
};
use std::sync::Arc;

struct SurfaceState {
    surface: wgpu::Surface<'static>,
    alpha_mode: wgpu::CompositeAlphaMode,
    width: u32,
    height: u32,
    /// the window's size in pixels, which `width`/`height` may be clamped down from.
    requested: (u32, u32),
    /// `width / requested.0` (1 unless clamped); egui is drawn at this scale so the
    /// whole window still fits in the smaller surface.
    scale: f32,
    resizing: bool,
    /// The main window's surface (the others present without waiting where they can).
    main: bool,
    needs_reconfigure: bool,
    needs_recreate: bool,
    /// The last configure was refused (the window's swap chain still taken, an unsupported
    /// size): no frame is taken from it until a configure succeeds, since taking one from a
    /// surface never configured panics in wgpu.
    config_failed: bool,
}

/// A window that can't be painted.
#[derive(thiserror::Error, Debug)]
pub enum OpenError {
    #[error(transparent)]
    Wgpu(#[from] WgpuError),
    /// The device was made, but it refused a part of egui's renderer (#26819: a driver that gives
    /// a Direct3D 12 device and then refuses the interface's pipeline).
    #[error("the graphics device refused the interface's renderer: {0}")]
    Renderer(wgpu::Error),
}

/// [`RenderState::create`], with an error the device raises while egui's renderer is made on it
/// returned instead of raised.
///
/// egui-wgpu makes the device and the renderer in one call, so nothing can listen for the device's
/// errors in between, and wgpu's default handler panics. The device is therefore made here, from
/// the same request egui-wgpu makes, and handed to it.
pub(crate) async fn open_render_state(
    config: &WgpuConfiguration,
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'static>>,
    options: RendererOptions,
) -> Result<RenderState, OpenError> {
    let existing = match &config.wgpu_setup {
        WgpuSetup::CreateNew(setup) => request_device(setup, instance, surface).await?,
        WgpuSetup::Existing(existing) => existing.clone(),
    };
    let device = existing.device.clone();
    // Until the app installs its own: a GPU error is logged, not wgpu's default handler, which
    // panics.
    device.on_uncaptured_error(Arc::new(|e: wgpu::Error| log::error!("GPU: {e}")));
    let config = WgpuConfiguration { wgpu_setup: WgpuSetup::Existing(existing), ..config.clone() };
    let (made, refused) = catching(&device, RenderState::create(&config, instance, surface, options)).await;
    match refused {
        Some(error) => Err(OpenError::Renderer(error)),
        None => Ok(made?),
    }
}

/// The adapter and device egui-wgpu's [`RenderState::create`] would make from `setup`.
async fn request_device(
    setup: &WgpuSetupCreateNew,
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'static>>,
) -> Result<WgpuSetupExisting, WgpuError> {
    #[cfg(not(target_arch = "wasm32"))]
    let selected = match &setup.native_adapter_selector {
        Some(select) => {
            let adapters = instance.enumerate_adapters(setup.instance_descriptor.backends).await;
            Some(select(&adapters, surface).map_err(WgpuError::CustomNativeAdapterSelectionError)?)
        }
        None => None,
    };
    // A browser has no list of adapters to select from.
    #[cfg(target_arch = "wasm32")]
    let selected = None;
    let adapter = match selected {
        Some(adapter) => adapter,
        None => {
            let request = wgpu::RequestAdapterOptions {
                power_preference: setup.power_preference,
                compatible_surface: surface,
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            };
            instance.request_adapter(&request).await?
        }
    };
    let (device, queue) = adapter.request_device(&(*setup.device_descriptor)(&adapter)).await?;
    Ok(WgpuSetupExisting { instance: instance.clone(), adapter, device, queue })
}

/// What `work` gives, and the error `device` raised meanwhile, if any. Every kind is caught: which
/// one a driver's refusal becomes is up to wgpu's backend.
async fn catching<T>(device: &wgpu::Device, work: impl Future<Output = T>) -> (T, Option<wgpu::Error>) {
    let out_of_memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let made = work.await;
    // Popped last-pushed first, as wgpu requires. Running out of memory or a driver's own error
    // is the cause of any validation error beside it.
    let validation = validation.pop().await;
    let internal = internal.pop().await;
    let out_of_memory = out_of_memory.pop().await;
    (made, out_of_memory.or(internal).or(validation))
}

/// Everything you need to paint egui with [`wgpu`] on [`winit`].
///
/// Alternatively you can use [`egui_wgpu::Renderer`] directly.
///
/// NOTE: all egui viewports share the same painter.
pub struct Painter {
    context: Context,
    config: WgpuConfiguration,
    options: RendererOptions,
    support_transparent_backbuffer: bool,
    screen_capture_state: Option<CaptureState>,

    instance: wgpu::Instance,
    // Keep the normal configuration while an explicit software fallback is in use.
    normal_config: Option<WgpuConfiguration>,
    retry_hardware: bool,
    render_state: Option<RenderState>,
    /// egui's textures as the device has them, to give a new one after a loss
    /// ([`Self::reset_device`]).
    shadow: crate::recovery::TextureShadow,
    /// A new device starts without egui's textures: the next paint gives it the shadow's.
    restore_textures: bool,

    // Per viewport/window:
    depth_texture_view: ViewportIdMap<wgpu::TextureView>,
    msaa_texture_view: ViewportIdMap<wgpu::TextureView>,
    surfaces: ViewportIdMap<SurfaceState>,
    surface_host: Option<Arc<dyn crate::SurfaceHost>>,
    /// Whether the last [`Painter::paint_and_update_textures`] put its frame on the screen.
    presented: bool,
    /// Shared with the app, which asks for a new device through it.
    pub(crate) reset: DeviceReset,
}

impl Painter {
    /// Manages [`wgpu`] state, including surface state, required to render egui.
    ///
    /// Only the [`wgpu::Instance`] is initialized here. Device selection and the initialization
    /// of render + surface state is deferred until the painter is given its first window target
    /// via [`set_window()`](Self::set_window). (Ensuring that a device that's compatible with the
    /// native window is chosen)
    ///
    /// Before calling [`paint_and_update_textures()`](Self::paint_and_update_textures) a
    /// [`wgpu::Surface`] must be initialized (and corresponding render state) by calling
    /// [`set_window()`](Self::set_window) once you have
    /// a [`winit::window::Window`] with a valid `.raw_window_handle()`
    /// associated.
    pub async fn new(context: Context, config: WgpuConfiguration, support_transparent_backbuffer: bool, options: RendererOptions) -> Self {
        let instance = config.wgpu_setup.new_instance().await;

        Self {
            context,
            config,
            options,
            support_transparent_backbuffer,
            screen_capture_state: None,

            instance,
            normal_config: None,
            retry_hardware: false,
            render_state: None,
            shadow: Default::default(),
            restore_textures: false,

            depth_texture_view: Default::default(),
            surfaces: Default::default(),
            msaa_texture_view: Default::default(),
            surface_host: None,
            presented: false,
            reset: DeviceReset::default(),
        }
    }

    /// Attach a platform-provided [`crate::SurfaceHost`] for creating and sizing window surfaces.
    pub fn with_surface_host(mut self, host: Option<Arc<dyn crate::SurfaceHost>>) -> Self {
        self.surface_host = host;
        self
    }

    fn create_surface_with_host(
        &self,
        host: &dyn crate::SurfaceHost,
        viewport_id: ViewportId,
        window: &Arc<winit::window::Window>,
        backend: wgpu::Backend,
    ) -> Result<(wgpu::Surface<'static>, bool), wgpu::CreateSurfaceError> {
        if let Some(target) = host.create_target(viewport_id, window, backend) {
            match self.instance.create_surface(target) {
                Ok(surface) => return Ok((surface, false)),
                Err(error) => {
                    log::warn!("Hosted surface creation failed ({error}); falling back to window surface");
                    host.release(viewport_id);
                }
            }
        }
        let chrome_changed = host.on_direct_fallback(viewport_id, window, backend);
        Ok((self.instance.create_surface(Arc::clone(window))?, chrome_changed))
    }

    fn create_surface_for(
        &self,
        viewport_id: ViewportId,
        window: &Arc<winit::window::Window>,
        backend: Option<wgpu::Backend>,
    ) -> Result<wgpu::Surface<'static>, wgpu::CreateSurfaceError> {
        if let (Some(host), Some(backend)) = (&self.surface_host, backend) {
            let (surface, chrome_changed) = self.create_surface_with_host(host.as_ref(), viewport_id, window, backend)?;
            if chrome_changed {
                self.context.request_repaint_of(viewport_id);
            }
            return Ok(surface);
        }
        self.instance.create_surface(Arc::clone(window))
    }

    /// Get the [`RenderState`].
    ///
    /// Will return [`None`] if the render state has not been initialized yet.
    pub fn render_state(&self) -> Option<RenderState> {
        self.render_state.clone()
    }

    /// The surface configuration (present mode, frame latency) the surfaces are configured with.
    pub fn surface_config(&self) -> SurfaceConfig {
        self.config.surface
    }

    /// Change the surface configuration (present mode, frame latency) at runtime.
    ///
    /// All surfaces are reconfigured before the next paint.
    ///
    /// This is cheap to call every frame.
    pub fn set_surface_config(&mut self, surface_config: SurfaceConfig) {
        // A runtime choice applies after leaving the fallback too, even when it
        // happens to match the fallback's current surface settings.
        if let Some(normal) = &mut self.normal_config {
            normal.surface = surface_config;
        }
        if self.config.surface == surface_config {
            return;
        }

        self.config.surface = surface_config;

        for surface in self.surfaces.values_mut() {
            surface.needs_reconfigure = true;
        }
    }

    /// Configures the surface; `true` when a frame may be taken from it.
    fn configure_surface(surface_state: &mut SurfaceState, render_state: &RenderState, config: &SurfaceConfig) -> bool {
        let SurfaceConfig { present_mode, desired_maximum_frame_latency } = *config;

        let width = surface_state.width;
        let height = surface_state.height;

        let Some(default_config) = surface_state.surface.get_default_config(&render_state.adapter, width, height) else {
            log::warn!("The surface isn't supported by this adapter");
            return record_configure(&mut surface_state.config_failed, false);
        };
        let supported = surface_state.surface.get_capabilities(&render_state.adapter).present_modes;
        let present_mode = crate::viewport_present_mode(surface_state.main, present_mode, &supported);
        let mut surf_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: render_state.target_format,
            present_mode,
            alpha_mode: surface_state.alpha_mode,
            view_formats: vec![render_state.target_format],
            ..default_config
        };

        if let Some(desired_maximum_frame_latency) = desired_maximum_frame_latency {
            surf_config.desired_maximum_frame_latency = desired_maximum_frame_latency;
        }

        // A refused configure is caught here, not by the device's error handler.
        let scope = render_state.device.push_error_scope(wgpu::ErrorFilter::Validation);
        surface_state.surface.configure(&render_state.device, &surf_config);
        let mut popped = std::pin::pin!(scope.pop());
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        let refused = match std::future::Future::poll(popped.as_mut(), &mut cx) {
            std::task::Poll::Ready(error) => error,
            std::task::Poll::Pending => None,
        };
        record_configure(&mut surface_state.config_failed, surface_configuration_succeeded(refused))
    }

    /// The window of `viewport_id` has a surface whose last configure was not refused.
    pub fn surface_ready(&self, viewport_id: ViewportId) -> bool {
        self.surfaces.get(&viewport_id).is_some_and(|s| !s.config_failed)
    }

    /// The window of `viewport_id` has a surface whose last configure was refused: the next paint
    /// configures it again. A window with no surface is not meant, as a paint makes it none.
    pub fn surface_refused(&self, viewport_id: ViewportId) -> bool {
        self.surfaces.get(&viewport_id).is_some_and(|s| s.config_failed)
    }

    /// Drop the existing [`wgpu::Surface`] for `viewport_id` and create a fresh one for the
    /// given window via [`wgpu::Instance::create_surface`], then configure it.
    ///
    /// Used to recover from [`wgpu::CurrentSurfaceTexture::Lost`], where reconfiguring the
    /// existing surface object cannot recover.
    fn recreate_surface(&mut self, viewport_id: ViewportId, window: &Arc<winit::window::Window>) -> Result<(), egui_wgpu::WgpuError> {
        let Some(old_state) = self.surfaces.remove(&viewport_id) else {
            return Ok(());
        };
        let live = window.inner_size();
        let (requested_w, requested_h) = recreate_extent(old_state.requested, (live.width, live.height));
        let resizing = old_state.resizing;

        let surface = if let Some(host) = &self.surface_host
            && let Some(backend) = self.render_state.as_ref().map(|rs| rs.adapter.get_info().backend)
        {
            if host.has_targets() {
                drop(old_state);
            }
            let (surface, chrome_changed) = self.create_surface_with_host(host.as_ref(), viewport_id, window, backend)?;
            if chrome_changed {
                self.context.request_repaint_of(viewport_id);
            }
            surface
        } else {
            self.instance.create_surface(Arc::clone(window))?
        };
        self.install_surface(surface, viewport_id, requested_w, requested_h, resizing);
        Ok(())
    }

    /// Updates (or clears) the [`winit::window::Window`] associated with the [`Painter`]
    ///
    /// This creates a [`wgpu::Surface`] for the given Window (as well as initializing render
    /// state if needed) that is used for egui rendering.
    ///
    /// This must be called before trying to render via
    /// [`paint_and_update_textures`](Self::paint_and_update_textures)
    ///
    /// # Portability
    ///
    /// _In particular it's important to note that on Android a it's only possible to create
    /// a window surface between `Resumed` and `Paused` lifecycle events, and Winit will panic on
    /// attempts to query the raw window handle while paused._
    ///
    /// On Android [`set_window`](Self::set_window) should be called with `Some(window)` for each
    /// `Resumed` event and `None` for each `Paused` event. Currently, on all other platforms
    /// [`set_window`](Self::set_window) may be called with `Some(window)` as soon as you have a
    /// valid [`winit::window::Window`].
    ///
    /// # Errors
    /// If the provided wgpu configuration does not match an available device, or the device refuses
    /// egui's renderer.
    pub async fn set_window(&mut self, viewport_id: ViewportId, window: Option<Arc<winit::window::Window>>) -> Result<(), OpenError> {
        if let Some(window) = window {
            let size = window.inner_size();
            if !self.surfaces.contains_key(&viewport_id) {
                let backend = self.render_state.as_ref().map(|rs| rs.adapter.get_info().backend);
                let surface = self.create_surface_for(viewport_id, &window, backend).map_err(WgpuError::from)?;
                self.add_surface(surface, viewport_id, &window, size).await?;
            }
        } else {
            log::warn!("No window - clearing all surfaces");
            self.surfaces.clear();
            if let Some(host) = &self.surface_host {
                host.release_all(true);
            }
        }
        Ok(())
    }

    async fn add_surface(
        &mut self,
        mut surface: wgpu::Surface<'static>,
        viewport_id: ViewportId,
        window: &Arc<winit::window::Window>,
        size: winit::dpi::PhysicalSize<u32>,
    ) -> Result<(), OpenError> {
        if self.render_state.is_none() {
            let config = &self.config;
            let open = async |instance: wgpu::Instance, surface: wgpu::Surface<'static>| {
                let state = open_render_state(config, &instance, Some(&surface), self.options).await?;
                Ok::<_, OpenError>((instance, surface, state))
            };
            let first = open(self.instance.clone(), surface).await;
            let (instance, opened, render_state) =
                crate::recovery::prefer_hardware(self.retry_hardware, first, |(_, _, state)| state.adapter.get_info().device_type, async {
                    // A fresh instance needs a surface of its own: the first belongs to the old one.
                    let instance = config.wgpu_setup.new_instance().await;
                    let surface = instance.create_surface(Arc::clone(window)).map_err(WgpuError::from)?;
                    open(instance, surface).await
                })
                .await?;
            self.instance = instance;
            surface = opened;
            let backend = render_state.adapter.get_info().backend;
            self.render_state = Some(render_state);
            // Once the adapter's backend is known, let the platform surface host replace the
            // initial unconfigured surface with a hosted target (e.g. a borderless child HWND
            // for Windows OpenGL).
            if let Some(host) = &self.surface_host {
                if let Some(target) = host.create_target(viewport_id, window, backend) {
                    drop(surface);
                    match self.instance.create_surface(target) {
                        Ok(hosted) => surface = hosted,
                        Err(error) => {
                            log::warn!("Hosted surface creation failed ({error}); falling back to window surface");
                            host.release(viewport_id);
                            if host.on_direct_fallback(viewport_id, window, backend) {
                                self.context.request_repaint_of(viewport_id);
                            }
                            surface = self.instance.create_surface(Arc::clone(window)).map_err(WgpuError::from)?;
                        }
                    }
                } else if host.on_direct_fallback(viewport_id, window, backend) {
                    self.context.request_repaint_of(viewport_id);
                }
            }
        }
        self.install_surface(surface, viewport_id, size.width, size.height, false);
        Ok(())
    }

    /// Inserts a freshly created surface into [`Self::surfaces`] and configures it.
    ///
    /// Render state must already be initialised before calling this.
    // NOTE: The same assumption is already required by `resize_and_generate_depth_texture_view_and_msaa_view`.
    fn install_surface(&mut self, surface: wgpu::Surface<'static>, viewport_id: ViewportId, width: u32, height: u32, resizing: bool) {
        let Some(render_state) = self.render_state.as_ref() else {
            log::warn!("A surface was installed before the render state existed; ignored");
            return;
        };
        let alpha_mode = {
            if self.support_transparent_backbuffer {
                let supported_alpha_modes = surface.get_capabilities(&render_state.adapter).alpha_modes;
                // Prefer pre multiplied over post multiplied!
                if supported_alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
                    wgpu::CompositeAlphaMode::PreMultiplied
                } else if supported_alpha_modes.contains(&wgpu::CompositeAlphaMode::PostMultiplied) {
                    wgpu::CompositeAlphaMode::PostMultiplied
                } else {
                    log::warn!(
                        "Transparent window was requested, but the active wgpu surface does not support a `CompositeAlphaMode` with transparency."
                    );
                    wgpu::CompositeAlphaMode::Auto
                }
            } else {
                wgpu::CompositeAlphaMode::Auto
            }
        };
        self.surfaces.insert(
            viewport_id,
            SurfaceState {
                surface,
                width,
                height,
                requested: (width, height),
                scale: 1.0,
                alpha_mode,
                resizing,
                main: viewport_id == ViewportId::ROOT,
                needs_reconfigure: false,
                needs_recreate: false,
                config_failed: false,
            },
        );
        let Some(width) = NonZeroU32::new(width) else {
            log::debug!("The window width was zero; skipping generate textures");
            return;
        };
        let Some(height) = NonZeroU32::new(height) else {
            log::debug!("The window height was zero; skipping generate textures");
            return;
        };
        self.resize_and_generate_depth_texture_view_and_msaa_view(viewport_id, width, height);
    }

    /// Returns the maximum texture dimension supported if known
    ///
    /// This API will only return a known dimension after `set_window()` has been called
    /// at least once, since the underlying device and render state are initialized lazily
    /// once we have a window (that may determine the choice of adapter/device).
    pub fn max_texture_side(&self) -> Option<usize> {
        self.render_state.as_ref().map(|rs| rs.device.limits().max_texture_dimension_2d as usize)
    }

    fn resize_and_generate_depth_texture_view_and_msaa_view(
        &mut self,
        viewport_id: ViewportId,
        width_in_pixels: NonZeroU32,
        height_in_pixels: NonZeroU32,
    ) {
        // no unwraps, and a window larger than the device's largest texture (a
        // transient size while a window moves between monitors of different scale, or a window
        // spanning several monitors) gets a surface clamped to it instead of a validation panic.
        let (Some(render_state), Some(surface_state)) = (self.render_state.as_ref(), self.surfaces.get_mut(&viewport_id)) else {
            log::warn!("Resize before the surface and render state exist; ignored");
            return;
        };

        let max_side = render_state.device.limits().max_texture_dimension_2d;
        let requested = (width_in_pixels.get(), height_in_pixels.get());
        let (width, height, scale) = crate::clamp_surface_extent(requested.0, requested.1, max_side);
        if scale < 1.0 {
            log::warn!(
                "Window of {}x{} pixels is larger than the largest texture ({max_side}); drawing at {width}x{height}",
                requested.0,
                requested.1
            );
        }

        surface_state.width = width;
        surface_state.height = height;
        surface_state.requested = requested;
        surface_state.scale = scale;

        if let Some(host) = &self.surface_host {
            host.resize(viewport_id, requested.0, requested.1);
        }
        if Self::configure_surface(surface_state, render_state, &self.config.surface) {
            surface_state.needs_reconfigure = false;
        }

        if let Some(depth_format) = self.options.depth_stencil_format {
            self.depth_texture_view.insert(
                viewport_id,
                render_state
                    .device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("egui_depth_texture"),
                        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: self.options.msaa_samples.max(1),
                        dimension: wgpu::TextureDimension::D2,
                        format: depth_format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[depth_format],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default()),
            );
        }

        if let Some(render_state) = (self.options.msaa_samples > 1).then_some(self.render_state.as_ref()).flatten() {
            let texture_format = render_state.target_format;
            self.msaa_texture_view.insert(
                viewport_id,
                render_state
                    .device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("egui_msaa_texture"),
                        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: self.options.msaa_samples.max(1),
                        dimension: wgpu::TextureDimension::D2,
                        format: texture_format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                        view_formats: &[texture_format],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default()),
            );
        }
    }

    /// Handles changes of the resizing state.
    ///
    /// Should be called prior to the first [`Painter::on_window_resized`] call and after the last in
    /// the chain. Used to apply platform-specific logic, e.g. OSX Metal window resize jitter fix.
    pub fn on_window_resize_state_change(&mut self, viewport_id: ViewportId, resizing: bool) {
        let Some(state) = self.surfaces.get_mut(&viewport_id) else {
            return;
        };
        if state.resizing == resizing {
            if resizing {
                log::debug!("Painter::on_window_resize_state_change() redundant call while resizing");
            } else {
                log::debug!("Painter::on_window_resize_state_change() redundant call after resizing");
            }
            return;
        }

        state.resizing = resizing;
    }

    pub fn on_window_resized(&mut self, viewport_id: ViewportId, width_in_pixels: NonZeroU32, height_in_pixels: NonZeroU32) {
        if self.surfaces.contains_key(&viewport_id) {
            self.resize_and_generate_depth_texture_view_and_msaa_view(viewport_id, width_in_pixels, height_in_pixels);
        } else {
            log::warn!("Ignoring window resize notification with no surface created via Painter::set_window()");
        }
    }

    /// Returns two things:
    ///
    /// The approximate number of seconds spent on vsync-waiting (if any),
    /// and the captures captured screenshot if it was requested.
    ///
    /// If `capture_data` isn't empty, a screenshot will be captured.
    ///
    /// A driver reset that lands during the frame is met first by a texture upload or the present,
    /// where wgpu-core unwraps the driver's `Lost` instead of losing the device
    /// (`PendingWrites::activate`, #10240, #14544). That panic skips the frame
    /// ([`survive_device_loss`]) instead of ending the app, and a probe lets the device meet the
    /// loss, so its lost callback tells the app, which asks for a new device (`reset_device`).
    /// Any other panic carries on.
    pub fn paint_and_update_textures(
        &mut self,
        viewport_id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        clipped_primitives: &[epaint::ClippedPrimitive],
        textures_delta: &mut epaint::textures::TexturesDelta,
        capture_data: Vec<egui::ScreenshotCallback>,
        window: &Arc<winit::window::Window>,
    ) -> f32 {
        self.presented = false;
        let device = self.render_state.as_ref().map(|rs| (rs.device.clone(), rs.queue.clone()));
        let painted = survive_device_loss(|| {
            self.paint_frame(viewport_id, pixels_per_point, clear_color, clipped_primitives, textures_delta, capture_data, window)
        });
        if let Some(vsync_sec) = painted {
            return vsync_sec;
        }
        log::error!("graphics: the device was lost during a frame (a driver reset?); frame skipped");
        if let Some((device, queue)) = device {
            let _ = survive_device_loss(|| probe_lost(&device, &queue));
        }
        self.context.request_repaint_of(viewport_id);
        0.0
    }

    fn paint_frame(
        &mut self,
        viewport_id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        clipped_primitives: &[epaint::ClippedPrimitive],
        textures_delta: &mut epaint::textures::TexturesDelta,
        capture_data: Vec<egui::ScreenshotCallback>,
        window: &Arc<winit::window::Window>,
    ) -> f32 {
        /// Guard to ensure that commands are always submitted to the renderer queue
        /// so that calls to [`write_buffer()`](https://docs.rs/wgpu/latest/wgpu/struct.Queue.html#method.write_buffer)
        /// are completed even if we take a codepath which doesn't submit commands and avoids
        /// internal buffers growing indefinitely.
        ///
        /// This may happen, for example, if no output frame is resolved.
        /// See <https://github.com/emilk/egui/pull/7928> for full context.
        struct RendererQueueGuard<'q> {
            queue: &'q wgpu::Queue,
            commands_submitted: bool,
        }

        impl Drop for RendererQueueGuard<'_> {
            fn drop(&mut self) {
                // Only submit an empty command buffer array if no commands were
                // explicitly submitted.
                if !self.commands_submitted {
                    self.queue.submit([]);
                }
            }
        }

        let capture = !capture_data.is_empty();
        let mut vsync_sec = 0.0;
        let extent = window.inner_size();
        let can_present = window_can_present(extent.width, extent.height, window.is_minimized());

        let mut configured_this_frame = false;

        // If the previous frame produced `CurrentSurfaceTexture::Lost`, the action match
        // below set `needs_recreate`. Recreate the surface now, before re-borrowing
        // `self.render_state` / `self.surfaces` for the rest of the paint.
        if can_present && self.surfaces.get(&viewport_id).is_some_and(|s| s.needs_recreate) {
            if let Err(err) = self.recreate_surface(viewport_id, window) {
                log::error!("Failed to recreate surface for {viewport_id:?}: {err}");
                return vsync_sec;
            }
            configured_this_frame = true;
        }

        // Reconcile the swap chain with the window's live client size before acquiring a frame,
        // in case a resize event was missed, dropped during device recovery, or deferred while
        // minimized. Compare against `requested` (unclamped) so device-clamped windows do not
        // reconfigure on every frame.
        if let Some((width, height)) =
            self.surfaces.get(&viewport_id).and_then(|s| reconcile_extent(can_present, s.requested, (extent.width, extent.height)))
        {
            self.resize_and_generate_depth_texture_view_and_msaa_view(viewport_id, width, height);
            configured_this_frame = true;
        }

        let Some(render_state) = self.render_state.as_mut() else {
            return vsync_sec;
        };
        // Whatever composes whole frames put itself in the renderer's resources ([`crate::Compositor`]).
        let compositor = render_state.renderer.read().callback_resources.get::<crate::Compositor>().map(|c| Arc::clone(&c.0));
        if let Some(effect) = &compositor {
            effect.begin_viewport(viewport_id.0.value());
        }

        let mut render_queue_guard = RendererQueueGuard { queue: &render_state.queue, commands_submitted: false };
        // Upload shared egui textures (including font-atlas updates) before skipping a minimized
        // or zero-sized window, so visible viewports do not sample stale glyphs or textures.
        // A minimized or zero-sized native window may retain a non-zero surface, and on Windows
        // OpenGL (Intel Broadwell `ig8icd64.dll`), blitting to a minimized window's default
        // framebuffer faults inside the driver (#20556). Offscreen captures still run below.
        if sync_textures_and_skip_present(
            render_state,
            &mut self.shadow,
            &mut self.restore_textures,
            textures_delta,
            compositor.as_ref(),
            can_present,
            capture,
        ) {
            render_queue_guard.commands_submitted = true;
            return vsync_sec;
        }

        let Some(surface_state) = self.surfaces.get_mut(&viewport_id) else {
            return vsync_sec;
        };

        let output_frame = if can_present {
            if surface_state.needs_reconfigure || surface_state.config_failed {
                let frame_allowed = if configured_this_frame {
                    !surface_state.config_failed
                } else {
                    Self::configure_surface(surface_state, render_state, &self.config.surface)
                };
                surface_state.needs_reconfigure = false;
                if !frame_allowed {
                    return vsync_sec;
                }
            }

            let output_frame = {
                // This is what vsync-waiting happens on my Mac.
                let start = web_time::Instant::now();
                let output_frame = surface_state.surface.get_current_texture();
                vsync_sec += start.elapsed().as_secs_f32();
                output_frame
            };

            // `None` when there is no frame to present to. A capture is rendered to its own
            // texture and copied back to the cpu, so it is served even then — that is how a hidden
            // window, which the compositor gives no surface texture, is screenshotted at all.
            match output_frame {
                wgpu::CurrentSurfaceTexture::Success(frame) => Some(frame),
                wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                    surface_state.needs_reconfigure = true;
                    Some(frame)
                }
                other => {
                    match (*self.config.on_surface_status)(&other) {
                        SurfaceErrorAction::Reconfigure => {
                            Self::configure_surface(surface_state, render_state, &self.config.surface);
                            self.context.request_repaint_of(viewport_id);
                        }
                        SurfaceErrorAction::RecreateSurface => {
                            // Because of ownership, I could not find an easy way to do a full recovery here,
                            // as that would involve dropping the old surface and creating a new one.
                            // For now, we defer the recreation to the beginning of the next frame (which
                            // we ensure to arrive via `request_repaint_of`). A cleaner solution would be
                            // to untangle the ownership of `RenderState`.
                            surface_state.needs_recreate = true;
                            self.context.request_repaint_of(viewport_id);
                        }
                        SurfaceErrorAction::SkipFrame => {}
                    }
                    if !capture {
                        return vsync_sec;
                    }
                    None
                }
            }
        } else {
            None
        };
        // acquire the drawable before preparing callbacks. Preparation can
        // cache GPU resources whose initialization is recorded into `encoder` (such as
        // the viewport's tessellated vertices). If acquisition skips this frame, dropping
        // that encoder leaves the cached resources uninitialized on every later frame.
        let mut encoder = render_state.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("encoder") });

        // Upload all resources for the GPU.
        // a clamped surface draws the whole window at a smaller scale.
        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [surface_state.width, surface_state.height],
            pixels_per_point: pixels_per_point * surface_state.scale,
        };

        let user_cmd_bufs = {
            let mut renderer = render_state.renderer.write();
            // The compositor sees the frame's real size before callbacks are prepared.
            if let Some(effect) = &compositor {
                effect.screen(&screen_descriptor, &mut renderer.callback_resources);
            }

            upload_buffers(
                &mut renderer,
                &render_state.device,
                &render_state.queue,
                &mut encoder,
                clipped_primitives,
                &screen_descriptor,
                &self.reset,
            )
        };
        // The device is lost (#25217) or its buffers are of no use (#42766): nothing of this frame
        // can be drawn. The app is told by the device's own loss, or by `reset`, and asks for a new
        // one (`reset_device`); until then frames are skipped.
        let Some(user_cmd_bufs) = user_cmd_bufs else {
            free_textures(&mut render_state.renderer.write(), &mut self.shadow, textures_delta);
            // Only `reset` needs another pass for the app to hear of it. After any other panic (a
            // picture's `prepare`) one would draw an idle window again without end.
            if self.reset.unusable() {
                self.context.request_repaint_of(viewport_id);
            }
            return vsync_sec;
        };

        let mut capture_buffer = None;
        {
            let renderer = render_state.renderer.read();

            let target_texture = if capture {
                // The frame we would have presented decides the capture, when there is one.
                // Without it we have only the surface we configured, which is the same thing
                // as long as no resize is in flight.
                let (size, format) = match &output_frame {
                    Some(output_frame) => (output_frame.texture.size(), output_frame.texture.format()),
                    None => (
                        wgpu::Extent3d { width: surface_state.width, height: surface_state.height, depth_or_array_layers: 1 },
                        render_state.target_format,
                    ),
                };
                if size.width == 0 || size.height == 0 {
                    log::warn!("Cannot capture a screenshot of a zero-sized surface");
                    return vsync_sec;
                }

                let capture_state = self.screen_capture_state.get_or_insert_with(|| CaptureState::new(&render_state.device, size, format));
                capture_state.update(&render_state.device, size);

                &capture_state.texture
            } else if let Some(output_frame) = &output_frame {
                &output_frame.texture
            } else {
                // Unreachable: without a frame to present to, and with nothing to capture,
                // we returned above.
                return vsync_sec;
            };
            let target_view = target_texture.create_view(&wgpu::TextureViewDescriptor::default());

            let (view, resolve_target) = (self.options.msaa_samples > 1)
                .then_some(self.msaa_texture_view.get(&viewport_id))
                .flatten()
                .map_or((&target_view, None), |texture_view| (texture_view, Some(&target_view)));

            // the pass owner selects offscreen composition once, never in render's loop.
            let composed = self.options.msaa_samples == 1
                && self.options.depth_stencil_format.is_none()
                && compositor
                    .as_ref()
                    .is_some_and(|effect| effect.render(&renderer, &mut encoder, &target_view, clipped_primitives, &screen_descriptor, clear_color));
            if !composed {
                let render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui_render"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        resolve_target,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: clear_color[0] as f64,
                                g: clear_color[1] as f64,
                                b: clear_color[2] as f64,
                                a: clear_color[3] as f64,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: self.depth_texture_view.get(&viewport_id).map(|view| {
                        wgpu::RenderPassDepthStencilAttachment {
                            view,
                            depth_ops: self
                                .options
                                .depth_stencil_format
                                .is_some_and(|depth_stencil_format| depth_stencil_format.has_depth_aspect())
                                .then_some(wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(1.0),
                                    // It is very unlikely that the depth buffer is needed after egui finished rendering
                                    // so no need to store it. (this can improve performance on tiling GPUs like mobile chips or Apple Silicon)
                                    store: wgpu::StoreOp::Discard,
                                }),
                            stencil_ops: self
                                .options
                                .depth_stencil_format
                                .is_some_and(|depth_stencil_format| depth_stencil_format.has_stencil_aspect())
                                .then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Discard }),
                        }
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });

                // Forgetting the pass' lifetime means that we are no longer compile-time protected from
                // runtime errors caused by accessing the parent encoder before the render pass is dropped.
                // Since we don't pass it on to the renderer, we should be perfectly safe against this mistake here!
                renderer.render(&mut render_pass.forget_lifetime(), clipped_primitives, &screen_descriptor);
            }

            if capture && let Some(capture_state) = &mut self.screen_capture_state {
                capture_buffer = Some(capture_state.copy_textures(&render_state.device, output_frame.as_ref(), &mut encoder));
            }
        }

        let encoded = { encoder.finish() };

        // Submit the commands: both the main buffer and user-defined ones.
        {
            // wgpu doesn't document where vsync can happen. Maybe here?
            let start = web_time::Instant::now();
            render_state.queue.submit(core::iter::chain(user_cmd_bufs, [encoded]));
            vsync_sec += start.elapsed().as_secs_f32();
        };

        // Ensure that the queue guard does not do unnecessary work when dropped
        render_queue_guard.commands_submitted = true;
        // caches become valid only after the producer encoder was submitted.
        if let Some(effect) = &compositor {
            effect.submitted();
        }

        // Free textures marked for destruction **after** queue submit since they might still be used in the current frame.
        // Calling `wgpu::Texture::destroy` on a texture that is still in use would invalidate the command buffer(s) it is used in.
        // However, once we called `wgpu::Queue::submit`, it is up for wgpu to determine how long the underlying gpu resource has to live.
        free_textures(&mut render_state.renderer.write(), &mut self.shadow, textures_delta);

        if let Some(capture_buffer) = capture_buffer
            && let Some(screen_capture_state) = &mut self.screen_capture_state
        {
            screen_capture_state.read_screen_rgba(capture_buffer, capture_data);
        }

        if let Some(output_frame) = output_frame {
            window.pre_present_notify();

            // wgpu doesn't document where vsync can happen. Maybe here?
            let start = web_time::Instant::now();
            render_state.queue.present(output_frame);
            vsync_sec += start.elapsed().as_secs_f32();
            self.presented = true;
        }

        vsync_sec
    }

    /// Whether the last [`Painter::paint_and_update_textures`] put its frame on the screen: a
    /// surface to reconfigure or recreate, a skipped frame or a lost device leave the window on
    /// its previous picture (#34244 review).
    pub fn presented(&self) -> bool {
        self.presented
    }

    pub fn gc_viewports(&mut self, active_viewports: &ViewportIdSet) {
        let dropped: Vec<ViewportId> = self.surfaces.keys().copied().filter(|id| !active_viewports.contains(id)).collect();
        self.surfaces.retain(|id, _| active_viewports.contains(id));
        self.depth_texture_view.retain(|id, _| active_viewports.contains(id));
        self.msaa_texture_view.retain(|id, _| active_viewports.contains(id));
        if let Some(host) = &self.surface_host {
            for id in dropped {
                host.release(id);
            }
        }
    }

    /// The device was lost: forget it and every window's surface, so the next
    /// [`Self::set_window`] makes a new device (with `config` when given: the software
    /// renderer's), and the next paint gives it egui's textures again. The windows stay open.
    ///
    /// The old device and what was made on it are dropped on a thread of their own: on a lost
    /// NVIDIA device dropping a swap chain busy-waits in the driver and never returns (#9044).
    /// They are waited for [`crate::recovery::SURFACE_RELEASE`]; `false` when they were not
    /// released in that time, and no new surface can be made for those windows then.
    pub fn reset_device(&mut self, config: Option<WgpuConfiguration>) -> bool {
        // Said of the device that goes now.
        self.reset.take_unusable();
        // Everything made on the lost device goes, off this thread: the surfaces first (a window
        // takes one swap chain at a time, and a swap chain a leaked device still refers to keeps
        // the window from getting a new one on Direct3D 12), then what was drawn with and the
        // device itself. The app still holds clones of the old render state until it is handed
        // the new one; those are only references to the device.
        let surfaces = std::mem::take(&mut self.surfaces);
        let views = (std::mem::take(&mut self.depth_texture_view), std::mem::take(&mut self.msaa_texture_view));
        let capture = self.screen_capture_state.take();
        let render_state = self.render_state.take();
        // A reset can briefly leave only the software adapter visible (#32896). Retry only
        // when replacing hardware in the normal configuration, never a requested fallback.
        self.retry_hardware = config.is_none()
            && matches!(self.config.wgpu_setup, WgpuSetup::CreateNew(_))
            && render_state.as_ref().is_some_and(|rs| rs.adapter.get_info().device_type != wgpu::DeviceType::Cpu);
        let resources = render_state.as_ref().map(|rs| std::mem::take(&mut rs.renderer.write().callback_resources));
        let (done, finished) = std::sync::mpsc::channel();
        // The crash hook knows this thread by its name: a lost device's poll that panics on it is
        // survived (`poll_lost_device`), so it is no crash to report (`engine::crash`).
        let spawned = std::thread::Builder::new().name("lost device".into()).spawn(move || {
            release_lost_surfaces(surfaces);
            // The swap chains go only once the device lets go of the frames it last presented,
            // which it does when it is polled; nothing polls it any more but this. Until then
            // Direct3D 12 refuses the window a new swap chain ("Access is denied"). A device the
            // driver removed answers at once.
            if let Some(rs) = &render_state {
                poll_lost_device(&rs.device);
            }
            drop(views);
            drop(capture);
            drop(resources);
            drop(render_state);
            let _ = done.send(());
        });
        let released = spawned.is_ok() && finished.recv_timeout(crate::recovery::SURFACE_RELEASE).is_ok();
        if let Some(host) = &self.surface_host {
            host.release_all(released);
        }
        // A fallback may use different backends. Restore the launch setup on a normal request.
        if config.is_some() && self.normal_config.is_none() {
            self.normal_config = Some(self.config.clone());
        }
        if let Some(config) = config.or_else(|| self.normal_config.take()) {
            let instance = pollster::block_on(config.wgpu_setup.new_instance());
            std::mem::forget(std::mem::replace(&mut self.instance, instance));
            self.config = config;
        }
        self.restore_textures = true;
        released
    }

    pub fn destroy(&mut self) {
        if let Some(host) = &self.surface_host
            && host.has_targets()
        {
            self.surfaces.clear();
            host.release_all(true);
        }
    }
}

/// Polls a lost device until it lets go of what it last presented ([`Painter::reset_device`]),
/// and returns whatever the poll meets. wgpu panics where a lost device's poll fails with anything
/// but a timeout ("Error in Device::poll: … Parent device is lost", Vulkan on Mesa, #27752), and
/// that ended the thread before it released the rest and said so: no new device was made and the
/// app closed. The device is lost either way, so the panic is logged and the release goes on.
fn poll_lost_device(device: &wgpu::Device) {
    survive_lost_poll(|| {
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    });
}

/// Runs `poll`, a lost device's poll, and carries on whatever it meets ([`poll_lost_device`]):
/// `false` when it panicked.
pub(crate) fn survive_lost_poll(poll: impl FnOnce()) -> bool {
    let polled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(poll)).is_ok();
    if !polled {
        log::warn!("graphics: polling the lost device failed; releasing what was made on it anyway");
    }
    polled
}

/// Drops the lost device's surfaces ([`Painter::reset_device`]). wgpu-hal's Vulkan swap chain
/// panics in its destructor when a frame it handed out is still taken ("Trying to destroy a
/// SwapchainAcquireSemaphore that is still in use by a SurfaceTexture", Windows/NVIDIA after a
/// driver reset, #28986), and that ended the thread before it released the rest and said so: no
/// new device was made and the app closed. The device is lost either way, so the panic is logged
/// and the release goes on.
/// Each surface is dropped by itself: a map that panics while dropping one entry stops there and
/// leaks the rest, so one taken frame would keep the other windows' swap chains. Returns how many
/// drops panicked.
pub(crate) fn release_lost_surfaces<T: IntoIterator>(surfaces: T) -> usize {
    surfaces.into_iter().map(|surface| survive_lost_release(move || drop(surface))).filter(|released| !released).count()
}

/// Runs `release`, dropping what was made on a lost device, and carries on whatever it meets
/// ([`release_lost_surfaces`]): `false` when it panicked.
pub(crate) fn survive_lost_release(release: impl FnOnce()) -> bool {
    let released = std::panic::catch_unwind(std::panic::AssertUnwindSafe(release)).is_ok();
    if !released {
        log::warn!("graphics: releasing the lost device's surfaces failed; releasing the rest anyway");
    }
    released
}

/// Whether a window has a drawable client area to acquire a swapchain frame and present to.
/// A minimized or zero-sized window has no visible target on screen; presenting to it on Windows
/// OpenGL (Intel Broadwell `ig8icd64.dll`) calls `glBlitFramebuffer` onto a null default
/// framebuffer backing allocation and faults in the driver (#20556).
pub(crate) fn window_can_present(width: u32, height: u32, minimized: Option<bool>) -> bool {
    width > 0 && height > 0 && minimized != Some(true)
}

/// The live client size to reconcile `SurfaceState` to before presenting, or `None` when the
/// window cannot present or its surface already matches `live`.
///
/// Compares against `requested` (the unclamped size), not the device-clamped `width`/`height`,
/// so a window larger than `max_texture_dimension_2d` does not reconfigure on every frame.
pub(crate) fn reconcile_extent(can_present: bool, requested: (u32, u32), live: (u32, u32)) -> Option<(NonZeroU32, NonZeroU32)> {
    if !can_present || requested == live {
        return None;
    }
    Some((NonZeroU32::new(live.0)?, NonZeroU32::new(live.1)?))
}

/// The client size to configure a recreated surface with: live `window.inner_size()` when
/// non-zero, falling back to `old_requested` only when the live extent is zero.
pub(crate) fn recreate_extent(old_requested: (u32, u32), live: (u32, u32)) -> (u32, u32) {
    if live.0 > 0 && live.1 > 0 { live } else { old_requested }
}

/// Releases textures marked for destruction from `renderer` and `shadow`.
pub(crate) fn free_textures(
    renderer: &mut egui_wgpu::Renderer,
    shadow: &mut crate::recovery::TextureShadow,
    textures_delta: &mut epaint::textures::TexturesDelta,
) {
    free_textures_with(shadow, textures_delta, |id| renderer.free_texture(id));
}

fn upload_textures_with(
    shadow: &mut crate::recovery::TextureShadow,
    restore_textures: &mut bool,
    textures_delta: &mut epaint::textures::TexturesDelta,
    mut update_texture: impl FnMut(epaint::TextureId, &epaint::ImageDelta),
) {
    // A new device first gets every texture the lost one had (`reset_device`).
    if std::mem::take(restore_textures) {
        for (id, image_delta) in shadow.full() {
            update_texture(id, &image_delta);
        }
    }
    // The copy is kept first: a device lost during the uploads (#14544) leaves the new
    // device the frame's textures all the same.
    let set: Vec<_> = textures_delta.set.drain().collect();
    for (id, image_deltas) in &set {
        for image_delta in image_deltas {
            shadow.set(*id, image_delta);
        }
    }
    for (id, image_deltas) in set {
        for image_delta in image_deltas {
            update_texture(id, &image_delta);
        }
    }
}

fn free_textures_with(
    shadow: &mut crate::recovery::TextureShadow,
    textures_delta: &mut epaint::textures::TexturesDelta,
    mut free_texture: impl FnMut(&epaint::TextureId),
) {
    for id in textures_delta.free.drain() {
        free_texture(&id);
        shadow.free(&id);
    }
}

/// Syncs shared egui textures and decides whether this frame must skip surface acquisition,
/// rendering, and presentation (a minimized or zero-sized window with no screenshot capture).
///
/// When returning `true`, staged texture writes have already been submitted to `queue` and
/// textures marked for destruction have been freed.
pub(crate) fn sync_textures_and_skip_present(
    render_state: &RenderState,
    shadow: &mut crate::recovery::TextureShadow,
    restore_textures: &mut bool,
    textures_delta: &mut epaint::textures::TexturesDelta,
    compositor: Option<&Arc<dyn crate::FrameCompositor>>,
    can_present: bool,
    capture: bool,
) -> bool {
    sync_textures_and_skip_present_with(
        shadow,
        restore_textures,
        textures_delta,
        compositor,
        can_present,
        capture,
        |id, delta| render_state.renderer.write().update_texture(&render_state.device, &render_state.queue, id, delta),
        || {
            render_state.queue.submit([]);
        },
        |id| render_state.renderer.write().free_texture(id),
    )
}

#[expect(clippy::too_many_arguments)]
pub(crate) fn sync_textures_and_skip_present_with(
    shadow: &mut crate::recovery::TextureShadow,
    restore_textures: &mut bool,
    textures_delta: &mut epaint::textures::TexturesDelta,
    compositor: Option<&Arc<dyn crate::FrameCompositor>>,
    can_present: bool,
    capture: bool,
    update_texture: impl FnMut(epaint::TextureId, &epaint::ImageDelta),
    submit_queue: impl FnOnce(),
    free_texture: impl FnMut(&epaint::TextureId),
) -> bool {
    upload_textures_with(shadow, restore_textures, textures_delta, update_texture);
    if !can_present {
        if let Some(effect) = compositor {
            effect.suspend();
        }
        if !capture {
            // Submit staged texture writes before destroying any freed texture.
            submit_queue();
            free_textures_with(shadow, textures_delta, free_texture);
            return true;
        }
    }
    false
}

/// Records the outcome of a configure in the surface's `config_failed` flag: a refused one
/// keeps frames from being taken until a later configure succeeds. Returns whether a frame may
/// be taken now.
pub(crate) fn record_configure(config_failed: &mut bool, succeeded: bool) -> bool {
    *config_failed = !succeeded;
    succeeded
}

/// A refused configure must prevent acquisition from an unconfigured surface. Kept separate
/// so the validation error from #25281 can be covered without a window or graphics adapter.
pub(crate) fn surface_configuration_succeeded(error: Option<wgpu::Error>) -> bool {
    if let Some(error) = error {
        log::error!("graphics: the window's surface could not be configured: {error}");
        false
    } else {
        true
    }
}

/// Uploads a frame's vertices and indices; `None` when that fails. On a lost device (#25217)
/// egui-wgpu gets no staging buffer and panics ("Failed to create staging buffer for index
/// data"), which ended the app although the device is replaced right after. That panic is caught
/// here and the frame is skipped instead; the renderer fills its buffers again on the next frame.
/// When the renderer couldn't fill its buffers, `reset` is told ([`DeviceReset::mark_unusable`]):
/// graphics memory ran out as one had to grow, wgpu keeps the device then, but egui-wgpu takes the
/// buffer for made and would fail on it in every frame to come, with the window black or standing
/// still (#42766). On a lost device that changes nothing: its own loss was told before.
pub(crate) fn upload_buffers(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    clipped_primitives: &[epaint::ClippedPrimitive],
    screen_descriptor: &egui_wgpu::ScreenDescriptor,
    reset: &DeviceReset,
) -> Option<Vec<wgpu::CommandBuffer>> {
    let uploaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        renderer.update_buffers(device, queue, encoder, clipped_primitives, screen_descriptor)
    }));
    match uploaded {
        Ok(commands) => Some(commands),
        Err(panic) => {
            log::error!("graphics: the UI's buffers could not be uploaded; frame skipped");
            if panic_message(panic.as_ref()).is_some_and(|m| m.starts_with("Failed to create staging buffer for ")) {
                reset.mark_unusable();
            }
            None
        }
    }
}

/// Run `frame`, GPU work on the window's device, and survive the panic it meets when the driver
/// resets the device during it: `None` then. wgpu-core unwraps the driver's `Lost` where a queue
/// write or the present first meets the reset (`PendingWrites::activate`, #10240, #14544); that is
/// the device loss, not a bug. Any other panic carries on unwinding.
pub(crate) fn survive_device_loss<R>(frame: impl FnOnce() -> R) -> Option<R> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(frame)) {
        Ok(done) => Some(done),
        Err(panic) if unwrapped_lost(panic.as_ref()) => None,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// The panic is an `unwrap` of the driver's `Lost` (what wgpu-core does on a reset device).
fn unwrapped_lost(panic: &(dyn std::any::Any + Send)) -> bool {
    panic_message(panic).is_some_and(|m| m.ends_with("`Err` value: Lost"))
}

/// What a caught panic said.
fn panic_message(panic: &(dyn std::any::Any + Send)) -> Option<&str> {
    panic.downcast_ref::<String>().map(String::as_str).or_else(|| panic.downcast_ref::<&str>().copied())
}

/// A submission that opens a command list, so the device meets a loss the driver reports and its
/// lost callback runs (as `solidcraft_viewport_gpu`'s picture probe does): the unwrap that panicked
/// didn't lose the device in wgpu.
fn probe_lost(device: &wgpu::Device, queue: &wgpu::Queue) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("device lost probe") });
    encoder.insert_debug_marker("device lost probe");
    queue.submit([encoder.finish()]);
}
