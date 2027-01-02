//! Bounded wavefront work, stepped one complete pass at a time by the image host.
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
pub(super) type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub(super) type V3 = [f32; 3];
/// Pop both setup scopes even when allocation failed. An invalid resource
/// can also trigger a validation error in a later binding; report the
/// original allocation failure rather than that secondary symptom.
fn finish_setup_scopes(validation: wgpu::ErrorScopeGuard, allocation: wgpu::ErrorScopeGuard) -> Result<()> {
    let validation = validation.pop();
    let allocation = allocation.pop();
    let validation = pollster::block_on(validation);
    let allocation = pollster::block_on(allocation);
    match allocation.or(validation) {
        Some(error) => Err(error.into()),
        None => Ok(()),
    }
}

fn aging_program() -> Result<&'static str> {
    // Reuse the exact periodic mask code; the subsequent legacy closure is
    // specific to the other Triangle ABI and is never imported here.
    include_str!("../path/aging.wgsl")
        .split_once("fn aged_surface(")
        .map(|(shared, _)| shared)
        .ok_or_else(|| "missing legacy aging mask boundary".into())
}

const SHADER: &str = concat!(
    include_str!("wavefront.wgsl"),
    "\n",
    include_str!("smooth_interface.wgsl"),
    "\n",
    include_str!("rough_interface.wgsl"),
    "\n",
    include_str!("hdr_stub.wgsl")
);
pub(super) const LIGHT_CAP: usize = 16;
use super::geometry_admission::{NODE_BYTES, TRIANGLE_BYTES};

#[derive(Clone, Copy)]
pub(super) enum Light {
    Rectangle { position: V3, half_u: V3, half_v: V3, radiance: V3 },
    Punctual { position: V3, strength: V3, reference_sq: f32, minimum_sq: f32, axis: V3, cone: Option<[f32; 2]> },
}
pub(super) struct Studio {
    pub(super) environment: V3,
    pub(super) lights: Vec<Light>,
    pub(super) glossy_direct_mis: bool,
}
#[derive(Clone, Copy)]
pub(super) struct Triangle {
    pub(super) capture_index: u32, // CPU layout permutation; never serialized
    pub(super) occurrence: u32,
    pub(super) ggx_alpha: f32,
    pub(super) dielectric_f0: f32,
    pub(super) passive_stage: bool,
    pub(super) multiple_scattering: bool,
    pub(super) caustic_receiver_front: bool,
    pub(super) brush: [f32; 4],
    pub(super) vertices: [V3; 3],
    pub(super) color: [f32; 4],
    pub(super) normals: [V3; 3],
    pub(super) optics_or_coat: [f32; 4],
}
#[derive(Clone, Copy, Default)]
struct Node {
    lo: V3,
    hi: V3,
    start: u32,
    count: u32,
}

pub(super) fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] - b[i])
}
pub(super) fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub(super) fn dot(a: V3, b: V3) -> f32 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
fn words(v: &mut Vec<u8>, values: impl IntoIterator<Item = f32>) {
    for x in values {
        v.extend_from_slice(&x.to_le_bytes());
    }
}
pub(super) fn vec4(v: &mut Vec<u8>, a: V3, w: f32) {
    words(v, a.into_iter().chain([w]));
}

fn build_node(tri: &mut [Triangle], nodes: &mut Vec<Node>, at: usize, base: u32) {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for t in tri.iter() {
        for v in t.vertices {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
    }
    let mut node = Node { lo, hi, start: base, count: tri.len() as u32 };
    if tri.len() > 4 {
        let span = sub(hi, lo);
        let mut axis = 0;
        for i in 1..3 {
            if span[i] > span[axis] {
                axis = i;
            }
        }
        let centroid = |t: &Triangle| t.vertices.iter().map(|v| v[axis]).sum::<f32>();
        let m = tri.len() / 2;
        tri.select_nth_unstable_by(m, |a, b| centroid(a).total_cmp(&centroid(b)));
        node.start = nodes.len() as u32;
        node.count = 0;
        nodes.extend([Node::default(); 2]);
        let (left, right) = tri.split_at_mut(m);
        build_node(left, nodes, node.start as usize, base);
        build_node(right, nodes, node.start as usize + 1, base + m as u32);
    }
    nodes[at] = node;
}
fn build_layout(triangles: &mut [Triangle]) -> Result<Vec<u8>> {
    let mut nodes = Vec::new();
    nodes.try_reserve_exact(triangles.len() * 2)?;
    nodes.push(Node::default());
    build_node(triangles, &mut nodes, 0, 0);
    let mut tree = Vec::new();
    tree.try_reserve_exact(nodes.len() * NODE_BYTES as usize)?;
    for n in nodes {
        words(&mut tree, n.lo);
        tree.extend_from_slice(&n.start.to_le_bytes());
        words(&mut tree, n.hi);
        tree.extend_from_slice(&n.count.to_le_bytes());
    }
    Ok(tree)
}
fn pack_triangles(len: usize, triangles: impl IntoIterator<Item = Triangle>) -> Result<Vec<u8>> {
    let mut geom = Vec::new();
    geom.try_reserve_exact(len * TRIANGLE_BYTES as usize)?;
    for t in triangles {
        for (index, v) in t.vertices.into_iter().enumerate() {
            vec4(
                &mut geom,
                v,
                match index {
                    0 => t.occurrence as f32,
                    1 => t.ggx_alpha,
                    _ => f32::from(u8::from(t.multiple_scattering)),
                },
            );
        }
        words(&mut geom, t.color);
        words(&mut geom, t.brush);
        for (index, n) in t.normals.into_iter().enumerate() {
            let metadata = match index {
                0 => t.dielectric_f0,
                1 => f32::from(u8::from(t.passive_stage)),
                2 => f32::from(u8::from(t.caustic_receiver_front)),
                _ => 0.0,
            };
            vec4(&mut geom, n, metadata);
        }
        words(&mut geom, t.optics_or_coat);
    }
    Ok(geom)
}
fn pack(mut triangles: Vec<Triangle>) -> Result<(Vec<u8>, Vec<u8>)> {
    let tree = build_layout(&mut triangles)?;
    Ok((pack_triangles(triangles.len(), triangles)?, tree))
}

const LAYOUT_TRIANGLES: usize = 8_192;
const LAYOUT_BYTES: usize = 1 << 20;
/// At most one resident entry and one new entry during replacement. This
/// reservation is outside, and deducted from, the normal host job budget.
pub(super) const LAYOUT_RESERVE_BYTES: u64 = 2 * LAYOUT_BYTES as u64;
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct LayoutStats {
    pub bvh_builds: u64,
    pub layout_hits: u64,
    pub bypasses: u64,
    pub triangle_records_packed: u64,
    pub tree_buffers_prepared: u64,
    pub retained_bytes: usize,
}
#[derive(Default)]
pub struct LayoutCache {
    state: Mutex<LayoutState>,
}
#[derive(Default)]
struct LayoutState {
    stats: LayoutStats,
    entry: Option<LayoutEntry>,
}
struct LayoutEntry {
    key: Vec<[u32; 10]>,
    order: Vec<u32>,
    tree: Vec<u8>,
}
fn geometry_key(t: &Triangle) -> [u32; 10] {
    [
        t.occurrence,
        t.vertices[0][0].to_bits(),
        t.vertices[0][1].to_bits(),
        t.vertices[0][2].to_bits(),
        t.vertices[1][0].to_bits(),
        t.vertices[1][1].to_bits(),
        t.vertices[1][2].to_bits(),
        t.vertices[2][0].to_bits(),
        t.vertices[2][1].to_bits(),
        t.vertices[2][2].to_bits(),
    ]
}
impl LayoutCache {
    pub fn snapshot(&self) -> std::result::Result<LayoutStats, &'static str> {
        self.state.lock().map(|s| s.stats).map_err(|_| "Penumbra layout cache poisoned")
    }
    fn pack(&self, mut triangles: Vec<Triangle>, eligible: bool) -> Result<(Vec<u8>, Vec<u8>)> {
        let n = triangles.len();
        if !eligible || n > LAYOUT_TRIANGLES {
            let data = pack(triangles)?;
            let mut s = self.state.lock().map_err(|_| "Penumbra layout cache poisoned")?;
            s.stats.bypasses += 1;
            s.stats.bvh_builds += 1;
            s.stats.triangle_records_packed += n as u64;
            s.stats.tree_buffers_prepared += 1;
            return Ok(data);
        }
        let mut s = self.state.lock().map_err(|_| "Penumbra layout cache poisoned")?;
        if let Some(e) = &s.entry
            && e.key.len() == n
            && triangles.iter().map(geometry_key).eq(e.key.iter().copied())
        {
            // No old appearance travels through the cache. Use the permutation
            // against the new capture and reserve this job's private BVH bytes.
            let geom = pack_triangles(n, e.order.iter().map(|&i| triangles[i as usize]))?;
            let mut tree = Vec::new();
            tree.try_reserve_exact(e.tree.len())?;
            tree.extend_from_slice(&e.tree);
            s.stats.layout_hits += 1;
            s.stats.triangle_records_packed += n as u64;
            s.stats.tree_buffers_prepared += 1;
            return Ok((geom, tree));
        }
        let mut key = Vec::new();
        key.try_reserve_exact(n)?;
        key.extend(triangles.iter().map(geometry_key));
        for (i, t) in triangles.iter_mut().enumerate() {
            t.capture_index = i as u32;
        }
        let tree = build_layout(&mut triangles)?;
        let mut order = Vec::new();
        order.try_reserve_exact(n)?;
        order.extend(triangles.iter().map(|t| t.capture_index));
        let geom = pack_triangles(n, triangles)?;
        let bytes = key.capacity() * std::mem::size_of::<[u32; 10]>() + order.capacity() * 4 + tree.capacity();
        if bytes <= LAYOUT_BYTES {
            let mut retained_tree = Vec::new();
            retained_tree.try_reserve_exact(tree.len())?;
            retained_tree.extend_from_slice(&tree);
            let actual = key.capacity() * std::mem::size_of::<[u32; 10]>() + order.capacity() * 4 + retained_tree.capacity();
            if actual <= LAYOUT_BYTES {
                s.entry = Some(LayoutEntry { key, order, tree: retained_tree });
                s.stats.retained_bytes = actual;
            }
        }
        s.stats.bvh_builds += 1;
        s.stats.triangle_records_packed += n as u64;
        s.stats.tree_buffers_prepared += 1;
        Ok((geom, tree))
    }
}

