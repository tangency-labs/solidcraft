//! Live-preview display resolve on the GPU. The interactive viewport previews a pass as
//! packed sRGB RGBA8 produced from the film (or the denoiser output) by one compute pass,
//! so only 4 bytes per pixel are read back and nothing is PNG encoded, hashed or decoded.
//! Formal jobs, exports and every presentation this pass does not reproduce keep the CPU
//! encoder ([`Task::encode_output`]); they never reach this module.
use super::{Context, Result, Task, checked, gpu, scene, scopes};
use solidcraft_render::job::{
    ErrorCode, ImageWorkRawPreview, JobError, ToneMap,
    finishing::{Backdrop, BackdropMode},
};
use std::time::{Duration, Instant};

const SHADER: &str = include_str!("display_resolve.wgsl");
pub(super) const PARAMETER_BYTES: usize = 96;
/// A pass is previewed when this much time passed since the previous preview, or when its
/// ordinal is a power of two (1, 2, 4, 8, ...), whichever comes first.
const PREVIEW_INTERVAL: Duration = Duration::from_millis(50);

// Shared by every live job on a device.
pub(super) struct Pipeline {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl Pipeline {
    fn new(context: &Context) -> Result<Self> {
        let device = &context.device;
        let error_scopes = scopes(device);
        let entries: Vec<_> = (0..3)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: if binding == 0 { wgpu::BufferBindingType::Uniform } else { wgpu::BufferBindingType::Storage { read_only: binding == 1 } },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("display resolve"), entries: &entries });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("display resolve"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device
            .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("display resolve"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("display resolve"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        checked(error_scopes)?;
        Ok(Self { pipeline, layout })
    }

    fn shared(context: &Context) -> Result<&Self> {
        if let Some(pipeline) = context.display_resolve.get() {
            return Ok(pipeline);
        }
        let built = Self::new(context)?;
        Ok(context.display_resolve.get_or_init(|| built))
    }
}

/// Per-job state of the live preview: resolve buffers, cadence clock and the pending result.
#[derive(Default)]
pub(super) struct Live {
    resolve: Option<Resolve>,
    last: Option<Instant>,
    pub(super) raw: Option<ImageWorkRawPreview>,
}

pub(super) struct Resolve {
    params: wgpu::Buffer,
    words: wgpu::Buffer,
    bind: wgpu::BindGroup,
    pixels: u32,
}

impl Live {
    /// Whether the live job publishes the pass `sample` now. The first pass and every power of
    /// two are always shown; between them a preview is due once the interval has elapsed.
    pub(super) fn due(&self, sample: u32, now: Instant) -> bool {
        sample.is_power_of_two() || self.last.is_none_or(|last| now.saturating_duration_since(last) >= PREVIEW_INTERVAL)
    }

    /// How many whole samples a live job may chain in one submission after `sample` completed
    /// ones without publishing in between: up to the next power of two (always published), and
    /// no more than the measured per-sample `cost` lets finish inside the time left before the
    /// interval makes a preview due. Never less than one.
    pub(super) fn chain(&self, sample: u32, now: Instant, cost: Option<Duration>) -> u32 {
        let to_power = sample.saturating_add(1).checked_next_power_of_two().unwrap_or(u32::MAX) - sample;
        let by_time = match (self.last, cost) {
            (Some(last), Some(cost)) => {
                let left = PREVIEW_INTERVAL.saturating_sub(now.saturating_duration_since(last));
                u32::try_from(left.as_nanos() / cost.as_nanos().max(1)).unwrap_or(u32::MAX)
            }
            _ => u32::MAX,
        };
        to_power.min(by_time).max(1)
    }

    pub(super) fn published(&mut self, now: Instant) {
        self.last = Some(now);
    }
}

fn finite(values: &[f64]) -> bool {
    values.iter().all(|v| v.is_finite())
}

/// The shader's parameters when this job's presentation is one the pass reproduces exactly
/// (up to 1/255 from f32 arithmetic); `None` sends the pass to the CPU encoder, which also
/// owns every error report for an invalid presentation.
pub(super) fn parameters(task: &Task) -> Option<[u8; PARAMETER_BYTES]> {
    let options = &task.options;
    let finishing = options.finishing;
    let bloom = finishing.bloom.is_some_and(|bloom| bloom.active());
    // Looks, bloom and the photographic stack are CPU-only stages; X2 and adaptive previews
    // have their own resolves; a paged film is never one buffer.
    if !finishing.looks.is_empty()
        || bloom
        || finishing.photographic.active()
        || options.supersampling != 1
        || options.adaptive.is_some()
        || task.pages.len() != 1
        || task.page_layout.is_paged()
        || task.sample == 0
        || finishing.validate().is_err()
        || options.backdrop.is_some_and(|backdrop| backdrop.validate().is_err())
        || (task.request.transparent_background && options.backdrop.is_some())
    {
        return None;
    }
    let exposure = 2.0_f64.powf(options.exposure_ev);
    let background = task.request.background.map(solidcraft_viewport::surface::srgb8_to_linear);
    if !(2.0_f64.powi(-32)..=2.0_f64.powi(32)).contains(&exposure)
        || !finite(&[finishing.contrast, finishing.saturation, finishing.vignette])
        || !finite(&finishing.rgb_gain)
    {
        return None;
    }
    let (first, second, center, radius, mode) = match options.backdrop {
        Some(Backdrop { mode, first_srgb, second_srgb, center, radius }) => (
            first_srgb.map(solidcraft_viewport::surface::srgb8_to_linear),
            second_srgb.map(solidcraft_viewport::surface::srgb8_to_linear),
            center,
            radius,
            match mode {
                BackdropMode::Vertical => 0_u32,
                BackdropMode::Horizontal => 1,
                BackdropMode::Radial => 2,
            },
        ),
        None => (background, [0.0; 3], [0.0; 2], 1.0, 0),
    };
    let flags = u32::from(task.request.transparent_background) | (u32::from(options.backdrop.is_some()) << 1) | (mode << 2);
    let tone = match options.tone_map {
        ToneMap::Reinhard => 0_u32,
        ToneMap::AcesFitted => 1,
    };
    let words: [u32; 24] = [
        task.request.width,
        task.request.height,
        tone,
        flags,
        (exposure as f32).to_bits(),
        (task.normalization_samples() as f32).to_bits(),
        (finishing.contrast as f32).to_bits(),
        (finishing.saturation as f32).to_bits(),
        (finishing.rgb_gain[0] as f32).to_bits(),
        (finishing.rgb_gain[1] as f32).to_bits(),
        (finishing.rgb_gain[2] as f32).to_bits(),
        (finishing.vignette as f32).to_bits(),
        (first[0] as f32).to_bits(),
        (first[1] as f32).to_bits(),
        (first[2] as f32).to_bits(),
        0,
        (second[0] as f32).to_bits(),
        (second[1] as f32).to_bits(),
        (second[2] as f32).to_bits(),
        0,
        (center[0] as f32).to_bits(),
        (center[1] as f32).to_bits(),
        (radius as f32).to_bits(),
        0,
    ];
    let mut bytes = [0_u8; PARAMETER_BYTES];
    for (chunk, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *chunk = word.to_le_bytes();
    }
    Some(bytes)
}

impl Task {
    /// A raw RGBA8 preview of the pass just completed, or `Ok(false)` when this job's
    /// presentation needs the CPU encoder. The caller then publishes the PNG preview instead.
    pub(super) fn resolve_live_preview(&mut self) -> Result<bool> {
        let Some(bytes) = parameters(self) else { return Ok(false) };
        // The source buffer of a job never changes: the film, or the last filter pass.
        let source = if self.options.denoise {
            let Some(denoiser) = self.denoiser.as_ref() else { return Ok(false) };
            // The filter reads the raw film and never writes it; its output buffer is the
            // display source. Raw radiance was validated shader-side (`failures`).
            self.validate_failures(None)?;
            denoiser.filter_for_display(self)?.clone()
        } else {
            self.validate_failures(None)?;
            self.accumulation.clone()
        };
        self.cancel.check()?;
        let pixels = self.request.width * self.request.height;
        if self.live.resolve.as_ref().is_none_or(|resolve| resolve.pixels != pixels) {
            self.live.resolve = Some(Resolve::new(&self.context, pixels, &source)?);
        }
        let resolve = self.live.resolve.as_ref().ok_or_else(|| gpu("missing display resolve resources"))?;
        let rgba = resolve.run(self, &bytes)?;
        self.live.raw = Some(ImageWorkRawPreview { rgba, width: self.request.width, height: self.request.height, samples_per_pixel: self.sample });
        self.live.published(Instant::now());
        Ok(true)
    }
}

impl Resolve {
    pub(super) fn new(context: &Context, pixels: u32, source: &wgpu::Buffer) -> Result<Self> {
        let pipeline = Pipeline::shared(context)?;
        let device = &context.device;
        let error_scopes = scopes(device);
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("display resolve parameters"),
            size: PARAMETER_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let words = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("display resolve pixels"),
            size: u64::from(pixels) * 4 + 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let entries: Vec<_> = [&params, source, &words]
            .into_iter()
            .enumerate()
            .map(|(binding, buffer)| wgpu::BindGroupEntry { binding: binding as u32, resource: buffer.as_entire_binding() })
            .collect();
        let bind =
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("display resolve"), layout: &pipeline.layout, entries: &entries });
        checked(error_scopes)?;
        Ok(Self { params, words, bind, pixels })
    }

