//! Explicit native final-render path; the existing interactive job remains unchanged.
use super::*;
use super::tile_capture::TileCaptureAudit;
use solidcraft_render::job::ExecutionIdentity;

/// Explicit qualification for a polished closed glass mesh and one opaque
/// box. Unique frozen names resolve the current capture's occurrence IDs.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct CurvedContactPair {
    pub glass_name: String,
    pub support_name: String,
    pub conductor: RoughBondConductor,
}

impl CurvedContactPair {
    fn resolve(&self, scene: &ProductScene) -> Result<(usize, usize)> {
        let find = |name: &str| {
            let mut candidates = scene.meshes.iter().enumerate().filter(|(_, b)| b.name == name);
            let found = candidates.next().ok_or_else(|| scene_error("Penumbra curved contact target is missing"))?;
            if candidates.next().is_some() {
                return Err(scene_error("Penumbra curved contact target name is ambiguous"));
            }
            Ok(found)
        };
        Ok((find(&self.glass_name)?.0, find(&self.support_name)?.0))
    }

    fn validate_finish_scope(&self, scene: &ProductScene, request: &ImageRequest, options: JobOptions) -> Result<()> {
        let (owner, support) = self.resolve(scene)?;
        if options.metal_energy_compensation || request.textures.as_ref().is_some_and(|maps| {
            maps.bindings().iter().any(|binding| [owner,support].contains(&binding.body_index))
        }) || options.aging.iter().any(|layer| {
            layer.active() && layer.target.is_none_or(|target| {
                [owner,support].contains(&(target.body_index as usize))
            })
        }) {
            return Err(invalid("Penumbra curved contact requires an unmapped homogeneous bulk finish on the nominated pair"));
        }
        Ok(())
    }

    fn certify(
        &self, scene: &ProductScene, geometry: &[Triangle], glass: &mut [OpticalVolume],
        origin: Vec3, cancel: &CancelToken,
    ) -> Result<(usize, usize)> {
        let (owner, support) = self.resolve(scene)?;
        let body = &scene.meshes[support];
        if owner == support || body.transmission.is_some() || !body.faces.is_empty() {
            return Err(scene_error("Penumbra curved contact needs a distinct support with one homogeneous bulk finish"));
        }
        let finish = body.surface.ok_or_else(|| scene_error("Penumbra curved contact support needs an authored bulk finish"))?;
        self.conductor.accepts_bulk_finish(finish)?;
        if glass.iter().any(|g| (g.straight_shadow && !g.physical_area_shadow) || g.finite_slab) {
            return Err(scene_error("Penumbra curved contact does not accept a slab or straight-shadow glass approximation"));
        }
        let shell = glass.iter_mut().find(|g| g.body == owner && g.mesh)
            .ok_or_else(|| scene_error("Penumbra curved contact requires a certified closed glass mesh"))?;
        let occurrence = u32::try_from(support + 1).map_err(|_| scene_error("invalid curved-contact occurrence"))?;
        let vertices: Vec<_> = geometry.iter().filter(|t|t.occurrence==occurrence).take(13).map(|t|t.vertices).collect();
        let bounds = body.mesh.bounds();
        let lo = bounded(bounds.min - origin)?;
        let hi = bounded(bounds.max - origin)?;
        retained_separation::transverse_box_evidence(
            geometry.iter().filter(|t| t.occurrence as usize == owner + 1).map(|t|t.vertices),
            &vertices, shell.eye, lo, hi, cancel,
        )?;
        shell.curved_opaque_occurrence = Some(occurrence);
        shell.rough_bond_material = Some(self.conductor);
        Ok((owner, support))
    }
}


#[derive(Default)]
enum TiledOptics {
    #[default]
    Existing,
    Resilient,
    RectangularPaths { contact: Option<CurvedContactPair> },
    DeltaMeshWitness { receivers: Vec<String>, shells: Option<Vec<String>>, contact: Option<CurvedContactPair>, scout: Option<Vec3>, distinct: bool },
}
impl TiledOptics {
    fn contact(&self) -> Option<&CurvedContactPair> {
        match self {
            Self::Existing | Self::Resilient => None,
            Self::RectangularPaths { contact } | Self::DeltaMeshWitness { contact, .. } => contact.as_ref(),
        }
    }

    fn prepare_lighting(&self, scene: &ProductScene, glass: &mut [OpticalVolume], studio: &Studio, sun_rgb: V3, origin: Vec3, cancel: &CancelToken) -> Result<Vec<u32>> {
        match self {
            Self::Existing => Ok(Vec::new()),
            Self::Resilient => {
                if !studio.lights.is_empty() || sun_rgb == [0.; 3] {
                    // Preserve authored intent in the document. Straight
                    // shadows cannot estimate refracted finite-light paths:
                    // use ordinary opaque visibility and keep BSDF transport.
                    for g in glass.iter_mut().filter(|g| g.straight_shadow) {
                        g.physical_area_shadow = true;
                    }
                }
                Ok(Vec::new())
            }
            Self::RectangularPaths { .. } => select_rectangular_transport(glass, studio, sun_rgb).map(|()| Vec::new()),
            Self::DeltaMeshWitness { receivers, shells, scout, distinct, .. } => {
                let active = delta_shell_mask(scene, glass, shells.as_deref())?;
                let sources = studio.lights.iter().filter(|l| matches!(l, Light::Punctual { .. })).count();
                let has_panel = studio.lights.iter().any(|l| matches!(l, Light::Rectangle { .. }));
                if glass.iter().any(|shell| !shell.mesh || !shell.straight_shadow || shell.alpha != 0.0 ||
                    shell.indices[0] != shell.indices[2] || shell.finite_slab) ||
                    (!has_panel && studio.environment!=[0.;3]) || sun_rgb!=[0.;3] ||
                    !(1..=solidcraft_render::job::MAX_PUNCTUAL_LIGHTS).contains(&sources) ||
                    studio.lights.len() > core::LIGHT_CAP ||
                    studio.lights.iter().any(|l| matches!(l, Light::Punctual { position, .. }
                        if glass.iter().any(|shell| position[2] <= shell.hi[2]+0.01)))
                {
                    return Err(invalid("Penumbra delta witness requires polished nondispersive glass and one to eight point/spot lights above it; bounded rectangles can use ordinary transport"));
                }
                let base_z = glass.iter().map(|shell| shell.lo[2]).fold(f32::INFINITY, f32::min);
                let receiver_ids = resolve_delta_receivers(scene, receivers, studio, base_z, origin, cancel)?;
                if let Some(scout) = scout {
                    let [shell] = glass else { return Err(invalid("explicit delta scout aim requires one shell")); };
                    let local=bounded(*scout-origin)?;
                    if (0..3).any(|axis| local[axis]<shell.lo[axis]-0.001 || local[axis]>shell.hi[axis]+0.001) {
                        return Err(scene_error("Penumbra delta scout is outside the optical envelope"));
                    }
                    shell.delta_witness_aim=Some(local);
                }
                for (i, shell) in glass.iter_mut().enumerate() {
                    // Preserve all BVH occluders, without legacy straight-shadow attenuation.
                    shell.physical_area_shadow = true;
                    shell.delta_witness_active = active & (1 << i) != 0;
                    shell.delta_witness_distinct = *distinct && shell.delta_witness_active;
                }
                Ok(receiver_ids)
            }
        }
    }
}

