//! Native progressive product rendering. Software BVH traversal needs no ray-query
//! features. Small measured quanta adapt to the device, then check cancellation.
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel_api::Vec3;
#[cfg(test)]
use solidcraft_render::job::ToneMap;
use solidcraft_render::{
    Availability, ExecutorDescriptor, ExecutorId, ProductScene, RenderFeature, RenderFormat, RenderMode, RenderOperation, RenderProfile,
    ScratchLayout,
    job::{
        Admission, CancelToken, ErrorCode, GPU_PATH_LIMITS, ImageExecutor, ImageHost, ImageRequest, ImageWork, JobError, JobOptions,
        MAX_GPU_PATH_BODIES, MAX_GPU_PATH_TRIANGLES, Phase, PngTask, Progress, Result, TaskPoll, admit_geometry_with_limits,
    },
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

mod adaptive;
mod denoise;
mod dispatch;
mod display_resolve;
mod image_pages;
mod media_hierarchy;
mod photons;
mod scene;
#[cfg(test)]
mod tests;
pub(crate) mod textures;
// Opaque producers specialize away dielectric traversal and use a single
// unused medium slot. Optical producers share the sixteen-medium shader.
macro_rules! path_shader {
    ($capacity:literal) => {
        concat!(
            "const MEDIUM_CAPACITY: u32 = ",
            $capacity,
            "u;\n",
            include_str!("path.wgsl"),
            "\n",
            include_str!("metal_energy.wgsl"),
            "\n",
            include_str!("shadows.wgsl"),
            "\n",
            include_str!("textures.wgsl"),
            "\n",
            include_str!("volume.wgsl"),
            "\n",
            include_str!("aging.wgsl"),
            "\n",
            include_str!("flakes.wgsl"),
            "\n",
            include_str!("punctual.wgsl"),
            "\n",
            include_str!("glass.wgsl"),
            "\n",
            include_str!("glass_lighting.wgsl"),
            "\n",
            include_str!("photons_disabled.wgsl")
        )
    };
}
const SHADER: &str = path_shader!(16);
const SINGLE_MEDIUM_SHADER: &str = path_shader!(1);
const MAX_TRIANGLES: u64 = MAX_GPU_PATH_TRIANGLES;
const PATH_WORKGROUP_SIZE: u32 = 32;
/// Most whole samples one submission carries when nothing is published between them.
const MAX_BATCH_SAMPLES: u32 = 8;
const SCENE_PIPELINE_CACHE_SLOTS: usize = 2;
const CLAMPED_PIPELINE_CACHE_SLOTS: usize = SCENE_PIPELINE_CACHE_SLOTS + 1;
// The paint flake table follows the aging layers.
const PARAMETER_BYTES: usize = 2096 + scene::FLAKE_PARAMETER_BYTES;
// Five vec4s per source; exact device+upload growth is additional to v2's budget.
const PUNCTUAL_PARAMETER_BYTES: u64 = 8 * 80;
// Eight inline 32-byte hard directions: device uniform plus host upload bytes.
const DIRECTIONAL_PARAMETER_BYTES: u64 = 8 * 32;
// Eight u32 words: count low, pixel, bounce, sample, code, count high, first-writer flag, spare.
const FAILURE_BYTES: u64 = 56;
// Original medium words0..7 remain unchanged; three low/high punctual counters
// occupy words8..13. Both device storage and complete-pass readback are prepaid.
const PUNCTUAL_COUNTER_BYTES: u64 = 24;
// A path that cannot classify its glass medium ends there. Isolated paths at the
// limits of f32 geometry are tolerated and logged; more than this fraction of all
// paths (any systematic error such as an ambiguous boundary origin) fails the job.
const FAILURE_FRACTION: f64 = 1e-6;
const TIMEOUT: Duration = Duration::from_secs(30);
/// Below this many uploaded bytes `make_resident` does not wait for the device.
const UPLOAD_WAIT_BYTES: u64 = 64 * 1024;
// Software Vulkan drivers can compile a pipeline at its first dispatch, which on a cold
// shader cache exceeds the per-dispatch hang timeout. Setup dispatches once with no work
// and allows this longer wait, so jobs keep the short one.
const SETUP_TIMEOUT: Duration = Duration::from_secs(600);

fn gpu(e: impl std::fmt::Display) -> JobError {
    JobError::new(ErrorCode::HostUnavailable, e.to_string())
}

fn scopes(device: &wgpu::Device) -> [wgpu::ErrorScopeGuard; 3] {
    [wgpu::ErrorFilter::Validation, wgpu::ErrorFilter::OutOfMemory, wgpu::ErrorFilter::Internal].map(|f| device.push_error_scope(f))
}
fn checked(scopes: [wgpu::ErrorScopeGuard; 3]) -> Result<()> {
    let errors: Vec<_> = scopes.into_iter().rev().filter_map(|scope| pollster::block_on(scope.pop())).collect();
    solidcraft_viewport_gpu::preferred_error(errors).map_or(Ok(()), |e| Err(gpu(solidcraft_viewport_gpu::describe_error(&e))))
}

/// Drain every scope, in reverse order, even when resource creation returns an error.
/// The ordinary cancellation/error path must not drop an array of guards forwards.
fn checked_creation<T>(device: &wgpu::Device, create: impl FnOnce() -> Result<T>) -> Result<T> {
    let error_scopes = scopes(device);
    let result = create();
    checked(error_scopes)?;
    result
}

/// Open and validate a native device before advertising the executor. Failure leaves the
/// caller's CPU host usable. Respects SOLIDCRAFT_GPU, including the software adapter policy.
pub fn host() -> Result<ImageHost> {
    let (adapter, device, queue) = open_headless()?;
    log::info!("gpu-path adapter: {} ({:?})", adapter.get_info().name, adapter.get_info().device_type);
    // A headless one-shot process pays for the program a job needs, not for every one it might.
    ImageHost::with_executor(Arc::new(Executor::build(device, queue, false)?))
}

/// Open an independent job device on the viewport's selected adapter. In particular,
/// software fallback and safe mode must not rediscover a failing hardware driver.
/// An explicit incompatible SOLIDCRAFT_GPU policy leaves this executor unavailable.
/// The path tracer runs on Vulkan, Metal on macOS, or D3D12 with DXC on Windows. On Windows it must keep the viewport's
/// backend: opening Vulkan drivers that startup avoided can crash inside native driver code.
/// Elsewhere a viewport on another backend is reopened on the same GPU through one of them.
/// Without a usable adapter the executor is unavailable; CPU image methods remain usable.
pub fn host_on_adapter(adapter: &wgpu::Adapter) -> Result<ImageHost> {
    let policy = crate::env::policy().map_err(gpu)?;
    let info = adapter.get_info();
    let allowed = viewport_path_backends(info.backend, info.device_type, cfg!(target_os = "windows"));
    let path_backends = solidcraft_viewport_gpu::select::path_backends();
    let dx12_dxc_allowed = dx12_dxc_path_allowed(
        info.backend,
        info.device_type,
        cfg!(target_os = "windows"),
        !matches!(solidcraft_viewport_gpu::dx12_compiler(), wgpu::Dx12Compiler::Fxc),
    );
    if !allowed.intersects(path_backends) && !dx12_dxc_allowed {
        if cfg!(target_os = "windows") {
            return Err(gpu(format!(
                "GPU path tracing needs a Vulkan session on Windows; the window uses {:?}. Select Vulkan in Preferences > Graphics > Graphics API and restart SolidCraft, or select a CPU image method",
                info.backend
            )));
        }
        return Err(gpu(format!("{VULKAN_ONLY}; the viewport uses {:?}", info.backend)));
    }
    if !policy.admits(solidcraft_viewport_gpu::select::tier_of(info.device_type)) {
        return Err(gpu(format!("viewport adapter does not satisfy SOLIDCRAFT_GPU={}", policy.name())));
    }
    if dx12_dxc_allowed {
        let (device, queue) = open_device(adapter)?;
        log::info!("gpu-path viewport GPU: {} (native DX12/DXC compute)", info.name);
        return ImageHost::with_executor(Arc::new(Executor::new(device, queue)?));
    }
    if !matches!(info.backend, wgpu::Backend::Vulkan | wgpu::Backend::Metal) {
        let (picked, _) = solidcraft_viewport_gpu::select::pick_path(policy, |i| i.vendor == info.vendor && i.device == info.device)
            .ok_or_else(|| gpu(format!("{VULKAN_ONLY}; the viewport uses {:?}", info.backend)))?;
        let (device, queue) = open_device(&picked)?;
        log::info!("gpu-path viewport GPU: {} through Vulkan or Metal", info.name);
        return ImageHost::with_executor(Arc::new(Executor::new(device, queue)?));
    }
    let (device, queue) = open_device(adapter)?;
    log::info!("gpu-path viewport adapter: {} ({:?})", info.name, info.device_type);
    ImageHost::with_executor(Arc::new(Executor::new(device, queue)?))
}

// On Windows, hardware D3D12 adapters can run native DXC compute without probing Vulkan;
// software fallback, FXC-only D3D12, and GL keep the viewport's backend so no other driver loads.
const VULKAN_ONLY: &str = "the GPU path tracer requires a Vulkan driver (Metal on macOS); select a CPU image method when none is available";

fn dx12_dxc_path_allowed(backend: wgpu::Backend, device_type: wgpu::DeviceType, windows: bool, has_dxc: bool) -> bool {
    windows && backend == wgpu::Backend::Dx12 && device_type != wgpu::DeviceType::Cpu && has_dxc
}

/// Backends a viewport's path device may open, before any driver is loaded.
fn viewport_path_backends(backend: wgpu::Backend, _device_type: wgpu::DeviceType, windows: bool) -> wgpu::Backends {
    if windows { wgpu::Backends::from(backend) } else { solidcraft_viewport_gpu::select::path_backends() }
}

// Path resources need six storage buffers (geometry, BVH, accumulation, HDRI,
// textures, medium-failure counts). Request that limit only on this independent path device: raster and
// tessellation keep their existing four-buffer downlevel requirement.
const PATH_STORAGE_BUFFERS: u32 = 6;
fn device_limits(supported: wgpu::Limits) -> Result<wgpu::Limits> {
    if supported.max_storage_buffers_per_shader_stage < PATH_STORAGE_BUFFERS {
        return Err(gpu("gpu-path requires six storage buffers per shader stage"));
    }
    // Query first: never request unsupported storage or buffer sizes. The
    // finite host budget bounds each request without an artificial 1 GiB cap that
    // would reject otherwise admitted 8K guides or X2 accumulation buffers.
    let storage = supported.max_storage_buffer_binding_size.min(GPU_PATH_LIMITS.max_scratch_bytes);
    let buffer = supported.max_buffer_size.min(GPU_PATH_LIMITS.max_scratch_bytes);
    let optional_photon_buffers = supported.max_storage_buffers_per_shader_stage.min(7);
    let mut limits = wgpu::Limits::downlevel_defaults().using_resolution(supported);
    limits.max_storage_buffer_binding_size = storage.min(buffer);
    limits.max_buffer_size = buffer;
    limits.max_storage_buffers_per_shader_stage = optional_photon_buffers;
    Ok(limits)
}
fn open_device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue)> {
    let required_limits = device_limits(adapter.limits())?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("solidcraft progressive path"),
        required_features: solidcraft_viewport_gpu::depth_features(adapter),
        required_limits,
        ..Default::default()
    }))
    .map_err(gpu)
}
fn open_headless() -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let policy = crate::env::policy().map_err(gpu)?;
    let (adapter, _) = solidcraft_viewport_gpu::select::pick_path(policy, |_| true)
        .ok_or_else(|| gpu(format!("{VULKAN_ONLY}; no Vulkan or Metal adapter satisfies SOLIDCRAFT_GPU={}", policy.name())))?;
    let (device, queue) = open_device(&adapter)?;
    Ok((adapter, device, queue))
}

#[derive(Clone)]
struct PreparedScene {
    triangles: wgpu::Buffer,
    nodes: wgpu::Buffer,
    root_node: [u8; 32],
    epsilon: f32,
    active_glass_model: bool,
    photon_guide: Option<[f32; 4]>,
    photon_bounds: Option<[f32; 6]>,
    flakes: Vec<u8>,
}

struct Context {
    healthy: Arc<AtomicBool>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    // Plain opaque and unmapped glass are ready before the host is published.
    // The mapped program is prepared lazily in the remaining slot.
    scene_pipelines: [std::sync::OnceLock<wgpu::ComputePipeline>; SCENE_PIPELINE_CACHE_SLOTS],
    // The same three programs with the indirect clamp compiled in, each built and warmed by the
    // first job that asks for it. Jobs without a clamp never compile or use them.
    clamped_pipelines: [std::sync::OnceLock<wgpu::ComputePipeline>; CLAMPED_PIPELINE_CACHE_SLOTS],
    // Built and warmed by the first denoised job, then shared by later ones.
    denoise: std::sync::OnceLock<denoise::Pipelines>,
    // Only authored caustics compile/retain the seven-storage-buffer variant.
    photons: std::sync::OnceLock<photons::Pipelines>,
    // Optical hard-light connections are specialized away in the legacy program.
    glass: std::sync::OnceLock<GlassPipelines>,
    photon_glass: std::sync::OnceLock<GlassPipelines>,
    // Built by the first live-viewport preview that the GPU display resolve can produce.
    display_resolve: std::sync::OnceLock<display_resolve::Pipeline>,
    // The same two with the indirect clamp compiled in, built by the first clamped job needing one.
    clamped_glass: std::sync::OnceLock<GlassPipelines>,
    clamped_photon_glass: std::sync::OnceLock<GlassPipelines>,
    // Single-entry immutable geometry + BVH preparation cache, evicted on mismatch, error, or device loss.
    scene_cache: Arc<std::sync::Mutex<scene::PreparedSceneCache<PreparedScene>>>,
    // Single-entry device-resident texture pack and environment table, keyed by content identity
    // (see `textures::cache_key`, `EnvironmentKey`), evicted together with the scene.
    resource_cache: Arc<std::sync::Mutex<ResourceCache>>,
    // Digests and vertex boxes of the meshes seen by this device, keyed by `Arc<Mesh>` identity.
    mesh_memo: scene::MeshMemo,
    // The last preferred frame (scene key and texture key, both carrying its origin) whose
    // preparation was refused, so a restart over the same scene goes straight to the camera
    // target instead of failing in the centre again (see `Context::make_resident_in_frame`).
    refused_frame: std::sync::Mutex<Option<FrameKey>>,
    // Test-only: these oracles build rays or points by hand in the camera.target frame.
    #[cfg(test)]
    rebase_on_camera_target: AtomicBool,
    layout: wgpu::BindGroupLayout,
    // Device-level warm start of the work quanta (see `dispatch::Warm`).
    warm: dispatch::Warm,
    // The film and denoiser buffers of the last finished job, for the next one of the same shape.
    film_pool: std::sync::Mutex<FilmPool>,
}

/// A prepared frame: the scene key and the texture key, both carrying the rebase origin.
type FrameKey = (scene::PreparedKey, Option<[u8; 32]>);

/// Retained GPU film storage is bounded: a job whose buffers exceed this many bytes in total
/// leaves nothing behind, so a one-off large image never pins its working set.
const FILM_POOL_LIMIT_BYTES: u64 = 1 << 30;

/// What a job's film buffers depend on besides their byte sizes: a different shape frees the pool.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
struct FilmShape {
    width: u32,
    height: u32,
    filter: bool,
    adaptive: bool,
}

