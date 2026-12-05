import test from 'node:test';
import assert from 'node:assert/strict';
import {LiveWorkspace, applyPreset, finalIntent} from './workspace_live_contract.mjs';

const proposal = generation => ({generation, shot:{camera:[generation], scene:'fixture'}});
const edit = (w, now, generation, kinds, dragging=false) => w.edit(now, {...proposal(generation), kinds, dragging});

test('open produces an automatic canonical preview; generation, job and sample are exact', () => {
  const w = new LiveWorkspace();
  w.open(0, proposal(100));
  assert.equal(w.advance(99), null);
  const a = w.advance(100);
  assert.equal(a.action,'startPreview');
  assert.equal(a.executor,'penumbra');
  assert.deepEqual(a.dirty,['document']);
  assert(w.started(a.key,'job1'));
  const f={key:a.key,job:'job1',sample:2,film:'pixels'};
  assert(!w.accept({...f,key:{...a.key,generation:99}}));
  assert(!w.accept({...f,job:'other'}));
  assert(w.accept(f)); assert(!w.accept(f));
  assert(!w.accept({...f,sample:1}));
});

test('continuous drag does not starve by resetting its debounce; last snapshot wins', () => {
  const w=new LiveWorkspace();
  w.open(0,proposal(1));
  edit(w,1,2,['camera'],true);
  for (let i=2;i<=32;i++) {
    edit(w,i,i+1,[i%2?'camera':'lights'],true);
    assert.equal(w.advance(i),null);
  }
  const a=w.advance(33);
  assert.equal(a.key.generation,33);
  assert.equal(a.mode,'interactive');
  assert.deepEqual(a.dirty,['camera','document','lights']);
});

test('stalled start and cancellation do not queue or overwrite unacknowledged work', () => {
  const w=new LiveWorkspace({dragMs:1,idleMs:1});
  w.open(0,proposal(1));
  const a=w.advance(1);
  edit(w,2,2,['geometry'],true);
  edit(w,3,3,['camera'],true);
  assert.equal(w.advance(4),null);
  assert(w.started(a.key,'first'));
  assert.deepEqual(w.advance(4),{action:'cancelPreview',key:a.key,job:'first'});
  assert.equal(w.advance(5),null);
  assert(!w.ended(a.key,'wrong'));
  assert(!w.accept({key:a.key,job:'first',sample:100,film:'late'}));
  assert(w.ended(a.key,'first'));
  const b=w.advance(5);
  assert.deepEqual(b.dirty,['camera','document','geometry']);
  assert.equal(b.key.generation,3);
  assert(!w.started(a.key,'first'));
  assert(w.started(b.key,'second'));
  assert(w.accept({key:b.key,job:'second',sample:1,film:'new'}));
  edit(w,6,4,['camera']);
  assert(w.presentationFrame().stale);
  assert.deepEqual(w.advance(7),{action:'cancelPreview',key:b.key,job:'second'});
  assert(w.ended(b.key,'second'));
  assert.deepEqual(w.advance(7).dirty,['camera']);
});

test('close/reopen fences async acknowledgements and preserves single slot', () => {
  const w=new LiveWorkspace({idleMs:0});
  w.open(0,proposal(1)); const a=w.advance(0);
  w.close(1); w.open(2,proposal(2));
  assert.equal(w.advance(2),null);
  assert(w.started(a.key,'old'));
  assert.equal(w.advance(2).job,'old');
  assert(w.ended(a.key,'old'));
  const b=w.advance(2);
  assert.notEqual(a.key.session,b.key.session);
  assert(!w.accept({key:a.key,job:'old',sample:1,film:'late'}));
  assert(w.started(b.key,'fresh'));
  assert(w.accept({key:b.key,job:'fresh',sample:1,film:'real'}));
});

test('presentation reuses retained film; settling advances serial, not revision', () => {
  const w=new LiveWorkspace({idleMs:0,dragMs:0});
  w.open(0,proposal(1)); edit(w,1,2,['camera'],true);
  const a=w.advance(1);
  assert(w.started(a.key,'a'));
  assert(w.accept({key:a.key,job:'a',sample:3,film:'hdr'}));
  edit(w,2,2,['presentation']);
  assert.equal(w.advance(2),null);
  assert.deepEqual(w.presentationFrame(),{film:'hdr',sample:3,key:a.key,presentation:1,stale:false});
  w.settle(3);
  assert.equal(w.advance(3).job,'a'); assert(w.ended(a.key,'a'));
  const b=w.advance(3);
  assert.equal(b.mode,'refine');
  assert.equal(b.key.revision,a.key.revision);
  assert.notEqual(b.key.serial,a.key.serial);
  assert.deepEqual(b.dirty,[]);
});

