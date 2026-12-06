"""Validate one or more WGSL forward receipts against inverse and CPU traces."""
import json
from math import fsum, isfinite
from pathlib import Path
import sys

from refractive_fold_reference import inverse, trace


def check(path, ref, forward):
    data = json.loads(path.read_text())
    bins = data["bins"]
    categories = [data[k] for k in ("blocked", "outside", "non_family")]
    if (data["rays"] != 24*8192 or len(bins) != 73
            or not all(isfinite(x) and 0 <= x <= 1 for x in bins+categories)):
        raise ValueError(f"{path}: invalid receipt dimensions or power")
    ledger = fsum(bins+categories)
    worst = max(abs(a-b) for a,b in zip(bins,ref.bins))
    forward_diff = max(abs(a-b) for a,b in zip(bins,forward.bins))
    aggregate = max(abs(a-b) for a,b in zip(
        [fsum(bins), *categories],
        [fsum(ref.bins), ref.blocked, ref.outside, ref.non_family],
    ))
    print(f"{data['adapter']}: ledger={ledger:.12f}, inverse-bin max={worst:.9g}, "
          f"forward-bin max={forward_diff:.9g}, category max={aggregate:.9g}")
    if abs(ledger-1) > 1e-8 or worst > 8e-5 or forward_diff > 5e-5 or aggregate > 8e-5:
        raise ValueError(f"{path}: detector bins or power ledger outside tolerance")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit("usage: check_refractive_fold_gpu.py GPU_RECEIPT_JSON [...]")
    reference = inverse(73,24)
    cross_check = trace(73,24,8192)
    for name in sys.argv[1:]:
        check(Path(name),reference,cross_check)
