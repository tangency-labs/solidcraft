from dataclasses import replace
from fractions import Fraction as Q
import unittest

from boundary import Ray, Unresolved
from test_exact_boundary_dispatch import CAM as GLASS_CAMERA, ENTRY as GLASS_IN, EXIT as GLASS_OUT
from exact_source_token import Scatter, authorize, prove
from test_consumed_primitive_provenance import ANCHOR, OUT, SOURCE, SEAM, GAP, face
from precision_replay_gate import SampleKey, Snapshot

AT = SampleKey("source frame", 17, 26, 3, 0)
CAM = Ray((ANCHOR+1, 0, 1), (-1, 1, 0))
PRE = Scatter(AT, (10, 11), OUT, "reflect", 0)
NEAR = face(ANCHOR + GAP, 20, front=False, lateral=1)
SC = Snapshot("rev", (SOURCE, SEAM, NEAR))


class SourceTokenTests(unittest.TestCase):
    def test_exact_seam_and_outgoing_phase_bound(self):
        token = prove(SC, CAM, AT, (PRE,))
        self.assertEqual(token.source_ids, (10,11))
        self.assertEqual(authorize(SC,CAM,AT,(PRE,),token,(11,10)), token)
        with self.assertRaisesRegex(Unresolved,"zero claim"):
            authorize(SC,CAM,AT,(PRE,),token,(10,11,20))

    def test_local_hit_loses_to_earlier_positive(self):
        blocked = face(ANCHOR+GAP, 20)
        with self.assertRaisesRegex(Unresolved,"globally first"):
            prove(Snapshot("rev",(SOURCE,SEAM,blocked)), CAM, AT, (PRE,))

    def test_forgery_and_revision_changes(self):
        token = prove(SC,CAM,AT,(PRE,))
        cases = (
            (Snapshot("new",SC.triangles), PRE, token),
            (Snapshot("rev",(SOURCE,SEAM,face(ANCHOR+2*GAP,20,front=False,lateral=1))),PRE,token),
            (SC, replace(PRE,direction=(1,1,0)),token),
            (SC, PRE,replace(token,source_ids=(10,))),
            (SC, PRE,replace(token,medium=False)),
        )
        for s, claim, receipt in cases:
            with self.assertRaisesRegex(Unresolved,"stale or forged"):
                authorize(s,CAM,AT,(claim,),receipt,(10,11))

    def test_bad_facet_direction_medium_and_sample(self):
        for claim in (replace(PRE,facets=(10,)), replace(PRE,direction=(-1,0,0)),
                      replace(PRE,medium=1), replace(PRE,sample=replace(AT,sample=4))):
            with self.assertRaises(Unresolved):
                prove(SC,CAM,AT,(claim,))

    def test_two_bounce_prefix_carries_positive_near_face(self):
        near = Scatter(replace(AT,bounce=1),(20,),(-1,0,0),"reflect",0)
        t = prove(SC,CAM,AT,(PRE,near))
        self.assertEqual(t.ray.origin,(ANCHOR+GAP,1,1))
        self.assertEqual(authorize(SC,CAM,AT,(PRE,near),t,(20,)),t)
        with self.assertRaisesRegex(Unresolved,"globally first"):
            prove(SC,CAM,AT,(PRE,replace(near,facets=(10,11))))

    def test_exact_transmitted_medium_cannot_be_substituted(self):
        scene = Snapshot("glass", (GLASS_IN, GLASS_OUT))
        enter = Scatter(AT, (GLASS_IN.primitive,), OUT, "transmit", GLASS_IN.owner)
        leave = Scatter(replace(AT,bounce=1), (GLASS_OUT.primitive,), OUT, "transmit", 0)
        t = prove(scene,GLASS_CAMERA,AT,(enter,leave))
        self.assertEqual(t.medium, 0)
        self.assertEqual(authorize(scene,GLASS_CAMERA,AT,(enter,leave),t,(GLASS_OUT.primitive,)),t)
        with self.assertRaisesRegex(Unresolved,"outgoing medium"):
            prove(scene,GLASS_CAMERA,AT,(replace(enter,medium=0),leave))
