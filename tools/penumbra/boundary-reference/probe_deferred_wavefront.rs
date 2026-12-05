//! Qualification with one retained GPU Run state, not the production executor.
use std::io::{Read, Write};
use std::time::Duration;
use wgpu::{BufferUsages as B, util::DeviceExt};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn readback(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    source: &wgpu::Buffer,
    size: u64,
) -> Result<Vec<u8>> {
    let dst = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: B::COPY_DST | B::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(source, 0, &dst, 0, size);
    let submission = queue.submit([encoder.finish()]);
    let slice = dst.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::Wait {
        submission_index: Some(submission),
        timeout: Some(Duration::from_secs(30)),
    })?;
    rx.recv_timeout(Duration::from_secs(5))??;
    Ok(slice.get_mapped_range()?.to_vec())
}

fn main() -> Result<()> {
    let input = std::io::stdin();
    let mut input = input.lock();
    let output = std::io::stdout();
    let mut output = output.lock();
    let mut initial = [0; 8016 + 144 + 32 + 8];
    input.read_exact(&mut initial)?;
    let armed = initial[8192] == 1;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let software = std::env::var("PEN_TEST_REQUIRE_SOFTWARE").as_deref() == Ok("1");
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: None,
        force_fallback_adapter: software,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    if software {
        assert_eq!(info.device_type, wgpu::DeviceType::Cpu);
    } else {
        assert!(info.name.contains("9070 XT"), "{info:?}");
    }
    eprintln!("PENUMBRA_SHADE_ADAPTER {info:?}");
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))?;
    let base = include_str!("../../../crates/gpu/src/wavefront/wavefront.wgsl");
    let marker = "// PENUMBRA_DEFERRED_INTERSECT";
    assert_eq!(base.matches(marker).count(), 1);
    let masks = include_str!("../../../crates/gpu/src/path/aging.wgsl")
        .split_once("fn aged_surface(")
        .ok_or("missing aging mask boundary")?
        .0;
    // Keep the parked Ray in its original GPU buffer throughout the CPU round-trip.
    let source = [
        base.replace(marker, "if fixture_wait(i,ray) { return; }")
            .as_str(),
        include_str!("../../../crates/gpu/src/wavefront/closed_carrier_forward.wgsl"),
        include_str!("../../../crates/gpu/src/wavefront/smooth_interface.wgsl"),
        include_str!("../../../crates/gpu/src/wavefront/rough_interface.wgsl"),
        include_str!("../../../crates/gpu/src/wavefront/hdr_stub.wgsl"),
        masks,
        include_str!("../../../crates/gpu/src/wavefront/aging_wavefront.wgsl"),
        include_str!("deferred_wavefront_fixture.wgsl"),
    ]
    .join("\n");
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Penumbra exterior deferred-shade qualification"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let entries: Vec<_> = (0..9)
        .map(|binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: if binding == 0 || binding == 7 {
                    wgpu::BufferBindingType::Uniform
                } else {
                    wgpu::BufferBindingType::Storage {
                        read_only: binding <= 2,
                    }
                },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        })
        .collect();
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &entries,
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipe = |entry| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        })
    };
    let [primary, intersect, resume, shade, shadow, sum] = [
        "primary",
        "intersect",
        "resume_fixture",
        "shade",
        "shadow",
        "accumulate",
    ]
    .map(pipe);
    if let Some(error) = pollster::block_on(scope.pop()) {
        return Err(error.into());
    }
    let create = |contents, usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents,
            usage,
        })
    };
    let mut ctl = [0; 48];
    ctl[..8].copy_from_slice(&initial[8192..]);
    let camera = create(&initial[..8016], B::UNIFORM);
    let triangles = create(&initial[8016..8160], B::STORAGE);
    let nodes = create(&initial[8160..8192], B::STORAGE);
    let paths = create(&[0; 352], B::STORAGE | B::COPY_SRC);
    let q0 = create(&[0; 12], B::STORAGE | B::COPY_DST);
    let q1 = create(&[0; 12], B::STORAGE);
    let film = create(&[0; 32], B::STORAGE | B::COPY_SRC);
    let lights = create(&[0; 9744], B::UNIFORM);
    let deferred = create(&ctl, B::STORAGE | B::COPY_SRC | B::COPY_DST);
    let bind_queues = |incoming, outgoing| {
        let buffers = [
            &camera, &triangles, &nodes, &paths, incoming, outgoing, &film, &lights, &deferred,
        ];
        let entries: Vec<_> = buffers
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &entries,
        })
    };
    let even = bind_queues(&q0, &q1);
    let odd = bind_queues(&q1, &q0);
    let dispatch = |bind: &wgpu::BindGroup, stages: &[&wgpu::ComputePipeline]| {
        let mut encoder = device.create_command_encoder(&Default::default());
        for pipeline in stages {
            let mut p = encoder.begin_compute_pass(&Default::default());
            p.set_pipeline(pipeline);
            p.set_bind_group(0, bind, &[]);
            p.dispatch_workgroups(1, 1, 1);
        }
        queue.submit([encoder.finish()]);
    };
    dispatch(&even, &[&primary, &intersect]);
    if armed {
        let observed = readback(&device, &queue, &deferred, 48)?;
        if observed[32..36] != 1u32.to_le_bytes() {
            return Err("path did not park".into());
        }
        output.write_all(&observed)?;
        output.write_all(&readback(&device, &queue, &paths, 176)?)?;
        output.flush()?;
        // Never queue shade (or accumulate) if the host does not supply a
        // certified hit, or if the GPU refuses its reply.
        let mut answer = [0; 20];
        input.read_exact(&mut answer)?;
        queue.write_buffer(&deferred, 8, &answer);
        dispatch(&even, &[&resume]);
        let observed = readback(&device, &queue, &deferred, 48)?;
        output.write_all(&observed)?;
        if observed[32..36] != 2u32.to_le_bytes() {
            output.write_all(&readback(&device, &queue, &paths, 176)?)?;
            output.write_all(&readback(&device, &queue, &film, 32)?)?;
            return Ok(());
        }
    }
    dispatch(&even, &[&shade, &shadow]);
    // Match Run's ping-pong order. Matte hits must survive to a real second
    // intersection and shade with the original RNG and throughput.
    queue.write_buffer(&q0, 0, &[0; 4]);
    dispatch(&odd, &[&intersect, &shade, &shadow, &sum]);
    output.write_all(&readback(&device, &queue, &paths, 352)?)?;
    output.write_all(&readback(&device, &queue, &film, 32)?)?;
    Ok(())
}
