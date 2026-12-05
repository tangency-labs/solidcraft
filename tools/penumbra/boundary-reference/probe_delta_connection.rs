//! Compile and test the production two-facet solver, with no ray source
//! selection or scene visibility claimed by this standalone probe.
use std::{
    io::{Read, Write},
    time::Duration,
};
use wgpu::{BufferUsages as B, util::DeviceExt};
type R<T> = Result<T, Box<dyn std::error::Error>>;

const CORE: &str = include_str!("../../../crates/gpu/src/wavefront/wavefront.wgsl");
const ENTRY: &str = r#"
struct ProbeInput { settings:vec4<f32>, source:vec4<f32>, faces:array<vec4<f32>,6> };
struct ProbeOutput { entry:vec4<f32>, exit:vec4<f32>, start:vec4<f32>, end:vec4<f32> };
@group(0) @binding(0) var<storage,read> inputs:array<ProbeInput>;
@group(0) @binding(1) var<storage,read_write> results:array<ProbeOutput>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>){
    if id.x>=arrayLength(&inputs) {return;}
    let v=inputs[id.x];
    let a=delta_frame(v.faces[0].xyz,v.faces[1].xyz,v.faces[2].xyz);
    let b=delta_frame(v.faces[3].xyz,v.faces[4].xyz,v.faces[5].xyz);
    let p=delta_connection(a,b,v.source.xyz,v.settings.w);
    if p.valid {
        results[id.x]=ProbeOutput(vec4(p.entry,p.geometry),vec4(p.exit,p.chord),
                                   vec4(p.u,p.transmission),vec4(p.w,1.0));
    }
}
"#;
fn main() -> R<()> {
    let source = CORE
        .split_once("// BEGIN PENUMBRA DELTA CONNECTION")
        .ok_or("missing delta start")?
        .1
        .split_once("// END PENUMBRA DELTA CONNECTION")
        .ok_or("missing delta end")?
        .0
        .to_owned()
        + ENTRY;
    let mut raw = Vec::new();
    std::io::stdin().take(128 * 512 + 1).read_to_end(&mut raw)?;
    if raw.is_empty() || raw.len() > 128 * 512 || !raw.len().is_multiple_of(128) {
        return Err("unbounded input".into());
    }
    let count = (raw.len() / 128) as u32;
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let fallback = std::env::var("PEN_TEST_REQUIRE_SOFTWARE").as_deref() == Ok("1");
    let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: None,
        force_fallback_adapter: fallback,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    if fallback {
        assert_eq!(info.device_type, wgpu::DeviceType::Cpu);
    } else {
        assert!(info.name.contains("9070 XT"), "{info:?}");
    }
    eprintln!("PENUMBRA_DELTA_ADAPTER {}", info.name);
    let (d, q) = pollster::block_on(adapter.request_device(&Default::default()))?;
    let errors = d.push_error_scope(wgpu::ErrorFilter::Validation);
    let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &shader,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    if let Some(e) = pollster::block_on(errors.pop()) {
        return Err(e.into());
    }
    let input = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &raw,
        usage: B::STORAGE,
    });
    let size = u64::from(count) * 64;
    let make = |usage| {
        d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let out = make(B::STORAGE | B::COPY_SRC);
    let readback = make(B::COPY_DST | B::MAP_READ);
    let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[&input, &out]
            .into_iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect::<Vec<_>>(),
    });
    let mut encoder = d.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(count.div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&out, 0, &readback, 0, size);
    let submission = q.submit([encoder.finish()]);
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    d.poll(wgpu::PollType::Wait {
        submission_index: Some(submission),
        timeout: Some(Duration::from_secs(8)),
    })?;
    rx.recv_timeout(Duration::from_secs(8))??;
    std::io::stdout().write_all(&slice.get_mapped_range()?)?;
    Ok(())
}
