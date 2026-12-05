import test from 'node:test';
import assert from 'node:assert/strict';
import {planPenumbraPreset as plan} from './workspace_preset_gate.mjs';

const saved={name:'Hero',cleanPersisted:true,dirty:false,method:'gpu_path'};
const preset={samples:144,max_depth:8};
const draft={settings:{camera:{target:[0,0,0]},mode:'final',job:{method:'gpu_path'},
  surfaces:{finishes:['rubber']}}, lighting:{environment:[.1,.2,.3]},denoise:true};

test('clean saved GPU shot is authoritative without any preset or technical overrides',()=>{
  assert.deepEqual(plan({saved,draft,preset}),{source:'saved',
    params:{setup:'Hero',experimental_executor:'penumbra'}});
});
test('dirty saved shot or explicit advanced override uses detached draft with PBR and lighting intact',()=>{
  for(const [s,m,expected] of [[{...saved,dirty:true},null,144],[saved,{samples:256},256]]) {
    const {source,params}=plan({saved:s,draft,preset,manual:m});
    assert.equal(source,'draft');
    assert.equal(params.samples,expected);
    assert.equal(params.max_depth,8);
    assert.equal(params.linear_exr,true);
    assert.equal(params.denoise,true); // Keep intent; native Penumbra can refuse.
    assert.equal(params.settings.job,undefined);
    assert.deepEqual(params.settings.surfaces,draft.settings.surfaces);
    assert.deepEqual(params.lighting,draft.lighting);
    params.settings.camera.target[0]=1;
    assert.equal(draft.settings.camera.target[0],0);
    assert.equal(draft.settings.job.method,'gpu_path');
  }
});
test('advanced quality cannot redirect the executor, reframe or enable replacement',()=>{
  for(const manual of [{experimental_executor:'gpu-path'},{camera:[1]},{replace:true},
    {samples:0},{max_depth:65},{supersampling:3}]) {
    assert.throws(()=>plan({saved,draft,preset,manual}),/advanced quality override/);
  }
  assert.throws(()=>plan({draft,preset:{...preset,camera:[0]}}),/modify the scene/);
  const a=plan({draft:{...draft,replace:true,experimental_executor:'legacy'},preset});
  assert.equal(a.params.replace,false);
  assert.equal(a.params.experimental_executor,'penumbra');
});
