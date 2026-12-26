//! The shared viewport renderer's GPU work on wgpu (the camera, pictures and shading are
//! `solidcraft-viewport`): its render pipelines ([`view`]), pictures drawn with them offscreen
//! ([`capture`]), and display tessellation plans evaluated in a compute shader.
//!
//! Plan evaluation: the surface point and normal at every vertex's parameters, in a compute
//! shader (`tess.wgsl`), the GPU twin of [`TessPlan::node_mesh`]. Shared edge nodes keep their
//! exact positions, so faces still meet exactly; evaluation runs in f32.
//!
//! Use [`TessGpu::new`] with the application's device, or [`TessGpu::headless`] (native only)
//! to open one without a window, as the CLI and tests do. A viewport draws a plan straight from
//! the GPU: [`TessGpu::prepare`] uploads it, [`TessGpu::record`] adds the evaluation to the
//! frame's command encoder, and the render pass reads [`GpuMesh::vertices`] as its vertex buffer
//! with [`GpuMesh::indices`]; nothing comes back to the CPU.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
use scx_nurbs_surface::ParamAxis;
use scx_nurbs_surface::parameter_line::{homogeneous_net, homogeneous_points};
use scx_tess_model::{FacePlan, PlanSurface, TessPlan};
#[cfg(not(target_arch = "wasm32"))]
use solidcraft_values::Mesh;
use solidcraft_values::Vec3;

pub mod capture;
pub mod concurrent;
mod device_lost;
mod environment;
pub mod pbr;
#[cfg(not(target_arch = "wasm32"))]
pub mod select;
#[cfg(test)]
mod test_env;
pub mod view;

pub use device_lost::{DeviceLost, capture_errors};

/// The tessellation compute shader (WGSL).
pub const SHADER: &str = include_str!("../shaders/tess.wgsl");

/// The device feature for a 32-bit float depth buffer with a stencil, which the viewport draws
/// with reversed depth ([`view::reversed_depth`]) where the device has it. A device is opened
/// with it whenever its adapter offers it ([`depth_features`]).
pub const FLOAT_DEPTH_STENCIL: wgpu::Features = wgpu::Features::DEPTH32FLOAT_STENCIL8;

/// The features to open a device on `adapter` with: [`FLOAT_DEPTH_STENCIL`] and indirect draws
/// with a first instance, each if it has it.
pub fn depth_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    adapter.features() & (FLOAT_DEPTH_STENCIL | INDIRECT_DRAWS)
}

/// The device feature for indirect draws that start at an instance: a scene's instanced meshes
/// are drawn a call per pipeline where the device has it (`view::indirect`). Every device the
/// viewport draws on is opened with it when its adapter offers it: the window's (desktop and
/// web) and the offscreen ones ([`depth_features`]).
pub const INDIRECT_DRAWS: wgpu::Features = wgpu::Features::INDIRECT_FIRST_INSTANCE;

/// The window device's request on `adapter`: egui-wgpu's own (`base`) with targeted changes.
/// - Limits: only an adapter that can't meet `base`'s limits gets them lowered to what it offers.
///   Older drivers (Debian 11's Mesa 20.3: 2 colour attachments where wgpu's defaults ask for 8)
///   were refused a device, so no window opened (#22158). Every other adapter keeps `base`'s
///   limits exactly.
/// - Features: `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` where the adapter has it, so the scene
///   can use the 2x and 8x sample counts the adapter supports (WebGPU only guarantees 1x and 4x),
///   and [`FLOAT_DEPTH_STENCIL`] (`DEPTH32FLOAT_STENCIL8`) where the adapter has it, so close
///   perspective views of large assemblies keep 32-bit float reversed-depth precision instead of
///   falling back to 24-bit standard depth.
pub fn window_device_request(adapter: &wgpu::Adapter, base: wgpu::DeviceDescriptor<'static>) -> wgpu::DeviceDescriptor<'static> {
    let offered = adapter.limits();
    let required_limits = if base.required_limits.check_limits(&offered) {
        base.required_limits.clone()
    } else {
        base.required_limits.clone().or_worse_values_from(&offered)
    };
    let required_features =
        base.required_features | (adapter.features() & (wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES | FLOAT_DEPTH_STENCIL));
    wgpu::DeviceDescriptor { required_limits, required_features, ..base }
}

/// The depth format to draw with on `device`: 32-bit float (reversed depth) where it can, with a
/// stencil when `stencil` (the section cap needs one), else 24 bits with a stencil.
pub fn depth_format(device: &wgpu::Device, stencil: bool) -> wgpu::TextureFormat {
    match (stencil, device.features().contains(FLOAT_DEPTH_STENCIL)) {
        (false, _) => wgpu::TextureFormat::Depth32Float,
        (true, true) => wgpu::TextureFormat::Depth32FloatStencil8,
        (true, false) => wgpu::TextureFormat::Depth24PlusStencil8,
    }
}

/// The error a popped error scope caught. Native devices answer at once; a browser's answer
/// comes later, and is not waited for (no error is assumed).
fn popped(f: impl std::future::Future<Output = Option<wgpu::Error>>) -> Option<wgpu::Error> {
    let mut f = std::pin::pin!(f);
    match f.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(e) => e,
        std::task::Poll::Pending => None,
    }
}

