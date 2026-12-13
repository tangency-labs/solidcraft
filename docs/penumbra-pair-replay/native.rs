use std::{borrow::Cow,time::Duration};
use wgpu::util::DeviceExt;
fn main() {
 let args: Vec<_> = std::env::args().skip(1).collect();
 assert!(args.len()==3 && matches!(args[0].as_str(),"radeon"|"software"));
 let instance=wgpu::Instance::new(wgpu::InstanceDescriptor{backends:wgpu::Backends::VULKAN,..wgpu::InstanceDescriptor::new_without_display_handle()});
 let adapters=pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
 let mut adapters=adapters.into_iter().filter(|a|{
  let i=a.get_info();
  if args[0]=="radeon" {i.vendor==0x1002 && i.name.contains("9070 XT") && i.driver.to_lowercase().contains("radv")}
  else {i.device_type==wgpu::DeviceType::Cpu && i.name.to_lowercase().contains("llvmpipe")}
 });
 let ad=adapters.next().expect("required adapter");
 assert!(adapters.next().is_none(),"adapter authority ambiguous");
 println!("adapter {:?}",ad.get_info());
 let (d,q)=pollster::block_on(ad.request_device(&Default::default())).unwrap();
 let queries=std::fs::read("queries.bin").unwrap();
 let expected=std::fs::read("expected.bin").unwrap();
 assert_eq!(queries.len(),663552); assert_eq!(expected.len(),18432);
 for name in &args[1..] {
  let s=std::fs::read_to_string(name).unwrap();
  let m=d.create_shader_module(wgpu::ShaderModuleDescriptor{label:Some(name),source:wgpu::ShaderSource::Wgsl(Cow::Owned(s))});
  let p=d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor{label:Some(name),layout:None,module:&m,entry_point:Some("main"),compilation_options:Default::default(),cache:None});
  let src=d.create_buffer_init(&wgpu::util::BufferInitDescriptor{label:None,contents:&queries,usage:wgpu::BufferUsages::STORAGE});
  let size=(expected.len()*2) as u64;
  let desc=|usage| wgpu::BufferDescriptor{label:None,size,usage,mapped_at_creation:false};
  let out=d.create_buffer(&desc(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC));
  let dst=d.create_buffer(&desc(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST));
  let bg=d.create_bind_group(&wgpu::BindGroupDescriptor{label:None,layout:&p.get_bind_group_layout(0),entries:&[
    wgpu::BindGroupEntry{binding:0,resource:src.as_entire_binding()},
    wgpu::BindGroupEntry{binding:1,resource:out.as_entire_binding()},
  ]});
  let mut enc=d.create_command_encoder(&Default::default());
  {let mut pass=enc.begin_compute_pass(&Default::default()); pass.set_pipeline(&p);pass.set_bind_group(0,&bg,&[]);pass.dispatch_workgroups(72,1,1);}
  enc.copy_buffer_to_buffer(&out,0,&dst,0,size);
  let index=q.submit([enc.finish()]);
  let slice=dst.slice(..);
  let (tx,rx)=std::sync::mpsc::channel();
  slice.map_async(wgpu::MapMode::Read,move |r|{tx.send(r).unwrap();});
  d.poll(wgpu::PollType::Wait{submission_index:Some(index),timeout:Some(Duration::from_secs(30))}).unwrap();
  rx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap();
  let mut n=0;let mut ambiguous=0;
  let raw=slice.get_mapped_range().unwrap();
  for (i,(r,golden)) in raw.chunks_exact(8).zip(expected.chunks_exact(4)).enumerate() {
   let want=u32::from_le_bytes(golden.try_into().unwrap());
   let fast=u32::from_le_bytes(r[..4].try_into().unwrap());
   let exact=u32::from_le_bytes(r[4..].try_into().unwrap());
   assert_eq!(exact,want,"{name}: exact query {i}");
   if fast==4 {ambiguous+=1;} else {assert_eq!(fast,want,"{name}: incorrect certification query {i}");n+=1;}
  }
  assert_eq!(n+ambiguous,4608);
  assert!(n>0,"all replay is not a filter pass");
  println!("{name}: certified={n} replay={ambiguous} wrong=0 exact_oracle=4608");
 }
}
