"""Cross-check f64 interval anchor output against exact rational hits."""
import json, random, struct, subprocess
from fractions import Fraction as Q
from pathlib import Path
from boundary import Ray,Triangle,intersection,f32
from continuation import OriginWords
from cases import generate

def encode(v): return struct.unpack('<I',struct.pack('<f',v))[0]
def decode(w): return struct.unpack('<f',struct.pack('<I',int(w)))[0]

def construct(cases):
    packed=''.join(' '.join(str(encode(x)) for part in c for x in part)+'\n' for c in cases)
    run=subprocess.run([str(Path(__file__).with_name('anchor_f64_cli'))],input=packed,
                       text=True,capture_output=True,check=True)
    parsed=[]
    for line in run.stdout.splitlines():
        if line=='-': parsed.append(None); continue
        vals=line.split()
        assert len(vals)==13
        value=list(map(decode,vals[1:]))
        w=OriginWords(*(tuple(value[j:j+3]) for j in (0,3,6,9)))
        parsed.append((bool(int(vals[0])),w))
    assert len(parsed)==len(cases)
    return parsed

def verify(cases):
    count=0; low_words=0; radii=[]
    checked=construct(cases)
    for (hi,lo,d,a,b,c),item in zip(cases,checked):
        if item is None: continue
        orientation,w=item
        r=Ray.from_words(hi,lo,d)
        truth=intersection(r,Triangle(1,1,'opaque',(a,b,c)))
        assert truth and all(truth.barycentric) and truth.t>0
        assert orientation==truth.entry
        assert tuple(w.base)==a
        for (lower,upper),value in zip(w.enclose(),r.at(truth.t)):
            assert lower<=value<=upper,(value,(lower,upper))
        count+=1
        low_words+=any(w.lo)
        radii.extend(w.radius)
    assert count>150
    return dict(cases=len(cases),certified=count,deferred=len(cases)-count,with_nonzero_low_word=low_words,
                largest_radius=max(radii),contradictions=0)

def additional():
    rng=random.Random(381)
    for i in range(1100):
        s=rng.choice((-32768.,-100.,0.,500.,32768.))
        x=f32(s+1.)
        a,b,c=(x,s,s),(x,s,s+2),(x,s+2,s)
        a,b,c=(a,b,c) if i%2 else (a,c,b)
        target=(x,s+rng.uniform(.25,.65),s+rng.uniform(.25,.65))
        d=(f32(rng.choice((1.,-1.))*2.0**rng.randint(-27,0)),f32(rng.uniform(-.35,.35)),f32(rng.uniform(-.35,.35)))
        t=2.0**rng.randint(-7,14)
        o=tuple(Q(f)-Q(t)*Q(v) for f,v in zip(target,d))
        hi=tuple(map(f32,o))
        lo=tuple(f32(val-Q(h)) for val,h in zip(o,hi))
        yield hi,lo,d,a,b,c
    for i in range(600):
        # Oblique, shifted, scaled triangles with off-axis constructed truth.
        s=rng.choice((-40000.,-500.,0.,500.,40000.))
        e=2.**rng.randint(-5,5)
        p0=(s,s,s)
        p1=tuple(f32(s+e*v) for v in (rng.uniform(.4,.8),1.,rng.uniform(.1,.3)))
        p2=tuple(f32(s+e*v) for v in (1.,rng.uniform(.3,.5),rng.uniform(.3,.7)))
        d=tuple(f32(rng.uniform(-1.,1.)) for _ in range(3))
        t=Q(2)**rng.randint(-5,12)
        u=Q(rng.randrange(1,63),128);v=Q(rng.randrange(1,63),128)
        point=tuple((1-u-v)*Q(a)+u*Q(b)+v*Q(c) for a,b,c in zip(p0,p1,p2))
        o=tuple(x-t*Q(y) for x,y in zip(point,d))
        hi=tuple(map(f32,o))
        lo=tuple(f32(val-Q(h)) for val,h in zip(o,hi))
        yield hi,lo,d,p0,p1,p2
    for coord in [0.,1.]:
        # An exact edge ray and a parallel ray must not be manufactured into anchors.
        yield (-1.,0.,0.5),(0.,0.,0.),(1.,0.,0.),(coord,0.,0.),(coord,0.,2.),(coord,2.,0.)
        yield (coord-.5,.25,.5),(0.,0.,0.),(0.,1.,0.),(coord,0.,0.),(coord,0.,2.),(coord,2.,0.)

if __name__=='__main__':
    cases=list(generate())+list(additional())
    assert construct(cases[-4:])==[None]*4
    print(json.dumps(verify(cases),indent=2))
