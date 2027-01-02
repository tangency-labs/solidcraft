"""Flatpak bundle permissions and failure paths for desktop package probes."""
import base64
import importlib.util
import itertools
import json
import os
import struct
import subprocess
import tempfile
import zlib
from pathlib import Path
import unittest
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("flatpak_smoke", ROOT / "packaging/linux/flatpak-smoke.py")
SMOKE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SMOKE)
SNAP_SPEC = importlib.util.spec_from_file_location("snap_smoke", ROOT / "packaging/linux/snap-smoke.py")
SNAP = importlib.util.module_from_spec(SNAP_SPEC)
SNAP_SPEC.loader.exec_module(SNAP)


def healthy_replies():
    return [
        {"id": 1, "ok": True, "result": {"renderer": "gpu", "viewport": [250, 126, 1000, 700]}},
        {"id": 2, "ok": True, "result": {"feature": 1, "bodies": ["Body1"]}},
        {"id": 3, "ok": True, "result": {
            "timeline": [{"error": None}],
            "bodies": [{"volume_mm3": 20 * 30 * 10, "bbox": {"min": [0, 0, 0], "max": [30, 20, 10]}}],
        }},
    ]


def output(replies):
    return "\n".join(json.dumps(reply) for reply in replies)


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(data, zlib.crc32(kind)))


def rgba_png(width, height, rows):
    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


class Control:
    """A control connection whose first frame can arrive after the port opens."""
    def __init__(self, viewports):
        self.viewports = iter(viewports)
        self.requests = []
        self.settimeout = Mock()

    def __enter__(self):
        return self

    def __exit__(self, *args):
        pass

    def makefile(self, mode):
        return self

    def write(self, data):
        self.requests.append(json.loads(data))

    def flush(self):
        pass

    def readline(self):
        request = self.requests[-1]
        index = request["id"] - 1
        reply = healthy_replies()[index] if index < 3 else {"id": request["id"], "ok": True, "result": {}}
        if index == 0:
            reply["result"]["viewport"] = next(self.viewports)
        return json.dumps(reply) + "\n"


class FlatpakSite(unittest.TestCase):
    def test_pages_requires_summaries_and_signatures_before_advertising_the_feed(self):
        # Exercise the publication script with no earlier feed and no bundles in this
        # release. Simulate a successful build-update-repo that left one file empty.
        driver = r"""
gh() { if [[ $* == *published_at* ]]; then echo "$RELEASE_TAG"; fi; }
curl() { return 1; }
gpg() { if [[ $* == *--dearmor* ]]; then cat; else return 1; fi; }
ostree() {
    case "$2" in
        init) return 0 ;;
        refs) return 0 ;;
        *) return 1 ;;
    esac
}
flatpak() {
    [[ $1 == build-update-repo ]] || return 1
    printf '%s\n' "$@" >>"$FLATPAK_ARGS"
    for name in summary summary.idx summary.sig summary.idx.sig; do
        if [[ $name == "$EMPTY" ]]; then
            : > "${!#}/$name"
        else
            echo data > "${!#}/$name"
        fi
    done
}
source "$0" "$1"
"""
        for empty in ("summary", "summary.idx", "summary.sig", "summary.idx.sig", ""):
            with self.subTest(empty=empty), tempfile.TemporaryDirectory() as tmp:
                site = Path(tmp) / "site"
                (site / "app").mkdir(parents=True)
                for page in ("index.html", "app/index.html"):
                    (site / page).write_text("ok")
                args = Path(tmp) / "flatpak-args"
                result = subprocess.run(
                    ["bash", "-c", driver, ROOT / "packaging/flatpak-site.sh", site],
                    env=dict(os.environ, TMPDIR=tmp, RELEASE_TAG="v1.0.0", EMPTY=empty,
                             GITHUB_REPOSITORY="test/repo", PAGES_BASE_URL="https://example.org",
                             FLATPAK_SIGNING_FPR="TESTKEY", FLATPAK_ARGS=str(args)),
                    capture_output=True, text=True,
                )
                self.assertEqual(result.returncode == 0, not empty, result.stderr)
                meta = site / "flatpak/solidcraft.flatpakrepo"
                self.assertEqual(meta.exists(), not empty)
                if empty:
                    self.assertIn(empty, result.stderr)
                    continue
                self.assertIn("--gpg-sign=TESTKEY", args.read_text())
                self.assertIn("Url=https://example.org/flatpak/repo/", meta.read_text())
                gpg_key = next(line.split("=", 1)[1]
                               for line in meta.read_text().splitlines()
                               if line.startswith("GPGKey="))
                key = (site / "flatpak/solidcraft.gpg").read_bytes()
                self.assertTrue(key)
                self.assertEqual(base64.b64decode(gpg_key), key)


