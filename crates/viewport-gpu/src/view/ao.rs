//! The optional AO passes. Opaque model, preview and virtual ground triangles participate: their depth and
//! normal are drawn once into single-sample maps, the occlusion term of the surface they hold is
//! worked out per pixel of the maps (the triangles are not drawn again: that took as long as the
//! prepass itself) into a texture of the same size and blurred by depth (#9327), which the lit
//! fragment reads. The maps are independent of the window's MSAA, and the depth runs the same way
//! as the viewport's own buffer (see [`super::depth_compare`] and [`super::far_depth`]).
//! Depth testing chooses the nearest surface; an R32Uint colour attachment stores that depth's
//! bits for portable integer texel reads. GLSL cannot load from a depth texture, and float
//! colour attachments are not available on every GL adapter.

use super::{Batches, TriSource, color_layout, depth_compare, far_depth, instance_layout, planned_layout, shared_layout, tri_layout};

const TERM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
/// The normal map's format: 8 bits per axis is plenty to aim a hemisphere of samples, and it can
/// be drawn into on every adapter (float colour attachments cannot).
const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// What the opaque triangles are drawn with in one pass, by where they come from.
struct OpaquePipelines {
    built: wgpu::RenderPipeline,
    planned: wgpu::RenderPipeline,
    instanced: wgpu::RenderPipeline,
    instanced_flat: wgpu::RenderPipeline,
}

/// The maps at their current size. Group 2 of the shader is the depth map and a term: `bind` has
/// the blurred one for the lit pass, `blur_bind` the raw one for the blur.
pub(super) struct Maps {
    pub bind: wgpu::BindGroup,
    blur_bind: wgpu::BindGroup,
    depth: wgpu::TextureView,
    values: wgpu::TextureView,
    normals: wgpu::TextureView,
    raw: wgpu::TextureView,
    smooth: wgpu::TextureView,
}

/// A virtual receiver in the camera's up-axis frame. Geometry is built independently of the
/// model batches, so moving a preview never re-uploads unchanged model colours or vertices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundAo {
    bounds: solidcraft_viewport::vec::Bounds,
    height: f64,
    up: solidcraft_viewport::UpAxis,
    radius: f32,
}

impl GroundAo {
    pub(super) fn visible_from(&self, back: [f32; 3]) -> bool {
        if !back.iter().all(|v| v.is_finite()) {
            return false;
        }
        let cam = solidcraft_viewport::Camera { up: self.up, ..Default::default() };
        cam.to_frame(cad_values::Vec3::new(f64::from(back[0]), f64::from(back[1]), f64::from(back[2]))).z > 0.0
    }

    pub fn new(bounds: solidcraft_viewport::vec::Bounds, height: f64, up: solidcraft_viewport::UpAxis, radius: f32) -> Option<Self> {
        if bounds.is_empty() || !bounds.min.is_finite() || !bounds.max.is_finite() || !height.is_finite() || !radius.is_finite() || radius <= 0.0 {
            return None;
        }
        Some(Self { bounds, height, up, radius })
    }

    /// Two triangles (168 bytes), extended to cover an optional preview without moving the
    /// existing ground height. Invalid preview bounds are ignored.
    pub fn vertices(&self, preview: Option<solidcraft_viewport::vec::Bounds>) -> Vec<u8> {
        self.vertices_with_radius(preview, self.radius)
    }