/// Error scopes catching what GPU work may raise (popped by [`caught`]).
fn error_scopes(device: &wgpu::Device) -> ErrorScopes {
    ErrorScopes(
        [wgpu::ErrorFilter::OutOfMemory, wgpu::ErrorFilter::Internal, wgpu::ErrorFilter::Validation].map(|f| device.push_error_scope(f)).into(),
    )
}

/// Error scopes that pop last-pushed first however they end: popped by [`caught`], or dropped by
/// an early return (`?`). wgpu panics on a scope popped out of order, and an array of guards drops
/// first-pushed first, so a refused buffer between push and pop failed the whole command, a
/// save included (#24983).
struct ErrorScopes(Vec<wgpu::ErrorScopeGuard>);

impl ErrorScopes {
    /// The scopes, last-pushed first; none are left to pop on drop.
    fn take(&mut self) -> impl Iterator<Item = wgpu::ErrorScopeGuard> {
        std::mem::take(&mut self.0).into_iter().rev()
    }
}

impl Drop for ErrorScopes {
    fn drop(&mut self) {
        self.take().for_each(drop);
    }
}

/// The error to report from several that scopes caught: running out of memory when any scope
/// caught it (the validation errors that follow from a buffer or texture the device refused are
/// secondary), else the first.
pub fn preferred_error(errors: impl IntoIterator<Item = wgpu::Error>) -> Option<wgpu::Error> {
    let mut first = None;
    for error in errors {
        if matches!(error, wgpu::Error::OutOfMemory { .. }) {
            return Some(error);
        }
        first.get_or_insert(error);
    }
    first
}

/// What an error says to the user: "GPU out of memory" for an allocation the device refused,
/// else wgpu's own message.
pub fn describe_error(error: &wgpu::Error) -> String {
    match error {
        wgpu::Error::OutOfMemory { .. } => "GPU out of memory".into(),
        other => other.to_string(),
    }
}

/// The error the scopes caught ([`preferred_error`]).
fn caught_error(mut scopes: ErrorScopes) -> Option<wgpu::Error> {
    // All popped before choosing, so none is left to drop out of order.
    let errors: Vec<_> = scopes.take().filter_map(|scope| popped(scope.pop())).collect();
    preferred_error(errors)
}

/// The error the scopes caught ([`caught_error`]), described.
fn caught(scopes: ErrorScopes) -> Option<String> {
    caught_error(scopes).as_ref().map(describe_error)
}

/// As `create_buffer_init`, without its panic when the device refuses the buffer (out of memory,
/// or a lost device): the buffer is created under error scopes, and a refusal is an error before
/// anything is written to it. The size is padded to [`wgpu::COPY_BUFFER_ALIGNMENT`] (at least
/// one word), as `create_buffer_init` pads it.
pub fn buffer_init(device: &wgpu::Device, label: &str, contents: &[u8], usage: wgpu::BufferUsages) -> Result<wgpu::Buffer> {
    let len = contents.len() as u64;
    let size = (len.div_ceil(wgpu::COPY_BUFFER_ALIGNMENT) * wgpu::COPY_BUFFER_ALIGNMENT).max(wgpu::COPY_BUFFER_ALIGNMENT);
    let scopes = error_scopes(device);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: true });
    if let Some(error) = caught_error(scopes) {
        return Err(GpuError::refused(&error));
    }
    // The whole padded size: a mapped range must be a multiple of the alignment too.
    // The mapped range starts zeroed, so only the contents are copied and the padding stays zero.
    match buffer.get_mapped_range_mut(..size) {
        // `size` is `contents.len()` rounded up, so the head is always within the range.
        Ok(mut mapped) => mapped.slice(..contents.len()).copy_from_slice(contents),
        Err(error) => return Err(GpuError::Render(error.to_string())),
    }
    buffer.unmap();
    Ok(buffer)
}

/// As [`buffer_init`], written through `queue` ahead of its next submit, so the contents are written
/// to upload memory once. A buffer mapped at creation is first filled with zeros there (wgpu-core's
/// `create_buffer`) and then written. Upload memory can be slow for the CPU to write (#7663). The
/// buffer also gets `COPY_DST`; command buffers submitted to `queue` from now on read the contents.
pub fn buffer_write(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, contents: &[u8], usage: wgpu::BufferUsages) -> Result<wgpu::Buffer> {
    let align = wgpu::COPY_BUFFER_ALIGNMENT as usize;
    let size = (contents.len().div_ceil(align) * align).max(align) as u64;
    let scopes = error_scopes(device);
    let usage = usage | wgpu::BufferUsages::COPY_DST;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
    // Whole words; the rest padded with zeros, as `buffer_init` leaves it.
    let (words, rest) = contents.split_at(contents.len() - contents.len() % align);
    if !words.is_empty() {
        queue.write_buffer(&buffer, 0, words);
    }
    if !rest.is_empty() {
        let mut last = [0u8; wgpu::COPY_BUFFER_ALIGNMENT as usize];
        last.iter_mut().zip(rest).for_each(|(to, from)| *to = *from);
        queue.write_buffer(&buffer, words.len() as u64, &last);
    }
    // A refused buffer makes the writes to it fail too: the scopes tell which came first.
    caught(scopes).map_or(Ok(buffer), |error| Err(GpuError::Render(error)))
}

