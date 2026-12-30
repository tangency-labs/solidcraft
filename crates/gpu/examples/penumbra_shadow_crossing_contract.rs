//! Software-Vulkan witness for straight compatibility beams crossing 32 mesh occurrences.
//! Uploads boundary triangles directly to exercise the production WGSL trace, not scene admission.
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
use std::{borrow::Cow, sync::mpsc, time::Duration};
use wgpu::util::DeviceExt;

const SHADER: &str = concat!(
    include_str!("../src/wavefront/wavefront.wgsl"),
    "\n",
    include_str!("../src/wavefront/smooth_interface.wgsl"),
    "\n",
    include_str!("../src/wavefront/rough_interface.wgsl"),
    "\n",
    include_str!("../src/wavefront/hdr_stub.wgsl"),
    r#"
@group(0) @binding(8) var<storage, read_write> witness: array<vec4<f32>>;
var<private> witness_crossings: u32;
@compute @workgroup_size(1)
fn crossing_witness() {
    let v=straight_shadow_visibility(vec3(0.23,0.37,0.0),vec3(0.0,0.0,1.0),99.0,MISS);
    witness[0]=vec4(v.transmission,f32(v.error));
    witness[1]=vec4(f32(witness_crossings),0.0,0.0,0.0);
}
"#
);

fn upload(device: &wgpu::Device, data: &[u32], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    let contents: Vec<_> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: &contents, usage })
}

fn add_boundary(triangles: &mut Vec<u32>, z: f32, occurrence: f32, plane: f32, entry: bool, opaque: bool) {
    // Counter-clockwise from above means an exit. The test ray stays strictly inside the triangle.
    let (b, c) = if entry { ([-2.0, 3.0], [3.0, -2.0]) } else { ([3.0, -2.0], [-2.0, 3.0]) };
    let mut t = [0_f32; 36];
    t[..12].copy_from_slice(&[-2.0, -2.0, z, occurrence, b[0], b[1], z, 0.0, c[0], c[1], z, 0.0]);
    t[16] = plane;
    t[35] = if opaque { 0.0 } else { 1.52 };
    triangles.extend(t.map(f32::to_bits));
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn capture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &wgpu::ComputePipeline,
    extra_chord: bool,
    opaque: bool,
    repeated_boundary: bool,
) -> Result<([f32; 4], u32)> {
    let mut triangles = Vec::new();
    let mut z = 1_f32;
    for slot in 0..32 {
        let chords = 1 + usize::from(extra_chord && slot == 0);
        for plane in 0..2 * chords {
            add_boundary(&mut triangles, z, (slot + 1) as f32, (plane + 1) as f32, plane % 2 == 0, false);
            // Keep one resolvably thin legitimate pair in every control.
            z = if slot == 0 && plane == 0 { z.next_up() } else { z.ceil() + 1.0 };
        }
    }
    if repeated_boundary {
        // Raw malformed geometry bypassing host certification: opposite,
        // coincident boundary planes force repeated zero-distance mesh hits.
        triangles.clear();
        z = 1.0;
        add_boundary(&mut triangles, z, 1.0, 1.0, true, false);
        add_boundary(&mut triangles, z, 1.0, 2.0, false, false);
        // Give the scene-sized fallback budget headroom. None of these
        // triangles can be reached by the witness's length-99 segment.
        for n in 0..128 {
            add_boundary(&mut triangles, 128.0 + n as f32, 0.0, 0.0, true, true);
        }
        z = 255.0;
    } else if opaque {
        add_boundary(&mut triangles, z, 0.0, 0.0, true, true);
    }
    let count = (triangles.len() / 36) as u32;
    // Camera reserves all 50 optical volumes even when the low mask alone
    // marks 32 mesh slots. Leave the upper mask after the aging data clear.
    let mut camera = [0_u32; (9 + 50 * 9 + 1 + 40 + 1) * 4];
    camera[32..36].copy_from_slice(&[32, 0, 32, u32::MAX]);
    for slot in 0..32 {
        let start = 36 + 36 * slot;
        camera[start + 7] = ((slot + 1) as f32).to_bits();
        camera[start + 11] = (-1_f32).to_bits();
    }
    let node = [(-2_f32).to_bits(), (-2_f32).to_bits(), 1_f32.to_bits(), 0, 3_f32.to_bits(), 3_f32.to_bits(), z.to_bits(), count];
    let camera = upload(device, &camera, wgpu::BufferUsages::UNIFORM);
    let triangles = upload(device, &triangles, wgpu::BufferUsages::STORAGE);
    let node = upload(device, &node, wgpu::BufferUsages::STORAGE);
    let output = upload(device, &[0; 8], wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let readout = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 32,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let entries = [(0, &camera), (1, &triangles), (2, &node), (8, &output)]
        .map(|(binding, buffer)| wgpu::BindGroupEntry { binding, resource: buffer.as_entire_binding() });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipeline.get_bind_group_layout(0), entries: &entries });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &readout, 0, 32);
    let index = queue.submit([encoder.finish()]);
    let (tx, rx) = mpsc::channel();
    let slice = readout.slice(..);
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: Some(Duration::from_secs(10)) })?;
    rx.recv_timeout(Duration::from_secs(5))??;
    let bytes = slice.get_mapped_range()?;
    let read = |i: usize| {
        let j = i * 4;
        f32::from_le_bytes([bytes[j], bytes[j + 1], bytes[j + 2], bytes[j + 3]])
    };
    Ok((std::array::from_fn(read), read(4) as u32))
}

