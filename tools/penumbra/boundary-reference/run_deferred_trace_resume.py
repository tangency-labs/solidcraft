"""Verify the GPU re-entry key under stale, reordered and duplicate replies."""
import os
import struct
import subprocess
import sys

from deferred_trace_queue import Address,SceneLease,Scope
from test_deferred_trace_queue import lease


def key(l,a,nonce,attempt):
    s=l.scope
    return (struct.pack("<4Q",s.session,s.serial,s.generation,s.tile_epoch)
            +bytes.fromhex(l.bvh.revision)+bytes.fromhex(l.camera_revision)
            +struct.pack("<4I2Q",a.x,a.y,a.sample,a.bounce,nonce,attempt))


def reply(k,slot,primitive,state=1,reserved=0):
    return k+struct.pack("<4I",slot,primitive,state,reserved)


def change(k,offset):
    b=bytearray(k); b[offset]^=1
    return bytes(b)


def dispatch(exe,keys,replies,primitive_limit):
    raw=struct.pack("<3I",len(keys),len(replies),primitive_limit)+b"".join(keys)+b"".join(replies)
    p=subprocess.run([exe],input=raw,capture_output=True,timeout=40,env=os.environ)
    if p.returncode:
        raise RuntimeError(p.stderr.decode())
    span=len(keys)*16
    assert len(p.stdout)==span+len(replies)*4
    slots=list(struct.iter_unpack("<4I",p.stdout[:span]))
    verdicts=list(struct.unpack(f"<{len(replies)}I",p.stdout[span:]))
    info=next(s for s in p.stderr.decode().splitlines() if s.startswith("PENUMBRA_RESUME_ADAPTER "))
    return slots,verdicts,info


def main():
    old=lease()
    l=SceneLease(Scope((1<<40)+7,(1<<33)+3,(1<<35)+8,(1<<32)+5),
                 old.bvh,old.camera,old.window,old.samples,old.depth)
    keys=[key(l,Address(100+i,200,7,3),0x100000000+i,1) for i in range(3)]
    def testcases():
        return [reply(keys[1],1,66),reply(keys[0],0,55),reply(keys[0],0,55),
                reply(change(keys[2],24),2,77),  # tile epoch
                reply(change(keys[2],32),2,77),  # geometry fingerprint
                reply(change(keys[2],64),2,77),  # camera fingerprint
                reply(change(keys[2],104),2,77), # sample
                reply(change(keys[2],120),2,77), # attempt
                reply(keys[2],3,77),
                reply(keys[2],2,128),
                reply(keys[2],2,77,state=2)]
    out,seen,adapter=dispatch(sys.argv[1],keys,testcases(),128)
    assert out==[(2,55,0,0),(2,66,0,0),(0,0,0,0)]
    assert seen[0]==1 and sorted(seen[1:3])==[1,4]
    assert seen[3:8]==[3]*5 and seen[8:]==[2]*3
    print(adapter)
    print("2 correct re-entry slots, 5 stale, 3 malformed/no-hit and 1 duplicate rejected")


if __name__=="__main__":
    main()
