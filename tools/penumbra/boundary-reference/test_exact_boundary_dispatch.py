from dataclasses import replace
from fractions import Fraction as Q
import itertools
import random
import unittest
from unittest.mock import patch

from boundary import Ray,Triangle,classify,intersection
from candidate_queue import Bound
from exact_boundary_dispatch import Context,FastPacket,begin_exact,dispatch,retry_exact
from precision_replay_gate import Bond,SampleKey,Snapshot

TINY=Q(1,2**32)
DIR=(1,0,0)
CAM=Ray((-1,Q(1,4),Q(1,4)),DIR)
SAMPLE=SampleKey("test frame",31,18,3,7)


def plane(x,id,owner=1,material="dielectric",*,exit=False,patch=None):
    v=((x,0,0),(x,0,2),(x,2,0))
    return Triangle(id,owner,material,v[::-1] if exit else v,patch)


ENTRY=plane(0,0)
EXIT=plane(TINY,10,exit=True)
PRIOR=classify(CAM,[intersection(CAM,ENTRY)])


def context(*more,bonds=(),rev="mesh revision",exit_direction=DIR,branch="transmit"):
    return Context(Snapshot(rev,(ENTRY,*more),bonds),CAM,PRIOR,exit_direction,branch,SAMPLE)


def packet(ctx,*bounds,zeros=(0,),complete=True):
    return FastPacket(ctx.snapshot.revision,ctx.token,complete,bounds,zeros)


def run(ctx,p,*,capacity=16,width=TINY/2):
    return dispatch(ctx,p,queue_capacity=capacity,max_interval_width=width)


def cert(p,x=TINY,entry=False,delta=0):
    return Bound(p,"hit",x-delta,x+delta,entry)


def finish(ctx,result,*,budget=16):
    assert result.action=="retry_exact",result
    return retry_exact(ctx,result.ticket,exact_budget=budget)


