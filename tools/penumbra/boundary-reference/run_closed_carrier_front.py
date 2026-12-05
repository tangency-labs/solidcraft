"""Exact dyadic orientation checks for the native closed-carrier WGSL gate."""
from fractions import Fraction as Q
import random
import struct
import subprocess
import sys

from boundary import f32
from face_overlay import sub,cross3,dot


def generate():
    rng=random.Random(813)
    for i in range(2500):
        origin=[rng.choice([-65536.,-32.,0.,128.,32000.]) for k in range(3)]
        scale=rng.choice([2.**-17,2.**-7,.125,1.,15.,200.])
        a=tuple(map(f32,origin))
        b,c=tuple(tuple(f32(q+scale*rng.uniform(-2,2)) for q in a) for _ in range(2))
        d=tuple(f32(rng.uniform(-1,1)) for _ in a)
        yield a,b,c,d
        yield a,c,b,d
    for i in range(1000):
        a,b,c=(0.,0.,0.),(1.,1.,0.),(0.,1.,1.)
        eps=2.**(-8-i%24)
        d=(f32(.5),f32(.5),f32(eps*(i%3-1)))
        yield a,b,c,d


def dispatch(probe, cases):
    data=b''.join(struct.pack('<4f',*p,0.) for case in cases for p in case)
    p=subprocess.run([probe,'main','--carrier-front'],input=data,capture_output=True,check=True,timeout=12)
    return list(struct.iter_unpack('<4I',p.stdout))


def check(probe):
    cases=list(generate())
    records=dispatch(probe,cases)
    assert len(records)==len(cases)
    accepted=eligible=refused_front=0
    for fixture,(is_front,x,y,z) in zip(cases,records,strict=True):
        assert is_front in (0,1) and x==y==z==0
        a,b,c,d=(tuple(map(Q,p)) for p in fixture)
        det=dot(cross3(sub(b,a),sub(c,a)),d)
        if det<0: eligible+=1
        if is_front:
            assert det<0,fixture
            accepted+=1
        elif det<0:
            refused_front+=1
    assert accepted>1000 and refused_front>100
    print(dict(cases=len(records),accepted=accepted,refused_front=refused_front,
               exact_front=eligible,contradictions=0))


if __name__=='__main__':
    check(sys.argv[1])
