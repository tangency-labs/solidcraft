"""Software Vulkan and exact rational cross-check for the integer probe."""
import json, os, random, struct, subprocess
from pathlib import Path
from run_native_probe import pair_cases, pack
from cases import generate
from boundary import Ray,Triangle,intersection,f32

def sw_runner():
    import wgpu
    adapter=wgpu.gpu.request_adapter_sync(force_fallback_adapter=True)
    info=dict(adapter.info)
    assert 'llvmpipe' in info['device'] and info['backend_type']=='Vulkan',info
    d=adapter.request_device_sync()
    mod=d.create_shader_module(code=Path(__file__).with_name('exact_probe.wgsl').read_text())
    def run(cases,entry='main'):
        p=d.create_compute_pipeline(layout='auto',compute={'module':mod,'entry_point':entry})
        count=len(cases)//(1 if entry=='main' else 2)
        source=d.create_buffer_with_data(data=pack(cases),usage=wgpu.BufferUsage.STORAGE)
        out=d.create_buffer(size=16*count,usage=wgpu.BufferUsage.STORAGE|wgpu.BufferUsage.COPY_SRC)
        bg=d.create_bind_group(layout=p.get_bind_group_layout(0), entries=[{'binding':i,'resource':{'buffer':b}} for i,b in enumerate((source,out))])
        enc=d.create_command_encoder()
        command=enc.begin_compute_pass()
        command.set_pipeline(p); command.set_bind_group(0,bg); command.dispatch_workgroups((count+7)//8)
        command.end(); d.queue.submit([enc.finish()])
        return list(struct.iter_unpack('<4f',d.queue.read_buffer(out)))
    return info,run

def check(run,cases=None):
    if cases is None: cases=list(generate())
    states=[0,0,0]
    got=run(cases)
    assert len(got)==len(cases)
    for (h,l,d,a,b,c),(mode,entry,_,_) in zip(cases,got):
        mode=int(mode)
        states[mode]+=1
        if mode==2: continue
        r=Ray.from_words(h,l,d)
        truth=intersection(r,Triangle(1,1,'dielectric',(a,b,c)))
        if mode==1: assert truth and truth.entry==bool(entry)
        else: assert truth is None
    assert min(states)>0,states
    return dict(cases=len(cases),certified_miss=states[0],certified_hit=states[1],deferred=states[2],contradictions=0)

def check_pairs(run):
    c,e=pair_cases()
    got=run(c,'order_pairs')
    assert len(got)==len(e)
    assert all(r[0]==x for r,x in zip(got,e)),[(i,r,x) for i,(r,x) in enumerate(zip(got,e)) if r[0]!=x][:6]
    return dict(pairs=len(e),ordered=sum(r[0]!=3 for r in got),deferred=e.count(3),contradictions=0)

def native_runner():
    exe=str(Path(__file__).with_name('probe_native'))
    adapter=[]
    def run(cases,entry='main'):
        p=subprocess.run([exe,entry,'--exact'],input=pack(cases),capture_output=True,check=True,timeout=120)
        who=next(x for x in p.stderr.decode(errors='replace').splitlines() if x.startswith('PENUMBRA_PROBE_ADAPTER '))
        if adapter: assert adapter[0]==who
        else: adapter.append(who)
        return list(struct.iter_unpack('<4f',p.stdout))
    return adapter,run

def angled_pairs(run):
    rng=random.Random(479)
    cases=[]; expected=[]
    # Different plane/handedness, oblique rays, high translations, and
    # pair separations that approach or cross the binary32 travel ULP.
    for i in range(600):
        scale=2.0**rng.randint(-5,5)
        offset=rng.choice((-20000.,-500.,0.,500.,20000.))
        x,y,z=(offset+rng.uniform(-2,2) for _ in range(3))
        center=(x,y,z)
        d=tuple(f32(j) for j in (rng.choice((-1.,1.)),rng.uniform(-.3,.3),rng.uniform(-.3,.3)))
        u=(rng.uniform(-.5,.5)*scale,scale,0.)
        v=(rng.uniform(-.5,.5)*scale,0.,scale)
        p=[tuple(f32(a+b) for a,b in zip(center,q)) for q in (
            tuple(-(a+b)/3 for a,b in zip(u,v)),
            tuple((2*a-b)/3 for a,b in zip(u,v)),
            tuple((2*b-a)/3 for a,b in zip(u,v)))]
        t=rng.choice((2.,16.,256.,2048.,8192.))
        origin=tuple(a-t*b for a,b in zip(center,d))
        words=tuple(map(f32,origin))
        low=tuple(f32(a-b) for a,b in zip(origin,words))
        shift=2.0**rng.randint(-23,-2)
        q=[(f32(a+shift),b,c) for a,b,c in p]
        if i%2: q[1],q[2]=q[2],q[1]
        r=Ray.from_words(words,low,d)
        hp=intersection(r,Triangle(1,1,'opaque',tuple(p)))
        hq=intersection(r,Triangle(2,2,'opaque',tuple(q)))
        if not (hp and hq and all(hp.barycentric) and all(hq.barycentric)): continue
        a=(words,low,d,*p); b=(words,low,d,*q)
        cases.extend([a,b,b,a])
        decision=1 if hp.t<hq.t else 2 if hp.t>hq.t else 3
        expected.extend([decision,3-decision if decision!=3 else 3])
    got=run(cases,'order_pairs')
    assert len(got)==len(expected) and len(got)>100
    assert all(r[0]==x and r[1]==r[2]==1 for r,x in zip(got,expected))
    return dict(oblique_pairs=len(expected),ordered=sum(r[0]!=3 for r in got),deferred=expected.count(3),contradictions=0)

def extra(run):
    fixtures=[]
    # Absolute scales spanning normalized/subnormal retainable words, including
    # a non-vanishing low origin word much smaller than the high coordinate.
    for e in (-140,-126,-100,-50,-10,0,50,100,124):
        s=2.0**e
        a=(s,0.,0.);b=(s,0.,s);c=(s,s,0.)
        case=((0.,s/4,s/4),(0.,0.,0.),(1.,0.,0.),a,b,c)
        fixtures.extend([case,(*case[:3],a,c,b)])
    # Non-finite input must defer; it cannot be ignored even when multiplied by zero.
    fixtures.append(((0.,.25,.25),(float('nan'),0.,0.),(1.,0.,0.),(1.,0.,0.),(1.,0.,1.),(1.,1.,0.)))
    got=run(fixtures)
    assert len(got)==len(fixtures)
    assert [(r[0],r[1]) for r in got]==[(1.,1.),(1.,0.)]*9+[(2.,0.)],got
    return dict(extreme_inputs=len(fixtures),contradictions=0)

if __name__=='__main__':
    a,run=native_runner() if os.environ.get('PEN_NATIVE')=='1' else sw_runner()
    if a: print(json.dumps(a),flush=True)
    print(json.dumps(check(run)),flush=True)
    print(json.dumps(check_pairs(run)),flush=True)
    print(json.dumps(extra(run)),flush=True)
    print(json.dumps(angled_pairs(run)),flush=True)
    if a: print(json.dumps(a),flush=True)
