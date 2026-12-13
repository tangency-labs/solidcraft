from pathlib import Path
w=Path('work/crates/gpu/src/wavefront')
def read(f):return (Path('orig')/w.relative_to('work')/f).read_text()
def sub(a,b):
 global s
 assert s.count(a)==1,a
 s=s.replace(a,b)
s=read('retained_crossing.rs')
sub('    s.push_str(&replay);',r'''    let mode=std::env::var("TEST_MODE").unwrap_or_default();
    if mode=="F" || mode=="FD" {
        s.push_str(include_str!("astro_gate.wgsl"));
        replace_once(s,"lo:vec3<f32>)->u32 {\n    return 4u;", "lo:vec3<f32>)->u32 {\n    return bounded_order(XQuery(packed_triangle(first),packed_triangle(second),bitcast<vec3<u32>>(o),bitcast<vec3<u32>>(lo),bitcast<vec3<u32>>(d)));")?;
    }
    let mark="rays[i].state.w|=REPLAY;return;";
    if s.matches(mark).count()!=2 {return Err("mark drift".into());}
    if mode=="Q" || mode=="O" {
        replace_once(s, "struct Queue { size: atomic<u32>, ids: array<u32> };","struct Queue { size: atomic<u32>, groups:atomic<u32>, y:u32,z:u32,ids: array<u32> };")?;
        let limit=if mode=="O" {"1u"} else {"arrayLength(&outgoing.ids)"};
        *s=s.replace(mark,&format!("rays[i].state.w|=REPLAY; let slot=atomicAdd(&outgoing.size,1u); if slot<{limit} {{outgoing.ids[slot]=i; if (slot&63u)==0u {{atomicMax(&outgoing.groups,1u+slot/64u);}} }} else {{atomicMax(&outgoing.groups,(atomicLoad(&incoming.size)+63u)/64u);}} return;"));
        replace_once(&mut replay,"if id.x>=atomicLoad(&incoming.size){return;}\n    let i=incoming.ids[id.x];", &format!("let n=atomicLoad(&outgoing.size); var i=0u; if n>{limit} {{if id.x>=atomicLoad(&incoming.size){{return;}} i=incoming.ids[id.x];}} else {{if id.x>=n{{return;}} i=outgoing.ids[id.x];}}"))?;
    } else if mode=="D" || mode=="FD" {
        *s=s.replace(mark,"rays[i].state.w|=REPLAY;atomicAdd(&outgoing.size,1u);return;");
    }
    s.push_str(&replay);''')
