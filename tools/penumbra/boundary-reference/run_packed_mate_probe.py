"""Qualify actual native triangle-ABI mate words after BVH permutation."""
from pathlib import Path
import struct
import subprocess
import sys

ROW=struct.Struct('<4I')


def check(probe,geom,table):
    mates=list(ROW.iter_unpack(table.read_bytes()))
    assert len(mates)>2
    q=[]
    expected=[]
    with geom.open('rb') as f:
        for a,b,_,m in mates:
            def at(slot,word):
                f.seek(slot*144+word*4)
                return struct.unpack('<f',f.read(4))[0]
            assert at(a,31)==b+1 and at(b,31)==a+1
            g,metal=(a,b) if at(a,35)>0 else (b,a)
            assert at(g,35)>0 and at(metal,35)==0 and at(g,3)==m
            q.extend(((g,metal,m,3),(metal,g,m,3),(g,metal,m+1,3),(g,metal,m,1),
                      (g,g,m,3),(g,0xffffffff,m,3)))
            expected.extend(((1,g,metal,m),)+((0,0,0,0),)*5)
    proc=subprocess.run([str(probe),str(geom)],input=b''.join(ROW.pack(*r) for r in q),
                        capture_output=True,check=True,timeout=20)
    r=list(ROW.iter_unpack(proc.stdout))
    assert r==expected
    print(dict(queries=len(r),accepted=len(mates),refused=5*len(mates)))


if __name__=='__main__':
    check(*(Path(x).resolve() for x in sys.argv[1:]))
