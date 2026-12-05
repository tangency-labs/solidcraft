//! Standalone Naga + Vulkan test with the same composed WGSL as capture_guide.
//! Build with rustc --edition=2024 and the workspace's naga/wgpu/pollster
//! rlibs. On Linux set VK_DRIVER_FILES to the lavapipe ICD before running.
use std::time::Duration;
use wgpu::util::DeviceExt;

const SOURCE: &str = concat!(
    include_str!("../../crates/gpu/src/wavefront/wavefront.wgsl"),
    "\n",
    include_str!("../../crates/gpu/src/wavefront/closed_carrier_forward.wgsl"),
    "\n",
    include_str!("../../crates/gpu/src/wavefront/smooth_interface.wgsl"),
    "\n",
    include_str!("../../crates/gpu/src/wavefront/rough_interface.wgsl"),
    "\n",
    include_str!("../../crates/gpu/src/wavefront/hdr_stub.wgsl"),
    "\n",
    include_str!("../../crates/gpu/src/wavefront/guide_primary.wgsl"),
    "\n",
);

fn words_f(dst: &mut [u32], offset: usize, values: &[f32]) {
    for (word, value) in dst[offset..].iter_mut().zip(values) {
        *word = value.to_bits();
    }
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn triangle(z: f32, occurrence: f32, ior_or_metallic: f32) -> [u32; 36] {
    let mut t = [0; 36];
    words_f(
        &mut t,
        0,
        &[
            -2., -2., z, occurrence, 2., -2., z, 0., 0., 2., z, 0., 0.3, 0.5, 0.7,
        ],
    );
    words_f(&mut t, 16, &[1.]);
    words_f(&mut t, 35, &[ior_or_metallic]);
    t
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let aging = include_str!("../../crates/gpu/src/path/aging.wgsl")
        .split_once("fn aged_surface(")
        .ok_or("missing shared aging boundary")?
        .0;
    let shader = SOURCE.to_owned()
        + aging
        + include_str!("../../crates/gpu/src/wavefront/aging_wavefront.wgsl");
    let module = naga::front::wgsl::parse_str(&shader).map_err(|e| e.emit_to_string(&shader))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)?;
    assert!(
        module
            .entry_points
            .iter()
            .any(|ep| ep.name == "guide_primary")
    );

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let software = match std::env::var("PENUMBRA_GUIDE_DEVICE").as_deref() {
        Ok("radeon") => false,
        Ok("software") | Err(std::env::VarError::NotPresent) => true,
        _ => return Err("PENUMBRA_GUIDE_DEVICE must be software or radeon".into()),
    };
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        force_fallback_adapter: software,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    if software {
        assert_eq!(info.device_type, wgpu::DeviceType::Cpu);
    } else {
        assert_eq!(info.vendor, 0x1002, "expected AMD adapter: {info:?}");
        assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))?;
    let compiled = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("actual composed Penumbra guide"),
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });
    let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &compiled,
        entry_point: Some("guide_primary"),
        compilation_options: Default::default(),
        cache: None,
    });
    use wgpu::BufferUsages as B;

    // Each dispatch is one pixel; the tile controls deliberately select
    // different full-film pixels with otherwise identical camera/geometry.
    for (name, mode, shell_z, opaque_flag, eye_mode, film, expect_hit) in [
        ("matte", 0, 0., 0., 1., [1, 1, 0, 0], true),
        ("opaque metallic", 0, 0., -0.5, 1., [1, 1, 0, 0], true),
        (
            "analytic box before opaque",
            1,
            0.,
            0.,
            1.,
            [1, 1, 0, 0],
            false,
        ),
        (
            "mesh glass before opaque",
            2,
            1.,
            0.,
            1.,
            [1, 1, 0, 0],
            false,
        ),
        (
            "mesh glass behind opaque",
            2,
            -1.,
            0.,
            1.,
            [1, 1, 0, 0],
            true,
        ),
        (
            "orthographic film tile inside triangle",
            0,
            0.,
            0.,
            0.,
            [4, 4, 1, 2],
            true,
        ),
        (
            "orthographic film tile outside x",
            0,
            0.,
            0.,
            0.,
            [4, 4, 3, 2],
            false,
        ),
        (
            "orthographic film tile outside y",
            0,
            0.,
            0.,
            0.,
            [4, 4, 1, 0],
            false,
        ),
        (
            "depth of field is unsupported",
            0,
            0.,
            0.,
            1.,
            [1, 1, 0, 0],
            false,
        ),
    ] {
        let span = if film[0] == 1 { 1. } else { 3. };
        let mut cam = [0u32; 2004];
        words_f(
            &mut cam,
            0,
            &[
                0., 0., 2., eye_mode, span, 0., 0., 0., 0., span, 0., 0., 0., 0., 1.,
            ],
        );
        if name == "depth of field is unsupported" {
            words_f(&mut cam, 23, &[0.05]);
        }
        cam[28..30].copy_from_slice(&[1, 1]);
        cam[1836..1840].copy_from_slice(&film);
        let mut tris = triangle(0., 7., opaque_flag).to_vec();
        if mode > 0 {
            cam[32] = 1;
            words_f(&mut cam, 40, &[-0.5, -0.5, 0.5, 11., 0.5, 0.5, 1.5, 0.]);
        }
        if mode == 2 {
            cam[34] = 1;
            cam[47] = (-1f32).to_bits(); // mesh optical slot, not an analytic box
            tris.extend(triangle(shell_z, 11., 1.52));
        }
        let mut node = [0; 8];
        words_f(&mut node, 0, &[-2.1, -2.1, -2., 0., 2.1, 2.1, 2.]);
        node[7] = (tris.len() / 36) as u32;
        let init = |data: &[u32], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: &bytes(data),
                usage,
            })
        };
        let camera = init(&cam, B::UNIFORM);
        let geometry = init(&tris, B::STORAGE);
        let nodes = init(&node, B::STORAGE);
        let output = init(&[0; 8], B::STORAGE | B::COPY_SRC);
        let read = init(&[0; 8], B::COPY_DST | B::MAP_READ);
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipe.get_bind_group_layout(0),
            entries: &[(0, &camera), (1, &geometry), (2, &nodes), (8, &output)].map(
                |(binding, b)| wgpu::BindGroupEntry {
                    binding,
                    resource: b.as_entire_binding(),
                },
            ),
        });
        let mut commands = device.create_command_encoder(&Default::default());
        {
            let mut work = commands.begin_compute_pass(&Default::default());
            work.set_pipeline(&pipe);
            work.set_bind_group(0, &bind, &[]);
            work.dispatch_workgroups(1, 1, 1);
        }
        commands.copy_buffer_to_buffer(&output, 0, &read, 0, 32);
        let index = queue.submit([commands.finish()]);
        let slice = read.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        device.poll(wgpu::PollType::Wait {
            submission_index: Some(index),
            timeout: Some(Duration::from_secs(30)),
        })?;
        rx.recv_timeout(Duration::from_secs(5))??;
        let view = slice.get_mapped_range()?;
        let w = |i: usize| u32::from_le_bytes(view[i * 4..i * 4 + 4].try_into().unwrap());
        if expect_hit {
            assert_eq!(w(2), 1f32.to_bits(), "{name}: guide normal");
            assert_eq!(w(3), 2f32.to_bits(), "{name}: guide depth");
            assert_eq!(w(4), 7, "{name}: opaque occurrence");
            assert_eq!(w(5), 0.3f32.to_bits(), "{name}: exact face color");
        } else {
            assert!((0..8).all(|i| w(i) == 0), "{name}: expected an empty guide");
        }
        println!("{}: {name} PASS", info.name);
    }
    Ok(())
}