fn delta_shell_mask(scene: &ProductScene, glass: &[OpticalVolume], names: Option<&[String]>) -> Result<u32> {
    let Some(names) = names else {
        return if glass.len() == 1 { Ok(1) } else { Err(invalid("Penumbra delta witness requires one glass mesh")) };
    };
    if !(1..=MAX_DELTA_SHELLS).contains(&glass.len()) || names.is_empty() || names.len() > glass.len() {
        return Err(invalid("Penumbra requires one or two explicitly nominated delta meshes"));
    }
    let mut mask = 0;
    for name in names {
        let mut occurrences = scene.meshes.iter().enumerate().filter(|(_, body)| &body.name == name);
        let body = occurrences.next().ok_or_else(|| scene_error("Penumbra nominated delta mesh is missing"))?.0;
        let slot = glass.iter().position(|shell| shell.body == body)
            .ok_or_else(|| scene_error("Penumbra nominated delta mesh is not glass"))?;
        let bit = 1 << slot;
        if occurrences.next().is_some() || mask & bit != 0 {
            return Err(scene_error("Penumbra nominated delta mesh names must be unique"));
        }
        mask |= bit;
    }
    Ok(mask)
}

const MAX_DELTA_RECEIVERS: usize = 64;
const MAX_DELTA_RECEIVER_FACETS: usize = 16_384;

fn resolve_delta_receivers(
    scene: &ProductScene, receivers: &[String], studio: &Studio, shell_base_z: f32, origin: Vec3, cancel: &CancelToken,
) -> Result<Vec<u32>> {
    if receivers.is_empty() || receivers.len() > MAX_DELTA_RECEIVERS {
        return Err(invalid("Penumbra delta witness needs one to 64 matte receivers"));
    }
    let mut ids = Vec::with_capacity(receivers.len());
    let mut facets = 0usize;
    for name in receivers {
        cancel.check()?;
        let mut selected = scene.meshes.iter().enumerate().filter(|(_,body)| &body.name == name);
        let (i, body) = selected.next().ok_or_else(|| scene_error("Penumbra delta witness receiver is missing"))?;
        let id = u32::try_from(i+1).map_err(|_| scene_error("invalid delta receiver identity"))?;
        let bounds = body.mesh.bounds();
        let receiver_top = bounded(bounds.max-origin)?[2];
        facets = facets.saturating_add(body.mesh.triangles.len());
        if selected.next().is_some() || ids.contains(&id) || !body.faces.is_empty()
            || body.transmission.is_some() || body.surface.is_some() || body.opacity != 1.0
            || body.mesh.triangles.is_empty() || facets > MAX_DELTA_RECEIVER_FACETS
            || receiver_top >= shell_base_z-0.01
        {
            return Err(scene_error("Penumbra delta receivers must be unique bounded matte meshes below the glass"));
        }
        if studio.lights.iter().any(|light| matches!(light, Light::Punctual { position, minimum_sq, .. }
            if (position[2]-receiver_top).powi(2) <= *minimum_sq)) {
            return Err(scene_error("Penumbra delta witness receiver lies within the light minimum-distance bound"));
        }
        // Actual facet normals are computed on the GPU; no implicit +Z
        // normal or assumption that a receiver is one planar quad.
        ids.push(id);
    }
    ids.sort_unstable();
    Ok(ids)
}

const DEFAULT_TILE: [u32; 2] = [256, 128];

/// A bounded output raster and an integer supersampling grid. Tile sizes are in
/// output pixels, ensuring that every reconstruction footprint stays in one tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilmPlan {
    output: [u32; 2],
    scale: u32,
    tile: [u32; 2],
    raw_device_geometry_budget: bool,
}
impl FilmPlan {
    pub fn new(width: u32, height: u32, scale: u32) -> Result<Self> {
        Self::with_tile(width, height, scale, DEFAULT_TILE)
    }

    pub fn with_tile(width: u32, height: u32, scale: u32, tile: [u32; 2]) -> Result<Self> {
        solidcraft_render::job::linear_exr::encoded_limit(width, height)?;
        if !matches!(scale, 1 | 2) || tile.contains(&0) {
            return Err(invalid(
                "Penumbra film needs supersampling 1 or 2 and a nonempty tile",
            ));
        }
        let tile = [tile[0].min(width), tile[1].min(height)];
        let sampled = tile.map(|side| u64::from(side) * u64::from(scale));
        if sampled.iter().any(|side| *side > LIMITS.max_dimension)
            || sampled[0] * sampled[1] > BENCHMARK_MAX_PIXELS
        {
            return Err(JobError::new(
                ErrorCode::LimitExceeded,
                "Penumbra film tile exceeds its native scratch envelope",
            ));
        }
        Ok(Self {
            output: [width, height],
            scale,
            tile,
            raw_device_geometry_budget: false,
        })
    }

    /// Opt in to adapter-derived geometry bounds for Tiled Final raw scanlines.
    /// This does not bypass host memory, per-binding, optical or tile checks
    /// and is not accepted by the ordinary scanline API.
    #[doc(hidden)]
    pub fn with_tiled_device_geometry_budget(mut self) -> Self {
        self.raw_device_geometry_budget = true;
        self
    }