/// The D3D12 shader compiler every wgpu instance starts with (#6756). `WGPU_DX12_COMPILER` names
/// one as wgpu reads it; unset, `auto` or a value wgpu does not know leave the choice to this
/// crate: DXC from the `dxcompiler.dll` beside the program, by its full path, else FXC.
/// wgpu's own `auto` loads `dxcompiler.dll` by name, so Windows takes the first one on `PATH`,
/// whichever program put it there, and DXC 1.8.2505 from such folders (Obsidian's, NVIDIA SDK
/// Manager's) crashed every start. On Windows explicit dynamic DXC choices use the same
/// bundle check, including its companion `dxil.dll`, rather than searching PATH. Looked up
/// once: neither the variable nor the program's folder changes while the app runs.
#[cfg(not(target_arch = "wasm32"))]
pub fn dx12_compiler() -> wgpu::Dx12Compiler {
    static CHOSEN: std::sync::OnceLock<wgpu::Dx12Compiler> = std::sync::OnceLock::new();
    CHOSEN.get_or_init(|| dx12_compiler_for(std::env::var("WGPU_DX12_COMPILER").ok().as_deref(), dxc_beside_program())).clone()
}

/// [`dx12_compiler`] for the variable's value `setting` and the `dxcompiler.dll` beside the
/// program, if there is one.
#[cfg(not(target_arch = "wasm32"))]
fn dx12_compiler_for(setting: Option<&str>, beside_program: Option<std::path::PathBuf>) -> wgpu::Dx12Compiler {
    let parsed = setting.map(str::parse::<wgpu::Dx12Compiler>);
    // Even an explicit dynamic compiler must not opt Windows back into DLL search by name.
    #[cfg(target_os = "windows")]
    if matches!(&parsed, Some(Ok(wgpu::Dx12Compiler::DynamicDxc { .. }))) {
        return dx12_compiler_for(None, beside_program);
    }
    match parsed {
        Some(Ok(wgpu::Dx12Compiler::Auto) | Err(_)) | None => match beside_program.as_deref().and_then(std::path::Path::to_str) {
            Some(dxc_path) => wgpu::Dx12Compiler::DynamicDxc { dxc_path: dxc_path.to_string() },
            None => wgpu::Dx12Compiler::Fxc,
        },
        Some(Ok(named)) => named,
    }
}

/// The `dxcompiler.dll` in the program's own folder, if there is one.
#[cfg(not(target_arch = "wasm32"))]
fn dxc_beside_program() -> Option<std::path::PathBuf> {
    let program = std::env::current_exe().ok()?;
    bundled_dxc(program.parent()?, std::path::Path::is_file, cfg!(target_os = "windows"))
}

/// Pure bundle selection: no working directory or PATH lookup, and an incomplete Windows
/// bundle cannot supply a compiler. The caller provides the file probe for deterministic tests.
#[cfg(not(target_arch = "wasm32"))]
fn bundled_dxc(dir: &std::path::Path, is_file: impl Fn(&std::path::Path) -> bool, windows: bool) -> Option<std::path::PathBuf> {
    if !dir.is_absolute() {
        return None;
    }
    let dll = dir.join("dxcompiler.dll");
    (is_file(&dll) && (!windows || is_file(&dir.join("dxil.dll")))).then_some(dll)
}

/// wgpu's instance settings from the environment, with the D3D12 shader compiler chosen here
/// ([`dx12_compiler`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn instance_descriptor_from_env() -> wgpu::InstanceDescriptor {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    desc.backend_options.dx12.shader_compiler = dx12_compiler();
    desc
}

/// An adapter and device without a window (native only): the first adapter that can open a
/// device under `policy`, which the host passes. wgpu's environment may narrow the backends and pick the
/// D3D12 shader compiler (`WGPU_BACKEND`, `WGPU_DX12_COMPILER`). Every call opens a device of its
/// own, except in this crate's own tests, which share one (`test_env::shared_headless`).
#[cfg(not(target_arch = "wasm32"))]
pub fn open_headless(policy: select::Policy) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    #[cfg(test)]
    {
        test_env::shared_headless(test_env::Sharers::Tests, policy)
    }
    #[cfg(not(test))]
    {
        open_own_headless(policy)
    }
}

/// [`open_headless`]'s adapter and device, opened anew at every call.
#[cfg(not(target_arch = "wasm32"))]
fn open_own_headless(policy: select::Policy) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    select::open_headless_device(policy)
}

