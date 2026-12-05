"""Deterministic retained-f32 probe inputs."""
import random
from boundary import f32 as q32

rng=random.Random(243)
def generate():
    for k in range(6000):
        s=rng.choice((-32768,-256,0,9,32768))
        p=(s,s,s)
        a,b,c=(tuple(q32(v) for v in x) for x in (p,(s,s,s+2),(s,s+2,s)))
        if k%4==0: b,c=c,b
        if k%5==0: b=(q32(s+0.0625),b[1],b[2])
        y,z=rng.choice([-0.01,0,0.01,.5,1.4,2]),rng.choice([-0.01,0,0.01,.5,1.4,2])
        dx=rng.choice([-1.,-2**-31,0.,2**-30,1.])
        hi=(q32(s+rng.choice([-10000,-1,0,1,10000])),q32(s+y),q32(s+z))
        lo=tuple(q32(rng.choice([0,2**-30,-2**-23])) for _ in range(3))
        d=(dx,q32(rng.choice([-1e-4,0,1e-2])),q32(rng.choice([-1e-2,0,1e-4])))
        if d==(0,0,0): continue
        yield hi,lo,d,a,b,c
