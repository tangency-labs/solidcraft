"""Refuse incomplete power receipts; passing is not proof of angular coverage."""
import argparse
from math import fsum, isfinite
from pathlib import Path

TERMS = (
    "glass_absorbed", "support_blocked", "receiver_direct", "receiver_reflection",
    "receiver_first_through", "receiver_higher", "escaped", "cutoff", "unresolved",
)


def parse(text):
    rows = {}
    meta = set()
    for line in text.splitlines():
        words = line.split()
        if not words:
            continue
        name, *values = words
        if name in ("branches_rgb", "closed"):
            if name in meta:
                raise ValueError(f"duplicate {name}")
            meta.add(name)
            continue
        if name not in TERMS or name in rows or len(values) != 3:
            raise ValueError(f"invalid or duplicate row {name}")
        nums = tuple(float(x) for x in values)
        if not all(isfinite(x) and 0 <= x <= 1 for x in nums):
            raise ValueError(f"invalid power in {name}")
        rows[name] = nums
    if set(rows) != set(TERMS) or meta != {"branches_rgb", "closed"}:
        raise ValueError("incomplete or unclosed receipt")
    return rows


def gate(rows, tail_budget, require_first):
    if not (isfinite(tail_budget) and 0 <= tail_budget < 1):
        raise ValueError("tail budget must be a fraction in [0,1)")
    if any(abs(fsum(rows[k][band] for k in TERMS)-1) > 5e-10 for band in range(3)):
        yield "serialized channel ledger does not close"
    # Round-off in text output is explicitly tolerated in closure only,
    # never used to waive unresolved energy or a known missing path family.
    if max(rows["unresolved"]) > 0:
        yield "ambiguous or unresolved energy"
    if max(rows["cutoff"]) > tail_budget:
        yield "depth/power tail exceeds the declared budget"
    if require_first and min(rows["receiver_first_through"]) <= 0:
        yield "known first-through path family not observed in every band"


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("receipt",type=Path,nargs="+")
    p.add_argument("--tail",type=float,required=True)
    p.add_argument("--require-first-through",action="store_true")
    args = p.parse_args()
    passed = True
    for path in args.receipt:
        issues = list(gate(parse(path.read_text()),args.tail,args.require_first_through))
        print(f"{path.name}: " + ("; ".join(issues) if issues else "bounded checks passed"))
        passed &= not issues
    raise SystemExit(0 if passed else 1)
