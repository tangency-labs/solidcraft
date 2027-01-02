use crate::schema::render_jobs::{
    ExportFormat, ImageCopied, ImageExported, Job, JobProgressReply, JobState, PreparationCancelled, QueueReply, RenderCancelled, RenderProgress,
    ResultPinned,
};
use crate::schema::render_start::{Checked, Denoising, GpuChecked, IndirectClamp, RenderChecked, RenderStarted, RuntimeChecked};
use crate::{Result, Session, params::bad, render_jobs::job_error};
use serde::Deserialize;
use serde_json::{Value, json};
use solidcraft_doc::render_resources::{CpuHdrEnvironment, GpuHdrEnvironment};
use solidcraft_doc::render_settings::{RenderJob, RenderSetup};
use solidcraft_render::{
    RenderOperation, RenderRequest,
    job::{ErrorCode, ImageRequest, Integrator, JobError, JobId, Phase, RaytraceOptions},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

const DENOISE_OUTLIER_POLICY: &str = "suppress isolated high radiance on locally matching guides in display output";
const DENOISE_OPTICAL_POLICY: &str =
    "supported sharp reflections and smooth glass use separate reflected and transmitted endpoint geometry and material guides";
const DENOISE_OPAQUE_ONLY_POLICY: &str = "legacy opaque-only filtering; mirror and glass radiance bypass display filtering";

const MAX_BASE_SCENE_CACHE_ENTRIES: usize = 4;
const MAX_PROGRESSIVE_CACHE_ENTRIES: usize = 4;
const MAX_PROGRESSIVE_CACHE_TEXTURE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_HDR_FILE_CACHE_ENTRIES: usize = 4;
const MAX_HDR_FILE_CACHE_BYTES: u64 = 32 * 1024 * 1024;

#[cfg(test)]
#[derive(Default)]
struct CaptureCacheCounters {
    base_hits: std::sync::atomic::AtomicU64,
    base_misses: std::sync::atomic::AtomicU64,
    progressive_hits: std::sync::atomic::AtomicU64,
    progressive_misses: std::sync::atomic::AtomicU64,
    hdr_file_hits: std::sync::atomic::AtomicU64,
    hdr_file_misses: std::sync::atomic::AtomicU64,
}

#[cfg(test)]
fn capture_cache_counters() -> &'static CaptureCacheCounters {
    static COUNTERS: OnceLock<CaptureCacheCounters> = OnceLock::new();
    COUNTERS.get_or_init(CaptureCacheCounters::default)
}

#[derive(Clone, PartialEq)]
struct CanvasRenderKey {
    id: solidcraft_doc::ids::ObjectId,
    name: String,
    data_ptr: usize,
    data_len: usize,
    orientation: u8,
    plane: solidcraft_doc::PlaneRef,
    center: [u64; 2],
    width: u64,
    height: Option<u64>,
    angle: u64,
    opacity: u64,
    flip: bool,
    visible: bool,
    component: u64,
    anchor: Option<solidcraft_doc::canvas::CanvasAnchor>,
}

impl CanvasRenderKey {
    fn of(c: &solidcraft_doc::canvas::Canvas) -> Self {
        Self {
            id: c.id,
            name: c.name.clone(),
            data_ptr: c.bytes().as_ptr() as usize,
            data_len: c.bytes().len(),
            orientation: c.orientation,
            plane: c.plane.clone(),
            center: [c.center.x.to_bits(), c.center.y.to_bits()],
            width: c.width.to_bits(),
            height: c.height.map(f64::to_bits),
            angle: c.angle.to_bits(),
            opacity: c.opacity.to_bits(),
            flip: c.flip,
            visible: c.visible,
            component: c.component,
            anchor: c.anchor.clone(),
        }
    }
}

#[derive(Clone, PartialEq)]
struct SceneSourceKey {
    session_uid: u64,
    revision: u64,
    doc_ptr: usize,
    doc_stamp: [u64; 7],
    marker: Option<usize>,
    next_component_color_index: u64,
    appearances: solidcraft_doc::appearance::Appearances,
    materials: std::collections::BTreeMap<String, String>,
    user_materials: Vec<solidcraft_doc::UserMaterial>,
    canvases: Vec<CanvasRenderKey>,
    plugin_screens: std::collections::BTreeMap<String, solidcraft_doc::config::ConfigFaceTarget>,
    body_components: std::collections::BTreeMap<String, u64>,
    body_offsets: std::collections::BTreeMap<String, solidcraft_doc::Mat>,
    model_ptr: usize,
    model_bodies: usize,
    world_ptr: usize,
    world_bodies: usize,
    pending_moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    pending_poses: Option<Vec<solidcraft_doc::joints::PlacedPose>>,
    drag_moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    active_component: u64,
    active_occurrence_path: Option<Vec<u64>>,
    active_sketch: Option<u64>,
    hidden_bodies: Vec<String>,
    hidden_occurrences: Vec<Vec<u64>>,
    hidden_folders: Vec<String>,
    browser_groups: Option<Vec<solidcraft_doc::BrowserGroup>>,
    beads: crate::product_scene::ShownBeads,
}

impl SceneSourceKey {
    fn capture(s: &Session) -> Result<Self> {
        if s.model.is_stale() {
            return Err(crate::EngineError::Other("render scene is stale; finish the modelling gesture before previewing".into()));
        }
        let model_state = s.model.state();
        let world = s.world_state()?;
        Ok(Self {
            session_uid: s.uid,
            revision: s.revision,
            doc_ptr: Arc::as_ptr(&s.doc) as usize,
            doc_stamp: s.doc.browser_stamp(),
            marker: s.doc.marker,
            next_component_color_index: s.doc.next_component_color_index,
            appearances: s.doc.appearances.clone(),
            materials: s.doc.materials.clone(),
            user_materials: s.doc.user_materials.clone(),
            canvases: s.doc.canvases.iter().map(CanvasRenderKey::of).collect(),
            plugin_screens: s.doc.plugin_screens.clone(),
            body_components: s.doc.body_components.clone(),
            body_offsets: s.doc.body_offsets.clone(),
            model_ptr: Arc::as_ptr(&model_state) as usize,
            model_bodies: model_state.bodies.len(),
            world_ptr: Arc::as_ptr(&world) as usize,
            world_bodies: world.bodies.len(),
            pending_moves: s.pending_moves.clone(),
            pending_poses: s.pending_poses.clone(),
            drag_moves: s.drag_moves().clone(),
            active_component: s.active_component,
            active_occurrence_path: s.active_occurrence_path.clone(),
            active_sketch: s.active_sketch,
            hidden_bodies: s.visibility.hidden_bodies.clone(),
            hidden_occurrences: s.visibility.hidden_occurrences.clone(),
            hidden_folders: s.visibility.hidden_folders.clone(),
            browser_groups: (!s.visibility.hidden_folders.is_empty()).then(|| s.doc.browser_groups.clone()),
            beads: crate::product_scene::ShownBeads::of(s, world),
        })
    }
}

struct BaseSceneEntry {
    key: SceneSourceKey,
    scene: solidcraft_render::ProductScene,
}

fn base_scene_cache() -> &'static Mutex<VecDeque<BaseSceneEntry>> {
    static CACHE: OnceLock<Mutex<VecDeque<BaseSceneEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn cached_base_scene(s: &Session) -> Result<solidcraft_render::ProductScene> {
    let key = SceneSourceKey::capture(s)?;
    if let Ok(mut cache) = base_scene_cache().lock()
        && let Some(pos) = cache.iter().position(|entry| entry.key == key)
        && let Some(entry) = cache.remove(pos)
    {
        let scene = entry.scene.clone();
        cache.push_back(entry);
        #[cfg(test)]
        capture_cache_counters().base_hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return Ok(scene);
    }
    #[cfg(test)]
    capture_cache_counters().base_misses.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // Normalize owned Vec/String capacities via Clone so a cold miss matches cached hits in admission byte accounting.
    let scene = crate::product_scene::extract_with(s, &key.beads)?.clone();
    if let Ok(mut cache) = base_scene_cache().lock() {
        if let Some(pos) = cache.iter().position(|entry| entry.key == key) {
            cache.remove(pos);
        }
        while cache.len() >= MAX_BASE_SCENE_CACHE_ENTRIES {
            cache.pop_front();
        }
        cache.push_back(BaseSceneEntry { key, scene: scene.clone() });
    }
    Ok(scene)
}

#[derive(Clone, PartialEq)]
struct ProgressiveSceneKey {
    base: SceneSourceKey,
    progressive: bool,
    texture_filtering: bool,
    saved_surfaces: Option<solidcraft_doc::render_surface::SurfaceBindings>,
    saved_optics: Option<solidcraft_doc::render_optics::OpticalBindings>,
    coats: solidcraft_doc::render_coat::CoatBindings,
    saved_aging: solidcraft_doc::render_aging::SavedAgingStack,
    stage: solidcraft_render::stage::Stage,
    raytrace_json: Option<Value>,
    render_ptr: usize,
    texture_resources: solidcraft_doc::render_texture_resources::TextureResources,
    screen_pictures: Vec<crate::render_screens::ScreenPicture>,
}

impl ProgressiveSceneKey {
    fn matches_excluding_render(&self, other: &Self) -> bool {
        self.base == other.base
            && self.progressive == other.progressive
            && self.texture_filtering == other.texture_filtering
            && self.saved_surfaces == other.saved_surfaces
            && self.saved_optics == other.saved_optics
            && self.coats == other.coats
            && self.saved_aging == other.saved_aging
            && self.stage == other.stage
            && self.raytrace_json == other.raytrace_json
            && self.screen_pictures == other.screen_pictures
            && (self.render_ptr == other.render_ptr || self.texture_resources == other.texture_resources)
    }
}

struct ProgressiveCaptureEntry {
    key: ProgressiveSceneKey,
    pre_stage_bounds: solidcraft_geom::Aabb3,
    scene: solidcraft_render::ProductScene,
    aging: solidcraft_render::job::aging::AgingStack,
    textures: Option<Arc<solidcraft_render::job::textures::RuntimeTextures>>,
    texture_bytes: u64,
    external_texture_stamps: Vec<(String, SystemTime, u64)>,
}

#[derive(Default)]
struct ProgressiveCaptureCache {
    entries: VecDeque<ProgressiveCaptureEntry>,
    total_texture_bytes: u64,
}

impl ProgressiveCaptureCache {
    fn get(&mut self, key: &ProgressiveSceneKey, external_stamps: &[(String, SystemTime, u64)]) -> Option<ProgressiveHit> {
        let pos = self
            .entries
            .iter()
            .position(|entry| entry.key.matches_excluding_render(key) && entry.external_texture_stamps.as_slice() == external_stamps)?;
        let entry = self.entries.remove(pos)?;
        let hit = ProgressiveHit {
            pre_stage_bounds: entry.pre_stage_bounds,
            scene: entry.scene.clone(),
            aging: entry.aging,
            textures: entry.textures.clone(),
        };
        self.entries.push_back(entry);
        Some(hit)
    }

    fn insert(&mut self, entry: ProgressiveCaptureEntry) {
        if entry.texture_bytes > MAX_PROGRESSIVE_CACHE_TEXTURE_BYTES {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|existing| existing.key.matches_excluding_render(&entry.key))
            && let Some(removed) = self.entries.remove(pos)
        {
            self.total_texture_bytes = self.total_texture_bytes.saturating_sub(removed.texture_bytes);
        }
        while self.entries.len() >= MAX_PROGRESSIVE_CACHE_ENTRIES
            || self.total_texture_bytes.saturating_add(entry.texture_bytes) > MAX_PROGRESSIVE_CACHE_TEXTURE_BYTES
        {
            let Some(evicted) = self.entries.pop_front() else {
                break;
            };
            self.total_texture_bytes = self.total_texture_bytes.saturating_sub(evicted.texture_bytes);
        }
        self.total_texture_bytes = self.total_texture_bytes.saturating_add(entry.texture_bytes);
        self.entries.push_back(entry);
    }
}

struct ProgressiveHit {
    pre_stage_bounds: solidcraft_geom::Aabb3,
    scene: solidcraft_render::ProductScene,
    aging: solidcraft_render::job::aging::AgingStack,
    textures: Option<Arc<solidcraft_render::job::textures::RuntimeTextures>>,
}

fn progressive_capture_cache() -> &'static Mutex<ProgressiveCaptureCache> {
    static CACHE: OnceLock<Mutex<ProgressiveCaptureCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ProgressiveCaptureCache::default()))
}

