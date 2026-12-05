import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {WorkspaceRpc,startStagedFinal} from './workspace_rpc_adapter.mjs';
const raw=JSON.parse(readFileSync(new URL('./workspace_rpc_snapshot.json',import.meta.url)));
const snap=structuredClone(raw);
// The real Preview capture retained a master for the benchmark. The Quick
// response simulation changes only this knob, because Quick opts out.
for (const row of [snap.preflight,snap.status]) row.options.linear_exr=false;
const intent={mode:'preview',generation:snap.preflight.scene_generation,
  settings:{width:640,height:460,camera:{target:[0,0,0]}},samples:48,maxDepth:4};

test('Quick requires native Preview and sends identical non-replacing preflight/start requests', async()=>{
  const calls=[];
  const w=new WorkspaceRpc((name,p)=>{calls.push([name,p]);return name==='render.preflight'?snap.preflight:snap.status;});
  assert.equal((await w.start(intent)).stale,false);
  assert.deepEqual(calls.map(c=>c[0]),['render.preflight','render.start']);
  assert.deepEqual(calls[0][1],calls[1][1]);
  assert.equal(calls[1][1].settings.mode,'preview');
  assert.equal(calls[1][1].linear_exr,false);
  assert.equal(calls[1][1].replace,false);
});

test('native Preview snapshot is not a Final profile; stale preflight never starts', async()=>{
  const calls=[];
  const w=new WorkspaceRpc((name)=>{calls.push(name);return snap.preflight;});
  await assert.rejects(w.start({...intent,mode:'final'}),/incompatible/);
  await assert.rejects(w.start({...intent,generation:intent.generation+1}),/stale/);
  assert.deepEqual(calls,['render.preflight','render.preflight']);
});

test('race across preflight/start keeps exact submitted stale job for cancel/status', async()=>{
  const calls=[];
  const w=new WorkspaceRpc((name,p)=>{
    calls.push([name,p]);
    if(name==='render.preflight') return snap.preflight;
    return {...snap.status,scene_generation:intent.generation+1,progress:{phase:'cancelling'}};
  });
  const a=await w.start(intent);
  assert.equal(a.stale,true);
  assert.equal((await w.cancel(a.start.job)).progress.phase,'cancelling');
  await w.poll(a.start.job);
  assert.deepEqual(calls.slice(2),['render.cancel','render.status'].map(k=>[k,{job:a.start.job}]));
});

const receipt=(status,params)=>({job:status.job, path:params.path, format:'exr',
  bytes:status.linear_master.bytes, encoding:status.linear_master.encoding,
  alpha:status.linear_master.alpha, frame:status.frame, linear_master:status.linear_master});

test('simulated Final request retains raw master and exports only exact completed Final',async()=>{
  // Override Preview metadata explicitly: no claim that this capture was Final.
  const final=structuredClone(raw.status);
  final.resolved.profile.mode='final';
  const calls=[];
  const w=new WorkspaceRpc((name,p)=>{calls.push([name,p]); return name==='render.export'?receipt(final,p):final;});
  const f={mode:'final',job:final.job,generation:final.scene_generation};
  await w.start({...intent,mode:'final'});
  assert.equal(calls[0][1].settings.mode,'final');
  assert.equal(calls[0][1].linear_exr,true);
  await assert.rejects(w.exportFinal({...f,mode:'preview'},'opus.exr'),/not a Final/);
  await assert.rejects(w.exportFinal({...f,job:{...f.job,serial:99}},'opus.exr'),/matching retained/);
  await w.exportFinal(f,'opus.exr');
  assert.deepEqual(calls.at(-1),['render.export',{job:f.job,format:'exr',path:'opus.exr',overwrite:false}]);
});

test('never permits omitted or malformed JobId to select or cancel the live queue by default', async()=>{
  const calls=[];
  const w=new WorkspaceRpc((name,p)=>{calls.push([name,p]);return {...snap.status,job:null};});
  await assert.rejects(w.cancel(),/exact native job/);
  await assert.rejects(w.poll({...snap.status.job,generation:-1}),/exact native job/);
  await assert.rejects(w.exportFinal({mode:'final',generation:1},'x.exr'),/exact native job/);
  assert.deepEqual(calls,[]);
  const broken=new WorkspaceRpc(name=>name==='render.preflight'?snap.preflight:{...snap.status,job:null});
  await assert.rejects(broken.start(intent),/exact native job/);
});

test('rejects malformed or wrong-color retained EXR metadata',async()=>{
  const final=structuredClone(raw.status);
  final.resolved.profile.mode='final';
  final.linear_master.encoding='srgb';
  const w=new WorkspaceRpc(()=>final);
  await assert.rejects(w.exportFinal({job:final.job,mode:'final',generation:1},'x.exr'),/matching retained/);
});

