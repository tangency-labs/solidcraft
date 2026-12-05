"""Exact rational corner/center conformance for an enclosed-origin GPU predicate."""
from fractions import Fraction as Q
from itertools import product
import json, os, random, struct, subprocess
from pathlib import Path
from boundary import Ray,Triangle,intersection,f32
from continuation import OriginWords

def data():
    rng=random.Random(631)
    for i in range(2600):
        s=rng.choice((-32768.,-9.,0.,500.,32768.))
        x=f32(s+1.)
        a,b,c=(x,s,s),(x,s,s+2),(x,s+2,s)
        if i%2: b,c=c,b
        q=lambda v:f32(v)
        base=(s,s,s)
        hi=(q(rng.choice((0.,.999,1.,1.001,2.))),q(rng.uniform(-.2,.9)),q(rng.uniform(-.2,.9)))
        lo=tuple(q(rng.choice((-2**-31,0.,2**-31))) for _ in range(3))
        rad=tuple(q(rng.choice((0.,2**-35,2**-21,.015))) for _ in range(3))
        d=(q(rng.choice((-1.,-.1,-2**-20,2**-20,.1,1.))),q(rng.uniform(-.1,.1)),q(rng.uniform(-.1,.1)))
        yield base,hi,lo,rad,d,a,b,c
    z=(0.,0.,0.)
    a,b,c=(1.,0.,0.),(1.,0.,2.),(1.,2.,0.)
    # A legitimate strictly positive event survives; enclosure crossing its
    # zero is a refinement, not a miss or an epsilon-erased interface.
    yield (1.,0.,0.),(-2**-16,.25,.25),z,(2**-18,0.,0.),(1.,0.,0.),a,b,c
    yield (1.,0.,0.),(-2**-16,.25,.25),z,(2**-15,0.,0.),(1.,0.,0.),a,b,c

def native(payload):
    p=subprocess.run([str(Path(__file__).with_name('probe_native')),'main','--anchor'],input=payload,
                     capture_output=True,check=True,timeout=12)
    return p.stderr.decode().strip(),p.stdout

def software(payload):
    import wgpu
    adapter=wgpu.gpu.request_adapter_sync(force_fallback_adapter=True)
    inf=dict(adapter.info)
    assert 'llvmpipe' in inf['device'] and inf['backend_type']=='Vulkan',inf
    d=adapter.request_device_sync()
    mod=d.create_shader_module(code=Path(__file__).with_name('enclosed_triangle.wgsl').read_text())
    p=d.create_compute_pipeline(layout='auto',compute={'module':mod,'entry_point':'main'})
    count=len(payload)//128
    src=d.create_buffer_with_data(data=payload,usage=wgpu.BufferUsage.STORAGE)
    out=d.create_buffer(size=16*count,usage=wgpu.BufferUsage.STORAGE|wgpu.BufferUsage.COPY_SRC)
    bg=d.create_bind_group(layout=p.get_bind_group_layout(0),entries=[
        {'binding':0,'resource':{'buffer':src}},{'binding':1,'resource':{'buffer':out}}])
    enc=d.create_command_encoder()
    cmd=enc.begin_compute_pass()
    cmd.set_pipeline(p); cmd.set_bind_group(0,bg); cmd.dispatch_workgroups((count+63)//64)
    cmd.end();d.queue.submit([enc.finish()])
    return inf,d.queue.read_buffer(out)

def check(grab,items):
    payload=b''.join(struct.pack('<4f',*v,0) for row in items for v in row)
    info,raw=grab(payload)
    got=list(struct.iter_unpack('<4f',raw))
    assert len(got)==len(items)
    assert got[-2][0]==1 and got[-1][0]==2,got[-2:]
    counts=[0,0,0]; checked=0
    for (base,hi,lo,rad,d,a,b,c),(mode,o,d0,d1) in zip(items,got):
        counts[int(mode)]+=1
        if mode==2: continue
        origin=OriginWords(base,hi,lo,rad)
        box=origin.enclose()
        vertices=set(product(*box))
        vertices.add(tuple((a+b)/Q(2) for a,b in box))
        triangle=Triangle(1,1,'dielectric',(a,b,c))
        for p in vertices:
            hit=intersection(Ray(p,d),triangle)
            checked+=1
            if mode==0: assert hit is None,(p,triangle,hit)
            else:
                assert mode==1 and hit and o==bool(hit.entry)
                assert Q(d0)<=hit.t<=Q(d1),(p,triangle,hit,(d0,d1))
    return dict(adapter=info,cases=len(got),certified_miss=counts[0],certified_hit=counts[1],
                deferred=counts[2],rational_corner_center_checks=checked,contradictions=0)

if __name__=='__main__':
    grab=native if os.environ.get('PEN_NATIVE')=='1' else software
    print(json.dumps(check(grab,list(data())),indent=2))
