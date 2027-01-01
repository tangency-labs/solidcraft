//! Pictures of a [`Scene`] drawn offscreen with the viewport's pipelines ([`crate::view`]): the
//! same shading, edges, silhouettes, section cap and surface analysis the viewport shows, read
//! back as RGBA. A host's command-line snapshots, screenshots and thumbnails draw through it, on
//! the application's device ([`Capturer::new`]) or on a headless one
//! ([`Capturer::headless`], [`shared`]). Without a qualifying adapter, the `auto` policy falls
//! to the last tier, the CPU rasterizer ([`headless_rgba`]), and says so: every picture names the
//! renderer that drew it (`gpu`, `gpu-software` or `cpu`); `hardware` and `software` fail with an
//! error that names the policy.

use solidcraft_viewport::vec::Vec3Ops;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cad_values::Vec3;
use solidcraft_viewport::hatch::Hatch;
use solidcraft_viewport::surface::{OpaqueSurface, is_brushed};
use solidcraft_viewport::{AnalysisMode, Camera, Cone, Rgb, SECTION_CAP, Scene, SceneMesh, Turn, UpAxis};

use crate::view::{
    AccessMap, DrawStats, Frame, GpuScene, GpuTarget, Material, Palette, PaletteIndex, Renderer, analysis_colors, analysis_uniform_at, at_origin,
    clip_planes_at, shift_motion_rows,
};
use crate::{GpuError, Result, caught, error_scopes};

/// A finish's key: the parameters a palette entry's finish is matched by, so the same finish
/// takes the same entry and another one takes an entry of its own.
type FinishKey = (Option<[u64; 3]>, Option<([u64; 6], bool)>, Option<[u64; 4]>);

/// What a palette entry carries besides its colour: a face's finish, where it is brushed the axis
/// it is turned about, and the cone it lies on.
type Finish<'a> = (Option<&'a OpaqueSurface>, Option<Turn>, Option<Cone>);

/// The key a finish is matched by.
fn finish_key((surface, turn, cone): Finish) -> FinishKey {
    let turn = turn.map(|t| ([t.at.x, t.at.y, t.at.z, t.along.x, t.along.y, t.along.z].map(f64::to_bits), t.sphere));
    let surface = surface.map(|s| [s.metallic(), s.roughness(), s.dielectric_ior()].map(f64::to_bits));
    (surface, turn, cone.map(|c| [c.along.x, c.along.y, c.along.z, c.half_angle].map(f64::to_bits)))
}

/// The finish as a palette entry carries it.
fn material((surface, turn, cone): Finish, origin: Vec3) -> Material {
    Material {
        turn: turn.map(|t| [at_origin(origin, t.at), t.along.to_f32()]),
        sphere: turn.is_some_and(|t| t.sphere),
        cone: cone.map(|c| (c.along.to_f32(), c.half_angle as f32)),
        ..surface.map(Material::of).unwrap_or_default()
    }
}

/// What the entry of a mesh's face `face` with finish `surface` carries: `None` for nothing.
fn finish_of<'a>(
    turns: &HashMap<u32, Turn>,
    cones: &HashMap<u32, Cone>,
    face: Option<u32>,
    surface: Option<&'a OpaqueSurface>,
) -> Option<Finish<'a>> {
    let cone = face.and_then(|f| cones.get(&f).copied());
    (surface.is_some() || cone.is_some()).then(|| (surface, surface.and_then(|s| turn_of(turns, face, s)), cone))
}

/// The axis `m`'s face `face` is turned about, when its finish `surface` is a brushed one.
fn turn_of(turns: &HashMap<u32, Turn>, face: Option<u32>, surface: &OpaqueSurface) -> Option<Turn> {
    is_brushed(surface.metallic(), surface.roughness()).then(|| turns.get(&face?).copied()).flatten()
}

/// The colour format pictures are drawn in: sRGB bytes as they are, like the viewport's usual
/// (non-sRGB) target.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Samples per pixel (MSAA) on a software adapter, as the desktop viewport's default; 1 where
/// the device has no 4×.
pub const SAMPLES: u32 = 4;
/// Samples per pixel (MSAA) a hardware adapter draws pictures with: the most of these it has.
/// Pictures are drawn once, not every frame, so they take the best anti-aliasing the device
/// offers, whatever the viewport's own Anti-aliasing setting (posts and docs use them).
pub const BEST_SAMPLES: [u32; 3] = [8, 4, 2];
/// How many times the picture's pixels each way a hardware adapter draws it before filtering it
/// down (the viewport's Supersampling, [`Frame::ssaa`]); 1 on a software adapter, where it would
/// make every agent screenshot about four times slower. A scene's own
/// [`Scene::supersample`] overrides it.
pub const SUPERSAMPLE: u32 = 2;
/// The largest supersampling factor a picture takes ([`Scene::supersample`]).
pub const MAX_SUPERSAMPLE: u32 = 2;
/// The largest picture side (pixels); the device's texture limit may lower it.
pub const MAX_SIDE: u32 = 8192;
/// The background of a scene without one of its own: the light theme's viewport gradient.
const BACKGROUND: (Rgb, Rgb) = (Rgb(236, 240, 245), Rgb(205, 212, 222));
/// How long a picture may take on the GPU before it is given up.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// The viewport's pipelines on one device, drawing pictures offscreen. Pictures are drawn one at
/// a time (callers on several threads take turns).
pub struct Capturer {
    adapter: String,
    /// The adapter is a GPU driver running on the CPU (llvmpipe, lavapipe, WARP).
    software: bool,
    samples: u32,
    /// Supersampling factor of single pictures whose scene doesn't say ([`SUPERSAMPLE`]).
    supersample: u32,
    /// The depth format: 32-bit float (reversed depth) where the device has it ([`crate::depth_format`]).
    depth: wgpu::TextureFormat,
    max_side: u32,
    state: Mutex<State>,
    /// The device was lost (#4172): set by the device's lost callback, which whoever made the
    /// device registered ([`Capturer::watching`]).
    lost: Arc<AtomicBool>,
}

struct State {
    /// The device and what draws on it; `None` once closed ([`Capturer::close`]).
    gpu: Option<Gpu>,
    /// The last picture's scene key and accessibility map version (each picture uploads anew).
    key: u64,
    access_version: u64,
    /// Keys of live [`CaptureSequence`] instances whose uploaded scene buffers must be retained.
    active_sequences: Vec<u64>,
    /// The resolve textures cleared before their first resolve (tests count them).
    #[cfg(test)]
    resolve_clears: u32,
}

/// A capturer's device, with its queue and the pipelines built on it.
struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    background: wgpu::RenderPipeline,
}

impl Capturer {
    /// The pipelines on an existing device (the application's).
    pub fn new(adapter: &wgpu::Adapter, device: wgpu::Device, queue: wgpu::Queue) -> Result<Self> {
        let depth = crate::depth_format(&device, true);
        Self::with_depth(adapter, device, queue, depth)
    }

    /// As [`Capturer::new`], drawing with the depth format `depth` (with a stencil): the fallback
    /// `Depth24PlusStencil8` on a device that has a float one too, to compare the two.
    pub fn with_depth(adapter: &wgpu::Adapter, device: wgpu::Device, queue: wgpu::Queue, depth: wgpu::TextureFormat) -> Result<Self> {
        let flags = |f: wgpu::TextureFormat| adapter.get_texture_format_features(f).flags;
        let supported = |n: u32| flags(FORMAT).sample_count_supported(n) && flags(depth).sample_count_supported(n);
        let samples = best_samples(adapter.get_info().device_type == wgpu::DeviceType::Cpu, supported);
        // A device can list a count for the picture's formats and still refuse a pipeline at it
        // (an AMD Radeon iGPU on Vulkan refuses 8x): then the next count down, as the viewport
        // falls back, down to 4x and then none.
        let mut tried = samples;
        let mut result = Self::with_samples(adapter, device.clone(), queue.clone(), depth, samples);
        for fallback in [SAMPLES, 1].into_iter().filter(|&n| n < samples) {
            let Err(GpuError::Pipeline(e)) = &result else { break };
            log::info!("pictures are drawn at {fallback}x: the device refused {tried}x ({e})");
            tried = fallback;
            result = Self::with_samples(adapter, device.clone(), queue.clone(), depth, fallback);
        }
        result
    }

    /// As [`Capturer::with_depth`], with `samples` per pixel (1: no multisampling, as a device or
    /// browser without 4× draws); 1 where the device lacks that many.
    fn with_samples(adapter: &wgpu::Adapter, device: wgpu::Device, queue: wgpu::Queue, depth: wgpu::TextureFormat, samples: u32) -> Result<Self> {
        let flags = |f: wgpu::TextureFormat| adapter.get_texture_format_features(f).flags;
        let samples =
            if samples > 1 && flags(FORMAT).sample_count_supported(samples) && flags(depth).sample_count_supported(samples) { samples } else { 1 };
        let scopes = error_scopes(&device);
        let renderer = Renderer::new(&device, GpuTarget { format: FORMAT, depth: Some(depth), samples, tess: false, oit: false, edges: false }, None);
        let background = background_pipeline(&device, samples, depth);
        caught(scopes).map_or(Ok(()), |e| Err(GpuError::Pipeline(e)))?;
        let max_side = device.limits().max_texture_dimension_2d.min(MAX_SIDE);
        Ok(Capturer {
            adapter: adapter.get_info().name,
            software: adapter.get_info().device_type == wgpu::DeviceType::Cpu,
            samples,
            supersample: if adapter.get_info().device_type == wgpu::DeviceType::Cpu { 1 } else { SUPERSAMPLE },
            depth,
            max_side,
            state: Mutex::new(State {
                gpu: Some(Gpu { device, queue, renderer, background }),
                key: 0,
                access_version: 0,
                active_sequences: Vec::new(),
                #[cfg(test)]
                resolve_clears: 0,
            }),
            lost: Arc::default(),
        })
    }

    /// Stop drawing once `lost` is set: the flag the device's lost callback sets (the app's
    /// window device has one, [`crate::DeviceLost`]). A lost device can't draw again; its
    /// pictures fail with [`GpuError::DeviceLost`] without touching it (#4172).
    pub fn watching(mut self, lost: Arc<AtomicBool>) -> Self {
        self.lost = lost;
        self
    }

