from fractions import Fraction
import struct
import unittest

from boundary import Ray, Unresolved
from certified_bvh import CertifiedBvh
from owned_glass_exit import (OwnedAbsorption, certify_after_internal_reflection,
                              certify_owned_absorption, certify_owned_exit, certify_reflected_exit)
from run_deferred_glass_wavefront import scene
from transport_history import Step


class OwnedAbsorberTests(unittest.TestCase):
    def fixture(self, z, *, direction=(0,0,-1), reverse=False):
        _, geo, tree = scene(.25,reverse=reverse,blocker=z,black_blocker=True)
        layout=CertifiedBvh(geo,tree)
        incoming=Ray((Fraction(1,8),Fraction(3,8),0),(0,0,-1))
        previous=layout.first_event(incoming).event
        self.assertEqual(previous.kind,"glass-entry")
        retained=Ray(previous.point,direction)
        prefix=(Step((previous.hits[0].triangle.primitive,),"transmit",direction),)
        (target,) = [t for t in range(len(geo)//144)
                     if struct.unpack_from("<3f",geo,t*144+48)==(0.,0.,0.)]
        return layout,incoming,prefix,retained,target

    def test_real_forward_distance_independent_of_parameterization(self):
        for direction in ((0,0,-1),(0,0,-2)):
            for reverse in (False,True):
                layout,a,steps,r,b=self.fixture(-1.125,direction=direction,reverse=reverse)
                proof=certify_owned_absorption(layout,a,steps,r,1,b)
                self.assertEqual(proof.physical_distance_mm,.125)
                self.assertEqual(proof.intersection.travel.hi[0],.125/abs(direction[2]))
                self.assertEqual(proof.intersection.owner,1)
                self.assertEqual(proof.intersection.primitive,b)

    def test_not_authorized_if_exit_is_first(self):
        layout,a,steps,r,b=self.fixture(-1.5)
        with self.assertRaisesRegex(Unresolved,"before glass exit"):
            certify_owned_absorption(layout,a,steps,r,1,b)
        self.assertEqual(certify_owned_exit(layout,a,steps,r,1).travel.hi[0],.25)

    def test_nearest_tie_is_not_rewritten_as_absorption(self):
        layout,a,steps,r,b=self.fixture(-1.25)
        with self.assertRaises(Unresolved):
            certify_owned_absorption(layout,a,steps,r,1,b)

    def test_cannot_relabel_source_medium_or_destination(self):
        layout,a,steps,r,b=self.fixture(-1.125)
        with self.assertRaisesRegex(Unresolved,"medium"):
            certify_owned_absorption(layout,a,steps,r,2,b)
        with self.assertRaisesRegex(Unresolved,"nominated absorber"):
            certify_owned_absorption(layout,a,steps,r,1,steps[0].expected_facets[0])

    def test_consumes_support_zero_but_keeps_positive_return_to_entry_face(self):
        layout,a,steps,r,b=self.fixture(-1.125)
        proof=certify_owned_absorption(layout,a,steps,r,1,b)
        contact=proof.incident.at(proof.hit.t)
        exit,mm=certify_reflected_exit(layout,proof,Ray(contact,(0,0,2)))
        self.assertEqual((exit.source, exit.primitive, exit.owner),
                         (b,proof.intersection.source,1))
        self.assertEqual(exit.travel.hi[0],.0625)
        self.assertEqual(mm,.125)

    def test_return_cannot_reuse_stale_scene_or_shifted_glass_state(self):
        layout,a,steps,r,b=self.fixture(-1.125)
        proof=certify_owned_absorption(layout,a,steps,r,1,b)
        contact=proof.incident.at(proof.hit.t)
        bad=(contact[0],contact[1],contact[2]+Fraction(1,1024))
        with self.assertRaisesRegex(Unresolved,"outside the support enclosure"):
            certify_reflected_exit(layout,proof,Ray(bad,(0,0,1)))
        with self.assertRaisesRegex(Unresolved,"boundary side"):
            certify_reflected_exit(layout,proof,Ray(contact,(0,0,-1)))
        other,*_=self.fixture(-1.125,reverse=True)
        with self.assertRaisesRegex(Unresolved,"stale"):
            certify_reflected_exit(other,proof,Ray(contact,(0,0,1)))


    def test_internal_reflection_can_reach_the_same_conductor_again(self):
        for reverse in (False,True):
            layout,a,steps,r,b=self.fixture(-1.125,reverse=reverse)
            support=certify_owned_absorption(layout,a,steps,r,1,b)
            contact=support.incident.at(support.hit.t)
            first,_,witness=certify_reflected_exit(layout,support,Ray(contact,(0,0,1)),
                                                 retain_event=True)
            at_glass=witness.event.point
            reflected=Ray(at_glass,(0,0,-1))
            proof,mm,mode,second=certify_after_internal_reflection(layout,witness,reflected,1,2)
            self.assertEqual((proof.source,proof.primitive,mode,mm),(first.primitive,b,6,.125))
            self.assertIsInstance(second,OwnedAbsorption)
            self.assertEqual(second.intersection.origin,first.endpoint)
            exit,mm=certify_reflected_exit(layout,second,Ray(contact,(0,0,1)))
            self.assertEqual((exit.primitive,mm),(first.primitive,.125))

    def test_chain_cannot_jump_revision_or_substitute_the_conductor(self):
        layout,a,steps,r,b=self.fixture(-1.125)
        support=certify_owned_absorption(layout,a,steps,r,1,b)
        contact=support.incident.at(support.hit.t)
        _,_,witness=certify_reflected_exit(layout,support,Ray(contact,(0,0,1)),retain_event=True)
        origin=witness.event.point
        retained=Ray(origin,(0,0,-1))
        other,*_=self.fixture(-1.125,reverse=True)
        with self.assertRaisesRegex(Unresolved,"different geometry"):
            certify_after_internal_reflection(other,witness,retained,1,2)
        with self.assertRaisesRegex(Unresolved,"not the nominated"):
            certify_after_internal_reflection(layout,witness,retained,1,99)
        shifted=Ray((origin[0],origin[1],origin[2]+Fraction(1,1024)),(0,0,-1))
        with self.assertRaisesRegex(Unresolved,"origin disagrees"):
            certify_after_internal_reflection(layout,witness,shifted,1,2)
        with self.assertRaisesRegex(Unresolved,"boundary side"):
            certify_after_internal_reflection(layout,witness,Ray(origin,(0,0,1)),1,2)
