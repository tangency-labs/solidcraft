"""Exercise the Vulkan packet against scalar certificates and an exact oracle."""
import json
import random
import struct
import subprocess
import sys
from fractions import Fraction as Q
from pathlib import Path

from boundary import Ray, Triangle, Unresolved, f32, intersection
from candidate_queue import Bound, decide

PROBE = Path(sys.argv[1] if len(sys.argv)>1 else Path(__file__).with_name('probe_native')).resolve()


def dispatch(entry, payload):
    p = subprocess.run([str(PROBE), entry, '--anchor'], input=payload,
                       capture_output=True, check=True, timeout=30)
    info = next(line for line in p.stderr.decode().splitlines()
                if line.startswith('PENUMBRA_PROBE_ADAPTER '))
    return info, list(struct.iter_unpack('<4f', p.stdout))


def encode(lane, active=0, header=0):
    return b''.join(struct.pack('<3fI', *v, [active, header, 0, 0, 0, 0, 0, 0][i])
                    for i, v in enumerate(lane))


def tri(x, y, z, width=4):
    return ((x,y,z),(x,y,z+width),(x,y+width,z))


def pack(t=0, depths=None):
    rng = random.Random(0x50454E + t)
    depths = depths or [rng.choice([0, 2**-23, .125, .5, 1, 1+2**-22, 4, 16]) for _ in range(8)]
    x = rng.choice([-256, -1, 0, 32, 512])
    base = (float(x), 0., 0.)
    near = rng.choice([.03125, .25, 1.])
    hi = (-near, .25, .5)
    lo = (rng.choice([0., 2.**-23, -2.**-24]), 0., 0.)
    rho = (rng.choice([0., 2.**-22, 2.**-18]), 0., 0.)
    d = (1., 0., 0.)
    lanes = [(base,hi,lo,rho,d,*tri(f32(x+dd),float(rng.choice([0,0,0,3])),0.))
             for dd in depths]
    return (lanes, rng.randrange(256), rng.randrange(9), True, False)


def special(depths, mask=255, capacity=8, complete=True, corrupt=False):
    lanes = [((0.,0.,0.),(0.,0.,0.),(0.,0.,0.),(0.,0.,0.),(1.,0.,0.),
              *tri(float(dd),-1.,-1.)) for dd in depths]
    if corrupt:
        v = list(lanes[1]); v[4] = (1.,.125,0.); lanes[1] = tuple(v)
    return lanes, mask, capacity, complete, corrupt


def angled(k):
    rng = random.Random(62026+k)
    def map_point(v):
        x,y,z = v
        return (x + .25*y, y - .125*z, z + .5*x)
    lanes, mask, cap, complete, corrupt = pack(k)
    output = []
    for base,hi,lo,rho,d,a,b,c in lanes:
        aa,bb,cc = map(lambda v: tuple(map(f32,map_point(v))), (a,b,c))
        if rng.randrange(2): bb,cc=cc,bb
        # The transformed enclosing box must cover the transformed radius.
        radius = (rho[0]+.25*rho[1], rho[1]+.125*rho[2], rho[2]+.5*rho[0])
        output.append((*map(map_point,(base,hi,lo)),radius,map_point(d),aa,bb,cc))
    return output,mask,cap,complete,corrupt


def test():
    groups = [pack(t) for t in range(1200)] + [angled(k) for k in range(36)]
    groups += [
        special([1,2,3,4,5,6,7,8]),
        special([1,2,3,4,5,6,7,8][::-1]),
        special([1]*8), special([1]*8,capacity=7),
        special([1,2,3,4,5,6,7,8],capacity=0),
        special([0,1,2,3,4,5,6,7]), # exact zero must not be discarded
        special([1]*8,mask=0), special([1]*8,mask=0,complete=False),
        special([1]*8,corrupt=True), special([-1]*8),
        special([1]*8,mask=256), special([1]*8,capacity=9),
    ]
    ad, scalar = dispatch('main', b''.join(encode(l) for p,*_ in groups for l in p))
    ad2, reduced = dispatch('select_packet',
                            b''.join(encode(l, active if i==0 else 0,
                                            cap+(256 if complete else 0) if i==0 else 0)
                                     for p,active,cap,complete,_ in groups for i,l in enumerate(p)))
    assert ad==ad2 and len(scalar)==len(groups)*8 and len(reduced)==len(groups)
    histogram = dict.fromkeys(('miss','fast','refine','overflow','invalid'),0)
    for k, ((lanes, active, cap, complete, corrupt), (mode, mask, slot, count)) in enumerate(zip(groups,reduced)):
        if corrupt or active>255 or cap>8:
            assert (mode,mask,slot,count)==(4,0,-1,0); histogram['invalid']+=1; continue
        if not complete:
            assert (mode,mask,slot,count)==(3,0,-1,0); histogram['overflow']+=1; continue
        bounds=[]; exact=[]; unresolved=False
        for i, (base,hi,lo,rho,d,a,b,c) in enumerate(lanes):
            if not active&(1<<i): continue
            tag, entry, l, u = scalar[8*k+i]
            kind = ('miss','hit','defer')[int(tag)]
            bounds.append(Bound(i,kind,l,u,bool(entry)) if kind=='hit' else Bound(i,kind))
            ray=Ray(tuple(Q(b0)+Q(h)+Q(l0) for b0,h,l0 in zip(base,hi,lo)),tuple(map(Q,d)))
            try:
                h=intersection(ray,Triangle(i,i+1,'dielectric',(a,b,c)))
            except Unresolved:
                h=None; unresolved=True
            if h is not None: exact.append((h.t,i))
        exp=decide(bounds,cap)
        histogram[exp.status]+=1
        e={'miss':0,'fast':1,'refine':2,'overflow':3}[exp.status]
        assert mode==e and mask==sum(1<<i for i in exp.candidates),(k,exp,(mode,mask,slot,count))
        assert slot==(exp.candidates[0] if exp.status=='fast' else -1)
        if exp.status!='overflow': assert count==len(exp.candidates)
        if exp.status=='fast':
            assert not unresolved and exact
            best=min(t for t,_ in exact)
            assert [i for t,i in exact if t==best]==[int(slot)],(k,exp,exact)
        if exp.status=='miss': assert not unresolved and not exact
    assert min(histogram.values())>0
    print(json.dumps(dict(adapter=ad,packets=len(groups),**histogram,contradictions=0),indent=2))


if __name__=='__main__':
    test()
