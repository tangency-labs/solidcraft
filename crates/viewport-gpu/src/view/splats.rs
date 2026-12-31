//! Gaussian splats: a cloud whose points are soft ellipsoids with a colour and an opacity (3D
//! Gaussian splatting, Kerbl et al. 2023), drawn blended over the opaque model. They are tested
//! against the model's depth and write none, so a body in front hides them and one inside them
//! shows through as far as the splats before it let it.
//!
//! Every splat is uploaded once, as a [`SPLAT_SIZE`] record in a storage buffer. Blending needs
//! them far to near, so an index buffer holds that order; it is sorted again on the CPU only when
//! the view turns (the order is by depth along the view, which moving or zooming does not change).
//! Only on a device with storage buffers in its vertex shaders ([`draws_splats`]).

use super::{GpuCloud, Tally};

/// Bytes per splat: its centre, its size, the six numbers of its shape over that size as 16-bit
/// fractions (xx, yx, yy, zx, zy, zz), and its colour.
pub const SPLAT_SIZE: usize = 32;

/// Append a splat's record: its centre and shape (mm) in the design, and its colour with its
/// opacity. The shape is the lower triangular factor `L` of its covariance `L Lᵀ`, as xx, yx, yy,
/// zx, zy, zz: rounded to 16 bits it still stands for a covariance, however thin the splat. Left
/// out, returning `false`, when a number in it is not finite or it has no size.
pub fn splat_record(out: &mut Vec<u8>, centre: [f32; 3], shape: [f64; 6], rgba: [u8; 4]) -> bool {
    let size = shape.iter().fold(0.0, |most: f64, v| most.max(v.abs()));
    let finite = centre.iter().all(|v| v.is_finite()) && shape.iter().all(|v| v.is_finite());
    if !finite || size <= 0.0 || size > f64::from(f32::MAX) {
        return false;
    }
    for v in centre {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(size as f32).to_le_bytes());
    for v in shape {
        let part = (v / size * 32767.0).round().clamp(-32767.0, 32767.0) as i16;
        out.extend_from_slice(&part.to_le_bytes());
    }
    out.extend_from_slice(&rgba);
    true
}

/// The splat shaders, appended to the viewport's (they use its uniform, section and colours).
const SHADER: &str = r#"
struct Splat {
    pos: vec3<f32>,
    size: f32,
    xx_yx: u32,
    yy_zx: u32,
    zy_zz: u32,
    rgba: u32,
};

@group(3) @binding(0) var<storage, read> splats: array<Splat>;

struct SplatOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) at: vec2<f32>, // from the centre, in standard deviations
    @location(1) @interpolate(flat) rgba: vec4<f32>,
};

// How far out a splat is drawn, in standard deviations.
const SPLAT_REACH: f32 = 3.0;
// The largest standard deviation on screen, in pixels: one beside the eye would cover the view.
const SPLAT_MAX_PX: f32 = 1024.0;
// The variance of a pixel's own square, added to the splat's: finer ones would fall between pixels.
const SPLAT_PIXEL: f32 = 0.0833;