pub(super) fn pack_lights(studio: Option<&Studio>) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    if let Some(studio) = studio {
        let bounded = |v: V3| v.into_iter().all(|v| v.is_finite() && v.abs() <= 10_000.0);
        let nonnegative = |v: V3| bounded(v) && v.into_iter().all(|v| v >= 0.0);
        if studio.lights.len() > LIGHT_CAP || !nonnegative(studio.environment) {
            return Err("studio exceeds 16 lights or has invalid environment radiance".into());
        }
        for light in &studio.lights {
            if let Light::Punctual { position, strength, reference_sq, minimum_sq, axis, cone } = *light {
                if !bounded(position)
                    || !nonnegative(strength)
                    || !reference_sq.is_finite()
                    || !minimum_sq.is_finite()
                    || minimum_sq <= 0.0
                    || reference_sq < minimum_sq
                    || !bounded(axis)
                    || cone.is_some_and(|[out, inner]| !out.is_finite() || !inner.is_finite() || inner <= out)
                {
                    return Err("invalid or unrepresentable punctual emitter".into());
                }
                // Fourth component zero marks a point; it cannot be hit by
                // camera/BSDF continuations or enter area-light MIS.
                vec4(&mut data, position, 0.0);
                vec4(&mut data, strength, 0.0);
                vec4(&mut data, axis, minimum_sq);
                let [out, inner] = cone.unwrap_or([0.0, 1.0]);
                vec4(&mut data, [reference_sq, out, inner], f32::from(u8::from(cone.is_some())));
                continue;
            }
            let (pos, rgb, u, v, area) = match *light {
                Light::Rectangle { position, half_u, half_v, radiance } => {
                    let n = cross(half_u, half_v);
                    let area = 4.0 * dot(n, n).sqrt();
                    if !bounded(half_u)
                        || !bounded(half_v)
                        || !(0.000001..=1.0e8).contains(&area)
                        || dot(half_u, half_v).abs() > 0.0001 * dot(half_u, half_u).sqrt() * dot(half_v, half_v).sqrt()
                    {
                        return Err("rectangle needs finite perpendicular axes and nonzero area".into());
                    }
                    (position, radiance, half_u, half_v, area)
                }
                Light::Punctual { .. } => return Err("punctual emitter reached the area light packing".into()),
            };
            if !bounded(pos) || !nonnegative(rgb) {
                return Err("invalid light position, intensity or radiance".into());
            }
            vec4(&mut data, pos, area);
            vec4(&mut data, rgb, f32::from(u8::from(studio.glossy_direct_mis)));
            vec4(&mut data, u, 0.0);
            vec4(&mut data, v, 0.0);
        }
    }
    data.resize(64 * LIGHT_CAP, 0);
    data.extend_from_slice(include_bytes!("ggx-energy.bin"));
    Ok(data)
}

pub(super) struct BondDiagnosticHit {
    pub(super) occurrence: u32,
    pub(super) ordinal: usize,
    pub(super) point: V3,
    pub(super) bond_ordinal: Option<usize>,
}

