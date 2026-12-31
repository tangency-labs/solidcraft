//! Render pipelines made at start, or the first time they are drawn with.
//!
//! WebGL links a pipeline's program when the pipeline is made, on the page's one thread, and wgpu
//! asks for the link's result at once. Linking every pipeline before the first picture froze the
//! page for seconds (17 s of a first visit's 20 s on an Intel UHD 630), and an empty design draws
//! with few of them. So there a pipeline is made when a draw first asks for it, and kept
//! ([`at_first_use`]); every other device makes them all at start, as before.
//!
//! A pipeline with a depth bias by slope also has a variant for each [`Scale`] of a supersampled
//! picture ([`select`]).

use std::ops::Deref;
use std::sync::OnceLock;

use super::slope_bias::Scale;

/// Pipelines wait for their first use: in the browser on WebGL.
pub(crate) fn at_first_use(backend: wgpu::Backend, browser: bool) -> bool {
    browser && backend == wgpu::Backend::Gl
}

/// Makes a renderer's pipelines.
#[derive(Clone)]
pub(crate) struct Maker {
    device: wgpu::Device,
    at_first_use: bool,
    /// The pipelines made so far, by label and entry points, in the order they were made.
    #[cfg(test)]
    made: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl Maker {
    pub(crate) fn new(device: &wgpu::Device, at_first_use: bool) -> Maker {
        Maker {
            device: device.clone(),
            at_first_use,
            #[cfg(test)]
            made: Default::default(),
        }
    }

    /// The pipeline `desc` describes: made now, or at its first use ([`at_first_use`]).
    pub(crate) fn pipe(&self, desc: &wgpu::RenderPipelineDescriptor<'_>) -> Pipe {
        let pipe = self.later(desc);
        if !self.at_first_use {
            pipe.get();
        }
        pipe
    }

    /// The pipeline `desc` describes, made now on every device: a small one that a picture may
    /// first need while the view is moving.
    pub(crate) fn now(&self, desc: &wgpu::RenderPipelineDescriptor<'_>) -> Pipe {
        let pipe = self.later(desc);
        pipe.get();
        pipe
    }

    fn later(&self, desc: &wgpu::RenderPipelineDescriptor<'_>) -> Pipe {
        let recipe = Recipe {
            maker: self.clone(),
            label: desc.label.map(str::to_owned),
            layout: desc.layout.cloned(),
            vertex: Stage::new(desc.vertex.module, desc.vertex.entry_point, &desc.vertex.compilation_options),
            buffers: desc.vertex.buffers.iter().map(|b| b.as_ref().map(|b| (b.array_stride, b.step_mode, b.attributes.to_vec()))).collect(),
            primitive: desc.primitive,
            depth_stencil: desc.depth_stencil.clone(),
            multisample: desc.multisample,
            fragment: desc.fragment.as_ref().map(|f| (Stage::new(f.module, f.entry_point, &f.compilation_options), f.targets.to_vec())),
            multiview_mask: desc.multiview_mask,
            cache: desc.cache.cloned(),
        };
        Pipe { made: Default::default(), scale: Scale::ONE, recipe: Box::new(recipe) }
    }

    #[cfg(test)]
    pub(crate) fn made(&self) -> Vec<String> {
        self.made.lock().map(|m| m.clone()).unwrap_or_default()
    }
}

/// A render pipeline, made at most once for each scale of its slope bias. It dereferences to the
/// pipeline, making it if this is its first use, so a draw asks for it only where it has something
/// to draw with it: pass `&Pipe` on, not `&wgpu::RenderPipeline`, until then. A pipeline the device
/// refuses is reported as one refused at start is (an error scope, or the device's error handler).
pub(crate) struct Pipe {
    /// The pipeline for each scale, by [`Scale::index`].
    made: [OnceLock<wgpu::RenderPipeline>; Scale::COUNT],
    /// The scale it draws with now ([`select`]).
    scale: Scale,
    recipe: Box<Recipe>,
}

impl Pipe {
    fn get(&self) -> &wgpu::RenderPipeline {
        self.made[self.scale.index()].get_or_init(|| self.recipe.make(self.scale))
    }
}

/// Draw with `scale`'s bias from now on, in those of `pipes` that are biased by slope. The ones not
/// made for it yet are made now, alongside each other as at start, or where pipelines wait for
/// their first use, when a draw asks for them.
pub(crate) fn select(device: &wgpu::Device, pipes: &mut [&mut Pipe], scale: Scale) {
    for pipe in pipes.iter_mut().filter(|pipe| pipe.recipe.slopes()) {
        pipe.scale = scale;
    }
    let waiting: Vec<&Pipe> =
        pipes.iter().map(|pipe| &**pipe).filter(|pipe| !pipe.recipe.maker.at_first_use && pipe.made[pipe.scale.index()].get().is_none()).collect();
    if waiting.is_empty() {
        return;
    }
    // A job whose pipelines the device refuses is run again, so each run makes new ones.
    let built = crate::concurrent::scope(device, |jobs| {
        let jobs: Vec<_> = waiting
            .chunks(waiting.len().div_ceil(8))
            .map(|chunk| jobs.spawn(move || chunk.iter().map(|pipe| pipe.recipe.make(pipe.scale)).collect::<Vec<_>>()))
            .collect();
        jobs.into_iter().flat_map(|job| job.join()).collect::<Vec<_>>()
    });
    for (pipe, pipeline) in waiting.into_iter().zip(built) {
        pipe.made[pipe.scale.index()].get_or_init(|| pipeline);
    }
}

impl Deref for Pipe {
    type Target = wgpu::RenderPipeline;

