#!/usr/bin/env python3
"""Independent linear comparison for the native matte/chrome HDRI A/B."""
import argparse, json
from pathlib import Path
import numpy as np
from check_aging import components, pixels

def report(d):
    original, rotated, double, solid, uniform = [
        pixels(d / f"{name}.exr") for name in
        ("original", "rotated-90", "double-exposure", "solid-backdrop", "constant-sky")
    ]
    assert np.array_equal(original.view(np.uint32),solid.view(np.uint32))
    for other in (rotated,double,uniform):
        assert np.array_equal(original[:,:,3].view(np.uint32),other[:,:,3].view(np.uint32))
    error = float(np.max(np.abs(double[:,:,:3] - 2*original[:,:,:3])))
    assert error <= 1e-6
    matte, metal = sorted(components(original[:,:,3] > 0),key=lambda g: np.mean(g[1]))
    def interior(group):
        return tuple(np.asarray(group)[:,original[group][:,3] == 1])
    y = np.array([0.2126,0.7152,0.0722])
    def rotation(group):
        a,b = (x[interior(group)][:,:3] @ y for x in (original,rotated))
        changed = np.abs(a-b) > 0.02
        assert np.count_nonzero(changed) > len(a)*0.20 and float(np.mean(np.abs(a-b))) > 0.1
        return {"fully_covered_pixels":len(a),"changed_over_0_02":int(changed.sum()),
                "mean_original_Y":float(a.mean()),"mean_rotated_Y":float(b.mean())}
    average = float(((uniform[interior(matte)][:,:3]) @ y).mean())
    assert abs(average-0.35) < 0.015, "uniform Lambert oracle suggests lost energy or double count"
    assert (d/"original.png").read_bytes() != (d/"solid-backdrop.png").read_bytes()
    return {"double_intensity_max_error":error,"uniform_matte_Y":average,"uniform_matte_expected_Y":0.35,
            "original_and_solid_backdrop_raw_master_equal":True,
            "environment_changes_matte":rotation(matte),"environment_changes_metal_reflections":rotation(metal)}
if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("directory",type=Path)
    print(json.dumps(report(p.parse_args().directory),indent=2))