    /// One submission: resolve, copy the packed words into the page readback buffer, map.
    pub(super) fn run(&self, task: &Task, parameters: &[u8; PARAMETER_BYTES]) -> Result<Vec<u8>> {
        let pipeline = Pipeline::shared(&task.context)?;
        let bytes = u64::from(self.pixels) * 4 + 4;
        let width = task.request.width;
        let height = task.request.height;
        task.readback_data(
            bytes,
            |encoder| {
                task.context.queue.write_buffer(&self.params, 0, parameters);
                task.context.queue.write_buffer(&self.words, u64::from(self.pixels) * 4, &[0; 4]);
                {
                    let mut pass =
                        encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("display resolve"), timestamp_writes: None });
                    pass.set_pipeline(&pipeline.pipeline);
                    pass.set_bind_group(0, &self.bind, &[]);
                    pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
                }
                encoder.copy_buffer_to_buffer(&self.words, 0, &task.readback, 0, bytes);
                Ok(())
            },
            |data| {
                let pixel_bytes = self.pixels as usize * 4;
                let flag = data.get(pixel_bytes..pixel_bytes + 4).ok_or_else(|| gpu("missing display resolve flag"))?;
                if flag != [0; 4] {
                    return Err(JobError::new(ErrorCode::Internal, "nonfinite or negative path radiance"));
                }
                let pixels = data.get(..pixel_bytes).ok_or_else(|| gpu("missing display resolve pixels"))?;
                let mut rgba = scene::reserved(pixel_bytes)?;
                rgba.extend_from_slice(pixels);
                Ok(rgba)
            },
        )
    }
}
