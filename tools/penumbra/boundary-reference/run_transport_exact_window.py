"""Compare exact WGSL half-open travel windows with retained binary32 rationals."""
import math
import os
from fractions import Fraction as Q
import struct
import subprocess
import sys

from boundary import Ray, Triangle, f32, intersection


def encode(hi, lo, d, vertices, end):
    return struct.pack("<24f", *hi, end, *lo, 0., *d, 0.,
                       *[x for point in vertices for x in (*point, 0.)])


def expected(hi, lo, d, vertices, end):
    if not math.isfinite(end) or not end > 0.:
        return (2, 0, 0, 0)
    ray=Ray.from_words(hi,lo,d)
    hit=intersection(ray,Triangle(0,1,"opaque",vertices))
    if hit is None:
        return (0, 0, 0, 0)
    if not hit.t or not all(hit.barycentric):
        return (2, 0, 0, 0)
    if hit.t>=Q(end):
        return (3, 0, int(hit.t==Q(end)), 0)
    return (1, int(hit.entry), 0, 0)


def cases():
    for k in range(12,75,3):
        t=f32(2.**-k)
        for offset in (-32768.,-.25,0.,64.,16384.):
            a,b,c=((offset,0.,0.),(offset,0.,2.),(offset,2.,0.))
            for vertices in ((a,b,c),(a,c,b)):
                for end in (f32(t*(1.-2.**-20)), t, f32(t*(1.+2.**-20))):
                    yield ((offset,.25,.25),(-t,0.,0.),(1.,0.,0.),vertices,end)
    vertices=((0.,0.,0.),(0.,0.,2.),(0.,2.,0.))
    for end in (math.inf,math.nan,0.,-.25):
        yield ((-.125,.25,.25),(0.,0.,0.),(1.,0.,0.),vertices,end)
    yield ((-1.,-.25,.25),(0.,0.,0.),(1.,0.,0.),vertices,2.)
    yield ((-1.,0.,.25),(0.,0.,0.),(1.,0.,0.),vertices,2.)
    yield ((0.,.25,.25),(0.,0.,0.),(1.,0.,0.),vertices,2.)


def main():
    data=list(cases())
    run=subprocess.run([sys.argv[1],"main","--exact-window"],
                       input=b"".join(encode(*r) for r in data),
                       capture_output=True, check=True, timeout=95,env=os.environ)
    observed=list(struct.iter_unpack("<4f",run.stdout))
    assert len(observed)==len(data)
    for i,(r,o) in enumerate(zip(data,observed)):
        e=expected(*r)
        assert e==o,(i,r,e,o)
    print(f"{len(data)} exact window cases, zero contradictions")


if __name__=="__main__":
    main()
