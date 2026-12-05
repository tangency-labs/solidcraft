import assert from 'node:assert/strict';
import test from 'node:test';
import {Preview} from './preview.mjs';
function create() { const p=new Preview(); p.open(); return p; }
test('coalesce camera and lights; no geometry recapture',()=>{
  const p=create(); p.edit(['camera'],{interacting:true}); const r=p.edit(['camera','lights'],{interacting:true});
  const t=p.next();
  assert.equal(t.identity.revision,r); assert.equal(t.mode,'interactive');
  assert.equal(t.updates.geometry,false);assert.equal(t.updates.transport,true);assert.equal(p.next(),null);
});
test('retone a retained preview without invalidating transport',()=>{
  const p=create();p.edit(['presentation']);const t=p.next();
  assert.deepEqual(t.updates,{geometry:false,transforms:false,materials:false,transport:false,presentation:true});
});
test('geometry recapture only after actual geometry or document change',()=>{
  for (const [kind,rebuild] of [['materials',false],['transforms',false],['document',true],['geometry',true]]) {
    const p=create(); p.edit([kind]);const t=p.next();
    assert.equal(t.updates.geometry,rebuild);assert.equal(t.updates.transport,true);
  }
});
test('late frame is rejected even before latest edit is dispatched',()=>{
  const p=create();p.edit(['camera']);const a=p.next();assert(p.accept({...a.identity,sample:1}));
  p.edit(['lights']);assert(p.display.isStale);assert(!p.accept({...a.identity,sample:2}));
  const b=p.next();assert.deepEqual(b.cancel,a.identity);assert(p.accept({...b.identity,sample:1}));assert(!p.display.isStale);
});
test('refinement may use the same revision; previous serial is rejected',()=>{
  const p=create();p.edit(['camera'],{interacting:true});const a=p.next();p.settle();const b=p.next();
  assert.equal(a.identity.revision,b.identity.revision);assert.equal(b.mode,'refine');
  assert(!p.accept({...a.identity,sample:100}));assert(p.accept({...b.identity,sample:2}));assert(!p.accept({...b.identity,sample:1}));
});
test('old and out-of-order frames cannot cross a reopened session',()=>{
  const p=create();p.edit(['camera']);const a=p.next();p.open();p.edit(['camera']);const b=p.next();
  assert.equal(a.identity.revision,b.identity.revision);assert.notEqual(a.identity.session,b.identity.session);
  assert(!p.accept({...a.identity,sample:8}));assert(p.accept({...b.identity,sample:2}));assert(!p.accept({...b.identity,sample:1}));
});
test('an edit arriving after an outstanding geometry build cannot supersede it with an incomplete snapshot',()=>{
  const p=create();p.edit(['geometry']); const a=p.next();assert.equal(a.updates.geometry,true);
  p.edit(['camera']); const b=p.next();assert.deepEqual(b.cancel,a.identity);
  assert.equal(b.updates.geometry,true);
  assert(!p.accept({...a.identity,sample:1}));assert.equal(b.identity.revision,2);
  assert(p.accept({...b.identity,sample:1}));
  p.edit(['camera']); assert.equal(p.next().updates.geometry,false);
});
