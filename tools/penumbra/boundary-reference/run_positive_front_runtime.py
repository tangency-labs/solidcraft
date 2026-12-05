"""Exercise the existing enclosed-triangle WGSL + independent exact CPU retry.

Usage: python3 run_positive_front_runtime.py /path/to/probe_native
"""
from collections import Counter
from dataclasses import replace
from fractions import Fraction as Q
import json
import random
import sys
import unittest

from boundary import Ray,Triangle,Unresolved,intersection,sub
from closed_carrier_path import Carrier,Scene
from continuation import OriginWords
from positive_front_runtime import Capture,Packet,route,software_packets
from precision_replay_gate import SampleKey

SHIFTS=((0,0,0),(4096,-32768,32),(-16384,16384,-512),(256,512,8192))
DIRECTIONS=((1,0,0),(1,Q(1,8),Q(-1,32)),(1,Q(-1,16),Q(1,64)))
TINY=Q(1,2**38)


def map_vector(k,u):
    x,y,z=u
    return ((x,y,z),(x+y/4,y-z/8,z+x/2),(z+x/2,x,y-z/8),(y+x/8,z+y/4,x))[k]


def map_point(k,u):
    return tuple(a+b for a,b in zip(map_vector(k,tuple(map(Q,u))),SHIFTS[k],strict=True))


def cube(k,owner,start,end):
    rows=[]
    lower=(start,0,0)
    upper=(end,1,1)
    for axis in range(3):
        i,j=(axis+1)%3,(axis+2)%3
        for plus in (False,True):
            corners=[]
            for u,v in ((0,0),(1,0),(1,1),(0,1)):
                p=[0]*3
                p[axis]=(upper if plus else lower)[axis]
                p[i]=(upper if u else lower)[i]
                p[j]=(upper if v else lower)[j]
                corners.append(map_point(k,p))
            a,b,c,d=corners
            faces=((a,b,c),(a,c,d))
            if not plus:
                faces=tuple(f[::-1] for f in faces)
            for verts in faces:
                rows.append(Triangle(owner*100+len(rows),owner,"opaque",verts))
    return Carrier(owner,rows)


def make_capture(scene,ray,i,*,base=None,previous=None,end=None):
    if base is None:
        base=scene.carriers[0].facets[0].vertices[0]
    return Capture(scene,ray,OriginWords.from_point(base,ray.origin),
                   SampleKey("closed carrier frame",i,0,3,7),previous,end)


def scenes():
    return tuple(Scene(f"closed carrier transform {k}",(cube(k,1,0,1),cube(k,2,2,3)))
                 for k in range(len(SHIFTS)))


def inventory():
    rng=random.Random(65279)
    count=0
    for k,scene in enumerate(scenes()):
        specs=[]
        for i in range(52):
            z=Q(rng.randrange(1,63),64)
            # Rays through a front diagonal, on both near sides, plus
            # easy interiors. No witness triangle ID selects the family.
            diagonal=(-TINY,Q(0),TINY,Q(1,512))[i%4]
            t=(TINY,TINY*64,Q(1,2**16),Q(1,3),Q(3,2))[i%5]
            y=z+diagonal
            specs.append((y,z,t,DIRECTIONS[i%3],"edge" if not diagonal else "near" if abs(diagonal)==TINY else "ordinary"))
        specs.extend(((Q(3,2),Q(1,7),Q(2),(1,0,0),"exterior"),
                      (Q(-1,4),Q(2,7),Q(1),(1,0,0),"exterior"),
                      (Q(2),Q(2),Q(4),(1,Q(1,8),Q(1,16)),"exterior"),
                      (Q(0),Q(3,8),Q(1),(1,1,0),"corner")))
        for i,(y,z,t,d,group) in enumerate(specs):
            d=tuple(map(Q,d))
            w=map_vector(k,d)
            p=map_point(k,(0,y,z))
            ray=Ray(sub(p,tuple(t*x for x in w)),w)
            yield group,make_capture(scene,ray,count)
            count+=1
            if i%7==0:
                yield group,make_capture(Scene(scene.revision,scene.carriers[::-1]),ray,count,
                                         base=scene.carriers[0].facets[0].vertices[0])
                count+=1
        # The same truly short front ray on either side of the upper bound.
        # The shader sees identical leaf geometry, but the routing receipt
        # and expected transport decision must change with the segment.
        dt=TINY/64
        p=map_point(k,(0,Q(2,7),Q(1,5)))
        w=map_vector(k,tuple(map(Q,DIRECTIONS[1])))
        ray=Ray(sub(p,tuple(TINY*x for x in w)),w)
        for family,end in (("end-before",TINY-dt),("end-equal",TINY),("end-after",TINY+dt)):
            yield family,make_capture(scene,ray,count,end=end)
            count+=1


