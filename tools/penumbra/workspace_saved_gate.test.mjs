import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {savedPenumbraGate as gate, savedReopenPenumbraGate} from './workspace_saved_gate.mjs';

const native=JSON.parse(readFileSync(new URL('./workspace_rpc_snapshot.json',import.meta.url))).preflight;
const penumbra={...native,request:{width:640,height:460,camera:{target:[0,0,0]}},
  host:'native_worker',admission:{total_bytes:78899200},stage_panels:0,textures:null,environment:null,
  transparency:'opaque_only',refraction:false,dielectric_boundaries:[]};
const legacy={...penumbra,resolved:{...penumbra.resolved,executor:'gpu-path'},
  dielectric_boundaries:['thin_sheet','closed_box','closed_mesh']};
const shot={setup:'Production',generation:penumbra.scene_generation};

test('exact named shot checked in place, without a write, override or render submit',async()=>{
  const seen=[];
  const result=await gate((name,params)=>{
    seen.push([name,params]);return params.experimental_executor ? penumbra : legacy;
  },shot);
  assert.equal(result.state,'request_compatible');
  assert.deepEqual(seen,[
    ['render.preflight',{setup:'Production'}],
    ['render.preflight',{setup:'Production',experimental_executor:'penumbra'}]
  ]);
});
test('refusal preserves legacy denoise or clamp instead of stripping quality options',async()=>{
  for (const reason of ['denoise requires the native gpu-path executor',
    'clamp_indirect requires the native gpu-path executor']) {
    const result=await gate((_name,params)=>{
      if(params.experimental_executor) throw Error(reason);
      return legacy;
    },shot);
    assert.equal(result.state,'penumbra_refused');
    assert(result.reason.includes(reason));
  }
});
test('even admitted jobs are not comparable if generation/executor changed',async()=>{
  for(const candidate of [legacy,{...penumbra,scene_generation:shot.generation+1}]) {
    const result=await gate((_name,p)=>p.experimental_executor?candidate:legacy,shot);
    assert.equal(result.state,'penumbra_not_comparable');
  }
});
test('changes to output size, raw EXR retention, camera or aging are visible blockers',async()=>{
  const candidate=structuredClone(penumbra);
  candidate.resolved.width--;
  candidate.request.width--;
  candidate.request.camera.target[0]=1;
  candidate.options.linear_exr=false;
  candidate.options.aging={layers:[{name:'wear'}]};
  const result=await gate((_name,p)=>p.experimental_executor?candidate:legacy,shot);
  assert.equal(result.state,'capture_differs');
  assert.deepEqual(result.changed,['request','options','resolved.width']);
});


test('opaque readiness ignores boundary capabilities, but glass does not',async()=>{
  const replies=[legacy,penumbra].map(item=>({...item,refraction:true,transparency:'physical_transmission'}));
  const result=await gate((_name,p)=>p.experimental_executor?replies[1]:replies[0],shot);
  assert.deepEqual(result.changed,['dielectric_boundaries']);
  const reversed={...replies[1],dielectric_boundaries:[...legacy.dielectric_boundaries].reverse()};
  assert.equal((await gate((_name,p)=>p.experimental_executor?reversed:replies[0],shot)).state,'request_compatible');
});

test('refuses incomplete, warning-bearing, runtime status or contradictory image receipts',async()=>{
  for (const receipt of [{...penumbra,request:{width:639,height:460,camera:{}}},
    {...penumbra,job:{generation:1}}, {...penumbra,transparency:'physical_transmission'},
    {...penumbra,environment:undefined}, {...penumbra,stage_panels:-1},
    {...penumbra,param_warnings:['lighting ignored']}]) {
    const result=await gate((_name,p)=>p.experimental_executor?receipt:legacy,shot);
    assert.equal(result.state,'penumbra_not_comparable');
  }
  let calls=0;
  const result=await gate(()=>{calls++;return {...legacy,param_warnings:['unknown key']};},shot);
  assert.equal(result.state,'legacy_not_comparable');
  assert.equal(calls,1);
});

test('compares ancillary intent, not just the saved job options',async()=>{
  const changed={...penumbra,coats:[{ior:1.55}],denoising:{method:'edge_aware_atrous'},
    indirect_clamp:{limit:2}};
  const result=await gate((_name,p)=>p.experimental_executor?changed:legacy,shot);
  assert.deepEqual(result.changed,['coats','denoising','indirect_clamp']);
});