/// One GPU-private film buffer with the (size, usage) it is pooled under.
#[derive(Clone)]
struct FilmEntry {
    size: u64,
    usage: wgpu::BufferUsages,
    buffer: wgpu::Buffer,
}

/// Only the buffers of the last job that ended: the next job takes every entry out (so two jobs
/// never hold the same buffer), and gives its own back when its `Task` is dropped.
#[derive(Default)]
struct FilmPool {
    shape: FilmShape,
    entries: Vec<FilmEntry>,
}

/// The film buffers one job draws from the pool or creates. A buffer taken from the pool holds
/// the previous job's contents: [`FilmLease::zero`] clears it in the queue before any work of this
/// job (a fresh buffer is zero already). The queue runs submissions in order, so work of a job
/// that was cancelled while still draining finishes before the clear.
#[derive(Default)]
struct FilmLease {
    spare: Vec<FilmEntry>,
    reused: Vec<wgpu::Buffer>,
    lent: Vec<FilmEntry>,
}
impl FilmLease {
    fn take(&mut self, device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        let buffer = if let Some(index) = self.spare.iter().position(|entry| entry.size == size && entry.usage == usage) {
            let entry = self.spare.swap_remove(index);
            self.reused.push(entry.buffer.clone());
            entry.buffer
        } else {
            // A size that is not in the pool: the shape changed, so what is left is not coming back.
            self.spare.clear();
            device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false })
        };
        self.lent.push(FilmEntry { size, usage, buffer: buffer.clone() });
        buffer
    }
    /// Submit the clears of the reused buffers, ahead of everything this job submits next.
    fn zero(&mut self, context: &Context) -> Result<()> {
        self.spare.clear();
        if self.reused.is_empty() {
            return Ok(());
        }
        let mut encoder = context.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("path film clear") });
        for buffer in self.reused.drain(..) {
            encoder.clear_buffer(&buffer, 0, None);
        }
        context.queue.submit([encoder.finish()]);
        Ok(())
    }
}

/// Identity of a prepared environment table: it depends on the decoded source only, never on
/// rotation or intensity (those travel in the parameter uniform).
#[derive(Clone, PartialEq, Eq)]
struct EnvironmentKey {
    source_sha256: String,
    kind: &'static str,
    width: u32,
    height: u32,
}
impl EnvironmentKey {
    fn of(source: &solidcraft_render::lighting::environment::EnvironmentSource) -> Self {
        let info = source.info();
        Self { source_sha256: info.source_sha256.clone(), kind: info.kind, width: info.width, height: info.height }
    }
}

#[derive(Default)]
struct ResourceCache {
    textures: Option<([u8; 32], wgpu::Buffer)>,
    /// The table and the source's luminance integral before the intensity scale.
    environment: Option<(EnvironmentKey, wgpu::Buffer, f64)>,
}

/// Device-resident inputs of one job, found in the caches or built and uploaded by
/// [`Context::make_resident`]. Dropping it leaves them cached for the next job.
struct Resident {
    scene: PreparedScene,
    scene_cache_hit: bool,
    textures: wgpu::Buffer,
    environment: wgpu::Buffer,
    /// Luminance integral of the HDR source, before the intensity scale.
    environment_integral: f64,
    /// Bytes this call sent to the device: geometry + BVH, textures, environment (a placeholder when absent).
    uploaded: [u64; 3],
    bvh_ms: f64,
    upload_ms: f64,
}
impl Context {
    fn clear_scene_cache(&self) {
        let evicted = self.scene_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        let resources = std::mem::take(&mut *self.resource_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        let film = std::mem::take(&mut *self.film_pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        drop((evicted, resources, film));
    }
    /// The pooled film buffers when the job has the pool's shape; otherwise they are freed here,
    /// before the job allocates anything.
    fn lease_film(&self, shape: FilmShape) -> FilmLease {
        let pool = std::mem::take(&mut *self.film_pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        let spare = if pool.shape == shape && self.healthy.load(Ordering::Acquire) { pool.entries } else { Vec::new() };
        FilmLease { spare, reused: Vec::new(), lent: Vec::new() }
    }
    /// Keep a finished job's film buffers for the next one, unless the device failed or they are
    /// too large to leave allocated.
    fn return_film(&self, shape: FilmShape, entries: Vec<FilmEntry>) {
        let bytes: u64 = entries.iter().map(|entry| entry.size).sum();
        let keep = bytes <= FILM_POOL_LIMIT_BYTES && self.healthy.load(Ordering::Acquire);
        let kept = FilmPool { shape, entries: if keep { entries } else { Vec::new() } };
        let previous = std::mem::replace(&mut *self.film_pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner), kept);
        drop(previous);
    }
    fn lookup_or_evict_prepared_scene(&self, key: &scene::PreparedKey) -> Option<PreparedScene> {
        if !self.healthy.load(Ordering::Acquire) {
            self.clear_scene_cache();
            return None;
        }
        let (hit, evicted) = self.scene_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).lookup_or_take_mismatch(key);
        drop(evicted);
        hit
    }
    fn store_prepared_scene(&self, key: scene::PreparedKey, prepared: PreparedScene) {
        if !self.healthy.load(Ordering::Acquire) {
            self.clear_scene_cache();
            return;
        }
        let evicted = self.scene_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).replace(key, prepared);
        drop(evicted);
        if !self.healthy.load(Ordering::Acquire) {
            self.clear_scene_cache();
        }
    }
    /// The origins this job may rebase on, in the order they are tried (see `scene::rebase_origins`).
    fn rebase_origins(&self, scene: &ProductScene, camera_target: Vec3, pixel_mm: f64) -> Vec<Vec3> {
        #[cfg(test)]
        if self.rebase_on_camera_target.load(Ordering::Relaxed) {
            return vec![camera_target];
        }
        scene::rebase_origins(scene, camera_target, pixel_mm, &self.mesh_memo)
    }
    /// Pick the frame and make everything the job reads resident in it (see `make_resident`).
    /// The origins of `rebase_origins` are tried in order and the first whose origin checks,
    /// preparation and punctual certificates all pass is used: the scene centre (or its grid
    /// point) when the scene can be prepared there, otherwise the camera target, the frame every
    /// job used before. Only the last frame's refusal is returned. Admission, `validate_prepared`
    /// and `Task::new` all go through the same order, so they agree on the frame. The origin used
    /// is part of both cache keys, so what was prepared in one frame never serves the other.
    fn make_resident_in_frame(
        &self,
        scene: &ProductScene,
        request: &ImageRequest,
        options: JobOptions,
        pixel_mm: f64,
        cancel: &CancelToken,
    ) -> Result<(Vec3, Resident)> {
        let origins = self.rebase_origins(scene, request.camera.target, pixel_mm);
        for (index, origin) in origins.iter().copied().enumerate() {
            let fallback = index + 1 < origins.len();
            match self.make_resident_at(scene, request, options, origin, fallback, cancel) {
                Ok(Some(resident)) => return Ok((origin, resident)),
                Ok(None) => {}
                Err(error) if fallback && frame_dependent(&error) => {}
                Err(error) => return Err(error),
            }
        }
        Err(gpu("no rebase origin left to prepare the scene in"))
    }
    /// One frame of `make_resident_in_frame`. `None` when `fallback` (another frame follows) and
    /// this frame was already refused for the same scene and textures.
    fn make_resident_at(
        &self,
        scene: &ProductScene,
        request: &ImageRequest,
        options: JobOptions,
        origin: Vec3,
        fallback: bool,
        cancel: &CancelToken,
    ) -> Result<Option<Resident>> {
        check_origin(options, origin)?;
        let key = scene::PreparedKey::with_memo(scene, origin, options.nested_media, cancel, &self.mesh_memo)?;
        let frame = (key, request.textures.as_deref().map(|resources| textures::cache_key(resources, scene.meshes.len(), origin)));
        if fallback && *self.refused_frame.lock().unwrap_or_else(std::sync::PoisonError::into_inner) == Some(frame) {
            return Ok(None);
        }
        let attempt = self.make_resident(scene, request, options, origin, key, cancel).and_then(|resident| {
            photons::validate_punctual_origins(scene, origin, options, resident.scene.epsilon, cancel)?;
            Ok(resident)
        });
        if let Err(error) = &attempt
            && fallback
            && frame_dependent(error)
        {
            *self.refused_frame.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(frame);
        }
        attempt.map(Some)
    }
    fn lookup_textures(&self, key: &[u8; 32]) -> Option<wgpu::Buffer> {
        if !self.healthy.load(Ordering::Acquire) {
            self.clear_scene_cache();
            return None;
        }
        let guard = self.resource_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.textures.as_ref().filter(|(cached, _)| cached == key).map(|(_, buffer)| buffer.clone())
    }
    fn lookup_environment(&self, key: &EnvironmentKey) -> Option<(wgpu::Buffer, f64)> {
        if !self.healthy.load(Ordering::Acquire) {
            self.clear_scene_cache();
            return None;
        }
        let guard = self.resource_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.environment.as_ref().filter(|(cached, ..)| cached == key).map(|(_, buffer, integral)| (buffer.clone(), *integral))
    }
    /// Find or build, and upload, everything a job reads that does not depend on the camera or
    /// the exposure: the geometry + BVH, the texture pack and the environment table. Each lives in
    /// a single-entry device cache keyed by content identity, so a repeat (a camera move, or the
    /// job that follows its own validation) prepares and uploads nothing. All fallible CPU
    /// preparation happens before any GPU error scope opens.
    fn make_resident(
        &self,
        scene: &ProductScene,
        request: &ImageRequest,
        options: JobOptions,
        origin: Vec3,
        key: scene::PreparedKey,
        cancel: &CancelToken,
    ) -> Result<Resident> {
        let start = Instant::now();
        let texture_key = request.textures.as_deref().map(|resources| textures::cache_key(resources, scene.meshes.len(), origin));
        let cached_textures = texture_key.as_ref().and_then(|key| self.lookup_textures(key));
        let texture_bytes =
            if cached_textures.is_some() { Vec::new() } else { textures::flatten(request.textures.as_deref(), scene.meshes.len(), origin, cancel)? };
        let cached_scene = self.lookup_or_evict_prepared_scene(&key);
        let fresh_upload = if cached_scene.is_some() {
            None
        } else {
            let upload = scene::flatten_with_media(scene, origin, cancel, options.nested_media)?;
            let flakes = scene::flake_parameters(&upload.flakes, origin)?;
            let root_node: [u8; 32] =
                upload.nodes.get(..32).and_then(|bytes| bytes.try_into().ok()).ok_or_else(|| gpu("prepared BVH is missing its root node"))?;
            Some((upload, flakes, root_node))
        };
        let environment_key = request.environment.as_deref().map(EnvironmentKey::of);
        let cached_environment = environment_key.as_ref().and_then(|key| self.lookup_environment(key));
        let (environment_bytes, environment_integral) = match &cached_environment {
            Some((_, integral)) => (Vec::new(), *integral),
            None => prepare_environment(request, cancel)?,
        };
        let bvh_ms = start.elapsed().as_secs_f64() * 1000.0;
        cancel.check()?;
        let uploading = Instant::now();
        let device = &self.device;
        let created = checked_creation(device, || {
            let make = |label, bytes: &[u8]| solidcraft_viewport_gpu::buffer_init(device, label, bytes, wgpu::BufferUsages::STORAGE).map_err(gpu);
            let environment = match &cached_environment {
                Some((buffer, _)) => buffer.clone(),
                None => make("path environment", &environment_bytes)?,
            };
            let textures = match &cached_textures {
                Some(buffer) => buffer.clone(),
                None => make("path opaque textures", &texture_bytes)?,
            };
            let scene = match (&cached_scene, &fresh_upload) {
                (Some(prepared), _) => prepared.clone(),
                (None, Some((upload, flakes, root_node))) => PreparedScene {
                    flakes: flakes.clone(),
                    triangles: make("path triangles", &upload.geometry)?,
                    nodes: make("path BVH", &upload.nodes)?,
                    root_node: *root_node,
                    epsilon: upload.epsilon,
                    active_glass_model: upload.active_glass_model,
                    photon_guide: upload.photon_guide,
                    photon_bounds: upload.photon_bounds,
                },
                (None, None) => return Err(gpu("missing prepared scene upload")),
            };
            Ok((environment, textures, scene))
        });
        let (environment, textures, prepared) = match created {
            Ok(resources) => resources,
            Err(error) => {
                self.clear_scene_cache();
                return Err(error);
            }
        };
        let geometry_bytes = fresh_upload.as_ref().map_or(0, |(upload, ..)| (upload.geometry.len() + upload.nodes.len()) as u64);
        let uploaded = [geometry_bytes, texture_bytes.len() as u64, environment_bytes.len() as u64];
        // A real upload is flushed and waited for here, so the first dispatch of the job is not timed
        // with it. Placeholders and cached resources leave nothing worth a round trip: their few bytes
        // go out with the job's own first submission.
        if uploaded.iter().sum::<u64>() > UPLOAD_WAIT_BYTES {
            let submission = self.queue.submit([]);
            self.wait(submission, TIMEOUT)?;
        }
        drop(fresh_upload);
        let scene_cache_hit = cached_scene.is_some();
        if !scene_cache_hit {
            self.store_prepared_scene(key, prepared.clone());
        }
        if self.healthy.load(Ordering::Acquire) {
            let mut cache = self.resource_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let (Some(key), None) = (texture_key, &cached_textures) {
                cache.textures = Some((key, textures.clone()));
            }
            if let (Some(key), None) = (environment_key, &cached_environment) {
                cache.environment = Some((key, environment.clone(), environment_integral));
            }
        }
        Ok(Resident {
            scene: prepared,
            scene_cache_hit,
            textures,
            environment,
            environment_integral,
            uploaded,
            bvh_ms,
            upload_ms: uploading.elapsed().as_secs_f64() * 1000.0,
        })
    }
    fn ensure_available(&self) -> Result<()> {
        if self.healthy.load(Ordering::Acquire) {
            Ok(())
        } else {
            self.clear_scene_cache();
            Err(JobError::new(
                ErrorCode::HostUnavailable,
                "GPU path device was lost or failed to complete work; restart the renderer before retrying",
            ))
        }
    }
    fn wait(&self, submission: wgpu::SubmissionIndex, timeout: Duration) -> Result<()> {
        let result = wait_device(&self.device, &self.healthy, submission, timeout);
        if result.is_err() {
            self.clear_scene_cache();
        }
        result
    }
    // A job with an indirect clamp (JobOptions::clamp_indirect) uses its scene's program with
    // the clamp compiled in; every other job keeps the programs without it.
    fn scene_pipeline_slot(&self, opaque: bool, maps: bool, clamp: bool) -> Option<&std::sync::OnceLock<wgpu::ComputePipeline>> {
        if clamp {
            return self.clamped_pipelines.get(clamped_pipeline_variant(opaque, maps));
        }
        scene_pipeline_variant(opaque, maps).and_then(|index| self.scene_pipelines.get(index))
    }
    #[cfg(test)]
    fn prepared_scene_pipeline(&self, opaque: bool, maps: bool, clamp: bool) -> Result<&wgpu::ComputePipeline> {
        if !clamp && scene_pipeline_variant(opaque, maps).is_none() {
            return Ok(&self.pipeline);
        }
        self.scene_pipeline_slot(opaque, maps, clamp).and_then(std::sync::OnceLock::get).ok_or_else(|| gpu("captured scene has no prepared pipeline"))
    }
    // A job cancelled while it waited for another compile returns before starting its own; a
    // compile that ran is warmed up and kept for the next job.
    fn prepare_scene_pipeline(&self, opaque: bool, maps: bool, clamp: bool, cancel: &CancelToken) -> Result<&wgpu::ComputePipeline> {
        self.ensure_available()?;
        if !clamp && scene_pipeline_variant(opaque, maps).is_none() {
            return Ok(&self.pipeline);
        }
        let slot = self.scene_pipeline_slot(opaque, maps, clamp).ok_or_else(|| gpu("scene pipeline variant exceeds its finite cache"))?;
        if let Some(pipeline) = slot.get() {
            return Ok(pipeline);
        }
        let _compiling = one_compile_at_a_time();
        if let Some(pipeline) = slot.get() {
            return Ok(pipeline);
        }
        cancel.check()?;
        let scopes = scopes(&self.device);
        // RADV's one-medium opaque specialization corrupts shading normals
        // after texture sampling (the mapped Lambertian plane loses its rim
        // light). Keep the qualified full producer for every textured scene.
        let specialize_opaque = opaque && !maps;
        let mut constants = vec![("OPAQUE_SCENE", f64::from(u8::from(specialize_opaque))), ("HAS_TEXTURES", f64::from(u8::from(maps)))];
        if clamp {
            constants.extend_from_slice(CLAMP_INDIRECT);
        }
        let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpu-path captured scene"),
            source: wgpu::ShaderSource::Wgsl(scene_shader(specialize_opaque).into()),
        });
        let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gpu-path captured scene"),
            bind_group_layouts: &[Some(&self.layout)],
            immediate_size: 0,
        });
        let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("gpu-path captured scene"),
            layout: Some(&layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
            cache: None,
        });
        checked(scopes)?;
        warm_up(&self.device, &self.queue, &pipeline, &placeholder_bind(&self.device, &self.layout, 7)?, &self.healthy)?;
        let _ = slot.set(pipeline);
        slot.get().ok_or_else(|| gpu("scene pipeline publication failed"))
    }
}

