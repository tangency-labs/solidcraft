//! Cached ground coverage from the viewport's existing GPU geometry. The mask is independent
//! of the viewing camera; a bounded separable Gaussian is recomputed only when casters change.

use cad_values::Vec3;
use solidcraft_viewport::vec::Bounds;
use solidcraft_viewport::{Camera, UpAxis};

use super::{
    Batch, Batches, IMG_SIZE, LevelDraw, Tally, TriClass, color_layout, instance_layout, planned_layout, scene_bind, shared_layout, tri_layout,
};

const SIZE: u32 = 256;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "projected_shadow_measurement.rs"]
mod measurement;

#[derive(Clone)]
pub struct Projection {
    coverage: Bounds,
    height: f64,
    up: UpAxis,
    axes: [[f32; 4]; 2],
    corners: [[f32; 3]; 4],
    pub fallback: Vec<u8>,
    opacity: f32,
}

impl Projection {
    /// Bounds and height follow the existing ellipse, in the camera's up-axis frame.
    /// Blur sigma is 5 texels (about 2% of the model span), independent of caster height.
    pub fn new(coverage: Bounds, height: f64, cam: &Camera, opacity: f32, fallback: Vec<u8>) -> Option<Self> {
        if coverage.is_empty() || !coverage.min.is_finite() || !coverage.max.is_finite() || !height.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return None;
        }
        let size = coverage.max - coverage.min;
        let span = size.x.max(size.y);
        if !span.is_finite() || span <= 0.0 {
            return None;
        }
        // More than the 16-texel filter support on every edge: the image border stays clear.
        let extent = span * 1.2;
        let c = coverage.center();
        let lo = [c.x - extent * 0.5, c.y - extent * 0.5];
        let z = height;
        let corners = [
            Vec3::new(lo[0], lo[1], z),
            Vec3::new(lo[0] + extent, lo[1], z),
            Vec3::new(lo[0] + extent, lo[1] + extent, z),
            Vec3::new(lo[0], lo[1] + extent, z),
        ]
        .map(|p| cam.from_frame(p).to_f32());
        let u = cam.from_frame(Vec3::X) / extent;
        let v = cam.from_frame(Vec3::Y) / extent;
        let axes = [[u.x as f32, u.y as f32, u.z as f32, (-lo[0] / extent) as f32], [v.x as f32, v.y as f32, v.z as f32, (-lo[1] / extent) as f32]];
        if !corners.iter().flatten().chain(axes.iter().flatten()).all(|x| x.is_finite()) {
            return None;
        }
        Some(Self { coverage, height, up: cam.up, axes, corners, fallback, opacity })
    }

    /// Expand only projection parameters for a preview; no unchanged model batch is rebuilt.
    pub(super) fn with_preview(&self, preview: Option<Bounds>) -> Option<Self> {
        let bb = preview.filter(|b| !b.is_empty() && b.min.is_finite() && b.max.is_finite())?;
        let cam = Camera { up: self.up, ..Default::default() };
        let mut coverage = self.coverage;
        for i in 0..8 {
            coverage.add(cam.to_frame(Vec3::new(
                if i & 1 == 0 { bb.min.x } else { bb.max.x },
                if i & 2 == 0 { bb.min.y } else { bb.max.y },
                if i & 4 == 0 { bb.min.z } else { bb.max.z },
            )));
        }
        Self::new(coverage, self.height, &cam, self.opacity, Vec::new())
    }

    pub(super) fn visible(&self, back: [f32; 3]) -> bool {
        let normal = Camera { up: self.up, ..Default::default() }.from_frame(Vec3::Z).to_f32();
        back.iter().zip(normal).map(|(a, b)| a * b).sum::<f32>() > 0.0
    }
}

