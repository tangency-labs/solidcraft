//! Explicit native final-render path; the existing interactive job remains unchanged.
use super::*;

const DEFAULT_TILE: [u32; 2] = [256, 128];

/// A bounded output raster and an integer supersampling grid. Tile sizes are in
/// output pixels, ensuring that every reconstruction footprint stays in one tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilmPlan {
    output: [u32; 2],
    scale: u32,
    tile: [u32; 2],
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
        })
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
    mut options: JobOptions,
    plan: FilmPlan,
    cancel: &CancelToken,
    mut row: impl FnMut(u32, &[[f32; 4]]) -> Result<()>,
) -> Result<()> {
    cancel.check()?;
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
    let gpu = Arc::new(Device::open_normal().map_err(device_error)?);
    let executor = Executor {
        gpu: gpu.clone(),
        caustic: None,
        workload: Workload::Standard,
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
        cancel,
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

fn prepare_run(
    executor: &Executor,
    scene: &ProductScene,
    request: &ImageRequest,
    tile_request: &ImageRequest,
    options: JobOptions,
    plan: FilmPlan,
    cancel: &CancelToken,
) -> Result<(Run, Studio, V3, V3, Vec<OpticalVolume>)> {
    let [tw, th] = plan.sampled_tile_size();
    let limits = executor.admit(scene, tile_request, options)?;
    if let Some(maps) = request.textures.as_deref() {
        textured::certify_dielectric_metallic(maps, scene, cancel)?;
    }
    let (studio, sun, rgb) = benchmark_lighting(
        image_lighting_options(options, request),
        request.camera.target,
        &executor.gpu,
    )?;
    let mut glass = optical_volumes(scene, tile_request, options, executor.workload)?;
    let geometry = lower_scene_profile(
        scene,
        request.camera.target,
        limits.triangles as usize,
        options.metal_energy_compensation,
        &mut glass,
        cancel,
        executor.workload.recover_opaque_triangle(),
    )?;
    if executor.workload.exact_mesh_separation() && glass.iter().any(|g| g.mesh) {
        retained_separation::validate(&geometry, &glass, scene.meshes.len(), cancel)?;
    }
    let lights = core::pack_lights(Some(&studio)).map_err(|e| invalid(e.to_string()))?;
    let textures = request
        .textures
        .as_deref()
        .map(|maps| {
            textured::pack(
                &executor.gpu,
                maps,
                scene.meshes.len(),
                request.camera.target,
                cancel,
                executor.workload.atlas_for(maps),
            )
        })
        .transpose()?;
    let [fw, fh] = plan.sampled_size();
    let camera = camera_window(
        tile_request,
        options,
        &studio,
        sun,
        rgb,
        &glass,
        [fw, fh, 0, 0],
    )?;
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
        request
            .environment
            .as_deref()
            .map(|source| hdr_environment::pack(source, cancel))
            .transpose()?,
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
    let gpu = Arc::new(Device::open_tiled_final().map_err(device_error)?);
    let base = Executor {
        gpu,
        caustic: None,
        workload: Workload::TiledFinal,
        brush: Vec::new(),
        layout: None,
    };
    ImageHost::with_executor(Arc::new(TiledExecutor { base }))
}
pub(super) struct TiledExecutor {
    base: Executor,
}
impl TiledExecutor {
    pub(super) fn new(base: Executor) -> Self {
        Self { base }
    }

    fn layout(
        request: &ImageRequest,
        mut options: JobOptions,
    ) -> Result<(FilmPlan, ImageRequest, JobOptions)> {
        options.validate()?;
        let plan = FilmPlan::new(request.width, request.height, options.supersampling)?;
        options.supersampling = 1;
        let mut tile = request.clone();
        [tile.width, tile.height] = plan.sampled_tile_size();
        Ok((plan, tile, options))
    }
}
impl ImageExecutor for TiledExecutor {
    fn supports_aging(&self) -> bool {
        true
    }
    fn supports_supersampling(&self) -> bool {
        true
    }
    fn supports_linear_exr(&self) -> bool {
        true
    }
    fn supports_glass_models(&self) -> bool {
        true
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
            p.features.retain(|f| *f != RenderFeature::Progressive);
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
        let (plan, tile, options) = Self::layout(request, options)?;
        let mut a = self.base.admit(scene, &tile, options)?;
        let pixels = u64::from(request.width) * u64::from(request.height);
        let full_exr = if options.linear_exr {
            solidcraft_render::job::linear_exr::encoded_limit(request.width, request.height)?
        } else {
            0
        };
        a.encoded_limit = pixels * 8 + 65536;
        a.pixel_scratch_bytes += pixels * 4 + plan.scanline_band_bytes();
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
        let (plan, tile, options) = Self::layout(request, options)?;
        self.admit(scene, request, options)?;
        // Validate geometry under the already reserved work lease. Use full
        // sensor coverage for camera validation, not the tile aspect.
        let limits = self.base.admit(scene, &tile, options)?;
        if let Some(maps) = request.textures.as_deref() {
            textured::certify_dielectric_metallic(maps, scene, cancel)?;
        }
        let (studio, sun, rgb) = benchmark_lighting(
            image_lighting_options(options, request),
            request.camera.target,
            &self.base.gpu,
        )?;
        let mut glass = optical_volumes(scene, &tile, options, self.base.workload)?;
        let geometry = lower_scene_profile(
            scene,
            request.camera.target,
            limits.triangles as usize,
            options.metal_energy_compensation,
            &mut glass,
            cancel,
            self.base.workload.recover_opaque_triangle(),
        )?;
        if self.base.workload.exact_mesh_separation() && glass.iter().any(|g| g.mesh) {
            retained_separation::validate(&geometry, &glass, scene.meshes.len(), cancel)?;
        }
        let _ = core::pack_lights(Some(&studio)).map_err(device_error)?;
        let [fw, fh] = plan.sampled_size();
        let _ = camera_window(&tile, options, &studio, sun, rgb, &glass, [fw, fh, 0, 0])?;
        if let Some(hdr) = request.environment.as_deref() {
            let _ = hdr_environment::pack(hdr, cancel)?;
        }
        cancel.check()
    }
    fn begin(
        &self,
        scene: ProductScene,
        request: ImageRequest,
        options: JobOptions,
        cancel: CancelToken,
    ) -> Result<Box<dyn ImageWork>> {
        self.begin_inner(scene, request, options, cancel, false)
    }
}

impl TiledExecutor {
    pub(super) fn begin_progressive(
        &self, scene: ProductScene, request: ImageRequest, options: JobOptions, cancel: CancelToken,
    ) -> Result<Box<dyn ImageWork>> {
        self.begin_inner(scene, request, options, cancel, true)
    }

    fn begin_inner(
        &self, scene: ProductScene, request: ImageRequest, options: JobOptions, cancel: CancelToken, progressive: bool,
    ) -> Result<Box<dyn ImageWork>> {
        let (plan, tile, local_options) = Self::layout(&request, options)?;
        self.admit(&scene, &request, options)?;
        let (run, studio, sun, rgb, glass) = prepare_run(
            &self.base,
            &scene,
            &request,
            &tile,
            local_options,
            plan,
            &cancel,
        )?;
        drop(scene);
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
            provisional: (progressive && local_options.samples > 3).then_some(Provisional::default()),
            preview: None,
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

#[derive(Default)]
struct Provisional {
    request: Option<ImageRequest>,
    checkpoint: Option<(u32, PngTask)>,
}

fn provisional_size(output: [u32; 2], capacity: u32) -> [u32; 2] {
    // Scale both dimensions by a common power of two; the camera uses the
    // original sensor aspect, including when integer dimensions round down.
    let [mut w, mut h] = output;
    while w * h > capacity {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    [w, h]
}

struct TiledWork {
    run: Option<Run>,
    studio: Studio,
    sun: V3,
    rgb: V3,
    glass: Vec<OpticalVolume>,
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
    provisional: Option<Provisional>,
    preview: Option<ImageWorkPreview>,
}
impl TiledWork {
    fn provisional_step(&mut self, units: usize) -> Result<()> {
        let mut state = self.provisional.take().expect("provisional state exists");
        let run = self.run.as_mut().expect("tile Run still owned");
        if let Some((sample, mut png)) = state.checkpoint.take() {
            match png.step(units)? {
                TaskPoll::Complete(png) => self.preview = Some(ImageWorkPreview { png, samples_per_pixel: sample }),
                TaskPoll::Pending(_) => state.checkpoint = Some((sample, png)),
            }
        } else {
            if state.request.is_none() {
                let mut request = self.request.clone();
                let [tw, th] = self.plan.sampled_tile_size();
                [request.width, request.height] = provisional_size(self.plan.output, tw * th);
                let [w, h] = [request.width, request.height];
                let camera = camera_window_aspect(
                    &request, self.options, &self.studio, self.sun, self.rgb, &self.glass,
                    [w, h, 0, 0], self.plan.output,
                )?;
                run.reset_tile(&camera, w * h).map_err(device_error)?;
                state.request = Some(request);
            }
            run.pass().map_err(device_error)?;
            if matches!(run.sample, 3 | 12) {
                let request = state.request.as_ref().expect("checkpoint raster exists");
                let raw = run.snapshot().map_err(device_error)?;
                state.checkpoint = Some((run.sample, encode_png(request, self.options, &raw, &self.cancel)?));
            }
        }
        let last = if self.options.samples > 12 { 12 } else { 3 };
        if state.checkpoint.is_none() && run.sample == last {
            let [w, h] = self.plan.tile;
            self.reset_tile(w, h)?;
        } else {
            self.provisional = Some(state);
        }
        Ok(())
    }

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
        let camera = camera_window(
            &self.tile,
            self.options,
            &self.studio,
            self.sun,
            self.rgb,
            &self.glass,
            [fw, fh, self.x * self.plan.scale, self.y * self.plan.scale],
        )?;
        self.run
            .as_mut()
            .expect("tile Run still owned")
            .reset_tile(&camera, self.tile.width * self.tile.height)
            .map_err(device_error)
    }
}
impl ImageWork for TiledWork {
    fn take_preview(&mut self) -> Option<ImageWorkPreview> {
        self.preview.take()
    }
    fn take_linear_exr(&mut self) -> Option<Vec<u8>> {
        self.exr_bytes.take()
    }
    fn step(&mut self, units: usize) -> Result<TaskPoll> {
        self.cancel.check()?;
        if self.provisional.is_some() {
            self.provisional_step(units)?;
            return Ok(self.trace_progress(0));
        }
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
            run.pass().map_err(device_error)?;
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
    fn provisional_raster_covers_whole_sensor_within_tile_allocation() {
        assert_eq!(provisional_size([7680, 4320], 131_072), [480, 270]);
        assert_eq!(provisional_size([3840, 2160], 32_768), [240, 135]);
        assert_eq!(provisional_size([1, 8192], 320), [1, 256]);
        assert_eq!(provisional_size([8, 8], 64), [8, 8]);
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
