import os,struct,time,json
from pathlib import Path
from fractions import Fraction as Q
import subprocess, ast, re
from boundary import Ray,Triangle,Unresolved,intersection,f32
from cases import generate

def pack(cases):
    return b''.join(struct.pack('<4f',*v,0) for c in cases for v in c)
def run(cases,entry='main'):
    p=subprocess.run([str(Path(__file__).with_name('probe_native')),entry],input=pack(cases),capture_output=True,check=True,timeout=12)
    text=p.stderr.decode(errors='replace')
    info=next(x for x in text.splitlines() if x.startswith('PENUMBRA_PROBE_ADAPTER '))
    result=list(struct.iter_unpack('<4f',p.stdout))
    assert len(result)==len(cases)//(1 if entry=='main' else 2)
    return info,result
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
