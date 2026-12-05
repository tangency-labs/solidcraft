import hashlib
import shutil
import struct
import tempfile
import unittest
from pathlib import Path

from check_hires import Master, _CHANNELS, _MAGIC, audit_master, large, small


def fixture(p, w=2, h=2, **changes):
    attrs = ((b"compression", b"compression", b"\0"),
             (b"channels", b"chlist", _CHANNELS),
             (b"dataWindow", b"box2i", struct.pack("<iiii", 0, 0, w - 1, h - 1)),
             (b"displayWindow", b"box2i", struct.pack("<iiii", 0, 0, w - 1, h - 1)))
    if changes.get("color"):
        attrs += ((b"lineOrder", b"lineOrder", b"\0"),
                  (b"pixelAspectRatio", b"float", struct.pack("<f", changes.get("aspect", 1.))),
                  (b"chromaticities", b"chromaticities",
                   struct.pack("<8f", .64, .33, .30, .60, .15, .06, .3127, .3290)))
    data = b"".join(n+b"\0"+t+b"\0"+struct.pack("<I", len(v))+v for n,t,v in attrs)
    head = changes.get("magic", _MAGIC) + data + b"\0"
    offsets = b"".join(struct.pack("<Q", len(head) + 8*h + y*(8+w*16) + changes.get("shift",0)) for y in range(h))
    source_alpha = changes.get("alpha", [0.0, 0.25])
    values = source_alpha + changes.get("blue", [0.0, 0.1]) + [0.0, 0.1] * 2
    rows = b"".join(struct.pack("<ii", y+changes.get("row_shift",0), w*16) + struct.pack("<8f", *values)
                    for y in range(h))
    p.write_bytes(head + offsets + rows + changes.get("tail", b""))
    return p


class FilmCheck(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.TemporaryDirectory()
        self.addCleanup(self.work.cleanup)
        self.root = Path(self.work.name)
        self.path = self.root / "sample.exr"

    def test_reads_exact_order_and_alpha(self):
        with Master(fixture(self.path)) as m:
            self.assertEqual((m.w,m.h),(2,2))
            self.assertEqual([x[:,3].tolist() for x in m.rows()], [[0.0,.25]] * 2)

    def test_rejects_bad_tag_offsets_row_and_tail_under_optimization(self):
        for kwargs in ({"magic": b"_invalid"}, {"shift":1}, {"row_shift":1}, {"tail":b"x"},
                       {"h":8641}, {"w":15361}, {"alpha":[0.0,1.25]}, {"blue":[0.0,float("nan")]}):
            with self.subTest(kwargs=kwargs), self.assertRaises(ValueError):
                with Master(fixture(self.path, **kwargs)) as m:
                    list(m.rows())

    def test_large_validation_catches_rgb_hidden_behind_zero_coverage(self):
        fixture(self.path, blue=[.1,.1])
        with self.assertRaisesRegex(ValueError, "zero-coverage"):
            large(self.path, (2,2))

    def test_raw_master_accepts_fractional_alpha_and_checks_digest(self):
        fixture(self.path, color=True, alpha=[0., .375], blue=[0., 4.])
        sha = hashlib.sha256(self.path.read_bytes()).hexdigest()
        report = audit_master(self.path, (2, 2), sha)
        self.assertEqual(report["fractional_coverage"], 2)
        self.assertEqual(report["max_rgb"], 4.)
        self.assertTrue(report["trusted_sha256_checked"])
        with self.assertRaisesRegex(ValueError, "trusted SHA"):
            audit_master(self.path, (2, 2), "0" * 64)

    def test_raw_master_refuses_missing_color_wrong_aspect_and_hidden_rgb(self):
        for kwargs, error in (
            ({}, "declared linear sRGB"),
            ({"color": True, "aspect": 2.}, "square pixels"),
            ({"color": True, "blue": [.1, .1]}, "zero-coverage"),
        ):
            with self.subTest(kwargs=kwargs), self.assertRaisesRegex(ValueError, error):
                audit_master(fixture(self.path, **kwargs), (2, 2))

    def test_fractional_coverage_and_exact_pair(self):
        # Pretend tiled passes were staged independently; one changed 1x file
        # must fail even when the 2x reconstruction itself is exact.
        ref = fixture(self.root / "mono-sampled-grid.exr")
        shutil.copyfile(ref, self.root / "tiled-sampled-grid.exr")
        shutil.copyfile(ref, self.root / "mono-1x.exr")
        shutil.copyfile(ref, self.root / "tiled-1x.exr")
        pixel = struct.pack("<4f", .125, .05, .05, .05)
        data = b""
        for n,t,v in ((b"compression",b"compression",b"\0"),(b"channels",b"chlist",_CHANNELS),
                      (b"dataWindow",b"box2i",bytes(16)),(b"displayWindow",b"box2i",bytes(16))):
            data += n+b"\0"+t+b"\0"+struct.pack("<I",len(v))+v
        head = _MAGIC+data+b"\0"
        (self.root/"tiled-2x.exr").write_bytes(head+struct.pack("<Qii",len(head)+8,0,16)+pixel)
        self.assertEqual(small(self.root)["pixels_checked"], 1)
        with (self.root/"tiled-1x.exr").open("ab") as mistyped:
            mistyped.write(b"x")
        with self.assertRaisesRegex(ValueError, "evidence differs"):
            small(self.root)


if __name__ == "__main__":
    unittest.main()
