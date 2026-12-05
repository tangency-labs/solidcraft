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

    def test_native_world_audit_rejects_alien_archives_and_distinguishes_same_bounds(self):
        import json
        from prepare_opus_optical_audit import audit_world_digests

        target = dict(definition="reference", feature=7, component=0, occurrence_path=[])
        shot = dict(name="test", setup=dict(camera=dict(target=[0,0,0]), optics=[dict(target=target)]))
        archive_hash = "ef" * 32
        row = dict(stable_target=target, triangles=len(self.tris),
                   bounds=dict(min=self.p.min(axis=0).tolist(), max=self.p.max(axis=0).tolist()))
        resolved = json.dumps(shot["setup"], separators=(",",":"))
        native = dict(
            scope="saved_product_scene_world_geometry_not_gpu_dispatch", scheme="Penumbra/ordered-world-facets/f64le/v1",
            archive_sha256=archive_hash, saved_shot=dict(name="test", camera=shot["setup"]["camera"],
                resolved_setup_json=resolved, resolved_setup_sha256=hashlib.sha256(resolved.encode()).hexdigest()),
            stable_targets=1, triangles=len(self.tris),
            bodies=[dict(ordinal=0, stable_target=target, triangles=len(self.tris), world_f64_sha256=self.native)],
        )
        def audit(transform, expected=archive_hash, saved=shot):
            return audit_world_digests([row], saved, expected, native,
                                      lambda t: json.dumps(t, sort_keys=True),
                                      lambda _t: (self.p, self.tris, row), lambda p, _t: transform(p))
        result = audit(lambda p: p)
        self.assertEqual(result["native_world_matched"], 1)
        self.assertFalse(result["geometry_written"])
        self.assertTrue(result["saved_setup_verified"])
        result = audit(lambda p: p * [-1.,-1.,1.])
        self.assertEqual(result["unresolved_with_matching_bounds"], 1)
        self.assertEqual(result["unresolved_optical_targets"], 1)
        self.assertEqual(result["native_world_matched"], 0)
        with self.assertRaisesRegex(ValueError, "different archive"):
            audit(lambda p: p, expected="ab" * 32)
        with self.assertRaisesRegex(ValueError, "different saved camera"):
            audit(lambda p: p, saved=dict(name="test", setup=dict(camera=dict(target=[0,0,1]))))


    def test_same_camera_with_altered_light_is_not_the_same_shot(self):
        import json
        from copy import deepcopy
        from prepare_opus_optical_audit import verify_resolved_setup

        setup = dict(camera=dict(target=[0.,0.,0.]), job=dict(options=dict(lighting=dict(
            area_lights=[dict(radiance=[3.,2.,1.])]), samples=64)), optics=[])
        shot = dict(name="test", setup=setup)
        serialized = json.dumps(setup, separators=(",",":"))
        native = dict(name="test", camera=setup["camera"], resolved_setup_json=serialized,
                      resolved_setup_sha256=hashlib.sha256(serialized.encode()).hexdigest())
        self.assertEqual(verify_resolved_setup(native, shot), native["resolved_setup_sha256"])
        bad = deepcopy(shot)
        bad["setup"]["job"]["options"]["lighting"]["area_lights"][0]["radiance"][0] *= 2
        with self.assertRaisesRegex(ValueError, "setup differs"):
            verify_resolved_setup(native,bad)
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            verify_resolved_setup(dict(native, resolved_setup_json=serialized + " "),shot)
