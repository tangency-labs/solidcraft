import test from 'node:test';
import assert from 'node:assert/strict';
import {planPenumbraPreset as plan} from './workspace_preset_gate.mjs';

const saved={name:'Hero',cleanPersisted:true,dirty:false,method:'gpu_path',
  settings:{name:'Hero',setup:{width:640,height:460,camera:{target:[0,0,0]},
    job:{method:'gpu_path',transparent_background:true,options:{samples:27,max_depth:10,linear_exr:false,
      hdr:{resource:'a'.repeat(64),rotation_rad:.125,intensity:2,assume_linear_srgb:true},denoise:true,clamp_indirect:2}},
    coats:[{target:'panel'}],optics:[{target:'lens'}]}}};
const preset={samples:144,max_depth:8};
const draft={settings:{camera:{target:[0,0,0]},mode:'final',job:{method:'gpu_path'},
  surfaces:{finishes:['rubber']}}, lighting:{environment:[.1,.2,.3]},denoise:true};

test('clean saved GPU shot is authoritative without any preset or technical overrides',()=>{
  assert.deepEqual(plan({saved,draft,preset}),{source:'saved',
    params:{setup:'Hero',experimental_executor:'penumbra'}});
});
test('dirty saved shot uses detached draft with PBR and lighting intact, including advanced overrides',()=>{
  for(const [s,m,expected] of [[{...saved,dirty:true},null,144],[{...saved,dirty:true},{samples:256},256]]) {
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

test('technical overrides cannot silently discard nested saved transport and finishing intent',()=>{
  const options={samples:27,denoise:true,clamp_indirect:2,seed:42};
  const authored={...draft,settings:{...draft.settings,job:{method:'gpu_path',options}}};
  assert.throws(()=>plan({draft:authored,preset}),/changes saved option: clamp_indirect/);
  const witnessed={...authored,clamp_indirect:2,seed:42};
  const {params}=plan({draft:witnessed,preset,manual:{samples:256}});
  assert.equal(params.samples,256);
  assert.equal(params.denoise,true);
  assert.equal(params.clamp_indirect,2);
  assert.equal(params.seed,42);
  assert.equal(params.settings.job,undefined);
  assert.equal(authored.settings.job.options.samples,27);
  assert.throws(()=>plan({draft:{...witnessed,denoise:false},preset}),/changes saved option: denoise/);
  assert.throws(()=>plan({draft:{...draft,settings:{...draft.settings,job:{method:'cpu_raytrace'}}},preset}),/unverified saved job/);
});

test('advanced saved override changes only chosen quality controls in exact native typed request',()=>{
  const {source,params}=plan({saved,draft,preset,manual:{samples:256}});
  assert.equal(source,'saved_override');
  assert.deepEqual(Object.keys(params).sort(),['experimental_executor','replace','settings']);
  const expected=structuredClone(saved.settings.setup);
  expected.job.options.samples=256;
  assert.deepEqual(params.settings,expected);
  params.settings.job.options.hdr.intensity++;
  assert.equal(saved.settings.setup.job.options.hdr.intensity,2);
  assert.equal(saved.settings.setup.job.options.samples,27);
  for (const settings of [undefined,{...saved.settings,name:'Other'},{...saved.settings,param_warnings:['ignored']}])
    assert.throws(()=>plan({saved:{...saved,settings},draft,preset,manual:{samples:256}}),/exact named setup snapshot/);
});

test('legacy detached draft preserves explicit transparency and refuses fake top-level HDR carriage',()=>{
  const withSettings=job=>({...draft,settings:{...draft.settings,job:{method:'gpu_path',...job}}});
  const alpha=withSettings({transparent_background:true});
  assert.equal(plan({draft:alpha,preset}).params.transparent_background,true);
  assert.throws(()=>plan({draft:{...alpha,transparent_background:false},preset}),/changes saved transparency/);
  const hdr=saved.settings.setup.job.options.hdr;
  assert.throws(()=>plan({draft:{...withSettings({options:{hdr}}),hdr},preset}),/cannot carry a saved HDR resource/);
});
