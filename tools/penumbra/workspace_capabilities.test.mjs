import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {penumbraRoutes as routes} from './workspace_capabilities.mjs';

const preview=JSON.parse(readFileSync(new URL('./workspace_rpc_snapshot.json',import.meta.url))).status.resolved.profile;
const final={mode:'final',operation:'image',formats:['png'],features:['pbr']};
const available={status:'available'};
const native=(...profiles)=>({schema_version:1,default_backend:'builtin',
  backends:[{id:'builtin',availability:available,executors:[{id:'penumbra',availability:available,profiles}]}]});
const ready={optIn:true,hostState:'ready',registeredHost:{backend:'builtin',executor:'penumbra',profiles:[preview,final]}};

test('explicit ready-state and opt-in are independent of metadata',()=>{
  const m=native(preview,final);
  assert.equal(routes(m).reason,'not_opted_in');
  assert.equal(routes(m,{optIn:true,hostState:'checking'}).reason,'host_not_ready');
  assert.deepEqual(routes(m,ready),{quick:true,final:true,reason:null});
});
test('allow Quick on captured Preview profile and Final without progressive support',()=>{
  assert.deepEqual(routes(native(preview),ready),{quick:true,final:false,reason:null});
  assert.deepEqual(routes(native(final),ready),{quick:false,final:true,reason:null});
});
test('never synthesize an image profile from viewport, other formats or split flags',()=>{
  const m=native({...preview,operation:'viewport'},{...preview,formats:['exr']},
    {...preview,features:[]}, {...final,operation:'viewport'});
  assert.equal(routes(m,ready).reason,'image_profile_unavailable');
});
test('unknown schemas, stale availability and duplicate selectors fail closed',()=>{
  assert.equal(routes({...native(preview),schema_version:2},ready).reason,'unknown_backend_schema');
  const m=native(preview), [b]=m.backends,[e]=b.executors;
  e.availability={status:'unavailable',reason:'device lost'};
  assert.equal(routes(m,ready).reason,'executor_unavailable');
  e.availability=available;
  b.executors.push({...e});
  assert.equal(routes(m,ready).reason,'executor_unavailable');
});

test('catalog Final cannot upgrade the actually registered Preview-only host',()=>{
  const playing={...ready,registeredHost:{...ready.registeredHost,profiles:[preview]}};
  assert.deepEqual(routes(native(preview,final),playing),{quick:true,final:false,reason:null});
  assert.equal(routes(native(preview,final),{...ready,registeredHost:null}).reason,'host_profile_unverified');
  for(const key of ['backend','executor']) {
    assert.equal(routes(native(preview,final),{...ready,
      registeredHost:{...ready.registeredHost,[key]:'legacy'}}).reason,'host_profile_unverified');
  }
});