fn external_texture_paths(raytrace: Option<&Value>) -> Vec<String> {
    let mut paths = Vec::new();
    let Some(textures) = raytrace.and_then(|value| value.get("textures")).and_then(Value::as_array) else {
        return paths;
    };
    for entry in textures {
        for key in ["base_color_srgb", "normal_opengl", "roughness_linear", "metallic_linear"] {
            if let Some(path) = entry.get(key).and_then(Value::as_str)
                && !path.starts_with("embedded://")
                && !path.starts_with("builtin://")
            {
                paths.push(path.to_string());
            }
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

fn stamp_external_paths(paths: &[String]) -> Option<Vec<(String, SystemTime, u64)>> {
    let mut stamps = Vec::with_capacity(paths.len());
    for path in paths {
        let (mtime, len) = solidcraft_io::vfs::stamp(path)?;
        stamps.push((path.clone(), mtime, len));
    }
    Some(stamps)
}

struct HdrFileEntry {
    path: String,
    mtime: SystemTime,
    len: u64,
    bytes: u64,
    source: solidcraft_render::lighting::HdrSource,
}

#[derive(Default)]
struct HdrFileCache {
    entries: VecDeque<HdrFileEntry>,
    total_bytes: u64,
}

impl HdrFileCache {
    fn get(&mut self, path: &str, mtime: SystemTime, len: u64) -> Option<solidcraft_render::lighting::HdrSource> {
        let pos = self.entries.iter().position(|entry| entry.path == path && entry.mtime == mtime && entry.len == len)?;
        let entry = self.entries.remove(pos)?;
        let source = entry.source.clone();
        self.entries.push_back(entry);
        Some(source)
    }

    fn insert(&mut self, path: String, mtime: SystemTime, len: u64, source: solidcraft_render::lighting::HdrSource) {
        let bytes = source.retained_encoded_bytes();
        if bytes > MAX_HDR_FILE_CACHE_BYTES {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|entry| entry.path == path)
            && let Some(removed) = self.entries.remove(pos)
        {
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
        }
        while self.entries.len() >= MAX_HDR_FILE_CACHE_ENTRIES || self.total_bytes.saturating_add(bytes) > MAX_HDR_FILE_CACHE_BYTES {
            let Some(evicted) = self.entries.pop_front() else {
                break;
            };
            self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.push_back(HdrFileEntry { path, mtime, len, bytes, source });
    }
}

fn hdr_file_cache() -> &'static Mutex<HdrFileCache> {
    static CACHE: OnceLock<Mutex<HdrFileCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HdrFileCache::default()))
}

fn hdr_file_cache_get(path: &str, mtime: SystemTime, len: u64) -> Option<solidcraft_render::lighting::HdrSource> {
    let Ok(mut cache) = hdr_file_cache().lock() else {
        return None;
    };
    cache.get(path, mtime, len)
}

fn hdr_file_cache_insert(path: String, mtime: SystemTime, len: u64, source: solidcraft_render::lighting::HdrSource) {
    if let Ok(mut cache) = hdr_file_cache().lock() {
        cache.insert(path, mtime, len, source);
    }
}

fn capture_environment_cached(
    source: &super::environment::Input,
    resources: &solidcraft_doc::render_resources::HdrResources,
    command: &str,
) -> Result<solidcraft_render::lighting::environment::EnvironmentResource> {
    if let super::environment::Input::Hdr { path, expected_sha256: None, rotation_rad, intensity, assume_linear_srgb } = source
        && !path.is_empty()
        && path.len() <= 4096
        && !path.chars().any(char::is_control)
        && let Some((mtime, len)) = solidcraft_io::vfs::stamp(path)
    {
        if let Some(cached) = hdr_file_cache_get(path, mtime, len) {
            #[cfg(test)]
            capture_cache_counters().hdr_file_hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let env = solidcraft_render::lighting::environment::EnvironmentSource::from_hdr(cached, *rotation_rad, *intensity, *assume_linear_srgb)
                .map_err(|e| bad(command, e.to_string()))?;
            return Ok(Arc::new(env));
        }
        #[cfg(test)]
        capture_cache_counters().hdr_file_misses.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let captured = source.capture(resources, command)?;
        if let Some(hdr) = captured.hdr_source() {
            hdr_file_cache_insert(path.clone(), mtime, len, hdr.clone());
        }
        return Ok(captured);
    }
    source.capture(resources, command)
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Start {
    aging: solidcraft_doc::render_aging::SavedAgingStack,
    studio_weights: Option<[f64; 3]>,
    progressive: bool,
    denoise: bool,
    clamp_indirect: Option<f64>,
    samples: Option<u32>,
    max_depth: Option<u32>,
    seed: Option<u32>,
    integrator: Integrator,
    environment: Option<EnvironmentRequest>,
    raytrace: Option<RaytraceOptions>,
    led_strip: Option<solidcraft_render::job::led_strip::LedStripOptions>,
    led_samples: Option<u32>,
    setup: Option<String>,
    settings: Option<RenderSetup>,
    transparent_background: bool,
    replace: bool,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct EnvironmentRequest {
    path: String,
    resource: Option<solidcraft_doc::render_resources::HdrId>,
    expected_sha256: Option<solidcraft_doc::render_resources::HdrId>,
    rotation_radians: f64,
    intensity: f64,
    samples: u32,
}
impl Default for EnvironmentRequest {
    fn default() -> Self {
        Self { path: String::new(), resource: None, expected_sha256: None, rotation_radians: 0.0, intensity: 1.0, samples: 16 }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ExperimentalExecutor {
    WavefrontV2,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ProgressiveStart {
    experimental_executor: Option<ExperimentalExecutor>,
    supersampling: Option<u32>,
    denoise_settings: solidcraft_render::job::DenoiseSettings,
    denoise_diagnostics: bool,
    caustics: Option<solidcraft_render::job::CausticOptions>,
    studio_weights: Option<[f64; 3]>,
    aging: solidcraft_doc::render_aging::SavedAgingStack,
    #[serde(default)]
    nested_media: bool,
    texture_filtering: bool,
    metal_energy_compensation: bool,
    volume: Option<solidcraft_render::job::volume::HomogeneousVolume>,
    adaptive: Option<solidcraft_render::job::adaptive::AdaptiveSampling>,
    transmission_samples: Option<u32>,
    finishing: solidcraft_render::job::finishing::Finishing,
    backdrop: Option<solidcraft_render::job::finishing::Backdrop>,
    linear_exr: bool,
    integrator: Integrator,
    setup: Option<String>,
    settings: Option<RenderSetup>,
    transparent_background: bool,
    replace: bool,
    progressive: bool,
    samples: Option<u32>,
    max_depth: Option<u32>,
    seed: Option<u32>,
    raytrace: super::transmission::Raytrace,
    lens: Option<solidcraft_render::job::ThinLens>,
    lighting: Option<solidcraft_render::job::StudioLighting>,
    tone_map: Option<solidcraft_render::job::ToneMap>,
    environment: Option<super::environment::Input>,
    denoise: bool,
    clamp_indirect: Option<f64>,
}

pub(crate) struct Prepared {
    pub(crate) replace: bool,
    pub(crate) submission: Option<solidcraft_render::job::PreparedSubmission>,
    pub(crate) reply: RenderChecked,
}

fn lower_led(input: &mut Start, command: &str) -> Result<()> {
    if input.led_strip.is_none() && input.led_samples.is_some() {
        return Err(bad(command, "led_samples requires led_strip"));
    }
    if let Some(strip) = input.led_strip {
        if input.integrator != Integrator::Raytrace {
            return Err(bad(command, "led_strip requires integrator: raytrace"));
        }
        strip.append_to(input.raytrace.get_or_insert_default(), input.led_samples.unwrap_or(16)).map_err(job_error)?;
        input.led_strip = None;
        input.led_samples = None;
    }
    Ok(())
}

#[cfg(test)]
mod union_lowering_tests {
    use super::*;
    #[test]
    fn led_lowering_keeps_hdr_reflection_aa_and_anisotropy_inputs_without_reading_hdr() {
        let wire = json!({"integrator":"raytrace","environment":{"path":"unopened.hdr","rotation_radians":0.75,"intensity":2,"samples":64},"raytrace":{"primary_samples":4,"reflections":{"bodies":[{"body":"receiver","mode":"rough_specular"}],"samples":16,"max_bounces":3},"anisotropic_faces":[{"body_index":0,"body_name":"receiver","face":0,"tangent":[1,0,0],"orientation":"quarter_turn","roughness_x":0.2,"roughness_y":0.5},null],"punctual_lights":[{"position_mm":[0,0,20],"color":[1,1,1],"intensity":1,"reference_distance_mm":20,"minimum_distance_mm":0.001}]},"led_strip":{"center_mm":[0,0,10],"length_mm":8,"width_mm":0.5,"length_axis":[1,0,0],"width_axis":[0,-1,0],"color":[1,0.5,0.25],"intensity":2},"led_samples":64});
        let mut input: Start = serde_json::from_value(wire.clone()).unwrap();
        let before = input.raytrace.clone().unwrap();
        lower_led(&mut input, "render.preflight").unwrap();
        let after = input.raytrace.unwrap();
        assert_eq!(before.primary_samples, after.primary_samples);
        assert_eq!(before.reflections, after.reflections);
        assert_eq!(before.anisotropic_faces, after.anisotropic_faces);
        assert_eq!(before.punctual_lights, after.punctual_lights);
        assert_eq!(after.area_lights.as_ref().unwrap().len(), 1);
        assert_eq!(after.area_samples, Some(64));
        let environment = input.environment.unwrap();
        assert_eq!(environment.path, "unopened.hdr");
        assert_eq!(environment.rotation_radians, 0.75);
        assert_eq!(environment.intensity, 2.0);
        assert_eq!(environment.samples, 64);
        assert!(input.led_strip.is_none() && input.led_samples.is_none());
        assert_eq!(wire["environment"]["path"], json!("unopened.hdr"));
    }
}

/// Resolve portable intent before choosing an executor. Legacy requests are left intact;
/// complete saved jobs cannot be silently overridden by a second set of runtime controls.
enum SavedHdr {
    Cpu(CpuHdrEnvironment),
    Gpu(GpuHdrEnvironment),
}

struct Normalized {
    params: Value,
    hdr: Option<SavedHdr>,
    surfaces: solidcraft_doc::render_surface::SurfaceBindings,
    optics: solidcraft_doc::render_optics::OpticalBindings,
}

/// The saved job owns all of its options. The only optional engine selector
/// is explicit Penumbra for a saved GPU path job, never raster or CPU jobs.
fn job_companion_refusal(object: &serde_json::Map<String, Value>, gpu_path: bool) -> Option<String> {
    let penumbra = gpu_path && object.get("experimental_executor").and_then(Value::as_str) == Some("wavefront_v2");
    let key = object.keys().find(|key| {
        !matches!(key.as_str(), "setup" | "settings" | "replace" | "studio_weights") && !(penumbra && key.as_str() == "experimental_executor")
    })?;
    Some(format!(
        "saved job already defines the active method and its options; runtime `{key}` cannot override it (use job: null for a runtime request)"
    ))
}

/// What `normalize_saved_job` refuses from the JSON alone, in its order: both `setup` and
/// `settings`, then inline `settings` with a `job` that doesn't parse or has a runtime key beside
/// it. A named setup's job is in the design, so its companions are checked there. The contract of
/// `render.start` and `render.preflight` (`schema::render_start`) calls it too.
pub(crate) fn saved_job_refusal(params: &Value) -> Option<String> {
    let object = params.as_object()?;
    let inline = object.get("settings").filter(|value| !value.is_null());
    if object.get("setup").is_some_and(|value| !value.is_null()) && inline.is_some() {
        return Some("choose either setup or settings".into());
    }
    let inline = inline.filter(|value| value.get("job").is_some_and(|job| !job.is_null()))?;
    let setup = match serde_json::from_value::<RenderSetup>(inline.clone()) {
        Ok(setup) => setup,
        Err(e) => return Some(e.to_string()),
    };
    job_companion_refusal(object, matches!(setup.job, Some(RenderJob::GpuPath { .. })))
}

/// What `prepare` and `prepare_progressive` refuse from the JSON alone before parsing: the runtime
/// form (`progressive` not true) refuses the GPU controls, the GPU form the CPU and LED options.
/// The contract of `render.start` and `render.preflight` (`schema::render_start`) calls it too.
pub(crate) fn form_refusal(params: &Value, progressive: bool) -> Option<&'static str> {
    let raytrace = params.get("raytrace").and_then(Value::as_object);
    let environment = params.get("environment");
    if progressive {
        let cpu_raytrace = raytrace.is_some_and(|o| o.keys().any(|key| !matches!(key.as_str(), "dielectrics" | "clear_coats" | "textures")));
        let refused = params.get("integrator").is_some_and(|v| v.as_str() != Some("raster"))
            || cpu_raytrace
            || params.get("led_strip").is_some()
            || params.get("led_samples").is_some()
            || environment.is_some_and(|e| e.is_object() && e.get("kind").is_none());
        return refused.then_some("progressive rendering does not accept CPU raytrace, environment or LED options");
    }
    if params.get("experimental_executor").is_some() {
        return Some("experimental_executor requires progressive rendering");
    }
    let refused = raytrace.is_some_and(|o| ["clear_coats", "textures"].iter().any(|key| o.contains_key(*key)))
        || environment.is_some_and(|e| e.get("kind").is_some())
        || ["lens", "lighting", "tone_map", "supersampling", "denoise_settings", "denoise_diagnostics"].iter().any(|key| params.get(*key).is_some())
        || params.get("denoise").is_some_and(|value| value != &json!(false))
        || params.get("clamp_indirect").is_some_and(|value| !value.is_null());
    refused.then_some(
        "runtime GPU transmission, texture, lens, environment, lighting, tone-map, denoise and clamp_indirect controls require progressive rendering",
    )
}

fn has_explicit_settings_camera(params: &Value) -> bool {
    params.get("settings").and_then(Value::as_object).is_some_and(|o| o.contains_key("camera"))
}

fn normalize_saved_job(s: &Session, params: &Value, command: &str) -> Result<Option<Normalized>> {
    let Some(object) = params.as_object() else {
        return Ok(None);
    };
    if let Some(message) = saved_job_refusal(params) {
        return Err(bad(command, message));
    }
    let named = object.get("setup").filter(|value| !value.is_null());
    let inline = object.get("settings").filter(|value| !value.is_null());
    let mut settings = if let Some(value) = inline {
        if value.get("job").is_none_or(Value::is_null) {
            return Ok(None);
        }
        let mut parsed = serde_json::from_value::<RenderSetup>(value.clone()).map_err(|e| bad(command, e.to_string()))?;
        if value.as_object().is_some_and(|o| !o.contains_key("camera"))
            && let Some(camera) = s.effective_render_camera()
        {
            parsed.camera = camera;
        }
        parsed
    } else if let Some(settings) = named.and_then(Value::as_str).and_then(|name| s.doc.render.setups.get(name)) {
        if settings.job.is_none() {
            return Ok(None);
        }
        settings.clone()
    } else {
        return Ok(None);
    };
    let gpu_path = matches!(settings.job, Some(RenderJob::GpuPath { .. }));
    if let Some(message) = job_companion_refusal(object, gpu_path) {
        return Err(bad(command, message));
    }
    settings.validate().map_err(|e| bad(command, e.to_string()))?;
    s.doc.render.validate_resources(&settings).map_err(|e| bad(command, e.to_string()))?;
    let Some(job) = settings.job.take() else {
        return Ok(None);
    };
    let optics = std::mem::take(&mut settings.optics);
    let surfaces = std::mem::take(&mut settings.surfaces);
    let mut hdr = None;
    let mut lowered = match job {
        RenderJob::Raster { transparent_background } => json!({"transparent_background":transparent_background}),
        RenderJob::CpuRaytrace { mut options, transparent_background } => {
            hdr = options.hdr.map(SavedHdr::Cpu);
            let aging = std::mem::take(&mut options.aging);
            let raytrace = options.to_runtime(settings.exposure_ev).map_err(|e| bad(command, e.to_string()))?;
            // The legacy CPU path reads EV from RaytraceOptions. There is one saved authority.
            settings.exposure_ev = 0.0;
            json!({"integrator":"raytrace","raytrace":raytrace,"aging":aging,"transparent_background":transparent_background})
        }
        RenderJob::GpuPath { transparent_background, options } => {
            hdr = options.hdr.map(SavedHdr::Gpu);
            json!({
            "progressive":true,
            "transparent_background":transparent_background,
            "samples":options.samples,"max_depth":options.max_depth,"seed":options.seed,
            "lens":options.lens,"lighting":options.lighting,"tone_map":options.tone_map,
            "denoise":options.denoise,"clamp_indirect":options.clamp_indirect,"environment":options.environment,
            "supersampling":options.supersampling,"denoise_settings":options.denoise_settings,"denoise_diagnostics":options.denoise_diagnostics,
            "finishing":options.finishing,"backdrop":options.backdrop,"linear_exr":options.linear_exr,
            "texture_filtering":options.texture_filtering,"metal_energy_compensation":options.metal_energy_compensation,"caustics":options.caustics,"adaptive":options.adaptive,"transmission_samples":options.transmission_samples,"volume":options.volume,"nested_media":options.nested_media,"aging":options.aging
            })
        }
    };
    lowered["settings"] = serde_json::to_value(settings).map_err(|e| bad(command, e.to_string()))?;
    if let Some(executor) = object.get("experimental_executor") {
        lowered["experimental_executor"] = executor.clone();
    }
    if let Some(weights) = object.get("studio_weights") {
        lowered["studio_weights"] = weights.clone();
    }
    if let Some(replace) = object.get("replace") {
        lowered["replace"] = replace.clone();
    }
    Ok(Some(Normalized { params: lowered, hdr, surfaces, optics }))
}

pub(crate) fn prepare(s: &Session, params: &Value, command: &str, cancel: &solidcraft_render::job::CancelToken) -> Result<Prepared> {
    prepare_with_metadata(s, params, command, cancel, None)
}
pub(crate) fn prepare_with_metadata(
    s: &Session,
    params: &Value,
    command: &str,
    cancel: &solidcraft_render::job::CancelToken,
    retained: Option<&solidcraft_render::job::RetainedMetadata>,
) -> Result<Prepared> {
    // A stale saved binding is refused with the body's name; this adds the setup it is saved in.
    prepare_setup(s, params, command, cancel, retained).map_err(|e| super::with_setup_name(e, params.get("setup").and_then(Value::as_str)))
}
fn prepare_setup(
    s: &Session,
    params: &Value,
    command: &str,
    cancel: &solidcraft_render::job::CancelToken,
    retained: Option<&solidcraft_render::job::RetainedMetadata>,
) -> Result<Prepared> {
    cancel.check().map_err(job_error)?;
    let normalized = normalize_saved_job(s, params, command)?;
    let saved_hdr = normalized.as_ref().and_then(|normalized| normalized.hdr.as_ref());
    let params = normalized.as_ref().map_or(params, |normalized| &normalized.params);
    if params.get("progressive").and_then(Value::as_bool) == Some(true) {
        let hdr = match saved_hdr {
            Some(SavedHdr::Gpu(hdr)) => Some(*hdr),
            Some(SavedHdr::Cpu(_)) => {
                return Err(bad(command, "saved CPU HDR cannot enter a GPU request"));
            }
            None => None,
        };
        return prepare_progressive(
            s,
            params,
            command,
            normalized.is_some(),
            hdr,
            normalized.as_ref().map(|n| &n.surfaces),
            normalized.as_ref().map(|n| &n.optics),
            cancel,
            retained,
        );
    }
    if let Some(message) = form_refusal(params, false) {
        return Err(bad(command, message));
    }
    let mut input: Start = serde_json::from_value(params.clone()).map_err(|e| bad(command, e.to_string()))?;
    let explicit_settings_camera = has_explicit_settings_camera(params);
    let coats = input.settings.as_mut().map_or_else(Default::default, |settings| std::mem::take(&mut settings.coats));
    // A checked file HDR uses the runtime request lane, but its optical targets
    // remain stable authored identities. Extract them before validating job:null
    // settings, just as for stable coats; never discard or turn them into ordinals
    // in the UI. Exact visible identities are resolved from the captured scene.
    let inline_optics = input.settings.as_mut().map_or_else(Default::default, |settings| std::mem::take(&mut settings.optics));
    let normalized_optics = normalized.as_ref().map(|n| &n.optics).filter(|bindings| !bindings.is_empty());
    if normalized_optics.is_some() && !inline_optics.is_empty() {
        return Err(bad(command, "choose normalized or inline stable optics, not both"));
    }
    let saved_optics = normalized_optics.or((!inline_optics.is_empty()).then_some(&inline_optics));
    if let Some(bindings) = saved_optics {
        if input.integrator != Integrator::Raytrace {
            return Err(bad(command, "stable optics require CPU or GPU ray tracing"));
        }
        let options = input.raytrace.get_or_insert_default();
        bindings.validate_for_cpu_path(options.path.is_some()).map_err(|e| bad(command, e.to_string()))?;
        if options.volume.is_some_and(|volume| volume.active()) {
            return Err(bad(command, "CPU Atmosphere cannot combine with saved Glass or subsurface scattering; settings are kept"));
        }
        if options.denoise && bindings.iter().any(|binding| binding.optics.subsurface.is_some_and(|scatter| scatter.active())) {
            return Err(bad(command, "CPU subsurface random walks have no surface-denoiser guides; disable denoising explicitly"));
        }
        if !options.dielectrics.is_empty() {
            return Err(bad(command, "saved optics cannot combine with runtime dielectric overrides"));
        }
    }
    if !coats.is_empty() && input.integrator != Integrator::Raytrace {
        return Err(bad(command, "stable clear coats require CPU or GPU ray tracing"));
    }
    validate_studio_weights(input.studio_weights, command)?;
    if input.integrator == Integrator::Raytrace && input.studio_weights.is_some() {
        return Err(bad(command, "studio_weights apply to raster or the implicit GPU studio; use explicit CPU light intensities"));
    }
    if input.progressive {
        return prepare_progressive(s, params, command, false, None, None, None, cancel, retained);
    }
    if input.denoise {
        return Err(bad(command, "denoise requires GPU progressive rendering"));
    }
    if input.clamp_indirect.is_some() {
        return Err(bad(command, "clamp_indirect requires GPU progressive rendering"));
    }
    if input.samples.is_some() || input.max_depth.is_some() || input.seed.is_some() {
        return Err(bad(command, "sampling controls require progressive rendering"));
    }
    if input.setup.is_some() && input.settings.is_some() {
        return Err(bad(command, "choose either setup or settings"));
    }
    // Reject unavailable execution before capturing authoritative product meshes.
    // Runtime services are independent of the document and can be checked cold.
    let host = s.render_job_host().ok_or_else(|| {
        crate::EngineError::Disabled(
            command.into(),
            "no image host is installed; this command requires an image host, which solidcraft-cli run and exec do not install; use a headless MCP session or solidcraft-cli render"
                .into(),
        )
    })?;
    if !host.is_available() {
        return Err(bad(command, "image host is unavailable"));
    }
    host.validate_integrator(input.integrator).map_err(job_error)?;
    lower_led(&mut input, command)?;
    if !input.aging.is_empty() {
        if input.integrator != Integrator::Raytrace {
            return Err(bad(command, "stable CPU aging requires the CPU raytrace integrator"));
        }
        input.aging.validate().map_err(|e| bad(command, e.to_string()))?;
        input.raytrace.get_or_insert_with(RaytraceOptions::default);
    }
    let saved_surfaces = normalized.as_ref().map(|n| &n.surfaces).filter(|bindings| !bindings.is_empty());
    if saved_surfaces.is_some() {
        if input.integrator != Integrator::Raytrace {
            return Err(bad(command, "saved opaque surfaces require CPU or GPU ray tracing"));
        }
        solidcraft_render::job::textures::validate_cpu_options(input.raytrace.as_ref().unwrap_or(&RaytraceOptions::default())).map_err(job_error)?;
        if normalized.as_ref().is_some_and(|n| !n.optics.is_empty()) && input.raytrace.as_ref().is_none_or(|options| options.path.is_none()) {
            return Err(bad(command, "CPU maps with Glass require Indirect lighting and separate targets"));
        }
    }
    if input.integrator == Integrator::Raster && input.raytrace.is_some() {
        return Err(bad(command, "raytrace options require integrator: raytrace"));
    }
    if let Some(options) = &input.raytrace {
        options.retained_bytes().map_err(job_error)?;
        if !input.aging.is_empty() {
            if options.aging.as_ref().is_some_and(|stack| !stack.is_empty()) {
                return Err(bad(command, "choose stable authored aging or captured runtime aging, not both"));
            }
            if input.aging.iter().any(|layer| layer.active()) && options.anisotropic_faces.iter().any(Option::is_some) {
                return Err(bad(command, "CPU aging cannot replace independently authored anisotropic roughness axes"));
            }
        }
        options.budget.validate_execution().map_err(job_error)?;
        // Check the complete image envelope before any source file is read.
        let dimensions = if let Some(name) = &input.setup {
            let settings = s.doc.render.setups.get(name).ok_or_else(|| bad(command, "no saved render setup with that name"))?;
            (settings.width, settings.height)
        } else if let Some(settings) = &input.settings {
            (settings.width, settings.height)
        } else {
            let defaults = RenderSetup::default();
            (defaults.width, defaults.height)
        };
        let trace_dimensions = if options.supersampling == 1 && !options.denoise && !options.denoise_diagnostics {
            dimensions
        } else {
            solidcraft_render::job::supersampled_dimensions(dimensions.0, dimensions.1, options.supersampling).map_err(job_error)?
        };
        options.budget.validate_image(trace_dimensions.0, trace_dimensions.1, options.camera_sampling().map_err(job_error)?).map_err(job_error)?;
        if options.denoise || options.denoise_diagnostics {
            solidcraft_render::job::validate_cpu_denoise_image(trace_dimensions.0, trace_dimensions.1).map_err(job_error)?;
        }
        if let Some(lens) = options.lens {
            let camera = input
                .setup
                .as_ref()
                .and_then(|name| s.doc.render.setups.get(name))
                .map(|setup| setup.camera)
                .or_else(|| input.settings.as_ref().filter(|_| explicit_settings_camera).map(|setup| setup.camera))
                .or_else(|| s.effective_render_camera())
                .or_else(|| input.settings.as_ref().map(|setup| setup.camera))
                .unwrap_or_default();
            lens.validate_camera(&camera).map_err(job_error)?;
        }
        if let Some(output) = &options.output {
            output.validate_image(dimensions.0, dimensions.1).map_err(job_error)?;
            output.presentation(options.exposure_ev, [0; 3], input.transparent_background).validate().map_err(job_error)?;
        }
    }
    // Refuse conflicting sources before VFS/resource access. Sky is a direct
    // radiance consumer and never a substitute for unread HDR bytes.
    if (saved_hdr.is_some() || input.environment.is_some())
        && input.raytrace.as_ref().is_some_and(|options| options.sky.is_some() || options.environment.is_some())
    {
        return Err(bad(command, "choose either CPU HDR input, gradient Sky or constant environment"));
    }
    let environment = if let Some(saved_hdr) = saved_hdr {
        let SavedHdr::Cpu(hdr) = saved_hdr else {
            return Err(bad(command, "saved GPU HDR cannot enter a CPU request"));
        };
        if input.integrator != Integrator::Raytrace || input.environment.is_some() {
            return Err(bad(command, "saved CPU HDR requires raytrace without a runtime environment override"));
        }
        let resource = s.doc.render.resources.required(&hdr.resource).map_err(|e| bad(command, e.to_string()))?;
        Some(
            solidcraft_render::lighting::environment_input::EnvironmentInput::new(resource.source(), hdr.rotation_rad, hdr.intensity, hdr.samples)
                .map_err(|e| bad(command, e.to_string()))?,
        )
    } else if let Some(environment) = &input.environment {
        if input.integrator != Integrator::Raytrace {
            return Err(bad(command, "environment requires raytrace"));
        }
        let source = if let Some(id) = environment.resource {
            if !environment.path.is_empty() || environment.expected_sha256.is_some() {
                return Err(bad(command, "choose an embedded HDR resource or a file path with optional expected_sha256"));
            }
            s.doc.render.resources.required(&id).map_err(|e| bad(command, e.to_string()))?.source()
        } else {
            if environment.path.is_empty()
                || environment.path.len() > 4096
                || environment.path.capacity() > 4096
                || environment.path.chars().any(char::is_control)
            {
                return Err(bad(command, "environment requires a bounded HDR input path"));
            }
            if environment.expected_sha256.is_none()
                && let Some((mtime, len)) = solidcraft_io::vfs::stamp(&environment.path)
                && let Some(cached) = hdr_file_cache_get(&environment.path, mtime, len)
            {
                #[cfg(test)]
                capture_cache_counters().hdr_file_hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                cached
            } else {
                #[cfg(test)]
                if environment.expected_sha256.is_none() {
                    capture_cache_counters().hdr_file_misses.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                let bytes = solidcraft_io::vfs::read(&environment.path, solidcraft_render::lighting::MAX_HDR_BYTES)
                    .map_err(|e| bad(command, e.to_string()))?;
                if environment.expected_sha256.is_some_and(|id| id != solidcraft_doc::render_resources::HdrId::of(&bytes)) {
                    return Err(bad(command, "HDR file changed since selection; inspect and select it again"));
                }
                let hdr = solidcraft_render::lighting::HdrSource::new(bytes).map_err(|e| bad(command, e.to_string()))?;
                if environment.expected_sha256.is_none()
                    && let Some((mtime, len)) = solidcraft_io::vfs::stamp(&environment.path)
                {
                    hdr_file_cache_insert(environment.path.clone(), mtime, len, hdr.clone());
                }
                hdr
            }
        };
        Some(
            solidcraft_render::lighting::environment_input::EnvironmentInput::new(
                source,
                environment.rotation_radians,
                environment.intensity,
                environment.samples,
            )
            .map_err(|e| bad(command, e.to_string()))?,
        )
    } else {
        None
    };
    let mut scene = cached_base_scene(s)?;
    // (the profile's limits, before the beads are more than it takes: the parts are still drawn)
    let limits = input.raytrace.as_ref().map_or(solidcraft_render::job::CpuBudget::Compact, |o| o.budget).limits();
    let beads = crate::product_scene::ShownBeads::of(s, s.world_state()?);
    beads.take_out_over(&mut scene, limits.max_triangles, limits.max_bodies);
    let welds_left_out = beads.missing_from(&scene);
    if let Some(bindings) = saved_optics {
        let options = input.raytrace.as_mut().ok_or_else(|| bad(command, "saved CPU optics require a CPU raytrace request"))?;
        if !options.dielectrics.is_empty() {
            return Err(bad(command, "saved optics cannot combine with runtime dielectric overrides"));
        }
        options.dielectrics = super::optical_bindings::resolve_cpu_path(s, &scene, bindings, options.path.is_some(), command)?;
        options.validate().map_err(job_error)?;
        // An explicit optical binding owns transmission. Viewport opacity is
        // only a display proxy and must not enter CPU transport.
        for optical in &options.dielectrics {
            let body = scene
                .meshes
                .get_mut(optical.body_index)
                .filter(|body| body.name == optical.body_name)
                .ok_or_else(|| bad(command, "saved optical target changed during capture"))?;
            body.opacity = 1.0;
            for face in &mut body.faces {
                face.opacity = 1.0;
            }
        }
    }
    super::coat_bindings::apply(s, &mut scene, &coats, input.raytrace.as_ref(), command)?;
    if !input.aging.is_empty() {
        let options = input.raytrace.as_mut().ok_or_else(|| bad(command, "CPU aging requires a CPU raytrace request"))?;
        if options.aging.as_ref().is_some_and(|stack| !stack.is_empty()) {
            return Err(bad(command, "choose stable authored aging or captured runtime aging, not both"));
        }
        options.aging = Some(Box::new(super::effects::resolve_aging(s, &scene, &input.aging, command)?));
        options.validate().map_err(job_error)?;
    }
    if environment.is_some() {
        input.raytrace.as_ref().unwrap_or(&RaytraceOptions::default()).validate_environment_reflections(&scene).map_err(job_error)?;
    }
    let settings = if let Some(name) = &input.setup {
        s.doc.render.setups.get(name).cloned().ok_or_else(|| bad(command, "no saved render setup with that name"))?
    } else if let Some(settings) = &input.settings {
        let mut settings = settings.clone();
        if !explicit_settings_camera && let Some(camera) = s.effective_render_camera() {
            settings.camera = camera;
        }
        settings
    } else {
        let mut settings = RenderSetup::default();
        if let Some(camera) = s.effective_render_camera() {
            settings.camera = camera;
        } else {
            settings.camera.fit(&solidcraft_render::view_bounds(&scene.bounds));
        }
        settings
    };
    if input.integrator == Integrator::Raster && !settings.stage.is_empty() {
        return Err(bad(command, "passive stages require a raytrace executor"));
    }
    super::staging::apply(&mut scene, &settings, command)?;
    let budget = input.raytrace.as_ref().map_or(solidcraft_render::job::CpuBudget::Compact, |o| o.budget);
    if input.integrator == Integrator::Raytrace {
        settings.validate_for_cpu(budget).map_err(|e| bad(command, e.to_string()))?;
        budget.validate_execution().map_err(job_error)?;
        budget
            .validate_image(
                settings.width,
                settings.height,
                input.raytrace.as_ref().map(|o| o.camera_sampling()).transpose().map_err(job_error)?.flatten(),
            )
            .map_err(job_error)?;
    } else {
        settings.validate().map_err(|e| bad(command, e.to_string()))?;
    }
    // The raster image executor has no exposure or environment controls. A setup saved with them
    // (the render workspace and the other executors use them) still renders here, and the reply
    // names what this render leaves out (#5089). The raytrace path takes them only through a
    // saved job, so a raytrace request with them is still refused.
    let ignored = if input.integrator == Integrator::Raster { ignored_controls(&settings) } else { Vec::new() };
    if input.integrator != Integrator::Raster
        && (settings.exposure_ev != 0.0 || settings.environment_rotation != 0.0 || settings.environment_intensity != 1.0)
    {
        return Err(bad(command, "exposure and environment controls are not supported by the R4a CPU image executor"));
    }
    let mut descriptor = host.descriptor_for(input.integrator).map_err(job_error)?;
    if input.integrator == Integrator::Raytrace {
        descriptor.limits = budget.image_limits(input.raytrace.as_ref().is_some_and(|o| o.progressive.is_some()));
    }
    let expected_executor = descriptor.id.clone();
    let mut backend = s.render_backend();
    backend.executors = vec![descriptor];
    let mut features = scene.required_features();
    if environment.is_some() {
        features.push(solidcraft_render::RenderFeature::Hdri);
    }
    let refraction = input.raytrace.as_ref().is_some_and(|options| !options.dielectrics.is_empty());
    if refraction && !features.contains(&solidcraft_render::RenderFeature::Refraction) {
        features.push(solidcraft_render::RenderFeature::Refraction);
    }
    let environment_info = environment.as_ref().map(|e| e.metadata());
    let resolved = solidcraft_render::resolve_request(
        &[backend],
        &RenderRequest {
            backend: Some(settings.backend.clone()),
            mode: settings.mode,
            operation: RenderOperation::Image,
            width: u64::from(settings.width),
            height: u64::from(settings.height),
            format: Some(settings.format),
            features,
            policy: Default::default(),
        },
    )
    .map_err(|e| bad(command, e.to_string()))?;
    if resolved.executor != expected_executor {
        return Err(bad(command, "resolved executor is not installed as an image job host"));
    }
    let texture_filtering = input.raytrace.as_ref().is_some_and(|options| options.texture_filtering);
    let textures = if let Some(bindings) = saved_surfaces {
        let overrides = super::surface_bindings::resolve(s, &scene, bindings, command)?;
        super::textures::capture_with_resources_and_filtering(&scene, &overrides, Some(&s.doc.render.texture_resources), command, texture_filtering)?
    } else {
        None
    };
    let mut warnings: Vec<String> = Vec::new();
    if input.integrator == Integrator::Raytrace
        && environment.is_none()
        && settings.stage.is_empty()
        && input.raytrace.as_ref().is_none_or(|options| {
            options.environment.is_none()
                && options.preset.is_none()
                && options.lights.as_ref().is_none_or(Vec::is_empty)
                && options.punctual_lights.as_ref().is_none_or(Vec::is_empty)
                && options.area_lights.as_ref().is_none_or(Vec::is_empty)
                && options.emissions.as_ref().is_none_or(Vec::is_empty)
                && options.sun.is_none()
                && options.sky.is_none()
        })
        && scene.has_fully_metallic_surface()
    {
        warnings.push(
            "Fully metallic surfaces can look dark without an environment or added lights. Add an environment or a light to show reflections.".into(),
        );
    }
    // Face decals and live plugin screens show their pictures in a ray-traced image; the raster executor takes no maps.
    let cpu_textures_supported =
        input.raytrace.as_ref().is_none_or(|options| solidcraft_render::job::textures::validate_cpu_options(options).is_ok());
    let textures = if input.integrator == Integrator::Raytrace {
        if textures.is_none() && !cpu_textures_supported {
            if crate::render_decals::has_visible_decals(s) {
                warnings.push(
                    "Face decals were omitted because CPU raytrace textures do not combine with reflections, direct glass, anisotropy, or procedural surface effects. Use GPU path tracing to render them together."
                        .into(),
                );
            }
            None
        } else {
            let textures = crate::render_decals::apply(s, &mut scene, textures, texture_filtering, command)?;
            crate::render_screens::apply(s, &mut scene, textures, texture_filtering, command)?
        }
    } else {
        textures
    };
    let request = ImageRequest {
        studio_weights: validate_studio_weights(input.studio_weights, command)?,
        environment: None,
        textures,
        integrator: input.integrator,
        raytrace: input.raytrace.take(),
        camera: settings.camera,
        width: settings.width,
        height: settings.height,
        background: settings.background,
        transparent_background: input.transparent_background,
    };
    let environment_bytes = environment
        .as_ref()
        .map_or(Ok(0), |e| e.required_bytes_with_importance(request.raytrace.as_ref().is_some_and(|options| options.environment_importance_sampling)))
        .map_err(|e| bad(command, e.to_string()))?;
    let finishes = if command == "render.preflight" { finish_inputs(&scene, &request) } else { Value::Null };
    let mut submission =
        host.prepare_submission_with_metadata(scene, request, Default::default(), environment, cancel.clone(), retained).map_err(job_error)?;
    submission.select_image_mode(settings.mode).map_err(job_error)?;
    let request = submission.request();
    let mut admission = submission.admission();
    if input.integrator == Integrator::Raytrace {
        let defaults = RaytraceOptions::default();
        let raytrace = request.raytrace.as_ref().unwrap_or(&defaults);
        let (trace_w, trace_h) = if raytrace.supersampling == 2 {
            solidcraft_render::job::supersampled_dimensions(request.width, request.height, raytrace.supersampling).map_err(job_error)?
        } else {
            (request.width, request.height)
        };
        let hdr_samples = environment_info.as_ref().map_or(0, |info| info.samples);
        let work = budget.estimate_work(trace_w, trace_h, admission.triangle_count(), raytrace, hdr_samples).map_err(job_error)?;
        if let Some(warning) = work.warning(budget) {
            warnings.push(warning);
        }
    }
    let retained_lights = request.raytrace.as_ref().map_or(Ok(0), |o| o.retained_bytes()).map_err(job_error)?;
    let retained_environment =
        if environment_info.is_some() { std::mem::size_of::<solidcraft_render::lighting::environment_input::EnvironmentInfo>() as u64 } else { 0 };
    let retained_request_bytes = retained_lights
        .checked_add(retained_environment)
        .and_then(|bytes| bytes.checked_add(request.retained_resource_metadata_bytes()))
        .ok_or_else(|| bad(command, "request metadata overflow"))?;

    admission.estimated_total_bytes = admission
        .estimated_total_bytes
        .checked_add(environment_bytes)
        .and_then(|v| v.checked_add(retained_request_bytes))
        .filter(|v| *v <= budget.limits().max_job_bytes)
        .ok_or_else(|| bad(command, "environment job exceeds per-job memory limit"))?;
    admission.preparation_bytes =
        admission.preparation_bytes.checked_add(environment_bytes).ok_or_else(|| bad(command, "environment admission overflow"))?;
    let transparency = match input.integrator {
        Integrator::Raster => "sorted_alpha_approximation",
        Integrator::Raytrace if refraction => "physical_transmission",
        Integrator::Raytrace if input.transparent_background => "coverage_alpha",
        Integrator::Raytrace => "opaque_only",
    };
    let path = request.raytrace.as_ref().is_some_and(|options| options.path.is_some());
    let stage_transport = if path && refraction {
        "CPU finite-depth diffuse/specular and dielectric path lighting"
    } else if path {
        "CPU finite-depth opaque diffuse/specular path lighting"
    } else {
        "CPU direct/specular only; no diffuse interreflection"
    };
    let dielectric_boundaries = match (refraction, path) {
        (true, true) => vec!["thin_sheet", "closed_box", "closed_mesh"],
        (true, false) => vec!["thin_sheet", "closed_box"],
        (false, _) => Vec::new(),
    };
    let denoising = request.raytrace.as_ref().filter(|options| options.denoise);
    let checked = Checked {
        finishes,
        resolved: retyped(command, &resolved)?,
        admission: retyped(command, &admission)?,
        request: retyped(command, request)?,
        scene_generation: s.revision,
        host: retyped(command, &host.kind())?,
        stage_panels: settings.stage.len(),
        environment: environment_info.as_ref().map(|info| retyped(command, info)).transpose()?,
        textures: request.textures.as_ref().map(|maps| retyped(command, &maps.summary())).transpose()?,
        transparency,
        refraction,
        dielectric_boundaries,
        coats: (!coats.is_empty()).then(|| retyped(command, &coats)).transpose()?,
        welds_left_out,
        denoising: denoising.map(|options| denoising_reply(command, &options.denoise_settings, options.denoise_diagnostics, true)).transpose()?,
        param_warnings: Vec::new(),
    };
    let reply = RenderChecked::Runtime(RuntimeChecked {
        checked,
        warnings,
        ignored_controls: ignored,
        stage_transport,
        cpu_budget: retyped(command, &budget)?,
        cpu_limits: retyped(command, &budget.limits())?,
        retained_request_bytes,
    });
    Ok(Prepared { replace: input.replace, submission: Some(submission), reply })
}

// The progressive request form selects the native path-tracing machinery.
// Explicit Penumbra Final may use a final-only tiled executor, which does not
// publish uniformly sampled provisional frames. Legacy and Preview selections
// still require their previously advertised progressive feature.
fn requests_progressive_frames(
    explicit_penumbra: bool,
    mode: solidcraft_render::RenderMode,
    executors: &[solidcraft_render::ExecutorDescriptor],
) -> bool {
    use solidcraft_render::{EXPERIMENTAL_WAVEFRONT_V2_ID, RenderMode, RenderOperation};
    !(explicit_penumbra
        && mode == RenderMode::Final
        && executors.iter().any(|e| {
            e.id.as_str() == EXPERIMENTAL_WAVEFRONT_V2_ID
                && e.profiles.iter().any(|p| p.mode == RenderMode::Final && p.operation == RenderOperation::Image)
                && !e.profiles.iter().any(|p| p.mode == RenderMode::Preview && p.operation == RenderOperation::Image)
        }))
}

/// Report the captured inputs, including decals and optical overrides. The same
/// report accompanies CPU and GPU checks. Never expose a source path or pixel data.
fn finish_inputs(scene: &solidcraft_render::ProductScene, request: &ImageRequest) -> Value {
    let mut targets = std::collections::BTreeSet::new();
    let mut rows = Vec::new();
    let maps = request.textures.as_ref().map_or(&[][..], |m| m.bindings());
    let glass = request.raytrace.as_ref().map_or(&[][..], |r| r.dielectrics.as_slice());
    targets.extend(maps.iter().map(|b| b.body_index));
    targets.extend(glass.iter().map(|b| b.body_index));
    targets.extend(scene.meshes.iter().enumerate().filter(|(_, body)| body.transmission.is_some()).map(|(i, _)| i));
    targets.extend(0..scene.meshes.len().min(128));
    for index in targets {
        let Some(body) = scene.meshes.get(index) else { continue };
        let binding = maps.iter().find(|b| b.body_index == index);
        let mut roles = json!({});
        if let Some(b) = binding {
            for (role, map) in [
                ("base_color_srgb", &b.base_color),
                ("normal_opengl", &b.normal),
                ("roughness_linear", &b.roughness),
                ("metallic_linear", &b.metallic),
            ] {
                if let Some(map) = map {
                    roles[role] = json!({"dimensions":map.dimensions(),"sha256_bytes":map.identity().0});
                }
            }
        }
        let optics = glass.iter().find(|b|b.body_index==index).map(|g|json!(g)).or_else(||body.transmission.map(|t|{
            let a = t.extinction();
            json!({"ior":body.surface.map(|s|s.dielectric_ior()),"absorption_per_mm":[a.x,a.y,a.z],
                "thickness_mm":t.thin_wall_thickness_mm(),"model":t.model(),"shadow_transmission":t.shadow_transmission(),"subsurface":t.subsurface()})
        }));
        let surface = body.surface.map(|s| {
            json!({"metallic":s.metallic(),"roughness":s.roughness(),"ior":s.dielectric_ior(),
            "coat":s.clear_coat().map(|c|json!({"weight":c.weight(),"roughness":c.roughness(),"ior":c.ior()}))})
        });
        rows.push(json!({"body_index":index,"body_name":body.name,"color":body.color,"opacity":body.opacity,
            "surface":surface,"face_overrides":body.faces.len(),"maps":roles,"frame":binding.map(|b|b.frame),
            "normal_strength":binding.map(|b|b.normal_strength),"flip_v":binding.map(|b|b.flip_v),"base_color_mode":binding.map(|b|b.base_color_mode),"optics":optics}));
    }
    json!({"omitted":scene.meshes.len()-rows.len(),"items":rows})
}

fn prepare_progressive(
    s: &Session,
    params: &Value,
    command: &str,
    require_gpu_path: bool,
    saved_hdr: Option<GpuHdrEnvironment>,
    saved_surfaces: Option<&solidcraft_doc::render_surface::SurfaceBindings>,
    saved_optics: Option<&solidcraft_doc::render_optics::OpticalBindings>,
    cancel: &solidcraft_render::job::CancelToken,
    retained: Option<&solidcraft_render::job::RetainedMetadata>,
) -> Result<Prepared> {
    if let Some(message) = form_refusal(params, true) {
        return Err(bad(command, message));
    }
    let mut input: ProgressiveStart = serde_json::from_value(params.clone()).map_err(|e| bad(command, e.to_string()))?;
    let explicit_settings_camera = has_explicit_settings_camera(params);
    let explicit_v2 = matches!(input.experimental_executor, Some(ExperimentalExecutor::WavefrontV2));
    let require_gpu_path = require_gpu_path && !explicit_v2;
    let v2 = solidcraft_render::EXPERIMENTAL_WAVEFRONT_V2_ID;
    let mut backend = s.render_backend();
    if explicit_v2 {
        backend.executors.retain(|executor| executor.id.as_str() == v2);
        if backend.executors.is_empty() {
            return Err(bad(command, "experimental Wavefront V2 image executor is not installed"));
        }
    } else {
        // Registration permits explicit requests only, never automatic promotion or fallback.
        backend.executors.retain(|executor| executor.id.as_str() != v2);
    }
    let coats = input.settings.as_mut().map_or_else(Default::default, |settings| std::mem::take(&mut settings.coats));
    let inline_optics = input.settings.as_mut().map_or_else(Default::default, |settings| std::mem::take(&mut settings.optics));
    let normalized_optics = saved_optics.filter(|bindings| !bindings.is_empty());
    if normalized_optics.is_some() && !inline_optics.is_empty() {
        return Err(bad(command, "choose normalized or inline stable optics, not both"));
    }
    let saved_optics = normalized_optics.or((!inline_optics.is_empty()).then_some(&inline_optics));
    if let Some(bindings) = saved_optics {
        bindings.validate().map_err(|e| bad(command, e.to_string()))?;
        if !input.raytrace.dielectrics.is_empty() || !input.raytrace.clear_coats.is_empty() {
            return Err(bad(command, "saved optical bindings cannot be mixed with transient optical overrides"));
        }
    }
    validate_studio_weights(input.studio_weights, command)?;
    if input.studio_weights.is_some() && (input.lighting.is_some() || input.environment.is_some() || saved_hdr.is_some()) {
        return Err(bad(command, "studio_weights require the implicit GPU studio without environment lighting"));
    }
    if input.integrator != Integrator::Raster || !input.progressive {
        return Err(bad(command, "progressive rendering requires the registered GPU request method"));
    }
    if input.setup.is_some() && input.settings.is_some() {
        return Err(bad(command, "choose either setup or settings"));
    }
    if !input.progressive
        && (!input.raytrace.dielectrics.is_empty()
            || !input.raytrace.clear_coats.is_empty()
            || !input.raytrace.textures.is_empty()
            || input.lens.is_some()
            || input.lighting.is_some()
            || input.tone_map.is_some()
            || input.environment.is_some()
            || input.denoise
            || input.clamp_indirect.is_some())
    {
        return Err(bad(
            command,
            "runtime transmission, clear-coat, texture, lens, environment, lighting, tone-map, denoise and clamp_indirect controls require progressive rendering",
        ));
    }
    let has_saved_surfaces = saved_surfaces.is_some_and(|bindings| !bindings.is_empty());
    if has_saved_surfaces && !input.raytrace.textures.is_empty() {
        return Err(bad(command, "saved surfaces cannot be combined with runtime texture overrides"));
    }
    let has_saved_optics = saved_optics.is_some_and(|b| !b.is_empty());
    if has_saved_optics && (!input.raytrace.dielectrics.is_empty() || !input.raytrace.clear_coats.is_empty()) {
        return Err(bad(command, "saved optical bindings cannot be mixed with transient optical overrides"));
    }
    if !coats.is_empty() && !input.raytrace.clear_coats.is_empty() {
        return Err(bad(command, "stable clear coats cannot combine with runtime clear-coat overrides"));
    }
    let (mut settings, needs_camera_fit) = if let Some(name) = &input.setup {
        (s.doc.render.setups.get(name).cloned().ok_or_else(|| bad(command, "no saved render setup with that name"))?, false)
    } else if let Some(settings) = &input.settings {
        let mut settings = settings.clone();
        if !explicit_settings_camera && let Some(camera) = s.effective_render_camera() {
            settings.camera = camera;
        }
        (settings, false)
    } else {
        let mut settings = RenderSetup::default();
        let needs_fit = if let Some(camera) = s.effective_render_camera() {
            settings.camera = camera;
            false
        } else {
            true
        };
        (settings, needs_fit)
    };
    let scene_source_key = SceneSourceKey::capture(s)?;
    let raytrace_json = params.get("raytrace").cloned();
    let external_paths = external_texture_paths(raytrace_json.as_ref());
    let external_stamps = stamp_external_paths(&external_paths);
    let progressive_key = ProgressiveSceneKey {
        base: scene_source_key,
        progressive: input.progressive,
        texture_filtering: input.texture_filtering,
        saved_surfaces: has_saved_surfaces.then(|| saved_surfaces.cloned()).flatten(),
        saved_optics: has_saved_optics.then(|| saved_optics.cloned()).flatten(),
        coats: coats.clone(),
        saved_aging: input.aging.clone(),
        stage: settings.stage.clone(),
        raytrace_json,
        render_ptr: Arc::as_ptr(&s.doc.render) as usize,
        texture_resources: s.doc.render.texture_resources.clone(),
        screen_pictures: if input.progressive { s.screen_pictures.as_ref().clone() } else { Vec::new() },
    };
    let cached_hit = if let Some(stamps) = external_stamps.as_deref()
        && let Ok(mut cache) = progressive_capture_cache().lock()
    {
        cache.get(&progressive_key, stamps)
    } else {
        None
    };
    let (mut scene, cached_textures, aging) = if let Some(hit) = cached_hit {
        #[cfg(test)]
        capture_cache_counters().progressive_hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if needs_camera_fit {
            settings.camera.fit(&solidcraft_render::view_bounds(&hit.pre_stage_bounds));
        }
        settings.validate_for_gpu().map_err(|e| bad(command, e.to_string()))?;
        if settings.environment_rotation != 0.0 || settings.environment_intensity != 1.0 {
            return Err(bad(command, "environment controls are not supported by the installed image executors"));
        }
        if !input.progressive && (input.samples.is_some() || input.max_depth.is_some() || input.seed.is_some() || settings.exposure_ev != 0.0) {
            return Err(bad(command, "sampling and exposure controls require progressive rendering"));
        }
        (hit.scene, Some(hit.textures), hit.aging)
    } else {
        #[cfg(test)]
        capture_cache_counters().progressive_misses.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut scene = cached_base_scene(s)?;
        let (triangles, bodies) = (solidcraft_render::job::MAX_GPU_PATH_TRIANGLES, solidcraft_render::job::MAX_GPU_PATH_BODIES);
        progressive_key.base.beads.take_out_over(&mut scene, triangles, bodies);
        if let Some(bindings) = saved_surfaces.filter(|bindings| !bindings.is_empty()) {
            input.raytrace.textures = super::surface_bindings::resolve(s, &scene, bindings, command)?;
        }
        if let Some(bindings) = saved_optics.filter(|b| !b.is_empty()) {
            input.raytrace.dielectrics = super::optical_bindings::resolve(s, &scene, bindings, command)?;
        }
        super::transmission::apply(&mut scene, &input.raytrace.dielectrics, command)?;
        super::coat_bindings::apply(s, &mut scene, &coats, None, command)?;
        super::clear_coat::apply(&mut scene, &input.raytrace.clear_coats, command)?;
        if needs_camera_fit {
            settings.camera.fit(&solidcraft_render::view_bounds(&scene.bounds));
        }
        settings.validate_for_gpu().map_err(|e| bad(command, e.to_string()))?;
        if settings.environment_rotation != 0.0 || settings.environment_intensity != 1.0 {
            return Err(bad(command, "environment controls are not supported by the installed image executors"));
        }
        if !input.progressive && (input.samples.is_some() || input.max_depth.is_some() || input.seed.is_some() || settings.exposure_ev != 0.0) {
            return Err(bad(command, "sampling and exposure controls require progressive rendering"));
        }
        super::staging::apply(&mut scene, &settings, command)?;
        let aging = super::effects::resolve_aging(s, &scene, &input.aging, command)?;
        (scene, None, aging)
    };
    let welds_left_out = progressive_key.base.beads.missing_from(&scene);
    let mut options = solidcraft_render::job::JobOptions::default();
    if let Some(samples) = input.samples {
        options.samples = samples;
    }
    if let Some(depth) = input.max_depth {
        options.max_depth = depth;
    }
    if let Some(seed) = input.seed {
        options.seed = seed;
    }
    options.exposure_ev = settings.exposure_ev;
    options.lens = input.lens;
    options.lighting = input.lighting;
    options.tone_map = input.tone_map.unwrap_or_default();
    options.denoise = input.denoise;
    options.clamp_indirect = input.clamp_indirect;
    options.denoise_settings = input.denoise_settings;
    options.denoise_diagnostics = input.denoise_diagnostics;
    options.supersampling = input.supersampling.unwrap_or(1);
    options.finishing = input.finishing;
    options.backdrop = input.backdrop;
    options.linear_exr = input.linear_exr;
    options.aging = aging;
    options.nested_media = input.nested_media;
    options.texture_filtering = input.texture_filtering;
    options.metal_energy_compensation = input.metal_energy_compensation;
    options.volume = input.volume;
    options.caustics = input.caustics;
    options.adaptive = input.adaptive;
    options.transmission_samples = input.transmission_samples.unwrap_or(1);
    options.live_preview = s.render_jobs.live_preview;
    options.no_previews = s.render_jobs.no_previews;
    options.validate().map_err(job_error)?;
    solidcraft_render::job::supersampled_dimensions(settings.width, settings.height, options.supersampling).map_err(job_error)?;
    if let Some(super::environment::Input::BuiltinHdr { id, .. }) = &input.environment
        && options.lighting.as_ref().is_some_and(|lighting| lighting.sun.is_some())
        && super::library::owns_sun(id, command)?
    {
        return Err(bad(command, "built-in HDR and analytic lighting cannot both own the sun"));
    }
    let environment = if let Some(hdr) = saved_hdr {
        if input.environment.is_some() {
            return Err(bad(command, "saved GPU HDR cannot have a runtime environment override"));
        }
        let resource = s.doc.render.resources.required(&hdr.resource).map_err(|e| bad(command, e.to_string()))?;
        Some(std::sync::Arc::new(
            solidcraft_render::lighting::environment::EnvironmentSource::from_hdr(
                resource.source(),
                hdr.rotation_rad,
                hdr.intensity,
                hdr.assume_linear_srgb,
            )
            .map_err(|e| bad(command, e.to_string()))?,
        ))
    } else {
        input.environment.as_ref().map(|source| capture_environment_cached(source, &s.doc.render.resources, command)).transpose()?
    };
    let mut features = scene.required_features();
    if environment.is_some() {
        features.push(solidcraft_render::RenderFeature::Hdri);
    }
    if input.progressive {
        if requests_progressive_frames(explicit_v2, settings.mode, &backend.executors) {
            features.push(solidcraft_render::RenderFeature::Progressive);
        }
        if scene.has_transmission() {
            features.push(solidcraft_render::RenderFeature::Refraction);
        }
    }
    if require_gpu_path {
        backend.executors.retain(|executor| executor.id.as_str() == "gpu-path");
        if backend.executors.is_empty() {
            return Err(bad(command, "saved gpu_path method requires an installed gpu-path executor"));
        }
    }
    let resolved = solidcraft_render::resolve_request(
        &[backend],
        &RenderRequest {
            backend: Some(settings.backend.clone()),
            mode: settings.mode,
            operation: RenderOperation::Image,
            width: u64::from(settings.width),
            height: u64::from(settings.height),
            format: Some(settings.format),
            features,
            policy: Default::default(),
        },
    )
    .map_err(|e| bad(command, e.to_string()))?;
    if require_gpu_path && resolved.executor.as_str() != "gpu-path" {
        return Err(bad(command, "saved gpu_path method requires the gpu-path executor; another progressive executor cannot substitute for it"));
    }
    if explicit_v2 && resolved.executor.as_str() != v2 {
        return Err(bad(command, "another executor cannot substitute for explicit Wavefront V2"));
    }
    if options.denoise && resolved.executor.as_str() != "gpu-path" {
        return Err(bad(command, "denoise requires the native gpu-path executor"));
    }
    if options.clamp_indirect.is_some() && resolved.executor.as_str() != "gpu-path" {
        return Err(bad(command, "clamp_indirect requires the native gpu-path executor"));
    }
    let host = s.render_jobs.host_for(&resolved.executor).ok_or_else(|| bad(command, "resolved executor is not installed as an image job host"))?;
    if !host.is_available() {
        return Err(bad(command, "image host is unavailable"));
    }
    let textures = if let Some(cached) = cached_textures {
        cached
    } else {
        let pre_stage_bounds = scene.bounds;
        let textures = super::textures::capture_with_resources_and_filtering(
            &scene,
            &input.raytrace.textures,
            Some(&s.doc.render.texture_resources),
            command,
            input.texture_filtering,
        )?;
        // Face decals and live plugin screens show their pictures in a progressive (path traced) image.
        let textures = if input.progressive {
            let textures = crate::render_decals::apply(s, &mut scene, textures, input.texture_filtering, command)?;
            crate::render_screens::apply(s, &mut scene, textures, input.texture_filtering, command)?
        } else {
            textures
        };
        // Normalize capacities after scene mutations (staging, screens) so misses match cached hits byte-for-byte.
        scene = scene.clone();
        if let Some(stamps) = external_stamps
            && let Ok(mut cache) = progressive_capture_cache().lock()
        {
            let texture_bytes = textures.as_ref().and_then(|maps| maps.captured_bytes().ok()).unwrap_or(0);
            cache.insert(ProgressiveCaptureEntry {
                key: progressive_key,
                pre_stage_bounds,
                scene: scene.clone(),
                aging: options.aging,
                textures: textures.clone(),
                texture_bytes,
                external_texture_stamps: stamps,
            });
        }
        textures
    };
    let request = ImageRequest {
        studio_weights: validate_studio_weights(input.studio_weights, command)?,
        integrator: Default::default(),
        raytrace: None,
        environment,
        camera: settings.camera,
        width: settings.width,
        height: settings.height,
        background: settings.background,
        transparent_background: input.transparent_background,
        textures,
    };
    let refraction = input.progressive && scene.has_transmission();
    let finishes = if command == "render.preflight" { finish_inputs(&scene, &request) } else { Value::Null };
    let mut submission = host.prepare_submission_with_metadata(scene, request, options, None, cancel.clone(), retained).map_err(job_error)?;
    submission.select_image_mode(settings.mode).map_err(job_error)?;
    let request = submission.request();
    let mut admission = submission.admission();
    let retained_options_bytes = options.retained_bytes().map_err(job_error)?;
    admission.estimated_total_bytes = admission
        .estimated_total_bytes
        .checked_add(request.retained_resource_metadata_bytes())
        .and_then(|bytes| bytes.checked_add(retained_options_bytes))
        .filter(|bytes| *bytes <= host.job_limit_bytes())
        .ok_or_else(|| bad(command, "GPU work and retained metadata exceed the per-job limit"))?;
    let transparency = if refraction {
        "physical_transmission"
    } else if input.transparent_background {
        "coverage_alpha"
    } else if input.progressive {
        "opaque_only"
    } else {
        "sorted_alpha_approximation"
    };
    let dielectric_boundaries = if resolved.executor.as_str() == "gpu-path" { vec!["thin_sheet", "closed_box", "closed_mesh"] } else { Vec::new() };
    let checked = Checked {
        finishes,
        resolved: retyped(command, &resolved)?,
        admission: retyped(command, &admission)?,
        request: retyped(command, request)?,
        scene_generation: s.revision,
        host: retyped(command, &host.kind())?,
        stage_panels: settings.stage.len(),
        environment: request.environment.as_ref().map(|source| retyped(command, source.info())).transpose()?,
        textures: request.textures.as_ref().map(|resources| retyped(command, &resources.summary())).transpose()?,
        transparency,
        refraction,
        dielectric_boundaries,
        coats: (!coats.is_empty()).then(|| retyped(command, &coats)).transpose()?,
        welds_left_out,
        denoising: options.denoise.then(|| denoising_reply(command, &options.denoise_settings, options.denoise_diagnostics, false)).transpose()?,
        param_warnings: Vec::new(),
    };
    let indirect_clamp = options.clamp_indirect.map(|limit| IndirectClamp {
        limit,
        from_bounce: 1,
        keeps_hue: true,
        biased: true,
        limitation: "dims real caustics and glints; the raw linear EXR master is clamped too; optical glass light connections resolved after the path are not clamped",
    });
    let reply = RenderChecked::Gpu(GpuChecked { checked, options: retyped(command, &options)?, retained_options_bytes, indirect_clamp });
    Ok(Prepared { replace: input.replace, submission: Some(submission), reply })
}

/// The setup's controls the raster image executor doesn't apply: those not at their neutral value.
fn ignored_controls(settings: &RenderSetup) -> Vec<&'static str> {
    let mut ignored = Vec::new();
    if settings.exposure_ev != 0.0 {
        ignored.push("exposure_ev");
    }
    if settings.environment_rotation != 0.0 {
        ignored.push("environment_rotation");
    }
    if settings.environment_intensity != 1.0 {
        ignored.push("environment_intensity");
    }
    ignored
}

/// How the denoising filter of a CPU ray tracing or GPU request works, for its preflight reply.
fn denoising_reply(command: &str, settings: &solidcraft_render::job::DenoiseSettings, diagnostics: bool, cpu: bool) -> Result<Denoising> {
    Ok(Denoising {
        method: "edge_aware_atrous",
        backend: cpu.then_some("native_cpu"),
        passes: settings.passes,
        steps: denoise_steps(settings.passes),
        settings: retyped(command, settings)?,
        diagnostics_requested: diagnostics,
        outlier_policy: if settings.firefly_suppression { DENOISE_OUTLIER_POLICY } else { "disabled" },
        optical_policy: if settings.optical_filter { DENOISE_OPTICAL_POLICY } else { DENOISE_OPAQUE_ONLY_POLICY },
        guides: if cpu {
            "deterministic_center_ray_albedo_normal_camera_relative_position_depth"
        } else {
            "deterministic_center_ray_albedo_normal_position_depth"
        },
        bypass: if settings.optical_filter {
            "unsupported or ambiguous optical paths, emitter, background and partial coverage"
        } else {
            "all optical paths, emitter, background and partial coverage"
        },
        limitation: if cpu {
            "biased spatial filter; optical guides do not decompose reflected and transmitted radiance or reconstruct depth-of-field correspondences"
        } else {
            "optical guides do not decompose reflected and transmitted radiance or reconstruct depth-of-field correspondences"
        },
        raw_linear_accumulator_preserved: true,
        raw_linear_exr_preserved: cpu.then_some(true),
        output_stage: "linear_before_tone_map",
        work_units: cpu.then_some("one pixel visit per pass, each with at most 25 taps"),
        checkpoints: cpu.then_some("every complete published pass uses the same filter"),
    })
}

pub(super) fn preflight(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "render.preflight";
    super::typed_reply(cmd, prepare(s, params, cmd, &solidcraft_render::job::CancelToken::default())?.reply)
}

pub(super) fn start(s: &mut Session, params: &Value) -> Result<Value> {
    let p = prepare(s, params, "render.start", &solidcraft_render::job::CancelToken::default())?;
    let (status, replaced) = s
        .render_jobs
        .start_prepared(
            s.revision,
            p.submission.ok_or_else(|| bad("render.start", "missing prepared submission"))?,
            p.replace,
            params.get("setup").and_then(Value::as_str).map(str::to_owned),
        )
        .map_err(job_error)?;
    Ok(started("render.start", &status, &p.reply, &replaced))
}

/// What Render Image returns once its job is queued: the job's `status`, and for a runtime
/// request the ignored controls of its preflight reply `checked`, and whether the picture has no room
/// for the welds. The window's own preparation
/// (`render_preparation`) returns it too.
pub(crate) fn started(command: &str, status: &solidcraft_render::job::JobStatus, checked: &RenderChecked, replaced: &[JobId]) -> Value {
    let (ignored_controls, welds_left_out) = match checked {
        RenderChecked::Runtime(runtime) => (Some(runtime.ignored_controls.clone()), runtime.checked.welds_left_out),
        RenderChecked::Gpu(gpu) => (None, gpu.checked.welds_left_out),
    };
    // The job is queued already, so this never fails: should the status ever not read as a
    // `JobState`, the reply is the status as the render crate gives it, as before the reply type.
    let typed = job_state(command, status).and_then(|state| {
        super::typed_reply(
            command,
            RenderStarted {
                state,
                replaced: replaced.iter().copied().map(Job).collect(),
                ignored_controls: ignored_controls.clone(),
                welds_left_out,
            },
        )
    });
    typed.unwrap_or_else(|_| {
        let mut reply = json!(status);
        if let Some(out) = reply.as_object_mut() {
            if !status.options_apply {
                out.remove("options");
            }
            if let Some(ignored) = ignored_controls {
                out.insert("ignored_controls".into(), json!(ignored));
            }
            if welds_left_out {
                out.insert("welds_left_out".into(), json!(true));
            }
            if !replaced.is_empty() {
                out.insert("replaced".into(), json!(replaced));
            }
        }
        reply
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Regrade {
    job: Option<JobId>,
    presentation: solidcraft_render::job::presentation::Presentation,
}
pub(super) fn regrade(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "render.result.regrade";
    let input: Regrade = serde_json::from_value(params.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    input.presentation.validate().map_err(job_error)?;
    let job = result_source(s, input.job, cmd)?;
    let status = s.render_jobs.regrade(job, input.presentation).map_err(job_error)?;
    super::typed_reply(cmd, job_state(cmd, &status)?)
}

/// `status` as the reply type, without the options of a job that takes none (#30303): they
/// would be the GPU path tracer's defaults, not what the job runs.
fn job_state(cmd: &str, status: &solidcraft_render::job::JobStatus) -> Result<JobState> {
    let mut state: JobState = retyped(cmd, status)?;
    if !status.options_apply {
        state.options = None;
    }
    Ok(state)
}

/// `value`, a render crate type without a schema, as the reply type `T` that describes the same
/// JSON (`schema::render_jobs`). The JSON doesn't change; a value `T` can't read back is refused
/// rather than sent out unlike its schema.
fn retyped<T: serde::de::DeserializeOwned>(cmd: &str, value: &impl serde::Serialize) -> Result<T> {
    serde_json::to_value(value).and_then(serde_json::from_value).map_err(|e| bad(cmd, e.to_string()))
}

fn result_source(s: &mut Session, job: Option<JobId>, command: &str) -> Result<JobId> {
    s.render_jobs.collect().map_err(job_error)?;
    job.or_else(|| s.render_selected_result()).ok_or_else(|| bad(command, "no completed result is selected"))
}

/// The result to write when the caller named no job. Refused while the newest render ended
/// without one: the selected result is then a picture from further back, and the only sign in a
/// successful reply is the job serial inside `frame` (#23754: after a job that stopped at 54 %
/// with its work budget exhausted, an export with no job wrote the image of the render two
/// before it). A script that drives fabrication pictures must say which image it means.
///
/// The newest job's own code and message are carried into the refusal, so the caller reads the
/// reason it has no image rather than a new one invented here.
fn unnamed_result(s: &mut Session, command: &str) -> Result<JobId> {
    s.render_jobs.collect().map_err(job_error)?;
    if let Some(newest) = s.render_jobs.newest_terminal() {
        let ended = match newest.progress.phase {
            Phase::Failed => Some(("failed", newest.error.clone().unwrap_or_else(|| JobError::new(ErrorCode::NotCompleted, "render job failed")))),
            Phase::Cancelled => Some(("cancelled", JobError::new(ErrorCode::Cancelled, "render job was cancelled"))),
            _ => None,
        };
        if let Some((word, reason)) = ended {
            let id = newest.job;
            return Err(job_error(JobError::new(
                reason.code,
                format!(
                    "the newest render job (session {}, serial {}, generation {}) was {word}: {}; {command} names the job whose image to write, because the retained result is an older picture",
                    id.session, id.serial, id.generation, reason.message
                ),
            )));
        }
    }
    s.render_selected_result().ok_or_else(|| bad(command, "no completed result is selected"))
}

pub(super) fn status(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "render.status";
    let input: ResultJob = serde_json::from_value(params.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    s.advance_render_batch()?;
    let Some(job) = input.job else {
        return super::typed_reply(cmd, RenderProgress::Queue(QueueReply { queue: s.render_queue_state(), param_warnings: Vec::new() }));
    };
    // The job's status first: reading it collects finished jobs, which the queue then counts.
    let state = job_state(cmd, &s.render_jobs.status(job).map_err(job_error)?)?;
    super::typed_reply(cmd, RenderProgress::Job(Box::new(JobProgressReply { state, queue: s.render_queue_state() })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    job: Option<JobId>,
}
pub(super) fn pin(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "render.result.pin";
    let input: Pin = serde_json::from_value(params.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let job = if params.get("job").is_some_and(Value::is_null) { None } else { Some(result_source(s, input.job, cmd)?) };
    let frame = s.render_jobs.pin(job).map_err(job_error)?.map(|info| retyped(cmd, &info)).transpose()?;
    super::typed_reply(cmd, ResultPinned { frame, param_warnings: Vec::new() })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultJob {
    job: Option<JobId>,
}

pub(super) fn copy(s: &mut Session, params: &Value) -> Result<Value> {
    let input: ResultJob = serde_json::from_value(params.clone()).map_err(|e| bad("render.result.copy", e.to_string()))?;
    let job = result_source(s, input.job, "render.result.copy")?;
    let frame = s
        .render_jobs
        .handle(job)
        .map_err(job_error)?
        .frame()
        .map_err(job_error)?
        .ok_or_else(|| bad("render.result.copy", "render has no completed image"))?;
    let size = (u64::from(frame.info.width), u64::from(frame.info.height));
    if solidcraft_render::RenderLimits::default().fit(size.0, size.1, None) != Some(size) {
        return Err(bad("render.result.copy", "clipboard image exceeds 4096 per side or 4194304 pixels; export the PNG instead"));
    }
    super::typed_reply("render.result.copy", ImageCopied { frame: retyped("render.result.copy", &frame.info)?, param_warnings: Vec::new() })
}

pub(crate) fn cancel_params(params: &Value) -> Result<Option<JobId>> {
    let empty = Value::Object(Default::default());
    let params = if params.is_null() { &empty } else { params };
    let input: ResultJob = serde_json::from_value(params.clone()).map_err(|e| bad("render.cancel", e.to_string()))?;
    Ok(input.job)
}
pub(super) fn cancel(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "render.cancel";
    let requested = cancel_params(params)?;
    if requested.is_none() && s.cancel_native_preparation() {
        let stopped = PreparationCancelled { preparing: true, cancel_requested: true, queue: s.render_queue_state(), param_warnings: Vec::new() };
        return super::typed_reply(cmd, RenderCancelled::Preparation(stopped));
    }
    let job = requested.or(s.render_queue_state().job).ok_or_else(|| bad(cmd, "job is required without an active shot queue"))?;
    let status = s.render_jobs.status(job).map_err(job_error)?;
    s.cancel_render_batch(job);
    let status = if status.progress.phase.terminal() { status } else { s.render_jobs.handle(job).map_err(job_error)?.cancel().map_err(job_error)? };
    super::typed_reply(cmd, RenderCancelled::Job(Box::new(job_state(cmd, &status)?)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    #[serde(default)]
    format: ExportFormat,
    job: Option<JobId>,
    path: String,
    #[serde(default)]
    overwrite: bool,
}

pub(super) fn export(s: &mut Session, params: &Value) -> Result<Value> {
    let input: Export = serde_json::from_value(params.clone()).map_err(|e| bad("render.export", e.to_string()))?;
    let path = std::path::Path::new(&input.path);
    if input.path.len() > 4096
        || input.path.chars().any(char::is_control)
        || !path.extension().is_some_and(|x| x.eq_ignore_ascii_case(input.format.extension()))
    {
        return Err(bad("render.export", "a bounded destination with the explicitly selected png/exr extension is required"));
    }
    // Atomic native writers are also used for the app's own files and do not
    // apply a request's path scope. Check the caller's destination explicitly.
    solidcraft_io::vfs::check(&input.path).map_err(|e| bad("render.export", e.to_string()))?;
    // A named job says which image the caller wants: one that ended without an image answers with
    // its own failure, which `RenderJobs::frame` already reports (#23754's step 5). With no job
    // named, the selected result can be a picture from before the newest render: refused there.
    let job = match input.job {
        Some(id) => result_source(s, Some(id), "render.export")?,
        None => unnamed_result(s, "render.export")?,
    };
    let frame = s.render_jobs.frame(job).map_err(job_error)?;
    let bytes = match input.format {
        ExportFormat::Png => frame.png(),
        ExportFormat::DenoiseMask => frame
            .denoise_mask_png()
            .ok_or_else(|| bad("render.export", "this completed job has no guide mask; enable denoising diagnostics before rendering"))?,
        ExportFormat::Exr => frame
            .linear_exr()
            .ok_or_else(|| bad("render.export", "this completed job has no raw linear master; enable retention before rendering"))?,
    };
    // Typed before the write: a conversion that fails then leaves no file behind.
    let frame_info = retyped("render.export", &frame.info)?;
    let linear_master = frame.linear_master_info().map(|info| retyped("render.export", info)).transpose()?;
    let presentation = frame.presentation().map(|info| retyped("render.export", info)).transpose()?;
    let denoise_mask = frame.denoise_mask_info().map(|info| retyped("render.export", info)).transpose()?;
    // Replace atomically without reading an arbitrarily large previous target into memory.
    // Design saves retain their independent backup policy.
    let result =
        if input.overwrite { solidcraft_io::write_atomic(path, bytes, false) } else { solidcraft_io::safe_write::create_atomic(path, bytes) };
    result.map_err(|e| bad("render.export", format!("could not export completed {}: {e}", input.format.extension())))?;
    let reply = ImageExported {
        job: Job(job),
        bytes: bytes.len(),
        path: input.path,
        format: input.format,
        encoding: match input.format {
            ExportFormat::Png => "srgb",
            ExportFormat::Exr => "scene_linear_srgb_d65",
            ExportFormat::DenoiseMask => "categorical_srgb",
        },
        alpha: match input.format {
            ExportFormat::Png => "straight",
            ExportFormat::Exr => "coverage_premultiplied",
            ExportFormat::DenoiseMask => "opaque",
        },
        frame: frame_info,
        linear_master,
        presentation,
        denoise_mask,
        param_warnings: Vec::new(),
    };
    super::typed_reply("render.export", reply)
}

fn denoise_steps(passes: u32) -> Vec<u32> {
    (0..passes.min(3)).map(|pass| 1 << pass).collect()
}

fn validate_studio_weights(weights: Option<[f64; 3]>, command: &str) -> Result<Option<[f64; 3]>> {
    if weights.is_some_and(|weights| weights.iter().any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))) {
        return Err(bad(command, "studio visibility weights must be finite in 0..1"));
    }
    Ok(weights)
}

/// Read `params` as `prepare` reads a request: as a `ProgressiveStart` when `progressive`, else as
/// a `Start`, with serde's message. The contract of `render.start` and `render.preflight`
/// (`schema::render_start`) calls it, so it accepts what these readers accept.
pub(crate) fn read_request(params: Value, progressive: bool) -> serde_json::Result<()> {
    if progressive { serde_json::from_value::<ProgressiveStart>(params).map(drop) } else { serde_json::from_value::<Start>(params).map(drop) }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod capture_cache_tests {
    use super::*;
    use solidcraft_render::job::{Admission, CancelToken, CpuHost, ImageExecutor, ImageHost, ImageWork};

    #[derive(Clone)]
    struct Observation {
        textures_ptr: Option<usize>,
        textures_digest: Option<[u8; 32]>,
        hdr_ptr: Option<usize>,
        env_sha: Option<String>,
        body_colors: Vec<[u8; 3]>,
        mesh_ptrs: Vec<usize>,
        filtering: bool,
        has_transmission: bool,
    }

    #[derive(Default)]
    struct RecordingGpu {
        last: Mutex<Option<Observation>>,
    }

    impl ImageExecutor for RecordingGpu {
        fn descriptor(&self) -> solidcraft_render::job::Result<solidcraft_render::ExecutorDescriptor> {
            let mut descriptor = CpuHost::cooperative().descriptor()?;
            descriptor.id = solidcraft_render::ExecutorId::new("gpu-path").unwrap();
            for feature in [
                solidcraft_render::RenderFeature::Progressive,
                solidcraft_render::RenderFeature::Hdri,
                solidcraft_render::RenderFeature::Pbr,
                solidcraft_render::RenderFeature::Refraction,
            ] {
                if !descriptor.profiles[0].features.contains(&feature) {
                    descriptor.profiles[0].features.push(feature);
                }
            }
            Ok(descriptor)
        }

        fn admit(
            &self,
            scene: &solidcraft_render::ProductScene,
            request: &ImageRequest,
            options: solidcraft_render::job::JobOptions,
        ) -> solidcraft_render::job::Result<Admission> {
            let obs = Observation {
                textures_ptr: request.textures.as_ref().map(|t| Arc::as_ptr(t) as usize),
                textures_digest: request.textures.as_ref().map(|t| t.content_digest()),
                hdr_ptr: request.environment.as_ref().and_then(|e| e.hdr_source()).map(|h| h.encoded_bytes().as_ptr() as usize),
                env_sha: request.environment.as_ref().map(|e| e.info().source_sha256.clone()),
                body_colors: scene.meshes.iter().map(|m| m.color).collect(),
                mesh_ptrs: scene.meshes.iter().map(|m| Arc::as_ptr(&m.mesh) as usize).collect(),
                filtering: options.texture_filtering,
                has_transmission: scene.has_transmission(),
            };
            *self.last.lock().unwrap() = Some(obs);
            solidcraft_render::job::admit(scene, &ImageRequest { environment: None, textures: None, ..request.clone() })
        }

        fn begin(
            &self,
            _: solidcraft_render::ProductScene,
            _: ImageRequest,
            _: solidcraft_render::job::JobOptions,
            _: CancelToken,
        ) -> solidcraft_render::job::Result<Box<dyn ImageWork>> {
            Err(JobError::new(ErrorCode::Internal, "recording executor only tests preflight capture"))
        }
    }

    fn encode_rgb_png(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, w, h);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(rgb).unwrap();
        }
        out
    }

    fn make_hdr(w: u32, h: u32, pixel: [u8; 4]) -> Vec<u8> {
        let mut bytes =
            format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\nPRIMARIES=0.64 0.33 0.30 0.60 0.15 0.06 0.3127 0.3290\n\n-Y {h} +X {w}\n").into_bytes();
        for _ in 0..(w * h) {
            bytes.extend_from_slice(&pixel);
        }
        bytes
    }

    struct TempFile(std::path::PathBuf);
    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// W74: the shown welds' beads are in the scene after the parts, weld blue, and a scene kept from
    /// before a weld was hidden, recoloured or made bodies is not used again. Over the triangle limit
    /// they are left out and the parts still drawn.
    #[test]
    fn the_render_scene_has_the_shown_welds_beads_and_follows_them() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":100,"width":60,"height":8,"corner":[-50,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
        s.execute("solid.box", &json!({"length":100,"width":8,"height":40,"corner":[-50,-4,0],"operation":"new","body_name":"Stem"})).unwrap();
        assert_eq!(cached_base_scene(&s).unwrap().meshes.len(), 2);
        let state = s.world_state().unwrap();
        let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
            let body = &state.body(name).unwrap().body;
            let index = (0..body.face_count())
                .find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
                .unwrap();
            json!({"face":p,"body":name,"index":index})
        };
        let line = [face("Plate", [0.0, 0.0, 1.0], [0.0, -20.0, 0.0]), face("Stem", [0.0, -1.0, 0.0], [0.0, -4.0, 20.0])];
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":line}})).unwrap();
        let shown = cached_base_scene(&s).unwrap();
        assert!(shown.meshes.len() > 2, "the bead is drawn");
        assert_eq!(shown.meshes[0].name, "Plate", "the parts keep their places");
        for bead in &shown.meshes[2..] {
            assert_eq!(bead.color, solidcraft_doc::weld_process::BLUE);
            assert!(!bead.mesh.triangles.is_empty());
        }
        assert_eq!(s.world_state().unwrap().bodies.len(), 2, "a bead is no body of the design");
        assert_eq!(crate::product_scene::extract_where(&s, |_| true).unwrap().meshes.len(), 2, "a drawing's picture has none");
        let again = cached_base_scene(&s).unwrap();
        assert!(Arc::ptr_eq(&again.meshes[2].mesh, &shown.meshes[2].mesh), "one skin for one bead");

        // (each box 12 triangles, 12 edges and 12 pairs of faces beside them: 24 triangles, 48 edge entries)
        let beads = crate::product_scene::ShownBeads::of(&s, s.world_state().unwrap());
        let mut over = again.clone();
        assert!(!beads.take_out_over(&mut over, u64::MAX, usize::MAX) && !beads.missing_from(&over));
        assert_eq!(over.meshes.len(), shown.meshes.len());
        assert!(beads.take_out_over(&mut over, 48, usize::MAX) && beads.missing_from(&over));
        assert_eq!(over.meshes.len(), 2);
        assert!((over.bounds.max.z - 40.0).abs() < 1e-9 && (over.bounds.min.z + 8.0).abs() < 1e-9);
        assert!(!beads.take_out_over(&mut over, 0, 0), "no beads left to take out");
        assert!(beads.take_out_over(&mut again.clone(), u64::MAX, 2), "more bodies than it may have");

        // neither of these is a command: nothing but the beads tells the kept scene is an old one
        s.set_welds_folder_hidden(true);
        assert_eq!(cached_base_scene(&s).unwrap().meshes.len(), 2, "hidden welds stay out");
        s.set_welds_folder_hidden(false);
        s.set_standard_bead_colour(Some([200, 30, 30]));
        assert_eq!(cached_base_scene(&s).unwrap().meshes[2].color, [200, 30, 30]);
        s.set_standard_bead_colour(None);
        s.execute("weld.to_bodies", &json!({})).unwrap();
        let bodies = s.world_state().unwrap().bodies.len();
        assert!(bodies > 2);
        assert_eq!(cached_base_scene(&s).unwrap().meshes.len(), bodies, "a weld made bodies is drawn once");
    }

    /// The recorder observes GPU admission inputs only. It cannot certify hardware or pixels.
    #[cfg(all(feature = "bundled-render-library", feature = "raytrace-cpu"))]
    #[test]
    fn the_same_meter_keeps_its_bindings_across_method_changes_and_offline_reopen() {
        let example: Value = serde_json::from_str(include_str!("../../../../../examples/render-finish-check.json")).unwrap();
        let mut s = Session::default();
        for step in example["commands"].as_array().unwrap() {
            s.execute(step["command"].as_str().unwrap(), &step["params"]).unwrap();
        }
        let targets = s.execute("render.library.targets", &json!({})).unwrap();
        let target = |name: &str| targets["items"].as_array().unwrap().iter().find(|t| t["stable_target"]["definition"] == name).unwrap();
        let (knob, lens) = (target("Knob"), target("Lens"));
        for (name, job) in [
            ("CPU", json!({"method":"cpu_raytrace","options":{"progressive":{"samples_per_pixel":4,"seed":9},"path":{"max_depth":4}}})),
            ("GPU", json!({"method":"gpu_path","options":{}})),
        ] {
            s.execute(
                "render.library.surface.bind",
                &json!({"name":name,"set":{"width":64,"height":48,"job":job},
                "surface":{"body_index":knob["ordinal"],"body_name":knob["name"],"id":"SURF-006","rotation_rad":0.5}}),
            )
            .unwrap();
            s.execute(
                "render.optics.bind",
                &json!({"name":name,"body_index":lens["ordinal"],"body_name":lens["name"],
                "expected_revision":s.revision,"optics":{"ior":1.5,"boundary":"closed_mesh","absorption_per_mm":[0.01,0.02,0.03]}}),
            )
            .unwrap();
        }
        let mut reopened = Session::new(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap());
        let viewport = reopened.execute("render.scene", &json!({})).unwrap();
        assert_eq!(viewport["bodies"].as_array().unwrap().len(), 9);
        reopened.set_render_job_host(Some(CpuHost::for_platform().unwrap())).unwrap();
        let recorder = Arc::new(RecordingGpu::default());
        reopened.register_render_job_host(ImageHost::with_executor(recorder.clone()).unwrap()).unwrap();
        let card = reopened.execute("render.library.describe", &json!({"kind":"surfaces","id":"SURF-006"})).unwrap();
        let methods = &card["projection"]["finish"]["methods"];
        for method in ["viewport", "cpu_raster", "cpu_raytrace", "gpu_path"] {
            let expected = if matches!(method, "cpu_raytrace" | "gpu_path") { "available" } else { "unavailable" };
            assert_eq!(methods[method]["maps"]["status"], expected);
        }
        let check = |session: &mut Session, name: &str| session.execute("render.preflight", &json!({"setup":name})).unwrap()["finishes"].clone();
        let cpu = check(&mut reopened, "CPU");
        let gpu = check(&mut reopened, "GPU");
        let captured = recorder.last.lock().unwrap().clone().unwrap();
        assert!(captured.textures_ptr.is_some() && captured.has_transmission);
        let k = knob["ordinal"].as_u64().unwrap() as usize;
        let l = lens["ordinal"].as_u64().unwrap() as usize;
        assert_eq!(cpu["items"][k]["maps"].as_object().unwrap().len(), 4);
        for key in ["maps", "frame", "normal_strength"] {
            assert_eq!(cpu["items"][k][key], gpu["items"][k][key]);
        }
        for key in ["ior", "absorption_per_mm"] {
            assert_eq!(cpu["items"][l]["optics"][key], gpu["items"][l]["optics"][key]);
        }
        assert_eq!(check(&mut reopened, "CPU"), cpu);
        assert_eq!(reopened.doc, s.doc);
    }

    #[test]
    fn camera_only_restart_hits_capture_cache_and_mutations_invalidate_cleanly() {
        let recorder = Arc::new(RecordingGpu::default());
        let host = ImageHost::with_executor(recorder.clone()).unwrap();
        let mut s = Session::default();
        s.register_render_job_host(host).unwrap();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Part"})).unwrap();

        let nonce = SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let tex_path = TempFile(std::env::temp_dir().join(format!("solidcraft-cache-tex-{}-{nonce}.png", std::process::id())));
        let hdr_path = TempFile(std::env::temp_dir().join(format!("solidcraft-cache-hdr-{}-{nonce}.hdr", std::process::id())));
        std::fs::write(&tex_path.0, encode_rgb_png(1, 1, &[200, 50, 25])).unwrap();
        std::fs::write(&hdr_path.0, make_hdr(4, 2, [128, 64, 32, 130])).unwrap();

        let tex_str = tex_path.0.to_string_lossy().into_owned();
        let hdr_str = hdr_path.0.to_string_lossy().into_owned();

        let make_req = |yaw: f64, exposure: f64, filtering: bool, dielectrics: Value| {
            json!({
                "progressive": true,
                "texture_filtering": filtering,
                "settings": {
                    "width": 16,
                    "height": 16,
                    "exposure_ev": exposure,
                    "camera": solidcraft_viewport::Camera { yaw, pitch: 0.4, distance: 40.0, ..Default::default() }
                },
                "environment": {
                    "kind": "hdr",
                    "path": hdr_str,
                    "rotation_rad": yaw,
                    "intensity": 1.0 + exposure.abs()
                },
                "raytrace": {
                    "dielectrics": dielectrics,
                    "textures": [{
                        "body_index": 0,
                        "body_name": "Part",
                        "frame": { "origin": [0, 0, 0], "u": [10, 0, 0], "v": [0, 10, 0] },
                        "base_color_srgb": tex_str
                    }]
                }
            })
        };

        // 1. Cold capture
        let checked = s.scratch().execute("render.preflight", &make_req(0.2, 0.0, false, json!([]))).unwrap();
        let part = &checked["finishes"]["items"][0];
        assert_eq!(part["body_name"], "Part");
        assert_eq!(part["maps"]["base_color_srgb"]["sha256_bytes"].as_array().unwrap().len(), 32);
        assert!(part["optics"].is_null());
        assert!(!part.to_string().contains(tex_str.as_str()));
        let first = recorder.last.lock().unwrap().clone().unwrap();
        assert!(first.textures_ptr.is_some());
        assert!(first.hdr_ptr.is_some());
        assert!(!first.has_transmission);

        // 2. Camera + exposure + HDR rotation/intensity restart hits ProgressiveCaptureCache & HdrFileCache
        let hits_before = capture_cache_counters().progressive_hits.load(std::sync::atomic::Ordering::Relaxed);
        let hdr_hits_before = capture_cache_counters().hdr_file_hits.load(std::sync::atomic::Ordering::Relaxed);
        s.scratch().execute("render.preflight", &make_req(1.1, 1.5, false, json!([]))).unwrap();
        let second = recorder.last.lock().unwrap().clone().unwrap();
        assert_eq!(second.textures_ptr, first.textures_ptr, "RuntimeTextures Arc reused on camera-only restart");
        assert_eq!(second.hdr_ptr, first.hdr_ptr, "HdrSource bytes reused on camera/rotation restart");
        assert_eq!(second.env_sha, first.env_sha);
        assert_eq!(second.mesh_ptrs, first.mesh_ptrs);
        assert!(capture_cache_counters().progressive_hits.load(std::sync::atomic::Ordering::Relaxed) > hits_before);
        assert!(capture_cache_counters().hdr_file_hits.load(std::sync::atomic::Ordering::Relaxed) > hdr_hits_before);

        // 3. Changing texture_filtering invalidates cleanly
        s.scratch().execute("render.preflight", &make_req(1.1, 1.5, true, json!([]))).unwrap();
        let filtered = recorder.last.lock().unwrap().clone().unwrap();
        assert_ne!(filtered.textures_ptr, first.textures_ptr);
        assert_ne!(filtered.textures_digest, first.textures_digest);
        assert!(filtered.filtering);

        // 4. Overwriting external PNG file on disk (different length) invalidates texture capture
        std::fs::write(&tex_path.0, encode_rgb_png(2, 2, &[10, 200, 30].repeat(4))).unwrap();
        s.scratch().execute("render.preflight", &make_req(1.1, 1.5, false, json!([]))).unwrap();
        let updated_tex = recorder.last.lock().unwrap().clone().unwrap();
        assert_ne!(updated_tex.textures_ptr, first.textures_ptr);
        assert_ne!(updated_tex.textures_digest, first.textures_digest);

        // 5. Overwriting external HDR file on disk (different length) invalidates HDR cache
        std::fs::write(&hdr_path.0, make_hdr(8, 4, [64, 128, 200, 130])).unwrap();
        s.scratch().execute("render.preflight", &make_req(1.1, 1.5, false, json!([]))).unwrap();
        let updated_hdr = recorder.last.lock().unwrap().clone().unwrap();
        assert_ne!(updated_hdr.hdr_ptr, first.hdr_ptr);
        assert_ne!(updated_hdr.env_sha, first.env_sha);
        assert_eq!(updated_hdr.textures_ptr, updated_tex.textures_ptr, "HDR change does not invalidate texture capture");

        // 6. Scene appearance mutation invalidates BaseSceneCache & ProgressiveCaptureCache
        s.execute("appearance.assign", &json!({"bodies":["Part"],"color":"#0c2238"})).unwrap();
        s.scratch().execute("render.preflight", &make_req(1.1, 1.5, false, json!([]))).unwrap();
        let recolored = recorder.last.lock().unwrap().clone().unwrap();
        assert_ne!(recolored.textures_ptr, updated_tex.textures_ptr);
        assert_eq!(recolored.body_colors, vec![[12, 34, 56]]);

        // 7. Direct visibility mutation invalidates cleanly
        s.visibility.hidden_bodies.push("Part".into());
        let hidden_req = json!({
            "progressive": true,
            "settings": { "width": 16, "height": 16 }
        });
        s.scratch().execute("render.preflight", &hidden_req).unwrap();
        let hidden = recorder.last.lock().unwrap().clone().unwrap();
        assert!(hidden.mesh_ptrs.is_empty());

        // 8. Geometry mutation (adding a second body) invalidates cleanly
        s.visibility.hidden_bodies.clear();
        s.execute("solid.box", &json!({"length":4,"width":4,"height":4,"corner":[20,0,0],"body_name":"Extra"})).unwrap();
        s.scratch().execute("render.preflight", &make_req(1.1, 1.5, false, json!([]))).unwrap();
        let grown = recorder.last.lock().unwrap().clone().unwrap();
        assert_eq!(grown.mesh_ptrs.len(), 2);

        // 9. Dielectric override change invalidates cleanly
        let checked = s
            .scratch()
            .execute(
                "render.preflight",
                &json!({
                    "progressive": true,
                    "settings": { "width": 16, "height": 16 },
                    "raytrace": {
                        "dielectrics": [{
                            "body_index": 1,
                            "body_name": "Extra",
                            "ior": 1.5,
                            "absorption_per_mm": [0.0, 0.0, 0.0],
                            "boundary": "closed_box",
                            "thickness_mm": 0.0
                        }]
                    }
                }),
            )
            .unwrap();
        let extra = &checked["finishes"]["items"][1];
        assert_eq!(extra["body_name"], "Extra");
        assert_eq!(extra["optics"]["ior"], 1.5);
        assert_eq!(extra["maps"], json!({}));
        let dielectric = recorder.last.lock().unwrap().clone().unwrap();
        assert!(dielectric.has_transmission);
    }

    #[test]
    fn capture_caches_enforce_bounded_capacity() {
        let mut hdr_cache = HdrFileCache::default();
        let now = SystemTime::now();
        for idx in 0..8usize {
            let hdr = solidcraft_render::lighting::HdrSource::new(make_hdr(4, 2, [idx as u8, 64, 32, 130])).unwrap();
            hdr_cache.insert(format!("env-{idx}.hdr"), now, 100 + idx as u64, hdr);
        }
        assert_eq!(hdr_cache.entries.len(), MAX_HDR_FILE_CACHE_ENTRIES);
        assert!(hdr_cache.get("env-0.hdr", now, 100).is_none());
        assert!(hdr_cache.get("env-7.hdr", now, 107).is_some());

        let mut base_cache = VecDeque::new();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":2,"width":2,"height":2})).unwrap();
        let scene = crate::product_scene::extract(&s).unwrap();
        let base_key = SceneSourceKey::capture(&s).unwrap();
        for idx in 0..8u64 {
            let mut key = base_key.clone();
            key.revision = idx;
            while base_cache.len() >= MAX_BASE_SCENE_CACHE_ENTRIES {
                base_cache.pop_front();
            }
            base_cache.push_back(BaseSceneEntry { key, scene: scene.clone() });
        }
        assert_eq!(base_cache.len(), MAX_BASE_SCENE_CACHE_ENTRIES);

        let mut prog_cache = ProgressiveCaptureCache::default();
        for idx in 0..8u64 {
            let mut key = base_key.clone();
            key.revision = idx;
            let pkey = ProgressiveSceneKey {
                base: key,
                progressive: true,
                texture_filtering: false,
                saved_surfaces: None,
                saved_optics: None,
                coats: Default::default(),
                saved_aging: Default::default(),
                stage: Default::default(),
                raytrace_json: None,
                render_ptr: idx as usize,
                texture_resources: Default::default(),
                screen_pictures: Vec::new(),
            };
            prog_cache.insert(ProgressiveCaptureEntry {
                key: pkey,
                pre_stage_bounds: scene.bounds,
                scene: scene.clone(),
                aging: Default::default(),
                textures: None,
                texture_bytes: 1024,
                external_texture_stamps: Vec::new(),
            });
        }
        assert_eq!(prog_cache.entries.len(), MAX_PROGRESSIVE_CACHE_ENTRIES);
        assert_eq!(prog_cache.total_texture_bytes, MAX_PROGRESSIVE_CACHE_ENTRIES as u64 * 1024);
    }
}

#[cfg(test)]
mod tiled_final_profile_tests {
    use super::requests_progressive_frames;
    use solidcraft_render::{EXPERIMENTAL_WAVEFRONT_V2_ID, ExecutorId, RenderMode};

    #[test]
    fn only_explicit_penumbra_final_can_use_a_final_only_profile() {
        let mut executor = solidcraft_render::builtin_backend().executors.remove(0);
        executor.id = ExecutorId::new(EXPERIMENTAL_WAVEFRONT_V2_ID).unwrap();
        let mut profile = executor.profiles[0].clone();
        profile.mode = RenderMode::Final;
        executor.profiles = vec![profile.clone()];
        assert!(!requests_progressive_frames(true, RenderMode::Final, &[executor.clone()]));
        assert!(requests_progressive_frames(true, RenderMode::Preview, &[executor.clone()]));
        assert!(requests_progressive_frames(false, RenderMode::Final, &[executor.clone()]));
        assert!(requests_progressive_frames(true, RenderMode::Final, &[]));
        profile.mode = RenderMode::Preview;
        executor.profiles.push(profile);
        assert!(requests_progressive_frames(true, RenderMode::Final, &[executor.clone()]));
        executor.profiles.remove(1);
        executor.id = ExecutorId::new("other-engine").unwrap();
        assert!(requests_progressive_frames(true, RenderMode::Final, &[executor]));
    }
}
