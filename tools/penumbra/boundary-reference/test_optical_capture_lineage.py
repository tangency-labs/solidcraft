from dataclasses import replace
from hashlib import sha256
import struct
import unittest

from optical_capture_lineage import rebase_frame, verify_projection_reuse
from optical_saved_camera_receipt import CapturePins, check_capture
from test_optical_saved_camera_receipt import fixture


def refresh(data):
    pins = CapturePins(*(sha256(v).hexdigest() for v in data.values()))
    return check_capture(pins,**data)


class ProjectionReuseTests(unittest.TestCase):
    def setUp(self):
        _,self.data = fixture(lens=.125)
        self.data["frame"] = rebase_frame((11.,12.,13.),1)
        self.authored = refresh(self.data)
        self.args = dict(trusted_authored=self.authored.pins,authored_frame=self.data["frame"],
                         probe_frame=self.data["frame"])

    def test_equal_saved_projection_on_other_scene_is_diagnostic(self):
        raw = bytearray(self.data["uniforms"])
        struct.pack_into("<f",raw,60,8.)  # a finite-light count is not camera provenance
        frame = rebase_frame((11.,12.,13.),2)
        probe = refresh({**self.data,"frame":frame,"document":b"new diagnostic scene",
                         "uniforms":bytes(raw)})
        self.assertEqual(verify_projection_reuse(self.authored,probe,**{**self.args,"probe_frame":frame}).status,
                         "authored-projection-on-separate-diagnostic-scene")

    def test_unchanged_scope_preserves_authored_label_without_admission_claim(self):
        self.assertEqual(verify_projection_reuse(self.authored,self.authored,**self.args).status,
                         "authored-projection-same-capture-scope")

    def test_substituted_fields_refuse_even_with_new_valid_pins(self):
        for offset,replacement in ((0,1.),(28,0.),(44,17.),(92,.25)):
            raw = bytearray(self.data["uniforms"])
            struct.pack_into("<f",raw,offset,replacement)
            with self.subTest(offset=offset), self.assertRaisesRegex(ValueError,"substituted"):
                verify_projection_reuse(self.authored,refresh({**self.data,"uniforms":bytes(raw)}),
                                        **self.args)

    def test_fitted_camera_cannot_self_claim_authorship_or_fake_frame(self):
        with self.assertRaisesRegex(ValueError,"authored-shot"):
            verify_projection_reuse(self.authored,self.authored,**{
                **self.args,"trusted_authored":replace(self.authored.pins,document="0"*64)})
        with self.assertRaisesRegex(ValueError,"does not bind"):
            verify_projection_reuse(self.authored,self.authored,**{
                **self.args,"probe_frame":rebase_frame((1.,2.,3.),1)})
        shifted = rebase_frame((11.,12.,13.125),2)
        with self.assertRaisesRegex(ValueError,"different coordinate"):
            verify_projection_reuse(self.authored,refresh({**self.data,"frame":shifted}),
                                    **{**self.args,"probe_frame":shifted})
