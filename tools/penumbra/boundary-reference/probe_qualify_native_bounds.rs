//! Validate the fully patched live-source shader with Naga, then run one
//! tiny synthetic workgroup using the identical injected lane. Software only.
use naga::{
    front::wgsl::parse_str,
    valid::{Capabilities, ValidationFlags, Validator},
};
use std::time::Duration;
use wgpu::util::DeviceExt;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("missing private instrumented live WGSL")?;
    let patched = std::fs::read_to_string(path)?;
    let module = parse_str(&patched).map_err(|e| e.emit_to_string(&patched))?;
    Validator::new(ValidationFlags::all(), Capabilities::all()).validate(&module)?;
    assert!(
        ["primary", "intersect", "shade", "shadow", "accumulate"]
            .iter()
            .all(|p| module.entry_points.iter().any(|e| e.name == *p))
    );

    let probe = concat!(
        include_str!("qualify_native_bounds.wgsl"),
        r#"
struct Queue { size: atomic<u32>, ids: array<u32> };
@group(0) @binding(5) var<storage, read_write> outgoing: Queue;
@compute @workgroup_size(16)
fn probe(@builtin(global_invocation_id) id:vec3<u32>){
    let x=id.x;
    if x==0u {_ = native_bounds_check(NATIVE_BOUNDS_PRIMARY,native_bounds_pixels(256u,96u,24576u));}
    if x==1u {_ = native_bounds_check(NATIVE_BOUNDS_INCOMING,native_bounds_span(0u,8u,8u));}
    if x==2u {_ = native_bounds_check(NATIVE_BOUNDS_RAY,native_bounds_span(7u,1u,7u));}
    if x==3u {_ = native_bounds_check(NATIVE_BOUNDS_BVH_NODE,native_bounds_span(0u,1u,0u));}
    if x==4u {_ = native_bounds_check(NATIVE_BOUNDS_BVH_LEAF,native_bounds_span(0xffffffffu,2u,0xffffffffu));}
    if x==5u {_ = native_bounds_check(NATIVE_BOUNDS_BVH_CHILD,native_bounds_span(56u,2u,57u));}
    if x==6u {_ = native_bounds_check(NATIVE_BOUNDS_ACCUMULATE,native_bounds_pixels(0xffffffffu,2u,0xffffffffu));}
    if x==7u {_ = native_bounds_check(NATIVE_BOUNDS_FILM_GUIDE,native_bounds_span(364u,12u,376u));}
    if x==8u {
        let cases=array<f32,8>(0.0,16.0,-1.0,17.0,15.5,bitcast<f32>(0x7f800000u),bitcast<f32>(0x7fc00000u),1.0);
        let expected=array<bool,8>(true,true,false,false,false,false,false,true);
        var closed=true;
        for(var i=0u;i<8u;i++) {closed=closed && native_bounds_studio_count(cases[i])==expected[i];}
        // A mismatch in count checks must set the count fault bit.
        _ = native_bounds_check(NATIVE_BOUNDS_LIGHT_COUNT,closed);
    }
    if x==9u {_ = native_bounds_check(NATIVE_BOUNDS_LIGHT_INDEX,16u<16u);}
    if x==10u {
        let ids=array<u32,7>(0u,42u,43u,0xfffffdffu,0xfffffe00u,0xfffffffeu,0xffffffffu);
        let caps=array<u32,7>(0u,43u,43u,0xffffffffu,0xffffffffu,0xffffffffu,0xffffffffu);
        let expected=array<bool,7>(false,true,false,true,false,false,false);
        var correct=true;
        for(var i=0u;i<7u;i++){correct=correct && native_bounds_mesh_id(ids[i],caps[i],0xfffffe00u)==expected[i];}
        _=native_bounds_check(NATIVE_BOUNDS_SHADE_TRI,correct);
    }
    if x==11u {_=native_bounds_check(NATIVE_BOUNDS_SHADOW_TRI,native_bounds_mesh_id(43u,43u,0xfffffe00u));}
    if x==12u {
        let cases=native_bounds_optical_slot(49u,50u) && !native_bounds_optical_slot(50u,50u)
            && !native_bounds_optical_slot(0u,0u) && !native_bounds_optical_slot(0u,51u);
        _=native_bounds_check(NATIVE_BOUNDS_OPTICAL_SLOT,cases);
    }
    if x==13u {
        let cases=native_bounds_optical_face(4u,true) && !native_bounds_optical_face(5u,true)
            && native_bounds_optical_face(5u,false) && !native_bounds_optical_face(6u,false);
        _=native_bounds_check(NATIVE_BOUNDS_OPTICAL_FACE,cases);
    }
    if x==14u {
        let cases=native_bounds_hdr_grid(512u,256u,131072u,131072u)
            && !native_bounds_hdr_grid(0u,256u,0u,131072u)
            && !native_bounds_hdr_grid(512u,256u,131072u,131071u)
            && !native_bounds_hdr_grid(0xffffffffu,2u,0xfffffffeu,0xffffffffu)
            && !native_bounds_hdr_grid(2u,4u,7u,8u);
        _=native_bounds_check(NATIVE_BOUNDS_HDR_GRID,cases);
    }
    if x==15u {
        let cases=native_bounds_hdr_pair(0u,3u,4u)
            && !native_bounds_hdr_pair(0u,4u,4u)
            && !native_bounds_hdr_pair(4u,0u,4u);
        _=native_bounds_check(NATIVE_BOUNDS_HDR_ENTRY,cases);
    }
    let slot=native_bounds_reserve_outgoing();
    if slot!=NATIVE_BOUNDS_QUEUE_REFUSED {outgoing.ids[slot]=x+1u;}
}
"#
    );
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::None,
        force_fallback_adapter: true,
        compatible_surface: None,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    assert_eq!(
        (info.backend, info.device_type),
        (wgpu::Backend::Vulkan, wgpu::DeviceType::Cpu)
    );
    let (d, q) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(probe.into()),
    });
    let pipeline = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &shader,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    let host = [419u32, 0, 0, 0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    let output = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &host,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    });
    let queue = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &[0; 24],
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    });
    let capture = d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 40,
        mapped_at_creation: false,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
    });
    let group = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 5, resource: queue.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 12, resource: output.as_entire_binding() },
        ],
    });
    let mut enc = d.create_command_encoder(&Default::default());
    {
        let mut p = enc.begin_compute_pass(&Default::default());
        p.set_pipeline(&pipeline);
        p.set_bind_group(0, &group, &[]);
        p.dispatch_workgroups(1, 1, 1);
    }
    enc.copy_buffer_to_buffer(&output, 0, &capture, 0, 16);
    enc.copy_buffer_to_buffer(&queue, 0, &capture, 16, 24);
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
    let buf = slice.get_mapped_range()?;
    let ledger = buf
        .chunks_exact(4)
        .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
        .collect::<Vec<_>>();
    assert_eq!(&ledger[..4], &[419, 131071, 6780, 0]);
    assert_eq!(ledger[4],5);
    let mut tickets=ledger[5..].to_vec();
    tickets.sort_unstable();
    assert!(tickets.iter().all(|i| (1..=16).contains(i)));
    tickets.dedup();
    assert_eq!(tickets.len(),5);
    println!(
        "Actual live-source WGSL validated. Software Vulkan: 17 domains seen, 8 sticky fault classes, 5 unique queue reservations for 16 contenders; 8 light-count and 7 mesh-ID, 8 optical slot/face and 8 HDR grid/index cases agreed."
    );
    Ok(())
}