test('legacy receipt is captured before a reused RPC buffer can be mutated',async()=>{
  const shared=structuredClone(legacy);
  const result=await gate((_name,p)=>{
    if(p.experimental_executor) {
      shared.request.camera.target[0]=4;
      shared.resolved.executor='penumbra';
    }
    return shared;
  },shot);
  assert.deepEqual(result.changed,['request']);
});

const namedSetup={width:640,height:460,camera:{target:[0,0,0],roll:0.1},
  job:{method:'gpu_path',options:{samples:48,linear_exr:true}},
  stage:{},surfaces:[{target:'oak'}],optics:[{target:'glass'}]};
function bound(session,generation,patch={}) {
  const seen=[];
  let i=0;
  return {session,generation,observedDesignSha256:'8'.repeat(64),seen,execute:(name,p)=>{
    seen.push([name,p]);
    if (name==='render.settings.get')
      return patch.get ? patch.get(i++) : {name:p.name,setup:structuredClone(namedSetup)};
    const reply=structuredClone(p.experimental_executor ? penumbra : legacy);
    reply.scene_generation=generation;
    patch.preflight?.(reply);
    return reply;
  }};
}

test('cold reopen compares complete saved settings and both read-only renderer captures',async()=>{
  const a=bound('saved_session',4), b=bound('fresh_session',0);
  assert.deepEqual(await savedReopenPenumbraGate(a,b,shot),{state:'reopened_request_compatible',setup:shot.setup});
  for (const {seen} of [a,b]) assert.deepEqual(seen,[
    ['render.settings.get',{name:shot.setup}],['render.preflight',{setup:shot.setup}],
    ['render.preflight',{setup:shot.setup,experimental_executor:'penumbra'}],['render.settings.get',{name:shot.setup}]
  ]);
});

test('same session, aliased transport or different file cannot prove cold reopen',async()=>{
  const a=bound('saved_session',4), b=bound('fresh_session',0);
  for (const patch of [{session:a.session},{execute:a.execute}])
    assert.equal((await savedReopenPenumbraGate(a,{...b,...patch},shot)).state,'session_not_reopened');
  assert.equal((await savedReopenPenumbraGate(a,{...b,observedDesignSha256:'9'.repeat(64)},shot)).state,'different_persisted_design');
  assert.deepEqual([a.seen,b.seen],[[],[]]);
});

test('faithful preflight cannot mask lost saved bindings or settings racing in one open',async()=>{
  const a=bound('saved_session',4);
  const changed={...namedSetup,surfaces:[]};
  const b=bound('fresh_session',0,{get:()=>({name:shot.setup,setup:changed})});
  assert.equal((await savedReopenPenumbraGate(a,b,shot)).state,'persisted_settings_differ');
  const c=bound('fresh_session',0,{get:i=>({name:shot.setup,setup:i ? changed : namedSetup})});
  const result=await savedReopenPenumbraGate(a,c,shot);
  assert.equal(result.state,'settings_changed_during_check');
  assert.equal(result.phase,'reopened');
});

test('two internally matching executor pairs cannot mask decoded render resources lost on reopen',async()=>{
  const a=bound('saved_session',4);
  const b=bound('fresh_session',0,{preflight:r=>{r.environment={sha256:'f'.repeat(64)};}});
  assert.deepEqual(await savedReopenPenumbraGate(a,b,shot),{
    state:'reopened_capture_differs',setup:shot.setup,legacy:['environment'],candidate:['environment']
  });
});

test('wrong named settings or a route refusal never becomes a reopen success',async()=>{
  const a=bound('saved_session',4);
  const b=bound('fresh_session',0,{get:()=>({name:'Other',setup:namedSetup})});
  assert.equal((await savedReopenPenumbraGate(a,b,shot)).state,'settings_unavailable');
  const c=bound('fresh_session',0,{preflight:r=>{
    if(r.resolved.executor==='penumbra') throw Error('unavailable');
  }});
  const report=await savedReopenPenumbraGate(a,c,shot);
  assert.equal(report.state,'preflight_not_compatible');
  assert.equal(report.report.state,'penumbra_refused');
});