class BundlePermissions(unittest.TestCase):
    def test_hosted_ai_can_connect_and_store_api_keys(self):
        manifest = ROOT / "packaging/linux/flatpak/io.tangencylabs.solidcraft.bundle.yml"
        finish_args = manifest.read_text().split("finish-args:\n", 1)[1].split("\nmodules:", 1)[0]
        permissions = {line.strip()[2:] for line in finish_args.splitlines()
                       if line.strip().startswith("- ")}
        for permission in ("--share=network", "--talk-name=org.freedesktop.secrets"):
            with self.subTest(permission=permission):
                self.assertIn(permission, permissions)


class SnapStartup(unittest.TestCase):
    def setUp(self):
        self.app = Mock()
        self.app.poll.return_value = None
        self.frame = Mock()
        self.frame.read_bytes.return_value = rgba_png(2, 2, b"\x00" + bytes([255, 0, 0, 255, 0, 255, 0, 255])
                                                      + b"\x00" + bytes([0, 0, 255, 255, 255, 255, 255, 255]))

    def drive(self, control, times=None):
        with patch.object(SNAP.socket, "create_connection", return_value=control), \
                patch.object(SNAP.time, "sleep"), \
                patch.object(SNAP.time, "monotonic", side_effect=times, return_value=0):
            return SNAP.drive(self.app, 18839, self.frame)

    def test_control_opens_before_first_frame(self):
        control = Control([None, [250, 126, 1000, 700]])
        renderer, statistics = self.drive(control)
        self.assertEqual(renderer, "gpu")
        self.assertEqual(statistics["nonblack"], 4)
        self.assertEqual([request["method"] for request in control.requests], [
            "ui.inspect", "ui.inspect", "engine.execute", "document.inspect", "ui.screenshot", "app.quit"
        ])

    def test_ready_startup_does_not_wait(self):
        control = Control([[250, 126, 1000, 700]])
        self.drive(control)
        self.assertEqual(sum(r["method"] == "ui.inspect" for r in control.requests), 1)

    def test_missing_first_frame_times_out_before_modelling(self):
        control = Control(itertools.repeat(None))
        with self.assertRaisesRegex(RuntimeError, "viewport"):
            self.drive(control, [0, 0, 0, 61])
        self.assertTrue(all(r["method"] == "ui.inspect" for r in control.requests))

    def test_app_exit_while_waiting_for_frame_fails_before_modelling(self):
        control = Control(itertools.repeat(None))
        self.app.poll.side_effect = [None, None, 7]
        self.app.returncode = 7
        with self.assertRaisesRegex(RuntimeError, "exited"):
            self.drive(control)
        self.assertTrue(all(r["method"] == "ui.inspect" for r in control.requests))

    def test_failed_control_response_does_not_retry_or_model(self):
        control = Control([None])
        control.readline = Mock(return_value=json.dumps({"id": 1, "ok": False, "error": "startup failure"}) + "\n")
        with self.assertRaisesRegex(ValueError, "ui.inspect"):
            self.drive(control)
        self.assertEqual([r["method"] for r in control.requests], ["ui.inspect"])

    def test_read_timeout_uses_remaining_readiness_deadline_then_restores_operation_timeout(self):
        control = Control([None, [250, 126, 1000, 700]])
        self.drive(control, [0, 0, 20, 50])
        self.assertEqual([call.args[0] for call in control.settimeout.call_args_list], [40, 10, 60])

    def test_closed_or_malformed_control_fails_before_modelling(self):
        for response, error in [("", RuntimeError), ("not json\n", ValueError),
                                (json.dumps({"id": 9, "ok": True}) + "\n", ValueError)]:
            with self.subTest(response=response):
                control = Control([None])
                control.readline = Mock(return_value=response)
                with self.assertRaises(error):
                    self.drive(control)
                self.assertEqual([r["method"] for r in control.requests], ["ui.inspect"])


