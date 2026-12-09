//! A live screen's shader (`screen@0.1` with a `"kind": "screen"` shader, `shaders@0.2`): the
//! picture a screen shows, drawn on the GPU from the plugin's latest frame, or by the shader alone.
//!
//! The shader draws into a small target the size of the screen's picture, off the view's own
//! passes, and the picture is read back: the face shows it as it shows a frame, and the Render
//! workspace's ray tracers get the same pixels. Only a running screen with a shader does any of
//! this; nothing else in the view changes.

use std::sync::{Arc, Mutex, PoisonError};

use egui_wgpu::wgpu;
use solidcraft_engine::plugin::shader::{FIRST_TEXTURE_BINDING, HOST_UNIFORM_BYTES, SCREEN_FRAME_BINDING, ShaderKind};

/// The picture's format: the shader returns linear colour, the bytes read back are sRGB, as frames are.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// A picture read back: its size and straight sRGB RGBA, rows top to bottom.
pub(crate) type Picture = ([u32; 2], Vec<u8>);

/// The shader of one running screen: loading, ready, or refused.
pub(crate) enum Effect {
    #[cfg_attr(any(target_os = "ios", target_os = "android"), allow(dead_code))]
    Loading(crate::plugin_shaders::Pending),
    Ready(Box<Ready>),
    Failed,
}

/// A screen shader built for the window's GPU.
pub(crate) struct Ready {
    key: String,
    shader: solidcraft_engine::plugin::shader::Shader,
    animated: bool,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    samplers: [wgpu::Sampler; 2],
    textures: Vec<wgpu::TextureView>,
    /// The frame's texture, its size, and the bind group that reads it.
    frame: Option<([u32; 2], wgpu::Texture, wgpu::BindGroup)>,
    target: wgpu::Texture,
    size: [u32; 2],
    readback: wgpu::Buffer,
    /// What the last draw used: the frame's version and the uniforms. The same again is not redrawn.
    drawn: Option<(u64, Vec<u8>)>,
    /// When the last draw was, in seconds of the screen's run.
    drawn_at: f64,
    /// The read back picture, once the GPU has it.
    mapped: Arc<Mutex<Option<bool>>>,
    in_flight: bool,
}

/// Start loading `plugin`'s screen shader `shader` off the window thread.
#[cfg_attr(any(target_os = "ios", target_os = "android"), allow(dead_code))]
pub(crate) fn load(ctx: &egui::Context, rs: &egui_wgpu::RenderState, folder: String, plugin: &str, shader: &str) -> Effect {
    let pending: crate::plugin_shaders::Pending = Arc::default();
    let (slot, repaint, key, limit) = (pending.clone(), ctx.clone(), format!("{plugin}/{shader}"), rs.device.limits().max_texture_dimension_2d);
    let spawned = std::thread::Builder::new().name(format!("plugin-screen-shader-{plugin}")).spawn(move || {
        let result = crate::plugin_shaders::load(folder, key, Default::default(), limit);
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
        repaint.request_repaint();
    });
    if spawned.is_err() {
        return Effect::Failed;
    }
    Effect::Loading(pending)
}

impl Effect {
    /// Build a shader that finished loading. An error says why it can't be drawn.
    pub(crate) fn poll(&mut self, rs: &egui_wgpu::RenderState, key: &str, size: [u32; 2]) -> Result<(), String> {
        let Effect::Loading(pending) = self else { return Ok(()) };
        let Some(done) = pending.lock().unwrap_or_else(PoisonError::into_inner).take() else { return Ok(()) };
        match done.and_then(|loaded| build(rs, key, loaded, size)) {
            Ok(ready) => {
                *self = Effect::Ready(Box::new(ready));
                Ok(())
            }
            Err(error) => {
                *self = Effect::Failed;
                Err(error)
            }
        }
    }
}

impl Ready {
    /// Whether a draw is due: a new frame, other settings, or (animated) the next step at `rate`.
    fn due(&self, version: u64, uniforms: &[u8], time: f64, rate: u32) -> bool {
        match &self.drawn {
            None => true,
            Some((drawn, _)) if *drawn != version => true,
            Some((_, drawn)) => {
                let settings = |u: &[u8]| u[HOST_UNIFORM_BYTES - 16..].to_vec();
                settings(drawn) != settings(uniforms) || (self.animated && time - self.drawn_at >= 1.0 / f64::from(rate.max(1)))
            }
        }
    }