fn wait_device(device: &wgpu::Device, healthy: &AtomicBool, submission: wgpu::SubmissionIndex, timeout: Duration) -> Result<()> {
    if !healthy.load(Ordering::Acquire) {
        return Err(JobError::new(ErrorCode::HostUnavailable, "GPU path device is unavailable"));
    }
    if let Err(error) = device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(timeout) }) {
        healthy.store(false, Ordering::Release);
        return Err(JobError::new(ErrorCode::HostUnavailable, format!("GPU path completion failed; executor retired: {error}")));
    }
    if !healthy.load(Ordering::Acquire) {
        return Err(JobError::new(ErrorCode::HostUnavailable, "GPU path device was lost while completing work"));
    }
    Ok(())
}

struct Executor {
    context: Arc<Context>,
}
impl Executor {
    fn new(device: wgpu::Device, queue: wgpu::Queue) -> Result<Self> {
        Self::build(device, queue, true)
    }
    /// `with_glass_program`: also build the common non-opaque scene program before the host
    /// advertises readiness (the interactive window does, so its first glass image does not wait
    /// for a compile). Without it that program is built by the first job that needs it, exactly
    /// as the mapped and clamped variants are; an opaque scene never needs it (it runs the
    /// specialised program built here), and a cold driver cache makes it the larger compile.
    fn build(device: wgpu::Device, queue: wgpu::Queue, with_glass_program: bool) -> Result<Self> {
        device_limits(device.limits())?;
        let healthy = Arc::new(AtomicBool::new(true));
        let scene_cache = Arc::new(std::sync::Mutex::new(scene::PreparedSceneCache::<PreparedScene>::default()));
        let resource_cache = Arc::new(std::sync::Mutex::new(ResourceCache::default()));
        let uncaptured = healthy.clone();
        let uncaptured_cache = Arc::downgrade(&scene_cache);
        let uncaptured_resources = Arc::downgrade(&resource_cache);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            uncaptured.store(false, Ordering::Release);
            if let Some(cache) = uncaptured_cache.upgrade() {
                let evicted = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
                drop(evicted);
            }
            if let Some(cache) = uncaptured_resources.upgrade() {
                let evicted = std::mem::take(&mut *cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
                drop(evicted);
            }
            log::error!("gpu-path executor retired after uncaptured error: {e}");
        }));
        let lost = healthy.clone();
        let lost_cache = Arc::downgrade(&scene_cache);
        let lost_resources = Arc::downgrade(&resource_cache);
        device.set_device_lost_callback(move |reason, message| {
            lost.store(false, Ordering::Release);
            if let Some(cache) = lost_cache.upgrade() {
                let evicted = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
                drop(evicted);
            }
            if let Some(cache) = lost_resources.upgrade() {
                let evicted = std::mem::take(&mut *cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
                drop(evicted);
            }
            log::warn!("gpu-path device lost ({reason:?}); executor unavailable: {message}");
        });
        let compiling = one_compile_at_a_time();
        let scopes = scopes(&device);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpu-path"),
            source: wgpu::ShaderSource::Wgsl(scene_shader(true).into()),
        });
        let entries: Vec<_> = (0..7)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: if binding == 0 {
                        wgpu::BufferBindingType::Uniform
                    } else {
                        wgpu::BufferBindingType::Storage { read_only: binding != 3 && binding != 6 }
                    },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("gpu-path"), entries: &entries });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gpu-path"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("gpu-path"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions { constants: &[("OPAQUE_SCENE", 1.0)], ..Default::default() },
            cache: None,
        });
        checked(scopes)?;
        drop(compiling);
        warm_up(&device, &queue, &pipeline, &placeholder_bind(&device, &layout, 7)?, &healthy)?;
        let warm = dispatch::Warm::new(
            device.adapter_info().device_type == wgpu::DeviceType::DiscreteGpu,
            &device.limits(),
            PATH_WORKGROUP_SIZE,
            denoise::WORKGROUP_SIZE,
        );
        let context = Arc::new(Context {
            healthy,
            device,
            queue,
            pipeline,
            layout,
            denoise: std::sync::OnceLock::new(),
            photons: std::sync::OnceLock::new(),
            glass: std::sync::OnceLock::new(),
            photon_glass: std::sync::OnceLock::new(),
            display_resolve: std::sync::OnceLock::new(),
            clamped_glass: std::sync::OnceLock::new(),
            clamped_photon_glass: std::sync::OnceLock::new(),
            scene_cache,
            warm,
            film_pool: Default::default(),
            resource_cache,
            mesh_memo: scene::MeshMemo::default(),
            refused_frame: std::sync::Mutex::new(None),
            #[cfg(test)]
            rebase_on_camera_target: AtomicBool::new(false),
            scene_pipelines: std::array::from_fn(|_| std::sync::OnceLock::new()),
            clamped_pipelines: std::array::from_fn(|_| std::sync::OnceLock::new()),
        });
        // The original host prepared glass before advertising readiness. Keep the
        // common unmapped program out of the first image job's work.
        if with_glass_program {
            context.prepare_scene_pipeline(false, false, false, &CancelToken::default())?;
        }
        Ok(Self { context })
    }
}

/// Pipeline constants that compile the indirect clamp into the integrator (path.wgsl).
const CLAMP_INDIRECT: &[(&str, f64)] = &[("clamp_indirect", 1.0)];

fn needs_glass_lighting(scene: &ProductScene) -> bool {
    let active = |transmission: Option<solidcraft_render::transmission::Transmission>| {
        transmission.is_some_and(|material| {
            material.model().is_some_and(|model| model.roughness > 0.0) || material.subsurface().is_some_and(|medium| medium.active())
        })
    };
    scene.meshes.iter().any(|body| active(body.transmission) || body.faces.iter().any(|face| active(face.transmission)))
}

#[derive(Clone)]
struct GlassPipelines {
    camera: wgpu::ComputePipeline,
    resolve: wgpu::ComputePipeline,
}

// One request and camera value per path in the largest admitted tile, reusing
// the accumulation binding. No extra image plane or storage binding is needed.
// `Task::dispatch` never submits a larger tile while the optical resolve is active,
// whatever `dispatch::MAX_PATHS` allows for ordinary tiles.
fn glass_tile_bytes(scene: &ProductScene, request: &ImageRequest) -> u64 {
    if needs_glass_lighting(scene) {
        (u64::from(request.width) * u64::from(request.height)).min(u64::from(dispatch::MAX_OPTICAL_TILE_PATHS)) * 128
    } else {
        0
    }
}

fn glass_pipeline(context: &Context, layout: &wgpu::BindGroupLayout, caustics: bool, clamp: bool, cancel: &CancelToken) -> Result<GlassPipelines> {
    cancel.check()?;
    let slot = match (caustics, clamp) {
        (false, false) => &context.glass,
        (true, false) => &context.photon_glass,
        (false, true) => &context.clamped_glass,
        (true, true) => &context.clamped_photon_glass,
    };
    if let Some(pipeline) = slot.get() {
        return Ok(pipeline.clone());
    }
    let source = if caustics { std::borrow::Cow::Owned(photons::shader_source()?) } else { std::borrow::Cow::Borrowed(SHADER) };
    let compiling = one_compile_at_a_time();
    cancel.check()?;
    let device = &context.device;
    let scopes = scopes(device);
    let module = device
        .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("gpu-path optical hard lights"), source: wgpu::ShaderSource::Wgsl(source) });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("gpu-path optical hard lights"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    let mut constants = vec![("GLASS_DELTA_LIGHTS", 1.0), ("OPAQUE_SCENE", 0.0), ("HAS_TEXTURES", 1.0)];
    if clamp {
        constants.extend_from_slice(CLAMP_INDIRECT);
    }
    let pipeline = |entry| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("gpu-path optical hard lights"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
            cache: None,
        })
    };
    let camera = pipeline("main");
    checked(scopes)?;
    cancel.check()?;
    let resolve = checked_creation(device, || Ok(pipeline("optical_resolve")))?;
    let pipelines = GlassPipelines { camera, resolve };
    cancel.check()?;
    drop(compiling);
    let placeholder = placeholder_bind(device, layout, if caustics { 8 } else { 7 })?;
    warm_up(device, &context.queue, &pipelines.camera, &placeholder, &context.healthy)?;
    cancel.check()?;
    warm_up(device, &context.queue, &pipelines.resolve, &placeholder, &context.healthy)?;
    cancel.check()?;
    Ok(slot.get_or_init(|| pipelines).clone())
}

/// Native drivers compile the path pipeline for minutes and gigabytes on a cold shader cache.
/// Executors opened side by side (parallel tests, each on its own device) compiled it together
/// until memory ran out (#6706). One compile at a time per process: the first fills the driver's
/// cache, and the waiting ones then get it from there.
fn one_compile_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static COMPILE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    COMPILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

// Small zeroed bindings: binding 0 is a uniform whose zero work count makes every
// invocation return at once; the others are storage buffers.
fn placeholder_bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, count: u32) -> Result<wgpu::BindGroup> {
    let scopes = scopes(device);
    let buffers: Vec<_> = (0..count)
        .map(|binding| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gpu-path warm-up"),
                size: if binding == 0 { PARAMETER_BYTES as u64 } else { 256 },
                usage: if binding == 0 { wgpu::BufferUsages::UNIFORM } else { wgpu::BufferUsages::STORAGE },
                mapped_at_creation: false,
            })
        })
        .collect();
    let entries: Vec<_> = buffers
        .iter()
        .enumerate()
        .map(|(binding, buffer)| wgpu::BindGroupEntry { binding: binding as u32, resource: buffer.as_entire_binding() })
        .collect();
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("gpu-path warm-up"), layout, entries: &entries });
    checked(scopes)?;
    Ok(bind)
}

fn warm_up(device: &wgpu::Device, queue: &wgpu::Queue, pipeline: &wgpu::ComputePipeline, bind: &wgpu::BindGroup, healthy: &AtomicBool) -> Result<()> {
    let scopes = scopes(device);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("gpu-path warm-up") });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("gpu-path warm-up"), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    let submission = queue.submit([encoder.finish()]);
    checked(scopes)?;
    wait_device(device, healthy, submission, SETUP_TIMEOUT)?;
    Ok(())
}

fn medium_failures_tolerated(failed: u64, paths: u64) -> bool {
    failed as f64 <= paths as f64 * FAILURE_FRACTION
}

fn descriptor() -> Result<ExecutorDescriptor> {
    Ok(ExecutorDescriptor {
        id: ExecutorId::new("gpu-path").map_err(gpu)?,
        availability: Availability::Available,
        profiles: [RenderMode::Preview, RenderMode::Final]
            .into_iter()
            .map(|mode| RenderProfile {
                mode,
                operation: RenderOperation::Image,
                formats: vec![RenderFormat::Png],
                features: vec![RenderFeature::Pbr, RenderFeature::Progressive, RenderFeature::Refraction, RenderFeature::Hdri],
            })
            .collect(),
        limits: GPU_PATH_LIMITS,
        scratch: ScratchLayout { sample_scale: 1, sample_bytes_per_pixel: 16, output_bytes_per_pixel: 16, encoding_bytes_per_pixel: 16 },
    })
}

// RADV failed to cover mapped thin-glass pixels with the combined one-medium
// producer. Keep the qualified full stack for optical transport. The nested
// media option still controls admission and the actual boundary transitions.
fn scene_shader(opaque: bool) -> &'static str {
    if opaque { SINGLE_MEDIUM_SHADER } else { SHADER }
}

/// A captured scene's program slot, or None for the eager opaque/no-map program. A slot is one
/// compiled program: prepare_scene_pipeline builds scene_shader(opaque && !maps) with only
/// OPAQUE_SCENE, HAS_TEXTURES and the clamp, so an opaque scene with maps shares the mapped glass
/// program, and nested media, a uniform, share the program of disjoint media.
fn scene_pipeline_variant(opaque: bool, maps: bool) -> Option<usize> {
    if opaque && !maps { None } else { Some(usize::from(maps)) }
}

/// The clamped program's slot: all three scene programs, the eager opaque/no-map one included.
fn clamped_pipeline_variant(opaque: bool, maps: bool) -> usize {
    scene_pipeline_variant(opaque, maps).map_or(0, |index| index + 1)
}

fn use_opaque_pipeline(scene: &ProductScene, options: JobOptions) -> bool {
    !scene.has_transmission()
        && !options.volume.is_some_and(|volume| volume.active())
        && scene.meshes.iter().all(|body| body.opacity == 1.0 && body.faces.iter().all(|face| face.opacity == 1.0))
}

/// World size (mm) of one traced pixel at the camera target, `NAN` for an image that cannot be traced:
/// what decides whether the rebase origin must follow the camera (see `scene::rebase_origins`).
fn traced_pixel_mm(request: &ImageRequest, options: JobOptions) -> f64 {
    match solidcraft_render::job::supersampled_dimensions(request.width, request.height, options.supersampling) {
        Ok((_, height)) if height > 0 => 2.0 * request.camera.half_height() / f64::from(height),
        _ => f64::NAN,
    }
}

fn trace_request(request: &ImageRequest, options: JobOptions) -> Result<ImageRequest> {
    let mut trace = request.clone();
    (trace.width, trace.height) = solidcraft_render::job::supersampled_dimensions(request.width, request.height, options.supersampling)?;
    Ok(trace)
}

#[cfg(test)]
fn admission(scene: &ProductScene, request: &ImageRequest, options: JobOptions) -> Result<Admission> {
    let mut limits = wgpu::Limits::downlevel_defaults();
    limits.max_storage_buffer_binding_size = image_pages::TARGET_BUFFER_BYTES;
    limits.max_buffer_size = image_pages::TARGET_BUFFER_BYTES;
    let scene = scene::see_through(scene, options.see_through)?;
    let origins = scene::rebase_origins(scene.as_ref(), request.camera.target, traced_pixel_mm(request, options), &scene::MeshMemo::default());
    admission_with_device_limits(scene.as_ref(), request, options, &limits, &origins)
}