test('native quality options cannot silently drop supersampling or retain a smaller image', async()=>{
  const seen=[];
  const final=structuredClone(raw.status);
  final.resolved.profile.mode='final';
  const w=new WorkspaceRpc((name,p)=>{seen.push([name,p]);return final;});
  await assert.rejects(w.start({...intent,mode:'final',supersampling:2}),/changed requested quality/);
  assert.deepEqual(seen.map(([n])=>n),['render.preflight']);
  assert.equal(seen[0][1].supersampling,2);
  final.options.supersampling=2;
  final.resolved.width--;
  await assert.rejects(w.start({...intent,mode:'final',supersampling:2}),/changed requested quality/);
  final.resolved.width++;
  assert.equal((await w.start({...intent,mode:'final',supersampling:2})).stale,false);
  await assert.rejects(w.start({...intent,mode:'final',supersampling:3}),/must be 1 or 2/);
});

test('quality drift after positive preflight preserves the accepted job for cancellation',async()=>{
  const final=structuredClone(raw.status);
  final.resolved.profile.mode='final';
  final.options.supersampling=2;
  const w=new WorkspaceRpc(name=>name==='render.preflight' ? final :
    {...final,options:{...final.options,supersampling:1}});
  const a=await w.start({...intent,mode:'final',supersampling:2});
  assert.equal(a.stale,true);
  assert.deepEqual(a.start.job,final.job);
  await assert.rejects(w.start({...intent,settings:{...intent.settings,job:{method:'gpu_path'}}}),/no saved job/);
});


test('Final rejects wrong native operation, frame dimensions or retention before writing',async()=>{
  for (const corrupt of [
    s=>{s.resolved.profile.operation='viewport';},
    s=>{s.frame.width--;},
    s=>{s.frame.backend='other';},
    s=>{s.options.linear_exr=false;},
  ]) {
    const final=structuredClone(raw.status);
    final.resolved.profile.mode='final';
    corrupt(final);
    const calls=[];
    const w=new WorkspaceRpc(name=>{calls.push(name);return final;});
    await assert.rejects(w.exportFinal({job:final.job,mode:'final',generation:1},'x.exr'),/incompatible|matching retained/);
    assert.deepEqual(calls,['render.status']);
  }
});

test('wrong write receipts never validate or trigger a duplicate write',async()=>{
  for (const corrupt of [
    r=>{r.job.serial++;},
    r=>{r.path='y.exr';},
    r=>{r.format='png';},
    r=>{r.bytes--;},
    r=>{r.linear_master.sha256='f'.repeat(64);},
    r=>{r.frame.png_sha256='f'.repeat(64);},
    r=>{r.frame.height--;},
    r=>{r.alpha='straight';},
  ]) {
    const final=structuredClone(raw.status);
    final.resolved.profile.mode='final';
    const calls=[];
    const w=new WorkspaceRpc((name,p)=>{
      calls.push(name);
      if (name==='render.status') return final;
      const r=structuredClone(receipt(final,p));
      corrupt(r);
      return r;
    });
    await assert.rejects(w.exportFinal({job:final.job,mode:'final',generation:1},'x.exr'),/could not be verified/);
    assert.deepEqual(calls,['render.status','render.export']);
  }
});

test('export snapshots the status receipt before a reused RPC buffer can change it',async()=>{
  const final=structuredClone(raw.status);
  final.resolved.profile.mode='final';
  const w=new WorkspaceRpc((name,p)=>{
    if (name==='render.status') return final;
    final.linear_master.sha256='f'.repeat(64);
    return receipt(final,p);
  });
  await assert.rejects(w.exportFinal({job:final.job,mode:'final',generation:1},'x.exr'),/could not be verified/);
});

function stagedFixture() {
  const base=structuredClone(raw.status);
  const scene={document:'doc',baseGeneration:10,sceneGeneration:15,index:3,handle:'pose-3'};
  const camera={target:[21,5,4],yaw:.4,pitch:.2,roll:0,up:'z',distance:100,fov:0};
  const lighting={area_lights:[{center:[40,30,20],u:[1,0,0],v:[0,1,0],radiance:[3,2,1]}]};
  const hdr={resource:'a'.repeat(64),rotation_rad:.43,intensity:2};
  const opts={samples:48,max_depth:4,seed:12,linear_exr:true,denoise:false,lighting};
  const frame={index:3,clip:'opus-frozen-30',clipGeneration:10,scene,params:{experimental_executor:'penumbra',replace:false,settings:{
    mode:'final',format:'png',width:640,height:460,camera,
    job:{method:'gpu_path',transparent_background:false,options:{...opts,hdr}},
  }}};
  const final={...base,scene_generation:15,options:opts,environment:{
    source_sha256:hdr.resource,rotation_rad:hdr.rotation_rad,intensity:hdr.intensity,
  },textures:null,request:{camera,width:640,height:460,transparent_background:false}};
  final.resolved.profile.mode='final';
  final.frame.scene_generation=15;
  const {job,frame:display,progress,linear_master,...check}=structuredClone(final);
  check.stage_panels=2; // deliberately absent from runtime replies
  check.transparency='opaque_only';
  const calls=[];
  const bind=({scene,index,clip,clipGeneration})=>({scene,index,clip,clipGeneration,owner:job.session,captureHandle:'worker-3',execute(name,p){
    calls.push([name,p]);
    if(name==='render.preflight') return check;
    if(name==='render.export') return receipt(final,p);
    return final;
  }});
  return {frame,final,check,calls,bind};
}