pub(super) struct Device {
    importance_lights: bool,
    occlusion_hint: bool,
    pub(super) benchmark_panels: Option<Box<[solidcraft_render::job::AreaLight]>>,
    pub(super) info: wgpu::AdapterInfo,
    healthy: Arc<AtomicBool>,
    device: wgpu::Device,
    queue: wgpu::Queue,
}
impl Device {
    pub(super) fn open() -> Result<Self> {
        Self::open_with_storage_buffers(6)
    }
    pub(super) fn open_normal() -> Result<Self> {
        Self::open_device(8, 6, false)
    }
    pub(super) fn open_tiled_final() -> Result<Self> {
        Self::open_device(8, 6, true)
    }
    pub(super) fn open_importance_lights() -> Result<Self> {
        let mut engine = Self::open_normal()?;
        engine.importance_lights = true;
        Ok(engine)
    }
    pub(super) fn open_panel_benchmark(panels: Box<[solidcraft_render::job::AreaLight]>, weighted: bool, occlusion_hint: bool) -> Result<Self> {
        let mut engine = Self::open_normal()?;
        engine.importance_lights = weighted;
        engine.occlusion_hint = weighted && occlusion_hint;
        engine.benchmark_panels = Some(panels);
        Ok(engine)
    }
    pub(super) fn open_optical_fixture() -> Result<Self> {
        Self::open_with_storage_buffers(7)
    }
    fn open_with_storage_buffers(storage_buffers: u32) -> Result<Self> {
        Self::open_device(storage_buffers, storage_buffers, false)
    }
    fn open_device(preferred: u32, minimum: u32, tiled_final: bool) -> Result<Self> {
        let policy = crate::env::policy()?;
        let (adapter, _) =
            solidcraft_viewport_gpu::select::pick_path(policy, |_| true).ok_or("no Vulkan or Metal device satisfies SOLIDCRAFT_GPU policy")?;
        let mut limits = wgpu::Limits::downlevel_defaults();
        limits.max_storage_buffers_per_shader_stage = preferred.min(adapter.limits().max_storage_buffers_per_shader_stage).max(minimum);
        if tiled_final {
            // Request only what can be used within the existing work lease.
            let supported = adapter.limits();
            let (buffer, storage) = super::geometry_admission::final_device_limits(
                limits.max_buffer_size,
                supported.max_buffer_size,
                supported.max_storage_buffer_binding_size.min(super::film::TILED_WORK_LIMIT),
            );
            limits.max_buffer_size = buffer;
            limits.max_storage_buffer_binding_size = storage;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("SolidCraft experimental wavefront"),
            required_limits: limits,
            ..Default::default()
        }))?;
        let healthy = Arc::new(AtomicBool::new(true));
        let uncaptured = healthy.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            uncaptured.store(false, Ordering::Release);
            log::error!("experimental Render v2 device retired after uncaptured error: {error}");
        }));
        let lost = healthy.clone();
        device.set_device_lost_callback(move |reason, message| {
            lost.store(false, Ordering::Release);
            log::warn!("experimental Render v2 device lost ({reason:?}): {message}");
        });
        Ok(Self { info: adapter.get_info(), device, queue, healthy, importance_lights: false, occlusion_hint: false, benchmark_panels: None })
    }
    pub(super) fn supports_hdr_storage(&self, textures: bool) -> bool {
        self.device.limits().max_storage_buffers_per_shader_stage >= 7 + u32::from(textures)
    }
    pub(super) fn supports_texture_storage(&self) -> bool {
        self.device.limits().max_storage_buffers_per_shader_stage >= 7
    }
    pub(super) fn check_marked_sheet_dispatch(&self, triangles: u64, pixels: u64) -> Result<()> {
        let limits = self.device.limits();
        if !self.supports_texture_storage() || limits.max_bindings_per_bind_group < 9 {
            return Err(
                super::JobError::new(super::ErrorCode::HostUnavailable, "Penumbra device lacks the certified sheet-shadow storage bindings").into()
            );
        }
        let count = u32::try_from(triangles).ok().filter(|&v| v > 0);
        let pixels = u32::try_from(pixels).ok().filter(|&v| v > 0);
        if count.is_none()
            || triangles.checked_mul(TRIANGLE_BYTES).is_none_or(|bytes| bytes > self.geometry_binding_limit())
            || pixels.is_none_or(|p| {
                p.div_ceil(64) > limits.max_compute_workgroups_per_dimension
                    || u64::from(p) * SHEET_QUERY_BYTES + SHEET_QUERY_HEADER > self.geometry_binding_limit()
            })
        {
            return Err(super::JobError::new(
                super::ErrorCode::LimitExceeded,
                "Penumbra sheet-shadow geometry or query exceeds negotiated device dispatch limits",
            )
            .into());
        }
        Ok(())
    }
    pub(super) fn geometry_binding_limit(&self) -> u64 {
        let limits = self.device.limits();
        limits.max_buffer_size.min(limits.max_storage_buffer_binding_size)
    }
    // Geometry negotiation must not expand the qualified texture or HDR domains.
    pub(super) fn map_binding_limit(&self) -> u64 {
        self.geometry_binding_limit().min(256 << 20)
    }
    // Diagnostic-only dispatch through the same packed geometry, BVH and trace
    // function as the image executor. Does not dispatch shade or make a film.
    pub(super) fn capture_bond_diagnostic(
        &self,
        camera: &[u8],
        geometry: Vec<Triangle>,
        rays: &[(V3, V3)],
        support: [f32; 12],
    ) -> Result<Vec<BondDiagnosticHit>> {
        self.ensure_available()?;
        use wgpu::BufferUsages as B;
        if rays.is_empty() || rays.len() > 8192 {
            return Err("invalid bonded diagnostic ray count".into());
        }
        let (geometry, nodes) = pack(geometry)?;
        let mut input = Vec::new();
        input.try_reserve_exact(rays.len() * 32)?;
        for &(o, d) in rays {
            vec4(&mut input, o, 0.);
            vec4(&mut input, d, 0.);
        }
        let bytes = rays.len() as u64 * 32;
        let device = &self.device;
        let guard = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Penumbra native bonded hit receipt"),
            source: wgpu::ShaderSource::Wgsl(
                [SHADER, "\n", aging_program()?, include_str!("aging_wavefront.wgsl"), "\n", include_str!("bond_probe.wgsl")].concat().into(),
            ),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Penumbra native bonded hit receipt"),
            layout: None,
            module: &shader,
            entry_point: Some("bond_probe"),
            compilation_options: Default::default(),
            cache: None,
        });
        let init = |label: &str, contents: &[u8], usage| solidcraft_viewport_gpu::buffer_init(device, label, contents, usage);
        let empty =
            |label, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes, usage, mapped_at_creation: false });
        let c = init("camera", camera, B::UNIFORM)?;
        let g = init("geometry", &geometry, B::STORAGE)?;
        let n = init("nodes", &nodes, B::STORAGE)?;
        let query = init("rays", &input, B::STORAGE)?;
        let mut support_bytes = Vec::with_capacity(48);
        words(&mut support_bytes, support);
        let witness = init("bond footprint", &support_bytes, B::UNIFORM)?;
        let out = empty("receipt", B::STORAGE | B::COPY_SRC);
        let read = empty("readback", B::MAP_READ | B::COPY_DST);
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[(0, &c), (1, &g), (2, &n), (8, &query), (9, &out), (10, &witness)]
                .map(|(binding, b)| wgpu::BindGroupEntry { binding, resource: b.as_entire_binding() }),
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut compute = enc.begin_compute_pass(&Default::default());
            compute.set_pipeline(&pipeline);
            compute.set_bind_group(0, &bind, &[]);
            compute.dispatch_workgroups((rays.len() as u32).div_ceil(64), 1, 1);
        }
        enc.copy_buffer_to_buffer(&out, 0, &read, 0, bytes);
        if let Some(e) = pollster::block_on(guard.pop()) {
            return Err(e.into());
        }
        let index = self.queue.submit([enc.finish()]);
        let slice = read.slice(..);
        let (send, recv) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = send.send(r);
        });
        device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: Some(Duration::from_secs(30)) })?;
        recv.recv_timeout(Duration::from_secs(5))??;
        let mapped = slice.get_mapped_range()?;
        let mut result = Vec::new();
        result.try_reserve_exact(rays.len())?;
        for p in mapped.as_chunks::<32>().0 {
            let mut words = [0u32; 8];
            for (w, b) in words.iter_mut().zip(p.as_chunks::<4>().0) {
                *w = u32::from_le_bytes(*b);
            }
            let word = |i: usize| words[i];
            let point = [0, 1, 2].map(|i| f32::from_bits(word(i)));
            let ordinal = word(5);
            if word(6) != 0 || ordinal == 0 || point.into_iter().any(|v| !v.is_finite()) {
                return Err("unqualified native traversal in bonded hit receipt".into());
            }
            result.push(BondDiagnosticHit {
                occurrence: word(4),
                ordinal: (ordinal - 1) as usize,
                point,
                bond_ordinal: word(7).checked_sub(1).map(|i| i as usize),
            });
        }
        Ok(result)
    }

    /// Capture the independent, center-sampled guides. It does not allocate
    /// or use beauty, RNG, queues or film resources.
    pub(super) fn capture_guide(
        &self,
        camera: &[u8],
        geometry: Vec<Triangle>,
        pixels: u32,
    ) -> Result<Vec<solidcraft_render::denoise_guard::GuidePixel>> {
        self.ensure_available()?;
        use solidcraft_render::denoise_guard::GuidePixel;
        use wgpu::BufferUsages as B;
        let (geometry, nodes) = pack(geometry)?;
        let bytes = u64::from(pixels) * 32;
        let device = &self.device;
        let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Penumbra pinhole guide"),
            source: wgpu::ShaderSource::Wgsl(
                [SHADER, "\n", include_str!("guide_primary.wgsl"), "\n", aging_program()?, include_str!("aging_wavefront.wgsl")].concat().into(),
            ),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Penumbra pinhole guide"),
            layout: None,
            module: &shader,
            entry_point: Some("guide_primary"),
            compilation_options: Default::default(),
            cache: None,
        });
        let init = |label: &str, contents: &[u8], usage| solidcraft_viewport_gpu::buffer_init(device, label, contents, usage);
        let empty =
            |label, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes, usage, mapped_at_creation: false });
        let c = init("camera", camera, B::UNIFORM)?;
        let g = init("geometry", &geometry, B::STORAGE)?;
        let n = init("nodes", &nodes, B::STORAGE)?;
        let out = empty("pinhole guide", B::STORAGE | B::COPY_SRC);
        let read = empty("pinhole readback", B::MAP_READ | B::COPY_DST);
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[(0, &c), (1, &g), (2, &n), (8, &out)].map(|(binding, b)| wgpu::BindGroupEntry { binding, resource: b.as_entire_binding() }),
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut compute = enc.begin_compute_pass(&Default::default());
            compute.set_pipeline(&pipeline);
            compute.set_bind_group(0, &bind, &[]);
            compute.dispatch_workgroups(pixels.div_ceil(64), 1, 1);
        }
        enc.copy_buffer_to_buffer(&out, 0, &read, 0, bytes);
        let command = enc.finish();
        finish_setup_scopes(validation, allocation)?;
        let index = self.queue.submit([command]);
        let slice = read.slice(..);
        let (send, recv) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = send.send(r);
        });
        self.device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: Some(Duration::from_secs(30)) })?;
        recv.recv_timeout(Duration::from_secs(5))??;
        let mapped = slice.get_mapped_range()?;
        let (records, remainder) = mapped.as_chunks::<32>();
        if !remainder.is_empty() || records.len() != pixels as usize {
            return Err("unexpected pinhole guide readback length".into());
        }
        let mut output = Vec::new();
        output.try_reserve_exact(pixels as usize)?;
        // Collision-free capture-local IDs: compact the exact tuple, never hash
        // truncation or names. A foreign job may not reuse this as an ID map.
        let mut exact: Vec<[u32; 4]> = Vec::new();
        exact.try_reserve_exact(pixels as usize)?;
        for p in records {
            let words = p.as_chunks::<4>().0;
            let tuple = [words[4], words[5], words[6], words[7]].map(u32::from_le_bytes);
            if tuple[0] != 0 {
                exact.push(tuple)
            }
        }
        exact.sort_unstable();
        exact.dedup();
        for p in records {
            let bytes = p.as_chunks::<4>().0;
            let words: [u32; 8] = std::array::from_fn(|i| u32::from_le_bytes(bytes[i]));
            let pos = [words[4], words[5], words[6], words[7]];
            if pos[0] == 0 && words.iter().any(|w| *w != 0) {
                return Err("invalid pinhole guide miss or traversal error".into());
            }
            let depth = f32::from_bits(words[3]);
            let normal = [words[0], words[1], words[2]].map(f32::from_bits);
            if pos[0] != 0 && (!depth.is_finite() || depth <= 0. || (dot(normal, normal) - 1.).abs() > 0.015 || !normal.iter().all(|n| n.is_finite()))
            {
                return Err("invalid depth/normal pinhole guide hit".into());
            }
            let surface = if pos[0] == 0 { 0 } else { exact.binary_search(&pos).map_err(|_| "missing exact guide identity")? as u32 + 1 };
            output.push(GuidePixel { surface, depth, normal });
        }
        drop(mapped);
        read.unmap();
        Ok(output)
    }

    pub(super) fn available(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
    }
    fn ensure_available(&self) -> Result<()> {
        if self.available() { Ok(()) } else { Err("experimental Render v2 device is unavailable".into()) }
    }
}
mod empty_tiles;

