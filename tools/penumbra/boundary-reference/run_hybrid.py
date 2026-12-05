"""Hybrid candidate pipeline controls driven by a real Vulkan predicate."""
from fractions import Fraction as Q
import json,os
from boundary import Ray,Triangle,Unresolved,classify,intersection
from continuation import Continuation
from hybrid_trace import trace
from run_anchor import native,software
from test_boundary import plane

def expect_refusal(fn,expected):
    try: fn()
    except Unresolved as e: assert expected in str(e),e
    else: raise AssertionError('unsafe condition accepted: '+expected)

def run(gpu):
    rev='synthetic-analytic-bvh-r1'
    source=plane(0,id=11,owner=5,kind='opaque',entry=False)
    entry=plane(Q(1,2**36),id=21,owner=6)
    exit=plane(Q(3,8),id=22,owner=6,entry=False)
    r=Ray((Q(1,8),Q(1,4),Q(1,3)),(-1,0,0))
    e=classify(r,[intersection(r,source)])
    co=Continuation.from_hit(r,e,(1,0,0),'reflect',rev)
    # A conductor launches toward a real dielectric face only ~2^-36
    # units away. This synthetic reflection anchor is exactly x=0.
    ts=[source,entry,exit]
    for i in range(90):
        x,y=i+1.,i+9.
        ts.append(Triangle(100+i,100+i,'opaque',((x,y,0),(x,y,2),(x,y+1,0))))
    cases=[]
    for group in (ts,ts[::-1]):
        first,stats=trace(co,group,rev,gpu)
        assert first.kind=='glass-entry' and first.hits[0].t==Q(1,2**36)
        assert stats['submitted']>0 and stats['submitted']<8
        secondary=Continuation.from_hit(co.ray,first,(1,0,0),'transmit',rev)
        last,stats2=trace(secondary,group,rev,gpu)
        assert last.kind=='glass-exit' and last.hits[0].triangle.primitive==22
        cases.append(dict(primary=stats,secondary=stats2))
    expect_refusal(lambda:trace(co,ts,rev+'-stale',gpu),'stale')
    expect_refusal(lambda:trace(co,ts[1:],rev,gpu),'no longer exists')
    expect_refusal(lambda:trace(co,ts,rev,gpu,capacity=0),'overflow')
    foreign=plane(0,id=23,owner=999,kind='opaque',entry=False)
    expect_refusal(lambda:trace(co,ts+[foreign],rev,gpu),'unconsumed')
    # Non-representable triangle lies before the rounded-up f32 neighbor.
    # It reaches exact replay rather than being admitted as a rounded hit.
    t=plane(Q(1,10**18),id=24,owner=666,kind='opaque')
    result,stats=trace(co,ts+[t],rev,gpu)
    assert result.hits[0].triangle.primitive==24
    assert result.hits[0].t==Q(1,10**18)
    return dict(passes=cases,malformed_or_ambiguous_refusals=4,unrounded_distinct_surface=True)

if __name__=='__main__':
    gpu=native if os.environ.get('PEN_NATIVE')=='1' else software
    print(json.dumps(run(gpu),indent=2))