test('animation Final uses intact typed requests and exports only through the same scratch owner',async()=>{
  const {frame,calls,bind,final}=stagedFixture();
  const r=await startStagedFinal(frame,bind);
  assert.equal(r.stale,false);
  assert.equal(r.captureHandle,'worker-3');
  assert.equal(r.sceneGeneration,15);
  assert.deepEqual(r.frameBinding('opus-3.exr'),{
    index:3,clip:'opus-frozen-30',clipGeneration:10,captureHandle:'worker-3',
    sceneGeneration:15,path:'opus-3.exr',job:final.job,
  });
  assert.throws(()=>r.frameBinding('opus.png'),/EXR destination/);
  assert.deepEqual(calls.map(([cmd,args])=>[cmd,args]),[
    ['render.preflight',frame.params],['render.start',frame.params]]);
  await r.exportFinal('opus-3.exr');
  assert.deepEqual(calls.slice(2),[
    ['render.status',{job:final.job}],['render.export',{job:final.job,format:'exr',path:'opus-3.exr',overwrite:false}]
  ]);
});

test('equal scene generation on a different scratch lease and drifted finite rig both fail before start',async()=>{
  const {frame,calls,bind,check}=stagedFixture();
  await assert.rejects(startStagedFinal(frame,args=>{
    const lease=bind(args);
    return {...lease,scene:{...lease.scene,handle:'another-pose-same-generation'}};
  }),/exact scratch capture/);
  assert.deepEqual(calls,[]);
  check.options.lighting.area_lights[0].center[0]++;
  await assert.rejects(startStagedFinal(frame,bind),/preflight did not preserve/);
  assert.deepEqual(calls.map(([n])=>n),['render.preflight']);
});

test('accepted stale typed jobs can cancel only within the independently bound owner',async()=>{
  for (const ownerDrift of [false,true]) {
    const {frame,calls,bind,final}=stagedFixture();
    if (ownerDrift) final.job.session++;
    else final.options={...final.options,seed:13};
    const r=await startStagedFinal(frame,bind);
    assert(r.stale);
    assert.equal(r.exportFinal,null);
    if (ownerDrift) assert.equal(r.cancel,null);
    else {
      await r.cancel();
      assert.equal(calls.at(-1)[0],'render.cancel');
    }
  }
});

test('typed frame snapshot cannot be replaced by a later status',async()=>{
  const {frame,calls,bind,final}=stagedFixture();
  const r=await startStagedFinal(frame,bind);
  final.request={...final.request,camera:{...final.request.camera,yaw:3}};
  await assert.rejects(r.exportFinal('out.exr'),/staged Final changed/);
  assert.deepEqual(calls.map(([n])=>n),['render.preflight','render.start','render.status']);
});

test('typed staged start freezes even the resource metadata in a reused preflight buffer',async()=>{
  const {frame,check,bind,final}=stagedFixture();
  const outcome=await startStagedFinal(frame,args=>{
    const lease=bind(args);
    const buffer=structuredClone(check);
    return {...lease,execute(name,p) {
      if (name==='render.preflight') return buffer;
      if (name==='render.start') {
        Object.assign(buffer,final,{textures:{unexpected_changed_resource:true}});
        return buffer;
      }
      return lease.execute(name,p);
    }};
  });
  assert.equal(outcome.stale,true);
  assert.equal(outcome.exportFinal,null);
});

test('native absent and null environment fields are equivalent for a frame with no HDR',async()=>{
  const {frame,check,bind,final}=stagedFixture();
  delete frame.params.settings.job.options.hdr;
  check.environment=null;
  delete final.environment;
  assert.equal((await startStagedFinal(frame,bind)).stale,false);
});

test('staged Penumbra refuses GPU-path-only options without binding a scratch owner',async()=>{
  for (const extra of [{denoise:true},{clamp_indirect:4}]) {
    const {frame}=stagedFixture();
    Object.assign(frame.params.settings.job.options,extra);
    await assert.rejects(startStagedFinal(frame,()=>{
      assert.fail('unsupported intent cannot bind or start a scratch job');
    }),/GPU-path-only/);
  }
});


test('a same-index scratch capture cannot be relabelled as another clip with the same revision',async()=>{
  for (const patch of [{clip:'other-track-revision'},{clipGeneration:16}]) {
    const {frame,calls,bind}=stagedFixture();
    await assert.rejects(startStagedFinal(frame,args=>({...bind(args),...patch})),/exact scratch capture/);
    assert.deepEqual(calls,[]);
  }
});

test('export manifest binds the clip before RPC even as the editor or reply is reused',async()=>{
  const {frame,bind}=stagedFixture();
  const r=await startStagedFinal(frame,bind);
  const oldJob=r.start.job.session;
  r.start.job.session=99;
  frame.clip='active-newer-clip';
  const binding=r.frameBinding('frame03.exr');
  assert.equal(binding.job.session,oldJob);
  assert.equal(binding.clip,'opus-frozen-30');
  assert(Object.isFrozen(binding.job));
});
