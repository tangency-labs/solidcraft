import hashlib
import json
import os
from pathlib import Path
import tempfile
import unittest

import camera_anchor_audit as audit


class CameraAnchorTests(unittest.TestCase):
    def fixture(self):
        return {"schema":"penumbra-camera-anchor-local-v1",
                "vertices":[[0,0,0],[11,104,0],[11*.95,104*.95+.0001,0]],
                "triangles":[[0,1,2]],"suspect":0,
                "anchors":{"saved":[0,0,0],"animated":[555,666,0],"fixed_zero":[0,0,0]}}

    def test_packed_area_loss_is_distinct_from_equal_vertex_collapse(self):
        a = audit.audit(self.fixture())
        self.assertAlmostEqual(a["suspect_f64_world_area_mm2"],0.00055)
        self.assertEqual(a["anchors"]["saved"]["suspect_result"],"ordinary")
        self.assertEqual(a["anchors"]["fixed_zero"],a["anchors"]["saved"])
        bad = a["anchors"]["animated"]
        self.assertEqual(bad["suspect_packed_vertices_distinct"],3)
        self.assertGreater(bad["suspect_area_packed_words_f64_mm2"],0.)
        self.assertEqual(bad["suspect_area_native_order_f32_mm2"],0.)
        self.assertEqual(bad["suspect_result"],"packed_cross_rejected")
        self.assertFalse(a["render_qualified"] or a["optical_separation_qualified"])
        b = self.fixture() | {"vertices":[[0,0,0],[.00001,0,0],[.0001,.001,0]]}
        pair = audit.audit(b)["anchors"]["animated"]
        self.assertEqual(pair["suspect_result"],"packed_pair_collapsed")
        self.assertEqual(pair["suspect_packed_vertices_distinct"],2)

    def test_capture_is_content_pinned_and_invalid_geometry_refuses(self):
        fixture = self.fixture()
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        capture = root/"capture.json"
        wire = json.dumps(fixture).encode()
        capture.write_bytes(wire)
        pin = hashlib.sha256(wire).hexdigest()
        self.assertEqual(audit.read_capture(capture,pin),fixture)
        with self.assertRaisesRegex(audit.Refused,"does not match pin"):
            audit.read_capture(capture,"0"*64)
        with self.assertRaisesRegex(audit.Refused,"relative extent"):
            audit.audit(fixture|{"anchors":fixture["anchors"]|{"animated":[11000,0,0]}})
        with self.assertRaisesRegex(audit.Refused,"triangle indices"):
            audit.audit(fixture|{"triangles":[[0,1,3]]})

    @unittest.skipUnless(os.environ.get("PENUMBRA_PRIVATE_CAMERA_CAPTURE") and
                         os.environ.get("PENUMBRA_PRIVATE_CAMERA_PIN"),
                         "requires authorized read-only native chassis capture")
    def test_private_frame310_origin_differential(self):
        a = audit.audit(audit.read_capture(Path(os.environ["PENUMBRA_PRIVATE_CAMERA_CAPTURE"]),
                                           os.environ["PENUMBRA_PRIVATE_CAMERA_PIN"]))
        self.assertEqual(a["mesh_triangle_count"],1536)
        self.assertAlmostEqual(a["suspect_f64_world_area_mm2"],0.00456636538)
        old,new,anchor = (a["anchors"][k] for k in ("saved","animated","fixed_scene_center"))
        self.assertEqual(old["mesh_ordinary"],1536)
        self.assertEqual(new["suspect_packed_vertices_distinct"],3)
        self.assertEqual(new["suspect_result"],"packed_cross_rejected")
        self.assertEqual(new["mesh_packed_cross_refusals"],6)
        self.assertEqual(anchor["mesh_ordinary"],1536)
        self.assertFalse(a["render_qualified"])