/// The checks that read only the rebase origin: punctual lights, aging layers and the volume box
/// must each be representable relative to it.
fn check_origin(options: JobOptions, origin: Vec3) -> Result<()> {
    validate_punctual_origin(options, origin)?;
    options.aging.gpu_layers([origin.x, origin.y, origin.z])?;
    if let Some(volume) = options.volume.filter(|volume| volume.active()) {
        volume.relative_bounds([origin.x, origin.y, origin.z])?;
    }
    Ok(())
}

/// A refusal that another rebase origin may not repeat: the scene, a volume, a light or a texture
/// frame does not fit f32 around this one. Cancellation and device failures end the job.
fn frame_dependent(error: &JobError) -> bool {
    matches!(error.code, ErrorCode::InvalidScene | ErrorCode::InvalidRequest | ErrorCode::LimitExceeded)
}

/// `origins` are the frames the job may rebase on, in order (see `Context::rebase_origins`): the
/// origin checks must pass in one of them, as `Context::make_resident_in_frame` will require.
fn admission_with_device_limits(
    scene: &ProductScene,
    request: &ImageRequest,
    options: JobOptions,
    limits: &wgpu::Limits,
    origins: &[Vec3],
) -> Result<Admission> {
    if request.integrator != solidcraft_render::job::Integrator::Raster || request.raytrace.is_some() {
        return Err(JobError::new(ErrorCode::InvalidRequest, "GPU path rendering does not accept CPU raytrace options"));
    }
    options.validate()?;
    let output = request;
    let trace = trace_request(request, options)?;
    let request = &trace;
    photons::validate_scene(scene, options)?;
    if request.studio_weights.is_some_and(|weights| weights.iter().any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))) {
        return Err(JobError::new(ErrorCode::InvalidRequest, "invalid studio visibility weights"));
    }
    if request.studio_weights.is_some() && (options.lighting.is_some() || request.environment.is_some()) {
        return Err(JobError::new(ErrorCode::InvalidRequest, "studio weights require implicit studio lighting"));
    }
    options.aging.validate_scene(scene)?;
    // The same frames, in the same order, as the job (see Context::make_resident_in_frame): refused
    // only when the last one, the camera target, is refused too.
    let mut framed: Result<()> = Err(gpu("no rebase origin to admit the scene in"));
    for origin in origins {
        framed = check_origin(options, *origin);
        if framed.is_ok() {
            break;
        }
    }
    framed?;
    if options.finishing.photographic.active() && request.transparent_background {
        return Err(JobError::new(ErrorCode::InvalidRequest, "photographic effects require opaque output; choose it explicitly"));
    }
    if options.volume.is_some_and(|v| v.active()) {
        if options.lighting.is_none() && request.environment.is_none() {
            return Err(JobError::new(ErrorCode::InvalidRequest, "volume transport requires explicit studio lighting or an HDR/sky environment"));
        }
        if scene.meshes.iter().any(|body| body.transmission.is_some() || body.faces.iter().any(|face| face.transmission.is_some())) {
            return Err(JobError::new(
                ErrorCode::InvalidScene,
                "this homogeneous volume cannot combine with glass boundaries; disable either explicitly",
            ));
        }
    }
    if request.transparent_background && options.finishing.bloom.is_some_and(|b| b.active()) {
        return Err(JobError::new(ErrorCode::InvalidRequest, "display bloom requires opaque output; no implicit alpha expansion is supported"));
    }
    if options.backdrop.is_some() && request.transparent_background {
        return Err(JobError::new(ErrorCode::InvalidRequest, "choose a camera backdrop or transparent PNG, not both"));
    }
    if let Some(environment) = &request.environment {
        environment.validate()?;
    }
    let scattering = |t: Option<solidcraft_render::transmission::Transmission>| t.and_then(|v| v.subsurface()).is_some_and(|s| s.active());
    if scene.meshes.iter().any(|b| scattering(b.transmission) || b.faces.iter().any(|f| scattering(f.transmission)))
        && (options.denoise || options.transmission_samples != 1 || options.volume.is_some_and(|v| v.active()))
    {
        return Err(JobError::new(
            ErrorCode::InvalidRequest,
            "subsurface random walks require disabled surface denoising, one Fresnel stratum and no external volume",
        ));
    }
    let camera = request.camera;
    if options.lens.is_some_and(|lens| lens.aperture_radius_mm > 0.0)
        && (camera.distance < 1e-6 || !(1e-6..=1e6).contains(&(camera.half_height() / camera.distance)) || camera.fov == 0.0)
    {
        return Err(JobError::new(
            ErrorCode::InvalidRequest,
            "thin-lens depth of field requires a bounded perspective camera (distance >= 0.000001 mm and tan(fov/2) in 0.000001..1000000)",
        ));
    }
    if !camera.fov.is_finite()
        || !(0.0..std::f64::consts::PI).contains(&camera.fov)
        || !camera.half_height().is_finite()
        || camera.half_height() > 1e12
        || camera.distance > 1e9
    {
        return Err(JobError::new(ErrorCode::InvalidRequest, "gpu-path requires a bounded finite camera"));
    }
    // Public output admission remains 8K. Only the bounded internal trace grid
    // may double both dimensions; device and complete job byte caps still apply.
    let trace_limits = solidcraft_render::RenderLimits {
        max_dimension: u64::from(solidcraft_render::job::MAX_TRACE_DIMENSION),
        max_pixels: solidcraft_render::job::MAX_TRACE_PIXELS,
        ..GPU_PATH_LIMITS
    };
    let mut admission = admit_geometry_with_limits(scene, request, MAX_TRIANGLES, MAX_GPU_PATH_BODIES, 2 * 1024 * 1024 * 1024, trace_limits)?;
    let output_pixels = u64::from(output.width) * u64::from(output.height);
    admission.encoded_limit = output_pixels * 8 + 65_536;
    if let Some(caustics) = options.caustics.filter(|caustics| caustics.refresh_per_pass) {
        admission.caustic_work = caustics.refresh_work(options.preview_target()?)?;
    }
    if let Some(refusal) = scene::see_through_without_glass(scene) {
        return Err(JobError::new(ErrorCode::InvalidScene, refusal));
    }
    // Peak preparation: f64 triangles + nodes + serialized upload. After preparation:
    // serialized + device geometry + accumulation/readback/RGBA/PNG. These phases don't overlap.
    let pixels = u64::from(request.width) * u64::from(request.height);
    let image_pages = image_pages::Layout::new(request.width, request.height, options, glass_tile_bytes(scene, request), limits)?;
    let denoise_bytes = image_pages.filter_scratch_bytes()?;
    let optical_tile_bytes = image_pages.optical_scratch_bytes()?;
    admission.pixel_scratch_bytes = pixels * 64 + denoise_bytes;
    let vertex_bytes = scene.meshes.iter().map(|m| m.mesh.positions.len() as u64 * 32).sum::<u64>();
    let model_bytes = admission.triangles * scene::model_bytes_per_triangle(scene);
    admission.geometry_bytes += model_bytes;
    let triangle_preparation =
        (admission.triangles * 400_u64.max(scene::planar_preparation_bytes_per_triangle() as u64)).max(scene::medium_preparation_bytes(scene));
    let optical_triangles = scene
        .meshes
        .iter()
        .filter(|body| body.transmission.is_some() || body.faces.iter().any(|face| face.transmission.is_some()))
        .try_fold(0_usize, |n, body| {
            n.checked_add(body.mesh.triangles.len()).ok_or_else(|| JobError::new(ErrorCode::LimitExceeded, "optical triangle count overflow"))
        })?;
    let optical_contact_bytes = solidcraft_render::optical_boundary::ContactIndex::required_bytes(optical_triangles)?
        .checked_add(optical_triangles as u64 * std::mem::size_of::<usize>() as u64)
        .ok_or_else(|| JobError::new(ErrorCode::LimitExceeded, "optical contact byte overflow"))?;
    admission.preparation_bytes = (triangle_preparation + vertex_bytes * 2 + admission.face_appearances * 8 + optical_contact_bytes)
        .max(admission.triangles * 264 + vertex_bytes * 2 + pixels * 32 + denoise_bytes)
        .max(admission.triangles * 132 + vertex_bytes + admission.pixel_scratch_bytes)
        + 1_048_576
        + 2 * DIRECTIONAL_PARAMETER_BYTES
        + 2 * PUNCTUAL_PARAMETER_BYTES
        + 2 * scene::FLAKE_PARAMETER_BYTES as u64
        + 2 * PUNCTUAL_COUNTER_BYTES;
    // Optional material lane is retained in serialized/device geometry while
    // preparation also owns its serialization scratch. Legacy scenes add zero.
    admission.preparation_bytes += model_bytes * 2;
    admission.preparation_bytes += request.environment.as_ref().map_or(0, |source| source.admitted_bytes());
    if let Some(textures) = &request.textures {
        if textures.filtering() != options.texture_filtering {
            return Err(JobError::new(ErrorCode::InvalidRequest, "captured GPU texture filtering does not match the requested policy"));
        }
        textures.validate_scene(scene)?;
        admission.preparation_bytes += textures.working_bytes();
    }
    if options.linear_exr {
        admission.preparation_bytes = admission
            .preparation_bytes
            .checked_add(solidcraft_render::job::linear_exr::encoded_limit(output.width, output.height)?)
            .ok_or_else(|| JobError::new(ErrorCode::LimitExceeded, "linear master admission overflow"))?;
    }
    let bloom_bytes = options.finishing.bloom.map_or(Ok(0), |b| b.scratch_bytes(output.width, output.height))?;
    admission.pixel_scratch_bytes = admission
        .pixel_scratch_bytes
        .checked_add(bloom_bytes)
        .ok_or_else(|| JobError::new(ErrorCode::LimitExceeded, "bloom pixel estimate overflow"))?;
    admission.preparation_bytes = admission
        .preparation_bytes
        .checked_add(bloom_bytes)
        .ok_or_else(|| JobError::new(ErrorCode::LimitExceeded, "bloom preparation estimate overflow"))?;
    let photo_bytes = options.finishing.photographic.scratch_bytes(output.width, output.height)?;
    admission.pixel_scratch_bytes += photo_bytes;
    admission.preparation_bytes += photo_bytes;
    // Two pilot/budget planes plus a second readback plane. Adaptive denoising's
    // independent normalized preview input is included in denoise_bytes above.
    let adaptive_bytes = pixels * if options.adaptive.is_some() { 48 } else { 0 };
    admission.pixel_scratch_bytes += adaptive_bytes + optical_tile_bytes;
    admission.preparation_bytes += adaptive_bytes + optical_tile_bytes;
    admission.preparation_bytes = admission
        .preparation_bytes
        .checked_add(photons::admission_bytes(options.caustics)?)
        .ok_or_else(|| JobError::new(ErrorCode::LimitExceeded, "caustic photon admission overflow"))?;
    // Resolve overlaps the raw trace readback with one final-grid float image.
    // Diagnostics reuse guide/filter/readback buffers, but retain a separate
    // final-grid RGBA plane and its bounded PNG after the beauty image completes.
    let resolve_bytes = output_pixels * if options.supersampling == 2 { 16 } else { 0 };
    let diagnostic_bytes = if options.denoise_diagnostics { output_pixels * 12 + 65_536 } else { 0 };
    admission.pixel_scratch_bytes += resolve_bytes + diagnostic_bytes;
    admission.preparation_bytes += resolve_bytes + diagnostic_bytes;
    admission.estimated_total_bytes = admission.geometry_bytes + admission.preparation_bytes;
    if admission.estimated_total_bytes > GPU_PATH_LIMITS.max_scratch_bytes {
        return Err(JobError::new(
            ErrorCode::LimitExceeded,
            format!(
                "gpu-path job requires {} bytes; the bounded GPU host limit is {} bytes",
                admission.estimated_total_bytes, GPU_PATH_LIMITS.max_scratch_bytes
            ),
        ));
    }
    Ok(admission)
}

/// Pure device-bound validation. Large-grid preflight tests call this without
/// allocating a film, guide plane or any other image-sized GPU resource.
fn admit_device_resources(
    scene: &ProductScene,
    request: &ImageRequest,
    options: JobOptions,
    a: &Admission,
    device_limits: &wgpu::Limits,
) -> Result<()> {
    if let Some(caustics) = options.caustics {
        if device_limits.max_storage_buffers_per_shader_stage < 7 {
            return Err(JobError::new(
                ErrorCode::HostUnavailable,
                "caustics require seven GPU storage buffers; ordinary GPU images remain available",
            ));
        }
        let photon_bytes = photons::buffer_bytes(caustics)?;
        if photon_bytes > device_limits.max_storage_buffer_binding_size || photon_bytes > device_limits.max_buffer_size {
            return Err(JobError::new(ErrorCode::LimitExceeded, "caustic photon storage exceeds the selected GPU buffer limit"));
        }
    }
    if PARAMETER_BYTES as u64 > device_limits.max_uniform_buffer_binding_size
        || PARAMETER_BYTES as u64 > device_limits.max_buffer_size
        || FAILURE_BYTES > device_limits.max_storage_buffer_binding_size
    {
        return Err(JobError::new(ErrorCode::LimitExceeded, "GPU light parameters or diagnostic storage exceed device buffer limits"));
    }
    let limit = device_limits.max_storage_buffer_binding_size;
    let geometry_bytes = 16
        + a.triangles.max(1) * (100 + scene::model_bytes_per_triangle(scene))
        + scene.meshes.iter().map(|m| m.mesh.positions.len() as u64 * 32).sum::<u64>();
    let texture_bytes = request.textures.as_ref().map_or(16, |t| textures::packed_bytes(t, scene.meshes.len()));
    let environment_bytes =
        request.environment.as_ref().map_or(48, |source| 16 + u64::from(source.info().width) * u64::from(source.info().height) * 32);
    let node_bytes = a.triangles.max(1) * 64;
    let image_pages = image_pages::Layout::new(request.width, request.height, options, glass_tile_bytes(scene, request), device_limits)?;
    let accumulation_bytes = image_pages.buffer_bytes(image_pages.max_core_pixels())?;
    if texture_bytes > limit || texture_bytes > device_limits.max_buffer_size {
        return Err(JobError::new(
            ErrorCode::LimitExceeded,
            format!(
                "packed texture pyramids require {texture_bytes} bytes; selected GPU storage buffer limit is {limit} bytes; use CPU with an admitted resource profile or explicitly reduce authored texture sources"
            ),
        ));
    }
    let guide_bytes =
        u64::from(image_pages.max_window_pixels()) * if options.denoise || options.denoise_diagnostics { denoise::GUIDE_BYTES_PER_PIXEL } else { 0 };
    for (name, bytes) in [
        ("BVH", node_bytes),
        ("environment", environment_bytes),
        ("geometry", geometry_bytes),
        ("accumulation page", accumulation_bytes),
        ("denoising guide window", guide_bytes),
    ] {
        if bytes > limit || bytes > device_limits.max_buffer_size {
            return Err(JobError::new(
                ErrorCode::LimitExceeded,
                format!(
                    "gpu-path {name} storage buffer requires {bytes} bytes for the {} x {} internal trace grid; selected GPU binding/buffer limits are {}/{} bytes",
                    request.width, request.height, limit, device_limits.max_buffer_size,
                ),
            ));
        }
    }
    let readback_bytes = image_pages.readback_bytes()?;
    if readback_bytes > device_limits.max_buffer_size {
        return Err(JobError::new(
            ErrorCode::LimitExceeded,
            format!("gpu-path readback requires {readback_bytes} bytes; selected GPU buffer limit is {} bytes", device_limits.max_buffer_size,),
        ));
    }
    Ok(())
}

