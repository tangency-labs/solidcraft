from dataclasses import replace
import unittest

from candidate_queue import Bound
from exact_boundary_dispatch import FastPacket
from exact_source_token import Arrival, prove
from test_exact_source_token import AT, CAM, PRE, GAP, SOURCE, SEAM, NEAR, ANCHOR, face
from precision_replay_gate import Snapshot
from source_queue_bridge import reenter, submit


class SourceQueueBridgeTests(unittest.TestCase):
    def setUp(self):
        self.far = face(ANCHOR + 2*GAP, 21, front=False, lateral=1)
        self.scene = Snapshot("queue scene", (SOURCE, SEAM, NEAR, self.far))
        self.scatter = replace(PRE, arrival=Arrival(1,1))
        self.source = prove(self.scene,CAM,AT,(self.scatter,),max_arrival_width=GAP)
        self.end = 4*GAP

    def begin(self, near, far, zeros=(10,11)):
        return submit(self.scene,CAM,AT,(self.scatter,),self.source,self.end,
                      lambda c: FastPacket(c.snapshot.revision,c.token,True,(near,far),zeros),
                      arrival_width=GAP,interval_width=GAP,queue_capacity=4)

    def retry(self, ticket, *, horizon=None, scatter=None, source=None, budget=4):
        return reenter(self.scene,CAM,AT,(scatter or self.scatter,),source or self.source,
                       self.end if horizon is None else horizon,ticket,
                       arrival_width=GAP,exact_budget=budget)

    def test_overlapping_depths_reenter_exact_nearer_not_sorted_id(self):
        near, far = Bound(20,"hit",GAP,2*GAP,True), Bound(21,"hit",2*GAP,2*GAP,True)
        result, ticket = self.begin(near,far)
        self.assertEqual(result.action,"retry_exact")
        self.assertEqual(self.retry(ticket,budget=3).action,"retry_exact")
        hit = self.retry(ticket)
        self.assertEqual((hit.action,hit.event.facets,hit.event.travel),
                         ("exact_commit",((20,True),),GAP))

    def test_same_context_changed_arrival_provenance_and_horizon_cannot_reenter(self):
        _, queued = self.begin(Bound(20,"defer"), Bound(21,"hit",2*GAP,2*GAP,True))
        self.assertIn("scope changed",self.retry(queued,horizon=3*GAP).reason)
        altered = replace(self.scatter,arrival=Arrival(1-GAP,1))
        valid_different = prove(self.scene,CAM,AT,(altered,),max_arrival_width=GAP)
        self.assertIn("scope changed",self.retry(queued,scatter=altered,source=valid_different).reason)
        fake = replace(queued,retry=replace(queued.retry,token="other"))
        self.assertIn("changed ray",self.retry(fake).reason)

    def test_positive_claimed_as_zero_or_hidden_by_miss_never_enters_queue(self):
        far = Bound(21,"hit",2*GAP,2*GAP,True)
        bad, ticket = self.begin(Bound(20,"miss"),far)
        self.assertEqual(bad.action,"refused")
        self.assertIsNone(ticket)
        bad, ticket = submit(self.scene,CAM,AT,(self.scatter,),self.source,self.end,
                             lambda c: FastPacket(c.snapshot.revision,c.token,True,(far,),(10,11,20)),
                             arrival_width=GAP,interval_width=GAP,queue_capacity=4)
        self.assertIn("previously owned event",bad.reason)
        self.assertIsNone(ticket)

    def test_exact_tie_different_opaque_owners_is_never_an_ordered_singleton(self):
        rival = replace(NEAR,primitive=21,owner=8)
        self.scene = Snapshot("tie scene",(SOURCE,SEAM,NEAR,rival))
        self.source = prove(self.scene,CAM,AT,(self.scatter,),max_arrival_width=GAP)
        wait, ticket = self.begin(Bound(20,"hit",GAP,GAP,True), Bound(21,"hit",GAP,GAP,True))
        self.assertEqual(wait.action,"retry_exact")
        answer = self.retry(ticket)
        self.assertEqual(answer.action,"refused")
        self.assertIn("coincident owners",answer.reason)