    fn deref(&self) -> &wgpu::RenderPipeline {
        self.get()
    }
}

/// A [`wgpu::VertexBufferLayout`] that owns its attributes: stride, step and attributes.
type Buffer = (wgpu::BufferAddress, wgpu::VertexStepMode, Vec<wgpu::VertexAttribute>);

/// A [`wgpu::RenderPipelineDescriptor`] that owns what it names.
struct Recipe {
    maker: Maker,
    label: Option<String>,
    layout: Option<wgpu::PipelineLayout>,
    vertex: Stage,
    buffers: Vec<Option<Buffer>>,
    primitive: wgpu::PrimitiveState,
    depth_stencil: Option<wgpu::DepthStencilState>,
    multisample: wgpu::MultisampleState,
    fragment: Option<(Stage, Vec<Option<wgpu::ColorTargetState>>)>,
    multiview_mask: Option<std::num::NonZeroU32>,
    cache: Option<wgpu::PipelineCache>,
}

/// One shader stage of a [`Recipe`].
struct Stage {
    module: wgpu::ShaderModule,
    entry: Option<String>,
    constants: Vec<(String, f64)>,
    zero_memory: bool,
}

impl Stage {
    fn new(module: &wgpu::ShaderModule, entry: Option<&str>, options: &wgpu::PipelineCompilationOptions<'_>) -> Stage {
        Stage {
            module: module.clone(),
            entry: entry.map(str::to_owned),
            constants: options.constants.iter().map(|&(name, value)| (name.to_owned(), value)).collect(),
            zero_memory: options.zero_initialize_workgroup_memory,
        }
    }

    fn constants(&self) -> Vec<(&str, f64)> {
        self.constants.iter().map(|(name, value)| (name.as_str(), *value)).collect()
    }

    fn options<'a>(&self, constants: &'a [(&'a str, f64)]) -> wgpu::PipelineCompilationOptions<'a> {
        wgpu::PipelineCompilationOptions { constants, zero_initialize_workgroup_memory: self.zero_memory }
    }
}

impl Recipe {
    /// Whether its depth bias grows with the slope.
    fn slopes(&self) -> bool {
        self.depth_stencil.as_ref().is_some_and(|depth| depth.bias.slope_scale != 0.0)
    }

    /// The pipeline, with its slope bias scaled by `scale`.
    fn make(&self, scale: Scale) -> wgpu::RenderPipeline {
        #[cfg(test)]
        if let Ok(mut made) = self.maker.made.lock() {
            let fragment = self.fragment.as_ref().and_then(|(stage, _)| stage.entry.as_deref());
            made.push(format!(
                "{} {} {}",
                self.label.as_deref().unwrap_or_default(),
                self.vertex.entry.as_deref().unwrap_or_default(),
                fragment.unwrap_or_default()
            ));
        }
        let buffers: Vec<_> = self
            .buffers
            .iter()
            .map(|b| {
                b.as_ref().map(|(array_stride, step_mode, attributes)| wgpu::VertexBufferLayout {
                    array_stride: *array_stride,
                    step_mode: *step_mode,
                    attributes,
                })
            })
            .collect();
        let mut depth_stencil = self.depth_stencil.clone();
        if let Some(depth) = &mut depth_stencil {
            depth.bias.slope_scale *= scale.factor();
        }
        let vertex_constants = self.vertex.constants();
        let fragment_constants = self.fragment.as_ref().map(|(stage, _)| stage.constants()).unwrap_or_default();
        self.maker.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: self.label.as_deref(),
            layout: self.layout.as_ref(),
            vertex: wgpu::VertexState {
                module: &self.vertex.module,
                entry_point: self.vertex.entry.as_deref(),
                buffers: &buffers,
                compilation_options: self.vertex.options(&vertex_constants),
            },
            primitive: self.primitive,
            depth_stencil,
            multisample: self.multisample,
            fragment: self.fragment.as_ref().map(|(stage, targets)| wgpu::FragmentState {
                module: &stage.module,
                entry_point: stage.entry.as_deref(),
                targets,
                compilation_options: stage.options(&fragment_constants),
            }),
            multiview_mask: self.multiview_mask,
            cache: self.cache.as_ref(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::at_first_use;

    #[test]
    fn only_webgl_makes_pipelines_at_their_first_use() {
        assert!(at_first_use(wgpu::Backend::Gl, true));
        assert!(!at_first_use(wgpu::Backend::BrowserWebGpu, true));
        for desktop in [wgpu::Backend::Gl, wgpu::Backend::Vulkan, wgpu::Backend::Metal, wgpu::Backend::Dx12] {
            assert!(!at_first_use(desktop, false), "{desktop:?}");
        }
    }
}