test('scene and quality presets are independent and finals own an isolated snapshot', () => {
  const initial={camera:[5],cameraEdited:true,material:'original',samples:4};
  for (const name of ['Studio','Workbench','Dark Studio']) {
    const scene=applyPreset(initial,'scene',name,{lights:[name],background:'transparent',camera:[0]});
    for (const quality of ['Quick','Standard','Final']) {
      const shot=applyPreset(scene,'quality',quality,{samples:64,width:1600,height:900});
      assert.deepEqual(shot.camera,[5]);
      assert.deepEqual(shot.lights,[name]);
      assert.equal(shot.material,'original');
      assert.equal(shot.samples,64);
      const final=finalIntent(9,shot);
      const w=new LiveWorkspace({idleMs:0});
      w.open(0,{generation:9,shot});
      shot.camera[0]=6;
      assert.deepEqual(final.shot.camera,[5]);
      const p=w.advance(0); assert(w.started(p.key,'preview'));
      w.close(1); assert.equal(w.advance(1).job,'preview');
      assert.equal(final.action,'startFinal');
    }
  }
  assert.throws(()=>applyPreset(initial,'quality','Quick',{camera:[2]}),/scope/);
  assert.throws(()=>applyPreset(initial,'scene','Studio',{samples:5}),/scope/);
});

test('failed start is not confused with submitted job completion', () => {
  const w=new LiveWorkspace({idleMs:0});
  w.open(0,proposal(1));
  const a=w.advance(0);
  edit(w,1,2,['materials']);
  assert.equal(w.advance(1),null);
  assert(!w.ended(a.key,'never submitted'));
  assert(w.ended(a.key,undefined));
  const b=w.advance(1);
  assert.equal(b.key.generation,2);
  assert.throws(()=>w.close(0),/monotonic/);
});

test('stale engine generation cannot replace the capture after an edit or a reused mode', () => {
  const w=new LiveWorkspace({idleMs:0,dragMs:0});
  w.open(0,proposal(33)); edit(w,1,34,['camera'],true);
  assert.throws(()=>edit(w,2,33,['lights']),/backwards/);
  const a=w.advance(2);
  assert.equal(a.key.generation,34);
  a.shot.camera[0]=0;
  assert(w.started(a.key,'j'));
  w.settle(3);
  assert.equal(w.advance(3).job,'j'); assert(w.ended(a.key,'j'));
  const b=w.advance(3);
  assert.deepEqual(b.shot.camera,[34]);
});
test('native status validates exact job triple, scene generation and frame executor', () => {
  const w=new LiveWorkspace({idleMs:0});
  w.open(0,proposal(23));
  const a=w.advance(0), job={session:4,serial:8,generation:23};
  const s=(phase, p=2, frame={job:{...job},scene_generation:23,executor:'penumbra'})=>({
    job:{...job},scene_generation:23,progress:{phase},preview:{samples_per_pixel:p,frame_sequence:1,frame}
  });
  assert(w.startNative(a.key,s('queued')));
  assert(!w.statusNative(a.key,s('running',2,{job,scene_generation:23,executor:'legacy'}),'wrong'));
  assert(w.statusNative(a.key,s('running'),'film'));
  assert(!w.statusNative(a.key,s('running',3),'replay'));
  edit(w,1,24,['camera']);
  assert.deepEqual(w.advance(1).job,job);
  assert(!w.statusNative(a.key,s('cancelling'),'stale'));
  assert.equal(w.advance(1),null);
  const staleTerminal=s('cancelled'); staleTerminal.job.serial++;
  assert(!w.statusNative(a.key,staleTerminal,null));
  assert.equal(w.advance(1),null);
  w.statusNative(a.key,s('cancelled'),null);
  assert(!w.preparationReady);
  assert.equal(w.advance(1),null);
  assert(!w.workReleased(a.key,{...job,session:99},true));
  assert(!w.workReleased(a.key,job,false));
  assert(!w.ended(a.key,job));
  assert(w.workReleased(a.key,{...job},true));
  assert(w.preparationReady);
  assert.equal(w.advance(1).key.generation,24);
  assert(!w.workReleased(a.key,job,true));
});

test('native start with a mismatched scene is tracked only for safe cancellation', () => {
  const w=new LiveWorkspace({idleMs:0});
  w.open(0,proposal(2));
  const a=w.advance(0), job={session:1,serial:1,generation:3};
  assert(w.startNative(a.key,{job,scene_generation:3,progress:{phase:'queued'}}));
  assert.deepEqual(w.advance(1).job,job);
  assert.equal(w.advance(1),null);
});

