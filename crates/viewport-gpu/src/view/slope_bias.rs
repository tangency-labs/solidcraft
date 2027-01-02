//! Fixed-function depth bias is measured in raster pixels. The viewport's face, edge and
//! highlight depth ordering is defined in output pixels, like the line widths.
//! Retain the existing descriptor and cache variants of only the nonzero-slope pipelines.
//! On the first use of a new scale, build its variants alongside each other as at startup.

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Scale(usize);

impl Scale {
    pub const ONE: Self = Self(0);
    const FACTORS: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

    pub fn factor(self) -> f32 {
        Self::FACTORS[self.0]
    }

    /// The smaller of the two raster ratios accounts for integer rounding and the fitted size
    /// when the requested supersample does not fit. The supported supersampling interval is
    /// rounded to the nearest quarter (at most one eighth of a raster pixel of bias).
    /// Keep the original bias at native size and when drawing at a reduced resolution.
    pub fn for_raster(backend: wgpu::Backend, logical: [f32; 2], raster: [u32; 2]) -> Self {
        // Metal already uses twice the slope, including at 2x supersampling. Keep that
        // measured bias until a further increase has been checked on Apple GPUs.
        if backend == wgpu::Backend::Metal {
            return Self::ONE;
        }
        let ratio = (raster[0] as f32 / logical[0].max(1.0)).min(raster[1] as f32 / logical[1].max(1.0));
        Self(((ratio.clamp(1.0, 2.0) - 1.0) * 4.0).round() as usize)
    }
}

/// Own the descriptor's borrowed data so a new bias can reuse the otherwise identical pipeline.
type BufferLayout = (u64, wgpu::VertexStepMode, Vec<wgpu::VertexAttribute>);

struct Descriptor {
    label: Option<String>,
    layout: Option<wgpu::PipelineLayout>,
    vertex: wgpu::ShaderModule,
    vertex_entry: Option<String>,
    vertex_options: Options,
    buffers: Vec<Option<BufferLayout>>,
    primitive: wgpu::PrimitiveState,
    depth: wgpu::DepthStencilState,
    multisample: wgpu::MultisampleState,
    fragment: Option<Fragment>,
    multiview_mask: Option<std::num::NonZeroU32>,
    cache: Option<wgpu::PipelineCache>,
}

struct Options {
    constants: Vec<(String, f64)>,
    zero_initialize_workgroup_memory: bool,
}

impl Options {
    fn new(options: &wgpu::PipelineCompilationOptions<'_>) -> Self {
        Self {
            constants: options.constants.iter().map(|(name, value)| ((*name).into(), *value)).collect(),
            zero_initialize_workgroup_memory: options.zero_initialize_workgroup_memory,
        }
    }

    fn borrowed<'a>(&self, constants: &'a [(&'a str, f64)]) -> wgpu::PipelineCompilationOptions<'a> {
        wgpu::PipelineCompilationOptions { constants, zero_initialize_workgroup_memory: self.zero_initialize_workgroup_memory }
    }

    fn constants(&self) -> Vec<(&str, f64)> {
        self.constants.iter().map(|(name, value)| (name.as_str(), *value)).collect()
    }
}

struct Fragment {
    module: wgpu::ShaderModule,
    entry: Option<String>,
    options: Options,
    targets: Vec<Option<wgpu::ColorTargetState>>,
}

impl Descriptor {
    fn new(desc: &wgpu::RenderPipelineDescriptor<'_>, depth: &wgpu::DepthStencilState) -> Self {
        Self {
            label: desc.label.map(str::to_owned),
            layout: desc.layout.cloned(),
            vertex: desc.vertex.module.clone(),
            vertex_entry: desc.vertex.entry_point.map(str::to_owned),
            vertex_options: Options::new(&desc.vertex.compilation_options),
            buffers: desc.vertex.buffers.iter().map(|b| b.as_ref().map(|b| (b.array_stride, b.step_mode, b.attributes.to_vec()))).collect(),
            primitive: desc.primitive,
            depth: depth.clone(),
            multisample: desc.multisample,
            fragment: desc.fragment.as_ref().map(|f| Fragment {
                module: f.module.clone(),
                entry: f.entry_point.map(str::to_owned),
                options: Options::new(&f.compilation_options),
                targets: f.targets.to_vec(),
            }),
            multiview_mask: desc.multiview_mask,
            cache: desc.cache.cloned(),
        }
    }

    fn create(&self, device: &wgpu::Device, scale: Scale) -> wgpu::RenderPipeline {
        let mut depth = self.depth.clone();
        depth.bias.slope_scale *= scale.factor();
        let buffers: Vec<_> = self
            .buffers
            .iter()
            .map(|b| b.as_ref().map(|(stride, mode, attributes)| wgpu::VertexBufferLayout { array_stride: *stride, step_mode: *mode, attributes }))
            .collect();
        let vertex_constants = self.vertex_options.constants();
        let fragment_constants = self.fragment.as_ref().map(|f| f.options.constants());
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: self.label.as_deref(),
            layout: self.layout.as_ref(),
            vertex: wgpu::VertexState {
                module: &self.vertex,
                entry_point: self.vertex_entry.as_deref(),
                buffers: &buffers,
                compilation_options: self.vertex_options.borrowed(&vertex_constants),
            },
            primitive: self.primitive,
            depth_stencil: Some(depth),
            multisample: self.multisample,
            fragment: self.fragment.as_ref().zip(fragment_constants.as_ref()).map(|(f, constants)| wgpu::FragmentState {
                module: &f.module,
                entry_point: f.entry.as_deref(),
                compilation_options: f.options.borrowed(constants),
                targets: &f.targets,
            }),
            multiview_mask: self.multiview_mask,
            cache: self.cache.as_ref(),
        })
    }
}