    fn scanline_geometry_budget(self, workload: Workload) -> Result<GeometryBudget> {
        if self.raw_device_geometry_budget {
            if workload != Workload::TiledFinal {
                return Err(invalid("device-derived geometry budget requires Tiled Final raw scanlines"));
            }
            Ok(GeometryBudget::Device)
        } else {
            Ok(GeometryBudget::Fixed)
        }
    }

    pub fn output_size(self) -> [u32; 2] {
        self.output
    }
    pub fn sampled_size(self) -> [u32; 2] {
        self.output.map(|side| side * self.scale)
    }
    pub fn tile_count(self) -> u32 {
        self.output[0].div_ceil(self.tile[0]) * self.output[1].div_ceil(self.tile[1])
    }
    pub fn sampled_tile_size(self) -> [u32; 2] {
        self.tile.map(|side| side * self.scale)
    }
    pub fn scanline_band_bytes(self) -> u64 {
        u64::from(self.output[0]) * u64::from(self.tile[1]) * 16
    }
}

/// Trace a still and deliver ordered, coverage-premultiplied scene-linear RGBA32
/// rows. No tone mapping, denoising, interpolation, or silent feature fallback.
/// The callback owns publication policy: discard its sink on any error.
/// Device, geometry, texture storage and pipelines are prepared once per still.
pub fn render_linear_scanlines(
    scene: &ProductScene,
    request: &ImageRequest,
    options: JobOptions,
    plan: FilmPlan,
    cancel: &CancelToken,
    row: impl FnMut(u32, &[[f32; 4]]) -> Result<()>,
) -> Result<()> {
    render_scanlines(scene, request, options, plan, Workload::Standard, cancel, row)
}

/// Advanced native Tiled Final raw-only streaming. The caller owns an
/// unpublished sink and must discard it if an error or cancellation occurs.
/// No full-frame RGBA, PNG or EXR vector is retained by this producer. The
/// ordinary ImageHost, GPU binding limits and optical validation are unchanged.
/// To opt in to adapter-derived geometry bounds, use
/// `FilmPlan::with_tiled_device_geometry_budget`.
#[doc(hidden)]
pub fn render_tiled_linear_scanlines(
    scene: &ProductScene,
    request: &ImageRequest,
    options: JobOptions,
    plan: FilmPlan,
    cancel: &CancelToken,
    row: impl FnMut(u32, &[[f32; 4]]) -> Result<()>,
) -> Result<()> {
    render_scanlines(scene, request, options, plan, Workload::TiledFinal, cancel, row)
}

fn render_scanlines(
    scene: &ProductScene,
    request: &ImageRequest,
    mut options: JobOptions,
    plan: FilmPlan,
    workload: Workload,
    cancel: &CancelToken,
    mut row: impl FnMut(u32, &[[f32; 4]]) -> Result<()>,
) -> Result<()> {
    cancel.check()?;
    let geometry_budget = plan.scanline_geometry_budget(workload)?;
    if [request.width, request.height] != plan.output || options.supersampling != plan.scale {
        return Err(invalid(
            "Penumbra film plan differs from output or supersampling request",
        ));
    }
    // Supersampling is addressed by the global sampled raster, not applied again to individual tiles.
    options.supersampling = 1;
    let [tw, th] = plan.sampled_tile_size();
    let mut tile_request = request.clone();
    tile_request.width = tw;
    tile_request.height = th;
    check_request(&tile_request, options)?;
    let gpu = Arc::new(if workload == Workload::TiledFinal {
        Device::open_tiled_final()
    } else {
        Device::open_normal()
    }.map_err(device_error)?);
    let executor = Executor {
        gpu,
        caustic: None,
        workload,
        brush: Vec::new(),
        layout: None,
    };
    let (mut run, studio, sun, rgb, glass) = prepare_run(
        &executor,
        scene,
        request,
        &tile_request,
        options,
        plan,
        workload == Workload::TiledFinal,
        cancel,
        request.camera.target,
        geometry_budget,
        false,
    )?;
    let [fw, fh] = plan.sampled_size();
    let [width, height] = plan.output;
    let [tile_w, tile_h] = plan.tile;
    let scale = plan.scale;
    let mut band = Vec::new();
    let capacity = (width * tile_h) as usize;
    band.try_reserve_exact(capacity)
        .map_err(|e| JobError::new(ErrorCode::AllocationFailed, e.to_string()))?;
    band.resize(capacity, [0.0; 4]);

    for y in (0..height).step_by(tile_h as usize) {
        let h = tile_h.min(height - y);
        for x in (0..width).step_by(tile_w as usize) {
            cancel.check()?;
            let w = tile_w.min(width - x);
            let sw = w * scale;
            let sh = h * scale;
            if x != 0 || y != 0 {
                tile_request.width = sw;
                tile_request.height = sh;
                let camera = camera_window(
                    &tile_request,
                    options,
                    &studio,
                    sun,
                    rgb,
                    &glass,
                    [fw, fh, x * scale, y * scale],
                )?;
                run.reset_tile(&camera, sw * sh).map_err(device_error)?;
            }
            for _ in 0..options.samples {
                cancel.check()?;
                run.pass().map_err(device_error)?;
            }
            cancel.check()?;
            let raw = run.snapshot_in_tile(x, y, w, scale).map_err(device_error)?;
            merge_tile(plan, x, w, h, &raw, &mut band);
        }
        for j in 0..h {
            cancel.check()?;
            let start = (j * width) as usize;
            row(y + j, &band[start..start + width as usize])?;
        }
    }
    cancel.check()
}

// Immutable CPU inputs; ImageHost may move these under its existing work
// reservation into the registered execution stage. Raw-only callers prepare
// and consume them in the same scope as before.
struct FilmTraceInputs {
    origin: Vec3,
    studio: Studio,
    sun: V3,
    rgb: V3,
    glass: Vec<OpticalVolume>,
    geometry: Vec<Triangle>,
    lights: Vec<u8>,
    camera: Vec<u8>,
    environment: Option<Vec<u8>>,
}