    /// Cover the preview plus the current frame's sampling margin. Invalid radii draw nothing.
    pub fn vertices_with_radius(&self, preview: Option<solidcraft_viewport::vec::Bounds>, radius: f32) -> Vec<u8> {
        use cad_values::Vec3;
        if !radius.is_finite() || radius <= 0.0 {
            return Vec::new();
        }
        let cam = solidcraft_viewport::Camera { up: self.up, ..Default::default() };
        let mut coverage = self.bounds;
        if let Some(bb) = preview.filter(|b| !b.is_empty() && b.min.is_finite() && b.max.is_finite()) {
            for i in 0..8 {
                coverage.add(cam.to_frame(Vec3::new(
                    if i & 1 == 0 { bb.min.x } else { bb.max.x },
                    if i & 2 == 0 { bb.min.y } else { bb.max.y },
                    if i & 4 == 0 { bb.min.z } else { bb.max.z },
                )));
            }
        }
        let margin = f64::from(radius) * 2.0;
        let points = [
            Vec3::new(coverage.min.x - margin, coverage.min.y - margin, self.height),
            Vec3::new(coverage.max.x + margin, coverage.min.y - margin, self.height),
            Vec3::new(coverage.max.x + margin, coverage.max.y + margin, self.height),
            Vec3::new(coverage.min.x - margin, coverage.max.y + margin, self.height),
        ]
        .map(|p| cam.from_frame(p).to_f32());
        if !points.iter().flatten().all(|v| v.is_finite()) {
            return Vec::new();
        }
        let normal = cam.from_frame(Vec3::Z).to_f32();
        let mut bytes = Vec::with_capacity(6 * super::TRI_SIZE);
        for i in [0, 1, 2, 0, 2, 3] {
            for value in points[i].iter().chain(&normal) {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.extend_from_slice(&super::NO_VALUE.to_le_bytes());
        }
        bytes
    }
}

pub(super) struct Resources {
    pub layout: wgpu::BindGroupLayout,
    pub maps: Maps,
    size: [u32; 2],
    #[cfg(test)]
    recreations: u64,
    prepass: OpaquePipelines,
    term: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
}

fn maps(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, size: [u32; 2]) -> Maps {
    let view = |label, format, usage| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
            .create_view(&Default::default())
    };
    let drawn_and_read = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    // Never read, but wgpu makes a depth buffer that is only drawn to a renderbuffer on OpenGL, and
    // some drivers keep it attached when the scene's depth texture takes its place: the view then
    // stays empty (#39089).
    let depth = view("sc_ao_depth", wgpu::TextureFormat::Depth32Float, drawn_and_read);
    let values = view("sc_ao_values", wgpu::TextureFormat::R32Uint, drawn_and_read);
    let normals = view("sc_ao_normals", NORMAL_FORMAT, drawn_and_read);
    let raw = view("sc_ao_raw", TERM_FORMAT, drawn_and_read);
    let smooth = view("sc_ao_smooth", TERM_FORMAT, drawn_and_read);
    let group = |label, term| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&values) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(term) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&normals) },
            ],
        })
    };
    Maps { bind: group("sc_ao_lit", &smooth), blur_bind: group("sc_ao_blur", &raw), depth, values, normals, raw, smooth }
}

/// A term map as a pass's target, cleared to no occlusion.
fn term_target(view: &wgpu::TextureView) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
    })
}

/// The opaque triangles of each scene in `layers` (its group 0 bind and batches), as neither pass
/// counts them in the performance overlay.
fn draw_opaque(pass: &mut wgpu::RenderPass<'_>, pipelines: &OpaquePipelines, layers: &[(&wgpu::BindGroup, &Batches)]) {
    for &(bind, batch) in layers {
        pass.set_bind_group(0, bind, &[]);
        pass.set_pipeline(&pipelines.built);
        for tris in [&batch.tris, &batch.open_tris, &batch.ground_ao].into_iter().flatten() {
            for (buffer, count) in &tris.parts {
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..*count, 0..1);
            }
        }
        let uncounted = super::Tally::default();
        // The blocks' opaque triangles, for the same depth.
        for key in &batch.block_order {
            if let Some(block) = batch.blocks.get(key) {
                block.draw(pass, super::TriClass::Opaque, &uncounted);
            }
        }
        pass.set_pipeline(&pipelines.planned);
        for draw in batch.planned.iter().filter(|d| d.class == super::TriClass::Opaque) {
            pass.set_vertex_buffer(0, draw.mesh.vertices.slice(..));
            pass.set_vertex_buffer(1, draw.colors.slice(..));
            pass.set_index_buffer(draw.mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..draw.mesh.index_count, 0, 0..1);
        }
        // The placements in view, each at the level the lit pass draws it: through the lit pass's
        // indirect draws where the device has them. (Drawn one mesh at a time instead, a mesh the
        // indirect draws batch kept the placement lists its last unbatched cull left: every
        // placement at full detail, in view or not, which took longer than the lit pass.)
        batch.draw_instanced(pass, super::InstanceLook::Opaque, false, &pipelines.instanced, &pipelines.instanced_flat, &uncounted);
    }
}

