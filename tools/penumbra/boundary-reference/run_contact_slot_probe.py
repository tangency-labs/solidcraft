"""Check reciprocal after-layout contact identities on hardware or software Vulkan."""
import struct
import subprocess
import sys
from pathlib import Path

ROW=struct.Struct('<4I')


def dispatch(probe, table, queries):
    packet=[(len(table),len(queries),0,0),*table,*queries]
    r=subprocess.run([str(probe),'main','--contact-slots'],
                     input=b''.join(ROW.pack(*v) for v in packet),
                     capture_output=True,check=True,timeout=12)
    return list(ROW.iter_unpack(r.stdout))


def check(probe,table):
    keys={r[0]:r for r in table}
    assert len(keys)==len(table)
    q=[];expected=[]
    for a,b,i,m in table:
        assert keys[b]==(b,a,i,m)
        different=next(x for x in keys if x not in (a,b))
        q.extend(((a,b,m,3),(a,b,m+1,3),(a,b,0,3),(a,b,m,1),
                  (a,different,m,3),(a,a,m,3),(a,0xffffffff,m,3)))
        expected.extend(((1,i,m,0),)+((0,0,0,0),)*6)
    result=dispatch(probe,table,q)
    assert result==expected
    # Mutate one half of a valid sidecar. Host still validates ordering,
    # but layout-dependent values must be rejected on the device as well.
    a,b,i,m=table[0]
    bad=[(v[0],v[1],v[2]+1,v[3]) if v[0]==b else v for v in table]
    assert dispatch(probe,bad,[(a,b,m,3),(b,a,m,3)])==[(0,0,0,0)]*2
    print(dict(receipts=len(q)+2,accepted=len(table),refused=6*len(table)+2))


if __name__=='__main__':
    probe=Path(sys.argv[1]).resolve()
    for path in sys.argv[2:]:
        check(probe,list(ROW.iter_unpack(Path(path).read_bytes())))
    if len(sys.argv)==2:
        check(probe,[(0,23,1,16),(3,24,2,18),(23,0,1,16),(24,3,2,18)])