#[cfg(not(target_arch = "wasm32"))]
fn open_device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue)> {
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("headless device"),
        // As the window's device: the adapter's own sample counts (8x where it has them, not only
        // WebGPU's guaranteed 1x and 4x), so headless pictures get the best anti-aliasing too.
        required_features: depth_features(adapter) | (adapter.features() & wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES),
        // Never more than the adapter offers: older drivers report fewer colour attachments
        // (2 on Debian 11's Mesa 20.3) than the downlevel defaults' 8; the viewport uses 2.
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()).or_worse_values_from(&adapter.limits()),
        ..Default::default()
    }))
    .map_err(|e| GpuError::Device(e.to_string()))
}

/// Most vertices evaluated in one dispatch (bounds the buffers; larger plans go in batches).
pub const MAX_BATCH: usize = 1 << 20;
const WORKGROUP: u32 = 64;

#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    #[error("no GPU adapter qualifies under the `{0}` policy")]
    NoAdapter(&'static str),
    #[error("{0}")]
    Policy(String),
    #[error("the GPU device could not be opened: {0}")]
    Device(String),
    #[error("the GPU evaluation failed: {0}")]
    Failed(String),
    #[error("the GPU render failed: {0}")]
    Render(String),
    /// The device had no memory for a buffer ([`buffer_init`]).
    #[error("the GPU render failed: GPU out of memory")]
    OutOfMemory,
    #[error("the GPU tessellation pipeline could not be created: {0}")]
    Pipeline(String),
    #[error("not supported yet: {0}")]
    Unsupported(String),
    /// The GPU evaluation has no rule for a plan's pole nodes (a node emitted once per incident
    /// triangle, [`scx_tess_model::PoleNode`]): such a plan is drawn from its CPU mesh.
    #[error("face {face} has pole nodes, which the GPU evaluation does not support yet")]
    PoleNodes { face: u32 },
    #[error("the GPU device was lost (the graphics driver was reset); it can't draw again")]
    DeviceLost,
}

impl GpuError {
    /// What a refused buffer is: running out of memory keeps its own kind, so a caller can tell it
    /// from a device that is gone.
    fn refused(error: &wgpu::Error) -> Self {
        match error {
            wgpu::Error::OutOfMemory { .. } => Self::OutOfMemory,
            other => Self::Render(describe_error(other)),
        }
    }
}

pub type Result<T> = std::result::Result<T, GpuError>;

/// Bytes per evaluated vertex in [`GpuMesh::vertices`]: the position (x, y, z, 1) then the
/// normal (x, y, z, 0), each four f32.
pub const VERTEX_STRIDE: u64 = std::mem::size_of::<[f32; VERTEX_WORDS]>() as u64;
/// Byte offset of the normal within a vertex.
pub const NORMAL_OFFSET: u64 = 16;

/// A plan on the GPU: its inputs, and the buffers the evaluation writes and a render pass
/// reads. Evaluated once [`TessGpu::record`] has run in a submitted encoder.
pub struct GpuMesh {
    /// Per vertex: position and normal (see [`VERTEX_STRIDE`]); a vertex and storage buffer.
    pub vertices: wgpu::Buffer,
    /// The plan's triangles, three u32 vertex indices each.
    pub indices: wgpu::Buffer,
    pub index_count: u32,
    pub vertex_count: u32,
    /// Each vertex's face (its body's face index, [`NumberedPlan::faces`]), for colouring by face.
    pub vertex_face: Vec<u32>,
    /// Per plan (in the order given), its vertices and indices.
    pub parts: Vec<Part>,
    bind: wgpu::BindGroup,
    workgroups: u32,
    // The inputs, kept until the evaluation has run.
    _inputs: [wgpu::Buffer; 4],
}

/// One plan's share of a [`GpuMesh`]: its vertices and its entries in the index buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub vertices: std::ops::Range<u32>,
    pub indices: std::ops::Range<u32>,
}

/// The compute pipeline, ready to evaluate plans on one device.
#[derive(Clone)]
pub struct TessGpu {
    adapter: String,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl TessGpu {
    /// The pipeline on an existing device (`adapter`: its name, for reports). An error (never
    /// a panic) when the device cannot build it, for example where the D3D12 driver's older shader
    /// compiler (FXC) rejects the shader: the caller then builds bodies on the CPU.
    pub fn new(adapter: impl Into<String>, device: wgpu::Device, queue: wgpu::Queue) -> Result<Self> {
        Self::with_shader(adapter, device, queue, SHADER)
    }

    /// [`TessGpu::new`] with another shader source: tests use it to make pipeline creation fail
    /// as it does on a device whose compiler rejects the real shader.
    #[doc(hidden)]
    pub fn with_shader(adapter: impl Into<String>, device: wgpu::Device, queue: wgpu::Queue, shader: &str) -> Result<Self> {
        // Errors here would go to the device's uncaptured-error handler, which panics by default:
        // capture them, so a device that cannot run the shader only loses GPU tessellation.
        let scopes = [wgpu::ErrorFilter::OutOfMemory, wgpu::ErrorFilter::Internal, wgpu::ErrorFilter::Validation].map(|f| device.push_error_scope(f));
        let (pipeline, layout) = Self::build(&device, shader);
        let mut failed = None;
        for scope in scopes.into_iter().rev() {
            if let Some(e) = popped(scope.pop()) {
                failed.get_or_insert(e.to_string());
            }
        }
        if let Some(e) = failed {
            return Err(GpuError::Pipeline(e));
        }
        Ok(TessGpu { adapter: adapter.into(), device, queue, pipeline, layout })
    }

    fn build(device: &wgpu::Device, shader: &str) -> (wgpu::ComputePipeline, wgpu::BindGroupLayout) {
        let module = device
            .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("tessellation"), source: wgpu::ShaderSource::Wgsl(shader.into()) });
        let entry = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let storage = |read_only| wgpu::BufferBindingType::Storage { read_only };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tessellation"),
            entries: &[
                entry(0, wgpu::BufferBindingType::Uniform),
                entry(1, storage(true)),
                entry(2, storage(true)),
                entry(3, storage(true)),
                entry(4, storage(false)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tessellation"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("tessellation"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        (pipeline, layout)
    }

    /// A device of its own, without a window (native only), on the adapter `policy` picks.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn headless(policy: select::Policy) -> Result<Self> {
        let (adapter, device, queue) = open_headless(policy)?;
        Self::new(adapter.get_info().name, device, queue)
    }

