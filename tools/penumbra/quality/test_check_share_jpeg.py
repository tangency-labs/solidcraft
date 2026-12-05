import hashlib
import os
from pathlib import Path
import tempfile
import unittest

from PIL import Image, ImageCms

from check_share_jpeg import inspect


class ShareJpegTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name) / "crop.jpg"
        self.srgb = ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes()

    def save(self, profile=None, exif=None, mode="RGB"):
        image = Image.new(mode, (64, 32))
        options = {}
        if profile is not None:
            options["icc_profile"] = profile
        if exif is not None:
            options["exif"] = exif
        image.save(self.path, format="JPEG", **options)

    def test_share_jpeg_is_decoded_with_pinned_color_and_bytes(self):
        self.save(self.srgb)
        report = inspect(self.path, (64, 32), hashlib.sha256(self.path.read_bytes()).hexdigest(),
                         hashlib.sha256(self.srgb).hexdigest())
        self.assertTrue(report["delivery_checks_passed"])
        self.assertIn("not a tone-map", report["qualification"])

    def test_missing_color_or_wrong_size_is_rejected(self):
        self.save()
        with self.assertRaisesRegex(ValueError, "no embedded ICC"):
            inspect(self.path, (64, 32))
        with self.assertRaisesRegex(ValueError, "dimensions differ"):
            inspect(self.path, (32, 64))

    def test_profile_that_is_valid_for_lab_is_not_rgb(self):
        lab = ImageCms.ImageCmsProfile(ImageCms.createProfile("LAB")).tobytes()
        self.save(lab)
        with self.assertRaisesRegex(ValueError, "ICC input color space"):
            inspect(self.path, (64, 32))

    @unittest.skipUnless(hasattr(os, "mkfifo"), "POSIX named pipes")
    def test_named_pipe_is_refused_without_waiting_for_a_writer(self):
        os.mkfifo(self.path)
        with self.assertRaisesRegex(ValueError, "bounded regular JPEG"):
            inspect(self.path, (64, 32))

    def test_phone_viewer_rotation_conflict_fails(self):
        exif = Image.Exif()
        exif[274] = 6
        self.save(self.srgb, exif)
        with self.assertRaisesRegex(ValueError, "orientation"):
            inspect(self.path, (64, 32))

    def test_grayscale_with_rgb_profile_fails(self):
        self.save(self.srgb, mode="L")
        with self.assertRaisesRegex(ValueError, "expected RGB"):
            inspect(self.path, (64, 32))

    def test_appended_second_jpeg_with_final_eoi_fails(self):
        self.save(self.srgb)
        image = self.path.read_bytes()
        self.path.write_bytes(image + image)
        with self.assertRaisesRegex(ValueError, "trailing data"):
            inspect(self.path, (64, 32))

    def test_eoi_inside_metadata_and_multiple_progressive_scans(self):
        image = Image.new("RGB", (64, 32), (18, 83, 171))
        image.save(self.path, format="JPEG", progressive=True, icc_profile=self.srgb)
        blob = self.path.read_bytes()
        # Insert a valid COM segment carrying the EOI byte pattern as data.
        self.path.write_bytes(blob[:2] + b"\xff\xfe\x00\x06X\xff\xd9Y" + blob[2:])
        self.assertTrue(inspect(self.path, (64, 32))["delivery_checks_passed"])

    def test_byte_and_icc_pin_mismatches_and_truncation_fail(self):
        self.save(self.srgb)
        with self.assertRaisesRegex(ValueError, "JPEG does not match"):
            inspect(self.path, (64, 32), sha256="0" * 64)
        with self.assertRaisesRegex(ValueError, "ICC does not match"):
            inspect(self.path, (64, 32), icc_sha256="0" * 64)
        self.path.write_bytes(self.path.read_bytes()[:-2])
        with self.assertRaisesRegex(ValueError, "end-of-image"):
            inspect(self.path, (64, 32))


if __name__ == "__main__":
    unittest.main()
