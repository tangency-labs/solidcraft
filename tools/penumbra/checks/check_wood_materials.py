"""Portable CPU contract checks for the wood material import preparer."""
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

from PIL import Image, PngImagePlugin

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import wood_materials as w


class WoodTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.manifest = self.root / "plan.json"
        self.inventory = self.root / "inventory.json"
        self.out = self.root / "ready"
        self.plan = dict(version=1, setup="Wood fixture", fiber_axis=[1, 0, 0], cuts={})
        rows = []
        for i, cut in enumerate(w.CUTS):
            normal = [0, 0, 1] if i == 0 else [1, 0, 0]
            m = dict(repeat_mm=[80, 120], map_grain="v" if i == 0 else None,
                     world_origin=[1, 2, 3], world_normal=normal, world_u=None if i == 0 else [0, 1, 0],
                     body_index=i, body_name=f"Body {i}", stable_target={"feature": 42 + i},
                     source={"author": "Procedural test fixture", "source": "https://example.invalid/fixture", "license": "CC0-1.0"},
                     normal_strength=0.8, maps={})
            for role, mode, color in [(w.ROLES[0], "RGB", (81 + i, 51, 41)),
                                       (w.ROLES[1], "RGB", (120 + i, 109, 249)),
                                       (w.ROLES[2], "L", 108 + i)]:
                p = self.root / f"{cut}-{role}.png"
                Image.new(mode, (64, 64), color).save(p)
                m["maps"][role] = dict(file=p.name, sha256=w.digest(p.read_bytes()), encoding=role)
            self.plan["cuts"][cut] = m
            rows.append(dict(name=m["body_name"], ordinal=i, stable_target=m["stable_target"],
                             opacity=1.0, face_appearances=0))
        self.inventory.write_text(json.dumps({"bodies": rows}))

    def apply(self):
        self.manifest.write_text(json.dumps(self.plan))
        return w.prepare(self.root, self.manifest, self.inventory, self.out)

    def test_staged_map_refuses_symlink_and_fifo_without_output(self):
        item = self.plan["cuts"]["end"]["maps"]["normal_opengl"]
        path = self.root / item["file"]
        real = path.with_suffix(".original.png")
        path.rename(real)
        path.symlink_to(real)
        with self.assertRaisesRegex(ValueError, "bounded regular file"):
            self.apply()
        self.assertFalse(self.out.exists())
        path.unlink()
        os.mkfifo(path)
        with self.assertRaisesRegex(ValueError, "bounded regular file"):
            self.apply()
        self.assertFalse(self.out.exists())

    def test_snapshot_detects_same_size_in_place_change(self):
        path = self.root / "changing.bin"
        path.write_bytes(b"old")
        actual_fstat = os.fstat
        calls = 0

        def changed_before_second_stat(fd):
            nonlocal calls
            calls += 1
            if calls == 2:
                path.write_bytes(b"new")
                # Deliberately keep size equal, but make the timestamp
                # difference deterministic even on coarse filesystems.
                info = actual_fstat(fd)
                os.utime(path, ns=(info.st_atime_ns, info.st_mtime_ns + 10**9))
            return actual_fstat(fd)

        with patch.object(w.os, "fstat", changed_before_second_stat):
            with self.assertRaisesRegex(ValueError, "changed while preparing"):
                w.read_bounded(path, 3)

    def test_exact_pins_right_handed_frames_and_independent_maps(self):
        receipt = self.apply()
        side = json.loads((self.out / "side-import.json").read_text())
        end = json.loads((self.out / "end-import.json").read_text())
        self.assertEqual(side["frame"]["u"], [0, -80, 0])
        self.assertEqual(side["frame"]["v"], [120, 0, 0])
        self.assertEqual(end["frame"]["u"], [0, 80, 0])
        self.assertEqual(end["frame"]["v"], [0, 0, 120])
        self.assertEqual(side["name"], end["name"])
        for key, call in (("side", side), ("end", end)):
            for role, v in call["maps"].items():
                actual = hashlib.sha256(Path(v["path"]).read_bytes()).hexdigest()
                self.assertEqual(v["expected_sha256"], actual)
                self.assertEqual(receipt["cuts"][key]["prepared_sha256"][role], actual)

    def test_never_replaces_output(self):
        self.apply()
        before = (self.out / "receipt.json").read_bytes()
        with self.assertRaises(FileExistsError):
            self.apply()
        self.assertEqual((self.out / "receipt.json").read_bytes(), before)

    def test_rejects_reuse_of_side_scan_for_end(self):
        self.plan["cuts"]["end"]["maps"] = self.plan["cuts"]["side"]["maps"]
        with self.assertRaisesRegex(ValueError, "both cuts"):
            self.apply()
        self.assertFalse(self.out.exists())

    def test_refuses_stale_inventory(self):
        self.plan["cuts"]["end"]["stable_target"] = {"feature": 433}
        with self.assertRaisesRegex(ValueError, "stale or ambiguous"):
            self.apply()
        self.assertFalse(self.out.exists())

    def test_assigned_axis_cannot_turn_side_grain_into_end_grain(self):
        self.plan["cuts"]["end"]["world_normal"] = [0, 0, 1]
        with self.assertRaisesRegex(ValueError, "parallel"):
            self.apply()
        self.assertFalse(self.out.exists())

    def test_refuses_bad_source_or_encoding_pin(self):
        m = self.plan["cuts"]["side"]["maps"][w.ROLES[1]]
        m["sha256"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            self.apply()
        m["sha256"] = w.digest((self.root / m["file"]).read_bytes())
        m["encoding"] = "normal_directx"
        with self.assertRaisesRegex(ValueError, "encoding"):
            self.apply()
        self.assertFalse(self.out.exists())

    def test_refuses_nonlinear_data_map_without_explicit_override(self):
        raw = PngImagePlugin.PngInfo()
        raw.add(b"sRGB", b"\x00")
        m = self.plan["cuts"]["side"]["maps"][w.ROLES[2]]
        p = self.root / m["file"]
        Image.new("L", (64, 64), 100).save(p, pnginfo=raw)
        m["sha256"] = w.digest(p.read_bytes())
        with self.assertRaisesRegex(ValueError, "nonlinear"):
            self.apply()
        m["strip_srgb_tag"] = True
        result = self.apply()
        self.assertEqual(result["cuts"]["side"]["explicitly_stripped_tags"], [w.ROLES[2]])

    def test_end_grain_crop_validates_exported_normals_and_preserves_metric_frame(self):
        item = self.plan["cuts"]["end"]
        item["repeat_mm"] = [19, 37]  # explicitly calibrated repeat of the accepted crop
        item["world_origin"] = [11, -7, 42]
        mask_file = self.root / "end-opacity.png"
        Image.new("L", (64, 64), 255).save(mask_file)
        box = [13, 19, 37, 51]
        item["opaque_crop"] = dict(box_px=box, opacity_file=mask_file.name,
                                   opacity_sha256=w.digest(mask_file.read_bytes()))
        normal = item["maps"]["normal_opengl"]
        path = self.root / normal["file"]
        image = Image.new("RGB", (64, 64), (128, 128, 255))
        image.paste((128, 128, 0), tuple(box))
        image.save(path)
        normal["sha256"] = w.digest(path.read_bytes())
        with self.assertRaisesRegex(ValueError, "prepared normal map"):
            self.apply()
        self.assertFalse(self.out.exists())

        # Conversely, unused border texels cannot veto a usable crop.
        image = Image.new("RGB", (64, 64), (128, 128, 0))
        image.paste((130, 126, 255), tuple(box))
        image.save(path)
        normal["sha256"] = w.digest(path.read_bytes())
        result = self.apply()
        call = json.loads((self.out / "end-import.json").read_text())
        self.assertEqual(call["frame"], {"origin": [11, -7, 42], "u": [0, 19, 0], "v": [0, 0, 37]})
        self.assertEqual(result["cuts"]["end"]["dimensions"], [24, 32])
        for role, meta in call["maps"].items():
            with Image.open(meta["path"]) as fitted:
                self.assertEqual(fitted.size, (24, 32))
                if role == "normal_opengl":
                    self.assertEqual(fitted.getpixel((0, 0)), (130, 126, 255))

    def test_crop_guard_rejects_background_then_pins_opacity_proof(self):
        p = self.root / "opacity.png"
        mask = Image.new("L", (64, 64), 255)
        mask.putpixel((0, 0), 254)
        mask.save(p)
        d = dict(box_px=[0, 0, 64, 64], opacity_file=p.name, opacity_sha256=w.digest(p.read_bytes()))
        self.plan["cuts"]["end"]["opaque_crop"] = d
        with self.assertRaisesRegex(ValueError, "transparent"):
            self.apply()
        self.assertFalse(self.out.exists())
        d["box_px"] = [8, 8, 56, 56]
        result = self.apply()
        self.assertEqual(result["cuts"]["end"]["dimensions"], [48, 48])
        self.assertEqual(result["cuts"]["end"]["opaque_crop"]["opacity_sha256"], d["opacity_sha256"])


if __name__ == "__main__":
    unittest.main()