def oracle(capture):
    try:
        hit=capture.scene.first(capture.ray,capture.previous)
    except Unresolved:
        return None,None,False
    if hit is None:
        return None,None,True
    k=next(i for i,d in enumerate(capture.ray.direction) if d)
    t=(hit.point[k]-capture.ray.origin[k])/capture.ray.direction[k]
    if capture.end is not None and t>=capture.end:
        return None,None,True
    return hit,t,True


def compare(capture,result):
    hit,t,defined=oracle(capture)
    if not defined:
        assert result.action=="unresolved",(capture.sample,result)
    elif hit is None:
        assert result.action in ("fast_escape","exact_escape"),(capture.sample,result)
    else:
        assert result.action in ("fast_entry","exact_entry"),(capture.sample,result,hit)
        assert result.ids==hit.primitives,(capture.sample,result,hit)
        assert result.interval[0] <= t <= result.interval[1],(capture.sample,result,t)
        if result.action=="exact_entry":
            assert result.point==hit.point
        else:
            assert result.point is None  # interval midpoint is not a new anchor
    return hit,t,defined


def check_leaf_rows(capture,packet):
    # Independently validate the shader output, including leaves not selected.
    for tri,row in zip((t for c in capture.scene.carriers for t in c.facets),packet.rows,strict=True):
        status,front,lo,hi=row
        if status==2:
            continue
        hit=intersection(capture.ray,tri)
        if status==0:
            assert hit is None,(capture.sample,tri.primitive,row,hit)
        else:
            assert hit is not None and hit.entry==bool(front) and Q(lo)<=hit.t<=Q(hi),(capture.sample,tri.primitive,row,hit)


def run_software(executable):
    cases=tuple(inventory())
    adapter,packets=software_packets(tuple(c for _,c in cases),executable)
    totals=Counter()
    for (family,capture),p in zip(cases,packets,strict=True):
        check_leaf_rows(capture,p)
        result=route(capture,p,exact_budget=24,queue_capacity=4)
        hit,t,defined=compare(capture,result)
        totals[result.action]+=1
        if family=="edge":
            assert hit is not None and len(hit.primitives)==2 and result.action=="exact_entry"
            totals["exact_shared_edges"]+=1
        if family=="corner":
            assert not defined and result.action=="unresolved",(capture.sample,result)
            totals["noncoplanar_corners_refused"]+=1
        if family in ("end-before","end-equal"):
            assert defined and hit is None and result.action in ("fast_escape","exact_escape")
            totals["exclusive_endpoint_escapes"]+=1
        if family=="end-after":
            assert defined and hit is not None and t==TINY
            totals["positive_hits_before_endpoint"]+=1
        if family=="near" and t is not None and 0<t<=TINY*64:
            totals["strict_near_front"]+=1
    assert min(totals["fast_entry"],totals["exact_entry"],totals["exact_shared_edges"],totals["strict_near_front"])>0
    return dict(adapter=adapter,cases=len(cases),candidate_rows=sum(len(c.ids) for _,c in cases),**totals)