    /// Draw the picture from `frame` (none: a transparent 1 x 1 one) at `time` seconds of the
    /// screen's run, if one is due and the last one has been read back. Returns the last picture
    /// read back, if a new one is ready.
    pub(crate) fn step(
        &mut self,
        rs: &egui_wgpu::RenderState,
        frame: Option<(u64, [u32; 2], &[u8])>,
        time: f64,
        rate: u32,
        settings: &std::collections::BTreeMap<String, f32>,
    ) -> Option<Picture> {
        let picture = self.collect(rs);
        if self.in_flight {
            return picture;
        }
        const NONE: &[u8] = &[0, 0, 0, 0];
        let (version, frame_size, rgba) = frame.unwrap_or((0, [1, 1], NONE));
        let values = self.shader.setting_values(|id| settings.get(&format!("{}/{id}", self.key)).copied());
        let uniforms = uniforms(self.size, (time % 3600.0) as f32, values);
        if !self.due(version, &uniforms, time, rate) {
            return picture;
        }
        let device = &rs.device;
        if self.frame.as_ref().is_none_or(|(size, _, _)| *size != frame_size) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("sc_plugin_screen_frame"),
                size: extent(frame_size),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let group = self.group(device, &view);
            self.frame = Some((frame_size, texture, group));
        }
        let Some((_, texture, group)) = &self.frame else { return picture };
        if rgba.len() == frame_size[0] as usize * frame_size[1] as usize * 4 {
            rs.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                rgba,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * frame_size[0]), rows_per_image: Some(frame_size[1]) },
                extent(frame_size),
            );
        }
        rs.queue.write_buffer(&self.uniforms, 0, &uniforms);
        let view = self.target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("sc_plugin_screen") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sc_plugin_screen"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &self.target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded_row(self.size[0])), rows_per_image: Some(self.size[1]) },
            },
            extent(self.size),
        );
        rs.queue.submit([encoder.finish()]);
        let mapped = self.mapped.clone();
        *mapped.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.readback.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            *mapped.lock().unwrap_or_else(PoisonError::into_inner) = Some(result.is_ok());
        });
        self.in_flight = true;
        self.drawn = Some((version, uniforms));
        self.drawn_at = time;
        picture
    }

    /// The picture of the last draw, once the GPU has finished it (never waits for it).
    fn collect(&mut self, rs: &egui_wgpu::RenderState) -> Option<Picture> {
        if !self.in_flight {
            return None;
        }
        let _ = rs.device.poll(wgpu::PollType::Poll);
        let done = self.mapped.lock().unwrap_or_else(PoisonError::into_inner).take()?;
        self.in_flight = false;
        if !done {
            return None;
        }
        let [w, h] = self.size;
        let (row, padded) = (w as usize * 4, padded_row(w) as usize);
        let mut out = Vec::with_capacity(row * h as usize);
        if let Ok(view) = self.readback.slice(..).get_mapped_range() {
            for y in 0..h as usize {
                out.extend_from_slice(view.get(y * padded..y * padded + row).unwrap_or_default());
            }
        }
        self.readback.unmap();
        (out.len() == row * h as usize).then_some((self.size, out))
    }

    /// Whether the picture is redrawn by time as well as by frames.
    pub(crate) fn animated(&self) -> bool {
        self.animated
    }

    /// Whether a draw is waiting for the GPU.
    pub(crate) fn in_flight(&self) -> bool {
        self.in_flight
    }

    fn group(&self, device: &wgpu::Device, frame: &wgpu::TextureView) -> wgpu::BindGroup {
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: self.uniforms.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.samplers[0]) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.samplers[1]) },
        ];
        for (i, view) in self.textures.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry { binding: FIRST_TEXTURE_BINDING + i as u32, resource: wgpu::BindingResource::TextureView(view) });
        }
        entries.push(wgpu::BindGroupEntry { binding: SCREEN_FRAME_BINDING, resource: wgpu::BindingResource::TextureView(frame) });
        device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("sc_plugin_screen"), layout: &self.layout, entries: &entries })
    }
}

fn extent([width, height]: [u32; 2]) -> wgpu::Extent3d {
    wgpu::Extent3d { width, height, depth_or_array_layers: 1 }
}