@vertex
fn vs_splat(@builtin(vertex_index) vi: u32, @location(0) id: u32) -> SplatOut {
    var xs = array<f32, 6>(-1.0, 1.0, 1.0, -1.0, 1.0, -1.0);
    var ys = array<f32, 6>(-1.0, -1.0, 1.0, -1.0, 1.0, 1.0);
    let corner = vec2<f32>(xs[vi], ys[vi]) * SPLAT_REACH;
    let s = splats[id];
    var o: SplatOut;
    o.pos = vec4<f32>(0.0, 0.0, 0.0, -1.0);
    o.at = corner;
    o.rgba = unpack4x8unorm(s.rgba);
    let centre = u.vp * vec4<f32>(s.pos, 1.0);
    if (near_z(centre) <= 0.0 || centre.w <= 0.0 || clipped(s.pos)) { return o; }

    // The covariance on screen (pixels²), through the projection's derivative at the centre:
    // the same for a perspective view and an orthographic one.
    let row_x = vec3<f32>(u.vp[0].x, u.vp[1].x, u.vp[2].x);
    let row_y = vec3<f32>(u.vp[0].y, u.vp[1].y, u.vp[2].y);
    let row_w = vec3<f32>(u.vp[0].w, u.vp[1].w, u.vp[2].w);
    let ndc = centre.xy / centre.w;
    let half_px = 0.5 * u.screen.xy;
    let jx = (row_x - ndc.x * row_w) * (half_px.x / centre.w);
    let jy = (row_y - ndc.y * row_w) * (half_px.y / centre.w);
    let a = unpack2x16snorm(s.xx_yx);
    let b = unpack2x16snorm(s.yy_zx);
    let c = unpack2x16snorm(s.zy_zz);
    // The shape's columns, seen on screen.
    let shape = mat3x3<f32>(vec3<f32>(a.x, a.y, b.y), vec3<f32>(0.0, b.x, c.x), vec3<f32>(0.0, 0.0, c.y));
    let sx = (jx * shape) * s.size;
    let sy = (jy * shape) * s.size;
    let xx = dot(sx, sx) + SPLAT_PIXEL;
    let xy = dot(sx, sy);
    let yy = dot(sy, sy) + SPLAT_PIXEL;

    // Its ellipse: the long axis' direction, and the variance along each axis.
    let mid = 0.5 * (xx + yy);
    let off = length(vec2<f32>(0.5 * (xx - yy), xy));
    var long = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), xx >= yy);
    if (abs(xy) > 1e-6 * mid) { long = normalize(vec2<f32>(xy, mid + off - xx)); }
    let major = min(sqrt(mid + off), SPLAT_MAX_PX);
    let minor = min(sqrt(max(mid - off, SPLAT_PIXEL)), SPLAT_MAX_PX);
    let px = corner.x * major * long + corner.y * minor * vec2<f32>(-long.y, long.x);
    o.pos = vec4<f32>(centre.xy + px / half_px * centre.w, centre.z, centre.w);
    return o;
}

@fragment
fn fs_splat(o: SplatOut) -> @location(0) vec4<f32> {
    let d = dot(o.at, o.at);
    if (d > SPLAT_REACH * SPLAT_REACH) { discard; }
    let alpha = o.rgba.a * exp(-0.5 * d);
    if (alpha < 0.004) { discard; }
    return out_color(vec4<f32>(o.rgba.rgb, alpha));
}
"#;

/// Whether `device` can draw splats. Where it can't, a cloud's dots are drawn if it has them.
pub fn draws_splats(device: &wgpu::Device) -> bool {
    device.limits().max_storage_buffers_per_shader_stage > 0
}

/// The pipeline that draws splats.
pub(super) struct SplatPipe {
    layout: wgpu::BindGroupLayout,
    pipe: wgpu::RenderPipeline,
}

impl SplatPipe {
    /// `None` where the device can't. `viewport` is the viewport's shader source and layout.
    pub(super) fn new(
        device: &wgpu::Device,
        source: &str,
        viewport: &wgpu::BindGroupLayout,
        target: super::GpuTarget,
        depth: Option<wgpu::DepthStencilState>,
    ) -> Option<SplatPipe> {
        if !draws_splats(device) {
            return None;
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sc_splat"),
            source: wgpu::ShaderSource::Wgsl(format!("{source}\n{SHADER}").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sc_splat"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sc_splat"),
            bind_group_layouts: &[Some(viewport), None, None, Some(&layout)],
            immediate_size: 0,
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sc_splat"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_splat"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 4,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Uint32],
                })],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
            depth_stencil: depth,
            multisample: wgpu::MultisampleState { count: target.samples.max(1), mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_splat"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        Some(SplatPipe { layout, pipe })
    }
}

/// The shown clouds' splats on the GPU.
struct Uploaded {
    /// The clouds they are of, with their versions, in the frame's order.
    of: Vec<(u128, u64)>,
    /// Their records, one cloud's after another's.
    records: Vec<u8>,
    count: u32,
    /// The records bound for the shader, and the order they are drawn in. `None` when the device
    /// refused a buffer: the splats are then not drawn.
    buffers: Option<(wgpu::BindGroup, wgpu::Buffer)>,
    /// The direction toward the eye the order was sorted for.
    sorted_for: [f32; 3],
}

