//! Independent GPU forward control; not the production Penumbra integrator.
use std::{error::Error, time::Duration};

const SOURCES: u32 = 24;
const RAYS_PER_SOURCE: u32 = 8192;
const PIXELS: usize = 73;

fn main() -> Result<(), Box<dyn Error>> {
    let software = std::env::args().nth(1).as_deref() == Some("--software");
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: None,
        force_fallback_adapter: software,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    if info.backend != wgpu::Backend::Vulkan
        || (software && info.device_type != wgpu::DeviceType::Cpu)
        || (!software && (info.vendor != 0x1002 || info.device_type == wgpu::DeviceType::Cpu))
    {
        return Err(format!("expected the requested Vulkan adapter, got {info:?}").into());
    }
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let source = include_str!("../../../tools/penumbra/reference/refractive_fold_forward.wgsl");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Penumbra refractive fold forward reference"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let rays = SOURCES * RAYS_PER_SOURCE;
    let size = u64::from(rays) * 8;
    let buffer = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let output = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let readback = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: output.as_entire_binding(),
        }],
    });
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(rays.div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&output, 0, &readback, 0, size);
    let done = queue.submit([enc.finish()]);
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::Wait {
        submission_index: Some(done),
        timeout: Some(Duration::from_secs(30)),
    })?;
    rx.recv_timeout(Duration::from_secs(35))??;
    let mapped = slice.get_mapped_range()?;
    let mut energy = [0.0_f64; PIXELS + 2];
    let mut outside_family = 0.0;
    for byte in mapped.chunks_exact(8) {
        let bin = u32::from_le_bytes(byte[..4].try_into()?) as usize;
        let throughput = f64::from(f32::from_le_bytes(byte[4..].try_into()?));
        if bin >= energy.len() || !throughput.is_finite() || !(0.0..=1.0).contains(&throughput) {
            return Err(format!("invalid GPU ray result: bin {bin}, weight {throughput}").into());
        }
        energy[bin] += throughput / f64::from(rays);
        outside_family += (1.0 - throughput) / f64::from(rays);
    }
    let json = serde_json::json!({
        "adapter":info.name,"rays":rays,"bins":&energy[..PIXELS],
        "blocked":energy[PIXELS],"outside":energy[PIXELS+1],"non_family":outside_family
    });
    println!("{json}");
    Ok(())
}
