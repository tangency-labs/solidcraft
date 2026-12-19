//! The viewport's procedural pattern (the WGSL `pat_color` and `pat_height`) against the CPU's
//! (`pattern::sample` and `pattern::height`), at the same points: the shader and its CPU
//! reference show one pattern.

use solidcraft_viewport::pattern::{self, Field, Layer, Pattern, PatternShade, Stop, Warp};
use wgpu::util::DeviceExt;

const WGSL: &str = include_str!("../shaders/pattern.wgsl");

const PROBE: &str = r#"
@group(0) @binding(0) var<storage, read> rec: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> pts: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> out: array<vec4<f32>>;
fn procedure_texel(slot: u32, k: u32) -> vec4<f32> { return rec[k]; }
fn seen_by(i: u32) -> f32 {
    return max(length(pat_step(1u, pts[3u * i + 1u].xyz)), length(pat_step(1u, pts[3u * i + 2u].xyz)));
}
@compute @workgroup_size(64)
fn colour(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (3u * i >= arrayLength(&pts)) { return; }
    out[i] = pat_color(1u, pat_point(1u, pts[3u * i].xyz), seen_by(i));
}
@compute @workgroup_size(64)
fn relief(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (3u * i >= arrayLength(&pts)) { return; }
    let head = pat(1u, 3u);
    let shape = pat(1u, 4u);
    out[i] = vec4<f32>(pat_height(pat_point(1u, pts[3u * i].xyz), u32(head.x), seen_by(i), shape.w, shape.x), 0.0, 0.0, 0.0);
}
"#;

/// Three patterns that use every part of the model between them: rings with a sharp edge, warps
/// and layers; soft bands; plain stretched noise.
pub(crate) fn samples() -> Vec<(&'static str, PatternShade)> {
    let stop = |srgb, at| Stop { srgb, at };
    let rings = Pattern {
        seed: 0x51_7cc1,
        field: Field::Rings,
        period_mm: 6.0,
        edge: 0.8,
        stretch: 30.0,
        jitter: 0.6,
        relief_mm: 0.5,
        fibre_mm: 1.0,
        warps: [Warp { amount_mm: 2.5, size_mm: 200.0, stretch: 1.5 }, Warp { amount_mm: 0.7, size_mm: 16.0, stretch: 18.0 }],
        stops: [stop([0.62, 0.45, 0.30], 0.0), stop([0.55, 0.39, 0.25], 0.35), stop([0.36, 0.24, 0.15], 0.9), stop([0.36, 0.24, 0.15], 1.0)],
        layers: [
            Layer { srgb: [0.28, 0.19, 0.12], strength: 0.6, size_mm: 0.6, stretch: 18.0, cover: 0.2 },
            Layer { srgb: [0.66, 0.50, 0.34], strength: 0.22, size_mm: 28.0, stretch: 25.0, cover: 0.55 },
            Layer { srgb: [0.40, 0.28, 0.18], strength: 0.14, size_mm: 0.5, stretch: 3.0, cover: 0.5 },
        ],
        roughness: [0.75, 0.6],
    };
    let bands = Pattern {
        seed: 7,
        field: Field::Bands,
        period_mm: 40.0,
        edge: 0.0,
        stretch: 1.0,
        jitter: 1.0,
        warps: [Warp { amount_mm: 30.0, size_mm: 80.0, stretch: 1.0 }, Warp::default()],
        stops: [stop([0.92, 0.91, 0.88], 0.0), stop([0.86, 0.85, 0.83], 0.5), stop([0.45, 0.46, 0.48], 0.85), stop([0.25, 0.26, 0.28], 1.0)],
        roughness: [0.2, 0.3],
        ..Default::default()
    };
    let noise = Pattern {
        seed: 99,
        field: Field::Noise,
        period_mm: 0.4,
        stretch: 60.0,
        relief_mm: 0.05,
        fibre_mm: 0.2,
        stops: [stop([0.55, 0.56, 0.58], 0.0), stop([0.62, 0.63, 0.65], 0.4), stop([0.70, 0.71, 0.73], 0.7), stop([0.78, 0.79, 0.80], 1.0)],
        roughness: [0.45, 0.3],
        ..Default::default()
    };
    // Turned about z and offset, at two thirds scale.
    let to_pattern = [[0.0, 1.5, 0.0, -10.0], [-1.5, 0.0, 0.0, 75.0], [0.0, 0.0, 1.5, -15.0]];
    let upright = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    vec![
        ("rings", PatternShade { pattern: rings, to_pattern }),
        ("bands", PatternShade { pattern: bands, to_pattern: upright }),
        ("noise", PatternShade { pattern: noise, to_pattern }),
    ]
}

