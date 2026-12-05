"""Private vault controls; consumes synthetic EXR files, never launches GPU/OIDN."""
import fcntl
import hashlib
import os
import unittest
from unittest.mock import patch

import qualify_opus_stream as vault
import test_qualify_opus_regions as prior


class FilmVault(unittest.TestCase):
    def setUp(self):
        self.fixture=prior.GateTests()
        self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)
        self.enterContext(patch.multiple(vault, FRAME=(7,8), TILE=(3,3), SAMPLES=4))
        self.raw=self.fixture.root/"full.exr"
        self.job=self.fixture.job

    def write_exr(self, change=None):
        try:
            import OpenEXR
            import numpy as np
        except ImportError:
            self.skipTest("OpenEXR/NumPy not available")
        cols={c:np.full((8,7),v,dtype=np.float32) for c,v in zip("RGBA",(.125,.25,.5,1.))}
        if change is not None:
            cols["R"][7,6]=change
        OpenEXR.File({"compression":OpenEXR.ZIP_COMPRESSION},cols).write(str(self.raw))

    def ledger(self, **overrides):
        sha=hashlib.sha256(self.raw.read_bytes()).hexdigest() if self.raw.exists() else "0"*64
        report=dict(schema="penumbra-opus-v-stream-v1", generation=10, manifest_sha256=self.fixture.pin,
            job=self.job,phase="Completed",interrupted=False,replaced=False,diagnostics=self.fixture.diags,
            raw_exr="full.exr",raw_exr_sha256=sha,snapshot_exr_sha256=sha,
            tiles=[dict(origin=p,sample_ordinals_completed=4,state="Complete") for p in self.fixture.plan])
        report.update(overrides)
        self.fixture.save("stream.json",report)
        return report

    def gate(self, generation=10):
        return vault.sealed_qualified_master(self.fixture.manifest,self.fixture.names,"stream.json",generation)

    def test_strict_generation_completion_and_order_before_staging(self):
        self.raw.write_bytes(b"synthetic unopened storage")
        for changed,condition in [
            (dict(generation=9),"generation"),
            (dict(phase="Rendering"),"interrupted"),
            (dict(interrupted=True),"interrupted"),
            (dict(replaced=True),"interrupted"),
            (dict(tiles=[]),"incomplete"),
            (dict(tiles=[dict(origin=self.fixture.plan[0],sample_ordinals_completed=4,state="Complete")]*9),
             "duplicated"),
            (dict(snapshot_exr_sha256="1"*64),"not bound"),
        ]:
            self.ledger(**changed)
            with self.assertRaisesRegex(vault.Refused,condition):
                with self.gate():
                    self.fail("unqualified stream was staged")

    def test_real_exr_qualified_descriptor_is_immutable_and_exact(self):
        self.write_exr()
        baseline=self.raw.read_bytes()
        self.ledger()
        with self.gate() as (fd,proof):
            self.assertTrue(proof["denoise_candidate_eligible"])
            self.assertFalse(proof["export_permitted"])
            self.assertFalse(proof["user_delivery_permitted"])
            self.assertEqual(os.pread(fd,len(baseline),0),baseline)
            self.assertEqual(fcntl.fcntl(fd,fcntl.F_GET_SEALS)&vault.SEALS,vault.SEALS)
            with self.assertRaises(PermissionError):
                os.pwrite(fd,b"*",0)
        with self.assertRaises(OSError):
            os.fstat(fd)

    def test_full_frame_against_tile_bit_pattern(self):
        self.write_exr(change=.75)
        self.ledger()
        with self.assertRaisesRegex(vault.Refused,"disagrees"):
            with self.gate():
                self.fail("wrong raw tile accepted")

    def test_replaced_raw_path_offers_same_sealed_stream_but_poison_final_gate(self):
        self.write_exr()
        old=self.raw.read_bytes()
        self.ledger()
        with self.assertRaisesRegex(vault.Refused,"while staging"):
            with self.gate() as (fd,_):
                # Even a bit-identical replacement still changes native job
                # provenance. The fd already handed to the caller stays
                # sealed and refers to the verified pre-replacement bytes.
                other=self.raw.with_suffix(".tmp")
                other.write_bytes(old)
                other.replace(self.raw)
                self.assertEqual(os.pread(fd,len(old),0),old)

    def test_interruption_when_only_ledger_changes(self):
        self.write_exr()
        self.ledger()
        with self.assertRaisesRegex(vault.Refused,"receipt or manifest changed"):
            with self.gate():
                self.ledger(interrupted=True)

    def test_replaced_raw_during_copy_refused_even_when_bytes_match(self):
        self.write_exr()
        original=self.raw.read_bytes()
        self.ledger()
        replacement=self.raw.with_suffix(".next")
        replacement.write_bytes(original)
        real_read=os.read
        changed=False
        def read_and_replace(fd,size):
            nonlocal changed
            data=real_read(fd,size)
            if not changed:
                replacement.replace(self.raw)
                changed=True
            return data
        with patch.object(vault.os,"read",read_and_replace), self.assertRaisesRegex(vault.Refused,"during staging"):
            with vault.seal_master(self.raw,hashlib.sha256(original).hexdigest()):
                self.fail("path replacement escaped copy check")

    def test_truncated_real_stream_refused_even_with_a_new_digest(self):
        self.write_exr()
        self.raw.write_bytes(self.raw.read_bytes()[:64])
        self.ledger()
        # OpenEXR must decode all pixels, not just believe requested metadata.
        with self.assertRaises((RuntimeError, ValueError, OSError)):
            with self.gate():
                self.fail("truncated stream yielded a sealed ticket")