    /// The adapter's name, for reports.
    pub fn adapter_name(&self) -> &str {
        &self.adapter
    }

    /// The device the evaluation runs on: a host submits the encoder [`TessGpu::record`] wrote to
    /// on this device's queue, and reads [`GpuMesh::vertices`] from it.
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// The queue of [`TessGpu::device`] (native only).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Evaluate `plan` on the GPU into the mesh of [`TessPlan::node_mesh`] (positions
    /// and normals in f32, fixed edge nodes exact). Blocks until the GPU is done (native).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn evaluate(&self, plan: NumberedPlan<'_>) -> Result<Mesh> {
        let packed = pack(&[plan])?;
        let mut mesh = Mesh::default();
        let mut base = 0usize;
        for chunk in packed.vertices.chunks(MAX_BATCH * VERTEX_WORDS) {
            let n = chunk.len() / VERTEX_WORDS;
            let out = self.run(&packed, chunk, n)?;
            for k in 0..n {
                let at = |i: usize| out.get(8 * k + i).copied().map_or(0.0, f64::from);
                mesh.positions.push(Vec3::new(at(0), at(1), at(2)));
                mesh.normals.push(Vec3::new(at(4), at(5), at(6)));
            }
            base += n;
        }
        if base != packed.count {
            return Err(GpuError::Failed("vertex count mismatch".into()));
        }
        // Fixed nodes exactly (the shader has them in f32), and the plan's topology.
        for (k, p) in packed.fixed {
            if let Some(slot) = mesh.positions.get_mut(k) {
                *slot = p;
            }
        }
        let mut offset = 0u32;
        for (face, f) in plan.faces() {
            let n = u32::try_from(f.uv.len()).map_err(|_| GpuError::Failed("too many vertices".into()))?;
            for t in &f.triangles {
                if t.iter().all(|&i| i < n) {
                    mesh.triangles.push([offset + t[0], offset + t[1], offset + t[2]]);
                    mesh.tri_face.push(face);
                }
            }
            offset += n;
        }
        // Edges at the body's edge indices; an edge the body does not number is left out.
        let edges = plan.edges.iter().filter(|&&n| n != u32::MAX).map(|&n| n as usize + 1).max().unwrap_or(0);
        mesh.edges = vec![Vec::new(); edges];
        mesh.edge_faces = vec![Vec::new(); edges];
        for (slot, line) in plan.plan.edges().into_iter().enumerate() {
            if let Some(out) = number(plan.edges, slot).and_then(|e| mesh.edges.get_mut(e as usize)) {
                *out = line.into_iter().map(point).collect();
            }
        }
        for (slot, faces) in plan.plan.edge_faces().iter().enumerate() {
            if let Some(out) = number(plan.edges, slot).and_then(|e| mesh.edge_faces.get_mut(e as usize)) {
                *out = faces.iter().filter_map(|f| number(plan.faces, f.index())).collect();
            }
        }
        Ok(mesh)
    }

    /// Upload `plan` and create the buffers its evaluation writes; nothing runs until
    /// [`TessGpu::record`]. Refused (so the caller draws its CPU mesh) for a plan with more than
    /// [`MAX_BATCH`] vertices or a face without an evaluable surface.
    pub fn prepare(&self, plan: NumberedPlan<'_>) -> Result<GpuMesh> {
        self.prepare_many(&[plan])
    }

    /// Like [`TessGpu::prepare`] for several plans at once: one upload, one buffer and one
    /// dispatch for all of them (a viewport's whole scene), each plan's vertices and triangles in
    /// [`GpuMesh::parts`]. Refused past [`MAX_BATCH`] vertices in all.
    pub fn prepare_many(&self, plans: &[NumberedPlan<'_>]) -> Result<GpuMesh> {
        let packed = pack(plans)?;
        if packed.count > MAX_BATCH {
            return Err(GpuError::Unsupported(format!("{} vertices in one dispatch", packed.count)));
        }
        let (d, queue) = (&self.device, &self.queue);
        let count = word(packed.count)?;
        let words = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let floats = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let params = tess_buffer::<[u32; 4]>(d, queue, "tess params", words(&[count, 0, 0, 0]), wgpu::BufferUsages::UNIFORM)?;
        let surfaces = tess_buffer::<[u32; SURFACE_WORDS]>(d, queue, "tess surfaces", words(&packed.surfaces), wgpu::BufferUsages::STORAGE)?;
        let data = tess_buffer::<f32>(d, queue, "tess data", floats(&packed.data), wgpu::BufferUsages::STORAGE)?;
        let verts = tess_buffer::<[u32; VERTEX_WORDS]>(d, queue, "tess vertices", words(&packed.vertices), wgpu::BufferUsages::STORAGE)?;
        let vertices = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tess mesh vertices"),
            size: (packed.count.max(1) as u64) * VERTEX_STRIDE,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let mut tri: Vec<u32> = Vec::new();
        let mut vertex_face = Vec::with_capacity(packed.count);
        let mut parts = Vec::with_capacity(plans.len());
        let mut offset = 0u32;
        for plan in plans {
            let (v0, i0) = (offset, word(tri.len())?);
            for (face, f) in plan.faces() {
                let n = word(f.uv.len())?;
                for t in f.triangles.iter().filter(|t| t.iter().all(|&i| i < n)) {
                    tri.extend([offset + t[0], offset + t[1], offset + t[2]]);
                }
                vertex_face.extend(std::iter::repeat_n(face, f.uv.len()));
                offset += n;
            }
            parts.push(Part { vertices: v0..offset, indices: i0..word(tri.len())? });
        }
        let indices = tess_buffer::<u32>(d, queue, "tess mesh indices", words(&tri), wgpu::BufferUsages::INDEX)?;
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tess mesh"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: surfaces.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: data.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: verts.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: vertices.as_entire_binding() },
            ],
        });
        Ok(GpuMesh {
            vertices,
            indices,
            index_count: word(tri.len())?,
            vertex_count: count,
            vertex_face,
            parts,
            bind,
            workgroups: if packed.surfaces.is_empty() { 0 } else { count.div_ceil(WORKGROUP) },
            _inputs: [params, surfaces, data, verts],
        })
    }

    /// Add `mesh`'s evaluation to `encoder` (one dispatch, no wait, nothing read back): once the
    /// encoder is submitted, render passes after it read the evaluated vertices.
    pub fn record(&self, encoder: &mut wgpu::CommandEncoder, mesh: &GpuMesh) {
        if mesh.workgroups == 0 {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("tess mesh"), timestamp_writes: None });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &mesh.bind, &[]);
        pass.dispatch_workgroups(mesh.workgroups, 1, 1);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn run(&self, packed: &PackedPlans, vertices: &[u32], n: usize) -> Result<Vec<f32>> {
        if n == 0 || packed.surfaces.is_empty() {
            return Ok(Vec::new());
        }
        let d = &self.device;
        let bytes_u32 = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let bytes_f32 = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let count = u32::try_from(n).map_err(|_| GpuError::Failed("batch too large".into()))?;
        let queue = &self.queue;
        let params = tess_buffer::<[u32; 4]>(d, queue, "tess params", bytes_u32(&[count, 0, 0, 0]), wgpu::BufferUsages::UNIFORM)?;
        let surfaces = tess_buffer::<[u32; SURFACE_WORDS]>(d, queue, "tess surfaces", bytes_u32(&packed.surfaces), wgpu::BufferUsages::STORAGE)?;
        let data = tess_buffer::<f32>(d, queue, "tess data", bytes_f32(&packed.data), wgpu::BufferUsages::STORAGE)?;
        let verts = tess_buffer::<[u32; VERTEX_WORDS]>(d, queue, "tess vertices", bytes_u32(vertices), wgpu::BufferUsages::STORAGE)?;
        let size = (n as u64) * VERTEX_STRIDE;
        let out = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tess out"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tess read"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tess"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: surfaces.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: data.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: verts.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: out.as_entire_binding() },
            ],
        });
        let mut enc = d.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("tess") });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("tess"), timestamp_writes: None });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(count.div_ceil(WORKGROUP), 1, 1);
        }
        enc.copy_buffer_to_buffer(&out, 0, &read, 0, size);
        self.queue.submit([enc.finish()]);
        let slice = read.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        d.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| GpuError::Failed(e.to_string()))?;
        rx.recv().map_err(|e| GpuError::Failed(e.to_string()))?.map_err(|e| GpuError::Failed(e.to_string()))?;
        let bytes = slice.get_mapped_range().map_err(|e| GpuError::Failed(e.to_string()))?;
        let values = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        drop(bytes);
        read.unmap();
        Ok(values)
    }
}