impl ImageExecutor for Executor {
    fn supports_supersampling(&self) -> bool {
        true
    }
    fn supports_denoise_controls(&self) -> bool {
        true
    }
    fn supports_denoise_diagnostics(&self) -> bool {
        true
    }
    fn supports_glass_models(&self) -> bool {
        true
    }
    fn supports_caustics(&self) -> bool {
        true
    }
    fn preview_samples(&self, options: JobOptions) -> Option<u32> {
        if options.no_previews {
            return None;
        }
        options.preview_target().ok()
    }
    fn supports_aging(&self) -> bool {
        true
    }
    fn supports_photographic(&self) -> bool {
        true
    }
    fn supports_subsurface(&self) -> bool {
        true
    }
    fn supports_nested_media(&self) -> bool {
        true
    }
    fn supports_volume(&self) -> bool {
        true
    }
    fn supports_adaptive_sampling(&self) -> bool {
        true
    }
    fn supports_transmission_sampling(&self) -> bool {
        true
    }
    fn supports_bloom(&self) -> bool {
        true
    }
    fn supports_finishing(&self) -> bool {
        true
    }
    fn supports_linear_exr(&self) -> bool {
        true
    }
    fn memory_limit_bytes(&self) -> u64 {
        GPU_PATH_LIMITS.max_scratch_bytes
    }
    fn descriptor(&self) -> Result<ExecutorDescriptor> {
        let mut value = descriptor()?;
        if !self.context.healthy.load(Ordering::Acquire) {
            self.context.clear_scene_cache();
            value.availability = Availability::Unavailable { reason: "GPU path device was lost or failed to complete work; restart renderer".into() };
        }
        Ok(value)
    }
    fn admit(&self, scene: &ProductScene, request: &ImageRequest, options: JobOptions) -> Result<Admission> {
        self.context.ensure_available()?;
        let resolved = scene::see_through(scene, options.see_through)?;
        let scene = &*resolved;
        let origins = self.context.rebase_origins(scene, request.camera.target, traced_pixel_mm(request, options));
        let a = admission_with_device_limits(scene, request, options, &self.context.device.limits(), &origins)?;
        let trace = trace_request(request, options)?;
        let request = &trace;
        admit_device_resources(scene, request, options, &a, &self.context.device.limits())?;
        Ok(a)
    }
    fn validate_prepared(&self, scene: &ProductScene, request: &ImageRequest, options: JobOptions, cancel: &CancelToken) -> Result<()> {
        self.context.ensure_available()?;
        cancel.check()?;
        let resolved = scene::see_through(scene, options.see_through)?;
        let scene = &*resolved;
        if let Some(resources) = &request.textures {
            resources.validate_scene(scene)?;
        }
        // Reuse the production conversions and certificates, including retained-f32
        // contacts, exact medium containment, map decoding and environment PDFs, in the
        // frame the job will use. What this builds is kept in the device caches (a few
        // single-entry buffers, no host memory), so the job that follows reuses it instead
        // of preparing it a second time.
        let (_, resident) = self.context.make_resident_in_frame(scene, request, options, traced_pixel_mm(request, options), cancel)?;
        photons::source_distribution(
            options,
            request,
            &resident.scene.root_node,
            resident.scene.photon_guide,
            environment_power(request, resident.environment_integral),
        )?;
        cancel.check()
    }
    fn begin(&self, scene: ProductScene, request: ImageRequest, options: JobOptions, cancel: CancelToken) -> Result<Box<dyn ImageWork>> {
        self.admit(&scene, &request, options)?;
        let mut task = Task::new(self.context.clone(), scene, request, options, cancel)?;
        // A job whose client reads only the final image chains whole samples between submissions
        // (`Task::dispatch_batch`) and never reads the film back before the end.
        task.preview_enabled = !options.no_previews;
        Ok(Box::new(task))
    }
}

/// Build all fallible CPU environment data before opening GPU error scopes. Returns the table
/// bytes and the source's luminance integral before the intensity scale (the table does not
/// depend on intensity or rotation, so a cached table serves any exposure).
fn prepare_environment(request: &ImageRequest, cancel: &CancelToken) -> Result<(Vec<u8>, f64)> {
    cancel.check()?;
    let Some(source) = &request.environment else {
        return Ok((vec![0; 48], 0.0));
    };
    let prepared = source.prepare(cancel)?;
    let luminance_integral = prepared.luminance_integral();
    let mut environment_bytes = scene::reserved(16 + prepared.texels().len() * 32)?;
    let [width, height] = prepared.dimensions();
    for x in [width, height, width * height, 0] {
        environment_bytes.extend_from_slice(&x.to_le_bytes());
    }
    for (index, texel) in prepared.texels().iter().enumerate() {
        if index % 1024 == 0 {
            cancel.check()?;
        }
        for x in texel.rgb.into_iter().chain([texel.pdf, texel.threshold]) {
            environment_bytes.extend_from_slice(&x.to_le_bytes());
        }
        environment_bytes.extend_from_slice(&texel.alias.to_le_bytes());
        environment_bytes.extend_from_slice(&[0; 8]);
    }
    Ok((environment_bytes, luminance_integral))
}
/// The HDR source's luminance integral as the photon source distribution consumes it.
fn environment_power(request: &ImageRequest, integral: f64) -> f64 {
    request.environment.as_ref().map_or(0.0, |source| integral * source.info().intensity)
}

fn punctual_parameters(light: &solidcraft_render::job::PunctualLightOptions, origin: Vec3) -> [[f32; 4]; 5] {
    let p = Vec3::new(light.position_mm[0], light.position_mm[1], light.position_mm[2]) - origin;
    let hi = [p.x as f32, p.y as f32, p.z as f32];
    let lo = [(p.x - f64::from(hi[0])) as f32, (p.y - f64::from(hi[1])) as f32, (p.z - f64::from(hi[2])) as f32];
    let (axis, inner, outer, enabled) = if let Some(cone) = light.cone {
        let [x, y, z] = cone.emitted_axis;
        let scale = x.abs().max(y.abs()).max(z.abs());
        let v = Vec3::new(x / scale, y / scale, z / scale);
        let v = v / v.len();
        ([v.x as f32, v.y as f32, v.z as f32], cone.inner_half_angle_radians.cos() as f32, cone.outer_half_angle_radians.cos() as f32, 1.0)
    } else {
        ([0.0; 3], 0.0, 0.0, 0.0)
    };
    [
        [hi[0], hi[1], hi[2], light.reference_distance_mm as f32],
        [lo[0], lo[1], lo[2], light.minimum_distance_mm as f32],
        [light.color[0] as f32, light.color[1] as f32, light.color[2] as f32, light.intensity as f32],
        [axis[0], axis[1], axis[2], inner],
        [outer, enabled, 0.0, 0.0],
    ]
}
fn validate_punctual_origin(options: JobOptions, origin: Vec3) -> Result<()> {
    if let Some(lighting) = options.lighting {
        for light in lighting.punctual_lights.iter() {
            light.validate_gpu()?;
            if punctual_parameters(light, origin).iter().flatten().any(|v| !v.is_finite()) {
                return Err(JobError::new(ErrorCode::InvalidRequest, "point or spot position is outside the GPU camera-relative range"));
            }
        }
    }
    Ok(())
}

struct Task {
    dispatch_budget: dispatch::Budget,
    // One reusable `PARAMETER_BYTES` image of the shader parameters (no allocation per tile).
    parameter_scratch: std::cell::RefCell<Vec<u8>>,
    context: Arc<Context>,
    /// The point the uploaded geometry and every position in the parameters are relative to.
    origin: Vec3,
    request: ImageRequest,
    output_request: ImageRequest,
    options: JobOptions,
    #[cfg(test)]
    opaque_scene: bool,
    #[cfg(test)]
    has_textures: bool,
    cancel: CancelToken,
    uniform: wgpu::Buffer,
    accumulation: wgpu::Buffer,
    /// Film and denoiser buffers of this job, handed back to the context pool when it is dropped.
    film: Vec<FilmEntry>,
    film_shape: FilmShape,
    pages: Vec<image_pages::FilmPage>,
    /// Pages whose first dispatch has run under error scopes (see [`Task::dispatch`]).
    validated_pages: Vec<bool>,
    /// Whether a sample batch has run under error scopes.
    validated_batch: bool,
    #[cfg(test)]
    scoped_submissions: u32,
    page_layout: image_pages::Layout,
    failures: wgpu::Buffer,
    readback: wgpu::Buffer,
    bind: wgpu::BindGroup,
    render_pipeline: wgpu::ComputePipeline,
    optical_resolve: Option<wgpu::ComputePipeline>,
    photons: Option<photons::Resources>,
    denoiser: Option<denoise::Resources>,
    denoise_diagnostics: Option<solidcraft_render::job::DenoiseDiagnostics>,
    denoise_mask_png: Option<PngTask>,
    denoise_mask: Option<Vec<u8>>,
    sample: u32,
    lane: u32,
    /// Wall time of the last complete sample that one submission carried alone or as an equal share
    /// of a batch, and the size of the last batch: what [`Task::dispatch_batch`] sizes the next from.
    sample_cost: Option<Duration>,
    last_batch: u32,
    /// `MAX_BATCH_SAMPLES` parameter images, copied one by one into `uniform` inside a batch.
    batch_parameters: Option<wgpu::Buffer>,
    sampling_report: Option<solidcraft_render::job::adaptive::SamplingReport>,
    punctual_diagnostics: std::cell::Cell<solidcraft_render::job::PunctualDiagnostics>,
    volume: [[f32; 4]; 3],
    aging: [[f32; 20]; 8],
    /// The shader's paint flake table, `scene::FLAKE_PARAMETER_BYTES` long.
    flakes: Vec<u8>,
    photographic: Option<solidcraft_render::job::photographic::PhotographicTask>,
    offset: u32,
    epsilon: f32,
    png: Option<PngTask>,
    encoding_preview: bool,
    preview_enabled: bool,
    preview: Option<solidcraft_render::job::ImageWorkPreview>,
    /// Interactive-viewport preview state (`JobOptions::live_preview`).
    live: display_resolve::Live,
    exr_work: Option<solidcraft_render::job::linear_exr::ExrTask>,
    bloom_work: Option<solidcraft_render::job::bloom::BloomTask>,
    exr: Option<Vec<u8>>,
    started: Instant,
    // Uniform environment is used only by the numerical furnace test, never advertised as HDRI.
    environment: f32,
    environment_bottom_only: bool,
    studio: f32,
    #[cfg(test)]
    metrics: (f64, u64, f64),
    #[cfg(test)]
    scene_cache_hit: bool,
    /// Bytes this job sent to the device: geometry + BVH, real textures, real environment table.
    #[cfg(test)]
    resident_uploads: (u64, u64, u64),
}
impl Drop for Task {
    fn drop(&mut self) {
        // Work this job still has in flight (a cancelled drain) is ordered before the clear of the
        // next job that takes these buffers, on the same queue.
        self.context.return_film(self.film_shape, std::mem::take(&mut self.film));
    }
}
impl Task {
    fn new(context: Arc<Context>, scene: ProductScene, request: ImageRequest, options: JobOptions, cancel: CancelToken) -> Result<Self> {
        Self::new_with_page_rows(context, scene, request, options, cancel, None)
    }

