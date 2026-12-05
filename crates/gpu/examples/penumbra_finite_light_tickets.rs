//! Native compute parity check for the off-by-default light-ticket helper.
//! `cargo run -p solidcraft-gpu --example penumbra_finite_light_tickets`
//! Defaults to Vulkan software only; PEN_TEST_REQUIRE_RADEON=1 is opt-in.
use std::io;
use std::time::Duration;
use wgpu::util::DeviceExt;

#[allow(dead_code)]
#[path = "../../../tools/penumbra/reference/finite_light_tickets.rs"]
mod reference;
use reference::LightTickets;

const TICKETS: u32 = 1 << 24;
const STRIDE: u64 = 80;
#[derive(Clone, Copy, Debug)]
struct Query {
    proxy: [f32; 16],
    count: u32,
    ticket: u32,
}

fn cases() -> Vec<Query> {
    let mut cases = Vec::new();
    let mut add = |weight: &[f32]| {
        let n = weight.len();
        let mut proxy = [0.; 16];
        proxy[..n].copy_from_slice(weight);
        let mut tickets = vec![
            0,
            1,
            TICKETS / 7,
            TICKETS / 2,
            TICKETS - 2,
            TICKETS - 1,
            TICKETS,
        ];
        if let Some(table) = LightTickets::from_binary_proxies(weight) {
            let mut end = 0u32;
            for i in 0..n {
                end += table.mass(i).unwrap();
                tickets.extend([end - 1, end]);
            }
        }
        tickets.sort_unstable();
        tickets.dedup();
        cases.extend(tickets.into_iter().map(|ticket| Query {
            proxy,
            count: n as u32,
            ticket,
        }));
    };
    add(&[]);
    add(&[1., -1.]);
    add(&[1., f32::NAN]);
    add(&[1., f32::INFINITY]);
    add(&[1., f32::NEG_INFINITY]);
    add(&[f32::from_bits(1), f32::from_bits(7), 0.]);
    add(&[
        f32::from_bits(0x700000),
        f32::MIN_POSITIVE,
        f32::from_bits(3),
        0.,
    ]);
    add(&[f32::from_bits(0x807fffff), 1.]); // Negative subnormal must still refuse.
    add(&[f32::MAX, f32::MAX, 0., 0., f32::MIN_POSITIVE]);
    add(&[1., 6., 0.002, 0., 2.8, 1100., 0.3, 0.4, 0.5, 0.6, 0.7, 0.8]);
    let mut state = 17u32;
    for n in 1..=16 {
        add(&vec![0.; n]);
        let mut dark = vec![0.; n];
        dark[n - 1] = f32::MIN_POSITIVE;
        add(&dark);
        for _ in 0..4 {
            let weights = (0..n)
                .map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    (state >> 8) as f32 * (1. / 16777216.)
                })
                .collect::<Vec<_>>();
            add(&weights);
        }
    }
    cases.push(Query {
        proxy: [1.; 16],
        count: 17,
        ticket: 0,
    });
    cases
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cases = cases();
    let put = |dst: &mut Vec<u8>, value: u32| dst.extend_from_slice(&value.to_le_bytes());
    let mut raw = Vec::with_capacity(cases.len() * STRIDE as usize);
    for case in &cases {
        for v in [case.count, case.ticket, 0, 0] {
            put(&mut raw, v);
        }
        for f in case.proxy {
            put(&mut raw, f.to_bits());
        }
    }
    let software = std::env::var("PEN_TEST_REQUIRE_RADEON").as_deref() != Ok("1");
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
        || (!software && !info.name.contains("9070 XT"))
    {
        return Err(io::Error::other(format!("unexpected adapter {info:?}")).into());
    }
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Penumbra finite light tickets"),
        source: wgpu::ShaderSource::Wgsl(
            concat!(
                include_str!("../../../tools/penumbra/reference/finite_light_tickets.wgsl"),
                "
",
                r#"
struct Query { header: vec4<u32>, proxy: array<f32, 16> }
struct Reply { end: array<u32, 16>, sample: vec4<u32> }
@group(0) @binding(0) var<storage, read> queries: array<Query>;
@group(0) @binding(1) var<storage, read_write> replies: array<Reply>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= arrayLength(&queries) { return; }
    let input = queries[id.x];
    let table = light_ticket_table(input.proxy, input.header.x);
    let pick = sample_light_ticket(table, input.header.y);
    replies[id.x] = Reply(table.end, vec4(
        pick.light, pick.mass, bitcast<u32>(pick.inverse_pmf), table.count
    ));
}
"#
            )
            .into(),
        ),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &raw,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let buffer = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: STRIDE * cases.len() as u64,
            usage,
            mapped_at_creation: false,
        })
    };
    let output = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let capture = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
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
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups((cases.len() as u32).div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&output, 0, &capture, 0, STRIDE * cases.len() as u64);
    let submission = queue.submit([enc.finish()]);
    let slice = capture.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::Wait {
        submission_index: Some(submission),
        timeout: Some(Duration::from_secs(30)),
    })?;
    rx.recv_timeout(Duration::from_secs(35))??;
    let mapped = slice.get_mapped_range()?;
    let mut max_reciprocal_ulps = 0;
    for (q, bytes) in cases.iter().zip(mapped.chunks_exact(STRIDE as usize)) {
        let word = |i| u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
        let oracle = q
            .proxy
            .get(..q.count as usize)
            .and_then(LightTickets::from_binary_proxies);
        let valid_count = if oracle.is_some() { q.count } else { 0 };
        assert_eq!(word(19), valid_count, "{q:?}");
        let mut end = 0;
        for i in 0..16 {
            if i < valid_count as usize {
                end += oracle.as_ref().unwrap().mass(i).unwrap();
                assert_eq!(word(i), end, "CDF slot {i}: {q:?}");
            } else {
                assert_eq!(word(i), 0);
            }
        }
        if let Some((id, inverse)) = oracle.as_ref().and_then(|o| o.sample(q.ticket)) {
            assert_eq!(word(16) as usize, id, "{q:?}");
            assert_eq!(word(17), oracle.unwrap().mass(id).unwrap(), "{q:?}");
            max_reciprocal_ulps = max_reciprocal_ulps.max(word(18).abs_diff(inverse.to_bits()));
        } else {
            assert_eq!([word(16), word(17), word(18)], [u32::MAX, 0, 0], "{q:?}");
        }
    }
    assert!(
        max_reciprocal_ulps <= 1,
        "inverse PMF drift: {max_reciprocal_ulps} ULP"
    );
    println!(
        "adapter={}; {} selections and all 16 CDF slots exact; inverse weight <= {} ULP; renderer unchanged",
        info.name,
        cases.len(),
        max_reciprocal_ulps
    );
    Ok(())
}