pub(super) struct Resources {
    #[cfg(test)]
    generation: u64,
    mask: wgpu::TextureView,
    horizontal: wgpu::TextureView,
    output: wgpu::TextureView,
    mask_bind: wgpu::BindGroup,
    horizontal_bind: wgpu::BindGroup,
    pub bind: wgpu::BindGroup,
    mask_uniform: wgpu::Buffer,
    mask_uniform_bind: wgpu::BindGroup,
    preview_uniform: wgpu::Buffer,
    preview_uniform_bind: wgpu::BindGroup,
    moving_uniform: wgpu::Buffer,
    moving_uniform_bind: wgpu::BindGroup,
    directions: [wgpu::BindGroup; 2],
    mask_pipeline: wgpu::RenderPipeline,
    planned_pipeline: wgpu::RenderPipeline,
    instanced_pipeline: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    pub quad: Option<Batch>,
    /// The quad's corners, then the placements of each instanced draw in draw order: kept from
    /// one `prepare` to the next and written again, a buffer made only when there is none or it
    /// is too small. Made anew each time, they ran a software WebGPU adapter out of buffer
    /// memory (#32073).
    pub(super) kept: Kept,
}

/// GPU buffers kept from one shadow `prepare` to the next, by slot: the quad at 0, each
/// instanced draw's placements at 1 and on. A slot holds only what was kept at that slot, in
/// whatever order the slots are kept (#32530).
#[derive(Default)]
pub(super) struct Kept {
    buffers: Vec<Option<wgpu::Buffer>>,
    /// Buffers made, for the tests.
    #[cfg(test)]
    pub(super) made: u64,
}