// Exact host-side schedule for the certified planar marked-sheet subset.
// A line can cross each planar occurrence at most once. One additional
// search resolves the final miss or opaque blocker; a still-pending ray is
// an error, never a silently occluded or admitted sample.
const SHEET_SCAN_CHUNK: u32 = 64;
const SHEET_QUERY_BYTES: u64 = 32;
// WGSL runtime array aligns each vec4-containing record to 16 B.
const SHEET_QUERY_HEADER: u64 = 16;
const SHEET_SCAN_BATCH: u32 = 4;
// Account for both queue length words even for a one-pixel tile.
pub(super) const SHEET_SHADOW_EXTRA_BYTES: u64 = SHEET_QUERY_HEADER + 2 * size_of::<u32>() as u64;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SheetShadowPlan {
    marked_occurrences: u32,
    triangle_count: u32,
    scans: u32,
    searches: u32,
}
impl SheetShadowPlan {
    fn from_capture(geometry: &[Triangle], cancel: &super::CancelToken) -> Result<Option<Self>> {
        if !geometry.iter().any(|t| t.optics_or_coat[3] < 0.0 && t.brush[3] != 0.0) {
            return Ok(None);
        }
        let count = u32::try_from(geometry.len())?;
        let mut last = 0;
        let mut previous_marked = false;
        let mut marked_occurrences = 0u32;
        // Actual lowering emits contiguous, ascending, one-based occurrences.
        // Verify this before the BVH/layout cache permutes triangle order.
        for (i, t) in geometry.iter().enumerate() {
            if i % 1024 == 0 {
                cancel.check()?;
            }
            // The exact edge predicate consumes packed binary32 words.
            // A flushing adapter must not change a blocker or sheet edge.
            if t.vertices.iter().flatten().any(|v| v.is_subnormal()) {
                return Err("unsupported subnormal vertex in sheet-shadow geometry".into());
            }
            let marked = t.optics_or_coat[3] < 0.0 && t.brush[3] == 1.0;
            if t.optics_or_coat[3] > 0.0
                || (t.optics_or_coat[3] < 0.0 && t.brush[3] != 0.0 && t.brush[3] != 1.0)
                || t.occurrence == 0
                || t.occurrence < last
                || (t.occurrence == last && marked != previous_marked)
            {
                return Err("invalid certified planar sheet-shadow capture ordering or optical marker".into());
            }
            if marked && t.occurrence != last {
                marked_occurrences = marked_occurrences.checked_add(1).ok_or("sheet-shadow occurrence count overflow")?;
            }
            last = t.occurrence;
            previous_marked = marked;
        }
        let searches = marked_occurrences.checked_add(1).ok_or("sheet-shadow search count overflow")?;
        Ok(Some(Self { marked_occurrences, triangle_count: count, scans: count.div_ceil(SHEET_SCAN_CHUNK), searches }))
    }
    fn camera(self, camera: &mut [u8]) -> Result<()> {
        // Camera.optical_upper is the final vec4 (8016-byte uniform).
        // Legacy optical slots and their compatibility shadows may not mix.
        if camera.len() != 8016 || camera[128..144].iter().any(|&v| v != 0) || camera[8000..8016].iter().any(|&v| v != 0) {
            return Err("incompatible sheet-shadow camera descriptors".into());
        }
        // Camera.sun.xyz is the incident direction shared by all queries.
        for bytes in camera[64..76].as_chunks::<4>().0 {
            if f32::from_le_bytes(*bytes).is_subnormal() {
                return Err("unsupported subnormal sheet-shadow direction".into());
            }
        }
        camera[8012..8016].copy_from_slice(&self.marked_occurrences.to_le_bytes());
        Ok(())
    }
}
struct SheetShadowDispatch {
    plan: SheetShadowPlan,
    query: wgpu::Buffer,
    scan: wgpu::ComputePipeline,
    commit: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
    cancel: super::CancelToken,
}

pub(super) struct Run {
    empty_bounds: Option<empty_tiles::Bounds>,
    empty_tile: bool,
    gpu: Arc<Device>,
    params: wgpu::Buffer,
    q0: wgpu::Buffer,
    q1: wgpu::Buffer,
    film: wgpu::Buffer,
    readback: wgpu::Buffer,
    film_bytes: u64,
    even: wgpu::BindGroup,
    odd: wgpu::BindGroup,
    primary: wgpu::ComputePipeline,
    intersect: wgpu::ComputePipeline,
    shade: wgpu::ComputePipeline,
    shadow: wgpu::ComputePipeline,
    sum: wgpu::ComputePipeline,
    depth: u32,
    pixels: u32,
    adaptive: Option<Arc<[u8]>>,
    sheet_shadow: Option<SheetShadowDispatch>,
    pub(super) sample: u32,
}
/// Maps a film-buffer index to its full-frame sample and output pixel. Jobs
/// report both because a 2× raster has four paths per output footprint.
fn tiled_failure_pixel(index: usize, region: [u32; 4]) -> String {
    let [tile_x, tile_y, sampled_width, scale] = region.map(|v| v as usize);
    let sample_x = tile_x * scale + index % sampled_width;
    let sample_y = tile_y * scale + index / sampled_width;
    format!(
        "tile pixel {index}, full-frame sample ({sample_x}, {sample_y}), output pixel ({}, {}), tile origin ({tile_x}, {tile_y}), supersampling {scale}×",
        sample_x / scale,
        sample_y / scale,
    )
}

