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
    let limits = executor.admit(scene, &tile_request, options)?;
    if let Some(maps) = request.textures.as_deref() {
        textured::certify_dielectric_metallic(maps, scene, cancel)?;
    }
    let (studio, sun, rgb) = benchmark_lighting(image_lighting_options(options, request), request.camera.target, &gpu)?;
    let mut glass = optical_volumes(scene, &tile_request, options, executor.workload)?;
    let geometry = lower_scene_profile(
        scene,
        request.camera.target,
        limits.triangles as usize,
        options.metal_energy_compensation,
        &mut glass,
        cancel,
        executor.workload.recover_opaque_triangle(),
    )?;
    let lights = core::pack_lights(Some(&studio)).map_err(|e| invalid(e.to_string()))?;
    let textures = request
        .textures
        .as_deref()
        .map(|maps| {
            textured::pack(
                &gpu,
                maps,
                scene.meshes.len(),
                request.camera.target,
                cancel,
                executor.workload.atlas(),
            )
        })
        .transpose()?;
    let [fw, fh] = plan.sampled_size();
    let camera = camera_window(
        &tile_request,
        options,
        &studio,
        sun,
        rgb,
        &glass,
        [fw, fh, 0, 0],
    )?;
    cancel.check()?;
    let mut run = Run::new(
        gpu,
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
        request.environment.as_deref().map(|source|hdr_environment::pack(source,cancel)).transpose()?,
    )
    .map_err(device_error)?;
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
            let raw = run.snapshot().map_err(device_error)?;
            for j in 0..h as usize {
                let start = j * width as usize + x as usize;
                let out = &mut band[start..start + w as usize];
                if scale == 1 {
                    out.copy_from_slice(&raw[j * w as usize..(j + 1) * w as usize]);
                } else {
                    for (i, dst) in out.iter_mut().enumerate() {
                        let top = j * 2 * sw as usize + i * 2;
                        let bottom = top + sw as usize;
                        *dst = std::array::from_fn(|c| {
                            // Wider sum cannot overflow for finite f32 HDR radiance.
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
        for j in 0..h {
            cancel.check()?;
            let start = (j * width) as usize;
            row(y + j, &band[start..start + width as usize])?;
        }
    }
    cancel.check()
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
