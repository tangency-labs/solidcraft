import unittest

import numpy as np

from prepare_opus_optical_audit import (candidate_pair, close_bounds,
                                        provisional_packed_bounds, retained_bounds)


class PackedCandidateTests(unittest.TestCase):
    def assert_candidate(self,a,b,camera,world,packed,wanted):
        ap = retained_bounds((a-camera).astype("<f4"))
        bp = retained_bounds((b-camera).astype("<f4"))
        self.assertEqual(close_bounds(a,b,.001),world)
        self.assertEqual(close_bounds(ap,bp,0),packed)
        self.assertEqual(candidate_pair(a,ap,b,bp),wanted)
        self.assertEqual(candidate_pair(b,bp,a,ap),wanted)
        coarse = provisional_packed_bounds(b,camera)
        if wanted:
            self.assertTrue(candidate_pair(a,ap,b,coarse))

    def test_world_only_filter_loses_a_far_rebased_float32_alias(self):
        big = 2**20
        a = np.array([[big-1,0,0],[big,1,1]],dtype=np.float64)
        b = np.array([[big+.01,0,0],[big+1,1,1]],dtype=np.float64)
        self.assert_candidate(a,b,np.zeros(3),False,True,True)
        self.assert_candidate(a,b,np.array([big,0,0]),False,False,False)

    def test_existing_world_margin_is_retained_and_separated_pair_still_refuses(self):
        a = np.array([[0,0,0],[1,1,1]],dtype=np.float64)
        close = np.array([[1.0005,0,0],[2,1,1]],dtype=np.float64)
        far = np.array([[1.01,0,0],[2,1,1]],dtype=np.float64)
        self.assert_candidate(a,close,np.zeros(3),True,False,True)
        self.assert_candidate(a,far,np.zeros(3),False,False,False)


class StagingCandidateTests(unittest.TestCase):
    def test_alias_is_written_into_private_other_manifest_from_saved_inputs(self):
        from contextlib import redirect_stdout
        import hashlib
        import io
        import json
        from pathlib import Path
        import struct
        from tempfile import TemporaryDirectory
        import zipfile

        from prepare_opus_optical_audit import mine

        with TemporaryDirectory() as temporary:
            base = Path(temporary)
            design, inventory, shot = (base/name for name in ("source.sc","inventory.json","shot.json"))
            rows, features, bindings = [], [], []
            with zipfile.ZipFile(design, "w") as archive:
                for i,x in enumerate((2**20,2**20+.01)):
                    coords = np.array([[x,0,0],[x,1,0],[x,0,1]],dtype="<f8")
                    mesh = struct.pack("<8sQQ",b"SCMESH01",9,3)+coords.tobytes()+struct.pack("<3I",0,1,2)
                    blob = "blobs/"+hashlib.sha256(mesh).hexdigest()+".mesh"
                    archive.writestr(blob,mesh)
                    target = dict(feature=i,definition="test",occurrence_path=[],component=0)
                    features.append(dict(id=i,meshes=[dict(name="test",mesh_blob=blob)]))
                    rows.append(dict(stable_target=target,triangles=1,
                                     bounds=dict(min=coords.min(0).tolist(),max=coords.max(0).tolist())))
                    if i==0:
                        bindings.append(dict(target=target))
                setup = dict(optics=bindings,camera=dict(target=[0,0,0]))
                archive.writestr("document.json",json.dumps(dict(render=dict(setups=dict(test=setup)),
                                                                 features=features,occurrences=[])))
            inventory.write_text(json.dumps(dict(bodies=rows)))
            shot.write_text(json.dumps(dict(name="test",setup=setup)))
            out = base/"private"
            with redirect_stdout(io.StringIO()):
                mine(design,inventory,shot,out,other_candidates=True)
            self.assertEqual(json.loads((out/"private-other-pairs.json").read_text()),
                             [["shell-00","other-000"]])
            shell = (out/"shell-00.world32").read_bytes()
            opaque = (out/"other-000.world32").read_bytes()
            self.assertEqual(shell,opaque)
