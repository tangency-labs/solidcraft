#!/usr/bin/env python3
"""Compare native ordered-aging masters with independent part masks from alpha."""
import argparse, json
from pathlib import Path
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

def report(d):
    base = pixels(d/"base.exr")
    items = sorted(d.glob("*.exr"))
    out = {}
    groups = components(base[:,:,3] > 0)
    assert len(groups) == 3
    stage = max(range(3),key=lambda i: np.mean(groups[i][0]))
    side = [i for i in range(3) if i != stage]
    target, reference = sorted(side,key=lambda i: np.mean(groups[i][1]))
    for p in items:
        img = pixels(p)
        assert np.array_equal(img[:,:,3].view(np.uint32),base[:,:,3].view(np.uint32))
        different = np.any(img[:,:,:3] != base[:,:,:3],axis=2)
        deltas = [int(different[g].sum()) for g in groups]
        assert deltas[stage] == 0
        if p.stem == "global":
            assert deltas[target] > 0 and deltas[reference] > 0
        else:
            assert deltas[reference] == 0
        if p.stem.startswith("render.aging_"):
            assert deltas[target] > 0
        out[p.stem] = {"target_changed":deltas[target],"untargeted_part_changed":deltas[reference],
                       "passive_stage_changed":deltas[stage],"alpha_unchanged":True}
    assert sum(k.startswith("render.aging_") for k in out) == 7
    forward = pixels(d/"rust-then-dust.exr")
    backward = pixels(d/"dust-then-rust.exr")
    out["layer_order_different_pixels"] = int(np.any(forward[:,:,:3] != backward[:,:,:3],axis=2).sum())
    assert out["layer_order_different_pixels"] > 0
    return out

if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("directory",type=Path)
    print(json.dumps(report(p.parse_args().directory),indent=2))
