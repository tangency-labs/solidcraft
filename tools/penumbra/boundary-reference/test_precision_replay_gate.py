from dataclasses import replace
from fractions import Fraction as Q
import itertools
import random
import unittest

from boundary import Ray,Triangle,Unresolved,classify,intersection
from precision_replay_gate import Bond,Receipt,SampleKey,Snapshot,prepare,qualify

TINY=Q(1,2**26)
DIR=(1,0,0)
INCIDENT=Ray((-1,Q(1,4),Q(1,4)),DIR)


def plane(x,id,owner=1,mat="dielectric",*,exit=False,patch=None):
    v=((x,0,0),(x,0,2),(x,2,0))
    return Triangle(id,owner,mat,v[::-1] if exit else v,patch)


ENTRY=plane(0,0)
EXIT=plane(TINY,10,exit=True)
PREVIOUS=classify(INCIDENT,[intersection(INCIDENT,ENTRY)])


def observed(case,interval=None):
    hit=case.expected
    return Receipt(case.token,"hit",hit.kind,hit.facets,interval or (hit.travel,hit.travel),
                   hit.medium_in,hit.medium_if_transmitted)


def verdict(case,receipt):
    return qualify(case,receipt,max_interval_width=TINY/2)


class NativeWitnessTests(unittest.TestCase):
    def trace(self,additional=(),*,bonds=(),revision="scene1",direction=DIR,branch="transmit"):
        return prepare(Snapshot(revision,(ENTRY,*additional),bonds),INCIDENT,PREVIOUS,direction,branch)

    def test_exact_thin_crossing_accepts_bounded_interval(self):
        r=self.trace((EXIT,))
        self.assertEqual((r.expected.kind,r.expected.travel),("glass-exit",TINY))
        result=verdict(r,observed(r,(TINY*Q(7,8),TINY*Q(9,8))))
        self.assertTrue(result.matched)
        self.assertIsNone(result.contact_probe)

    def test_close_distinct_hits_do_not_become_a_bond(self):
        farther=plane(TINY+TINY/16,2,2,"opaque")
        r=self.trace((farther,EXIT))
        self.assertEqual(r.expected.facets,((10,False),))
        with self.assertRaisesRegex(Unresolved,"identity"):
            verdict(r,replace(observed(r),facets=((2,True),)))

    def test_unrelated_closer_reflection_remains_visible(self):
        a=plane(-TINY,20,2,"opaque",exit=True)
        b=plane(-TINY*2,3,3,"opaque",exit=True)
        # Incident tape describes the already captured hit; the reference
        # validates the next global hit in that same retained inventory.
        r=self.trace((a,b),direction=(-1,0,0),branch="reflect")
        self.assertEqual(r.expected.facets,((20,True),))
        self.assertTrue(verdict(r,observed(r)).matched)

    def test_permutation_and_explicit_reciprocal_pair(self):
        g=plane(TINY,33,exit=True,patch=8)
        m=plane(TINY,22,2,"opaque",patch=8)
        cases=[prepare(Snapshot("same",order,(Bond(8,33,22),)),INCIDENT,PREVIOUS,DIR,"transmit")
               for order in itertools.permutations((ENTRY,g,m))]
        self.assertTrue(all(c==cases[0] for c in cases))
        r=cases[0]
        self.assertEqual(r.expected.kind,"bonded-reflection")
        self.assertEqual(r.expected.facets,((22,True),(33,False)))
        self.assertEqual(verdict(r,observed(r)).contact_probe,(33,22,1,3))

    def test_unowned_coincident_owners_refuse_never_miss(self):
        r=self.trace((EXIT,plane(TINY,22,2,"opaque")))
        self.assertIn("coincident owners",r.ambiguity)
        self.assertTrue(verdict(r,Receipt(r.token,"refused")).safely_refused)
        with self.assertRaisesRegex(Unresolved,"unresolved"):
            verdict(r,Receipt(r.token,"miss"))

    def test_unowned_zero_is_not_the_previous_hit(self):
        stranger=plane(0,100,2,"opaque")
        r=self.trace((stranger,EXIT))
        self.assertIn("unconsumed interface",r.ambiguity)
        self.assertTrue(verdict(r,Receipt(r.token,"refused")).safely_refused)

    def test_authorized_pair_never_hides_third_exact_owner(self):
        g=plane(TINY,33,exit=True,patch=8)
        m=plane(TINY,22,2,"opaque",patch=8)
        r=self.trace((g,m,plane(TINY,91,3,"opaque")),bonds=(Bond(8,33,22),))
        self.assertIn("coincident owners",r.ambiguity)
        self.assertTrue(verdict(r,Receipt(r.token,"refused")).safely_refused)
        fake=Receipt(r.token,"hit","bonded-reflection",((22,True),(33,False)),(TINY,TINY),1,1)
        with self.assertRaisesRegex(Unresolved,"unresolved"):
            verdict(r,fake)

    def test_false_authority_is_rejected_before_receipt(self):
        g=plane(TINY,33,exit=True,patch=8)
        m=plane(TINY+Q(1,2**49),22,2,"opaque",patch=8)
        with self.assertRaisesRegex(Unresolved,"oppositely wound"):
            self.trace((g,m),bonds=(Bond(8,33,22),))
        with self.assertRaisesRegex(Unresolved,"unmapped"):
            self.trace((g,m))

    def test_receipt_identity_guard(self):
        r=self.trace((EXIT,))
        same=self.trace((EXIT,),revision="changed")
        other=self.trace((plane(TINY*2,10,exit=True),))
        for candidate in (same,other):
            with self.assertRaisesRegex(Unresolved,"stale"):
                verdict(candidate,observed(r))
        for bad in (
            replace(observed(r),medium_in=2),replace(observed(r),medium_if_transmitted=1),
            replace(observed(r),facets=((10,True),)),
            replace(observed(r),facets=((10,0),)),
            replace(observed(r),kind="glass-entry"),
        ):
            with self.assertRaisesRegex(Unresolved,"identity"):
                verdict(r,bad)

    def test_invalid_or_overbroad_travel_guard(self):
        r=self.trace((EXIT,))
        for lo,hi in ((0,TINY),(TINY*2,TINY*3),(TINY/2,TINY*2),(TINY,TINY/2),(float("nan"),TINY),(TINY,float("inf"))):
            with self.assertRaisesRegex(Unresolved,"enclosure"):
                verdict(r,observed(r,(lo,hi)))

    def test_escaped_medium_is_not_a_valid_miss(self):
        r=self.trace(())
        self.assertIn("occupying a medium",r.ambiguity)
        with self.assertRaisesRegex(Unresolved,"unresolved"):
            verdict(r,Receipt(r.token,"miss"))
        self.assertTrue(verdict(r,Receipt(r.token,"refused")).safely_refused)

    def test_live_sample_and_horizon_binding(self):
        snap=Snapshot("same",(ENTRY,EXIT))
        a=SampleKey("same frame",200,80,31,2)
        r=prepare(snap,INCIDENT,PREVIOUS,DIR,"transmit",sample=a,horizon=TINY*2)
        self.assertTrue(verdict(r,observed(r)).matched)
        for key in (replace(a,x=199),replace(a,sample=32),replace(a,bounce=3),replace(a,frame="else")):
            v=prepare(snap,INCIDENT,PREVIOUS,DIR,"transmit",sample=key,horizon=TINY*2)
            with self.assertRaisesRegex(Unresolved,"stale"):
                verdict(v,observed(r))
        v=prepare(snap,INCIDENT,PREVIOUS,DIR,"transmit",sample=a,horizon=TINY/2)
        self.assertIn("occupying a medium",v.ambiguity)
        with self.assertRaisesRegex(Unresolved,"stale"):
            verdict(v,observed(r))
        endpoint=prepare(snap,INCIDENT,PREVIOUS,DIR,"transmit",sample=a,horizon=TINY)
        self.assertIn("occupying a medium",endpoint.ambiguity)

    def test_deterministic_exact_first_event_property(self):
        rng=random.Random(92039)
        for _ in range(256):
            delta=Q(rng.randrange(1,2**14),2**32)
            extra=(plane(delta,10,exit=True),plane(delta+Q(1,2**50),2,2,"opaque"))
            if rng.randrange(2): extra=extra[::-1]
            r=self.trace(extra)
            self.assertEqual(r.expected.travel,delta)
            self.assertEqual(r.expected.facets,((10,False),))
            self.assertTrue(verdict(r,observed(r)).matched)
            wrong=replace(observed(r),facets=((2,True),))
            with self.assertRaisesRegex(Unresolved,"identity"):
                verdict(r,wrong)

    def test_previous_tape_and_miss_guard(self):
        r=self.trace((),direction=(-1,0,0),branch="reflect")
        self.assertTrue(verdict(r,Receipt(r.token,"miss")).matched)
        self.assertFalse(verdict(r,Receipt(r.token,"refused")).matched)
        with self.assertRaisesRegex(Unresolved,"metadata"):
            verdict(r,Receipt(r.token,"miss",medium_in=0))
        changed=replace(ENTRY,primitive=99)
        with self.assertRaisesRegex(Unresolved,"previous event"):
            prepare(Snapshot("same",(changed,)),INCIDENT,PREVIOUS,DIR,"transmit")


if __name__=="__main__":
    unittest.main()
