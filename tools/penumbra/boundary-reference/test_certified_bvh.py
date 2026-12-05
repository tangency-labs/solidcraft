from fractions import Fraction as Q
import struct
import unittest

from boundary import Ray, Unresolved
from continuation import Continuation
from certified_bvh import CertifiedBvh


def triangle(x):
    words=[0.]*36
    words[3]=1.
    for k,v in zip((0,4,8),((x,0.,0.),(x,0.,1.),(x,1.,0.))):
        words[k:k+3]=v
    return struct.pack("<36f",*words)


def node(x,y,start,count):
    return struct.pack("<3fI3fI",x,0.,0.,start,y,1.,1.,count)


def scene():
    return (triangle(0.)+triangle(1.),
            node(0.,1.,1,0)+node(0.,0.,0,1)+node(1.,1.,1,1))


class NativeBoundsTest(unittest.TestCase):
    def setUp(self):
        self.model=CertifiedBvh(*scene())
        self.incoming=Ray((-1,Q(1,4),Q(1,4)),(1,0,0))

    def test_exact_zero_kept_and_positive_end_excluded(self):
        edge_ray=Ray((0,0,Q(1,4)),(1,0,0))
        got=self.model.enumerate(edge_ray,end=1)
        self.assertEqual(got.triangles,(0,))
        self.assertEqual(got.revision,self.model.revision)
        self.assertEqual(self.model.enumerate(edge_ray,end=1+Q(1,2**60)).triangles,(0,1))

    def test_negative_direction_and_parallel_bounds(self):
        r=Ray((2,0,Q(1,4)),(-1,0,0))
        self.assertEqual(self.model.enumerate(r,end=2).triangles,(1,))
        off=Ray((-1,Q(1)+Q(1,2**60),0),(1,0,0))
        self.assertEqual(self.model.enumerate(off).triangles,())

    def test_budget_does_not_return_a_prefix(self):
        with self.assertRaisesRegex(Unresolved,"node budget"):
            self.model.enumerate(self.incoming,max_nodes=2)
        with self.assertRaisesRegex(Unresolved,"candidate budget"):
            self.model.enumerate(self.incoming,max_candidates=1)
        self.assertEqual(self.model.enumerate(self.incoming).triangles,(0,1))

    def test_full_candidates_determine_first_event_independent_of_native_hints(self):
        hit=self.model.first_event(self.incoming)
        self.assertEqual(hit.event.hits[0].triangle.primitive,0)
        self.assertIsNone(self.model.first_event(self.incoming,end=1).event)
        carry=Continuation.from_hit(self.incoming,hit.event,(-1,0,0),"reflect",self.model.revision)
        self.assertIsNone(self.model.first_event(carry.ray,continuation=carry).event)
        with self.assertRaisesRegex(Unresolved,"unowned"):
            self.model.first_event(carry.ray)
        with self.assertRaisesRegex(Unresolved,"stale"):
            self.model.first_event(self.incoming,continuation=carry)

    def test_invalid_layout_refuses_before_query(self):
        g,b=scene()
        for bad in (b[:-1],node(0.,1.,0,0)+b[32:],
                    node(0.,.5,1,0)+b[32:],
                    b[:64]+node(1.,1.,0,1),b[:64]+node(0.,0.,1,1)):
            with self.assertRaises(Unresolved):
                CertifiedBvh(g,bad)

    def test_all_geometry_words_bound_to_receipt(self):
        g,b=scene()
        edit=bytearray(g); edit[-1]=17
        with self.assertRaises(TypeError):
            CertifiedBvh(edit,b)
        self.assertNotEqual(self.model.revision,CertifiedBvh(bytes(edit),b).revision)


if __name__=="__main__":
    unittest.main()
