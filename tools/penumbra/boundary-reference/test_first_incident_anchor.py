"""Prove a retained anchor is the first event, not only a real event."""
from fractions import Fraction as Q
import unittest

from boundary import Ray, Triangle, Unresolved, classify, intersection
from continuation import Continuation

def face(slot, owner, z, *, material="opaque", front=True):
    points = ((0,0,z), (2,0,z), (0,2,z))
    return Triangle(slot, owner, material, points if front else (points[0],points[2],points[1]))

class FirstHitTest(unittest.TestCase):
    def setUp(self):
        self.ray = Ray((Q(1,2),Q(1,2),3),(0,0,-1))
        self.top = face(1,10,2)
        self.bottom = face(2,20,1)

    def test_valid_local_secondary_hit_is_not_a_global_certificate(self):
        out = (0,0,1)
        false_first = classify(self.ray, [intersection(self.ray,self.bottom)])
        self.assertIsNotNone(Continuation.from_hit(self.ray,false_first,out,"reflect",1))
        with self.assertRaisesRegex(Unresolved,"not the first"):
            Continuation.from_first_hit(self.ray,false_first,out,"reflect",1,(self.top,self.bottom))
        correct = classify(self.ray, [intersection(self.ray,self.top)])
        certified = Continuation.from_first_hit(self.ray,correct,out,"reflect",1,(self.bottom,self.top))
        self.assertEqual(certified.ray.origin,(Q(1,2),Q(1,2),2))

    def test_continuation_consumes_only_its_verified_prior_event(self):
        entrance = face(1,10,2,material="dielectric")
        exit = face(2,10,1,material="dielectric",front=False)
        holder = face(3,20,0)
        scene = (exit,holder,entrance)
        first = classify(self.ray, [intersection(self.ray,entrance)])
        in_glass = Continuation.from_first_hit(self.ray,first,(0,0,-1),"transmit","pose",scene)
        second = in_glass.first_event(scene,"pose")
        in_air = Continuation.from_first_hit(in_glass.ray,second,(0,0,-1),"transmit","pose",
                                             scene,prior=in_glass)
        self.assertEqual(in_air.medium,0)
        self.assertEqual(in_air.first_event(scene,"pose").hits[0].triangle.primitive,3)
        with self.assertRaises(Unresolved):
            Continuation.from_first_hit(in_glass.ray,second,(0,0,-1),"transmit","pose",scene)
        with self.assertRaisesRegex(Unresolved,"stale"):
            Continuation.from_first_hit(in_glass.ray,second,(0,0,-1),"transmit","moved",
                                        scene,prior=in_glass)

    def test_duplicates_cannot_be_used_as_source_group(self):
        first = classify(self.ray,[intersection(self.ray,self.top)])
        with self.assertRaisesRegex(Unresolved,"duplicate"):
            Continuation.from_first_hit(self.ray,first,(0,0,1),"reflect",1,(self.top,self.top))

if __name__=="__main__":
    unittest.main()