fn prepare_trace_inputs(
    executor: &Executor,
    scene: &ProductScene,
    request: &ImageRequest,
    tile_request: &ImageRequest,
    options: JobOptions,
    plan: FilmPlan,
    raw_only: bool,
    cancel: &CancelToken,
    origin: Vec3,
    geometry_budget: GeometryBudget,
    layered_metallic: bool,
    optics: &TiledOptics,
    opaque_packing_loss: &mut bool,
) -> Result<FilmTraceInputs> {
    let limits = executor.admit_at_with_geometry(scene, tile_request, options, origin, geometry_budget)?;
    if raw_only {
        // Keep the conservative base tile's encoded allowance. Only a
        // reusable scanline band and encoder row are added; no full film.
        let extra = plan.scanline_band_bytes() + u64::from(request.width) * 16 + 4096;
        if limits.estimated_total_bytes > TILED_WORK_LIMIT.saturating_sub(extra) {
            return Err(JobError::new(ErrorCode::LimitExceeded,
                "Penumbra raw tiled stream exceeds its working memory envelope"));
        }
    }
    if let Some(maps) = request.textures.as_deref() {
        textured::certify_dielectric_metallic(maps, scene, cancel)?;
    }
    let (studio, sun, rgb) = benchmark_lighting(
        image_lighting_options(options, request),
        origin,
        &executor.gpu,
    )?;
    let mut glass = optical_volumes_at(scene, tile_request, options, executor.workload, origin)?;
    let delta_receivers = optics.prepare_lighting(scene, &mut glass, &studio, rgb, origin, cancel)?;
    let curved_contact = optics.contact();
    let mut geometry = lower_scene_profile_finish(
        scene,
        origin,
        limits.triangles as usize,
        options.metal_energy_compensation,
        &mut glass,
        cancel,
        executor.workload.recover_opaque_triangle(),
        layered_metallic,
        opaque_packing_loss,
    )?;
    if !delta_receivers.is_empty() {
        for chunk in geometry.chunks_mut(1024) {
            cancel.check()?;
            for t in chunk {
                if delta_receivers.binary_search(&t.occurrence).is_ok() { t.receiver = core::ReceiverTag::Delta; }
            }
        }
    }
    if executor.workload.exact_mesh_separation() && glass.iter().any(|g| g.mesh) {
        let certified = curved_contact.map(|contact| contact.certify(scene, &geometry, &mut glass, origin, cancel)).transpose()?;
        if matches!(optics, TiledOptics::Resilient) {
            let fallback = retained_separation::surface_fallbacks(&geometry, &glass, scene.meshes.len(), cancel)?;
            for chunk in geometry.chunks_mut(1024) {
                cancel.check()?;
                for tri in chunk {
                    if fallback[tri.occurrence as usize - 1] {
                        // Thin-sheet closure belongs to packed render data.
                        // Stable project IDs, geometry and material remain intact.
                        tri.brush[0] = -1.0;
                    }
                }
            }
            glass.retain(|shell| !fallback[shell.body]);
        } else {
            retained_separation::validate(&geometry, &glass, scene.meshes.len(), certified, cancel)?;
        }
    } else if curved_contact.is_some() {
        return Err(scene_error("Penumbra curved contact requires a closed glass mesh"));
    }
    let lights = core::pack_lights(Some(&studio)).map_err(|e| invalid(e.to_string()))?;
    let [fw, fh] = plan.sampled_size();
    let mut camera = camera_window_at(
        tile_request,
        options,
        &studio,
        sun,
        rgb,
        &glass,
        [fw, fh, 0, 0],
        origin,
    )?;
    if matches!(optics, TiledOptics::Resilient) {
        let start = super::CAMERA_OPTICAL_FEATURES_OFFSET;
        let feature = &mut camera[start..start + 4];
        let flags = u32::from_le_bytes(feature.try_into().expect("camera feature word"));
        feature.copy_from_slice(&(flags | super::OPTICAL_RESILIENT_BIT).to_le_bytes());
    }
    cancel.check()?;
    let environment = request
        .environment
        .as_deref()
        .map(|source| hdr_environment::pack(source, cancel))
        .transpose()?;
    cancel.check()?;
    Ok(FilmTraceInputs {
        origin,
        studio,
        sun,
        rgb,
        glass,
        geometry,
        lights,
        camera,
        environment,
    })
}

fn prepare_run(
    executor: &Executor,
    scene: &ProductScene,
    request: &ImageRequest,
    tile_request: &ImageRequest,
    options: JobOptions,
    plan: FilmPlan,
    raw_only: bool,
    cancel: &CancelToken,
    origin: Vec3,
    geometry_budget: GeometryBudget,
    layered_metallic: bool,
) -> Result<(Run, Studio, V3, V3, Vec<OpticalVolume>)> {
    let inputs = prepare_trace_inputs(
        executor, scene, request, tile_request, options, plan, raw_only, cancel,
        origin, geometry_budget, layered_metallic, &TiledOptics::Existing, &mut false,
    )?;
    run_from_inputs(executor, scene.meshes.len(), request, options, plan, cancel, inputs, None)
}

fn run_from_inputs(
    executor: &Executor,
    mesh_count: usize,
    request: &ImageRequest,
    options: JobOptions,
    plan: FilmPlan,
    cancel: &CancelToken,
    inputs: FilmTraceInputs,
    capture: Option<(TileCaptureAudit, ExecutionIdentity)>,
) -> Result<(Run, Studio, V3, V3, Vec<OpticalVolume>)> {
    let [tw, th] = plan.sampled_tile_size();
    let FilmTraceInputs { origin, studio, sun, rgb, glass, geometry, lights, camera, environment } = inputs;
    let textures = request
        .textures
        .as_deref()
        .map(|maps| {
            textured::pack(
                &executor.gpu,
                maps,
                mesh_count,
                origin,
                cancel,
                executor.workload.atlas_for(maps),
            )
        })
        .transpose()?;
    cancel.check()?;
    let run = Run::new(
        executor.gpu.clone(),
        camera,
        lights,
        None,
        geometry,
        tw * th,
        options.max_depth,
        None,
        textures,
        None,
        options.aging.active(),
        environment,
        capture,
    )
    .map_err(device_error)?;
    Ok((run, studio, sun, rgb, glass))
}

// Tiled Final is opt-in. The shared native memory ledger, the local
// working/encode estimate and each negotiated GPU binding still apply.
pub(super) const TILED_WORK_LIMIT: u64 = 2048 << 20;
pub(super) const TILED_GEOMETRY_TRIANGLES: u64 = 1_250_000;
const _: () = assert!(super::LIMITS.max_dimension <= 8192);