    /// The device was lost: pictures fail with [`GpuError::DeviceLost`].
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// [`Capturer::is_lost`], asking the driver first: a submission that opens a command list
    /// meets a loss the driver reports and marks it, where the picture's first upload would
    /// panic inside wgpu. An empty submission only signals a
    /// fence, which a reset D3D12 device let through (#6528).
    fn probe_lost(&self, gpu: &Gpu) -> bool {
        if self.is_lost() {
            return true;
        }
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("device lost probe") });
        encoder.insert_debug_marker("device lost probe");
        gpu.queue.submit([encoder.finish()]);
        self.is_lost()
    }

    /// Close the device: it, its queue and its pipelines are dropped, once a picture being drawn
    /// has ended. Pictures asked for afterwards fail and say so.
    pub fn close(&self) {
        // Also after a picture panicked: the device closes whatever that picture left.
        let gpu = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).gpu.take();
        drop(gpu);
    }

    /// A device of its own, without a window (native only): the adapter `policy` picks
    /// ([`crate::select`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn headless(policy: crate::select::Policy) -> Result<Self> {
        let (adapter, device, queue) = open_headless(policy)?;
        // Errors are caught per picture (error scopes); anything else is logged, never a panic.
        device.on_uncaptured_error(Arc::new(|e: wgpu::Error| log::error!("GPU: {e}")));
        let lost = watch_lost(&device);
        Ok(Self::new(&adapter, device, queue)?.watching(lost))
    }

    /// As [`Capturer::headless`], drawing with the depth format `depth` ([`Capturer::with_depth`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn headless_with_depth(policy: crate::select::Policy, depth: wgpu::TextureFormat) -> Result<Self> {
        let (adapter, device, queue) = open_headless(policy)?;
        device.on_uncaptured_error(Arc::new(|e: wgpu::Error| log::error!("GPU: {e}")));
        let lost = watch_lost(&device);
        Ok(Self::with_depth(&adapter, device, queue, depth)?.watching(lost))
    }

    /// As [`Capturer::headless`], without multisampling: one sample per pixel, as the viewport
    /// draws where 4× isn't available (some browsers and devices, or MSAA turned off).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn headless_single_sample(policy: crate::select::Policy) -> Result<Self> {
        let (adapter, device, queue) = open_headless(policy)?;
        device.on_uncaptured_error(Arc::new(|e: wgpu::Error| log::error!("GPU: {e}")));
        let depth = crate::depth_format(&device, true);
        let lost = watch_lost(&device);
        Ok(Self::with_samples(&adapter, device, queue, depth, 1)?.watching(lost))
    }

    /// The depth format pictures are drawn with; float formats are drawn with reversed depth.
    pub fn depth_format(&self) -> wgpu::TextureFormat {
        self.depth
    }

    /// The adapter's name.
    pub fn adapter_name(&self) -> &str {
        &self.adapter
    }

    /// What a picture's reply names as its renderer: `gpu`, or `gpu-software` on a software
    /// adapter.
    pub fn renderer(&self) -> &'static str {
        if self.software { "gpu-software" } else { "gpu" }
    }

    /// Samples per pixel the pictures are drawn with.
    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// How many times its pixels each way a single picture whose scene doesn't say
    /// ([`Scene::supersample`]) is drawn before it is filtered down (1: not supersampled).
    /// Within the device's texture limit and memory budget, as the viewport's Supersampling: a
    /// picture too large for it is drawn at its own size. Capture sequences (videos) are not
    /// supersampled.
    pub fn supersample(&self) -> u32 {
        self.supersample
    }

    /// The supersampling factor `scene` is drawn with: its own, within 1 to [`MAX_SUPERSAMPLE`],
    /// else [`Capturer::supersample`].
    pub fn supersample_of(&self, scene: &Scene) -> u32 {
        scene.supersample.map_or(self.supersample, |f| f.clamp(1, MAX_SUPERSAMPLE))
    }

    /// `scene` seen by `cam`, `width` × `height` pixels: straight RGBA, rows top to bottom.
    pub fn rgba(&self, scene: &Scene, cam: &Camera, width: u32, height: u32) -> Result<Vec<u8>> {
        self.rgba_highlighted(scene, None, cam, width, height)
    }

    /// [`Capturer::rgba`] with `highlight` drawn as the viewport draws its highlight scene
    /// (selection and hover feedback), over the model scene.
    pub fn rgba_highlighted(&self, scene: &Scene, highlight: Option<GpuScene>, cam: &Camera, width: u32, height: u32) -> Result<Vec<u8>> {
        self.draw(scene, highlight, cam, [width, height], 0.0).map(|(rgba, _)| rgba)
    }

    /// [`Capturer::rgba`] with ambient occlusion of `radius` (world units), as the viewport
    /// shades with it on.
    pub fn rgba_occluded(&self, scene: &Scene, cam: &Camera, width: u32, height: u32, radius: f32) -> Result<Vec<u8>> {
        self.draw(scene, None, cam, [width, height], radius).map(|(rgba, _)| rgba)
    }

    /// [`Capturer::rgba`] and what the picture drew ([`DrawStats`]). Both come from the same
    /// turn on the device, so another thread's picture can't put its counts in their place.
    pub fn rgba_with_stats(&self, scene: &Scene, cam: &Camera, width: u32, height: u32) -> Result<(Vec<u8>, DrawStats)> {
        self.draw(scene, None, cam, [width, height], 0.0)
    }

    /// The picture and what it drew, both read while this call has the device to itself.
    fn draw(
        &self,
        scene: &Scene,
        highlight: Option<GpuScene>,
        cam: &Camera,
        [width, height]: [u32; 2],
        ao_radius: f32,
    ) -> Result<(Vec<u8>, DrawStats)> {
        if !(1..=self.max_side).contains(&width) || !(1..=self.max_side).contains(&height) {
            return Err(GpuError::Render(format!("a picture is 1 to {} pixels a side, not {width} × {height}", self.max_side)));
        }
        let mut state = self.state.lock().map_err(|_| GpuError::Render("an earlier picture failed on this device".into()))?;
        let state = &mut *state;
        if self.probe_lost(state.gpu.as_ref().ok_or_else(closed)?) {
            return Err(GpuError::DeviceLost);
        }
        state.key = state.key.wrapping_add(1);
        let origin = highlight.as_ref().map_or_else(|| solidcraft_viewport::render_origin(Vec3::ZERO, cam), |h| h.origin);
        let mode = scene.analysis.map(|a| a.mode);
        let access = match mode {
            Some(AnalysisMode::Access { dir }) => {
                state.access_version = state.access_version.wrapping_add(1);
                AccessMap::build(&scene.meshes.iter().map(|m| m.mesh.as_ref()).collect::<Vec<_>>(), dir, state.access_version, origin)
            }
            _ => None,
        };
        let mut frame = frame_at(scene, cam, [width, height], state.key, access, origin);
        frame.ao_radius = ao_radius;
        // Drawn larger and filtered down, as the viewport's Supersampling draws its frame.
        frame.ssaa = self.supersample_of(scene) as f32;
        // Always a highlight scene of the picture's own, empty without one: the renderer keeps
        // its last highlight scene while the slot is empty (as the viewport does until the next
        // is built), so the previous picture's highlight would show in this one.
        frame.hl_key = state.key;
        frame.hl_slot = Arc::new(Mutex::new(Some(highlight.unwrap_or_default())));
        let result = self.picture(state, &frame, scene.background.unwrap_or(BACKGROUND), scene.background_middle, scene.transparent, [width, height]);
        // Each capture uploads its own scene. Release the picture's buffers after readback or
        // error so a long-lived capturer keeps its pipelines without holding the last mesh,
        // while keeping any active capture sequence's scene alive.
        if let Some(gpu) = &mut state.gpu {
            gpu.renderer.retain_views(&state.active_sequences);
        }
        result
    }

    /// Begin a multi-frame capture sequence on an `Arc<Capturer>`: builds and retains the GPU
    /// scene, offscreen targets, and readback buffer once so each [`CaptureSequence::render`]
    /// call only updates the camera and rigid motion slots.
    pub fn begin_sequence(self: &Arc<Self>, scene: &Scene, width: u32, height: u32) -> Result<CaptureSequence> {
        self.begin_sequence_with(CapturerRef::Shared(Arc::clone(self)), scene, width, height)
    }

    /// [`Capturer::begin_sequence`] for a `'static` shared capturer.
    pub fn begin_sequence_static(&'static self, scene: &Scene, width: u32, height: u32) -> Result<CaptureSequence> {
        self.begin_sequence_with(CapturerRef::Static(self), scene, width, height)
    }

    fn begin_sequence_with(&self, capturer: CapturerRef, scene: &Scene, width: u32, height: u32) -> Result<CaptureSequence> {
        if !(1..=self.max_side).contains(&width) || !(1..=self.max_side).contains(&height) {
            return Err(GpuError::Render(format!("a picture is 1 to {} pixels a side, not {width} × {height}", self.max_side)));
        }
        let origin = scene_origin_for_bounds(scene);
        let slot = Arc::new(Mutex::new(Some(scene_geometry(scene, origin))));
        let mut state = self.state.lock().map_err(|_| GpuError::Render("an earlier picture failed on this device".into()))?;
        let state = &mut *state;
        let gpu = state.gpu.as_ref().ok_or_else(closed)?;
        if self.probe_lost(gpu) {
            return Err(GpuError::DeviceLost);
        }
        state.key = state.key.wrapping_add(1).max(1);
        let seq_key = state.key;
        let targets = {
            let scopes = error_scopes(&gpu.device);
            let res = self.create_targets(gpu, scene.background.unwrap_or(BACKGROUND), scene.background_middle, [width, height]);
            if let Some(e) = caught(scopes) {
                return Err(GpuError::Render(e));
            }
            res?
        };
        state.active_sequences.push(seq_key);
        let template = frame_with_slot(scene, &Camera::default(), [width, height], seq_key, slot, None, origin);
        Ok(CaptureSequence { capturer, seq_key, origin, radius: scene.radius, transparent: scene.transparent, width, height, template, targets })
    }

    fn create_targets(&self, gpu: &Gpu, (top, bottom): (Rgb, Rgb), middle: Option<Rgb>, [width, height]: [u32; 2]) -> Result<SequenceTargets> {
        let device = &gpu.device;
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let texture = |label: &str, format: wgpu::TextureFormat, samples: u32, usage: wgpu::TextureUsages| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let resolved = texture("sc_capture", FORMAT, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let multisampled = (self.samples > 1).then(|| texture("sc_capture_ms", FORMAT, self.samples, wgpu::TextureUsages::RENDER_ATTACHMENT));
        let depth = texture("sc_capture_depth", self.depth, self.samples, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let (resolved_view, depth_view) = (resolved.create_view(&Default::default()), depth.create_view(&Default::default()));
        let multisampled_view = multisampled.as_ref().map(|t| t.create_view(&Default::default()));
        let (background, background_count) = background_vertices(device, top, middle, bottom)?;
        let row = width * 4;
        let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sc_capture_read"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(SequenceTargets {
            resolved,
            resolved_view,
            multisampled,
            multisampled_view,
            depth,
            depth_view,
            background,
            background_count,
            read,
            row,
            padded,
            size,
        })
    }

    /// `frame` drawn over the `background` gradient (through `middle` halfway when given, #9230;
    /// none when `transparent`: the parts library's cards), read back as straight RGBA, and what
    /// it drew (read while the caller holds `state`).
    fn picture(
        &self,
        state: &mut State,
        frame: &Frame,
        bg: (Rgb, Rgb),
        middle: Option<Rgb>,
        transparent: bool,
        [width, height]: [u32; 2],
    ) -> Result<(Vec<u8>, DrawStats)> {
        let targets = {
            let gpu = state.gpu.as_ref().ok_or_else(closed)?;
            let scopes = error_scopes(&gpu.device);
            let res = self.create_targets(gpu, bg, middle, [width, height]);
            if let Some(e) = caught(scopes) {
                return Err(GpuError::Render(e));
            }
            res?
        };
        self.draw_into_targets(state, &targets, frame, transparent, [width, height], 0)
    }

    fn draw_into_targets(
        &self,
        state: &mut State,
        targets: &SequenceTargets,
        frame: &Frame,
        transparent: bool,
        [width, height]: [u32; 2],
        slot: u64,
    ) -> Result<(Vec<u8>, DrawStats)> {
        let Gpu { device, queue, renderer, background: background_pipeline } = state.gpu.as_mut().ok_or_else(closed)?;
        let (device, queue) = (&*device, &*queue);
        let scopes = error_scopes(device);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("sc_capture") });
        // Multisampled, the picture's texture is written only by the resolve: cleared first, or
        // some AMD Radeon Direct3D 12 drivers read it back black or as garbage (#10140), as the
        // viewport's resolve targets showed nothing until they were cleared (#6828).
        let _cleared = crate::view::clear_resolve_targets(&mut encoder, targets.multisampled_view.is_some().then_some(&targets.resolved_view));
        #[cfg(test)]
        {
            state.resolve_clears += _cleared;
        }
        renderer.prepare_slot(slot, device, queue, &mut encoder, frame);
        if let Some(reason) = renderer.take_refused_upload() {
            let _ = caught(scopes);
            return Err(GpuError::Render(reason));
        }
        {
            let (view, resolve_target, store) = match &targets.multisampled_view {
                Some(ms) => (ms, Some(&targets.resolved_view), wgpu::StoreOp::Discard),
                None => (&targets.resolved_view, None, wgpu::StoreOp::Store),
            };
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("sc_capture"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &targets.depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(crate::view::far_depth(crate::view::reversed_depth(Some(self.depth)))),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Discard }),
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            // The background first, as the viewport paints it before the model (none for a
            // transparent picture: the pass cleared to transparent black).
            if !transparent {
                pass.set_pipeline(background_pipeline);
                pass.set_vertex_buffer(0, targets.background.slice(..));
                pass.draw(0..targets.background_count, 0..1);
            }
            renderer.paint_view(slot, frame, &mut pass, [0.0, 0.0, width as f32, height as f32]);
        }
        encoder.copy_texture_to_buffer(
            targets.resolved.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &targets.read,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(targets.padded), rows_per_image: Some(height) },
            },
            targets.size,
        );
        let submission = queue.submit([encoder.finish()]);
        // Waiting on a device the submission found lost would panic inside wgpu.
        if self.is_lost() {
            let _ = caught(scopes);
            return Err(GpuError::DeviceLost);
        }
        if let Some(e) = caught(scopes) {
            return Err(GpuError::Render(e));
        }
        struct UnmapGuard<'a>(&'a wgpu::Buffer);
        impl Drop for UnmapGuard<'_> {
            fn drop(&mut self) {
                self.0.unmap();
            }
        }
        let slice = targets.read.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let unmap_guard = UnmapGuard(&targets.read);
        device
            .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(TIMEOUT) })
            .map_err(|e| GpuError::Render(format!("waiting for the picture: {e}")))?;
        read_back(&rx)?;
        let data = slice.get_mapped_range().map_err(|e| GpuError::Render(format!("reading the picture back: {e}")))?;
        let mut rgba = Vec::with_capacity((targets.row as usize) * (height as usize));
        for r in data.chunks(targets.padded as usize).take(height as usize) {
            rgba.extend_from_slice(r.get(..targets.row as usize).unwrap_or_default());
        }
        drop(data);
        drop(unmap_guard);
        if rgba.len() != (targets.row as usize) * (height as usize) {
            return Err(GpuError::Render("the picture read back short".into()));
        }
        let stats = renderer.stats().lock().map(|s| *s).unwrap_or_default();
        Ok((rgba, stats))
    }

    /// [`Capturer::rgba`] as PNG bytes.
    pub fn png(&self, scene: &Scene, cam: &Camera, width: u32, height: u32) -> Result<Vec<u8>> {
        let rgba = self.rgba(scene, cam, width, height)?;
        solidcraft_viewport::png(width as usize, height as usize, rgba).ok_or_else(|| GpuError::Render("PNG encoding failed".into()))
    }
}

enum CapturerRef {
    Shared(Arc<Capturer>),
    Static(&'static Capturer),
}

impl std::ops::Deref for CapturerRef {
    type Target = Capturer;
    fn deref(&self) -> &Capturer {
        match self {
            CapturerRef::Shared(c) => c,
            CapturerRef::Static(c) => c,
        }
    }
}

struct SequenceTargets {
    resolved: wgpu::Texture,
    resolved_view: wgpu::TextureView,
    multisampled: Option<wgpu::Texture>,
    multisampled_view: Option<wgpu::TextureView>,
    depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
    background: wgpu::Buffer,
    background_count: u32,
    read: wgpu::Buffer,
    row: u32,
    padded: u32,
    size: wgpu::Extent3d,
}

/// An active multi-frame GPU capture sequence sharing uploaded geometry, offscreen targets, and
/// staging readback buffers across frames.
pub struct CaptureSequence {
    capturer: CapturerRef,
    seq_key: u64,
    origin: Vec3,
    radius: f64,
    transparent: bool,
    width: u32,
    height: u32,
    template: Frame,
    targets: SequenceTargets,
}

impl CaptureSequence {
    /// What a picture's reply names as its renderer (`gpu` or `gpu-software`).
    pub fn renderer(&self) -> &'static str {
        self.capturer.renderer()
    }

    /// Whether the sequence renders against a transparent background rather than an opaque backdrop.
    pub fn is_transparent(&self) -> bool {
        self.transparent
    }

    /// Render one frame of the sequence at camera `cam` with the given rigid motion slots.
    pub fn render(&mut self, cam: &Camera, motions: &[(u32, crate::view::MotionRows)]) -> Result<Vec<u8>> {
        let mut state = self.capturer.state.lock().map_err(|_| GpuError::Render("an earlier picture failed on this device".into()))?;
        if self.capturer.probe_lost(state.gpu.as_ref().ok_or_else(closed)?) {
            return Err(GpuError::DeviceLost);
        }
        let shifted_cam = cam.shifted(self.origin);
        let vp = shifted_cam.view_proj(f64::from(self.width) / f64::from(self.height.max(1)), self.radius.max(1.0));
        let eye = shifted_cam.eye().to_f32();
        self.template.view_proj = vp.to_f32();
        self.template.turned_depth = Some(vp.turned_depth_f32());
        self.template.back = shifted_cam.back().to_f32();
        self.template.eye = [eye[0], eye[1], eye[2], if shifted_cam.fov > 0.0 { 1.0 } else { 0.0 }];
        self.template.sky = sky_uniform(shifted_cam.up);
        self.template.motions = crate::view::Motions::new(motions.iter().map(|&(slot, rows)| (slot, shift_motion_rows(rows, self.origin))));
        let _keep_alive = (&self.targets.resolved, &self.targets.multisampled, &self.targets.depth);
        self.capturer
            .draw_into_targets(&mut state, &self.targets, &self.template, self.transparent, [self.width, self.height], self.seq_key)
            .map(|(rgba, _)| rgba)
    }
}

