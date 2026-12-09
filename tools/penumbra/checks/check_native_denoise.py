"""Independently verify and score native CAD matched matte/OIDN planes."""
import hashlib
import json
from pathlib import Path
import sys
import numpy as np


def main(directory: Path):
    meta = json.loads((directory / "oidn-preview.json").read_text())
    w, h = meta["width"], meta["height"]
    assert (w, h) == (208, 208)
    assert (meta["raw_samples"], meta["reference_samples"]) == (4, 32)
    assert meta["immutable_master"] and meta["coverage_bitwise"]

    def load(name):
        blob = (directory / (name + ".rgba32f")).read_bytes()
        assert len(blob) == w * h * 16
        frame = np.frombuffer(blob, "<f4").reshape(h, w, 4)
        assert np.isfinite(frame).all() and (frame >= 0).all()
        assert (frame[:, :, 3] <= 1).all()
        return frame, hashlib.sha256(blob).hexdigest()

    raw, raw_sha = load("matte-raw-4spp")
    filtered, filtered_sha = load("matte-oidn-4spp")
    reference, reference_sha = load("matte-reference-32spp")
    assert filtered_sha != raw_sha
    assert np.array_equal(raw[:, :, 3].view("<u4"), filtered[:, :, 3].view("<u4"))
    partial = raw[:, :, 3] < 1
    assert raw[:, :, 3].min() == 0 and not partial.all()
    assert np.array_equal(raw[partial].view("<u4"), filtered[partial].view("<u4"))
    assert int(np.any(raw[:, :, :3] != filtered[:, :, :3], axis=2).sum()) == meta["changed_rgb_pixels"]

    # Score the fully covered region, not 4-spp vs 32-spp coverage differences.
    core = (raw[:, :, 3] == 1) & (reference[:, :, 3] == 1)

    def rmse(a):
        return float(np.sqrt(np.mean((a[core, :3] - reference[core, :3]) ** 2, dtype=np.float64)))

    raw_rmse, filtered_rmse = rmse(raw), rmse(filtered)
    assert np.isfinite(raw_rmse) and np.isfinite(filtered_rmse)
    return {
        "raw_sha256": raw_sha,
        "derivative_sha256": filtered_sha,
        "reference_sha256": reference_sha,
        "core_pixels": int(core.sum()),
        "protected_partial_or_background_pixels": int(partial.sum()),
        "rmse_raw": raw_rmse,
        "rmse_filtered": filtered_rmse,
        "fixture_quality_improvement": filtered_rmse < raw_rmse,
        "scope": "one matte CAD receiver; same renderer 32-spp reference, not Cycles",
    }


if __name__ == "__main__":
    print(json.dumps(main(Path(sys.argv[1])), indent=2))