/// Words per vertex: u, v (f32 bits), surface, flags, then a vec4 position.
pub const VERTEX_WORDS: usize = 8;
/// Words per surface header (matches `Surface` in the shader).
pub const SURFACE_WORDS: usize = 12;

// Each empty binding still needs a whole element of its packed shader representation.
fn tess_buffer<T>(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, mut contents: Vec<u8>, usage: wgpu::BufferUsages) -> Result<wgpu::Buffer> {
    contents.resize(contents.len().max(std::mem::size_of::<T>()), 0);
    buffer_write(device, queue, label, &contents, usage)
}

/// Plans as the tessellation shader reads them: exactly what [`TessGpu::prepare_many`] uploads
/// (and [`TessGpu::evaluate`] dispatches), so a host or a test can see and compare it.
#[derive(Clone, Debug, PartialEq)]
pub struct PackedPlans {
    /// One header of [`SURFACE_WORDS`] words per surface, every plan's in turn (`Surface` in the
    /// shader): its kind, degrees, counts, and where its numbers start in [`PackedPlans::data`].
    pub surfaces: Vec<u32>,
    /// The surfaces' numbers in f32: plane frames, knots and homogeneous control
    /// points.
    pub data: Vec<f32>,
    /// [`VERTEX_WORDS`] words per vertex: u and v (f32 bits), the surface, flags (flipped,
    /// pinned), then a pinned position (f32 bits) and a pad.
    pub vertices: Vec<u32>,
    /// The vertices in all.
    pub count: usize,
    /// Exact positions of fixed vertices (index in the evaluated order), for the blocking
    /// [`TessGpu::evaluate`] to restore after the f32 evaluation (native only).
    #[cfg(not(target_arch = "wasm32"))]
    pub fixed: Vec<(usize, Vec3)>,
}

