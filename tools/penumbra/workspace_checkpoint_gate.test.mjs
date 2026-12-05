import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {penumbraCheckpoint as check} from './workspace_checkpoint_gate.mjs';

const native=JSON.parse(readFileSync(new URL('./workspace_rpc_snapshot.json',import.meta.url))).status;
const get=(samples=48)=>{
  const s=structuredClone(native);
  const c={job:s.job,generation:s.scene_generation,width:s.frame.width,height:s.frame.height,samples};
  s.request={width:c.width,height:c.height};
  s.options.samples=samples;
  return [s,c];
};
const checkpoint=(s,seq,spp)=>({...s,progress:{phase:'running'},frame:null,
  preview:{frame:s.frame,frame_sequence:seq,samples_per_pixel:spp}});

test('archived completed native Preview becomes a Quick picture, not a Final',()=>{
  const [s,c]=get();
  const first=check(s,c);
  assert.deepEqual(first,{kind:'complete',samples:48,capture:c});
  assert.deepEqual(check(s,c,first),{kind:'hold'});
});
test('one to three SPP hold during native sparse preview unavailability, then publish completion',()=>{
  const [s,c]=get(3);
  assert.deepEqual(check({...s,frame:null,progress:{phase:'running'},
    preview_unavailable_reason:'Penumbra needs more than three samples for a provisional image'},c),{kind:'hold'});
  assert.equal(check(checkpoint(s,1,3),c).kind,'reject');
  assert.equal(check(s,c).kind,'complete');
});
test('native checkpoints model sparse sequence, skipped polls, and no display regression',()=>{
  const [s,c]=get();
  const second=check(checkpoint(s,2,12),c); // first checkpoint need not be observed
  assert.deepEqual(second,{kind:'preview',samples:12,sequence:2,capture:c});
  assert.deepEqual(check(checkpoint(s,1,3),c,second),{kind:'hold'});
  assert.equal(check(checkpoint(s,1,12),c).kind,'reject');
  const [short,cs]=get(12);
  assert.equal(check(checkpoint(short,1,3),cs).kind,'preview');
  assert.equal(check(checkpoint(short,2,12),cs).kind,'reject');
});
test('rejects stale image generation, wrong dimensions and residual cancelled work',()=>{
  const [s,c]=get(), p=checkpoint(s,1,3);
  assert.equal(check({...p,progress:{phase:'cancelled'}},c).kind,'reject');
  assert.equal(check({...p,scene_generation:s.scene_generation+1},c).kind,'reject');
  p.preview.frame.width++;
  assert.equal(check(p,c).kind,'reject');
});

test('unknown or missing phases reject instead of waiting indefinitely',()=>{
  const [s,c]=get(3);
  for (const phase of [undefined,'unknown']) {
    assert.deepEqual(check({...s,frame:null,progress:{phase}},c),{kind:'reject',reason:'phase'});
  }
  for(const phase of ['queued','preparing','running','encoding']) {
    const active={...s,frame:null,progress:{phase}};
    assert.deepEqual(check(active,c),{kind:'hold'});
    assert.deepEqual(check({...active,frame:s.frame},c),{kind:'reject',reason:'premature_completed_frame'});
  }
});

test('rejects mismatched resolver dimensions, format, route and native frame backend',()=>{
  const [s,c]=get();
  for(const resolved of [{...s.resolved,width:1},{...s.resolved,format:'exr'},
      {...s.resolved,profile:{...s.resolved.profile,operation:'viewport'}}])
    assert.deepEqual(check({...s,resolved},c),{kind:'reject',reason:'identity'});
  const p=checkpoint(s,1,3);
  p.preview.frame={...s.frame,backend:'another-device'};
  assert.deepEqual(check(p,c),{kind:'reject',reason:'checkpoint'});
  assert.deepEqual(check({...s,frame:p.preview.frame},c),{kind:'reject',reason:'completed_frame'});
});


test('a replaced job can publish its first native checkpoint even after a prior job completed',()=>{
  const [s,c]=get();
  const prior=check(s,c);
  const [next,n]=get();
  next.job.serial++;
  next.frame.job.serial++;
  n.job=next.job;
  assert.equal(check(checkpoint(next,1,3),n,prior).kind,'preview');
  assert.equal(check(next,n,prior).kind,'complete');
  assert.equal(check(s,c,{kind:'complete'}).kind,'complete');
  assert(Object.isFrozen(prior.capture.job));
  assert.equal(prior.capture.job.serial,c.job.serial);
});