impl Resources {
    /// The layout of the maps' bind groups, which the lit pipelines' layout includes.
    pub fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        let entry = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sc_ao_maps"),
            entries: &[
                entry(0, wgpu::TextureSampleType::Uint),
                entry(1, wgpu::TextureSampleType::Float { filterable: false }),
                entry(2, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        })
    }

    /// The passes' pipelines and 1 x 1 stand-in maps, bound with `layout` ([`Resources::layout`]).
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::BindGroupLayout,
        module: &wgpu::ShaderModule,
        reversed: bool,
    ) -> Self {
        let layout = layout.clone();
        let prepass_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sc_ao_prepass"),
            bind_group_layouts: &[Some(uniform)],
            immediate_size: 0,
        });
        let term_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sc_ao_term"),
            bind_group_layouts: &[Some(uniform), None, Some(&layout)],
            immediate_size: 0,
        });
        let built = [Some(tri_layout())];
        let evaluated = [Some(planned_layout()), Some(color_layout())];
        let placed = [Some(shared_layout()), Some(instance_layout())];
        let target = |format| [Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::RED })];
        let depth_and_normal = prepass_targets();
        let opaque = |label, layout: &wgpu::PipelineLayout, fragment: &str, depth_write_enabled, compare| {
            let pipeline = |source: TriSource| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module,
                        entry_point: Some(source.entry()),
                        buffers: match source {
                            TriSource::Built => &built[..],
                            TriSource::Planned => &evaluated[..],
                            TriSource::Instanced | TriSource::InstancedFlat => &placed[..],
                        },
                        compilation_options: Default::default(),
                    },
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(depth_write_enabled),
                        depth_compare: Some(depth_compare(reversed, compare)),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState::default(),
                    fragment: Some(wgpu::FragmentState {
                        module,
                        entry_point: Some(&source.fragment(fragment)),
                        targets: &depth_and_normal,
                        compilation_options: Default::default(),
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            };
            OpaquePipelines {
                built: pipeline(TriSource::Built),
                planned: pipeline(TriSource::Planned),
                instanced: pipeline(TriSource::Instanced),
                instanced_flat: pipeline(TriSource::InstancedFlat),
            }
        };
        let prepass = opaque("sc_ao_prepass", &prepass_layout, "fs_ao_depth", true, wgpu::CompareFunction::Less);
        // The term once per pixel of the maps, from the depth and normal the prepass left there.
        let screen = |label, fragment| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&term_layout),
                vertex: wgpu::VertexState { module, entry_point: Some("vs_ao_blur"), buffers: &[], compilation_options: Default::default() },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(fragment),
                    targets: &target(TERM_FORMAT),
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let term = screen("sc_ao_term", "fs_ao_term_screen");
        let blur = screen("sc_ao_blur", "fs_ao_blur");
        let maps = maps(device, &layout, [1, 1]);
        Self {
            layout,
            maps,
            size: [1, 1],
            #[cfg(test)]
            recreations: 0,
            prepass,
            term,
            blur,
        }
    }

    #[cfg(test)]
    pub(super) fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        radius: f32,
        size_px: [f32; 2],
        reversed: bool,
        layers: &[(&wgpu::BindGroup, &Batches)],
        timer: Option<&super::pass_times::PassTimer>,
    ) {
        let enabled = radius.is_finite() && radius > 0.0;
        // Run the AO prepass, term and blur at half viewport resolution (capped at 1024 per side);
        // normalized coordinates and bilateral upsampling align them with the full-res lit pass.
        let size = target_size(enabled, size_px, device.limits().max_texture_dimension_2d);
        if size != self.size {
            self.maps = maps(device, &self.layout, size);
            self.size = size;
            #[cfg(test)]
            {
                self.recreations += 1;
            }
        }
        // The blur reads the frame's uniform through the first scene's bind (the model's).
        let Some(&(first, _)) = layers.first().filter(|_| enabled) else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sc_ao_prepass"),
            color_attachments: &[
                Some(wgpu::RenderPassColorAttachment {
                    view: &self.maps.values,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: f64::from(far_depth(reversed).to_bits()), g: 0.0, b: 0.0, a: 0.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                }),
                // No surface (alpha 0) where nothing is drawn.
                Some(wgpu::RenderPassColorAttachment {
                    view: &self.maps.normals,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                }),
            ],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.maps.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(far_depth(reversed)), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: timer.and_then(|t| t.writes("sc_ao_prepass")),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        draw_opaque(&mut pass, &self.prepass, layers);
        drop(pass);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sc_ao_term"),
            color_attachments: &[term_target(&self.maps.raw)],
            depth_stencil_attachment: None,
            timestamp_writes: timer.and_then(|t| t.writes("sc_ao_term")),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.term);
        pass.set_bind_group(0, first, &[]);
        pass.set_bind_group(2, &self.maps.bind, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sc_ao_blur"),
            color_attachments: &[term_target(&self.maps.smooth)],
            depth_stencil_attachment: None,
            timestamp_writes: timer.and_then(|t| t.writes("sc_ao_blur")),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.blur);
        pass.set_bind_group(0, first, &[]);
        pass.set_bind_group(2, &self.maps.blur_bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The prepass's two targets: its depth (as bits) and its normal. Both have the same write mask
/// and no blend. OpenGL below 4.0 has one write mask and one blend for all of a pipeline's targets
/// (NVIDIA's Linux driver gives wgpu OpenGL 3.3), and wgpu refuses a pipeline whose targets differ
/// there. `R32Uint` has the red channel alone, so writing every channel writes the same values.
fn prepass_targets() -> [Option<wgpu::ColorTargetState>; 2] {
    let target = |format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL });
    [target(wgpu::TextureFormat::R32Uint), target(NORMAL_FORMAT)]
}