/// The clouds' splats on the GPU: held and sorted as one, since the splats of clouds that overlap
/// on screen blend far to near across the clouds too.
#[derive(Default)]
pub(super) struct SplatDraws {
    held: Option<Uploaded>,
}

impl SplatDraws {
    /// Upload the clouds' splats when a cloud came, went or changed, and put them far to near for
    /// a view whose direction toward the eye is `back`.
    pub(super) fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, pipe: Option<&SplatPipe>, clouds: &[GpuCloud], back: [f32; 3]) {
        let Some(pipe) = pipe else { return };
        let shown = || clouds.iter().filter(|c| c.splats.len() >= SPLAT_SIZE);
        let of: Vec<(u128, u64)> = shown().map(|c| (c.id, c.version)).collect();
        if of.is_empty() {
            self.held = None;
            return;
        }
        if self.held.as_ref().is_none_or(|u| u.of != of) {
            let limits = device.limits();
            let most = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size) as usize / SPLAT_SIZE;
            let have = shown().map(|c| c.splats.len() / SPLAT_SIZE).sum::<usize>();
            if have > most {
                log::warn!("{most} of {have} splats are drawn: the GPU binds no more at once");
            }
            let count = have.min(most);
            let mut records = Vec::with_capacity(count * SPLAT_SIZE);
            for c in shown() {
                let room = count - records.len() / SPLAT_SIZE;
                let of_cloud = c.splats.as_chunks::<SPLAT_SIZE>().0;
                records.extend_from_slice(of_cloud.get(..room).unwrap_or(of_cloud).as_flattened());
            }
            let buffers = buffers(device, pipe, &records, back).inspect_err(|e| log::warn!("{count} Gaussian splats are not drawn: {e}")).ok();
            self.held = Some(Uploaded { of, records, count: count as u32, buffers, sorted_for: back });
        }
        if let Some(u) = self.held.as_mut().filter(|u| u.sorted_for != back) {
            if let Some((_, order)) = &u.buffers {
                queue.write_buffer(order, 0, &order_bytes(&u.records, back));
            }
            u.sorted_for = back;
        }
    }

    pub(super) fn paint(&self, pass: &mut wgpu::RenderPass<'_>, pipe: Option<&SplatPipe>, tally: &Tally) {
        let (Some(pipe), Some(u)) = (pipe, &self.held) else { return };
        let Some((bind, order)) = &u.buffers else { return };
        pass.set_pipeline(&pipe.pipe);
        pass.set_bind_group(3, bind, &[]);
        pass.set_vertex_buffer(0, order.slice(..));
        pass.draw(0..6, 0..u.count);
        tally.triangles(6, u.count);
    }
}

/// The buffers that draw `records`, ordered for a view whose direction toward the eye is `back`.
fn buffers(device: &wgpu::Device, pipe: &SplatPipe, records: &[u8], back: [f32; 3]) -> crate::Result<(wgpu::BindGroup, wgpu::Buffer)> {
    let data = crate::buffer_init(device, "sc_splat", records, wgpu::BufferUsages::STORAGE)?;
    let usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
    let order = crate::buffer_init(device, "sc_splat_order", &order_bytes(records, back), usage)?;
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sc_splat"),
        layout: &pipe.layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: data.as_entire_binding() }],
    });
    Ok((bind, order))
}

/// [`far_to_near`] as the order buffer holds it.
fn order_bytes(records: &[u8], back: [f32; 3]) -> Vec<u8> {
    far_to_near(records, back).into_iter().flat_map(u32::to_le_bytes).collect()
}

/// Values of one half of a sort key.
const HALF: usize = 1 << 16;