/// Route a native image job to bounded film tiles without changing the
/// registered interactive executor or the document's renderer selection.
#[doc(hidden)]
pub fn tiled_final_host() -> Result<ImageHost> {
    configured_tiled_host(None, GeometryBudget::Fixed, false, None, TiledOptics::Resilient)
}

/// Physical-reference host: fail if any retained contact lacks a certificate.
#[doc(hidden)]
pub fn tiled_final_strict_host() -> Result<ImageHost> {
    tiled_final_host_from(None, GeometryBudget::Fixed, false)
}

/// Opt-in host for a caller-provided immutable world origin. Use the same
/// origin for every frame in a sequence. It does not repair thin triangles,
/// move geometry or turn an optical refusal into a successful job.
#[doc(hidden)]
pub fn tiled_final_host_with_fixed_origin(origin: Vec3) -> Result<ImageHost> {
    if [origin.x, origin.y, origin.z]
        .into_iter()
        .any(|v| !v.is_finite())
    {
        return Err(invalid("Penumbra fixed origin must be finite"));
    }
    tiled_final_host_from(Some(origin), GeometryBudget::Fixed, false)
}

/// Qualification only: derive the dense geometry admission ceilings from
/// the selected adapter and bounded working memory instead of a fixed
/// triangle count. All ordinary film, geometry and material gates apply.
#[doc(hidden)]
pub fn tiled_final_host_with_device_geometry_budget() -> Result<ImageHost> {
    tiled_final_host_from(None, GeometryBudget::Device, false)
}

/// Qualification only: native scalar metallic mixtures under one optional
/// isotropic clearcoat. Texture, aging, flakes and compensation are not
/// qualified with this host. Existing Final and legacy admission are unchanged.
#[doc(hidden)]
pub fn tiled_final_host_with_layered_metallic() -> Result<ImageHost> {
    tiled_final_host_from(None, GeometryBudget::Device, true)
}

/// Native qualification only. No optical gate is skipped, and this host does
/// not submit or consume deferred contact replies. The observer retains just
/// the latest synchronized compute pass, not image buffers or private inputs.
#[doc(hidden)]
pub fn tiled_final_host_with_dispatch_audit() -> Result<(ImageHost, TileCaptureAudit)> {
    let audit = TileCaptureAudit::default();
    let host = configured_tiled_host(None, GeometryBudget::Fixed, false, Some(audit.clone()), TiledOptics::Existing)?;
    Ok((host, audit))
}

fn tiled_final_host_from(origin: Option<Vec3>, geometry_budget: GeometryBudget, layered_metallic: bool) -> Result<ImageHost> {
    configured_tiled_host(origin, geometry_budget, layered_metallic, None, TiledOptics::Existing)
}

/// Opt-in registered producer for the narrow curved mesh / certified box
/// contact. All non-nominated optical pairs and authored lighting are still
/// checked by the ordinary tiled gates.
#[doc(hidden)]
pub fn tiled_final_host_with_curved_contact(contact: CurvedContactPair) -> Result<ImageHost> {
    configured_tiled_host(None, GeometryBudget::Fixed, false, None, TiledOptics::RectangularPaths { contact: Some(contact) })
}

/// Opt-in finite rectangle transport for authored mesh-glass shadow intent.
/// No straight-ray attenuation masquerades as a refracted connection.
#[doc(hidden)]
pub fn tiled_final_host_with_rectangular_glass() -> Result<ImageHost> {
    configured_tiled_host(None, GeometryBudget::Fixed, false, None, TiledOptics::RectangularPaths { contact: None })
}

/// Native point/spot witness for one nominated matte receiver through a
/// polished mesh. It measures the first verified contributing branch per
/// punctual light found by a bounded search. Rectangles, when present,
/// keep their standard transport. This is not the default renderer.
#[doc(hidden)]
pub fn tiled_delta_mesh_witness_host(receiver: String, contact: Option<CurvedContactPair>, scout: Option<Vec3>) -> Result<ImageHost> {
    tiled_delta_mesh_receivers_host(vec![receiver], contact, scout)
}

/// Opt-in all-in-one witness for multiple bounded matte receivers.
/// Other opaque objects still participate in visibility.
#[doc(hidden)]
pub fn tiled_delta_mesh_receivers_host(receivers: Vec<String>, contact: Option<CurvedContactPair>, scout: Option<Vec3>) -> Result<ImageHost> {
    configured_tiled_host(None, GeometryBudget::Fixed, false, None, TiledOptics::DeltaMeshWitness { receivers, shells: None, contact, scout, distinct: false })
}

/// Bounded audit of up to two discovered strict-interior facet pairs per
/// receiver, source and shell. A third recognized pair invalidates the film.
/// Exhausting the seeds does not certify geometric completeness.
#[doc(hidden)]
pub fn tiled_delta_mesh_distinct_host(receivers: Vec<String>, contact: Option<CurvedContactPair>, scout: Option<Vec3>) -> Result<ImageHost> {
    configured_tiled_host(None, GeometryBudget::Fixed, false, None,
        TiledOptics::DeltaMeshWitness { receivers, shells: None, contact, scout, distinct: true })
}

/// Opt-in paths through one of two explicitly named, separated mesh shells.
/// No multi-shell chain, ambiguous contact, or full root enumeration is implied.
#[doc(hidden)]
pub fn tiled_delta_mesh_shells_host(receivers: Vec<String>, shells: Vec<String>) -> Result<ImageHost> {
    configured_tiled_host(None, GeometryBudget::Fixed, false, None,
        TiledOptics::DeltaMeshWitness { receivers, shells: Some(shells), contact: None, scout: None, distinct: false })
}

fn select_rectangular_transport(glass: &mut [OpticalVolume], studio: &Studio, sun_rgb: V3) -> Result<()> {
    if !glass.iter().any(|g| g.straight_shadow) || studio.lights.is_empty() {
        return Ok(());
    }
    let punctual = studio.lights.iter().filter(|l| matches!(l, Light::Punctual {..})).count();
    if punctual != 0 || sun_rgb.iter().any(|&v| v > 0.0) {
        return Err(scene_error(format!(
            "Penumbra physical glass lighting cannot connect delta emitters through dielectric boundaries ({punctual} point/spot, {} directional); finite rectangles use transported paths",
            u32::from(sun_rgb.iter().any(|&v| v > 0.0)),
        )));
    }
    // Ordinary opaque NEE sees a glass boundary as blocked; those sampled
    // straight segments receive no refracted energy. The independent BSDF
    // continuation sees the rectangle after traversing the actual refractive
    // boundaries, without duplicate direct-light contribution.
    for g in glass.iter_mut().filter(|g| g.straight_shadow) {
        g.physical_area_shadow = true;
    }
    Ok(())
}