fn gpu_samples(device: &wgpu::Device, queue: &wgpu::Queue, shade: &PatternShade, points: &[[[f32; 4]; 3]], entry: &str) -> Vec<[f32; 4]> {
    let source = format!("{WGSL}\n{PROBE}");
    let module =
        device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("pattern_probe"), source: wgpu::ShaderSource::Wgsl(source.into()) });
    let record: Vec<f32> = std::iter::once([pattern::PROCEDURE, 0.0, 0.0, 0.0]).chain(shade.texels()).flatten().collect();
    let flat: Vec<f32> = points.iter().flatten().flatten().copied().collect();
    let bytes = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let storage = |label, data: &[u8]| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: data, usage: wgpu::BufferUsages::STORAGE })
    };
    let rec = storage("rec", &bytes(&record));
    let pts = storage("pts", &bytes(&flat));
    let size = (points.len() * 16) as u64;
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("out"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("pattern_probe"),
        layout: None,
        module: &module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("pattern_probe"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: rec.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: pts.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: out.as_entire_binding() },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups((points.len() as u32).div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&out, 0, &read, 0, size);
    queue.submit([encoder.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = read.slice(..).get_mapped_range().unwrap();
    data.as_chunks::<16>()
        .0
        .iter()
        .map(|c| std::array::from_fn(|k| f32::from_le_bytes([c[4 * k], c[4 * k + 1], c[4 * k + 2], c[4 * k + 3]])))
        .collect()
}

/// Each sample pattern on the GPU matches the CPU: colours within 2/255, roughness and relief
/// height within 0.01, at all but a handful of points (where a point lies a rounding away from a
/// ring's edge and the two fall on either side of it).
#[test]
fn the_gpu_pattern_matches_the_cpu_pattern() {
    let Ok((adapter, device, queue)) = crate::open_headless(crate::test_env::policy()) else {
        crate::test_env::skip_unless_required(crate::test_env::required(), &"no GPU adapter");
        return;
    };
    eprintln!("GPU: {}", adapter.get_info().name);
    // Points in a 600 × 100 × 20 mm block, each with a pixel's two steps: none, small, and long
    // ones along and across the pattern's direction (a far and a steep view).
    let points: Vec<[[f32; 4]; 3]> = (0..4096)
        .map(|i| {
            let f = |k: u32, n: f32| ((i as u32).wrapping_mul(k) % 10007) as f32 / 10007.0 * n;
            let a = (i % 5) as f32 * 0.3;
            let b = (i % 7) as f32 * 0.9;
            [[f(7919, 600.0), f(104_729, 100.0), if i % 3 == 0 { 20.0 } else { f(1_299_709, 20.0) }, 0.0], [b, a, 0.0, 0.0], [0.1 * a, 0.0, a, 0.0]]
        })
        .collect();
    let v3 = |q: [f32; 4]| [q[0], q[1], q[2]];
    let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    for (name, shade) in samples() {
        let colours = gpu_samples(&device, &queue, &shade, &points, "colour");
        let heights = gpu_samples(&device, &queue, &shade, &points, "relief");
        let mut off = 0;
        let mut worst = 0f32;
        for ((p, g), h) in points.iter().zip(&colours).zip(&heights) {
            let (srgb, roughness) = shade.seen(v3(p[0]), v3(p[1]), v3(p[2]));
            let fp = len(shade.step(v3(p[1]))).max(len(shade.step(v3(p[2]))));
            let height = pattern::height(&shade.pattern, shade.point(v3(p[0])), fp);
            let d = (0..3).map(|k| (srgb[k] - g[k]).abs()).fold(0f32, f32::max);
            if d > 2.0 / 255.0 || (roughness - g[3]).abs() > 0.01 || (height - h[0]).abs() > 0.01 {
                off += 1;
            } else {
                worst = worst.max(d);
            }
        }
        eprintln!("{name}: {off} of {} points off, worst colour of the rest {worst:.5}", points.len());
        assert!(off * 200 <= points.len(), "{name}: {off} of {} points differ", points.len());
    }
}
