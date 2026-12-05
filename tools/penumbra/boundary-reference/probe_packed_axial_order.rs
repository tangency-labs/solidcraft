//! Native replay for nearly coincident axial-plane events in the registered witness.
use std::time::Duration;
use wgpu::util::DeviceExt;

const N: u32 = 4096;
const WRONG_SIGN_SENTINELS: [[u32; 6]; 7] = [
    [
        0x402eb65b, 0xbf12ba2d, 0x3ea76eca, 0x40a62ce8, 0xbcfa1c78, 0x3f04643b,
    ],
    [
        0x400c8f10, 0xbe542515, 0x3ead6d6c, 0x3fe8772a, 0xbed50712, 0x3ea112ec,
    ],
    [
        0x3f9b1cd1, 0xbee0a60b, 0x3e856dd1, 0x3f9c0b75, 0xbe34a872, 0x3e619f00,
    ],
    [
        0x3f9a87f3, 0xbef20ab9, 0x3e4df96e, 0x40090004, 0xbf5459e6, 0x3eb612a5,
    ],
    [
        0x400c054d, 0xbe920ac6, 0x3f0d8fec, 0x3f3d94d5, 0xbf3c6270, 0x3ea906cc,
    ],
    [
        0x3fa38e9e, 0xbe9ae218, 0x3e309761, 0x3fb57cd6, 0xbd00b707, 0x3e21f3e5,
    ],
    [
        0x3fd36294, 0xbe18ec85, 0x3f205112, 0x3eb7e5aa, 0xbf34403f, 0x3ebd51a7,
    ],
];