struct Variants {
    desc: Descriptor,
    pipelines: [Option<wgpu::RenderPipeline>; 5],
}

#[derive(Default)]
struct Stored {
    groups: Vec<Variants>,
    index: HashMap<wgpu::RenderPipeline, usize>,
}

#[derive(Default)]
pub(super) struct Pipelines {
    stored: Mutex<Stored>,
}

impl Pipelines {
    pub fn create(&self, device: &wgpu::Device, desc: &wgpu::RenderPipelineDescriptor<'_>) -> wgpu::RenderPipeline {
        let base = device.create_render_pipeline(desc);
        let Some(depth) = &desc.depth_stencil else { return base };
        if depth.bias.slope_scale != 0.0 {
            let entry = Variants { desc: Descriptor::new(desc, depth), pipelines: [Some(base.clone()), None, None, None, None] };
            let mut stored = self.stored.lock().unwrap_or_else(|poison| poison.into_inner());
            let i = stored.groups.len();
            stored.index.insert(base.clone(), i);
            stored.groups.push(entry);
        }
        base
    }

    /// Compile each new scale once. The existing scoped pipeline workers also handle the
    /// backends whose devices only allow pipeline creation on the calling thread.
    pub fn select(&mut self, device: &wgpu::Device, pipelines: &mut [&mut wgpu::RenderPipeline], scale: Scale) {
        let stored = self.stored.get_mut().unwrap_or_else(|poison| poison.into_inner());
        let pending: Vec<_> = pipelines
            .iter()
            .filter_map(|p| {
                let i = *stored.index.get(*p)?;
                let e = &stored.groups[i];
                e.pipelines[scale.0].is_none().then_some((i, e))
            })
            .collect();
        if !pending.is_empty() {
            let built = crate::concurrent::scope(device, |jobs| {
                let jobs = pending
                    .chunks(pending.len().div_ceil(8))
                    .map(|chunk| jobs.spawn(move || chunk.iter().map(|(i, e)| (*i, e.desc.create(device, scale))).collect::<Vec<_>>()))
                    .collect::<Vec<_>>();
                jobs.into_iter().flat_map(|job| job.join()).collect::<Vec<_>>()
            });
            for (i, pipeline) in built {
                stored.index.insert(pipeline.clone(), i);
                stored.groups[i].pipelines[scale.0] = Some(pipeline);
            }
        }
        for pipeline in pipelines {
            if let Some(i) = stored.index.get(*pipeline)
                && let Some(selected) = &stored.groups[*i].pipelines[scale.0]
            {
                **pipeline = selected.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Scale;

    #[test]
    fn bias_uses_the_fitted_raster_size() {
        let logical = [800.0, 600.0];
        for (raster, factor) in
            [([400, 300], 1.0), ([800, 600], 1.0), ([1000, 750], 1.25), ([1175, 881], 1.5), ([1400, 1050], 1.75), ([1600, 1200], 2.0)]
        {
            for backend in [wgpu::Backend::Dx12, wgpu::Backend::Vulkan] {
                assert_eq!(Scale::for_raster(backend, logical, raster).factor(), factor);
            }
            let metal = Scale::for_raster(wgpu::Backend::Metal, logical, raster);
            assert_eq!(super::super::slope_gain(wgpu::Backend::Metal) * metal.factor(), 2.0);
        }
    }
}
