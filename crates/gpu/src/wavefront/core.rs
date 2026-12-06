//! Bounded wavefront work, stepped one complete pass at a time by the image host.
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use wgpu::util::DeviceExt;
#[path = "contact_layout.rs"]
pub(super) mod contact_layout;
pub(super) type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub(super) type V3 = [f32; 3];
fn aging_program() -> Result<&'static str> {
    // Reuse the exact periodic mask code; the subsequent legacy closure is
    // specific to the other Triangle ABI and is never imported here.
    include_str!("../path/aging.wgsl").split_once("fn aged_surface(")
        .map(|(shared, _)| shared).ok_or_else(|| "missing legacy aging mask boundary".into())
}

const SHADER: &str = concat!(include_str!("wavefront.wgsl"), "\n", include_str!("closed_carrier_forward.wgsl"), "\n", include_str!("smooth_interface.wgsl"), "\n", include_str!("rough_interface.wgsl"), "\n", include_str!("hdr_stub.wgsl"));
const DELTA_SCOUT_STRIDE: u32 = 128;
const DELTA_SCOUT_PER_ENDPOINT: u32 = 8192;
const DELTA_LIGHT_CACHE_GROUPS: u32 = 2;
const DELTA_LIGHT_CACHE_BATCHES: u32 = DELTA_SCOUT_PER_ENDPOINT.div_ceil(64 * DELTA_LIGHT_CACHE_GROUPS);
// Atomic counter, alignment padding, then one vec2<u32> per scout.
pub(super) const DELTA_LIGHT_CACHE_BYTES: u64 = 8 + DELTA_SCOUT_PER_ENDPOINT as u64 * 8;
const DELTA_CAMERA_KEY: std::ops::Range<usize> =
    (super::tile_capture::FILM_WINDOW_OFFSET - super::OPTICAL_VOLUME_CAP * 144)
    ..(super::tile_capture::FILM_WINDOW_OFFSET - (super::OPTICAL_VOLUME_CAP - 1) * 144);
const DELTA_SCOUT_BATCHES: u32 = (11 + 2 * DELTA_SCOUT_PER_ENDPOINT).div_ceil(DELTA_SCOUT_STRIDE);

pub(super) const LIGHT_CAP: usize = 16;
pub(super) const TRIANGLE_BYTES: u64 = 144;
// Shared ABI with DELTA_RECEIVER_TAG in wavefront.wgsl. The bonded
// diagnostic reserves -1 and positive indices, not this opt-in tag.
const DELTA_RECEIVER_TAG: f32 = -2.0;
const ATLAS_RECEIVER_TAG: f32 = -3.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReceiverTag {
    None,
    Delta,
    Atlas,
}

impl ReceiverTag {
    const fn packed(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Delta => DELTA_RECEIVER_TAG,
            Self::Atlas => ATLAS_RECEIVER_TAG,
        }
    }
}

pub(super) const PATH_BYTES: u64 = 11 * 16;
pub(super) const PATH_EXTRA_BYTES: u64 = PATH_BYTES - 144;
pub(super) const NODE_BYTES: u64 = 32;