impl Drop for CaptureSequence {
    fn drop(&mut self) {
        if let Ok(mut state) = self.capturer.state.lock() {
            state.active_sequences.retain(|&k| k != self.seq_key);
            let active = state.active_sequences.clone();
            if let Some(gpu) = &mut state.gpu {
                gpu.renderer.retain_views(&active);
            }
        }
    }
}

/// The samples per pixel pictures are drawn with: [`SAMPLES`] on a software adapter (as the
/// viewport's default), else the most of [`BEST_SAMPLES`] the device draws (`supported`); 1 when
/// it draws none of them.
fn best_samples(software: bool, supported: impl Fn(u32) -> bool) -> u32 {
    if software {
        return if supported(SAMPLES) { SAMPLES } else { 1 };
    }
    BEST_SAMPLES.into_iter().find(|&n| supported(n)).unwrap_or(1)
}

/// What a picture asked of a closed capturer fails with ([`Capturer::close`]).
fn closed() -> GpuError {
    GpuError::Render("the GPU device for pictures is closed".into())
}

#[cfg(not(target_arch = "wasm32"))]
static SHARED: std::sync::OnceLock<Result<Capturer>> = std::sync::OnceLock::new();

/// The process's headless capturer (native only), opened on first use on the adapter `policy`
/// picks and kept, whatever later calls pass; the error when no adapter qualifies or the device
/// fails (not retried). A host passes the same policy every time.
#[cfg(not(target_arch = "wasm32"))]
pub fn shared(policy: crate::select::Policy) -> std::result::Result<&'static Capturer, &'static GpuError> {
    SHARED.get_or_init(|| Capturer::headless(policy)).as_ref()
}

/// For a process about to exit: close the device of [`shared`], if one was opened
/// ([`Capturer::close`]), so no driver's exit handler runs while the device's threads still do.
/// One such handler ended a process with a segmentation fault after its work was done (#19431).
#[cfg(not(target_arch = "wasm32"))]
pub fn close_shared_before_exit() {
    if let Some(Ok(capturer)) = SHARED.get() {
        capturer.close();
    }
}

/// What draws this process's headless pictures (native only): the shared headless device, or the
/// CPU rasterizer where the policy lands there (`cpu`, or `auto` with no qualifying adapter).
#[cfg(not(target_arch = "wasm32"))]
pub enum Headless {
    Gpu(&'static Capturer),
    Cpu,
}

/// [`Headless`] under `policy`; the error when the policy is `hardware` or `software` and no
/// adapter of that tier opens.
#[cfg(not(target_arch = "wasm32"))]
pub fn headless(policy: crate::select::Policy) -> std::result::Result<Headless, &'static GpuError> {
    use crate::select::Policy;
    if policy == Policy::Cpu {
        return Ok(Headless::Cpu);
    }
    match shared(policy) {
        Ok(c) => Ok(Headless::Gpu(c)),
        Err(e) if policy == Policy::Auto => {
            log::warn!("pictures are drawn by the CPU rasterizer: {e}");
            Ok(Headless::Cpu)
        }
        Err(e) => Err(e),
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Headless {
    /// `scene` drawn: straight RGBA and the renderer that drew it (`gpu`, `gpu-software` or
    /// `cpu`). The CPU rasterizer draws no surface analysis, highlights or legends.
    pub fn rgba(&self, scene: &Scene, cam: &Camera, width: u32, height: u32) -> std::result::Result<(Vec<u8>, &'static str), String> {
        match self {
            Headless::Gpu(c) => c.rgba(scene, cam, width, height).map(|rgba| (rgba, c.renderer())).map_err(|e| e.to_string()),
            Headless::Cpu => {
                if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
                    return Err(format!("a picture is 1 to {MAX_SIDE} pixels a side, not {width} × {height}"));
                }
                let canvas = solidcraft_viewport::render(scene, cam, width as usize, height as usize);
                Ok((canvas.rgba, "cpu"))
            }
        }
    }

    /// Start a multi-frame GPU capture sequence, or `None` when using the CPU rasterizer.
    pub fn begin_sequence(&self, scene: &Scene, width: u32, height: u32) -> std::result::Result<Option<CaptureSequence>, String> {
        match self {
            Headless::Gpu(c) => c.begin_sequence_static(scene, width, height).map(Some).map_err(|e| e.to_string()),
            Headless::Cpu => Ok(None),
        }
    }
}

/// `scene` drawn by [`headless`] under `policy` ([`Headless::rgba`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn headless_rgba(
    policy: crate::select::Policy,
    scene: &Scene,
    cam: &Camera,
    width: u32,
    height: u32,
) -> std::result::Result<(Vec<u8>, &'static str), String> {
    headless(policy).map_err(|e| e.to_string())?.rgba(scene, cam, width, height)
}

/// The shader's sky for a headless picture: the world's up direction and the switches that
/// finish the faces whose appearance has a finish (bit 1) and only those (bit 2), so a design
/// without a finish is drawn as it always was.
fn sky_uniform(up: UpAxis) -> [f32; 4] {
    let dir = up.dir();
    [dir.x as f32, dir.y as f32, dir.z as f32, 6.0]
}

/// A mesh's colour in the palette's bytes: the colour with the body's alpha.
fn palette_colour(m: &SceneMesh, c: Rgb) -> [u8; 4] {
    [c.0, c.1, c.2, (m.alpha() * 255.0).round().clamp(0.0, 255.0) as u8]
}

/// The slots a body is drawn in: its own colour and finish, each of its faces' own, and each
/// turned or conical face's with its axis.
fn slots<'a>(m: &'a SceneMesh) -> Vec<([u8; 4], Option<Finish<'a>>)> {
    let turns: HashMap<u32, Turn> = m.turns.iter().copied().collect();
    let own: HashMap<u32, (Rgb, Option<&OpaqueSurface>)> = m.face_colors.iter().map(|(f, c, s)| (*f, (*c, s.as_ref()))).collect();
    let cones: HashMap<u32, Cone> = m.cones.iter().copied().collect();
    let slot = |face: Option<u32>, c: Rgb, s: Option<&'a OpaqueSurface>| (palette_colour(m, c), finish_of(&turns, &cones, face, s));
    std::iter::once(slot(None, m.color, m.finish.as_ref()))
        .chain(m.face_colors.iter().map(|(f, c, s)| slot(Some(*f), *c, s.as_ref())))
        .chain(m.turns.iter().filter(|(f, _)| !own.contains_key(f)).map(|(f, _)| slot(Some(*f), m.color, m.finish.as_ref())))
        .chain(
            m.cones.iter().filter(|(f, _)| !own.contains_key(f) && !turns.contains_key(f)).map(|(f, _)| slot(Some(*f), m.color, m.finish.as_ref())),
        )
        .collect()
}

/// Pick a nearby origin for a retained sequence scene when its finite bounds sit far from zero.
pub fn scene_origin_for_bounds(scene: &Scene) -> Vec3 {
    let mut bounds = solidcraft_viewport::vec::Bounds::EMPTY;
    for m in &scene.meshes {
        for p in &m.mesh.positions {
            bounds.add(*p);
        }
    }
    for l in scene.grid.iter().chain(&scene.lines) {
        for p in &l.points {
            bounds.add(*p);
        }
    }
    if bounds.is_empty() {
        return Vec3::ZERO;
    }
    let center = bounds.center();
    let span = scene.radius.max(bounds.diagonal() * 0.5).max(1.0);
    if solidcraft_viewport::max_abs(center) <= 64.0 * span { Vec3::ZERO } else { center }
}

/// The frame parameters of a picture: the scene's own geometry as the model scene (key `key`),
/// the camera, the section, the analysis, and the silhouette outlines of the default visual style.
#[cfg(test)]
fn frame(scene: &Scene, cam: &Camera, size: [u32; 2], key: u64, access: Option<AccessMap>) -> Frame {
    frame_at(scene, cam, size, key, access, Vec3::ZERO)
}

fn frame_at(scene: &Scene, cam: &Camera, [width, height]: [u32; 2], key: u64, access: Option<AccessMap>, origin: Vec3) -> Frame {
    frame_with_slot(scene, cam, [width, height], key, Arc::new(Mutex::new(Some(scene_geometry(scene, origin)))), access, origin)
}

/// Build a camera frame using the caller's upload slot so a model view can navigate
/// a captured scene without rebuilding its geometry each time.
pub fn frame_with_slot(
    scene: &Scene,
    cam: &Camera,
    [width, height]: [u32; 2],
    key: u64,
    slot: crate::view::SceneSlot,
    access: Option<AccessMap>,
    origin: Vec3,
) -> Frame {
    let empty = || Arc::new(Mutex::new(None));
    let shifted_cam = cam.shifted(origin);
    let vp = shifted_cam.view_proj(f64::from(width) / f64::from(height.max(1)), scene.radius.max(1.0));
    let eye = shifted_cam.eye().to_f32();
    let cap = scene.cap.unwrap_or(SECTION_CAP);
    let mode = scene.analysis.map(|a| a.mode);
    Frame {
        product_lights: None,
        product: false,
        upload_error: None,
        key,
        slot,
        sketch_key: 0,
        sketch_slot: empty(),
        grid_key: 0,
        grid_slot: Default::default(),
        hl_key: key,
        hl_slot: Arc::new(Mutex::new(Some(Default::default()))),
        pv_key: 0,
        pv_slot: empty(),
        pv_hide: false,
        pv_offset: [0.0; 3],
        preview_bounds: None,
        view_proj: vp.to_f32(),
        turned_depth: Some(vp.turned_depth_f32()),
        back: shifted_cam.back().to_f32(),
        size_px: [width as f32, height as f32],
        clip: clip_planes_at(&scene.clip, origin),
        clip_hatch: crate::view::clip_hatches(&(0..scene.clip.len()).map(|k| scene.clip_hatch.get(k).copied().unwrap_or(k)).collect::<Vec<_>>()),
        cap: [f32::from(cap.0) / 255.0, f32::from(cap.1) / 255.0, f32::from(cap.2) / 255.0, if scene.plain_cap { 0.0 } else { 1.0 }],
        images: Vec::new(),
        clouds: Vec::new(),
        analysis: analysis_uniform_at(mode, access.as_ref(), origin),
        analysis_colors: scene.analysis.map_or([0.0; 44], |a| analysis_colors(&a.colors)),
        access,
        outline: true,
        eye: [eye[0], eye[1], eye[2], if shifted_cam.fov > 0.0 { 1.0 } else { 0.0 }],
        ao_radius: 0.0,
        ao_samples: crate::view::AO_SAMPLES,
        occlusion: false,
        coarse_lod_px: None,
        edge_px: crate::view::EDGE_PX,
        sky: sky_uniform(shifted_cam.up),
        ssaa: 1.0,
        hover_tint: [0.0; 3],
        selection_all: false,
        hover_body: None,
        selection_tint: [0.0; 3],
        hatch: scene.part_hatch.map_or_else(Default::default, |c| c.map(|Rgb(r, g, b)| [r, g, b].map(|x| f32::from(x) / 255.0))),
        moving: None,
        motions: Default::default(),
        ground: None,
    }
}

