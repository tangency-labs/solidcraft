import hashlib
import unittest

import numpy as np

from optical_world_identity_reference import matches_native_world, world_facets_digest


class SolvedWorldIdentityTests(unittest.TestCase):
    def setUp(self):
        # Base vertices have unchanged bounds after 180-degree z rotation,
        # but the interior apex rotates to a distinct position.
        self.p = np.array([[-2,-2,0],[2,-2,0],[2,2,0],[-2,2,0],[.5,.75,1.]])
        self.tris = np.array([[0,1,4],[1,2,4],[2,3,4],[3,0,4]])
        self.native = world_facets_digest(self.p,self.tris)

    def test_same_aabb_stale_pose_is_rejected(self):
        world = self.p * np.array([-1.,-1.,1.])
        np.testing.assert_array_equal(world.min(axis=0),self.p.min(axis=0))
        np.testing.assert_array_equal(world.max(axis=0),self.p.max(axis=0))
        with self.assertRaisesRegex(ValueError,"differ"):
            matches_native_world(world,self.tris,self.native)

    def test_exact_native_world_matches_reindexed_vertex_array_only(self):
        self.assertTrue(matches_native_world(self.p,self.tris,self.native))
        self.assertTrue(matches_native_world(self.p[::-1],len(self.p)-1-self.tris,self.native))
        for tris in (self.tris[::-1],self.tris[:,::-1]):
            with self.assertRaisesRegex(ValueError,"differ"):
                matches_native_world(self.p,tris,self.native)

    def test_signed_zero_matches_but_nonfinite_and_invalid_receipts_reject(self):
        other = self.p.copy()
        other[0,2] = -0.
        self.assertTrue(matches_native_world(other,self.tris,self.native))
        other[0,2] = float("inf")
        with self.assertRaisesRegex(ValueError,"nonfinite"):
            world_facets_digest(other,self.tris)
        with self.assertRaisesRegex(ValueError,"independent"):
            matches_native_world(self.p,self.tris,"unknown")

    def test_digest_domain_and_duplicate_facets_do_not_alias(self):
        plain = hashlib.sha256(self.p[self.tris].tobytes()).hexdigest()
        self.assertNotEqual(plain,self.native)
        self.assertNotEqual(world_facets_digest(self.p,np.append(self.tris,self.tris[:1],axis=0)),
                            self.native)
