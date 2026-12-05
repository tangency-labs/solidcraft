import {test} from 'node:test';
import assert from 'node:assert/strict';
import {makeClip} from './animation_workspace.mjs';
import {nativeFrameBatch,checkedFrameJoin} from './workspace_animation_clock.mjs';

const snapshot = () => ({document:'assembly', generation:8, revision:'op-16',renderRevision:'preview-5',
  targets:{camera:['studio'],light:['area-a'],occurrence:['part-x']}});
function receipts(p) {
  const [a,b]=p.output;
  return Object.fromEntries(Object.entries(p.channels).map(([k,targets])=>[k,targets.length
    ? Array.from({length:b-a},(_,j)=>({clip:p.clip,generation:p.generation,nativeFrames:p.nativeFrames,
      index:a+j,time:[a+j,p.fps],targets:[...targets],sample:{channel:k,value:j}}))
    : []]));
}

test('one-minute export and a seek share the native grid without exposing the seam',()=>{
  const s=snapshot(), clip=makeClip(s,{fps:24,frames:1440,width:3840,height:2160});
  const all=nativeFrameBatch(clip,s), last=nativeFrameBatch(clip,s,1439,1440);
  assert.equal(all.nativeFrames,1441);
  assert.equal(last.nativeFrames,all.nativeFrames);
  assert.deepEqual(all.output,[0,1440]);
  assert.deepEqual(checkedFrameJoin(last,receipts(last))[0].time,[1439,24]);
  assert.throws(()=>nativeFrameBatch(clip,s,1440,1441),/frame/);
  assert.throws(()=>nativeFrameBatch(clip,s,10,10),/empty/);
  assert.throws(()=>nativeFrameBatch(clip,{...s,revision:'op-17'}),/changed/);
});

test('missing, drifted, stale, reordered or wrong-target channel rejects the whole batch',()=>{
  const s=snapshot(), clip=makeClip(s,{fps:24,frames:12,width:1280,height:720});
  const p=nativeFrameBatch(clip,s,3,6);
  for(const [key,value] of [['index',4],['time',[3,25]],['generation',9],['nativeFrames',12],
    ['targets',['area-b']],['clip','other']]) {
    const r=receipts(p);
    r.light[0][key]=value;
    assert.throws(()=>checkedFrameJoin(p,r),/light.*frame 3/);
  }
  const r=receipts(p);
  assert.throws(()=>checkedFrameJoin(p,{...r,pose:[]}),/Incomplete.*pose/);
  assert.throws(()=>checkedFrameJoin(p,{...r,light:[...r.light].reverse()}),/light.*frame 3/);
  const frames=checkedFrameJoin(p,r);
  r.camera[0].sample.value=42;
  assert.equal(frames[0].channels.camera.value,0);
});

test('open-only reaches the real native endpoint; open-return omits the duplicate assembly',()=>{
  const s=snapshot();
  s.targets.explodeView=['named-cutaway'];
  s.targets.occurrence=[];
  for (const [explode,n] of [['open',48],['open-return',49]]) {
    const clip=makeClip(s,{fps:24,frames:48,width:1280,height:720,explode});
    const p=nativeFrameBatch(clip,s), seek=nativeFrameBatch(clip,s,47,48);
    assert.equal(p.nativeFrames,n);
    assert.equal(seek.nativeFrames,n);
    assert.equal(47/(p.nativeFrames-1),explode==='open'?1:47/48);
    const wrong=receipts(seek);
    wrong.pose[0].nativeFrames=97-n;
    assert.throws(()=>checkedFrameJoin(seek,wrong),/pose.*frame 47/);
  }
});

test('one native CAD selector cannot claim independent occurrence tracks in an explosion',()=>{
  const s=snapshot();
  s.targets.explodeView=['named-cutaway'];
  for (const explode of ['open','open-return']) {
    const clip=makeClip(s,{fps:24,frames:48,width:1280,height:720,explode});
    assert.throws(()=>nativeFrameBatch(clip,s),/one.*selector|cannot combine/);
  }
});