class ExactBoundaryDispatchTests(unittest.TestCase):
    def test_strict_singleton_keeps_sub_f32_event_and_true_anchor(self):
        r=context(EXIT)
        proof=run(r,packet(r,cert(EXIT.primitive,delta=TINY/8)))
        self.assertEqual(proof.action,"fast_commit")
        self.assertEqual(proof.event.kind,"glass-exit")
        self.assertEqual(proof.event.travel,TINY)
        self.assertEqual(proof.point,(TINY,Q(1,4),Q(1,4)))
        self.assertIsNone(proof.bonded_query)

    def test_exact_endpoint_is_neither_a_hit_nor_suppressed_positive_inside(self):
        target=plane(-TINY,10,2,"opaque",exit=True)
        r=replace(context(target,exit_direction=(-1,0,0),branch="reflect"),horizon=TINY)
        miss=run(r,packet(r,Bound(10,"miss")))
        self.assertEqual(miss.action,"fast_commit")
        self.assertIsNone(miss.event)
        self.assertEqual(run(r,packet(r,cert(10,entry=True))).action,"refused")
        exact=finish(r,begin_exact(r))
        self.assertEqual(exact.action,"exact_commit")
        self.assertIsNone(exact.event)
        within=replace(r,horizon=TINY+Q(1,2**54))
        inside=run(within,packet(within,cert(10,entry=True)))
        self.assertEqual(inside.action,"fast_commit")
        self.assertEqual(inside.event.travel,TINY)

    def test_farther_lower_bound_touching_near_upper_needs_exact_retry(self):
        farther=plane(TINY+TINY/8,5,2,"opaque")
        r=context(EXIT,farther)
        p=packet(r,cert(10,delta=TINY/8),cert(5,TINY+TINY/8,True))
        first=run(r,p)
        self.assertEqual(first.action,"retry_exact")
        for cap in (0,1,16):
            raw=run(r,p,capacity=cap)
            exact=finish(r,raw)
            self.assertEqual(exact.action,"exact_commit")
            self.assertEqual(exact.event.facets,((10,False),))

    def test_precise_touch_waits_for_exact_per_facet_authority(self):
        glass=plane(TINY,10,exit=True,patch=7)
        metal=plane(TINY,8,2,"opaque",patch=7)
        r=context(glass,metal,bonds=(Bond(7,10,8),))
        for bounds in itertools.permutations((cert(10),cert(8,entry=True))):
            exact=finish(r,run(r,packet(r,*bounds)))
            self.assertEqual(exact.action,"exact_commit")
            self.assertEqual(exact.event.kind,"bonded-reflection")
            self.assertEqual(exact.bonded_query,(10,8,1,3))
            self.assertEqual(exact.event.medium_in,exact.event.medium_if_transmitted)

    def test_transparent_fast_packet_may_not_hide_third_owner(self):
        glass=plane(TINY,10,exit=True,patch=7)
        metal=plane(TINY,8,2,"opaque",patch=7)
        third=plane(TINY,9,3,"opaque")
        r=context(glass,metal,third,bonds=(Bond(7,10,8),))
        good=packet(r,cert(10),cert(8,entry=True),cert(9,entry=True))
        refusal=finish(r,run(r,good))
        self.assertEqual(refusal.action,"refused")
        self.assertIn("coincident owners",refusal.reason)
        hidden=packet(r,cert(10),cert(8,entry=True),Bound(9,"miss"))
        self.assertIn("hid an exact primitive",run(r,hidden).reason)

    def test_authored_pair_does_not_consume_other_zero_hit(self):
        r=context(EXIT,plane(0,33,2,"opaque"))
        p=packet(r,cert(10),Bound(33,"defer",Q(0)))
        self.assertIn("unconsumed interface",finish(r,run(r,p)).reason)
        false=replace(p,bounds=(cert(10),),consumed_zero=(0,33))
        self.assertIn("previously owned event",run(r,false).reason)

    def test_no_fake_zero_for_positive_recross_or_enumerated_owned_face(self):
        r=context(EXIT)
        self.assertIn("previously owned event",run(r,packet(r,zeros=(0,10))).reason)
        p=packet(r,cert(10),Bound(0,"miss"),zeros=())
        self.assertIn("hid an exact primitive",run(r,p).reason)
        p=packet(r,cert(10),Bound(0,"defer"),zeros=())
        self.assertEqual(finish(r,run(r,p)).event.kind,"glass-exit")

    def test_exact_zero_can_consume_both_faces_of_previous_bond(self):
        g=plane(TINY,10,exit=True,patch=7)
        m=plane(TINY,8,2,"opaque",patch=7)
        incident=Ray((TINY/2,Q(1,4),Q(1,4)),DIR)
        authority=frozenset({(7,frozenset({(1,"dielectric"),(2,"opaque")}))})
        prior=classify(incident,[intersection(incident,t) for t in (g,m)],occupied=1,
                       certified_bonds=authority)
        r=Context(Snapshot("r",(ENTRY,g,m),(Bond(7,10,8),)),incident,prior,(-1,0,0),"reflect",SAMPLE)
        outcome=run(r,packet(r,cert(0),zeros=(10,8)))
        self.assertEqual(outcome.action,"fast_commit")
        self.assertEqual(outcome.event.facets,((0,False),))
        self.assertEqual(outcome.point,prior.next_ray((-1,0,0)).at(TINY))
        half=packet(r,cert(0),Bound(8,"defer"),zeros=(10,))
        self.assertEqual(finish(r,run(r,half)).point,outcome.point)

    def test_false_bounds_invalid_completeness_and_duplicate_ids_refuse(self):
        r=context(EXIT)
        values=(
            (packet(r,Bound(10,"miss")),"hid an exact primitive"),
            (packet(r,cert(10,entry=True)),"interval or facing"),
            (packet(r,cert(10,x=TINY+TINY/8)),"interval or facing"),
            (packet(r,Bound(10,"defer",lo=TINY*2)),"lower bound pruned"),
            (packet(r),"omitted retained"),
            (packet(r,cert(10),cert(10)),"duplicate or unknown bounds"),
            (packet(r,cert(10),zeros=(0,0)),"duplicate or unknown zero"),
        )
        for p,reason in values:
            result=run(r,p)
            self.assertEqual(result.action,"refused")
            self.assertIn(reason,result.reason)

    def test_missing_coverage_and_wide_interval_destine_exact_not_miss(self):
        r=context(EXIT)
        pending=run(r,packet(r,complete=False,zeros=()))
        waits=finish(r,pending,budget=1)
        self.assertEqual(waits.action,"retry_exact")
        self.assertIn("budget exhausted",waits.reason)
        self.assertEqual(waits.ticket,pending.ticket)
        self.assertEqual(finish(r,waits).event.facets,((10,False),))
        wide=run(r,packet(r,cert(10,delta=TINY/3)))
        self.assertIn("commit budget",wide.reason)
        self.assertEqual(finish(r,wide).action,"exact_commit")

    def test_replay_indices_snapshot_and_horizon_cannot_be_substituted(self):
        r=context(EXIT)
        p=packet(r,complete=False,zeros=())
        retry=run(r,p)
        alternatives=(
            context(EXIT,rev="other"),
            context(plane(TINY/2,10,exit=True)),
            replace(r,sample=replace(SAMPLE,bounce=8)),
            replace(r,horizon=TINY*2),
            replace(r,outgoing=(1,Q(1,123),0)),
        )
        for other in alternatives:
            self.assertEqual(run(other,p).action,"refused")
            for budget in (0,16):
                self.assertEqual(retry_exact(other,retry.ticket,exact_budget=budget).action,"refused")

    def test_exact_prior_entry_works_without_a_native_bound_or_mutating_origin(self):
        r=context(EXIT)
        result=finish(r,begin_exact(r))
        self.assertEqual(result.action,"exact_commit")
        self.assertEqual(result.point,(TINY,Q(1,4),Q(1,4)))
        stale=replace(r,snapshot=Snapshot("mesh revision",(EXIT,)))
        self.assertIn("stale previous event",begin_exact(stale).reason)
        fake=replace(r,previous=replace(PRIOR,medium_if_transmitted=19))
        self.assertIn("previous event material",begin_exact(fake).reason)

    def test_deferred_lane_obeys_exact_work_budget(self):
        r=context(EXIT)
        with patch.object(Context,"replay",side_effect=AssertionError("premature exact traversal")):
            pending=run(r,packet(r,complete=False,zeros=()))
            self.assertEqual(pending.action,"retry_exact")
            parked=finish(r,pending,budget=1)
            self.assertEqual(parked.ticket,pending.ticket)
            self.assertIn("budget exhausted",parked.reason)
            self.assertEqual(begin_exact(r).action,"retry_exact")

    def test_256_reversed_near_and_far_native_bound_packets(self):
        rng=random.Random(3107)
        for _ in range(256):
            d=TINY*Q(rng.randrange(1,100),64)
            gap=TINY*Q(rng.randrange(1,100),64)
            slop=TINY*Q(rng.randrange(0,100),64)
            # Width budget cannot decide ordering; only the gap can.
            a=plane(d,10,exit=True)
            b=plane(d+gap,8,2,"opaque")
            c=context(a,b)
            left,right=cert(10,d,delta=min(d/2,slop)),cert(8,d+gap,True)
            ordered=(left,right) if rng.randrange(2) else (right,left)
            v=run(c,packet(c,*ordered),width=TINY*4)
            self.assertEqual(v.action,"fast_commit" if left.hi<right.lo else "retry_exact")
            if v.ticket is not None:
                v=finish(c,v)
            self.assertEqual(v.event.facets,((10,False),))
            self.assertEqual(v.event.travel,d)

    def test_air_miss_only_and_coplanar_refusal(self):
        exterior=context(exit_direction=(-1,0,0),branch="reflect")
        self.assertEqual(run(exterior,packet(exterior)).action,"fast_commit")
        self.assertIsNone(finish(exterior,begin_exact(exterior)).event)
        interior=context()
        self.assertIn("occupying a medium",run(interior,packet(interior)).reason)
        wall=Triangle(4,3,"opaque",((-1,Q(1,4),0),(1,Q(1,4),0),(0,Q(1,4),2)))
        tricky=context(EXIT,wall)
        deferred=packet(tricky,cert(10),Bound(4,"defer",lo=0))
        self.assertIn("coplanar trajectory",finish(tricky,run(tricky,deferred)).reason)
        false=packet(tricky,cert(10),Bound(4,"defer",lo=TINY*2))
        self.assertIn("unresolved exact primitive",run(tricky,false).reason)


if __name__=="__main__":
    unittest.main()