fn target_size(enabled: bool, pixels: [f32; 2], device_limit: u32) -> [u32; 2] {
    if !enabled {
        return [1, 1];
    }
    let limit = device_limit.clamp(1, 1024);
    let pixels = pixels.map(|s| if s.is_finite() { (s.max(1.0) * 0.5).ceil().max(1.0) } else { 1.0 });
    let scale = (limit as f32 / pixels[0].max(pixels[1])).min(1.0);
    pixels.map(|s| (s * scale).ceil().clamp(1.0, limit as f32) as u32)
}

#[cfg(test)]
mod tests {
    use super::{GroundAo, prepass_targets, target_size};

    /// OpenGL below 4.0 cannot give a pipeline's targets different write masks or blends, and
    /// wgpu refuses such a pipeline there, as on NVIDIA's Linux driver (OpenGL 3.3).
    #[test]
    fn the_prepass_targets_share_one_write_mask_and_blend() {
        let [depth, normal] = prepass_targets().map(|target| target.expect("the prepass has two targets"));
        assert_eq!(depth.write_mask, normal.write_mask);
        assert_eq!(depth.blend, normal.blend);
    }

    #[test]
    fn receiver_visibility_follows_the_camera_side_in_both_up_axes() {
        use cad_values::Vec3;
        let bounds = solidcraft_viewport::vec::Bounds { min: Vec3::ZERO, max: Vec3::new(3.0, 4.0, 12.0) };
        for up in [solidcraft_viewport::UpAxis::Y, solidcraft_viewport::UpAxis::Z] {
            let cam = solidcraft_viewport::Camera { up, ..Default::default() };
            let ground = GroundAo::new(bounds, 0.0, up, 1.0).unwrap();
            assert!(ground.visible_from(cam.from_frame(Vec3::Z).to_f32()));
            assert!(!ground.visible_from(cam.from_frame(-Vec3::Z).to_f32()));
            assert!(!ground.visible_from(cam.from_frame(Vec3::X).to_f32()));
            assert!(!ground.visible_from([f32::NAN; 3]));
        }
    }