class RoutingTests(unittest.TestCase):
    def setUp(self):
        self.scene=scenes()[0]
        self.ray=Ray((-TINY,Q(1,3),Q(1,5)),(1,0,0))
        self.c=make_capture(self.scene,self.ray,0)

    def test_incomplete_or_queue_exhaustion_not_a_miss(self):
        q=Packet(self.c.key,False,())
        pending=route(self.c,q,exact_budget=0,queue_capacity=0)
        self.assertEqual(pending.action,"exact_pending")
        result=route(self.c,q,exact_budget=24,queue_capacity=0)
        self.assertEqual(result.action,"exact_entry")
        self.assertEqual(result.interval,(TINY,TINY))
        all_uncertain=Packet(self.c.key,True,((2,0,0,0),)*len(self.c.ids))
        self.assertIn("overflow",route(self.c,all_uncertain,exact_budget=0,queue_capacity=1).reason)

    def test_malformed_complete_receipt_and_stale_sample_refuse(self):
        q=Packet(self.c.key,True,())
        self.assertIn("lost a facet",route(self.c,q,exact_budget=24,queue_capacity=8).reason)
        later=replace(self.c,sample=replace(self.c.sample,bounce=8))
        self.assertIn("stale",route(later,q,exact_budget=24,queue_capacity=8).reason)
        forged=Packet(self.c.key,True,((1,1,0,float("inf")),)*24)
        self.assertIn("invalid numerical",route(self.c,forged,exact_budget=24,queue_capacity=8).reason)

    def test_non_binary32_direction_is_never_silently_truncated(self):
        ray=Ray(self.ray.origin,(1,Q(1,3),0))
        c=make_capture(self.scene,ray,3)
        self.assertIsNone(c.payload)
        result=route(c,None,exact_budget=24,queue_capacity=8)
        self.assertEqual(result.action,"exact_entry")
        self.assertIn("unpackable",result.reason)

    def test_unowned_inside_and_zero_predecessor_cannot_be_fast(self):
        inside=make_capture(self.scene,Ray((TINY,Q(1,4),Q(1,6)),(1,0,0)),3)
        self.assertIn("non-exterior",route(inside,None,exact_budget=24,queue_capacity=8).reason)
        scene=Scene("anchored",(cube(0,1,0,1),cube(0,2,-3,-2)))
        prior=scene.first(self.ray)
        next_ray=Ray(prior.point,(-1,0,0))
        self.assertIn("non-exterior",route(make_capture(scene,next_ray,10),None,exact_budget=24,queue_capacity=8).reason)
        stamped=make_capture(scene,next_ray,10,previous=prior)
        r=route(stamped,None,exact_budget=24,queue_capacity=8)
        self.assertEqual(r.action,"exact_entry")
        self.assertEqual(r.interval,(Q(2),Q(2)))
        self.assertIn("zero ownership",r.reason)

    def test_finite_end_is_exclusive_in_fast_and_exact_paths(self):
        def measured_rows(with_width):
            vals=[]
            for body in self.c.scene.carriers:
                for t in body.facets:
                    hit=intersection(self.c.ray,t)
                    if hit is None:
                        vals.append((0,0,0,0))
                    else:
                        width=TINY/128 if with_width else 0
                        vals.append((1,int(hit.entry),hit.t-width,hit.t+width))
            return vals
        for end,wanted in ((TINY-TINY/64,"fast_escape"),(TINY,"fast_escape"),(TINY+TINY/64,"fast_entry")):
            c=replace(self.c,end=end)
            result=route(c,Packet(c.key,True,measured_rows(False)),exact_budget=24,queue_capacity=4)
            self.assertEqual(result.action,wanted)
            compare(c,result)
        at=replace(self.c,end=TINY)
        raw=Packet(at.key,True,measured_rows(True))
        result=route(at,raw,exact_budget=24,queue_capacity=4)
        self.assertEqual(result.action,"exact_escape")
        above=replace(at,end=TINY+TINY/256)
        self.assertIn("stale",route(above,raw,exact_budget=24,queue_capacity=4).reason)
        result=route(above,Packet(above.key,True,raw.rows),exact_budget=24,queue_capacity=4)
        self.assertEqual(result.action,"exact_entry")
        self.assertEqual(result.interval,(TINY,TINY))

    def test_invalid_finite_end_never_replaces_native_horizon(self):
        for end in (0,-1,float("nan"),float("inf")):
            with self.assertRaisesRegex(Unresolved,"end"):
                replace(self.c,end=end)

    def test_back_facing_only_report_requires_exact_retry(self):
        actual=self.scene.first(self.ray).primitives[0]
        another=next(i for i in self.c.ids if i!=actual)
        p=Packet(self.c.key,True,tuple((1,0,2,2) if i==another else (0,0,0,0) for i in self.c.ids))
        r=route(self.c,p,exact_budget=24,queue_capacity=8)
        self.assertEqual(r.action,"exact_entry")
        self.assertEqual(r.ids,(actual,))
        self.assertIn("back face",r.reason)


if __name__=="__main__":
    if len(sys.argv)==2 and not sys.argv[1].startswith("-"):
        print(json.dumps(run_software(sys.argv[1]),indent=2))
    else:
        unittest.main()
