"""Cross-check a conservative BVH slab probe on retained-word origin boxes."""
from fractions import Fraction as Q
import json
import math
import os
from pathlib import Path
import random
import struct
import subprocess
from boundary import f32
from continuation import OriginWords

def cases():
    r=random.Random(9265)
    for i in range(5000):
        scale=2.0**r.randint(-21,9)
        base=tuple(r.choice((0.,-32768.,32768.)) for _ in range(3))
        hi=tuple(f32(scale*r.uniform(-2,2)) for _ in base)
        lo=tuple(f32(scale*r.choice((0.,1e-8,-1e-8))) for _ in base)
        rad=tuple(f32(scale*r.choice((0.,1e-11,1e-6,.16))) for _ in base)
        d=tuple(f32(r.choice((-1.,0.,1.))*r.uniform(.1,1)) for _ in base)
        if not any(d): d=(0.,1.,0.)
        t=f32(scale*r.uniform(-4,12))
        center=tuple(v+a+b+z*t for v,a,b,z in zip(base,hi,lo,d))
        if i%4==0:
            center=tuple(m+rad[j]*r.uniform(-1,1) for j,m in enumerate(center))
        if i%4==1:
            center=tuple(m+scale*r.uniform(-1,1) for m in center)
        half=scale*r.choice((0.,1e-8,1e-3,.07))
        lower=tuple(f32(v-half) for v in center)
        upper=tuple(f32(v+half) for v in center)
        yield base,hi,lo,rad,d,lower,upper

    zero=(0.,0.,0.)
    # This point can be reached only with the certified x radius.
    yield zero,zero,zero,(2**-30,0.,0.),(0.,1.,0.),(2**-31,.25,0.),(2**-31,.25,0.)
    yield zero,zero,zero,zero,(0.,1.,0.),(2**-31,.25,0.),(2**-31,.25,0.)
    # Closed exact t=0 leaf and both signs to its boundary.
    for sign in (-1.,1.):
        yield zero,zero,zero,zero,(sign,0.,0.),zero,zero

def oracle(c):
    base,hi,lo,rad,d,lower,upper=c
    o=OriginWords(base,hi,lo,rad)
    near,far=Q(0),None
    # Compute full t intervals only for nonparallel dimensions. This oracle
    # uses exact rational endpoint extrema, not shader rounding or shortcuts.
    for (a,b),dv,l,h in zip(o.enclose(),d,lower,upper):
        if not dv:
            if b<l or a>h: return
            continue
        endpoint=[(Q(x)-y)/Q(dv) for x in (l,h) for y in (a,b)]
        near=max(near,min(endpoint))
        far=max(endpoint) if far is None else min(far,max(endpoint))
    if far is not None and near<=far: return near,far

def pack(c):
    return b''.join(struct.pack('<4f',*v,0) for row in c for v in row)

def native(payload):
    p=subprocess.run([str(Path(__file__).with_name('probe_native')),'main','--slab'],
                     input=payload,capture_output=True,check=True,timeout=12)
    return p.stderr.decode().strip(),p.stdout

def software(payload):
    import wgpu
    adapter=wgpu.gpu.request_adapter_sync(force_fallback_adapter=True)
    inf=dict(adapter.info)
    assert 'llvmpipe' in inf['device'] and inf['backend_type']=='Vulkan',inf
    d=adapter.request_device_sync()
    mod=d.create_shader_module(code=Path(__file__).with_name('enclosed_slab.wgsl').read_text())
    p=d.create_compute_pipeline(layout='auto',compute={'module':mod,'entry_point':'main'})
    count=len(payload)//112
    src=d.create_buffer_with_data(data=payload,usage=wgpu.BufferUsage.STORAGE)
    out=d.create_buffer(size=16*count,usage=wgpu.BufferUsage.STORAGE|wgpu.BufferUsage.COPY_SRC)
    bg=d.create_bind_group(layout=p.get_bind_group_layout(0),entries=[
        {'binding':0,'resource':{'buffer':src}},{'binding':1,'resource':{'buffer':out}}])
    enc=d.create_command_encoder()
    cmd=enc.begin_compute_pass()
    cmd.set_pipeline(p); cmd.set_bind_group(0,bg); cmd.dispatch_workgroups((count+63)//64)
    cmd.end();d.queue.submit([enc.finish()])
    return inf,d.queue.read_buffer(out)

if __name__=='__main__':
    fixtures=list(cases())
    zero=(0.,0.,0.)
    unsupported=[
        (zero,zero,zero,(2**-149,0.,0.),(0.,1.,0.),zero,zero),
        (zero,zero,zero,zero,(2**-149,0.,0.),zero,zero),
        (zero,zero,zero,zero,(2**-85,1.,0.),zero,zero),
        (zero,zero,zero,(-.1,0.,0.),(0.,1.,0.),zero,zero),
        (zero,zero,zero,(float('nan'),0.,0.),(0.,1.,0.),zero,zero),
    ]
    grab=native if os.environ.get('PEN_NATIVE')=='1' else software
    info,data=grab(pack(fixtures+unsupported))
    res=list(struct.iter_unpack('<4f',data))
    assert len(res)==len(fixtures)+len(unsupported)
    assert all(r[0]==2 for r in res[-len(unsupported):]),res[-len(unsupported):]
    assert [r[0] for r in res[len(fixtures)-4:len(fixtures)]]==[1,0,1,1]
    misses=retained=exact_hits=overlap=0
    for c,(m,near,far,_) in zip(fixtures,res):
        exact=oracle(c)
        exact_hits+=bool(exact)
        assert bool(exact)==OriginWords(*c[:4]).may_hit_box(*c[4:])
        assert all(map(math.isfinite,(m,near,far))) and m in (0.,1.)
        if m==0:
            assert exact is None,(c,exact)
            misses+=1
        else:
            assert 0<=near<=far,(c,(near,far))
            if exact is not None: assert Q(near)<=exact[0]<=exact[1]<=Q(far),(c,exact,(near,far))
            else: overlap+=1
            retained+=1
    print(json.dumps(dict(adapter=info,cases=len(fixtures),exact_intervals=exact_hits,
                          certified_misses=misses,retained=retained,conservative_extras=overlap,
                          unfavorable_inputs_deferred=len(unsupported),false_prunes=0),indent=2))
