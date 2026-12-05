use std::{io::Read, time::Duration};
use wgpu::{self, util::DeviceExt};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut raw = Vec::new();
    std::io::stdin().read_to_end(&mut raw)?;
    assert!(!raw.is_empty() && raw.len() % 32 == 0 && raw.len() <= 10_000 * 32);
    let count = raw.len() / 32;
    let entry = "main";
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let sw = std::env::var("PEN_TEST_REQUIRE_SOFTWARE").as_deref() == Ok("1");
    let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::None,
        force_fallback_adapter: sw,
        compatible_surface: None,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    eprintln!("PENUMBRA_PROBE_ADAPTER {info:?}");
    assert_eq!(info.backend, wgpu::Backend::Vulkan);
    if sw {
        assert_eq!(info.device_type, wgpu::DeviceType::Cpu);
    } else {
        assert!(info.name.contains("9070 XT"), "{info:?}");
    }
    let (d, q) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let (source, width) = (include_str!("conductor_in_glass.wgsl"), 64);
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipe = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    });
    let input = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &raw,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let buffer = |usage| {
        d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 32 * count as u64,
            usage,
            mapped_at_creation: false,
        })
    };
    let output = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let capture = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipe.get_bind_group_layout(0),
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
    let mut enc = d.create_command_encoder(&Default::default());
    {
        let mut p = enc.begin_compute_pass(&Default::default());
        p.set_pipeline(&pipe);
        p.set_bind_group(0, &bind, &[]);
        p.dispatch_workgroups((count as u32).div_ceil(width), 1, 1);
    }
    enc.copy_buffer_to_buffer(&output, 0, &capture, 0, 32 * count as u64);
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
    let mapped = slice.get_mapped_range()?;
    std::io::Write::write_all(&mut std::io::stdout().lock(), &mapped)?;
    Ok(())
}
