"""Near-source ownership controls; synthetic retained triangles and rational rays."""
from fractions import Fraction as Q
import unittest

import numpy as np

from boundary import Ray, Unresolved, classify, f32, intersection
from certified_bvh import CertifiedBvh, CandidateBudgetExceeded
from continuation import Continuation
from run_retained_absorber import snapshot


def tri(slope,plane,entry):
    v=np.array([(-1,-1,plane-slope),(1,-1,plane+slope),(0,1,plane)],dtype=np.float32)
    return v[::-1] if entry else v


def scene(reverse,*,same_owner=False,coplanar=False):
    own=tri(0,1,True)
    exit_=tri(0,2,False)
    contender=tri(0 if coplanar else 1,1,not same_owner)
    distractors=[contender+(4*j,0,0) for j in (-7,-6,-5,5,6,7)]
    g=[own,exit_]+([contender] if same_owner else [])
    o=distractors+([] if same_owner else [contender])
    return CertifiedBvh(*snapshot(np.array(g,dtype=np.float32),
                                  np.array(o,dtype=np.float32),reverse))


def anchored(layout,delta,*,trusted_old_owner=False):
    # The retained source plane is exactly z=1. The input x has an f32 low
    # word; no source or blocker vertex uses a perturbed F32 position.
    incident=Ray.from_words((0.,0.,0.),(f32(delta),0.,0.),(0,0,1))
    idx=next(t for t in layout.owned_triangles(1)
             if all(p[2]==1 for p in t.vertices) and t.vertices[0][0]==0)
    entry=classify(incident,[intersection(incident,idx)])
    if not trusted_old_owner:
        inventory = layout.owned_triangles(1)+layout.owned_triangles(2)
        return Continuation.from_first_hit(incident,entry,(0,0,1),"transmit",
                                           layout.revision,inventory)
    return Continuation.from_hit(incident,entry,(0,0,1),"transmit",layout.revision)


class OwnerExclusionTests(unittest.TestCase):
    def test_strictly_positive_unrelated_blocker_cannot_be_consumed(self):
        for reverse in (False,True):
            layout=scene(reverse)
            for exp in (20,34,48,70,100,126):
                eps=Q(1,2**exp)
                carry=anchored(layout,eps)
                for end,expected in ((eps/2,"needs-optical-transport"), (eps,"needs-optical-transport"),
                                     (2*eps,"opaque-blocked"), (1,"opaque-blocked")):
                    with self.subTest(reverse=reverse,exp=exp,end=end):
                        v=layout.finite_visibility(carry.ray,end=end,continuation=carry)
                        self.assertEqual(v.state,expected)
                        if v.blocker:
                            self.assertEqual(v.blocker[0].t,eps)
                            self.assertEqual(v.blocker[0].triangle.owner,2)
                with self.assertRaises(CandidateBudgetExceeded):
                    layout.finite_visibility(carry.ray,end=1,continuation=carry,max_nodes=1)

    def test_nearby_positive_exit_of_same_owner_is_not_consumed(self):
        for reverse in (False,True):
            layout=scene(reverse,same_owner=True)
            for exp in (20,48,70,126):
                eps=Q(1,2**exp)
                carry=anchored(layout,eps)
                event=layout.first_event(carry.ray,continuation=carry,end=2*eps).event
                self.assertEqual((event.kind,event.hits[0].t),("glass-exit",eps))
                hidden=layout.finite_visibility(carry.ray,continuation=carry,end=eps)
                self.assertEqual((hidden.state,hidden.event),("needs-optical-transport",None))

    def test_unrelated_zero_not_erased_even_if_plane_exactly_matches(self):
        for reverse in (False,True):
            for coplanar in (False,True):
                layout=scene(reverse,coplanar=coplanar)
                with self.assertRaisesRegex(Unresolved,"coincident owners"):
                    anchored(layout,Q(0))
                claimed=anchored(layout,Q(0),trusted_old_owner=True)
                with self.assertRaisesRegex(Unresolved,"unconsumed interface"):
                    layout.finite_visibility(claimed.ray,end=1,continuation=claimed)

    def test_preceding_blocker_refuses_source_history_before_continuation(self):
        for reverse in (False,True):
            layout=scene(reverse)
            with self.assertRaisesRegex(Unresolved,"not the first incident event"):
                anchored(layout,Q(-1,2**70))

if __name__ == "__main__":
    unittest.main()
