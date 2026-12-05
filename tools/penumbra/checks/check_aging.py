#!/usr/bin/env python3
"""Compare native ordered-aging masters with independent part masks from alpha."""
import argparse
import json
from pathlib import Path
import unittest

import numpy as np
from check_hires import Master

def pixels(path):
    master = Master(path)
    try:
        return np.stack(list(master.rows()))
    finally:
        master.close()

def components(mask):
    remaining = set(zip(*np.nonzero(mask)))
    groups = []
    while remaining:
        todo = [remaining.pop()]
        group = []
        while todo:
            y, x = todo.pop()
            group.append((y, x))
            for n in ((y-1,x),(y+1,x),(y,x-1),(y,x+1)):
                if n in remaining:
                    remaining.remove(n)
                    todo.append(n)
        assert len(group) > 40
        groups.append(tuple(zip(*group)))
    return sorted(groups,key=lambda g: (float(np.mean(g[0]))//20,float(np.mean(g[1]))))

# Claim only the exact, known native direct-light acceptance matrix.
# A missing zero-control or a new effect must not silently change its meaning.
NOOP = frozenset(("class-metal-refused-for-dielectric", "coverage-zero", "disabled",
                  "strength-zero"))
KINDS = frozenset("render.aging_" + k for k in
                  ("chips", "dust", "fading", "grime", "patina", "rust", "scratches"))
FORWARD, BACKWARD = "rust-then-dust", "dust-then-rust"
EXPECTED = NOOP | KINDS | {"base", "global", "repeat", FORWARD, BACKWARD}


def require_inventory(names):
    names = set(names)
    missing, extra = sorted(EXPECTED - names), sorted(names - EXPECTED)
    if missing or extra:
        raise ValueError(f"unexpected ordered-aging inventory: missing={missing}, extra={extra}")


def validate_rgba(name, img, shape=None):
    if (img.ndim != 3 or img.shape[2] != 4 or img.dtype != np.dtype("<f4")
            or (shape is not None and img.shape != shape)):
        raise ValueError(f"{name}: mismatched float32 RGBA dimensions")
    alpha = img[:, :, 3]
    if not np.isfinite(img).all() or (img < 0).any() or (alpha > 1).any():
        raise ValueError(f"{name}: invalid linear RGBA")
    if np.any(img[alpha == 0, :3] != 0):
        raise ValueError(f"{name}: nonzero RGB outside covered surfaces")


def audit_arrays(images):
    require_inventory(images)
    base = images["base"]
    validate_rgba("base", base)
    try:
        groups = components(base[:, :, 3] > 0)
    except AssertionError as exc:
        raise ValueError("base: unexpected small coverage component") from exc
    if len(groups) != 3:
        raise ValueError("base: expected exactly three disjoint covered surfaces")
    stage = max(range(3), key=lambda i: np.mean(groups[i][0]))
    side = [i for i in range(3) if i != stage]
    target, reference = sorted(side, key=lambda i: np.mean(groups[i][1]))

    base_bits = base.view(np.uint32)
    result = {}
    for name in sorted(images):
        img = images[name]
        validate_rgba(name, img, base.shape)
        bits = img.view(np.uint32)
        if not np.array_equal(bits[:, :, 3], base_bits[:, :, 3]):
            raise ValueError(f"{name}: coverage changed")
        different = np.any(bits[:, :, :3] != base_bits[:, :, :3], axis=2)
        deltas = [int(different[g].sum()) for g in groups]
        if deltas[stage] or (deltas[reference] and name != "global"):
            raise ValueError(f"{name}: changed an untargeted or passive surface")
        if name in NOOP and np.any(different):
            raise ValueError(f"{name}: expected exact no-op")
        if name == "global" and not all(deltas[i] > 0 for i in side):
            raise ValueError(f"{name}: both working surfaces must change")
        if name in KINDS | {FORWARD, BACKWARD, "repeat"} and not deltas[target]:
            raise ValueError(f"{name}: expected targeted aging")
        result[name] = {"target_changed":deltas[target], "untargeted_part_changed":deltas[reference],
                        "passive_stage_changed":deltas[stage], "alpha_unchanged":True}

    forward, backward = (images[k].view(np.uint32) for k in (FORWARD, BACKWARD))
    if not np.array_equal(forward, images["repeat"].view(np.uint32)):
        raise ValueError("repeat: layer sequence was not bit-identical")
    count = int(np.any(forward[:, :, :3] != backward[:, :, :3], axis=2).sum())
    if not count:
        raise ValueError("layer order made no difference")
    result["layer_order_different_pixels"] = count
    return result


def report(d):
    masters = {p.stem: p for p in d.glob("*.exr") if p.is_file()}
    require_inventory(masters)
    return audit_arrays({name: pixels(path) for name, path in masters.items()})


class AcceptanceTests(unittest.TestCase):
    target = np.s_[1:8, 1:8]
    reference = np.s_[1:8, 10:17]
    stage = np.s_[10:17, 7:14]

    def images(self):
        base = np.zeros((18,18,4), dtype="<f4")
        for r in (self.target, self.reference, self.stage):
            base[r] = [0.2,0.3,0.4,1.]
        out = {k: base.copy() for k in EXPECTED}
        for k in KINDS | {FORWARD, BACKWARD, "repeat", "global"}:
            out[k][self.target] = [0.3,0.3,0.4,1.]
        out[BACKWARD][2,2,0] = 0.31
        out["global"][self.reference] = [0.4,0.3,0.4,1.]
        return out

    def test_exact_complete_matrix_passes(self):
        r = audit_arrays(self.images())
        self.assertEqual(r["layer_order_different_pixels"], 1)
        self.assertEqual(r["global"]["untargeted_part_changed"], 49)

    def test_missing_noop_and_ambiguous_named_kind_are_rejected(self):
        for absent, alternate in (("coverage-zero", None),
                                  ("render.aging_rust", "render.aging_other")):
            with self.subTest(absent=absent):
                a = self.images()
                item = a.pop(absent)
                if alternate is not None:
                    a[alternate] = item
                with self.assertRaisesRegex(ValueError, "inventory"):
                    audit_arrays(a)

    def test_changed_disabled_or_other_noop_rejected_even_on_target(self):
        for name in NOOP:
            with self.subTest(name=name):
                a = self.images()
                a[name][2,2,0] = .21
                with self.assertRaisesRegex(ValueError, "exact no-op"):
                    audit_arrays(a)

    def test_noop_active_layer_rejected(self):
        a = self.images()
        a["render.aging_fading"] = a["base"].copy()
        with self.assertRaisesRegex(ValueError, "expected targeted aging"):
            audit_arrays(a)

    def test_repeat_and_reverse_are_independent_requirements(self):
        for k, msg in (("repeat", "not bit-identical"), (BACKWARD, "order made no difference")):
            with self.subTest(k=k):
                a = self.images()
                a[k] = a[BACKWARD if k == "repeat" else FORWARD].copy()
                with self.assertRaisesRegex(ValueError, msg):
                    audit_arrays(a)

    def test_rejects_bad_color_coverage_and_dimensions(self):
        for x, msg in ((float("nan"), "linear RGBA"), (-1.0, "linear RGBA"),
                       (0.25, "outside covered surfaces")):
            with self.subTest(x=x):
                a = self.images()
                a[FORWARD][0,0,0] = x
                with self.assertRaisesRegex(ValueError, msg):
                    audit_arrays(a)
        a = self.images()
        a[FORWARD][2,2,3] = 0.5
        with self.assertRaisesRegex(ValueError, "coverage changed"):
            audit_arrays(a)
        a = self.images()
        a[FORWARD] = a[FORWARD][:-1]
        with self.assertRaisesRegex(ValueError, "RGBA dimensions"):
            audit_arrays(a)

    def test_rejects_effect_on_wrong_body(self):
        for point in ((2,12), (13,12)):
            with self.subTest(point=point):
                a = self.images()
                a[FORWARD][*point,0] = .57
                with self.assertRaisesRegex(ValueError, "untargeted or passive"):
                    audit_arrays(a)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    group = p.add_mutually_exclusive_group(required=True)
    group.add_argument("directory", nargs="?", type=Path)
    group.add_argument("--self-test", action="store_true")
    args = p.parse_args()
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(AcceptanceTests)
        raise SystemExit(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
    print(json.dumps(report(args.directory), indent=2))
