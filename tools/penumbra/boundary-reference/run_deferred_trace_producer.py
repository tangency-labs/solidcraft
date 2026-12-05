"""GPU wire producer -> host lease decoder, including fail-closed negatives."""
import os
import struct
import subprocess
import sys

from boundary import Unresolved
from deferred_trace_queue import DeferredQueue, SceneLease, Scope, resolve
from deferred_trace_wire import BATCH_HEADER, PACKET, decode, ingest_gpu_batch
from test_deferred_trace_queue import lease


def words(r):
    return struct.unpack("<I",struct.pack("<f",r))[0]


def stamp(l):
    s=l.scope
    return (struct.pack("<4Q",s.session,s.serial,s.generation,s.tile_epoch)
            +bytes.fromhex(l.bvh.revision)+bytes.fromhex(l.camera_revision)
            +struct.pack("<8I",*l.window,l.samples,l.depth,0,0))


def ray(local,sample,*,bounce=3,hi=(0.,.25,.25),lo=(-2.**-40,0.,0.),
        direction=(1.,0.,0.),end=0.,flags=0):
    return struct.pack("<20I",local,sample,bounce,flags,
                       *[words(v) for group in ((*hi,0.),(*lo,0.),(*direction,0.),(end,0.,0.,0.))
                         for v in group])


def dispatch(l,capacity,inputs):
    run=subprocess.run([sys.argv[1]],input=struct.pack("<2I",capacity,len(inputs))+stamp(l)+b"".join(inputs),
                       capture_output=True,timeout=45,env=os.environ)
    if run.returncode:
        raise RuntimeError(run.stderr.decode())
    assert len(run.stdout)==16+capacity*168
    return run.stdout,run.stderr.decode().splitlines()[0]


def refuses(f,text):
    try:
        f()
    except Unresolved as e:
        assert text in str(e),e
    else:
        raise AssertionError("faulted readback was admitted")


def main():
    old=lease()
    l=SceneLease(Scope((1<<40)+7,(1<<33)+3,(1<<35)+8,(1<<32)+5),
                 old.bvh,old.camera,old.window,old.samples,old.depth)
    raw,adapter=dispatch(l,5,[ray(0,17,end=2.**-40),ray(0,18,end=2.**-40*(1+2.**-23)),ray(15,1)])
    assert BATCH_HEADER.unpack_from(raw)==(3,0,0,0)
    q=DeferredQueue(l,5)
    jobs=ingest_gpu_batch(q,raw,l,expected_count=3)
    assert {(r.address.x,r.address.y,r.address.sample) for r in jobs}=={(100,200,17),(100,200,18),(103,203,1)}
    states={}
    while (c:=q.claim()) is not None:
        delivered=q.publish(resolve(c))
        states[delivered.claim.request.address.sample]=delivered.state
    assert states=={17:"miss",18:"hit",1:"hit"}
    over,_=dispatch(l,5,[ray(p,1) for p in range(16)])
    assert BATCH_HEADER.unpack_from(over)==(5,0,11,0)
    slots=[decode(over[16+168*i:16+168*(i+1)],l).address for i in range(5)]
    assert len(set(slots))==5
    clean=DeferredQueue(l,5)
    refuses(lambda:ingest_gpu_batch(clean,over,l,expected_count=5),"faulted")
    assert clean.claim() is None
    invalid,_=dispatch(l,8,[ray(0,1),ray(16,1),ray(0,64),ray(0,1,flags=1),
                            ray(0,1,direction=(0.,0.,0.)),ray(0,1,end=-0.)])
    assert BATCH_HEADER.unpack_from(invalid)==(1,5,0,0)
    refuses(lambda:ingest_gpu_batch(clean,invalid,l,expected_count=1),"faulted")
    assert clean.claim() is None
    dupe,_=dispatch(l,5,[ray(0,1),ray(0,1)])
    refuses(lambda:ingest_gpu_batch(clean,dupe,l,expected_count=2),"duplicate")
    assert clean.claim() is None
    foreign=SceneLease(Scope(l.scope.session,l.scope.serial,l.scope.generation+1,l.scope.tile_epoch+1),
                       l.bvh,b"next-camera",l.window,l.samples,l.depth)
    clean.rotate(foreign)
    refuses(lambda:ingest_gpu_batch(clean,raw,l,expected_count=3),"stale scene")
    assert clean.claim() is None
    print(adapter)
    print("3 bounded requests, 11 overflow + 5 malformed refused as batches, duplicate and stale refused")


if __name__=="__main__":
    main()
