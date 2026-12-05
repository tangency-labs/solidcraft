use std::{io::Read,time::Duration};
use wgpu::{self, util::DeviceExt};
fn main()->Result<(),Box<dyn std::error::Error>> {
    let mut args=std::env::args().skip(1);
    let entry=args.next().unwrap_or_else(||"main".to_owned());
    let mode=args.next();
    assert!(matches!(mode.as_deref(),None|Some("--exact")|Some("--exact-window")|Some("--slab")|Some("--anchor")|Some("--contact-slots")|Some("--carrier-front")));
    assert!(args.next().is_none());
    assert!(matches!(entry.as_str(),"main"|"order_pairs"|"select_packet"));
    let mut raw=Vec::new();
    std::io::stdin().read_to_end(&mut raw)?;
    let slots=mode.as_deref()==Some("--contact-slots");
    let carrier=mode.as_deref()==Some("--carrier-front");
    if carrier { assert_eq!(entry,"main"); }
    let slab=mode.as_deref()==Some("--slab");
    let anchor=mode.as_deref()==Some("--anchor");
    assert!(!(slab||anchor) || entry=="main" || (anchor && entry=="select_packet"));
    assert!(entry!="select_packet" || anchor);
    let lane=if anchor {128} else if slab {112} else if carrier {64} else {96};
    assert!(!raw.is_empty() && (slots || raw.len()%lane==0) && raw.len()<=10_000*lane);
    let stride=match entry.as_str() {"select_packet"=>8*lane,"main"=>lane,_=>2*lane};
    if !slots {assert_eq!(raw.len()%stride,0);}
    let count=if slots {
        assert_eq!(entry,"main");
        let u=|i:usize|u32::from_le_bytes(raw[i*4..(i+1)*4].try_into().unwrap()) as usize;
        assert!(raw.len()>=48 && raw.len()%16==0);
        let (table,q)=(u(0),u(1));
        assert!(table>0 && table<=8192 && q>0 && raw.len()==16*(1+table+q));
        let v=|i|u(4+4*i);
        assert!((1..table).all(|i|v(i-1)<v(i)));
        q
    }else{raw.len()/stride};
    let inst=wgpu::Instance::new(wgpu::InstanceDescriptor {backends:wgpu::Backends::VULKAN,..wgpu::InstanceDescriptor::new_without_display_handle()});
    let sw=std::env::var("PEN_TEST_REQUIRE_SOFTWARE").as_deref()==Ok("1");
    let adapter=pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {power_preference:wgpu::PowerPreference::None,force_fallback_adapter:sw,compatible_surface:None,..Default::default()}))?;
    let info=adapter.get_info();eprintln!("PENUMBRA_PROBE_ADAPTER {info:?}");
    assert_eq!(info.backend,wgpu::Backend::Vulkan);
    if sw { assert_eq!(info.device_type,wgpu::DeviceType::Cpu); }
    else { assert!(info.name.contains("9070 XT"),"{info:?}"); }
    let (d,q)=pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let exact_window;
    let (source,width)=match mode.as_deref() {
        Some("--exact-window") => {
            assert_eq!(entry,"main");
            let arithmetic=include_str!("exact_probe.wgsl").split_once("@compute @workgroup_size(8)")
                .expect("exact probe entry-point marker").0;
            exact_window=format!("{}\n{}",arithmetic,include_str!("transport_exact_window.wgsl"));
            (exact_window.as_str(),8)
        },
        Some("--exact") => (include_str!("exact_probe.wgsl"),8),
        Some("--slab") => (include_str!("enclosed_slab.wgsl"),64),
        Some("--contact-slots") => (include_str!("contact_slot_probe.wgsl"),64),
        Some("--carrier-front") => (concat!(include_str!("../../../crates/gpu/src/wavefront/closed_carrier_forward.wgsl"),"\n",include_str!("closed_carrier_front_probe.wgsl")),64),
        Some("--anchor") => (include_str!("enclosed_triangle.wgsl"),64),
        _ => (include_str!("filtered_probe.wgsl"),64),
    };
    let module=d.create_shader_module(wgpu::ShaderModuleDescriptor{label:None,source:wgpu::ShaderSource::Wgsl(source.into())});
    let pipe=d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor{label:None,layout:None,module:&module,entry_point:Some(&entry),compilation_options:Default::default(),cache:None});
    let input=d.create_buffer_init(&wgpu::util::BufferInitDescriptor {label:None,contents:&raw,usage:wgpu::BufferUsages::STORAGE});
    let buffer=|usage|d.create_buffer(&wgpu::BufferDescriptor{label:None,size:16*count as u64,usage,mapped_at_creation:false});
    let output=buffer(wgpu::BufferUsages::STORAGE|wgpu::BufferUsages::COPY_SRC);
    let capture=buffer(wgpu::BufferUsages::COPY_DST|wgpu::BufferUsages::MAP_READ);
    let bind=d.create_bind_group(&wgpu::BindGroupDescriptor{label:None,layout:&pipe.get_bind_group_layout(0),entries:&[
        wgpu::BindGroupEntry{binding:0,resource:input.as_entire_binding()},
        wgpu::BindGroupEntry{binding:1,resource:output.as_entire_binding()},
    ]});
    let mut enc=d.create_command_encoder(&Default::default());
    {let mut p=enc.begin_compute_pass(&Default::default());p.set_pipeline(&pipe);p.set_bind_group(0,&bind,&[]);p.dispatch_workgroups((count as u32).div_ceil(width),1,1);}
    enc.copy_buffer_to_buffer(&output,0,&capture,0,16*count as u64);
    let submission=q.submit([enc.finish()]);
    let slice=capture.slice(..);let (tx,rx)=std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read,move |r|{let _=tx.send(r);});
    d.poll(wgpu::PollType::Wait {submission_index:Some(submission),timeout:Some(Duration::from_secs(8))})?;
    rx.recv_timeout(Duration::from_secs(10))??;
    let mapped=slice.get_mapped_range()?;
    std::io::Write::write_all(&mut std::io::stdout().lock(),&mapped)?;
    Ok(())
}
