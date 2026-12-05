"""Small bounded synthetic fixtures for the real fail-closed behavior."""
import contextlib
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import qualify_opus_regions as gate


def encoded(record):
    return json.dumps(record, sort_keys=True).encode()


class GateTests(unittest.TestCase):
    def setUp(self):
        self.temp = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(self.temp)
        self.enterContext(patch.multiple(gate, FRAME=(7,8), TILE=(3,3), SAMPLES=4))
        self.job = dict(frame=[7,8], tile=[3,3], samples=4, scale=1, sampling="uniform", seed=17,
                        device="AMD Radeon RX 9070 XT Radeon Vulkan", build_sha256="a"*64,
                        scene_sha256="b"*64, camera_lattice_sha256="c"*64)
        self.plan = [[x,y] for y in range(0,8,3) for x in range(0,7,3)]
        self.diags = dict.fromkeys(gate.DIAGS,0)
        self.manifest = self.root/"manifest.json"
        sha=self.save("original.json",dict(minimum_rejected_tiles=9, export_permitted=False,
                      receipt={"phase":"Failed"}, witnesses=[dict(tile=a,samples=4) for a in self.plan]))
        self.pin=self.save("manifest.json",dict(schema="penumbra-opus-v-regions-v1", job=self.job,
                           required_origins=self.plan, rejected_census="original.json",
                           rejected_census_sha256=sha))
        self.names=[]
        self.receipts=[]
        for i,origin in enumerate(self.plan):
            _,_,w,h=gate.grid(origin)
            raw=gate.F32_RGBA.pack(.125,.25,.5,1.0)*w*h
            name=f"region-{i}.json"
            tile=f"sample-{i}.bin"
            self.root.joinpath(tile).write_bytes(raw)
            self.receipts.append(dict(schema="penumbra-opus-v-tile-v1",manifest_sha256=self.pin,
                  job=self.job,origin=origin,pixel_format="linear-rgba32f-le",phase="Completed",
                  sample_ordinals=list(range(4)),diagnostics=self.diags,pixel_sample_count=4*w*h,
                  shape=[w,h],linear_buffer=tile,linear_sha256=hashlib.sha256(raw).hexdigest()))
            self.save(name,self.receipts[-1])
            self.names.append(name)

    def save(self,name,report):
        raw=encoded(report)
        self.root.joinpath(name).write_bytes(raw)
        return hashlib.sha256(raw).hexdigest()

    def reject_modified(self, pattern, **updates):
        self.save(self.names[0],self.receipts[0] | updates)
        with self.assertRaisesRegex(gate.Refused,pattern):
            gate.qualify(self.manifest,self.names)

    def test_complete_requalification_never_grants_delivery(self):
        result=gate.qualify(self.manifest,self.names[::-1])
        self.assertEqual(result["qualified_regions"],9)
        self.assertTrue(result["full_8k_render_eligible"])
        self.assertFalse(result["denoise_candidate_eligible"])
        self.assertFalse(result["export_permitted"])
        self.assertFalse(result["user_delivery_permitted"])

    def test_duplicate_or_missing(self):
        with self.assertRaisesRegex(gate.Refused,"duplicate tile"):
            gate.qualify(self.manifest,self.names[:-1]+[self.names[-2]])
        with self.assertRaisesRegex(gate.Refused,"incomplete"):
            gate.qualify(self.manifest,self.names[:-1])

    def test_altered_census_or_wrong_regions(self):
        original=self.root/"original.json"
        value=json.loads(original.read_text())
        value["witnesses"][0]["tile"]=[1,1]
        self.save("original.json",value)
        with self.assertRaisesRegex(gate.Refused,"altered"):
            gate.qualify(self.manifest,self.names)

    def test_a_diagnostic_witness_never_counts_as_region(self):
        self.reject_modified("entire sample domain",phase="Failed",pixel_sample_count=4)
        self.reject_modified("tile is partial",shape=[1,1])
        self.reject_modified("sample ordinals",sample_ordinals=[0,1,1,3])

    def test_identity_failures(self):
        for key in ("scene_sha256","camera_lattice_sha256","build_sha256"):
            self.reject_modified("wrong scene",job=self.job|{key:"f"*64})
        self.reject_modified("wrong native",job=self.job|{"scale":2})
        self.reject_modified("wrong native",job=self.job|{"frame":[7.0,8]})
        self.reject_modified("tile is partial",shape=[3.0,3])
        self.reject_modified("entire sample domain",pixel_sample_count=36.0)
        self.reject_modified("stale manifest",manifest_sha256="f"*64)
        self.reject_modified("lattice",origin=[1,0])
        self.reject_modified("Radeon",job=self.job|{"device":"llvmpipe Vulkan"})

    def test_raw_validation(self):
        path=self.root/"sample-0.bin"
        raw=path.read_bytes()
        self.reject_modified("nonzero",diagnostics=self.diags|{"optical":1})
        self.reject_modified("altered linear tile",linear_sha256="f"*64)
        for pixel,pattern in [
            ((.2,.3,.4,1.01),"invalid linear"),
            ((float("nan"),.3,.4,1),"invalid linear"),
            ((-1,.3,.4,1),"invalid linear"),
            ((.2,.3,.4,0),"zero alpha"),
        ]:
            changed=gate.F32_RGBA.pack(*pixel)+raw[16:]
            path.write_bytes(changed)
            self.reject_modified(pattern,linear_sha256=hashlib.sha256(changed).hexdigest())
        path.write_bytes(raw[:-16])
        self.reject_modified("truncated")
        path.write_bytes(raw + bytes(16))
        self.reject_modified("truncated")
        self.reject_modified("filename",linear_buffer="../sample-0.bin")

    def test_failures_print_no_coordinates_names_or_file_paths(self):
        err=io.StringIO()
        with contextlib.redirect_stderr(err):
            code=gate.main([str(self.manifest),*self.names[:-1],"sensitive-name.json"])
        self.assertEqual(code,2)
        self.assertNotIn("sensitive-name",err.getvalue())
        self.assertNotIn(str(self.root),err.getvalue())
        self.assertFalse(json.loads(err.getvalue())["denoise_candidate_eligible"])

    def test_independent_real_master_decode_and_tile_comparison(self):
        try:
            import OpenEXR
            import numpy as np
        except ImportError:
            self.skipTest("OpenEXR/numpy not available")
        path=self.root/"full.exr"
        pixels={c:np.full((8,7),v,dtype=np.float32) for c,v in zip("RGBA",(.125,.25,.5,1))}
        OpenEXR.File({"compression":OpenEXR.ZIP_COMPRESSION},dict(pixels)).write(str(path))
        receipt=dict(schema="penumbra-opus-v-master-v1",job=self.job,manifest_sha256=self.pin,
                     phase="Completed",tiles_completed=9,tile_sample_count=36,diagnostics=self.diags,
                     raw_exr="full.exr",raw_exr_sha256=gate.hash_file(path))
        self.save("master.json",receipt)
        result=gate.qualify(self.manifest,self.names,"master.json")
        self.assertTrue(result["raw_master_verified"])
        self.assertTrue(result["denoise_candidate_eligible"])
        self.assertFalse(result["user_delivery_permitted"])
        with patch.object(gate, "MAX_MASTER_BYTES", 24):
            with self.assertRaisesRegex(gate.Refused, "artifact size"):
                gate.qualify(self.manifest,self.names,"master.json")
        too_small = {channel: data[:-1] for channel,data in pixels.items()}
        OpenEXR.File({"compression":OpenEXR.ZIP_COMPRESSION},too_small).write(str(path))
        self.save("master.json",receipt|{"raw_exr_sha256":gate.hash_file(path)})
        with self.assertRaisesRegex(gate.Refused, "wrong dimensions"):
            gate.qualify(self.manifest,self.names,"master.json")
        self.save("master.json",receipt)
        pixels["R"] = np.full((8,7),.125,dtype=np.float32)
        pixels["R"][7,6]=.75
        OpenEXR.File({"compression":OpenEXR.ZIP_COMPRESSION},dict(pixels)).write(str(path))
        with self.assertRaisesRegex(gate.Refused,"altered raw master"):
            gate.qualify(self.manifest,self.names,"master.json")
        self.save("master.json",receipt|{"raw_exr_sha256":gate.hash_file(path)})
        with self.assertRaisesRegex(gate.Refused,"disagrees with"):
            gate.qualify(self.manifest,self.names,"master.json")