/// The numbers of the splats in `records`, farthest first, for a view whose direction toward the
/// eye is `back`: a radix sort by the whole depth, its low half and then its high half, so that
/// one splat far from the rest does not put near ones out of order.
fn far_to_near(records: &[u8], back: [f32; 3]) -> Vec<u32> {
    let near: Vec<u32> = records
        .as_chunks::<SPLAT_SIZE>()
        .0
        .iter()
        .map(|r| {
            let [x0, x1, x2, x3, y0, y1, y2, y3, z0, z1, z2, z3, ..] = *r;
            let p = [[x0, x1, x2, x3], [y0, y1, y2, y3], [z0, z1, z2, z3]].map(f32::from_le_bytes);
            // Adding 0 makes -0 the 0 it equals.
            let bits = (p[0] * back[0] + p[1] * back[1] + p[2] * back[2] + 0.0).to_bits();
            // As whole numbers these are in the order of the depths, negative ones included.
            if bits >> 31 == 1 { !bits } else { bits | 1 << 31 }
        })
        .collect();
    let order: Vec<u32> = (0..near.len() as u32).collect();
    let by_low = sorted_by(&order, &near, |key| key as u16);
    sorted_by(&by_low, &near, |key| (key >> 16) as u16)
}

/// `order` sorted by `half` of each one's key, equal ones as they were.
fn sorted_by(order: &[u32], keys: &[u32], half: impl Fn(u32) -> u16) -> Vec<u32> {
    let of = |i: u32| usize::from(half(keys.get(i as usize).copied().unwrap_or(0)));
    let mut starts = vec![0u32; HALF + 1];
    for i in order {
        if let Some(n) = starts.get_mut(of(*i) + 1) {
            *n += 1;
        }
    }
    let mut sum = 0;
    for n in &mut starts {
        sum += *n;
        *n = sum;
    }
    let mut out = vec![0u32; order.len()];
    for i in order {
        if let Some(at) = starts.get_mut(of(*i)) {
            if let Some(slot) = out.get_mut(*at as usize) {
                *slot = *i;
            }
            *at += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ball(z: f32) -> Vec<u8> {
        let mut out = Vec::new();
        assert!(splat_record(&mut out, [0.0, 0.0, z], [1.0, 0.0, 1.0, 0.0, 0.0, 1.0], [255; 4]));
        assert_eq!(out.len(), SPLAT_SIZE);
        out
    }

    #[test]
    fn splats_are_ordered_far_to_near_from_either_side() {
        let records: Vec<u8> = [5.0, -20.0, 100.0, 7.0].into_iter().flat_map(ball).collect();
        assert_eq!(far_to_near(&records, [0.0, 0.0, 1.0]), [1, 0, 3, 2]);
        assert_eq!(far_to_near(&records, [0.0, 0.0, -1.0]), [2, 3, 0, 1]);
        // All at one depth: each once, in order.
        assert_eq!(far_to_near(&records, [1.0, 0.0, 0.0]), [0, 1, 2, 3]);
        assert!(far_to_near(&[], [0.0, 0.0, 1.0]).is_empty());
        // One far away leaves the order of those close together alone, below 0 too.
        let records: Vec<u8> = [1.0, 0.0, -1e-3, 1e8, -2e-3].into_iter().flat_map(ball).collect();
        assert_eq!(far_to_near(&records, [0.0, 0.0, 1.0]), [4, 2, 1, 0, 3]);
        assert_eq!(far_to_near(&records, [0.0, 0.0, -1.0]), [3, 0, 1, 2, 4]);
    }

    #[test]
    fn a_splat_with_no_size_or_a_bad_number_is_left_out() {
        let mut out = Vec::new();
        assert!(!splat_record(&mut out, [0.0; 3], [0.0; 6], [255; 4]));
        assert!(!splat_record(&mut out, [f32::NAN, 0.0, 0.0], [1.0; 6], [255; 4]));
        assert!(!splat_record(&mut out, [0.0; 3], [f64::INFINITY; 6], [255; 4]));
        assert!(out.is_empty());
    }

    /// How long a view turn's sort takes (`cargo test --profile profiling -- --ignored --nocapture`).
    #[test]
    #[ignore = "a measurement"]
    fn sort_time() {
        for n in [500_000u32, 1_000_000, 3_000_000] {
            let records: Vec<u8> = (0..n).flat_map(|i| ball((i.wrapping_mul(2_654_435_761) >> 12) as f32 * 0.01)).collect();
            let t = std::time::Instant::now();
            let order = far_to_near(&records, [0.3, 0.2, 0.93]);
            println!("{n} splats sorted in {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
            assert_eq!(order.len(), n as usize);
        }
    }
}