test('cancelling and failed statuses never publish residual preview metadata', () => {
  const w=new LiveWorkspace({idleMs:0});
  w.open(0,proposal(23));
  const a=w.advance(0), job={session:4,serial:8,generation:0};
  const s=phase=>({job,scene_generation:23,progress:{phase},preview:{frame_sequence:1,samples_per_pixel:3,
    frame:{job,scene_generation:23,executor:'penumbra'}}});
  assert(w.startNative(a.key,s('queued')));
  assert(!w.statusNative(a.key,s('cancelling'),'residual'));
  assert(!w.statusNative(a.key,s('running'),'reordered'));
  assert(!w.statusNative(a.key,s('failed'),'residual'));
  assert.equal(w.presentationFrame(),null);
});

test('terminal first reply after close/reopen still leases the native slot until release', () => {
  const w=new LiveWorkspace({idleMs:0});
  w.open(0,proposal(23));
  const a=w.advance(0), job={session:2,serial:8,generation:0};
  w.close(1);
  w.open(1,proposal(24));
  assert(!w.preparationReady);
  assert(w.startNative(a.key,{job,scene_generation:23,progress:{phase:'completed'}}));
  assert.equal(w.advance(1),null);
  assert(w.workReleased(a.key,job,true));
  assert.equal(w.advance(1).key.generation,24);
});

test('older retry or terminal snapshot cannot undo exact work ownership', () => {
  const w=new LiveWorkspace({idleMs:0});
  w.open(0,proposal(23));
  const a=w.advance(0), job={session:1,serial:8,generation:0};
  const s=phase=>({job,scene_generation:23,progress:{phase}});
  w.startNative(a.key,s('queued'));
  assert(!w.statusNative(a.key,s('failed'),null));
  edit(w,1,24,['camera']);
  assert.equal(w.advance(1),null);
  assert(w.workReleased(a.key,job,true));
  const b=w.advance(1);
  const next={...job,serial:9};
  assert(w.startNative(b.key,{job:next,scene_generation:24,progress:{phase:'queued'}}));
  assert(!w.statusNative(a.key,s('failed'),null));
  assert(!w.workReleased(b.key,job,true));
  assert(!w.preparationReady);
});

test('valid start job plus malformed metadata keeps the slot leased and cancels exactly once',()=>{
  for (const patch of [{scene_generation:undefined},{progress:undefined},{progress:{phase:'unknown'}}]) {
    const w=new LiveWorkspace({idleMs:0});
    w.open(0,proposal(23));
    const a=w.advance(0), job={session:3,serial:8,generation:0};
    const s={job,scene_generation:23,progress:{phase:'queued'}};
    assert(w.startNative(a.key,{...s,...patch}));
    assert(!w.ended(a.key,undefined));
    assert(!w.statusNative(a.key,{...s,progress:{phase:'running'},preview:{
      frame_sequence:1,samples_per_pixel:3,frame:{job,scene_generation:23,executor:'penumbra'}
    }},'blocked'));
    edit(w,1,24,['camera']);
    assert.deepEqual(w.advance(1),{action:'cancelPreview',key:a.key,job});
    assert.equal(w.advance(1),null);
    assert(!w.preparationReady);
    assert(w.workReleased(a.key,job,true));
    assert.equal(w.advance(1).key.generation,24);
  }
});

test('native frames cannot bypass status provenance through the legacy acceptance method',()=>{
  const w=new LiveWorkspace({idleMs:0});
  w.open(0,proposal(23));
  const a=w.advance(0), job={session:3,serial:8,generation:0};
  const s={job,scene_generation:23,progress:{phase:'completed'}};
  assert(w.startNative(a.key,s));
  assert(!w.accept({key:a.key,job,sample:10,film:'unverified'}));
  assert.equal(w.presentationFrame(),null);
  assert(!w.preparationReady);
  assert(w.workReleased(a.key,job,true));
});

test('RPC start quality drift retains the native lease without publishing an otherwise matching frame',()=>{
  const w=new LiveWorkspace({idleMs:0});
  w.open(0,proposal(23));
  const a=w.advance(0), job={session:3,serial:8,generation:0};
  const start={job,scene_generation:23,progress:{phase:'queued'}};
  assert(w.startRpc(a.key,{start,stale:true}));
  assert(!w.statusNative(a.key,{...start,progress:{phase:'running'},preview:{
    frame_sequence:1,samples_per_pixel:3,frame:{job,scene_generation:23,executor:'penumbra'}
  }},'blocked'));
  assert.deepEqual(w.advance(0),{action:'cancelPreview',key:a.key,job});
  assert(!w.preparationReady);
  assert(w.workReleased(a.key,job,true));
});
