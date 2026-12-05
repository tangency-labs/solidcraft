import {test} from 'node:test';
import assert from 'node:assert/strict';
import {makeClip} from './animation_workspace.mjs';
import {nativeFrameBatch,checkedFrameJoin,assembleNativeFinalBatch} from './workspace_animation_clock.mjs';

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

function nativeInputs(withPose=true) {
  const s=snapshot();
  if (!withPose) s.targets.occurrence=[];
  s.targets.light=['area-a','spot-a'];
  const clip=makeClip(s,{fps:24,frames:12,width:1280,height:720});
  const p=nativeFrameBatch(clip,s,3,5);
  const punctual={position_mm:[0,0,10],color:[1,.5,1],intensity:3,reference_distance_mm:100,minimum_distance_mm:1};
  const area={center:[5,6,7],u:[1,0,0],v:[0,1,0],radiance:[3,2,1]};
  const cam={target:[0,1,2],yaw:1,pitch:.2,roll:.1,distance:50,fov:.7,up:'z'};
  const r=receipts(p);
  for(const [i,row] of r.camera.entries()) row.sample={...cam,yaw:cam.yaw+i};
  for(const [i,row] of r.light.entries()) row.sample={rigRevision:p.renderRevision,
    punctual_lights:[{...punctual,position_mm:[0,0,10+i]},structuredClone(punctual)],area_lights:[{...area,radiance:[3+i,2,1]}]};
  for(const row of r.pose) row.sample={document:p.document,baseGeneration:p.generation,
    index:row.index,handle:`scratch-${row.index}`,sceneGeneration:100+row.index};
  const saved={clip:p.clip,document:p.document,renderRevision:p.renderRevision,generation:p.generation,
    settings:{mode:'final',format:'png',width:1280,height:720,camera:cam,optics:[{target:'glass'}],
      job:{method:'gpu_path',options:{linear_exr:true,samples:64,lighting:{environment:[.1,.2,.3],
        directional_lights:[{direction:[0,0,1],radiance:[1,1,1]}],punctual_lights:[punctual,punctual],area_lights:[area]},
        aging:[{target:'wood'}],hdr:{resource:'a'.repeat(64)}}}},
    lightSlots:{'area-a':{family:'area_lights',slot:0},'spot-a':{family:'punctual_lights',slot:0}},
    staticScene:{document:p.document,baseGeneration:p.generation,sceneGeneration:p.generation,handle:'static'}
  };
  return [p,r,saved];
}
test('native typed Final assembly joins camera and finite light edits with exact staged CAD capture',()=>{
  const [p,r,saved]=nativeInputs();
  const frames=assembleNativeFinalBatch(p,r,saved);
  assert.deepEqual(frames.map(f=>[f.index,f.scene.handle,f.scene.sceneGeneration]),[[3,'scratch-3',103],[4,'scratch-4',104]]);
  assert.deepEqual(Object.keys(frames[1].params).sort(),['experimental_executor','replace','settings']);
  assert.equal(frames[1].clip,p.clip);
  assert.equal(frames[1].clipGeneration,p.generation);
  const settings=frames[1].params.settings, opt=settings.job.options;
  assert.equal(settings.camera.yaw,2);
  assert.deepEqual(opt.lighting.area_lights[0].radiance,[4,2,1]);
  assert.deepEqual(opt.lighting.punctual_lights[0].position_mm,[0,0,11]);
  assert.deepEqual(opt.lighting.directional_lights,saved.settings.job.options.lighting.directional_lights);
  assert.deepEqual(opt.hdr,saved.settings.job.options.hdr);
  assert.deepEqual(opt.aging,saved.settings.job.options.aging);
  assert.deepEqual(settings.optics,saved.settings.optics);
  r.light[1].sample.area_lights[0].radiance[0]=999;
  assert.equal(opt.lighting.area_lights[0].radiance[0],4);
});
test('native typed Final assembly fails closed on mixed-generation geometry and wrong light rig',()=>{
  for(const [corrupt,why] of [
    [(p,r)=>{r.pose[1].sample.index--;},/staged CAD/],
    [(p,r)=>{r.pose[1].sample.baseGeneration++;},/staged CAD/],
    [(p,r)=>{r.pose[1].sample.document='other';},/staged CAD/],
    [(p,r)=>{r.pose[1].sample.handle=r.pose[0].sample.handle;},/staged CAD/],
    [(p,r)=>{r.light[1].sample.rigRevision='other';},/rig/],
    [(p,r)=>{r.light[1].sample.area_lights=[];},/rig/],
    [(p,r)=>{r.light[1].sample.area_lights[0].u=[0,0,1];},/rig/],
    [(p,r)=>{r.light[1].sample.punctual_lights[0].minimum_distance_mm=4;},/rig/],
    [(p,r)=>{r.light[1].sample.punctual_lights[1].position_mm=[0,0,99];},/rig/],
    [(p,r,s)=>{s.lightSlots['spot-a']=s.lightSlots['area-a'];},/rig/],
    [(p,r)=>{r.camera[1].sample.up='up';},/camera/],
    [(p,r,s)=>{s.settings.job.options.linear_exr=false;},/frozen animation clip/],
  ]) {
    const args=nativeInputs();
    corrupt(...args);
    assert.throws(()=>assembleNativeFinalBatch(...args),why);
  }
});
test('camera/light-only clip uses independent verified static CAD capture without fabricated motion',()=>{
  const [p,r,saved]=nativeInputs(false);
  assert.deepEqual(assembleNativeFinalBatch(p,r,saved).map(x=>x.scene.handle),['static','static']);
  saved.staticScene.sceneGeneration++;
  assert.throws(()=>assembleNativeFinalBatch(p,r,saved),/staged CAD/);
});

test('frame samples are captured once before being checked and handed off',()=>{
  const [p,r,saved]=nativeInputs();
  const ok=r.camera[1].sample;
  let reads=0;
  Object.defineProperty(r.camera[1], 'sample', {enumerable:true, get() {
    return ++reads<=2 ? ok : {...ok, yaw:999};
  }});
  const result=assembleNativeFinalBatch(p,r,saved);
  assert.equal(result[1].params.settings.camera.yaw,ok.yaw);
  assert.equal(reads,1);
});

test('a changing shot getter cannot bypass frozen clip settings validation',()=>{
  const [p,r,saved]=nativeInputs();
  const ok=saved.settings.width;
  let reads=0;
  Object.defineProperty(saved.settings,'width',{enumerable:true,get(){return ++reads===1 ? ok+1 : ok+2;}});
  assert.throws(()=>assembleNativeFinalBatch(p,r,saved),/frozen animation clip/);
  const controlled=nativeInputs();
  const setting=controlled[2].settings;
  const width=setting.width;
  reads=0;
  Object.defineProperty(setting,'width',{enumerable:true,get(){return ++reads===1 ? width : width+2;}});
  const valid=assembleNativeFinalBatch(...controlled);
  assert.deepEqual(valid.map(f=>f.params.settings.width),[width,width]);
  assert.equal(reads,1);
});

test('an unpopulated saved light slot cannot acquire a fabricated emitter',()=>{
  const args=nativeInputs(), [,r,saved]=args;
  delete saved.settings.job.options.lighting.punctual_lights[1];
  assert.throws(()=>assembleNativeFinalBatch(...args),/rig/);
  const other=nativeInputs();
  delete other[1].light[1].sample.punctual_lights[1];
  assert.throws(()=>assembleNativeFinalBatch(...other),/rig/);
  assert.ok(r.light[1].sample.punctual_lights[1]);
});