impl Resources {
    /// Three RGBA8 images, 768 KiB total. No depth image, compute shader or copied body mesh.
    pub fn new(device: &wgpu::Device, image_layout: &wgpu::BindGroupLayout, palette_layout: &wgpu::BindGroupLayout) -> Option<Self> {
        if device.limits().max_texture_dimension_2d < SIZE {
            return None;
        }
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sc_shadow_uniform"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        // A buffer the device refuses (out of memory, lost device) leaves the view without a
        // ground shadow rather than panicking.
        let uniform = |bytes: &[u8]| {
            let buffer = crate::buffer_init(device, "sc_shadow_uniform", bytes, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST).ok()?;
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sc_shadow_uniform"),
                layout: &uniform_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
            });
            Some((buffer, bind))
        };
        let (mask_uniform, mask_uniform_bind) = uniform(&[0; 112 + 16 * super::MAX_SECTION_PLANES])?;
        let (preview_uniform, preview_uniform_bind) = uniform(&[0; 112 + 16 * super::MAX_SECTION_PLANES])?;
        let (moving_uniform, moving_uniform_bind) = uniform(&[0; 112 + 16 * super::MAX_SECTION_PLANES])?;
        let [Some(across), Some(down)] = [[1.0f32 / SIZE as f32, 0.0, 0.0, 0.0], [0.0, 1.0 / SIZE as f32, 0.0, 0.0]]
            .map(|direction| uniform(&direction.into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>()).map(|(_, bind)| bind))
        else {
            return None;
        };
        let directions = [across, down];
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sc_shadow_linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let image = || {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("sc_shadow_mask"),
                size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | if cfg!(test) { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() },
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sc_shadow_image"),
                layout: image_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                ],
            });
            (view, bind)
        };
        let (mask, mask_bind) = image();
        let (horizontal, horizontal_bind) = image();
        let (output, bind) = image();
        let mask_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sc_shadow_mask"),
            source: wgpu::ShaderSource::Wgsl(MASK_SHADER.replace("CLIP_PLANES", &super::MAX_SECTION_PLANES.to_string()).into()),
        });
        let blur_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sc_shadow_blur"),
            source: wgpu::ShaderSource::Wgsl(BLUR_SHADER.into()),
        });
        let mask_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sc_shadow_mask"),
            bind_group_layouts: &[Some(&uniform_layout), Some(palette_layout)],
            immediate_size: 0,
        });
        let blur_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sc_shadow_blur"),
            bind_group_layouts: &[Some(image_layout), Some(&uniform_layout)],
            immediate_size: 0,
        });
        let make =
            |layout: &wgpu::PipelineLayout, shader: &wgpu::ShaderModule, vertex, fragment, buffers: &[Option<wgpu::VertexBufferLayout<'_>>]| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("sc_ground_shadow"),
                    layout: Some(layout),
                    vertex: wgpu::VertexState { module: shader, entry_point: Some(vertex), buffers, compilation_options: Default::default() },
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: shader,
                        entry_point: Some(fragment),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            blend: if fragment == "fs_mask" {
                                let component = wgpu::BlendComponent {
                                    src_factor: wgpu::BlendFactor::One,
                                    dst_factor: wgpu::BlendFactor::One,
                                    operation: wgpu::BlendOperation::Max,
                                };
                                Some(wgpu::BlendState { color: component, alpha: component })
                            } else {
                                None
                            },
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: Default::default(),
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            };
        let mask_pipeline = make(&mask_layout, &mask_shader, "vs_mask", "fs_mask", &[Some(tri_layout())]);
        let planned_pipeline = make(&mask_layout, &mask_shader, "vs_mask", "fs_mask", &[Some(planned_layout()), Some(color_layout())]);
        let instanced_pipeline = make(&mask_layout, &mask_shader, "vs_mask_inst", "fs_mask", &[Some(shared_layout()), Some(instance_layout())]);
        let blur = make(&blur_layout, &blur_shader, "vs_blur", "fs_blur", &[]);
        Some(Self {
            #[cfg(test)]
            generation: 0,
            mask,
            horizontal,
            output,
            mask_bind,
            horizontal_bind,
            bind,
            mask_uniform,
            mask_uniform_bind,
            preview_uniform,
            preview_uniform_bind,
            moving_uniform,
            moving_uniform_bind,
            directions,
            mask_pipeline,
            planned_pipeline,
            instanced_pipeline,
            blur,
            quad: None,
            kept: Kept::default(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        projection: &Projection,
        clip: [[f32; 4]; super::MAX_SECTION_PLANES],
        batches: [&Batches; 2],
        preview_offset: [f32; 3],
        moving: Option<(&Batches, [[f32; 4]; 4])>,
        fallback_bind: &wgpu::BindGroup,
        motions: &super::Motions,
    ) {
        #[cfg(test)]
        {
            self.generation = self.generation.saturating_add(1);
        }
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let range = motions.range();
        let motion_range = [range[0], range[1], 0.0, 0.0];
        let bytes = |transform: &[[f32; 4]; 4]| {
            projection
                .axes
                .iter()
                .flatten()
                .chain(clip.iter().flatten())
                .chain(transform.iter().flatten())
                .chain(&motion_range)
                .flat_map(|x| x.to_le_bytes())
                .collect::<Vec<_>>()
        };
        queue.write_buffer(&self.mask_uniform, 0, &bytes(&identity));
        let preview_model =
            [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [preview_offset[0], preview_offset[1], preview_offset[2], 1.0]];
        queue.write_buffer(&self.preview_uniform, 0, &bytes(&preview_model));
        if let Some((_, transform)) = &moving {
            queue.write_buffer(&self.moving_uniform, 0, &bytes(transform));
        }
        let [model, preview] = batches;
        // Preview ghosts show removed material or a body's old position.
        let batches: Vec<_> = [(model, &self.mask_uniform_bind, true), (preview, &self.preview_uniform_bind, false)]
            .into_iter()
            .chain(moving.map(|(batch, _)| (batch, &self.moving_uniform_bind, true)))
            .collect();
        // Shadow coverage uses every placement, independent of the viewing camera's culling
        // and LOD. Only the small placement records are copied; triangle buffers stay shared.
        let mut used = 0;
        let mut placements: Vec<Vec<LevelDraw>> = Vec::with_capacity(batches.len());
        for (batch, _, _) in &batches {
            let mut draws = Vec::new();
            for draw in &batch.instanced {
                let Some(level) = draw.levels.first() else { continue };
                let Some(instances) = self.kept.keep(device, queue, 1 + used, "sc_shadow_instances", &draw.placements) else { continue };
                used += 1;
                draws.push(LevelDraw {
                    tris: level.tris.clone(),
                    src: level.src.clone(),
                    flat: level.flat,
                    error: 0.0,
                    instances,
                    count: u32::try_from(draw.placements.len() / super::INSTANCE_SIZE).unwrap_or(u32::MAX),
                });
            }
            placements.push(draws);
        }
        {
            let mut pass = pass(encoder, &self.mask);
            for ((batch, mask_bind, casts_ghost), placements) in batches.into_iter().zip(&placements) {
                pass.set_bind_group(0, mask_bind, &[]);
                pass.set_bind_group(1, scene_bind(batch, fallback_bind), &[]);
                pass.set_pipeline(&self.mask_pipeline);
                for triangles in
                    [&batch.tris, &batch.open_tris, &batch.glass, &batch.trans].into_iter().chain(casts_ghost.then_some(&batch.ghost)).flatten()
                {
                    for (buffer, count) in &triangles.parts {
                        pass.set_vertex_buffer(0, buffer.slice(..));
                        pass.draw(0..*count, 0..1);
                    }
                }
                let uncounted = Tally::default();
                for key in &batch.block_order {
                    if let Some(block) = batch.blocks.get(key) {
                        for class in [TriClass::Opaque, TriClass::Glass, TriClass::Faded] {
                            block.draw_runs(&mut pass, block.class(class), None, &uncounted);
                        }
                    }
                }
                pass.set_pipeline(&self.planned_pipeline);
                for draw in &batch.planned {
                    pass.set_vertex_buffer(0, draw.mesh.vertices.slice(..));
                    pass.set_vertex_buffer(1, draw.colors.slice(..));
                    pass.set_index_buffer(draw.mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..draw.mesh.index_count, 0, 0..1);
                }
                pass.set_pipeline(&self.instanced_pipeline);
                for level in placements {
                    level.draw(&mut pass, &uncounted);
                }
            }
        }
        for (target, source, direction) in
            [(&self.horizontal, &self.mask_bind, &self.directions[0]), (&self.output, &self.horizontal_bind, &self.directions[1])]
        {
            let mut pass = pass(encoder, target);
            pass.set_pipeline(&self.blur);
            pass.set_bind_group(0, source, &[]);
            pass.set_bind_group(1, direction, &[]);
            pass.draw(0..3, 0..1);
        }
        let mut quad = Vec::with_capacity(6 * IMG_SIZE);
        let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        for i in [0, 1, 2, 0, 2, 3] {
            for value in projection.corners[i].iter().chain(&uv[i]).chain(std::iter::once(&projection.opacity)) {
                quad.extend_from_slice(&value.to_le_bytes());
            }
            quad.extend_from_slice(&super::UNMOVED_SLOT.to_le_bytes());
        }
        self.quad = self
            .kept
            .keep(device, queue, 0, "sc_shadow_quad", &quad)
            .map(|buffer| Batch { parts: vec![(buffer, u32::try_from(quad.len() / IMG_SIZE).unwrap_or(0))], chunk: quad.len() });
        // A buffer no draw took this time is let go, not kept for a later frame.
        self.kept.buffers.truncate(used + 1);
    }
}

impl Kept {
    /// `bytes` in kept buffer `i`: written into the one there when it is large enough, else a
    /// buffer made for it (not mapped, so writable later) in its place.
    fn keep(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, i: usize, label: &str, bytes: &[u8]) -> Option<wgpu::Buffer> {
        if bytes.is_empty() {
            return None;
        }
        let align = wgpu::COPY_BUFFER_ALIGNMENT as usize;
        let mut padded = bytes.to_vec();
        padded.resize(bytes.len().div_ceil(align) * align, 0);
        if let Some(buffer) = self.buffers.get(i).and_then(Option::as_ref).filter(|b| b.size() >= padded.len() as u64) {
            queue.write_buffer(buffer, 0, &padded);
            return Some(buffer.clone());
        }
        let buffer = super::buffer_write(device, queue, label, &padded, wgpu::BufferUsages::VERTEX)?;
        #[cfg(test)]
        {
            self.made += 1;
        }
        if self.buffers.len() <= i {
            self.buffers.resize(i + 1, None);
        }
        if let Some(slot) = self.buffers.get_mut(i) {
            *slot = Some(buffer.clone());
        }
        Some(buffer)
    }

    /// Whether the buffer kept at slot 0 (the quad) is also kept at another slot, for the tests.
    #[cfg(test)]
    pub(super) fn first_is_shared(&self) -> bool {
        let Some(Some(first)) = self.buffers.first() else { return false };
        self.buffers.iter().skip(1).flatten().any(|b| b == first)
    }
}

fn pass<'a>(encoder: &'a mut wgpu::CommandEncoder, view: &'a wgpu::TextureView) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("sc_ground_shadow"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

// Gaussian sigma=5, support ±16 texels. Each adjacent pair uses one bilinear fetch at its
// weighted centre, exactly reproducing the dense discrete convolution (17 texture fetches).
pub(super) const MASK_SHADER: &str = r#"
struct Mask { u: vec4<f32>, v: vec4<f32>, clip: array<vec4<f32>, CLIP_PLANES>, model: mat4x4<f32>, motion_range: vec4<f32> };
@group(0) @binding(0) var<uniform> mask: Mask;
@group(1) @binding(1) var pal: texture_2d<u32>;
@group(1) @binding(7) var motions: texture_2d<f32>;
struct M { @builtin(position) pos: vec4<f32>, @location(0) wp: vec3<f32>, @location(1) a:f32 };
fn projected(p: vec3<f32>, c: u32, placement: u32) -> M {
    let entry = textureLoad(pal, vec2<i32>(i32(c & 2047u), i32(c >> 11u)), 0).xy;
    let slot = select((entry.y >> 8u) & 0xffffu, placement, placement != 0u);
    var moved = p;
    if (f32(slot) >= mask.motion_range.x && f32(slot) < mask.motion_range.y) {
        let at = vec2<i32>(i32(slot & 511u) * 3, i32(slot >> 9u));
        let point = vec4<f32>(p, 1.0);
        moved += vec3<f32>(dot(textureLoad(motions, at, 0), point),
            dot(textureLoad(motions, at + vec2<i32>(1, 0), 0), point),
            dot(textureLoad(motions, at + vec2<i32>(2, 0), 0), point));
    }
    let q = mask.model * vec4<f32>(moved,1.0); var o: M;
    let color = entry.x;
    o.pos = vec4<f32>(dot(mask.u,q)*2.0-1.0, dot(mask.v,q)*2.0-1.0, 0.0, 1.0);
    o.wp=q.xyz; o.a=f32((color >> 24u) & 255u) / 255.0; return o;
}
@vertex fn vs_mask(@location(0) p: vec3<f32>, @location(2) c:u32) -> M {
    return projected(p, c, 0u);
}
@vertex fn vs_mask_inst(@location(0) p: vec3<f32>, @location(3) a: vec4<f32>, @location(4) b: vec4<f32>, @location(5) c: vec4<f32>, @location(6) color: u32, @location(9) motion: u32) -> M {
    let q = vec4<f32>(p, 1.0);
    return projected(vec3<f32>(dot(a,q),dot(b,q),dot(c,q)), color, motion);
}
@fragment fn fs_mask(i:M) -> @location(0) vec4<f32> {
    for (var k = 0u; k < CLIP_PLANES; k++) {
        let clip = mask.clip[k];
        if (length(clip.xyz)>0.5 && dot(clip.xyz,i.wp)>clip.w) { discard; }
    }
    return vec4<f32>(0.0,0.0,0.0,i.a);
}
"#;
pub(super) const BLUR_SHADER: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
@group(1) @binding(0) var<uniform> direction: vec4<f32>;
struct B { @builtin(position) pos:vec4<f32>, @location(0) uv:vec2<f32> };
@vertex fn vs_blur(@builtin(vertex_index) i:u32) -> B {
    let x=f32((i<<1u)&2u); let y=f32(i&2u); var o:B;
    o.pos=vec4<f32>(x*2.0-1.0,1.0-y*2.0,0.0,1.0); o.uv=vec2<f32>(x,y); return o;
}
@fragment fn fs_blur(i:B) -> @location(0) vec4<f32> {
    const offsets=array<f32,8>(1.48500450,3.46505705,5.44522076,7.42555748,9.40612690,11.38698582,13.36818758,15.34978145);
    const weights=array<f32,8>(0.15200668,0.12470146,0.08731414,0.05217913,0.02661346,0.01158481,0.00430376,0.00136448);
    var a=0.07986417*textureSample(src,smp,i.uv).a;
    for(var k=0; k<8; k=k+1) {
        let offset=direction.xy*offsets[k];
        a=a+weights[k]*(textureSample(src,smp,i.uv+offset).a+textureSample(src,smp,i.uv-offset).a);
    }
    return vec4<f32>(0.0,0.0,0.0,a);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn shadow_cache_reuses_camera_motion_refreshes_clipping_and_releases_disabled_images() -> Result<(), Box<dyn std::error::Error>> {
        use super::super::{Frame, GpuScene, GpuTarget, Renderer};
        use std::sync::{Arc, Mutex};
        let (adapter, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(device) => device,
            Err(e @ crate::GpuError::NoAdapter(_)) => {
                crate::test_env::skip_unless_required(crate::test_env::required(), &e);
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        eprintln!("shadow cache adapter: {:?}", adapter.get_info());
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let target = GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false };
        let mut renderer = Renderer::new(&device, target, None);
        let bounds = Bounds { min: Vec3::new(-1.0, -1.0, 1.0), max: Vec3::new(1.0, 1.0, 2.0) };
        let mut scene = GpuScene {
            projected_shadow: Some(Arc::new(Projection::new(bounds, 0.99, &Camera::default(), 0.3, Vec::new()).ok_or("projection rejected")?)),
            ..Default::default()
        };
        for point in [[-1.0, -1.0, 1.0], [1.0, -1.0, 1.0], [0.0, 1.0, 1.0]] {
            let color = scene.color([150, 150, 150, 255]);
            assert!(std::sync::Arc::make_mut(&mut scene.palette).set_motion(color, 1));
            scene.tri(point, [0.0, 0.0, 1.0], color);
        }
        let empty = || Arc::new(Mutex::new(None));
        let mut frame = Frame {
            product_lights: None,
            upload_error: None,
            product: false,
            key: 1,
            slot: Arc::new(Mutex::new(Some(scene))),
            sketch_key: 0,
            sketch_slot: empty(),
            grid_key: 0,
            grid_slot: Default::default(),
            hl_key: 0,
            hl_slot: empty(),
            pv_key: 0,
            pv_slot: empty(),
            pv_hide: false,
            pv_offset: [0.0; 3],
            preview_bounds: None,
            view_proj: Camera::default().view_proj(1.0, 10.0).to_f32(),
            turned_depth: None,
            back: [0.0, 0.0, 1.0],
            size_px: [256.0; 2],
            clip: [[0.0; 4]; super::super::MAX_SECTION_PLANES],
            clip_hatch: [0; super::super::MAX_SECTION_PLANES],
            selection_all: false,
            cap: [0.0; 4],
            images: Vec::new(),
            clouds: Vec::new(),
            analysis: [0.0; 8],
            analysis_colors: [0.0; 44],
            access: None,
            outline: false,
            eye: [0.0; 4],
            ao_radius: 0.0,
            ao_samples: crate::view::AO_SAMPLES,
            hover_tint: [0.0; 3],
            hover_body: None,
            selection_tint: [0.0; 3],
            hatch: Default::default(),
            sky: [0.0; 4],
            ssaa: 1.0,
            moving: None,
            motions: Default::default(),
            ground: None,
            occlusion: false,
            coarse_lod_px: None,
            edge_px: crate::view::EDGE_PX,
        };
        let centre = std::cell::Cell::new(0.0);
        let mut prepare = |frame: &Frame| -> Result<Option<u64>, Box<dyn std::error::Error>> {
            let mut encoder = device.create_command_encoder(&Default::default());
            renderer.prepare(&device, &queue, &mut encoder, frame);
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("shadow mask regression"),
                size: u64::from(SIZE * SIZE * 4),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            if let Some(shadow) = &renderer.pic.shadow {
                encoder.copy_texture_to_buffer(
                    shadow.mask.texture().as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &readback,
                        layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE * 4), rows_per_image: None },
                    },
                    wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
                );
            }
            let submitted = queue.submit([encoder.finish()]);
            device.poll(wgpu::PollType::Wait { submission_index: Some(submitted), timeout: Some(std::time::Duration::from_secs(30)) })?;
            if renderer.pic.shadow.is_some() {
                let (send, receive) = std::sync::mpsc::channel();
                readback.slice(..).map_async(wgpu::MapMode::Read, move |result| {
                    let _ = send.send(result);
                });
                device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(30)) })?;
                receive.recv()??;
                let bytes = readback.slice(..).get_mapped_range()?;
                let (sum, count) = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .enumerate()
                    .filter(|(_, pixel)| pixel[3] > 0)
                    .fold((0_u64, 0_u64), |(sum, count), (i, _)| (sum + i as u64 % u64::from(SIZE), count + 1));
                centre.set(sum as f64 / count.max(1) as f64);
                drop(bytes);
                readback.unmap();
            }
            Ok(renderer.pic.shadow.as_ref().map(|s| s.generation))
        };
        assert_eq!(prepare(&frame)?, Some(1));
        frame.back = [0.0, 0.0, -1.0];
        assert_eq!(prepare(&frame)?, Some(1), "looking below the ground must retain the cached mask");
        frame.back = [0.0, 0.0, 1.0];
        assert_eq!(prepare(&frame)?, Some(1));
        frame.view_proj = Camera { yaw: 1.0, ..Default::default() }.view_proj(1.0, 10.0).to_f32();
        frame.size_px = [512.0; 2];
        assert_eq!(prepare(&frame)?, Some(1));
        let original_centre = centre.get();
        let mut moving = GpuScene::default();
        let color = moving.color([150, 150, 150, 255]);
        for point in [[-1.0, -1.0, 1.0], [1.0, -1.0, 1.0], [0.0, 1.0, 1.0]] {
            moving.tri(point, [0.0, 0.0, 1.0], color);
        }
        frame.moving = Some(super::super::MovingLayer {
            key: 17,
            slot: Arc::new(Mutex::new(Some(moving))),
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
        });
        assert_eq!(prepare(&frame)?, Some(2));
        frame.moving.as_mut().ok_or("moving layer missing")?.transform[3][0] = 0.4;
        assert_eq!(prepare(&frame)?, Some(3), "the same moving geometry at a new position refreshes the mask");
        assert!(centre.get() > original_centre + 5.0, "the moving caster must change actual mask pixels");
        assert_eq!(prepare(&frame)?, Some(3), "a still moving layer reuses its mask");
        frame.moving = None;
        assert_eq!(prepare(&frame)?, Some(4));
        assert!((centre.get() - original_centre).abs() < 1e-6, "ending the drag removes its caster");
        let preview = |ghost| {
            let mut scene = GpuScene::default();
            let color = scene.color([150, 150, 150, 255]);
            for point in [[0.25, -0.8, 1.0], [1.1, -0.8, 1.0], [1.0, 0.8, 1.0]] {
                if ghost {
                    scene.ghost_tri(point, [0.0, 0.0, 1.0], color);
                } else {
                    scene.tri(point, [0.0, 0.0, 1.0], color);
                }
            }
            Arc::new(Mutex::new(Some(scene)))
        };
        frame.pv_key += 1;
        frame.pv_slot = preview(true);
        assert_eq!(prepare(&frame)?, Some(5));
        assert!((centre.get() - original_centre).abs() < 1e-6, "removed material must not cast a preview shadow");
        frame.pv_key += 1;
        frame.pv_slot = preview(false);
        assert_eq!(prepare(&frame)?, Some(6));
        assert!(centre.get() > original_centre + 5.0, "solid preview geometry must still cast a shadow");
        frame.clip[0] = [1.0, 0.0, 0.0, 0.0];
        assert_eq!(prepare(&frame)?, Some(7));
        frame.pv_key += 1;
        frame.preview_bounds = Some(Bounds { min: Vec3::new(100.0, 0.0, -20.0), max: Vec3::new(103.0, 4.0, -8.0) });
        assert_eq!(prepare(&frame)?, Some(8));
        frame.pv_key += 1;
        frame.pv_slot = empty();
        frame.preview_bounds = None;
        frame.clip = [[0.0; 4]; super::super::MAX_SECTION_PLANES];
        assert_eq!(prepare(&frame)?, Some(9));
        let unmoved_centre = centre.get();
        frame.motions = super::super::Motions::new([(1, [[1.0, 0.0, 0.0, 0.2], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]])]);
        assert_eq!(prepare(&frame)?, Some(10));
        assert!(centre.get() > unmoved_centre + 5.0, "a palette motion moves the existing caster without a scene upload");
        assert_eq!(prepare(&frame)?, Some(10), "an unchanged motion reuses the coverage");
        frame.motions = Default::default();
        assert_eq!(prepare(&frame)?, Some(11));
        assert!((centre.get() - unmoved_centre).abs() < 1e-6, "ending the motion restores the caster");
        frame.clip[1] = [1.0, 0.0, 0.0, 0.0];
        assert_eq!(prepare(&frame)?, Some(12));
        assert!(centre.get() < unmoved_centre - 5.0, "later section planes clip the mask too");
        frame.key += 1;
        frame.slot = Arc::new(Mutex::new(Some(GpuScene::default())));
        assert_eq!(prepare(&frame)?, None);
        if let Some(error) = pollster::block_on(scope.pop()) {
            return Err(error.to_string().into());
        }
        Ok(())
    }

    #[test]
    fn projection_keeps_the_original_ground_height_and_maps_both_up_axes() {
        for up in [UpAxis::Z, UpAxis::Y] {
            let cam = Camera { up, ..Default::default() };
            for bottom in [-20.0, 20.0] {
                let mut coverage = Bounds { min: Vec3::new(-1.5, -2.0, bottom), max: Vec3::new(1.5, 2.0, bottom + 12.0) };
                coverage.add(Vec3::new(100.0, 0.0, -40.0));
                coverage.add(Vec3::new(103.0, 4.0, -28.0));
                let p = Projection::new(coverage, bottom - 0.014, &cam, 0.3, Vec::new()).unwrap();
                for (corner, expected) in p.corners.iter().zip([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]) {
                    let point = Vec3::new(f64::from(corner[0]), f64::from(corner[1]), f64::from(corner[2]));
                    assert!((cam.to_frame(point).z - (bottom - 0.014)).abs() < 1e-5);
                    for (axis, uv) in p.axes.iter().zip(expected) {
                        let value = axis[0] * corner[0] + axis[1] * corner[1] + axis[2] * corner[2] + axis[3];
                        assert!((value - uv).abs() < 1e-5);
                    }
                }
            }
        }
        assert!(Projection::new(Bounds::EMPTY, 0.0, &Camera::default(), 0.3, Vec::new()).is_none());
    }

    /// A device that refuses buffers (here, a destroyed one) leaves the view without a ground
    /// shadow, instead of `create_buffer_init`'s panic "Failed to get mapped range" (#11427).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn destroyed_device_leaves_no_ground_shadow_instead_of_panicking() {
        let (_adapter, device, _queue) = match crate::open_own_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(e @ crate::GpuError::NoAdapter(_)) if crate::test_env::skip_unless_required(crate::test_env::required(), &e) => return,
            Err(e) => panic!("the test needs a GPU: {e}"),
        };
        let target =
            super::super::GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false };
        let renderer = super::super::Renderer::new(&device, target, None);
        device.destroy();
        assert!(crate::buffer_init(&device, "destroyed", &[0; 16], wgpu::BufferUsages::UNIFORM).is_err(), "the helper reports the refused buffer");
        assert!(Resources::new(&device, &renderer.image_bgl, &renderer.uniform_bgl.layout).is_none());
    }
}