impl PackedPlans {
    /// `plans` packed as one: their surfaces one after another, each face's surface index offset
    /// by the surfaces of the plans before it. Refused for a face without an evaluable surface or
    /// with pole nodes ([`GpuError::PoleNodes`]), and for a surface index past its plan's.
    pub fn of(plans: &[NumberedPlan<'_>]) -> Result<PackedPlans> {
        pack(plans)
    }
}

/// Check that the GPU evaluator supports every face without packing the plan's vertices.
/// Hosts call this before choosing GPU tessellation, so unsupported plans keep their CPU mesh.
pub fn validate_plan(plan: NumberedPlan<'_>) -> Result<()> {
    for (number, face) in plan.faces() {
        face_surface(plan.plan, number, face)?;
    }
    Ok(())
}

/// A display plan with its body's numbering of the faces and edges in it: `faces[id.index()]`
/// is the body's index of face `id`, `edges[id.index()]` of edge `id`. An id the body does
/// not number (`u32::MAX`, or past the end) is left out: its face's share and its edge.
#[derive(Clone, Copy, Debug)]
pub struct NumberedPlan<'a> {
    pub plan: &'a TessPlan,
    pub faces: &'a [u32],
    pub edges: &'a [u32],
}

impl<'a> NumberedPlan<'a> {
    /// Each face of the plan the body numbers, with its index, in the plan's order.
    fn faces(self) -> impl Iterator<Item = (u32, &'a FacePlan)> + 'a {
        let numbers = self.faces;
        self.plan.faces.iter().filter_map(move |f| number(numbers, f.face.index()).map(|n| (n, f)))
    }

    /// The nodes of the faces the body numbers.
    pub fn vertex_count(self) -> usize {
        self.faces().map(|(_, f)| f.uv.len()).sum()
    }
}

/// The number `map` gives `index`; `None` for none.
fn number(map: &[u32], index: usize) -> Option<u32> {
    map.get(index).copied().filter(|&n| n != u32::MAX)
}

fn face_surface(plan: &TessPlan, number: u32, face: &FacePlan) -> Result<u32> {
    if !face.poles.is_empty() {
        return Err(GpuError::PoleNodes { face: number });
    }
    let surface = face.surface.ok_or_else(|| GpuError::Unsupported("a face without an evaluable surface".into()))?;
    match plan.surfaces.get(surface as usize) {
        None => Err(GpuError::Failed("surface index out of range".into())),
        Some(_) => Ok(surface),
    }
}

fn word(x: usize) -> Result<u32> {
    u32::try_from(x).map_err(|_| GpuError::Failed("plan too large".into()))
}

fn push3(data: &mut Vec<f32>, v: [f64; 3]) {
    data.extend(v.map(|x| x as f32));
}

/// scx's point as the value crate's.
fn point(p: scx_num::vector3d::Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// The controls of `net` in homogeneous form (`w P`, `w`) in the shader's order (u fastest:
/// control `(i, j)` at `j·nu + i`), with the counts along u and v.
fn shader_net(net: &scx_nurbs_surface::NurbsSurface<3>) -> Result<([usize; 2], Vec<[f64; 4]>)> {
    let count = |axis| net.knots(axis).len().checked_sub(net.degree(axis) + 1);
    let (Some(nu), Some(nv)) = (count(ParamAxis::U), count(ParamAxis::V)) else {
        return Err(GpuError::Failed("a net with too few knots".into()));
    };
    // scx's net is u outer: control (i, j) at i·nv + j.
    let h = homogeneous_net(net);
    if h.len() != nu * nv {
        return Err(GpuError::Failed("a net whose controls do not match its knots".into()));
    }
    let ctrl = (0..nv).flat_map(|j| (0..nu).map(move |i| i * nv + j)).filter_map(|k| h.get(k).copied()).collect();
    Ok(([nu, nv], ctrl))
}

/// Several plans as one: their surfaces one after another, each face's surface index offset by
/// the surfaces of the plans before it.
fn pack(plans: &[NumberedPlan<'_>]) -> Result<PackedPlans> {
    let mut surfaces = Vec::with_capacity(plans.iter().map(|p| p.plan.surfaces.len()).sum::<usize>() * SURFACE_WORDS);
    let mut data: Vec<f32> = Vec::new();
    for s in plans.iter().flat_map(|p| &p.plan.surfaces) {
        let mut head = [0u32; SURFACE_WORDS];
        match s {
            PlanSurface::Plane { origin, du, dv } => {
                head[0] = 0;
                head[8] = word(data.len())?;
                push3(&mut data, [origin.x, origin.y, origin.z]);
                push3(&mut data, [du.x, du.y, du.z]);
                push3(&mut data, [dv.x, dv.y, dv.z]);
            }
            PlanSurface::Nurbs { net, closed } => {
                let (count, ctrl) = shader_net(net)?;
                head[0] = 1;
                head[11] = u32::from(closed[0]) | (u32::from(closed[1]) << 1);
                head[1] = word(net.degree(ParamAxis::U))?;
                head[2] = word(net.degree(ParamAxis::V))?;
                head[3] = word(count[0])?;
                head[4] = word(count[1])?;
                head[5] = word(data.len())?;
                data.extend(net.knots(ParamAxis::U).iter().map(|k| *k as f32));
                head[6] = word(data.len())?;
                data.extend(net.knots(ParamAxis::V).iter().map(|k| *k as f32));
                head[7] = word(data.len())?;
                data.extend(ctrl.iter().flat_map(|h| h.map(|x| x as f32)));
            }
            PlanSurface::Revolved { profile, origin, axis, angle, closed, placement } => {
                // The shader's REVOLVED form: the profile as a one-row B-spline (its degree and
                // count in pu, nu), then the axis's point and direction and the placement as a
                // row-major 3×4 matrix; `swap` when the angle is the u parameter.
                let ctrl = homogeneous_points(profile);
                head[0] = 2;
                head[1] = word(profile.degree())?;
                head[3] = word(ctrl.len())?;
                head[5] = word(data.len())?;
                data.extend(profile.knots().iter().map(|k| *k as f32));
                head[7] = word(data.len())?;
                data.extend(ctrl.iter().flat_map(|h| h.map(|x| x as f32)));
                head[8] = word(data.len())?;
                push3(&mut data, [origin.x, origin.y, origin.z]);
                let k = axis.as_vec();
                push3(&mut data, [k.x, k.y, k.z]);
                let (x, y, z, t) = (placement.x_axis(), placement.y_axis(), placement.z_axis(), placement.translation_part());
                for row in [[x.x, y.x, z.x, t.x], [x.y, y.y, z.y, t.y], [x.z, y.z, z.z, t.z]] {
                    data.extend(row.map(|v| v as f32));
                }
                head[9] = u32::from(*angle == ParamAxis::U);
                // Not mirrored: the plan's `flip` already carries a reflection (scx PF4705, swap
                // sc-911 G18), and the app computes no geometry of its own here.
                head[10] = 0;
                head[11] = u32::from(*closed);
            }
        }
        surfaces.extend(head);
    }
    let mut vertices = Vec::with_capacity(plans.iter().map(|p| p.vertex_count()).sum::<usize>() * VERTEX_WORDS);
    #[cfg(not(target_arch = "wasm32"))]
    let mut fixed = Vec::new();
    let mut count = 0usize;
    let mut base = 0u32;
    for plan in plans {
        for (number, f) in plan.faces() {
            let surface = base + face_surface(plan.plan, number, f)?;
            for (k, uv) in f.uv.iter().enumerate() {
                let pinned = f.fixed.get(k).copied().map(point);
                let flags = u32::from(f.flip) | if pinned.is_some() { 2 } else { 0 };
                let p = pinned.unwrap_or(Vec3::ZERO);
                vertices.extend([
                    (uv.x as f32).to_bits(),
                    (uv.y as f32).to_bits(),
                    surface,
                    flags,
                    (p.x as f32).to_bits(),
                    (p.y as f32).to_bits(),
                    (p.z as f32).to_bits(),
                    0,
                ]);
                if let Some(p) = pinned {
                    #[cfg(not(target_arch = "wasm32"))]
                    fixed.push((count, p));
                    #[cfg(target_arch = "wasm32")]
                    let _ = p;
                }
                count += 1;
            }
        }
        base += word(plan.plan.surfaces.len())?;
    }
    Ok(PackedPlans {
        surfaces,
        data,
        vertices,
        count,
        #[cfg(not(target_arch = "wasm32"))]
        fixed,
    })
}

#[cfg(test)]
mod tests;
