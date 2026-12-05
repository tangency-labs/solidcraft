import struct
import unittest

from optical_camera_dispatch_receipt import qualify_dispatch
from optical_saved_camera_receipt import DIMS, FILM, check_capture
from test_optical_saved_camera_receipt import fixture


class DispatchReceiptTests(unittest.TestCase):
    def setUp(self):
        pins,data = fixture(lens=.125)
        self.capture = check_capture(pins,**data)
        raw = bytearray(data["uniforms"])
        # Independent fixture writes match Run::reset_tile + Run::pass.
        struct.pack_into("<2I",raw,DIMS,8,6)
        struct.pack_into("<I",raw,DIMS+12,7)
        struct.pack_into("<2I",raw,FILM+8,12,8)
        self.raw = bytes(raw)
        self.args = dict(sampled_window=(12,8,8,6),output_xy=(7,5),phase=(1,0),
                         scale=2,sample_ordinal=7,actual_triangles_sha256=pins.triangles,
                         actual_tree_sha256=pins.tree,actual_frame_sha256=pins.frame)

    def test_exact_native_dispatch_and_2x_full_grid_address(self):
        got = qualify_dispatch(self.capture,self.raw,**self.args)
        self.assertEqual((got.native_sample_xy,got.full_sampled_pixel,got.sample_ordinal),
                         ((15,10),415,7))

    def test_sampler_aperture_seed_film_and_ordinal_substitution_refuse(self):
        for offset in (28,92,DIMS+8,DIMS+12,FILM,FILM+8):
            raw = bytearray(self.raw)
            raw[offset:offset+4] = bytes(4)
            with self.subTest(offset=offset), self.assertRaisesRegex(ValueError,"modified"):
                qualify_dispatch(self.capture,bytes(raw),**self.args)

    def test_scene_tree_and_rebase_cannot_be_substituted(self):
        for field in ("actual_triangles_sha256","actual_tree_sha256","actual_frame_sha256"):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError,"scene, tree or coordinate"):
                qualify_dispatch(self.capture,self.raw,**{**self.args,field:"0"*64})

    def test_grid_refuses_unserved_addresses(self):
        for override in (dict(phase=(2,0)),dict(phase=(0,True)),dict(output_xy=(6,7)),dict(scale=3)):
            with self.subTest(override=override), self.assertRaises(ValueError):
                qualify_dispatch(self.capture,self.raw,**{**self.args,**override})
