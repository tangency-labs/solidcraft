"""Linux dependency sections for the app, standalone CLI and std-only launcher."""
import json
import os
import runpy
import tempfile
import unittest
import zlib
from pathlib import Path
from unittest.mock import patch

AUDIT = runpy.run_path(str(Path(__file__).resolve().parents[1] / "linux/audit.py"))
TREE = """0|solidcraft v1.0.0 (/build/app)
1|desktop v2.0.0
1|solidcraft-cli v1.0.0 (/build/cli)
2|shared v3.0.0 (https://example.org/shared#12345678)

0|solidcraft-cli v1.0.0 (/build/cli) (*)
"""


class LinuxAudit(unittest.TestCase):
    def test_separate_graphs(self):
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, CROSS_TARGET="aarch64-unknown-linux-gnu"):
            def read(program):
                return json.loads(zlib.decompress((Path(tmp) / program).read_bytes()))["packages"]

            build = TREE.replace("1|desktop", "1|derive v1.0.0 (proc-macro)\n1|desktop")
            with patch("subprocess.check_output", side_effect=[build, TREE]) as cargo:
                AUDIT["write_sections"](Path(tmp))
            for call in cargo.call_args_list:
                self.assertEqual(call.args[0][-2:], ["--target", "aarch64-unknown-linux-gnu"])
            app = read("solidcraft")
            cli = read("solidcraft-cli")
            launcher = read("solidcraft-cli-bundle")
            self.assertEqual([p["name"] for p in app], ["derive", "desktop", "shared", "solidcraft", "solidcraft-cli"])
            self.assertEqual(app[0]["kind"], "build")
            self.assertEqual(app[3]["dependencies"], [0, 1, 4])
            self.assertEqual(app[4]["dependencies"], [2])
            self.assertEqual([p["name"] for p in cli], ["shared", "solidcraft-cli"])
            self.assertEqual(cli[0]["source"], "git")
            self.assertEqual(cli[1]["dependencies"], [0])
            self.assertEqual(launcher, [dict(name="solidcraft-cli", version="1.0.0", source="local", root=True)])
            for packages in (app, cli, launcher):
                self.assertEqual(sum(p.get("root", False) for p in packages), 1)
                self.assertNotIn("/build", json.dumps(packages))

    def test_broken_tree_cannot_silently_drop_dependencies(self):
        with self.assertRaises(ValueError):
            AUDIT["parse_tree"](["0|solidcraft v1.0.0 (/app)", "2|extra v1.0.0"])


if __name__ == "__main__":
    unittest.main()
