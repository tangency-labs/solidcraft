import hashlib
import json
from pathlib import Path
import struct
import tempfile
import unittest
import warnings
import zipfile

from opus_mesh_provenance import compare
from opus_release_gates import Refused


def mesh(indices=(0, 1, 2), *, width=1.0, normals=()):
    coords = (0., 0., 0., width, 0., 0., 0., 1., 0.)
    mode = b"SCMESH02" if normals else b"SCMESH01"
    header = struct.pack("<8sQQ", mode, len(coords), len(indices))
    if normals:
        header += struct.pack("<Q", len(normals))
    return (header + struct.pack("<9d", *coords) + struct.pack("<3I", *indices)
            + struct.pack(f"<{len(normals)}d", *normals))


def write(path, blobs, *, wrong_digest=False, duplicate=False, transform=0, samples=16):
    files, defs = {}, []
    for i, buf in enumerate(blobs):
        digest = hashlib.sha256(buf if not wrong_digest else buf+b"wrong").hexdigest()
        ref = f"blobs/{digest}.mesh"
        files[ref] = buf
        defs.append({"name": f"test-{i}", "positions": [], "triangles": [], "mesh_blob": ref})
    document = {"features": [{"id": 20+i, "meshes": [m]} for i,m in enumerate(defs)],
                "occurrences": [{"id": 10, "transform": transform}],
                "render": {"setups": {"OPUS Master": {"samples": samples}}}}
    with zipfile.ZipFile(path, "w") as a:
        a.writestr("document.json", json.dumps(document))
        for ref, buf in files.items():
            a.writestr(ref, buf)
        if duplicate:
            with warnings.catch_warnings():
                warnings.filterwarnings("ignore", category=UserWarning)
                a.writestr("document.json", json.dumps(document))


class MeshProvenance(unittest.TestCase):
    def setUp(self):
        self.temp = self.enterContext(tempfile.TemporaryDirectory())
        self.base, self.trial = (Path(self.temp) / f"{n}.sc" for n in ("base", "trial"))
        write(self.base, [mesh()])

    def test_exact_or_extended_archive_keeps_originals(self):
        result = compare(self.base, self.base)
        self.assertTrue(result["original_mesh_provenance_gate_passed"])
        self.assertFalse(result["render_qualified"])
        write(self.trial, [mesh(), mesh(width=2)])
        result = compare(self.base, self.trial)
        self.assertEqual(result["added_meshes"], 1)
        self.assertTrue(result["original_mesh_provenance_gate_passed"])

    def test_connectivity_only_not_exact_provenance(self):
        write(self.trial, [mesh((1, 2, 0))])
        result = compare(self.base, self.trial)
        self.assertEqual(result["triangle_indices_changed"], 1)
        self.assertEqual(result["positions_changed"], 0)
        self.assertEqual(result["vertex_or_triangle_count_changed"], 0)
        self.assertFalse(result["original_mesh_provenance_gate_passed"])

    def test_positions_normals_and_placements_are_distinguished(self):
        write(self.trial, [mesh(width=2, normals=(0., 0., 1.)*3)], transform=1)
        result = compare(self.base, self.trial)
        self.assertEqual(result["positions_changed"], 1)
        self.assertEqual(result["triangle_indices_changed"], 0)
        self.assertEqual(result["corner_normals_changed"], 1)
        self.assertEqual(result["changed_or_missing_source_occurrences"], 1)

    def test_same_mesh_does_not_authorize_altered_saved_master(self):
        write(self.trial, [mesh()], samples=4)
        result = compare(self.base, self.trial)
        self.assertTrue(result["all_original_meshes_byte_identical"])
        self.assertFalse(result["original_master_setup_equal"])
        self.assertFalse(result["original_mesh_provenance_gate_passed"])

    def test_missing_receipt_and_digest_or_index_corruption_refuse(self):
        write(self.trial, [])
        self.assertEqual(compare(self.base, self.trial)["original_meshes_missing"], 1)
        write(self.trial, [mesh()], wrong_digest=True)
        with self.assertRaisesRegex(Refused, "digest"):
            compare(self.base, self.trial)
        write(self.trial, [mesh(indices=(3, 0, 1))])
        with self.assertRaisesRegex(Refused, "triangle index"):
            compare(self.base, self.trial)
        write(self.trial, [mesh()], duplicate=True)
        with self.assertRaisesRegex(Refused, "archive member"):
            compare(self.base, self.trial)


if __name__ == "__main__":
    unittest.main()
