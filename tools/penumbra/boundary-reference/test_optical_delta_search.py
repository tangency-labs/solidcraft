"""Bounded automatic candidate discovery, not a manually nominated pair."""
import unittest
from unittest.mock import patch
import numpy as np

from boundary import Unresolved
from certified_bvh import CertifiedBvh
from optical_delta_search import OpticalFacetIndex,discover,verify_visibility
from run_retained_absorber import snapshot


def fixture(reverse=False,blocker_at=None):
    v=np.asarray([[-6,-6,-2],[6,-6,-2],[6,6,-2],[-6,6,-2],[-6,-6,2],[6,-6,2],
                  [6,6,2],[-6,6,2]],dtype=np.float32)
    faces=[[0,2,1],[0,3,2],[4,5,6],[4,6,7],[0,1,5],[0,5,4],
           [1,2,6],[1,6,5],[2,3,7],[2,7,6],[3,0,4],[3,4,7]]
    opaque=np.asarray([[[16,16,5],[16,18,5],[18,16,5]]],dtype=np.float32)
    if blocker_at is not None:
        z=blocker_at
        opaque=np.asarray([[[-10,-10,z],[-10,10,z],[10,-10,z]],
                           [[-10,10,z],[10,10,z],[10,-10,z]]],dtype=np.float32)
    return CertifiedBvh(*snapshot(v[faces],opaque,reverse,ior=1.54))

class OpticalDiscoveryTests(unittest.TestCase):
    a=(-1.4,.2,-7.)
    b=(2.4,.6,8.)

    def test_discovers_the_same_verified_path_in_both_bvh_orders(self):
        found=[]
        for reverse in [False,True]:
            layout=fixture(reverse)
            result=discover(layout,OpticalFacetIndex(layout,1),self.a,self.b,1.54)
            self.assertEqual(len(result.connections),1)
            connection=result.connections[0]
            self.assertEqual(connection.revision,layout.revision)
            self.assertEqual(connection.exact_entry[2],-2.)
            self.assertEqual(connection.exact_exit[2],2.)
            found.append(connection.optics)
        self.assertEqual(found[0],found[1])

    def test_last_air_segment_cannot_ignore_an_opaque_blocker(self):
        normal=fixture()
        verified=discover(normal,OpticalFacetIndex(normal,1),self.a,self.b,1.54).connections[0]
        blocked=fixture(blocker_at=5.)
        a,b=[next(t for t in blocked.owned_triangles(1) if t.vertices==q.vertices)
             for q in (verified.entry,verified.exit)]
        with self.assertRaises(Unresolved) as bad:
            verify_visibility(blocked,self.a,self.b,a,b,verified.optics)
        self.assertIn("intervening",str(bad.exception))
        self.assertFalse(discover(blocked,OpticalFacetIndex(blocked,1),self.a,self.b,1.54).connections)

    def test_first_air_leg_and_occupied_leg_also_refuse_blockers(self):
        normal=fixture()
        path=discover(normal,OpticalFacetIndex(normal,1),self.a,self.b,1.54).connections[0]
        for z in (-4.,0.):
            with self.subTest(blocker=z):
                blocked=fixture(blocker_at=z)
                a,b=[next(t for t in blocked.owned_triangles(1) if t.vertices==q.vertices)
                     for q in (path.entry,path.exit)]
                with self.assertRaises(Unresolved):
                    verify_visibility(blocked,self.a,self.b,a,b,path.optics)

    def test_large_proposal_batch_still_needs_full_visibility(self):
        layout=fixture()
        idx=OpticalFacetIndex(layout,1)
        self.assertTrue(idx._batched_scouts(self.a,self.b,1.54,300))
        result=discover(layout,idx,self.a,self.b,1.54,scouts=300)
        self.assertEqual(len(result.connections),1)
        blocked=fixture(blocker_at=0.)
        idx=OpticalFacetIndex(blocked,1)
        self.assertFalse(discover(blocked,idx,self.a,self.b,1.54,scouts=300).connections)

    def test_fixed_light_scouts_reuse_transport_not_receiver_scores(self):
        for reverse in [False,True]:
            idx=OpticalFacetIndex(fixture(reverse),1)
            targets=[self.a, (2.1,1.3,-9.), (1.2,-4.,-7.), (2.8,-1.7,-8.)]
            uncached=[idx._batched_scouts(self.b,t,1.54,64) for t in targets]
            with patch.object(idx,"_batched_legs",wraps=idx._batched_legs) as batches:
                reused=[idx._batched_scouts(self.b,t,1.54,64,reuse_light=True) for t in targets]
                self.assertEqual(len(targets)+1,batches.call_count)
                self.assertEqual(1,len(idx._light_scouts))
                for lhs,rhs in zip(uncached,reused,strict=True):
                    self.assertTrue(lhs)
                    self.assertEqual([(a,b) for _,a,b in lhs],[(a,b) for _,a,b in rhs])
                    np.testing.assert_array_equal([m for m,_,_ in lhs],[m for m,_,_ in rhs])
                for i in range(10):
                    idx._batched_scouts((i+.3,2.1,8.5),self.a,1.54,64,reuse_light=True)
                self.assertEqual(8,len(idx._light_scouts))

    def test_stale_adjacency_cannot_supply_candidates(self):
        old=OpticalFacetIndex(fixture(),1)
        with self.assertRaisesRegex(Unresolved,"stale"):
            discover(fixture(True),old,self.a,self.b,1.54)

    def test_exhausted_budget_is_distinct_from_an_opaque_or_missing_solution(self):
        layout=fixture()
        idx=OpticalFacetIndex(layout,1)
        # Search for more solutions than the budget can enumerate; one
        # certified solution does not authorize an exhaustive claim.
        result=discover(layout,idx,self.a,self.b,1.54,max_pairs=1,maximum=2)
        self.assertTrue(result.budget_exhausted)
