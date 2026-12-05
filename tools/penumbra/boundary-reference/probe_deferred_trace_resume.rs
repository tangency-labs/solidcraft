//! Readback test harness for one isolated GPU deferred-result re-entry gate.
use std::{
    io::{Read, Write},
    time::Duration,
};
use wgpu::util::DeviceExt;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    assert!(input.len() >= 12);
    let read = |i: usize| u32::from_le_bytes(input[i..i + 4].try_into().unwrap()) as usize;
    let (n, m, limit) = (read(0), read(4), read(8));
    assert!((1..=4096).contains(&n) && (1..=8192).contains(&m) && limit > 0);
    let split = 12 + 128 * n;
    assert_eq!(input.len(), split + 144 * m);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let software = std::env::var("PEN_TEST_REQUIRE_SOFTWARE").as_deref() == Ok("1");
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: None,
        force_fallback_adapter: software,
        power_preference: wgpu::PowerPreference::None,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    assert_eq!(info.backend, wgpu::Backend::Vulkan);
    if software {
        assert_eq!(info.device_type, wgpu::DeviceType::Cpu);
    } else {
        assert!(info.name.contains("9070 XT"), "{info:?}");
    }
    eprintln!("PENUMBRA_RESUME_ADAPTER {info:?}");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(include_str!("deferred_trace_resume_probe.wgsl").into()),
    });
    let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &shader,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let make = |bytes| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytes,
            usage: wgpu::BufferUsages::STORAGE,
        })
    };
    let waiting = make(&input[12..split]);
    let replies = make(&input[split..]);
    let limit = make(&input[8..12]);
    let create = |size, usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC;
    let ready_size = (16 * n) as u64;
    let note_size = (4 * m) as u64;
    let ready = create(ready_size, usage);
    let verdict = create(note_size, usage);
    let readback = create(
        ready_size + note_size,
        wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
    );
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipe.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: waiting.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: replies.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: ready.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: verdict.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: limit.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups((m as u32).div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&ready, 0, &readback, 0, ready_size);
    encoder.copy_buffer_to_buffer(&verdict, 0, &readback, ready_size, note_size);
    let submission = queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::Wait {
        submission_index: Some(submission),
        timeout: Some(Duration::from_secs(8)),
    })?;
    rx.recv_timeout(Duration::from_secs(10))??;
    std::io::stdout()
        .lock()
        .write_all(&slice.get_mapped_range()?)?;
    Ok(())
}
