from fractions import Fraction as Q
import random, unittest
from boundary import Ray, Unresolved, classify, intersection
from candidate_queue import Bound, Decision, decide, exact_refine
from test_boundary import plane

class CandidateTests(unittest.TestCase):
    def test_strict_domination_leaves_zero_overlap_and_ties(self):
        closest=Bound(10,'hit',Q(1),Q(2),True)
        strict=Bound(11,'defer',Q(2)+Q(1,2**80))
        touch=Bound(12,'defer',Q(2))
        unknown=Bound(13,'defer')
        miss=Bound(14,'miss')
        self.assertEqual(decide([strict,closest,miss],0),Decision('fast',(10,)))
        self.assertEqual(decide([strict,touch,closest,unknown],3),
                         Decision('refine',(10,12,13)))
        self.assertEqual(decide([strict,touch,closest,unknown],2),
                         Decision('overflow',()))

    def test_bonded_contact_at_shared_travel_is_not_pruned(self):
        r=Ray((Q(0),Q(1,2),Q(1,4)),(1,0,0))
        c={1:plane(1,id=1,owner=3,entry=False,bond=19),
           2:plane(1,id=2,owner=4,kind='opaque',bond=19)}
        d=decide([Bound(1,'hit',1,1,False),Bound(2,'defer',1)],2)
        required=frozenset({(19,frozenset({(3,'dielectric'),(4,'opaque')}))})
        self.assertEqual(exact_refine(r,c,d,occupied=3,certified_bonds=required).kind,
                         'bonded-reflection')
        with self.assertRaisesRegex(Unresolved,'coincident'):
            exact_refine(r,c,d,occupied=3)
        with self.assertRaisesRegex(Unresolved,'identity'):
            exact_refine(r,{1:c[1],2:c[1]},d,occupied=3)

    def test_closer_deferred_replays_without_losing_resolved_candidate(self):
        r=Ray((0,Q(1,2),Q(1,4)),(1,0,0))
        c={1:plane(1,id=1,owner=1,kind='opaque'),
           2:plane(1+Q(1,2**70),id=2,owner=2,kind='opaque')}
        d=decide([Bound(1,'defer',0),Bound(2,'hit',Q(1),Q(2),True)],2)
        self.assertEqual(exact_refine(r,c,d).hits[0].triangle.primitive,1)

    def test_overflow_is_not_an_environment_miss(self):
        d=decide([Bound(42,'defer')],0)
        self.assertEqual(d.status,'overflow')
        with self.assertRaisesRegex(Unresolved,'overflow'):
            exact_refine(None,{},d)
        self.assertEqual(decide([Bound(42,'miss')],0).status,'miss')

    def test_invalid_certificates_are_rejected(self):
        for args in ((1,'hit',0,2,True),(1,'hit',2,1,True),
                     (1,'hit',1,2,None),(1,'defer',-1,None,None),
                     (1,'miss',None,1,None),(1,'defer',1,2,None)):
            with self.assertRaises(ValueError): Bound(*args)
        with self.assertRaisesRegex(Unresolved,'duplicate'):
            decide([Bound(1,'defer'),Bound(1,'miss')],2)

    def test_1100_many_candidate_sets_match_exhaustive_reference(self):
        rng=random.Random(9267)
        paths=closures=decided=0
        for seq in range(1100):
            r=Ray((0,Q(1,2),Q(1,4)),(1,0,0))
            c={}; bs=[]
            cases=rng.sample(range(1,400000),rng.randint(2,30))
            for i, t in enumerate(cases,1):
                x=Q(t,2**80)
                x_sign=(-1 if rng.random()<.25 else 1)
                c[i]=plane(x*x_sign,id=i,owner=i,kind='opaque')
                if x_sign<0 and rng.random()<.9:
                    bs.append(Bound(i,'miss'));continue
                if x_sign<0 or rng.random()<.40:
                    lb=None if rng.random()<.33 else (min(Q(0),x) if x_sign<0 else x/2)
                    bs.append(Bound(i,'defer',lb));continue
                q=x/2**rng.randint(2,30)
                bs.append(Bound(i,'hit',x-q,x+q,True))
            truth=classify(r,[intersection(r,t) for t in c.values()])
            decision=decide(bs,64)
            self.assertEqual(decision,decide(list(reversed(bs)),64))
            result=exact_refine(r,c,decision)
            self.assertEqual(result,truth,(seq,decision))
            paths+=1
            closures+=decision.status=='refine'
            decided+=decision.status=='fast'
        self.assertEqual(paths,1100)
        self.assertGreater(closures,100)
        self.assertGreater(decided,100)

if __name__=='__main__': unittest.main()
