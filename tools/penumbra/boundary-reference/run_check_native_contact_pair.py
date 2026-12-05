"""Synthetic and negative controls for the native bonded-shell reference."""
from pathlib import Path
import struct
import subprocess
import sys
import tempfile


def cube(lo,hi):
    groups={}
    for axis in range(3):
        i,j=(axis+1)%3,(axis+2)%3
        for high in (False,True):
            corners=[]
            for u,v in ((0,0),(1,0),(1,1),(0,1)):
                p=[0]*3
                p[axis]=(hi if high else lo)[axis]
                p[i]=(hi if u else lo)[i]
                p[j]=(hi if v else lo)[j]
                corners.append(tuple(p))
            a,b,c,d=corners
            group=[(a,b,c),(a,c,d)]
            if not high: group=[t[::-1] for t in group]
            groups[axis,high]=group
    return groups


def side(faces,axis,high):
    face=axis,high
    rest=[t for k,v in faces.items() if k!=face for t in v]
    return rest,faces[face]


def payload(ts):
    return b''.join(struct.pack('<9f',*(v for p in t for v in p)) for t in ts)


def test(executable):
    a,p=side(cube((0,0,0),(1,1,1)),0,True)
    b,q=side(cube((1,0,0),(2,1,1)),0,False)
    contained=[t for v in cube((1.25,.25,.25),(1.5,.5,.5)).values() for t in v]
    touching=[t for v in cube((2,.25,.25),(2.5,.5,.5)).values() for t in v]
    shifted=[tuple((x+1/1024,y,z) for x,y,z in t) for t in b+q]
    trials=[
        ('baseline',a+p,b+q,2,True,None),
        ('cyclic faces',a+p,b+[t[1:]+t[:1] for t in q],2,True,None),
        ('undeclared facet',a+p,b+q,1,False,b'unauthorized contact'),
        ('same winding',a+p,b+[t[::-1] for t in q],2,False,b'non-manifold directed edge'),
        ('translated mate',a+p,shifted,2,False,b'not an oppositely oriented shared facet'),
        ('hidden component',a+contained+p,b+q,2,False,b'component is inside'),
        ('untagged contact',a+touching+p,b+q,2,False,b'unauthorized contact'),
    ]
    with tempfile.TemporaryDirectory() as root:
        left,right=[Path(root)/k for k in ('left','right')]
        for title,ts,us,n,ok,message in trials:
            left.write_bytes(payload(ts));right.write_bytes(payload(us))
            p=subprocess.run([str(executable),str(left),str(right),str(n)],
                             capture_output=True,timeout=5)
            assert (p.returncode==0)==ok,(title,p.stderr,p.stdout)
            if message is not None: assert message in p.stderr,(title,p.stderr)
    print(f'{len(trials)} native bonded-shell controls passed')


if __name__=='__main__':
    test(Path(sys.argv[1]).resolve())
