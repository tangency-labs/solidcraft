use std::io::{Read, Write};
use std::time::Duration;
use wgpu::util::DeviceExt;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("missing geometry")?;
    let geometry = std::fs::read(path)?;
    assert!(
        !geometry.is_empty() && geometry.len() % 144 == 0 && geometry.len() <= 128 * 1024 * 1024
    );
    let mut queries = Vec::new();
    std::io::stdin().read_to_end(&mut queries)?;
    assert!(!queries.is_empty() && queries.len() % 16 == 0 && queries.len() <= 16 * 32_768);
    let sw = std::env::var("PEN_TEST_REQUIRE_SOFTWARE").as_deref() == Ok("1");
    let i = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let a = pollster::block_on(i.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::None,
        force_fallback_adapter: sw,
        compatible_surface: None,
        ..Default::default()
    }))?;
    let info = a.get_info();
    eprintln!("PENUMBRA_PACKED_MATE_ADAPTER {info:?}");
    assert_eq!(info.backend, wgpu::Backend::Vulkan);
    if sw {
        assert_eq!(info.device_type, wgpu::DeviceType::Cpu);
    } else {
        assert!(info.name.contains("9070 XT"));
    }
    let (d, q) = pollster::block_on(a.request_device(&wgpu::DeviceDescriptor::default()))?;
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(include_str!("packed_mate_probe.wgsl").into()),
    });
    let p = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let init = |contents: &[u8]| {
        d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents,
            usage: wgpu::BufferUsages::STORAGE,
        })
    };
    let data = init(&geometry);
    let input = init(&queries);
    let buffer = |usage| {
        d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: queries.len() as u64,
            usage,
            mapped_at_creation: false,
        })
    };
    let out = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let result = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let bg = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &p.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: data.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: input.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: out.as_entire_binding(),
            },
        ],
    });
    let mut enc = d.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&p);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups((queries.len() as u32 / 16).div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&out, 0, &result, 0, queries.len() as u64);
    let submission = q.submit([enc.finish()]);
    let slice = result.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    d.poll(wgpu::PollType::Wait {
        submission_index: Some(submission),
        timeout: Some(Duration::from_secs(8)),
    })?;
    rx.recv_timeout(Duration::from_secs(10))??;
    std::io::stdout().write_all(&slice.get_mapped_range()?)?;
    Ok(())
}
