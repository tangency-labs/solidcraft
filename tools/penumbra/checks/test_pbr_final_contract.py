"""Independent material-atlas role checks: linear color, scalar roughness, normal math."""
import hashlib
import json
import os
from pathlib import Path
import tempfile
import sys
import unittest
from unittest.mock import patch

import numpy as np
from PIL import Image

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import fit_wood_atlas as atlas
from fit_wood_atlas import ROLES, fit


class AtlasContract(unittest.TestCase):
    def setUp(self):
        data=tempfile.TemporaryDirectory()
        self.addCleanup(data.cleanup)
        self.root=Path(data.name)
        self.source=self.root/"source.json"
        self.out=self.root/"out"
        slope=np.empty((128,128,3),dtype=np.uint8)
        slope[:,::2]=(255,128,255)
        slope[:,1::2]=(0,127,255)
        checker=(np.indices((128,128)).sum(axis=0)%2*255).astype(np.uint8)
        self.plan={"frame":{"origin":[9,12,17],"u":[1800,0,0],"v":[0,630,0]},
                   "maps":{}}
        for role,buf in zip(ROLES,(np.repeat(checker[:,:,None],3,axis=2),slope,checker),strict=True):
            path=self.root/(role+".png")
            Image.fromarray(buf).save(path)
            self.plan["maps"][role]={"path":str(path),"expected_sha256":self.sha(path)}
        self.source.write_text(json.dumps(self.plan))

    @staticmethod
    def sha(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def test_role_specific_box_filter_and_metric_frame(self):
        fit(self.source,self.out,64)
        # 0.5 linear light encoded with the exact IEC-sRGB forward transfer.
        white50=round(255*(1.055*(0.5**(1/2.4))-.055))
        expected=(np.full((64,64,3),white50),np.broadcast_to([128,128,255],(64,64,3)),
                  np.full((64,64),128))
        receipt=json.loads((self.out/"import.json").read_text())
        self.assertEqual(self.plan["frame"],receipt["frame"])
        for role,want in zip(ROLES,expected,strict=True):
            updated=receipt["maps"][role]
            target=Path(updated["path"])
            with Image.open(target) as im:
                got=np.asarray(im).astype(int)
            np.testing.assert_array_equal(got,want,err_msg=role)
            self.assertEqual(self.sha(target),updated["expected_sha256"])
            orig=self.plan["maps"][role]
            self.assertEqual(self.sha(Path(orig["path"])),orig["expected_sha256"])

    def test_packed_roughness_uses_red_data_not_luminance(self):
        roughness = self.plan["maps"]["roughness_linear"]
        path = Path(roughness["path"])
        packed = np.empty((128,128,3), dtype=np.uint8)
        # Each output texel has high green/blue and a red-only average of
        # (23+189)/2 = 106, independent of the other packed channels.
        packed[:, ::2] = (23, 255, 255)
        packed[:, 1::2] = (189, 255, 255)
        Image.fromarray(packed).save(path)
        roughness["expected_sha256"] = self.sha(path)
        self.source.write_text(json.dumps(self.plan))
        fit(self.source, self.out, 64)
        with Image.open(self.out/"roughness_linear.png") as im:
            self.assertEqual(im.mode, "L")
            np.testing.assert_array_equal(np.asarray(im), np.full((64,64),106))

    def test_cancelling_quantized_normals_fall_back_to_flat(self):
        normal = self.plan["maps"]["normal_opengl"]
        path = Path(normal["path"])
        opposing = np.empty((128,128,3), dtype=np.uint8)
        opposing[:, ::2] = (255, 128, 128)
        opposing[:, 1::2] = (0, 128, 127)
        Image.fromarray(opposing).save(path)
        normal["expected_sha256"] = self.sha(path)
        self.source.write_text(json.dumps(self.plan))
        fit(self.source, self.out, 64)
        with Image.open(self.out/"normal_opengl.png") as im:
            np.testing.assert_array_equal(np.asarray(im), np.broadcast_to([128,128,255], (64,64,3)))

    def test_hashed_source_snapshot_is_exactly_what_is_decoded(self):
        roughness = Path(self.plan["maps"]["roughness_linear"]["path"])
        snapshot = atlas.snapshot

        def replace_after_read(path, max_bytes, label):
            original = snapshot(path, max_bytes, label)
            if path == roughness:
                # Swap in a different valid file between hash and decode.
                Image.new("L", (128,128), 5).save(path)
            return original

        with patch.object(atlas, "snapshot", replace_after_read):
            fit(self.source, self.out, 64)
        with Image.open(self.out/"roughness_linear.png") as im:
            np.testing.assert_array_equal(np.asarray(im), np.full((64,64),128))

    def test_nonregular_asset_and_oversize_plan_refused_without_output(self):
        path = Path(self.plan["maps"]["roughness_linear"]["path"])
        path.unlink()
        os.mkfifo(path)
        with self.assertRaisesRegex(ValueError, "requires a regular file"):
            fit(self.source, self.out, 64)
        self.assertFalse(self.out.exists())
        with self.source.open("r+b") as f:
            f.truncate(atlas.MAX_REQUEST_BYTES + 1)
        with self.assertRaisesRegex(ValueError, "source byte budget exceeded"):
            fit(self.source, self.out, 64)
        self.assertFalse(self.out.exists())

    def test_tampered_asset_refused_without_output(self):
        path=Path(self.plan["maps"]["roughness_linear"]["path"])
        with path.open("ab") as f:f.write(b"changed")
        with self.assertRaisesRegex(ValueError,"source bytes differ"):
            fit(self.source,self.out,64)
        self.assertFalse(self.out.exists())

    def test_upsizing_does_not_fake_material_resolution(self):
        with self.assertRaisesRegex(ValueError,"must not increase"):
            fit(self.source,self.out,256)
        self.assertFalse(self.out.exists())


if __name__=="__main__":
    unittest.main()