    fn new_with_page_rows(
        context: Arc<Context>,
        scene: ProductScene,
        mut request: ImageRequest,
        options: JobOptions,
        cancel: CancelToken,
        _page_rows: Option<u32>,
    ) -> Result<Self> {
        cancel.check()?;
        options.validate()?;
        // What a see-through look without glass settings renders as is decided once, here and in
        // admission, so the cache key, the pipeline choice and the upload all see the same scene.
        let scene = scene::see_through(&scene, options.see_through)?.into_owned();
        let output_request = ImageRequest { environment: None, textures: None, ..request.clone() };
        request = trace_request(&request, options)?;
        let opaque_scene = use_opaque_pipeline(&scene, options);
        let has_textures = request.textures.is_some();
        // The previous job's film buffers, when this one has their shape; anything else is freed
        // now, before this job uploads or allocates.
        let film_shape = FilmShape {
            width: request.width,
            height: request.height,
            filter: options.denoise || options.denoise_diagnostics,
            adaptive: options.adaptive.is_some(),
        };
        let mut lease = context.lease_film(film_shape);
        if let Some(resources) = &request.textures {
            resources.validate_scene(&scene)?;
        }
        // Geometry, BVH, textures and environment, in the frame the job rebases on: cached on the
        // device by content identity, so a restart (a camera move, or the job that follows its own
        // validation) uploads nothing.
        let (origin, resident) = context.make_resident_in_frame(&scene, &request, options, traced_pixel_mm(&output_request, options), &cancel)?;
        let aging = options.aging.gpu_layers([origin.x, origin.y, origin.z])?;
        let mut volume = if let Some(v) = options.volume.filter(|v| v.active()) {
            let bounds = v.relative_bounds([origin.x, origin.y, origin.z])?;
            [
                [bounds[0][0], bounds[0][1], bounds[0][2], v.extinction_per_mm as f32],
                [bounds[1][0], bounds[1][1], bounds[1][2], v.anisotropy as f32],
                [v.scattering_albedo[0] as f32, v.scattering_albedo[1] as f32, v.scattering_albedo[2] as f32, 0.0],
            ]
        } else {
            [[0.0; 4]; 3]
        };
        request.textures = None; // GPU upload owns decoded pixels; release captured source bytes.
        let PreparedScene { active_glass_model, epsilon, root_node, photon_guide, photon_bounds, .. } = resident.scene;
        let flakes = resident.scene.flakes.clone();
        // This uniform lane was spare. Keep the material offset mask that the
        // mapped opaque shader has qualified on RADV.
        volume[2][3] = if active_glass_model { 1.0 } else { 0.0 };
        let bvh_ms = resident.bvh_ms;
        let source_distribution =
            photons::source_distribution(options, &request, &root_node, photon_guide, environment_power(&request, resident.environment_integral))?;
        // A job with an indirect clamp (JobOptions::clamp_indirect) uses the program for its scene
        // with the clamp compiled in, built once per device; every other job keeps the ordinary ones.
        let clamp = options.clamp_indirect.is_some();
        let photons = options
            .caustics
            .map(|options| photons::Resources::new(&context, options, &root_node, photon_guide, photon_bounds, source_distribution.as_ref(), clamp))
            .transpose()?;
        cancel.check()?;
        let glass_lighting = needs_glass_lighting(&scene);
        let optical_tile_bytes = glass_tile_bytes(&scene, &request);
        let page_layout = image_pages::Layout::new(request.width, request.height, options, optical_tile_bytes, &context.device.limits())?;
        #[cfg(test)]
        let page_layout = if let Some(rows) = _page_rows { page_layout.with_rows(rows, options.supersampling)? } else { page_layout };
        let optical_pipelines = if glass_lighting {
            Some(glass_pipeline(
                &context,
                photons.as_ref().map_or(&context.layout, |resources| &resources.layout),
                photons.is_some(),
                clamp,
                &cancel,
            )?)
        } else {
            None
        };
        let render_pipeline = if let Some(pipelines) = &optical_pipelines {
            pipelines.camera.clone()
        } else if let Some(resources) = &photons {
            resources.render.clone()
        } else {
            context.prepare_scene_pipeline(opaque_scene, has_textures, clamp, &cancel)?.clone()
        };
        let optical_resolve = optical_pipelines.map(|pipelines| pipelines.resolve);
        cancel.check()?;
        let cache_hit = resident.scene_cache_hit;
        let upload_bytes: u64 = resident.uploaded.iter().sum();
        #[cfg(test)]
        let resident_uploads = (resident.uploaded[0], resident.uploaded[1], resident.uploaded[2]);
        cancel.check()?;
        let uploading = Instant::now();
        drop(scene);
        let device = &context.device;
        let (triangles, nodes) = (resident.scene.triangles.clone(), resident.scene.nodes.clone());
        let (environment, texture_buffer) = (resident.environment.clone(), resident.textures.clone());
        let created = checked_creation(device, || {
            let make = |label, bytes: &[u8], usage| solidcraft_viewport_gpu::buffer_init(device, label, bytes, usage).map_err(gpu);
            let uniform = make("path parameters", &[0; PARAMETER_BYTES], wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST)?;
            // Inconsistent-medium path count and the first such path's location (see read_linear).
            let failures = make(
                "path medium failures",
                &[0; FAILURE_BYTES as usize],
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            )?;
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("path readback"),
                size: page_layout.readback_bytes()?,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut pages = scene::reserved(page_layout.page_count() as usize)?;
            for window in page_layout.windows() {
                cancel.check()?;
                let accumulation = lease.take(
                    device,
                    "path accumulation page",
                    page_layout.buffer_bytes(window.core_pixels)?,
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                );
                let mut entries: Vec<_> = [&uniform, &triangles, &nodes, &accumulation, &environment]
                    .iter()
                    .enumerate()
                    .map(|(binding, buffer)| wgpu::BindGroupEntry { binding: binding as u32, resource: buffer.as_entire_binding() })
                    .collect();
                entries.push(wgpu::BindGroupEntry { binding: 5, resource: texture_buffer.as_entire_binding() });
                entries.push(wgpu::BindGroupEntry { binding: 6, resource: failures.as_entire_binding() });
                if let Some(resources) = &photons {
                    entries.push(wgpu::BindGroupEntry { binding: 7, resource: resources.buffer.as_entire_binding() });
                }
                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("gpu-path image page"),
                    layout: photons.as_ref().map_or(&context.layout, |resources| &resources.layout),
                    entries: &entries,
                });
                pages.push(image_pages::FilmPage { start: window.core_start, pixels: window.core_pixels, accumulation, bind });
            }
            let first = pages.first().ok_or_else(|| gpu("GPU image has no storage page"))?;
            let accumulation = first.accumulation.clone();
            let bind = first.bind.clone();
            let denoiser = if options.denoise || options.denoise_diagnostics {
                Some(denoise::Resources::new_for_layout(
                    &context,
                    &uniform,
                    [&triangles, &nodes, &environment, &texture_buffer, &failures],
                    &accumulation,
                    options.adaptive.is_some(),
                    page_layout,
                    &mut lease,
                    &cancel,
                )?)
            } else {
                None
            };
            Ok((uniform, accumulation, pages, failures, readback, bind, denoiser))
        });
        let (uniform, accumulation, pages, failures, readback, bind, denoiser) = match created {
            Ok(resources) => resources,
            Err(error) => {
                context.clear_scene_cache();
                return Err(error);
            }
        };
        // Reused film buffers are zeroed in the queue, ahead of everything this job submits. Nothing
        // waits here: the first dispatch (or a warm-up below) waits for them with its own work.
        if let Err(error) = checked_creation(&context.device, || lease.zero(&context)) {
            context.clear_scene_cache();
            return Err(error);
        }
        let film = std::mem::take(&mut lease.lent);
        let upload_ms = resident.upload_ms + uploading.elapsed().as_secs_f64() * 1000.0;
        log::info!("gpu-path BVH {bvh_ms:.3} ms (cached={cache_hit}), upload {upload_bytes} bytes in {upload_ms:.3} ms");
        cancel.check()?;
        if let Some(resources) = &photons {
            resources.warm_up_actual(&context, &uniform, &bind, &cancel)?;
        }
        if glass_lighting {
            cancel.check()?;
            context.ensure_available()?;
            checked_creation(&context.device, || {
                context.queue.write_buffer(&uniform, 0, &[0; PARAMETER_BYTES]);
                Ok(())
            })?;
            warm_up(&context.device, &context.queue, &render_pipeline, &bind, &context.healthy)?;
            cancel.check()?;
            if let Some(resolve) = &optical_resolve {
                warm_up(&context.device, &context.queue, resolve, &bind, &context.healthy)?;
            };
            cancel.check()?;
        }
        let dispatch_budget = context.warm.budget_for_depth(
            dispatch::Kind::Path,
            if optical_resolve.is_some() { dispatch::MAX_OPTICAL_TILE_PATHS } else { dispatch::MAX_PATHS },
            options.max_depth,
        );
        let parameter_scratch = std::cell::RefCell::new(scene::reserved(PARAMETER_BYTES)?);
        Ok(Self {
            dispatch_budget,
            parameter_scratch,
            #[cfg(test)]
            opaque_scene,
            #[cfg(test)]
            has_textures,
            context,
            origin,
            request,
            output_request,
            options,
            cancel,
            uniform,
            accumulation,
            film,
            film_shape,
            validated_pages: vec![false; pages.len()],
            validated_batch: false,
            #[cfg(test)]
            scoped_submissions: 0,
            pages,
            page_layout,
            failures,
            readback,
            bind,
            render_pipeline,
            optical_resolve,
            photons,
            denoiser,
            denoise_diagnostics: None,
            denoise_mask_png: None,
            denoise_mask: None,
            sample: 0,
            lane: 0,
            sample_cost: None,
            last_batch: 1,
            batch_parameters: None,
            sampling_report: None,
            punctual_diagnostics: Default::default(),
            volume,
            aging,
            flakes,
            photographic: None,
            offset: 0,
            epsilon,
            png: None,
            encoding_preview: false,
            preview_enabled: false,
            preview: None,
            live: Default::default(),
            exr_work: None,
            bloom_work: None,
            exr: None,
            started: Instant::now(),
            environment: 0.0,
            environment_bottom_only: false,
            studio: 1.0,
            #[cfg(test)]
            metrics: (bvh_ms, upload_bytes, upload_ms),
            #[cfg(test)]
            scene_cache_hit: cache_hit,
            #[cfg(test)]
            resident_uploads,
        })
    }
    fn parameters(&self, count: u32) -> Result<Vec<u8>> {
        let mut bytes = scene::reserved(PARAMETER_BYTES)?;
        self.parameters_into(&mut bytes, count)?;
        Ok(bytes)
    }
    /// Encode the shader parameters into the task's reusable buffer, let `patch` adjust the
    /// words a particular kernel owns, and store the result in the path uniform. Ordered
    /// with the next submission, like any `write_buffer`.
    fn write_parameters(&self, count: u32, patch: impl FnOnce(&mut [u8]) -> Result<()>) -> Result<()> {
        let mut bytes = self.parameter_scratch.try_borrow_mut().map_err(|_| gpu("GPU parameter scratch is already in use"))?;
        self.parameters_into(&mut bytes, count)?;
        patch(&mut bytes)?;
        self.context.queue.write_buffer(&self.uniform, 0, &bytes);
        Ok(())
    }
    fn parameters_into(&self, output: &mut Vec<u8>, count: u32) -> Result<()> {
        let mut bytes = std::mem::take(output);
        let result = self.encode_parameters(&mut bytes, count);
        *output = bytes;
        result
    }
    fn encode_parameters(&self, bytes: &mut Vec<u8>, count: u32) -> Result<()> {
        bytes.clear();
        if bytes.capacity() < PARAMETER_BYTES {
            return Err(JobError::new(ErrorCode::LimitExceeded, "GPU parameter upload exceeds its prepaid capacity"));
        }
        for x in [
            self.request.width,
            self.request.height,
            self.sample,
            self.offset,
            self.options.seed,
            self.options.max_depth,
            count,
            u32::from(self.environment_bottom_only),
        ] {
            bytes.extend_from_slice(&x.to_le_bytes());
        }
        let camera = self.request.camera;
        let (right, up, back) = camera.basis();
        let perspective = camera.fov > 0.0;
        // The geometry is rebased on `origin`, not on the camera target: the eye carries the offset.
        let offset = camera.target - self.origin;
        let eye = back * (camera.distance * if perspective { 1.0 } else { 4.0 });
        // Adding an exactly zero offset would still turn a -0.0 component into +0.0.
        let eye = if offset == Vec3::ZERO { eye } else { offset + eye };
        scene::vector(bytes, eye, if perspective { 1.0 } else { 0.0 });
        scene::vector(
            bytes,
            right * camera.half_height() * (f64::from(self.request.width) / f64::from(self.request.height)),
            self.options.lens.map_or(0.0, |l| l.aperture_radius_mm as f32),
        );
        scene::vector(bytes, up * camera.half_height(), self.options.lens.map_or(0.0, |l| l.focus_distance_mm as f32));
        scene::vector(bytes, back, camera.distance as f32);
        scene::vector(
            bytes,
            Vec3::new(f64::from(self.epsilon), f64::from(self.environment), f64::from(self.studio)),
            f32::from(u8::from(self.options.nested_media)),
        );
        let lighting = self.options.lighting.unwrap_or_default();
        scene::vector(
            bytes,
            Vec3::new(lighting.environment[0], lighting.environment[1], lighting.environment[2]),
            if self.options.lighting.is_some() || self.request.environment.is_some() { 1.0 } else { 0.0 },
        );
        scene::vector(
            bytes,
            Vec3::new(
                lighting.directional_lights.iter().count() as f64,
                lighting.punctual_lights.iter().count() as f64,
                f64::from(u8::from(self.options.metal_energy_compensation)),
            ),
            lighting.area_lights.iter().count() as f32,
        );
        for light in lighting.area_lights.iter() {
            let vector = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
            scene::vector(bytes, vector(light.center) - self.origin, light.area() as f32);
            scene::vector(bytes, vector(light.u), 0.0);
            scene::vector(bytes, vector(light.v), 0.0);
            scene::vector(bytes, vector(light.radiance), 0.0);
        }
        bytes.resize(400, 0);
        if let Some(source) = &self.request.environment {
            let info = source.info();
            scene::vector(bytes, Vec3::new(info.rotation_rad.cos(), info.rotation_rad.sin(), info.intensity), 1.0);
        } else {
            scene::vector(bytes, Vec3::ZERO, 0.0);
        }
        if let Some(sun) = lighting.sun {
            scene::vector(bytes, sun.direction(), sun.angular_radius_rad.cos() as f32);
            let [r, g, b] = sun.radiance;
            scene::vector(bytes, Vec3::new(r, g, b), (1.0 / sun.solid_angle()) as f32);
        } else {
            bytes.resize(448, 0);
        }

        let adaptive = self.options.adaptive;
        for value in
            [adaptive.map_or(0, |a| a.pilot_samples), adaptive.map_or(0, |a| a.min_samples), self.options.transmission_samples, self.options.samples]
        {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in [
            adaptive.map_or(0.0, |a| a.relative_error as f32),
            adaptive.map_or(0.0, |a| a.absolute_error as f32),
            adaptive.map_or(0.0, |a| a.coverage_error as f32),
            self.lane as f32,
        ] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for vector in self.volume {
            for value in vector {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        for layer in self.aging {
            for value in layer {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&self.flakes);
        for light in lighting.directional_lights.iter() {
            // Validation rejects zero/nonfinite input; scaled normalization preserves
            // every bounded CPU directional intent, including tiny finite vectors.
            let [x, y, z] = light.direction;
            let scale = x.abs().max(y.abs()).max(z.abs());
            let direction = Vec3::new(x / scale, y / scale, z / scale);
            scene::vector(bytes, direction / direction.len(), light.intensity as f32);
            let [r, g, b] = light.color;
            scene::vector(bytes, Vec3::new(r, g, b), 0.0);
        }
        bytes.resize(PARAMETER_BYTES - PUNCTUAL_PARAMETER_BYTES as usize - 32, 0);
        for light in lighting.punctual_lights.iter() {
            for vector in punctual_parameters(light, self.origin) {
                for value in vector {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
            }
        }
        bytes.resize(PARAMETER_BYTES - 32, 0);
        let weights = self.request.studio_weights.unwrap_or([1.0; 3]);
        for value in [weights[0] as f32, weights[1] as f32, weights[2] as f32, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let page = self.current_page()?;
        // z carries the indirect clamp as f32 bits (zero is off). Validation keeps a set limit a
        // normal f32, so it never rounds to zero here.
        let clamp = self.options.clamp_indirect.map_or(0, |limit| (limit as f32).to_bits());
        for value in [page.start, page.pixels, clamp, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        Ok(())
    }
    fn current_page(&self) -> Result<&image_pages::FilmPage> {
        let index = self.offset / self.page_layout.max_core_pixels();
        self.pages.get(index as usize).ok_or_else(|| gpu("GPU work offset has no admitted image page"))
    }

    fn normalization_samples(&self) -> u32 {
        if self.options.adaptive.is_some() { 1 } else { self.sample }
    }
    fn target_samples(&self) -> u32 {
        self.options.samples + self.options.adaptive.map_or(0, |a| a.pilot_samples)
    }
    fn dispatch(&mut self) -> Result<()> {
        self.cancel.check()?;
        self.context.ensure_available()?;
        // The previous pass has already reached preview publication. Refresh
        // before any tile of the new pass, never between Fresnel strata.
        if self.offset == 0
            && self.lane == 0
            && self.options.caustics.is_some_and(|caustics| caustics.refresh_per_pass)
            && let Some(resources) = &mut self.photons
        {
            resources.ensure_pass(self.sample)?;
        }
        if let Some(resources) = self.photons.as_ref().filter(|resources| !resources.ready()) {
            let parameters = self.parameters(resources.count())?;
            if let Some(resources) = &mut self.photons {
                resources.step(&self.context, &self.uniform, &self.bind, &parameters, &self.cancel)?;
            }
            return Ok(());
        }
        let dispatch_started = Instant::now();
        let pixels = self.request.width * self.request.height;
        let page_index = (self.offset / self.page_layout.max_core_pixels()) as usize;
        let page = self.current_page()?;
        let remaining = page
            .start
            .checked_add(page.pixels)
            .and_then(|end| end.checked_sub(self.offset))
            .ok_or_else(|| gpu("GPU image page work range overflow"))?;
        // Optical hard lights keep per-path scratch for the tile in the film binding
        // (`glass_tile_bytes`): that tile is admitted at MAX_OPTICAL_TILE_PATHS, never MAX_PATHS.
        let tile_limit = if self.optical_resolve.is_some() { dispatch::MAX_OPTICAL_TILE_PATHS } else { dispatch::MAX_PATHS };
        let count = self.dispatch_budget.count(remaining).min(tile_limit).min(self.context.warm.max(dispatch::Kind::Path));
        let context = &self.context;
        self.write_parameters(count, |_| Ok(()))?;
        // Resources and pipelines are fixed for the job, and each film page has its own bind group,
        // so any validation failure of a dispatch shows on the first tile that runs on a page.
        // That one carries the error scopes (three pushes and pops); later tiles and samples skip
        // them, and an uncaptured error still retires the executor, which `wait` reports.
        let scoped = !self.validated_pages.get(page_index).copied().unwrap_or(false);
        let scopes = scoped.then(|| scopes(&context.device));
        let mut encoder = context.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("path tile") });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("path tile"), timestamp_writes: None });
            pass.set_pipeline(&self.render_pipeline);
            pass.set_bind_group(0, &page.bind, &[]);
            pass.dispatch_workgroups(count.div_ceil(PATH_WORKGROUP_SIZE), 1, 1);
        }
        if let Some(resolve) = &self.optical_resolve {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("path optical resolve"), timestamp_writes: None });
            pass.set_pipeline(resolve);
            pass.set_bind_group(0, &page.bind, &[]);
            pass.dispatch_workgroups(count.div_ceil(PATH_WORKGROUP_SIZE), 1, 1);
        }
        let submission = context.queue.submit([encoder.finish()]);
        if let Some(scopes) = scopes {
            checked(scopes)?;
            if let Some(validated) = self.validated_pages.get_mut(page_index) {
                *validated = true;
            }
            #[cfg(test)]
            {
                self.scoped_submissions += 1;
            }
        }
        context.wait(submission, TIMEOUT)?;
        let elapsed = dispatch_started.elapsed();
        self.dispatch_budget.observe(count, elapsed);
        context.warm.remember_for_depth(dispatch::Kind::Path, &self.dispatch_budget, self.options.max_depth);
        self.cancel.check()?;
        if self.offset == 0 && count == pixels {
            self.sample_cost = Some(elapsed);
        }
        self.offset += count;
        if self.offset == pixels {
            self.offset = 0;
            let strata = self.strata();
            self.lane += 1;
            if self.lane == strata {
                self.sample += 1;
                self.lane = 0;
            }
        }
        Ok(())
    }
    /// Fresnel strata the current sample is split into (one dispatch pass each).
    fn strata(&self) -> u32 {
        if self.options.adaptive.is_some_and(|a| self.sample < a.pilot_samples) { 1 } else { self.options.transmission_samples }
    }
    /// How many whole samples the next submission may carry, at most `wanted`. More than one
    /// needs a sample that fits one tile of the current quantum (a sample is then one dispatch,
    /// and the samples of a batch follow each other exactly as separate submissions would),
    /// a single stratum and no caustic prepass, and a measured cost: a batch never exceeds the
    /// dispatch target, never more than doubles the last one, and never `MAX_BATCH_SAMPLES`.
    fn batch_len(&self, wanted: u32) -> u32 {
        let wanted = wanted.min(MAX_BATCH_SAMPLES).min(self.target_samples().saturating_sub(self.sample));
        // `strata()` changes where the adaptive pilot ends: a batch encodes every sample with the
        // eligibility of its first, so it stops at that boundary and the next one starts past it.
        let wanted = match self.options.adaptive {
            Some(adaptive) if self.sample < adaptive.pilot_samples => wanted.min(adaptive.pilot_samples - self.sample),
            _ => wanted,
        };
        let Some(cost) = self.sample_cost.filter(|_| wanted > 1) else { return 1 };
        let pixels = self.request.width * self.request.height;
        let tile_limit = if self.optical_resolve.is_some() { dispatch::MAX_OPTICAL_TILE_PATHS } else { dispatch::MAX_PATHS };
        let fits = self.dispatch_budget.count(pixels).min(tile_limit).min(self.context.warm.max(dispatch::Kind::Path)) >= pixels;
        if !(fits && self.pages.len() == 1 && self.photons.is_none() && self.offset == 0 && self.lane == 0 && self.strata() == 1) {
            return 1;
        }
        let affordable = dispatch::TARGET.as_nanos() / cost.as_nanos().max(1);
        u32::try_from(affordable).unwrap_or(u32::MAX).clamp(1, wanted).min(self.last_batch.saturating_mul(2))
    }
    /// One quantum of work that advances the film by at least a tile, and by up to `max_samples`
    /// whole samples when [`Task::batch_len`] allows: those are encoded into one command buffer,
    /// each with its own parameter image (copied into the uniform ahead of its passes), and
    /// submitted and waited for once. The samples run in the same order with the same random
    /// streams as separate submissions, so the film is bit-for-bit the same. Only a caller that
    /// publishes nothing between those samples may ask for more than one.
    fn dispatch_batch(&mut self, max_samples: u32) -> Result<()> {
        let samples = self.batch_len(max_samples);
        if samples <= 1 {
            self.last_batch = 1;
            return self.dispatch();
        }
        self.cancel.check()?;
        self.context.ensure_available()?;
        let started = Instant::now();
        let pixels = self.request.width * self.request.height;
        let stride = PARAMETER_BYTES.next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize);
        let mut images = scene::reserved(stride * samples as usize)?;
        let first = self.sample;
        let encoded = (0..samples).try_for_each(|index| {
            self.sample = first + index;
            self.append_parameter_image(pixels, &mut images, stride)
        });
        self.sample = first;
        encoded?;
        let context = self.context.clone();
        // The first batch of the job validates its staging buffer and parameter copies; the
        // resources are the same afterwards.
        let scopes = (!self.validated_batch).then(|| scopes(&context.device));
        let staging = match &self.batch_parameters {
            Some(buffer) => buffer.clone(),
            None => {
                let buffer = context.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("path batch parameters"),
                    size: (stride * MAX_BATCH_SAMPLES as usize) as u64,
                    usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.batch_parameters = Some(buffer.clone());
                buffer
            }
        };
        let page = self.current_page()?;
        context.queue.write_buffer(&staging, 0, &images);
        let mut encoder = context.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("path sample batch") });
        for index in 0..u64::from(samples) {
            encoder.copy_buffer_to_buffer(&staging, index * stride as u64, &self.uniform, 0, PARAMETER_BYTES as u64);
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("path tile"), timestamp_writes: None });
            pass.set_pipeline(&self.render_pipeline);
            pass.set_bind_group(0, &page.bind, &[]);
            pass.dispatch_workgroups(pixels.div_ceil(PATH_WORKGROUP_SIZE), 1, 1);
            drop(pass);
            if let Some(resolve) = &self.optical_resolve {
                let mut pass =
                    encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("path optical resolve"), timestamp_writes: None });
                pass.set_pipeline(resolve);
                pass.set_bind_group(0, &page.bind, &[]);
                pass.dispatch_workgroups(pixels.div_ceil(PATH_WORKGROUP_SIZE), 1, 1);
            }
        }
        let submission = context.queue.submit([encoder.finish()]);
        if let Some(scopes) = scopes {
            checked(scopes)?;
            self.validated_batch = true;
            #[cfg(test)]
            {
                self.scoped_submissions += 1;
            }
        }
        context.wait(submission, TIMEOUT)?;
        let elapsed = started.elapsed();
        self.dispatch_budget.observe(pixels.saturating_mul(samples), elapsed);
        context.warm.remember_for_depth(dispatch::Kind::Path, &self.dispatch_budget, self.options.max_depth);
        self.cancel.check()?;
        self.sample_cost = Some(elapsed / samples);
        self.last_batch = samples;
        self.sample += samples;
        Ok(())
    }
    /// Append the parameter image of the current sample, whole film as one tile, padded to `stride`.
    fn append_parameter_image(&self, count: u32, images: &mut Vec<u8>, stride: usize) -> Result<()> {
        let mut scratch = self.parameter_scratch.try_borrow_mut().map_err(|_| gpu("GPU parameter scratch is already in use"))?;
        self.parameters_into(&mut scratch, count)?;
        images.extend_from_slice(scratch.as_slice());
        images.resize(images.len().next_multiple_of(stride), 0);
        Ok(())
    }
    #[cfg(test)]
    fn complete_samples(&mut self, count: u32) -> Result<()> {
        let wanted = self.sample.checked_add(count).ok_or_else(|| gpu("sample counter overflow"))?;
        let maximum = (self.request.width * self.request.height)
            .div_ceil(dispatch::MIN_PATHS)
            .checked_add(self.page_layout.page_count())
            .and_then(|waves| waves.checked_mul(self.options.transmission_samples))
            .and_then(|waves| waves.checked_add(self.photons.as_ref().map_or(0, photons::Resources::maximum_quanta)))
            .and_then(|waves| waves.checked_mul(count))
            .ok_or_else(|| gpu("test sample wave count overflow"))?;
        for _ in 0..maximum {
            if self.sample >= wanted {
                return Ok(());
            }
            self.dispatch_batch(wanted - self.sample)?;
        }
        if self.sample == wanted { Ok(()) } else { Err(gpu("bounded multi-sample test helper did not advance")) }
    }
    #[cfg(test)]
    fn complete_sample(&mut self) -> Result<()> {
        let wanted = self.sample.checked_add(1).ok_or_else(|| gpu("sample counter overflow"))?;
        let maximum = (self.request.width * self.request.height)
            .div_ceil(dispatch::MIN_PATHS)
            .checked_add(self.page_layout.page_count())
            .and_then(|count| count.checked_mul(self.options.transmission_samples))
            .and_then(|count| count.checked_add(self.photons.as_ref().map_or(0, photons::Resources::maximum_quanta)))
            .ok_or_else(|| gpu("test sample wave count overflow"))?;
        for _ in 0..maximum {
            self.dispatch()?;
            if self.sample == wanted {
                return Ok(());
            }
        }
        Err(gpu("bounded full-sample test helper did not advance"))
    }
    fn read_linear(&self) -> Result<Vec<[f32; 4]>> {
        if self.pages.len() == 1 {
            self.read_linear_buffer(&self.accumulation)
        } else {
            self.read_sources(self.pages.iter().map(|page| (&page.accumulation, page.pixels)), false)
        }
    }

    fn read_linear_buffer(&self, source: &wgpu::Buffer) -> Result<Vec<[f32; 4]>> {
        self.read_sources(std::iter::once((source, self.request.width * self.request.height)), false)
    }

    fn read_checkpoint(&self) -> Result<Vec<[f32; 4]>> {
        self.read_sources(self.pages.iter().map(|page| (&page.accumulation, page.pixels)), self.options.adaptive.is_some())
    }

    fn read_sources<'a>(&self, sources: impl Iterator<Item = (&'a wgpu::Buffer, u32)>, adaptive_preview: bool) -> Result<Vec<[f32; 4]>> {
        self.cancel.check()?;
        let expected_pixels = self.request.width * self.request.height;
        let mut values = scene::reserved(expected_pixels as usize)?;
        let pilot = adaptive_preview && self.options.adaptive.is_some_and(|options| self.sample <= options.pilot_samples);
        let mut preview_paths = 0_u64;
        for (source, count) in sources {
            let pixel_bytes = u64::from(count) * 16;
            let read_bytes = pixel_bytes * if adaptive_preview && !pilot { 2 } else { 1 };
            let source_bytes = pixel_bytes * if adaptive_preview { 3 } else { 1 };
            if source_bytes > source.size() {
                return Err(gpu("GPU image page is missing its admitted film planes"));
            }
            self.readback_data(
                read_bytes,
                |encoder| {
                    encoder.copy_buffer_to_buffer(source, if pilot { pixel_bytes } else { 0 }, &self.readback, 0, pixel_bytes);
                    if adaptive_preview && !pilot {
                        encoder.copy_buffer_to_buffer(source, pixel_bytes * 2, &self.readback, pixel_bytes, pixel_bytes);
                    }
                    Ok(())
                },
                |data| {
                    let pixels = data.get(..pixel_bytes as usize).ok_or_else(|| gpu("missing image page readback"))?;
                    let budgets = if adaptive_preview && !pilot {
                        Some(data.get(pixel_bytes as usize..).ok_or_else(|| gpu("missing adaptive preview budgets"))?)
                    } else {
                        None
                    };
                    if adaptive_preview {
                        preview_paths = preview_paths
                            .checked_add(adaptive::preview_paths(self, u64::from(count), budgets)?)
                            .ok_or_else(|| gpu("adaptive preview path count overflow"))?;
                    }
                    for (index, pixel) in pixels.as_chunks::<16>().0.iter().enumerate() {
                        if index % 4096 == 0 {
                            self.cancel.check()?;
                        }
                        let divisor = if adaptive_preview {
                            adaptive::preview_divisor(&self.options, self.sample, budgets.and_then(|bytes| bytes.get(index * 16..index * 16 + 4)))?
                        } else {
                            self.normalization_samples() as f32
                        };
                        let mut value = [0.0; 4];
                        for (v, bytes) in value.iter_mut().zip(pixel.as_chunks::<4>().0) {
                            *v = f32::from_le_bytes(*bytes) / divisor;
                            if !v.is_finite() || *v < 0.0 {
                                return Err(JobError::new(ErrorCode::Internal, "nonfinite or negative path radiance"));
                            }
                        }
                        values.push(value);
                    }
                    Ok(())
                },
            )?;
        }
        if values.len() != expected_pixels as usize {
            return Err(gpu("GPU image readback does not cover the complete trace grid"));
        }
        self.validate_failures(adaptive_preview.then_some(preview_paths))?;
        Ok(values)
    }

    /// Map only the current page/window, and always release the mapping before
    /// another copy or a caller error. No full-image staging buffer is required.
    fn readback_data<T>(
        &self,
        bytes: u64,
        encode: impl FnOnce(&mut wgpu::CommandEncoder) -> Result<()>,
        read: impl FnOnce(&[u8]) -> Result<T>,
    ) -> Result<T> {
        self.cancel.check()?;
        self.context.ensure_available()?;
        if bytes == 0 || bytes > self.readback.size() {
            return Err(gpu("GPU readback range exceeds its admitted page capacity"));
        }
        let context = &self.context;
        let submission = checked_creation(&context.device, || {
            let mut encoder = context.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("path page readback") });
            encode(&mut encoder)?;
            Ok(context.queue.submit([encoder.finish()]))
        })?;
        let slice = self.readback.slice(..bytes);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        context.wait(submission, TIMEOUT)?;
        rx.try_recv().map_err(gpu)?.map_err(gpu)?;
        let result = match slice.get_mapped_range() {
            Ok(data) => read(&data),
            Err(error) => Err(gpu(error)),
        };
        self.readback.unmap();
        self.cancel.check()?;
        result
    }

    /// Gather a global row window without changing the film. A window may cross
    /// any number of pages; each source plane keeps its own page-local stride.
    fn copy_film_range(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        start: u32,
        pixels: u32,
        plane: u32,
        destination: &wgpu::Buffer,
        destination_offset: u64,
    ) -> Result<()> {
        let end = start.checked_add(pixels).ok_or_else(|| gpu("GPU film gather range overflow"))?;
        let destination_end = destination_offset.checked_add(u64::from(pixels) * 16).ok_or_else(|| gpu("GPU film gather byte overflow"))?;
        if pixels == 0 || end > self.request.width * self.request.height || plane >= self.page_layout.planes || destination_end > destination.size() {
            return Err(gpu("GPU film gather exceeds its admitted source or destination"));
        }
        let mut copied = 0_u32;
        for page in &self.pages {
            self.cancel.check()?;
            let page_end = page.start.checked_add(page.pixels).ok_or_else(|| gpu("GPU film page range overflow"))?;
            let first = start.max(page.start);
            let last = end.min(page_end);
            if first >= last {
                continue;
            }
            let source = (u64::from(plane) * u64::from(page.pixels) + u64::from(first - page.start)) * 16;
            let destination_start = destination_offset + u64::from(first - start) * 16;
            let bytes = u64::from(last - first) * 16;
            encoder.copy_buffer_to_buffer(&page.accumulation, source, destination, destination_start, bytes);
            copied = copied.checked_add(last - first).ok_or_else(|| gpu("GPU film gather pixel count overflow"))?;
        }
        if copied != pixels {
            return Err(gpu("GPU film gather does not cover the requested window"));
        }
        Ok(())
    }

    fn validate_failures(&self, preview_paths: Option<u64>) -> Result<()> {
        self.readback_data(
            FAILURE_BYTES,
            |encoder| {
                encoder.copy_buffer_to_buffer(&self.failures, 0, &self.readback, 0, FAILURE_BYTES);
                Ok(())
            },
            |failures| {
                let word = |i: usize| failures.as_chunks::<4>().0.get(i).map_or(0, |w| u32::from_le_bytes(*w));
                if word(7) & 16 != 0 {
                    return Err(JobError::new(ErrorCode::InvalidScene, "rough optical response exceeds GPU arithmetic precision"));
                }
                if word(7) & 8 != 0 {
                    return Err(JobError::new(ErrorCode::InvalidScene, "optical light-event count exceeds the admitted camera depth"));
                }
                if word(7) & 4 != 0 {
                    return Err(JobError::new(ErrorCode::InvalidScene, "caustic photon medium origin or transition is ambiguous"));
                }
                if word(7) & 2 != 0 {
                    return Err(JobError::new(ErrorCode::InvalidScene, "positive-thickness index-matched sheet has no finite grazing optical path"));
                }
                if word(7) != 0 {
                    return Err(JobError::new(ErrorCode::Internal, "nonfinite or negative pilot/production path radiance"));
                }
                self.punctual_diagnostics.set(solidcraft_render::job::PunctualDiagnostics {
                    near_source: u64::from(word(8)) | (u64::from(word(9)) << 32),
                    radiance_limit: u64::from(word(10)) | (u64::from(word(11)) << 32),
                    shadow_offset_crossed: u64::from(word(12)) | (u64::from(word(13)) << 32),
                });
                let failed = u64::from(word(0)) | (u64::from(word(5)) << 32);
                if failed > 0 {
                    let pixels = u64::from(self.request.width) * u64::from(self.request.height);
                    let paths = preview_paths.unwrap_or_else(|| {
                        self.sampling_report.as_ref().map_or(
                            pixels * u64::from(self.sample.max(1)) * u64::from(self.options.transmission_samples),
                            |report| {
                                report.production_samples * u64::from(report.transmission_strata)
                                    + pixels * u64::from(report.pilot_samples_per_pixel)
                            },
                        )
                    });
                    let detail =
                        format!("{failed} of {paths} paths, first at pixel {}, bounce {}, sample {}, code {}", word(1), word(2), word(3), word(4));
                    if !medium_failures_tolerated(failed, paths) {
                        return Err(JobError::new(
                            ErrorCode::InvalidScene,
                            format!(
                                "inconsistent glass medium paths ({detail}): ambiguous boundary origin or invalid containment; overlapping solids or more than 16 nested media are unsupported"
                            ),
                        ));
                    }
                    log::warn!("gpu-path ended {detail} at an unclassifiable glass medium");
                }
                Ok(())
            },
        )
    }
}
use solidcraft_render::job::presentation::Display;

