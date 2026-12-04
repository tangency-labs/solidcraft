"""Compare the native filter against an independent rational oracle on fixed cases."""
from boundary import Ray,Triangle,Unresolved,intersection,f32
from fractions import Fraction as Q
import itertools,random,struct,subprocess,tempfile
from pathlib import Path
src=Path(__file__).parent
rng=random.Random(243)
def q32(v): return f32(v)
def bits(v): return struct.pack('>f',v).hex()
def read64(s): return struct.unpack('>d',bytes.fromhex(s))[0]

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

with tempfile.TemporaryDirectory() as work:
    exe=Path(work)/'filtered'
    subprocess.run(['rustc','--edition=2024','-O',str(src/'filtered_cli.rs'),'-o',str(exe)],check=True)
    cases=list(generate())
    buf='\n'.join(' '.join(bits(v) for v in itertools.chain.from_iterable(c)) for c in cases)+'\n'
    out=subprocess.run([exe],input=buf,capture_output=True,text=True,check=True).stdout.splitlines()
    assert len(out)==len(cases)
    hits=misses=deferred=0
    for (hi,lo,d,a,b,c),reply in zip(cases,out):
        r=Ray.from_words(hi,lo,d);tri=Triangle(1,1,'dielectric',(a,b,c))
        if reply=='exact':
            deferred+=1
            continue
        try: q=intersection(r,tri)
        except Unresolved: raise AssertionError('filter did not defer exact coplanarity')
        if reply=='miss':
            assert q is None,(hi,lo,d,tri,q)
            misses+=1
            continue
        h,enter,l,u=reply.split()
        assert h=='hit' and q is not None
        assert Q(read64(l))<=q.t<=Q(read64(u)),(hi,lo,d,tri,reply,q)
        assert bool(int(enter))==q.entry
        hits+=1
    assert min(hits,misses,deferred)>50
    print(f'{len(cases)} deterministic cases: {hits} certified hits, {misses} certified misses, {deferred} safely deferred; 0 contradictory decisions')