    #[test]
    fn a_growing_preview_keeps_the_current_sampling_margin_at_the_fixed_ground_height() {
        use cad_values::Vec3;
        use solidcraft_viewport::vec::Bounds;
        let bounds = Bounds { min: Vec3::ZERO, max: Vec3::new(3.0, 4.0, 12.0) };
        let ground = GroundAo::new(bounds, -0.014, solidcraft_viewport::UpAxis::Z, 1.0).unwrap();
        let preview = Bounds { min: Vec3::new(100.0, 200.0, -40.0), max: Vec3::new(103.0, 204.0, -28.0) };
        let mut drawn = Bounds::EMPTY;
        for vertex in ground.vertices_with_radius(Some(preview), 10.0).as_chunks::<{ crate::view::TRI_SIZE }>().0 {
            let read = |i| f64::from(f32::from_le_bytes(vertex[i..i + 4].try_into().unwrap()));
            drawn.add(Vec3::new(read(0), read(4), read(8)));
        }
        assert_eq!((drawn.min.x, drawn.min.y, drawn.max.x, drawn.max.y), (-20.0, -20.0, 123.0, 224.0));
        assert!((drawn.min.z + 0.014).abs() < 1e-6 && (drawn.max.z + 0.014).abs() < 1e-6);
        assert_eq!(ground.vertices(Some(preview)), ground.vertices_with_radius(Some(preview), 1.0));
        for radius in [f32::NAN, f32::INFINITY, -1.0, 0.0] {
            assert!(ground.vertices_with_radius(Some(preview), radius).is_empty());
        }
    }
    #[test]
    fn depth_map_is_bounded_and_released_when_disabled() {
        assert_eq!(target_size(true, [6000.0, 3000.0], 8192), [1024, 512]);
        assert_eq!(target_size(true, [6000.0, 3000.0], 1024), [1024, 512]);
        assert_eq!(target_size(true, [6000.0, 3000.0], 512), [512, 256]);
        assert_eq!(target_size(false, [6000.0, 3000.0], 8192), [1, 1]);
        assert_eq!(target_size(true, [f32::NAN, f32::INFINITY], 8192), [1, 1]);
        assert_eq!(target_size(true, [0.0, -1.0], 8192), [1, 1]);
    }

