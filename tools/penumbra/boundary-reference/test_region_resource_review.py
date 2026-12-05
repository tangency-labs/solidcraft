import importlib
from pathlib import Path
import unittest

import check_region_resource_review as review


class ResourceTests(unittest.TestCase):
    def test_exact_native_8k_2x_tile_vs_full_raster(self):
        path=review.verify_current_source(Path(__file__).resolve().parents[3])
        inputs=dict(width=7680,height=4320,triangles=729874,vertices=800000,faces=0)
        a=review.FilmEnvelope(**inputs,scale=1).bytes(path,0,0)
        b=review.FilmEnvelope(**inputs,scale=2).bytes(path,0,0)
        self.assertEqual((b["traced_pixels"],b["tile_pixels"],b["tiles"]),(132710400,131072,1020))
        for key in ("band","raw_exr","rgba","png"):
            self.assertEqual(a[key],b[key])
        self.assertEqual(b["projected_host_admission"]-a["projected_host_admission"],98304*(240+32+8))
        self.assertGreater(b["retained_memory_floor_of_seal_plus_decode"],1012*review.MIB)

    def test_triangle_budget_is_not_a_binding_budget_or_host_lease(self):
        b=review.FilmEnvelope(7680,4320,2,1_250_000,1_250_000,0).bytes(32,0,0)
        self.assertGreater(b["triangle_binding_upper"],128*review.MIB)
        self.assertLess(b["node_binding_upper"],128*review.MIB)
        self.assertGreater(b["projected_host_admission"],2048*review.MIB)
        self.assertGreater(b["required_base_admission"],b["triangle_binding_upper"])

    def test_reject_oversized_output_without_allocating(self):
        for w,h in ((8193,4320),(8192,8192),(0,4320)):
            with self.assertRaises(ValueError):
                review.FilmEnvelope(w,h,2,0,0,0).bytes(32,0,0)

    def test_region_pin_authority_and_nonpublication(self):
        fixture=importlib.import_module("test_qualify_opus_regions").GateTests()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        check=review.qualified_preflight
        good=check(fixture.manifest,fixture.names,fixture.pin)
        self.assertEqual(good,dict(regions_rechecked=9,export_permitted=False,
                                  denoise_permitted=False,native_execution_authorized=False))
        with self.assertRaisesRegex(review.gate.Refused,"cannot admit a master"):
            check(fixture.manifest,fixture.names,fixture.pin,master="raw.exr")
        fixed_pin=fixture.pin
        fixture.manifest.write_bytes(fixture.manifest.read_bytes()+b"\n")
        with self.assertRaisesRegex(review.gate.Refused,"disagrees with trusted pin"):
            check(fixture.manifest,fixture.names,fixed_pin)