# append gate before the compute attribute
s=s.replace('    s.push_str("\\n@compute @workgroup_size(64)\\n");','').replace('    s.push_str(&replay);','    s.push_str("\\n@compute @workgroup_size(64)\\n");\n    s.push_str(&replay);')
(w/'retained_crossing.rs').write_text(s)
s=read('private_timestamp.rs')
s=s.replace('2 + 3 * DEPTH','2 + 4 * DEPTH').replace('[Stage::Intersect, Stage::Shade, Stage::Shadow][(i - 1) % 3]','[Stage::Intersect, Stage::Intersect, Stage::Shade, Stage::Shadow][(i - 1) % 4]')
s=s.replace('        && std::env::var("SOLIDCRAFT_PRIVATE_TILE_PROFILE").as_deref() == Ok("witness")','')
sub('    let mut ranges:', '    let mut bounce=[0u64;16];\n    let mut ranges:')
sub('        let slot = stage(i)', '        if i>0 && i<33 && (i-1)%4<2 {bounce[(i-1)/4*2+(i-1)%4]=diff;}\n        let slot = stage(i)')
sub('    Ok(Summary {','    eprintln!("bounce_ns {:?}",bounce.map(ms));\n    Ok(Summary {')
(w/'private_timestamp.rs').write_text(s)
s=read('core.rs')
s=s.replace('tiled_final && private_timestamp::requested()','private_timestamp::requested()')
sub('    q0: wgpu::Buffer,','    indirect: Option<wgpu::Buffer>,\n    diag: Option<wgpu::Buffer>,\n    q0: wgpu::Buffer,')
a=s.index('        let q0 = empty')
b=s.index('        let film_bytes',a)
s=s[:a]+'''        let mode=std::env::var("TEST_MODE").unwrap_or_default();
        let compact=retained_crossing && matches!(mode.as_str(),"Q"|"O");
        let diag=matches!(mode.as_str(),"D"|"FD").then(||empty("counts",64,B::COPY_DST|B::MAP_READ));
        let indirect=compact.then(||empty("dispatch",12,B::INDIRECT|B::COPY_DST));
        let bytes=if compact {16} else {4}+u64::from(pixels)*4;
        let q0=empty("even",bytes,B::STORAGE|B::COPY_DST|B::COPY_SRC);
        let q1=empty("odd",bytes,B::STORAGE|B::COPY_DST|B::COPY_SRC);
        if compact {for q in [&q0,&q1]{gpu.queue.write_buffer(q,8,&[1,0,0,0,1,0,0,0]);}}
        eprintln!("route mixed={retained_crossing} mode={mode} compact={compact} pixels={pixels} geometry={} tree={} queues={} paths={}",geo.len(),node.len(),bytes*2,pixels*144);
'''+s[b:]
sub('            q0,','            indirect,diag,\n            q0,')
sub('        self.pass_inner(None)','        if private_timestamp::requested() {return self.private_timestamp_pass();}\n        self.pass_inner(None)')
s=s.replace('self.pixels != 256 * 128 || ','')
a=s.index('            pass.dispatch_workgroups(block_count')
b=s.index('        };\n        let queue',a)
s=s[:a]+'''            if self.replay.as_ref().is_some_and(|r|std::ptr::eq(pipeline,r)) {
                if let Some(args)=&self.indirect {pass.dispatch_workgroups_indirect(args,0);} else {pass.dispatch_workgroups(block_count,1,1);}
            } else if std::ptr::eq(pipeline,&self.intersect) && pass_index%4==3 { /* timestamp placeholder */ }
            else {pass.dispatch_workgroups(block_count,1,1);}
'''+s[b:]
sub('            encoder.clear_buffer(next, 0, Some(4));','            encoder.clear_buffer(next, 0, Some(if self.indirect.is_some(){8}else{4}));')
sub('            dispatch(&mut encoder, bind, &self.shade);','''            if let Some(dst)=&self.diag {
                let src=if b%2==0{&self.q0}else{&self.q1};
                encoder.copy_buffer_to_buffer(src,0,dst,u64::from(b)*8,4);
                encoder.copy_buffer_to_buffer(next,0,dst,u64::from(b)*8+4,4);
            }
            if let Some(args)=&self.indirect {encoder.copy_buffer_to_buffer(next,4,args,0,12);}
            dispatch(&mut encoder,bind,self.replay.as_ref().unwrap_or(&self.intersect));
            if self.diag.is_some() || self.indirect.is_some(){encoder.clear_buffer(next,0,Some(4));}
            dispatch(&mut encoder, bind, &self.shade);''')
sub('        let complete_us = mark.map','''        if let Some(buf)=&self.diag {
            let sl=buf.slice(..); let (tx,rx)=std::sync::mpsc::channel();
            sl.map_async(wgpu::MapMode::Read,move |r|{let _=tx.send(r);});
            self.gpu.device.poll(wgpu::PollType::Wait{submission_index:None,timeout:Some(Duration::from_secs(5))})?;
            rx.recv_timeout(Duration::from_secs(5))??;
            let data=sl.get_mapped_range()?;
            eprintln!("counts {:?}",data.chunks_exact(4).map(|v|u32::from_le_bytes(v.try_into().unwrap())).collect::<Vec<_>>());
            drop(data);buf.unmap();
        }
        let complete_us = mark.map''')
(w/'core.rs').write_text(s)