/// A row of the read back picture, padded as copies to a buffer need.
fn padded_row(width: u32) -> u32 {
    (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT
}

/// `ScHost` for a screen: the picture's size, the time, scale 1, no camera, neutral colours, and
/// the settings. Its layout is `solidcraft_engine::plugin::shader::PRELUDE`'s.
pub(crate) fn uniforms(size: [u32; 2], time: f32, settings: [f32; solidcraft_engine::plugin::shader::MAX_SETTINGS]) -> Vec<u8> {
    let mut f: Vec<f32> = vec![size[0] as f32, size[1] as f32, time, 1.0];
    f.extend([0.0; 12]);
    // top, bottom, accent and text: black, black, white, white; dark.
    f.extend([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0]);
    f.extend([1.0, 0.0, 0.0, 0.0]);
    f.extend(settings);
    debug_assert_eq!(f.len() * 4, HOST_UNIFORM_BYTES);
    f.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The pipeline, target and read back buffer for `loaded`, made under error scopes: a module this
/// graphics card refuses is an error here, never a crash.
fn build(rs: &egui_wgpu::RenderState, key: &str, loaded: crate::plugin_shaders::Loaded, size: [u32; 2]) -> Result<Ready, String> {
    if loaded.kind != ShaderKind::Screen {
        return Err("not a screen shader".into());
    }
    let device = &rs.device;
    let scopes = [wgpu::ErrorFilter::Validation, wgpu::ErrorFilter::OutOfMemory, wgpu::ErrorFilter::Internal].map(|f| device.push_error_scope(f));
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sc_plugin_screen"),
        source: wgpu::ShaderSource::Wgsl(loaded.wgsl.as_str().into()),
    });
    let texture = |binding: u32| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let sampler = |binding: u32| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    };
    let mut entries = vec![
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        },
        sampler(1),
        sampler(2),
    ];
    entries.extend((0..loaded.textures.len()).map(|i| texture(FIRST_TEXTURE_BINDING + i as u32)));
    entries.push(texture(SCREEN_FRAME_BINDING));
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("sc_plugin_screen"), entries: &entries });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sc_plugin_screen"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = crate::plugin_shaders::make_pipeline(device, &module, &pipeline_layout, "sc_fragment", FORMAT);
    let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sc_plugin_screen"),
        size: HOST_UNIFORM_BYTES as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let make_sampler = |mode: wgpu::AddressMode| {
        device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sc_plugin_screen"),
            address_mode_u: mode,
            address_mode_v: mode,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        })
    };
    let samplers = [make_sampler(wgpu::AddressMode::ClampToEdge), make_sampler(wgpu::AddressMode::Repeat)];
    let textures = loaded.textures.iter().map(|levels| crate::plugin_shaders::upload(device, &rs.queue, levels)).collect();
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sc_plugin_screen_picture"),
        size: extent(size),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sc_plugin_screen_readback"),
        size: u64::from(padded_row(size[0])) * u64::from(size[1]),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut error = None;
    for scope in scopes.into_iter().rev() {
        if let Some(e) = pollster::block_on(scope.pop()) {
            error = Some(e.to_string());
        }
    }
    if let Some(error) = error {
        return Err(error);
    }
    Ok(Ready {
        key: key.to_owned(),
        animated: loaded.animated,
        shader: loaded.shader,
        pipeline,
        layout,
        uniforms,
        samplers,
        textures,
        frame: None,
        target,
        size,
        readback,
        drawn: None,
        drawn_at: 0.0,
        mapped: Arc::default(),
        in_flight: false,
    })
}

#[cfg(test)]
mod tests {
    /// The host's uniforms are the size `ScHost` is, with the picture's size, the time and the
    /// settings where the prelude reads them.
    #[test]
    fn a_screen_shader_reads_its_size_time_and_settings() {
        let bytes = super::uniforms([960, 600], 2.5, [0.25, 0.5, 0.75, 1.0]);
        assert_eq!(bytes.len(), solidcraft_engine::plugin::shader::HOST_UNIFORM_BYTES);
        let at = |i: usize| f32::from_le_bytes([bytes[i * 4], bytes[i * 4 + 1], bytes[i * 4 + 2], bytes[i * 4 + 3]]);
        assert_eq!((at(0), at(1), at(2)), (960.0, 600.0, 2.5));
        assert_eq!((at(36), at(37), at(38), at(39)), (0.25, 0.5, 0.75, 1.0));
    }

    #[test]
    fn read_back_rows_are_padded_for_the_copy() {
        assert_eq!(super::padded_row(64), 256);
        assert_eq!(super::padded_row(65), 512);
        assert_eq!(super::padded_row(960), 3840);
    }
}
