//! Standalone bounded CUDA-free Vulkan compute, no renderer/app integration.
use std::io::{Read, Write};
use std::time::Duration;
use wgpu::{BufferUsages as B, util::DeviceExt};
type R<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> R<()> {
    let source = std::fs::read_to_string(std::env::args_os().nth(1).ok_or("missing shader")?)?;
    let mut raw = Vec::new();
    std::io::stdin().read_to_end(&mut raw)?;
    assert!(raw.len() >= 8);
    let faces = u32::from_le_bytes(raw[0..4].try_into()?) as usize;
    let rays = u32::from_le_bytes(raw[4..8].try_into()?) as usize;
    assert!(faces == 120 && (1..=512).contains(&rays) && raw.len() == 8 + faces * 144 + rays * 32);
    let split = 8 + faces * 144;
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
    eprintln!("PENUMBRA_ROTOR_ADAPTER {}", info.name);
    let (d, q) = pollster::block_on(adapter.request_device(&Default::default()))?;
    let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipe = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &shader,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let storage = |contents| {
        d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents,
            usage: B::STORAGE,
        })
    };
    let new = |usage| {
        d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (48 * rays) as u64,
            usage,
            mapped_at_creation: false,
        })
    };
    let faces = storage(&raw[8..split]);
    let input = storage(&raw[split..]);
    let output = new(B::STORAGE | B::COPY_SRC);
    let capture = new(B::COPY_DST | B::MAP_READ);
    let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipe.get_bind_group_layout(0),
        entries: &[&faces, &input, &output]
            .into_iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect::<Vec<_>>(),
    });
    let mut e = d.create_command_encoder(&Default::default());
    {
        let mut p = e.begin_compute_pass(&Default::default());
        p.set_pipeline(&pipe);
        p.set_bind_group(0, &bind, &[]);
        p.dispatch_workgroups((rays as u32).div_ceil(64), 1, 1);
    }
    e.copy_buffer_to_buffer(&output, 0, &capture, 0, (48 * rays) as u64);
    let submission = q.submit([e.finish()]);
    let slice = capture.slice(..);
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
