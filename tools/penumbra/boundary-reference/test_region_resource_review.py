import hashlib
import importlib
import json
from pathlib import Path
import tempfile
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

    def test_sampled_tile_and_input_types_fail_before_allocation(self):
        for overrides in ({"tile_width": 2048}, {"tile_width": 512,"tile_height": 128},
                          {"width": 1536.0}, {"scale": True}, {"triangles": float("nan")},
                          {"vertices": -1}, {"glass": 1}):
            values = dict(width=1536, height=864, scale=2, triangles=256, vertices=768, faces=0)
            with self.subTest(overrides=overrides), self.assertRaises(ValueError):
                review.FilmEnvelope(**(values|overrides)).bytes(32,0,0)

    def test_authorized_projection_keeps_synthetic_capacity_and_opus_qualification_distinct(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        repo = Path(__file__).resolve().parents[3]
        manifest = root/"capacity.json"
        case=dict(schema="penumbra-capacity-inventory-v1", scope="authored_opus",
                  build_sha256="b"*64, scene_sha256="c"*64, bodies=967, triangles=1_200_000,
                  vertices=3_600_000, faces=0, glass=True, binding_bytes=256*review.MIB,
                  preparation_extra_bytes=8*review.MIB)
        def save(value):
            raw=json.dumps(value,sort_keys=True).encode()
            manifest.write_bytes(raw)
            return hashlib.sha256(raw).hexdigest()
        trusted=save(case)
        r=review.project_output_ladder(repo,manifest,trusted)
        self.assertEqual(r["scope"],"authored_opus")
        a,b,c=r["rows"]
        self.assertEqual([x["sampled_output"] for x in (a,b,c)],
                         [[3840,2160],[7680,4320],[15360,8640]])
        self.assertEqual(a["projected_refusal_reasons"],[])
        self.assertEqual(b["projected_refusal_reasons"],["whole_still_host_ledger"])
        self.assertEqual(c["projected_refusal_reasons"],["whole_still_host_ledger"])
        self.assertEqual(b["resource_bytes"]["raw_exr"],c["resource_bytes"]["raw_exr"])
        self.assertFalse(any(r[k] for k in ("native_execution_authorized","render_qualified",
                                          "export_permitted","denoise_permitted")))
        low_binding=case|{"scope":"synthetic","binding_bytes":128*review.MIB}
        synthetic=review.project_output_ladder(repo,manifest,save(low_binding))
        self.assertEqual(synthetic["scope"],"synthetic")
        self.assertEqual(synthetic["rows"][0]["projected_refusal_reasons"],["triangle_binding"])
        self.assertFalse(synthetic["render_qualified"])
        with self.assertRaisesRegex(review.gate.Refused,"disagrees with trusted pin"):
            review.project_output_ladder(repo,manifest,trusted)
        for key in ("vertices","triangles","binding_bytes","preparation_extra_bytes"):
            with self.subTest(key=key):
                bad=case|{key:True}
                with self.assertRaisesRegex(review.gate.Refused,"unsigned integer"):
                    review.project_output_ladder(repo,manifest,save(bad))
        incomplete=dict(case)
        del incomplete["vertices"]
        with self.assertRaisesRegex(review.gate.Refused,"incomplete"):
            review.project_output_ladder(repo,manifest,save(incomplete))

    def test_headroom_is_maximal_and_names_exact_budget_deficits(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        repo = Path(__file__).resolve().parents[3]
        manifest = root/"capacity.json"
        case=dict(schema="penumbra-capacity-inventory-v1", scope="authored_opus",
                  build_sha256="b"*64, scene_sha256="c"*64, bodies=981, triangles=1_204_191,
                  vertices=3_612_573, faces=0, glass=True, binding_bytes=256*review.MIB,
                  preparation_extra_bytes=0)
        def run():
            raw=json.dumps(case,sort_keys=True).encode()
            manifest.write_bytes(raw)
            return review.project_output_ladder(repo,manifest,hashlib.sha256(raw).hexdigest())
        def host_arithmetic(w,h,s):
            # Independently derive fixed charges; these candidate sizes use
            # the full 256 x 128 output-pixel tile and no extras.
            return (case["triangles"] * 796 + case["vertices"] * 48 + 145*review.MIB
                    + 256*128*s*s*280 + w*h*28 + w*128*16 + (w+h)*16
                    + 2*65536 + 2*4096)
        result=run()
        for row in result["projection_headroom"]:
            scale=row["scale"]
            w,h=row["largest_16_9_output_within_projection"]
            self.assertEqual(w*9,h*16)
            self.assertLessEqual(host_arithmetic(w,h,scale),review.TILED_HOST_LIMIT)
            self.assertGreater(host_arithmetic(w+16,h+9,scale),review.TILED_HOST_LIMIT)
        self.assertLess(result["projection_headroom"][1]["largest_16_9_output_within_projection"],
                        result["projection_headroom"][0]["largest_16_9_output_within_projection"])
        for row in result["rows"]:
            w,h=row["output"]
            self.assertEqual(row["modeled_additional_host_bytes"],
                             max(0,host_arithmetic(w,h,row["scale"])-review.TILED_HOST_LIMIT))
            self.assertEqual(row["modeled_additional_binding_bytes"],0)

        case["binding_bytes"]=128*review.MIB
        blocked=run()
        self.assertTrue(all(x["largest_16_9_output_within_projection"] is None
                            for x in blocked["projection_headroom"]))
        self.assertEqual(blocked["rows"][0]["modeled_additional_binding_bytes"],
                         144*case["triangles"] - 128*review.MIB)

    def test_device_policy_tracks_negotiation_without_promoting_default(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        repo = Path(__file__).resolve().parents[3]
        manifest = root / "capacity.json"
        case = dict(schema="penumbra-capacity-inventory-v1", scope="authored_cad",
                    build_sha256="b"*64, scene_sha256="c"*64, bodies=1072,
                    triangles=1_320_000, vertices=3_960_000, faces=0, glass=False,
                    binding_bytes=256*review.MIB, preparation_extra_bytes=0)

        def project(**kwargs):
            raw=json.dumps(case, sort_keys=True).encode()
            manifest.write_bytes(raw)
            return review.project_output_ladder(repo,manifest,hashlib.sha256(raw).hexdigest(),
                                                **kwargs)
        baseline = project()
        device = project(geometry_policy="device")
        self.assertIn("geometry_count", baseline["rows"][0]["projected_refusal_reasons"])
        self.assertEqual(device["rows"][0]["projected_refusal_reasons"], [])
        self.assertEqual(device["limits"]["geometry_ceilings"]["triangles"], 1_864_135)
        self.assertFalse(device["native_execution_authorized"])
        self.assertFalse(device["render_qualified"])
        case["binding_bytes"] = 128*review.MIB
        smaller = project(geometry_policy="device")
        self.assertEqual(smaller["limits"]["geometry_ceilings"]["triangles"], 932_067)
        self.assertIn("triangle_binding", smaller["rows"][0]["projected_refusal_reasons"])
        self.assertIsNone(smaller["projection_headroom"][0]["largest_16_9_output_within_projection"])
        with self.assertRaisesRegex(review.gate.Refused, "unknown geometry policy"):
            project(geometry_policy="unbounded")

    def test_large_or_untrusted_region_manifest_refused_before_hashing_full_file(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        oversized = root/"large-manifest.json"
        with oversized.open("wb") as file:
            file.truncate(128*review.MIB)
        with self.assertRaisesRegex(review.gate.Refused,"bounded metadata"):
            review.qualified_preflight(oversized, [], "c"*64)
        with self.assertRaisesRegex(review.gate.Refused,"no externally trusted"):
            review.qualified_preflight(oversized, [], None)
