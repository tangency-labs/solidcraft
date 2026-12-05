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

#[path = "../../../crates/gpu/src/wavefront/contact_capture.rs"]
mod contact_capture;

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn main() -> Result<()> {
    let input = std::io::stdin();
    let mut input = input.lock();
    let output = std::io::stdout();
    let mut output = output.lock();
    let run_mode = std::env::args().nth(1);
    let retained_absorber = run_mode.as_deref() == Some("--retained-absorb-shade");
    let camera_leg = run_mode.as_deref() == Some("--retained-camera-return");
    let return_leg = camera_leg || run_mode.as_deref() == Some("--retained-support-return");
    let retained = return_leg || retained_absorber || run_mode.as_deref() == Some("--retained-glass-shade");
    const GRID_SLOTS: usize = 128;
    let grid_chain = run_mode.as_deref() == Some("--camera-owned-chain");
    let grid_return = grid_chain || run_mode.as_deref() == Some("--camera-owned-return");
    let grid_owned = grid_return || run_mode.as_deref() == Some("--camera-owned");
    let grid_hop = grid_owned || run_mode.as_deref() == Some("--camera-hop");
    let grid_bounce = grid_hop || run_mode.as_deref() == Some("--camera-bounce");
    let grid_curved = run_mode.as_deref() == Some("--camera-curved-direct");
    let grid = grid_curved || grid_bounce || run_mode.as_deref() == Some("--camera-grid");
    let glass = grid || retained || run_mode.as_deref() == Some("--glass");
    let mut camera_bytes = [0; 8016];
    input.read_exact(&mut camera_bytes)?;
    let width = word(&camera_bytes, 112);
    let height = word(&camera_bytes, 116);
    let pixels = if grid {
        let [fw, fh, x, y] = [7344, 7348, 7352, 7356].map(|i| word(&camera_bytes, i));
        let n = width.checked_mul(height).ok_or("camera tile exceeds pixel address space")?;
        if !(1..=if grid_owned { GRID_SLOTS as u32 } else {4096}).contains(&n) || !(1..=65536).contains(&fw) || !(1..=65536).contains(&fh)
            || fw.checked_mul(fh).is_none() || x.checked_add(width).is_none_or(|v| v > fw)
            || y.checked_add(height).is_none_or(|v| v > fh)
            || !matches!(word(&camera_bytes, 28), 0 | 0x3f800000) || word(&camera_bytes, 92) != 0
            || word(&camera_bytes, 132) != 0
        {
            return Err("unbounded or unsupported camera grid".into());
        }
        n
    } else {
        assert_eq!((width, height), (2, 1));
        2
    };
    let mut shapes = [0; 8];
    if glass {
        input.read_exact(&mut shapes)?;
    }
    let (geo_len, node_len) = if glass {
        let n = word(&shapes, 0) as usize;
        let m = word(&shapes, 4) as usize;
        let facet_cap = if retained || grid { 8192 } else { 256 };
        assert!((1..=facet_cap).contains(&n) && (1..=2 * n).contains(&m));
        (n * 144, m * 32)
    } else {
        (144, 32)
    };
    let mut geometry = vec![0; geo_len];
    let mut tree = vec![0; node_len];
    let mut flags = [0; 8];
    input.read_exact(&mut geometry)?;
    input.read_exact(&mut tree)?;
    input.read_exact(&mut flags)?;
    // The test wire requests its own bounded number of post-return
    // events. Older callers use none and keep their original protocol.
    let chain_steps = if grid_chain {
        let steps = word(&flags, 4);
        if !(1..=9).contains(&steps) {return Err("invalid deep optical event count".into());}
        steps
    } else {0};
    if grid_owned {
        let launch = camera_bytes[7984..8000].try_into()?;
        if camera_bytes[8008..8016] != [0;8] {
            return Err("caller supplied a GPU wire tag rather than a launch identity".into());
        }
        let capture=contact_capture::ContactCapture::from_frozen_inputs(
            launch, &camera_bytes, &geometry, &tree, &[],
        ).ok_or("missing frozen contact identity")?;
        for (i,key) in capture.wire_words().into_iter().enumerate() {
            let at=8008+4*i;
            camera_bytes[at..at+4].copy_from_slice(&key.to_le_bytes());
        }
    }
    let armed = !glass && word(&flags, 0) == 1;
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
    let (source, mut fixture) = if grid && !grid_owned {
        // Use the ordinary production kernels, without a two-slot proof
        // overlay. The grid stops before a possible inside-medium hit.
        (base.to_owned(), include_str!("deferred_wavefront_fixture.wgsl").to_owned())
    } else if glass {
        let classify = "// PENUMBRA_DEFERRED_CLASSIFY";
        let opaque_guard = "// PENUMBRA_DEFERRED_OPAQUE";
        assert_eq!(base.matches(opaque_guard).count(),1);
        assert_eq!(base.matches(classify).count(), 1);
        let interval = include_str!("enclosed_triangle.wgsl")
            .split_once("@compute @workgroup_size(64)")
            .ok_or("missing interval helper boundary")?
            .0
            .lines()
            .filter(|line| !line.starts_with("@group("))
            .collect::<Vec<_>>()
            .join("\n");
        (
            base.replace(classify, "if glass_wait(i,ray,h) { return; }")
                .replace(
                    "// PENUMBRA_DEFERRED_GLASS_ATTENUATION",
                    "w = deferred_owned_attenuation(i,ray.state.y,ray.medium.xyz,ray.weight.xyz,w);",
                )
                .replace(
                    "// PENUMBRA_DEFERRED_GLASS_ANCHOR",
                    "origin = deferred_exit_anchor(i,ray.state.y,origin);",
                )
                .replace(
                    opaque_guard,
                    &format!("if deferred_support(i,ray) {{ return; }}\n    {opaque_guard}"),
                ),
            interval + "\n" + include_str!("deferred_glass_wavefront.wgsl"),
        )
    } else {
        (
            base.replace(marker, "if fixture_wait(i,ray) { return; }"),
            include_str!("deferred_wavefront_fixture.wgsl").to_owned(),
        )
    };
    if grid_owned {
        // Qualification-only specialization of the shared proof fixture.
        // The legacy two-slot fixture and production source keep their own gates.
        let slots = "const GLASS_SLOT_CAP: u32 = 2u;";
        let certify = "const GLASS_CERTIFY_ALL: bool = false;";
        assert_eq!(fixture.matches(slots).count(), 1);
        assert_eq!(fixture.matches(certify).count(), 1);
        fixture = fixture
            .replace(slots, &format!("const GLASS_SLOT_CAP: u32 = {GRID_SLOTS}u;"))
            .replace(certify, "const GLASS_CERTIFY_ALL: bool = true;");
    }
    let source = [
        source.as_str(),
        include_str!("../../../crates/gpu/src/wavefront/closed_carrier_forward.wgsl"),
        include_str!("../../../crates/gpu/src/wavefront/smooth_interface.wgsl"),
        include_str!("../../../crates/gpu/src/wavefront/rough_interface.wgsl"),
        include_str!("../../../crates/gpu/src/wavefront/hdr_stub.wgsl"),
        masks,
        include_str!("../../../crates/gpu/src/wavefront/aging_wavefront.wgsl"),
        fixture.as_str(),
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
        if glass && (!grid || grid_owned) {
            "resume_glass"
        } else {
            "resume_fixture"
        },
        "shade",
        "shadow",
        "accumulate",
    ]
    .map(pipe);
    if let Some(error) = pollster::block_on(scope.pop()) {
        return Err(error.into());
    }
    let create = |contents: &[u8], usage: B| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents,
            usage,
        })
    };
    let mut ctl = vec![0; if grid_owned { 16+192*GRID_SLOTS } else if glass { 400 } else { 48 }];
    ctl[..8].copy_from_slice(&flags);
    let camera = create(&camera_bytes, B::UNIFORM);
    let triangles = create(&geometry, B::STORAGE);
    let nodes = create(&tree, B::STORAGE);
    let mut path_data = vec![0; 176 * pixels as usize];
    let mut incoming = vec![0; 4 * (1 + pixels as usize)];
    if retained {
        // Private input is submitted only after independent exact CPU replay
        // over all geometry. The compact textureless fixture shades the
        // actual retained facets; it is not a full scene traversal.
        input.read_exact(&mut ctl[..368])?;
        if return_leg {
            // The input may carry exact replies, but never a parked slot
            // for this live first-trace fixture. Only intersect may park it.
            ctl[16..80].fill(0);
        }
        input.read_exact(&mut path_data)?;
        let paths = word(&ctl, 4);
        assert!(paths == 1 || paths == 2);
        incoming[..4].copy_from_slice(&paths.to_le_bytes());
        incoming[8..12].copy_from_slice(&1u32.to_le_bytes());
    }
    let paths = create(&path_data, B::STORAGE | B::COPY_SRC);
    let q0 = create(&incoming, B::STORAGE | B::COPY_DST | B::COPY_SRC);
    let q1 = create(&vec![0; incoming.len()], B::STORAGE | B::COPY_DST | B::COPY_SRC);
    let film = create(&vec![0; 16 * pixels as usize], B::STORAGE | B::COPY_SRC);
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
            p.dispatch_workgroups(pixels.div_ceil(64), 1, 1);
        }
        queue.submit([encoder.finish()]);
    };
    if grid_curved {
        // Read-only trajectory receipt for the unmodified production kernels.
        // No proof buffers or diagnostic shade overrides are used.
        let size = (176 * pixels) as u64;
        dispatch(&even, &[&primary]);
        output.write_all(&readback(&device,&queue,&paths,size)?)?;
        for bounce in 0..12 {
            let (bind, next) = if bounce%2==0 {(&even,&q1)} else {(&odd,&q0)};
            queue.write_buffer(next,0,&[0;4]);
            dispatch(bind,&[&intersect]);
            output.write_all(&readback(&device,&queue,&paths,size)?)?;
            dispatch(bind,&[&shade]);
            output.write_all(&readback(&device,&queue,&paths,size)?)?;
        }
        return Ok(());
    }
    if grid {
        // Genuine production primary and exterior intersect over the complete
        // supplied BVH. No packed host-ray injection, optical resume or film.
        let size = (176 * pixels) as u64;
        dispatch(&even, &[&primary]);
        output.write_all(&readback(&device, &queue, &paths, size)?)?;
        output.write_all(&readback(&device, &queue, &q0, incoming.len() as u64)?)?;
        dispatch(&even, &[&intersect]);
        output.write_all(&readback(&device, &queue, &paths, size)?)?;
        if grid_bounce {
            dispatch(&even, &[&shade]);
            output.write_all(&readback(&device, &queue, &paths, size)?)?;
            let next = readback(&device, &queue, &q1, incoming.len() as u64)?;
            let n = word(&next, 0) as usize;
            if n > pixels as usize {
                return Err("native camera continuation queue overflow".into());
            }
            output.write_all(&next[..4*(1+n)])?;
            if grid_owned {
                let shaded=readback(&device,&queue,&paths,size)?;
                let mut inside=vec![0; incoming.len()];
                let mut count=0usize;
                let mut included=vec![false;pixels as usize];
                for j in 0..n {
                    let i=word(&next,4*(j+1)) as usize;
                    if i>=pixels as usize || included[i] {return Err("invalid outgoing slot".into());}
                    // Preserve native identities; only inside paths take
                    // part in this exact second-boundary qualification.
                    included[i]=true;
                    if word(&shaded,176*i+172)!=0 {
                        count+=1;
                        inside[4*count..4*(count+1)].copy_from_slice(&(i as u32).to_le_bytes());
                    }
                }
                for (i,present) in included.iter_mut().enumerate() {
                    *present &= word(&shaded,176*i+172)!=0;
                }
                inside[..4].copy_from_slice(&(count as u32).to_le_bytes());
                queue.write_buffer(&q1,0,&inside);
                queue.write_buffer(&q0,0,&[0;4]);
                queue.write_buffer(&deferred,0,&719u32.to_le_bytes());
                queue.write_buffer(&deferred,4,&pixels.to_le_bytes());
                dispatch(&odd,&[&intersect]);
                let pending_size=(16+32*GRID_SLOTS) as u64;
                let parked=readback(&device,&queue,&deferred,pending_size)?;
                output.write_all(&parked)?;
                output.flush()?;
                if word(&parked,8)!=0 ||
                    included.iter().enumerate().any(|(i,yes)| word(&parked,16+32*i)!=u32::from(*yes)) {
                    return Err("untracked inside-glass slot".into());
                }
                let mut answers=vec![0;128*GRID_SLOTS];
                input.read_exact(&mut answers)?;
                queue.write_buffer(&deferred,pending_size,&answers);
                dispatch(&odd,&[&resume]);
                let claimed=readback(&device,&queue,&deferred,pending_size)?;
                output.write_all(&claimed)?;
                output.write_all(&readback(&device,&queue,&paths,size)?)?;
                let ready=included.iter().enumerate().all(|(i,yes)| word(&claimed,16+32*i)==2*u32::from(*yes));
                if !ready { return Ok(()); }
                dispatch(&odd,&[&shade]);
                output.write_all(&readback(&device,&queue,&paths,size)?)?;
                let outgoing=readback(&device,&queue,&q0,incoming.len() as u64)?;
                let count=word(&outgoing,0) as usize;
                if count>pixels as usize {return Err("invalid second continuation queue".into());}
                output.write_all(&outgoing[..4*(1+count)])?;
                if !grid_return { return Ok(()); }
                // Follow only live controlled rough support legs. A null
                // draw has no queue slot and must not reach this pass.
                let mut support_queue = vec![0; incoming.len()];
                let mut supports = vec![false; pixels as usize];
                let mut n_support = 0usize;
                for entry in 0..count {
                    let i=word(&outgoing,4*(1+entry)) as usize;
                    if i>=pixels as usize {return Err("invalid support queue identity".into());}
                    if word(&answers,128*i+28)!=6 {continue;}
                    if supports[i] {return Err("duplicate support continuation".into());}
                    supports[i]=true;
                    n_support+=1;
                    support_queue[4*n_support..4*(n_support+1)].copy_from_slice(&(i as u32).to_le_bytes());
                }
                support_queue[..4].copy_from_slice(&(n_support as u32).to_le_bytes());
                queue.write_buffer(&q0,0,&support_queue);
                queue.write_buffer(&q1,0,&[0;4]);
                queue.write_buffer(&deferred,0,&720u32.to_le_bytes());
                queue.write_buffer(&deferred,16,&[0;32*GRID_SLOTS]);
                dispatch(&even,&[&intersect]);
                let parked=readback(&device,&queue,&deferred,pending_size)?;
                output.write_all(&parked)?;
                output.flush()?;
                if word(&parked,8)!=0 ||
                    supports.iter().enumerate().any(|(i,yes)| word(&parked,16+32*i)!=u32::from(*yes)) {
                    return Err("untracked rough support return".into());
                }
                input.read_exact(&mut answers)?;
                queue.write_buffer(&deferred,pending_size,&answers);
                dispatch(&even,&[&resume]);
                let claimed=readback(&device,&queue,&deferred,pending_size)?;
                output.write_all(&claimed)?;
                output.write_all(&readback(&device,&queue,&paths,size)?)?;
                if supports.iter().enumerate().any(|(i,yes)| word(&claimed,16+32*i)!=2*u32::from(*yes)) {
                    return Ok(());
                }
                dispatch(&even,&[&shade]);
                output.write_all(&readback(&device,&queue,&paths,size)?)?;
                let returned=readback(&device,&queue,&q1,incoming.len() as u64)?;
                let n=word(&returned,0) as usize;
                if n>n_support {return Err("invalid support-return continuation count".into());}
                output.write_all(&returned[..4*(1+n)])?;
                if !grid_chain { return Ok(()); }

                // Repeatedly keep only paths which actually stayed in
                // glass. Queue membership and medium are measured, not
                // inferred from a reply or its anticipated stochastic branch.
                let mut previous = supports;
                let mut output_queue = returned;
                let mut n = n;
                for epoch in 721u32..721+chain_steps {
                    let before = readback(&device,&queue,&paths,size)?;
                    let (bind, incoming, next) = if epoch&1==1 {(&odd,&q1,&q0)} else {(&even,&q0,&q1)};
                    let mut interior = vec![false; pixels as usize];
                    let mut count = 0usize;
                    support_queue.fill(0);
                    for entry in 0..n {
                        let i=word(&output_queue,4*(1+entry)) as usize;
                        if i>=pixels as usize || !previous[i] {
                            return Err("untracked continuation after support return".into());
                        }
                        if word(&before,176*i+172)==0 {continue;}
                        if interior[i] {return Err("duplicate interior reflection".into());}
                        interior[i]=true;
                        count+=1;
                        support_queue[4*count..4*(count+1)].copy_from_slice(&(i as u32).to_le_bytes());
                    }
                    support_queue[..4].copy_from_slice(&(count as u32).to_le_bytes());
                    queue.write_buffer(incoming,0,&support_queue);
                    queue.write_buffer(next,0,&[0;4]);
                    queue.write_buffer(&deferred,0,&epoch.to_le_bytes());
                    queue.write_buffer(&deferred,16,&[0;32*GRID_SLOTS]);
                    dispatch(bind,&[&intersect]);
                    let parked=readback(&device,&queue,&deferred,pending_size)?;
                    output.write_all(&parked)?;
                    output.flush()?;
                    if word(&parked,8)!=0 ||
                        interior.iter().enumerate().any(|(i,yes)| word(&parked,16+32*i)!=u32::from(*yes)) {
                        return Err("untracked repeated optical event".into());
                    }
                    if count==0 {break;}
                    input.read_exact(&mut answers)?;
                    queue.write_buffer(&deferred,pending_size,&answers);
                    dispatch(bind,&[&resume]);
                    let claimed=readback(&device,&queue,&deferred,pending_size)?;
                    output.write_all(&claimed)?;
                    output.write_all(&readback(&device,&queue,&paths,size)?)?;
                    if interior.iter().enumerate().any(|(i,yes)| word(&claimed,16+32*i)!=2*u32::from(*yes)) {
                        return Ok(());
                    }
                    dispatch(bind,&[&shade]);
                    output.write_all(&readback(&device,&queue,&paths,size)?)?;
                    output_queue=readback(&device,&queue,next,support_queue.len() as u64)?;
                    n=word(&output_queue,0) as usize;
                    if n>count {return Err("invalid deep continuation count".into());}
                    output.write_all(&output_queue[..4*(1+n)])?;
                    previous=interior;
                }
                return Ok(());
            }
            if grid_hop {
                // Capture only the nominal next hit. No second shade may
                // run before an inside-medium event is independently proved.
                dispatch(&odd, &[&intersect]);
                output.write_all(&readback(&device, &queue, &paths, size)?)?;
            }
        }
        return Ok(());
    }
    if retained {
        let count = word(&ctl, 4) as usize;
        let size = (176 * count) as u64;
        let (support_bind, next_bind, support_out, next_out) = if camera_leg {
            // Trace the two declared exterior camera rays before accepting
            // any support reply. Native dielectric shade supplies refraction.
            dispatch(&even, &[&intersect]);
            output.write_all(&readback(&device,&queue,&paths,size)?)?;
            let initial_pending = readback(&device,&queue,&deferred,80)?;
            if word(&initial_pending,8)!=0 ||
                (0..count).any(|i| word(&initial_pending,16+32*i)!=0) {
                return Err("unproved event in exterior camera probe".into());
            }
            dispatch(&even, &[&shade]);
            output.write_all(&readback(&device,&queue,&paths,size)?)?;
            let entered = readback(&device,&queue,&q1,4)?;
            output.write_all(&entered)?;
            if word(&entered,0)!=count as u32 { return Ok(()); }
            queue.write_buffer(&deferred,0,&(word(&ctl,0)+1).to_le_bytes());
            queue.write_buffer(&q0,0,&[0;4]);
            (&odd,&even,&q0,&q1)
        } else {
            (&even,&odd,&q1,&q0)
        };
        if return_leg {
            dispatch(support_bind, &[&intersect]);
            let parked = readback(&device,&queue,&deferred,80)?;
            output.write_all(&parked)?;
            output.write_all(&readback(&device,&queue,&paths,size)?)?;
            output.flush()?;
            if (0..count).any(|i| word(&parked,16+32*i) != 1) { return Ok(()); }
            if camera_leg {
                let mut answers = [0;256];
                input.read_exact(&mut answers)?;
                queue.write_buffer(&deferred,80,&answers);
            }
        }
        dispatch(support_bind, &[&resume]);
        let result = readback(&device, &queue, &deferred, 80)?;
        output.write_all(&result)?;
        output.write_all(&readback(&device, &queue, &paths, size)?)?;
        if (0..count).any(|i| word(&result, 16 + 32 * i) != 2) {
            return Ok(());
        }
        dispatch(support_bind, &[&shade]);
        output.write_all(&readback(&device, &queue, &paths, size)?)?;
        output.write_all(&readback(&device, &queue, &deferred, 368)?[336..])?;
        if return_leg {
            let next_epoch = word(&ctl,0)+if camera_leg {2} else {1};
            let queued = readback(&device,&queue,support_out,4)?;
            output.write_all(&queued)?;
            if word(&queued,0) != count as u32 { return Ok(()); }
            queue.write_buffer(&deferred,0,&next_epoch.to_le_bytes());
            queue.write_buffer(&deferred,16,&[0;320]);
            queue.write_buffer(next_out,0,&[0;4]);
            dispatch(next_bind,&[&intersect]);
            let parked = readback(&device,&queue,&deferred,80)?;
            output.write_all(&parked)?;
            output.write_all(&readback(&device,&queue,&paths,size)?)?;
            output.flush()?;
            if (0..count).any(|i| word(&parked,16+32*i) != 1) { return Ok(()); }
            let mut answers = [0;256];
            input.read_exact(&mut answers)?;
            queue.write_buffer(&deferred,80,&answers);
            dispatch(next_bind,&[&resume]);
            let claimed = readback(&device,&queue,&deferred,80)?;
            output.write_all(&claimed)?;
            output.write_all(&readback(&device,&queue,&paths,size)?)?;
            if (0..count).any(|i| word(&claimed,16+32*i) != 2) {
                output.write_all(&readback(&device,&queue,&film,32)?)?;
                return Ok(());
            }
            dispatch(next_bind,&[&shade]);
            output.write_all(&readback(&device,&queue,&paths,size)?)?;
            output.write_all(&readback(&device,&queue,&deferred,400)?[336..])?;
            output.write_all(&readback(&device,&queue,next_out,4)?)?;
            dispatch(&even,&[&sum]);
            output.write_all(&readback(&device,&queue,&film,32)?)?;
            return Ok(());
        }
        if retained_absorber {
            output.write_all(&readback(&device, &queue, &q1, 4)?)?;
            dispatch(&even, &[&sum]);
            output.write_all(&readback(&device, &queue, &film, 32)?)?;
        }
        return Ok(());
    }
    if glass {
        let capacity = word(&flags, 0);
        assert!(capacity == 1 || capacity == 2);
        let inventory_limit = word(&flags, 4).to_le_bytes();
        dispatch(&even, &[&primary]);
        for bounce in 0..3 {
            let epoch = (9000u32 + bounce).to_le_bytes();
            ctl.fill(0);
            ctl[..4].copy_from_slice(&epoch);
            ctl[4..8].copy_from_slice(&capacity.to_le_bytes());
            ctl[12..16].copy_from_slice(&inventory_limit);
            queue.write_buffer(&deferred, 0, &ctl[..336]);
            let (bind, outgoing) = if bounce % 2 == 0 {
                (&even, &q1)
            } else {
                (&odd, &q0)
            };
            queue.write_buffer(outgoing, 0, &[0; 4]);
            dispatch(bind, &[&intersect]);
            let receipt = readback(&device, &queue, &deferred, 80)?;
            let waiting = [16, 48].map(|i| word(&receipt, i) == 1);
            output.write_all(&receipt)?;
            output.write_all(&readback(&device, &queue, &paths, 352)?)?;
            if bounce == 2 {
                output.write_all(&readback(&device, &queue, &deferred, 368)?[336..])?;
            }
            output.flush()?;
            if word(&receipt, 8) != 0 {
                output.write_all(&readback(&device, &queue, &film, 32)?)?;
                return Ok(());
            }
            if waiting.iter().any(|&active| active) {
                let mut answers = [0; 256];
                input.read_exact(&mut answers)?;
                queue.write_buffer(&deferred, 80, &answers);
                dispatch(bind, &[&resume]);
                let result = readback(&device, &queue, &deferred, 80)?;
                output.write_all(&result)?;
                output.flush()?;
                if ![16, 48]
                    .into_iter()
                    .zip(waiting)
                    .all(|(offset, was_waiting)| {
                        word(&result, offset) == if was_waiting { 2 } else { 0 }
                    })
                {
                    output.write_all(&readback(&device, &queue, &paths, 352)?)?;
                    output.write_all(&readback(&device, &queue, &film, 32)?)?;
                    return Ok(());
                }
            }
            dispatch(bind, &[&shade, &shadow]);
        }
        dispatch(&even, &[&sum]);
        output.write_all(&readback(&device, &queue, &film, 32)?)?;
        return Ok(());
    }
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