impl ImageWork for Task {
    fn denoise_diagnostics(&self) -> Option<solidcraft_render::job::DenoiseDiagnostics> {
        self.denoise_diagnostics
    }
    fn take_denoise_mask(&mut self) -> Option<Vec<u8>> {
        self.denoise_mask.take()
    }
    fn punctual_diagnostics(&self) -> Option<solidcraft_render::job::PunctualDiagnostics> {
        self.options.lighting.filter(|l| !l.punctual_lights.is_empty()).map(|_| self.punctual_diagnostics.get())
    }

    fn take_preview(&mut self) -> Option<solidcraft_render::job::ImageWorkPreview> {
        self.preview.take()
    }
    fn take_raw_preview(&mut self) -> Option<solidcraft_render::job::ImageWorkRawPreview> {
        self.live.raw.take()
    }
    fn sampling_report(&self) -> Option<solidcraft_render::job::adaptive::SamplingReport> {
        self.sampling_report.clone()
    }
    fn take_linear_exr(&mut self) -> Option<Vec<u8>> {
        self.exr.take()
    }
    fn step(&mut self, units: usize) -> Result<TaskPoll> {
        self.cancel.check()?;
        self.context.ensure_available()?;
        // Direct executor consumers may ignore previews; dropping their old slot
        // here never changes accumulated samples or final output. The image host
        // takes every publication immediately after this quantum.
        self.preview = None;
        self.live.raw = None;
        if let Some(png) = &mut self.denoise_mask_png {
            if let TaskPoll::Complete(bytes) = png.step(units)? {
                self.denoise_mask = Some(bytes);
                self.denoise_mask_png = None;
            }
            return Ok(TaskPoll::Pending(Progress { phase: Phase::Encoding, done: 0, total: u64::from(self.output_request.height) }));
        }
        if let Some(png) = &mut self.png {
            let poll = png.step(units)?;
            if self.encoding_preview
                && let TaskPoll::Complete(png) = poll
            {
                self.png = None;
                self.encoding_preview = false;
                self.preview = Some(solidcraft_render::job::ImageWorkPreview { png, samples_per_pixel: self.sample });
                return Ok(TaskPoll::Pending(Progress {
                    phase: Phase::Running,
                    done: u64::from(self.sample),
                    total: u64::from(self.target_samples()),
                }));
            }
            return Ok(poll);
        }
        if let Some(mut task) = self.photographic.take() {
            if !task.step(units)? {
                let (done, total) = task.progress();
                self.photographic = Some(task);
                return Ok(TaskPoll::Pending(Progress { phase: Phase::Encoding, done, total }));
            }
            self.png = Some(PngTask::new(&self.output_request, task.finish()?, self.cancel.clone())?);
            return Ok(TaskPoll::Pending(Progress { phase: Phase::Encoding, done: 0, total: u64::from(self.output_request.height) }));
        }
        if let Some(mut bloom) = self.bloom_work.take() {
            if !bloom.step(8)? {
                let done = bloom.completed_lines();
                let total = bloom.total_lines();
                self.bloom_work = Some(bloom);
                return Ok(TaskPoll::Pending(Progress { phase: Phase::Encoding, done, total }));
            }
            let (pixels, glow) = bloom.finish()?;
            return self.encode_output(pixels, Some(glow));
        }
        if self.sample < self.target_samples() {
            let before = self.sample;
            // A published checkpoint ends every sample the host follows; only a task that publishes
            // nothing between samples lets submissions carry several. A live job publishes on
            // power-of-two ordinals or when its interval is due, so it chains the samples in
            // between, within the time left before that preview.
            let wanted = if !self.preview_enabled {
                MAX_BATCH_SAMPLES
            } else if self.options.live_preview {
                self.live.chain(self.sample, Instant::now(), self.sample_cost)
            } else {
                1
            };
            self.dispatch_batch(wanted)?;
            if self.sample == 0
                && let Some(resources) = self.photons.as_ref().filter(|resources| !resources.ready())
            {
                return Ok(TaskPoll::Pending(resources.progress()));
            }
            if self.preview_enabled && self.sample > before && self.sample < self.target_samples() {
                // sample advances only after every tile and Fresnel stratum of
                // the pass. Readback cannot observe a partially updated film.
                if self.options.live_preview {
                    // The interactive viewport shows a pass at most every few milliseconds and
                    // on power-of-two ordinals, as raw RGBA8 whenever the GPU reproduces its
                    // presentation. Every other pass is only accumulated.
                    if !self.live.due(self.sample, Instant::now()) {
                        return Ok(TaskPoll::Pending(Progress {
                            phase: Phase::Running,
                            done: u64::from(self.sample),
                            total: u64::from(self.target_samples()),
                        }));
                    }
                    if self.resolve_live_preview()? {
                        return Ok(TaskPoll::Pending(Progress {
                            phase: Phase::Running,
                            done: u64::from(self.sample),
                            total: u64::from(self.target_samples()),
                        }));
                    }
                    self.live.published(Instant::now());
                }
                self.encoding_preview = true;
                let linear = if self.denoised_replaces_film() {
                    self.validate_failures(None)?;
                    Vec::new()
                } else {
                    self.resolve_output(self.read_checkpoint()?)?
                };
                return self.finish_output(linear);
            }
            return Ok(TaskPoll::Pending(Progress { phase: Phase::Running, done: u64::from(self.sample), total: u64::from(self.target_samples()) }));
        }
        if self.sampling_report.is_none() && (self.options.adaptive.is_some() || self.options.transmission_samples != 1) {
            self.sampling_report = Some(adaptive::report(self)?);
        }
        if self.options.denoise_diagnostics && self.denoise_diagnostics.is_none() {
            // Validate raw radiance before publishing a diagnostic. The class
            // pass writes only filter scratch, never the transport accumulator.
            drop(self.read_linear()?);
            let (report, rgba) = self.denoiser.as_ref().ok_or_else(|| gpu("missing denoise diagnostic resources"))?.diagnostics(self)?;
            self.denoise_diagnostics = Some(report);
            self.denoise_mask_png = Some(PngTask::new(&self.output_request, rgba, self.cancel.clone())?);
            return Ok(TaskPoll::Pending(Progress { phase: Phase::Encoding, done: 0, total: u64::from(self.output_request.height) }));
        }
        if self.exr_work.is_none() {
            log::info!("gpu-path {} spp, {:.3} ms/spp", self.sample, self.started.elapsed().as_secs_f64() * 1000.0 / f64::from(self.sample));
        }
        let linear = if let Some(mut work) = self.exr_work.take() {
            if !work.step(4)? {
                let done = work.completed_rows();
                self.exr_work = Some(work);
                return Ok(TaskPoll::Pending(Progress { phase: Phase::Encoding, done, total: u64::from(self.output_request.height) }));
            }
            let (bytes, pixels) = work.finish()?;
            self.exr = Some(bytes);
            pixels
        } else {
            let pixels = if self.denoised_replaces_film() && !self.options.linear_exr {
                self.validate_failures(None)?;
                Vec::new()
            } else {
                self.resolve_output(self.read_linear()?)?
            };
            if self.options.linear_exr {
                self.exr_work = Some(solidcraft_render::job::linear_exr::ExrTask::new(
                    self.output_request.width,
                    self.output_request.height,
                    pixels,
                    self.cancel.clone(),
                )?);
                return Ok(TaskPoll::Pending(Progress { phase: Phase::Encoding, done: 0, total: u64::from(self.output_request.height) }));
            }
            pixels
        };
        self.finish_output(linear)
    }
}
impl Task {
    /// A denoised image is read back only once, from the filter output, which validates it. The raw
    /// film then needs no readback of its own: every sample is checked shader-side (`failures`),
    /// and the failure words are still validated. An adaptive film or a raw EXR master needs it.
    fn denoised_replaces_film(&self) -> bool {
        self.options.denoise && self.denoiser.is_some() && self.options.adaptive.is_none()
    }

