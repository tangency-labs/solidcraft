"""Ensure known native source edges cannot silently drift past scope."""
from pathlib import Path
import unittest

from instrument_qualify_native_bounds import instrument, instrument_hdr

HERE=Path(__file__).parent
NATIVE=HERE.parents[2]/"crates"/"gpu"/"src"/"wavefront"/"wavefront.wgsl"
LANE=HERE/"qualify_native_bounds.wgsl"


class Instrument(unittest.TestCase):
    def setUp(self):
        self.source=NATIVE.read_text()
        self.lane=LANE.read_text()

    def test_exact_native_source_shape_and_checked_read_order(self):
        text=instrument(self.source,self.lane)
        self.assertIn("node_slot<arrayLength(&nodes)) {return Hit(FAR,MISS,1u);}\n        let node=nodes[node_slot]",text)
        self.assertIn("native_bounds_span(node.start,node.count,arrayLength(&triangles))",text)
        self.assertEqual(text.count("if id.x>=native_incoming_count"),4)
        self.assertEqual(text.count("native_bounds_pixels(camera.dims.x,camera.dims.y,arrayLength(&rays))"),4)
        for idx in ("i","dominant","k","index","pick.index"):
            self.assertRegex(text,rf"NATIVE_BOUNDS_LIGHT_INDEX[^\n]*\n\s*let [^\n]*studio\.lights\[{idx}\]")
        self.assertEqual(text.count("native_bounds_studio_count(camera.back.w)"),3)
        self.assertEqual(text.count("native_bounds_check(NATIVE_BOUNDS_SHADE_TRI,"),4)
        self.assertEqual(text.count("native_bounds_check(NATIVE_BOUNDS_SHADOW_TRI,"),2)
        self.assertRegex(text, r"NATIVE_BOUNDS_SHADE_TRI, receiver<arrayLength[^\n]*\n\s*if triangles\[receiver\]")
        self.assertRegex(text, r"NATIVE_BOUNDS_LIGHT_COUNT, camera.back.w==1.0[^\n]*\n\s*let lamp=studio\.lights\[0\]")
        self.assertIn("cross_index==100u || h.index>=GLASS_SIDE_BASE",text)
        self.assertRegex(text,r"NATIVE_BOUNDS_SHADOW_TRI[^\n]*\n\s*let t=triangles\[h.index\]")
        self.assertEqual(text.count("let q=native_bounds_reserve_outgoing();"),5)
        self.assertNotIn("atomicAdd(&outgoing.size",text)
        self.assertEqual(text.count("native_bounds_check(NATIVE_BOUNDS_OPTICAL_SLOT,"),8)
        self.assertEqual(text.count("native_bounds_check(NATIVE_BOUNDS_OPTICAL_FACE,"),2)
        self.assertRegex(text,r"NATIVE_BOUNDS_BVH_LEAF,result.index[^\n]*\n\s*let best=precise_curved_parameter")
        self.assertRegex(text,r"let slot = encoded - 1u;\n\s*if !native_bounds_check\(NATIVE_BOUNDS_OPTICAL_SLOT")
        self.assertNotIn("fn no_global_bounds_errors",text)

    def test_real_hdr_shape_and_address_order(self):
        src=NATIVE.with_name("hdr_environment.wgsl").read_text()
        text=instrument_hdr(src)
        self.assertIn("@binding(8)",text)
        self.assertEqual(text.count("NATIVE_BOUNDS_HDR_GRID"),2)
        self.assertLess(text.index("proposal.alternate,count"),text.index("entries[i]"))
        with self.assertRaises(ValueError):
            instrument_hdr(src+"\nfn new_index(){let cell=hdr_map.entries[0u];}\n")
        with self.assertRaises(ValueError):
            instrument_hdr(src.replace("entries[first]","entries[first+1u]"))

    def test_drift_or_occupied_binding_refuses(self):
        for changed in [
            self.source+"\nfn bad_raw_index(){ let q=incoming.ids[0u]; }\n",
            self.source.replace("lights: array<Light,16>", "lights: array<Light,15>"),
            self.source+"\nfn bad_light_index(){ let q=studio.lights[0u]; }\n",
            self.source+"\nfn bad_triangle_index(){ let q=triangles[0u]; }\n",
            self.source.replace("atomicStore(&outgoing.size,1u)", "atomicStore(&outgoing.size,0u)"),
            self.source.replace("triangles[receiver].a.w", "triangles[receiver+1u].a.w"),
            self.source+"\nfn bad_size_reset(){atomicStore(&outgoing.size,0u); }\n",
            self.source.replace("array<OpticalVolume, 50>", "array<OpticalVolume, 49>"),
            self.source+"\nfn bad_optical_index(){ let q=camera.optical[0u]; }\n",
            self.source.replace("let material=camera.optical[0].planes[2];",
                                "let material=camera.optical[u32(a)].planes[2];"),
            self.source+"\nfn bad_node_index(){ let q=nodes[0u]; }\n",
            self.source+"\n@group(0) @binding(12) var<uniform> other:vec4<u32>;\n",
            self.source.replace("let i=incoming.ids[id.x];","let i=incoming.ids[id.x+1u];",1),
        ]:
            with self.assertRaises(ValueError):
                instrument(changed,self.lane)
