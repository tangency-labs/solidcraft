import os,struct,time,json
from pathlib import Path
from fractions import Fraction as Q
import wgpu
from boundary import Ray,Triangle,Unresolved,intersection,f32
from cases import generate

def pack(cases):
    return b''.join(struct.pack('<4f',*v,0) for c in cases for v in c)
def run(cases,entry="main"):
    a=wgpu.gpu.request_adapter_sync()
    assert a.info['backend_type']=='Vulkan',a.info
    if os.environ.get('PEN_TEST_REQUIRE_SOFTWARE')=='1': assert a.info['adapter_type']=='CPU',a.info
    info=dict(a.info)
    d=a.request_device_sync()
    module=d.create_shader_module(code=Path(__file__).with_name('filtered_probe.wgsl').read_text())
    pipeline=d.create_compute_pipeline(layout='auto',compute={'module':module,'entry_point':entry})
    count=len(cases) if entry=='main' else len(cases)//2
    out=d.create_buffer(size=16*count,usage=wgpu.BufferUsage.STORAGE|wgpu.BufferUsage.COPY_SRC)
    inp=d.create_buffer_with_data(data=pack(cases),usage=wgpu.BufferUsage.STORAGE)
    b=d.create_bind_group(layout=pipeline.get_bind_group_layout(0),entries=[
      {'binding':0,'resource':{'buffer':inp}}, {'binding':1,'resource':{'buffer':out}},
    ])
    cb=d.create_command_encoder()
    p=cb.begin_compute_pass()
    p.set_pipeline(pipeline); p.set_bind_group(0,b); p.dispatch_workgroups((count+63)//64); p.end()
    d.queue.submit([cb.finish()])
    return info,list(struct.iter_unpack('<4f',d.queue.read_buffer(out)))
def check(cases,results):
    hits=misses=deferred=0
    for (hi,lo,d,a,b,c),(mode,enter,l,u) in zip(cases,results):
        if mode==2:
            deferred+=1
            continue
        r=Ray.from_words(hi,lo,d);tri=Triangle(1,1,'dielectric',(a,b,c))
        try: q=intersection(r,tri)
        except Unresolved: raise AssertionError('GPU filter did not defer exact coplanarity')
        if mode==0:
            assert q is None,(hi,lo,d,tri,q)
            misses+=1
            continue
        assert mode==1 and q is not None
        assert Q(l)<=q.t<=Q(u),(hi,lo,d,tri,(mode,enter,l,u),q)
        assert bool(enter)==q.entry
        hits+=1
    assert min(hits,misses,deferred)>50
    return dict(cases=len(cases),certified_hit=hits,certified_miss=misses,deferred=deferred,contradictions=0)

def pair_cases():
    cases=[]
    expected=[]
    for shift in (-32768,-256,0,9,32768):
        for dist in (0.25,1.0,16.0,4096.0,16384.0):
            for exponent in range(-23,6):
                a=f32(shift+1)
                b=f32(shift+1+2**exponent)
                direction=(1.,0.,0.)
                hi=(f32(shift-dist),f32(.25),f32(.5))
                l=lambda x:(hi,(0.,0.,0.),direction,(x,0.,0.),(x,0.,2.),(x,2.,0.))
                cases.extend((l(a),l(b),l(b),l(a)))
                expected.extend((1 if a<b else 3,2 if a<b else 3))
    return cases,expected

def check_pairs():
    c,e=pair_cases()
    a,got=run(c,'order_pairs')
    assert len(got)==len(e)
    decisions=sum(r[0]!=3 for r in got)
    assert 20<decisions<len(e)-20
    assert all(r[0] in (3,x) for r,x in zip(got,e))
    return dict(pairs=len(e),ordered=decisions,deferred=len(e)-decisions,contradictions=0)

if __name__=='__main__':
    cases=list(generate())
    a,res=run(cases)
    assert len(cases)==len(res)
    result={'adapter':a,**check(cases,res),'pair_order':check_pairs()}
    print(json.dumps(result,indent=2))
