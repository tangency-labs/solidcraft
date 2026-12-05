//! Exercise the real isolated WGSL sample-audit helper on software Vulkan.
//! These are synthetic inputs, not native Opus transport or Radeon receipts.
#[path = "tile_sample_audit.rs"]
mod audit;
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = concat!(
        include_str!("tile_sample_audit.wgsl"),
        r#"
@group(0) @binding(0) var<storage, read_write> audit_lanes:array<vec4<f32>>;
@compute @workgroup_size(8)
fn probe(@builtin(global_invocation_id) id:vec3<u32>){
    let x = id.x;
    if x>=6u {return;}
    var cell=vec4<f32>(0.0);
    for(var ordinal=0u;ordinal<64u;ordinal++){
        if x==1u && ordinal==35u {continue;}
        var rays=0u;
        var rgba=vec4<f32>(0.125,0.25,0.5,1.0);
        if ordinal==36u {
            if x==2u {rays=8u;}
            if x==3u {rays=2u;}
            if x==4u {rgba.w=2.0;}
            if x==5u {rgba.x=-0.1;}
        }
        cell=native_sample_audit(cell,ordinal,rays,rgba);
    }
    audit_lanes[x]=cell;
}
"#
    );
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::None,
        force_fallback_adapter: true,
        compatible_surface: None,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    assert_eq!(
        (info.backend, info.device_type),
        (wgpu::Backend::Vulkan, wgpu::DeviceType::Cpu)
    );
    let (d, q) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &shader,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    let buffer = |usage| {
        d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 96,
            usage,
            mapped_at_creation: false,
        })
    };
    let output = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let capture = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let group = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: output.as_entire_binding(),
        }],
    });
    let mut enc = d.create_command_encoder(&Default::default());
    {
        let mut p = enc.begin_compute_pass(&Default::default());
        p.set_pipeline(&pipeline);
        p.set_bind_group(0, &group, &[]);
        p.dispatch_workgroups(1, 1, 1);
    }
    enc.copy_buffer_to_buffer(&output, 0, &capture, 0, 96);
    let submission = q.submit([enc.finish()]);
    let slice = capture.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    d.poll(wgpu::PollType::Wait {
        submission_index: Some(submission),
        timeout: Some(Duration::from_secs(8)),
    })?;
    rx.recv_timeout(Duration::from_secs(10))??;
    let buf = slice.get_mapped_range()?;
    let records = buf
        .chunks_exact(16)
        .map(|p| audit::audit(p, 1, 64).unwrap())
        .collect::<Vec<_>>();
    use audit::AuditCounts as C;
    for (row, want) in records.iter().zip([
        C {
            pixels: 1,
            ..Default::default()
        },
        C {
            pixels: 1,
            sample: 1,
            ..Default::default()
        },
        C {
            pixels: 1,
            optical: 1,
            ..Default::default()
        },
        C {
            pixels: 1,
            overflow: 1,
            ..Default::default()
        },
        C {
            pixels: 1,
            alpha: 1,
            ..Default::default()
        },
        C {
            pixels: 1,
            unknown: 1,
            ..Default::default()
        },
    ]) {
        assert_eq!(*row, want);
    }
    println!(
        "Software Vulkan: exact audit helper decoded 1 clean and 5 injected-diagnostic cells."
    );
    Ok(())
}