/// A scene's meshes and lines as the viewport's model scene: faces in their colours (smooth
/// normals; a face normal where a vertex has none), lines as wide lines (over everything when
/// `on_top`), the grid under everything. A body whose appearance is see-through
/// ([`solidcraft_viewport::SceneMesh::glass`]) goes into the scene's glass, drawn as the viewport
/// draws glass: far sides first, then near sides, so what lies inside it shows through. When the
/// scene hatches its cut by part ([`Scene::part_hatch`]), each body's colours are palette entries
/// of its own, carrying its hatch.
///
/// A body or face with a finish (an appearance's PBR response) is drawn with it: its palette
/// entry carries the finish, and the shader shades that entry's faces with the studio, as the
/// modelling viewport does. The entry a colour and a finish make is the entry they are drawn in:
/// the same colour with another finish gets an entry of its own, so two bodies of the same
/// colour with different finishes do not share one. At the palette's cap no entry of its own is
/// made: the face is drawn with the entry its colour already has, and no entry's finish is
/// written.
/// All positions are shifted by `-origin` in `f64` before narrowing to `f32`.
pub fn scene_geometry(scene: &Scene, origin: Vec3) -> GpuScene {
    let by_part = scene.part_hatch.is_some() && !scene.clip.is_empty();
    let slot_of = |slot: u32| if slot < crate::view::MAX_MOTIONS { slot } else { crate::view::UNMOVED_SLOT };
    // Per body, its colours' stable entries (by part), and the stable palette they make.
    let mut own: Vec<HashMap<([u8; 4], Option<FinishKey>, u32), PaletteIndex>> = Vec::new();
    let mut stable: Vec<[u8; 4]> = Vec::new();
    let mut hatches: Vec<(PaletteIndex, Hatch, u32)> = Vec::new();
    // The finishes the stable entries carry.
    let mut finishes: Vec<(PaletteIndex, Finish)> = Vec::new();
    if by_part {
        for m in &scene.meshes {
            let slot = slot_of(m.motion_slot);
            let mut map = HashMap::new();
            for (rgba, finish) in slots(m) {
                let key = (rgba, finish.map(finish_key), slot);
                if map.contains_key(&key) {
                    continue;
                }
                let i = PaletteIndex(u32::try_from(stable.len()).unwrap_or(0));
                stable.push(rgba);
                hatches.push((i, m.hatch, slot));
                if let Some(surface) = finish {
                    finishes.push((i, surface));
                }
                map.insert(key, i);
            }
            own.push(map);
        }
    }
    let mut palette = Palette::with_stable(stable);
    for (i, h, slot) in hatches {
        palette.set_hatch(i, h);
        if slot != crate::view::UNMOVED_SLOT {
            palette.set_motion(i, slot);
        }
    }
    for (i, surface) in finishes {
        palette.set_material(i, material(surface, origin));
    }
    let mut sc = GpuScene::with_palette(palette);
    sc.origin = origin;
    // The entries the colours with a finish take: the same colour and finish share one.
    let mut finished: HashMap<([u8; 4], Option<FinishKey>, u32), PaletteIndex> = HashMap::new();
    for (mi, m) in scene.meshes.iter().enumerate() {
        let slot = slot_of(m.motion_slot);
        // Each face with a look of its own: its colour and its finish (a face without one takes
        // the body's).
        let faces: HashMap<u32, (Rgb, Option<&OpaqueSurface>)> = m.face_colors.iter().map(|(f, c, s)| (*f, (*c, s.as_ref()))).collect();
        let turns: HashMap<u32, Turn> = m.turns.iter().copied().collect();
        let cones: HashMap<u32, Cone> = m.cones.iter().copied().collect();
        let mesh = &m.mesh;
        for (ti, t) in mesh.triangles.iter().enumerate() {
            let face = mesh.tri_face.get(ti).copied();
            let (colour, finish) = face.and_then(|f| faces.get(&f).copied()).unwrap_or((m.color, m.finish.as_ref()));
            let finish = finish_of(&turns, &cones, face, finish);
            let rgba = palette_colour(m, colour);
            let key = (rgba, finish.map(finish_key), slot);
            let col = match own.get(mi).and_then(|o| o.get(&key)) {
                Some(i) => *i,
                None => match finish {
                    None if slot != crate::view::UNMOVED_SLOT => Arc::make_mut(&mut sc.palette).intern_moved(rgba, slot),
                    None => sc.color(rgba),
                    Some(surface) => match finished.get(&key) {
                        Some(i) => *i,
                        None => {
                            let palette = Arc::make_mut(&mut sc.palette);
                            let i = palette.own_entry(rgba);
                            match i {
                                Some(i) => {
                                    palette.set_material(i, material(surface, origin));
                                    if slot != crate::view::UNMOVED_SLOT {
                                        palette.set_motion(i, slot);
                                    }
                                    finished.insert(key, i);
                                    i
                                }
                                // The palette is full: the face is drawn with the entry its
                                // colour already has, as `intern` does, and no other entry's
                                // finish is written.
                                None if slot != crate::view::UNMOVED_SLOT => palette.intern_moved(rgba, slot),
                                None => sc.color(rgba),
                            }
                        }
                    },
                },
            };
            let [Some(a), Some(b), Some(c)] = t.map(|k| mesh.positions.get(k as usize).copied()) else { continue };
            let flat = (b - a).cross(c - a).normalized().unwrap_or(Vec3::Z);
            // A mesh with values gives each vertex its own ([`SceneMesh::values`]), a triangle
            // only when all three corners have a finite one: a corner without (a point not
            // measured) would spread into the others'.
            let values = m.values.as_ref().and_then(|v| match t.map(|k| v.get(k as usize).copied().filter(|x| x.is_finite())) {
                [Some(x), Some(y), Some(z)] => Some([x, y, z]),
                _ => None,
            });
            for ((k, p), value) in t.iter().zip([a, b, c]).zip(values.map_or([None; 3], |v| v.map(Some))) {
                let n = mesh.normals.get(*k as usize).copied().filter(|n| n.is_finite() && n.len() > 0.5).unwrap_or(flat);
                let q = at_origin(origin, p);
                // A closed see-through body's cut is capped as a solid one's (#20870).
                match value {
                    _ if m.glass() && m.closed && !scene.clip.is_empty() => sc.closed_glass_tri(q, n.to_f32(), col, value),
                    Some(value) if m.glass() => sc.glass_tri_value(q, n.to_f32(), col, value),
                    Some(value) if m.closed => sc.tri_value(q, n.to_f32(), col, value),
                    Some(value) => sc.open_tri_value(q, n.to_f32(), col, value),
                    None if m.glass() => sc.glass_tri(q, n.to_f32(), col),
                    None if m.closed => sc.tri(q, n.to_f32(), col),
                    None => sc.open_tri(q, n.to_f32(), col),
                }
            }
        }
    }
    let alpha = |a: f32| (a.clamp(0.0, 1.0) * 255.0).round() as u8;
    for l in &scene.grid {
        let col = sc.color([l.color.0, l.color.1, l.color.2, alpha(l.alpha)]);
        for w in l.points.windows(2) {
            sc.under_line(at_origin(origin, w[0]), at_origin(origin, w[1]), col, l.width as f32);
        }
    }
    for l in &scene.lines {
        let slot = slot_of(l.motion_slot);
        let rgba = [l.color.0, l.color.1, l.color.2, alpha(l.alpha)];
        let col = if slot != crate::view::UNMOVED_SLOT { Arc::make_mut(&mut sc.palette).intern_moved(rgba, slot) } else { sc.color(rgba) };
        // An edge of a solid body: left out where the body hides it.
        if let Some(sides) = &l.sides {
            Arc::make_mut(&mut sc.palette).set_solid(col, true);
            let word = crate::view::sided_width(sides, true);
            for w in l.points.windows(2) {
                sc.lifted_line_word(at_origin(origin, w[0]), at_origin(origin, w[1]), col, word);
            }
            continue;
        }
        for w in l.points.windows(2) {
            sc.line(at_origin(origin, w[0]), at_origin(origin, w[1]), col, l.width as f32, l.on_top);
        }
    }
    sc
}

/// A headless capturer's adapter and device ([`crate::open_headless`]). In this crate's own tests
/// the capturers share a device apart from the other tests' one (`test_env::Sharers`): a capturer
/// logs its device's uncaptured errors, where the other tests rely on wgpu's handler, which panics.
#[cfg(not(target_arch = "wasm32"))]
fn open_headless(policy: crate::select::Policy) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    #[cfg(test)]
    {
        crate::test_env::shared_headless(crate::test_env::Sharers::Capturers, policy)
    }
    #[cfg(not(test))]
    {
        crate::open_headless(policy)
    }
}

/// A flag `device`'s lost callback sets (a device of this crate's own: a device has one lost
/// callback, and the app's window device has egui-wgpu's).
#[cfg(not(target_arch = "wasm32"))]
fn watch_lost(device: &wgpu::Device) -> Arc<AtomicBool> {
    let lost = Arc::new(AtomicBool::new(false));
    let seen = lost.clone();
    device.set_device_lost_callback(move |reason, message| {
        log::error!("GPU: the device was lost ({reason:?}): {message}");
        seen.store(true, Ordering::Release);
    });
    lost
}

/// The answer to a picture's read-back, once the wait for its submission is over. The read-back
/// is ready by then, but its answer may still be on its way: any other submit or poll on the
/// device (the window's frames, another picture's device check) can pick it up and answer it on
/// its own thread once it lets go of the device. So a native picture waits for the answer; a
/// browser answers later, on its own, and a picture can't wait for it there.
fn read_back(answer: &std::sync::mpsc::Receiver<std::result::Result<(), wgpu::BufferAsyncError>>) -> Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    let answer = answer.recv_timeout(TIMEOUT).map_err(|e| GpuError::Render(format!("reading the picture back: {e}")))?;
    #[cfg(target_arch = "wasm32")]
    let answer = answer.try_recv().map_err(|_| GpuError::Unsupported("reading a picture back without waiting for the browser".into()))?;
    answer.map_err(|e| GpuError::Render(format!("reading the picture back: {e}")))
}

/// The background gradient: the viewport's top colour at the top, its bottom one at the bottom,
/// mixed in sRGB as the window paints it.
pub(crate) const BACKGROUND_SHADER: &str = r#"
struct O { @builtin(position) pos: vec4<f32>, @location(0) color: vec4<f32> };
@vertex
fn vs(@location(0) p: vec2<f32>, @location(1) c: vec4<f32>) -> O {
    var o: O;
    o.pos = vec4<f32>(p, 0.0, 1.0);
    o.color = c;
    return o;
}
@fragment
fn fs(i: O) -> @location(0) vec4<f32> {
    return i.color;
}
"#;

/// Background vertex: NDC position (2 × f32) and sRGB colour (4 × u8).
const BACKGROUND_VERTEX: u64 = 12;

/// The background's vertices and how many there are: one band of two triangles from top to
/// bottom, or with a colour halfway (#9230) two, top → middle and middle → bottom.
fn background_vertices(device: &wgpu::Device, top: Rgb, middle: Option<Rgb>, bottom: Rgb) -> Result<(wgpu::Buffer, u32)> {
    let bands = match middle {
        Some(m) => vec![(1.0, top, 0.0, m), (0.0, m, -1.0, bottom)],
        None => vec![(1.0, top, -1.0, bottom)],
    };
    let count = 6 * bands.len() as u32;
    let mut bytes = Vec::with_capacity(count as usize * BACKGROUND_VERTEX as usize);
    for (y0, c0, y1, c1) in bands {
        let quad = [(-1.0, y0, c0), (1.0, y0, c0), (1.0, y1, c1), (-1.0, y0, c0), (1.0, y1, c1), (-1.0, y1, c1)];
        for (x, y, c) in quad {
            bytes.extend_from_slice(&f32::to_le_bytes(x));
            bytes.extend_from_slice(&f32::to_le_bytes(y));
            bytes.extend_from_slice(&[c.0, c.1, c.2, 255]);
        }
    }
    Ok((crate::buffer_init(device, "sc_capture_background", &bytes, wgpu::BufferUsages::VERTEX)?, count))
}