fn configured_tiled_host(origin: Option<Vec3>, geometry_budget: GeometryBudget, layered_metallic: bool,
    capture_audit: Option<TileCaptureAudit>, optics: TiledOptics) -> Result<ImageHost> {
    let gpu = Arc::new(Device::open_tiled_final().map_err(device_error)?);
    let base = Executor {
        gpu,
        caustic: None,
        workload: Workload::TiledFinal,
        brush: Vec::new(),
        layout: None,
    };
    ImageHost::with_executor(Arc::new(TiledExecutor { base, origin, geometry_budget, layered_metallic, capture_audit, optics }))
}
struct TiledExecutor {
    base: Executor,
    origin: Option<Vec3>,
    geometry_budget: GeometryBudget,
    layered_metallic: bool,
    capture_audit: Option<TileCaptureAudit>,
    optics: TiledOptics,
}
impl TiledExecutor {
    fn trace_origin(&self, request: &ImageRequest) -> Vec3 {
        self.origin.unwrap_or(request.camera.target)
    }

    fn prepare_in_certified_frame(
        &self, scene: &ProductScene, request: &ImageRequest, tile: &ImageRequest,
        options: JobOptions, plan: FilmPlan, cancel: &CancelToken,
    ) -> Result<FilmTraceInputs> {
        let preferred = self.trace_origin(request);
        let attempt = |origin, loss: &mut bool| {
            prepare_trace_inputs(
                &self.base, scene, request, tile, options, plan, false, cancel,
                origin, self.geometry_budget, self.layered_metallic, &self.optics, loss,
            )
        };
        let mut loss = false;
        match attempt(preferred, &mut loss) {
            Err(_) if loss && preferred != Vec3::ZERO && self.origin.is_none()
                && matches!(self.optics, TiledOptics::Existing | TiledOptics::Resilient) => {
                // Both attempts run the full validator and are sequential:
                // the rejected packing never overlaps the replacement lease.
                // All world inputs, including camera, textures and lighting,
                // bind to the one selected frame. Fixed-origin captures never retry.
                cancel.check()?;
                attempt(Vec3::ZERO, &mut false)
            }
            result => result,
        }
    }

