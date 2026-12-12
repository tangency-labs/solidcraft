#!/usr/bin/env python3
"""Tests for solidcore_publish.py: run `python3 -I scripts/ci/test_solidcore_publish.py`."""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from solidcore_publish import publish_order  # noqa: E402


def dep(name, kind=None, req="^1", path=True):
    d = {"name": name, "kind": kind, "req": req}
    if path:
        d["path"] = f"/ws/crates/{name}"
    return d


def metadata(packages, extra_members=()):
    """packages: {name: (deps, publish)}; every name is a workspace member."""
    pkgs = [
        {"name": n, "id": f"path+file:///ws/crates/{n}#{n}@1.0.0", "dependencies": d, "publish": p}
        for n, (d, p) in packages.items()
    ]
    return {"packages": pkgs, "workspace_members": [p["id"] for p in pkgs] + list(extra_members)}


class PublishOrder(unittest.TestCase):
    def test_a_new_crate_the_kernel_depends_on_is_published_first(self):
        meta = metadata({
            "solidcore": ([dep("solidcore-blend"), dep("solidcore-kernel")], None),
            "solidcore-blend": ([dep("solidcore-kernel"), dep("solidcore-kernel", "dev")], None),
            "solidcore-kernel": ([dep("solidcore-failure")], None),
            "solidcore-failure": ([], None),
        })
        self.assertEqual(
            publish_order(meta),
            ["solidcore-failure", "solidcore-kernel", "solidcore-blend", "solidcore"],
        )

    def test_crates_the_facade_does_not_need_are_left_out(self):
        meta = metadata({
            "solidcore": ([dep("solidcore-kernel"), dep("goldens", "dev", req="*")], None),
            "solidcore-kernel": ([dep("thiserror", path=False)], None),
            "goldens": ([dep("solidcore")], []),
            "cad-values": ([], None),
        })
        self.assertEqual(publish_order(meta), ["solidcore-kernel", "solidcore"])

    def test_a_versioned_dev_dependency_is_published_too(self):
        meta = metadata({
            "solidcore": ([dep("fixtures", "dev")], None),
            "fixtures": ([], None),
        })
        self.assertEqual(publish_order(meta), ["fixtures", "solidcore"])

    def test_build_dependencies_count(self):
        meta = metadata({
            "solidcore": ([dep("gen", "build")], None),
            "gen": ([], None),
        })
        self.assertEqual(publish_order(meta), ["gen", "solidcore"])

    def test_needing_an_unpublishable_crate_is_an_error(self):
        meta = metadata({
            "solidcore": ([dep("solidcore-tess")], None),
            "solidcore-tess": ([], []),
        })
        with self.assertRaisesRegex(ValueError, "solidcore-tess has publish = false, but solidcore"):
            publish_order(meta)

    def test_a_cycle_is_an_error(self):
        meta = metadata({
            "solidcore": ([dep("a")], None),
            "a": ([dep("solidcore")], None),
        })
        with self.assertRaisesRegex(ValueError, "cycle: solidcore -> a -> solidcore"):
            publish_order(meta)

    def test_a_missing_root_is_an_error(self):
        with self.assertRaisesRegex(ValueError, "not a workspace member: solidcore"):
            publish_order(metadata({"other": ([], None)}))


if __name__ == "__main__":
    unittest.main(verbosity=2)