#[derive(Clone, Copy)]
pub(super) enum Light {
    Rectangle { position: V3, half_u: V3, half_v: V3, radiance: V3 },
    Punctual { position: V3, strength: V3, reference_sq: f32, minimum_sq: f32, axis: V3, cone: Option<[f32;2]> },
}
pub(super) struct Studio {
    pub(super) environment: V3,
    pub(super) lights: Vec<Light>,
    pub(super) glossy_direct_mis: bool,
}
#[derive(Clone, Copy)]
pub(super) struct Triangle {
    pub(super) capture_index: u32, // CPU layout permutation; never serialized
    pub(super) receiver: ReceiverTag, // certified membership travels with the BVH permutation
    pub(super) occurrence: u32,
    pub(super) ggx_alpha: f32,
    pub(super) dielectric_f0: f32,
    pub(super) passive_stage: bool,
    pub(super) multiple_scattering: bool,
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
            vec4(&mut geom, n, match index {
                0 => t.dielectric_f0,
                1 => f32::from(u8::from(t.passive_stage)),
                _ => t.receiver.packed(),
            });
        }
        words(&mut geom, t.optics_or_coat);
    }
    Ok(geom)
}
/// Qualification only: native BVH layout plus a bound sidecar. Production
/// still refuses unintegrated bonded meshes instead of silently rendering.
#[allow(dead_code, reason = "consumed by the bonded layout qualification harness")]
fn pack_bonded_layout(
    mut triangles: Vec<Triangle>,
    pairs: &[contact_layout::ContactPair],
) -> Result<(Vec<u8>, Vec<u8>, Vec<[u32; 4]>)> {
    if triangles.iter().any(|t| t.receiver != ReceiverTag::None) {
        return Err("bonded sidecar and receiver annotations cannot share the same packed lane".into());
    }
    let n=triangles.len();
    u32::try_from(n)?;
    for (i, t) in triangles.iter_mut().enumerate() {
        t.capture_index = i as u32;
    }
    let tree = build_layout(&mut triangles)?;
    let records = contact_layout::remap(n, triangles.iter().map(|t| {
        (t.capture_index, contact_layout::FacetIdentity {
            occurrence: t.occurrence,
            vertices: t.vertices.map(|p|p.map(f32::to_bits)),
            ior_bits: t.optics_or_coat[3].to_bits(),
        })
    }), pairs)?;
    // Word index 31 is the unused fourth
    // normal-corner component in the nine-vec4 native triangle ABI.
    // Store a positive exact f32 integer, not a subnormal bitcast; zero
    // remains the no-mate sentinel. Normal rendering never sets it.
    if n > 16_777_216 {
        return Err("bonded triangle slots exceed exact binary32 indices".into());
    }
    let closed_carriers = pairs.iter().map(|p| p.metal.1.occurrence)
        .collect::<std::collections::BTreeSet<_>>();
    let mut geometry = pack_triangles(n, triangles.iter().copied())?;
    for (slot, triangle) in triangles.iter().enumerate() {
        if closed_carriers.contains(&triangle.occurrence) {
            // Negative one marks an exposed face of a separately certified
            // closed carrier. A positive reciprocal slot is written below.
            let start = slot * TRIANGLE_BYTES as usize + 31 * 4;
            geometry[start..start + 4].copy_from_slice(&(-1.0_f32).to_le_bytes());
        }
    }
    for [slot, mate, _, _] in &records {
        let start = *slot as usize * TRIANGLE_BYTES as usize + 31 * 4;
        geometry[start..start + 4].copy_from_slice(&(*mate as f32 + 1.0).to_le_bytes());
    }
    Ok((geometry, tree, records))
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
#[cfg(test)]
mod layout_tests {
    use super::*;
    fn tri(i: u32) -> Triangle {
        let x = (i / 3) as f32;
        Triangle {
            receiver: ReceiverTag::None,
            capture_index: 0,
            occurrence: i + 1,
            ggx_alpha: 0.0,
            dielectric_f0: 0.0,
            passive_stage: false,
            multiple_scattering: false,
            brush: [0.0; 4],
            vertices: [[x, 0.0, 0.0], [x, 1.0, 0.0], [x, 0.0, 1.0]],
            color: [0.2, 0.3, 0.4, 0.0],
            normals: [[0.0; 3]; 3],
            optics_or_coat: [0.0; 4],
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
        b[13].optics_or_coat = [0.70,0.12_f32.powi(2),0.04,0.0];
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
    fn cached_layout_reapplies_the_receiver_tag_after_its_permutation() {
        let cache = LayoutCache::default();
        let base: Vec<_> = (0..64).rev().map(tri).collect();
        let mut tagged = base.clone();
        let occurrence = tagged[25].occurrence as f32;
        tagged[25].receiver = ReceiverTag::Delta;
        let atlas_occurrence = tagged[7].occurrence as f32;
        tagged[7].receiver = ReceiverTag::Atlas;
        let plain = cache.pack(base, true).unwrap();
        let reuses = cache.pack(tagged.clone(), true).unwrap();
        assert_eq!(reuses, pack(tagged).unwrap());
        assert_eq!(plain.1, reuses.1);
        let read = |r: &[u8], at| f32::from_le_bytes(r[at..at + 4].try_into().unwrap());
        for tri in plain.0.chunks_exact(TRIANGLE_BYTES as usize) {
            assert_eq!(read(tri, 124), 0.);
        }
        let mut tagged_count = 0;
        let mut atlas_count = 0;
        for tri in reuses.0.chunks_exact(TRIANGLE_BYTES as usize) {
            let yes = read(tri, 12) == occurrence;
            let atlas = read(tri, 12) == atlas_occurrence;
            assert_eq!(read(tri, 124), if yes { DELTA_RECEIVER_TAG } else if atlas { ATLAS_RECEIVER_TAG } else { 0. });
            atlas_count += usize::from(atlas);
            tagged_count += usize::from(yes);
        }
        assert_eq!(tagged_count, 1);
        assert_eq!(atlas_count, 1);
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
                if !bounded(position) || !nonnegative(strength)
                    || !reference_sq.is_finite() || !minimum_sq.is_finite()
                    || minimum_sq <= 0.0 || reference_sq < minimum_sq || !bounded(axis)
                    || cone.is_some_and(|[out,inner]| !out.is_finite() || !inner.is_finite() || inner <= out)
                {
                    return Err("invalid or unrepresentable punctual emitter".into());
                }
                // Fourth component zero marks a point; it cannot be hit by
                // camera/BSDF continuations or enter area-light MIS.
                vec4(&mut data, position, 0.0);
                vec4(&mut data, strength, 0.0);
                vec4(&mut data, axis, minimum_sq);
                let [out,inner]=cone.unwrap_or([0.0,1.0]);
                vec4(&mut data, [reference_sq,out,inner], f32::from(u8::from(cone.is_some())));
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
                Light::Punctual { .. } => unreachable!("already packed punctual emitter"),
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

pub(super) type BondContinuation = ([f32; 4], [u32; 3]);

pub(super) struct BondDiagnosticHit {
    pub(super) occurrence:u32,
    pub(super) ordinal:usize,
    pub(super) point:V3,
    pub(super) bond_ordinal:Option<usize>,
    pub(super) optical:[f32;8],
    pub(super) continuation:BondContinuation,
    pub(super) exit_shading:[f32;8],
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
        Self::open_device(8,6,false)
    }
    pub(super) fn open_tiled_final() -> Result<Self> {
        Self::open_device(8, 6, true)
    }
    pub(super) fn open_importance_lights() -> Result<Self> {
        let mut engine=Self::open_normal()?;
        engine.importance_lights=true;
        Ok(engine)
    }
    pub(super) fn open_panel_benchmark(
        panels: Box<[solidcraft_render::job::AreaLight]>, weighted: bool, occlusion_hint: bool,
    ) -> Result<Self> {
        let mut engine=Self::open_normal()?;
        engine.importance_lights=weighted;
        engine.occlusion_hint=weighted&&occlusion_hint;
        engine.benchmark_panels=Some(panels);
        Ok(engine)
    }
    pub(super) fn open_optical_fixture() -> Result<Self> {
        Self::open_with_storage_buffers(7)
    }
    fn open_with_storage_buffers(storage_buffers: u32) -> Result<Self> {
        Self::open_device(storage_buffers,storage_buffers,false)
    }
    fn open_device(preferred:u32,minimum:u32,tiled_final:bool) -> Result<Self> {
        let policy = crate::env::policy()?;
        let (adapter, _) =
            solidcraft_viewport_gpu::select::pick_path(policy, |_| true).ok_or("no Vulkan or Metal device satisfies SOLIDCRAFT_GPU policy")?;
        let mut limits = wgpu::Limits::downlevel_defaults();
        limits.max_storage_buffers_per_shader_stage = preferred.min(adapter.limits().max_storage_buffers_per_shader_stage).max(minimum);
        if tiled_final {
            // Request a larger binding envelope only on the experimental Final
            // device; this request does not allocate or relax job admission.
            let supported = adapter.limits();
            let binding = supported.max_storage_buffer_binding_size
                .min(supported.max_buffer_size)
                .min(256 << 20);
            limits.max_storage_buffer_binding_size = limits.max_storage_buffer_binding_size.max(binding);
            limits.max_buffer_size = limits.max_buffer_size.max(binding);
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
        self.device.limits().max_storage_buffers_per_shader_stage>=7
    }
    pub(super) fn supports_delta_light_cache(&self) -> bool {
        self.device.limits().max_storage_buffers_per_shader_stage >= 7
            && self.geometry_binding_limit() >= DELTA_LIGHT_CACHE_BYTES
    }
    pub(super) fn geometry_binding_limit(&self) -> u64 {
        let limits = self.device.limits();
        limits.max_buffer_size.min(limits.max_storage_buffer_binding_size as u64)
    }
    // Diagnostic-only dispatch through the same packed geometry, BVH and trace
    // function as the image executor. Does not dispatch shade or make a film.
    pub(super) fn capture_bond_diagnostic(&self,camera:&[u8],geometry:Vec<Triangle>,rays:&[(V3,V3)],support:[f32;24]) -> Result<Vec<BondDiagnosticHit>> {
        self.ensure_available()?;
        use wgpu::BufferUsages as B;
        if rays.is_empty() || rays.len()>8192 {return Err("invalid bonded diagnostic ray count".into());}
        let (geometry,nodes)=pack(geometry)?;
        let mut input=Vec::new();
        input.try_reserve_exact(rays.len()*32)?;
        for &(o,d) in rays {vec4(&mut input,o,0.);vec4(&mut input,d,0.);}
        let bytes=rays.len() as u64*128;
        let device=&self.device;
        let guard=device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader=device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label:Some("Penumbra native bonded hit receipt"),
            source:wgpu::ShaderSource::Wgsl([SHADER,"\n",aging_program()?,include_str!("aging_wavefront.wgsl"),
                "\n",include_str!("bond_probe.wgsl")].concat().into()),
        });
        let pipeline=device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label:Some("Penumbra native bonded hit receipt"),layout:None,module:&shader,
            entry_point:Some("bond_probe"),compilation_options:Default::default(),cache:None,
        });
        let init=|label,contents,usage|device.create_buffer_init(&wgpu::util::BufferInitDescriptor {label:Some(label),contents,usage});
        let empty=|label,usage|device.create_buffer(&wgpu::BufferDescriptor {label:Some(label),size:bytes,usage,mapped_at_creation:false});
        let c=init("camera",camera,B::UNIFORM);
        let g=init("geometry",&geometry,B::STORAGE);
        let n=init("nodes",&nodes,B::STORAGE);
        let query=init("rays",&input,B::STORAGE);
        let mut support_bytes=Vec::with_capacity(96);
        words(&mut support_bytes,support);
        let witness=init("bond footprint",&support_bytes,B::UNIFORM);
        let out=empty("receipt",B::STORAGE|B::COPY_SRC);
        let read=empty("readback",B::MAP_READ|B::COPY_DST);
        let bind=device.create_bind_group(&wgpu::BindGroupDescriptor {label:None,layout:&pipeline.get_bind_group_layout(0),
            entries:&[(0,&c),(1,&g),(2,&n),(8,&query),(9,&out),(10,&witness)].map(|(binding,b)|wgpu::BindGroupEntry{binding,resource:b.as_entire_binding()})});
        let mut enc=device.create_command_encoder(&Default::default());
        {
            let mut compute=enc.begin_compute_pass(&Default::default());
            compute.set_pipeline(&pipeline);
            compute.set_bind_group(0,&bind,&[]);
            compute.dispatch_workgroups((rays.len() as u32).div_ceil(64),1,1);
        }
        enc.copy_buffer_to_buffer(&out,0,&read,0,bytes);
        if let Some(e)=pollster::block_on(guard.pop()) {return Err(e.into());}
        let index=self.queue.submit([enc.finish()]);
        let slice=read.slice(..);
        let (send,recv)=std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read,move |r|{let _=send.send(r);});
        device.poll(wgpu::PollType::Wait{submission_index:Some(index),timeout:Some(Duration::from_secs(30))})?;
        recv.recv_timeout(Duration::from_secs(5))??;
        let mapped=slice.get_mapped_range()?;
        let mut result=Vec::new();
        result.try_reserve_exact(rays.len())?;
        for p in mapped.as_chunks::<128>().0 {
            let word=|i:usize| u32::from_le_bytes(p[i*4..(i+1)*4].try_into().unwrap());
            let point=[0,1,2].map(|i| f32::from_bits(word(i)));
            let ordinal=word(5);
            let optical=std::array::from_fn(|i| f32::from_bits(word(8+i)));
            let continuation=(std::array::from_fn(|i| f32::from_bits(word(16+i))),[word(20),word(21),word(22)]);
            let exit_shading=std::array::from_fn(|i| f32::from_bits(word(24+i)));
            if word(6)!=0 || ordinal==0 || point.into_iter().chain(optical).chain(continuation.0).chain(exit_shading).any(|v|!v.is_finite()) {
                return Err("unqualified native traversal in bonded hit receipt".into());
            }
            result.push(BondDiagnosticHit{occurrence:word(4),ordinal:(ordinal-1) as usize,point,
                bond_ordinal:word(7).checked_sub(1).map(|i|i as usize),optical,continuation,exit_shading});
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
        let guard = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Penumbra pinhole guide"),
            source: wgpu::ShaderSource::Wgsl([SHADER, "\n", include_str!("guide_primary.wgsl"), "\n",
               aging_program()?, include_str!("aging_wavefront.wgsl")].concat().into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Penumbra pinhole guide"),
            layout: None,
            module: &shader,
            entry_point: Some("guide_primary"),
            compilation_options: Default::default(),
            cache: None,
        });
        let init = |label, contents, usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage });
        let empty =
            |label, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes, usage, mapped_at_creation: false });
        let c = init("camera", camera, B::UNIFORM);
        let g = init("geometry", &geometry, B::STORAGE);
        let n = init("nodes", &nodes, B::STORAGE);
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
        if let Some(error) = pollster::block_on(guard.pop()) {
            return Err(error.into());
        }
        let index = self.queue.submit([enc.finish()]);
        let slice = read.slice(..);
        let (send, recv) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = send.send(r);
        });
        self.device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: Some(Duration::from_secs(30)) })?;
        recv.recv_timeout(Duration::from_secs(5))??;
        let mapped = slice.get_mapped_range()?;
        let mut output = Vec::new();
        output.try_reserve_exact(pixels as usize)?;
        // Collision-free capture-local IDs: compact the exact tuple, never hash
        // truncation or names. A foreign job may not reuse this as an ID map.
        let mut exact: Vec<[u32; 4]> = Vec::new();
        exact.try_reserve_exact(pixels as usize)?;
        for p in mapped.as_chunks::<32>().0 {
            let words: [u32; 8] = std::array::from_fn(|i| u32::from_le_bytes(p[i * 4..(i + 1) * 4].try_into().unwrap()));
            let tuple = [words[4], words[5], words[6], words[7]];
            if tuple[0] != 0 {
                exact.push(tuple)
            }
        }
        exact.sort_unstable();
        exact.dedup();
        for p in mapped.as_chunks::<32>().0 {
            let words: [u32; 8] = std::array::from_fn(|i| u32::from_le_bytes(p[i * 4..(i + 1) * 4].try_into().unwrap()));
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
struct DeltaLightStage {
    pipeline: wgpu::ComputePipeline,
    optical_key: [u8; 144],
    ready: bool,
}
struct DeltaScatterPipelines {
    batches: u32,
    shell_mask: u32,
    light_count: u32,
    scout: wgpu::ComputePipeline,
    light_cache: Option<DeltaLightStage>,
}
pub(super) struct Run {
    contact_capture: Option<super::tile_capture::TileCapture>,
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
    delta_scout: Option<DeltaScatterPipelines>,
    shade: wgpu::ComputePipeline,
    shadow: wgpu::ComputePipeline,
    sum: wgpu::ComputePipeline,
    depth: u32,
    pixels: u32,
    adaptive: Option<Arc<[u8]>>,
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

impl Run {
    pub(super) fn new(
        gpu: Arc<Device>,
        camera: Vec<u8>,
        light_data: Vec<u8>,
        mut caustic_data: Option<Vec<u8>>,
        geometry: Vec<Triangle>,
        pixels: u32,
        depth: u32,
        layout:Option<(&LayoutCache,bool)>,
        texture_data:Option<Vec<u8>>,
        adaptive: Option<Arc<[u8]>>,
        aging: bool,
        hdr_data: Option<Vec<u8>>,
        capture: Option<(super::tile_capture::TileCaptureAudit, solidcraft_render::job::ExecutionIdentity)>,
    ) -> Result<Self> {
        gpu.ensure_available()?;
        let device = &gpu.device;
        let (geo, node) = match layout {
            Some((cache,eligible))=>cache.pack(geometry,eligible)?,
            None=>pack(geometry)?,
        };
        let binding_limit = gpu.geometry_binding_limit();
        if geo.len() as u64 > binding_limit || node.len() as u64 > binding_limit {
            return Err("Penumbra geometry buffers exceed the device binding envelope".into());
        }
        if texture_data.is_some() && (caustic_data.is_some() || !gpu.supports_texture_storage()) {
            return Err("unsupported Penumbra texture storage combination".into());
        }
        if let Some(budgets)=adaptive.as_ref(){
            let irradiance=caustic_data.as_mut().ok_or("adaptive qualification needs the caustic fixture")?;
            if budgets.len()!=pixels as usize || irradiance.len()!=16+128*128*4 {
                return Err("unmatched adaptive fixture buffer".into());
            }
            irradiance.extend(budgets.iter().flat_map(|&b|f32::from(b).to_le_bytes()));
        }
        let contact_capture = capture.map(|identity| {
            if caustic_data.is_some() {
                return Err("tiled contact audit cannot bind fixture caustics".into());
            }
            super::tile_capture::TileCapture::new(
                identity, [&geo, &node, &light_data], texture_data.as_deref(), hdr_data.as_deref(), &camera,
            )
        }).transpose()?;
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
            let from="const IMPORTANCE_LIGHTS: bool = false;";
            if !source.contains(from) {return Err("missing light selection probe switch".into());}
            let mut selected=source.replace(from,"const IMPORTANCE_LIGHTS: bool = true;");
            if gpu.occlusion_hint {
                let from="const OCCLUSION_LIGHTS: bool = false;";
                if !selected.contains(from) {return Err("missing occlusion proposal switch".into());}
                selected=selected.replace(from,"const OCCLUSION_LIGHTS: bool = true;");
            }
            std::borrow::Cow::Owned(selected)
        } else {source};
        let source = if adaptive.is_some(){
            let src=source.into_owned();
            let limit="    let i=id.x;if i>=camera.dims.x*camera.dims.y{return;}";
            let filtered=format!("{limit}\n    if camera.dims.w>=u32(optical_receiver.irradiance[16384u+i]) {{return;}}");
            let mut s=src;
            for entry in ["primary","accumulate"] {
                let key=format!("fn {entry}(@builtin(global_invocation_id) id: vec3<u32>) {{\n{limit}");
                if !s.contains(&key){return Err("adaptive shader remap cannot find stage".into());}
                let value=format!("fn {entry}(@builtin(global_invocation_id) id: vec3<u32>) {{\n{filtered}");
                s=s.replace(&key,&value);
            }
            let old="    incoming.ids[i]=i;\n    if i==0u {atomicStore(&incoming.size,camera.dims.x*camera.dims.y);}";
            if !s.contains(old){return Err("adaptive shader remap cannot find queue".into());}
            let new="    if camera.dims.w<24u {\n        incoming.ids[i]=i;\n        if i==0u {atomicStore(&incoming.size,camera.dims.x*camera.dims.y);}\n    } else {\n        let offset=atomicAdd(&incoming.size,1u);\n        incoming.ids[offset]=i;\n    }";
            std::borrow::Cow::Owned(s.replace(old,new))
        }else{source};
        let source = if hdr_data.is_some() {
            if caustic_data.is_some() || !gpu.supports_hdr_storage(texture_data.is_some()) {
                return Err("unsupported Penumbra HDRI binding combination".into());
            }
            let stub = include_str!("hdr_stub.wgsl");
            let switch = "const HDR_ENABLED: bool = false;";
            if !source.contains(stub) || !source.contains(switch) { return Err("missing HDRI shader markers".into()); }
            let binding=8+u32::from(texture_data.is_some());
            let hdr=include_str!("hdr_environment.wgsl").replace("HDR_BINDING",&binding.to_string());
            std::borrow::Cow::Owned(source.replace(stub,&hdr).replace(switch,"const HDR_ENABLED: bool = true;"))
        } else {source};
        // Camera.optical_meta.y is the immutable feature word; bit 2 is
        // emitted only by the separately certified finite slab producer.
        let feature_at = super::CAMERA_OPTICAL_FEATURES_OFFSET;
        let finite_slab = camera.get(feature_at..feature_at+4).is_some_and(|word| {
            u32::from_le_bytes([word[0],word[1],word[2],word[3]]) & super::OPTICAL_FINITE_SLAB_BIT != 0
        });
        let source = if finite_slab {
            let switch = "const FINITE_THROUGH_SLAB: bool = false;";
            if !source.contains(switch) { return Err("missing finite slab shader switch".into()); }
            std::borrow::Cow::Owned(source.replace(switch, "const FINITE_THROUGH_SLAB: bool = true;"))
        } else {source};
        // This is a pipeline policy, not a per-tile camera setting.
        let resilient = camera.get(feature_at..feature_at+4).is_some_and(|word| {
            u32::from_le_bytes([word[0],word[1],word[2],word[3]]) & super::OPTICAL_RESILIENT_BIT != 0
        });
        let source = if resilient {
            let switch = "const RESILIENT_OPTICS: bool = false;";
            if !source.contains(switch) { return Err("missing optical resilience shader switch".into()); }
            std::borrow::Cow::Owned(source.replace(switch, "const RESILIENT_OPTICS: bool = true;"))
        } else {source};
        let witness_at=super::CAMERA_DELTA_WITNESS_OFFSET;
        let delta_flags = u32::from_le_bytes(camera.get(witness_at..witness_at+4)
            .ok_or("missing delta witness shell mask")?.try_into()?);
        let delta_shells = delta_flags & super::DELTA_SHELL_MASK;
        if delta_flags & !(super::DELTA_SHELL_MASK | super::DELTA_DISTINCT_BIT) != 0
            || delta_shells == 0 && delta_flags != 0 {
            return Err("invalid delta witness shell mask".into());
        }
        if delta_flags & super::DELTA_DISTINCT_BIT != 0 && geo.len() as u64 / TRIANGLE_BYTES > 1 << 24 {
            return Err("Penumbra distinct caustic facet keys exceed exact f32 integer encoding".into());
        }
        let delta_witness = delta_shells != 0;
        let delta_lights = if delta_witness {
            let at = super::CAMERA_FINITE_LIGHT_COUNT_OFFSET;
            let word = camera.get(at..at + 4).ok_or("missing delta witness light count")?;
            let n = f32::from_le_bytes(word.try_into()?);
            if !(1.0..=LIGHT_CAP as f32).contains(&n) || n.fract() != 0.0 {
                return Err("invalid delta witness finite light count".into());
            }
            n as u32
        } else { 0 };
        // The source-side cache is keyed to slot zero and one emitter;
        // neither another shell nor another emitter can reuse it.
        let cache_enabled = delta_lights == 1 && delta_shells == 1 && gpu.supports_delta_light_cache();
        let source=if delta_witness {
            if caustic_data.is_some() || texture_data.is_some() || hdr_data.is_some() {
                return Err("unsupported Penumbra delta witness storage combination".into());
            }
            let cache_stub = "// PENUMBRA_DELTA_LIGHT_CACHE\nfn delta_cached_pair(i:u32)->vec2<u32> {return vec2(MISS);}\nfn delta_cache_ready()->bool {return true;}";
            let switch="const DELTA_MESH_WITNESS: bool = false;";
            let cache_switch = "const DELTA_LIGHT_CACHE_ENABLED: bool = false;";
            let stride = "const DELTA_SCOUT_STRIDE: u32 = 0u;";
            let budget = "const DELTA_SCOUT_PER_ENDPOINT: u32 = 0u;";
            if [switch, stride, budget, cache_stub, cache_switch].into_iter().any(|marker| !source.contains(marker)) {
                return Err("missing native delta mesh specialization markers".into());
            }
            let source = if cache_enabled {
                std::borrow::Cow::Owned(source.replace(cache_stub,include_str!("delta_light_cache.wgsl"))
                    .replace(cache_switch,"const DELTA_LIGHT_CACHE_ENABLED: bool = true;"))
            } else {
                source
            };
            std::borrow::Cow::Owned(source.replace(switch,"const DELTA_MESH_WITNESS: bool = true;")
                .replace(stride,&format!("const DELTA_SCOUT_STRIDE: u32 = {DELTA_SCOUT_STRIDE}u;"))
                .replace(budget,&format!("const DELTA_SCOUT_PER_ENDPOINT: u32 = {DELTA_SCOUT_PER_ENDPOINT}u;")))
        }else{source};
        let source = if aging {
            let switch = "const AGING_ENABLED: bool = false;";
            if !source.contains(switch) { return Err("missing aging support switch".into()); }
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
        let guard = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("wavefront proof"), source: wgpu::ShaderSource::Wgsl(source) });
        use wgpu::BufferUsages as B;
        let init = |label: &str, contents: &[u8], usage: B| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage });
        let empty = |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
        // create_buffer_init writes into its mapped allocation before
        // returning; these CPU staging vectors have no later reader.
        let params = init("camera", &camera, B::UNIFORM | B::COPY_DST);
        let optical_key = if cache_enabled {
            Some(camera.get(DELTA_CAMERA_KEY).ok_or("missing delta cache optical key")?
                .try_into()?)
        } else { None };
        drop(camera);
        let triangles = init("triangles", &geo, B::STORAGE);
        drop(geo);
        let bvh = init("nodes", &node, B::STORAGE);
        drop(node);
        let paths = empty("path states", u64::from(pixels) * PATH_BYTES, B::STORAGE);
        let queue_usage = B::STORAGE | B::COPY_DST
            | if delta_witness { B::COPY_SRC } else { B::empty() };
        let q0 = empty("even queue", 4 + u64::from(pixels) * 4, queue_usage);
        let q1 = empty("odd queue", 4 + u64::from(pixels) * 4, queue_usage);
        let film_bytes = u64::from(pixels) * if selected == 0 { 16 } else { 32 };
        let film = empty("linear film", film_bytes, B::STORAGE | B::COPY_SRC | B::COPY_DST);
        let readback = empty("readback", film_bytes, B::COPY_DST | B::MAP_READ);
        let lights = init("studio lights", &light_data, B::UNIFORM);
        drop(light_data);
        let auxiliary = caustic_data.as_ref().map(|data| init("fixture caustic irradiance", data, B::STORAGE))
            .or_else(||texture_data.as_ref().map(|data|init("immutable planar textures",data,B::STORAGE)));
        drop((caustic_data, texture_data));
        let hdr = hdr_data.as_ref().map(|data|init("immutable HDRI table",data,B::STORAGE));
        drop(hdr_data);
        let delta_light_cache = cache_enabled.then(|| empty(
            "delta light candidate cache", DELTA_LIGHT_CACHE_BYTES, B::STORAGE
        ));
        let entries: Vec<_> = (0..(8 + u32::from(auxiliary.is_some()) + u32::from(hdr.is_some()) + u32::from(cache_enabled)))
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: if binding == 0 || binding == 7 {
                        wgpu::BufferBindingType::Uniform
                    } else {
                        wgpu::BufferBindingType::Storage { read_only: binding <= 2 || (binding >= 8 && !cache_enabled) }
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
            all.extend(delta_light_cache.iter());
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
        let primary = pipe("primary");
        let intersect = pipe("intersect");
        let delta_scout = delta_witness.then(|| DeltaScatterPipelines {
            batches: DELTA_SCOUT_BATCHES * delta_lights * delta_shells.count_ones(),
            shell_mask: delta_shells,
            light_count: delta_lights,
            scout: pipe("scout_delta_mesh"),
            light_cache: optical_key.map(|optical_key| DeltaLightStage {
                pipeline: pipe("build_delta_light_cache"),
                optical_key,
                ready: false,
            }),
        });
        let shade = pipe("shade");
        let shadow = pipe("shadow");
        let sum = pipe("accumulate");
        if let Some(error) = pollster::block_on(guard.pop()) {
            return Err(error.into());
        }
        Ok(Self { contact_capture, gpu, params, q0, q1, film, readback, film_bytes, even, odd, primary, intersect, delta_scout, shade, shadow, sum, pixels, depth, adaptive, sample: 0 })
    }
    // Keep shader pipelines, scene buffers and flight scratch across all tiles.
    pub(super) fn reset_tile(&mut self, camera: &[u8], pixels: u32) -> Result<()> {
        self.gpu.ensure_available()?;
        if self.adaptive.is_some() || pixels == 0 || u64::from(pixels)*16 > self.film_bytes
            || camera.len() as u64 != self.params.size() {
            return Err("invalid wavefront tile reset".into());
        }
        if let Some(scout) = &self.delta_scout {
            let at = super::CAMERA_DELTA_WITNESS_OFFSET;
            let lights = super::CAMERA_FINITE_LIGHT_COUNT_OFFSET;
            if camera.get(at..at+4) != Some(scout.shell_mask.to_le_bytes().as_slice())
                || camera.get(lights..lights+4) != Some((scout.light_count as f32).to_le_bytes().as_slice())
            {
                return Err("delta witness schedule changed between tiles".into());
            }
            if scout.light_cache.as_ref().is_some_and(|cache|
                camera.get(DELTA_CAMERA_KEY) != Some(cache.optical_key.as_slice())
            ) {
                return Err("delta light cache optical identity changed between tiles".into());
            }
        }
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        encoder.clear_buffer(&self.film, 0, None);
        self.gpu.queue.write_buffer(&self.params, 0, camera);
        self.wait(self.gpu.queue.submit([encoder.finish()]))?;
        if let Some(capture) = self.contact_capture.as_mut() {
            capture.set_camera(camera)?;
        }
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
    fn scout_pending(&self, mut batch: wgpu::CommandEncoder, next: &wgpu::Buffer) -> Result<bool> {
        batch.copy_buffer_to_buffer(next, 0, &self.readback, 0, 4);
        let index = self.gpu.queue.submit([batch.finish()]);
        let slice = self.readback.slice(..4);
        let (send, recv) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| { let _ = send.send(result); });
        self.wait(index)?;
        recv.recv_timeout(Duration::from_secs(5))??;
        let mapped = slice.get_mapped_range()?;
        let work = mapped.iter().any(|byte| *byte != 0);
        drop(mapped);
        self.readback.unmap();
        Ok(work)
    }
    pub(super) fn pass(&mut self) -> Result<()> {
        self.pass_inner(None)
    }
    pub(super) fn pass_cancellable(
        &mut self,
        cancel: &solidcraft_render::job::CancelToken,
    ) -> solidcraft_render::job::Result<()> {
        cancel.check()?;
        let result = self.pass_inner(Some(cancel));
        cancel.check()?;
        result.map_err(super::device_error)
    }
    fn ensure_delta_light_cache(&mut self, cancel: Option<&solidcraft_render::job::CancelToken>) -> Result<()> {
        if let Some(cache) = self.delta_scout.as_ref().and_then(|p| p.light_cache.as_ref()) {
            if !cache.ready {
                for _ in 0..DELTA_LIGHT_CACHE_BATCHES {
                    if let Some(cancel) = cancel { cancel.check()?; }
                    let mut batch = self.gpu.device.create_command_encoder(&Default::default());
                    {
                        let mut pass = batch.begin_compute_pass(&Default::default());
                        pass.set_pipeline(&cache.pipeline);
                        pass.set_bind_group(0, &self.even, &[]);
                        pass.dispatch_workgroups(DELTA_LIGHT_CACHE_GROUPS, 1, 1);
                    }
                    self.wait(self.gpu.queue.submit([batch.finish()]))?;
                }
                self.delta_scout.as_mut().and_then(|p| p.light_cache.as_mut())
                    .expect("delta cache still owned").ready = true;
            }
        }
        Ok(())
    }
    fn bounce_buffers(&self, bounce: u32) -> (&wgpu::BindGroup, &wgpu::Buffer) {
        if bounce % 2 == 0 { (&self.even, &self.q1) } else { (&self.odd, &self.q0) }
    }
    fn pass_inner(&mut self, cancel: Option<&solidcraft_render::job::CancelToken>) -> Result<()> {
        self.gpu.ensure_available()?;
        let block_count = self.pixels.div_ceil(64);
        let dispatch = |encoder: &mut wgpu::CommandEncoder, group: &wgpu::BindGroup, pipeline: &wgpu::ComputePipeline| {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(block_count, 1, 1);
        };
        let gpu = self.gpu.clone();
        let queue = &gpu.queue;
        queue.write_buffer(&self.params, super::tile_capture::SAMPLE_ORDINAL_OFFSET, &self.sample.to_le_bytes());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        if self.adaptive.is_some() && self.sample>=24 {encoder.clear_buffer(&self.q0,0,Some(4));}
        dispatch(&mut encoder, &self.even, &self.primary);
        for b in 0..self.depth {
            let (bind, next) = self.bounce_buffers(b);
            encoder.clear_buffer(next, 0, Some(4));
            dispatch(&mut encoder, bind, &self.intersect);
            if let Some(batches) = self.delta_scout.as_ref().map(|p| p.batches) {
                // Submit and wait between windows; a command buffer with
                // all 16K scouts would undo the watchdog protection.
                self.wait(queue.submit([encoder.finish()]))?;
                for batch_index in 0..batches {
                    if let Some(cancel) = cancel { cancel.check()?; }
                    let mut batch = self.gpu.device.create_command_encoder(&Default::default());
                    let (bind, next) = self.bounce_buffers(b);
                    batch.clear_buffer(next, 0, Some(4));
                    dispatch(&mut batch, bind, &self.delta_scout.as_ref().expect("scout pipeline still owned").scout);
                    if !self.scout_pending(batch, next)? { break; }
                    if batch_index + 1 == batches {
                        return Err("Penumbra delta witness did not finish its bounded scout schedule".into());
                    }
                    self.ensure_delta_light_cache(cancel)?;
                }
                encoder = self.gpu.device.create_command_encoder(&Default::default());
                encoder.clear_buffer(self.bounce_buffers(b).1, 0, Some(4));
            }
            let (bind, _) = self.bounce_buffers(b);
            dispatch(&mut encoder, bind, &self.shade);
            dispatch(&mut encoder, bind, &self.shadow);
        }
        dispatch(&mut encoder, &self.even, &self.sum);
        self.wait(queue.submit([encoder.finish()]))?;
        if let Some(capture) = &self.contact_capture {
            capture.complete(self.sample);
        }
        self.sample += 1;
        Ok(())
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
        let read_bytes = u64::from(self.pixels)*16;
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
            let denom=self.adaptive.as_ref().map_or(self.sample,|a|self.sample.min(u32::from(a[i]))) as f32;
            for (value, bytes) in v.iter_mut().zip(pixel.as_chunks::<4>().0) {
                *value = f32::from_le_bytes(*bytes) / denom;
            }
            if !v.iter().all(|x| x.is_finite() && *x >= 0.0) || v[3] > 1.0 {
                let diagnostic = f32::from_le_bytes(pixel[..4].try_into()?);
                let pixel = region.map_or_else(|| format!("pixel {i}"), |r| tiled_failure_pixel(i, r));
                // Keep round-trip exact; the diagnostic lane stores the flag
                // without the sample normalization used for radiance.
                let error = if diagnostic == -32.0 {
                    format!("Penumbra distinct caustic witness exceeded two contributing facet pairs at {pixel}; no partial film exported")
                } else {
                    format!("wavefront invalid linear film or diagnostics at {pixel} after {} passes: {:?}", self.sample, v.map(|x| x*self.sample as f32))
                };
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