// A driver call is synchronous. Stop before starting the next one.
fn compile_stages<T>(cancel: &super::CancelToken, mut compile: impl FnMut(&'static str) -> T) -> Result<[T; 5]> {
    let mut pipe = |name| -> Result<T> {
        cancel.check()?;
        Ok(compile(name))
    };
    let stages = [pipe("primary")?, pipe("intersect")?, pipe("shade")?, pipe("shadow")?, pipe("accumulate")?];
    cancel.check()?;
    Ok(stages)
}

impl Run {
    pub(super) fn new(
        gpu: Arc<Device>,
        mut camera: Vec<u8>,
        light_data: Vec<u8>,
        mut caustic_data: Option<Vec<u8>>,
        geometry: Vec<Triangle>,
        pixels: u32,
        depth: u32,
        layout: Option<(&LayoutCache, bool)>,
        texture_data: Option<Vec<u8>>,
        adaptive: Option<Arc<[u8]>>,
        aging: bool,
        hdr_data: Option<Vec<u8>>,
        cancel: &super::CancelToken,
    ) -> Result<Self> {
        gpu.ensure_available()?;
        let device = &gpu.device;
        let has_sheet = geometry.iter().any(|t| t.optics_or_coat[3] < 0.0);
        let sheet_plan = if has_sheet { SheetShadowPlan::from_capture(&geometry, cancel)? } else { None };
        if let Some(plan) = sheet_plan {
            gpu.check_marked_sheet_dispatch(u64::from(plan.triangle_count), u64::from(pixels))?;
            if adaptive.is_some()
                || caustic_data.is_some()
                || texture_data.is_some()
                || hdr_data.is_some()
                || aging
                || gpu.importance_lights
                || gpu.benchmark_panels.is_some()
            {
                return Err("unsupported device or shader combination for planar sheet-shadow continuation".into());
            }
            plan.camera(&mut camera)?;
        }
        let eligible = std::env::var_os("SOLIDCRAFT_EXPERIMENTAL_EMPTY_TILES").is_some_and(|v| v == "1")
            && adaptive.is_none()
            && caustic_data.is_none()
            && geometry.iter().all(|t| t.optics_or_coat[3] == 0.0 && !t.passive_stage);
        let (geo, node) = match layout {
            Some((cache, eligible)) => cache.pack(geometry, eligible && !has_sheet)?,
            None => pack(geometry)?,
        };
        if let Some(plan) = sheet_plan {
            let actual = u32::try_from(geo.len() as u64 / TRIANGLE_BYTES)?;
            if !(geo.len() as u64).is_multiple_of(TRIANGLE_BYTES) || actual != plan.triangle_count {
                return Err("packed sheet-shadow geometry count mismatch".into());
            }
        }
        let empty_bounds = if eligible { empty_tiles::Bounds::root(&node) } else { None };
        let empty_tile = empty_bounds.and_then(|b| b.empty(&camera, pixels)).is_some();
        let binding_limit = gpu.geometry_binding_limit();
        if geo.len() as u64 > binding_limit || node.len() as u64 > binding_limit {
            return Err("Penumbra geometry buffers exceed the device binding envelope".into());
        }
        if texture_data.is_some() && (caustic_data.is_some() || !gpu.supports_texture_storage()) {
            return Err("unsupported Penumbra texture storage combination".into());
        }
        if let Some(budgets) = adaptive.as_ref() {
            let irradiance = caustic_data.as_mut().ok_or("adaptive qualification needs the caustic fixture")?;
            if budgets.len() != pixels as usize || irradiance.len() != 16 + 128 * 128 * 4 {
                return Err("unmatched adaptive fixture buffer".into());
            }
            irradiance.extend(budgets.iter().flat_map(|&b| f32::from(b).to_le_bytes()));
        }
        let selected = 0;
        let source = if caustic_data.is_some() {
            std::borrow::Cow::Owned(
                SHADER
                    .replace("// PENUMBRA_FIXTURE_BINDING", include_str!("caustic_receiver_binding.wgsl"))
                    .replace("    // PENUMBRA_FIXTURE_SHADE", include_str!("caustic_receiver_shade.wgsl")),
            )
        } else if texture_data.is_some() {
            std::borrow::Cow::Owned(super::textured::shader(SHADER)?)
        } else {
            std::borrow::Cow::Borrowed(SHADER)
        };
        let source = if gpu.importance_lights {
            let from = "const IMPORTANCE_LIGHTS: bool = false;";
            if !source.contains(from) {
                return Err("missing light selection probe switch".into());
            }
            let mut selected = source.replace(from, "const IMPORTANCE_LIGHTS: bool = true;");
            if gpu.occlusion_hint {
                let from = "const OCCLUSION_LIGHTS: bool = false;";
                if !selected.contains(from) {
                    return Err("missing occlusion proposal switch".into());
                }
                selected = selected.replace(from, "const OCCLUSION_LIGHTS: bool = true;");
            }
            std::borrow::Cow::Owned(selected)
        } else {
            source
        };
        let source = if adaptive.is_some() {
            let src = source.into_owned();
            let limit = "    let i=id.x;if i>=camera.dims.x*camera.dims.y{return;}";
            let filtered = format!("{limit}\n    if camera.dims.w>=u32(optical_receiver.irradiance[16384u+i]) {{return;}}");
            let mut s = src;
            for entry in ["primary", "accumulate"] {
                let key = format!("fn {entry}(@builtin(global_invocation_id) id: vec3<u32>) {{\n{limit}");
                if !s.contains(&key) {
                    return Err("adaptive shader remap cannot find stage".into());
                }
                let value = format!("fn {entry}(@builtin(global_invocation_id) id: vec3<u32>) {{\n{filtered}");
                s = s.replace(&key, &value);
            }
            let old = "    incoming.ids[i]=i;\n    if i==0u {atomicStore(&incoming.size,camera.dims.x*camera.dims.y);}";
            if !s.contains(old) {
                return Err("adaptive shader remap cannot find queue".into());
            }
            let new = "    if camera.dims.w<24u {\n        incoming.ids[i]=i;\n        if i==0u {atomicStore(&incoming.size,camera.dims.x*camera.dims.y);}\n    } else {\n        let offset=atomicAdd(&incoming.size,1u);\n        incoming.ids[offset]=i;\n    }";
            std::borrow::Cow::Owned(s.replace(old, new))
        } else {
            source
        };
        let source = if hdr_data.is_some() {
            if caustic_data.is_some() || !gpu.supports_hdr_storage(texture_data.is_some()) {
                return Err("unsupported Penumbra HDRI binding combination".into());
            }
            let stub = include_str!("hdr_stub.wgsl");
            let switch = "const HDR_ENABLED: bool = false;";
            if !source.contains(stub) || !source.contains(switch) {
                return Err("missing HDRI shader markers".into());
            }
            let binding = 8 + u32::from(texture_data.is_some());
            let hdr = include_str!("hdr_environment.wgsl").replace("HDR_BINDING", &binding.to_string());
            std::borrow::Cow::Owned(source.replace(stub, &hdr).replace(switch, "const HDR_ENABLED: bool = true;"))
        } else {
            source
        };
        let source: std::borrow::Cow<'_, str> = if aging {
            let switch = "const AGING_ENABLED: bool = false;";
            if !source.contains(switch) {
                return Err("missing aging support switch".into());
            }
            let mut active = source.replace(switch, "const AGING_ENABLED: bool = true;");
            active.push_str(aging_program()?);
            active.push_str(include_str!("aging_wavefront.wgsl"));
            std::borrow::Cow::Owned(active)
        } else {
            // Inactive shader never calls these definitions (constant branch).
            // WGSL still resolves their names, so keep the original mask program.
            let mut inactive = source.into_owned();
            inactive.push_str(aging_program()?);
            inactive.push_str(include_str!("aging_wavefront.wgsl"));
            std::borrow::Cow::Owned(inactive)
        };
        let source = if sheet_plan.is_some() {
            let mut active = source.into_owned();
            active.push_str("\n");
            active.push_str(include_str!("sheet_shadow_query.wgsl"));
            active.push_str("\n");
            active.push_str(include_str!("sheet_shadow_entry.wgsl"));
            std::borrow::Cow::Owned(active)
        } else {
            source
        };
        cancel.check()?;
        let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("wavefront proof"), source: wgpu::ShaderSource::Wgsl(source) });
        use wgpu::BufferUsages as B;
        let init = |label: &str, contents: &[u8], usage| solidcraft_viewport_gpu::buffer_init(device, label, contents, usage);
        let empty = |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
        let params = init("camera", &camera, B::UNIFORM | B::COPY_DST)?;
        let triangles = init("triangles", &geo, B::STORAGE)?;
        let bvh = init("nodes", &node, B::STORAGE)?;
        let paths = empty("path states", u64::from(pixels) * 144, B::STORAGE);
        let q0 = empty("even queue", 4 + u64::from(pixels) * 4, B::STORAGE | B::COPY_DST);
        let q1 = empty("odd queue", 4 + u64::from(pixels) * 4, B::STORAGE | B::COPY_DST);
        let film_bytes = u64::from(pixels) * if selected == 0 { 16 } else { 32 };
        let film = empty("linear film", film_bytes, B::STORAGE | B::COPY_SRC | B::COPY_DST);
        let readback = empty("readback", film_bytes, B::COPY_DST | B::MAP_READ);
        let lights = init("studio lights", &light_data, B::UNIFORM)?;
        let auxiliary = caustic_data
            .as_ref()
            .map(|data| init("fixture caustic irradiance", data, B::STORAGE))
            .or_else(|| texture_data.as_ref().map(|data| init("immutable planar textures", data, B::STORAGE)))
            .transpose()?;
        let hdr = hdr_data.as_ref().map(|data| init("immutable HDRI table", data, B::STORAGE)).transpose()?;
        // The extra 32 B/pixel fits the existing 240 B/pixel admission
        // (144 path + 8 queue ids + 16 film + 16 readback + 32 query).
        // The existing two four-byte queue counters are unchanged.
        let query = sheet_plan
            .map(|_| empty("sheet-shadow query", u64::from(pixels) * SHEET_QUERY_BYTES + SHEET_QUERY_HEADER, B::STORAGE | B::COPY_DST | B::COPY_SRC));
        let entries: Vec<_> = (0..(8 + u32::from(auxiliary.is_some()) + u32::from(hdr.is_some()) + u32::from(query.is_some())))
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: if binding == 0 || binding == 7 {
                        wgpu::BufferBindingType::Uniform
                    } else {
                        wgpu::BufferBindingType::Storage { read_only: binding <= 2 || (binding >= 8 && query.is_none()) }
                    },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries });
        let pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let group = |a: &wgpu::Buffer, b: &wgpu::Buffer| {
            let mut all = vec![&params, &triangles, &bvh, &paths, a, b, &film, &lights];
            all.extend(auxiliary.iter());
            all.extend(hdr.iter());
            all.extend(query.iter());
            let entries: Vec<_> =
                all.iter().enumerate().map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() }).collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &layout, entries: &entries })
        };
        let even = group(&q0, &q1);
        let odd = group(&q1, &q0);
        let pipe = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let stages = compile_stages(cancel, &pipe);
        let sheet_shadow = (|| -> Result<Option<SheetShadowDispatch>> {
            let Some(plan) = sheet_plan else { return Ok(None) };
            if stages.is_err() {
                return Ok(None);
            }
            cancel.check()?;
            let scan = pipe("shadow_sheet_scan");
            cancel.check()?;
            let commit = pipe("shadow_sheet_commit");
            cancel.check()?;
            let finish = pipe("shadow_sheet_finish");
            cancel.check()?;
            Ok(Some(SheetShadowDispatch {
                plan,
                query: query.ok_or("missing sheet-shadow query buffer")?,
                scan,
                commit,
                finish,
                cancel: cancel.clone(),
            }))
        })();
        // Always drain both scopes. Preserve allocation errors even on cancellation.
        finish_setup_scopes(validation, allocation)?;
        let [primary, intersect, shade, shadow, sum] = stages?;
        Ok(Self {
            gpu,
            params,
            q0,
            q1,
            film,
            readback,
            film_bytes,
            even,
            odd,
            primary,
            intersect,
            shade,
            shadow,
            sum,
            pixels,
            depth,
            adaptive,
            sheet_shadow: sheet_shadow?,
            empty_bounds,
            empty_tile,
            sample: 0,
        })
    }
    // Keep shader pipelines, scene buffers and flight scratch across all tiles.
    pub(super) fn reset_tile(&mut self, camera: &[u8], pixels: u32) -> Result<()> {
        self.gpu.ensure_available()?;
        if self.adaptive.is_some() || pixels == 0 || u64::from(pixels) * 16 > self.film_bytes || camera.len() as u64 != self.params.size() {
            return Err("invalid wavefront tile reset".into());
        }
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        encoder.clear_buffer(&self.film, 0, None);
        if let Some(sheet) = &self.sheet_shadow {
            let mut marked = camera.to_vec();
            sheet.plan.camera(&mut marked)?;
            self.gpu.queue.write_buffer(&self.params, 0, &marked);
        } else {
            self.gpu.queue.write_buffer(&self.params, 0, camera);
        }
        self.wait(self.gpu.queue.submit([encoder.finish()]))?;
        self.empty_tile = self.empty_bounds.and_then(|b| b.empty(camera, pixels)).is_some();
        self.pixels = pixels;
        self.sample = 0;
        Ok(())
    }
    fn wait(&self, index: wgpu::SubmissionIndex) -> Result<()> {
        if let Err(error) = self.gpu.device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: Some(Duration::from_secs(30)) }) {
            self.gpu.healthy.store(false, Ordering::Release);
            return Err(error.into());
        }
        self.gpu.ensure_available()
    }
    // Keep the first pass, the regular cancellation points and the final
    // readback. A primary miss adds zero to all four premultiplied channels.
    pub(super) fn tile_pass(&mut self) -> Result<()> {
        if self.sample == 0 || !self.empty_tile {
            return self.pass();
        }
        self.gpu.ensure_available()?;
        self.sample += 1;
        Ok(())
    }

    pub(super) fn pass(&mut self) -> Result<()> {
        self.gpu.ensure_available()?;
        if let Some(sheet) = &self.sheet_shadow {
            self.pass_sheet_shadow(sheet)?;
            self.sample += 1;
            return Ok(());
        }
        let block_count = self.pixels.div_ceil(64);
        let dispatch = |encoder: &mut wgpu::CommandEncoder, group: &wgpu::BindGroup, pipeline: &wgpu::ComputePipeline| {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(block_count, 1, 1);
        };
        let queue = &self.gpu.queue;
        queue.write_buffer(&self.params, 124, &self.sample.to_le_bytes());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        if self.adaptive.is_some() && self.sample >= 24 {
            encoder.clear_buffer(&self.q0, 0, Some(4));
        }
        dispatch(&mut encoder, &self.even, &self.primary);
        for b in 0..self.depth {
            let (bind, next) = if b % 2 == 0 { (&self.even, &self.q1) } else { (&self.odd, &self.q0) };
            encoder.clear_buffer(next, 0, Some(4));
            dispatch(&mut encoder, bind, &self.intersect);
            dispatch(&mut encoder, bind, &self.shade);
            dispatch(&mut encoder, bind, &self.shadow);
        }
        dispatch(&mut encoder, &self.even, &self.sum);
        self.wait(queue.submit([encoder.finish()]))?;
        self.sample += 1;
        Ok(())
    }
    fn pass_sheet_shadow(&self, sheet: &SheetShadowDispatch) -> Result<()> {
        // Never accumulate a partially-dispatched sample. Each submission is
        // drained before another is issued or cancellation returned. This
        // bounds per-command work and preserves the existing healthy-device
        // retirement on timeout; it is not a measured watchdog guarantee.
        let submit = |bind: &wgpu::BindGroup, pipelines: &[&wgpu::ComputePipeline], clear: Option<&wgpu::Buffer>| -> Result<()> {
            sheet.cancel.check()?;
            self.gpu.ensure_available()?;
            let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
            if let Some(next) = clear {
                encoder.clear_buffer(next, 0, Some(4));
            }
            for pipeline in pipelines {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bind, &[]);
                pass.dispatch_workgroups(self.pixels.div_ceil(64), 1, 1);
            }
            self.wait(self.gpu.queue.submit([encoder.finish()]))?;
            sheet.cancel.check()?;
            Ok(())
        };
        sheet.cancel.check()?;
        self.gpu.queue.write_buffer(&self.params, 124, &self.sample.to_le_bytes());
        submit(&self.even, &[&self.primary], None)?;
        for b in 0..self.depth {
            let (bind, next) = if b % 2 == 0 { (&self.even, &self.q1) } else { (&self.odd, &self.q0) };
            submit(bind, &[&self.intersect, &self.shade], Some(next))?;
            for _ in 0..sheet.plan.searches {
                let mut remaining = sheet.plan.scans;
                loop {
                    let scans = remaining.min(SHEET_SCAN_BATCH);
                    let pending = self.sheet_shadow_pending(sheet, bind, &sheet.scan, scans)?;
                    remaining -= scans;
                    if !pending {
                        break;
                    }
                    if remaining == 0 {
                        return Err("sheet-shadow scan failed to complete within geometric progress bound".into());
                    }
                }
                if !self.sheet_shadow_pending(sheet, bind, &sheet.commit, 1)? {
                    break;
                }
            }
            submit(bind, &[&sheet.finish], None)?;
        }
        submit(&self.even, &[&self.sum], None)
    }
    fn sheet_shadow_pending(
        &self,
        sheet: &SheetShadowDispatch,
        bind: &wgpu::BindGroup,
        pipeline: &wgpu::ComputePipeline,
        count: u32,
    ) -> Result<bool> {
        sheet.cancel.check()?;
        self.gpu.ensure_available()?;
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        for _ in 0..count {
            encoder.clear_buffer(&sheet.query, 0, Some(4));
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.dispatch_workgroups(self.pixels.div_ceil(64), 1, 1);
        }
        // Reuse the existing film readback between snapshot requests. Its
        // minimum size is 16 bytes, and no image mapping may be live here.
        encoder.copy_buffer_to_buffer(&sheet.query, 0, &self.readback, 0, 4);
        let index = self.gpu.queue.submit([encoder.finish()]);
        let slice = self.readback.slice(..4);
        let (send, recv) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = send.send(r);
        });
        self.wait(index)?;
        let result = (|| -> Result<u32> {
            recv.recv_timeout(Duration::from_secs(5))??;
            let mapped = slice.get_mapped_range()?;
            Ok(u32::from_le_bytes(mapped[..4].try_into()?))
        })();
        self.readback.unmap();
        let pending = result?;
        sheet.cancel.check()?;
        match pending {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("invalid sheet-shadow continuation status".into()),
        }
    }
    pub(super) fn snapshot(&self) -> Result<Vec<[f32; 4]>> {
        self.snapshot_with_region(None)
    }
    pub(super) fn snapshot_in_tile(&self, x: u32, y: u32, width: u32, scale: u32) -> Result<Vec<[f32; 4]>> {
        self.snapshot_with_region(Some([x, y, width * scale, scale]))
    }
    fn snapshot_with_region(&self, region: Option<[u32; 4]>) -> Result<Vec<[f32; 4]>> {
        if self.sample == 0 {
            return Err("wavefront film contains no completed pass".into());
        }
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let read_bytes = u64::from(self.pixels) * 16;
        encoder.copy_buffer_to_buffer(&self.film, 0, &self.readback, 0, read_bytes);
        let index = self.gpu.queue.submit([encoder.finish()]);
        let slice = self.readback.slice(..read_bytes);
        let (send, recv) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = send.send(r);
        });
        self.wait(index)?;
        recv.recv_timeout(Duration::from_secs(5))??;
        let mapped = slice.get_mapped_range()?;
        let mut image = Vec::new();
        image.try_reserve_exact(self.pixels as usize)?;
        for (i, pixel) in mapped.as_chunks::<16>().0.iter().enumerate() {
            let mut v = [0.0; 4];
            let denom = self.adaptive.as_ref().map_or(self.sample, |a| self.sample.min(u32::from(a[i]))) as f32;
            for (value, bytes) in v.iter_mut().zip(pixel.as_chunks::<4>().0) {
                *value = f32::from_le_bytes(*bytes) / denom;
            }
            if !v.iter().all(|x| x.is_finite() && *x >= 0.0) || v[3] > 1.0 {
                let pixel = region.map_or_else(|| format!("pixel {i}"), |r| tiled_failure_pixel(i, r));
                let error = format!(
                    "wavefront invalid linear film or diagnostics at {pixel} after {} passes: {:?}",
                    self.sample,
                    v.map(|x| x * self.sample as f32)
                );
                drop(mapped);
                self.readback.unmap();
                return Err(error.into());
            }
            debug_assert!(i < self.pixels as usize);
            image.push(v);
        }
        drop(mapped);
        self.readback.unmap();
        Ok(image)
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn pipeline_cancellation_stops_before_the_next_stage() {
        for stop in 0..=5 {
            let cancel = super::super::CancelToken::default();
            let mut calls = 0;
            if stop == 0 {
                cancel.cancel();
            }
            let err = compile_stages(&cancel, |_| {
                calls += 1;
                if calls == stop {
                    cancel.cancel();
                }
            })
            .unwrap_err();
            assert_eq!(calls, stop);
            assert_eq!(super::super::core_setup_error(err).code, solidcraft_render::job::ErrorCode::Cancelled);
        }
        let stages = compile_stages(&super::super::CancelToken::default(), |entry| entry).unwrap();
        assert_eq!(stages, ["primary", "intersect", "shade", "shadow", "accumulate"]);
    }

    #[test]
    fn sheet_shadow_schedule_counts_certified_occurrences_not_triangles() {
        let cancel = super::super::CancelToken::default();
        let mut geometry: Vec<_> = (0..259)
            .map(|i| {
                let mut t = tri(i);
                t.occurrence = if i < 130 {
                    2
                } else if i < 258 {
                    5
                } else {
                    8
                };
                t.optics_or_coat[3] = if i < 258 { -1.5 } else { 0.0 };
                t.brush[3] = if i < 258 { 1.0 } else { 0.0 };
                t
            })
            .collect();
        let plan = SheetShadowPlan::from_capture(&geometry, &cancel).unwrap().unwrap();
        assert_eq!(plan, SheetShadowPlan { marked_occurrences: 2, triangle_count: 259, scans: 5, searches: 3 });
        let mut camera = vec![0; 8016];
        plan.camera(&mut camera).unwrap();
        assert_eq!(camera[8012..8016], 2u32.to_le_bytes());
        assert!(plan.camera(&mut camera).is_err());
        let mut camera = vec![0; 8016];
        camera[128] = 1;
        assert!(plan.camera(&mut camera).is_err());
        let mut tiny = vec![0; 8016];
        tiny[68..72].copy_from_slice(&1u32.to_le_bytes());
        assert!(plan.camera(&mut tiny).is_err());
        let v = geometry[258].vertices[0][1];
        geometry[258].vertices[0][1] = f32::from_bits(1);
        assert!(SheetShadowPlan::from_capture(&geometry, &cancel).is_err());
        geometry[258].vertices[0][1] = v;
        geometry[129].brush[3] = 0.0;
        assert!(SheetShadowPlan::from_capture(&geometry, &cancel).is_err());
        geometry[129].brush[3] = 1.0;
        geometry.swap(0, 258);
        assert!(SheetShadowPlan::from_capture(&geometry, &cancel).is_err());
        geometry.swap(0, 258);
        for t in &mut geometry {
            t.brush[3] = 0.0;
        }
        assert_eq!(SheetShadowPlan::from_capture(&geometry, &cancel).unwrap(), None);

        // Repeated crossings are limited by certified occurrences, not 256.
        for (i, t) in geometry.iter_mut().enumerate() {
            t.occurrence = (i + 1) as u32;
            t.brush[3] = if t.optics_or_coat[3] < 0.0 { 1.0 } else { 0.0 };
        }
        let plan = SheetShadowPlan::from_capture(&geometry, &cancel).unwrap().unwrap();
        assert_eq!(plan.marked_occurrences, 258);
        assert_eq!(plan.searches, 259);
        cancel.cancel();
        assert_eq!(
            super::super::core_setup_error(SheetShadowPlan::from_capture(&geometry, &cancel).unwrap_err()).code,
            solidcraft_render::job::ErrorCode::Cancelled
        );
    }

    fn tri(i: u32) -> Triangle {
        let x = (i / 3) as f32;
        Triangle {
            capture_index: 0,
            occurrence: i + 1,
            ggx_alpha: 0.0,
            dielectric_f0: 0.0,
            passive_stage: false,
            multiple_scattering: false,
            caustic_receiver_front: false,
            brush: [0.0; 4],
            vertices: [[x, 0.0, 0.0], [x, 1.0, 0.0], [x, 0.0, 1.0]],
            color: [0.2, 0.3, 0.4, 0.0],
            normals: [[0.0; 3]; 3],
            optics_or_coat: [0.0; 4],
        }
    }

    #[test]
    fn packed_bvh_partitions_nine_triangles_with_tied_centroids() {
        // Nine triangles exercise an uneven split. Equal centroids can
        // change places, so follow the packed child links as the shader does.
        for reverse in [false, true] {
            let mut triangles: Vec<_> = (0..9).map(tri).collect();
            if reverse {
                triangles.reverse();
            }
            let tree = build_layout(&mut triangles).unwrap();
            let (nodes, rest) = tree.as_chunks::<{ NODE_BYTES as usize }>();
            assert!(rest.is_empty());
            let mut visited = vec![false; nodes.len()];
            let mut occurrences = Vec::new();
            let mut stack = vec![(0usize, [f32::MIN; 3], [f32::MAX; 3])];
            while let Some((index, parent_lo, parent_hi)) = stack.pop() {
                assert!(!visited[index], "revisited node {index}");
                visited[index] = true;
                let [lx, ly, lz, start, hx, hy, hz, count] =
                    std::array::from_fn(|i| u32::from_le_bytes(nodes[index][4 * i..4 * i + 4].try_into().unwrap()));
                let lo = [lx, ly, lz].map(f32::from_bits);
                let hi = [hx, hy, hz].map(f32::from_bits);
                for k in 0..3 {
                    assert!(parent_lo[k] <= lo[k] && lo[k] <= hi[k] && hi[k] <= parent_hi[k], "node {index}, axis {k}");
                }
                let start = start as usize;
                if count == 0 {
                    stack.extend([(start, lo, hi), (start + 1, lo, hi)]);
                } else {
                    for triangle in &triangles[start..start + count as usize] {
                        for v in triangle.vertices {
                            assert!((0..3).all(|k| lo[k] <= v[k] && v[k] <= hi[k]), "leaf {index} misses {v:?}");
                        }
                        occurrences.push(triangle.occurrence);
                    }
                }
            }
            occurrences.sort_unstable();
            assert_eq!(occurrences, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
        }
    }

    #[test]
    fn certified_caustic_front_tag_survives_bvh_reorder_and_rounded_plane_mismatch() {
        use cad_geom::mesh_qualification::{Axis3, certify_box_front};
        let lo = [-6.0, -18.0, 40.0];
        let hi = [122.0, -17.8, 168.0];
        let corners: [[f64; 3]; 8] = std::array::from_fn(|m| {
            std::array::from_fn(|axis| if m & (1 << axis) == 0 { lo[axis] + if axis == 1 { 1e-6 } else { 0.0 } } else { hi[axis] })
        });
        let mut faces =
            [[0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5], [0, 1, 5], [0, 5, 4], [2, 6, 7], [2, 7, 3], [0, 2, 3], [0, 3, 1], [4, 5, 7], [4, 7, 6]];
        let origin_y = -1042.0 - 2_f64.powi(-14);
        let packed_centre_y = (lo[1] - origin_y) as f32;
        let packed_front_y = (corners[0][1] - origin_y) as f32;
        assert_eq!(packed_front_y - packed_centre_y, f32::EPSILON * 1024.0);
        let cache = LayoutCache::default();
        for order in [false, true] {
            if order {
                faces.reverse();
            }
            let front = certify_box_front(corners, &faces, lo, hi, 2e-6, Axis3::Y).unwrap();
            let records: Vec<_> = faces
                .iter()
                .enumerate()
                .map(|(i, face)| {
                    let mut t = tri(0);
                    t.vertices = face.map(|idx| {
                        let p = corners[idx as usize];
                        [p[0] as f32, (p[1] - origin_y) as f32, p[2] as f32]
                    });
                    t.caustic_receiver_front = front.contains(&i);
                    t
                })
                .collect();
            let packed = pack(records.clone()).unwrap();
            assert_eq!(cache.pack(records.clone(), true).unwrap(), packed);
            assert_eq!(cache.pack(records.clone(), true).unwrap(), packed);
            let mut no_receiver = records.clone();
            for record in &mut no_receiver {
                record.caustic_receiver_front = false;
            }
            let untagged = cache.pack(no_receiver.clone(), true).unwrap();
            assert_eq!(untagged, pack(no_receiver).unwrap());
            assert_eq!(untagged.1, packed.1);
            assert!(untagged.0.as_chunks::<{ TRIANGLE_BYTES as usize }>().0.iter().all(|record| record[124..128] == [0; 4]));
            assert_eq!(cache.pack(records, true).unwrap(), packed);
            let mut tags = 0;
            for record in packed.0.as_chunks::<{ TRIANGLE_BYTES as usize }>().0 {
                let float = |at| f32::from_le_bytes(record[at..at + 4].try_into().unwrap());
                let front_vertices = [4, 20, 36].into_iter().all(|at| float(at) == packed_front_y);
                let tag = float(124); // Triangle.nc.w; 7 vec4s, then .w
                assert_eq!(tag, f32::from(u8::from(front_vertices)));
                tags += usize::from(tag == 1.0);
            }
            assert_eq!(tags, 2);
        }
    }

    #[test]
    fn exact_reuse_reapplies_the_permutation_to_fresh_appearance() {
        let cache = LayoutCache::default();
        let a: Vec<_> = (0..51).map(tri).collect(); // repeated centroids stress tie order
        let mut b = a.clone();
        let data = cache.pack(a, true).unwrap();
        b[13].color = [0.6, 0.2, 0.1, 0.0];
        b[13].ggx_alpha = 0.25;
        b[13].dielectric_f0 = 0.04;
        b[13].optics_or_coat = [0.70, 0.12_f32.powi(2), 0.04, 0.0];
        b[13].normals = [[1.0, 0.0, 0.0]; 3];
        let hit = cache.pack(b.clone(), true).unwrap();
        assert_ne!(data.0, hit.0);
        assert_eq!(data.1, hit.1);
        assert_eq!(pack(b).unwrap(), hit);
        let s = cache.snapshot().unwrap();
        assert_eq!(s.bvh_builds, 1);
        assert_eq!(s.layout_hits, 1);
        assert_eq!(s.triangle_records_packed, 102);
    }
    #[test]
    fn key_keeps_bitwise_geometry_occurrence_and_capture_order() {
        let cache = LayoutCache::default();
        let mut a: Vec<_> = (0..30).map(tri).collect();
        cache.pack(a.clone(), true).unwrap();
        a[0].vertices[0][0] = f32::from_bits(1);
        cache.pack(a.clone(), true).unwrap();
        a[4].occurrence += 7;
        cache.pack(a.clone(), true).unwrap();
        a.swap(5, 6);
        cache.pack(a, true).unwrap();
        let s = cache.snapshot().unwrap();
        assert_eq!(s.bvh_builds, 4);
        assert_eq!(s.layout_hits, 0);
    }
    #[test]
    fn bypass_does_not_evict_or_grow_the_resident_entry() {
        let cache = LayoutCache::default();
        let a: Vec<_> = (0..LAYOUT_TRIANGLES as u32).map(tri).collect();
        cache.pack(a.clone(), true).unwrap();
        let before = cache.snapshot().unwrap().retained_bytes;
        assert!(before > 0 && before <= LAYOUT_BYTES);
        let mut big = a.clone();
        big.push(tri(LAYOUT_TRIANGLES as u32));
        cache.pack(big, true).unwrap();
        cache.pack(a.clone(), false).unwrap();
        cache.pack(a, true).unwrap();
        let s = cache.snapshot().unwrap();
        assert_eq!(s.bypasses, 2);
        assert_eq!(s.bvh_builds, 3);
        assert_eq!(s.layout_hits, 1);
        assert_eq!(s.retained_bytes, before);
    }
}

#[cfg(test)]
mod tiled_diagnostic_tests {
    use super::*;
    #[test]
    fn addresses_match_nonzero_tiles_and_supersampling() {
        let p = tiled_failure_pixel(2 * 64 + 13, [256, 128, 64, 2]);
        assert!(p.contains("full-frame sample (525, 258)"));
        assert!(p.contains("output pixel (262, 129)"));
        let p = tiled_failure_pixel(2 * 18 + 13, [768, 384, 18, 1]);
        assert!(p.contains("full-frame sample (781, 386)"));
        assert!(p.contains("output pixel (781, 386)"));
    }
}
