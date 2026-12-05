import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {WorkspaceRpc} from './workspace_rpc_adapter.mjs';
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
