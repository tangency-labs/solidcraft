import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {savedPenumbraGate as gate} from './workspace_saved_gate.mjs';

const native=JSON.parse(readFileSync(new URL('./workspace_rpc_snapshot.json',import.meta.url))).status;
const penumbra={...native,request:{width:640,height:460,camera:{target:[0,0,0]}}};
const legacy={...penumbra,resolved:{...penumbra.resolved,executor:'gpu-path'}};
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
  candidate.request.camera.target[0]=1;
  candidate.options.linear_exr=false;
  candidate.options.aging={layers:[{name:'wear'}]};
  const result=await gate((_name,p)=>p.experimental_executor?candidate:legacy,shot);
  assert.equal(result.state,'capture_differs');
  assert.deepEqual(result.changed,['request','options','resolved.width']);
});