    fn layout(
        &self,
        request: &ImageRequest,
        mut options: JobOptions,
    ) -> Result<(FilmPlan, ImageRequest, JobOptions)> {
        options.validate()?;
        let scale = options.supersampling;
        let plan = if matches!(self.optics, TiledOptics::DeltaMeshWitness { .. }) {
            FilmPlan::with_tile(request.width, request.height, scale, [64 / scale, 16 / scale])?
        } else {
            FilmPlan::new(request.width, request.height, scale)?
        };
        options.supersampling = 1;
        let mut tile = request.clone();
        [tile.width, tile.height] = plan.sampled_tile_size();
        Ok((plan, tile, options))
    }
}
impl ImageExecutor for TiledExecutor {
    fn supports_aging(&self) -> bool {
        !self.layered_metallic
    }
    fn supports_supersampling(&self) -> bool {
        true
    }
    fn supports_linear_exr(&self) -> bool {
        true
    }
    fn supports_glass_models(&self) -> bool {
        !self.layered_metallic
    }
    fn memory_limit_bytes(&self) -> u64 {
        TILED_WORK_LIMIT
    }
    fn descriptor(&self) -> Result<ExecutorDescriptor> {
        let mut d = self.base.descriptor()?;
        d.limits = RenderLimits {
            max_dimension: 8192,
            max_pixels: solidcraft_render::job::MAX_OUTPUT_PIXELS,
            max_scratch_bytes: TILED_WORK_LIMIT,
        };
        d.profiles.retain(|p| p.mode == RenderMode::Final);
        for p in &mut d.profiles {
            p.features.retain(|f| {
                *f != RenderFeature::Progressive
                    && (!self.layered_metallic || *f != RenderFeature::Refraction)
            });
        }
        d.scratch = ScratchLayout {
            sample_scale: 1,
            sample_bytes_per_pixel: 0,
            output_bytes_per_pixel: 4,
            encoding_bytes_per_pixel: 8,
        };
        Ok(d)
    }
    fn admit(
        &self,
        scene: &ProductScene,
        request: &ImageRequest,
        options: JobOptions,
    ) -> Result<Admission> {
        let (plan, tile, options) = self.layout(request, options)?;
        if self.layered_metallic
            && (scene.has_transmission() || request.textures.is_some()
                || options.aging.active() || options.metal_energy_compensation)
        {
            return Err(invalid("Penumbra layered-metallic qualification is opaque-only and does not combine textures, aging or metal compensation"));
        }
        if matches!(self.optics,TiledOptics::DeltaMeshWitness { .. }) &&
            (request.textures.is_some() || request.environment.is_some() || options.aging.active() ||
             options.metal_energy_compensation || options.denoise) {
            return Err(invalid("Penumbra delta witness does not combine textures, HDRI, aging, metal compensation or denoising"));
        }
        if let Some(contact) = self.optics.contact() {
            contact.validate_finish_scope(scene, request, options)?;
        }
        let mut a = self
            .base
            .admit_at_with_geometry(scene, &tile, options, self.trace_origin(request), self.geometry_budget)?;
        let pixels = u64::from(request.width) * u64::from(request.height);
        let full_exr = if options.linear_exr {
            solidcraft_render::job::linear_exr::encoded_limit(request.width, request.height)?
        } else {
            0
        };
        a.encoded_limit = pixels * 8 + 65536;
        a.pixel_scratch_bytes += pixels * 4 + plan.scanline_band_bytes();
        if matches!(self.optics, TiledOptics::DeltaMeshWitness { .. })
            && self.base.gpu.supports_delta_light_cache() {
            a.pixel_scratch_bytes += super::core::DELTA_LIGHT_CACHE_BYTES;
        }
        a.preparation_bytes += u64::from(request.width) * 16 + 4096;
        a.estimated_total_bytes = a.geometry_bytes
            + a.pixel_scratch_bytes
            + a.preparation_bytes
            + a.encoded_limit
            + full_exr;
        if a.estimated_total_bytes > TILED_WORK_LIMIT {
            return Err(JobError::new(
                ErrorCode::LimitExceeded,
                "Penumbra tiled film exceeds its bounded encode and working memory",
            ));
        }
        Ok(a)
    }
    fn validate_prepared(
        &self,
        scene: &ProductScene,
        request: &ImageRequest,
        options: JobOptions,
        cancel: &CancelToken,
    ) -> Result<()> {
        self.prepare_executor_input(scene, request, options, cancel).map(drop)
    }
    fn prepare_executor_input(
        &self,
        scene: &ProductScene,
        request: &ImageRequest,
        options: JobOptions,
        cancel: &CancelToken,
    ) -> Result<Option<Box<dyn std::any::Any + Send>>> {
        let (plan, tile, options) = self.layout(request, options)?;
        self.admit(scene, request, options)?;
        // Exercise the same CPU preparation with the reserved work lease.
        // GPU texture resources and pipeline setup remain execution-only.
        let inputs = self.prepare_in_certified_frame(scene, request, &tile, options, plan, cancel)?;
        cancel.check()?;
        Ok(Some(Box::new(inputs)))
    }
    fn begin(
        &self,
        scene: ProductScene,
        request: ImageRequest,
        options: JobOptions,
        cancel: CancelToken,
    ) -> Result<Box<dyn ImageWork>> {
        self.begin_prepared(scene, request, options, cancel, None)
    }
    fn begin_prepared(
        &self,
        scene: ProductScene,
        request: ImageRequest,
        options: JobOptions,
        cancel: CancelToken,
        prepared: Option<Box<dyn std::any::Any + Send>>,
    ) -> Result<Box<dyn ImageWork>> {
        self.start_work(scene, request, options, cancel, prepared, None)
    }
    fn begin_registered(
        &self,
        scene: ProductScene,
        request: ImageRequest,
        options: JobOptions,
        cancel: CancelToken,
        prepared: Option<Box<dyn std::any::Any + Send>>,
        identity: ExecutionIdentity,
    ) -> Result<Box<dyn ImageWork>> {
        self.start_work(scene, request, options, cancel, prepared, Some(identity))
    }
}
impl TiledExecutor {
    fn start_work(
        &self,
        scene: ProductScene,
        request: ImageRequest,
        options: JobOptions,
        cancel: CancelToken,
        prepared: Option<Box<dyn std::any::Any + Send>>,
        identity: Option<ExecutionIdentity>,
    ) -> Result<Box<dyn ImageWork>> {
        cancel.check()?;
        let prepared = prepared.map(|v| v.downcast::<FilmTraceInputs>()
            .map(|v| *v)
            .map_err(|_| invalid("Penumbra received incompatible prepared input"))).transpose()?;
        let (plan, tile, local_options) = self.layout(&request, options)?;
        self.admit(&scene, &request, options)?;
        let inputs = match prepared {
            Some(inputs) => inputs,
            None => self.prepare_in_certified_frame(&scene, &request, &tile, local_options, plan, &cancel)?,
        };
        let origin = inputs.origin;
        let mesh_count = scene.meshes.len();
        // Lowering owns all transport inputs. Atlas packing uses only body
        // count, so source-only metadata/mesh ownership can retire now.
        drop(scene);
        let (run, studio, sun, rgb, glass) = run_from_inputs(
            &self.base, mesh_count, &request, local_options, plan, &cancel, inputs, self.capture_audit.clone().zip(identity),
        )?;
        let display = Presentation {
            exposure_ev: options.exposure_ev,
            tone_map: options.tone_map,
            background: request.background,
            transparent_background: request.transparent_background,
            ..Default::default()
        }
        .display(request.width, request.height)?;
        let mut rgba = Vec::new();
        reserve(&mut rgba, (plan.output[0] * plan.output[1] * 4) as usize)?;
        rgba.resize((plan.output[0] * plan.output[1] * 4) as usize, 0u8);
        let mut band = Vec::new();
        reserve(&mut band, (plan.output[0] * plan.tile[1]) as usize)?;
        band.resize((plan.output[0] * plan.tile[1]) as usize, [0.; 4]);
        let exr = if options.linear_exr {
            let mut out = Vec::new();
            reserve(
                &mut out,
                solidcraft_render::job::linear_exr::encoded_limit(request.width, request.height)?
                    as usize,
            )?;
            Some(solidcraft_render::job::linear_exr::ExrScanlineWriter::new(
                out,
                request.width,
                request.height,
                cancel.clone(),
            )?)
        } else {
            None
        };
        Ok(Box::new(TiledWork {
            run: Some(run),
            studio,
            sun,
            rgb,
            glass,
            origin,
            plan,
            request,
            tile,
            options: local_options,
            cancel,
            display,
            band,
            rgba,
            exr,
            exr_bytes: None,
            png: None,
            x: 0,
            y: 0,
            finished_tiles: 0,
            band_row: None,
        }))
    }
}

fn reserve<T>(v: &mut Vec<T>, n: usize) -> Result<()> {
    v.try_reserve_exact(n)
        .map_err(|e| JobError::new(ErrorCode::AllocationFailed, e.to_string()))
}
fn merge_tile(plan: FilmPlan, x: u32, w: u32, h: u32, raw: &[[f32; 4]], band: &mut [[f32; 4]]) {
    let scale = plan.scale;
    let sw = (w * scale) as usize;
    for j in 0..h as usize {
        let start = j * plan.output[0] as usize + x as usize;
        let out = &mut band[start..start + w as usize];
        if scale == 1 {
            out.copy_from_slice(&raw[j * sw..(j + 1) * sw]);
        } else {
            for (i, p) in out.iter_mut().enumerate() {
                let top = j * 2 * sw + i * 2;
                let bottom = top + sw;
                *p = std::array::from_fn(|c| {
                    ((f64::from(raw[top][c])
                        + f64::from(raw[top + 1][c])
                        + f64::from(raw[bottom][c])
                        + f64::from(raw[bottom + 1][c]))
                        * 0.25) as f32
                });
            }
        }
    }
}