fn exact_order(row: [f32; 6]) -> i32 {
    let unpack = |x: f32, allow_zero: bool| -> Option<(i128, i32)> {
        let bits = x.to_bits();
        let exp = ((bits >> 23) & 255) as i32;
        if allow_zero && bits & 0x7fffffff == 0 {
            return Some((0, 0));
        }
        if exp == 0 || exp == 255 {
            return None;
        }
        let m = i128::from((bits & 0x7fffff) | 0x800000);
        Some((if bits >> 31 == 0 { m } else { -m }, exp))
    };
    let [a, oa, da, g, og, dg] = row;
    let (
        Some((a, e1)),
        Some((oa, e2)),
        Some((da, e3)),
        Some((g, e4)),
        Some((og, e5)),
        Some((dg, e6)),
    ) = (
        unpack(a, true),
        unpack(oa, true),
        unpack(da, false),
        unpack(g, true),
        unpack(og, true),
        unpack(dg, false),
    )
    else {
        return 2;
    };
    let sa = da.signum();
    let sg = dg.signum();
    let mut terms = vec![
        (a * sa * dg.abs(), e1 + e6),
        (-oa * sa * dg.abs(), e2 + e6),
        (-g * sg * da.abs(), e4 + e3),
        (og * sg * da.abs(), e5 + e3),
    ];
    terms.retain(|(m, _)| *m != 0);
    let Some(base) = terms.iter().map(|(_, e)| *e).min() else {
        return 0;
    };
    if terms.iter().any(|(_, e)| e - base > 76) {
        return 2;
    }
    terms
        .iter()
        .map(|(m, e)| m << (e - base))
        .sum::<i128>()
        .signum() as i32
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("../../../crates/gpu/src/wavefront/wavefront.wgsl");
    let start = source
        .find("const PLANE_ORDER_UNRESOLVED")
        .ok_or("missing integer ordering")?;
    let end = source
        .find("fn shell_dp_dot(")
        .ok_or("missing arithmetic source boundary")?;
    let probe = format!(
        "{0}\n{1}",
        &source[start..end],
        r#"
@group(0) @binding(0) var<storage, read> inputs: array<f32>;
@group(0) @binding(1) var<storage, read_write> outputs: array<vec2<i32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>){
    let i=id.x;
    if i>=arrayLength(&outputs) || i>=arrayLength(&inputs)/6u {return;}
    let j=i*6u;
    let ap=inputs[j]; let ao=inputs[j+1u]; let ad=inputs[j+2u];
    let gp=inputs[j+3u]; let go=inputs[j+4u]; let gd=inputs[j+5u];
    let an=shell_dp_sum(ap,-ao)*sign(ad);
    let gn=shell_dp_sum(gp,-go)*sign(gd);
    let left=shell_dp_mul(an,vec2(abs(gd),0.0));
    let right=shell_dp_mul(gn,vec2(abs(ad),0.0));
    let delta=shell_dp_sub(left,right);
    let ordering=delta.x+delta.y;
    let residual=1.0e-12*max(1.0,max(abs(left.x),abs(right.x)));
    let old=select(i32(sign(ordering)),0,abs(ordering)<=residual);
    outputs[i]=vec2(old,packed_plane_order(ap,ao,ad,gp,go,gd));
}
"#
    );
    let software = match std::env::args().nth(1).as_deref() {
        Some("--software") => true,
        Some("--hardware") => false,
        _ => return Err("select adapter class".into()),
    };
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        force_fallback_adapter: software,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    if (info.device_type == wgpu::DeviceType::Cpu) != software {
        return Err("unexpected adapter class".into());
    }
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let mut rows: Vec<[f32; 6]> = WRONG_SIGN_SENTINELS
        .into_iter()
        .map(|r| r.map(f32::from_bits))
        .collect();
    let one = f32::from_bits(0x3f800001);
    rows.extend([
        [one, 0., 1., f32::from_bits(0x3f800002), 0., one], // residual survives only exact ordering
        [2., 1., 0.5, -4., -2., -1.],                       // true packed tie
        [1., 2., -1., 2., 1., 1.],                          // opposed directions, true tie
        [0., 0., 1., -0., 0., -1.],
        [2f32.powi(76), 1., 1., 2f32.powi(76), 1., 1.], // exact exponent limit
        [2f32.powi(77), 1., 1., 2f32.powi(77), 1., 1.], // budgeted refusal
        [f32::from_bits(1), 0., 1., 1., 0., 1.],        // subnormal refusal
        [1., 0., 0., 1., 0., 1.],                       // parallel-axis refusal
    ]);
    let mut state = 123u32;
    let mut sample = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 8) as f32 / 16777216.0
    };
    while rows.len() < (N as usize) {
        let pa = 1.0 + 2.0 * sample();
        let oa = -0.9 * sample();
        let da = 0.125 + 0.52 * sample();
        let og = -0.9 * sample();
        let dg = 0.125 + 0.52 * sample();
        let pg = ((f64::from(pa) - f64::from(oa)) * f64::from(dg) / f64::from(da) + f64::from(og))
            as f32;
        let (sa, sg) = (
            (-1f32).powi((rows.len() & 1) as i32),
            (-1f32).powi(((rows.len() >> 1) & 1) as i32),
        );
        rows.push([pa * sa, oa * sa, da * sa, pg * sg, og * sg, dg * sg]);
    }
    let raw: Vec<u8> = rows
        .iter()
        .flatten()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    let len = u64::from(N) * 8;
    let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &raw,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let make = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: len,
            usage,
            mapped_at_creation: false,
        })
    };
    let ob = make(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let readback = make(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(probe.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: ib.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: ob.as_entire_binding(),
            },
        ],
    });
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(N.div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&ob, 0, &readback, 0, len);
    let cmd = queue.submit([enc.finish()]);
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::Wait {
        submission_index: Some(cmd),
        timeout: Some(Duration::from_secs(8)),
    })?;
    rx.recv_timeout(Duration::from_secs(10))??;
    let result = slice.get_mapped_range()?;
    let (mut wrong, mut abstained, mut ties, mut unsupported) = (0, 0, 0, 0);
    for (i, (row, raw)) in rows.into_iter().zip(result.chunks_exact(8)).enumerate() {
        let old = i32::from_le_bytes(raw[..4].try_into()?);
        let got = i32::from_le_bytes(raw[4..].try_into()?);
        let reference = exact_order(row);
        assert_eq!(got, reference, "case {i}: {:?}", row.map(f32::to_bits));
        match reference {
            2 => unsupported += 1,
            0 => ties += 1,
            v if old == 0 => {
                let _ = v;
                abstained += 1;
            }
            v if old != v => wrong += 1,
            _ => {}
        }
    }
    println!(
        "adapter={:?} driver={:?} cases={N} old_wrong_sign={wrong} old_abstained={abstained} exact_ties={ties} refused_domain={unsupported} new_mismatches=0",
        info.name, info.driver_info
    );
    Ok(())
}
