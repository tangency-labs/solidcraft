//! Microprobe of the live WGSL compensated product, not of scene admission.
use std::time::Duration;
use wgpu::util::DeviceExt;

const N: u32 = 1024;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("../../../crates/gpu/src/wavefront/wavefront.wgsl");
    let start = source
        .find("fn shell_dp_sum(")
        .ok_or("missing compensated sum")?;
    let end = source
        .find("fn shell_dp_dot(")
        .ok_or("missing compensated dot")?;
    let block = source
        .get(start..end)
        .ok_or("invalid compensated source boundaries")?;
    let shader = format!(
        "{block}\n{}",
        r#"
struct ProbeOutput {
    pair: vec2<f32>,
    mantissa_words: vec2<u32>,
};
@group(0) @binding(0) var<storage, read> inputs: array<vec2<f32>>;
@group(0) @binding(1) var<storage, read_write> outputs: array<ProbeOutput>;
fn product24(a:u32,b:u32)->vec2<u32> {
    let al=a&4095u; let ah=a>>12u;
    let bl=b&4095u; let bh=b>>12u;
    let cross_term=al*bh+ah*bl;
    let low=al*bl+((cross_term&4095u)<<12u);
    return vec2(low&0xffffffu,ah*bh+(cross_term>>12u)+(low>>24u));
}
@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= arrayLength(&inputs) || id.x >= arrayLength(&outputs) { return; }
    let ab=inputs[id.x];
    // This probe uses only normal inputs in [1,2), so an explicit leading
    // bit suffices. General signed/exponent arithmetic is not implemented.
    let m=(bitcast<vec2<u32>>(ab)&vec2(0x7fffffu)) | vec2(0x800000u);
    outputs[id.x] = ProbeOutput(
        shell_dp_mul(vec2(ab.x, 0.0), vec2(ab.y, 0.0)),
        product24(m.x,m.y)
    );
}
"#
    );
    let software = match std::env::args().nth(1).as_deref() {
        Some("--software") => true,
        Some("--hardware") => false,
        _ => return Err("select --software or --hardware".into()),
    };
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        force_fallback_adapter: software,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    if (info.device_type == wgpu::DeviceType::Cpu) != software {
        return Err("selected the wrong adapter class".into());
    }
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let mut random = 0xfcd71352_u32;
    let mut next = || {
        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
        f32::from_bits(0x3f800000 | (random >> 9))
    };
    let first = f32::from_bits(0x3f800001);
    let inputs: Vec<[f32; 2]> = std::iter::once([first, first])
        .chain((1..N).map(|_| [next(), next()]))
        .collect();
    let data: Vec<u8> = inputs
        .iter()
        .flatten()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    let bytes = u64::from(N) * 16;
    let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("finite binary32 inputs"),
        contents: &data,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let buffer = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage,
            mapped_at_creation: false,
        })
    };
    let output = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let readback = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("live shell product arithmetic"),
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: input.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: output.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.dispatch_workgroups(N.div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, bytes);
    let receipt = queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::Wait {
        submission_index: Some(receipt),
        timeout: Some(Duration::from_secs(8)),
    })?;
    rx.recv_timeout(Duration::from_secs(10))??;
    let view = slice.get_mapped_range()?;
    let mut exact_pair = 0;
    let mut lost_tail = 0;
    let mut other = 0;
    let mut integer_exact = 0;
    for (i, (ab, got)) in inputs.iter().zip(view.chunks_exact(16)).enumerate() {
        let hi = f32::from_le_bytes(got[..4].try_into()?);
        let lo = f32::from_le_bytes(got[4..8].try_into()?);
        // Both normal f32 inputs have at most 24 significand bits; their
        // exact product fits in binary64, independently of WGSL fusion.
        let expected = f64::from(ab[0]) * f64::from(ab[1]);
        if f64::from(hi) + f64::from(lo) == expected {
            exact_pair += 1;
        } else if hi == expected as f32 && lo == 0.0 {
            lost_tail += 1;
        } else {
            other += 1;
        }
        let l = u64::from(u32::from_le_bytes(got[8..12].try_into()?));
        let h = u64::from(u32::from_le_bytes(got[12..].try_into()?));
        let mantissa = |x: f32| u64::from((x.to_bits() & 0x7fffff) | 0x800000);
        if l + (h << 24) == mantissa(ab[0]) * mantissa(ab[1]) {
            integer_exact += 1;
        }
        if i == 0 {
            println!(
                "sentinel hi={:#010x} lo={:#010x} exact_low={:#010x}",
                hi.to_bits(),
                lo.to_bits(),
                ((expected - f64::from(expected as f32)) as f32).to_bits()
            );
        }
    }
    println!(
        "adapter={:?} driver={:?} cases={N} exact_pair={exact_pair} lost_tail={lost_tail} other={other} exact_integer_mantissa={integer_exact}",
        info.name, info.driver_info
    );
    Ok(())
}