struct TiledWork {
    run: Option<Run>,
    studio: Studio,
    sun: V3,
    rgb: V3,
    glass: Vec<OpticalVolume>,
    origin: Vec3,
    plan: FilmPlan,
    request: ImageRequest,
    tile: ImageRequest,
    options: JobOptions,
    cancel: CancelToken,
    display: solidcraft_render::job::presentation::Display,
    band: Vec<[f32; 4]>,
    rgba: Vec<u8>,
    exr: Option<solidcraft_render::job::linear_exr::ExrScanlineWriter<Vec<u8>>>,
    exr_bytes: Option<Vec<u8>>,
    png: Option<PngTask>,
    x: u32,
    y: u32,
    finished_tiles: u32,
    band_row: Option<u32>,
}
impl TiledWork {
    fn trace_progress(&self, sample: u32) -> TaskPoll {
        TaskPoll::Pending(Progress {
            phase: Phase::Running,
            done: u64::from(self.finished_tiles) * u64::from(self.options.samples)
                + u64::from(sample),
            total: u64::from(self.plan.tile_count()) * u64::from(self.options.samples),
        })
    }
    fn reset_tile(&mut self, w: u32, h: u32) -> Result<()> {
        [self.tile.width, self.tile.height] = [w * self.plan.scale, h * self.plan.scale];
        let [fw, fh] = self.plan.sampled_size();
        let camera = camera_window_at(
            &self.tile,
            self.options,
            &self.studio,
            self.sun,
            self.rgb,
            &self.glass,
            [fw, fh, self.x * self.plan.scale, self.y * self.plan.scale],
            self.origin,
        )?;
        self.run
            .as_mut()
            .expect("tile Run still owned")
            .reset_tile(&camera, self.tile.width * self.tile.height)
            .map_err(device_error)
    }
}
impl ImageWork for TiledWork {
    fn take_linear_exr(&mut self) -> Option<Vec<u8>> {
        self.exr_bytes.take()
    }
    fn step(&mut self, units: usize) -> Result<TaskPoll> {
        self.cancel.check()?;
        if let Some(png) = &mut self.png {
            return png.step(units);
        }
        let [width, height] = self.plan.output;
        let [tw, th] = self.plan.tile;
        if self.y == height {
            self.run.take();
            self.band = Vec::new();
            if let Some(exr) = self.exr.take() {
                self.exr_bytes = Some(exr.finish()?);
            }
            self.png = Some(PngTask::new(
                &self.request,
                std::mem::take(&mut self.rgba),
                self.cancel.clone(),
            )?);
            return Ok(TaskPoll::Pending(Progress {
                phase: Phase::Encoding,
                done: 0,
                total: u64::from(height),
            }));
        }
        let h = th.min(height - self.y);
        if let Some(i) = self.band_row {
            let row = (self.y + i) as usize;
            let w = width as usize;
            let source = &self.band[i as usize * w..(i as usize + 1) * w];
            self.display.encode_at(
                source,
                &mut self.rgba[row * w * 4..(row + 1) * w * 4],
                &self.cancel,
                row * w,
            )?;
            if let Some(exr) = &mut self.exr {
                exr.write_row(self.y + i, source)?;
            }
            if i + 1 == h {
                self.y += h;
                self.x = 0;
                self.band_row = None;
                if self.y < height {
                    self.reset_tile(tw, th.min(height - self.y))?;
                }
            } else {
                self.band_row = Some(i + 1);
            }
            return Ok(self.trace_progress(0));
        }
        let run = self.run.as_mut().expect("tile Run still owned");
        if run.sample < self.options.samples {
            run.pass_cancellable(&self.cancel)?;
            let s = run.sample;
            return Ok(self.trace_progress(s));
        }
        let w = tw.min(width - self.x);
        let raw = run
            .snapshot_in_tile(self.x, self.y, w, self.plan.scale)
            .map_err(device_error)?;
        merge_tile(self.plan, self.x, w, h, &raw, &mut self.band);
        self.finished_tiles += 1;
        self.x += w;
        if self.x == width {
            self.band_row = Some(0);
        } else {
            self.reset_tile(tw.min(width - self.x), h)?;
        }
        Ok(self.trace_progress(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uhd_8k_supersampling_is_real_and_bounded() {
        let p = FilmPlan::new(7680, 4320, 2).unwrap();
        assert_eq!(p.sampled_size(), [15360, 8640]);
        assert_eq!(p.sampled_tile_size(), [512, 256]);
        assert_eq!(p.tile_count(), 1020);
        assert!(p.scanline_band_bytes() <= 16 << 20);
    }

    #[test]
    fn raw_device_budget_is_tiled_only_and_preserves_adapter_limits() {
        let fixed = FilmPlan::new(7680, 4320, 2).unwrap();
        let opted = fixed.with_tiled_device_geometry_budget();
        assert_eq!(fixed.sampled_tile_size(), opted.sampled_tile_size());
        assert_eq!(fixed.scanline_band_bytes(), opted.scanline_band_bytes());
        assert!(fixed.scanline_geometry_budget(Workload::TiledFinal).unwrap() == GeometryBudget::Fixed);
        assert!(fixed.scanline_geometry_budget(Workload::Standard).unwrap() == GeometryBudget::Fixed);
        assert!(opted.scanline_geometry_budget(Workload::Standard).is_err());
        let policy = opted.scanline_geometry_budget(Workload::TiledFinal).unwrap();
        assert!(policy == GeometryBudget::Device);
        assert!(policy.ceilings(Workload::TiledFinal, 256 << 20, TILED_WORK_LIMIT)[0] >= 1_320_000);
        assert!(policy.ceilings(Workload::TiledFinal, 128 << 20, TILED_WORK_LIMIT)[0] < 1_320_000);
        assert!(policy.ceilings(Workload::TiledFinal, 256 << 20, 128 << 20)[0] < 1_320_000);
    }

    #[test]
    fn refuses_bad_output_scale_and_working_set() {
        for (w, h, s, t) in [
            (0, 1, 1, [1, 1]),
            (8193, 1, 1, [1, 1]),
            (8192, 8192, 1, [1, 1]),
            (1, 1, 3, [1, 1]),
            (8, 8, 2, [0, 8]),
            (7680, 4320, 2, [512, 512]),
            (1025, 1, 1, [1025, 1]),
        ] {
            assert!(FilmPlan::with_tile(w, h, s, t).is_err());
        }
        assert_eq!(
            FilmPlan::with_tile(1, 1, 2, [256, 128])
                .unwrap()
                .sampled_tile_size(),
            [2, 2]
        );
    }
}