fn main() -> Result<()> {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::VULKAN;
    let instance = wgpu::Instance::new(descriptor);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { force_fallback_adapter: true, ..Default::default() }))?;
    assert_eq!(adapter.get_info().device_type, wgpu::DeviceType::Cpu);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let (aging, _) = include_str!("../src/path/aging.wgsl").split_once("fn aged_surface(").ok_or("missing legacy aging mask boundary")?;
    // Count only real trace invocations in the production compatibility
    // routine, so a black diagnostic after exhausting the whole scene budget
    // cannot accidentally satisfy the short-cycle regression.
    const TRACE: &str = "let h=trace(o,d,remaining,false,medium,excluded,vec3(0.0));";
    let (before, after) = SHADER.split_once(TRACE).ok_or("missing straight-shadow trace call")?;
    let source = [before, "witness_crossings+=1u;\n", TRACE, after, "\n", aging, include_str!("../src/wavefront/aging_wavefront.wgsl")].concat();
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(Cow::Owned(source)) });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &shader,
        entry_point: Some("crossing_witness"),
        compilation_options: Default::default(),
        cache: None,
    });
    let f0 = ((1.52_f32 - 1.0) / (1.52 + 1.0)).powi(2);
    let regular = capture(&device, &queue, &pipeline, false, false, false)?;
    let nonconvex = capture(&device, &queue, &pipeline, true, false, false)?;
    let blocked = capture(&device, &queue, &pipeline, true, true, false)?;
    let repeated = capture(&device, &queue, &pipeline, false, false, true)?;
    println!("64 crossings: {regular:?}; 66 crossings: {nonconvex:?}; 66 plus opaque: {blocked:?}; repeated: {repeated:?}");
    for ((value, visits), crossings) in [(regular, 64), (nonconvex, 66)] {
        assert_eq!(visits, (crossings + 1) as u32);
        assert_eq!(value[3], 0.0);
        let expected = (1.0 - f0).powi(crossings);
        assert!(value[..3].iter().all(|&got| (got - expected).abs() < 0.00002), "expected {expected}, received {value:?}");
    }
    assert_eq!(blocked, ([0.0; 4], 67));
    assert_eq!(repeated, ([0.0, 0.0, 0.0, 32.0], 3));
    Ok(())
}