    #[test]
    fn half_res_size_handles_odd_dimensions_and_aspect_ratios() {
        assert_eq!(target_size(true, [1920.0, 1080.0], 8192), [960, 540]);
        assert_eq!(target_size(true, [1921.0, 1081.0], 8192), [961, 541]);
        assert_eq!(target_size(true, [3.0, 5.0], 8192), [2, 3]);
        assert_eq!(target_size(true, [1.0, 1.0], 8192), [1, 1]);
        assert_eq!(target_size(true, [2048.0, 1024.0], 8192), [1024, 512]);
        assert_eq!(target_size(true, [3840.0, 2160.0], 8192), [1024, 576]);
        assert_eq!(target_size(true, [2560.0, 1440.0], 8192), [1024, 576]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn prepare_recreates_maps_on_resize_and_releases_when_disabled() {
        let Some((adapter, _)) = crate::select::pick(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let Ok((device, _queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        })) else {
            return;
        };
        let mut renderer = crate::view::Renderer::new(
            &device,
            crate::view::GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false },
            None,
        );
        assert_eq!(renderer.ao.size(), [1, 1]);
        assert_eq!(renderer.ao.recreations, 0);

        let mut encoder = device.create_command_encoder(&Default::default());
        renderer.ao.prepare(&device, &mut encoder, 4.0, [1920.0, 1080.0], false, &[], None);
        assert_eq!(renderer.ao.size(), [960, 540]);
        assert_eq!(renderer.ao.recreations, 1);

        renderer.ao.prepare(&device, &mut encoder, 4.0, [1921.0, 1081.0], false, &[], None);
        assert_eq!(renderer.ao.size(), [961, 541]);
        assert_eq!(renderer.ao.recreations, 2);

        renderer.ao.prepare(&device, &mut encoder, 4.0, [1921.0, 1081.0], false, &[], None);
        assert_eq!(renderer.ao.size(), [961, 541]);
        assert_eq!(renderer.ao.recreations, 2);

        renderer.ao.prepare(&device, &mut encoder, 0.0, [1921.0, 1081.0], false, &[], None);
        assert_eq!(renderer.ao.size(), [1, 1]);
        assert_eq!(renderer.ao.recreations, 3);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn ao_tap_rejects_foreground_taps_over_a_distant_background_gap() {
        let (_, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let make = |label, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: 2, height: 2, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let depth = make("test_ao_depth", wgpu::TextureFormat::R32Uint, usage);
        let map = make("test_ao_map", super::TERM_FORMAT, usage);
        let normal = make("test_ao_normal", super::NORMAL_FORMAT, wgpu::TextureUsages::TEXTURE_BINDING);
        let fg_d = 0.2_f32.to_bits();
        let bg_d = 0.8005_f32.to_bits();
        let mut depth_bytes = Vec::with_capacity(16);
        for d in [fg_d, fg_d, fg_d, bg_d] {
            depth_bytes.extend_from_slice(&d.to_le_bytes());
        }
        queue.write_texture(
            depth.as_image_copy(),
            &depth_bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8), rows_per_image: Some(2) },
            wgpu::Extent3d { width: 2, height: 2, depth_or_array_layers: 1 },
        );
        queue.write_texture(
            map.as_image_copy(),
            &[128u8, 128, 128, 255],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(2), rows_per_image: Some(2) },
            wgpu::Extent3d { width: 2, height: 2, depth_or_array_layers: 1 },
        );
        let layout = super::Resources::layout(&device);
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view(&depth)) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view(&map)) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&view(&normal)) },
            ],
        });
        let source = format!(
            "{}\n\
            @fragment\n\
            fn fs_test_ao_tap() -> @location(0) vec4<f32> {{\n\
                let all_fg = ao_tap(vec2<i32>(0, 0), 0.25, 0.8, 0.001, false)\n\
                    + ao_tap(vec2<i32>(1, 0), 0.25, 0.8, 0.001, false)\n\
                    + ao_tap(vec2<i32>(0, 1), 0.25, 0.8, 0.001, false)\n\
                    + ao_tap(vec2<i32>(0, 0), 0.25, 0.8, 0.001, false);\n\
                let o_fg = select(1.0, all_fg.x / all_fg.y, all_fg.y > 1e-6);\n\
                let mixed = ao_tap(vec2<i32>(0, 0), 0.25, 0.8, 0.001, false)\n\
                    + ao_tap(vec2<i32>(1, 0), 0.25, 0.8, 0.001, false)\n\
                    + ao_tap(vec2<i32>(0, 1), 0.25, 0.8, 0.001, false)\n\
                    + ao_tap(vec2<i32>(1, 1), 0.25, 0.8, 0.001, false);\n\
                let o_mixed = select(1.0, mixed.x / mixed.y, mixed.y > 1e-6);\n\
                return vec4<f32>(o_fg, o_mixed, 0.0, 1.0);\n\
            }}\n",
            crate::view::SHADER
        );
        let module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("test_ao_tap"), source: wgpu::ShaderSource::Wgsl(source.into()) });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[None, None, Some(&layout)],
            immediate_size: 0,
        });
        let target_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test_ao_tap_out"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = view(&target_tex);
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_ao_blur"), buffers: &[], compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_test_ao_tap"),
                targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(2, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            target_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &read,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(1) },
            },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let px = read.slice(..).get_mapped_range().map(|m| m[..4].to_vec()).unwrap_or_default();
        assert_eq!(px[0], 255, "all-foreground taps across a distant gap must fall back to unoccluded (1.0), got {px:?}");
        assert_eq!(px[1], 255, "matching background tap must be preserved while foreground taps are rejected, got {px:?}");
    }
}