    fn resolve_output(&self, linear: Vec<[f32; 4]>) -> Result<Vec<[f32; 4]>> {
        if self.options.supersampling == 1 {
            return Ok(linear);
        }
        solidcraft_render::job::resolve_supersampling(
            self.output_request.width,
            self.output_request.height,
            self.options.supersampling,
            &linear,
            &self.cancel,
        )
    }

    fn finish_output(&mut self, mut linear: Vec<[f32; 4]>) -> Result<TaskPoll> {
        if let Some(denoiser) = self.denoiser.as_ref().filter(|_| self.options.denoise) {
            // The filtered image replaces the film and the raw film is not read back here, so
            // invalid media and nonfinite radiance are caught by the shader-side `failures` words
            // (`validate_failures`) and by the check on the filtered output, never by filtering
            // them away with neighbouring pixels.
            drop(linear);
            linear = self.resolve_output(denoiser.read_filtered(self, self.encoding_preview && self.options.adaptive.is_some())?)?;
        }
        if let Some(options) = self.options.finishing.bloom.filter(|options| options.active()) {
            self.bloom_work = Some(solidcraft_render::job::bloom::BloomTask::new(
                self.output_request.width,
                self.output_request.height,
                linear,
                options,
                self.cancel.clone(),
            )?);
            return Ok(TaskPoll::Pending(Progress {
                phase: Phase::Encoding,
                done: 0,
                total: u64::from(self.output_request.height) * 4 + u64::from(self.output_request.width) * 3,
            }));
        }
        self.encode_output(linear, None)
    }
    /// The CPU presentation of this job. The live display resolve reproduces it on the GPU.
    fn display(&self) -> Display {
        Display {
            finishing: self.options.finishing,
            backdrop: self.options.backdrop,
            width: self.output_request.width,
            height: self.output_request.height,
            exposure: 2.0f64.powf(self.options.exposure_ev),
            tone_map: self.options.tone_map,
            background: self.request.background.map(solidcraft_viewport::surface::srgb8_to_linear),
            transparent: self.request.transparent_background,
        }
    }
    fn encode_output(&mut self, linear: Vec<[f32; 4]>, bloom: Option<Vec<[f32; 3]>>) -> Result<TaskPoll> {
        let encoded_len = linear.len().checked_mul(4).ok_or_else(|| gpu("display byte length overflow"))?;
        if bloom.as_ref().is_some_and(|pixels| pixels.len() != linear.len()) {
            return Err(gpu("bloom and display pixel counts differ"));
        }
        let mut rgba = scene::reserved(encoded_len)?;
        rgba.resize(encoded_len, 0);
        let display = self.display();
        // Pixels are independent: encode contiguous chunks on every core.
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 16);
        let chunk = linear.len().div_ceil(workers).max(1);
        let output_chunk = chunk.checked_mul(4).ok_or_else(|| gpu("display chunk byte length overflow"))?;
        let bloom = bloom.as_deref();
        let cancel = &self.cancel;
        std::thread::scope(|scope| {
            let jobs: Vec<_> = linear
                .chunks(chunk)
                .zip(rgba.chunks_mut(output_chunk))
                .enumerate()
                .map(|(i, (input, output))| {
                    scope.spawn(move || {
                        let offset = i.checked_mul(chunk).ok_or_else(|| gpu("display chunk offset overflow"))?;
                        let glow = bloom_chunk(bloom, offset, input.len())?;
                        display.encode_bloom_at(input, output, cancel, offset, glow)
                    })
                })
                .collect();
            jobs.into_iter()
                .try_for_each(|job| job.join().unwrap_or_else(|_| Err(JobError::new(ErrorCode::Internal, "display encoding worker failed"))))
        })?;
        if self.options.finishing.photographic.active() {
            self.photographic = Some(solidcraft_render::job::photographic::PhotographicTask::new(
                self.output_request.width,
                self.output_request.height,
                rgba,
                linear,
                self.options.finishing.photographic,
                self.cancel.clone(),
            )?);
        } else {
            self.png = Some(PngTask::new(&self.output_request, rgba, self.cancel.clone())?);
        }
        Ok(TaskPoll::Pending(Progress { phase: Phase::Encoding, done: 0, total: u64::from(self.output_request.height) }))
    }
}

/// A malformed intermediate image is a job error, never an indexing panic in a
/// display worker. Also bound addition before constructing the range.
fn bloom_chunk(pixels: Option<&[[f32; 3]]>, offset: usize, count: usize) -> Result<Option<&[[f32; 3]]>> {
    let Some(pixels) = pixels else { return Ok(None) };
    let end = offset.checked_add(count).ok_or_else(|| gpu("bloom chunk range overflow"))?;
    pixels.get(offset..end).map(Some).ok_or_else(|| gpu("bloom chunk is outside the retained image"))
}