class DesktopProbe(unittest.TestCase):
    def test_real_presented_frame_is_required_not_just_responsive_control(self):
        black = rgba_png(2, 2, b"\x00" + bytes([0, 0, 0, 255]) * 2 + b"\x00" + bytes([0, 0, 0, 255]) * 2)
        with self.assertRaisesRegex(ValueError, "blank presented frame"):
            SMOKE.frame_statistics(black)
        # Independently encoded two rows: red/green, blue/white.
        colour = rgba_png(2, 2, b"\x00" + bytes([255, 0, 0, 255, 0, 255, 0, 255])
                          + b"\x00" + bytes([0, 0, 255, 255, 255, 255, 255, 255]))
        self.assertEqual(SMOKE.frame_statistics(colour), {"width": 2, "height": 2, "nonblack": 4, "pixels": 4})
        # Same pixels encoded with PNG Sub filtering (not a second decoder).
        sub = rgba_png(2, 2, b"\x01" + bytes([255, 0, 0, 255, 1, 255, 0, 0])
                       + b"\x01" + bytes([0, 0, 255, 255, 255, 255, 0, 0]))
        self.assertEqual(SMOKE.frame_statistics(sub), SMOKE.frame_statistics(colour))

    def test_frame_byte_dimensions_and_decompression_are_bounded(self):
        with self.assertRaisesRegex(ValueError, "dimensions"):
            SMOKE.frame_statistics(rgba_png(SMOKE.MAX_PIXELS + 1, 1, b""))
        with self.assertRaisesRegex(ValueError, "decompressed size"):
            SMOKE.frame_statistics(rgba_png(1, 1, b"\x00" * 10000))
        truncated = rgba_png(1, 1, b"\x00\xff\x00\x00\xff")[:-1]
        with self.assertRaises(ValueError):
            SMOKE.frame_statistics(truncated)

    def test_ui_thread_and_independent_box_measurement_are_required(self):
        replies = healthy_replies()
        self.assertEqual(SMOKE.validate_replies(output(replies)), "gpu")
        replies[2]["result"]["bodies"][0]["volume_mm3"] = 5900
        with self.assertRaises(ValueError):
            SMOKE.validate_replies(output(replies))

    def test_cli_version_or_partial_control_output_is_not_desktop_success(self):
        with self.assertRaises(ValueError):
            SMOKE.validate_replies("solidcraft-cli 0.3.0\n")
        with self.assertRaises(ValueError):
            SMOKE.validate_replies(output(healthy_replies()[:1]))

    def test_startup_without_viewport_or_failed_feature_is_not_success(self):
        for failure in ["viewport", "feature", "control", "bounds"]:
            with self.subTest(failure=failure):
                replies = healthy_replies()
                if failure == "viewport":
                    replies[0]["result"]["viewport"][2] = 0
                elif failure == "feature":
                    replies[2]["result"]["timeline"][0]["error"] = "operation failed"
                elif failure == "control":
                    replies[1] = {"id": 2, "ok": False, "error": "startup failure"}
                else:
                    replies[2]["result"]["bodies"][0]["bbox"]["max"][0] = 29
                with self.assertRaises(ValueError):
                    SMOKE.validate_replies(output(replies))


if __name__ == "__main__":
    unittest.main()