fn background_pipeline(device: &wgpu::Device, samples: u32, depth: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sc_capture_background"),
        source: wgpu::ShaderSource::Wgsl(BACKGROUND_SHADER.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sc_capture_background"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    const A: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![0 => Float32x2, 1 => Unorm8x4];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sc_capture_background"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            buffers: &[Some(wgpu::VertexBufferLayout { array_stride: BACKGROUND_VERTEX, step_mode: wgpu::VertexStepMode::Vertex, attributes: &A })],
            compilation_options: Default::default(),
        },
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{TRI_COLOR_AT, TRI_SIZE};
    use cad_mesh::Mesh;
    use std::sync::Arc;

    /// One triangle facing the camera.
    fn sheet() -> Arc<Mesh> {
        Arc::new(Mesh {
            positions: vec![Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0)],
            normals: vec![Vec3::new(0.0, -1.0, 0.0); 3],
            triangles: vec![[0, 1, 2]],
            tri_face: vec![0],
            ..Default::default()
        })
    }

    /// The colour of a triangle `scene_geometry` wrote (its first vertex's palette entry).
    fn color(scene: &GpuScene, bytes: &[u8]) -> Option<[u8; 4]> {
        let index = bytes.get(TRI_COLOR_AT..TRI_COLOR_AT + 4)?.try_into().ok().map(u32::from_le_bytes)?;
        scene.palette.get(crate::view::PaletteIndex(index))
    }

    /// A body the design draws see-through goes into the scene's glass, at its own alpha, and
    /// not among the solid triangles: that is how the viewport draws glass, and it is why a
    /// headless picture of a translucent target shows the tool inside it.
    #[test]
    fn a_see_through_body_is_glass_at_its_own_alpha_and_a_solid_one_is_not() {
        let mesh = |opacity: f32| SceneMesh {
            mesh: sheet(),
            color: Rgb(200, 30, 30),
            face_colors: Vec::new(),
            finish: None,
            turns: Vec::new(),
            cones: Vec::new(),
            opacity,
            shown: 1.0,
            closed: true,
            hatch: Default::default(),
            values: None,
            motion_slot: 0,
        };
        let geometry = |opacity: f32| scene_geometry(&Scene { meshes: vec![mesh(opacity)], ..Default::default() }, Vec3::ZERO);

        let solid = geometry(1.0);
        assert_eq!((solid.tris.len(), solid.glass.len()), (3 * TRI_SIZE, 0));
        assert_eq!(color(&solid, &solid.tris), Some([200, 30, 30, 255]), "a solid body is drawn opaque");

        let glass = geometry(0.3);
        assert_eq!((glass.tris.len(), glass.glass.len()), (0, 3 * TRI_SIZE), "a see-through body is glass, not a solid triangle");
        assert_eq!(color(&glass, &glass.glass).map(|c| c[3]), Some(77), "0.3 of 255");

        // The threshold and the floor are the viewport's: an appearance a hair under 1 stays
        // solid, and opacity 0 still leaves a trace rather than vanishing.
        let almost = geometry(0.9995);
        assert_eq!((almost.tris.len(), almost.glass.len()), (3 * TRI_SIZE, 0), "an appearance a hair under 1 is still solid");
        assert_eq!(color(&almost, &almost.tris).map(|c| c[3]), Some(255));
        let trace = geometry(0.0);
        assert_eq!(color(&trace, &trace.glass).map(|c| c[3]), Some(13), "0.05 of 255");
    }

    /// Pictures take the best anti-aliasing the device draws: up to 8x on a hardware adapter,
    /// whatever the viewport's setting, and the viewport's default 4x on a software one (agent
    /// screenshots stay as fast as before); 1 only when the device multisamples none of them.
    #[test]
    fn pictures_take_the_most_samples_the_device_draws() {
        let only = |counts: &'static [u32]| move |n: u32| counts.contains(&n);
        assert_eq!(best_samples(false, only(&[1, 2, 4, 8])), 8);
        assert_eq!(best_samples(false, only(&[1, 4])), 4, "a device without 8x");
        assert_eq!(best_samples(false, only(&[1, 2])), 2);
        assert_eq!(best_samples(false, only(&[1])), 1);
        assert_eq!(best_samples(true, only(&[1, 2, 4, 8])), SAMPLES, "a software adapter keeps 4x");
        assert_eq!(best_samples(true, only(&[1])), 1);
    }

    /// A brushed face's palette entry carries the axis it is turned about (#29067), also when the
    /// section is hatched by part; faces about one axis share an entry, and a finish that is not
    /// brushed has no axis.
    #[test]
    fn a_brushed_face_is_drawn_about_its_turn_axis() {
        let mut mesh = Mesh::default();
        for f in 0..4u32 {
            let at = mesh.positions.len() as u32;
            mesh.positions.extend([Vec3::ZERO, Vec3::X, Vec3::Y]);
            mesh.normals.extend([Vec3::Z; 3]);
            mesh.triangles.push([at, at + 1, at + 2]);
            mesh.tri_face.push(f);
        }
        let mesh = Arc::new(mesh);
        let steel = |roughness: f64| OpaqueSurface::new(Vec3::new(0.5, 0.5, 0.5), 1.0, roughness, 1.5).unwrap();
        let ball = Turn { at: Vec3::new(1.0, 2.0, 3.0), along: Vec3::Z, sphere: true };
        let lug = Turn { at: Vec3::ZERO, along: Vec3::X, sphere: false };
        let body = |roughness: f64| SceneMesh {
            finish: Some(steel(roughness)),
            turns: vec![(0, ball), (1, lug), (2, lug)],
            ..SceneMesh::solid(mesh.clone(), Rgb(90, 90, 90))
        };
        let turns = |m: SceneMesh, by_part: bool| {
            let mut scene = Scene { meshes: vec![m], ..Default::default() };
            if by_part {
                scene.part_hatch = Some([Rgb(0, 0, 0); solidcraft_viewport::hatch::HATCH_COLOURS]);
                scene.clip = vec![(Vec3::X, 10.0)];
            }
            let palette = scene_geometry(&scene, Vec3::ZERO).palette;
            palette.materials().iter().filter(|m| m.pbr).map(|m| (m.turn, m.sphere)).collect::<Vec<_>>()
        };
        for by_part in [false, true] {
            let mut drawn = turns(body(0.4), by_part);
            drawn.sort_by_key(|(turn, sphere)| (turn.is_none(), !sphere));
            let want = [(Some([[1.0, 2.0, 3.0], [0.0, 0.0, 1.0]]), true), (Some([[0.0; 3], [1.0, 0.0, 0.0]]), false), (None, false)];
            assert_eq!(drawn, want, "hatched by part: {by_part}");
            assert_eq!(turns(body(0.1), by_part), [(None, false)], "a polished body has no grooves");
        }
    }

    /// Pictures are supersampled 2x on a hardware adapter and not on a software one, unless the
    /// scene says (kept within 1 to 2); a supersampled picture comes back at the size asked for,
    /// its edges blended.
    #[test]
    fn a_scene_chooses_its_supersampling_and_the_adapter_the_default() {
        let capturer = match Capturer::headless(crate::test_env::policy()) {
            Ok(capturer) => capturer,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let start = if capturer.renderer() == "gpu-software" { 1 } else { SUPERSAMPLE };
        assert_eq!(capturer.supersample(), start);
        let with = |f: Option<u32>| Scene { supersample: f, ..Default::default() };
        assert_eq!(capturer.supersample_of(&with(None)), start);
        assert_eq!(capturer.supersample_of(&with(Some(1))), 1);
        assert_eq!(capturer.supersample_of(&with(Some(2))), 2);
        assert_eq!(capturer.supersample_of(&with(Some(0))), 1);
        assert_eq!(capturer.supersample_of(&with(Some(9))), MAX_SUPERSAMPLE);
        // A triangle's slanted edges: drawn 2x and filtered down, more of their pixels are
        // partly covered (more distinct shades) than drawn at 1x.
        let triangle = |f: u32| {
            let scene = Scene {
                meshes: vec![SceneMesh {
                    mesh: sheet(),
                    color: Rgb(30, 30, 200),
                    face_colors: Vec::new(),
                    finish: None,
                    turns: Vec::new(),
                    cones: Vec::new(),
                    opacity: 1.0,
                    shown: 1.0,
                    closed: false,
                    hatch: Default::default(),
                    values: None,
                    motion_slot: 0,
                }],
                radius: 2.0,
                supersample: Some(f),
                ..Default::default()
            };
            let cam = Camera { target: Vec3::new(0.0, 0.0, 0.0), distance: 6.0, ..Camera::default() };
            capturer.rgba(&scene, &cam, 64, 48).unwrap()
        };
        let (one, two) = (triangle(1), triangle(2));
        assert_eq!(two.len(), 64 * 48 * 4, "drawn larger, returned at the size asked for");
        let shades = |rgba: &[u8]| rgba.chunks(4).map(|p| (p[0], p[1], p[2])).collect::<std::collections::HashSet<_>>().len();
        assert_ne!(one, two, "supersampling changes the picture");
        assert!(shades(&two) >= shades(&one), "2x: {} shades, 1x: {}", shades(&two), shades(&one));
    }

    /// Screen-space stripes (a section's hatch, a draft face's) keep their spacing in the
    /// picture's own pixels when it is drawn larger and filtered down: at 2x they came twice as
    /// dense.
    #[test]
    fn supersampling_keeps_the_spacing_of_screen_stripes() {
        let capturer = match Capturer::headless(crate::test_env::policy()) {
            Ok(capturer) => capturer,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        // A square at height `z` filling the middle of a top view, facing up or down.
        let square = |z: f64, up: bool| {
            let corners = [(-4.0, -4.0), (4.0, -4.0), (4.0, 4.0), (-4.0, 4.0)].map(|(x, y)| Vec3::new(x, y, z));
            Arc::new(Mesh {
                positions: corners.to_vec(),
                normals: vec![Vec3::new(0.0, 0.0, if up { 1.0 } else { -1.0 }); 4],
                triangles: if up { vec![[0, 1, 2], [0, 2, 3]] } else { vec![[0, 2, 1], [0, 3, 2]] },
                tri_face: vec![0, 0],
                ..Default::default()
            })
        };
        let mut cam = Camera { distance: 20.0, ..Camera::default() };
        cam.set_view(solidcraft_viewport::StandardView::Top);
        // The far wall of a body seen through its cut, and a face that fails a draft analysis.
        let cap = Scene {
            meshes: vec![SceneMesh::solid(square(-1.0, false), Rgb(150, 160, 175))],
            radius: 8.0,
            clip: vec![(Vec3::new(0.0, 0.0, 1.0), 0.0)],
            ..Default::default()
        };
        let mut colors = solidcraft_color::AnalysisColors::DEFAULT;
        colors.hatch = true;
        let draft = Scene {
            meshes: vec![SceneMesh::solid(square(0.0, true), Rgb(150, 160, 175))],
            radius: 8.0,
            analysis: Some(solidcraft_viewport::SceneAnalysis { mode: AnalysisMode::Draft { pull: Vec3::new(0.0, 0.0, -1.0), angle: 3.0 }, colors }),
            ..Default::default()
        };
        for (name, mut scene) in [("section", cap), ("draft", draft)] {
            // How often the middle row turns from light to dark and back.
            let mut turns = |factor: u32| {
                scene.supersample = Some(factor);
                let rgba = capturer.rgba(&scene, &cam, 96, 96).unwrap();
                let row: Vec<u32> = (32..64).map(|x| rgba[(48 * 96 + x) * 4..][..3].iter().map(|v| u32::from(*v)).sum()).collect();
                let (lo, hi) = (*row.iter().min().unwrap(), *row.iter().max().unwrap());
                assert!(hi - lo > 40, "{name} at {factor}x shows stripes: {lo}..{hi}");
                row.windows(2).filter(|w| (w[0] * 2 < lo + hi) != (w[1] * 2 < lo + hi)).count()
            };
            let (one, two) = (turns(1), turns(2));
            assert!(one.abs_diff(two) <= 2, "{name}: {one} light-dark turns at 1x, {two} at 2x");
        }
    }

    /// A multisampled picture is resolved into a new texture nothing else writes. On some AMD
    /// Radeon Direct3D 12 drivers an uncleared one read back black or as garbage, so `ui.render`
    /// and the MCP screenshot came back black while the window showed the model (#10140). Each
    /// picture clears its new resolve texture once, before the resolve, and shows its background.
    #[test]
    fn a_multisampled_picture_clears_its_resolve_texture_before_the_resolve() {
        let Ok(capturer) = Capturer::headless(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let clears = || capturer.state.lock().map(|s| s.resolve_clears).unwrap_or(u32::MAX);
        let rgba = capturer.rgba(&Scene::default(), &Camera::default(), 32, 24).unwrap();
        // The light background gradient, opaque, in every corner: not black, not transparent.
        for at in [0, 31, 23 * 32, 23 * 32 + 31] {
            let p = rgba.get(at * 4..at * 4 + 4).unwrap();
            assert!(p[0] > 150 && p[1] > 150 && p[2] > 150 && p[3] == 255, "pixel {at} shows the background: {p:?}");
        }
        let expected = u32::from(capturer.samples() > 1);
        assert_eq!(clears(), expected, "the multisampled picture's resolve texture is cleared first; one sample resolves nothing");
        capturer.rgba(&Scene::default(), &Camera::default(), 32, 24).unwrap();
        assert_eq!(clears(), 2 * expected, "every picture has a new resolve texture, cleared again");
        // One sample: the picture's own pass clears the texture it draws into.
        if let Ok(single) = Capturer::headless_single_sample(crate::test_env::policy()) {
            single.rgba(&Scene::default(), &Camera::default(), 32, 24).unwrap();
            assert_eq!(single.state.lock().map(|s| s.resolve_clears).ok(), Some(0));
        }
    }

    #[test]
    fn a_capture_releases_its_scene_uploads_after_readback() {
        let capturer = match Capturer::headless(crate::test_env::policy()) {
            Ok(capturer) => capturer,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let scene = Scene { meshes: vec![SceneMesh::solid(sheet(), Rgb(200, 30, 30))], ..Default::default() };
        let cam = Camera::default();
        let first = capturer.rgba_with_stats(&scene, &cam, 32, 24).unwrap();
        assert!(first.1.triangles > 0, "the capture drew the mesh");
        assert_eq!(capturer.rgba_with_stats(&scene, &cam, 32, 24).unwrap(), first);
        let state = capturer.state.lock().unwrap();
        let renderer = &state.gpu.as_ref().unwrap().renderer;
        assert_eq!(renderer.uploads().geometry, 0, "the renderer released the model scene after readback");
    }

    #[test]
    fn overhang_colors_only_the_part_above_the_plate_and_past_the_limit() {
        use solidcraft_viewport::{SceneAnalysis, StandardView};

        let capturer = match Capturer::headless_single_sample(crate::test_env::policy()) {
            Ok(capturer) => capturer,
            Err(error @ GpuError::NoAdapter(_)) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("{error}"),
        };
        const SIDE: u32 = 192;
        const RADIUS: f64 = 4.0;
        // A nominal 45° limit and the 0.05° tolerance supplied by the analysis.
        const EFFECTIVE_LIMIT: f64 = 45.05;
        let picture = |mesh, cam: &Camera, level| {
            let scene = Scene {
                meshes: vec![SceneMesh::sheet(Arc::new(mesh), Rgb(45, 85, 180))],
                radius: RADIUS,
                analysis: Some(SceneAnalysis {
                    mode: AnalysisMode::Overhang { direction: Vec3::Z, angle: EFFECTIVE_LIMIT, plate_level: Some(level) },
                    colors: solidcraft_color::AnalysisColors::DEFAULT,
                }),
                ..Default::default()
            };
            capturer.rgba(&scene, cam, SIDE, SIDE).unwrap()
        };
        let sample = |rgba: &[u8], cam: &Camera, point| {
            let (x, y, _) = cam.to_screen(point, f64::from(SIDE), f64::from(SIDE), RADIUS).unwrap();
            let i = ((y.floor() as u32 * SIDE + x.floor() as u32) * 4) as usize;
            <[u8; 4]>::try_from(&rgba[i..i + 4]).unwrap()
        };
        let warning = |[r, g, _, _]: [u8; 4]| r > g.saturating_add(45);
        let unchanged = |[r, _, b, _]: [u8; 4]| b > r.saturating_add(45);

        // Planar seats around the effective limit, beside an underside that curves from 0° to 80°.
        let seats: [(f64, f64, bool); 4] = [(-2.75, 45.0, false), (-2.20, 45.01, false), (-1.65, 45.05, false), (-1.10, 45.06, true)];
        let underside = |angle: f64| {
            let (sine, cosine) = angle.to_radians().sin_cos();
            Vec3::new(0.0, -cosine, -sine)
        };
        let mut mesh = Mesh::default();
        for (face, (x, angle, _)) in seats.into_iter().enumerate() {
            let [left, right] = [x - 0.22, x + 0.22];
            let slope = angle.to_radians().tan();
            let at = mesh.positions.len() as u32;
            mesh.positions.extend([
                Vec3::new(left, slope, -1.0),
                Vec3::new(right, slope, -1.0),
                Vec3::new(right, -slope, 1.0),
                Vec3::new(left, -slope, 1.0),
            ]);
            mesh.normals.extend([underside(angle); 4]);
            mesh.triangles.extend([[at, at + 1, at + 2], [at, at + 2, at + 3]]);
            mesh.tri_face.extend([face as u32; 2]);
        }
        for angle in (0..=80_u32).step_by(2) {
            let normal = underside(f64::from(angle));
            let at = mesh.positions.len() as u32;
            mesh.positions.extend([normal + Vec3::X, normal + Vec3::new(3.0, 0.0, 0.0)]);
            mesh.normals.extend([normal; 2]);
            if angle > 0 {
                mesh.triangles.extend([[at - 2, at, at + 1], [at - 2, at + 1, at - 1]]);
                mesh.tri_face.extend([seats.len() as u32; 2]);
            }
        }
        let mut cam = Camera { distance: 11.0, ..Default::default() };
        cam.set_view(StandardView::Front);
        let rgba = picture(mesh, &cam, -1.0);
        for (x, angle, should_warn) in seats {
            let seat = sample(&rgba, &cam, Vec3::new(x, 0.0, 0.0));
            assert!(if should_warn { warning(seat) } else { unchanged(seat) }, "seat at {angle}°: {seat:?}");
        }
        let curve_at = |angle| sample(&rgba, &cam, underside(angle) + Vec3::new(2.0, 0.0, 0.0));
        let (shallower, steeper) = (curve_at(30.0), curve_at(59.0));
        assert!(unchanged(shallower), "the 30° part of the curve: {shallower:?}");
        assert!(warning(steeper), "the 59° part of the same curve: {steeper:?}");

        // Look up at the same downward face on the bed and lifted above it. At a large
        // offset, position and plate level both round to f32 for display.
        cam.set_view(StandardView::Bottom);
        for level in [0.0, 100_000.003] {
            cam.target.z = level;
            let face = Mesh {
                positions: vec![Vec3::new(-1.0, -1.0, level), Vec3::new(-1.0, 1.0, level), Vec3::new(1.0, 1.0, level), Vec3::new(1.0, -1.0, level)],
                normals: vec![-Vec3::Z; 4],
                triangles: vec![[0, 1, 2], [0, 2, 3]],
                tri_face: vec![0, 0],
                ..Default::default()
            };
            let resting = sample(&picture(face.clone(), &cam, level), &cam, cam.target);
            let lifted = sample(&picture(face, &cam, level - 0.25), &cam, cam.target);
            assert!(unchanged(resting), "the face at bed height {level}: {resting:?}");
            assert!(warning(lifted), "the face 0.25 mm above bed height {level}: {lifted:?}");
        }
    }

    /// A flat face lit by the studio and seen square on, from the top or from below, shows a smooth
    /// gradient: on circles round the middle of the view, where its reflection points at a pole of
    /// the studio's maps, the light evens out as they shrink. It used to differ as much right beside
    /// the middle as far from it, a point with rays (#40301). The finishes read every specular mip.
    #[test]
    fn a_flat_face_seen_square_on_has_no_rays_in_the_middle_of_the_view() {
        let Ok(capturer) = Capturer::headless_single_sample(crate::test_env::policy()) else {
            assert!(crate::test_env::skip_unless_required(crate::test_env::required(), &"no GPU adapter"));
            return;
        };
        let size = [800u32, 600u32];
        // The largest difference of a channel on the circle of `radius` pixels round the middle.
        let ring = |rgba: &[u8], radius: f64| {
            let pixels = (0..720).map(|i| {
                let (sin, cos) = (f64::from(i) * std::f64::consts::PI / 360.0).sin_cos();
                let (x, y) = ((399.5 + radius * cos).round() as usize, (299.5 + radius * sin).round() as usize);
                let at = 4 * (y * size[0] as usize + x);
                [rgba[at], rgba[at + 1], rgba[at + 2]]
            });
            let (mut lo, mut hi) = ([u8::MAX; 3], [0u8; 3]);
            for p in pixels {
                for c in 0..3 {
                    lo[c] = lo[c].min(p[c]);
                    hi[c] = hi[c].max(p[c]);
                }
            }
            (0..3).map(|c| hi[c] - lo[c]).max().unwrap_or(0)
        };
        // Half metal takes no brushing; roughness 0.1 to 0.9 reads halfway between each two mips.
        let finish = |roughness| OpaqueSurface::new(Vec3::new(0.35, 0.37, 0.4), 0.5, roughness, 1.5).unwrap();
        let finishes = std::iter::once(None).chain([0.1, 0.3, 0.5, 0.7, 0.9].map(|r| Some(finish(r))));
        let Ok(mut state) = capturer.state.lock() else { panic!("capturer state") };
        let mut key = 0;
        for finish in finishes {
            for side in [1.0, -1.0] {
                let corner = |x: f64, y: f64| Vec3::new(100.0 * x, 100.0 * y * side, 0.0);
                let face = Mesh {
                    positions: vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)],
                    normals: vec![Vec3::new(0.0, 0.0, side); 4],
                    triangles: vec![[0, 1, 2], [0, 2, 3]],
                    tri_face: vec![0, 0],
                    ..Default::default()
                };
                let scene =
                    Scene { meshes: vec![SceneMesh { finish, ..SceneMesh::solid(Arc::new(face), Rgb(160, 165, 172)) }], ..Default::default() };
                for fov in [0.0, 0.6] {
                    let cam = Camera { yaw: 0.0, pitch: side * std::f64::consts::FRAC_PI_2, distance: 80.0, fov, ..Camera::default() };
                    key += 1;
                    let mut f = frame(&scene, &cam, size, key, None);
                    f.sky[3] = 2.0;
                    let rgba = capturer.picture(&mut state, &f, BACKGROUND, None, false, size).unwrap().0;
                    let rings = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0].map(|r| (r, ring(&rgba, r)));
                    let far = f64::from(rings[6].1);
                    for (r, got) in rings {
                        // In step with the radius, and one level of rounding.
                        assert!(f64::from(got) <= 1.5 * far * r / 64.0 + 1.0, "{finish:?} from side {side}, fov {fov}, {r} px: {got}, 64 px: {far}");
                    }
                }
            }
        }
    }

    /// A closed capturer has dropped its device and everything it drew with, and a picture asked
    /// of it afterwards fails and says so. A host closes the shared capturer before it exits
    /// ([`close_shared_before_exit`]).
    #[test]
    fn a_closed_capturer_drops_its_device_and_draws_no_more_pictures() {
        let Ok(capturer) = Capturer::headless(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        capturer.rgba(&Scene::default(), &Camera::default(), 32, 24).unwrap();
        capturer.close();
        assert!(capturer.state.lock().unwrap().gpu.is_none(), "the device, its queue and its pipelines are dropped");
        let after = capturer.rgba(&Scene::default(), &Camera::default(), 32, 24);
        assert!(matches!(&after, Err(GpuError::Render(why)) if why.contains("closed")), "{:?}", after.err());
        // Closing again changes nothing.
        capturer.close();
        assert!(capturer.rgba(&Scene::default(), &Camera::default(), 32, 24).is_err());
    }

    /// Bodies dragged as a layer of their own ([`crate::view::MovingLayer`]) are drawn moved by
    /// its transform: the picture is the one of the bodies built where they were moved to, and
    /// the bodies go back to the model scene when the drag ends (on this machine's GPU, skipped
    /// without one).
    #[test]
    fn a_moving_layer_is_drawn_moved_by_its_transform() {
        let Ok(capturer) = Capturer::headless_single_sample(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let wide = Arc::new(Mesh {
            positions: vec![Vec3::new(-1.0, 0.0, -0.5), Vec3::new(0.2, 0.0, -0.5), Vec3::new(-0.4, 0.0, 0.6)],
            ..(*sheet()).clone()
        });
        let shift = Vec3::new(0.6, 0.0, 0.3);
        let at = |offset: Vec3| {
            let mesh = Mesh { positions: wide.positions.iter().map(|p| *p + offset).collect(), ..(*wide).clone() };
            Scene { meshes: vec![SceneMesh::solid(Arc::new(mesh), Rgb(200, 30, 30))], ..Default::default() }
        };
        // Two and a half units of the view's height either side.
        let cam = Camera { distance: 6.0, ..Camera::default() };
        let size = [64, 64];
        let slot = |sc: GpuScene| Arc::new(Mutex::new(Some(sc)));
        let Ok(mut state) = capturer.state.lock() else { panic!("capturer state") };
        // Drawn where it was moved to.
        let moved = frame(&at(shift), &cam, size, 1, None);
        let expected = capturer.picture(&mut state, &moved, BACKGROUND, None, false, size).unwrap().0;
        assert!(expected.chunks(4).filter(|p| p[0] > p[1].saturating_add(60)).count() > 50, "the body shows");
        // Drawn where it was, moved by the layer; the model scene empty.
        let mut layered = frame(&Scene::default(), &cam, size, 2, None);
        let transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [shift.x as f32, shift.y as f32, shift.z as f32, 1.0]];
        layered.moving = Some(crate::view::MovingLayer { key: 3, slot: slot(scene_geometry(&at(Vec3::ZERO), Vec3::ZERO)), transform });
        let drawn = capturer.picture(&mut state, &layered, BACKGROUND, None, false, size).unwrap().0;
        let differ = expected.chunks(4).zip(drawn.chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8)).count();
        assert!(differ <= 4, "{differ} pixels differ from the body drawn where it was moved to");
        // The drag over: the model scene draws it, and nothing is drawn twice or left behind.
        let after = frame(&at(shift), &cam, size, 4, None);
        let back = capturer.picture(&mut state, &after, BACKGROUND, None, false, size).unwrap().0;
        assert_eq!(back, expected);
    }

    /// A frame without a moving layer lets the layer's scene go: the same key handed in again
    /// with nothing in its slot draws nothing, and a new key takes the scene waiting in its slot.
    /// So who leaves its layer out of a frame (a preview hidden for a pick) hands the scene over
    /// again under a new key (on this machine's GPU, skipped without one).
    #[test]
    fn a_moving_layer_left_out_of_a_frame_is_drawn_again_only_under_a_new_key() {
        let Ok(capturer) = Capturer::headless_single_sample(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let wide = Mesh { positions: vec![Vec3::new(-1.0, 0.0, -0.5), Vec3::new(0.2, 0.0, -0.5), Vec3::new(-0.4, 0.0, 0.6)], ..(*sheet()).clone() };
        let body = scene_geometry(&Scene { meshes: vec![SceneMesh::solid(Arc::new(wide), Rgb(200, 30, 30))], ..Default::default() }, Vec3::ZERO);
        let cam = Camera { distance: 6.0, ..Camera::default() };
        let size = [64, 64];
        let transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let Ok(mut state) = capturer.state.lock() else { panic!("capturer state") };
        // The picture of an empty model scene with the layer `moving`, and how much of it is red.
        let mut picture = |model: u64, moving: Option<(u64, Option<GpuScene>)>| {
            let mut f = frame(&Scene::default(), &cam, size, model, None);
            f.moving = moving.map(|(key, scene)| crate::view::MovingLayer { key, slot: Arc::new(Mutex::new(scene)), transform });
            let drawn = capturer.picture(&mut state, &f, BACKGROUND, None, false, size).unwrap().0;
            let red = drawn.chunks(4).filter(|p| p[0] > p[1].saturating_add(60)).count();
            (drawn, red)
        };
        let (shown, red) = picture(1, Some((7, Some(body.clone()))));
        assert!(red > 50, "the layer's body shows");
        assert_eq!(picture(2, Some((7, None))).0, shown, "the same key again: the scene taken stays");
        assert_eq!(picture(3, None).1, 0, "a frame without the layer");
        assert_eq!(picture(4, Some((7, None))).1, 0, "the scene went with that frame: its key alone brings nothing back");
        assert_eq!(picture(5, Some((8, Some(body)))).0, shown, "handed over again under a new key");
    }

    /// A dragged component's parts drawn as instances (one copy of a part's triangles, placed
    /// many times) move with its layer too, lit flat or smooth: the layer built where the drag
    /// found them and moved by its transform draws what the model scene draws with the
    /// placements moved.
    #[test]
    fn a_moving_layers_instances_are_drawn_moved_by_its_transform() {
        let Ok(capturer) = Capturer::headless_single_sample(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let flat = Mesh { positions: vec![Vec3::new(-1.0, 0.0, -0.5), Vec3::new(0.2, 0.0, -0.5), Vec3::new(-0.4, 0.0, 0.6)], ..(*sheet()).clone() };
        let smooth = Mesh { normals: vec![Vec3::new(-0.2, -1.0, 0.0), Vec3::new(0.2, -1.0, 0.0), Vec3::new(0.0, -1.0, 0.2)], ..flat.clone() };
        let shift = [0.6_f32, 0.0, 0.3];
        let cam = Camera { distance: 6.0, ..Camera::default() };
        let size = [64, 64];
        let Ok(mut state) = capturer.state.lock() else { panic!("capturer state") };
        for (k, mesh) in [flat, smooth].iter().enumerate() {
            let tris = Arc::new(crate::view::SharedTris::new(mesh));
            assert_eq!(tris.flat, k == 0);
            let placed_at = |[x, y, z]: [f32; 3]| {
                let mut inst = crate::view::InstancedMesh {
                    key: 1,
                    tris: tris.clone(),
                    instances: Vec::new(),
                    look: crate::view::InstanceLook::Opaque,
                    levels: Vec::new(),
                    closed: true,
                    edges: None,
                };
                let mut sc = GpuScene::default();
                let red = sc.color([200, 30, 30, 255]);
                inst.place([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]], red);
                sc.instanced = vec![inst];
                Arc::new(Mutex::new(Some(sc)))
            };
            let key = 10 * k as u64;
            // The model scene with the placement where it was moved to.
            let mut moved = frame(&Scene::default(), &cam, size, key + 1, None);
            moved.slot = placed_at(shift);
            let expected = capturer.picture(&mut state, &moved, BACKGROUND, None, false, size).unwrap().0;
            assert!(expected.chunks(4).filter(|p| p[0] > p[1].saturating_add(60)).count() > 50, "the part shows");
            // Placed where it was, in the layer moved by the drag; the model scene empty.
            let mut layered = frame(&Scene::default(), &cam, size, key + 2, None);
            let transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [shift[0], shift[1], shift[2], 1.0]];
            layered.moving = Some(crate::view::MovingLayer { key: key + 3, slot: placed_at([0.0; 3]), transform });
            let drawn = capturer.picture(&mut state, &layered, BACKGROUND, None, false, size).unwrap().0;
            let differ = expected.chunks(4).zip(drawn.chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8)).count();
            assert!(differ <= 4, "flat {}: {differ} pixels differ from the part placed where it was moved to", k == 0);
        }
    }

    /// A background with a middle colour (#9230) is two bands: the top colour at the top, the
    /// middle one halfway and the bottom one at the bottom, each band blending only its own two
    /// (on this machine's GPU, skipped without one).
    #[test]
    fn a_background_with_a_middle_colour_is_two_bands_through_it() {
        let Ok(capturer) = Capturer::headless_single_sample(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let size = [64, 64];
        let cam = Camera::default();
        let Ok(mut state) = capturer.state.lock() else { panic!("capturer state") };
        let (red, green, blue) = (Rgb(255, 0, 0), Rgb(0, 255, 0), Rgb(0, 0, 255));
        let empty = frame(&Scene::default(), &cam, size, 1, None);
        let px = capturer.picture(&mut state, &empty, (red, blue), Some(green), false, size).unwrap().0;
        let row = |y: usize| -> [u8; 4] { px[(y * 64 + 32) * 4..][..4].try_into().unwrap() };
        let (top, upper, mid, lower, bottom) = (row(0), row(16), row(32), row(48), row(63));
        assert!(top[0] > 230 && top[1] < 30 && top[2] < 10, "top {top:?}");
        assert!(upper[0] > 40 && upper[1] > 40 && upper[2] < 10, "top band blends red and green only: {upper:?}");
        assert!(mid[1] > 200 && mid[0] < 60 && mid[2] < 60, "green halfway: {mid:?}");
        assert!(lower[0] < 10 && lower[1] > 40 && lower[2] > 40, "bottom band blends green and blue only: {lower:?}");
        assert!(bottom[2] > 230 && bottom[1] < 30 && bottom[0] < 10, "bottom {bottom:?}");
        // Without it, halfway is red and blue, no green.
        let plain = capturer.picture(&mut state, &empty, (red, blue), None, false, size).unwrap().0;
        let half = &plain[(32 * 64 + 32) * 4..][..4];
        assert!(half[1] < 10 && half[0] > 40 && half[2] > 40, "no middle colour: {half:?}");
    }

    /// A model scene of one block: for each of `bodies` (where it is built, its colour, its
    /// motion slot) a triangle facing the camera with an edge line along its base, every vertex
    /// put by `put` (its place and its normal turned alike). Its palette entries name the slot.
    fn slotted(
        bodies: &[([f32; 3], [u8; 4], u32)],
        put: &dyn Fn(usize, [f32; 3]) -> [f32; 3],
        turn: &dyn Fn(usize, [f32; 3]) -> [f32; 3],
    ) -> crate::view::SceneSlot {
        use crate::view::{BlockBuilder, SceneBlock, TriClass};
        let mut sc = GpuScene::default();
        let mut block = BlockBuilder::default();
        for (k, (at, rgba, slot)) in bodies.iter().enumerate() {
            let palette = Arc::make_mut(&mut sc.palette);
            let (fill, edge) = (palette.intern_moved(*rgba, *slot), palette.intern_moved([20, 20, 20, 255], *slot));
            let corners =
                [[-1.0, 0.0, -0.5], [0.2, 0.0, -0.5], [-0.4, 0.0, 0.6]].map(|p: [f32; 3]| put(k, [p[0] + at[0], p[1] + at[1], p[2] + at[2]]));
            block.begin_body();
            block.moved_by(*slot);
            block.triangle(corners, [turn(k, [0.0, -1.0, 0.0]); 3], fill, TriClass::Opaque);
            block.line(corners[0], corners[1], edge, 3.0);
            block.end_body();
        }
        sc.blocks.push(SceneBlock { key: 77, bytes: block.freeze() });
        Arc::new(Mutex::new(Some(sc)))
    }

    /// Bodies whose palette entries name a slot of the motion table are drawn moved by the
    /// motion a frame brings for that slot ([`crate::view::Motions`]), with nothing built again:
    /// the picture is the one of the bodies built where each was moved to, lit as they are
    /// turned, their edge lines with them. A body built outside the view and moved into it is
    /// drawn (its box is tested where it is drawn), a frame that brings a motion for one slot
    /// leaves the other bodies where they were built, and a frame that brings none draws every
    /// body where it was built (on this machine's GPU, skipped without one).
    #[test]
    fn bodies_are_drawn_where_their_motions_move_them() {
        let Ok(capturer) = Capturer::headless_single_sample(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let (red, blue) = ([200, 30, 30, 255], [30, 30, 200, 255]);
        // The red body is built far outside the view; the blue one below the middle of it.
        let built = [([-40.0, 0.0, 0.0], red, 3), ([0.3, 0.0, -1.0], blue, 5)];
        // Red: tilted 30 degrees about X, its face turned up toward the light, then shifted into the upper half of the
        // view. Blue: shifted a little.
        let (c, s) = ((-30f32).to_radians().cos(), (-30f32).to_radians().sin());
        let tilt = |p: [f32; 3]| [p[0], c * p[1] - s * p[2], s * p[1] + c * p[2]];
        let red_moves = |p: [f32; 3]| {
            let t = tilt(p);
            [t[0] + 40.4, t[1], t[2] + 0.9]
        };
        let red_rows: crate::view::MotionRows = [[1.0, 0.0, 0.0, 40.4], [0.0, c, -s, 0.0], [0.0, s, c, 0.9]];
        let blue_rows: crate::view::MotionRows = [[1.0, 0.0, 0.0, -0.5], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.1]];
        let blue_moves = |p: [f32; 3]| [p[0] - 0.5, p[1], p[2] + 0.1];
        let still = |_: usize, p: [f32; 3]| p;
        let cam = Camera { distance: 6.0, ..Camera::default() };
        let size = [64, 64];
        let reds = |rgba: &[u8]| rgba.chunks(4).filter(|p| p[0] > p[2].saturating_add(60)).count();
        let blues = |rgba: &[u8]| rgba.chunks(4).filter(|p| p[2] > p[0].saturating_add(60)).count();
        let differ =
            |a: &[u8], b: &[u8]| a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8)).count();
        let Ok(mut state) = capturer.state.lock() else { panic!("capturer state") };
        let mut picture = |key: u64, slot: crate::view::SceneSlot, motions: crate::view::Motions| {
            let mut f = frame(&Scene::default(), &cam, size, key, None);
            f.slot = slot;
            f.motions = motions;
            capturer.picture(&mut state, &f, BACKGROUND, None, false, size).unwrap().0
        };
        let none = crate::view::Motions::default;
        // Both built where they are moved to, in no slot.
        let unslotted = [(built[0].0, red, 0), (built[1].0, blue, 0)];
        let expected = picture(
            1,
            slotted(&unslotted, &|k, p| if k == 0 { red_moves(p) } else { blue_moves(p) }, &|k, n| if k == 0 { tilt(n) } else { n }),
            none(),
        );
        // Each body is about 55 to 75 px of its colour: 30 tells a body that is drawn from one that is not. (Its edge line takes
        // more of the face where edges draw whole over it on Metal, which left 50 of 56 blue.)
        assert!(reds(&expected) > 30 && blues(&expected) > 30, "both bodies show where they are moved to");
        // Built where they are, and moved by their slots' motions.
        let both = crate::view::Motions::new([(3, red_rows), (5, blue_rows)]);
        let moved = picture(2, slotted(&built, &still, &still), both);
        let off = differ(&expected, &moved);
        assert!(off <= 8, "{off} pixels differ from the bodies built where their motions move them");
        // The same scene, a motion for blue alone: red is where it was built, outside the view.
        let only_blue = picture(2, slotted(&built, &still, &still), crate::view::Motions::new([(5, blue_rows)]));
        assert!(reds(&only_blue) == 0 && blues(&only_blue) > 30, "a slot without a motion leaves its body where it was built");
        // No motions: blue where it was built too.
        let unmoved = picture(2, slotted(&built, &still, &still), none());
        let as_built = picture(3, slotted(&unslotted, &still, &still), none());
        assert!(reds(&unmoved) == 0 && blues(&unmoved) > 30);
        assert_eq!(differ(&as_built, &unmoved), 0, "a frame without motions draws every body where it was built");
        assert!(differ(&unmoved, &only_blue) > 20, "the motion shows");
    }

    /// A picture laid on a body (a weld bead's texture, [`crate::view::GpuImage::moved_by`]) moves
    /// with it: where the frame's motion moves the body, the picture covers it as it covers the
    /// body built there, and none of it stays where the body was. A picture that names no motion
    /// stays where it is.
    #[test]
    fn a_picture_on_a_body_is_drawn_where_its_motion_moves_it() {
        let Ok(capturer) = Capturer::headless_single_sample(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let red = [200, 30, 30, 255];
        // Built below the middle of the view, and moved up and to the side of it.
        let at = [-0.6, 0.0, -1.0];
        let shift = [1.0, 0.0, 1.6];
        let there = |p: [f32; 3]| [p[0] + shift[0], p[1] + shift[1], p[2] + shift[2]];
        let motion: crate::view::MotionRows = [[1.0, 0.0, 0.0, shift[0]], [0.0, 1.0, 0.0, shift[1]], [0.0, 0.0, 1.0, shift[2]]];
        // The body in green all over: its picture's four pixels are.
        let textured = |put: &dyn Fn([f32; 3]) -> [f32; 3], slot: u32, picture_slot: u32| {
            let scene = slotted(&[(at, red, slot)], &|_, p| put(p), &|_, n| n);
            let corners = [[-1.0, 0.0, -0.5], [0.2, 0.0, -0.5], [-0.4, 0.0, 0.6]].map(|p: [f32; 3]| put([p[0] + at[0], p[1] + at[1], p[2] + at[2]]));
            if let Some(sc) = scene.lock().unwrap().as_mut() {
                sc.images.push(crate::view::GpuImage {
                    id: 9,
                    version: 1,
                    size: [2, 2],
                    rgba: Arc::new([0, 200, 0, 255].repeat(4)),
                    corners: [[0.0; 3]; 4],
                    opacity: 1.0,
                    region: Some(Arc::new(vec![corners.map(|[x, y, z]| [x, y, z, 0.5, 0.5])])),
                    moved_by: vec![picture_slot],
                    tiled: true,
                });
            }
            scene
        };
        let cam = Camera { distance: 6.0, ..Camera::default() };
        let size = [64, 64];
        let Ok(mut state) = capturer.state.lock() else { panic!("capturer state") };
        let mut picture = |key: u64, slot: crate::view::SceneSlot, motions: crate::view::Motions| {
            let mut f = frame(&Scene::default(), &cam, size, key, None);
            f.slot = slot;
            f.motions = motions;
            capturer.picture(&mut state, &f, BACKGROUND, None, false, size).unwrap().0
        };
        let count = |rgba: &[u8], over: usize, under: usize| rgba.chunks(4).filter(|p| p[over] > p[under].saturating_add(60)).count();
        let greens = |rgba: &[u8]| count(rgba, 1, 0);
        let reds = |rgba: &[u8]| count(rgba, 0, 1);
        let moves = || crate::view::Motions::new([(3, motion)]);
        let expected = picture(1, textured(&there, 0, 0), crate::view::Motions::default());
        assert!(greens(&expected) > 50 && reds(&expected) == 0, "the picture covers the body built there");
        let moved = picture(2, textured(&|p| p, 3, 3), moves());
        let off = expected.chunks(4).zip(moved.chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8)).count();
        assert!(off <= 4, "{off} pixels differ from the body and its picture built where the motion moves them");
        let left = picture(3, textured(&|p| p, 3, 0), moves());
        // (More than 30: the body's edge line draws whole over it on Metal, which leaves 50 of 56 red.)
        assert!(reds(&left) > 30 && greens(&left) > 50, "a picture that names no motion stays where it was built");
    }

    /// A part drawn as placements of shared triangles moves with the motion its palette entry
    /// names, flat or smooth: placed outside the view, then tilted and moved into it, it is drawn
    /// (and lit) as the model scene draws it with the placement itself tilted and moved.
    #[test]
    fn a_placement_is_drawn_where_its_bodys_motion_moves_it() {
        let Ok(capturer) = Capturer::headless_single_sample(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let flat = Mesh { positions: vec![Vec3::new(-1.0, 0.0, -0.5), Vec3::new(0.2, 0.0, -0.5), Vec3::new(-0.4, 0.0, 0.6)], ..(*sheet()).clone() };
        let smooth = Mesh { normals: vec![Vec3::new(-0.2, -1.0, 0.0), Vec3::new(0.2, -1.0, 0.0), Vec3::new(0.0, -1.0, 0.2)], ..flat.clone() };
        let cam = Camera { distance: 6.0, ..Camera::default() };
        let size = [64, 64];
        let Ok(mut state) = capturer.state.lock() else { panic!("capturer state") };
        for (k, mesh) in [flat, smooth].iter().enumerate() {
            let tris = Arc::new(crate::view::SharedTris::new(mesh));
            // Tilted 30 degrees about X, its face turned up toward the light: a normal not turned would light it otherwise.
            let (c, s) = ((-30f32).to_radians().cos(), (-30f32).to_radians().sin());
            let placed = |rows: [[f32; 4]; 3], slot: u32| {
                let mut inst = crate::view::InstancedMesh {
                    key: 1,
                    tris: tris.clone(),
                    instances: Vec::new(),
                    look: crate::view::InstanceLook::Opaque,
                    levels: Vec::new(),
                    closed: true,
                    edges: None,
                };
                let mut sc = GpuScene::default();
                let red = Arc::make_mut(&mut sc.palette).intern_moved([200, 30, 30, 255], slot);
                inst.place(rows, red);
                sc.instanced = vec![inst];
                Arc::new(Mutex::new(Some(sc)))
            };
            let key = 10 * k as u64;
            let mut there = frame(&Scene::default(), &cam, size, key + 1, None);
            there.slot = placed([[1.0, 0.0, 0.0, 0.6], [0.0, c, -s, 0.0], [0.0, s, c, 0.3]], 0);
            let expected = capturer.picture(&mut state, &there, BACKGROUND, None, false, size).unwrap().0;
            assert!(expected.chunks(4).filter(|p| p[0] > p[1].saturating_add(60)).count() > 50, "the part shows");
            // Placed far outside the view, and moved into it by its slot's motion.
            let mut moved = frame(&Scene::default(), &cam, size, key + 2, None);
            moved.slot = placed([[1.0, 0.0, 0.0, -40.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], 7);
            moved.motions = crate::view::Motions::new([(7, [[1.0, 0.0, 0.0, 40.6], [0.0, c, -s, 0.0], [0.0, s, c, 0.3]])]);
            let drawn = capturer.picture(&mut state, &moved, BACKGROUND, None, false, size).unwrap().0;
            let differ = expected.chunks(4).zip(drawn.chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8)).count();
            assert!(differ <= 4, "flat {}: {differ} pixels differ from the part placed where its motion moves it", k == 0);
        }
    }

    /// Copies of a part share their palette entry (#18857) and each placement names its own
    /// motion: only the copy whose own motion moves it into the view is drawn there, culled where
    /// that motion puts it, not where the shared entry's motion would. The other two copies, one
    /// moved by the entry's motion and one by a motion of its own, stay outside it.
    #[test]
    fn each_copy_of_a_part_is_drawn_where_its_own_motion_moves_it() {
        let Ok(capturer) = Capturer::headless_single_sample(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let mesh = Mesh { positions: vec![Vec3::new(-1.0, 0.0, -0.5), Vec3::new(0.2, 0.0, -0.5), Vec3::new(-0.4, 0.0, 0.6)], ..(*sheet()).clone() };
        let tris = Arc::new(crate::view::SharedTris::new(&mesh));
        let cam = Camera { distance: 6.0, ..Camera::default() };
        let size = [64, 64];
        let Ok(mut state) = capturer.state.lock() else { panic!("capturer state") };
        let (c, s) = ((-30f32).to_radians().cos(), (-30f32).to_radians().sin());
        let at = |x: f32| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let scene = |placements: &[([[f32; 4]; 3], u32)]| {
            let mut inst = crate::view::InstancedMesh {
                key: 1,
                tris: tris.clone(),
                instances: Vec::new(),
                look: crate::view::InstanceLook::Opaque,
                levels: Vec::new(),
                closed: true,
                edges: None,
            };
            let mut sc = GpuScene::default();
            // The entry every copy shares, which names motion 9.
            let red = Arc::make_mut(&mut sc.palette).intern_moved([200, 30, 30, 255], 9);
            for (rows, slot) in placements {
                inst.place_moved(*rows, red, crate::view::PaletteIndex(0), crate::view::PaletteIndex(0), *slot);
            }
            sc.instanced = vec![inst];
            Arc::new(Mutex::new(Some(sc)))
        };
        let into_view = [[1.0, 0.0, 0.0, 40.6], [0.0, c, -s, 0.0], [0.0, s, c, 0.3]];
        // One copy where the moved one ends, the shared entry's motion leaving it as it is.
        let mut there = frame(&Scene::default(), &cam, size, 1, None);
        there.slot = scene(&[([[1.0, 0.0, 0.0, 0.6], [0.0, c, -s, 0.0], [0.0, s, c, 0.3]], crate::view::UNMOVED_SLOT)]);
        there.motions = crate::view::Motions::new([(9, crate::view::UNMOVED)]);
        let expected = capturer.picture(&mut state, &there, BACKGROUND, None, false, size).unwrap().0;
        assert!(expected.chunks(4).filter(|p| p[0] > p[1].saturating_add(60)).count() > 50, "the part shows");
        // Three copies far outside the view: the first moved into it by its own motion 7, the
        // second by the entry's motion 9 and the third by its own motion 8, both left outside.
        let mut moved = frame(&Scene::default(), &cam, size, 2, None);
        moved.slot = scene(&[(at(-40.0), 7), (at(40.0), crate::view::UNMOVED_SLOT), (at(-40.0), 8)]);
        moved.motions = crate::view::Motions::new([(7, into_view), (8, crate::view::UNMOVED), (9, crate::view::UNMOVED)]);
        let drawn = capturer.picture(&mut state, &moved, BACKGROUND, None, false, size).unwrap().0;
        let differ = expected.chunks(4).zip(drawn.chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8)).count();
        assert!(differ <= 4, "{differ} pixels differ from the one copy placed where its own motion moves it");
    }

    /// #1468: a blunt cone seen from just inside its side's lean shows its whole side, so no
    /// outline is drawn behind its tip; one seen from beyond it keeps the outline it had.
    #[test]
    fn a_cone_is_outlined_only_where_it_turns_away() {
        let capturer = match Capturer::headless(crate::test_env::policy()) {
            Ok(capturer) => capturer,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        const SIDES: u32 = 72;
        let cone = |radius: f64, height: f64| {
            let turn = |k: f64| {
                let (sin, cos) = (std::f64::consts::TAU * k / f64::from(SIDES)).sin_cos();
                Vec3::new(cos, sin, 0.0)
            };
            let normal = |k: f64| (turn(k) * height + Vec3::Z * radius).normalized().unwrap();
            let (mut positions, mut normals) = (Vec::new(), Vec::new());
            for k in 0..SIDES {
                let (a, b) = (f64::from(k), f64::from(k + 1));
                positions.extend([turn(a) * radius, turn(b) * radius, Vec3::Z * height]);
                normals.extend([normal(a), normal(b), normal(0.5 * (a + b))]);
            }
            Arc::new(Mesh {
                positions,
                normals,
                triangles: (0..SIDES).map(|k| [3 * k, 3 * k + 1, 3 * k + 2]).collect(),
                tri_face: vec![0; SIDES as usize],
                ..Default::default()
            })
        };
        let mut cam = Camera { distance: 130.0, fov: 0.0, ..Camera::default() };
        cam.set_view(solidcraft_viewport::StandardView::Iso);
        // The outline's pixels in a picture of the cone, without and with its cone given.
        let outlined = |radius: f64, height: f64| {
            let mesh = cone(radius, height);
            let cones = vec![(0, Cone { along: Vec3::Z, half_angle: (radius / height).atan() })];
            [Vec::new(), cones].map(|cones| {
                let body = SceneMesh { cones, ..SceneMesh::sheet(mesh.clone(), Rgb(200, 200, 200)) };
                let scene = Scene { meshes: vec![body], radius: 60.0, ..Default::default() };
                let picture = capturer.rgba(&scene, &cam, 600, 450).unwrap();
                picture.chunks(4).filter(|p| p[0] < 90).count()
            })
        };
        // The isometric view lies 54.74 degrees off the axis; the sides lean 54.77 and 50.2.
        let [guessed, known] = outlined(36.0, 25.42);
        assert!(guessed > 10 && known == 0, "nothing turns away: {guessed} pixels guessed, {known} drawn");
        let [guessed, known] = outlined(36.0, 30.0);
        assert!(guessed > 40 && known == guessed, "the far side turns away: {guessed} pixels guessed, {known} drawn");
    }

    /// A face with a colour of its own is drawn in that colour, and takes its body's opacity:
    /// painting one face does not make the body solid again.
    #[test]
    fn a_painted_face_keeps_its_bodys_opacity() {
        let mesh = SceneMesh {
            mesh: sheet(),
            color: Rgb(200, 30, 30),
            face_colors: vec![(0, Rgb(0, 255, 0), None)],
            finish: None,
            turns: Vec::new(),
            cones: Vec::new(),
            opacity: 0.5,
            shown: 1.0,
            closed: true,
            hatch: Default::default(),
            values: None,
            motion_slot: 0,
        };
        let sc = scene_geometry(&Scene { meshes: vec![mesh], ..Default::default() }, Vec3::ZERO);
        assert_eq!(sc.tris.len(), 0);
        assert_eq!(color(&sc, &sc.glass), Some([0, 255, 0, 128]), "the face's own colour at the body's alpha");
    }

    #[test]
    fn a_capture_sequence_reuses_scene_and_moves_slotted_bodies() {
        let capturer = match Capturer::headless_single_sample(crate::test_env::policy()) {
            Ok(capturer) => capturer,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let capturer = Arc::new(capturer);
        let wide = Arc::new(Mesh {
            positions: vec![Vec3::new(-1.0, 0.0, -0.5), Vec3::new(0.2, 0.0, -0.5), Vec3::new(-0.4, 0.0, 0.6)],
            ..(*sheet()).clone()
        });
        let shift = Vec3::new(0.6, 0.0, 0.3);
        let shifted = Arc::new(Mesh { positions: wide.positions.iter().map(|p| *p + shift).collect(), ..(*wide).clone() });
        let cam = Camera { distance: 6.0, ..Camera::default() };
        // At 1x supersampling, as sequence frames are drawn (a still is supersampled on hardware).
        let still = Scene { meshes: vec![SceneMesh::solid(shifted, Rgb(200, 30, 30))], supersample: Some(1), ..Default::default() };
        let expected = capturer.rgba(&still, &cam, 64, 64).unwrap();
        let mut base_mesh = SceneMesh::solid(wide, Rgb(200, 30, 30));
        base_mesh.motion_slot = 1;
        let base_scene = Scene { meshes: vec![base_mesh], ..Default::default() };
        let mut seq = capturer.begin_sequence(&base_scene, 64, 64).unwrap();
        let frame0 = seq.render(&cam, &[]).unwrap();
        let rows: crate::view::MotionRows = [[1.0, 0.0, 0.0, shift.x as f32], [0.0, 1.0, 0.0, shift.y as f32], [0.0, 0.0, 1.0, shift.z as f32]];
        let frame1 = seq.render(&cam, &[(1, rows)]).unwrap();
        assert_ne!(frame0, frame1);
        let differ = expected.chunks(4).zip(frame1.chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8)).count();
        assert!(differ <= 4, "{differ} pixels differ from single-frame shifted mesh");
        drop(seq);
        let state = capturer.state.lock().unwrap();
        assert!(state.active_sequences.is_empty());
        assert_eq!(state.gpu.as_ref().unwrap().renderer.uploads().geometry, 0);
    }

    #[test]
    fn sequence_views_survive_interleaved_still_and_second_sequence() {
        let capturer = match Capturer::headless_single_sample(crate::test_env::policy()) {
            Ok(capturer) => capturer,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let capturer = Arc::new(capturer);
        let cam = Camera { distance: 6.0, ..Camera::default() };
        let scene_a = Scene { meshes: vec![SceneMesh::solid(sheet(), Rgb(220, 30, 30))], ..Default::default() };
        let shifted = Arc::new(Mesh { positions: sheet().positions.iter().map(|p| *p + Vec3::new(0.8, 0.0, 0.0)).collect(), ..(*sheet()).clone() });
        let scene_b = Scene { meshes: vec![SceneMesh::solid(shifted, Rgb(30, 220, 30))], ..Default::default() };
        let empty = Scene::default();

        let mut seq_a = capturer.begin_sequence(&scene_a, 64, 64).unwrap();
        let a_first = seq_a.render(&cam, &[]).unwrap();
        // A still picture in between must not evict seq_a's retained view.
        let still = capturer.rgba(&empty, &cam, 64, 64).unwrap();
        assert_ne!(a_first, still);
        let a_after_still = seq_a.render(&cam, &[]).unwrap();
        assert_eq!(a_first, a_after_still);

        // Interleaving a second sequence B must keep A's and B's retained models distinct.
        let mut seq_b = capturer.begin_sequence(&scene_b, 64, 64).unwrap();
        let b_frame = seq_b.render(&cam, &[]).unwrap();
        assert_ne!(a_first, b_frame);
        let a_after_b = seq_a.render(&cam, &[]).unwrap();
        assert_eq!(a_first, a_after_b);
    }

    #[test]
    fn a_small_hole_far_from_the_origin_matches_the_origin_picture() {
        let capturer = match Capturer::headless_single_sample(crate::test_env::policy()) {
            Ok(capturer) => capturer,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let build_hole_plate = |offset: Vec3| {
            let (mut positions, mut normals, mut triangles, mut tri_face) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            let (n, r, cx, cy, z) = (24usize, 0.05_f64, 0.2_f64, 0.2_f64, 0.25_f64);
            let outer = |a: f64| {
                let (c, s) = (a.cos(), a.sin());
                let t = [((0.6 - cx) / c).max(0.0), ((0.0 - cx) / c).max(0.0), ((0.4 - cy) / s).max(0.0), ((0.0 - cy) / s).max(0.0)]
                    .into_iter()
                    .filter(|t| *t > 1e-12)
                    .fold(f64::INFINITY, f64::min);
                Vec3::new(cx + t * c, cy + t * s, z)
            };
            // Top annular ring around the 0.05 mm radius hole and cylindrical inner wall.
            for k in 0..n {
                let a0 = k as f64 * std::f64::consts::TAU / n as f64;
                let a1 = (k + 1) as f64 * std::f64::consts::TAU / n as f64;
                let (i0, i1) = (Vec3::new(cx + r * a0.cos(), cy + r * a0.sin(), z), Vec3::new(cx + r * a1.cos(), cy + r * a1.sin(), z));
                let (o0, o1) = (outer(a0), outer(a1));
                let base = positions.len() as u32;
                positions.extend([i0 + offset, o0 + offset, o1 + offset, i1 + offset]);
                normals.extend([Vec3::Z; 4]);
                triangles.extend([[base, base + 1, base + 2], [base, base + 2, base + 3]]);
                tri_face.extend([0, 0]);
                let wbase = positions.len() as u32;
                let (w0, w1) = (Vec3::new(i0.x, i0.y, 0.1), Vec3::new(i1.x, i1.y, 0.1));
                let (n0, n1) = (Vec3::new(-a0.cos(), -a0.sin(), 0.0), Vec3::new(-a1.cos(), -a1.sin(), 0.0));
                positions.extend([i0 + offset, i1 + offset, w1 + offset, w0 + offset]);
                normals.extend([n0, n1, n1, n0]);
                triangles.extend([[wbase, wbase + 1, wbase + 2], [wbase, wbase + 2, wbase + 3]]);
                tri_face.extend([1, 1]);
            }
            let ring: Vec<Vec3> = (0..=n)
                .map(|k| {
                    let a = k as f64 * std::f64::consts::TAU / n as f64;
                    Vec3::new(cx + r * a.cos(), cy + r * a.sin(), z) + offset
                })
                .collect();
            Scene {
                meshes: vec![SceneMesh::solid(Arc::new(Mesh { positions, normals, triangles, tri_face, ..Default::default() }), Rgb(160, 170, 182))],
                lines: vec![solidcraft_viewport::SceneLine {
                    points: ring,
                    color: Rgb(30, 34, 40),
                    alpha: 1.0,
                    width: 1.3,
                    on_top: false,
                    motion_slot: 0,
                    sides: None,
                }],
                radius: 0.5,
                supersample: Some(1),
                ..Default::default()
            }
        };
        let render = |offset: Vec3| {
            let cam = Camera { target: offset + Vec3::new(0.3, 0.2, 0.125), yaw: -0.8, pitch: 0.7, distance: 1.6, ..Default::default() };
            capturer.rgba(&build_hole_plate(offset), &cam, 256, 160).unwrap()
        };
        let origin = render(Vec3::ZERO);
        for offset in [Vec3::new(100_000.0, 0.0, 0.0), Vec3::new(100_000.0, -200_000.0, 50_000.0)] {
            let far = render(offset);
            let differ = origin.chunks(4).zip(far.chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8)).count();
            assert!(differ <= 4, "{offset:?}: {differ} pixels differ from origin");
        }
    }

    #[test]
    fn a_far_capture_sequence_matches_the_origin_sequence_with_motion() {
        let capturer = match Capturer::headless_single_sample(crate::test_env::policy()) {
            Ok(capturer) => capturer,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let capturer = Arc::new(capturer);
        let far = Vec3::new(100_000.0, -200_000.0, 50_000.0);
        let shift = Vec3::new(0.15, 0.0, 0.05);
        let make = |offset: Vec3| {
            let tri = Arc::new(Mesh {
                positions: vec![offset + Vec3::new(0.0, 0.0, 0.0), offset + Vec3::new(0.3, 0.0, 0.0), offset + Vec3::new(0.15, 0.0, 0.25)],
                ..(*sheet()).clone()
            });
            let mut m = SceneMesh::solid(tri, Rgb(200, 30, 30));
            m.motion_slot = 1;
            Scene { meshes: vec![m], radius: 0.5, ..Default::default() }
        };
        let rows: crate::view::MotionRows = [[1.0, 0.0, 0.0, shift.x as f32], [0.0, 1.0, 0.0, shift.y as f32], [0.0, 0.0, 1.0, shift.z as f32]];
        let cam0 = Camera { target: Vec3::new(0.15, 0.0, 0.125), distance: 1.6, ..Default::default() };
        let cam1 = Camera { target: far + Vec3::new(0.15, 0.0, 0.125), distance: 1.6, ..Default::default() };
        let mut s0 = capturer.begin_sequence(&make(Vec3::ZERO), 64, 64).unwrap();
        let mut s1 = capturer.begin_sequence(&make(far), 64, 64).unwrap();
        let p0 = s0.render(&cam0, &[(1, rows)]).unwrap();
        let p1 = s1.render(&cam1, &[(1, rows)]).unwrap();
        let differ = p0.chunks(4).zip(p1.chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8)).count();
        assert!(differ <= 4, "{differ} pixels differ from origin sequence");
    }
}
